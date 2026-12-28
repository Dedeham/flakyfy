//! The one-time YouTube check of the library (`<config>/youtube-check.json`).
//!
//! Every song already in the library that AcoustID cannot vouch for is compared with its YouTube
//! preview, once, after a person starts it from the dashboard, the way a new download is
//! ([`preview_check`]). A song AcoustID confirms, by the library tag check's last answer or a
//! lookup of its own, is passed over quickly. A song that sounds nothing like a preview that can
//! be believed becomes a Review question, or adds that to an open question AcoustID could not
//! settle; nothing is ever changed or removed. It goes a few songs an hour, only while nothing
//! is downloading, only of whoever keeps the library, and carries on where it stopped after a
//! restart: the files are walked once in order and the cursor is the only memory a run needs. The
//! walk and the tags are read off the runtime's threads, and no song may take longer than
//! [`LibraryYoutubeCheck::CHECK_TIMEOUT`]. A shim that could not answer is not an answer and is
//! tried again, but not for ever: a song that cannot be answered after two rests, while the shim
//! itself answers, is counted as having no copy.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use flakyfy_core::common::Clock;
use flakyfy_core::fingerprint::heart_gate::{AcquisitionOrigin, HeardRecording};
use flakyfy_core::fingerprint::keyless::KeylessSays;
use flakyfy_core::fingerprint::verification::{InconclusiveReason, VerificationResult};
use flakyfy_core::json::datetime;
use flakyfy_core::models::domain::Song;
use flakyfy_core::settings::SettingsStore;
use flakyfy_core::soulseek::soulseek_metadata_service::{RoutingKind, SoulseekRouting};
use flakyfy_media::audio::AudioFingerprinter;
use flakyfy_media::tags::TagFile;
use futures::FutureExt;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;
use tracing::{error, info, warn};

use super::IReviewSweepVerifier;
use super::library_action_policy::{LibraryActionPolicy, RunCaller};
use super::library_identity_sweep::{IdentitySweepStore, stamp_of};
use super::library_review_sweep_worker::{
    LibraryReviewSweepWorker, Outcome, PreviewWitness, Replacing, SweptFile,
};
use super::navidrome_song_path_resolver::get_full_path;
use super::notice_queue::{NoticeOrigin, NoticeQueue};
use super::quality_upgrade_worker::compare_ordinal;
use super::unsure_songs::{HeardVideo, RuleAction, UnsureReason, UnsureStore, videos_disagree};
use crate::services::common::IAcquisitionActivity;
use crate::services::family::{LibraryScope, ScopeResolver, ScopeView};
use crate::services::fingerprint::DownloadVerificationService;
use crate::services::fingerprint::download_verification_service::{KeylessAsk, KeylessRead, LabelSource};
use crate::services::fingerprint::preview_check::{
    self, FILE_SECONDS, Heard, LENGTH_SLACK_SECONDS, PreviewFacts, PreviewFailure, PreviewRequest,
    PreviewSource,
};
use crate::services::library::library_walk;
use crate::services::soulseek::ExternalIdRegistry;
use crate::services::state_file;
use crate::services::you_tube::YouTubeResolver;
use crate::services::you_tube::you_tube_resolver::{Failure, Lookup};

/// What AcoustID says of one library file.
#[derive(Debug, Clone, PartialEq)]
enum AcoustIdAnswer {
    /// It is the song its tags say: no second opinion needed. `stored` when the tag check said so.
    Confirmed { stored: bool },
    /// It could not be asked this time (its lane was full, or it did not answer).
    NoAnswer,
    /// fpcalc cannot read the file, so there is nothing to compare either.
    Unreadable,
    /// AcoustID cannot vouch for it, or doubts it, or there is no AcoustID to ask (None).
    Unsettled(Option<VerificationResult>),
}

/// What the preview says of one library file.
#[derive(Debug, Clone, PartialEq)]
pub enum Compared {
    /// Nothing to compare with: no video for the song, a file fpcalc cannot read, or too little
    /// audio. An answer: asking again would not change it.
    NoCopy,
    /// The shim did not answer or did not send the preview. Not an answer: tried again.
    Unavailable,
    /// The shim's background lane was full. Waited out without counting against the song or the
    /// shim.
    Busy,
    /// fpcalc could not read the library file. Tried again a few times, then it has no copy.
    FileUnreadable,
    /// The two were compared ([`preview_check::judge`]). `album_agrees` when the preview is a
    /// YouTube Music row from the file's own album, the only kind that may replace it.
    Heard {
        heard: Heard,
        bit_error: f64,
        album_agrees: bool,
        /// The video it was compared with, kept when the check could not say.
        video: Option<Box<HeardVideo>>,
    },
}

/// What the catalog's clip (or the file's ISRC) says of one library file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CatalogSays {
    /// It is the song: settled, no question and no YouTube.
    Song,
    /// It is another song or another take: a Review question, nothing changed.
    Another,
    /// No clip, no ISRC answer or no way to ask: the YouTube comparison goes on.
    Unknown,
}

/// The keyless clip and ISRC read a download is given, asked of a library file.
#[async_trait]
pub trait CatalogClipRead: Send + Sync {
    async fn read(&self, path: &Path, song: &Song) -> CatalogSays;
}

#[async_trait]
impl CatalogClipRead for DownloadVerificationService {
    async fn read(&self, path: &Path, song: &Song) -> CatalogSays {
        let Some(path) = path.to_str() else {
            return CatalogSays::Unknown;
        };
        if !(self.keyless_shipped() || self.second_opinion_shipped()) {
            return CatalogSays::Unknown;
        }
        let routing = SoulseekRouting {
            kind: RoutingKind::Song,
            artist: Some(song.artist.clone()),
            title: Some(song.title.clone()),
            album: (!song.album.is_empty()).then(|| song.album.clone()),
            duration: song.duration,
            isrc: song.isrc.clone(),
            ..Default::default()
        };
        let r = HeardRecording {
            title: song.title.clone(),
            artist: song.artist.clone(),
            names_only: true,
            ..Default::default()
        };
        let read = self
            .keyless_read(&KeylessAsk {
                routing: &routing,
                expected: song.duration.filter(|seconds| *seconds > 0),
                r: &r,
                // Nobody waits for a library song: the background lane.
                origin: Some(AcquisitionOrigin::Replacement),
                path,
                labels: &LabelSource::TheFile,
            })
            .await;
        catalog_says(read)
    }
}

/// What a read settles for a library file. An ISRC tag alone is no sound (a ripper's copied or wrong
/// tag passes it with just the length), and this check exists to find wrong audio: only the clip
/// settles a song, an ISRC match goes on to the YouTube comparison.
fn catalog_says(read: KeylessRead) -> CatalogSays {
    match read {
        KeylessRead::Says(KeylessSays::Song) => CatalogSays::Song,
        KeylessRead::Says(KeylessSays::NotTheSong { .. }) => CatalogSays::Another,
        KeylessRead::Says(KeylessSays::Isrc { .. } | KeylessSays::Neither) | KeylessRead::Wait(_) => {
            CatalogSays::Unknown
        }
    }
}

/// What the check asks of YouTube, behind a seam so tests need no shim and no fpcalc.
#[async_trait]
pub trait YoutubeChecker: Send + Sync {
    /// The file of `song` against the song's YouTube preview.
    async fn check(&self, path: &Path, song: &Song) -> Compared;

    /// Whether the shim answers at all, so a song is never given up on for an outage.
    async fn shim_answers(&self) -> bool {
        true
    }

    /// The file of `song` against other videos of it than those in `skip`, for a song the check
    /// could not settle. Empty when there is no other to compare with.
    async fn another_look(&self, _path: &Path, _song: &Song, _skip: &[String]) -> Vec<HeardVideo> {
        Vec::new()
    }
}

/// [`hear`] with the app's fingerprinter, shim and settings.
pub struct AppYoutubeChecker {
    pub fingerprinter: Arc<AudioFingerprinter>,
    pub youtube: Arc<YouTubeResolver>,
    pub settings: Arc<SettingsStore>,
    /// The registry, whose take store names the videos never compared with a song's file.
    pub takes: Option<Arc<ExternalIdRegistry>>,
}

impl AppYoutubeChecker {
    /// The videos the takes of the track the file's ISRC names mark; none without an ISRC.
    fn marked(&self, song: &Song) -> Vec<String> {
        match (&self.takes, song.isrc.as_deref()) {
            (Some(registry), Some(isrc)) => registry.other_takes().for_isrc(isrc).videos,
            _ => Vec::new(),
        }
    }
}

#[async_trait]
impl YoutubeChecker for AppYoutubeChecker {
    async fn check(&self, path: &Path, song: &Song) -> Compared {
        let seconds = file_seconds(path).await;
        let marked = self.marked(song);
        let request = PreviewRequest {
            artist: &song.artist,
            title: &song.title,
            seconds,
            video_id: None,
            trusted_video: false,
            marked: &marked,
            background: true,
        };
        let preview = match self.youtube.find(&request).await {
            Ok(Some(preview)) => preview,
            // Both lookups answered and neither had the song.
            Ok(None) => return Compared::NoCopy,
            // The shim said its lane is full: waited out.
            Err(Failure::Busy | Failure::RateLimited { .. }) => return Compared::Busy,
            // A lookup could not answer: not an answer, so the song is tried again.
            Err(Failure::Unreachable | Failure::Other) => return Compared::Unavailable,
            Err(Failure::Gone | Failure::Refused) => return Compared::Unavailable,
        };
        let timeout = self
            .settings
            .current()
            .soulseek
            .effective_fingerprint_timeout_seconds();
        hear(
            self.youtube.as_ref(),
            &self.fingerprinter,
            path,
            &request,
            &song.album,
            preview,
            timeout,
        )
        .await
    }

    async fn shim_answers(&self) -> bool {
        self.youtube.busy().await.is_some()
    }

    async fn another_look(&self, path: &Path, song: &Song, skip: &[String]) -> Vec<HeardVideo> {
        let seconds = file_seconds(path).await;
        let marked = self.marked(song);
        let request = PreviewRequest {
            artist: &song.artist,
            title: &song.title,
            seconds,
            video_id: None,
            marked: &marked,
            background: true,
            trusted_video: false,
        };
        let timeout = self
            .settings
            .current()
            .soulseek
            .effective_fingerprint_timeout_seconds();
        let query = format!("{} {}", song.artist, song.title);
        let mut skip = skip.to_vec();
        let mut heard = Vec::new();
        // Most videos that turned out to be the song were other YouTube Music rows, so those
        // first, then what a search ranks next.
        let mut rows = self
            .youtube
            .music_rows_for_song(&song.artist, &song.title)
            .await
            .into_iter();
        for _ in 0..LibraryYoutubeCheck::ANOTHER_LOOK_VIDEOS {
            let row = rows.find(|row| {
                !row.video_id.is_empty()
                    && !skip.contains(&row.video_id)
                    && row
                        .duration
                        .zip(seconds)
                        .is_none_or(|(got, want)| (got - want).abs() <= 30)
            });
            let hit = match row {
                Some(row) => row,
                None => match self.youtube.search_ranked(&query, seconds, &skip).await {
                    Lookup::Found(hit) if !hit.video_id.is_empty() => hit,
                    _ => break,
                },
            };
            skip.push(hit.video_id.clone());
            let channel = hit.channel.clone();
            let facts = PreviewFacts::from_hit(hit, channel);
            let answer = hear(
                self.youtube.as_ref(),
                &self.fingerprinter,
                path,
                &request,
                &song.album,
                facts,
                timeout,
            )
            .await;
            if let Compared::Heard {
                video: Some(video), ..
            } = answer
            {
                heard.push(*video);
            }
        }
        heard
    }
}

/// The length narrows YouTube Music's rows to the song's own and says whether the preview can be
/// believed; a file that does not say how long it is is looked up by its names.
async fn file_seconds(path: &Path) -> Option<i32> {
    let owned = path.to_path_buf();
    tokio::task::spawn_blocking(move || {
        TagFile::open(&owned)
            .ok()
            .map(|file| file.duration_seconds())
            .filter(|seconds| *seconds > 0)
    })
    .await
    .ok()
    .flatten()
}

/// The file at `path`, tagged with `album`, against `preview`, as [`preview_check::check`] compares
/// a download, with a shim that did not send the preview told apart from there being nothing to
/// compare. The preview is fetched in the shim's background lane, so a play never waits behind it.
pub async fn hear(
    source: &dyn PreviewSource,
    fingerprinter: &AudioFingerprinter,
    path: &Path,
    request: &PreviewRequest<'_>,
    album: &str,
    mut preview: PreviewFacts,
    timeout_seconds: i32,
) -> Compared {
    let Some(file) = fingerprinter
        .raw_fingerprint(path, FILE_SECONDS, timeout_seconds)
        .await
    else {
        return Compared::FileUnreadable;
    };
    let heard = match preview_check::fingerprint_preview(
        source,
        fingerprinter,
        &preview.video_id,
        timeout_seconds,
        true,
    )
    .await
    {
        Ok(heard) => heard,
        // A shim whose lane was full is waited out; one that did not send it is asked again later.
        Err(PreviewFailure::Busy) => return Compared::Busy,
        Err(PreviewFailure::NotSent) => return Compared::Unavailable,
        // A preview that cannot be read will not become readable.
        Err(PreviewFailure::Unreadable) => return Compared::NoCopy,
    };
    if preview.seconds.is_none_or(|s| s <= 0) {
        preview.seconds = Some(heard.seconds.round() as i32);
    }
    let Some(comparison) = preview_check::compare(&file.items, &heard.items) else {
        return Compared::NoCopy;
    };
    let trusted = preview_check::trustworthy(request, &preview);
    let verdict = preview_check::judge(&comparison, trusted);
    info!(
        "YouTube check: '{} - {}' against video {}: {:.3} of its bits differ, {verdict:?}{}",
        request.artist,
        request.title,
        preview.video_id,
        comparison.bit_error,
        if trusted {
            ""
        } else {
            " (a preview that may not be the song)"
        }
    );
    let album_agrees = LibraryReviewSweepWorker::preview_album_agrees(preview.album.as_deref(), album);
    let length_off = matches!(
        (request.seconds, preview.seconds),
        (Some(want), Some(got)) if want > 0 && got > 0 && (want - got).abs() > LENGTH_SLACK_SECONDS
    );
    let reason = if trusted {
        UnsureReason::Between
    } else if length_off {
        UnsureReason::Length
    } else {
        UnsureReason::Name
    };
    Compared::Heard {
        heard: verdict,
        bit_error: comparison.bit_error,
        album_agrees,
        video: Some(Box::new(HeardVideo {
            video_id: preview.video_id,
            title: preview.title,
            artist: preview.artist,
            album: preview.album,
            seconds: preview.seconds,
            bit_error: comparison.bit_error,
            offset_seconds: comparison.offset_seconds,
            trusted,
            reason,
            rejected: false,
        })),
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct YoutubeCheckState {
    /// A run is going: started from the dashboard and not yet finished.
    #[serde(default)]
    pub running: bool,
    #[serde(default)]
    pub paused: bool,
    /// Library-relative path of the last file dealt with this run; empty at its start.
    #[serde(default, deserialize_with = "state_file::null_as_default")]
    pub cursor: String,
    #[serde(default)]
    pub total: i32,
    /// Songs looked at this run.
    #[serde(default)]
    pub done: i32,
    /// Questions raised.
    #[serde(default)]
    pub asked: i32,
    /// Songs replaced through Wrong song instead of asked about (`YoutubeCheckAutoReplace`).
    #[serde(default)]
    pub replaced: i32,
    /// Songs that sound like their preview.
    #[serde(default)]
    pub alike: i32,
    /// Songs neither alike nor clearly another song (another version, or a preview that may not
    /// be the song): left alone.
    #[serde(default)]
    pub unsure: i32,
    /// Songs with no preview to compare with, or no names to look one up by.
    #[serde(default)]
    pub no_copy: i32,
    /// Songs AcoustID confirms, so not compared with YouTube.
    #[serde(default)]
    pub known: i32,
    #[serde(default, with = "datetime::utc_option")]
    pub started_utc: Option<DateTime<Utc>>,
    #[serde(default, with = "datetime::utc_option")]
    pub finished_utc: Option<DateTime<Utc>>,
}

struct StoreInner {
    state: YoutubeCheckState,
    dirty: bool,
}

/// youtube-check.json, written by [`YoutubeCheckStore::run_flusher`] every few seconds, not on
/// every change, and at once when a run starts, pauses or finishes.
pub struct YoutubeCheckStore {
    path: Option<PathBuf>,
    inner: Mutex<StoreInner>,
    flush_lock: Mutex<()>,
}

impl YoutubeCheckStore {
    pub const FLUSH_INTERVAL: Duration = Duration::from_secs(5);

    /// A store kept in `path` (None keeps it in memory). A file that cannot be read is set aside
    /// as `<file>.corrupt-<ticks>` and the check starts over.
    pub fn new(path: Option<PathBuf>) -> Self {
        let mut state = YoutubeCheckState::default();
        if let Some(path) = &path
            && path.exists()
        {
            match Self::load(path) {
                Ok(loaded) => state = loaded,
                Err(e) => {
                    warn!("YouTube check state could not be read ({e}); starting over");
                    super::notice_queue::set_aside(path);
                }
            }
        }
        YoutubeCheckStore {
            path,
            inner: Mutex::new(StoreInner { state, dirty: false }),
            flush_lock: Mutex::new(()),
        }
    }

    fn load(path: &Path) -> anyhow::Result<YoutubeCheckState> {
        let text = state_file::read_all_text(path)?;
        Ok(serde_json::from_str::<Option<YoutubeCheckState>>(&text)?.unwrap_or_default())
    }

    pub fn read<T>(&self, read: impl FnOnce(&YoutubeCheckState) -> T) -> T {
        read(&self.inner.lock().state)
    }

    /// Changes the state in memory; it reaches the disk on the next timer tick or [`Self::flush`].
    pub fn update(&self, change: impl FnOnce(&mut YoutubeCheckState)) {
        let mut inner = self.inner.lock();
        change(&mut inner.state);
        inner.dirty = true;
    }

    /// Writes the state if it changed. The snapshot is taken inside the same lock as the write,
    /// so an older snapshot can never land after a newer one.
    pub fn flush(&self) -> bool {
        let Some(path) = self.path.as_deref() else {
            return true;
        };
        let _flushing = self.flush_lock.lock();
        let json = {
            let mut inner = self.inner.lock();
            if !inner.dirty {
                return true;
            }
            inner.dirty = false;
            flakyfy_core::json::to_string(&inner.state)
        };
        match state_file::save_atomic(path, &json) {
            Ok(()) => true,
            Err(e) => {
                self.inner.lock().dirty = true;
                warn!("YouTube check state could not be written: {e}");
                false
            }
        }
    }

    /// The flush timer, and the last flush on shutdown, as a worker.
    pub async fn run_flusher(self: Arc<Self>, token: CancellationToken) -> anyhow::Result<()> {
        let store = self.clone();
        state_file::flush_every(
            Self::FLUSH_INTERVAL,
            token,
            Arc::new(move || {
                store.flush();
            }),
        )
        .await
    }
}

impl Drop for YoutubeCheckStore {
    fn drop(&mut self) {
        self.flush();
    }
}

/// What the dashboard shows of the check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct YoutubeCheckStatus {
    pub state: String,
    pub reason: Option<String>,
    pub running: bool,
    pub paused: bool,
    pub position: usize,
    pub total: i32,
    pub done: i32,
    pub asked: i32,
    pub replaced: i32,
    pub alike: i32,
    pub unsure: i32,
    pub no_copy: i32,
    pub known: i32,
    pub open: usize,
    pub keeper: Option<String>,
    pub per_hour: i32,
    pub started_utc: Option<DateTime<Utc>>,
    pub finished_utc: Option<DateTime<Utc>>,
}

/// Compares every library song with its YouTube preview, once.
pub struct LibraryYoutubeCheck {
    store: Arc<YoutubeCheckStore>,
    notices: Arc<NoticeQueue>,
    checker: Arc<dyn YoutubeChecker>,
    /// The catalog's clip, read before YouTube is asked; set once the service exists.
    clip: OnceLock<Arc<dyn CatalogClipRead>>,
    activity: Arc<dyn IAcquisitionActivity>,
    settings: Arc<SettingsStore>,
    music_root: Box<dyn Fn() -> String + Send + Sync>,
    clock: Clock,
    /// With Family on, the check keeps to the shared library: a member's own songs are never
    /// asked about.
    scope: Option<ScopeResolver>,
    /// The library tag check's answers, read first: a song it heard AcoustID confirm, unchanged
    /// since, needs no lookup of its own.
    identities: Option<Arc<IdentitySweepStore>>,
    /// AcoustID, asked about a song the tag check has not confirmed. None, or not ready (no key,
    /// downloads not checked), compares every song with YouTube.
    acoustid: Option<Arc<dyn IReviewSweepVerifier>>,
    /// The review sweep, whose rule and steps replace a song the check clearly hears as another
    /// when `YoutubeCheckAutoReplace` is on. None only ever asks.
    replacing: Option<Arc<LibraryReviewSweepWorker>>,
    /// The songs it could not settle, for a person to hear and answer.
    unsure: Arc<UnsureStore>,

    files: Mutex<Option<Arc<Vec<String>>>>,
    /// Changes when a run starts, so work in flight for the last one drops its result.
    generation: AtomicI32,
    unavailable_in_a_row: AtomicI32,
    /// The song fpcalc could not read, and how many times in a row.
    unreadable_tries: Mutex<(String, i32)>,
    /// Lookups in a row AcoustID did not answer for the song at the cursor.
    lookup_misses: AtomicI32,
    /// Start and Carry on cut a rest short.
    wake: Notify,
    /// The song YouTube could not be asked about, and how many rests it has cost.
    stuck: Mutex<(String, i32)>,
    hold: Mutex<(String, Option<String>)>,
}

impl LibraryYoutubeCheck {
    pub const MAX_OPEN_QUESTIONS: usize = 50;
    /// Answers in a row YouTube Music or the shim could not give before the check rests.
    pub const MAX_UNAVAILABLE_IN_A_ROW: i32 = 5;
    pub const REST_WHEN_UNAVAILABLE: Duration = Duration::from_secs(3600);
    /// Rests one song may cost before it is counted as having no copy, so a video that never plays
    /// (region-locked, age-gated) cannot hold the whole run.
    pub const MAX_RESTS_PER_SONG: i32 = 2;
    /// The longest one song may take, every lookup, read and fingerprint together, so nothing
    /// that hangs can hold the check. One that takes longer counts as the shim not answering.
    pub const CHECK_TIMEOUT: Duration = Duration::from_secs(300);
    pub const IDLE_CHECK: Duration = Duration::from_secs(60);
    pub const BUSY_CHECK: Duration = Duration::from_secs(30);
    /// The rest after a song AcoustID confirmed through its own lookup: the hourly number counts
    /// songs compared with YouTube, and a lookup is a fingerprint and one AcoustID request.
    pub const KNOWN_STEP: Duration = Duration::from_secs(10);
    /// The rest after a song the tag check already confirmed: no work was done for it.
    pub const STORED_STEP: Duration = Duration::from_secs(1);
    /// Lookups AcoustID may miss for one song (its lane was full) before the song is compared
    /// with YouTube anyway.
    pub const MAX_LOOKUP_MISSES: i32 = 3;
    /// Reads of one song fpcalc may fail before it is counted as having no copy.
    pub const MAX_UNREADABLE_TRIES: i32 = 3;
    /// How many more videos one further look at an unsure song compares.
    pub const ANOTHER_LOOK_VIDEOS: usize = 3;

    pub fn new(
        store: Arc<YoutubeCheckStore>,
        notices: Arc<NoticeQueue>,
        checker: Arc<dyn YoutubeChecker>,
        activity: Arc<dyn IAcquisitionActivity>,
        settings: Arc<SettingsStore>,
        music_root: Box<dyn Fn() -> String + Send + Sync>,
        clock: Clock,
    ) -> Self {
        LibraryYoutubeCheck {
            store,
            notices,
            checker,
            clip: OnceLock::new(),
            activity,
            settings,
            music_root,
            clock,
            scope: None,
            identities: None,
            acoustid: None,
            replacing: None,
            unsure: Arc::new(UnsureStore::new(None)),
            files: Mutex::new(None),
            generation: AtomicI32::new(0),
            unavailable_in_a_row: AtomicI32::new(0),
            unreadable_tries: Mutex::new((String::new(), 0)),
            lookup_misses: AtomicI32::new(0),
            wake: Notify::new(),
            stuck: Mutex::new((String::new(), 0)),
            hold: Mutex::new(("Idle".to_string(), None)),
        }
    }

    /// Hands over the clip reader once the verification service exists.
    pub fn set_clip(&self, clip: Arc<dyn CatalogClipRead>) {
        let _ = self.clip.set(clip);
    }

    pub fn with_library_scope(mut self, scope: ScopeResolver) -> Self {
        self.scope = Some(scope);
        self
    }

    /// Songs AcoustID confirms are passed over: by the tag check's answers in `identities`, else
    /// by a lookup through `acoustid`.
    pub fn with_acoustid(
        mut self,
        identities: Arc<IdentitySweepStore>,
        acoustid: Arc<dyn IReviewSweepVerifier>,
    ) -> Self {
        self.identities = Some(identities);
        self.acoustid = Some(acoustid);
        self
    }

    /// Replacing by the review sweep's rule, behind `YoutubeCheckAutoReplace`.
    pub fn with_replacing(mut self, sweep: Arc<LibraryReviewSweepWorker>) -> Self {
        self.replacing = Some(sweep);
        self
    }

    /// Where the songs it could not settle are kept.
    pub fn with_unsure_store(mut self, unsure: Arc<UnsureStore>) -> Self {
        self.unsure = unsure;
        self
    }

    pub fn store(&self) -> &Arc<YoutubeCheckStore> {
        &self.store
    }

    pub fn unsure(&self) -> &Arc<UnsureStore> {
        &self.unsure
    }

    /// The full path of a library-relative one.
    pub fn full_path_of(&self, relative: &str) -> String {
        full_path(&(self.music_root)(), relative)
    }

    /// Compares the unsure song `id` with videos it was not compared with yet. How many were
    /// found, None when there is no such song or file.
    pub async fn look_again(&self, id: u64) -> Option<usize> {
        let song = self.unsure.song(id)?;
        let full = self.full_path_of(&song.path);
        let read = full.clone();
        let swept = tokio::task::spawn_blocking(move || {
            std::fs::metadata(&read)
                .is_ok_and(|m| m.is_file())
                .then(|| LibraryReviewSweepWorker::read_tags(&read))
        })
        .await
        .ok()
        .flatten()?;
        let skip: Vec<String> = song.videos.iter().map(|video| video.video_id.clone()).collect();
        // The ISRC the file is tagged with leaves out the videos a take marks for it.
        let tagged = Song {
            isrc: swept.isrc.clone(),
            ..swept.song.clone()
        };
        let found = self.checker.another_look(Path::new(&full), &tagged, &skip).await;
        let count = found.len();
        for video in found {
            self.unsure.add_video(id, video);
        }
        Some(count)
    }

    /// The checker each song is compared through.
    #[cfg(test)]
    pub(crate) fn checker(&self) -> &Arc<dyn YoutubeChecker> {
        &self.checker
    }

    fn shared_view(&self) -> Option<ScopeView> {
        self.scope
            .as_ref()
            .filter(|scope| scope.keeps_shared())
            .map(ScopeResolver::shared_view)
    }

    fn in_shared(view: Option<&ScopeView>, full: &str) -> bool {
        view.is_none_or(|view| view.allows(&LibraryScope::Shared, None, Some(full)))
    }

    fn hold(&self, state: &str, reason: Option<&str>, wait: Duration) -> Duration {
        *self.hold.lock() = (state.to_string(), reason.map(str::to_string));
        wait
    }

    /// Starts a run over the whole library: every earlier answer is forgotten.
    pub fn start(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        *self.files.lock() = None;
        self.unavailable_in_a_row.store(0, Ordering::SeqCst);
        self.lookup_misses.store(0, Ordering::SeqCst);
        *self.stuck.lock() = (String::new(), 0);
        *self.unreadable_tries.lock() = (String::new(), 0);
        // Said at once: the worker may be resting, and the page must not say "not started".
        self.hold(
            "Waiting",
            Some("Starting: the first song is compared within a minute or two."),
            Duration::ZERO,
        );
        let now = self.clock.now();
        self.store.update(|s| {
            *s = YoutubeCheckState {
                running: true,
                started_utc: Some(now),
                ..Default::default()
            };
        });
        self.store.flush();
        self.wake.notify_one();
    }

    pub fn set_paused(&self, paused: bool) {
        self.store.update(|s| s.paused = paused);
        self.store.flush();
        if !paused {
            self.wake.notify_one();
        }
    }

    /// The worker loop until the host stops, then a last flush.
    pub async fn run(self: Arc<Self>, stopping: CancellationToken) -> anyhow::Result<()> {
        // Never alongside startup, which already works the disk and Navidrome.
        tokio::select! {
            () = tokio::time::sleep(Duration::from_secs(120)) => {}
            () = self.wake.notified() => {}
            () = stopping.cancelled() => {
                self.store.flush();
                return Ok(());
            }
        }
        loop {
            // A tick that panics is logged and the loop goes on.
            let wait = match std::panic::AssertUnwindSafe(self.tick()).catch_unwind().await {
                Ok(wait) => wait,
                Err(_) => {
                    error!("the YouTube check stopped in the middle of a song; it tries again");
                    Self::IDLE_CHECK
                }
            };
            tokio::select! {
                () = tokio::time::sleep(wait) => {}
                () = self.wake.notified() => {}
                () = stopping.cancelled() => {
                    self.store.flush();
                    return Ok(());
                }
            }
        }
    }

    /// One look: waits, finishes, or checks one song. How long to rest before the next.
    pub async fn tick(&self) -> Duration {
        if !self.store.read(|s| s.running) {
            return self.hold(
                "Idle",
                Some("Press the button to compare every song with its YouTube stream once."),
                Self::IDLE_CHECK,
            );
        }
        let current = self.settings.current();
        let actions = current.library_actions.clone();
        let per_hour = actions.effective_youtube_check_per_hour();
        let policy = LibraryActionPolicy::for_run(&RunCaller::Unattended { as_user: None }, &actions);
        if !policy.on() || !actions.review_enabled || per_hour == 0 {
            return self.hold(
                "Off",
                Some("Set how many songs an hour to check, with library actions and Review on."),
                Self::IDLE_CHECK,
            );
        }
        if self.store.read(|s| s.paused) {
            return self.hold("Paused", Some("Paused from the dashboard."), Self::IDLE_CHECK);
        }
        let admin = current.subsonic.admin_username.clone();
        let Some(keeper) = policy.roster().and_then(|roster| roster.keeper(admin.as_deref())) else {
            return self.hold(
                "Paused",
                Some("Nobody is on the library actions allowlist to ask."),
                Self::IDLE_CHECK,
            );
        };
        let open = self.notices.open_count(NoticeOrigin::LibrarySweep);
        if open >= Self::MAX_OPEN_QUESTIONS {
            let reason = self.notices.pause_reason(open, &keeper);
            return self.hold("Paused", Some(&reason), Self::IDLE_CHECK);
        }
        if self.activity.is_busy() {
            return self.hold(
                "Waiting",
                Some("Waiting for a download to finish."),
                Self::BUSY_CHECK,
            );
        }

        let generation = self.generation.load(Ordering::SeqCst);
        let root = (self.music_root)();
        if self.files.lock().is_none() {
            if !Path::new(&root).is_dir() {
                return self.hold(
                    "Paused",
                    Some("The music folder cannot be read."),
                    Self::IDLE_CHECK,
                );
            }
            // A large library, or one on a slow share, takes a while to walk: never on a runtime
            // thread.
            let trash = library_walk::trash_folder(Path::new(&root), &actions);
            let walked = root.clone();
            let Ok(listed) = tokio::task::spawn_blocking(move || {
                LibraryReviewSweepWorker::enumerate(&walked, Some(&trash))
            })
            .await
            else {
                return self.hold(
                    "Paused",
                    Some("The music folder cannot be read."),
                    Self::IDLE_CHECK,
                );
            };
            let listed = Arc::new(listed);
            let total = i32::try_from(listed.len()).unwrap_or(i32::MAX);
            // Start was pressed while the library was being listed: list again next tick.
            if generation != self.generation.load(Ordering::SeqCst) {
                return Duration::ZERO;
            }
            *self.files.lock() = Some(listed);
            self.store.update(|s| s.total = total);
        }
        let Some(files) = self.files.lock().clone() else {
            return Duration::ZERO;
        };
        let interval = Duration::from_secs_f64(3600.0 / f64::from(per_hour));
        let cursor = self.store.read(|s| s.cursor.clone());
        let view = self.shared_view();
        let settled = self.notices.settled_paths();
        let answered = self.unsure.settled_stamps();
        let looked = root.clone();
        let next = tokio::task::spawn_blocking(move || {
            next_target(&files, &looked, &cursor, view, &settled, &answered)
        });
        let Ok(next) = next.await else {
            return Self::IDLE_CHECK;
        };
        let Some(target) = next else {
            // Nothing is left: the run is over, and it does not start again by itself.
            let now = self.clock.now();
            self.store.update(|s| {
                s.running = false;
                s.cursor = String::new();
                s.finished_utc = Some(now);
            });
            self.store.flush();
            *self.files.lock() = None;
            info!("YouTube check of the library finished");
            return self.hold(
                "Done",
                Some("Every song has been compared with its YouTube stream."),
                Self::IDLE_CHECK,
            );
        };
        self.check(generation, &root, &keeper, &target, interval).await
    }

    async fn check(
        &self,
        generation: i32,
        root: &str,
        keeper: &str,
        target: &str,
        interval: Duration,
    ) -> Duration {
        let full = full_path(root, target);
        let read = full.clone();
        let Ok(swept) = tokio::task::spawn_blocking(move || LibraryReviewSweepWorker::read_tags(&read)).await
        else {
            return Self::IDLE_CHECK;
        };
        let song = Song {
            isrc: swept.isrc.clone(),
            ..swept.song.clone()
        };
        // What AcoustID asked about the file, which a replacement carries on with.
        let mut acoustid_question = None;
        // A song with no artist and title tag has no names to look its preview up by.
        let answer = if !swept.tagged {
            Compared::NoCopy
        } else {
            match self.acoustid_answer(&full, &song).await {
                AcoustIdAnswer::Confirmed { stored } => {
                    self.lookup_misses.store(0, Ordering::SeqCst);
                    return self.count_known(generation, target, stored);
                }
                AcoustIdAnswer::NoAnswer
                    if self.lookup_misses.fetch_add(1, Ordering::SeqCst) + 1 < Self::MAX_LOOKUP_MISSES =>
                {
                    return self.hold(
                        "Running",
                        Some("AcoustID did not answer; trying that song again."),
                        Self::KNOWN_STEP,
                    );
                }
                AcoustIdAnswer::Unreadable => {
                    self.lookup_misses.store(0, Ordering::SeqCst);
                    Compared::FileUnreadable
                }
                answer @ (AcoustIdAnswer::NoAnswer | AcoustIdAnswer::Unsettled(_)) => {
                    if let AcoustIdAnswer::Unsettled(question) = answer {
                        acoustid_question = question;
                    }
                    self.lookup_misses.store(0, Ordering::SeqCst);
                    // The catalog's clip first: a song it settles needs no YouTube.
                    let says = match self.clip.get() {
                        Some(clip) => {
                            tokio::time::timeout(Self::CHECK_TIMEOUT, clip.read(Path::new(&full), &song))
                                .await
                                .unwrap_or(CatalogSays::Unknown)
                        }
                        None => CatalogSays::Unknown,
                    };
                    match says {
                        CatalogSays::Song => return self.count_known(generation, target, false),
                        CatalogSays::Another => {
                            if generation != self.generation.load(Ordering::SeqCst) {
                                return Duration::ZERO;
                            }
                            let asked = self.notices.add_finding(&full, Self::CLIP_FINDING)
                                || self.notices.add_library_question(
                                    keeper,
                                    &full,
                                    &song,
                                    Self::CLIP_QUESTION,
                                );
                            self.store.update(|s| {
                                s.cursor = target.to_string();
                                s.done += 1;
                                s.asked += i32::from(asked);
                            });
                            return self.hold("Running", None, interval);
                        }
                        CatalogSays::Unknown => {}
                    }
                    let checked = self.checker.check(Path::new(&full), &song);
                    match tokio::time::timeout(Self::CHECK_TIMEOUT, checked).await {
                        Ok(answer) => answer,
                        Err(_) => {
                            warn!(
                                "The YouTube check of {target} took longer than {:?}",
                                Self::CHECK_TIMEOUT
                            );
                            Compared::Unavailable
                        }
                    }
                }
            }
        };
        // Start was pressed meanwhile: this answer belongs to the last run.
        if generation != self.generation.load(Ordering::SeqCst) {
            return Duration::ZERO;
        }
        // The shim's lane is full of plays: waited out, counting against nobody.
        if answer == Compared::Busy {
            return self.hold(
                "Waiting",
                Some("YouTube is busy with plays; trying that song again."),
                interval,
            );
        }
        let answer = if answer == Compared::FileUnreadable {
            let tries = {
                let mut unreadable = self.unreadable_tries.lock();
                if unreadable.0 == target {
                    unreadable.1 += 1;
                } else {
                    *unreadable = (target.to_string(), 1);
                }
                unreadable.1
            };
            if tries < Self::MAX_UNREADABLE_TRIES {
                return self.hold(
                    "Running",
                    Some("fpcalc could not read that song; trying it again."),
                    Self::KNOWN_STEP,
                );
            }
            *self.unreadable_tries.lock() = (String::new(), 0);
            Compared::NoCopy
        } else {
            *self.unreadable_tries.lock() = (String::new(), 0);
            answer
        };
        if answer == Compared::Unavailable {
            let in_a_row = self.unavailable_in_a_row.fetch_add(1, Ordering::SeqCst) + 1;
            if in_a_row < Self::MAX_UNAVAILABLE_IN_A_ROW {
                return self.hold("Running", None, interval);
            }
            self.unavailable_in_a_row.store(0, Ordering::SeqCst);
            let rests = {
                let mut stuck = self.stuck.lock();
                if stuck.0 == target {
                    stuck.1 += 1;
                } else {
                    *stuck = (target.to_string(), 1);
                }
                stuck.1
            };
            // An outage is never the song's fault: only a shim that answers can give up on one.
            if rests < Self::MAX_RESTS_PER_SONG || !self.checker.shim_answers().await {
                warn!(
                    "YouTube could not be asked {in_a_row} times in a row; the YouTube check rests an hour"
                );
                return self.hold(
                    "Waiting",
                    Some("The YouTube shim is not answering. Trying again in an hour."),
                    Self::REST_WHEN_UNAVAILABLE,
                );
            }
            // Two rests on the same song with the shim answering: it is the song, not YouTube.
            warn!("The YouTube check gives up on {target}: it could not be compared after {rests} rests");
            *self.stuck.lock() = (String::new(), 0);
        } else {
            self.unavailable_in_a_row.store(0, Ordering::SeqCst);
        }

        let (mut asked, mut replaced) = (false, false);
        let (mut alike, mut unsure, mut no_copy) = (0, 0, 0);
        match answer {
            Compared::Heard {
                heard,
                bit_error,
                album_agrees,
                video,
            } => match heard {
                Heard::Mismatch => {
                    let mut pick_in_find_songs = false;
                    match self
                        .replace(keeper, &full, &swept, acoustid_question, bit_error, album_agrees)
                        .await
                    {
                        Replacing::Done => replaced = true,
                        // Mornye's pause passes the song over in the sweep; this check looks at a
                        // song once, so it asks about it as for a declined replacing.
                        Replacing::Declined | Replacing::SkipsForMornye => {}
                        Replacing::PickInFindSongs => pick_in_find_songs = true,
                        // Soulseek is out: the song is tried again, without counting it.
                        Replacing::Waits => {
                            return self.hold(
                                "Waiting",
                                Some("Soulseek is out; trying that song again."),
                                interval,
                            );
                        }
                        Replacing::WaitsForMornye => {
                            return self.hold(
                                "Waiting",
                                Some(
                                    "Mornye could not pass its check and no other source can be asked; trying that song again once one can.",
                                ),
                                interval,
                            );
                        }
                    }
                    let question = if pick_in_find_songs {
                        crate::services::library::library_review_sweep_worker::PICK_IN_FIND_SONGS
                    } else {
                        Self::QUESTION
                    };
                    // An open question AcoustID could not settle about this file hears it first.
                    asked = !replaced
                        && (self.notices.add_finding(&full, Self::FINDING)
                            || self.notices.add_library_question_by(
                                keeper,
                                &full,
                                &song,
                                question,
                                "youtube_check",
                            ));
                    if asked {
                        info!(
                            "Asking {keeper} about '{} - {}' from the library: it sounds nothing like the song on YouTube ({bit_error:.3} of its bits differ)",
                            song.artist, song.title
                        );
                    }
                }
                Heard::Match => alike = 1,
                Heard::Unclear => {
                    unsure = 1;
                    if let Some(video) = video {
                        (asked, replaced) = self
                            .note_unsure(keeper, &full, target, &swept, acoustid_question, *video)
                            .await;
                    }
                }
            },
            Compared::NoCopy | Compared::Unavailable | Compared::Busy | Compared::FileUnreadable => {
                no_copy = 1
            }
        }
        self.store.update(|s| {
            s.cursor = target.to_string();
            s.done += 1;
            s.asked += i32::from(asked);
            s.replaced += i32::from(replaced);
            s.alike += alike;
            s.unsure += unsure;
            s.no_copy += no_copy;
        });
        self.hold("Running", None, interval)
    }

    /// What a library question about a song YouTube heard as another says.
    pub const QUESTION: &str = "Sounds nothing like the song on YouTube";
    /// What a library question about a song the catalog's clip heard as another says.
    pub const CLIP_QUESTION: &str = "The catalog's clip says another song";
    /// What is added to an open question AcoustID could not settle, when the clip says another song.
    pub const CLIP_FINDING: &str = "the catalog's clip says another song";
    /// What is added to an open question AcoustID could not settle.
    pub const FINDING: &str = "it sounds nothing like the song on YouTube";

    /// What a question raised by an accepted rule about an unsure song says.
    pub const UNSURE_QUESTION: &str = "A rule you accepted takes this unsure song as another song";

    /// Keeps a song the check could not settle, and does what an accepted rule says of it. Whether
    /// a question was raised, and whether it was replaced.
    async fn note_unsure(
        &self,
        keeper: &str,
        full: &str,
        target: &str,
        file: &SweptFile,
        acoustid_question: Option<VerificationResult>,
        video: HeardVideo,
    ) -> (bool, bool) {
        let read = full.to_string();
        let stamp = tokio::task::spawn_blocking(move || stamp_of(&read))
            .await
            .ok()
            .flatten()
            .unwrap_or_default();
        let action = self
            .unsure
            .record(target, &file.song, &stamp, video, self.clock.now());
        self.unsure.flush();
        let ask = || {
            self.notices.add_library_question_by(
                keeper,
                full,
                &file.song,
                Self::UNSURE_QUESTION,
                "youtube_check",
            )
        };
        match action {
            RuleAction::Wait | RuleAction::Settled => (false, false),
            RuleAction::Ask => (ask(), false),
            RuleAction::Replace => {
                if self
                    .replace_unsure(keeper, full, target, file, acoustid_question)
                    .await
                {
                    (false, true)
                } else {
                    (ask(), false)
                }
            }
        }
    }

    /// Replaces an unsure song under an accepted rule only when at least two videos clearly
    /// disagree with it and none sounds like it, AcoustID has never heard it, and every gate of
    /// the review sweep's replacing passes. False leaves it a question.
    async fn replace_unsure(
        &self,
        keeper: &str,
        full: &str,
        target: &str,
        file: &SweptFile,
        acoustid_question: Option<VerificationResult>,
    ) -> bool {
        let (Some(sweep), Some(question)) = (self.replacing.as_ref(), acoustid_question) else {
            return false;
        };
        if question.reason != InconclusiveReason::NoEntry {
            return false;
        }
        let Some(song) = self.unsure.song_at(target) else {
            return false;
        };
        let skip: Vec<String> = song.videos.iter().map(|video| video.video_id.clone()).collect();
        for video in self
            .checker
            .another_look(Path::new(full), &file.song, &skip)
            .await
        {
            self.unsure.add_video(song.id, video);
        }
        let Some(bit_error) = self
            .unsure
            .song(song.id)
            .and_then(|song| videos_disagree(&song, LibraryReviewSweepWorker::PREVIEW_REPLACE_FROM))
        else {
            return false;
        };
        let question = VerificationResult {
            reason: InconclusiveReason::DiffersFromYouTube,
            evidence: Some(format!("{}% of its bits differ", (bit_error * 100.0).round())),
            ..question
        };
        // Two videos stand in for the row from the file's own album the sweep's rule asks for.
        let witness = PreviewWitness {
            bit_error,
            album_agrees: true,
        };
        matches!(
            sweep
                .replace_for_unsure(keeper, full, file, &question, witness)
                .await,
            Replacing::Done
        )
    }

    /// What AcoustID says of the song: the tag check's answer when the file is unchanged since,
    /// else a lookup of its own, in AcoustID's background lane.
    /// A song heard as another is replaced instead of asked about only with replacing set up,
    /// and only one AcoustID has never heard: the review sweep's preview rule decides the rest
    /// (`YoutubeCheckAutoReplace`, a YouTube Music row from the file's album, the day's cap).
    async fn replace(
        &self,
        keeper: &str,
        full: &str,
        file: &SweptFile,
        acoustid_question: Option<VerificationResult>,
        bit_error: f64,
        album_agrees: bool,
    ) -> Replacing {
        let (Some(sweep), Some(question)) = (self.replacing.as_ref(), acoustid_question) else {
            return Replacing::Declined;
        };
        if question.reason != InconclusiveReason::NoEntry {
            return Replacing::Declined;
        }
        let question = VerificationResult {
            reason: InconclusiveReason::DiffersFromYouTube,
            evidence: Some(format!("{}% of its bits differ", (bit_error * 100.0).round())),
            ..question
        };
        let witness = PreviewWitness {
            bit_error,
            album_agrees,
        };
        sweep
            .replace_for_youtube_check(keeper, full, file, &question, witness)
            .await
    }

    async fn acoustid_answer(&self, full: &str, song: &Song) -> AcoustIdAnswer {
        if self.confirmed_by_tag_check(full).await {
            return AcoustIdAnswer::Confirmed { stored: true };
        }
        let Some(verifier) = self.acoustid.as_ref().filter(|v| v.is_ready()) else {
            return AcoustIdAnswer::Unsettled(None);
        };
        let lookup = verifier.verify(full, Some(&song.artist), Some(&song.title));
        let Ok(verdict) = tokio::time::timeout(Self::CHECK_TIMEOUT, lookup).await else {
            return AcoustIdAnswer::NoAnswer;
        };
        match LibraryReviewSweepWorker::classify(verdict) {
            (Outcome::Fine, _) => AcoustIdAnswer::Confirmed { stored: false },
            (Outcome::LookupFailed, _) => AcoustIdAnswer::NoAnswer,
            (Outcome::NotFingerprinted | Outcome::Undecodable, _) => AcoustIdAnswer::Unreadable,
            (Outcome::Ask, question) => AcoustIdAnswer::Unsettled(Some(question)),
        }
    }

    /// The tag check heard AcoustID confirm this file, under the rule that one person's
    /// submissions confirm nothing alone, and the file has not changed since.
    async fn confirmed_by_tag_check(&self, full: &str) -> bool {
        let Some(identities) = self.identities.clone() else {
            return false;
        };
        let file = full.to_string();
        tokio::task::spawn_blocking(move || {
            let Some(stamp) = stamp_of(&file) else {
                return false;
            };
            identities.read(|state| {
                state.songs.values().any(|checked| {
                    checked.recording_id.as_deref().is_some_and(|id| !id.is_empty())
                        && checked.confirmed_by_two
                        && checked.stamp == stamp
                        && get_full_path(&checked.path) == file
                })
            })
        })
        .await
        .unwrap_or(false)
    }

    /// Counts a song AcoustID confirmed and moves on.
    fn count_known(&self, generation: i32, target: &str, stored: bool) -> Duration {
        if generation != self.generation.load(Ordering::SeqCst) {
            return Duration::ZERO;
        }
        self.store.update(|s| {
            s.cursor = target.to_string();
            s.done += 1;
            s.known += 1;
        });
        let step = if stored {
            Self::STORED_STEP
        } else {
            Self::KNOWN_STEP
        };
        self.hold("Running", None, step)
    }

    /// What the dashboard shows.
    pub fn status(&self) -> YoutubeCheckStatus {
        let current = self.settings.current();
        let actions = &current.library_actions;
        let files = self.files.lock().clone();
        let (state, reason) = self.hold.lock().clone();
        let s = self.store.read(Clone::clone);
        let position = files.map_or(0, |files| first_after(&files, &s.cursor));
        YoutubeCheckStatus {
            state,
            reason,
            running: s.running,
            paused: s.paused,
            position,
            total: s.total,
            done: s.done,
            asked: s.asked,
            replaced: s.replaced,
            alike: s.alike,
            unsure: s.unsure,
            no_copy: s.no_copy,
            known: s.known,
            open: self.notices.open_count(NoticeOrigin::LibrarySweep),
            keeper: LibraryActionPolicy::for_run(&RunCaller::Unattended { as_user: None }, actions)
                .roster()
                .and_then(|roster| roster.keeper(current.subsonic.admin_username.as_deref())),
            per_hour: actions.effective_youtube_check_per_hour(),
            started_utc: s.started_utc,
            finished_utc: s.finished_utc,
        }
    }
}

/// The next file after `cursor` to check. A file that is gone, outside the shared library or
/// already settled in Review is passed over. Reads the disk, so it runs off the runtime's threads.
fn next_target(
    files: &[String],
    root: &str,
    cursor: &str,
    view: Option<ScopeView>,
    settled: &HashSet<String>,
    answered: &HashMap<String, String>,
) -> Option<String> {
    files[first_after(files, cursor)..].iter().find_map(|relative| {
        let full = full_path(root, relative);
        let there = std::fs::metadata(&full).is_ok_and(|m| m.is_file());
        let still_answered = || {
            answered
                .get(relative)
                .is_some_and(|stamp| stamp_of(&full).as_deref() == Some(stamp))
        };
        (there
            && LibraryYoutubeCheck::in_shared(view.as_ref(), &full)
            && !settled.contains(&full)
            && !still_answered())
        .then(|| relative.clone())
    })
}

/// `relative` under `root`, made a full path.
fn full_path(root: &str, relative: &str) -> String {
    get_full_path(&format!("{root}/{relative}"))
}

/// A binary search for the cursor in ordinal order: the index after the cursor, or where it would
/// go.
fn first_after(files: &[String], cursor: &str) -> usize {
    match files.binary_search_by(|file| compare_ordinal(file, cursor)) {
        Ok(index) => index + 1,
        Err(index) => index,
    }
}

#[cfg(test)]
#[path = "library_youtube_check_tests.rs"]
mod tests;
