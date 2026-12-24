use axum::Extension;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use flakyfy_core::settings::AppSettings;
use http_body_util::BodyExt;
use serde_json::{Value, json};

use super::*;
use crate::services::admin::{AdminCaller, AdminCallerKind};

fn as_kind(kind: AdminCallerKind) -> Caller {
    Some(Extension(AdminCaller::new(Some("admin".into()), kind)))
}

fn admin() -> Caller {
    as_kind(AdminCallerKind::Dashboard)
}

async fn answer(response: Response) -> (StatusCode, Value) {
    let status = response.status();
    let bytes = response.into_body().collect().await.expect("a body").to_bytes();
    (status, serde_json::from_slice(&bytes).expect("a JSON answer"))
}

async fn put(state: &AppState, user: &str, body: Value) -> (StatusCode, Value) {
    answer(
        put_listener(
            State(state.clone()),
            admin(),
            Path(user.to_string()),
            Bytes::from(body.to_string()),
        )
        .await,
    )
    .await
}

fn played() -> crate::services::listening::Play {
    crate::services::listening::Play {
        song_id: "a".into(),
        cover_id: "a".into(),
        artist: "Kavinsky".into(),
        title: "Nightcall".into(),
        album: "OutRun".into(),
        seconds: 240,
        is_local: true,
        played_at: chrono::Utc::now() - chrono::TimeDelta::hours(1),
        ..Default::default()
    }
}

#[test]
fn genres_are_for_whoever_sees_everyones_listening() {
    let may = |kind| may_see_taste(&as_kind(kind));
    assert!(may(AdminCallerKind::Dashboard));
    assert!(may(AdminCallerKind::NavidromeAdmin));
    for kind in [
        AdminCallerKind::Listener,
        AdminCallerKind::SignInOff,
        AdminCallerKind::Recovery,
        AdminCallerKind::FamilyMember,
        AdminCallerKind::FamilyManager,
    ] {
        assert!(!may(kind), "{kind:?}");
    }
    assert!(!may_see_taste(&None));
}

#[test]
fn choices_are_for_whoever_changes_the_dashboards_settings() {
    let may = |kind| may_edit_taste(&as_kind(kind));
    for kind in [
        AdminCallerKind::Dashboard,
        AdminCallerKind::NavidromeAdmin,
        AdminCallerKind::SignInOff,
    ] {
        assert!(may(kind), "{kind:?}");
    }
    for kind in [
        AdminCallerKind::Listener,
        AdminCallerKind::Recovery,
        AdminCallerKind::FamilyMember,
        AdminCallerKind::FamilyManager,
    ] {
        assert!(!may(kind), "{kind:?}");
    }
    assert!(!may_edit_taste(&None));
}

#[tokio::test]
async fn the_list_holds_listeners_with_the_servers_settings_filled_in() {
    let state = AppState::for_tests(AppSettings::default());
    assert!(state.listening.record("Anna", played()));
    state
        .taste_listeners
        .record_detected("bob", None, Vec::new(), Some(7.0), true);

    let (status, body) = answer(get_listeners(State(state.clone()), admin()).await).await;

    assert_eq!(status, StatusCode::OK, "{body}");
    let people = body["people"].as_array().unwrap();
    let names: Vec<&str> = people.iter().filter_map(|p| p["user"].as_str()).collect();
    assert!(names.contains(&"Anna") && names.contains(&"bob"), "{names:?}");
    let anna = people.iter().find(|p| p["user"] == "Anna").unwrap();
    assert_eq!(anna["revision"], 0);
    assert_eq!(anna["effective"]["count"], 3);
    assert_eq!(anna["effective"]["source"], "LibraryAndDownload");
    assert_eq!(anna["effective"]["discoverWeekly"], true);
    let bob = people.iter().find(|p| p["user"] == "bob").unwrap();
    assert_eq!(bob["hoursPerWeek"], 7.0);
    assert_eq!(bob["profileReady"], true);
    assert_eq!(body["server"]["size"], 50);
    assert_eq!(
        body["sources"],
        json!(["LibraryAndDownload", "LibraryOnly", "ChartsOnly"])
    );
}

#[tokio::test]
async fn a_save_keeps_its_choices_and_a_stale_one_is_refused() {
    let state = AppState::for_tests(AppSettings::default());

    let (status, body) = put(
        &state,
        "anna",
        json!({"count": 5, "source": "libraryonly", "pinned": ["Hip-Hop@DACH"], "discoverWeekly": false}),
    )
    .await;

    assert_eq!(status, StatusCode::OK, "{body}");
    let row = state.taste_listeners.get("anna").unwrap();
    assert_eq!(row.choices.count, Some(5));
    assert_eq!(row.choices.source, Some(TasteSource::LibraryOnly));
    assert_eq!(row.choices.pinned, vec!["taste:hip-hop@dach"]);
    assert!(state.taste_listeners.take_due("anna"));
    let seen = row.revision;

    let (status, body) = put(&state, "anna", json!({"count": 2})).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"], "Changed elsewhere just now; showing the latest.");
    assert_eq!(state.taste_listeners.get("anna").unwrap().choices.count, Some(5));

    let (status, _) = put(&state, "anna", json!({"revision": seen, "count": null})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        state.taste_listeners.get("anna"),
        None,
        "nothing chosen, nothing kept"
    );
}

#[tokio::test]
async fn a_save_out_of_range_or_with_an_unknown_genre_is_refused() {
    let state = AppState::for_tests(AppSettings::default());

    for bad in [
        json!({"count": 11}),
        json!({"size": 5}),
        json!({"refreshDays": 0}),
        json!({"downloadsPerWeek": 501}),
        json!({"source": "Spotify"}),
        json!({"pinned": ["pop@fr"]}),
        json!({"blocked": ["<b>"]}),
        json!({"names": {"pop": "two\nlines"}}),
        json!({"comment": "x".repeat(201)}),
    ] {
        let (status, body) = put(&state, "anna", bad.clone()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}: {body}");
    }
    assert!(state.taste_listeners.all().is_empty());
}
