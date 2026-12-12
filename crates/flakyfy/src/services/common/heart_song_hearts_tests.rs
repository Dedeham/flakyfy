//! A hearted song that is only on its way is saved from the star until its chain ends, and a
//! restart queues it again once.

use flakyfy_core::settings::{AppSettings, DownloadSource, SubsonicSettings};

use super::*;
use crate::services::common::test_fakes::{FakeDownloads, FakeLidarr, until};

fn coordinator_over(lidarr: Arc<FakeLidarr>) -> Arc<HeartAcquisitionCoordinator> {
    let settings = Arc::new(SettingsStore::for_tests(AppSettings {
        subsonic: SubsonicSettings {
            download_source: DownloadSource::Lidarr,
            ..Default::default()
        },
        ..Default::default()
    }));
    HeartAcquisitionCoordinator::new(
        settings,
        Arc::new(TrackAcquisitionQueue::new()),
        Arc::new(FakeDownloads::default()),
        lidarr,
        HeartCoordinatorExtras::default(),
    )
}

/// What a restart would read now: each saved song heart's person and song.
fn saved(path: &std::path::Path) -> Vec<(String, String)> {
    AlbumHeartStore::new(Some(path.to_path_buf()))
        .records()
        .into_iter()
        .map(|heart| (heart.user, heart.album_id))
        .collect()
}

/// A coordinator that started over the song hearts in `path`, as a restart does.
fn after_restart(path: &std::path::Path, lidarr: Arc<FakeLidarr>) -> Arc<HeartAcquisitionCoordinator> {
    let coordinator = coordinator_over(lidarr);
    coordinator.use_song_hearts(Arc::new(AlbumHeartStore::new(Some(path.to_path_buf()))));
    coordinator
}

#[tokio::test]
async fn a_queued_song_heart_is_saved_while_its_chain_runs_and_ends_with_it() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let path = dir.path().join("song-hearts.json");
    let during: Arc<Mutex<Vec<Vec<(String, String)>>>> = Arc::default();
    let (file, seen) = (path.clone(), during.clone());
    let lidarr = Arc::new(FakeLidarr::default().tracks(move |_, _, _| {
        seen.lock().push(saved(&file));
        Ok(true)
    }));
    let coordinator = after_restart(&path, lidarr.clone());

    coordinator.queue_song_heart(
        "soulseek",
        "song-1",
        "ext-soulseek-song-1",
        "brandon",
        AcquisitionTarget::Shared,
        None,
    );

    until(|| saved(&path).is_empty() && !lidarr.track_calls.lock().is_empty()).await;
    assert_eq!(
        *during.lock(),
        [vec![("brandon".to_string(), "song-1".to_string())]]
    );
}

#[tokio::test]
async fn a_saved_song_heart_is_queued_again_once_after_a_restart() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let path = dir.path().join("song-hearts.json");
    let mut heart = AlbumHeart::new("brandon", "soulseek", "song-1");
    heart.item_id = "ext-soulseek-song-1".to_string();
    AlbumHeartStore::new(Some(path.clone())).add(heart);
    let lidarr = Arc::new(FakeLidarr::default().tracks(|_, _, _| Ok(true)));
    let coordinator = after_restart(&path, lidarr.clone());

    coordinator.start_song_hearts(StartPhase::Owners);
    coordinator.start_song_hearts(StartPhase::Owners);
    until(|| saved(&path).is_empty()).await;

    assert_eq!(lidarr.track_calls.lock().len(), 1, "one chain for one heart");
}

#[tokio::test]
async fn a_song_heart_taken_back_is_no_longer_saved_and_is_not_queued_after_a_restart() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let path = dir.path().join("song-hearts.json");
    AlbumHeartStore::new(Some(path.clone())).add(AlbumHeart::new("brandon", "soulseek", "song-1"));
    let lidarr = Arc::new(FakeLidarr::default().tracks(|_, _, _| Ok(true)));
    let coordinator = after_restart(&path, lidarr.clone());

    coordinator.forget_song_heart("soulseek", "song-1", "Brandon");
    assert!(saved(&path).is_empty());
    let restarted = after_restart(&path, lidarr.clone());
    restarted.start_song_hearts(StartPhase::Owners);

    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert!(lidarr.track_calls.lock().is_empty());
}

#[tokio::test]
async fn a_corrupt_song_hearts_file_starts_empty() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let path = dir.path().join("song-hearts.json");
    std::fs::write(&path, "{ not json").expect("a corrupt file");
    let lidarr = Arc::new(FakeLidarr::default().tracks(|_, _, _| Ok(true)));
    let coordinator = after_restart(&path, lidarr.clone());

    coordinator.start_song_hearts(StartPhase::Owners);

    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert!(lidarr.track_calls.lock().is_empty());
    assert!(saved(&path).is_empty());
}
