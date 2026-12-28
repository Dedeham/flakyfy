//! What each request becomes: a joined list, a question to the server that has the song, a
//! change on every server that has it, or the main server's own answer.

use std::collections::{BTreeMap, HashSet};
use std::net::SocketAddr;
use std::sync::Arc;

use axum::body::{Body, Bytes};
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use flakyfy_subsonic::subsonic_response_builder::{SUBSONIC_NAMESPACE, json_shape_to_xml};
use flakyfy_subsonic::xml::XElement;
use futures::future::join_all;
use serde_json::{Map, Value, json};

use crate::cluster::{Answer, Ask, Cluster, Pairs};
use crate::ids::{self, Key};
use crate::index::{is_outside, plain};
use crate::lists::{List, Order, rows_of};

type Fields = Map<String, Value>;

/// The largest body an app may send (an imported list), and the largest answer whose ids are
/// marked.
const BODY_MAX: usize = 30_000_000;
const REPLY_MAX: usize = 64_000_000;

/// Parameters that hold the id of something on a server.
const ID_PARAMS: &[&str] = &[
    "id",
    "albumid",
    "artistid",
    "songid",
    "trackid",
    "mediaid",
    "playlistid",
    "songidtoadd",
    "current",
];

/// Questions about one thing that another server with the same thing can answer as well.
const ELSEWHERE_TOO: &[&str] = &[
    "stream",
    "download",
    "getcoverart",
    "getsong",
    "getalbum",
    "getmusicdirectory",
    "getalbuminfo",
    "getalbuminfo2",
    "getartistinfo",
    "getartistinfo2",
    "getsimilarsongs",
    "getsimilarsongs2",
    "getlyricsbysongid",
    "gettranscodedecision",
];

/// Folder numbers of the second server start here, of the third at twice this.
const FOLDERS: i64 = 1_000_000;

const NOBODY: &str = "No music server answers right now. Try again in a moment.";
const AWAY: &str = "The server that has this is not answering, and no other server has it.";
const NOT_THERE: &str =
    "This song is on another server than the playlist, which can only hold songs of its own.";

pub async fn handle(State(cluster): State<Arc<Cluster>>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let path = parts.uri.path();
    if path == "/cluster/health" {
        return health(&cluster);
    }
    if path == "/cluster" {
        return status_page(&cluster, &parts.headers).await;
    }
    let Ok(body) = axum::body::to_bytes(body, BODY_MAX).await else {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    };
    let form = parts
        .headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| {
            v.to_ascii_lowercase()
                .starts_with("application/x-www-form-urlencoded")
        });
    let mut params: Pairs = pairs(parts.uri.query().unwrap_or_default().as_bytes());
    let rest = path.strip_prefix("/rest/").map(|e| e.trim_end_matches('/'));
    if form && rest.is_some() {
        params.extend(pairs(&body));
    }
    let endpoint = rest.unwrap_or_default();
    let ask = Ask {
        endpoint: endpoint.strip_suffix(".view").unwrap_or(endpoint).to_string(),
        params,
        form,
        method: parts.method.clone(),
        address: parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map(|c| c.0.ip().to_canonical()),
        headers: parts.headers.clone(),
    };
    let target = parts.uri.path_and_query().map_or(path, |p| p.as_str());
    let plain_call = !ask.endpoint.is_empty()
        && ask.endpoint.bytes().all(|b| b.is_ascii_alphanumeric())
        && (form || body.is_empty())
        && matches!(parts.method, Method::GET | Method::POST | Method::HEAD);
    if !plain_call {
        return pass(&cluster, &ask, target, body).await;
    }
    let mut response = rest_call(&cluster, &ask).await;
    if parts.headers.contains_key(header::ORIGIN)
        && !response
            .headers()
            .contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN)
    {
        response
            .headers_mut()
            .insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    }
    response
}

fn pairs(text: &[u8]) -> Pairs {
    url::form_urlencoded::parse(text).into_owned().collect()
}

/// For a load balancer or a virtual address: 200 while a server behind answers.
fn health(cluster: &Cluster) -> Response {
    let up = cluster.live().len();
    let status = if up > 0 {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    let body = json!({ "ok": up > 0, "servers": cluster.servers.len(), "up": up });
    (status, axum::Json(body)).into_response()
}

/// `/cluster`: the servers and what was matched, for whoever knows the cluster's account.
async fn status_page(cluster: &Cluster, headers: &HeaderMap) -> Response {
    let Some(wanted) = cluster.account_header() else {
        return (
            StatusCode::NOT_FOUND,
            format!(
                "Set {} and {} to see this page.",
                crate::config::USER,
                crate::config::PASSWORD
            ),
        )
            .into_response();
    };
    let given = headers.get(header::AUTHORIZATION).map(HeaderValue::as_bytes);
    let same = given.is_some_and(|given| {
        given.len() == wanted.len()
            && given
                .iter()
                .zip(wanted.bytes())
                .fold(0, |sum, (a, b)| sum | (a ^ b))
                == 0
    });
    if !same {
        if given.is_some() {
            // Guessing takes long.
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        }
        let ask = [(
            header::WWW_AUTHENTICATE,
            "Basic realm=\"Flakyfy cluster\", charset=\"UTF-8\"",
        )];
        return (
            StatusCode::UNAUTHORIZED,
            ask,
            "Sign in with the cluster's account.",
        )
            .into_response();
    }
    let songs = cluster.song_counts();
    let rows: String = cluster
        .servers
        .iter()
        .enumerate()
        .map(|(at, server)| {
            format!(
                "<tr><td>{}{}<td>{}<td>{}<td>{}",
                server.name,
                if at == 0 { " (main)" } else { "" },
                server.base,
                if cluster.is_up(at) { "up" } else { "<b>down</b>" },
                songs[at].map_or("not read yet".to_string(), |n| n.to_string()),
            )
        })
        .collect();
    let page = format!(
        "<!doctype html><html lang=en><meta charset=utf-8><meta name=viewport content=\"width=device-width\">\
         <meta http-equiv=refresh content=10><title>Flakyfy cluster</title>\
         <style>body{{font:16px system-ui;margin:2rem;background:#111;color:#eee}}\
         td,th{{text-align:left;padding:.4rem 1.2rem .4rem 0}}b{{color:#ff8a80}}</style>\
         <h1>Flakyfy cluster</h1><table><tr><th>Server<th>Address<th>State<th>Songs{rows}</table>\
         <p>{} songs have a copy on another server and go on playing when theirs is down.</p></html>",
        cluster.index().songs_on_several()
    );
    let headers = [
        (header::CONTENT_TYPE, "text/html; charset=utf-8"),
        (header::CACHE_CONTROL, "no-store"),
    ];
    (headers, page).into_response()
}

/// Everything outside the music API is the main server's: its dashboard, its Family page,
/// Navidrome's pages and API. Its sign-ins mean nothing elsewhere, so while it is down these say
/// so. A page that only holds files can come from any server.
async fn pass(cluster: &Cluster, ask: &Ask, target: &str, body: Bytes) -> Response {
    let path = target.split('?').next().unwrap_or(target);
    let anywhere = path == "/"
        || path.starts_with("/rest/")
        || ["/player", "/brand", "/fonts", "/Assets"]
            .iter()
            .any(|p| path == *p || path.starts_with(&format!("{p}/")));
    let servers = if anywhere { cluster.live() } else { vec![0] };
    for server in servers {
        if let Some(response) = cluster.send_raw(server, ask, target, body.clone()).await {
            return stream_through(response);
        }
    }
    let name = &cluster.servers[0].name;
    (
        StatusCode::BAD_GATEWAY,
        format!("The main server ({name}) is not answering. Music goes on in the apps; this page needs it."),
    )
        .into_response()
}

fn copy_headers(from: &HeaderMap, keep_length: bool) -> HeaderMap {
    let mut out = HeaderMap::new();
    for (name, value) in from {
        let dropped = matches!(
            name.as_str(),
            "connection"
                | "keep-alive"
                | "proxy-authenticate"
                | "te"
                | "trailer"
                | "transfer-encoding"
                | "upgrade"
        ) || (!keep_length
            && matches!(name.as_str(), "content-length" | "etag" | "accept-ranges"));
        if !dropped {
            out.append(name.clone(), value.clone());
        }
    }
    out
}

fn stream_through(response: reqwest::Response) -> Response {
    let status = response.status();
    let headers = copy_headers(response.headers(), true);
    let mut out = Response::new(Body::from_stream(response.bytes_stream()));
    *out.status_mut() = status;
    *out.headers_mut() = headers;
    out
}

async fn rest_call(cluster: &Cluster, ask: &Ask) -> Response {
    let endpoint = ask.endpoint.to_ascii_lowercase();
    match endpoint.as_str() {
        // Asked anew each time: an app uses it to try a password.
        "ping" => match gather(cluster, ask, &ask.params).await {
            Ok((_, found)) => reply(ask, &found[0].1, None),
            Err(said_no) => refusal(ask, said_no),
        },
        "getalbumlist" | "getalbumlist2" => album_list(cluster, ask, &endpoint).await,
        "getsongsbygenre" => songs_by_genre(cluster, ask).await,
        "search2" | "search3" => search(cluster, ask, &endpoint).await,
        "getartists" => artists(cluster, ask, "artists").await,
        "getindexes" => artists(cluster, ask, "indexes").await,
        "getartist" => artist(cluster, ask).await,
        "getmusicfolders" => folders(cluster, ask).await,
        "getrandomsongs" => random_songs(cluster, ask).await,
        "getstarred" => starred(cluster, ask, "starred").await,
        "getstarred2" => starred(cluster, ask, "starred2").await,
        "getgenres" => genres(cluster, ask).await,
        "getplaylists" => playlists(cluster, ask).await,
        "getinternetradiostations" => {
            let key = |row: &Value| row["streamUrl"].as_str().unwrap_or_default().to_string();
            joined(
                cluster,
                ask,
                "internetRadioStations",
                "internetRadioStation",
                Some(key),
            )
            .await
        }
        "getnowplaying" => joined(cluster, ask, "nowPlaying", "entry", None).await,
        "getbookmarks" => joined(cluster, ask, "bookmarks", "bookmark", None).await,
        "getshares" => joined(cluster, ask, "shares", "share", None).await,
        "getscanstatus" | "startscan" => scan_status(cluster, ask).await,
        "star" | "unstar" | "setrating" => everywhere(cluster, ask).await,
        "scrobble" => scrobble(cluster, ask).await,
        "createplaylist" | "updateplaylist" => change_playlist(cluster, ask).await,
        "saveplayqueue" | "saveplayqueuebyindex" => save_queue(cluster, ask, &endpoint).await,
        _ => by_id(cluster, ask, &endpoint).await,
    }
}

// ---- Answers ----

fn envelope(from: &Fields, status: &str) -> Fields {
    let mut out = Fields::new();
    out.insert("status".into(), status.into());
    for (name, otherwise) in [
        ("version", Value::from("1.16.1")),
        ("type", Value::from("flakyfy")),
        ("serverVersion", Value::from(env!("CARGO_PKG_VERSION"))),
        ("openSubsonic", Value::from(true)),
    ] {
        out.insert(name.into(), from.get(name).cloned().unwrap_or(otherwise));
    }
    out
}

/// An answer in the format the app asked for.
fn write(ask: &Ask, fields: Fields) -> Response {
    let (kind, text) = match ask.format() {
        "xml" => {
            let mut root = json_shape_to_xml(
                Some(SUBSONIC_NAMESPACE),
                "subsonic-response",
                &Value::Object(fields),
            );
            genre_names(&mut root);
            (
                "application/xml; charset=utf-8",
                format!(
                    "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n{}",
                    root.to_xml_string()
                ),
            )
        }
        format => {
            let text = json!({ "subsonic-response": fields }).to_string();
            match ask
                .get("callback")
                .filter(|c| format == "jsonp" && is_callback(c))
            {
                Some(callback) => (
                    "application/javascript; charset=utf-8",
                    format!("{callback}({text});"),
                ),
                None => ("application/json; charset=utf-8", text),
            }
        }
    };
    ([(header::CONTENT_TYPE, kind)], text).into_response()
}

fn is_callback(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_$.".contains(&b))
}

/// In XML a genre of getGenres is `<genre songCount="3">Rock</genre>`.
fn genre_names(root: &mut XElement) {
    for list in root.elements_mut().filter(|e| e.name == "genres") {
        for genre in list.elements_mut().filter(|e| e.name == "genre") {
            if let Some(at) = genre.attributes.iter().position(|(n, _)| n == "value") {
                let (_, name) = genre.attributes.remove(at);
                *genre = std::mem::take(genre).text(name);
            }
        }
    }
}

fn reply(ask: &Ask, from: &Fields, content: Option<(&str, Value)>) -> Response {
    let mut fields = envelope(from, "ok");
    if let Some((name, value)) = content {
        fields.insert(name.into(), value);
    }
    write(ask, fields)
}

fn error(ask: &Ask, code: i64, message: &str) -> Response {
    let mut fields = envelope(&Fields::new(), "failed");
    fields.insert("error".into(), json!({ "code": code, "message": message }));
    write(ask, fields)
}

/// A server's own refusal, or that none answers.
fn refusal(ask: &Ask, from: Option<Fields>) -> Response {
    match from {
        Some(from) => {
            let mut fields = envelope(&from, "failed");
            fields.insert("error".into(), from.get("error").cloned().unwrap_or_default());
            write(ask, fields)
        }
        None => error(ask, 0, NOBODY),
    }
}

// ---- Joined lists ----

/// Asks each member the same, and gives the answers of those that have one.
async fn gather(
    cluster: &Cluster,
    ask: &Ask,
    params: &Pairs,
) -> Result<(Vec<usize>, Vec<(usize, Fields)>), Option<Fields>> {
    let (members, params) = in_folder(cluster, ask, params).await?;
    let answers = join_all(
        members
            .iter()
            .map(|server| cluster.json(*server, ask, &ask.endpoint, &params)),
    )
    .await;
    let mut found = Vec::new();
    let mut said_no = None;
    for (server, answer) in members.iter().zip(answers) {
        match answer {
            Answer::Ok(fields) => found.push((*server, fields)),
            Answer::Refused(fields) | Answer::Failed(fields) => {
                said_no.get_or_insert(fields);
            }
            Answer::Down => {}
        }
    }
    if found.is_empty() {
        return Err(said_no);
    }
    Ok((members, found))
}

/// The members to ask, and the parameters with a chosen music folder as its server numbers it.
async fn in_folder(
    cluster: &Cluster,
    ask: &Ask,
    params: &Pairs,
) -> Result<(Vec<usize>, Pairs), Option<Fields>> {
    let mut members = cluster.members(ask).await?;
    let mut params = params.clone();
    let folder = |params: &Pairs| -> Option<i64> {
        params
            .iter()
            .find(|(n, _)| n == "musicFolderId")
            .and_then(|(_, v)| v.parse().ok())
    };
    if let Some(folder) = folder(&params) {
        let server = usize::try_from(folder / FOLDERS).unwrap_or_default();
        members.retain(|m| *m == server);
        for (_, value) in params.iter_mut().filter(|(n, _)| n == "musicFolderId") {
            *value = (folder % FOLDERS).to_string();
        }
    }
    Ok((members, params))
}

fn text(row: &Value, name: &str) -> String {
    row[name].as_str().unwrap_or_default().to_string()
}

fn number(row: &Value, name: &str) -> String {
    format!("{:012}", row[name].as_u64().unwrap_or_default())
}

fn name_key(row: &Value) -> String {
    let name = ["sortName", "name", "title", "album"]
        .iter()
        .find_map(|n| row[n].as_str().filter(|v| !v.is_empty()));
    name.unwrap_or_default().to_lowercase()
}

fn artist_key(row: &Value) -> String {
    format!("{}\n{}", text(row, "artist").to_lowercase(), name_key(row))
}

async fn album_list(cluster: &Cluster, ask: &Ask, endpoint: &str) -> Response {
    let size = ask.number("size", 10).min(500);
    let outer = if endpoint == "getalbumlist" {
        "albumList"
    } else {
        "albumList2"
    };
    let year = |name: &str| ask.number(name, 0);
    let order = match ask.get("type").unwrap_or_default() {
        "random" => {
            let (members, mut found) = match gather(cluster, ask, &ask.params).await {
                Ok(found) => found,
                Err(said_no) => return refusal(ask, said_no),
            };
            let base = found[0].1.clone();
            let rows = shuffled(cluster, &members, &mut found, outer, "album", size);
            return reply(ask, &base, Some((outer, json!({ "album": rows }))));
        }
        "newest" => Order::Down(|r| text(r, "created")),
        "recent" => Order::Down(|r| text(r, "played")),
        "frequent" => Order::Down(|r| number(r, "playCount")),
        "highest" => Order::Down(|r| number(r, "userRating")),
        "starred" => Order::Down(|r| text(r, "starred")),
        "alphabeticalByArtist" => Order::Up(artist_key),
        "byYear" if year("fromYear") > year("toYear") => Order::Down(|r| number(r, "year")),
        "byYear" => Order::Up(|r| number(r, "year")),
        "byGenre" => Order::Turns,
        _ => Order::Up(name_key),
    };
    let (members, params) = match in_folder(cluster, ask, &ask.with(&["size", "offset"], &[])).await {
        Ok(found) => found,
        Err(said_no) => return refusal(ask, said_no),
    };
    let list = List {
        endpoint: &ask.endpoint,
        params,
        count: "size",
        offset: "offset",
        outer,
        inner: "album",
        order,
        short_is_last: false,
    };
    let rows = match cluster
        .page(ask, &members, &list, ask.number("offset", 0), size, None)
        .await
    {
        Ok(rows) => rows,
        Err(said_no) => return refusal(ask, said_no),
    };
    reply(ask, &Fields::new(), Some((outer, json!({ "album": rows }))))
}

async fn songs_by_genre(cluster: &Cluster, ask: &Ask) -> Response {
    let (members, params) = match in_folder(cluster, ask, &ask.with(&["count", "offset"], &[])).await {
        Ok(found) => found,
        Err(said_no) => return refusal(ask, said_no),
    };
    let list = List {
        endpoint: &ask.endpoint,
        params,
        count: "count",
        offset: "offset",
        outer: "songsByGenre",
        inner: "song",
        order: Order::Turns,
        short_is_last: false,
    };
    let size = ask.number("count", 10).min(500);
    let rows = match cluster
        .page(ask, &members, &list, ask.number("offset", 0), size, None)
        .await
    {
        Ok(rows) => rows,
        Err(said_no) => return refusal(ask, said_no),
    };
    reply(
        ask,
        &Fields::new(),
        Some(("songsByGenre", json!({ "song": rows }))),
    )
}

/// The three lists of a search. The first page asks each server once for all three; a later
/// page of one list goes on where that list stood. An empty search walks the whole library, one
/// server after the other.
async fn search(cluster: &Cluster, ask: &Ask, endpoint: &str) -> Response {
    const KINDS: [(&str, &str, &str); 3] = [
        ("artist", "artistCount", "artistOffset"),
        ("album", "albumCount", "albumOffset"),
        ("song", "songCount", "songOffset"),
    ];
    let outer = if endpoint == "search2" {
        "searchResult2"
    } else {
        "searchResult3"
    };
    let everything = ask
        .get("query")
        .is_none_or(|q| q.trim().trim_matches('"').is_empty());
    let sizes = KINDS.map(|(_, count, _)| ask.number(count, 20).min(500));
    let offsets = KINDS.map(|(_, _, offset)| ask.number(offset, 0));
    let mut firsts: [Option<Vec<Vec<Value>>>; 3] = [None, None, None];
    let mut base = Fields::new();
    let members;
    let params;
    if !everything && offsets == [0, 0, 0] {
        let (all, found) = match gather(cluster, ask, &ask.params).await {
            Ok(found) => found,
            Err(said_no) => return refusal(ask, said_no),
        };
        base.clone_from(&found[0].1);
        // A server that failed here is left out of the lists too.
        members = found.iter().map(|(s, _)| *s).collect::<Vec<_>>();
        params = match in_folder(cluster, ask, &ask.params).await {
            Ok((_, params)) => params,
            Err(said_no) => return refusal(ask, said_no),
        };
        let mut found = found;
        for (kind, first) in KINDS.iter().zip(&mut firsts) {
            *first = Some(
                found
                    .iter_mut()
                    .map(|(_, fields)| rows_of(fields, outer, kind.0))
                    .collect(),
            );
        }
        drop(all);
    } else {
        (members, params) = match in_folder(cluster, ask, &ask.params).await {
            Ok(found) => found,
            Err(said_no) => return refusal(ask, said_no),
        };
    }
    let lists = KINDS.map(|(inner, count, offset)| {
        let mut params: Pairs = params
            .iter()
            .filter(|(n, _)| !KINDS.iter().any(|k| n == k.1 || n == k.2))
            .cloned()
            .collect();
        for other in KINDS.iter().filter(|k| k.1 != count) {
            params.push((other.1.into(), "0".into()));
        }
        List {
            endpoint: &ask.endpoint,
            params,
            count,
            offset,
            outer,
            inner,
            order: if everything { Order::InTurn } else { Order::Turns },
            short_is_last: !everything,
        }
    });
    let pages =
        join_all(
            lists.iter().zip(firsts).zip(sizes.into_iter().zip(offsets)).map(
                |((list, first), (size, offset))| cluster.page(ask, &members, list, offset, size, first),
            ),
        )
        .await;
    let mut result = Fields::new();
    for (list, rows) in lists.iter().zip(pages) {
        let rows = match rows {
            Ok(rows) => rows,
            Err(said_no) => return refusal(ask, said_no),
        };
        if !rows.is_empty() {
            result.insert(list.inner.into(), rows.into());
        }
    }
    reply(ask, &base, Some((outer, Value::Object(result))))
}

/// The rows of every member, those another member shows already left out.
fn all_rows(
    cluster: &Cluster,
    members: &[usize],
    found: &mut [(usize, Fields)],
    outer: &str,
    inner: &str,
) -> Vec<Value> {
    let mut out = Vec::new();
    for (server, fields) in found {
        for mut row in rows_of(fields, outer, inner) {
            if !cluster.left_out(members, *server, &row) {
                ids::mark_json(&cluster.servers, *server, &mut row);
                out.push(row);
            }
        }
    }
    out
}

fn shuffled(
    cluster: &Cluster,
    members: &[usize],
    found: &mut [(usize, Fields)],
    outer: &str,
    inner: &str,
    size: usize,
) -> Vec<Value> {
    let mut rows = all_rows(cluster, members, found, outer, inner);
    for i in (1..rows.len()).rev() {
        rows.swap(i, rand::random_range(0..=i));
    }
    rows.truncate(size);
    rows
}

async fn random_songs(cluster: &Cluster, ask: &Ask) -> Response {
    let (members, mut found) = match gather(cluster, ask, &ask.params).await {
        Ok(found) => found,
        Err(said_no) => return refusal(ask, said_no),
    };
    let base = found[0].1.clone();
    let size = ask.number("size", 10).min(500);
    let rows = shuffled(cluster, &members, &mut found, "randomSongs", "song", size);
    reply(ask, &base, Some(("randomSongs", json!({ "song": rows }))))
}

async fn starred(cluster: &Cluster, ask: &Ask, outer: &str) -> Response {
    let (members, mut found) = match gather(cluster, ask, &ask.params).await {
        Ok(found) => found,
        Err(said_no) => return refusal(ask, said_no),
    };
    let base = found[0].1.clone();
    let mut result = Fields::new();
    for inner in ["artist", "album", "song"] {
        let mut rows = all_rows(cluster, &members, &mut found, outer, inner);
        rows.sort_by_key(|row| std::cmp::Reverse(text(row, "starred")));
        result.insert(inner.into(), rows.into());
    }
    reply(ask, &base, Some((outer, Value::Object(result))))
}

/// Lists whose rows are simply put together; with `key`, a second row with the same one is
/// left out.
async fn joined(
    cluster: &Cluster,
    ask: &Ask,
    outer: &str,
    inner: &str,
    key: Option<fn(&Value) -> String>,
) -> Response {
    let (_, mut found) = match gather(cluster, ask, &ask.params).await {
        Ok(found) => found,
        Err(said_no) => return refusal(ask, said_no),
    };
    let base = found[0].1.clone();
    let mut seen = HashSet::new();
    let mut rows = Vec::new();
    for (server, fields) in &mut found {
        for mut row in rows_of(fields, outer, inner) {
            if key.is_some_and(|key| !seen.insert(key(&row))) {
                continue;
            }
            ids::mark_json(&cluster.servers, *server, &mut row);
            rows.push(row);
        }
    }
    reply(ask, &base, Some((outer, json!({ inner: rows }))))
}

/// Playlists of every server. Two with the same name are told apart by the server's.
async fn playlists(cluster: &Cluster, ask: &Ask) -> Response {
    let (_, mut found) = match gather(cluster, ask, &ask.params).await {
        Ok(found) => found,
        Err(said_no) => return refusal(ask, said_no),
    };
    let base = found[0].1.clone();
    let mut names: HashSet<String> = HashSet::new();
    let mut rows = Vec::new();
    for (server, fields) in &mut found {
        let lists = rows_of(fields, "playlists", "playlist");
        let before = names.clone();
        for mut row in lists {
            let name = text(&row, "name");
            if before.contains(&plain(&name)) {
                row["name"] = format!("{name} ({})", cluster.servers[*server].name).into();
            }
            names.insert(plain(&name));
            ids::mark_json(&cluster.servers, *server, &mut row);
            rows.push(row);
        }
    }
    reply(ask, &base, Some(("playlists", json!({ "playlist": rows }))))
}

async fn folders(cluster: &Cluster, ask: &Ask) -> Response {
    let (_, mut found) = match gather(cluster, ask, &ask.params).await {
        Ok(found) => found,
        Err(said_no) => return refusal(ask, said_no),
    };
    let base = found[0].1.clone();
    let several = found.len() > 1;
    let mut rows = Vec::new();
    for (server, fields) in &mut found {
        for mut row in rows_of(fields, "musicFolders", "musicFolder") {
            let id = row["id"]
                .as_i64()
                .or_else(|| row["id"].as_str().and_then(|id| id.parse().ok()));
            if let Some(id) = id {
                row["id"] = (id + FOLDERS * *server as i64).into();
            }
            if several {
                row["name"] = format!("{} ({})", text(&row, "name"), cluster.servers[*server].name).into();
            }
            rows.push(row);
        }
    }
    reply(ask, &base, Some(("musicFolders", json!({ "musicFolder": rows }))))
}

async fn genres(cluster: &Cluster, ask: &Ask) -> Response {
    let (_, mut found) = match gather(cluster, ask, &ask.params).await {
        Ok(found) => found,
        Err(said_no) => return refusal(ask, said_no),
    };
    let base = found[0].1.clone();
    let mut all: BTreeMap<String, Value> = BTreeMap::new();
    for (_, fields) in &mut found {
        for row in rows_of(fields, "genres", "genre") {
            let key = text(&row, "value").to_lowercase();
            match all.get_mut(&key) {
                Some(so_far) => {
                    for count in ["songCount", "albumCount"] {
                        let sum = so_far[count].as_i64().unwrap_or_default()
                            + row[count].as_i64().unwrap_or_default();
                        so_far[count] = sum.into();
                    }
                }
                None => {
                    all.insert(key, row);
                }
            }
        }
    }
    let rows: Vec<Value> = all.into_values().collect();
    reply(ask, &base, Some(("genres", json!({ "genre": rows }))))
}

async fn scan_status(cluster: &Cluster, ask: &Ask) -> Response {
    let (_, found) = match gather(cluster, ask, &ask.params).await {
        Ok(found) => found,
        Err(said_no) => return refusal(ask, said_no),
    };
    let mut status = found[0].1.get("scanStatus").cloned().unwrap_or_default();
    let of = |name: &'static str| {
        found
            .iter()
            .filter_map(move |(_, f)| Some(f.get("scanStatus")?[name].clone()))
    };
    let scanning = of("scanning").any(|s| s.as_bool() == Some(true));
    let count: i64 = of("count").filter_map(|c| c.as_i64()).sum();
    status["scanning"] = scanning.into();
    status["count"] = count.into();
    reply(ask, &found[0].1, Some(("scanStatus", status)))
}

/// getArtists and getIndexes: one row for each artist, whichever servers have them.
async fn artists(cluster: &Cluster, ask: &Ask, outer: &str) -> Response {
    let (_, mut found) = match gather(cluster, ask, &ask.params).await {
        Ok(found) => found,
        Err(said_no) => return refusal(ask, said_no),
    };
    let base = found[0].1.clone();
    let mut result = base.get(outer).cloned().unwrap_or_else(|| json!({}));
    let mut letters: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    let mut place: std::collections::HashMap<String, (String, usize)> = Default::default();
    let mut children = Vec::new();
    let mut modified = 0;
    for (server, fields) in &mut found {
        modified = modified.max(
            fields
                .get(outer)
                .and_then(|o| o["lastModified"].as_i64())
                .unwrap_or_default(),
        );
        for mut child in rows_of(fields, outer, "child") {
            ids::mark_json(&cluster.servers, *server, &mut child);
            children.push(child);
        }
        for mut index in rows_of(fields, outer, "index") {
            let letter = text(&index, "name");
            let rows = match index["artist"].take() {
                Value::Array(rows) => rows,
                row @ Value::Object(_) => vec![row],
                _ => Vec::new(),
            };
            for mut row in rows {
                let name = plain(&text(&row, "name"));
                if let Some((letter, at)) = place.get(&name) {
                    // The counts say how many albums the artist's page will hold at most.
                    if let Some(first) = letters.get_mut(letter).and_then(|l| l.get_mut(*at)) {
                        let sum = first["albumCount"].as_i64().unwrap_or_default()
                            + row["albumCount"].as_i64().unwrap_or_default();
                        first["albumCount"] = sum.into();
                    }
                    continue;
                }
                ids::mark_json(&cluster.servers, *server, &mut row);
                let list = letters.entry(letter.clone()).or_default();
                place.insert(name, (letter.clone(), list.len()));
                list.push(row);
            }
        }
    }
    let index: Vec<Value> = letters
        .into_iter()
        .map(|(name, mut artist)| {
            artist.sort_by_key(name_key);
            json!({ "name": name, "artist": artist })
        })
        .collect();
    result["index"] = index.into();
    if !children.is_empty() {
        result["child"] = children.into();
    }
    if modified > 0 {
        result["lastModified"] = modified.into();
    }
    reply(ask, &base, Some((outer, result)))
}

/// An artist's page: the albums of every server that has them.
async fn artist(cluster: &Cluster, ask: &Ask) -> Response {
    let key = cluster.split(ask.get("id").unwrap_or_default());
    let members = match cluster.members(ask).await {
        Ok(members) => members,
        Err(said_no) => return refusal(ask, said_no),
    };
    let mut twins = cluster.index().twins(&key);
    twins.retain(|(server, _)| members.contains(server));
    // The one asked about first: its name, picture and heart are the page's.
    twins.sort_by_key(|twin| *twin != key);
    if twins.is_empty() {
        return error(ask, 0, AWAY);
    }
    let answers = join_all(twins.iter().map(|(server, id)| {
        let params = ask.with(&["id"], &[("id", id.clone())]);
        async move { cluster.json(*server, ask, &ask.endpoint, &params).await }
    }))
    .await;
    let mut found = Vec::new();
    let mut said_no = None;
    for ((server, _), answer) in twins.iter().zip(answers) {
        match answer {
            Answer::Ok(fields) => found.push((*server, fields)),
            Answer::Refused(fields) | Answer::Failed(fields) => {
                said_no.get_or_insert(fields);
            }
            Answer::Down => {}
        }
    }
    if found.is_empty() {
        return refusal(ask, said_no);
    }
    let base = found[0].1.clone();
    let first = found[0].0;
    let present: Vec<usize> = found.iter().map(|(s, _)| *s).collect();
    let mut outside = Vec::new();
    let mut albums = Vec::new();
    for (server, fields) in &mut found {
        for mut album in rows_of(fields, "artist", "album") {
            if is_outside(&album) {
                // Albums found online are the page's own server's.
                if *server == first {
                    outside.push(album);
                }
            } else if !cluster.left_out(&present, *server, &album) {
                ids::mark_json(&cluster.servers, *server, &mut album);
                albums.push(album);
            }
        }
    }
    let have: HashSet<String> = albums.iter().map(|a| plain(&name_key(a))).collect();
    outside.retain(|a| !have.contains(&plain(&name_key(a))));
    for album in &mut outside {
        ids::mark_json(&cluster.servers, first, album);
    }
    albums.extend(outside);
    let mut result = base.get("artist").cloned().unwrap_or_else(|| json!({}));
    if let Some(fields) = result.as_object_mut() {
        fields.remove("album");
    }
    ids::mark_json(&cluster.servers, first, &mut result);
    result["albumCount"] = albums.len().into();
    result["album"] = albums.into();
    reply(ask, &base, Some(("artist", result)))
}

// ---- One thing on one server ----

/// The id of the same thing on `server`.
fn on_server(cluster: &Cluster, key: &Key, server: usize) -> Option<String> {
    if key.0 == server {
        return Some(key.1.clone());
    }
    // A song found online is named by where it was found, alike on every Flakyfy.
    if key.1.starts_with("ext-") {
        return Some(key.1.clone());
    }
    cluster
        .index()
        .copies(key)
        .into_iter()
        .find(|(other, _)| *other == server)
        .map(|(_, id)| id)
}

fn is_id_param(name: &str) -> bool {
    ID_PARAMS.contains(&name.to_ascii_lowercase().as_str())
}

/// The parameters with every id as `server` knows it, or None when it lacks one.
fn for_server(cluster: &Cluster, ask: &Ask, server: usize) -> Option<Pairs> {
    ask.params
        .iter()
        .map(|(name, value)| {
            let value = if is_id_param(name) && !value.is_empty() {
                on_server(cluster, &cluster.split(value), server)?
            } else {
                value.clone()
            };
            Some((name.clone(), value))
        })
        .collect()
}

/// A question about one thing goes to its server; when that is down, to another with the same
/// thing. Anything that names nothing is the first server's that is up.
async fn by_id(cluster: &Cluster, ask: &Ask, endpoint: &str) -> Response {
    let owner = ask
        .params
        .iter()
        .find(|(name, value)| is_id_param(name) && !value.is_empty())
        .map(|(_, value)| cluster.split(value).0);
    let candidates: Vec<usize> = match owner {
        None => cluster.live(),
        Some(owner) if ELSEWHERE_TOO.contains(&endpoint) => {
            let mut all = vec![owner];
            all.extend((0..cluster.servers.len()).filter(|s| *s != owner));
            // One that is up first; the owner is still asked when nobody else has it.
            all.sort_by_key(|s| !cluster.is_up(*s));
            all
        }
        Some(owner) => vec![owner],
    };
    let ways: Vec<(usize, Pairs)> = candidates
        .into_iter()
        .filter_map(|server| Some((server, for_server(cluster, ask, server)?)))
        .collect();
    let last = ways.len().saturating_sub(1);
    let sound = matches!(endpoint, "stream" | "download" | "getcoverart");
    for (at, (server, params)) in ways.iter().enumerate() {
        if let Some(response) = relay(cluster, ask, *server, params, sound && at < last).await {
            return response;
        }
    }
    error(ask, 0, if owner.is_some() { AWAY } else { NOBODY })
}

/// Sends the request on and its answer back, ids marked. None when the server is not there, or
/// (with `only_media`) when it answers a stream or picture with an error instead.
async fn relay(
    cluster: &Cluster,
    ask: &Ask,
    server: usize,
    params: &Pairs,
    only_media: bool,
) -> Option<Response> {
    let jsonp = ask.format() == "jsonp" && server > 0;
    let params: Pairs = if jsonp {
        let mut params: Pairs = params
            .iter()
            .filter(|(n, _)| n != "f" && n != "callback")
            .cloned()
            .collect();
        params.push(("f".into(), "json".into()));
        params
    } else {
        params.clone()
    };
    let response = cluster.send(server, ask, &params).await?;
    let status = response.status();
    if matches!(status.as_u16(), 502..=504) {
        return None;
    }
    let kind = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let is_json = kind.contains("json");
    let is_xml = kind.contains("xml") && !kind.contains("svg");
    if only_media && (is_json || is_xml || !status.is_success()) {
        return None;
    }
    let encoded = response.headers().contains_key(header::CONTENT_ENCODING);
    if server == 0 || !(is_json || is_xml) || ask.endpoint.starts_with("octoConnect") {
        return Some(stream_through(response));
    }
    if encoded || response.content_length().is_some_and(|n| n > REPLY_MAX as u64) {
        return Some(StatusCode::BAD_GATEWAY.into_response());
    }
    let mut headers = copy_headers(response.headers(), false);
    let body = response.bytes().await.ok()?;
    let marked = if is_json {
        let mut value: Value = serde_json::from_slice(&body).ok()?;
        ids::mark_json(&cluster.servers, server, &mut value);
        if jsonp && let Value::Object(fields) = value["subsonic-response"].take() {
            return Some(write(ask, fields));
        }
        value.to_string()
    } else {
        let mut root = XElement::parse(std::str::from_utf8(&body).ok()?).ok()?;
        ids::mark_xml(&cluster.servers, server, &mut root);
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/xml; charset=utf-8"),
        );
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n{}",
            root.to_xml_string()
        )
    };
    let mut out = Response::new(Body::from(marked));
    *out.status_mut() = status;
    *out.headers_mut() = headers;
    Some(out)
}

// ---- Changes ----

/// Sends each server its parameters; it is done when one of them did it.
async fn change(cluster: &Cluster, ask: &Ask, each: BTreeMap<usize, Pairs>) -> Response {
    let answers = join_all(
        each.iter()
            .map(|(server, params)| cluster.json(*server, ask, &ask.endpoint, params)),
    )
    .await;
    let mut said_no = None;
    let mut done = None;
    for answer in answers {
        match answer {
            Answer::Ok(fields) => {
                done.get_or_insert(fields);
            }
            Answer::Refused(fields) | Answer::Failed(fields) => {
                said_no.get_or_insert(fields);
            }
            Answer::Down => {}
        }
    }
    match (done, said_no) {
        (Some(fields), _) => reply(ask, &fields, None),
        (None, Some(fields)) => refusal(ask, Some(fields)),
        (None, None) => error(ask, 0, AWAY),
    }
}

/// Hearts and ratings go to every server that has the song, so they are there when one is down.
async fn everywhere(cluster: &Cluster, ask: &Ask) -> Response {
    let index = cluster.index();
    let others: Pairs = ask
        .params
        .iter()
        .filter(|(n, _)| !is_id_param(n))
        .cloned()
        .collect();
    let mut each: BTreeMap<usize, Pairs> = BTreeMap::new();
    for (name, value) in ask.params.iter().filter(|(n, v)| is_id_param(n) && !v.is_empty()) {
        let key = cluster.split(value);
        let mut all = vec![key.clone()];
        all.extend(index.copies(&key));
        for (server, id) in all {
            if server == key.0 || cluster.is_up(server) {
                each.entry(server)
                    .or_insert_with(|| others.clone())
                    .push((name.clone(), id));
            }
        }
    }
    if each.is_empty() {
        return by_id(cluster, ask, "").await;
    }
    change(cluster, ask, each).await
}

/// A play counts once: on the song's server, or on another that has it while that is down.
async fn scrobble(cluster: &Cluster, ask: &Ask) -> Response {
    let others = ask.with(&["id", "time"], &[]);
    let of = |name: &str| -> Vec<&str> {
        ask.params
            .iter()
            .filter(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
            .collect()
    };
    let times = of("time");
    let mut each: BTreeMap<usize, Pairs> = BTreeMap::new();
    for (at, id) in of("id").into_iter().enumerate() {
        let key = cluster.split(id);
        let (server, id) = if cluster.is_up(key.0) {
            key
        } else {
            (0..cluster.servers.len())
                .filter(|s| cluster.is_up(*s))
                .find_map(|s| Some((s, on_server(cluster, &key, s)?)))
                .unwrap_or(key)
        };
        let params = each.entry(server).or_insert_with(|| others.clone());
        params.push(("id".into(), id));
        if let Some(time) = times.get(at) {
            params.push(("time".into(), time.to_string()));
        }
    }
    if each.is_empty() {
        return by_id(cluster, ask, "").await;
    }
    change(cluster, ask, each).await
}

/// A playlist lives on one server and holds that server's songs: each added song is put in as
/// that server's copy of it. Nothing is changed when it lacks one.
async fn change_playlist(cluster: &Cluster, ask: &Ask) -> Response {
    let list = ask.get("playlistId").filter(|id| !id.is_empty());
    let server = match list {
        Some(id) => cluster.split(id).0,
        None => match cluster.members(ask).await {
            Ok(members) => {
                // A new playlist goes where all of its songs are.
                members
                    .iter()
                    .copied()
                    .find(|s| for_server(cluster, ask, *s).is_some())
                    .unwrap_or(members[0])
            }
            Err(said_no) => return refusal(ask, said_no),
        },
    };
    let Some(params) = for_server(cluster, ask, server) else {
        return error(ask, 0, NOT_THERE);
    };
    match relay(cluster, ask, server, &params, false).await {
        Some(response) => response,
        None => error(ask, 0, AWAY),
    }
}

/// The saved queue is kept on the first server: songs it lacks are left out of it, and when it
/// has none of them the queue it holds stays.
async fn save_queue(cluster: &Cluster, ask: &Ask, endpoint: &str) -> Response {
    let Some(server) = cluster.live().first().copied() else {
        return error(ask, 0, NOBODY);
    };
    let ids: Vec<Option<String>> = ask
        .params
        .iter()
        .filter(|(n, _)| n == "id")
        .map(|(_, id)| on_server(cluster, &cluster.split(id), server))
        .collect();
    let kept: Vec<String> = ids.iter().flatten().cloned().collect();
    if !ids.is_empty() && kept.is_empty() {
        return reply(ask, &Fields::new(), None);
    }
    let mut params = ask.with(&["id", "current", "currentIndex", "position"], &[]);
    params.extend(kept.into_iter().map(|id| ("id".to_string(), id)));
    let current = if endpoint == "saveplayqueue" {
        ask.get("current")
            .and_then(|id| on_server(cluster, &cluster.split(id), server))
            .map(|id| ("current", id))
    } else {
        ask.get("currentIndex")
            .and_then(|at| at.parse::<usize>().ok())
            .filter(|at| ids.get(*at).is_some_and(Option::is_some))
            .map(|at| ("currentIndex", ids[..at].iter().flatten().count().to_string()))
    };
    if let Some((name, value)) = current {
        params.push((name.into(), value));
        if let Some(position) = ask.get("position") {
            params.push(("position".into(), position.to_string()));
        }
    } else if endpoint == "saveplayqueuebyindex" && !ids.is_empty() {
        params.push(("currentIndex".into(), "0".into()));
    }
    match relay(cluster, ask, server, &params, false).await {
        Some(response) => response,
        None => error(ask, 0, NOBODY),
    }
}
