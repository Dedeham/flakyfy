//! One recording is never filed twice. A source that offers a re-upload under another artist
//! (YouTube Music's "<name> - Topic" channels) passes the by-name ownership check, but the
//! fingerprint then names the same MusicBrainz recording the library already holds. This
//! check runs after identify and before placement, under the download lock, so two downloads
//! of one recording are placed one after the other and the second sees the first.

use std::time::{Duration, Instant};

use flakyfy_core::common::dotnet;
use flakyfy_core::fingerprint::VerificationVerdict;
use flakyfy_core::models::domain::Song;

use super::{BaseDownloadService, is_flac_path};
use crate::services::family::LibraryScope;

/// How long a placed recording is remembered here. Navidrome lists a file only after a scan,
/// so this covers the gap until the library holds it.
const REMEMBERED_FOR: Duration = Duration::from_secs(60 * 60);

/// The recording a fingerprint confirmed for a download, lower case, or `None`.
pub(super) fn confirmed_recording(song: &Song) -> Option<String> {
    let verification = song.verification.as_deref()?;
    if verification.verdict != VerificationVerdict::Confirmed {
        return None;
    }
    verification
        .recording_id
        .clone()
        .or_else(|| song.music_brainz_recording_id.clone())
        .map(|id| dotnet::to_lower_invariant(id.trim()))
        .filter(|id| !id.is_empty())
}

impl BaseDownloadService {
    /// Where the library already holds the recording `song` was confirmed to be, when that copy
    /// is as good as the file just landed (a lossy copy never stands in for a lossless one).
    pub(super) async fn recording_already_held(
        &self,
        song: &Song,
        requested_artist: &str,
        landed_path: &str,
    ) -> Option<String> {
        let id = confirmed_recording(song)?;
        let new_is_lossless = is_flac_path(landed_path);
        let remembered = {
            let mut seen = self.placed_recordings.lock();
            seen.retain(|_, (at, _)| at.elapsed() < REMEMBERED_FOR);
            seen.get(&id).map(|(_, path)| path.clone())
        };
        if let Some(path) = remembered
            && std::path::Path::new(&path).exists()
            && (!new_is_lossless || is_flac_path(&path))
        {
            return Some(path);
        }
        let ownership = self.services.ownership.as_ref()?;
        let mut names: Vec<String> = Vec::new();
        let matched = song.verification.as_deref().and_then(|v| v.r#match.as_ref());
        for name in [
            matched.map(|m| m.artists.join(", ")),
            matched.and_then(|m| m.primary_artist().map(str::to_string)),
            song.album_artist.clone(),
            song.primary_artist.clone(),
            Some(song.artist.clone()),
            Some(requested_artist.to_string()),
        ]
        .into_iter()
        .flatten()
        {
            let name = name.trim().to_string();
            if !name.is_empty() && !names.iter().any(|known| dotnet::eq_ignore_case(known, &name)) {
                names.push(name);
            }
        }
        ownership
            .find_by_ids_in(&LibraryScope::Shared, &names, std::slice::from_ref(&id), &[])
            .await
            .filter(|owned| owned.lossless || !new_is_lossless)
            .map(|owned| owned.absolute_path)
    }

    /// Remembers that `path` now holds `song`'s recording, when a fingerprint confirmed one.
    pub(super) fn note_recording_placed(&self, song: &Song, path: &str) {
        if let Some(id) = confirmed_recording(song) {
            self.placed_recordings
                .lock()
                .insert(id, (Instant::now(), path.to_string()));
        }
    }
}
