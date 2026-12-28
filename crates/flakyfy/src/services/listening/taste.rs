//! A listener's taste: the genres they play most, split by where the artists are from, each a
//! bucket such as Hip-Hop from Germany, Austria or Switzerland ("Deutschrap"). The taste lists
//! are made from these buckets. Pure: the caller reads the plays and knows the countries.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use chrono::{DateTime, TimeDelta, Utc};
use flakyfy_core::last_fm::last_fm_radio_recommendation_service::RADIO_PLAY_WEIGHT;
use flakyfy_core::settings::{GeneratedPlaylistSettings, GenreSettings};

use super::genres::{genre_key, main_artist};
use super::listening_log::Play;

/// How far back plays count towards a taste, and towards the hours a week.
pub const WINDOW_DAYS: i64 = 90;

/// Plays a bucket needs before it gets a list, so a few long songs are not a taste.
const MIN_BUCKET_PLAYS: u32 = 20;

/// A hearted play counts twice: the listener said they like it.
const HEART_WEIGHT: f64 = 2.0;

/// Taste's own fixes, matched before the broad preset (which other places use as it is): the
/// preset files "garage rock" under Dance and "funk rock" under R&B, and has no bucket for the
/// genres below that a family in Germany plays and expects apart.
const TASTE_FIRST: &[(&str, &str)] = &[
    ("garage rock", "Rock"),
    ("funk rock", "Rock"),
    ("funk metal", "Metal"),
    ("hardcore punk", "Rock"),
    ("schlager", "Schlager"),
    ("volksmusik", "Volksmusik"),
    ("volkstümlich", "Volksmusik"),
    ("neue deutsche welle", "NDW"),
    ("ndw", "NDW"),
    ("liedermacher", "Liedermacher"),
    ("afrobeat", "Afrobeats"),
    ("afropop", "Afrobeats"),
    ("k-pop", "K-Pop"),
];

/// Genres that are one list wherever the artists are from.
const REGIONLESS: [&str; 6] = [
    "Schlager",
    "Volksmusik",
    "NDW",
    "Liedermacher",
    "Afrobeats",
    "K-Pop",
];

/// Patterns as [`genre_key`]s, so "Hip Hop", "Hip-Hop" and "HipHop" match alike; first hit wins.
static TABLE: LazyLock<Vec<(String, String)>> = LazyLock::new(|| {
    TASTE_FIRST
        .iter()
        .map(|(pattern, genre)| (genre_key(pattern), genre.to_string()))
        .chain(
            GenreSettings::broad_genre_preset()
                .into_iter()
                .map(|mapping| (genre_key(&mapping.pattern), mapping.genre)),
        )
        .collect()
});

/// Where a bucket's artists are from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Region {
    /// Germany, Austria and Switzerland.
    Dach,
    Us,
    Gb,
}

impl Region {
    /// The region as a bucket key writes it.
    pub fn key(self) -> &'static str {
        match self {
            Region::Dach => "dach",
            Region::Us => "us",
            Region::Gb => "gb",
        }
    }

    /// The region a bucket key writes as `word`.
    pub fn from_key(word: &str) -> Option<Region> {
        [Region::Dach, Region::Us, Region::Gb]
            .into_iter()
            .find(|region| region.key() == word)
    }
}

/// One genre in one region the listener plays enough of to get a list.
#[derive(Debug, Clone, PartialEq)]
pub struct Bucket {
    /// "taste:hip-hop@dach", or "taste:pop" without a region; lower case.
    pub key: String,
    /// The broad genre: "Hip-Hop", "Pop", "Schlager".
    pub genre: String,
    pub region: Option<Region>,
    /// Percent of the listener's listening with a known genre.
    pub share: f64,
    pub plays: u32,
    pub artists: usize,
}

/// One thing the listener played: a play from the listening log, or a library song with its
/// play count when the log is off.
#[derive(Debug, Clone)]
pub struct Row<'a> {
    pub genre: Option<&'a str>,
    pub artist: &'a str,
    /// The artist's country, a two-letter code; None or "" when not known.
    pub country: Option<String>,
    pub weight: f64,
    pub plays: u32,
}

/// The broad genre a tag belongs to: "Deutschrap" and "german hip hop" are Hip-Hop.
pub fn genre_of(tag: &str) -> Option<&'static str> {
    let key = genre_key(tag);
    if key.is_empty() {
        return None;
    }
    TABLE
        .iter()
        .find(|(pattern, _)| key.contains(pattern.as_str()))
        .map(|(_, genre)| genre.as_str())
}

/// A bucket's key: "taste:hip-hop@dach", or "taste:pop" without a region.
pub fn key(genre: &str, region: Option<Region>) -> String {
    match region {
        Some(region) => format!("taste:{}@{}", genre.to_lowercase(), region.key()),
        None => format!("taste:{}", genre.to_lowercase()),
    }
}

/// The bucket a key names, in any spelling ("taste:hip-hop@dach", " Hip Hop@DACH ", "rock"),
/// with its key in the one spelling [`key`] writes; None for a genre or region taste does not
/// know. Without a region, a tag that says German ("deutschrap") is from DACH, as
/// [`region_of`] reads it. A genre that is one list wherever its artists are from loses its
/// region.
pub fn parse_key(raw: &str) -> Option<Bucket> {
    let raw = raw.trim().to_lowercase();
    let rest = raw.strip_prefix("taste:").unwrap_or(raw.as_str());
    let (genre, region) = match rest.split_once('@') {
        Some((genre, region)) => (genre.trim(), Some(Region::from_key(region.trim())?)),
        None => (rest.trim(), region_of(None, rest)),
    };
    let genre = TABLE
        .iter()
        .map(|(_, genre)| genre.as_str())
        .find(|known| known.eq_ignore_ascii_case(genre))
        .or_else(|| genre_of(genre))?;
    let region = region.filter(|_| !REGIONLESS.contains(&genre));
    Some(Bucket {
        key: key(genre, region),
        genre: genre.to_string(),
        region,
        share: 0.0,
        plays: 0,
        artists: 0,
    })
}

/// The region of a country code; without one, a tag that says German ("Deutschrap", "german
/// hip hop", "Austropop") is from DACH.
pub fn region_of(country: Option<&str>, tag: &str) -> Option<Region> {
    match country.map(|c| c.trim().to_ascii_uppercase()).as_deref() {
        Some("DE" | "AT" | "CH") => Some(Region::Dach),
        Some("US") => Some(Region::Us),
        Some("GB" | "UK") => Some(Region::Gb),
        Some(code) if !code.is_empty() => None,
        _ => {
            let tag = tag.to_lowercase();
            ["german", "deutsch", "austro"]
                .iter()
                .any(|word| tag.contains(word))
                .then_some(Region::Dach)
        }
    }
}

/// How much a play counts: its seconds, radio plays at the radio's weight, hearts twice.
pub fn play_weight(play: &Play) -> f64 {
    let source = if play.source == "internet-radio" {
        RADIO_PLAY_WEIGHT
    } else {
        1.0
    };
    let heart = if play.hearted { HEART_WEIGHT } else { 1.0 };
    play.seconds.max(0) as f64 * source * heart
}

fn since(now: DateTime<Utc>, days: i64) -> DateTime<Utc> {
    now - TimeDelta::days(days.max(1))
}

/// The listener's taste buckets from their plays of the last [`WINDOW_DAYS`], largest first, at
/// most TasteMixCount. `country` gives a play's artist country (None when not known);
/// `previous` is the keys shown now, which stay until their share falls below two thirds of TasteCreateShare.
pub fn taste(
    plays: &[Play],
    now: DateTime<Utc>,
    country: impl Fn(&Play) -> Option<String>,
    settings: &GeneratedPlaylistSettings,
    previous: &[String],
) -> Vec<Bucket> {
    let from = since(now, WINDOW_DAYS);
    let rows = plays
        .iter()
        .filter(|play| play.played_at >= from)
        .map(|play| Row {
            genre: play.genre.as_deref(),
            artist: &play.artist,
            country: country(play),
            weight: play_weight(play),
            plays: 1,
        });
    taste_of(rows, settings, previous)
}

#[derive(Default)]
struct Tally {
    weight: f64,
    plays: u32,
    artists: HashSet<String>,
}

impl Tally {
    fn add(&mut self, other: &Tally) {
        self.weight += other.weight;
        self.plays += other.plays;
        self.artists.extend(other.artists.iter().cloned());
    }
}

/// [`taste`] from any rows, the library walk's included.
pub fn taste_of<'a>(
    rows: impl IntoIterator<Item = Row<'a>>,
    settings: &GeneratedPlaylistSettings,
    previous: &[String],
) -> Vec<Bucket> {
    let mut tallies: HashMap<(&'static str, Option<Region>), Tally> = HashMap::new();
    let mut total = 0.0;
    for row in rows {
        let Some(tag) = row.genre else { continue };
        let Some(genre) = genre_of(tag) else { continue };
        let region = if REGIONLESS.contains(&genre) {
            None
        } else {
            region_of(row.country.as_deref(), tag)
        };
        let tally = tallies.entry((genre, region)).or_default();
        tally.weight += row.weight;
        tally.plays += row.plays;
        tally.artists.insert(genre_key(&main_artist(row.artist)));
        total += row.weight;
    }
    if total <= 0.0 {
        return Vec::new();
    }

    let create = f64::from(settings.effective_taste_create_share());
    let remove = settings.taste_remove_share();
    let min_artists = settings.effective_taste_min_artists() as usize;
    let bucket = |genre: &str, region: Option<Region>, tally: &Tally| -> Option<Bucket> {
        let key = key(genre, region);
        let share = tally.weight / total * 100.0;
        let bar = if previous.iter().any(|shown| shown.eq_ignore_ascii_case(&key)) {
            remove
        } else {
            create
        };
        (share >= bar && tally.plays >= MIN_BUCKET_PLAYS && tally.artists.len() >= min_artists).then(|| {
            Bucket {
                key,
                genre: genre.to_string(),
                region,
                share,
                plays: tally.plays,
                artists: tally.artists.len(),
            }
        })
    };

    // A region of a genre with enough of its own is its own list; the genre's rest (no region,
    // or a region too small alone) is one more, so "Deutschrap" and "Best of Hip-Hop" can both be.
    let mut buckets = Vec::new();
    let mut rest: HashMap<&'static str, Tally> = HashMap::new();
    for (&(genre, region), tally) in &tallies {
        match region.and_then(|region| bucket(genre, Some(region), tally)) {
            Some(found) => buckets.push(found),
            None => rest.entry(genre).or_default().add(tally),
        }
    }
    buckets.extend(
        rest.iter()
            .filter_map(|(&genre, tally)| bucket(genre, None, tally)),
    );
    buckets.sort_by(|a, b| b.share.total_cmp(&a.share).then_with(|| a.key.cmp(&b.key)));
    buckets.truncate(settings.effective_taste_mix_count() as usize);
    buckets
}

/// Whether the listener has played enough in the last [`WINDOW_DAYS`] for a taste (and Discover
/// Weekly): at least `min_plays` plays.
pub fn profile_ready(plays: &[Play], now: DateTime<Utc>, min_plays: i32) -> bool {
    let from = since(now, WINDOW_DAYS);
    plays.iter().filter(|play| play.played_at >= from).count() >= min_plays.max(0) as usize
}

/// The fewest days [`hours_per_week`] averages over, so one long evening is not a habit.
pub const FEWEST_DAYS: i64 = 14;

/// The listener's average hours a week over the last `days` ([`WINDOW_DAYS`] for the activity
/// check), counted from their first play in them for someone new: at least [`FEWEST_DAYS`].
pub fn hours_per_week(plays: &[Play], now: DateTime<Utc>, days: i64) -> f64 {
    let days = days.max(1);
    let from = since(now, days);
    let counted = plays
        .iter()
        .filter(|play| play.played_at >= from && play.played_at <= now);
    let mut seconds = 0;
    let mut first = now;
    for play in counted {
        seconds += play.seconds.max(0);
        first = first.min(play.played_at);
    }
    let since_first = (now - first).num_seconds() as f64 / 86_400.0;
    let days = days as f64;
    let over = since_first.clamp(days.min(FEWEST_DAYS as f64), days);
    seconds as f64 / 3600.0 / (over / 7.0)
}

/// A bucket's list name: TasteNames' for its key in any spelling [`parse_key`] reads
/// ("hip-hop@dach", "Hip Hop@DACH", "taste:pop"), else the built-in German one.
pub fn name(bucket: &Bucket, settings: &GeneratedPlaylistSettings) -> String {
    if let Some((_, name)) = settings
        .taste_name_overrides()
        .into_iter()
        .find(|(wanted, _)| parse_key(wanted).is_some_and(|wanted| wanted.key == bucket.key))
    {
        return name;
    }
    let genre = bucket.genre.as_str();
    match (genre, bucket.region) {
        ("Hip-Hop", Some(Region::Dach)) => "Deutschrap".into(),
        ("Hip-Hop", Some(Region::Us)) => "US-Rap".into(),
        ("Hip-Hop", Some(Region::Gb)) => "UK-Rap".into(),
        ("Pop", Some(Region::Dach)) => "Deutschpop".into(),
        ("Rock", Some(Region::Dach)) => "Deutschrock".into(),
        (_, Some(Region::Dach)) => format!("DACH-{genre}"),
        (_, Some(Region::Us)) => format!("US-{genre}"),
        (_, Some(Region::Gb)) => format!("UK-{genre}"),
        ("Classical", None) => "Best of Klassik".into(),
        (_, None) => format!("Best of {genre}"),
    }
}

#[cfg(test)]
#[path = "taste_tests.rs"]
mod tests;
