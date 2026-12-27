//! What happens to the songs earlier versions downloaded for Discover Weekly (its picks go into
//! the cache now): a week-old one nobody hearted, gave five stars or played KeepAfterPlays times,
//! and nobody put in a playlist, goes to the library trash, which can be put back. A song that was in the library before Discover Weekly fetched it is never
//! a pick (a build leaves out what the account already has), so it is never trashed. Nothing is
//! deleted; the removal is the library action Delete, under the Library actions policy, so its
//! switches, allowlist and rehearsal apply.

use std::collections::HashSet;
use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, TimeDelta, Utc};
use flakyfy_core::radio::discover_weekly::{Use, should_trash};
use flakyfy_core::settings::{LibraryAction, SettingsStore};
use tracing::{info, warn};

use super::store::{DiscoverStore, Pick};
use crate::services::library::library_action_executor::{LibraryActionExecutor, LibraryActionRequest};
use crate::services::library::library_action_journal::LibraryActionState;
use crate::services::library::library_action_policy::{LibraryActionPolicy, RunCaller};
use crate::services::library::navidrome_playlist_api::NavidromePlaylistApi;

/// How long after a new list is made the old one's songs wait, so every account's hearts of the
/// week are seen first.
pub const WAIT: TimeDelta = TimeDelta::hours(24);

/// The library, as the trash step needs it. None means "could not be read": the step waits.
#[async_trait]
pub trait TrashLibrary: Send + Sync {
    /// The ids of every song in any playlist, read now.
    async fn playlisted(&self) -> Option<HashSet<String>>;
    /// Moves one song to the library trash. Err says why it did not.
    async fn trash(&self, id: &str) -> Result<(), String>;
}

/// The library songs of `previous` to trash: the ones Discover Weekly fetched that are still in
/// the library (`present`, the ids of this refresh's walk) and that nobody likes (`hearted`, library
/// song ids, never name keys: tags change a name) and no playlist holds.
pub fn plan(
    previous: &[Pick],
    present: &HashSet<String>,
    hearted: &HashSet<String>,
    playlisted: &HashSet<String>,
) -> Vec<String> {
    previous
        .iter()
        .filter_map(|pick| Some((pick, pick.library_id.as_ref()?)))
        .filter(|(_, id)| present.contains(*id))
        .filter(|(_, id)| {
            should_trash(Use {
                hearted: hearted.contains(*id),
                in_playlist: playlisted.contains(*id),
                played: false,
                was_in_library: false,
            })
        })
        .map(|(_, id)| id.clone())
        .collect()
}

/// The trash step of one account's refresh. It runs only when the account's old list is at least
/// [`WAIT`] older than the new one, and decides on what this refresh just read: `present` and
/// `hearted` come from its library walk, the playlists are read now. If they cannot be read
/// nothing goes. Returns how many songs were trashed.
pub async fn trash_previous(
    store: &DiscoverStore,
    library: &dyn TrashLibrary,
    user: &str,
    present: &HashSet<String>,
    hearted: &HashSet<String>,
    now: DateTime<Utc>,
) -> usize {
    let state = store.get(user);
    if state.previous.is_empty() || !state.previous_utc.is_some_and(|at| now - at >= WAIT) {
        return 0;
    }
    let Some(playlisted) = library.playlisted().await else {
        return 0;
    };
    let mut trashed = 0;
    let mut failed = false;
    for id in plan(&state.previous, present, hearted, &playlisted) {
        match library.trash(&id).await {
            Ok(()) => trashed += 1,
            Err(error) => {
                warn!("Discover Weekly could not trash song {id}: {error}");
                failed = true;
            }
        }
    }
    // A pass that failed on a song tries again at the next refresh.
    if !failed {
        store.update(user, |state| {
            state.previous.clear();
            state.previous_utc = None;
        });
    }
    if trashed > 0 {
        info!("Discover Weekly sent {trashed} unkept songs of {user} to the library trash");
    }
    trashed
}

/// The real library: Navidrome's song and playlist lists, and the Delete library action.
pub struct LiveTrash {
    api: Arc<NavidromePlaylistApi>,
    executor: Arc<LibraryActionExecutor>,
    settings: Arc<SettingsStore>,
}

impl LiveTrash {
    pub fn new(
        api: Arc<NavidromePlaylistApi>,
        executor: Arc<LibraryActionExecutor>,
        settings: Arc<SettingsStore>,
    ) -> Self {
        LiveTrash {
            api,
            executor,
            settings,
        }
    }
}

#[async_trait]
impl TrashLibrary for LiveTrash {
    async fn playlisted(&self) -> Option<HashSet<String>> {
        let mut ids = HashSet::new();
        for list in self.api.list_playlist_kinds().await? {
            let tracks = self.api.read_all_tracks(&list.id).await.ok()??;
            ids.extend(tracks.into_iter().map(|track| track.media_file_id));
        }
        Some(ids)
    }

    async fn trash(&self, id: &str) -> Result<(), String> {
        let settings = self.settings.current();
        let actions = &settings.library_actions;
        let policy = LibraryActionPolicy::for_run(&RunCaller::Unattended { as_user: None }, actions);
        let Some(keeper) = policy
            .roster()
            .and_then(|roster| roster.keeper(settings.subsonic.admin_username.as_deref()))
        else {
            return Err("nobody is on the Library actions allowlist".to_string());
        };
        let policy = LibraryActionPolicy::for_run(
            &RunCaller::Unattended {
                as_user: Some(keeper.clone()),
            },
            actions,
        );
        if let Err(why) = policy.may(LibraryAction::Delete) {
            return Err(format!("Library actions do not allow removing songs ({why:?})"));
        }
        let outcome = self
            .executor
            .apply(LibraryActionRequest::new(
                LibraryAction::Delete,
                id,
                keeper,
                policy,
            ))
            .await
            .map_err(|error| format!("{error:#}"))?;
        match outcome.state {
            LibraryActionState::Applied => Ok(()),
            // A rehearsal only writes down what it would do; that is an answer, not a failure.
            LibraryActionState::Skipped | LibraryActionState::Rehearsed => Ok(()),
            _ => Err(outcome.detail.unwrap_or_else(|| "it was not removed".to_string())),
        }
    }
}

#[cfg(test)]
mod tests {
    use parking_lot::Mutex;

    use super::*;

    fn fetched(key: &str, id: Option<&str>) -> Pick {
        Pick {
            key: key.into(),
            library_id: id.map(str::to_string),
            ..Default::default()
        }
    }

    fn set(items: &[&str]) -> HashSet<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    struct Fake {
        playlisted: Option<HashSet<String>>,
        trashed: Mutex<Vec<String>>,
    }

    impl Fake {
        fn new(playlisted: Option<HashSet<String>>) -> Self {
            Fake {
                playlisted,
                trashed: Mutex::new(Vec::new()),
            }
        }
    }

    #[async_trait]
    impl TrashLibrary for Fake {
        async fn playlisted(&self) -> Option<HashSet<String>> {
            self.playlisted.clone()
        }
        async fn trash(&self, id: &str) -> Result<(), String> {
            self.trashed.lock().push(id.to_string());
            Ok(())
        }
    }

    fn store_with_old_list() -> DiscoverStore {
        let store = DiscoverStore::new(None);
        let long_ago = Utc::now() - TimeDelta::days(2);
        store.record_build(
            "anna",
            1,
            vec![
                fetched("a|hearted", Some("1")),
                fetched("b|playlisted", Some("2")),
                fetched("c|played only", Some("3")),
                fetched("d|never fetched", None),
            ],
            long_ago,
        );
        store.record_build("anna", 2, vec![fetched("e|new", None)], long_ago);
        store
    }

    #[test]
    fn unkept_downloads_are_planned_for_the_trash_and_kept_ones_are_not() {
        let store = store_with_old_list();
        let previous = store.get("anna").previous;
        let present = set(&["1", "2", "3", "4"]);
        let plan = plan(&previous, &present, &set(&["1"]), &set(&["2"]));
        // Only the played-only download goes; a pick that was never fetched is never touched.
        assert_eq!(plan, ["3"]);
    }

    #[test]
    fn a_starred_song_is_kept_even_when_its_tags_name_it_differently_than_the_pick() {
        // The pick's key comes from the Deezer name; the library song carries other tags.
        let previous = [fetched("artist|song", Some("9"))];
        let plan = plan(&previous, &set(&["9"]), &set(&["9"]), &set(&[]));
        assert!(plan.is_empty());
    }

    #[tokio::test]
    async fn a_heart_added_after_the_build_but_before_the_trash_refresh_keeps_the_song() {
        let store = store_with_old_list();
        let library = Fake::new(Some(HashSet::new()));
        let present = set(&["1", "2", "3"]);
        // The refresh 24 hours or more after the new list reads this heart just now.
        let hearts = set(&["3"]);
        let now = Utc::now() + TimeDelta::days(1);
        assert_eq!(
            trash_previous(&store, &library, "anna", &present, &hearts, now).await,
            2
        );
        assert_eq!(*library.trashed.lock(), ["1", "2"]);
        assert!(store.get("anna").previous.is_empty());
    }

    #[tokio::test]
    async fn nothing_is_trashed_before_the_wait_is_over_or_while_playlists_cannot_be_read() {
        let store = store_with_old_list();
        let present = set(&["1", "2", "3"]);
        let ready = Fake::new(Some(HashSet::new()));
        // The new list was made two days ago: wait counted from `previous_utc`, set at that build.
        let soon = store.get("anna").previous_utc.unwrap() + TimeDelta::hours(1);
        assert_eq!(
            trash_previous(&store, &ready, "anna", &present, &set(&[]), soon).await,
            0
        );
        let unreadable = Fake::new(None);
        let later = Utc::now() + TimeDelta::days(3);
        assert_eq!(
            trash_previous(&store, &unreadable, "anna", &present, &set(&[]), later).await,
            0
        );
        assert!(!store.get("anna").previous.is_empty());
        assert!(ready.trashed.lock().is_empty() && unreadable.trashed.lock().is_empty());
    }
}
