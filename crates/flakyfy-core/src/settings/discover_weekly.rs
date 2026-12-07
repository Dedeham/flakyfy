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
}

impl Default for DiscoverWeeklySettings {
    fn default() -> Self {
        Self {
            enabled: true,
            size: 50,
            day: "Monday".to_string(),
            max_per_artist: 5,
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

    /// 0 for Monday to 6 for Sunday; a name that is no weekday is Monday.
    pub fn day_number(&self) -> u32 {
        crate::radio::discover_weekly::weekday_number(&self.day)
    }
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
}
