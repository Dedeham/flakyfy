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
