//! The whole router in front of small stand-in servers.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use axum::Router;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use parking_lot::Mutex;
use serde_json::{Value, json};

use crate::cluster::Cluster;
use crate::config::{Config, Server};

struct Fake {
    /// id, title, album; an album's id is `al-` and its name.
    songs: Vec<(&'static str, &'static str, &'static str)>,
    users: Vec<&'static str>,
    away: AtomicBool,
    log: Mutex<Vec<String>>,
}

impl Fake {
    fn song(&self, s: &(&str, &str, &str)) -> Value {
        json!({"id": s.0, "title": s.1, "album": s.2, "albumId": format!("al-{}", s.2), "artist": "Band",
            "artistId": "ar-1", "duration": 100, "coverArt": format!("mf-{}_1", s.0)})
    }

    fn albums(&self) -> Vec<Value> {
        let mut names: Vec<_> = self.songs.iter().map(|s| s.2).collect();
        names.sort();
        names.dedup();
        names
            .iter()
            .map(|n| json!({"id": format!("al-{n}"), "name": n, "artist": "Band", "artistId": "ar-1"}))
            .collect()
    }
}

async fn answer(State(fake): State<Arc<Fake>>, request: Request) -> Response {
    if fake.away.load(Ordering::Relaxed) {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let query: Vec<(String, String)> =
        url::form_urlencoded::parse(request.uri().query().unwrap_or_default().as_bytes())
            .into_owned()
            .collect();
    let all = |name: &str| -> Vec<String> {
        query
            .iter()
            .filter(|(n, _)| n == name)
            .map(|(_, v)| v.clone())
            .collect()
    };
    let get = |name: &str| all(name).first().cloned().unwrap_or_default();
    let number = |name: &str, otherwise: usize| get(name).parse().unwrap_or(otherwise);
    let path = request.uri().path().to_string();
    let Some(endpoint) = path.strip_prefix("/rest/") else {
        return format!("page {path}").into_response();
    };
    let ok = |name: &str, value: Value| {
        axum::Json(json!({"subsonic-response": {"status": "ok", "version": "1.16.1", name: value}}))
            .into_response()
    };
    let failed = |code: i64| {
        axum::Json(
            json!({"subsonic-response": {"status": "failed", "version": "1.16.1",
            "error": {"code": code, "message": "no"}}}),
        )
        .into_response()
    };
    if !fake.users.contains(&get("u").as_str()) || get("p") == "wrong" {
        return failed(40);
    }
    if !matches!(endpoint, "ping" | "search3" | "getOpenSubsonicExtensions") {
        fake.log
            .lock()
            .push(format!("{endpoint} {}", all("id").join(",")));
    }
    let slice = |rows: Vec<Value>, size: usize, offset: usize| -> Vec<Value> {
        rows.into_iter().skip(offset).take(size).collect()
    };
    match endpoint {
        "search3" => {
            let words = get("query").to_lowercase();
            let songs = fake
                .songs
                .iter()
                .filter(|s| s.1.to_lowercase().contains(&words))
                .map(|s| fake.song(s))
                .collect();
            let albums = fake
                .albums()
                .into_iter()
                .filter(|a| {
                    a["name"]
                        .as_str()
                        .is_some_and(|n| n.to_lowercase().contains(&words))
                })
                .collect();
            ok(
                "searchResult3",
                json!({"song": slice(songs, number("songCount", 20), number("songOffset", 0)),
                    "album": slice(albums, number("albumCount", 20), number("albumOffset", 0))}),
            )
        }
        "getAlbumList2" => ok(
            "albumList2",
            json!({"album": slice(fake.albums(), number("size", 10), number("offset", 0))}),
        ),
        "getArtists" => ok(
            "artists",
            json!({"index": [{"name": "B", "artist": [{"id": "ar-1", "name": "Band", "albumCount": 1}]}]}),
        ),
        "getArtist" => ok(
            "artist",
            json!({"id": "ar-1", "name": "Band", "album": fake.albums()}),
        ),
        "getSong" => match fake.songs.iter().find(|s| s.0 == get("id")) {
            Some(song) => ok("song", fake.song(song)),
            None => failed(70),
        },
        "stream" => match fake.songs.iter().find(|s| s.0 == get("id")) {
            Some(song) => (
                [(header::CONTENT_TYPE, "audio/mpeg")],
                format!(
                    "sound of {} {}",
                    song.0,
                    request.headers().contains_key(header::RANGE)
                ),
            )
                .into_response(),
            None => failed(70),
        },
        "getPlaylists" => ok("playlists", json!({"playlist": [{"id": "p1", "name": "Mine"}]})),
        _ => ok("done", json!(true)),
    }
}

async fn start(
    songs: &[(&'static str, &'static str, &'static str)],
    users: &[&'static str],
) -> (Arc<Fake>, String) {
    let fake = Arc::new(Fake {
        songs: songs.to_vec(),
        users: users.to_vec(),
        away: AtomicBool::new(false),
        log: Mutex::default(),
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("a port");
    let base = format!("http://{}", listener.local_addr().expect("an address"));
    let app = Router::new().fallback(answer).with_state(fake.clone());
    tokio::spawn(async move { axum::serve(listener, app).await });
    (fake, base)
}

struct Setup {
    cluster: Arc<Cluster>,
    app: Router,
    home: Arc<Fake>,
    attic: Arc<Fake>,
    config: Config,
    _folder: tempfile::TempDir,
}

/// Both have "Shared" (an album of one song); each has one album of its own.
async fn setup() -> Setup {
    let (home, a) = start(
        &[("h1", "Same", "Shared"), ("h2", "Alpha", "Aaa")],
        &["admin", "sam", "homeonly"],
    )
    .await;
    let (attic, b) = start(
        &[("t1", "Same", "Shared"), ("t2", "Beta", "Bbb")],
        &["admin", "sam"],
    )
    .await;
    let folder = tempfile::tempdir().expect("a folder");
    let server = |name: &str, base: String| Server {
        name: name.into(),
        base,
    };
    let config = Config {
        servers: vec![server("home", a), server("attic", b)],
        account: Some(("admin".into(), "secret".into())),
        port: 0,
        index_file: Some(folder.path().join("data/index.json")),
    };
    let cluster = Cluster::new(config.clone()).expect("a cluster");
    cluster.check_health().await;
    cluster.read_libraries().await;
    home.log.lock().clear();
    attic.log.lock().clear();
    Setup {
        app: crate::router(cluster.clone()),
        cluster,
        home,
        attic,
        config,
        _folder: folder,
    }
}

async fn call(app: &Router, request: Request) -> (StatusCode, String) {
    let response = tower::ServiceExt::oneshot(app.clone(), request)
        .await
        .expect("an answer");
    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), 1_000_000)
        .await
        .expect("a body");
    (status, String::from_utf8_lossy(&body).into_owned())
}

async fn get_text(app: &Router, target: &str) -> String {
    let request = Request::get(target).body(Body::empty()).expect("a request");
    call(app, request).await.1
}

async fn get_json(app: &Router, call: &str) -> Value {
    let mark = if call.contains('?') { '&' } else { '?' };
    let text = get_text(
        app,
        &format!("/rest/{call}{mark}u=sam&t=x&s=y&v=1.16.1&c=test&f=json"),
    )
    .await;
    serde_json::from_str::<Value>(&text).unwrap_or_else(|_| panic!("{text}"))["subsonic-response"].take()
}

fn ids(rows: &Value) -> Vec<&str> {
    rows.as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| r["id"].as_str())
        .collect()
}

#[tokio::test]
async fn two_libraries_are_one_and_a_shared_album_is_listed_once() {
    let s = setup().await;
    let list = get_json(&s.app, "getAlbumList2?type=alphabeticalByName&size=10").await;
    assert_eq!(
        ids(&list["albumList2"]["album"]),
        ["al-Aaa", "attic~al-Bbb", "al-Shared"]
    );

    let found = get_json(&s.app, "search3?query=a&songCount=10&albumCount=10").await;
    assert_eq!(ids(&found["searchResult3"]["song"]), ["h1", "h2", "attic~t2"]);

    let artists = get_json(&s.app, "getArtists").await;
    assert_eq!(ids(&artists["artists"]["index"][0]["artist"]), ["ar-1"]);
    let artist = get_json(&s.app, "getArtist?id=ar-1").await;
    assert_eq!(artist["artist"]["albumCount"], 3);
}

#[tokio::test]
async fn paging_gives_every_row_once() {
    let s = setup().await;
    let mut seen = Vec::new();
    for offset in 0..5 {
        let list = get_json(
            &s.app,
            &format!("getAlbumList2?type=alphabeticalByName&size=1&offset={offset}"),
        )
        .await;
        seen.extend(ids(&list["albumList2"]["album"]).iter().map(|i| i.to_string()));
    }
    assert_eq!(seen, ["al-Aaa", "attic~al-Bbb", "al-Shared"]);
    // An app may also jump back, or straight into the middle.
    let list = get_json(&s.app, "getAlbumList2?type=alphabeticalByName&size=2&offset=1").await;
    assert_eq!(ids(&list["albumList2"]["album"]), ["attic~al-Bbb", "al-Shared"]);

    let mut songs = Vec::new();
    for offset in 0..5 {
        let page = get_json(&s.app, &format!("search3?query=&songCount=1&songOffset={offset}")).await;
        songs.extend(ids(&page["searchResult3"]["song"]).iter().map(|i| i.to_string()));
    }
    assert_eq!(songs, ["h1", "h2", "attic~t2"]);
}

#[tokio::test]
async fn a_song_plays_from_its_server_and_from_the_copy_when_that_is_down() {
    let s = setup().await;
    assert!(
        get_text(&s.app, "/rest/stream?id=attic~t2&u=sam")
            .await
            .starts_with("sound of t2")
    );
    assert!(
        get_text(&s.app, "/rest/stream.view?id=h1&u=sam")
            .await
            .starts_with("sound of h1")
    );

    // Before the next health check notices, too.
    s.home.away.store(true, Ordering::Relaxed);
    assert!(
        get_text(&s.app, "/rest/stream?id=h1&u=sam")
            .await
            .starts_with("sound of t1")
    );
    s.cluster.check_health().await;
    assert_eq!(s.cluster.live(), [1]);
    assert!(
        get_text(&s.app, "/rest/stream?id=h1&u=sam")
            .await
            .starts_with("sound of t1")
    );

    // The song the app saved under home's id is still found; what only home has is missing.
    assert_eq!(get_json(&s.app, "getSong?id=h1").await["song"]["id"], "attic~t1");
    assert_eq!(get_json(&s.app, "getSong?id=h2").await["status"], "failed");
    let list = get_json(&s.app, "getAlbumList2?type=alphabeticalByName").await;
    assert_eq!(
        ids(&list["albumList2"]["album"]),
        ["attic~al-Bbb", "attic~al-Shared"]
    );

    s.home.away.store(false, Ordering::Relaxed);
    s.cluster.check_health().await;
    assert_eq!(s.cluster.live(), [0, 1]);
}

#[tokio::test]
async fn a_restart_while_a_server_is_down_still_knows_its_songs() {
    let s = setup().await;
    s.home.away.store(true, Ordering::Relaxed);
    let again = Cluster::new(s.config.clone()).expect("a cluster");
    again.check_health().await;
    again.read_libraries().await;
    let app = crate::router(again);
    assert!(
        get_text(&app, "/rest/stream?id=h1&u=sam")
            .await
            .starts_with("sound of t1")
    );
}

#[tokio::test]
async fn a_server_that_was_never_there_does_not_stop_the_others() {
    let s = setup().await;
    let mut config = s.config.clone();
    config.servers[1].base = "http://127.0.0.1:1".into();
    let cluster = Cluster::new(config).expect("a cluster");
    let app = crate::router(cluster.clone());
    let list = get_json(&app, "getAlbumList2?type=alphabeticalByName").await;
    assert_eq!(list["status"], "ok");
    assert_eq!(cluster.live(), [0]);
}

#[tokio::test]
async fn hearts_go_everywhere_and_a_play_counts_once() {
    let s = setup().await;
    assert_eq!(get_json(&s.app, "star?id=h1").await["status"], "ok");
    assert_eq!(*s.home.log.lock(), ["star h1"]);
    assert_eq!(*s.attic.log.lock(), ["star t1"]);
    s.home.log.lock().clear();
    s.attic.log.lock().clear();
    assert_eq!(
        get_json(&s.app, "scrobble?id=h1&submission=true").await["status"],
        "ok"
    );
    assert_eq!(*s.home.log.lock(), ["scrobble h1"]);
    assert!(s.attic.log.lock().is_empty());
}

#[tokio::test]
async fn a_playlist_takes_its_own_servers_copy_or_nothing() {
    let s = setup().await;
    let made = get_json(&s.app, "createPlaylist?name=x&songId=attic~t1&songId=attic~t2").await;
    assert_eq!(made["status"], "ok");
    assert!(s.home.log.lock().is_empty(), "only attic has both");
    let refused = get_json(&s.app, "updatePlaylist?playlistId=p1&songIdToAdd=attic~t2").await;
    assert_eq!(refused["status"], "failed");
    assert!(s.home.log.lock().is_empty());
    let added = get_json(&s.app, "updatePlaylist?playlistId=p1&songIdToAdd=attic~t1").await;
    assert_eq!(added["status"], "ok");

    let lists = get_json(&s.app, "getPlaylists").await;
    assert_eq!(ids(&lists["playlists"]["playlist"]), ["p1", "attic~p1"]);
    assert_eq!(lists["playlists"]["playlist"][1]["name"], "Mine (attic)");
}

#[tokio::test]
async fn a_sign_in_counts_only_where_it_is_known() {
    let s = setup().await;
    let nobody = get_text(&s.app, "/rest/getAlbumList2?type=newest&u=stranger&f=json").await;
    assert!(nobody.contains("\"code\":40"), "{nobody}");
    let one = get_text(
        &s.app,
        "/rest/getAlbumList2?type=alphabeticalByName&u=homeonly&f=json",
    )
    .await;
    assert!(one.contains("al-Aaa") && !one.contains("Bbb"), "{one}");
    let song = get_text(&s.app, "/rest/stream?id=attic~t2&u=homeonly").await;
    assert!(!song.contains("sound"), "{song}");
}

#[tokio::test]
async fn a_wrong_password_is_told_even_for_someone_just_seen() {
    let s = setup().await;
    get_json(&s.app, "getAlbumList2?type=newest").await;
    for call in [
        "ping?p=wrong",
        "getAlbumList2?type=newest&p=wrong",
        "getAlbumList2?type=random&p=wrong",
        "search3?query=&p=wrong",
        "search3?query=a&p=wrong",
    ] {
        assert_eq!(get_json(&s.app, call).await["error"]["code"], 40, "{call}");
    }
}

#[tokio::test]
async fn a_library_is_read_as_soon_as_its_server_is_there() {
    let s = setup().await;
    s.attic.away.store(true, Ordering::Relaxed);
    let config = Config {
        index_file: None,
        ..s.config.clone()
    };
    let cluster = Cluster::new(config).expect("a cluster");
    let watch = tokio::spawn(cluster.clone().watch());
    while cluster.is_up(1) || cluster.song_counts()[0].is_none() {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    s.attic.away.store(false, Ordering::Relaxed);
    let read = async {
        while cluster.song_counts()[1].is_none() {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    };
    let in_time = tokio::time::timeout(std::time::Duration::from_secs(10), read).await;
    watch.abort();
    assert!(in_time.is_ok());
}

#[tokio::test]
async fn xml_is_the_default() {
    let s = setup().await;
    let text = get_text(&s.app, "/rest/getAlbumList2?type=alphabeticalByName&u=sam").await;
    assert!(
        text.contains("<subsonic-response") && text.contains(r#"<album id="attic~al-Bbb""#),
        "{text}"
    );
}

#[tokio::test]
async fn pages_are_the_main_servers_and_health_says_who_is_there() {
    let s = setup().await;
    assert_eq!(get_text(&s.app, "/admin").await, "page /admin");
    assert!(get_text(&s.app, "/cluster/health").await.contains("\"up\":2"));
    s.home.away.store(true, Ordering::Relaxed);
    s.attic.away.store(true, Ordering::Relaxed);
    s.cluster.check_health().await;
    let request = Request::get("/cluster/health")
        .body(Body::empty())
        .expect("a request");
    assert_eq!(call(&s.app, request).await.0, StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn the_status_page_needs_the_clusters_account() {
    let s = setup().await;
    let ask = |auth: Option<String>| {
        let mut request = Request::get("/cluster");
        if let Some(auth) = auth {
            request = request.header(header::AUTHORIZATION, auth);
        }
        request.body(Body::empty()).expect("a request")
    };
    assert_eq!(call(&s.app, ask(None)).await.0, StatusCode::UNAUTHORIZED);
    let wrong = "Basic YWRtaW46d3Jvbmc=".to_string();
    assert_eq!(call(&s.app, ask(Some(wrong))).await.0, StatusCode::UNAUTHORIZED);
    let (status, page) = call(&s.app, ask(s.cluster.account_header())).await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains("home (main)") && page.contains("up"), "{page}");
}
