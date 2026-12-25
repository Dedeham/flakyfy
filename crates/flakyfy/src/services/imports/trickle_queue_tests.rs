//! The trickle queue, and its file's round trip.

use std::sync::Arc;

use super::*;

const FIXTURE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../docs/rust-migration/fixtures/state/imports-trickle.json"
);

pub(crate) fn song(key: &str) -> ImportTrack {
    ImportTrack {
        key: key.into(),
        title: format!("Song {key}"),
        artist: "Artist".into(),
        seconds: Some(200),
        ..Default::default()
    }
}

pub(crate) fn start() -> DateTime<Utc> {
    DateTime::parse_from_rfc3339("2026-10-04T12:00:00Z")
        .expect("a date")
        .with_timezone(&Utc)
}

/// A clock the test moves along.
pub(crate) fn moving_clock() -> (Arc<Mutex<DateTime<Utc>>>, Clock) {
    let now = Arc::new(Mutex::new(start()));
    let read = now.clone();
    (now, Clock::new(move || *read.lock()))
}

#[test]
fn the_fixture_round_trips_byte_for_byte() {
    let text = std::fs::read_to_string(FIXTURE).expect("the fixture is in the repo");
    let file: TrickleFile = serde_json::from_str(&text).expect("the fixture reads");
    assert_eq!(file.paused, ["anh"]);
    assert_eq!(flakyfy_core::json::to_string(&file), text.trim_end_matches('\n'));
}

/// A job running when Flakyfy stopped is queued again on load.
#[test]
fn a_running_job_is_queued_again_on_load() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let path = dir.path().join("imports-trickle.json");
    let mut file: TrickleFile =
        serde_json::from_str(&std::fs::read_to_string(FIXTURE).expect("the fixture")).expect("reads");
    file.jobs[0].state = import_track_states::DOWNLOADING.to_string();
    assert!(save(&path, &file));
    let loaded = load(&path);
    assert_eq!(loaded.jobs[0].state, import_track_states::QUEUED);
    assert_eq!(
        loaded.jobs[0].detail.as_deref(),
        Some("Flakyfy restarted while this was running; it goes again.")
    );
    assert_eq!(loaded.jobs[1], file.jobs[1]);
}

#[test]
fn the_queue_writes_its_file_as_it_read_it() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let path = dir.path().join("imports-trickle.json");
    std::fs::copy(FIXTURE, &path).expect("copied");
    let queue = TrickleQueue::new(Some(path.clone()));
    // A change that changes nothing still writes the file whole.
    queue.set_paused("someone", true);
    queue.set_paused("someone", false);
    let text = std::fs::read_to_string(FIXTURE).expect("the fixture");
    assert_eq!(
        std::fs::read_to_string(&path).expect("written"),
        text.trim_end_matches('\n')
    );
}

#[test]
fn a_song_is_queued_once_per_person_however_many_lists_hold_it() {
    let queue = TrickleQueue::default();
    assert_eq!(queue.add("alice", &[song("a"), song("b"), song("a")]), 2);
    assert_eq!(queue.add("alice", &[song("a")]), 0);
    assert_eq!(queue.add("bob", &[song("a")]), 1);
    assert_eq!(queue.snapshot(None).len(), 3);
}

#[test]
fn a_not_found_song_is_tried_again_after_two_weeks_a_skipped_one_is_not() {
    let (now, clock) = moving_clock();
    let queue = TrickleQueue::default();
    queue.set_clock(clock);
    queue.add("alice", &[song("a"), song("b")]);
    queue.update("alice", "a", |job| {
        job.state = import_track_states::NOT_FOUND.into()
    });
    assert_eq!(queue.skip("alice", &["b"]), 1);
    *now.lock() += TimeDelta::days(13);
    assert_eq!(queue.add("alice", &[song("a"), song("b")]), 0);
    *now.lock() += TimeDelta::days(2);
    assert_eq!(queue.add("alice", &[song("a"), song("b")]), 1);
    assert_eq!(
        queue.get("alice", "a").expect("a").state,
        import_track_states::QUEUED
    );
    assert_eq!(
        queue.get("alice", "b").expect("b").state,
        import_track_states::SKIPPED
    );
    assert_eq!(queue.retry("alice", &["b"]), 1);
}

#[test]
fn people_take_turns_and_a_paused_person_is_passed_over() {
    let (now, clock) = moving_clock();
    let queue = TrickleQueue::default();
    queue.set_clock(clock);
    queue.add("alice", &[song("a1"), song("a2"), song("a3")]);
    *now.lock() += TimeDelta::seconds(1);
    queue.add("bob", &[song("b1")]);

    let next = || {
        *now.lock() += TimeDelta::minutes(1);
        let job = queue.take_next().expect("a job");
        queue.update(&job.owner, &job.key, |j| {
            j.state = import_track_states::DONE.into()
        });
        job.key
    };
    assert_eq!(next(), "a1");
    assert_eq!(next(), "b1");
    assert_eq!(next(), "a2");

    queue.set_paused("alice", true);
    assert!(queue.take_next().is_none());
    queue.set_paused("alice", false);
    assert_eq!(next(), "a3");
}

#[test]
fn a_restart_keeps_the_queue_and_the_pause_and_a_running_song_goes_again() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let path = dir.path().join("imports-trickle.json");
    let queue = TrickleQueue::new(Some(path.clone()));
    queue.add("alice", &[song("a"), song("b")]);
    queue.set_paused("bob", true);
    assert_eq!(
        queue.take_next().expect("a job").state,
        import_track_states::DOWNLOADING
    );

    let again = TrickleQueue::new(Some(path));
    assert!(
        again
            .snapshot(None)
            .iter()
            .all(|job| job.state == import_track_states::QUEUED)
    );
    assert!(again.is_paused("bob"));
    assert!(again.last_start_utc().is_some());
}

#[test]
fn a_song_put_back_gives_its_turn_back_and_waits_behind_the_others() {
    let (now, clock) = moving_clock();
    let queue = TrickleQueue::default();
    queue.set_clock(clock);
    queue.add("alice", &[song("a"), song("b"), song("c")]);
    // A real fetch first, so the slot given back is a real one.
    assert_eq!(queue.take_next().expect("a song").key, "a");
    assert!(queue.begin_attempt("alice", "a"));
    queue.update("alice", "a", |job| {
        job.state = import_track_states::DONE.to_string()
    });
    let before = queue.last_start_utc();
    assert!(before.is_some());
    *now.lock() += TimeDelta::seconds(1);
    assert_eq!(queue.take_next().expect("a song").key, "b");
    *now.lock() += TimeDelta::seconds(1);
    queue.put_back("alice", "b", "Waiting for MusicBrainz to answer", true);
    assert_eq!(
        queue.last_start_utc(),
        before,
        "the slot is given back, not erased"
    );
    let job = queue.get("alice", "b").expect("the job");
    assert_eq!(job.state, import_track_states::QUEUED);
    assert_eq!(job.attempts, 0);
    assert_eq!(job.detail.as_deref(), Some("Waiting for MusicBrainz to answer"));
    assert_eq!(
        queue.take_next().expect("the next").key,
        "c",
        "it waits behind the others"
    );
}

#[test]
fn a_song_put_back_after_its_attempt_began_goes_back_on_the_queue() {
    let (now, clock) = moving_clock();
    let queue = TrickleQueue::default();
    queue.set_clock(clock);
    queue.add("alice", &[song("a")]);
    queue.take_next().expect("a song");
    let slot = queue.last_start_utc();
    *now.lock() += TimeDelta::seconds(1);
    assert!(queue.begin_attempt("alice", "a"));
    queue.put_back("alice", "a", "Waiting for MusicBrainz to answer", true);
    let job = queue.get("alice", "a").expect("the job");
    assert_eq!(job.state, import_track_states::QUEUED);
    assert_eq!(job.detail.as_deref(), Some("Waiting for MusicBrainz to answer"));
    assert_eq!(job.attempts, 0, "a wait is no attempt");
    assert_eq!(
        queue.last_start_utc(),
        slot,
        "the chain ran, so its turn stays used"
    );
}

#[test]
fn canceling_takes_back_only_what_has_not_run() {
    let queue = TrickleQueue::default();
    queue.add("alice", &[song("a"), song("b"), song("c")]);
    queue.take_next();
    queue.begin_attempt("alice", "a");
    assert_eq!(queue.cancel_queued("alice", Some(&["b".to_string()])), 1);
    assert_eq!(queue.cancel_queued("alice", None), 1);
    assert_eq!(queue.snapshot(Some("alice")).len(), 1);
}

#[test]
fn only_the_song_just_taken_is_put_back_and_one_that_keeps_its_turn_stays_paced() {
    let (now, clock) = moving_clock();
    let queue = TrickleQueue::default();
    queue.set_clock(clock);
    queue.add("alice", &[song("a"), song("b")]);
    let taken = queue.take_next().expect("a song");
    let slot = queue.last_start_utc();
    *now.lock() += TimeDelta::seconds(1);
    queue.put_back("alice", "b", "Never taken", true);
    assert_eq!(
        queue.get("alice", "b").expect("b").detail,
        None,
        "a song that was not taken is left as it is"
    );
    queue.put_back("alice", &taken.key, "Waiting to read your library", false);
    assert_eq!(queue.last_start_utc(), slot, "its turn stays used");
    assert_eq!(
        queue.get("alice", &taken.key).expect("a").state,
        import_track_states::QUEUED
    );
    queue.put_back("alice", &taken.key, "Again", true);
    assert_eq!(
        queue.get("alice", &taken.key).expect("a").detail.as_deref(),
        Some("Waiting to read your library"),
        "a second put-back does nothing"
    );
}

#[test]
fn songs_a_filter_holds_wait_and_an_attempt_counts_once_begun() {
    let queue = TrickleQueue::default();
    queue.add("alice", &[song("a"), song("b")]);
    let taken = queue.take_next_where(|job| job.key != "a").expect("a song");
    assert_eq!(taken.key, "b");
    assert_eq!(taken.attempts, 0, "taking a song is not an attempt");
    assert!(queue.begin_attempt("alice", "b"));
    assert_eq!(queue.get("alice", "b").expect("b").attempts, 1);
    assert!(queue.take_next_where(|job| job.key != "a").is_none());
    assert_eq!(
        queue.get("alice", "a").expect("a").state,
        import_track_states::QUEUED
    );
}

#[test]
fn canceling_takes_back_a_song_still_being_checked_with_its_turn() {
    let (now, clock) = moving_clock();
    let queue = TrickleQueue::default();
    queue.set_clock(clock);
    queue.add("alice", &[song("a"), song("b")]);
    queue.take_next().expect("a");
    assert!(queue.begin_attempt("alice", "a"));
    let a_start = queue.last_start_utc();
    *now.lock() += TimeDelta::seconds(1);
    assert_eq!(queue.take_next().expect("b").key, "b");
    assert_eq!(queue.cancel_queued("alice", None), 1);
    assert!(
        queue.get("alice", "b").is_none(),
        "taken back while it was checked"
    );
    assert_eq!(
        queue.get("alice", "a").expect("a").state,
        import_track_states::DOWNLOADING,
        "one that began runs to its end"
    );
    assert_eq!(queue.last_start_utc(), a_start, "its turn is given back");
    assert!(!queue.begin_attempt("alice", "b"), "nothing may start");
    queue.put_back("alice", "b", "Waiting for MusicBrainz to answer", true);
    assert!(
        queue.get("alice", "b").is_none(),
        "a put-back brings nothing back"
    );
}

#[test]
fn skipping_a_song_being_checked_keeps_it_from_starting() {
    let queue = TrickleQueue::default();
    queue.add("alice", &[song("a")]);
    queue.take_next().expect("a");
    assert_eq!(queue.skip("alice", &["a"]), 1);
    assert_eq!(
        queue.get("alice", "a").expect("a").state,
        import_track_states::SKIPPED
    );
    assert!(!queue.begin_attempt("alice", "a"));
    queue.put_back("alice", "a", "Waiting for MusicBrainz to answer", true);
    assert_eq!(
        queue.get("alice", "a").expect("a").state,
        import_track_states::SKIPPED,
        "it stays skipped"
    );
}

#[test]
fn words_go_on_queued_songs_only_and_open_songs_name_their_isrcs() {
    let queue = TrickleQueue::default();
    let mut coded = song("a");
    coded.isrc = Some("GBAAA9400010".into());
    queue.add("alice", &[coded, song("b")]);
    queue.take_next_where(|job| job.key == "b").expect("b");
    queue.set_queued_details(&[
        (
            "alice".into(),
            "a".into(),
            Some("Waiting for MusicBrainz to answer".into()),
        ),
        ("alice".into(), "b".into(), Some("Not for a running song".into())),
    ]);
    assert_eq!(
        queue.get("alice", "a").expect("a").detail.as_deref(),
        Some("Waiting for MusicBrainz to answer")
    );
    assert_eq!(queue.get("alice", "b").expect("b").detail, None);
    queue.set_queued_details(&[("alice".into(), "a".into(), None)]);
    assert_eq!(queue.get("alice", "a").expect("a").detail, None);
    assert_eq!(queue.open_isrcs(), HashSet::from(["GBAAA9400010".to_string()]));
}

#[test]
fn skipping_the_song_being_checked_gives_its_turn_back() {
    let (now, clock) = moving_clock();
    let queue = TrickleQueue::default();
    queue.set_clock(clock);
    queue.add("alice", &[song("a"), song("b")]);
    assert_eq!(queue.take_next().expect("a").key, "a");
    assert!(queue.begin_attempt("alice", "a"));
    let a_start = queue.last_start_utc();
    *now.lock() += TimeDelta::seconds(1);
    assert_eq!(queue.take_next().expect("b").key, "b");
    assert_eq!(queue.skip("alice", &["b"]), 1);
    assert_eq!(queue.last_start_utc(), a_start, "its turn is given back");
}

#[test]
fn a_song_that_ended_its_check_is_left_alone_by_cancel_and_skip() {
    let queue = TrickleQueue::default();
    queue.add("alice", &[song("a")]);
    queue.take_next().expect("a");
    queue.end_check("alice", "a");
    queue.update("alice", "a", |job| {
        job.state = import_track_states::DONE.to_string()
    });
    assert_eq!(queue.cancel_queued("alice", None), 0);
    assert_eq!(queue.skip("alice", &["a"]), 0);
    assert_eq!(
        queue.get("alice", "a").expect("a").state,
        import_track_states::DONE
    );
}

#[test]
fn checking_words_go_only_on_a_song_still_running() {
    let queue = TrickleQueue::default();
    queue.add("alice", &[song("a")]);
    queue.take_next().expect("a");
    queue.say_while_running("alice", "a", "Checking against the music database");
    assert_eq!(
        queue.get("alice", "a").expect("a").detail.as_deref(),
        Some("Checking against the music database")
    );
    assert_eq!(queue.skip("alice", &["a"]), 1);
    queue.say_while_running("alice", "a", "Checking against the music database");
    assert_eq!(
        queue.get("alice", "a").expect("a").detail.as_deref(),
        Some("Skipped"),
        "a skipped song keeps its own words"
    );
}

#[test]
fn a_song_whose_check_failed_is_left_alone_by_cancel_and_skip() {
    let queue = TrickleQueue::default();
    queue.add("alice", &[song("a")]);
    queue.take_next().expect("a");
    let slot = queue.last_start_utc();
    queue.update("alice", "a", |job| {
        job.state = import_track_states::NOT_FOUND.to_string()
    });
    assert_eq!(queue.cancel_queued("alice", None), 0);
    assert_eq!(queue.skip("alice", &["a"]), 0);
    assert_eq!(queue.last_start_utc(), slot, "its turn stays used");
    assert_eq!(
        queue.get("alice", "a").expect("a").state,
        import_track_states::NOT_FOUND
    );
}

#[test]
fn a_persons_imports_go_before_the_songs_queued_on_their_own_and_people_still_take_turns() {
    let (now, clock) = moving_clock();
    let queue = TrickleQueue::default();
    queue.set_clock(clock);
    queue.add_from("alice", &[song("auto1"), song("auto2")], Some("discover"));
    *now.lock() += TimeDelta::seconds(1);
    queue.add("alice", &[song("mine")]);
    *now.lock() += TimeDelta::seconds(1);
    queue.add("bob", &[song("b1")]);

    let next = || {
        *now.lock() += TimeDelta::minutes(1);
        let job = queue.take_next().expect("a job");
        queue.update(&job.owner, &job.key, |j| {
            j.state = import_track_states::DONE.into()
        });
        job.key
    };
    // Alice's import first though it was queued later, then Bob's turn, then her own.
    assert_eq!(next(), "mine");
    assert_eq!(next(), "b1");
    assert_eq!(next(), "auto1");
    assert_eq!(next(), "auto2");
}

#[test]
fn cancelling_an_origin_takes_back_only_its_queued_songs() {
    let queue = TrickleQueue::default();
    queue.add_from("alice", &[song("t1"), song("t2")], Some("taste:pop"));
    queue.add_from("alice", &[song("d1")], Some("discover"));
    queue.add("alice", &[song("mine")]);
    queue.add_from("bob", &[song("t1")], Some("taste:pop"));
    assert_eq!(queue.cancel_origin("alice", "taste:pop"), 2);
    let left: Vec<String> = queue
        .snapshot(Some("alice"))
        .into_iter()
        .map(|job| job.key)
        .collect();
    assert_eq!(left.len(), 2);
    assert!(left.contains(&"d1".to_string()) && left.contains(&"mine".to_string()));
    assert_eq!(queue.snapshot(Some("bob")).len(), 1);
}

#[tokio::test]
async fn songs_queued_on_their_own_stop_at_the_weekly_cap_until_the_week_turns() {
    let (now, clock) = moving_clock();
    let dir = tempfile::tempdir().expect("a temp dir");
    let path = dir.path().join("imports-trickle.json");
    let queue = TrickleQueue::new(Some(path.clone()));
    queue.set_clock(clock);
    let songs =
        |from: usize, to: usize| -> Vec<ImportTrack> { (from..to).map(|n| song(&format!("s{n}"))).collect() };
    assert_eq!(queue.queue_auto("Alice", songs(0, 3), "taste", 5).await, 3);
    assert_eq!(
        queue.get("alice", "s0").expect("s0").origin.as_deref(),
        Some("taste")
    );
    // Songs already queued are not counted again; only two more fit this week.
    assert_eq!(queue.queue_auto("alice", songs(0, 6), "taste", 5).await, 2);
    // Clearing songs frees no room: the count is kept apart from the jobs.
    assert_eq!(queue.cancel_origin("alice", "taste"), 5);
    assert_eq!(queue.queue_auto("alice", songs(10, 12), "taste", 5).await, 0);
    // Someone else has their own count, and imports are never capped.
    assert_eq!(queue.queue_auto("bob", songs(0, 2), "taste", 5).await, 2);
    assert_eq!(queue.add("alice", &songs(20, 30)), 10);
    // The count is kept across a restart.
    let again = TrickleQueue::new(Some(path));
    let (later, clock) = moving_clock();
    again.set_clock(clock);
    assert_eq!(again.queue_auto("alice", songs(10, 12), "taste", 5).await, 0);
    // A new ISO week (start() is a Sunday) starts the count again.
    *later.lock() += TimeDelta::days(1);
    *now.lock() += TimeDelta::days(1);
    assert_eq!(again.queue_auto("alice", songs(10, 20), "taste", 5).await, 5);
    assert_eq!(week_key(start()), "2026-W40");
}

#[test]
fn a_job_and_a_file_written_before_origins_read_as_imports() {
    let job: TrickleJob = serde_json::from_str(r#"{"Owner":"a","Key":"k","State":"queued"}"#).expect("reads");
    assert_eq!(job.origin, None);
    let file: TrickleFile = serde_json::from_str(r#"{"Jobs":[],"Paused":[]}"#).expect("reads");
    assert!(file.auto_weeks.is_empty());
    // An import's job writes no Origin, so the file stays as it was.
    assert!(!flakyfy_core::json::to_string(&job).contains("Origin"));
}

#[test]
fn a_song_queued_on_its_own_and_then_imported_is_the_persons_and_stays_queued() {
    let queue = TrickleQueue::default();
    queue.add_from("alice", &[song("t1"), song("t2")], Some("taste:pop"));
    // Already queued, so nothing new is queued, but t1 is now Alice's own import.
    assert_eq!(queue.add("alice", &[song("t1")]), 0);
    assert_eq!(queue.get("alice", "t1").expect("t1").origin, None);
    assert_eq!(queue.cancel_origin("alice", "taste:pop"), 1);
    assert!(queue.get("alice", "t1").is_some() && queue.get("alice", "t2").is_none());
}

#[tokio::test]
async fn songs_queued_on_their_own_never_take_over_an_import_and_a_cap_of_none_queues_nothing() {
    let queue = TrickleQueue::default();
    queue.add("alice", &[song("s1")]);
    // Only the song not imported already is queued, and counted.
    assert_eq!(
        queue
            .queue_auto("alice", vec![song("s1"), song("s2")], "taste:pop", 5)
            .await,
        1
    );
    assert_eq!(queue.get("alice", "s1").expect("s1").origin, None);
    assert_eq!(queue.cancel_origin("alice", "taste:pop"), 1);
    assert!(queue.get("alice", "s1").is_some() && queue.get("alice", "s2").is_none());
    for cap in [0, -1] {
        assert_eq!(
            queue.queue_auto("bob", vec![song("b1")], "taste:pop", cap).await,
            0
        );
    }
    assert!(queue.snapshot(Some("bob")).is_empty());
}
