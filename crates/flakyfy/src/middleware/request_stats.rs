//! How long each Subsonic call takes and how often it fails, since the server started, for the
//! dashboard's Performance page. In memory only: a restart (so an update too) starts over.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::{Request, State};
use axum::middleware::Next;
use axum::response::Response;
use chrono::{DateTime, Utc};
use parking_lot::Mutex;
use serde::Serialize;
use tokio_util::sync::CancellationToken;

/// The median and 95th percentile are over each call's newest times, this many.
const KEPT_TIMES: usize = 200;
/// Anyone can ask for `/rest/<anything>`, so past this many names the rest count as "Other".
const MAX_NAMES: usize = 200;
const PROBE_EVERY: Duration = Duration::from_millis(500);
/// A task that wakes this late found every worker thread busy.
const STALL: Duration = Duration::from_millis(200);

#[derive(Default)]
struct Call {
    requests: u64,
    failed: u64,
    given_up: u64,
    slowest: f64,
    times: VecDeque<f64>,
}

#[derive(Default)]
struct Inner {
    calls: HashMap<String, Call>,
    stalls: u64,
    worst_stall: f64,
}

pub struct RequestStats {
    since: DateTime<Utc>,
    inner: Mutex<Inner>,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CallReport {
    pub name: String,
    pub requests: u64,
    /// Answers with a 5xx status. A Subsonic error inside a 200 answer is not one.
    pub failed: u64,
    /// The client hung up before any answer.
    pub given_up: u64,
    pub median_ms: f64,
    pub p95_ms: f64,
    pub slowest_ms: f64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatsReport {
    pub since: DateTime<Utc>,
    pub stalls: u64,
    pub worst_stall_ms: f64,
    pub calls: Vec<CallReport>,
}

impl Default for RequestStats {
    fn default() -> Self {
        RequestStats {
            since: Utc::now(),
            inner: Mutex::default(),
        }
    }
}

impl RequestStats {
    /// `status`: None when the client hung up first.
    fn record(&self, name: String, status: Option<u16>, took: Duration) {
        let mut inner = self.inner.lock();
        let name = if inner.calls.len() >= MAX_NAMES && !inner.calls.contains_key(&name) {
            "Other".to_string()
        } else {
            name
        };
        let call = inner.calls.entry(name).or_default();
        let ms = took.as_secs_f64() * 1000.0;
        call.requests += 1;
        call.failed += u64::from(status.is_some_and(|status| status >= 500));
        call.given_up += u64::from(status.is_none());
        call.slowest = call.slowest.max(ms);
        if call.times.len() == KEPT_TIMES {
            call.times.pop_front();
        }
        call.times.push_back(ms);
    }

    /// Every call, the slowest typical one first.
    pub fn report(&self) -> StatsReport {
        let inner = self.inner.lock();
        let mut calls: Vec<CallReport> = inner
            .calls
            .iter()
            .map(|(name, call)| {
                let mut times: Vec<f64> = call.times.iter().copied().collect();
                times.sort_by(f64::total_cmp);
                let at = |share: f64| times[((times.len() - 1) as f64 * share).round() as usize];
                CallReport {
                    name: name.clone(),
                    requests: call.requests,
                    failed: call.failed,
                    given_up: call.given_up,
                    median_ms: at(0.5),
                    p95_ms: at(0.95),
                    slowest_ms: call.slowest,
                }
            })
            .collect();
        calls.sort_by(|a, b| b.p95_ms.total_cmp(&a.p95_ms).then_with(|| a.name.cmp(&b.name)));
        StatsReport {
            since: self.since,
            stalls: inner.stalls,
            worst_stall_ms: inner.worst_stall,
            calls,
        }
    }

    /// Notices when heavy work holds every worker thread: a short sleep then wakes late.
    pub async fn run_probe(self: Arc<Self>, stopping: CancellationToken) -> anyhow::Result<()> {
        loop {
            let slept = Instant::now();
            tokio::select! {
                _ = stopping.cancelled() => return Ok(()),
                _ = tokio::time::sleep(PROBE_EVERY) => {}
            }
            let late = slept.elapsed().saturating_sub(PROBE_EVERY);
            if late >= STALL {
                let mut inner = self.inner.lock();
                inner.stalls += 1;
                inner.worst_stall = inner.worst_stall.max(late.as_secs_f64() * 1000.0);
            }
        }
    }
}

/// The Subsonic call's name without `.view`, or the part of the server the path belongs to.
fn name_of(path: &str) -> String {
    let path = path.trim_matches('/').to_ascii_lowercase();
    if let Some(call) = path.strip_prefix("rest/") {
        let call = call.strip_suffix(".view").unwrap_or(call);
        if (1..=40).contains(&call.len()) && call.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return call.to_string();
        }
    } else if path.starts_with("api/admin") || path.starts_with("admin") {
        return "Dashboard".to_string();
    }
    "Other".to_string()
}

/// Records on drop, so a request the client gave up on (its future is dropped) counts too.
struct Pending {
    stats: Arc<RequestStats>,
    name: String,
    started: Instant,
    status: Option<u16>,
}

impl Drop for Pending {
    fn drop(&mut self) {
        self.stats.record(
            std::mem::take(&mut self.name),
            self.status,
            self.started.elapsed(),
        );
    }
}

/// Times each request until its answer starts; a stream's sending is not part of it.
pub async fn request_stats(State(stats): State<Arc<RequestStats>>, req: Request, next: Next) -> Response {
    let mut pending = Pending {
        stats,
        name: name_of(req.uri().path()),
        started: Instant::now(),
        status: None,
    };
    let res = next.run(req).await;
    pending.status = Some(res.status().as_u16());
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_has_one_name_however_it_is_spelled() {
        assert_eq!(name_of("/rest/getCoverArt.view"), "getcoverart");
        assert_eq!(name_of("/REST/GetCoverArt/"), "getcoverart");
        assert_eq!(name_of("/api/admin/status"), "Dashboard");
        assert_eq!(name_of("/rest/<script>"), "Other");
        assert_eq!(name_of("/"), "Other");
    }

    #[test]
    fn failures_hang_ups_and_times_are_counted_apart() {
        let stats = RequestStats::default();
        for ms in 1..=100 {
            stats.record("ping".into(), Some(200), Duration::from_millis(ms));
        }
        stats.record("stream".into(), Some(502), Duration::from_millis(900));
        stats.record("stream".into(), None, Duration::from_millis(900));
        let calls = stats.report().calls;
        assert_eq!(
            (calls[0].name.as_str(), calls[0].failed, calls[0].given_up),
            ("stream", 1, 1)
        );
        assert_eq!((calls[1].requests, calls[1].failed), (100, 0));
        assert_eq!((calls[1].p95_ms, calls[1].slowest_ms), (95.0, 100.0));
    }

    #[test]
    fn made_up_names_cannot_grow_it_without_end() {
        let stats = RequestStats::default();
        for n in 0..1000 {
            stats.record(format!("made{n}"), Some(200), Duration::ZERO);
        }
        let calls = stats.report().calls;
        assert_eq!(calls.len(), MAX_NAMES + 1);
        assert_eq!(calls.iter().map(|call| call.requests).sum::<u64>(), 1000);
    }

    #[tokio::test]
    async fn a_dropped_request_counts_as_given_up() {
        let stats = Arc::new(RequestStats::default());
        drop(Pending {
            stats: Arc::clone(&stats),
            name: "stream".into(),
            started: Instant::now(),
            status: None,
        });
        assert_eq!(stats.report().calls[0].given_up, 1);
    }

    /// The runtime's only thread is held for half a second, as heavy work on it would.
    #[tokio::test]
    async fn the_probe_sees_a_held_thread() {
        let stats = Arc::new(RequestStats::default());
        let stop = CancellationToken::new();
        let probe = tokio::spawn(Arc::clone(&stats).run_probe(stop.clone()));
        tokio::time::sleep(Duration::from_millis(50)).await;
        std::thread::sleep(PROBE_EVERY + STALL * 2);
        tokio::time::sleep(Duration::from_millis(50)).await;
        stop.cancel();
        probe.await.expect("ends").expect("no error");
        assert_eq!(stats.report().stalls, 1);
    }
}
