//! Each listener's genre lists, in `taste-listeners.json`: what the dashboard chose for them
//! (every choice optional; none follows the server's GeneratedPlaylists settings) and what the
//! last taste refresh found. Laid out as `chart_country_store`: one row per person, the
//! Navidrome id so a rename keeps the row, and a revision so a stale dashboard save is refused.

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;

use chrono::{DateTime, Utc};
use flakyfy_core::settings::GeneratedPlaylistSettings;
use flakyfy_core::settings::generated_playlist::TasteSource;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tokio::sync::Notify;
use tracing::warn;

use crate::services::charts::chart_country_store::{Reconciled, user_key};
use crate::services::listening::taste::{self, Bucket};

/// The dashboard's choices for one listener. `None` (and an empty list or map) follows the
/// server's setting.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TasteChoices {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub taste_mixes: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refresh_days: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<TasteSource>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub downloads_per_week: Option<i32>,
    /// None: songs are fetched while the listener is active enough (TasteActiveHoursPerWeek).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_downloads: Option<bool>,
    /// None and true: Discover Weekly once the profile is ready; false: never.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub discover_weekly: Option<bool>,
    /// Bucket keys ("taste:hip-hop@dach") the listener always gets a list for.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pinned: Vec<String>,
    /// Bucket keys the listener never gets a list for.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub blocked: Vec<String>,
    /// A list's own name, by bucket key.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub names: BTreeMap<String, String>,
    /// The lists' comment; "{0}" becomes the list's name. None follows TasteCommentFormat.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
}

/// One bucket the last taste refresh found, as the dashboard shows it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DetectedBucket {
    pub key: String,
    pub name: String,
    /// Percent of the listener's listening with a known genre.
    pub share: f64,
    pub plays: u32,
}

/// One listener's row: the dashboard's choices, and what the taste refresh wrote.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListenerTaste {
    #[serde(flatten)]
    pub choices: TasteChoices,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub detected: Vec<DetectedBucket>,
    /// Average hours a week over the last 90 days; None while not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hours_per_week: Option<f64>,
    /// Whether the listener has played enough (TasteMinPlays) for a profile.
    #[serde(default)]
    pub profile_ready: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<DateTime<Utc>>,
    /// Which change of the choices last touched this row; a dashboard save carries the one it
    /// was based on. What the refresh writes never moves it.
    #[serde(default)]
    pub revision: u64,
    /// The person's Navidrome id, once a check of Navidrome's people matched the row by name.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub navidrome_id: String,
}

impl ListenerTaste {
    fn is_empty(&self) -> bool {
        self.choices == TasteChoices::default()
            && self.detected.is_empty()
            && self.hours_per_week.is_none()
            && !self.profile_ready
            && self.updated_at.is_none()
    }
}

/// A dashboard save built on an older row: the row as it is now.
#[derive(Debug, Clone, PartialEq)]
pub struct Conflict {
    pub current: ListenerTaste,
}

/// One listener's genre lists with the server's settings filled in for every choice left open.
#[derive(Debug, Clone, PartialEq)]
pub struct EffectiveTaste {
    /// Whether the listener gets taste lists at all.
    pub on: bool,
    pub count: i32,
    pub size: i32,
    pub refresh_days: i32,
    pub source: TasteSource,
    pub downloads_per_week: i32,
    /// None: by activity (see [`Self::may_download`]); Some: the dashboard's own answer.
    pub auto_downloads: Option<bool>,
    pub active_hours_per_week: i32,
    pub discover_weekly: bool,
    pub pinned: Vec<String>,
    pub blocked: Vec<String>,
    /// The listener's own list names, by bucket key; [`Self::name`] falls back to the server's.
    pub names: BTreeMap<String, String>,
    /// The listener's own comment, or None for TasteCommentFormat.
    pub comment: Option<String>,
}

impl EffectiveTaste {
    /// Whether songs may be fetched for the listener's taste lists, given their average hours a
    /// week (None when not known, which fetches nothing unless the dashboard said yes).
    pub fn may_download(&self, hours_per_week: Option<f64>) -> bool {
        self.source == TasteSource::LibraryAndDownload
            && self.downloads_per_week > 0
            && self.auto_downloads.unwrap_or_else(|| {
                hours_per_week.is_some_and(|hours| hours >= f64::from(self.active_hours_per_week))
            })
    }

    /// A bucket's list name: the listener's own, else TasteNames', else the built-in one.
    pub fn name(&self, bucket: &Bucket, settings: &GeneratedPlaylistSettings) -> String {
        self.names
            .get(&bucket.key)
            .cloned()
            .unwrap_or_else(|| taste::name(bucket, settings))
    }

    /// A list's comment for its name: the listener's own ("{0}" becomes the name), else
    /// TasteCommentFormat's.
    pub fn comment(&self, name: &str, settings: &GeneratedPlaylistSettings) -> String {
        match &self.comment {
            Some(own) => own.replace("{0}", name).trim().to_string(),
            None => settings.taste_comment(name),
        }
    }
}

/// A listener's taste with the server's settings for every choice left open. `row` is
/// [`TasteListenerStore::get`]'s answer; none follows the server in everything.
pub fn effective(row: Option<&ListenerTaste>, settings: &GeneratedPlaylistSettings) -> EffectiveTaste {
    let choices = row.map(|row| row.choices.clone()).unwrap_or_default();
    // The server's own clamps apply to a listener's numbers too.
    let mut mine = settings.clone();
    mine.taste_mix_count = choices.count.unwrap_or(settings.taste_mix_count);
    mine.taste_mix_size = choices.size.unwrap_or(settings.taste_mix_size);
    mine.taste_refresh_days = choices.refresh_days.unwrap_or(settings.taste_refresh_days);
    mine.taste_downloads_per_week = choices
        .downloads_per_week
        .unwrap_or(settings.taste_downloads_per_week);
    EffectiveTaste {
        on: choices.taste_mixes.unwrap_or(settings.taste_mixes),
        count: mine.effective_taste_mix_count(),
        size: mine.effective_taste_mix_size(),
        refresh_days: mine.effective_taste_refresh_days(),
        source: choices.source.unwrap_or(settings.taste_source),
        downloads_per_week: mine.effective_taste_downloads_per_week(),
        auto_downloads: choices.auto_downloads,
        active_hours_per_week: settings.effective_taste_active_hours_per_week(),
        discover_weekly: choices.discover_weekly.unwrap_or(true),
        pinned: choices.pinned,
        blocked: choices.blocked,
        names: choices.names,
        comment: choices.comment,
    }
}

/// A bucket key as rows keep it: "taste:<genre>" or "taste:<genre>@<dach|us|gb>", lower case,
/// trimmed. "hip-hop@dach" gains its "taste:". None for anything else.
pub fn bucket_key(raw: &str) -> Option<String> {
    let key = raw.trim().to_lowercase();
    let key = if key.starts_with("taste:") {
        key
    } else {
        format!("taste:{key}")
    };
    let rest = &key["taste:".len()..];
    let (genre, region) = match rest.split_once('@') {
        Some((genre, region)) => (genre.trim(), Some(region.trim())),
        None => (rest.trim(), None),
    };
    let genre_ok = !genre.is_empty()
        && genre.chars().count() <= 40
        && genre
            .chars()
            .all(|c| c.is_alphanumeric() || " -&/+'.".contains(c));
    let region_ok = region.is_none_or(|region| ["dach", "us", "gb"].contains(&region));
    (genre_ok && region_ok).then(|| match region {
        Some(region) => format!("taste:{genre}@{region}"),
        None => format!("taste:{genre}"),
    })
}

/// The file's shape: the rows and the last revision handed out.
#[derive(Serialize)]
struct FileOut<'a> {
    stamp: u64,
    people: &'a BTreeMap<String, ListenerTaste>,
}

#[derive(Deserialize)]
struct FileIn {
    #[serde(default)]
    stamp: u64,
    #[serde(default)]
    people: BTreeMap<String, ListenerTaste>,
}

#[derive(Default)]
struct Users {
    by_name: BTreeMap<String, ListenerTaste>,
    generation: u64,
    stamp: u64,
}

/// Every listener's genre lists, in `taste-listeners.json`.
pub struct TasteListenerStore {
    path: Option<PathBuf>,
    users: Mutex<Users>,
    /// The generation last written to the file, held while writing.
    written: Mutex<u64>,
    /// The keys of the people the last complete check found in Navidrome; none before one.
    last_verified: Mutex<Option<HashSet<String>>>,
    /// People whose choices changed since their lists were last drawn.
    due: Mutex<HashSet<String>>,
    changed: Notify,
}

impl TasteListenerStore {
    /// `path`: the file, or none to keep the rows in memory only. A file that cannot be read is
    /// moved aside to `taste-listeners.json.broken-<unix time>` and the store starts empty.
    pub fn new(path: Option<PathBuf>) -> Self {
        let read = match path.as_ref().map(std::fs::read) {
            Some(Ok(bytes)) => match serde_json::from_slice::<FileIn>(&bytes) {
                Ok(read) => read,
                Err(e) => {
                    let path = path.as_ref().expect("read from a path");
                    let aside = broken_name(path);
                    match std::fs::rename(path, &aside) {
                        Ok(()) => warn!(
                            "Could not read the genre list choices, starting without them; the file is kept as {}: {e}",
                            aside.display()
                        ),
                        Err(moved) => warn!(
                            "Could not read the genre list choices, starting without them: {e} (and could not move the file aside: {moved})"
                        ),
                    }
                    FileIn {
                        stamp: 0,
                        people: BTreeMap::new(),
                    }
                }
            },
            _ => FileIn {
                stamp: 0,
                people: BTreeMap::new(),
            },
        };
        let mut stamp = read.stamp;
        let mut by_name: BTreeMap<String, ListenerTaste> = BTreeMap::new();
        for (user, row) in read.people {
            stamp = stamp.max(row.revision);
            let key = user_key(&user);
            if by_name.get(&key).is_none_or(|kept| row.revision > kept.revision) {
                by_name.insert(key, row);
            }
        }
        TasteListenerStore {
            path,
            users: Mutex::new(Users {
                by_name,
                generation: 0,
                stamp,
            }),
            written: Mutex::new(0),
            last_verified: Mutex::new(None),
            due: Mutex::new(HashSet::new()),
            changed: Notify::new(),
        }
    }

    /// A listener's row, none when nothing was chosen or found for them.
    pub fn get(&self, user: &str) -> Option<ListenerTaste> {
        self.users.lock().by_name.get(&user_key(user)).cloned()
    }

    /// Every row, by key.
    pub fn all(&self) -> Vec<(String, ListenerTaste)> {
        self.users
            .lock()
            .by_name
            .iter()
            .map(|(user, row)| (user.clone(), row.clone()))
            .collect()
    }

    /// Saves the dashboard's choices for a listener only if their row is still at revision
    /// `expected` (0 for a row that does not exist). The check and the write are one step. A
    /// saved change bumps the revision, marks the listener due and wakes [`Self::changed`].
    pub fn update_if(
        &self,
        user: &str,
        expected: u64,
        choices: TasteChoices,
    ) -> Result<ListenerTaste, Conflict> {
        let key = user_key(user);
        let choices = tidy(choices);
        let (mine, json, generation, moved) = {
            let mut users = self.users.lock();
            let before = users.by_name.get(&key).cloned().unwrap_or_default();
            if before.revision != expected {
                return Err(Conflict { current: before });
            }
            let mut mine = before.clone();
            let moved = mine.choices != choices;
            if moved {
                mine.choices = choices;
                users.stamp += 1;
                mine.revision = users.stamp;
            }
            if mine.is_empty() {
                users.by_name.remove(&key);
                mine.revision = 0;
            } else {
                users.by_name.insert(key.clone(), mine.clone());
            }
            users.generation += 1;
            (mine, self.file_json(&users), users.generation, moved)
        };
        if let Some(json) = json {
            self.save(json, generation);
        }
        if moved {
            self.due.lock().insert(key);
            self.changed.notify_waiters();
        }
        Ok(mine)
    }

    /// Writes what a taste refresh found for a listener. Never touches the choices or the
    /// revision, so a dashboard showing the row can still save. `navidrome_id` is recorded when
    /// given and the row has none.
    pub fn record_detected(
        &self,
        user: &str,
        navidrome_id: Option<&str>,
        detected: Vec<DetectedBucket>,
        hours_per_week: Option<f64>,
        profile_ready: bool,
    ) {
        let key = user_key(user);
        let (json, generation) = {
            let mut users = self.users.lock();
            let mine = users.by_name.entry(key).or_default();
            mine.detected = detected;
            mine.hours_per_week = hours_per_week;
            mine.profile_ready = profile_ready;
            mine.updated_at = Some(Utc::now());
            if let Some(id) = navidrome_id.filter(|id| !id.is_empty())
                && mine.navidrome_id.is_empty()
            {
                mine.navidrome_id = id.to_string();
            }
            users.generation += 1;
            (self.file_json(&users), users.generation)
        };
        if let Some(json) = json {
            self.save(json, generation);
        }
    }

    /// Whether the listener's choices changed since this was last asked; asking clears it.
    pub fn take_due(&self, user: &str) -> bool {
        self.due.lock().remove(&user_key(user))
    }

    /// Wakes whoever waits on it each time a dashboard save changes someone's choices.
    pub fn changed(&self) -> &Notify {
        &self.changed
    }

    /// The key and revision of every row now, to hand to [`Self::reconcile`] later.
    pub fn revisions(&self) -> BTreeMap<String, u64> {
        self.users
            .lock()
            .by_name
            .iter()
            .map(|(user, row)| (user.clone(), row.revision))
            .collect()
    }

    /// Brings the rows in line with Navidrome's people, given as (id, user name), as
    /// `ChartCountryStore::reconcile` does: a row whose name is a person's records their id, a
    /// row whose recorded id is a person's moves to their new name, any other row is dropped.
    /// A row changed since `seen` is left alone.
    pub fn reconcile(&self, people: &[(String, String)], seen: &BTreeMap<String, u64>) -> Reconciled {
        let by_key: BTreeMap<String, &str> = people
            .iter()
            .map(|(id, name)| (user_key(name), id.as_str()))
            .collect();
        let by_id: BTreeMap<&str, &str> = people
            .iter()
            .filter(|(id, _)| !id.is_empty())
            .map(|(id, name)| (id.as_str(), name.as_str()))
            .collect();
        let mut done = Reconciled::default();
        let (json, generation) = {
            let mut users = self.users.lock();
            let mut changed = false;
            let keys: Vec<String> = users.by_name.keys().cloned().collect();
            for old in keys {
                let Some(row) = users.by_name.get(&old).cloned() else {
                    continue;
                };
                if let Some(id) = by_key.get(&old) {
                    if !id.is_empty() && row.navidrome_id != *id {
                        if let Some(mine) = users.by_name.get_mut(&old) {
                            mine.navidrome_id = (*id).to_string();
                        }
                        changed = true;
                    }
                    continue;
                }
                if seen.get(&old) != Some(&row.revision) {
                    continue;
                }
                let moved_to = by_id
                    .get(row.navidrome_id.as_str())
                    .filter(|_| !row.navidrome_id.is_empty())
                    .map(|name| user_key(name));
                users.by_name.remove(&old);
                changed = true;
                match moved_to {
                    Some(new) if !users.by_name.contains_key(&new) => {
                        users.by_name.insert(new.clone(), row);
                        done.renamed.push((old, new));
                    }
                    Some(_) => {}
                    None => done.dropped.push(old),
                }
            }
            if changed {
                users.generation += 1;
            }
            let json = if changed { self.file_json(&users) } else { None };
            (json, users.generation)
        };
        *self.last_verified.lock() = Some(by_key.keys().cloned().collect());
        if let Some(json) = json {
            self.save(json, generation);
        }
        done
    }

    /// Whether Navidrome has the person, as far as the last complete check knows; everyone
    /// before one.
    pub fn is_known(&self, user: &str) -> bool {
        self.last_verified
            .lock()
            .as_ref()
            .is_none_or(|people| people.contains(&user_key(user)))
    }

    fn file_json(&self, users: &Users) -> Option<serde_json::Result<Vec<u8>>> {
        self.path.is_some().then(|| {
            serde_json::to_vec_pretty(&FileOut {
                stamp: users.stamp,
                people: &users.by_name,
            })
        })
    }

    /// Writes one generation of the rows, unless a newer one was written already, through a
    /// temporary file so a crash never leaves half a file.
    fn save(&self, json: serde_json::Result<Vec<u8>>, generation: u64) {
        let Some(path) = &self.path else {
            return;
        };
        let mut written = self.written.lock();
        if generation <= *written {
            return;
        }
        match json {
            Ok(json) => {
                let temp = path.with_extension("json.tmp");
                match std::fs::write(&temp, json).and_then(|()| std::fs::rename(&temp, path)) {
                    Ok(()) => *written = generation,
                    Err(e) => warn!("Could not save the genre list choices: {e}"),
                }
            }
            Err(e) => warn!("Could not save the genre list choices: {e}"),
        }
    }
}

/// The choices as rows keep them: bucket keys in their one spelling, once each, a key never both
/// pinned and blocked (blocked wins), names trimmed and only for known keys, a blank comment none.
fn tidy(mut choices: TasteChoices) -> TasteChoices {
    let keys = |list: Vec<String>| {
        let mut out: Vec<String> = Vec::new();
        for key in list.iter().filter_map(|raw| bucket_key(raw)) {
            if !out.contains(&key) {
                out.push(key);
            }
        }
        out
    };
    choices.blocked = keys(std::mem::take(&mut choices.blocked));
    choices.pinned = keys(std::mem::take(&mut choices.pinned))
        .into_iter()
        .filter(|key| !choices.blocked.contains(key))
        .collect();
    choices.names = std::mem::take(&mut choices.names)
        .into_iter()
        .filter_map(|(key, name)| {
            let name = name.trim().to_string();
            Some((bucket_key(&key)?, name)).filter(|(_, name)| !name.is_empty())
        })
        .collect();
    choices.comment = choices
        .comment
        .map(|comment| comment.trim().to_string())
        .filter(|comment| !comment.is_empty());
    choices
}

/// Where a file that could not be read is kept: beside it, named for when it was moved.
fn broken_name(path: &std::path::Path) -> PathBuf {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let mut name = path.as_os_str().to_owned();
    name.push(format!(".broken-{seconds}"));
    PathBuf::from(name)
}

#[cfg(test)]
#[path = "taste_listener_store_tests.rs"]
mod tests;
