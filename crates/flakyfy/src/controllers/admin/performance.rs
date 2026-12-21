//! The Performance page: `GET /api/admin/performance`, behind the same guard as the rest of
//! `/api/admin`. How fast requests and downloads are, and which background jobs failed. What the
//! page says of the services, the crashes and the memory it reads from `/api/admin/status`.

use std::collections::BTreeMap;

use axum::extract::State;
use axum::response::Response;
use axum::routing::get;
use serde::Serialize;

use super::request_binding::ok;
use crate::app::AppState;
use crate::http::routes::RouteSet;
use crate::middleware::request_stats::StatsReport;
use crate::services::common::acquisition_tracker::{
    AcquisitionSnapshot, AcquisitionState, acquisition_kinds,
};
use crate::workers::supervisor::WorkerState;

pub fn routes() -> RouteSet {
    RouteSet::new().route("/api/admin/performance", get(get_performance))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PerformanceAnswer {
    #[serde(flatten)]
    requests: StatsReport,
    /// The downloads that ended and are still in the live list (three hours), per source.
    downloads: Vec<SourceReport>,
    failed_downloads: Vec<FailedDownload>,
    jobs: Vec<FailedJob>,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct SourceReport {
    source: String,
    done: usize,
    failed: usize,
    /// From being asked for to being in the library; None when none got there.
    median_ms: Option<i64>,
    slowest_ms: Option<i64>,
}

#[derive(Serialize)]
struct FailedDownload {
    artist: Option<String>,
    title: Option<String>,
    error: Option<String>,
}

/// A background job that failed since the start; the supervisor restarts it by itself.
#[derive(Serialize)]
struct FailedJob {
    name: String,
    failures: u32,
    running: bool,
}

async fn get_performance(State(state): State<AppState>) -> Response {
    let mut rows = state.acquisition_tracker.all();
    // An album's own row is no download: its songs have rows of their own.
    rows.retain(|row| row.kind != acquisition_kinds::ALBUM);
    ok(&PerformanceAnswer {
        requests: state.request_stats.report(),
        downloads: by_source(&rows),
        failed_downloads: rows
            .into_iter()
            .filter(|row| row.state == AcquisitionState::Failed)
            .map(|row| FailedDownload {
                artist: row.artist,
                title: row.title,
                error: row.error,
            })
            .collect(),
        jobs: state
            .workers
            .status()
            .into_iter()
            .filter(|worker| worker.failures > 0)
            .map(|worker| FailedJob {
                name: worker.name,
                failures: worker.failures,
                running: worker.state == WorkerState::Running,
            })
            .collect(),
    })
}

fn by_source(rows: &[AcquisitionSnapshot]) -> Vec<SourceReport> {
    let mut sources: BTreeMap<&str, (Vec<i64>, usize)> = BTreeMap::new();
    for row in rows {
        let (times, failed) = match row.state {
            AcquisitionState::Done | AcquisitionState::Failed => sources
                .entry(row.source.as_deref().unwrap_or("No source"))
                .or_default(),
            _ => continue,
        };
        if row.state == AcquisitionState::Done {
            times.push((row.updated_at - row.started_at).num_milliseconds());
        } else {
            *failed += 1;
        }
    }
    sources
        .into_iter()
        .map(|(source, (mut times, failed))| {
            times.sort_unstable();
            SourceReport {
                source: source.to_string(),
                done: times.len(),
                failed,
                median_ms: times.get(times.len() / 2).copied(),
                slowest_ms: times.last().copied(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{TimeDelta, Utc};

    fn row(source: Option<&str>, state: AcquisitionState, seconds: i64) -> AcquisitionSnapshot {
        let now = Utc::now();
        AcquisitionSnapshot {
            source: source.map(str::to_string),
            state,
            started_at: now - TimeDelta::seconds(seconds),
            updated_at: now,
            ..Default::default()
        }
    }

    #[test]
    fn only_ended_downloads_count_and_only_done_ones_have_a_time() {
        let rows = [
            row(Some("Soulseek"), AcquisitionState::Done, 10),
            row(Some("Soulseek"), AcquisitionState::Done, 30),
            row(Some("Soulseek"), AcquisitionState::Done, 20),
            row(Some("Soulseek"), AcquisitionState::Failed, 900),
            row(Some("Soulseek"), AcquisitionState::Downloading, 900),
            row(None, AcquisitionState::Failed, 5),
        ];
        let report = |source: &str, done, failed, median_ms, slowest_ms| SourceReport {
            source: source.to_string(),
            done,
            failed,
            median_ms,
            slowest_ms,
        };
        assert_eq!(
            by_source(&rows),
            [
                report("No source", 0, 1, None, None),
                report("Soulseek", 3, 1, Some(20_000), Some(30_000)),
            ]
        );
    }
}
