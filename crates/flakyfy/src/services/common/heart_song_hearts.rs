//! A person's song hearts that are only on their way, on disk (`song-hearts.json`, the album
//! hearts' store kept a second time, with the song's external id where an album's goes): one
//! record from the star until the song's chain ends, so a restart queues again each heart whose
//! chain did not end. The tracker and the queue hold nothing across a restart; a song held for a
//! wait has the hold's own record, which then wins, and a song's chain that ends in a hold ends
//! its record too.
//!
//! A heart taken back while the server was down cannot be seen here (the star and the unstar
//! both pass through Flakyfy, so nothing could have been unstarred meanwhile); a heart taken back
//! while it runs ends its record ([`HeartAcquisitionCoordinator::forget_song_heart`]).

use super::*;
use crate::services::common::heart_take_back::pair_of;

impl HeartAcquisitionCoordinator {
    /// Gives the coordinator the saved song hearts. Once only; a second call changes nothing.
    /// What the registry knew of each saved song goes back into the registry.
    pub fn use_song_hearts(&self, store: Arc<AlbumHeartStore>) {
        if self.song_hearts.set(store.clone()).is_ok()
            && let Some(registry) = self.extras.id_registry.as_ref()
        {
            store.restore_into(registry);
        }
    }

    /// [`Self::queue_heart`] for a star's heart: the heart is saved first, and its record ends
    /// with the song's chain.
    pub(crate) fn queue_song_heart(
        self: &Arc<Self>,
        provider: &str,
        external_id: &str,
        item_id: &str,
        who: &str,
        target: AcquisitionTarget,
        run: Option<HeartRun>,
    ) {
        let saved = self.song_hearts.get().and_then(|store| {
            let who = who.trim();
            if who.is_empty() {
                return None;
            }
            // A song hearted again is one heart: the older record goes.
            store.remove_person_album(who, provider, external_id);
            let mut heart = AlbumHeart::new(who, provider, external_id);
            heart.item_id = item_id.to_string();
            heart.catalog = self.catalog_of(external_id);
            // Whether the star waits to be a favorite (not Flakyfy's own Add), so a restart holds it again.
            heart.favorite = self
                .extras
                .stars
                .as_ref()
                .is_some_and(|stars| stars.names_song(provider, external_id, who));
            Some(store.add(heart))
        });
        // Queued by this process, so a start that comes later (a member's) does not queue it again.
        if let Some(number) = saved {
            self.song_hearts_started.lock().insert(number);
        }
        self.queue_heart_saved(provider, external_id, Some(who), target, run, saved);
    }

    /// `who` took back the heart on the song: no record of it is left, and no start brings it
    /// back.
    pub(super) fn forget_song_heart(&self, provider: &str, external_id: &str, who: &str) {
        if let Some(store) = self.song_hearts.get() {
            store.remove_person_album(who, provider, external_id);
        }
    }

    /// Queues again the saved song hearts of `phase`, oldest first, each once in this process:
    /// owners and the people whose music goes to the shared library first, family members once
    /// their places are ready. A song a hold lists the person in is left to the hold, which
    /// resumes it, and its record ends; a person who may not have their music fetched now is
    /// left alone.
    pub(crate) fn start_song_hearts(self: &Arc<Self>, phase: StartPhase) {
        let Some(store) = self.song_hearts.get().cloned() else {
            return;
        };
        for heart in store.records() {
            let (this_phase, target) = match self.target_for(&heart.user) {
                HeartTarget::Library(AcquisitionTarget::Shared) => {
                    (StartPhase::Owners, AcquisitionTarget::Shared)
                }
                HeartTarget::Library(member) => (StartPhase::Members, member),
                HeartTarget::Refused(_) => continue,
            };
            if this_phase != phase || !self.song_hearts_started.lock().insert(heart.number) {
                continue;
            }
            if self.song_hold_of(&heart) {
                store.remove(heart.number);
                continue;
            }
            self.replay_song_heart(&heart, target);
        }
    }

    /// Whether a hold of the song lists `heart`'s person: the hold resumes it.
    fn song_hold_of(&self, heart: &AlbumHeart) -> bool {
        let Some(holds) = self.extras.holds.as_ref() else {
            return false;
        };
        holds
            .records_for(&track_base_key(&heart.provider, &heart.album_id))
            .iter()
            .any(|record| {
                Self::outage_people(record)
                    .iter()
                    .flatten()
                    .any(|person| eq_ignore_case(person.trim(), heart.user.trim()))
            })
    }

    /// The saved song heart's chain, with the row and the run a star makes.
    fn replay_song_heart(self: &Arc<Self>, heart: &AlbumHeart, target: AcquisitionTarget) {
        info!(
            "Queueing {}'s heart on {} again after a restart",
            heart.user, heart.album_id
        );
        let routing = self.catalog_of(&heart.album_id);
        // The favorite's hold lived in memory; held before the queue, as a star holds it.
        if heart.favorite
            && let Some(stars) = self.extras.stars.as_ref()
        {
            stars.hold_again(&heart.provider, &heart.album_id, &heart.item_id, &heart.user);
        }
        if let Some(tracker) = self.tracker() {
            tracker.begin(
                &heart.provider,
                &heart.album_id,
                Some(heart.item_id.as_str()).filter(|id| !id.is_empty()),
                Some(heart.user.as_str()),
                routing.as_ref().and_then(|r| r.artist.as_deref()),
                routing.as_ref().and_then(|r| r.title.as_deref()),
                routing.as_ref().and_then(|r| r.album.as_deref()),
            );
        }
        // The run an unstar finds, as a star's section makes it.
        let run = pair_of(&heart.provider, &heart.album_id, &heart.user).map(|pair| {
            let id = self.book.lock().register(&pair.0, vec![pair.1.clone()]);
            self.book.wrap(id)
        });
        self.queue_heart_saved(
            &heart.provider,
            &heart.album_id,
            Some(heart.user.as_str()),
            target,
            run,
            Some(heart.number),
        );
    }
}
