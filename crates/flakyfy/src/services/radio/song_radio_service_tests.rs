use super::*;

fn song(id: &str, artist: &str, title: &str) -> Song {
    Song {
        id: id.to_string(),
        artist: artist.to_string(),
        title: title.to_string(),
        ..Default::default()
    }
}

#[test]
fn a_radio_holds_one_copy_of_each_song_and_none_of_the_seed() {
    let seed = RadioSeed::new("Seed", "Seed Song", None, Some(song("seed", "Seed", "Seed Song")));
    let mut played = Played::after(&seed);
    assert!(
        !played.take(&song("seed", "Seed", "Seed Song")),
        "the seed itself"
    );
    assert!(
        !played.take(&song("seed-copy", "Seed", "Seed Song")),
        "another copy of the seed"
    );
    assert!(played.take(&song("a", "Near", "Near Song")));
    assert!(
        !played.take(&song("a", "Near", "Near Song")),
        "the same song twice"
    );
    assert!(
        !played.take(&song("b", "near", "near song")),
        "another copy, by artist and title"
    );
    assert!(played.take(&song("c", "Near", "Other Song")));
}

#[test]
fn an_artist_radio_keys_no_seed_title_and_untitled_songs_are_told_apart_by_id() {
    let mut played = Played::after(&RadioSeed::new("Seed", "", None, None));
    assert!(played.take(&song("a", "Seed", "")));
    assert!(played.take(&song("b", "Seed", "")));
    assert!(!played.take(&song("a", "Seed", "")));
}

/// A song by one artist, its title its id.
fn titled(title: &str) -> Song {
    Song {
        id: title.into(),
        artist: "An Artist".into(),
        title: title.into(),
        ..Default::default()
    }
}

// Titles that share their words but not their recording each play; a remaster or a featured
// credit makes no other song.
#[test]
fn a_radio_keeps_remixes_takes_and_movements_apart() {
    for (one, other, apart) in [
        (
            "Bad Romance (Chew Fu Remix)",
            "Bad Romance (Skrillex Remix)",
            true,
        ),
        ("Sonata No. 14 (Adagio)", "Sonata No. 14 (Presto)", true),
        ("1. Allegro", "3. Allegro", true),
        ("Interlude (Alpha)", "Interlude (Beta)", true),
        ("Song (Alternate Take)", "Song", true),
        ("Song (Live)", "Song", true),
        ("Song (Acoustic)", "Song", true),
        ("Song (2011 Remaster)", "Song", false),
        ("Song (feat. Guest)", "Song", false),
    ] {
        let mut played = Played::after(&RadioSeed::new("An Artist", one, None, None));
        assert!(!played.take(&titled(one)), "{one}");
        assert_eq!(played.take(&titled(other)), apart, "{one} / {other}");
    }
}
