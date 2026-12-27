use chrono::TimeZone;

use super::*;

fn now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 24, 12, 0, 0).unwrap()
}

fn play(artist: &str, genre: &str, seconds: i64, days_ago: i64) -> Play {
    Play {
        artist: artist.into(),
        genre: Some(genre.into()),
        seconds,
        played_at: now() - TimeDelta::days(days_ago),
        ..Default::default()
    }
}

/// `count` plays of `genre` yesterday, spread over `artists` artists named "`prefix` 0",
/// "`prefix` 1", ...
fn many(prefix: &str, artists: usize, count: usize, genre: &str, seconds: i64) -> Vec<Play> {
    (0..count)
        .map(|i| play(&format!("{prefix} {}", i % artists), genre, seconds, 1))
        .collect()
}

/// An artist named "AT 0" is from Austria; a first word that is not two letters, nowhere known.
fn country(play: &Play) -> Option<String> {
    let code = play.artist.split(' ').next()?;
    (code.len() == 2).then(|| code.to_string())
}

fn keys(buckets: &[Bucket]) -> Vec<&str> {
    buckets.iter().map(|b| b.key.as_str()).collect()
}

fn defaults() -> GeneratedPlaylistSettings {
    GeneratedPlaylistSettings::default()
}

#[test]
fn tags_fall_into_broad_genres_with_taste_fixes() {
    for (tag, expected) in [
        ("Hip Hop", Some("Hip-Hop")),
        ("Hip-Hop", Some("Hip-Hop")),
        ("HipHop", Some("Hip-Hop")),
        ("Rap", Some("Hip-Hop")),
        ("Deutschrap", Some("Hip-Hop")),
        ("german hip hop", Some("Hip-Hop")),
        ("Garage Rock", Some("Rock")),
        ("garage", Some("Dance")),
        ("Funk Rock", Some("Rock")),
        ("Funk Metal", Some("Metal")),
        ("funk", Some("R&B")),
        ("Hardcore Punk", Some("Rock")),
        ("Schlager", Some("Schlager")),
        ("Volksmusik", Some("Volksmusik")),
        ("Neue Deutsche Welle", Some("NDW")),
        ("Liedermacher", Some("Liedermacher")),
        ("Afrobeats", Some("Afrobeats")),
        ("K-Pop", Some("K-Pop")),
        ("Deutschpop", Some("Pop")),
        ("Pop", Some("Pop")),
        ("Music", None),
        ("", None),
    ] {
        assert_eq!(genre_of(tag), expected, "{tag:?}");
    }
}

#[test]
fn regions_come_from_the_country_else_a_german_tag() {
    for (code, tag, expected) in [
        (Some("AT"), "Hip-Hop", Some(Region::Dach)),
        (Some("de"), "Pop", Some(Region::Dach)),
        (Some("CH"), "Rock", Some(Region::Dach)),
        (Some("US"), "Hip-Hop", Some(Region::Us)),
        (Some("GB"), "Hip-Hop", Some(Region::Gb)),
        (Some("FR"), "Deutschrap", None),
        (None, "Deutschrap", Some(Region::Dach)),
        (Some(""), "german hip hop", Some(Region::Dach)),
        (None, "Austropop", Some(Region::Dach)),
        (None, "Pop", None),
    ] {
        assert_eq!(region_of(code, tag), expected, "{code:?} {tag:?}");
    }
}

#[test]
fn a_play_weighs_its_seconds_radio_less_and_hearts_twice() {
    let base = play("A", "Pop", 100, 1);
    let radio = Play {
        source: "internet-radio".into(),
        ..base.clone()
    };
    let hearted = Play {
        hearted: true,
        ..base.clone()
    };
    assert_eq!(play_weight(&base), 100.0);
    assert_eq!(play_weight(&radio), 100.0 * RADIO_PLAY_WEIGHT);
    assert_eq!(play_weight(&hearted), 200.0);
    assert_eq!(play_weight(&Play { seconds: -5, ..base }), 0.0);
}

#[test]
fn austrian_rap_is_deutschrap() {
    let plays = many("AT", 3, 30, "Hip-Hop", 200);
    let buckets = taste(&plays, now(), country, &defaults(), &[]);
    assert_eq!(keys(&buckets), ["taste:hip-hop@dach"]);
    assert_eq!(buckets[0].region, Some(Region::Dach));
    assert_eq!((buckets[0].plays, buckets[0].artists), (30, 3));
    assert_eq!(name(&buckets[0], &defaults()), "Deutschrap");
}

#[test]
fn the_largest_buckets_come_first_up_to_the_count() {
    let mut plays = many("DE", 4, 40, "Deutschrap", 200); // 8000, 38%
    plays.extend(many("US", 3, 30, "Hip Hop", 200)); // 6000, 29%
    plays.extend(many("Pop", 5, 25, "Pop", 200)); // 5000, 24%
    plays.extend(many("Jazz", 3, 10, "Jazz", 200)); // 2000, 10%: too few plays anyway
    let buckets = taste(&plays, now(), country, &defaults(), &[]);
    assert_eq!(
        keys(&buckets),
        ["taste:hip-hop@dach", "taste:hip-hop@us", "taste:pop"]
    );
    let names: Vec<String> = buckets.iter().map(|b| name(b, &defaults())).collect();
    assert_eq!(names, ["Deutschrap", "US-Rap", "Best of Pop"]);
    assert!((buckets[0].share - 8000.0 / 21000.0 * 100.0).abs() < 1e-9);

    let one = GeneratedPlaylistSettings {
        taste_mix_count: 1,
        ..defaults()
    };
    assert_eq!(
        keys(&taste(&plays, now(), country, &one, &[])),
        ["taste:hip-hop@dach"]
    );
}

#[test]
fn a_region_too_small_alone_joins_its_genre() {
    let mut plays = many("GB", 3, 20, "Rap", 50); // 1000, 5%
    plays.extend(many("Artist", 3, 30, "Hip-Hop", 200)); // 6000
    plays.extend(many("Pop", 5, 65, "Pop", 200)); // 13000
    let buckets = taste(&plays, now(), country, &defaults(), &[]);
    assert_eq!(keys(&buckets), ["taste:pop", "taste:hip-hop"]);
    assert_eq!((buckets[1].plays, buckets[1].artists), (50, 6));
    assert!((buckets[1].share - 35.0).abs() < 1e-9);
    assert_eq!(name(&buckets[1], &defaults()), "Best of Hip-Hop");
}

#[test]
fn spellings_of_one_genre_are_one_bucket() {
    let mut plays = Vec::new();
    for tag in ["Hip Hop", "Hip-Hop", "Rap", "HipHop", "hip hop"] {
        plays.extend(many("Artist", 3, 6, tag, 100));
    }
    let buckets = taste(&plays, now(), country, &defaults(), &[]);
    assert_eq!(keys(&buckets), ["taste:hip-hop"]);
    assert_eq!(buckets[0].plays, 30);
}

#[test]
fn a_shown_bucket_stays_until_it_falls_below_the_remove_share() {
    // Rock at 12%: under the create share (15), over the remove share (10).
    let mut plays = many("Rock", 3, 24, "Rock", 100);
    plays.extend(many("Pop", 5, 88, "Pop", 200));
    assert_eq!(
        keys(&taste(&plays, now(), country, &defaults(), &[])),
        ["taste:pop"]
    );
    let shown = ["taste:rock".to_string()];
    assert_eq!(
        keys(&taste(&plays, now(), country, &defaults(), &shown)),
        ["taste:pop", "taste:rock"]
    );

    // Rock at 8%: gone although shown.
    let mut plays = many("Rock", 3, 24, "Rock", 100);
    plays.extend(many("Pop", 5, 138, "Pop", 200));
    assert_eq!(
        keys(&taste(&plays, now(), country, &defaults(), &shown)),
        ["taste:pop"]
    );
}

#[test]
fn a_bucket_needs_enough_plays_and_artists() {
    // All the listening, but two artists.
    let two = many("Rock", 2, 40, "Rock", 200);
    assert!(taste(&two, now(), country, &defaults(), &[]).is_empty());
    // Three artists, 19 plays.
    let few = many("Rock", 3, 19, "Rock", 200);
    assert!(taste(&few, now(), country, &defaults(), &[]).is_empty());
    let fewer_artists = GeneratedPlaylistSettings {
        taste_min_artists: 2,
        ..defaults()
    };
    assert_eq!(
        keys(&taste(&two, now(), country, &fewer_artists, &[])),
        ["taste:rock"]
    );
}

#[test]
fn a_cold_start_has_no_taste() {
    assert!(taste(&[], now(), country, &defaults(), &[]).is_empty());
    let untagged: Vec<Play> = many("Pop", 5, 50, "Pop", 200)
        .into_iter()
        .map(|p| Play { genre: None, ..p })
        .collect();
    assert!(taste(&untagged, now(), country, &defaults(), &[]).is_empty());
    let old: Vec<Play> = (0..50)
        .map(|i| play(&format!("Pop {}", i % 5), "Pop", 200, WINDOW_DAYS + 1))
        .collect();
    assert!(taste(&old, now(), country, &defaults(), &[]).is_empty());
}

#[test]
fn regionless_genres_are_one_list_and_names_can_be_set() {
    let mut plays = many("DE", 3, 30, "Schlager", 200);
    plays.extend(many("AT", 3, 30, "Hip-Hop", 200));
    let settings = GeneratedPlaylistSettings {
        taste_names: "hip-hop@dach=Rap auf Deutsch".into(),
        ..defaults()
    };
    let buckets = taste(&plays, now(), country, &settings, &[]);
    assert_eq!(keys(&buckets), ["taste:hip-hop@dach", "taste:schlager"]);
    assert_eq!(name(&buckets[0], &settings), "Rap auf Deutsch");
    assert_eq!(name(&buckets[1], &settings), "Best of Schlager");
}

#[test]
fn built_in_names_are_german() {
    let bucket = |genre: &str, region| Bucket {
        key: String::new(),
        genre: genre.into(),
        region,
        share: 0.0,
        plays: 0,
        artists: 0,
    };
    for (genre, region, expected) in [
        ("Hip-Hop", Some(Region::Dach), "Deutschrap"),
        ("Hip-Hop", Some(Region::Us), "US-Rap"),
        ("Hip-Hop", Some(Region::Gb), "UK-Rap"),
        ("Hip-Hop", None, "Best of Hip-Hop"),
        ("Pop", Some(Region::Dach), "Deutschpop"),
        ("Pop", None, "Best of Pop"),
        ("Rock", Some(Region::Dach), "Deutschrock"),
        ("Rock", None, "Best of Rock"),
        ("Metal", Some(Region::Us), "US-Metal"),
        ("Metal", Some(Region::Dach), "DACH-Metal"),
        ("Classical", None, "Best of Klassik"),
    ] {
        assert_eq!(
            name(&bucket(genre, region), &defaults()),
            expected,
            "{genre} {region:?}"
        );
    }
    assert_eq!(
        defaults().taste_comment("Deutschrap"),
        "Weil du viel Deutschrap hörst"
    );
}

#[test]
fn a_profile_needs_enough_recent_plays() {
    let mut plays = many("Pop", 5, 29, "Pop", 200);
    assert!(!profile_ready(&plays, now(), 30));
    plays.push(play("Pop 0", "Pop", 200, WINDOW_DAYS + 5));
    assert!(!profile_ready(&plays, now(), 30));
    plays.push(play("Pop 0", "Pop", 200, 3));
    assert!(profile_ready(&plays, now(), 30));
    assert!(profile_ready(&[], now(), 0));
}

#[test]
fn hours_a_week_average_over_the_window() {
    // Five hours in the last week; ten in the last two weeks; one play older than both.
    let plays = vec![
        play("A", "Pop", 5 * 3600, 2),
        play("A", "Pop", 5 * 3600, 10),
        play("A", "Pop", 100 * 3600, 30),
    ];
    assert!((hours_per_week(&plays, now(), 7) - 5.0).abs() < 1e-9);
    assert!((hours_per_week(&plays, now(), 14) - 5.0).abs() < 1e-9);
    assert_eq!(hours_per_week(&[], now(), WINDOW_DAYS), 0.0);
}

#[test]
fn someone_new_is_averaged_from_their_first_play_over_two_weeks_at_least() {
    // Thirty hours in their first twenty days: 10.5 a week, not 30 over ninety days.
    let new: Vec<Play> = (1..=20).map(|day| play("A", "Pop", 5400, day)).collect();
    assert!((hours_per_week(&new, now(), WINDOW_DAYS) - 10.5).abs() < 1e-9);
    // Six hours on the first evening are three a week, not forty-two.
    let evening = [play("A", "Pop", 6 * 3600, 1)];
    assert!((hours_per_week(&evening, now(), WINDOW_DAYS) - 3.0).abs() < 1e-9);
    // Plays older than the window never stretch it past the window.
    let old = [play("A", "Pop", 3600, 400), play("A", "Pop", 90 * 3600, 89)];
    let hours = hours_per_week(&old, now(), WINDOW_DAYS);
    assert!((hours - 90.0 / (89.0 / 7.0)).abs() < 1e-9, "{hours}");
}

#[test]
fn activity_is_the_default_five_hours_a_week_over_the_rolling_ninety_days() {
    let active = f64::from(defaults().effective_taste_active_hours_per_week());
    // Thirteen five-hour plays in the window: 65 h over 90/7 weeks is just over five a week.
    let mut plays: Vec<Play> = (0..13).map(|i| play("A", "Pop", 5 * 3600, 1 + i * 6)).collect();
    assert!(hours_per_week(&plays, now(), WINDOW_DAYS) >= active);
    // A play of the first evening is short: 60 h and a bit is under five a week.
    plays[12].seconds = 60;
    plays[12].played_at = now() - TimeDelta::days(WINDOW_DAYS - 1);
    assert!(hours_per_week(&plays, now(), WINDOW_DAYS) < active);
}

#[test]
fn a_key_in_any_spelling_names_one_bucket() {
    let key_of = |raw: &str| parse_key(raw).map(|bucket| bucket.key);
    assert_eq!(key_of(" Hip Hop@DACH ").as_deref(), Some("taste:hip-hop@dach"));
    // Every genre taste makes reads back, Dance too, whose name no tag pattern holds.
    assert_eq!(key_of("taste:dance@us").as_deref(), Some("taste:dance@us"));
    assert_eq!(key_of("r&b@gb").as_deref(), Some("taste:r&b@gb"));
    assert_eq!(key_of("schlager@dach").as_deref(), Some("taste:schlager"));
    // A German tag without a region is from DACH; a region written out wins.
    for german in ["deutschrap", "German Rap", "deutsch-rap", "taste:deutschrap"] {
        assert_eq!(key_of(german).as_deref(), Some("taste:hip-hop@dach"), "{german}");
    }
    assert_eq!(key_of("hip-hop").as_deref(), Some("taste:hip-hop"));
    assert_eq!(key_of("deutschrap@us").as_deref(), Some("taste:hip-hop@us"));
    for bad in ["", "taste:", "pop@fr", "<b>", "pop@"] {
        assert_eq!(key_of(bad), None, "{bad}");
    }
}

#[test]
fn german_austrian_and_swiss_rap_is_one_deutschrap_while_us_and_uk_rap_are_their_own() {
    let mut plays = many("DE", 1, 10, "Deutschrap", 200);
    plays.extend(many("AT", 1, 10, "Hip-Hop", 200));
    plays.extend(many("CH", 1, 10, "Rap", 200));
    plays.extend(many("US", 3, 30, "Hip Hop", 200));
    plays.extend(many("GB", 3, 30, "hiphop", 200));
    let buckets = taste(&plays, now(), country, &defaults(), &[]);
    // Equal shares: the keys break the tie.
    assert_eq!(
        keys(&buckets),
        ["taste:hip-hop@dach", "taste:hip-hop@gb", "taste:hip-hop@us"]
    );
    assert_eq!((buckets[0].plays, buckets[0].artists), (30, 3));
    let names: Vec<String> = buckets.iter().map(|b| name(b, &defaults())).collect();
    assert_eq!(names, ["Deutschrap", "UK-Rap", "US-Rap"]);
    // "UK" is Great Britain too, and a code is read in any case.
    assert_eq!(region_of(Some("uk"), "Rap"), Some(Region::Gb));
    assert_eq!(region_of(Some(" ch "), "Rap"), Some(Region::Dach));
}

#[test]
fn every_key_taste_writes_reads_back_as_itself() {
    let mut genres: Vec<&str> = TABLE.iter().map(|(_, genre)| genre.as_str()).collect();
    genres.dedup();
    for genre in genres {
        for region in [None, Some(Region::Dach), Some(Region::Us), Some(Region::Gb)] {
            let written = key(genre, region);
            let Some(read) = parse_key(&written) else {
                panic!("{written} does not read back");
            };
            assert_eq!(read.genre, genre, "{written}");
            if REGIONLESS.contains(&genre) {
                // One list wherever the artists are from: the region is dropped.
                assert_eq!(read.key, key(genre, None), "{written}");
                assert_eq!(read.region, None, "{written}");
            } else {
                assert_eq!(read.key, written);
                assert_eq!(read.region, region, "{written}");
            }
        }
    }
}

#[test]
fn a_set_name_is_found_by_its_key_in_any_spelling() {
    let settings = GeneratedPlaylistSettings {
        taste_names: "taste:hip-hop@dach=Rap auf Deutsch; Hip Hop@US=Ami-Rap; schlager@dach=Schlagerparty"
            .into(),
        ..defaults()
    };
    for (raw, expected) in [
        ("hip-hop@dach", "Rap auf Deutsch"),
        ("hip-hop@us", "Ami-Rap"),
        ("schlager", "Schlagerparty"),
        ("hip-hop@gb", "UK-Rap"),
    ] {
        let bucket = parse_key(raw).expect("a bucket");
        assert_eq!(name(&bucket, &settings), expected, "{raw}");
    }
}
