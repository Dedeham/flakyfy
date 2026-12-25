//! The weekly build: seeds from what the account plays and hearts, candidates from every source
//! that is on, the fresh list from `flakyfy_core::radio::discover_weekly::pick`, kept per account in
//! the [`DiscoverStore`]. A failed build changes nothing, so last week's list stays.

use std::collections::HashMap;
use std::collections::HashSet;
use std::sync::{Arc, OnceLock};

use chrono::{DateTime, Datelike, Utc};
use flakyfy_core::charts::top_songs::CatalogTrack;
use flakyfy_core::json::dom::Node;
use flakyfy_core::library::for_you_lists::{self, TopArtist};
use flakyfy_core::library::generated_playlist_service::{int_of, str_of};
use flakyfy_core::radio::discover_weekly::{
    Candidate, Exclude, passes, pick, song_key, song_keys, week_index,
};
use flakyfy_core::settings::SettingsStore;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};

use super::deezer_source::{DeezerSource, Found};
use super::health::HealthStore;
use super::store::{DiscoverStore, Pick};
use super::trash::{TrashLibrary, trash_previous};
use crate::services::family::store_file;
use crate::services::imports::trickle_worker::FinishedListener;
use crate::services::imports::{ImportTrack, TrickleQueue};
use crate::services::last_fm::LastFmService;
use crate::services::library::for_you_lists::{CatalogSeed, Entry, mint};
use crate::services::listen_brainz::ListenBrainzRadioClient;
use crate::services::soulseek::ExternalIdRegistry;
use crate::services::you_tube::you_tube_music_client::YouTubeMusicClient;

/// How many of an account's favourite artists seed a build, and how many each extra source asks.
const SEEDS: usize = 15;
const EXTRA_SOURCE_SEEDS: usize = 8;
/// A refresh has a deadline of two minutes at the shortest, so Deezer gets this long and the other
/// sources a little more; a source that ran out of time gives what it has.
const DEEZER_BUDGET: std::time::Duration = std::time::Duration::from_secs(40);
const TOTAL_BUDGET: std::time::Duration = std::time::Duration::from_secs(60);
/// Album years and genres are looked up until this long after the build began; the songs
/// checked by then are the list.
const FACTS_BUDGET: std::time::Duration = std::time::Duration::from_secs(105);
/// With an age or genre setting, this many times the list size is picked, so the songs the
/// settings leave out can be made up.
const FACTS_SPARE: usize = 3;

pub struct DiscoverWeekly {
    pub store: Arc<DiscoverStore>,
    pub health: Arc<HealthStore>,
    settings: Arc<SettingsStore>,
    deezer: DeezerSource,
    ytm: Arc<YouTubeMusicClient>,
    listen_brainz: Arc<ListenBrainzRadioClient>,
    last_fm: Arc<LastFmService>,
    registry: Arc<ExternalIdRegistry>,
    /// Where last week's unkept songs go; set once the library actions exist.
    trash: OnceLock<Arc<dyn TrashLibrary>>,
    /// The import trickle each pick is queued on, set once the imports exist.
    queue: OnceLock<Arc<TrickleQueue>>,
}

/// How much the account likes an artist: hearts count most, plays next (capped).
pub fn seed_score(artist: &TopArtist) -> f64 {
    1.0 + 3.0 * f64::from(artist.hearts) + 0.5 * f64::from(artist.plays.clamp(0, 20))
}

/// The library ids of the songs the walk's account hearted or gave five stars. Ids, not name
/// keys: a song's tags can differ from the name Discover Weekly picked it by.
pub fn hearts_of(library: &[Node]) -> HashSet<String> {
    library
        .iter()
        .filter(|song| {
            str_of(song, "starred").is_some_and(|at| !at.is_empty()) || int_of(song, "userRating") >= 5
        })
        .filter_map(|song| str_of(song, "id").map(str::to_string))
        .collect()
}

/// Queues the picks on the import trickle as the account's songs, so they are fetched into the
/// library like an import's: paced by the trickle, gated and verified the same, and independent
/// of Download on play. Answers how many were queued.
pub fn queue_picks(queue: &TrickleQueue, user: &str, picks: &[Pick]) -> i32 {
    let tracks: Vec<ImportTrack> = picks
        .iter()
        .map(|pick| ImportTrack {
            key: pick.key.clone(),
            title: pick.title.clone(),
            artist: pick.artist.clone(),
            album: pick.album.clone(),
            seconds: pick.duration,
            ..Default::default()
        })
        .collect();
    queue.add(user, &tracks)
}

/// A download that landed (not a song the library already had) is noted on its pick.
pub fn fetched_listener(store: Arc<DiscoverStore>) -> FinishedListener {
    Arc::new(move |job| {
        use crate::services::imports::import_models::import_track_states;
        let Some(id) = job
            .library_id
            .as_deref()
            .filter(|_| job.state == import_track_states::DONE)
        else {
            return;
        };
        // note_fetched only marks a pick of the account's lists, so any other song is ignored.
        store.note_fetched(&job.owner, &song_key(&job.artist, &job.title), id);
    })
}

/// The keys of every song the account's library holds, one per artist of its credit too.
pub fn known_keys(library: &[Node]) -> std::collections::HashSet<String> {
    library
        .iter()
        .flat_map(|song| {
            song_keys(
                str_of(song, "artist").unwrap_or(""),
                str_of(song, "title").unwrap_or(""),
            )
        })
        .collect()
}

impl DiscoverWeekly {
    pub fn new(
        store: Arc<DiscoverStore>,
        health: Arc<HealthStore>,
        settings: Arc<SettingsStore>,
        deezer: DeezerSource,
        ytm: Arc<YouTubeMusicClient>,
        listen_brainz: Arc<ListenBrainzRadioClient>,
        last_fm: Arc<LastFmService>,
        registry: Arc<ExternalIdRegistry>,
    ) -> Self {
        DiscoverWeekly {
            store,
            health,
            settings,
            deezer,
            ytm,
            listen_brainz,
            last_fm,
            registry,
            trash: OnceLock::new(),
            queue: OnceLock::new(),
        }
    }

    pub fn use_trash(&self, library: Arc<dyn TrashLibrary>) {
        let _ = self.trash.set(library);
    }

    pub fn use_queue(&self, queue: Arc<TrickleQueue>) {
        let _ = self.queue.set(queue);
    }

    /// The listener that notes, per account, which library song each finished download became.
    pub fn fetched_listener(&self) -> FinishedListener {
        fetched_listener(self.store.clone())
    }

    /// The trash step, inside one account's refresh: the old list's unkept downloads go to the
    /// library trash, decided on this refresh's own walk and playlists read now. Without a refresh
    /// at least a day after the new list was made nothing is trashed.
    pub async fn trash_old(&self, user: &str, library: &[Node], now: DateTime<Utc>) {
        let Some(trash) = self.trash.get() else { return };
        let state = self.store.get(user);
        if state.previous.is_empty() {
            return;
        }
        let present: HashSet<String> = library
            .iter()
            .filter_map(|song| str_of(song, "id").map(str::to_string))
            .collect();
        // This walk's hearts, and what the other accounts' last walks showed.
        let mut hearted = hearts_of(library);
        for other in self.store.users() {
            if other != user.trim().to_lowercase() {
                hearted.extend(self.store.get(&other).hearted);
            }
        }
        trash_previous(&self.store, trash.as_ref(), user, &present, &hearted, now).await;
    }

    /// Notes which Discover Weekly downloads (of any account's lists) the account hearted or gave
    /// five stars, as its walk shows: one account's heart keeps a song another account was given.
    pub fn note_walk(&self, user: &str, library: &[Node]) {
        let listed = self.store.fetched_ids();
        if listed.is_empty() {
            return;
        }
        let mut hearted: Vec<String> = hearts_of(library)
            .into_iter()
            .filter(|id| listed.contains(id))
            .collect();
        hearted.sort();
        self.store.note_hearted(user, hearted);
    }

    /// Asks one source for a few songs and records how it went. Without a seed this is the
    /// canary (a fixed popular artist, the pass bar of each source); with one it is "Test now".
    /// Ok holds up to five sample lines.
    pub async fn check(&self, source: &str, seed: Option<&str>) -> Result<Vec<String>, String> {
        let name = seed.map(str::trim).filter(|s| !s.is_empty()).unwrap_or("Drake");
        let result = self.ask(source, name, seed.is_none()).await;
        self.health.record(
            source,
            result.as_ref().map(|_| ()).map_err(String::as_str),
            Utc::now(),
        );
        result
    }

    async fn ask(&self, source: &str, name: &str, canary: bool) -> Result<Vec<String>, String> {
        let sample = |songs: Vec<(String, String)>| -> Vec<String> {
            songs
                .into_iter()
                .take(5)
                .map(|(a, t)| format!("{a} - {t}"))
                .collect()
        };
        let until = Instant::now() + std::time::Duration::from_secs(20);
        match source {
            "deezer" => {
                if canary {
                    self.deezer.probe().await?;
                }
                let found = self
                    .deezer
                    .suggest(&[(name.to_string(), 1.0)], 1.0, until)
                    .await?;
                Ok(sample(
                    found
                        .into_iter()
                        .map(|f| (f.candidate.artist, f.candidate.title))
                        .collect(),
                ))
            }
            "youTubeMusic" => {
                let (_, rows) = self
                    .ytm
                    .artist_radio(name, 40)
                    .await
                    .map_err(|e| format!("{e:#}"))?;
                if rows.is_empty() || (canary && rows.len() < 10) {
                    return Err(format!("YouTube Music's artist radio gave {} songs", rows.len()));
                }
                Ok(sample(
                    rows.into_iter()
                        .map(|r| (r.artists.join(", "), r.title))
                        .collect(),
                ))
            }
            "listenBrainz" => {
                if !self.listen_brainz.has_token() {
                    return Err("No ListenBrainz token is set".to_string());
                }
                let tracks = self
                    .listen_brainz
                    .lb_radio(&format!("artist:({name})"), 10)
                    .await
                    .map_err(|e| format!("{e}"))?;
                if tracks.is_empty() {
                    return Err("LB Radio gave nothing (is the token right?)".to_string());
                }
                Ok(sample(tracks.into_iter().map(|t| (t.artist, t.title)).collect()))
            }
            "lastFm" => {
                if !self.last_fm.has_api_key() {
                    return Err("No Last.fm key is set".to_string());
                }
                let tracks = self.last_fm.get_similar_artist_tracks(name, 10).await;
                if tracks.is_empty() {
                    return Err("Last.fm gave nothing".to_string());
                }
                Ok(sample(tracks.into_iter().map(|t| (t.artist, t.title)).collect()))
            }
            other => Err(format!("No source called {other}")),
        }
    }

    /// The daily canary: every source that is on and set up, once a day, in the background.
    async fn canary(&self) {
        let sources = self.settings.current().radio_sources.clone();
        for (id, on, ready) in [
            ("deezer", sources.deezer, true),
            ("youTubeMusic", sources.you_tube_music, true),
            (
                "listenBrainz",
                sources.listen_brainz,
                self.listen_brainz.has_token(),
            ),
            ("lastFm", sources.last_fm, self.last_fm.has_api_key()),
        ] {
            if on && ready {
                let _ = self.check(id, None).await;
            }
        }
    }

    /// The worker: the canary once a day (not at start-up: the
    /// first one comes ten minutes in, and only when the last was more than a day ago).
    pub async fn run(self: Arc<Self>, stopping: CancellationToken) -> anyhow::Result<()> {
        let uptime = std::time::Instant::now();
        while !stopping.is_cancelled() {
            if uptime.elapsed() > std::time::Duration::from_secs(600)
                && self
                    .health
                    .last_canary()
                    .is_none_or(|at| Utc::now() - at >= chrono::TimeDelta::hours(24))
            {
                self.canary().await;
            }
            tokio::select! {
                () = tokio::time::sleep(std::time::Duration::from_secs(3600)) => {}
                () = stopping.cancelled() => {}
            }
        }
        Ok(())
    }

    pub fn enabled(&self) -> bool {
        self.settings.current().discover_weekly.enabled
    }

    /// Whether the account's list is due: asked for, never made, or made for an earlier week.
    pub fn wanted(&self, user: &str, now: DateTime<Utc>) -> bool {
        let settings = self.settings.current();
        if !settings.discover_weekly.enabled {
            return false;
        }
        let state = self.store.get(user);
        state.due || state.week != Some(week_index(now, settings.discover_weekly.day_number()))
    }

    /// Makes the account's list from its library walk when it is due. A failure is recorded and
    /// the list stays as it was.
    pub async fn build_if_due(&self, user: &str, library: &[Node], now: DateTime<Utc>) {
        if !self.wanted(user, now) {
            return;
        }
        match self.build(user, library, now).await {
            Ok(count) => info!("Discover Weekly for {user}: {count} songs"),
            Err(error) => {
                warn!("Discover Weekly for {user} failed: {error}");
                self.store.record_failure(user, &error);
            }
        }
    }

    async fn build(&self, user: &str, library: &[Node], now: DateTime<Utc>) -> Result<usize, String> {
        let settings = self.settings.current();
        let weekly = &settings.discover_weekly;
        let sources = &settings.radio_sources;
        let seeds: Vec<(String, f64)> = for_you_lists::top_artists(library, SEEDS)
            .iter()
            .map(|artist| (artist.name.clone(), seed_score(artist)))
            .collect();
        if seeds.is_empty() {
            return Err("There are no artists to start from yet".to_string());
        }
        let began = Instant::now();
        let mut found: Vec<Found> = Vec::new();
        let mut errors: Vec<String> = Vec::new();
        if sources.deezer && !self.health.rested("deezer") {
            match self
                .deezer
                .suggest(&seeds, sources.deezer_weight, began + DEEZER_BUDGET)
                .await
            {
                Ok(songs) => found.extend(songs),
                Err(error) => errors.push(error),
            }
        }
        let extra = &seeds[..seeds.len().min(EXTRA_SOURCE_SEEDS)];
        if sources.you_tube_music && !self.health.rested("youTubeMusic") {
            found.extend(
                self.via_youtube_music(extra, 0.7 * sources.you_tube_music_weight, began + TOTAL_BUDGET)
                    .await,
            );
        }
        if sources.listen_brainz && self.listen_brainz.has_token() && !self.health.rested("listenBrainz") {
            found.extend(
                self.via_listen_brainz(extra, 0.5 * sources.listen_brainz_weight, began + TOTAL_BUDGET)
                    .await,
            );
        }
        if sources.last_fm && self.last_fm.has_api_key() && !self.health.rested("lastFm") {
            found.extend(
                self.via_last_fm(extra, 0.5 * sources.last_fm_weight, began + TOTAL_BUDGET)
                    .await,
            );
        }
        if found.is_empty() {
            return Err(errors.join("; ").if_empty("No source answered"));
        }

        let exclude = Exclude {
            // Keys for every library song: off the async worker.
            known: store_file::blocking(|| known_keys(library)),
            history: self.store.get(user).history.into_iter().collect(),
            banned_artists: weekly.skip_artist_list().into_iter().collect(),
        };
        let mut by_key: HashMap<String, Found> = HashMap::new();
        for song in &found {
            by_key
                .entry(song_key(&song.candidate.artist, &song.candidate.title))
                .or_insert_with(|| song.clone());
        }
        let candidates: Vec<Candidate> = found.into_iter().map(|song| song.candidate).collect();
        let size = weekly.effective_size();
        let filtering = weekly.needs_album_facts();
        let chosen = pick(
            candidates,
            &exclude,
            if filtering { size * FACTS_SPARE } else { size },
            weekly.effective_max_per_artist(),
        );
        // Only the genre settings need the album's whole record; the age needs its year alone.
        let genre = !weekly.genre_list().is_empty() || !weekly.skip_genre_list().is_empty();
        let mut list: Vec<Pick> = Vec::new();
        for candidate in &chosen {
            if list.len() >= size || (filtering && Instant::now() >= began + FACTS_BUDGET) {
                break;
            }
            let key = song_key(&candidate.artist, &candidate.title);
            let Some(found) = by_key.get(&key) else {
                continue;
            };
            let mut song = pick_of(&key, found);
            if filtering {
                let facts = self.deezer.album_facts(&found.track, genre).await;
                if !passes(&facts, weekly, now.year()) {
                    continue;
                }
                song.year = facts.year;
                song.genre = facts.genre;
            }
            list.push(song);
        }
        if list.is_empty() {
            return Err(if filtering && !chosen.is_empty() {
                "No new song this week fits the age and genre settings".to_string()
            } else {
                "No new songs were found this week".to_string()
            });
        }
        let count = list.len();
        if let Some(queue) = self.queue.get() {
            queue_picks(queue, user, &list);
        }
        self.store
            .record_build(user, week_index(now, weekly.day_number()), list, now);
        Ok(count)
    }

    async fn via_youtube_music(&self, seeds: &[(String, f64)], weight: f64, until: Instant) -> Vec<Found> {
        let mut out = Vec::new();
        for (name, liked) in seeds {
            if Instant::now() >= until {
                break;
            }
            let Ok((_, rows)) = self.ytm.artist_radio(name, 40).await else {
                continue;
            };
            for (place, row) in rows.iter().enumerate() {
                let Some(artist) = row
                    .artists
                    .first()
                    .filter(|artist| !artist.eq_ignore_ascii_case(name))
                else {
                    continue;
                };
                out.push(found_of(
                    "youtubeMusic",
                    artist,
                    &row.title,
                    row.album.clone(),
                    row.duration_seconds,
                    weight * liked / (1.0 + place as f64 * 0.05),
                ));
            }
        }
        out
    }

    async fn via_listen_brainz(&self, seeds: &[(String, f64)], weight: f64, until: Instant) -> Vec<Found> {
        let mut out = Vec::new();
        for (name, liked) in seeds.iter().take(5) {
            if Instant::now() >= until {
                break;
            }
            let Ok(tracks) = self.listen_brainz.lb_radio(&format!("artist:({name})"), 30).await else {
                continue;
            };
            for (place, track) in tracks.iter().enumerate() {
                if track.artist.eq_ignore_ascii_case(name) {
                    continue;
                }
                out.push(found_of(
                    "listenBrainz",
                    &track.artist,
                    &track.title,
                    None,
                    track.duration_seconds,
                    weight * liked / (1.0 + place as f64 * 0.05),
                ));
            }
        }
        out
    }

    async fn via_last_fm(&self, seeds: &[(String, f64)], weight: f64, until: Instant) -> Vec<Found> {
        let mut out = Vec::new();
        for (name, liked) in seeds.iter().take(5) {
            if Instant::now() >= until {
                break;
            }
            for (place, track) in self
                .last_fm
                .get_similar_artist_tracks(name, 30)
                .await
                .iter()
                .enumerate()
            {
                if track.artist.eq_ignore_ascii_case(name) {
                    continue;
                }
                out.push(found_of(
                    "lastFm",
                    &track.artist,
                    &track.title,
                    None,
                    track.duration,
                    weight * liked / (1.0 + place as f64 * 0.05),
                ));
            }
        }
        out
    }

    /// The account's list as entries a Made for you list stores: each song an outside song,
    /// registered so it plays, made again from its seed with the same id.
    pub fn entries(&self, user: &str) -> Vec<Entry> {
        self.store
            .get(user)
            .list
            .into_iter()
            .map(|pick| {
                let seed = CatalogSeed {
                    title: pick.title.clone(),
                    artist: pick.artist.clone(),
                    artist_id: pick.artist_id.clone(),
                    album: pick.album.clone(),
                    album_id: pick.album_id.clone(),
                    cover_url: pick.cover_url.clone(),
                    duration: pick.duration,
                    ..Default::default()
                };
                // The seed makes the same song again whenever the list is served.
                let song = mint(&self.registry, &seed);
                Entry {
                    library: None,
                    outside: Some(song),
                    cover_url: seed.cover_url.clone(),
                    seed: Some(seed),
                }
            })
            .collect()
    }
}

fn found_of(
    source: &'static str,
    artist: &str,
    title: &str,
    album: Option<String>,
    duration: Option<i32>,
    score: f64,
) -> Found {
    Found {
        candidate: Candidate {
            artist: artist.to_string(),
            title: title.to_string(),
            score,
        },
        source,
        track: CatalogTrack {
            title: title.to_string(),
            artist: artist.to_string(),
            album,
            duration,
            ..Default::default()
        },
    }
}

fn pick_of(key: &str, found: &Found) -> Pick {
    Pick {
        key: key.to_string(),
        artist: found.candidate.artist.clone(),
        title: found.candidate.title.clone(),
        source: found.source.to_string(),
        album: found.track.album.clone(),
        album_id: found.track.album_id.clone(),
        artist_id: found.track.artist_id.clone(),
        cover_url: found.track.cover_url.clone(),
        duration: found.track.duration,
        library_id: None,
        ..Default::default()
    }
}

trait IfEmpty {
    fn if_empty(self, otherwise: &str) -> String;
}

impl IfEmpty for String {
    fn if_empty(self, otherwise: &str) -> String {
        if self.is_empty() {
            otherwise.to_string()
        } else {
            self
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hearts_weigh_more_than_plays_and_plays_are_capped() {
        let artist = |plays, hearts| TopArtist::new("k", "n", plays, hearts, 3);
        assert!(seed_score(&artist(0, 1)) > seed_score(&artist(5, 0)));
        assert_eq!(seed_score(&artist(500, 0)), seed_score(&artist(20, 0)));
    }

    fn pick_of_song(artist: &str, title: &str) -> Pick {
        Pick {
            key: song_key(artist, title),
            artist: artist.into(),
            title: title.into(),
            ..Default::default()
        }
    }

    #[test]
    fn picks_are_queued_on_the_trickle_for_their_account_with_no_download_on_play_involved() {
        let queue = TrickleQueue::new(None);
        let picks = [pick_of_song("A", "One"), pick_of_song("B", "Two")];
        assert_eq!(queue_picks(&queue, "anna", &picks), 2);
        // Asking again queues nothing twice.
        assert_eq!(queue_picks(&queue, "anna", &picks), 0);
        let jobs = queue.snapshot(Some("anna"));
        assert_eq!(jobs.len(), 2);
        assert!(jobs.iter().all(|job| job.state == "queued"));
    }

    #[test]
    fn only_a_download_that_landed_is_recorded_and_a_song_the_library_had_never_is() {
        use crate::services::imports::TrickleJob;
        let store = Arc::new(DiscoverStore::new(None));
        store.record_build(
            "anna",
            1,
            vec![pick_of_song("A", "One"), pick_of_song("B", "Two")],
            Utc::now(),
        );
        let listener = fetched_listener(store.clone());
        let job = |artist: &str, title: &str, state: &str, id: Option<&str>| TrickleJob {
            owner: "anna".into(),
            artist: artist.into(),
            title: title.into(),
            state: state.into(),
            library_id: id.map(str::to_string),
            ..Default::default()
        };
        listener(&job("A", "One", "done", Some("7")));
        // Already in the library (no download), or a download that failed: nothing recorded.
        listener(&job("B", "Two", "have", Some("8")));
        listener(&job("C", "Other", "done", Some("9")));
        let list = store.get("anna").list;
        assert_eq!(list[0].library_id.as_deref(), Some("7"));
        assert_eq!(list[1].library_id, None);
    }

    #[test]
    fn hearts_are_the_ids_of_starred_or_five_star_songs_whatever_their_tags_say() {
        let songs: Vec<Node> = [
            r#"{"id":"1","artist":"A","title":"T - Remastered","starred":"2026-01-01T00:00:00Z"}"#,
            r#"{"id":"2","artist":"B","title":"U","userRating":5}"#,
            r#"{"id":"3","artist":"C","title":"V","userRating":4}"#,
        ]
        .iter()
        .map(|json| Node::parse(json).unwrap())
        .collect();
        let hearted = hearts_of(&songs);
        assert!(hearted.contains("1") && hearted.contains("2") && !hearted.contains("3"));
    }

    #[test]
    fn known_songs_are_the_librarys_artist_and_title() {
        let song = Node::parse(r#"{"artist":"A","title":"T (Live)"}"#).unwrap();
        let known = known_keys(&[song]);
        assert!(known.contains(&song_keys("A", "T (Live)")[0]));
        // A live recording in the library leaves the studio one unknown.
        assert!(!known.contains(&song_keys("A", "T")[0]));
    }
}
