//! `Flakyfy.Models.Settings.GeneratedPlaylistSettings` (the `GeneratedPlaylists` section).

use std::ops::RangeInclusive;

use serde::{Deserialize, Serialize};

/// Liked Songs' name unless one is set.
pub const LIKED_SONGS_NAME: &str = "Liked Songs";

/// A taste list's comment unless one is set; "{0}" is the list's name.
pub const TASTE_COMMENT_FORMAT: &str = "Weil du viel {0} hörst";

/// What TasteMixCount, TasteMixSize, TasteRefreshDays and TasteDownloadsPerWeek are held to, for
/// the server and for each listener alike.
pub const TASTE_MIX_COUNTS: RangeInclusive<i32> = 1..=10;
pub const TASTE_MIX_SIZES: RangeInclusive<i32> = 10..=200;
pub const TASTE_REFRESH_DAYS: RangeInclusive<i32> = 1..=90;
pub const TASTE_DOWNLOADS_PER_WEEK: RangeInclusive<i32> = 0..=1000;

/// Where a taste list's songs come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Deserialize, Serialize)]
pub enum TasteSource {
    /// The library, and songs fetched for the list (up to TasteDownloadsPerWeek).
    #[default]
    LibraryAndDownload,
    /// The library only; nothing is fetched.
    LibraryOnly,
    /// The genre's charts only; the chart songs not in the library are fetched as for
    /// LibraryAndDownload.
    ChartsOnly,
}

/// Genre and decade mixes Flakyfy builds from the library and serves like radio stations: per
/// listener, read-only, drawn again on a schedule (#54). Nothing is written to Navidrome, so a
/// rescan cannot empty them and a listener cannot edit one by accident.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct GeneratedPlaylistSettings {
    /// Environment variable: MIXES_ENABLED
    pub enabled: bool,

    /// A mix per genre. Environment variable: MIXES_GENRES
    pub genres: bool,

    /// A mix per decade. Environment variable: MIXES_DECADES
    pub decades: bool,

    /// Tracks per mix. Environment variable: MIX_TRACK_COUNT
    pub track_count: i32,

    /// At most this many tracks by one artist in a mix: without it a lopsided genre becomes half
    /// an album. Environment variable: MIX_MAX_PER_ARTIST
    pub max_per_artist: i32,

    /// A mix appears once its genre or decade has this many tracks.
    /// Environment variable: MIX_CREATE_AT
    pub create_at: i32,

    /// ...and goes only below this many, so one at the boundary does not come and go.
    /// Environment variable: MIX_REMOVE_BELOW
    pub remove_below: i32,

    /// Most mixes shown, largest first. Environment variable: MIX_MAX_PLAYLISTS
    pub max_playlists: i32,

    /// How long one draw lasts before the mixes are drawn again.
    /// Environment variable: MIX_REFRESH_HOURS
    pub refresh_hours: i32,

    /// Percent of each mix, and of Discovery Radio, kept for tracks new to the listener: never
    /// played, or added in the last NewDays. 0 draws from everything alike, so the default changes
    /// nothing. Environment variable: MIX_NEW_SHARE
    pub new_share: i32,

    /// How recently added a track still counts as new. Environment variable: MIX_NEW_DAYS
    pub new_days: i32,

    /// How a mix is named; "{0}" is the genre, decade, year, country or artist. Empty means "{0} Mix".
    /// Environment variable: MIX_NAME_FORMAT
    pub name_format: String,

    /// A mix per country the library's artists are from, as MusicBrainz knows them. Off by
    /// default: learning the countries takes MusicBrainz lookups in the background.
    /// Environment variable: COUNTRY_MIXES
    pub country_mixes: bool,

    /// Which countries get a mix: two-letter codes such as "ES,JP". Empty: any country that
    /// reaches CreateAt songs. Environment variable: MIX_COUNTRIES
    pub countries: String,

    /// Most country mixes shown, largest first, on top of MaxPlaylists, so countries never
    /// take the place of a genre. Environment variable: MIX_MAX_COUNTRY_PLAYLISTS
    pub max_country_playlists: i32,

    /// The most artists looked up on MusicBrainz in one pass; the rest wait for the next pass.
    /// Environment variable: COUNTRY_LOOKUPS_PER_REFRESH
    pub country_lookups_per_refresh: i32,

    /// A mix per year ("1994 Mix"), counted from one walk of the listener's library (up to
    /// 40,000 songs). Off by default. Environment variable: MIXES_YEARS
    pub years: bool,

    /// Most year mixes shown, the years with the most songs first, on top of MaxPlaylists, so a
    /// year never takes the place of a genre or a decade.
    /// Environment variable: MIX_MAX_YEAR_PLAYLISTS
    pub max_year_playlists: i32,

    /// A mix for each of the listener's most played artists ("Radiohead Mix"): half their own
    /// songs, half songs in the library by artists Last.fm calls similar. Off by default.
    /// Environment variable: MIXES_ARTISTS
    pub artists: bool,

    /// How many of the listener's most played artists get a mix.
    /// Environment variable: MIX_ARTIST_COUNT
    pub artist_count: i32,

    // ---- Made for you: three lists per listener, on whether or not the genre and decade mixes
    // are. Each is rebuilt once a RefreshHours period from that listener's own plays.
    /// New releases from the listener's most-played artists, from Deezer.
    /// Environment variable: FOR_YOU_NEW_RELEASES
    pub new_releases: bool,

    /// Songs the listener loved and has not played for RediscoverMonths.
    /// Environment variable: FOR_YOU_REDISCOVER
    pub rediscover: bool,

    /// Songs played at most once, from the listener's most-played artists.
    /// Environment variable: FOR_YOU_DEEP_CUTS
    pub deep_cuts: bool,

    /// How far back New Releases looks. Environment variable: NEW_RELEASE_WEEKS
    pub new_release_weeks: i32,

    /// How many of the listener's most-played artists New Releases follows.
    /// Environment variable: NEW_RELEASE_ARTISTS
    pub new_release_artists: i32,

    /// How long since a loved song was last played before Rediscover brings it back.
    /// Environment variable: REDISCOVER_MONTHS
    pub rediscover_months: i32,

    /// Liked Songs: every listener's hearted songs as a read-only playlist, newest heart first,
    /// listed before every other playlist. Environment variable: LIKED_SONGS
    pub liked_songs: bool,

    /// What Liked Songs is called. Environment variable: LIKED_SONGS_NAME
    pub liked_songs_name: String,

    /// The most songs Liked Songs holds, the newest hearts. Environment variable: LIKED_SONGS_MAX
    pub liked_songs_max: i32,

    /// "Popular right now": the chart of the moment as a read-only playlist for every listener,
    /// in every app, on whether or not the mixes are. Songs a listener has are their library's
    /// own; the rest play right away and are added with a heart. Made again every few hours.
    /// Environment variable: POPULAR_NOW
    pub popular_now: bool,

    /// The lists made into playlists for every listener besides Popular right now, in order:
    /// "new" (Best New Songs), "trending" (Trending Songs) and Apple genre ids such as 18
    /// (Hip-Hop/Rap). Empty: none. Environment variable: CHARTS
    pub charts: String,

    /// The country whose charts and new songs are read: "auto" (the server's own, as Apple sees
    /// it) or a two-letter Apple country such as "us" or "gb". Environment variable:
    /// CHART_COUNTRY
    pub chart_country: String,

    // ---- Taste lists: per listener, the genres they play most, by where the artists are from
    // ("Deutschrap", "US-Rap", "Best of Pop"). On whether or not the mixes above are.
    /// Environment variable: TASTE_MIXES
    pub taste_mixes: bool,

    /// Most taste lists a listener gets, their largest genres first.
    /// Environment variable: TASTE_MIX_COUNT
    pub taste_mix_count: i32,

    /// Songs per taste list. Environment variable: TASTE_MIX_SIZE
    pub taste_mix_size: i32,

    /// How many days one draw of the taste lists lasts. Environment variable: TASTE_REFRESH_DAYS
    pub taste_refresh_days: i32,

    /// Where the songs come from: LibraryAndDownload, LibraryOnly or ChartsOnly.
    /// Environment variable: TASTE_SOURCE
    pub taste_source: TasteSource,

    /// The most songs fetched for one listener's taste lists in a week. 0 fetches none.
    /// Environment variable: TASTE_DOWNLOADS_PER_WEEK
    pub taste_downloads_per_week: i32,

    /// Plays in the last 90 days before a listener gets taste lists (and Discover Weekly);
    /// below it the library's genre mixes stand in. Environment variable: TASTE_MIN_PLAYS
    pub taste_min_plays: i32,

    /// Average hours a week, over the last 90 days, before songs are fetched for a listener's
    /// taste lists and Discover Weekly; below it nothing is fetched ahead.
    /// Environment variable: TASTE_ACTIVE_HOURS_PER_WEEK
    pub taste_active_hours_per_week: i32,

    /// Percent of a listener's listening a genre needs before it gets a list.
    /// Environment variable: TASTE_CREATE_SHARE
    pub taste_create_share: i32,

    /// ...and the percent it keeps the list down to, so a genre at the edge does not come and go.
    /// Environment variable: TASTE_REMOVE_SHARE
    pub taste_remove_share: i32,

    /// Different artists a genre needs before it gets a list, so one artist is not a genre.
    /// Environment variable: TASTE_MIN_ARTISTS
    pub taste_min_artists: i32,

    /// Names that replace the built-in ones: "key=Name" pairs separated by ";", the key a
    /// genre and optionally a region ("hip-hop@dach=Deutschrap; pop=Pop Hits"). Empty: the
    /// built-in names. Environment variable: TASTE_NAMES
    pub taste_names: String,

    /// A taste list's comment; "{0}" is its name. Empty means "Weil du viel {0} hörst".
    /// Environment variable: TASTE_COMMENT_FORMAT
    pub taste_comment_format: String,
}

impl Default for GeneratedPlaylistSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            genres: true,
            decades: true,
            track_count: 100,
            max_per_artist: 3,
            create_at: 20,
            remove_below: 10,
            max_playlists: 20,
            refresh_hours: 24,
            new_share: 0,
            new_days: 30,
            name_format: "{0} Mix".to_string(),
            country_mixes: false,
            countries: String::new(),
            max_country_playlists: 5,
            country_lookups_per_refresh: 200,
            years: false,
            max_year_playlists: 10,
            artists: false,
            artist_count: 5,
            new_releases: true,
            rediscover: true,
            deep_cuts: true,
            new_release_weeks: 8,
            new_release_artists: 50,
            rediscover_months: 6,
            liked_songs: true,
            liked_songs_name: LIKED_SONGS_NAME.to_string(),
            liked_songs_max: 500,
            popular_now: true,
            charts: "new,trending,18,14,6".to_string(),
            chart_country: "auto".to_string(),
            taste_mixes: true,
            taste_mix_count: 3,
            taste_mix_size: 50,
            taste_refresh_days: 14,
            taste_source: TasteSource::LibraryAndDownload,
            taste_downloads_per_week: 30,
            taste_min_plays: 30,
            taste_active_hours_per_week: 5,
            taste_create_share: 15,
            taste_remove_share: 10,
            taste_min_artists: 3,
            taste_names: String::new(),
            taste_comment_format: TASTE_COMMENT_FORMAT.to_string(),
        }
    }
}

impl GeneratedPlaylistSettings {
    pub fn effective_new_release_weeks(&self) -> i32 {
        self.new_release_weeks.clamp(1, 26)
    }

    pub fn effective_new_release_artists(&self) -> i32 {
        self.new_release_artists.clamp(10, 200)
    }

    /// The name, trimmed and at most 80 characters; blank is "Liked Songs".
    pub fn effective_liked_songs_name(&self) -> String {
        let name: String = self.liked_songs_name.trim().chars().take(80).collect();
        let name = name.trim();
        if name.is_empty() {
            LIKED_SONGS_NAME.to_string()
        } else {
            name.to_string()
        }
    }

    pub fn effective_liked_songs_max(&self) -> i32 {
        self.liked_songs_max.clamp(50, 5000)
    }

    pub fn effective_rediscover_months(&self) -> i32 {
        self.rediscover_months.clamp(3, 24)
    }

    /// Whether any of the three Made for you lists is on.
    pub fn any_for_you(&self) -> bool {
        self.new_releases || self.rediscover || self.deep_cuts
    }

    /// The chart lists that are on besides Popular right now, read from [`Self::charts`].
    pub fn chart_ids(&self) -> Vec<String> {
        crate::charts::chart_settings::parse_charts(&self.charts)
    }

    /// The chart country, read from [`Self::chart_country`].
    pub fn chart_country(&self) -> crate::charts::chart_settings::ChartCountry {
        crate::charts::chart_settings::parse_country(&self.chart_country)
    }

    pub fn effective_track_count(&self) -> i32 {
        self.track_count.clamp(10, 500)
    }

    pub fn effective_max_per_artist(&self) -> i32 {
        self.max_per_artist.clamp(1, 50)
    }

    pub fn effective_create_at(&self) -> i32 {
        self.create_at.clamp(1, 10_000)
    }

    pub fn effective_remove_below(&self) -> i32 {
        self.remove_below.clamp(0, self.effective_create_at())
    }

    pub fn effective_max_playlists(&self) -> i32 {
        self.max_playlists.clamp(1, 100)
    }

    pub fn effective_max_country_playlists(&self) -> i32 {
        self.max_country_playlists.clamp(1, 100)
    }

    pub fn effective_country_lookups_per_refresh(&self) -> i32 {
        self.country_lookups_per_refresh.clamp(0, 2000)
    }

    pub fn effective_max_year_playlists(&self) -> i32 {
        self.max_year_playlists.clamp(1, 30)
    }

    pub fn effective_artist_count(&self) -> i32 {
        self.artist_count.clamp(1, 20)
    }

    /// The countries named in [`Self::countries`], upper case, in order, each once; codes that
    /// are not countries are left out. Empty: every country.
    pub fn country_codes(&self) -> Vec<&'static str> {
        let mut codes: Vec<&'static str> = Vec::new();
        for code in self
            .countries
            .split([',', ';', ' '])
            .filter_map(crate::common::countries::normalize)
        {
            if !codes.contains(&code) {
                codes.push(code);
            }
        }
        codes
    }

    pub fn effective_refresh_hours(&self) -> i32 {
        self.refresh_hours.clamp(1, 24 * 14)
    }

    pub fn effective_new_share(&self) -> i32 {
        self.new_share.clamp(0, 100)
    }

    pub fn effective_new_days(&self) -> i32 {
        self.new_days.clamp(1, 3650)
    }

    pub fn effective_taste_mix_count(&self) -> i32 {
        self.taste_mix_count
            .clamp(*TASTE_MIX_COUNTS.start(), *TASTE_MIX_COUNTS.end())
    }

    pub fn effective_taste_mix_size(&self) -> i32 {
        self.taste_mix_size
            .clamp(*TASTE_MIX_SIZES.start(), *TASTE_MIX_SIZES.end())
    }

    pub fn effective_taste_refresh_days(&self) -> i32 {
        self.taste_refresh_days
            .clamp(*TASTE_REFRESH_DAYS.start(), *TASTE_REFRESH_DAYS.end())
    }

    pub fn effective_taste_downloads_per_week(&self) -> i32 {
        self.taste_downloads_per_week
            .clamp(*TASTE_DOWNLOADS_PER_WEEK.start(), *TASTE_DOWNLOADS_PER_WEEK.end())
    }

    pub fn effective_taste_min_plays(&self) -> i32 {
        self.taste_min_plays.clamp(0, 10_000)
    }

    pub fn effective_taste_active_hours_per_week(&self) -> i32 {
        self.taste_active_hours_per_week.clamp(0, 168)
    }

    pub fn effective_taste_create_share(&self) -> i32 {
        self.taste_create_share.clamp(1, 100)
    }

    pub fn effective_taste_remove_share(&self) -> i32 {
        self.taste_remove_share
            .clamp(0, self.effective_taste_create_share())
    }

    pub fn effective_taste_min_artists(&self) -> i32 {
        self.taste_min_artists.clamp(1, 50)
    }

    /// The names [`Self::taste_names`] sets, keys lower case and trimmed; a pair without a key
    /// or a name is left out.
    pub fn taste_name_overrides(&self) -> Vec<(String, String)> {
        self.taste_names
            .split(';')
            .filter_map(|pair| pair.split_once('='))
            .map(|(key, name)| (key.trim().to_lowercase(), name.trim().to_string()))
            .filter(|(key, name)| !key.is_empty() && !name.is_empty())
            .collect()
    }

    /// A taste list's comment for its name; a blank or broken format gives the default one.
    pub fn taste_comment(&self, name: &str) -> String {
        if self.taste_comment_format.contains("{0}")
            && let Some(comment) = dotnet_format_one(&self.taste_comment_format, name)
        {
            return comment.trim().to_string();
        }
        dotnet_format_one(TASTE_COMMENT_FORMAT, name).unwrap_or_default()
    }

    /// A format that is not a format (a stray brace) names the mix the default way
    /// rather than failing the whole playlist list.
    pub fn name(&self, label: &str) -> String {
        if self.name_format.contains("{0}")
            && let Some(name) = dotnet_format_one(&self.name_format, label)
        {
            return name.trim().to_string();
        }
        format!("{label} Mix")
    }
}

/// A composite format filled with one string argument: `{{` and `}}` escapes, `{0}`, an
/// alignment (`{0,-10}`, padding with spaces) and a format specifier (`{0:x}`, which a string
/// ignores). None for a malformed format: a stray brace, a malformed item, or an index other
/// than 0.
fn dotnet_format_one(format: &str, arg: &str) -> Option<String> {
    // The largest index and width accepted before the format counts as malformed.
    const LIMIT: usize = 1_000_000;

    let chars: Vec<char> = format.chars().collect();
    let mut out = String::new();
    let mut pos = 0;
    while pos < chars.len() {
        let ch = chars[pos];
        pos += 1;
        match ch {
            '}' => {
                if chars.get(pos) == Some(&'}') {
                    out.push('}');
                    pos += 1;
                } else {
                    return None;
                }
            }
            '{' => {
                if chars.get(pos) == Some(&'{') {
                    out.push('{');
                    pos += 1;
                    continue;
                }
                // The index: at least one digit.
                let mut index = chars.get(pos)?.to_digit(10)? as usize;
                pos += 1;
                while let Some(d) = chars.get(pos).and_then(|c| c.to_digit(10)) {
                    index = index * 10 + d as usize;
                    if index >= LIMIT {
                        return None;
                    }
                    pos += 1;
                }
                while chars.get(pos) == Some(&' ') {
                    pos += 1;
                }
                // The alignment: a comma, optional spaces, an optional minus, digits.
                let mut width = 0usize;
                let mut left_justify = false;
                if chars.get(pos) == Some(&',') {
                    pos += 1;
                    while chars.get(pos) == Some(&' ') {
                        pos += 1;
                    }
                    if chars.get(pos) == Some(&'-') {
                        left_justify = true;
                        pos += 1;
                    }
                    width = chars.get(pos)?.to_digit(10)? as usize;
                    pos += 1;
                    while let Some(d) = chars.get(pos).and_then(|c| c.to_digit(10)) {
                        width = width * 10 + d as usize;
                        if width >= LIMIT {
                            return None;
                        }
                        pos += 1;
                    }
                    while chars.get(pos) == Some(&' ') {
                        pos += 1;
                    }
                }
                // The format specifier runs to the closing brace and may not hold an
                // opening one. A string argument ignores it.
                match chars.get(pos)? {
                    '}' => {}
                    ':' => {
                        pos += 1;
                        loop {
                            match chars.get(pos)? {
                                '}' => break,
                                '{' => return None,
                                _ => pos += 1,
                            }
                        }
                    }
                    _ => return None,
                }
                pos += 1; // the closing brace
                if index != 0 {
                    return None;
                }
                let len = arg.encode_utf16().count();
                let pad = " ".repeat(width.saturating_sub(len));
                if left_justify {
                    out.push_str(arg);
                    out.push_str(&pad);
                } else {
                    out.push_str(&pad);
                    out.push_str(arg);
                }
            }
            c => out.push(c),
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_follows_the_format_and_a_broken_format_falls_back() {
        for (format, expected) in [
            ("{0} Mix", "Rock Mix"),
            ("Mix: {0}", "Mix: Rock"),
            ("", "Rock Mix"),
            ("No placeholder", "Rock Mix"),
            ("{0} {1} Mix", "Rock Mix"),
        ] {
            let settings = GeneratedPlaylistSettings {
                name_format: format.into(),
                ..Default::default()
            };
            assert_eq!(settings.name("Rock"), expected, "{format:?}");
        }
    }

    #[test]
    fn composite_format_handles_escapes_alignment_and_specifiers() {
        let cases = [
            ("{{{0}}}", Some("{Rock}")),
            ("[{0,6}]", Some("[  Rock]")),
            ("[{0,-6}]", Some("[Rock  ]")),
            ("[{0 , 6 }]", Some("[  Rock]")),
            ("{0:yyyy}", Some("Rock")),
            ("{0", None),
            ("{0} }", None),
            ("{ 0}", None),
            ("{0:{x}", None),
            ("{1}", None),
        ];
        for (format, expected) in cases {
            assert_eq!(
                dotnet_format_one(format, "Rock").as_deref(),
                expected,
                "{format:?}"
            );
        }
    }

    #[test]
    fn effective_values_are_clamped() {
        let s = GeneratedPlaylistSettings {
            create_at: 5,
            remove_below: 50,
            refresh_hours: 1000,
            ..Default::default()
        };
        assert_eq!(s.effective_remove_below(), 5);
        assert_eq!(s.effective_refresh_hours(), 336);
    }

    #[test]
    fn charts_default_to_new_trending_and_three_genres_and_auto() {
        let defaults = GeneratedPlaylistSettings::default();
        assert_eq!(defaults.chart_ids(), vec!["new", "trending", "18", "14", "6"]);
        assert_eq!(
            defaults.chart_country(),
            crate::charts::chart_settings::ChartCountry::Auto
        );
        let off = GeneratedPlaylistSettings {
            charts: String::new(),
            chart_country: "GB".into(),
            ..Default::default()
        };
        assert!(off.chart_ids().is_empty());
        assert_eq!(
            off.chart_country(),
            crate::charts::chart_settings::ChartCountry::Fixed("gb".into())
        );
    }

    #[test]
    fn made_for_you_values_are_clamped_and_on_by_default() {
        let defaults = GeneratedPlaylistSettings::default();
        assert!(defaults.any_for_you() && defaults.popular_now);
        assert_eq!(
            (
                defaults.effective_new_release_weeks(),
                defaults.effective_new_release_artists(),
                defaults.effective_rediscover_months()
            ),
            (8, 50, 6)
        );
        let s = GeneratedPlaylistSettings {
            new_release_weeks: 0,
            new_release_artists: 1000,
            rediscover_months: 1,
            new_releases: false,
            rediscover: false,
            deep_cuts: false,
            ..Default::default()
        };
        assert_eq!(s.effective_new_release_weeks(), 1);
        assert_eq!(s.effective_new_release_artists(), 200);
        assert_eq!(s.effective_rediscover_months(), 3);
        assert!(!s.any_for_you());
    }

    #[test]
    fn country_mixes_are_off_by_default_and_read_their_country_list() {
        let defaults = GeneratedPlaylistSettings::default();
        assert!(!defaults.country_mixes);
        assert!(defaults.country_codes().is_empty());
        assert_eq!(defaults.effective_max_country_playlists(), 5);
        assert_eq!(defaults.effective_country_lookups_per_refresh(), 200);

        let set = GeneratedPlaylistSettings {
            countries: " es, jp;XX ES  gb".into(),
            max_country_playlists: 0,
            country_lookups_per_refresh: 99_999,
            ..Default::default()
        };
        assert_eq!(set.country_codes(), ["ES", "JP", "GB"]);
        assert_eq!(set.effective_max_country_playlists(), 1);
        assert_eq!(set.effective_country_lookups_per_refresh(), 2000);
    }

    #[test]
    fn year_and_artist_mixes_are_off_by_default_and_clamped() {
        let defaults = GeneratedPlaylistSettings::default();
        assert!(!defaults.years && !defaults.artists);
        assert_eq!(defaults.effective_max_year_playlists(), 10);
        assert_eq!(defaults.effective_artist_count(), 5);

        let low = GeneratedPlaylistSettings {
            max_year_playlists: 0,
            artist_count: -3,
            ..Default::default()
        };
        assert_eq!(low.effective_max_year_playlists(), 1);
        assert_eq!(low.effective_artist_count(), 1);
        let high = GeneratedPlaylistSettings {
            max_year_playlists: 500,
            artist_count: 500,
            ..Default::default()
        };
        assert_eq!(high.effective_max_year_playlists(), 30);
        assert_eq!(high.effective_artist_count(), 20);

        let read: GeneratedPlaylistSettings =
            serde_json::from_str(r#"{"Years":true,"MaxYearPlaylists":4,"Artists":true,"ArtistCount":8}"#)
                .expect("the keys read");
        assert!(read.years && read.artists);
        assert_eq!((read.max_year_playlists, read.artist_count), (4, 8));
    }

    #[test]
    fn taste_numbers_are_held_to_their_ranges() {
        let low = GeneratedPlaylistSettings {
            taste_mix_count: -1,
            taste_mix_size: 0,
            taste_refresh_days: 0,
            taste_downloads_per_week: -3,
            taste_active_hours_per_week: -1,
            ..Default::default()
        };
        assert_eq!(
            (
                low.effective_taste_mix_count(),
                low.effective_taste_mix_size(),
                low.effective_taste_refresh_days(),
                low.effective_taste_downloads_per_week(),
                low.effective_taste_active_hours_per_week(),
            ),
            (1, 10, 1, 0, 0)
        );
        let high = GeneratedPlaylistSettings {
            taste_mix_count: 99,
            taste_mix_size: 999,
            taste_refresh_days: 999,
            taste_downloads_per_week: 9999,
            taste_active_hours_per_week: 999,
            ..Default::default()
        };
        assert_eq!(
            (
                high.effective_taste_mix_count(),
                high.effective_taste_mix_size(),
                high.effective_taste_refresh_days(),
                high.effective_taste_downloads_per_week(),
                high.effective_taste_active_hours_per_week(),
            ),
            (10, 200, 90, 1000, 168)
        );
    }

    #[test]
    fn taste_lists_are_on_with_their_defaults_and_clamped() {
        let defaults = GeneratedPlaylistSettings::default();
        assert!(defaults.taste_mixes);
        assert_eq!(defaults.taste_source, TasteSource::LibraryAndDownload);
        assert_eq!(
            (
                defaults.effective_taste_mix_count(),
                defaults.effective_taste_mix_size(),
                defaults.effective_taste_refresh_days(),
                defaults.effective_taste_downloads_per_week(),
                defaults.effective_taste_min_plays(),
                defaults.effective_taste_active_hours_per_week(),
                defaults.effective_taste_create_share(),
                defaults.effective_taste_remove_share(),
                defaults.effective_taste_min_artists(),
            ),
            (3, 50, 14, 30, 30, 5, 15, 10, 3)
        );
        assert_eq!(
            defaults.taste_comment("Deutschrap"),
            "Weil du viel Deutschrap hörst"
        );
        assert!(defaults.taste_name_overrides().is_empty());

        let set = GeneratedPlaylistSettings {
            taste_mix_count: 0,
            taste_mix_size: 9999,
            taste_create_share: 5,
            taste_remove_share: 50,
            taste_comment_format: "{0".into(),
            taste_names: " Hip-Hop@DACH = Deutschrap ; =x; pop= ;rock=Rock Hits".into(),
            ..Default::default()
        };
        assert_eq!(set.effective_taste_mix_count(), 1);
        assert_eq!(set.effective_taste_mix_size(), 200);
        assert_eq!(set.effective_taste_remove_share(), 5);
        assert_eq!(set.taste_comment("Pop"), "Weil du viel Pop hörst");
        assert_eq!(
            set.taste_name_overrides(),
            [
                ("hip-hop@dach".to_string(), "Deutschrap".to_string()),
                ("rock".to_string(), "Rock Hits".to_string())
            ]
        );
        let blank = GeneratedPlaylistSettings {
            taste_comment_format: String::new(),
            ..Default::default()
        };
        assert_eq!(blank.taste_comment("Pop"), "Weil du viel Pop hörst");

        let read: GeneratedPlaylistSettings =
            serde_json::from_str(r#"{"TasteMixes":false,"TasteSource":"ChartsOnly","TasteMixCount":5}"#)
                .expect("the keys read");
        assert!(!read.taste_mixes);
        assert_eq!(read.taste_source, TasteSource::ChartsOnly);
        assert_eq!(read.taste_mix_count, 5);
    }

    #[test]
    fn liked_songs_is_on_and_named_liked_songs_unless_set() {
        let defaults = GeneratedPlaylistSettings::default();
        assert!(defaults.liked_songs);
        assert_eq!(defaults.effective_liked_songs_name(), "Liked Songs");
        assert_eq!(defaults.effective_liked_songs_max(), 500);

        let set = GeneratedPlaylistSettings {
            liked_songs_name: "  * Liked Songs  ".into(),
            liked_songs_max: 1,
            ..Default::default()
        };
        assert_eq!(set.effective_liked_songs_name(), "* Liked Songs");
        assert_eq!(set.effective_liked_songs_max(), 50);

        let blank = GeneratedPlaylistSettings {
            liked_songs_name: "   ".into(),
            liked_songs_max: 99_999,
            ..Default::default()
        };
        assert_eq!(blank.effective_liked_songs_name(), "Liked Songs");
        assert_eq!(blank.effective_liked_songs_max(), 5000);
        let long = GeneratedPlaylistSettings {
            liked_songs_name: "x".repeat(200),
            ..Default::default()
        };
        assert_eq!(long.effective_liked_songs_name().chars().count(), 80);
    }
}
