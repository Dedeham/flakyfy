//! Whether each source answers: written by the daily canary and by "Test now", kept in
//! `radio-source-health.json`. Three reds in a row rest a source (Discover Weekly stops asking
//! it) until a check is green again.

use std::collections::BTreeMap;
use std::path::PathBuf;

use chrono::{DateTime, Utc};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tracing::warn;

use crate::services::state_file;

/// Reds in a row that rest a source.
pub const REST_AFTER: u32 = 3;

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Health {
    /// Reds in a row; a green resets it.
    pub reds: u32,
    pub last_error: Option<String>,
    pub last_ok_utc: Option<DateTime<Utc>>,
    pub last_check_utc: Option<DateTime<Utc>>,
}

impl Health {
    pub fn rested(&self) -> bool {
        self.reds >= REST_AFTER
    }

    /// `unknown` before any check, `ok`, `degraded` (one or two reds), `rested`.
    pub fn state(&self) -> &'static str {
        if self.last_check_utc.is_none() {
            "unknown"
        } else if self.rested() {
            "rested"
        } else if self.reds > 0 {
            "degraded"
        } else {
            "ok"
        }
    }
}

pub struct HealthStore {
    path: Option<PathBuf>,
    sources: Mutex<BTreeMap<String, Health>>,
}

impl HealthStore {
    pub fn new(path: Option<PathBuf>) -> Self {
        let sources = path
            .as_ref()
            .and_then(|path| state_file::read_text(path).ok().flatten())
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        HealthStore {
            path,
            sources: Mutex::new(sources),
        }
    }

    pub fn get(&self, source: &str) -> Health {
        self.sources.lock().get(source).cloned().unwrap_or_default()
    }

    pub fn rested(&self, source: &str) -> bool {
        self.get(source).rested()
    }

    /// Records one check: Err(message) is a red.
    pub fn record(&self, source: &str, result: Result<(), &str>, now: DateTime<Utc>) {
        let mut sources = self.sources.lock();
        let health = sources.entry(source.to_string()).or_default();
        health.last_check_utc = Some(now);
        match result {
            Ok(()) => {
                health.reds = 0;
                health.last_error = None;
                health.last_ok_utc = Some(now);
            }
            Err(message) => {
                health.reds = health.reds.saturating_add(1);
                health.last_error = Some(message.to_string());
            }
        }
        let Some(path) = &self.path else { return };
        match serde_json::to_string_pretty(&*sources) {
            Ok(json) => {
                if let Err(e) = state_file::save_atomic(path, &json) {
                    warn!("Source health could not be saved: {e}");
                }
            }
            Err(e) => warn!("Source health could not be saved: {e}"),
        }
    }

    /// When the canary last looked at any source.
    pub fn last_canary(&self) -> Option<DateTime<Utc>> {
        self.sources
            .lock()
            .values()
            .filter_map(|h| h.last_check_utc)
            .max()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_reds_in_a_row_rest_a_source_and_a_green_wakes_it() {
        let store = HealthStore::new(None);
        let now = Utc::now();
        assert_eq!(store.get("deezer").state(), "unknown");
        store.record("deezer", Err("empty"), now);
        store.record("deezer", Err("empty"), now);
        assert_eq!(store.get("deezer").state(), "degraded");
        assert!(!store.rested("deezer"));
        store.record("deezer", Err("empty"), now);
        assert!(store.rested("deezer"));
        assert_eq!(store.get("deezer").last_error.as_deref(), Some("empty"));
        store.record("deezer", Ok(()), now);
        assert_eq!(store.get("deezer").state(), "ok");
        assert!(store.get("deezer").last_error.is_none());
    }

    #[test]
    fn a_green_between_reds_starts_the_count_again() {
        let store = HealthStore::new(None);
        let now = Utc::now();
        store.record("ytm", Err("a"), now);
        store.record("ytm", Err("b"), now);
        store.record("ytm", Ok(()), now);
        store.record("ytm", Err("c"), now);
        assert!(!store.rested("ytm"));
    }

    #[test]
    fn health_is_kept_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("radio-source-health.json");
        HealthStore::new(Some(path.clone())).record("lastFm", Err("down"), Utc::now());
        assert_eq!(HealthStore::new(Some(path)).get("lastFm").reds, 1);
    }
}
