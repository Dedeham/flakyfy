//! Where each downloaded file came from and how it fared, `<config>/accuracy.json`.
//!
//! One provenance record per file (source, Soulseek peer, YouTube video, how it was accepted,
//! date, who asked) and running totals per source and account. The totals outlive the records:
//! a record is dropped past [`MAX_FILES`], its counts stay. Only the totals leave the server.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Datelike};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tracing::warn;

use crate::services::state_file;

/// Provenance records kept, newest first.
pub const MAX_FILES: usize = 3000;
/// Source and account pairs counted; a new pair past this joins its source's unnamed account.
pub const MAX_TOTALS: usize = 500;
/// Flakyfy versions counted; the oldest drops out past this.
pub const MAX_VERSIONS: usize = 20;
/// ISO weeks counted; the oldest drops out past this.
pub const MAX_WEEKS: usize = 26;
/// Acceptance kinds counted; a new one past this joins "Other".
pub const MAX_KINDS: usize = 50;
/// Files listed under "recently marked wrong".
pub const RECENT_WRONG: usize = 20;

/// What a person said about a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Outcome {
    WrongSong,
    WrongVersion,
    Kept,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Provenance {
    pub path: String,
    /// Mornye, Soulseek, YouTube or Lidarr.
    pub source: String,
    /// The Soulseek user who shared it. Never leaves the server.
    pub peer: Option<String>,
    /// The YouTube video it was made from.
    pub video: Option<String>,
    /// How it was accepted, in words.
    pub accepted: Option<String>,
    /// The Flakyfy release that downloaded it.
    pub version: String,
    /// When it landed (ISO 8601, UTC).
    pub at: String,
    /// The account that asked, empty when nobody did.
    pub account: String,
    pub outcome: Option<Outcome>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Total {
    pub source: String,
    pub account: String,
    pub downloads: u64,
    pub wrong_song: u64,
    pub wrong_version: u64,
    pub kept: u64,
}

/// Counts for one version, ISO week or acceptance kind of the download (and one account).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Bucket {
    pub key: String,
    /// Empty in a report: the account is only how the counts are filtered.
    pub account: String,
    pub downloads: u64,
    pub wrong_song: u64,
    pub wrong_version: u64,
    pub kept: u64,
}

/// A file a person marked wrong. No peer, video or path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Recent {
    pub title: String,
    pub source: String,
    pub accepted: Option<String>,
    pub version: String,
    pub at: String,
    pub outcome: Outcome,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    files: Vec<Provenance>,
    totals: Vec<Total>,
    versions: Vec<Bucket>,
    weeks: Vec<Bucket>,
    kinds: Vec<Bucket>,
}

/// What the dashboard reads: the accounts that have any count, and the totals per source (one
/// account's, or everyone's added up).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub accounts: Vec<String>,
    pub sources: Vec<Total>,
    /// Newest version first.
    pub versions: Vec<Bucket>,
    /// Newest week first.
    pub weeks: Vec<Bucket>,
    /// Most downloads first.
    pub kinds: Vec<Bucket>,
    /// Downloads nobody has rated yet.
    pub unrated: u64,
    pub recent_wrong: Vec<Recent>,
}

pub struct AccuracyStore {
    path: PathBuf,
    state: Mutex<Option<State>>,
}

impl AccuracyStore {
    pub fn new(path: impl AsRef<Path>) -> Self {
        AccuracyStore {
            path: path.as_ref().to_path_buf(),
            state: Mutex::new(None),
        }
    }

    /// Records a file that just landed and counts the download.
    pub fn stamp(&self, provenance: Provenance) {
        let mut guard = self.state.lock();
        let state = self.load(&mut guard);
        // The same path again is a new file in its place: the old record's outcome goes with it.
        state.files.retain(|f| f.path != provenance.path);
        let total = Self::total(&mut state.totals, &provenance.source, &provenance.account);
        total.downloads += 1;
        let account = total.account.clone();
        Self::tally(state, &account, &provenance, true, |b| b.downloads += 1);
        state.files.insert(0, provenance);
        state.files.truncate(MAX_FILES);
        self.save(state);
    }

    /// Counts a person's verdict against the file's provenance. The file is found by its path, or
    /// by its file name when the path moved and one record has that name. A second verdict on
    /// the same file replaces the first. False when no record is known.
    pub fn judge(&self, path: &str, outcome: Outcome) -> bool {
        let mut guard = self.state.lock();
        let state = self.load(&mut guard);
        let Some(at) = Self::find(&state.files, path) else {
            return false;
        };
        let file = state.files[at].clone();
        let before = file.outcome;
        if before == Some(outcome) {
            return true;
        }
        let total = Self::total(&mut state.totals, &file.source, &file.account);
        if let Some(before) = before {
            let counter = Self::counter(total, before);
            *counter = counter.saturating_sub(1);
        }
        *Self::counter(total, outcome) += 1;
        let account = total.account.clone();
        // Against the version, week and kind of the download, not of the verdict.
        Self::tally(state, &account, &file, false, |b| {
            if let Some(before) = before {
                let n = Self::bucket_counter(b, before);
                *n = n.saturating_sub(1);
            }
            *Self::bucket_counter(b, outcome) += 1;
        });
        state.files[at].outcome = Some(outcome);
        self.save(state);
        true
    }

    /// The totals per source, for one account or (None) all of them.
    pub fn report(&self, account: Option<&str>) -> Report {
        let mut guard = self.state.lock();
        let state = self.load(&mut guard);
        let mut accounts: Vec<String> = state
            .totals
            .iter()
            .map(|t| t.account.clone())
            .filter(|a| !a.is_empty())
            .collect();
        accounts.sort();
        accounts.dedup();
        let mut sources: Vec<Total> = Vec::new();
        for t in state
            .totals
            .iter()
            .filter(|t| account.is_none_or(|a| t.account == a))
        {
            let at = match sources.iter().position(|s| s.source == t.source) {
                Some(at) => at,
                None => {
                    sources.push(Total {
                        source: t.source.clone(),
                        ..Default::default()
                    });
                    sources.len() - 1
                }
            };
            let row = &mut sources[at];
            row.downloads += t.downloads;
            row.wrong_song += t.wrong_song;
            row.wrong_version += t.wrong_version;
            row.kept += t.kept;
        }
        sources.sort_by(|a, b| b.downloads.cmp(&a.downloads).then(a.source.cmp(&b.source)));
        let rated: u64 = sources
            .iter()
            .map(|s| s.wrong_song + s.wrong_version + s.kept)
            .sum();
        let downloads: u64 = sources.iter().map(|s| s.downloads).sum();
        let mine = |a: &str| account.is_none_or(|x| x == a);
        let fold = |list: &[Bucket]| -> Vec<Bucket> {
            let mut rows: Vec<Bucket> = Vec::new();
            for b in list.iter().filter(|b| mine(&b.account)) {
                let at = match rows.iter().position(|r| r.key == b.key) {
                    Some(at) => at,
                    None => {
                        rows.push(Bucket {
                            key: b.key.clone(),
                            ..Default::default()
                        });
                        rows.len() - 1
                    }
                };
                let row = &mut rows[at];
                row.downloads += b.downloads;
                row.wrong_song += b.wrong_song;
                row.wrong_version += b.wrong_version;
                row.kept += b.kept;
            }
            rows
        };
        let mut versions = fold(&state.versions);
        versions.sort_by(|a, b| b.key.cmp(&a.key));
        let mut weeks = fold(&state.weeks);
        weeks.sort_by(|a, b| b.key.cmp(&a.key));
        let mut kinds = fold(&state.kinds);
        kinds.sort_by(|a, b| b.downloads.cmp(&a.downloads).then(a.key.cmp(&b.key)));
        let recent_wrong = state
            .files
            .iter()
            .filter(|f| mine(&f.account))
            .filter_map(|f| match f.outcome {
                Some(outcome @ (Outcome::WrongSong | Outcome::WrongVersion)) => Some(Recent {
                    title: Path::new(&f.path)
                        .file_name()
                        .map_or_else(|| f.path.clone(), |n| n.to_string_lossy().into_owned()),
                    source: f.source.clone(),
                    accepted: f.accepted.clone(),
                    version: f.version.clone(),
                    at: f.at.clone(),
                    outcome,
                }),
                _ => None,
            })
            .take(RECENT_WRONG)
            .collect();
        Report {
            accounts,
            sources,
            versions,
            weeks,
            kinds,
            unrated: downloads.saturating_sub(rated),
            recent_wrong,
        }
    }

    /// Applies `f` to the file's version, week and acceptance-kind counts. A verdict (`create`
    /// false) only touches counts that exist: a download that dropped out of the bounded lists
    /// does not push a newer one out.
    fn tally(state: &mut State, account: &str, p: &Provenance, create: bool, f: impl Fn(&mut Bucket)) {
        let week = week_of(&p.at);
        let version = if p.version.is_empty() {
            "unknown"
        } else {
            p.version.as_str()
        };
        let kind = p
            .accepted
            .as_deref()
            .filter(|k| !k.is_empty())
            .unwrap_or("Unknown");
        for (list, key, cap, other) in [
            (&mut state.versions, version, MAX_VERSIONS, None),
            (&mut state.weeks, week.as_str(), MAX_WEEKS, None),
            (&mut state.kinds, kind, MAX_KINDS, Some("Other")),
        ] {
            let exists = list.iter().any(|b| b.key == key && b.account == account);
            if exists || create {
                f(Self::bucket(list, key, account, cap, other));
            }
        }
    }

    /// The counts for a key and account, made when new. Past `cap` keys the smallest key is
    /// dropped (versions and weeks sort oldest first) or, with `other`, the key joins that one.
    fn bucket<'a>(
        list: &'a mut Vec<Bucket>,
        key: &str,
        account: &str,
        cap: usize,
        other: Option<&str>,
    ) -> &'a mut Bucket {
        let mut key = key;
        if !list.iter().any(|b| b.key == key) {
            let keys: BTreeSet<&str> = list.iter().map(|b| b.key.as_str()).collect();
            if keys.len() >= cap {
                match other {
                    Some(other) => key = other,
                    None => {
                        let oldest = keys.iter().next().map(|k| k.to_string());
                        if let Some(oldest) = oldest {
                            list.retain(|b| b.key != oldest);
                        }
                    }
                }
            }
        }
        let at = match list.iter().position(|b| b.key == key && b.account == account) {
            Some(at) => at,
            None => {
                list.push(Bucket {
                    key: key.to_string(),
                    account: account.to_string(),
                    ..Default::default()
                });
                list.len() - 1
            }
        };
        &mut list[at]
    }

    fn bucket_counter(b: &mut Bucket, outcome: Outcome) -> &mut u64 {
        match outcome {
            Outcome::WrongSong => &mut b.wrong_song,
            Outcome::WrongVersion => &mut b.wrong_version,
            Outcome::Kept => &mut b.kept,
        }
    }

    fn find(files: &[Provenance], path: &str) -> Option<usize> {
        if let Some(at) = files.iter().position(|f| f.path == path) {
            return Some(at);
        }
        let name = Path::new(path).file_name()?;
        let mut same = files
            .iter()
            .enumerate()
            .filter(|(_, f)| Path::new(&f.path).file_name() == Some(name));
        match (same.next(), same.next()) {
            (Some((at, _)), None) => Some(at),
            _ => None,
        }
    }

    fn total<'a>(totals: &'a mut Vec<Total>, source: &str, account: &str) -> &'a mut Total {
        let account = if totals.len() >= MAX_TOTALS
            && !totals.iter().any(|t| t.source == source && t.account == account)
        {
            ""
        } else {
            account
        };
        let at = match totals
            .iter()
            .position(|t| t.source == source && t.account == account)
        {
            Some(at) => at,
            None => {
                totals.push(Total {
                    source: source.to_string(),
                    account: account.to_string(),
                    ..Default::default()
                });
                totals.len() - 1
            }
        };
        &mut totals[at]
    }

    fn counter(total: &mut Total, outcome: Outcome) -> &mut u64 {
        match outcome {
            Outcome::WrongSong => &mut total.wrong_song,
            Outcome::WrongVersion => &mut total.wrong_version,
            Outcome::Kept => &mut total.kept,
        }
    }

    fn load<'a>(&self, slot: &'a mut Option<State>) -> &'a mut State {
        slot.get_or_insert_with(|| {
            let read = || -> anyhow::Result<State> {
                match state_file::read_text(&self.path)? {
                    Some(json) if !json.trim().is_empty() => Ok(serde_json::from_str(&json)?),
                    _ => Ok(State::default()),
                }
            };
            read().unwrap_or_else(|e| {
                warn!("Accuracy store load failed ({e}); starting fresh");
                State::default()
            })
        })
    }

    fn save(&self, state: &State) {
        match serde_json::to_string(state) {
            Ok(json) => {
                if let Err(e) = state_file::save_atomic(&self.path, &json) {
                    warn!("Accuracy store save failed: {e}");
                }
            }
            Err(e) => warn!("Accuracy store save failed: {e}"),
        }
    }
}

/// The ISO week a download landed in (`2026-W50`), or `unknown` when its date is unreadable.
fn week_of(at: &str) -> String {
    DateTime::parse_from_rfc3339(at).map_or_else(
        |_| "unknown".to_string(),
        |d| {
            let w = d.iso_week();
            format!("{}-W{:02}", w.year(), w.week())
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, source: &str, account: &str) -> Provenance {
        Provenance {
            path: path.into(),
            source: source.into(),
            account: account.into(),
            at: "2026-01-01T00:00:00Z".into(),
            ..Default::default()
        }
    }

    fn store() -> (tempfile::TempDir, AccuracyStore) {
        let dir = tempfile::tempdir().expect("a temp dir");
        let store = AccuracyStore::new(dir.path().join("accuracy.json"));
        (dir, store)
    }

    fn row<'a>(report: &'a Report, source: &str) -> &'a Total {
        report.sources.iter().find(|t| t.source == source).expect("a row")
    }

    #[test]
    fn verdicts_count_against_the_source_that_delivered_the_file() {
        let (_dir, store) = store();
        store.stamp(file("/m/a.flac", "Soulseek", "ann"));
        store.stamp(file("/m/b.flac", "Mornye", "ann"));
        store.stamp(file("/m/c.flac", "Mornye", "bob"));
        assert!(store.judge("/m/a.flac", Outcome::WrongSong));
        assert!(store.judge("/m/b.flac", Outcome::Kept));
        assert!(store.judge("/m/c.flac", Outcome::WrongVersion));
        let all = store.report(None);
        assert_eq!(all.accounts, vec!["ann", "bob"]);
        let soulseek = row(&all, "Soulseek");
        assert_eq!((soulseek.downloads, soulseek.wrong_song), (1, 1));
        let mornye = row(&all, "Mornye");
        assert_eq!((mornye.downloads, mornye.kept, mornye.wrong_version), (2, 1, 1));
        let bob = store.report(Some("bob"));
        assert_eq!(bob.sources.len(), 1);
        assert_eq!(row(&bob, "Mornye").wrong_version, 1);
    }

    #[test]
    fn a_second_verdict_replaces_the_first_and_the_same_one_counts_once() {
        let (_dir, store) = store();
        store.stamp(file("/m/a.flac", "Soulseek", "ann"));
        store.judge("/m/a.flac", Outcome::Kept);
        store.judge("/m/a.flac", Outcome::Kept);
        store.judge("/m/a.flac", Outcome::WrongSong);
        let soulseek = store.report(None).sources[0].clone();
        assert_eq!((soulseek.kept, soulseek.wrong_song), (0, 1));
    }

    #[test]
    fn an_unknown_file_counts_nowhere_and_a_moved_one_is_found_by_its_name() {
        let (_dir, store) = store();
        store.stamp(file("/m/in/a.flac", "YouTube", ""));
        assert!(!store.judge("/m/other.flac", Outcome::Kept));
        assert!(store.judge("/m/out/a.flac", Outcome::Kept));
        assert_eq!(store.report(None).sources[0].kept, 1);
    }

    #[test]
    fn records_are_bounded_but_the_totals_stay() {
        let (_dir, store) = store();
        for n in 0..MAX_FILES + 5 {
            store.stamp(file(&format!("/m/{n}.flac"), "Soulseek", "ann"));
        }
        assert!(!store.judge("/m/0.flac", Outcome::Kept));
        assert_eq!(store.report(None).sources[0].downloads, (MAX_FILES + 5) as u64);
    }

    fn made(path: &str, version: &str, accepted: &str, at: &str) -> Provenance {
        Provenance {
            version: version.into(),
            accepted: Some(accepted.into()),
            at: at.into(),
            ..file(path, "Soulseek", "ann")
        }
    }

    #[test]
    fn verdicts_count_against_the_version_week_and_kind_of_the_download() {
        let (_dir, store) = store();
        store.stamp(made(
            "/m/a.flac",
            "2026.12.01",
            "Check: Confirmed",
            "2026-12-01T10:00:00Z",
        ));
        store.stamp(made(
            "/m/b.flac",
            "2026.12.09",
            "Heart gate: SameTake",
            "2026-12-09T10:00:00Z",
        ));
        store.stamp(made(
            "/m/c.flac",
            "2026.12.09",
            "Heart gate: SameTake",
            "2026-12-09T11:00:00Z",
        ));
        store.judge("/m/a.flac", Outcome::WrongSong);
        store.judge("/m/b.flac", Outcome::WrongVersion);
        store.judge("/m/c.flac", Outcome::Kept);
        store.judge("/m/c.flac", Outcome::WrongSong);
        let r = store.report(None);
        assert_eq!(
            r.versions.iter().map(|b| b.key.as_str()).collect::<Vec<_>>(),
            ["2026.12.09", "2026.12.01"]
        );
        let new = &r.versions[0];
        assert_eq!(
            (new.downloads, new.wrong_song, new.wrong_version, new.kept),
            (2, 1, 1, 0)
        );
        assert_eq!(r.weeks[0].key, "2026-W50");
        assert_eq!(r.weeks[1].key, "2026-W49");
        let gate = r
            .kinds
            .iter()
            .find(|b| b.key == "Heart gate: SameTake")
            .expect("a kind");
        assert_eq!((gate.downloads, gate.wrong_song + gate.wrong_version), (2, 2));
        assert_eq!(r.unrated, 0);
        assert_eq!(r.recent_wrong.len(), 3);
        assert_eq!(r.recent_wrong[0].title, "c.flac");
        assert!(store.report(Some("bob")).versions.is_empty());
    }

    #[test]
    fn unrated_counts_downloads_without_a_verdict() {
        let (_dir, store) = store();
        store.stamp(file("/m/a.flac", "Soulseek", "ann"));
        store.stamp(file("/m/b.flac", "Soulseek", "ann"));
        store.judge("/m/a.flac", Outcome::Kept);
        let r = store.report(None);
        assert_eq!(r.unrated, 1);
        assert!(r.recent_wrong.is_empty());
        assert_eq!(r.versions[0].key, "unknown");
    }

    #[test]
    fn versions_weeks_and_kinds_are_bounded() {
        let (_dir, store) = store();
        for n in 0..MAX_VERSIONS + 3 {
            store.stamp(made(
                &format!("/m/{n}.flac"),
                &format!("v{n:03}"),
                "k",
                "2026-01-01T00:00:00Z",
            ));
        }
        for n in 0..MAX_KINDS + 3 {
            store.stamp(made(
                &format!("/m/k{n}.flac"),
                "v999",
                &format!("kind {n}"),
                "2026-01-01T00:00:00Z",
            ));
        }
        for n in 0..MAX_WEEKS + 3 {
            let at = format!("2025-{:02}-{:02}T00:00:00Z", n / 4 + 1, n % 4 * 7 + 1);
            store.stamp(made(&format!("/m/w{n}.flac"), "v999", "k", &at));
        }
        let r = store.report(None);
        assert!(r.versions.len() <= MAX_VERSIONS);
        assert!(r.weeks.len() <= MAX_WEEKS);
        assert!(r.kinds.len() <= MAX_KINDS + 1);
        assert!(r.kinds.iter().any(|b| b.key == "Other"));
        assert!(!r.versions.iter().any(|b| b.key == "v000"));
    }

    #[test]
    fn an_old_file_without_the_new_fields_still_loads() {
        let (dir, _) = store();
        let old = r#"{"files":[{"path":"/m/a.flac","source":"Mornye","at":"2026-01-01T00:00:00Z"}],
            "totals":[{"source":"Mornye","account":"","downloads":1}]}"#;
        std::fs::write(dir.path().join("accuracy.json"), old).expect("write");
        let store = AccuracyStore::new(dir.path().join("accuracy.json"));
        assert_eq!(store.report(None).unrated, 1);
        assert!(store.judge("/m/a.flac", Outcome::WrongSong));
        let r = store.report(None);
        assert_eq!(r.sources[0].wrong_song, 1);
        assert!(r.versions.is_empty());
        assert_eq!(r.recent_wrong[0].title, "a.flac");
    }

    #[test]
    fn what_was_counted_survives_a_restart() {
        let (dir, store) = store();
        store.stamp(file("/m/a.flac", "Mornye", "ann"));
        store.judge("/m/a.flac", Outcome::WrongSong);
        let again = AccuracyStore::new(dir.path().join("accuracy.json"));
        assert_eq!(row(&again.report(None), "Mornye").wrong_song, 1);
        assert!(again.judge("/m/a.flac", Outcome::WrongSong));
    }
}
