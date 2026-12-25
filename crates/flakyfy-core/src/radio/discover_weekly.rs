//! Discover Weekly, the pure rules: which candidates make a fresh list, the weekly period, what
//! happens to last week's downloads, and how a Deezer answer is read. No I/O, so it is tested
//! without a server; the sources, the store and the trash call live in the `flakyfy` crate.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, TimeDelta, Utc};
use serde_json::Value;

use crate::common::song_identity::SongIdentity;
use crate::settings::DiscoverWeeklySettings;

/// One song a source suggests, with its score (source weight times how close its seed is).
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub artist: String,
    pub title: String,
    pub score: f64,
}

/// `artist|title`, lower case, punctuation and a "(feat. ...)" tail dropped: the key a song is
/// remembered and compared by.
pub fn song_key(artist: &str, title: &str) -> String {
    let clean = |text: &str| -> String {
        let head = text.split(['(', '[']).next().unwrap_or(text);
        head.chars()
            .filter(|c| c.is_alphanumeric() || c.is_whitespace())
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    };
    format!("{}|{}", clean(artist), clean(title))
}

/// The keys a song counts as known by: [`SongIdentity::match_key`] of the whole credit, then of
/// each artist in it. "Dardan & Azet - Vermisse" and "Dardan - Vermisse (Remastered)" share one;
/// "Vermisse (Acoustic)" is another recording and has its own.
pub fn song_keys(artist: &str, title: &str) -> Vec<String> {
    per_artist(artist, title, SongIdentity::match_key)
}

/// [`song_key`] of the whole credit and of each artist: how earlier lists are remembered.
fn history_keys(artist: &str, title: &str) -> Vec<String> {
    per_artist(artist, title, song_key)
}

fn per_artist(artist: &str, title: &str, key: fn(&str, &str) -> String) -> Vec<String> {
    let mut keys = vec![key(artist, title)];
    for name in SongIdentity::parse_artists(artist).names {
        let key = key(&name, title);
        if !keys.contains(&key) {
            keys.push(key);
        }
    }
    keys
}

/// A live, remix, karaoke, slowed, sped up or cover title is not a Discover Weekly song.
pub fn is_noise(title: &str) -> bool {
    let t = title
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let t = format!(" {t} ");
    [
        "live",
        "remix",
        "karaoke",
        "slowed",
        "sped up",
        "speed up",
        "cover",
        "instrumental",
    ]
    .iter()
    .any(|word| t.contains(&format!(" {word} ")))
}

/// What a build must leave out: songs the account knows, every song of an earlier Discover Weekly
/// list, and banned artists (keys from [`song_key`] and lower-cased artist names).
#[derive(Debug, Default, Clone)]
pub struct Exclude {
    pub known: HashSet<String>,
    pub history: HashSet<String>,
    pub banned_artists: HashSet<String>,
}

/// The fresh list: best score first, noise out, one entry per song, nothing known, nothing
/// suggested before, no banned artist, at most `per_artist` songs of one artist, `size` songs.
pub fn pick(
    mut candidates: Vec<Candidate>,
    exclude: &Exclude,
    size: usize,
    per_artist: usize,
) -> Vec<Candidate> {
    candidates.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));
    let mut seen = HashSet::new();
    let mut per: HashMap<String, usize> = HashMap::new();
    let mut out = Vec::new();
    for c in candidates {
        let known = song_keys(&c.artist, &c.title);
        let remembered = history_keys(&c.artist, &c.title);
        let hit = |keys: &[String], set: &HashSet<String>| keys.iter().any(|key| set.contains(key));
        let artist = c.artist.trim().to_lowercase();
        // A list is remembered by `song_key`, so a week never holds two songs that share one.
        if out.len() >= size
            || is_noise(&c.title)
            || hit(&known, &exclude.known)
            || hit(&remembered, &exclude.history)
            || exclude.banned_artists.contains(&artist)
            || hit(&known, &seen)
            || hit(&remembered, &seen)
        {
            continue;
        }
        seen.extend(known);
        seen.extend(remembered);
        let n = per.entry(artist).or_insert(0);
        if *n >= per_artist {
            continue;
        }
        *n += 1;
        out.push(c);
    }
    out
}

/// What a song's album says, when it is known: its release year and its genre.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct AlbumFacts {
    pub year: Option<i32>,
    pub genre: Option<String>,
}

/// Whether a song passes the age and genre settings. A song is left out when a setting needs a
/// fact it lacks, except by the skipped genres, which keep a song whose genre is unknown.
pub fn passes(facts: &AlbumFacts, settings: &DiscoverWeeklySettings, this_year: i32) -> bool {
    let max_age = settings.effective_max_age_years();
    if max_age > 0 && !facts.year.is_some_and(|year| this_year - year <= max_age) {
        return false;
    }
    let genre = facts.genre.as_deref().unwrap_or("").to_lowercase();
    let holds = |words: Vec<String>| words.iter().any(|word| genre.contains(word.as_str()));
    let only = settings.genre_list();
    (only.is_empty() || holds(only)) && !holds(settings.skip_genre_list())
}

/// The number of the Monday-started week `now` is in (weeks since the first Monday after the
/// epoch): the list is due again whenever it changes. `day` is the weekday the week starts on
/// (0 = Monday).
pub fn week_index(now: DateTime<Utc>, day: u32) -> i64 {
    // 1970-01-05 was the first Monday.
    let shifted = now - TimeDelta::days(4 + i64::from(day % 7));
    shifted.timestamp().div_euclid(7 * 86_400)
}

/// What the accounts did with a Discover Weekly download.
#[derive(Debug, Default, Clone, Copy)]
pub struct Use {
    pub hearted: bool,
    pub in_playlist: bool,
    /// Played in full. Does not keep a file.
    pub played: bool,
    /// The file was in the library before Discover Weekly fetched it.
    pub was_in_library: bool,
}

/// Whether last week's download goes to the (restorable) library trash: only a file Discover
/// Weekly fetched that no one hearted, five-starred or put in a playlist. A play alone keeps
/// nothing.
pub fn should_trash(u: Use) -> bool {
    !u.was_in_library && !u.hearted && !u.in_playlist
}

/// Reads a Deezer body: it answers HTTP 200 with an `error` key when a call failed. Err holds
/// the message; Ok is the `data` rows.
pub fn deezer_data(body: &Value) -> Result<&Vec<Value>, String> {
    if let Some(error) = body.get("error") {
        let message = error.get("message").and_then(Value::as_str).unwrap_or("error");
        return Err(message.to_string());
    }
    body.get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| "no data".to_string())
}

/// Monday check helper for tests and the settings word: 0 for Monday.
pub fn weekday_number(name: &str) -> u32 {
    [
        "monday",
        "tuesday",
        "wednesday",
        "thursday",
        "friday",
        "saturday",
        "sunday",
    ]
    .iter()
    .position(|d| d.eq_ignore_ascii_case(name.trim()))
    .unwrap_or(0) as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Datelike, TimeZone};

    fn c(a: &str, t: &str, s: f64) -> Candidate {
        Candidate {
            artist: a.into(),
            title: t.into(),
            score: s,
        }
    }

    #[test]
    fn age_and_genre_settings_leave_out_what_they_cannot_vouch_for() {
        let facts = |year: Option<i32>, genre: Option<&str>| AlbumFacts {
            year,
            genre: genre.map(str::to_string),
        };
        let mut s = DiscoverWeeklySettings::default();
        assert!(passes(&AlbumFacts::default(), &s, 2026));
        s.max_age_years = 2;
        assert!(passes(&facts(Some(2024), None), &s, 2026));
        assert!(!passes(&facts(Some(2023), None), &s, 2026));
        assert!(
            !passes(&AlbumFacts::default(), &s, 2026),
            "an unknown year is left out"
        );
        s.max_age_years = 0;
        s.genres = "hip hop, Dance".into();
        assert!(passes(&facts(None, Some("Rap/Hip Hop")), &s, 2026));
        assert!(!passes(&facts(None, Some("Rock")), &s, 2026));
        assert!(
            !passes(&AlbumFacts::default(), &s, 2026),
            "an unknown genre is left out"
        );
        s.genres = String::new();
        s.skip_genres = "schlager".into();
        assert!(!passes(&facts(None, Some("Schlager")), &s, 2026));
        assert!(passes(&AlbumFacts::default(), &s, 2026), "an unknown genre stays");
    }

    #[test]
    fn noise_titles_are_filtered() {
        for t in [
            "Song (Live)",
            "Song - Remix",
            "Song Karaoke",
            "Song slowed",
            "Song (sped up)",
            "Song cover",
        ] {
            assert!(is_noise(t), "{t}");
        }
        assert!(!is_noise("Alive Again"));
    }

    #[test]
    fn at_most_n_per_artist_and_best_first_and_deduped() {
        let list = vec![
            c("A", "1", 1.0),
            c("A", "2", 0.9),
            c("A", "3", 0.8),
            c("B", "x", 0.1),
            c("B", "X (feat. C)", 0.5),
        ];
        let got = pick(list, &Exclude::default(), 10, 2);
        let names: Vec<_> = got.iter().map(|g| g.title.as_str()).collect();
        assert_eq!(names, ["1", "2", "X (feat. C)"]);
    }

    #[test]
    fn size_known_banned_and_history_are_left_out() {
        let mut ex = Exclude::default();
        ex.known.extend(song_keys("A", "1"));
        ex.history.insert(song_key("A", "2"));
        ex.banned_artists.insert("b".into());
        let list = vec![
            c("A", "1", 3.0),
            c("A", "2", 2.0),
            c("B", "q", 2.0),
            c("A", "3", 1.0),
            c("C", "4", 0.5),
        ];
        let got = pick(list, &ex, 1, 5);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].title, "3");
    }

    #[test]
    fn a_song_known_under_a_longer_or_shorter_credit_is_left_out() {
        let mut ex = Exclude::default();
        ex.known.extend(song_keys("Dardan & Azet", "Vermisse"));
        ex.known.extend(song_keys("Bonez MC", "Capri Sun"));
        let list = vec![
            c("Dardan", "Vermisse", 3.0),
            c("Bonez MC feat. RAF Camora", "Capri Sun", 2.0),
            c("Dardan", "Niemals", 1.0),
        ];
        let got = pick(list, &ex, 10, 5);
        let names: Vec<_> = got.iter().map(|g| g.title.as_str()).collect();
        assert_eq!(names, ["Niemals"]);
    }

    #[test]
    fn only_another_master_of_a_known_song_counts_as_known() {
        let mut ex = Exclude::default();
        ex.known.extend(song_keys("Dardan", "Vermisse"));
        let list = vec![
            c("Dardan", "Vermisse - Single Version", 4.0),
            c("Dardan", "Vermisse (Remastered 2021)", 3.0),
            c("Dardan", "Vermisse (Acoustic)", 2.0),
        ];
        let got = pick(list, &ex, 10, 5);
        let names: Vec<_> = got.iter().map(|g| g.title.as_str()).collect();
        assert_eq!(names, ["Vermisse (Acoustic)"]);
    }

    #[test]
    fn one_song_under_two_credits_is_picked_once() {
        let list = vec![c("Dardan & Azet", "Vermisse", 2.0), c("Dardan", "Vermisse", 1.0)];
        assert_eq!(pick(list, &Exclude::default(), 10, 5).len(), 1);
    }

    #[test]
    fn a_second_week_never_repeats_the_first() {
        let pool = vec![c("A", "1", 3.0), c("B", "2", 2.0), c("C", "3", 1.0)];
        let week1 = pick(pool.clone(), &Exclude::default(), 2, 5);
        let ex = Exclude {
            history: week1.iter().map(|s| song_key(&s.artist, &s.title)).collect(),
            ..Default::default()
        };
        let week2 = pick(pool, &ex, 2, 5);
        assert_eq!(week2.len(), 1);
        assert!(week1.iter().all(|s| s.title != week2[0].title));
    }

    #[test]
    fn the_week_changes_on_the_chosen_day() {
        let sun = Utc.with_ymd_and_hms(2026, 12, 6, 23, 0, 0).unwrap();
        let mon = Utc.with_ymd_and_hms(2026, 12, 7, 0, 1, 0).unwrap();
        let tue = Utc.with_ymd_and_hms(2026, 12, 8, 12, 0, 0).unwrap();
        assert_eq!(week_index(sun, 0) + 1, week_index(mon, 0));
        assert_eq!(week_index(mon, 0), week_index(tue, 0));
        assert_eq!(week_index(mon, 1) + 1, week_index(tue, 1));
        assert_eq!(mon.weekday().num_days_from_monday(), 0);
        assert_eq!(weekday_number("Monday"), 0);
    }

    #[test]
    fn trash_rule() {
        let base = Use::default();
        assert!(should_trash(base));
        assert!(
            should_trash(Use { played: true, ..base }),
            "a play alone keeps nothing"
        );
        assert!(!should_trash(Use {
            hearted: true,
            ..base
        }));
        assert!(!should_trash(Use {
            in_playlist: true,
            ..base
        }));
        assert!(!should_trash(Use {
            was_in_library: true,
            ..base
        }));
    }

    #[test]
    fn deezer_error_body_is_an_error() {
        let bad: Value =
            serde_json::json!({"error": {"type": "DataException", "message": "no data", "code": 800}});
        assert!(deezer_data(&bad).is_err());
        let good = serde_json::json!({"data": [{"id": 1}]});
        assert_eq!(deezer_data(&good).unwrap().len(), 1);
    }
}
