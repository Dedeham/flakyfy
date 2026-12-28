//! Where each install of a person last had the music: the stored rows behind Flakyfy Connect's
//! `places`, the operations that change them, and the stores that keep them (a file under
//! `/app/config` in the app, memory in tests).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;
use tracing::warn;

use super::types::{NowPlayingTrack, PlaybackReport, QueueTrackSummary, RepeatMode};
use crate::services::state_file;

/// The most places kept for one person.
pub const PLACES_MAX: usize = 8;
/// A place not played for this long is left out and pruned.
pub const PLACE_MAX_AGE_MS: i64 = 30 * 24 * 60 * 60 * 1000;

/// One install's place as it is stored: every field the place needs to be resumed, and never
/// the sleep timer or the capabilities.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredPlace {
    pub base_device_id: String,
    pub name: String,
    pub platform: String,
    pub session: i64,
    pub played_ms: i64,
    pub saved_ms: i64,
    pub position_ms: u64,
    pub current: NowPlayingTrack,
    pub queue_track_ids: Vec<String>,
    pub queue_window_offset: usize,
    pub local_track_offsets: Vec<usize>,
    pub queue_count: usize,
    pub queue_tracks: Vec<QueueTrackSummary>,
    pub queue_index: Option<usize>,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    pub radio_seed_id: Option<String>,
    #[serde(default)]
    pub list_serial: Option<i64>,
}

impl StoredPlace {
    /// The place as a paused device's report, for planning a resume.
    pub fn report(&self) -> PlaybackReport {
        PlaybackReport {
            playing: false,
            position_ms: self.position_ms,
            shuffle: self.shuffle,
            repeat: self.repeat,
            current: Some(self.current.clone()),
            queue_index: self.queue_index,
            queue_count: self.queue_count,
            queue_window_offset: self.queue_window_offset,
            queue_track_ids: Some(self.queue_track_ids.clone()),
            local_track_offsets: Some(self.local_track_offsets.clone()),
            queue_tracks: Some(self.queue_tracks.clone()),
            radio_seed_id: self.radio_seed_id.clone(),
            ..PlaybackReport::default()
        }
    }
}

/// A change to a person's places, applied in the order the hub made it.
#[derive(Debug, Clone, PartialEq)]
pub enum PlaceOp {
    /// Writes the whole place unless a newer one is already stored, then prunes the person.
    Put {
        username: String,
        place: StoredPlace,
    },
    /// Moves a stored place's position and times unless a newer one is already stored.
    Position {
        username: String,
        base_device_id: String,
        track_id: Option<String>,
        position_ms: u64,
        saved_ms: i64,
        played_ms: i64,
    },
    Delete {
        username: String,
        base_device_id: String,
    },
    Purge {
        username: String,
    },
}

impl PlaceOp {
    pub fn username(&self) -> &str {
        match self {
            PlaceOp::Put { username, .. }
            | PlaceOp::Position { username, .. }
            | PlaceOp::Delete { username, .. }
            | PlaceOp::Purge { username } => username,
        }
    }
}

/// Why a person's places could not be read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PlaceError {
    #[error("the place store is closed")]
    Closed,
    #[error("the place store failed: {0}")]
    Store(String),
}

/// Where places are kept. `apply` never waits: the ops are queued in the caller's order.
#[async_trait]
pub trait PlaceStore: Send + Sync {
    /// Starts whatever applies the ops; the hub calls it once it holds the store.
    fn start(&self) {}
    fn apply(&self, op: PlaceOp);
    /// The person's places, after every op applied before this call.
    async fn read(&self, username: &str) -> Result<Vec<StoredPlace>, PlaceError>;
    /// Applies every op queued so far; ops after it are dropped.
    async fn close(&self);
}

fn user_key(username: &str) -> String {
    username.trim().to_ascii_lowercase()
}

/// Places in memory, applied at once in the caller's task, with the same rules as the file
/// store. Hub tests use it on paused time.
#[derive(Default)]
pub struct MemoryPlaceStore {
    rows: Mutex<HashMap<String, Vec<StoredPlace>>>,
    ops: Mutex<Vec<PlaceOp>>,
    failing: AtomicBool,
    closed: AtomicBool,
}

impl MemoryPlaceStore {
    pub fn new() -> Arc<Self> {
        Arc::new(MemoryPlaceStore::default())
    }

    /// Every op applied so far, oldest first.
    pub fn ops(&self) -> Vec<PlaceOp> {
        self.ops.lock().clone()
    }

    /// Every op applied since the last call.
    pub fn take_ops(&self) -> Vec<PlaceOp> {
        std::mem::take(&mut *self.ops.lock())
    }

    /// Makes every read fail until called with `false`.
    pub fn fail_reads(&self, failing: bool) {
        self.failing.store(failing, Ordering::SeqCst);
    }

    /// The person's stored places now.
    pub fn rows(&self, username: &str) -> Vec<StoredPlace> {
        self.rows
            .lock()
            .get(&user_key(username))
            .cloned()
            .unwrap_or_default()
    }
}

#[async_trait]
impl PlaceStore for MemoryPlaceStore {
    fn apply(&self, op: PlaceOp) {
        if self.closed.load(Ordering::SeqCst) {
            return;
        }
        apply_in_memory(&mut self.rows.lock(), &op);
        self.ops.lock().push(op);
    }

    async fn read(&self, username: &str) -> Result<Vec<StoredPlace>, PlaceError> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(PlaceError::Closed);
        }
        if self.failing.load(Ordering::SeqCst) {
            return Err(PlaceError::Store("reads are failing".into()));
        }
        Ok(self.rows(username))
    }

    async fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
    }
}

fn apply_in_memory(rows: &mut HashMap<String, Vec<StoredPlace>>, op: &PlaceOp) {
    let person = rows.entry(user_key(op.username())).or_default();
    match op {
        PlaceOp::Put { place, .. } => {
            match person
                .iter_mut()
                .find(|p| p.base_device_id == place.base_device_id)
            {
                Some(stored) if place.saved_ms >= stored.saved_ms => *stored = place.clone(),
                Some(_) => {}
                None => person.push(place.clone()),
            }
            person.retain(|p| p.played_ms >= place.saved_ms - PLACE_MAX_AGE_MS);
            person.sort_by_key(|p| std::cmp::Reverse(p.played_ms));
            person.truncate(PLACES_MAX);
        }
        PlaceOp::Position {
            base_device_id,
            position_ms,
            saved_ms,
            played_ms,
            ..
        } => {
            if let Some(stored) = person
                .iter_mut()
                .find(|p| p.base_device_id == *base_device_id && *saved_ms >= p.saved_ms)
            {
                stored.position_ms = *position_ms;
                stored.saved_ms = *saved_ms;
                stored.played_ms = *played_ms;
            }
        }
        PlaceOp::Delete { base_device_id, .. } => person.retain(|p| p.base_device_id != *base_device_id),
        PlaceOp::Purge { .. } => person.clear(),
    }
}

/// Places in `connect-places.json`: held in memory, written on a timer when they changed and
/// once more on shutdown. A file that cannot be read is set aside and the store starts empty.
pub struct FilePlaceStore {
    path: PathBuf,
    inner: Mutex<FileRows>,
    flush_lock: Mutex<()>,
    closed: AtomicBool,
}

struct FileRows {
    rows: HashMap<String, Vec<StoredPlace>>,
    dirty: bool,
}

impl FilePlaceStore {
    const FLUSH_INTERVAL: Duration = Duration::from_secs(15);

    pub fn new(path: PathBuf) -> Self {
        let mut rows = HashMap::new();
        if path.exists() {
            match Self::load(&path) {
                Ok(loaded) => rows = loaded,
                Err(e) => {
                    warn!("The saved Connect places could not be read ({e}); starting over");
                    crate::services::library::notice_queue::set_aside(&path);
                }
            }
        }
        FilePlaceStore {
            path,
            inner: Mutex::new(FileRows { rows, dirty: false }),
            flush_lock: Mutex::new(()),
            closed: AtomicBool::new(false),
        }
    }

    fn load(path: &Path) -> anyhow::Result<HashMap<String, Vec<StoredPlace>>> {
        Ok(serde_json::from_str(&state_file::read_all_text(path)?)?)
    }

    /// Writes the places if they changed. The snapshot is taken inside the flush lock, so an
    /// older one never lands after a newer one.
    pub fn flush(&self) {
        let _flushing = self.flush_lock.lock();
        let json = {
            let mut inner = self.inner.lock();
            if !inner.dirty {
                return;
            }
            inner.dirty = false;
            serde_json::to_string(&inner.rows)
        };
        let written = json
            .map_err(std::io::Error::from)
            .and_then(|json| state_file::save_private(&self.path, &json));
        if let Err(e) = written {
            self.inner.lock().dirty = true;
            warn!("The Connect places could not be written: {e}");
        }
    }

    /// The flush timer, and a flush on shutdown, as a worker.
    pub async fn run_flusher(self: Arc<Self>, token: CancellationToken) -> anyhow::Result<()> {
        let store = self.clone();
        state_file::flush_every(Self::FLUSH_INTERVAL, token, Arc::new(move || store.flush())).await
    }
}

#[async_trait]
impl PlaceStore for FilePlaceStore {
    fn apply(&self, op: PlaceOp) {
        if self.closed.load(Ordering::SeqCst) {
            return;
        }
        let mut inner = self.inner.lock();
        apply_in_memory(&mut inner.rows, &op);
        let key = user_key(op.username());
        if inner.rows.get(&key).is_some_and(Vec::is_empty) {
            inner.rows.remove(&key);
        }
        inner.dirty = true;
    }

    async fn read(&self, username: &str) -> Result<Vec<StoredPlace>, PlaceError> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(PlaceError::Closed);
        }
        let inner = self.inner.lock();
        Ok(inner.rows.get(&user_key(username)).cloned().unwrap_or_default())
    }

    async fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.flush();
    }
}
