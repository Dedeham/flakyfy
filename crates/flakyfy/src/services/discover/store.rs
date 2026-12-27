//! `discover-weekly.json` in the config folder: per account the current list, every song key ever
//! suggested (so a week never repeats an earlier one), when and how the last build went, and
//! whether a rebuild was asked for.

use std::collections::BTreeMap;
use std::path::PathBuf;

use chrono::{DateTime, Utc};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tracing::warn;

use crate::services::state_file;

/// The most song keys one account remembers: the oldest are forgotten past it.
pub const HISTORY_LIMIT: usize = 5000;

/// One song of a list, with what an outside song is made from.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Pick {
    pub key: String,
    pub artist: String,
    pub title: String,
    /// Which source suggested it: deezer, youtubeMusic, listenBrainz, lastFm.
    pub source: String,
    pub album: Option<String>,
    pub album_id: Option<String>,
    pub artist_id: Option<String>,
    pub cover_url: Option<String>,
    pub duration: Option<i32>,
    /// The catalog's explicit mark (Deezer's `explicit_content_lyrics`), none when not known.
    pub explicit_content: Option<i32>,
    /// The library song an earlier version downloaded for it. Only a song with this set is ever
    /// trashed. Never set now: the picks go into the cache.
    pub library_id: Option<String>,
    /// The album's release year and genre, when an age or genre setting looked them up.
    pub year: Option<i32>,
    pub genre: Option<String>,
}

/// One account's Discover Weekly.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AccountState {
    /// The week the list was made for (`week_index`), none before the first build.
    pub week: Option<i64>,
    pub built_utc: Option<DateTime<Utc>>,
    /// When the account was last found to have played too little for a list: looked at again a
    /// day later.
    pub waiting_since: Option<DateTime<Utc>>,
    /// Why the last build failed; cleared by a good one. The list stays as it was.
    pub last_error: Option<String>,
    pub list: Vec<Pick>,
    /// Every key ever suggested, oldest first.
    pub history: Vec<String>,
    /// A rebuild was asked for: made at the account's next refresh.
    pub due: bool,
    /// Songs per source in the last list.
    pub counts: BTreeMap<String, usize>,
    /// Last week's list, waiting for the trash step that follows the next build.
    pub previous: Vec<Pick>,
    pub previous_utc: Option<DateTime<Utc>>,
    /// Library ids of Discover Weekly downloads this account hearted or gave five stars, from its latest library walk.
    pub hearted: Vec<String>,
}

pub struct DiscoverStore {
    path: Option<PathBuf>,
    users: Mutex<BTreeMap<String, AccountState>>,
}

fn key(user: &str) -> String {
    user.trim().to_lowercase()
}

impl DiscoverStore {
    /// `path`: the file, or none to keep everything in memory only.
    pub fn new(path: Option<PathBuf>) -> Self {
        let users = path
            .as_ref()
            .and_then(|path| state_file::read_text(path).ok().flatten())
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        DiscoverStore {
            path,
            users: Mutex::new(users),
        }
    }

    pub fn get(&self, user: &str) -> AccountState {
        self.users.lock().get(&key(user)).cloned().unwrap_or_default()
    }

    pub fn users(&self) -> Vec<String> {
        self.users.lock().keys().cloned().collect()
    }

    /// Changes one account's state and saves, under the lock so a save never overwrites a newer one.
    pub fn update(&self, user: &str, change: impl FnOnce(&mut AccountState)) {
        let mut users = self.users.lock();
        change(users.entry(key(user)).or_default());
        let Some(path) = &self.path else { return };
        match serde_json::to_string_pretty(&*users) {
            Ok(json) => {
                if let Err(e) = state_file::save_atomic(path, &json) {
                    warn!("Discover Weekly could not be saved: {e}");
                }
            }
            Err(e) => warn!("Discover Weekly could not be saved: {e}"),
        }
    }

    /// Asks for a rebuild: made at the account's next refresh.
    pub fn mark_due(&self, user: &str) {
        self.update(user, |state| state.due = true);
    }

    /// Records a good build: the new list, its week and counts; its keys join the history.
    pub fn record_build(&self, user: &str, week: i64, list: Vec<Pick>, now: DateTime<Utc>) {
        self.update(user, |state| {
            let mut counts = BTreeMap::new();
            for pick in &list {
                *counts.entry(pick.source.clone()).or_insert(0) += 1;
                if !state.history.contains(&pick.key) {
                    state.history.push(pick.key.clone());
                }
            }
            let over = state.history.len().saturating_sub(HISTORY_LIMIT);
            state.history.drain(..over);
            // The list being replaced (a new week, or a rebuild in the same week) joins the songs
            // still waiting for the trash step, so none of its downloads is orphaned. A song the
            // new list picks again is not carried: it is current.
            if !state.list.is_empty() {
                let old = std::mem::take(&mut state.list);
                let current = |pick: &Pick| list.iter().any(|new| new.key == pick.key);
                state.previous.retain(|pick| !current(pick));
                for pick in old.into_iter().filter(|pick| !current(pick)) {
                    if !state.previous.iter().any(|kept| kept.key == pick.key) {
                        state.previous.push(pick);
                    }
                }
                state.previous_utc = Some(now);
            }
            state.week = Some(week);
            state.built_utc = Some(now);
            state.waiting_since = None;
            state.last_error = None;
            state.due = false;
            state.counts = counts;
            state.list = list;
        });
    }

    /// The account imported these library songs by hand: they are its own now, never trashed.
    pub fn release(&self, user: &str, ids: &std::collections::HashSet<String>) {
        let theirs = |pick: &Pick| pick.library_id.as_ref().is_some_and(|id| ids.contains(id));
        let state = self.get(user);
        if !state.list.iter().chain(&state.previous).any(theirs) {
            return;
        }
        self.update(user, |state| {
            for pick in state.list.iter_mut().chain(state.previous.iter_mut()) {
                if theirs(pick) {
                    pick.library_id = None;
                }
            }
        });
    }

    /// The library ids of every download of any account's current or last list.
    pub fn fetched_ids(&self) -> std::collections::HashSet<String> {
        let users = self.users.lock();
        users
            .values()
            .flat_map(|state| state.list.iter().chain(state.previous.iter()))
            .filter_map(|pick| pick.library_id.clone())
            .collect()
    }

    /// Notes which of the account's listed songs it hearted, as its library walk shows.
    pub fn note_hearted(&self, user: &str, hearted: Vec<String>) {
        if self.get(user).hearted != hearted {
            self.update(user, |state| state.hearted = hearted);
        }
    }

    /// Records that the account was not ready for a list (`why`): looked at again a day later,
    /// and the last list stays.
    pub fn record_waiting(&self, user: &str, now: DateTime<Utc>, why: &str) {
        self.update(user, |state| {
            state.waiting_since = Some(now);
            state.due = false;
            state.last_error = Some(why.to_string());
        });
    }

    /// Records a failed build: the last list stays, so the account never loses its list.
    pub fn record_failure(&self, user: &str, error: &str) {
        self.update(user, |state| state.last_error = Some(error.to_string()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A download an earlier version made for a pick.
    fn fetched(store: &DiscoverStore, user: &str, key: &str, id: &str) {
        store.update(user, |state| {
            for pick in state.list.iter_mut().filter(|pick| pick.key == key) {
                pick.library_id = Some(id.to_string());
            }
        });
    }

    fn pick(key: &str, source: &str) -> Pick {
        Pick {
            key: key.into(),
            source: source.into(),
            ..Default::default()
        }
    }

    #[test]
    fn a_fetched_pick_keeps_its_library_id_across_the_week_change() {
        let store = DiscoverStore::new(None);
        store.record_build(
            "a",
            1,
            vec![pick("one|1", "deezer"), pick("two|2", "deezer")],
            Utc::now(),
        );
        fetched(&store, "a", "one|1", "42");
        store.record_build("a", 2, vec![pick("three|3", "deezer")], Utc::now());
        let state = store.get("a");
        assert_eq!(state.previous[0].library_id.as_deref(), Some("42"));
        assert_eq!(state.previous[1].library_id, None);
    }

    #[test]
    fn fetched_ids_cover_every_accounts_current_and_last_lists() {
        let store = DiscoverStore::new(None);
        store.record_build("a", 1, vec![pick("one|1", "deezer")], Utc::now());
        fetched(&store, "a", "one|1", "1");
        store.record_build("a", 2, vec![pick("two|2", "deezer")], Utc::now());
        fetched(&store, "a", "two|2", "2");
        store.record_build(
            "b",
            2,
            vec![pick("two|2", "deezer"), pick("x|x", "deezer")],
            Utc::now(),
        );
        fetched(&store, "b", "x|x", "3");
        let ids = store.fetched_ids();
        assert!(ids.contains("1") && ids.contains("2") && ids.contains("3") && ids.len() == 3);
    }

    #[test]
    fn a_song_the_account_imported_itself_is_released_from_its_pick() {
        let store = DiscoverStore::new(None);
        store.record_build(
            "a",
            1,
            vec![pick("one|1", "deezer"), pick("two|2", "deezer")],
            Utc::now(),
        );
        fetched(&store, "a", "one|1", "1");
        fetched(&store, "a", "two|2", "2");
        store.record_build("a", 2, vec![pick("three|3", "deezer")], Utc::now());
        store.release("a", &["1".to_string()].into());
        let ids: Vec<Option<String>> = store
            .get("a")
            .previous
            .into_iter()
            .map(|p| p.library_id)
            .collect();
        assert_eq!(ids, [None, Some("2".to_string())]);
    }

    #[test]
    fn a_build_is_saved_and_its_songs_join_the_history() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("discover-weekly.json");
        let store = DiscoverStore::new(Some(path.clone()));
        store.record_build(
            "Anna ",
            5,
            vec![pick("a|1", "deezer"), pick("b|2", "youtubeMusic")],
            Utc::now(),
        );
        let again = DiscoverStore::new(Some(path)).get("anna");
        assert_eq!(again.week, Some(5));
        assert_eq!(again.history, ["a|1", "b|2"]);
        assert_eq!(again.counts["deezer"], 1);
        assert!(again.last_error.is_none() && !again.due);
    }

    #[test]
    fn an_account_that_was_not_ready_keeps_its_list_and_its_week_stays_open() {
        let store = DiscoverStore::new(None);
        store.record_build("a", 1, vec![pick("x|y", "deezer")], Utc::now());
        store.mark_due("a");
        let now = Utc::now();
        store.record_waiting("a", now, "Waiting for 30 plays in the last 90 days");
        let state = store.get("a");
        assert_eq!((state.week, state.due, state.list.len()), (Some(1), false, 1));
        assert_eq!(state.waiting_since, Some(now));
        assert!(state.last_error.is_some_and(|why| why.contains("30 plays")));
    }

    #[test]
    fn a_pick_saved_before_explicit_marks_reads_with_none() {
        let read: Pick = serde_json::from_str(r#"{"key":"a|b","artist":"A","title":"B"}"#).unwrap();
        assert_eq!(read.explicit_content, None);
    }

    #[test]
    fn a_failed_build_keeps_last_weeks_list() {
        let store = DiscoverStore::new(None);
        store.record_build("a", 1, vec![pick("x|y", "deezer")], Utc::now());
        store.record_failure("a", "deezer: down");
        let state = store.get("a");
        assert_eq!(state.list.len(), 1);
        assert_eq!(state.last_error.as_deref(), Some("deezer: down"));
    }

    #[test]
    fn a_new_week_or_a_rebuild_keeps_the_replaced_list_as_previous_and_orphans_none() {
        let store = DiscoverStore::new(None);
        store.record_build("a", 1, vec![pick("one|1", "deezer")], Utc::now());
        store.record_build("a", 2, vec![pick("two|2", "deezer")], Utc::now());
        assert_eq!(store.get("a").previous[0].key, "one|1");
        store.record_build("a", 2, vec![pick("three|3", "deezer")], Utc::now());
        let state = store.get("a");
        let kept: Vec<&str> = state.previous.iter().map(|pick| pick.key.as_str()).collect();
        assert_eq!(kept, ["one|1", "two|2"]);
        assert_eq!(state.list[0].key, "three|3");
        // A song the next build picks again is current, not carried.
        store.record_build("a", 2, vec![pick("two|2", "deezer")], Utc::now());
        let state = store.get("a");
        let kept: Vec<&str> = state.previous.iter().map(|pick| pick.key.as_str()).collect();
        assert_eq!(kept, ["one|1", "three|3"]);
    }

    #[test]
    fn history_is_capped_and_a_rebuild_request_is_cleared_by_a_build() {
        let store = DiscoverStore::new(None);
        store.mark_due("a");
        assert!(store.get("a").due);
        let many: Vec<Pick> = (0..HISTORY_LIMIT + 10)
            .map(|n| pick(&format!("k|{n}"), "deezer"))
            .collect();
        store.record_build("a", 2, many, Utc::now());
        let state = store.get("a");
        assert_eq!(state.history.len(), HISTORY_LIMIT);
        assert_eq!(state.history[0], "k|10");
        assert!(!state.due);
    }
}
