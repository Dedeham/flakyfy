//! `api/admin/radio/...`: the Radio page's Discover Weekly and sources. Settings are saved
//! through `PUT /api/admin/settings` like every other page; these routes read state and start
//! work. Writes carry `X-Octo-Admin` (the guard for all of `/api/admin`). No secret leaves: the
//! Last.fm key and the ListenBrainz token show only as set or not.

use axum::extract::{Path, RawQuery, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::{get, post};
use serde_json::{Value, json};

use super::plumbing::{error_json, ok, query_value};
use crate::app::AppState;
use crate::http::routes::RouteSet;

/// The sources, in the order the page lists them.
const SOURCES: [(&str, &str); 4] = [
    ("deezer", "Deezer"),
    ("youTubeMusic", "YouTube Music"),
    ("listenBrainz", "ListenBrainz"),
    ("lastFm", "Last.fm"),
];

pub fn routes() -> RouteSet {
    RouteSet::new()
        .route("/api/admin/radio/overview", get(overview))
        .route("/api/admin/radio/sources", get(sources))
        .route("/api/admin/radio/sources/{id}/test", post(test_source))
        .route("/api/admin/radio/discover-weekly", get(preview))
        .route("/api/admin/radio/discover-weekly/rebuild", post(rebuild))
}

fn account(user: &str, state: &crate::services::discover::AccountState) -> Value {
    json!({
        "user": user,
        "week": state.week,
        "builtUtc": state.built_utc,
        "lastError": state.last_error,
        "due": state.due,
        "songs": state.list.len(),
        "counts": state.counts,
    })
}

async fn overview(State(state): State<AppState>) -> Response {
    let settings = state.settings.current();
    let weekly = &settings.discover_weekly;
    let accounts: Vec<Value> = state
        .discover
        .store
        .users()
        .iter()
        .map(|user| account(user, &state.discover.store.get(user)))
        .collect();
    ok(&json!({
        "enabled": weekly.enabled,
        "size": weekly.effective_size(),
        "day": weekly.day,
        "maxPerArtist": weekly.effective_max_per_artist(),
        "accounts": accounts,
    }))
}

/// Whether a source is set up: Deezer and YouTube Music need nothing, ListenBrainz needs the
/// server's token, Last.fm a key. Only that, never the value.
fn configured(state: &AppState, id: &str) -> bool {
    let settings = state.settings.current();
    match id {
        "listenBrainz" => !settings.listen_brainz.token.trim().is_empty(),
        "lastFm" => !settings.last_fm.api_key.trim().is_empty(),
        _ => true,
    }
}

async fn sources(State(state): State<AppState>) -> Response {
    let settings = state.settings.current();
    let radio = &settings.radio_sources;
    let rows: Vec<Value> = SOURCES
        .iter()
        .map(|(id, name)| {
            let (enabled, weight) = match *id {
                "deezer" => (radio.deezer, radio.deezer_weight),
                "youTubeMusic" => (radio.you_tube_music, radio.you_tube_music_weight),
                "listenBrainz" => (radio.listen_brainz, radio.listen_brainz_weight),
                _ => (radio.last_fm, radio.last_fm_weight),
            };
            let health = state.discover.health.get(id);
            json!({
                "id": id,
                "name": name,
                "enabled": enabled,
                "weight": weight,
                "configured": configured(&state, id),
                "health": {
                    "state": health.state(),
                    "reds": health.reds,
                    "lastError": health.last_error,
                    "lastOkUtc": health.last_ok_utc,
                    "lastCheckUtc": health.last_check_utc,
                },
            })
        })
        .collect();
    ok(&json!({ "sources": rows }))
}

/// "Test now": one live call with an optional `?seed=` artist, up to five sample songs or the
/// error, recorded in the source's health.
async fn test_source(
    State(state): State<AppState>,
    Path(id): Path<String>,
    RawQuery(query): RawQuery,
) -> Response {
    if !SOURCES.iter().any(|(known, _)| *known == id) {
        return error_json(StatusCode::NOT_FOUND, "No such source");
    }
    let seed = query_value(query.as_deref(), "seed");
    match state.discover.check(&id, seed.as_deref().or(Some("Drake"))).await {
        Ok(samples) => ok(&json!({ "ok": true, "samples": samples })),
        Err(error) => ok(&json!({ "ok": false, "error": error, "samples": Vec::<String>::new() })),
    }
}

/// One account's current list, for the preview.
async fn preview(State(state): State<AppState>, RawQuery(query): RawQuery) -> Response {
    let Some(user) = query_value(query.as_deref(), "user").filter(|user| !user.trim().is_empty()) else {
        return error_json(StatusCode::BAD_REQUEST, "Say which account with ?user=");
    };
    let account_state = state.discover.store.get(&user);
    let songs: Vec<Value> = account_state
        .list
        .iter()
        .map(|pick| {
            json!({
                "artist": pick.artist,
                "title": pick.title,
                "source": pick.source,
                "year": pick.year,
                "genre": pick.genre,
            })
        })
        .collect();
    let mut answer = account(user.trim(), &account_state);
    answer["list"] = Value::Array(songs);
    ok(&answer)
}

/// Rebuild now: the account's list is made at its next refresh, which its next visit starts.
async fn rebuild(State(state): State<AppState>, RawQuery(query): RawQuery) -> Response {
    let Some(user) = query_value(query.as_deref(), "user").filter(|user| !user.trim().is_empty()) else {
        return error_json(StatusCode::BAD_REQUEST, "Say which account with ?user=");
    };
    state.discover.store.mark_due(&user);
    ok(&json!({ "user": user.trim(), "due": true }))
}

#[cfg(test)]
mod tests {
    use axum::http::Method;
    use flakyfy_core::settings::AppSettings;

    use super::super::test_app::{admin_write, app, get, send};
    use super::*;
    use crate::services::discover::Pick;

    fn state_with(change: impl FnOnce(&mut AppSettings)) -> AppState {
        let mut settings = AppSettings::default();
        change(&mut settings);
        AppState::for_tests(settings)
    }

    #[tokio::test]
    async fn sources_list_health_and_never_a_secret() {
        let state = state_with(|s| {
            s.last_fm.api_key = "THE-LAST-FM-KEY".into();
            s.listen_brainz.token = "THE-LB-TOKEN".into();
        });
        let app = app(state);
        let reply = get(&app, "/api/admin/radio/sources").await;
        assert_eq!(reply.status, StatusCode::OK);
        let body = reply.text();
        assert!(
            !body.contains("THE-LAST-FM-KEY") && !body.contains("THE-LB-TOKEN"),
            "{body}"
        );
        let rows = reply.json()["sources"].as_array().cloned().unwrap();
        assert_eq!(rows.len(), 4);
        let last_fm = rows.iter().find(|r| r["id"] == "lastFm").unwrap();
        assert_eq!(last_fm["configured"], true);
        assert_eq!(rows[0]["health"]["state"], "unknown");
    }

    #[tokio::test]
    async fn last_fm_is_off_without_a_key() {
        let app = app(state_with(|_| {}));
        let rows = get(&app, "/api/admin/radio/sources").await.json()["sources"]
            .as_array()
            .cloned()
            .unwrap();
        let last_fm = rows.iter().find(|r| r["id"] == "lastFm").unwrap();
        assert_eq!(last_fm["configured"], false);
    }

    #[tokio::test]
    async fn rebuild_needs_the_admin_header_and_marks_the_account_due() {
        let state = state_with(|_| {});
        let store = state.discover.store.clone();
        let app = app(state);
        let refused = send(
            &app,
            Method::POST,
            "/api/admin/radio/discover-weekly/rebuild?user=anna",
            &[],
            None,
        )
        .await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN);
        assert!(!store.get("anna").due);
        let reply = admin_write(
            &app,
            Method::POST,
            "/api/admin/radio/discover-weekly/rebuild?user=anna",
            None,
        )
        .await;
        assert_eq!(reply.status, StatusCode::OK);
        assert!(store.get("anna").due);
    }

    #[tokio::test]
    async fn the_preview_lists_an_accounts_songs_and_an_unknown_source_is_refused() {
        let state = state_with(|_| {});
        state.discover.store.record_build(
            "anna",
            1,
            vec![Pick {
                key: "a|b".into(),
                artist: "A".into(),
                title: "B".into(),
                source: "deezer".into(),
                ..Default::default()
            }],
            chrono::Utc::now(),
        );
        let app = app(state);
        let reply = get(&app, "/api/admin/radio/discover-weekly?user=anna").await;
        assert_eq!(reply.json()["list"][0]["title"], "B");
        let refused = admin_write(&app, Method::POST, "/api/admin/radio/sources/nope/test", None).await;
        assert_eq!(refused.status, StatusCode::NOT_FOUND);
        let overview = get(&app, "/api/admin/radio/overview").await.json();
        assert_eq!(overview["accounts"][0]["songs"], 1);
        assert_eq!(overview["size"], 50);
    }
}
