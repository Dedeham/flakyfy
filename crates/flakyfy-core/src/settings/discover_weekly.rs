//! The `DiscoverWeekly` section: one fresh list of new songs per account, made again every week.

use serde::{Deserialize, Serialize};

/// Discover Weekly. On by default: 50 songs, made again every Monday, at most 5 of one artist.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct DiscoverWeeklySettings {
    /// Whether each account gets a Discover Weekly list. DISCOVER_WEEKLY_ENABLED.
    pub enabled: bool,

    /// Songs in a list (10 to 100). DISCOVER_WEEKLY_SIZE.
    pub size: i32,

    /// The weekday a new list starts. DISCOVER_WEEKLY_DAY.
    pub day: String,

    /// Most songs of one artist in a list (1 to 20). DISCOVER_WEEKLY_MAX_PER_ARTIST.
    pub max_per_artist: i32,

    /// Leave out songs whose album is older than this many years (0 to 30, 0 keeps every age).
    /// DISCOVER_WEEKLY_MAX_AGE_YEARS.
    pub max_age_years: i32,

    /// Only songs whose album genre holds one of these, comma separated (empty takes every
    /// genre). DISCOVER_WEEKLY_GENRES.
    pub genres: String,

    /// Never songs whose album genre holds one of these, comma separated.
    /// DISCOVER_WEEKLY_SKIP_GENRES.
    pub skip_genres: String,

    /// Never songs of these artists, comma separated. DISCOVER_WEEKLY_SKIP_ARTISTS.
    pub skip_artists: String,
}

impl Default for DiscoverWeeklySettings {
    fn default() -> Self {
        Self {
            enabled: true,
            size: 50,
            day: "Monday".to_string(),
            max_per_artist: 5,
            max_age_years: 0,
            genres: String::new(),
            skip_genres: String::new(),
            skip_artists: String::new(),
        }
    }
}

impl DiscoverWeeklySettings {
    pub fn effective_size(&self) -> usize {
        self.size.clamp(10, 100) as usize
    }

    pub fn effective_max_per_artist(&self) -> usize {
        self.max_per_artist.clamp(1, 20) as usize
    }

    pub fn effective_max_age_years(&self) -> i32 {
        self.max_age_years.clamp(0, 30)
    }

    /// [`Self::genres`] as lower-case words, blanks dropped.
    pub fn genre_list(&self) -> Vec<String> {
        words(&self.genres)
    }

    pub fn skip_genre_list(&self) -> Vec<String> {
        words(&self.skip_genres)
    }

    pub fn skip_artist_list(&self) -> Vec<String> {
        words(&self.skip_artists)
    }

    /// Whether a build must look up each song's album year or genre.
    pub fn needs_album_facts(&self) -> bool {
        self.effective_max_age_years() > 0
            || !self.genre_list().is_empty()
            || !self.skip_genre_list().is_empty()
    }

    /// 0 for Monday to 6 for Sunday; a name that is no weekday is Monday.
    pub fn day_number(&self) -> u32 {
        crate::radio::discover_weekly::weekday_number(&self.day)
    }
}

fn words(text: &str) -> Vec<String> {
    text.split(',')
        .map(|word| word.trim().to_lowercase())
        .filter(|word| !word.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ConfigTree;

    #[test]
    fn on_by_default_fifty_songs_on_monday() {
        let s = DiscoverWeeklySettings::default();
        assert!(s.enabled);
        assert_eq!(
            (s.effective_size(), s.effective_max_per_artist(), s.day_number()),
            (50, 5, 0)
        );
    }

    #[test]
    fn binds_from_the_section_and_clamps() {
        let mut tree = ConfigTree::new();
        tree.set("DiscoverWeekly:Enabled", Some("false".into()));
        tree.set("DiscoverWeekly:Size", Some("500".into()));
        tree.set("DiscoverWeekly:Day", Some("friday".into()));
        tree.set("DiscoverWeekly:MaxPerArtist", Some("0".into()));
        let (all, warnings) = crate::settings::AppSettings::bind(&tree);
        assert!(warnings.is_empty(), "{warnings:?}");
        let s = all.discover_weekly;
        assert!(!s.enabled);
        assert_eq!(
            (s.effective_size(), s.effective_max_per_artist(), s.day_number()),
            (100, 1, 4)
        );
    }

    #[test]
    fn filters_are_off_by_default_and_lists_read_as_lower_case_words() {
        let mut s = DiscoverWeeklySettings::default();
        assert!(!s.needs_album_facts());
        s.skip_artists = " Drake, ,Ed Sheeran ".into();
        assert_eq!(s.skip_artist_list(), ["drake", "ed sheeran"]);
        assert!(!s.needs_album_facts());
        s.max_age_years = 99;
        assert_eq!(s.effective_max_age_years(), 30);
        assert!(s.needs_album_facts());
    }
}
