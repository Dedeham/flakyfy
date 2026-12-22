//! Deezer as the first source of Discover Weekly: the artists related to each of an account's
//! favourite artists, then those artists' most played songs. Keyless; every call goes through the
//! catalog client, so its rate limit, its background lane and its reading of an error answer
//! (HTTP 200 with an `error` body counts as no answer) apply.

use std::collections::HashSet;
use std::sync::Arc;

use flakyfy_core::charts::top_songs::CatalogTrack;
use flakyfy_core::radio::discover_weekly::{AlbumFacts, Candidate};
use tokio::time::Instant;

use crate::services::metadata::DeezerMetadataService;

/// Related artists asked per seed, and songs taken from each one's top list.
const RELATED_PER_SEED: i32 = 6;
const TOP_PER_ARTIST: i32 = 10;

/// A suggested song, with what an outside song is made from.
#[derive(Debug, Clone)]
pub struct Found {
    pub candidate: Candidate,
    pub source: &'static str,
    pub track: CatalogTrack,
}

pub struct DeezerSource {
    deezer: Arc<DeezerMetadataService>,
}

impl DeezerSource {
    pub fn new(deezer: Arc<DeezerMetadataService>) -> Self {
        DeezerSource { deezer }
    }

    /// Songs of artists related to the seeds (artist name, how much the account likes them),
    /// scored by the seed's score, the source `weight`, and how close the related artist and the
    /// song rank. Err when Deezer gave nothing for any seed.
    pub async fn suggest(
        &self,
        seeds: &[(String, f64)],
        weight: f64,
        until: Instant,
    ) -> Result<Vec<Found>, String> {
        let mut found = Vec::new();
        let mut taken = HashSet::new();
        for (name, liked) in seeds {
            // A refresh has a deadline: what is found by then is the list.
            if Instant::now() >= until && !found.is_empty() {
                break;
            }
            let Some(seed) = self
                .deezer
                .search_artists_on(name, 1, true)
                .await
                .into_iter()
                .next()
            else {
                continue;
            };
            for (rank, artist) in self
                .deezer
                .related_artists(&seed.deezer_id, RELATED_PER_SEED)
                .await
                .into_iter()
                .enumerate()
            {
                if artist.name.eq_ignore_ascii_case(name) || !taken.insert(artist.deezer_id.clone()) {
                    continue;
                }
                let Some(top) = self
                    .deezer
                    .get_artist_top(&artist.deezer_id, TOP_PER_ARTIST)
                    .await
                else {
                    continue;
                };
                for (place, track) in top.iter().enumerate() {
                    let score = weight * liked / (1.0 + rank as f64 * 0.25) / (1.0 + place as f64 * 0.15);
                    found.push(Found {
                        candidate: Candidate {
                            artist: track.artist.clone(),
                            title: track.title.clone(),
                            score,
                        },
                        source: "deezer",
                        track: track.clone(),
                    });
                }
            }
        }
        if found.is_empty() {
            return Err("Deezer gave no related songs".to_string());
        }
        Ok(found)
    }

    /// The album year and genre of a suggested song, from Deezer on its background lane (both
    /// cached). A song without a Deezer album is first found on Deezer by artist and title.
    /// `genre` reads the album's whole record (two calls) instead of only its year (one).
    pub async fn album_facts(&self, track: &CatalogTrack, genre: bool) -> AlbumFacts {
        let album_id = match track.album_id.as_deref().and_then(|id| id.parse::<i64>().ok()) {
            Some(id) => Some(id),
            None => self
                .deezer
                .enrich_track(&track.artist, &track.title, false, true)
                .await
                .and_then(|meta| meta.album_id),
        };
        let Some(id) = album_id.filter(|id| *id > 0) else {
            return AlbumFacts::default();
        };
        if !genre {
            return AlbumFacts {
                year: self.deezer.warm_album_year(id).await,
                genre: None,
            };
        }
        let detail = self
            .deezer
            .shared_album_detail(&id.to_string(), true)
            .await
            .detail;
        AlbumFacts {
            year: detail.as_ref().and_then(|album| album.year),
            genre: detail.and_then(|album| album.genre),
        }
    }

    /// The canary: Daft Punk's related artists (id 27) come back with data and no error.
    pub async fn probe(&self) -> Result<usize, String> {
        match self.deezer.related_artists("27", 5).await {
            related if related.is_empty() => Err("Deezer's related artists came back empty".to_string()),
            related => Ok(related.len()),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use flakyfy_core::settings::{AppSettings, SettingsStore};

    use super::*;
    use crate::services::metadata::deezer_rate_limit_handler::DeezerRateLimitHandler;
    use crate::services::metadata::deezer_rate_limiter::DeezerRateLimiter;
    use crate::services::test_support::{Matching, Routes};

    async fn source(routes: Vec<(&str, Vec<&str>)>) -> (DeezerSource, wiremock::MockServer) {
        let routes = Routes::new(routes, Matching::IgnoreCase);
        let server = routes.serve().await;
        let settings = SettingsStore::for_tests(AppSettings::default());
        let http = Arc::new(DeezerRateLimitHandler::new(Arc::new(DeezerRateLimiter::new())));
        let deezer = DeezerMetadataService::with_base_url(http, Arc::new(settings), server.uri());
        (DeezerSource::new(Arc::new(deezer)), server)
    }

    fn far() -> Instant {
        Instant::now() + std::time::Duration::from_secs(60)
    }

    const SEARCH: &str = r#"{"data":[{"id":5,"name":"Seed","nb_album":3,"nb_fan":9}]}"#;
    const RELATED: &str =
        r#"{"data":[{"id":7,"name":"Seed"},{"id":8,"name":"Neighbour","nb_album":2,"nb_fan":4}]}"#;
    const TOP: &str = r#"{"data":[
      {"id":1,"title":"First","readable":true,"duration":200,"artist":{"id":8,"name":"Neighbour"},"album":{"id":2,"title":"Rec"}},
      {"id":2,"title":"Second","readable":true,"duration":190,"artist":{"id":8,"name":"Neighbour"},"album":{"id":2,"title":"Rec"}}
    ]}"#;

    #[tokio::test]
    async fn related_artists_top_songs_come_back_scored_best_first_rank() {
        let (source, _server) = source(vec![
            ("/search/artist", vec![SEARCH]),
            ("/artist/5/related", vec![RELATED]),
            ("/artist/8/top", vec![TOP]),
        ])
        .await;
        let found = source
            .suggest(&[("Seed".to_string(), 2.0)], 1.0, far())
            .await
            .unwrap();
        // The seed itself (listed as related) is skipped; the neighbour's two songs are taken.
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].candidate.artist, "Neighbour");
        assert!(found[0].candidate.score > found[1].candidate.score);
        assert_eq!(found[0].source, "deezer");
    }

    /// Deezer answers HTTP 200 with an `error` body when a call fails: that is no answer.
    #[tokio::test]
    async fn an_error_body_is_no_answer() {
        let error = r#"{"error":{"type":"Exception","message":"Quota limit exceeded","code":4}}"#;
        let (source, _server) = source(vec![("/search/artist", vec![error])]).await;
        assert!(
            source
                .suggest(&[("Seed".to_string(), 1.0)], 1.0, far())
                .await
                .is_err()
        );
    }
}
