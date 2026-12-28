//! The line listeners' lists are made in. Making one listener's lists walks their whole library
//! and asks the catalogs, so only a few are made at the same time (RefreshesAtOnce) and everyone
//! else waits their turn: first come, first served, except that a listener who has no lists yet
//! goes before the ones whose lists are only being renewed. The dashboard shows the line.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use flakyfy_core::common::Clock;
use parking_lot::Mutex;
use serde::Serialize;
use tokio::sync::Notify;

/// How many of the last runs the expected times are worked out from.
const RUNS_KEPT: usize = 20;
/// How often a waiting listener looks again on its own, for a raised RefreshesAtOnce.
const LOOK_AGAIN: Duration = Duration::from_secs(5);

/// Whose lists are being made now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Running {
    pub user: String,
    pub started_at: DateTime<Utc>,
}

/// Who waits, in the order they go.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Waiting {
    pub user: String,
    pub queued_at: DateTime<Utc>,
    /// About when it is their turn, from how long the last runs took; None before the first.
    pub expected_at: Option<DateTime<Utc>>,
}

/// Whose lists are old enough to be made again, and when.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Next {
    pub user: String,
    pub due_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// The line as the dashboard shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueView {
    pub at_once: usize,
    pub running: Vec<Running>,
    pub waiting: Vec<Waiting>,
    /// Neither running nor waiting, soonest first.
    pub next: Vec<Next>,
}

struct Place {
    id: u64,
    user: String,
    /// They have no lists yet.
    first: bool,
    /// When they joined the line, then when their turn began.
    since: DateTime<Utc>,
}

#[derive(Default)]
struct Line {
    last_id: u64,
    waiting: Vec<Place>,
    running: Vec<Place>,
    /// How long the last runs took, newest last.
    took: VecDeque<TimeDelta>,
}

/// The line itself.
pub struct RefreshQueue {
    at_once: Box<dyn Fn() -> usize + Send + Sync>,
    clock: Clock,
    line: Mutex<Line>,
    moved: Notify,
}

/// A place in the line, then a turn. Dropping it leaves the line or ends the turn.
pub struct Turn {
    queue: Arc<RefreshQueue>,
    id: u64,
}

impl RefreshQueue {
    /// `at_once` is read each time someone may go, so a change of the setting counts at once.
    pub fn new(at_once: impl Fn() -> usize + Send + Sync + 'static, clock: Clock) -> Arc<Self> {
        Arc::new(RefreshQueue {
            at_once: Box::new(at_once),
            clock,
            line: Mutex::new(Line::default()),
            moved: Notify::new(),
        })
    }

    /// Joins the line now; [`Turn::wait`] is over when it is their turn.
    pub fn join(self: &Arc<Self>, user: &str, first: bool) -> Turn {
        let mut line = self.line.lock();
        line.last_id += 1;
        let id = line.last_id;
        let place = Place {
            id,
            user: user.trim().to_string(),
            first,
            since: self.clock.now(),
        };
        // Behind everyone, or for a first time behind the other first times.
        let at = if first {
            line.waiting.iter().take_while(|other| other.first).count()
        } else {
            line.waiting.len()
        };
        line.waiting.insert(at, place);
        Turn {
            queue: Arc::clone(self),
            id,
        }
    }

    /// Lets `id` go when there is room for everyone before them and them.
    fn try_start(&self, id: u64) -> bool {
        let at_once = (self.at_once)().max(1);
        let mut line = self.line.lock();
        let Some(at) = line.waiting.iter().position(|place| place.id == id) else {
            return true;
        };
        if line.running.len() + at >= at_once {
            return false;
        }
        let mut place = line.waiting.remove(at);
        place.since = self.clock.now();
        line.running.push(place);
        true
    }

    fn leave(&self, id: u64) {
        {
            let mut line = self.line.lock();
            line.waiting.retain(|place| place.id != id);
            if let Some(at) = line.running.iter().position(|place| place.id == id) {
                let place = line.running.remove(at);
                line.took.push_back(self.clock.now() - place.since);
                if line.took.len() > RUNS_KEPT {
                    line.took.pop_front();
                }
            }
        }
        self.moved.notify_waiters();
    }

    /// The line now. `known` is everyone who has lists, with when they are due and were made.
    pub fn view(&self, known: impl IntoIterator<Item = Next>) -> QueueView {
        let at_once = (self.at_once)().max(1);
        let now = self.clock.now();
        let line = self.line.lock();
        let running: Vec<Running> = line
            .running
            .iter()
            .map(|place| Running {
                user: place.user.clone(),
                started_at: place.since,
            })
            .collect();
        let usual = i32::try_from(line.took.len())
            .ok()
            .filter(|runs| *runs > 0)
            .map(|runs| line.took.iter().sum::<TimeDelta>() / runs);
        // When each turn is free again, as far as the usual run says.
        let mut free: Vec<DateTime<Utc>> = running
            .iter()
            .map(|run| (run.started_at + usual.unwrap_or_default()).max(now))
            .collect();
        free.resize(free.len().max(at_once), now);
        let waiting: Vec<Waiting> = line
            .waiting
            .iter()
            .map(|place| {
                let expected_at = usual.and_then(|usual| {
                    let soonest = free.iter_mut().min()?;
                    let turn = *soonest;
                    *soonest = turn + usual;
                    Some(turn)
                });
                Waiting {
                    user: place.user.clone(),
                    queued_at: place.since,
                    expected_at,
                }
            })
            .collect();
        drop(line);
        let in_line = |user: &str| {
            let same = |other: &str| other.to_lowercase() == user.to_lowercase();
            running.iter().any(|run| same(&run.user)) || waiting.iter().any(|wait| same(&wait.user))
        };
        let mut next: Vec<Next> = known.into_iter().filter(|next| !in_line(&next.user)).collect();
        next.sort_by(|a, b| a.due_at.cmp(&b.due_at).then_with(|| a.user.cmp(&b.user)));
        QueueView {
            at_once,
            running,
            waiting,
            next,
        }
    }
}

impl Turn {
    /// Waits until it is this one's turn. The turn lasts until `self` is dropped.
    pub async fn wait(&self) {
        loop {
            let moved = self.queue.moved.notified();
            tokio::pin!(moved);
            // Listening before looking, so a turn that ends in between is not missed.
            moved.as_mut().enable();
            if self.queue.try_start(self.id) {
                return;
            }
            let _ = tokio::time::timeout(LOOK_AGAIN, moved).await;
        }
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        self.queue.leave(self.id);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use chrono::TimeZone;

    use super::*;

    struct World {
        queue: Arc<RefreshQueue>,
        at_once: Arc<AtomicUsize>,
        now: Arc<Mutex<DateTime<Utc>>>,
    }

    fn world(at_once: usize) -> World {
        let at_once = Arc::new(AtomicUsize::new(at_once));
        let now = Arc::new(Mutex::new(Utc.with_ymd_and_hms(2026, 12, 27, 10, 0, 0).unwrap()));
        let (reads, clock) = (Arc::clone(&at_once), Arc::clone(&now));
        World {
            queue: RefreshQueue::new(
                move || reads.load(Ordering::SeqCst),
                Clock::new(move || *clock.lock()),
            ),
            at_once,
            now,
        }
    }

    impl World {
        fn pass(&self, minutes: i64) {
            *self.now.lock() += TimeDelta::minutes(minutes);
        }

        /// Whether `turn` may go now.
        async fn goes(&self, turn: &Turn) -> bool {
            tokio::time::timeout(Duration::from_millis(20), turn.wait())
                .await
                .is_ok()
        }

        fn line(&self) -> (Vec<String>, Vec<String>) {
            let view = self.queue.view([]);
            (
                view.running.into_iter().map(|run| run.user).collect(),
                view.waiting.into_iter().map(|wait| wait.user).collect(),
            )
        }
    }

    #[tokio::test]
    async fn no_more_than_the_setting_run_at_once_and_the_rest_go_in_order() {
        let world = world(2);
        let turns: Vec<Turn> = ["a", "b", "c", "d"]
            .iter()
            .map(|user| world.queue.join(user, false))
            .collect();
        // Asked out of order, the line still decides.
        assert!(!world.goes(&turns[3]).await && !world.goes(&turns[2]).await);
        assert!(world.goes(&turns[1]).await && world.goes(&turns[0]).await);
        assert!(!world.goes(&turns[2]).await);

        let mut turns = turns.into_iter();
        drop(turns.next());
        let _b = turns.next();
        let (c, d) = (turns.next().unwrap(), turns.next().unwrap());
        assert!(!world.goes(&d).await, "c comes first");
        assert!(world.goes(&c).await);
        assert_eq!(world.line().1, ["d"]);
        // Someone who gives up leaves the line.
        drop(d);
        assert!(world.line().1.is_empty());
    }

    #[tokio::test]
    async fn a_listener_with_no_lists_yet_goes_before_the_renewals() {
        let world = world(1);
        let old = world.queue.join("running", false);
        assert!(world.goes(&old).await);
        let _renewals = [world.queue.join("a", false), world.queue.join("b", false)];
        let _new = [world.queue.join("new", true), world.queue.join("newer", true)];
        assert_eq!(world.line().1, ["new", "newer", "a", "b"]);
    }

    #[tokio::test]
    async fn an_ended_turn_wakes_the_next_and_a_raised_setting_counts_at_once() {
        let world = world(1);
        let first = world.queue.join("a", false);
        first.wait().await;
        let second = world.queue.join("b", false);
        let waits = tokio::spawn(async move {
            second.wait().await;
            second
        });
        tokio::task::yield_now().await;
        drop(first);
        let second = tokio::time::timeout(Duration::from_secs(1), waits)
            .await
            .expect("woken, not found on a later look")
            .expect("joined");
        let third = world.queue.join("c", false);
        assert!(!world.goes(&third).await);
        world.at_once.store(2, Ordering::SeqCst);
        assert!(world.goes(&third).await);
        drop(second);
    }

    #[tokio::test]
    async fn the_view_says_who_runs_who_waits_until_when_and_who_is_next() {
        let world = world(1);
        let start = *world.now.lock();
        let at = |minutes: i64| start + TimeDelta::minutes(minutes);
        let next = |user: &str, minutes: i64| Next {
            user: user.into(),
            due_at: at(minutes),
            updated_at: start,
        };
        let anna = world.queue.join("Anna", false);
        anna.wait().await;
        let _ben = world.queue.join("ben", false);
        assert_eq!(world.queue.view([]).waiting[0].expected_at, None, "no run yet");
        drop(anna);
        // A run of ten minutes, then one of twenty.
        for minutes in [10, 20] {
            let run = world.queue.join("x", true);
            run.wait().await;
            world.pass(minutes);
            drop(run);
        }
        // The first run took no time: on average ten minutes.
        let anna = world.queue.join("Anna", true);
        anna.wait().await;
        let _cleo = world.queue.join("cleo", false);
        world.pass(4);

        let view = world
            .queue
            .view([next("dora", 90), next("anna", 1), next("emil", 60)]);

        assert_eq!(view.at_once, 1);
        assert_eq!(
            view.running,
            [Running {
                user: "Anna".into(),
                started_at: at(30)
            }]
        );
        let waits: Vec<_> = view
            .waiting
            .iter()
            .map(|wait| (wait.user.as_str(), wait.expected_at))
            .collect();
        assert_eq!(waits, [("ben", Some(at(40))), ("cleo", Some(at(50)))]);
        let due: Vec<&str> = view.next.iter().map(|next| next.user.as_str()).collect();
        assert_eq!(due, ["emil", "dora"], "anna is running");
        let json = serde_json::to_value(&view).unwrap();
        assert!(json["running"][0]["startedAt"].is_string() && json["next"][0]["dueAt"].is_string());
    }
}
