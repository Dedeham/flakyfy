//! Which songs, albums and artists several servers have. Two songs are the same when their
//! title, artist and album match (ignoring case, spaces and punctuation) and their lengths are
//! within two seconds; an album is on another server when one album there holds all its songs.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use unicode_normalization::UnicodeNormalization;

use crate::ids::Key;

const SAME_LENGTH: i64 = 2;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub id: String,
    #[serde(default)]
    pub album_id: String,
    #[serde(default)]
    pub artist_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration: i64,
}

impl Track {
    pub fn read(song: &Value) -> Option<Track> {
        let text = |key: &str| song[key].as_str().unwrap_or_default().to_string();
        let id = text("id");
        (!id.is_empty() && !is_outside(song)).then(|| Track {
            id,
            album_id: text("albumId"),
            artist_id: text("artistId"),
            title: text("title"),
            artist: text("artist"),
            album: text("album"),
            duration: song["duration"].as_i64().unwrap_or_default(),
        })
    }
}

/// Whether a row is a song, album or artist found online, not in any library.
pub fn is_outside(row: &Value) -> bool {
    row["isExternal"].as_bool() == Some(true) || row["id"].as_str().is_some_and(|id| id.starts_with("ext-"))
}

/// Every server's library, by the server's name, as it is kept on disk.
pub type Shelves = BTreeMap<String, Vec<Track>>;

#[derive(Default)]
pub struct Index {
    songs: HashMap<Key, Vec<Key>>,
    albums: HashMap<Key, Vec<Key>>,
    artist_names: HashMap<Key, String>,
    artists: HashMap<String, Vec<Key>>,
    /// Title and artist, or album and artist, to the servers that have it.
    owned: HashMap<String, HashSet<usize>>,
}

pub fn plain(text: &str) -> String {
    let kept: String = text
        .nfkc()
        .flat_map(char::to_lowercase)
        .filter(|c| c.is_alphanumeric())
        .collect();
    if kept.is_empty() {
        text.trim().to_lowercase()
    } else {
        kept
    }
}

fn joined(kind: &str, parts: &[&str]) -> String {
    let mut out = kind.to_string();
    for part in parts {
        out.push('\n');
        out.push_str(&plain(part));
    }
    out
}

impl Index {
    pub fn build(names: &[&str], shelves: &Shelves) -> Index {
        let mut index = Index::default();
        let mut same: HashMap<String, Vec<(usize, &Track)>> = HashMap::new();
        for (server, name) in names.iter().enumerate() {
            for track in shelves.get(*name).into_iter().flatten() {
                same.entry(joined("", &[&track.title, &track.artist, &track.album]))
                    .or_default()
                    .push((server, track));
                for (kind, what) in [("song", &track.title), ("album", &track.album)] {
                    index
                        .owned
                        .entry(joined(kind, &[what, &track.artist]))
                        .or_default()
                        .insert(server);
                }
                if !track.artist_id.is_empty() {
                    let key = (server, track.artist_id.clone());
                    if !index.artist_names.contains_key(&key) {
                        let artist = plain(&track.artist);
                        index.artists.entry(artist.clone()).or_default().push(key.clone());
                        index.artist_names.insert(key, artist);
                    }
                }
            }
        }
        let mut album_of: HashMap<Key, &str> = HashMap::new();
        for group in same.values() {
            for (server, track) in group {
                album_of.insert((*server, track.id.clone()), &track.album_id);
                let mut copies = Vec::new();
                for other in 0..names.len() {
                    let best = group
                        .iter()
                        .filter(|(s, t)| {
                            *s == other
                                && other != *server
                                && (t.duration - track.duration).abs() <= SAME_LENGTH
                        })
                        .min_by_key(|(_, t)| ((t.duration - track.duration).abs(), &t.id));
                    if let Some((_, best)) = best {
                        copies.push((other, best.id.clone()));
                    }
                }
                if !copies.is_empty() {
                    index.songs.insert((*server, track.id.clone()), copies);
                }
            }
        }
        index.match_albums(names, shelves, &album_of);
        index
    }

    fn match_albums(&mut self, names: &[&str], shelves: &Shelves, album_of: &HashMap<Key, &str>) {
        for (server, name) in names.iter().enumerate() {
            // Per album: on each other server, the one album holding every song so far.
            let mut whole: HashMap<&str, HashMap<usize, &str>> = HashMap::new();
            for track in shelves.get(*name).into_iter().flatten() {
                if track.album_id.is_empty() {
                    continue;
                }
                let copies = self.songs.get(&(server, track.id.clone()));
                let found: HashMap<usize, &str> = copies
                    .into_iter()
                    .flatten()
                    .filter_map(|copy| Some((copy.0, *album_of.get(copy)?)))
                    .filter(|(_, album)| !album.is_empty())
                    .collect();
                match whole.get_mut(track.album_id.as_str()) {
                    Some(so_far) => so_far.retain(|other, album| found.get(other) == Some(album)),
                    None => {
                        whole.insert(&track.album_id, found);
                    }
                }
            }
            for (album, copies) in whole {
                if !copies.is_empty() {
                    let mut copies: Vec<Key> = copies.into_iter().map(|(s, a)| (s, a.to_string())).collect();
                    copies.sort();
                    self.albums.insert((server, album.to_string()), copies);
                }
            }
        }
    }

    /// The same song, album, artist or cover on the other servers, in the servers' order.
    pub fn copies(&self, key: &Key) -> Vec<Key> {
        if let Some(copies) = self.songs.get(key).or_else(|| self.albums.get(key)) {
            return copies.clone();
        }
        if self.artist_names.contains_key(key) {
            return self.twins(key).into_iter().filter(|twin| twin != key).collect();
        }
        // Navidrome's cover ids: mf-<song>_<time>, al-<album>_<time>, ar-<artist>_<time>.
        for kind in ["mf-", "al-", "ar-"] {
            if let Some(rest) = key.1.strip_prefix(kind) {
                let raw = rest.split('_').next().unwrap_or(rest).to_string();
                return self
                    .copies(&(key.0, raw))
                    .into_iter()
                    .map(|(server, id)| (server, format!("{kind}{id}")))
                    .collect();
            }
        }
        Vec::new()
    }

    /// The artist on every server that has them, the one asked about included.
    pub fn twins(&self, key: &Key) -> Vec<Key> {
        self.artist_names
            .get(key)
            .and_then(|name| self.artists.get(name))
            .cloned()
            .unwrap_or_else(|| vec![key.clone()])
    }

    /// Whether a server earlier in the list, among `members`, already shows this row.
    pub fn shown_earlier(&self, members: &[usize], server: usize, id: &str) -> bool {
        self.copies(&(server, id.to_string()))
            .iter()
            .any(|(other, _)| *other < server && members.contains(other))
    }

    /// Whether one of `members` has in its library what this outside row offers.
    pub fn owned(&self, members: &[usize], row: &Value) -> bool {
        let artist = row["artist"].as_str().unwrap_or_default();
        let song = row["title"]
            .as_str()
            .filter(|_| row["isDir"].as_bool() != Some(true));
        let key = match (song, row["name"].as_str().or(row["album"].as_str())) {
            (Some(title), _) if row["songCount"].is_null() => joined("song", &[title, artist]),
            (_, Some(album)) => joined("album", &[album, artist]),
            _ => return false,
        };
        self.owned
            .get(&key)
            .is_some_and(|servers| members.iter().any(|m| servers.contains(m)))
    }

    /// How many songs have a copy, each counted once.
    pub fn songs_on_several(&self) -> usize {
        self.songs
            .iter()
            .filter(|((server, _), copies)| copies.iter().all(|(other, _)| other > server))
            .count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(id: &str, title: &str, album: &str, duration: i64) -> Track {
        Track {
            id: id.into(),
            album_id: format!("al{}", album.len()),
            artist_id: "ar".into(),
            title: title.into(),
            artist: "The Band".into(),
            album: album.into(),
            duration,
        }
    }

    fn index(a: Vec<Track>, b: Vec<Track>) -> Index {
        Index::build(&["a", "b"], &Shelves::from([("a".into(), a), ("b".into(), b)]))
    }

    #[test]
    fn a_song_matches_by_words_and_length() {
        let i = index(
            vec![track("1", "Don't Stop", "Best", 200)],
            vec![
                track("7", "DON’T  STOP", "best", 201),
                track("8", "Don't Stop", "Best", 260),
            ],
        );
        assert_eq!(i.copies(&(0, "1".into())), [(1, "7".to_string())]);
        assert_eq!(i.copies(&(1, "8".into())), []);
        assert_eq!(i.songs_on_several(), 1);
        assert!(i.shown_earlier(&[0, 1], 1, "7"));
        assert!(!i.shown_earlier(&[1], 1, "7"), "server a is down");
        assert!(!i.shown_earlier(&[0, 1], 0, "1"));
        assert_eq!(i.copies(&(0, "mf-1_abc".into())), [(1, "mf-7".to_string())]);
    }

    #[test]
    fn an_album_counts_as_a_copy_only_when_whole() {
        let i = index(
            vec![track("1", "One", "Best", 100)],
            vec![track("7", "One", "Best", 100), track("8", "Two", "Best", 100)],
        );
        assert!(i.shown_earlier(&[0, 1], 1, "7"));
        assert!(
            !i.shown_earlier(&[0, 1], 1, "al4"),
            "it has a song the other lacks"
        );
        assert_eq!(i.copies(&(0, "al4".into())), [(1, "al4".to_string())]);
    }
}
