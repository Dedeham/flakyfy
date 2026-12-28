//! The servers: which are up, asking them, and matching their libraries.

use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, header};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use futures::future::join_all;
use md5::{Digest, Md5};
use parking_lot::{Mutex, RwLock};
use serde_json::{Map, Value};
use tokio::sync::Notify;
use tracing::{info, warn};

use crate::config::{Config, Server};
use crate::ids::{self, Key};
use crate::index::{Index, Shelves, Track};
use crate::lists::Cursors;

pub type Pairs = Vec<(String, String)>;

const CONNECT: Duration = Duration::from_secs(3);
const JSON_WAIT: Duration = Duration::from_secs(30);
/// The first play of a song found online can take a while to start.
const STREAM_WAIT: Duration = Duration::from_secs(120);
const HEALTH_WAIT: Duration = Duration::from_secs(5);
const HEALTH_EVERY: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 10 });
const INDEX_EVERY: Duration = Duration::from_secs(15 * 60);
const MEMBER_FOR: Duration = Duration::from_secs(60);
const INDEX_PAGE: usize = 500;
const INDEX_PAGES_MAX: usize = 4000;

pub struct Node {
    up: AtomicBool,
    /// The last health check ran out of time. A second one in a row means down: a busy server
    /// should not lose its songs in every app for a moment.
    late: AtomicBool,
    /// It is a Flakyfy (or Octo), which finds songs online.
    finds_online: AtomicBool,
}

pub struct Cluster {
    pub servers: Vec<Server>,
    nodes: Vec<Node>,
    http: reqwest::Client,
    account: Option<(String, String)>,
    index_file: Option<std::path::PathBuf>,
    index: RwLock<Arc<Index>>,
    shelves: Mutex<Shelves>,
    /// Who has an account where: by server and username, for a minute.
    members: Mutex<HashMap<(usize, String), (bool, Instant)>>,
    pub cursors: Cursors,
    /// A server answers again: its library may be new to us.
    came_back: Notify,
}

/// One request from an app.
pub struct Ask {
    /// The endpoint as the app wrote it, without `.view`.
    pub endpoint: String,
    pub params: Pairs,
    /// The parameters came in a form body, and go on in one.
    pub form: bool,
    pub method: Method,
    pub headers: HeaderMap,
    pub address: Option<IpAddr>,
}

impl Ask {
    pub fn get(&self, name: &str) -> Option<&str> {
        self.params
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    pub fn number(&self, name: &str, otherwise: usize) -> usize {
        self.get(name)
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(otherwise)
    }

    pub fn format(&self) -> &str {
        match self.get("f") {
            Some("json") => "json",
            Some("jsonp") => "jsonp",
            _ => "xml",
        }
    }

    /// The parameters with `names` left out and `extra` added.
    pub fn with(&self, names: &[&str], extra: &[(&str, String)]) -> Pairs {
        let mut out: Pairs = self
            .params
            .iter()
            .filter(|(n, _)| !names.iter().any(|name| n.eq_ignore_ascii_case(name)))
            .cloned()
            .collect();
        out.extend(extra.iter().map(|(n, v)| (n.to_string(), v.clone())));
        out
    }

    /// Who asks, as far as the request says.
    pub fn who(&self) -> String {
        match self.get("u").filter(|u| !u.trim().is_empty()) {
            Some(user) => format!("u:{}", user.trim().to_lowercase()),
            None => format!(
                "k:{}",
                self.get("apiKey").or_else(|| self.get("jwt")).unwrap_or_default()
            ),
        }
    }
}

/// What a server said to a JSON question.
pub enum Answer {
    Ok(Map<String, Value>),
    /// It does not know this sign-in, or this account may not do that.
    Refused(Map<String, Value>),
    Failed(Map<String, Value>),
    /// It could not be reached, or not its music server behind it.
    Down,
}

fn code_of(reply: &Map<String, Value>) -> i64 {
    reply
        .get("error")
        .and_then(|e| e["code"].as_i64())
        .unwrap_or_default()
}

impl Cluster {
    pub fn new(config: Config) -> anyhow::Result<Arc<Cluster>> {
        let http = reqwest::Client::builder()
            .connect_timeout(CONNECT)
            .redirect(reqwest::redirect::Policy::none())
            .no_gzip()
            .no_deflate()
            .no_proxy()
            .build()?;
        let shelves = config
            .index_file
            .as_deref()
            .and_then(|path| match std::fs::read(path) {
                Ok(bytes) => serde_json::from_slice(&bytes)
                    .inspect_err(|e| {
                        warn!("The matched libraries could not be read, reading them again: {e}")
                    })
                    .ok(),
                Err(_) => None,
            })
            .unwrap_or_default();
        let nodes = config
            .servers
            .iter()
            .map(|_| Node {
                up: AtomicBool::new(true),
                late: AtomicBool::new(false),
                finds_online: AtomicBool::new(false),
            })
            .collect();
        let cluster = Cluster {
            nodes,
            http,
            account: config.account,
            index_file: config.index_file,
            index: RwLock::default(),
            shelves: Mutex::new(shelves),
            members: Mutex::default(),
            cursors: Cursors::default(),
            came_back: Notify::new(),
            servers: config.servers,
        };
        cluster.match_libraries();
        Ok(Arc::new(cluster))
    }

    pub fn index(&self) -> Arc<Index> {
        self.index.read().clone()
    }

    /// The Authorization header of someone signing in with the cluster's account.
    pub fn account_header(&self) -> Option<String> {
        let (user, password) = self.account.as_ref()?;
        Some(format!(
            "Basic {}",
            BASE64_STANDARD.encode(format!("{user}:{password}"))
        ))
    }

    /// How many songs each server had when its library was last read.
    pub fn song_counts(&self) -> Vec<Option<usize>> {
        let shelves = self.shelves.lock();
        self.servers
            .iter()
            .map(|s| shelves.get(&s.name).map(Vec::len))
            .collect()
    }

    fn match_libraries(&self) {
        let names: Vec<&str> = self.servers.iter().map(|s| s.name.as_str()).collect();
        let built = Index::build(&names, &self.shelves.lock());
        *self.index.write() = Arc::new(built);
    }

    pub fn is_up(&self, server: usize) -> bool {
        self.nodes[server].up.load(Ordering::Relaxed)
    }

    /// The servers that are up, in order.
    pub fn live(&self) -> Vec<usize> {
        (0..self.servers.len()).filter(|s| self.is_up(*s)).collect()
    }

    /// The first of `among` that finds songs online: only its outside songs are listed.
    pub fn finder(&self, among: &[usize]) -> Option<usize> {
        among
            .iter()
            .copied()
            .find(|s| self.nodes[*s].finds_online.load(Ordering::Relaxed))
    }

    fn set_up(&self, server: usize, up: bool) {
        let was = self.nodes[server].up.swap(up, Ordering::Relaxed);
        let name = &self.servers[server].name;
        match (was, up) {
            (true, false) => warn!("{name} does not answer; the others go on without it"),
            (false, true) => {
                info!("{name} answers again");
                self.came_back.notify_one();
            }
            _ => {}
        }
    }

    pub fn split(&self, id: &str) -> Key {
        ids::split(&self.servers, id)
    }

    /// The headers a server gets: the app's own, and whose address the request came from. Only
    /// the main server gets a browser's sign-in, which is its own.
    fn headers(&self, server: usize, ask: &Ask) -> HeaderMap {
        const LEFT_OUT: &[&str] = &[
            "host",
            "connection",
            "keep-alive",
            "proxy-authorization",
            "te",
            "trailer",
            "transfer-encoding",
            "upgrade",
            "content-length",
            "expect",
        ];
        const MAIN_ONLY: &[&str] = &["cookie", "authorization", "x-nd-authorization"];
        let mut out = HeaderMap::new();
        for (name, value) in &ask.headers {
            if !LEFT_OUT.contains(&name.as_str()) && (server == 0 || !MAIN_ONLY.contains(&name.as_str())) {
                out.append(name.clone(), value.clone());
            }
        }
        if let Some(address) = ask.address {
            let chain = match ask.headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()) {
                Some(before) => format!("{before}, {address}"),
                None => address.to_string(),
            };
            if let Ok(value) = HeaderValue::from_str(&chain) {
                out.insert(HeaderName::from_static("x-forwarded-for"), value);
            }
        }
        if let Some(host) = ask.headers.get(header::HOST)
            && !out.contains_key("x-forwarded-host")
        {
            out.insert(HeaderName::from_static("x-forwarded-host"), host.clone());
        }
        out
    }

    /// Sends `ask` with these parameters, and gives the answer once its headers are here. None
    /// when the server cannot be reached.
    pub async fn send(&self, server: usize, ask: &Ask, params: &Pairs) -> Option<reqwest::Response> {
        let url = format!("{}/rest/{}", self.servers[server].base, ask.endpoint);
        let mut headers = self.headers(server, ask);
        headers.remove(header::CONTENT_TYPE);
        let request = if ask.form {
            self.http.post(url).form(params)
        } else {
            self.http.request(ask.method.clone(), url).query(params)
        };
        self.sent(server, request.headers(headers), STREAM_WAIT).await
    }

    /// Sends a request to `path` (with its query) as it came.
    pub async fn send_raw(
        &self,
        server: usize,
        ask: &Ask,
        path: &str,
        body: Bytes,
    ) -> Option<reqwest::Response> {
        let base = &self.servers[server].base;
        let mut headers = self.headers(server, ask);
        // The pages behind check where they were opened: they see the address the browser has.
        if base.starts_with("http://")
            && !path.starts_with("/rest/")
            && let Some(host) = ask.headers.get(header::HOST)
        {
            headers.insert(header::HOST, host.clone());
        }
        let request = self
            .http
            .request(ask.method.clone(), format!("{base}{path}"))
            .headers(headers)
            .body(body);
        self.sent(server, request, STREAM_WAIT).await
    }

    async fn sent(
        &self,
        server: usize,
        request: reqwest::RequestBuilder,
        wait: Duration,
    ) -> Option<reqwest::Response> {
        match tokio::time::timeout(wait, request.send()).await {
            Ok(Ok(response)) => Some(response),
            Ok(Err(e)) => {
                if e.is_connect() {
                    self.set_up(server, false);
                }
                // The address holds the sign-in, so it stays out of the log.
                warn!("{}: {}", self.servers[server].name, e.without_url());
                None
            }
            Err(_) => {
                warn!("{} took too long to answer", self.servers[server].name);
                None
            }
        }
    }

    /// Asks `endpoint` in JSON.
    pub async fn json(&self, server: usize, ask: &Ask, endpoint: &str, params: &Pairs) -> Answer {
        let mut params: Pairs = params
            .iter()
            .filter(|(n, _)| !n.eq_ignore_ascii_case("f") && !n.eq_ignore_ascii_case("callback"))
            .cloned()
            .collect();
        params.push(("f".into(), "json".into()));
        let url = format!("{}/rest/{endpoint}", self.servers[server].base);
        let mut headers = self.headers(server, ask);
        for name in [
            header::CONTENT_TYPE,
            header::ACCEPT_ENCODING,
            header::RANGE,
            header::IF_NONE_MATCH,
            header::IF_MODIFIED_SINCE,
        ] {
            headers.remove(name);
        }
        let request = if ask.form {
            self.http.post(url).form(&params)
        } else {
            self.http.get(url).query(&params)
        };
        let read = async {
            let response = request.headers(headers).send().await?;
            let status = response.status();
            Ok::<_, reqwest::Error>((status, response.bytes().await?))
        };
        let (status, body) = match tokio::time::timeout(JSON_WAIT, read).await {
            Ok(Ok(answer)) => answer,
            Ok(Err(e)) => {
                if e.is_connect() {
                    self.set_up(server, false);
                }
                warn!("{}: {}", self.servers[server].name, e.without_url());
                return Answer::Down;
            }
            Err(_) => {
                warn!("{} took too long to answer {endpoint}", self.servers[server].name);
                return Answer::Down;
            }
        };
        let reply =
            serde_json::from_slice::<Value>(&body).ok().and_then(|mut v| {
                match v["subsonic-response"].take() {
                    Value::Object(reply) => Some(reply),
                    _ => None,
                }
            });
        match reply {
            Some(reply) if reply.get("status").and_then(Value::as_str) == Some("ok") => Answer::Ok(reply),
            Some(reply) if matches!(code_of(&reply), 40..=44 | 50) => Answer::Refused(reply),
            Some(reply) => Answer::Failed(reply),
            None => {
                warn!("{} answered {endpoint} with {status}", self.servers[server].name);
                Answer::Down
            }
        }
    }

    /// The servers that are up and know this sign-in, or the answer that says no.
    ///
    /// Someone with an account on one server only is remembered as unknown on the others for a
    /// minute, so their every request does not count as a wrong password there. That is only
    /// remembered while another server accepted the same sign-in: a guessed password never
    /// shuts anyone out.
    pub async fn members(&self, ask: &Ask) -> Result<Vec<usize>, Option<Map<String, Value>>> {
        let who = ask.who();
        let live = self.live();
        let known: Vec<Option<bool>> = {
            let members = self.members.lock();
            live.iter()
                .map(|s| {
                    members
                        .get(&(*s, who.clone()))
                        .filter(|(_, at)| at.elapsed() < MEMBER_FOR)
                        .map(|(yes, _)| *yes)
                })
                .collect()
        };
        if known.iter().all(Option::is_some) && known.contains(&Some(true)) {
            return Ok(live
                .into_iter()
                .zip(known)
                .filter(|(_, yes)| *yes == Some(true))
                .map(|(s, _)| s)
                .collect());
        }
        const SIGN_IN: &[&str] = &["u", "p", "t", "s", "apiKey", "jwt", "v", "c"];
        let params: Pairs = ask
            .params
            .iter()
            .filter(|(n, _)| SIGN_IN.contains(&n.as_str()))
            .cloned()
            .collect();
        let answers = join_all(live.iter().map(|s| self.json(*s, ask, "ping", &params))).await;
        let mut yes = Vec::new();
        let mut no = Vec::new();
        let mut error = None;
        for (server, answer) in live.into_iter().zip(answers) {
            match answer {
                Answer::Ok(_) => yes.push(server),
                Answer::Refused(reply) => {
                    no.push(server);
                    error.get_or_insert(reply);
                }
                Answer::Failed(reply) => {
                    error.get_or_insert(reply);
                }
                Answer::Down => {}
            }
        }
        if yes.is_empty() {
            return Err(error);
        }
        let mut members = self.members.lock();
        if members.len() > 10_000 {
            members.retain(|_, (_, at)| at.elapsed() < MEMBER_FOR);
        }
        for (servers, known) in [(&yes, true), (&no, false)] {
            for server in servers {
                members.insert((*server, who.clone()), (known, Instant::now()));
            }
        }
        Ok(yes)
    }

    fn own_ask(&self) -> Ask {
        let mut params: Pairs = vec![
            ("v".into(), "1.16.1".into()),
            ("c".into(), "FlakyfyCluster".into()),
        ];
        if let Some((user, password)) = &self.account {
            let salt = hex::encode(rand::random::<[u8; 8]>());
            let token = hex::encode(Md5::digest(format!("{password}{salt}").as_bytes()));
            params.extend([
                ("u".into(), user.clone()),
                ("t".into(), token),
                ("s".into(), salt),
            ]);
        }
        Ask {
            endpoint: String::new(),
            params,
            form: false,
            method: Method::GET,
            headers: HeaderMap::new(),
            address: None,
        }
    }

    /// Asks every server whether it is there. A Flakyfy whose Navidrome is gone answers with an
    /// error of its own and counts as down; a refused sign-in counts as up.
    pub async fn check_health(&self) {
        let ask = self.own_ask();
        join_all((0..self.servers.len()).map(|server| {
            let ask = &ask;
            async move {
                let answer =
                    tokio::time::timeout(HEALTH_WAIT, self.json(server, ask, "ping", &ask.params)).await;
                let late = answer.is_err();
                let up = match answer {
                    Ok(Answer::Ok(_) | Answer::Refused(_)) => true,
                    Ok(Answer::Failed(reply)) => code_of(&reply) == 10,
                    Ok(Answer::Down) => false,
                    Err(_) => self.is_up(server) && !self.nodes[server].late.load(Ordering::Relaxed),
                };
                self.nodes[server].late.store(late, Ordering::Relaxed);
                self.set_up(server, up);
                if up
                    && !late
                    && !self.nodes[server].finds_online.load(Ordering::Relaxed)
                    && let Answer::Ok(reply) = self
                        .json(server, ask, "getOpenSubsonicExtensions", &ask.params)
                        .await
                {
                    let found = reply
                        .get("openSubsonicExtensions")
                        .and_then(Value::as_array)
                        .is_some_and(|list| list.iter().any(|e| e["name"] == "octoAcquisitions"));
                    self.nodes[server].finds_online.store(found, Ordering::Relaxed);
                }
            }
        }))
        .await;
    }

    /// Reads every library that is up and matches them. One that is down, or stops halfway,
    /// keeps what was read before.
    pub async fn read_libraries(&self) {
        if self.account.is_none() {
            return;
        }
        let live = self.live();
        let read = join_all(live.iter().map(|s| self.read_library(*s))).await;
        let mut changed = false;
        {
            let mut shelves = self.shelves.lock();
            for (server, tracks) in live.into_iter().zip(read) {
                let Some(tracks) = tracks else { continue };
                let name = &self.servers[server].name;
                if shelves.get(name) != Some(&tracks) {
                    info!("{name} has {} songs", tracks.len());
                    shelves.insert(name.clone(), tracks);
                    changed = true;
                }
            }
        }
        if !changed {
            return;
        }
        self.match_libraries();
        info!(
            "{} songs are on more than one server",
            self.index().songs_on_several()
        );
        if let Some(path) = &self.index_file
            && let Err(e) = self.save_index(path)
        {
            warn!("The matched libraries could not be saved: {e}");
        }
    }

    fn save_index(&self, path: &std::path::Path) -> anyhow::Result<()> {
        let bytes = serde_json::to_vec(&*self.shelves.lock())?;
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let temp = path.with_extension("json.tmp");
        std::fs::write(&temp, bytes)?;
        std::fs::rename(&temp, path)?;
        Ok(())
    }

    async fn read_library(&self, server: usize) -> Option<Vec<Track>> {
        let name = &self.servers[server].name;
        let mut tracks = Vec::new();
        let mut seen = HashSet::new();
        for page in 0..INDEX_PAGES_MAX {
            let ask = self.own_ask();
            let params = ask.with(
                &[],
                &[
                    ("query", String::new()),
                    ("artistCount", "0".into()),
                    ("albumCount", "0".into()),
                    ("songCount", INDEX_PAGE.to_string()),
                    ("songOffset", (page * INDEX_PAGE).to_string()),
                ],
            );
            let reply = match self.json(server, &ask, "search3", &params).await {
                Answer::Ok(reply) => reply,
                Answer::Refused(_) => {
                    warn!("{name} does not accept the cluster's account, so its songs are not matched");
                    return None;
                }
                Answer::Failed(_) | Answer::Down => return None,
            };
            let before = seen.len();
            let rows = reply.get("searchResult3").and_then(|r| r["song"].as_array());
            for track in rows.into_iter().flatten().filter_map(Track::read) {
                if seen.insert(track.id.clone()) {
                    tracks.push(track);
                }
            }
            // An empty page, or one with nothing but songs found online, is the end.
            if seen.len() == before {
                return Some(tracks);
            }
        }
        Some(tracks)
    }

    /// Watches the servers and their libraries until dropped.
    pub async fn watch(self: Arc<Self>) {
        let health = async {
            loop {
                self.check_health().await;
                tokio::time::sleep(HEALTH_EVERY).await;
            }
        };
        let libraries = async {
            if self.account.is_none() {
                warn!(
                    "Without {} the servers' libraries are not matched: a song on two servers is listed twice, \
                     and does not go on playing from the other",
                    crate::config::USER
                );
            }
            loop {
                self.read_libraries().await;
                tokio::select! {
                    () = tokio::time::sleep(INDEX_EVERY) => {}
                    () = self.came_back.notified() => {}
                }
            }
        };
        tokio::join!(health, libraries);
    }
}
