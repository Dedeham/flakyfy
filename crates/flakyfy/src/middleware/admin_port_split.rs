//! The admin port split: with `Admin:Port` set, the dashboard and the admin API answer
//! only on that port and everything else only on Flakyfy's main port. A proxy or a port-forward can
//! then expose the main port for music apps while the admin port stays on this machine or the
//! home network. The Family pages are on the main port only, so the admin port sends a request for
//! one there (the dashboard's "Open Family" button) to the same host on the main port.

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::Response;

use super::admin_guard::is_admin_path;
use super::admin_headers::is_dashboard_path;

/// The port a request came in on, put on each request by the listener that took it. A request
/// without one (a test calling the app directly) came in on the main port.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalPort(pub u16);

/// Whether a path is the logo under `/Assets` or the pages' font under `/fonts`, which both
/// ports serve: the dashboard and the Family pages draw with them.
fn is_shared_path(path: &str) -> bool {
    ["/Assets", "/fonts"]
        .iter()
        .any(|prefix| has_prefix(path, prefix))
}

/// Whether `path` is `prefix` or lies under it, ignoring ASCII case.
fn has_prefix(path: &str, prefix: &str) -> bool {
    path.len() >= prefix.len()
        && path[..prefix.len()].eq_ignore_ascii_case(prefix)
        && (path.len() == prefix.len() || path.as_bytes()[prefix.len()] == b'/')
}

/// The hostname of a Host header value, without its port and only when it is safe to put in a
/// `Location` header: letters, digits, `.` and `-`, or a bracketed IPv6 address (kept with its brackets).
fn redirect_host(host: &str) -> Option<&str> {
    if let Some(bracketed) = host.strip_prefix('[') {
        let (inner, rest) = bracketed.split_once(']')?;
        let ok = !inner.is_empty()
            && inner
                .bytes()
                .all(|b| b.is_ascii_hexdigit() || b == b':' || b == b'.')
            && (rest.is_empty() || rest.starts_with(':'));
        return ok.then_some(&host[..inner.len() + 2]);
    }
    let name = host.rsplit_once(':').map_or(host, |(name, _)| name);
    (!name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-'))
    .then_some(name)
}

/// What the layer needs to know: the dashboard's port (0: no split) and Flakyfy's main port when
/// it is known, which the admin port sends Family pages and the web player to.
#[derive(Debug, Clone, Copy)]
pub struct PortSplit {
    pub admin: u16,
    pub main: Option<u16>,
}

/// The answer when the request is on the wrong port for its path: a redirect to the dashboard,
/// a redirect of a Family page or the web player (GET or HEAD, `target` with its query) to the same `host` on the
/// main port when that is known, or a bare 404. None when it may go on.
pub fn refuse(
    target: &str,
    read_only: bool,
    local_port: Option<u16>,
    split: PortSplit,
    host: Option<&str>,
) -> Option<Response> {
    let admin_port = split.admin;
    let path = target.split('?').next().unwrap_or(target);
    let admin = is_dashboard_path(path) || is_admin_path(path);
    let on_admin_port = local_port == Some(admin_port);
    if on_admin_port && (path.is_empty() || path == "/") {
        let mut res = Response::new(Body::empty());
        *res.status_mut() = StatusCode::FOUND;
        res.headers_mut()
            .insert(header::LOCATION, HeaderValue::from_static("/admin/index.html"));
        return Some(res);
    }
    let allowed = if on_admin_port {
        admin || is_shared_path(path)
    } else {
        !admin
    };
    if allowed {
        return None;
    }
    let mut res = Response::new(Body::empty());
    if on_admin_port && read_only && (has_prefix(path, "/family") || has_prefix(path, "/player")) {
        let location = split
            .main
            .zip(host.and_then(redirect_host))
            .and_then(|(port, name)| HeaderValue::from_str(&format!("http://{name}:{port}{target}")).ok());
        if let Some(location) = location {
            *res.status_mut() = StatusCode::FOUND;
            res.headers_mut().insert(header::LOCATION, location);
            return Some(res);
        }
    }
    *res.status_mut() = StatusCode::NOT_FOUND;
    Some(res)
}

/// The layer, over the admin port the process listens on (0: no split, every request goes on).
pub async fn admin_port_split(State(split): State<PortSplit>, req: Request, next: Next) -> Response {
    if split.admin == 0 {
        return next.run(req).await;
    }
    let local = req.extensions().get::<LocalPort>().map(|port| port.0);
    let read_only = matches!(*req.method(), Method::GET | Method::HEAD);
    let host = req.headers().get(header::HOST).and_then(|v| v.to_str().ok());
    let target = req
        .uri()
        .path_and_query()
        .map_or(req.uri().path(), |pq| pq.as_str());
    match refuse(target, read_only, local, split, host) {
        Some(res) => res,
        None => next.run(req).await,
    }
}

/// The addresses to listen on when the dashboard gets a port of its own: the ones Flakyfy already
/// uses (ASPNETCORE_URLS as `urls`, else ASPNETCORE_HTTP_PORTS as `http_ports`, else
/// `http://localhost:5000`) plus the admin port. None when the admin port is off or is already a
/// main port.
pub fn listen_urls(urls: Option<&str>, http_ports: Option<&str>, admin_port: i32) -> Option<String> {
    if admin_port <= 0 {
        return None;
    }
    let mut urls = urls.unwrap_or("").to_string();
    if urls.trim().is_empty()
        && let Some(ports) = http_ports.filter(|p| !p.trim().is_empty())
    {
        urls = ports
            .split(';')
            .map(str::trim)
            .filter(|port| !port.is_empty())
            .map(|port| format!("http://+:{port}"))
            .collect::<Vec<_>>()
            .join(";");
    }
    if urls.trim().is_empty() {
        urls = "http://localhost:5000".to_string();
    }
    let suffix = format!(":{admin_port}");
    if urls
        .split(';')
        .any(|url| url.trim().trim_end_matches('/').ends_with(&suffix))
    {
        return None;
    }
    Some(format!("{urls};http://+:{admin_port}"))
}

/// The admin port this process splits on: `Admin:Port` when [`listen_urls`] adds it, otherwise
/// 0 (off, or already one of Flakyfy's own ports, which then keeps sharing).
pub fn effective_admin_port(urls: Option<&str>, http_ports: Option<&str>, configured: i32) -> u16 {
    match listen_urls(urls, http_ports, configured) {
        Some(_) => u16::try_from(configured).unwrap_or(0),
        None => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_admin_port_serves_only_the_dashboard() {
        let cases: [(u16, &str, u16); 12] = [
            (8080, "/admin/index.html", 404),
            (8080, "/api/admin/status", 404),
            (8080, "/rest/ping", 0),
            (5275, "/rest/ping", 404),
            (5275, "/", 302),
            (5275, "/api/admin/status", 0),
            (5275, "/admin/index.html", 0),
            (5275, "/Assets/flakyfy_logo.png", 0),
            (5275, "/fonts/inter.css", 0),
            (8080, "/fonts/InterVariable.woff2", 0),
            (5275, "/fontsx/inter.css", 404),
            (5275, "/family/index.html", 404),
        ];
        for (local_port, path, answered) in cases {
            let split = PortSplit {
                admin: 5275,
                main: None,
            };
            let refused = refuse(path, true, Some(local_port), split, None);
            assert_eq!(refused.is_some(), answered != 0, "{local_port} {path}");
            if let Some(res) = refused {
                assert_eq!(res.status().as_u16(), answered, "{local_port} {path}");
                if answered == 302 {
                    assert_eq!(res.headers()[header::LOCATION], "/admin/index.html");
                }
            }
        }
    }

    #[test]
    fn the_admin_port_sends_family_pages_to_the_main_port() {
        let split = PortSplit {
            admin: 5275,
            main: Some(5274),
        };
        let go = |path: &str, get: bool, port: u16, split: PortSplit, host: Option<&str>| {
            refuse(path, get, Some(port), split, host).map(|res| {
                let to = res
                    .headers()
                    .get(header::LOCATION)
                    .map(|v| v.to_str().unwrap().to_string());
                (res.status().as_u16(), to)
            })
        };
        let to = |url: &str| Some((302, Some(url.to_string())));
        let lan = Some("192.0.2.10:5275");
        assert_eq!(
            go("/family/", true, 5275, split, lan),
            to("http://192.0.2.10:5274/family/")
        );
        assert_eq!(
            go("/family/index.html?x=1", true, 5275, split, lan),
            to("http://192.0.2.10:5274/family/index.html?x=1")
        );
        assert_eq!(
            go("/FAMILY/", true, 5275, split, lan),
            to("http://192.0.2.10:5274/FAMILY/")
        );
        assert_eq!(
            go("/family", true, 5275, split, lan),
            to("http://192.0.2.10:5274/family")
        );
        assert_eq!(
            go("/family/", true, 5275, split, Some("[::1]:5275")),
            to("http://[::1]:5274/family/")
        );
        assert_eq!(
            go("/family/", true, 5275, split, Some("nas.local")),
            to("http://nas.local:5274/family/")
        );
        assert_eq!(
            go("/player/", true, 5275, split, lan),
            to("http://192.0.2.10:5274/player/")
        );
        assert_eq!(go("/players", true, 5275, split, lan), Some((404, None)));
        assert_eq!(go("/family/", false, 5275, split, lan), Some((404, None)));
        let unknown = PortSplit {
            admin: 5275,
            main: None,
        };
        assert_eq!(go("/family/", true, 5275, unknown, lan), Some((404, None)));
        for bad in [
            Some("evil.com/x"),
            Some("a@b"),
            Some(""),
            Some("a b"),
            Some("a\\b"),
            None,
        ] {
            assert_eq!(
                go("/family/", true, 5275, split, bad),
                Some((404, None)),
                "{bad:?}"
            );
        }
        assert_eq!(go("/familyx", true, 5275, split, lan), Some((404, None)));
        assert_eq!(
            go("/api/family/handoff", true, 5275, split, lan),
            Some((404, None))
        );
        assert!(go("/family/", true, 8080, split, lan).is_none());
    }

    #[test]
    fn the_admin_port_is_added_to_flakyfys_own_addresses() {
        let cases: [(Option<&str>, Option<&str>, i32, Option<&str>); 6] = [
            (
                Some("http://+:8080"),
                None,
                5275,
                Some("http://+:8080;http://+:5275"),
            ),
            (None, Some("8080"), 5275, Some("http://+:8080;http://+:5275")),
            (None, None, 5275, Some("http://localhost:5000;http://+:5275")),
            (
                Some("https://localhost:7248;http://localhost:5274"),
                None,
                5275,
                Some("https://localhost:7248;http://localhost:5274;http://+:5275"),
            ),
            (Some("http://+:8080"), None, 8080, None),
            (Some("http://+:8080"), None, 0, None),
        ];
        for (urls, ports, admin_port, expected) in cases {
            assert_eq!(
                listen_urls(urls, ports, admin_port).as_deref(),
                expected,
                "{urls:?} {ports:?}"
            );
        }
        assert_eq!(effective_admin_port(Some("http://+:8080"), None, 8081), 8081);
        assert_eq!(effective_admin_port(Some("http://+:8080"), None, 8080), 0);
        assert_eq!(effective_admin_port(None, None, 0), 0);
    }
}
