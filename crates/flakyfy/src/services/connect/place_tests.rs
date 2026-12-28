//! Connect places in their file, on real time: what survives a restart, which write wins,
//! pruning, and the deletes that come with an account or a device.

use std::path::Path;
use std::sync::Arc;

use super::hub::{ConnectHub, ConnectSession, plan_transfer, wall_clock};
use super::place::{FilePlaceStore, PLACE_MAX_AGE_MS, PlaceOp, PlaceStore, StoredPlace};
use super::types::{DeviceCapabilities, NowPlayingTrack, QueueTrackSummary, RepeatMode, TrackKind};

fn track(id: &str) -> NowPlayingTrack {
    NowPlayingTrack {
        track_id: Some(id.to_string()),
        title: format!("Song {id}"),
        artist: "Artist".into(),
        album: "Album".into(),
        cover_art_id: None,
        duration_ms: 240_000,
        kind: TrackKind::Library,
        playable_remotely: true,
        station_id: None,
        station_uuid: None,
        station_name: None,
    }
}

fn place(base: &str, saved_ms: i64, played_ms: i64, position_ms: u64) -> StoredPlace {
    StoredPlace {
        base_device_id: base.into(),
        name: format!("{base} name"),
        platform: "android".into(),
        session: played_ms,
        played_ms,
        saved_ms,
        position_ms,
        current: track("a"),
        queue_track_ids: vec!["a".into(), "b".into(), "c".into()],
        queue_window_offset: 0,
        local_track_offsets: Vec::new(),
        queue_count: 3,
        queue_tracks: Vec::new(),
        queue_index: Some(0),
        shuffle: false,
        repeat: RepeatMode::Off,
        radio_seed_id: None,
        list_serial: None,
    }
}

fn put(user: &str, place: StoredPlace) -> PlaceOp {
    PlaceOp::Put {
        username: user.into(),
        place,
    }
}

fn everything() -> DeviceCapabilities {
    DeviceCapabilities {
        can_receive_playback: true,
        can_control_volume: true,
        can_play_outside: true,
        can_play_radio: true,
        autoplay_restricted: false,
    }
}

const FILE: &str = "connect-places.json";

fn writer(dir: &Path) -> Arc<FilePlaceStore> {
    Arc::new(FilePlaceStore::new(dir.join(FILE)))
}

async fn bases(store: &FilePlaceStore, user: &str) -> Vec<String> {
    let mut bases: Vec<String> = store
        .read(user)
        .await
        .expect("reads")
        .into_iter()
        .map(|p| p.base_device_id)
        .collect();
    bases.sort();
    bases
}

fn session(device: &str) -> ConnectSession {
    ConnectSession {
        username: "sam".into(),
        device_id: device.into(),
        base_device_id: device.into(),
        api_key_id: None,
    }
}

#[tokio::test]
async fn place_survives_restart_with_long_queue() {
    let dir = tempfile::tempdir().expect("a folder");
    let mut long = place("laptop", 10, 10, 61_000);
    long.queue_track_ids = (100..500).map(|i| format!("tr_{i}")).collect();
    long.queue_window_offset = 100;
    long.queue_index = Some(300);
    long.queue_count = 1_000;
    long.current = track("tr_300");
    long.local_track_offsets = vec![0, 250];
    long.queue_tracks = vec![QueueTrackSummary {
        index: 301,
        track_id: Some("tr_301".into()),
        title: "Next".into(),
        artist: "Artist".into(),
        album: "Album".into(),
        cover_art_id: None,
        duration_ms: 200_000,
        kind: TrackKind::Library,
        playable_remotely: true,
    }];
    long.shuffle = true;
    long.repeat = RepeatMode::All;
    long.radio_seed_id = Some("seed".into());
    long.list_serial = Some(77);
    {
        let store = writer(dir.path());
        store.apply(put("sam", long.clone()));
        store.close().await;
    }
    let store = writer(dir.path());
    let rows = store.read("sam").await.expect("reads");
    assert_eq!(rows, vec![long]);
    let plan = plan_transfer(&rows[0].report(), &everything(), 0, 0, true, "Laptop").expect("plans");
    assert_eq!(plan.skipped_local_count, 2);
    assert_eq!(plan.action["queueTrackIds"].as_array().map(Vec::len), Some(398));
    assert_eq!(plan.action["startIndex"], 199);
    assert_eq!(plan.action["queueTrackIds"][199], "tr_300");
    assert_eq!(plan.action["positionMs"], 61_000);
    store.close().await;
}

#[tokio::test]
async fn older_place_never_overwrites_newer() {
    let dir = tempfile::tempdir().expect("a folder");
    let store = writer(dir.path());
    store.apply(put("sam", place("pc", 20, 20, 20_000)));
    store.apply(put("sam", place("pc", 10, 10, 10_000)));
    store.apply(PlaceOp::Position {
        username: "sam".into(),
        base_device_id: "pc".into(),
        track_id: Some("a".into()),
        position_ms: 5_000,
        saved_ms: 5,
        played_ms: 5,
    });
    let rows = store.read("sam").await.expect("reads");
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0].saved_ms, rows[0].position_ms), (20, 20_000));
    store.apply(PlaceOp::Position {
        username: "sam".into(),
        base_device_id: "pc".into(),
        track_id: Some("a".into()),
        position_ms: 30_000,
        saved_ms: 30,
        played_ms: 30,
    });
    let rows = store.read("sam").await.expect("reads");
    assert_eq!(
        (rows[0].saved_ms, rows[0].played_ms, rows[0].position_ms),
        (30, 30, 30_000)
    );
    store.close().await;
}

#[tokio::test]
async fn ops_apply_in_hub_order() {
    let dir = tempfile::tempdir().expect("a folder");
    let store = writer(dir.path());
    store.apply(put("sam", place("laptop", 10, 10, 1_000)));
    store.apply(PlaceOp::Delete {
        username: "sam".into(),
        base_device_id: "laptop".into(),
    });
    store.apply(put("sam", place("phone", 11, 11, 2_000)));
    store.apply(PlaceOp::Position {
        username: "sam".into(),
        base_device_id: "phone".into(),
        track_id: Some("a".into()),
        position_ms: 12_000,
        saved_ms: 12,
        played_ms: 12,
    });
    let rows = store.read("sam").await.expect("reads");
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].base_device_id, "phone");
    assert_eq!(rows[0].position_ms, 12_000);
    store.apply(put("sam", place("laptop", 5, 5, 500)));
    assert_eq!(bases(&store, "sam").await, ["laptop", "phone"]);
    store.close().await;
}

#[tokio::test]
async fn read_after_delete_never_returns_it() {
    let dir = tempfile::tempdir().expect("a folder");
    let store = writer(dir.path());
    let hub = ConnectHub::with_places(512, store.clone(), wall_clock());
    let before = chrono::Utc::now().timestamp_millis() - 1_000;
    store.apply(put("sam", place("laptop", before, before, 9_000)));
    let raced = hub.read_places("sam").await;
    hub.revoke_device("sam", "laptop");
    let _phone = hub.open_with(&session("phone"), "Phone", raced).expect("opens");
    let listed = hub.devices("sam");
    let places = listed["places"].as_array().expect("places");
    assert!(
        places.iter().all(|p| p["baseDeviceId"] != "laptop"),
        "a read that raced the delete never brings it back: {places:?}"
    );
    assert!(store.read("sam").await.expect("reads").is_empty());
    hub.close_places().await;
}

#[tokio::test]
async fn prune_keeps_8_per_person_and_never_touches_another() {
    let dir = tempfile::tempdir().expect("a folder");
    let store = writer(dir.path());
    for n in 1..=9i64 {
        store.apply(put("sam", place(&format!("d{n}"), n, n, 0)));
    }
    for n in 1..=2i64 {
        store.apply(put("alex", place(&format!("a{n}"), n, n, 0)));
    }
    let sam = bases(&store, "sam").await;
    assert_eq!(sam.len(), 8);
    assert!(!sam.contains(&"d1".to_string()), "the oldest played goes");
    assert_eq!(bases(&store, "alex").await, ["a1", "a2"]);
    let late = PLACE_MAX_AGE_MS + 10_000;
    store.apply(put("sam", place("fresh", late, late, 0)));
    assert_eq!(
        bases(&store, "sam").await,
        ["fresh"],
        "places not played in 30 days go"
    );
    assert_eq!(bases(&store, "alex").await, ["a1", "a2"]);
    store.close().await;
}

#[tokio::test]
async fn purge_user_deletes_places() {
    let dir = tempfile::tempdir().expect("a folder");
    let store = writer(dir.path());
    let hub = ConnectHub::with_places(512, store.clone(), wall_clock());
    let before = chrono::Utc::now().timestamp_millis() - 1_000;
    store.apply(put("sam", place("pc", before, before, 0)));
    store.apply(put("alex", place("pc", before, before, 0)));
    let raced = hub.read_places("sam").await;
    hub.purge_user("Sam");
    assert!(store.read("sam").await.expect("reads").is_empty());
    assert_eq!(bases(&store, "alex").await, ["pc"]);
    let _phone = hub.open_with(&session("phone"), "Phone", raced).expect("opens");
    let listed = hub.devices("sam");
    assert_eq!(
        listed["places"].as_array().map(Vec::len),
        Some(0),
        "a read that raced the purge never brings a place back: {listed}"
    );
    hub.close_places().await;
}

#[tokio::test]
async fn revoke_device_without_a_stream_deletes_its_place() {
    let dir = tempfile::tempdir().expect("a folder");
    let store = writer(dir.path());
    let hub = ConnectHub::with_places(512, store.clone(), wall_clock());
    store.apply(put("sam", place("laptop", 10, 10, 0)));
    assert_eq!(bases(&store, "sam").await, ["laptop"]);
    hub.revoke_device("Sam", "laptop");
    assert!(store.read("sam").await.expect("reads").is_empty());
    hub.close_places().await;
}

#[tokio::test]
async fn a_closed_store_has_written_and_takes_nothing_more() {
    let dir = tempfile::tempdir().expect("a folder");
    let store = writer(dir.path());
    store.apply(put("sam", place("pc", 1, 1, 0)));
    store.close().await;
    store.apply(put("sam", place("phone", 2, 2, 0)));
    assert!(store.read("sam").await.is_err());
    assert_eq!(bases(&writer(dir.path()), "sam").await, ["pc"]);
}

#[tokio::test]
async fn an_unreadable_file_is_set_aside_and_the_store_starts_empty() {
    let dir = tempfile::tempdir().expect("a folder");
    std::fs::write(dir.path().join(FILE), "not json").expect("writes");
    let store = writer(dir.path());
    assert!(store.read("sam").await.expect("reads").is_empty());
    store.apply(put("sam", place("pc", 1, 1, 0)));
    store.close().await;
    assert_eq!(bases(&writer(dir.path()), "sam").await, ["pc"]);
}
