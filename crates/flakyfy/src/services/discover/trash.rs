//! What happens to last week's Discover Weekly downloads: a song nobody hearted (or gave five
//! stars) and nobody put in a playlist goes to the library trash, which can be put back. A play
//! alone keeps nothing. A song that was in the library before Discover Weekly fetched it is never
//! a pick (a build leaves out what the account already has), so it is never trashed. Nothing is
//! deleted; the removal is the library action Delete, under the Library actions policy, so its
//! switches, allowlist and rehearsal apply.

use std::collections::HashSet;
use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, TimeDelta, Utc};
use flakyfy_core::radio::discover_weekly::{Use, should_trash, song_key};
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
    /// Every library song: (id, key).
    async fn songs(&self) -> Option<Vec<(String, String)>>;
    /// The ids of every song in any playlist.
    async fn playlisted(&self) -> Option<HashSet<String>>;
    /// Moves one song to the library trash. Err says why it did not.
    async fn trash(&self, id: &str) -> Result<(), String>;
}

/// The library songs of `previous` to trash: the ones in the library that nobody hearted and no
/// playlist holds.
pub fn plan(
    previous: &[Pick],
    songs: &[(String, String)],
    hearted: &HashSet<String>,
    playlisted: &HashSet<String>,
) -> Vec<String> {
    let listed: HashSet<&str> = previous.iter().map(|pick| pick.key.as_str()).collect();
    songs
        .iter()
        .filter(|(_, key)| listed.contains(key.as_str()))
        .filter(|(id, key)| {
            should_trash(Use {
                hearted: hearted.contains(key),
                in_playlist: playlisted.contains(id),
                played: false,
                was_in_library: false,
            })
        })
        .map(|(id, _)| id.clone())
        .collect()
}

/// One pass: every account whose old list has waited long enough. Returns how many songs went.
pub async fn sweep(store: &DiscoverStore, library: &dyn TrashLibrary, now: DateTime<Utc>) -> usize {
    let users = store.users();
    let due: Vec<String> = users
        .iter()
        .filter(|user| {
            let state = store.get(user);
            !state.previous.is_empty() && state.previous_utc.is_some_and(|at| now - at >= WAIT)
        })
        .cloned()
        .collect();
    if due.is_empty() {
        return 0;
    }
    let (Some(songs), Some(playlisted)) = (library.songs().await, library.playlisted().await) else {
        return 0;
    };
    let hearted: HashSet<String> = users.iter().flat_map(|user| store.get(user).hearted).collect();
    let mut trashed = 0;
    for user in due {
        let previous = store.get(&user).previous;
        let mut failed = false;
        for id in plan(&previous, &songs, &hearted, &playlisted) {
            match library.trash(&id).await {
                Ok(()) => trashed += 1,
                Err(error) => {
                    warn!("Discover Weekly could not trash song {id}: {error}");
                    failed = true;
                }
            }
        }
        // A pass that failed on a song tries again next hour.
        if !failed {
            store.update(&user, |state| {
                state.previous.clear();
                state.previous_utc = None;
            });
        }
    }
    if trashed > 0 {
        info!("Discover Weekly sent {trashed} unkept songs to the library trash");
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
    async fn songs(&self) -> Option<Vec<(String, String)>> {
        let rows = self.api.list_all_songs().await.ok()?;
        Some(
            rows.into_iter()
                .map(|row| {
                    let key = song_key(&row.artist, &row.title);
                    (row.id, key)
                })
                .collect(),
        )
    }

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

    fn pick(key: &str) -> Pick {
        Pick {
            key: key.into(),
            ..Default::default()
        }
    }

    fn set(items: &[&str]) -> HashSet<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn unkept_downloads_are_planned_for_the_trash_and_kept_ones_are_not() {
        let previous = [
            pick("a|hearted"),
            pick("b|playlisted"),
            pick("c|played only"),
            pick("d|never fetched"),
        ];
        let songs = vec![
            ("1".to_string(), "a|hearted".to_string()),
            ("2".to_string(), "b|playlisted".to_string()),
            ("3".to_string(), "c|played only".to_string()),
            ("4".to_string(), "e|older library song".to_string()),
        ];
        let plan = plan(&previous, &songs, &set(&["a|hearted"]), &set(&["2"]));
        // Only the played-only download goes; a library song that was never a pick stays.
        assert_eq!(plan, ["3"]);
    }

    struct Fake {
        songs: Option<Vec<(String, String)>>,
        trashed: Mutex<Vec<String>>,
    }

    #[async_trait]
    impl TrashLibrary for Fake {
        async fn songs(&self) -> Option<Vec<(String, String)>> {
            self.songs.clone()
        }
        async fn playlisted(&self) -> Option<HashSet<String>> {
            Some(HashSet::new())
        }
        async fn trash(&self, id: &str) -> Result<(), String> {
            self.trashed.lock().push(id.to_string());
            Ok(())
        }
    }

    #[tokio::test]
    async fn a_hearted_song_of_any_account_is_kept_and_the_old_list_is_cleared() {
        let store = DiscoverStore::new(None);
        let long_ago = Utc::now() - TimeDelta::days(2);
        store.record_build("anna", 1, vec![pick("a|x"), pick("b|y")], long_ago);
        store.record_build("anna", 2, vec![pick("c|z")], long_ago);
        store.note_hearted("ben", vec!["a|x".to_string()]);
        let library = Fake {
            songs: Some(vec![("1".into(), "a|x".into()), ("2".into(), "b|y".into())]),
            trashed: Mutex::new(Vec::new()),
        };
        assert_eq!(sweep(&store, &library, Utc::now()).await, 1);
        assert_eq!(*library.trashed.lock(), ["2"]);
        assert!(store.get("anna").previous.is_empty());
    }

    #[tokio::test]
    async fn nothing_is_trashed_while_the_library_cannot_be_read_or_before_the_wait_is_over() {
        let store = DiscoverStore::new(None);
        store.record_build("anna", 1, vec![pick("a|x")], Utc::now());
        store.record_build("anna", 2, vec![pick("c|z")], Utc::now());
        let unreadable = Fake {
            songs: None,
            trashed: Mutex::new(Vec::new()),
        };
        let later = Utc::now() + TimeDelta::days(2);
        assert_eq!(sweep(&store, &unreadable, later).await, 0);
        assert!(!store.get("anna").previous.is_empty());
        let readable = Fake {
            songs: Some(vec![("1".into(), "a|x".into())]),
            trashed: Mutex::new(Vec::new()),
        };
        assert_eq!(
            sweep(&store, &readable, Utc::now()).await,
            0,
            "the wait is not over"
        );
    }
}
