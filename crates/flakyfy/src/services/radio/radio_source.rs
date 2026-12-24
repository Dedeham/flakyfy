//! `IRadioSource`: a place radio's suggestions come from. The records it answers with are
//! `flakyfy_core::radio::radio_types`.

use async_trait::async_trait;
use flakyfy_core::last_fm::{SimilarArtist, SimilarTrack};
use flakyfy_core::radio::{RadioAnswer, RadioSeed};
use indexmap::IndexMap;

/// A place radio's suggestions come from.
#[async_trait]
pub trait IRadioSource: Send + Sync {
    /// A `radio_provider` key.
    fn provider(&self) -> &'static str;

    /// Switched on and set up. A source that is unreachable still says true and answers nothing.
    fn available(&self) -> bool;

    /// Answers from this server's own data, with no network call.
    fn local(&self) -> bool {
        false
    }

    /// Songs like the seed. `Err` when the source fails: the set counts it as a failure.
    async fn songs_like(
        &self,
        seed: &RadioSeed,
        count: i32,
        auth: &IndexMap<String, String>,
    ) -> anyhow::Result<RadioAnswer>;

    /// Songs for a station built on a tag ("phonk"). Most sources have none.
    async fn tag(&self, _tag: &str, _count: i32) -> anyhow::Result<RadioAnswer> {
        Ok(RadioAnswer::nothing(self.provider()))
    }

    /// The artist's own songs, the most played first, from this server's own data.
    fn artist_songs(&self, _artist: &str, _count: usize) -> Vec<SimilarTrack> {
        Vec::new()
    }

    /// Artists like this one, the closest first, from this server's own data.
    fn similar_artists(&self, _artist: &str, _count: usize) -> Vec<SimilarArtist> {
        Vec::new()
    }

    /// The genres that fit the artist, best first, from this server's own data.
    fn artist_genres(&self, _artist: &str, _count: usize) -> Vec<String> {
        Vec::new()
    }
}
