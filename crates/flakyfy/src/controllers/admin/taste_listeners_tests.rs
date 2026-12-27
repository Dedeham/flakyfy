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
    assert_eq!(anna["effective"]["newShare"], 20);
    assert_eq!(anna["effective"]["discoverWeekly"], true);
    let bob = people.iter().find(|p| p["user"] == "bob").unwrap();
    assert_eq!(bob["hoursPerWeek"], 7.0);
    assert_eq!(bob["profileReady"], true);
    assert_eq!(body["server"]["size"], 50);
    assert_eq!(body["limits"]["newShare"], json!([0, 100]));
}

#[tokio::test]
async fn a_save_keeps_its_choices_and_a_stale_one_is_refused() {
    let state = AppState::for_tests(AppSettings::default());

    let (status, body) = put(
        &state,
        "anna",
        json!({"count": 5, "newShare": 0, "pinned": ["Hip-Hop@DACH"], "discoverWeekly": false}),
    )
    .await;

    assert_eq!(status, StatusCode::OK, "{body}");
    let row = state.taste_listeners.get("anna").unwrap();
    assert_eq!(row.choices.count, Some(5));
    assert_eq!(row.choices.new_share, Some(0));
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
async fn a_pinned_german_tag_without_a_region_is_deutschrap() {
    let state = AppState::for_tests(AppSettings::default());

    let (status, body) = put(&state, "anna", json!({"pinned": ["deutschrap"]})).await;

    assert_eq!(status, StatusCode::OK, "{body}");
    let row = state.taste_listeners.get("anna").unwrap();
    assert_eq!(row.choices.pinned, vec!["taste:hip-hop@dach"]);
}

#[tokio::test]
async fn a_save_out_of_range_or_with_an_unknown_genre_is_refused() {
    let state = AppState::for_tests(AppSettings::default());

    for bad in [
        json!({"count": 11}),
        json!({"size": 5}),
        json!({"refreshDays": 0}),
        json!({"newShare": 101}),
        json!({"pinned": ["pop@fr"]}),
        json!({"blocked": ["<b>"]}),
        json!({"names": {"pop": "two\nlines"}}),
        json!({"comment": "x".repeat(201)}),
        json!({"count": -1}),
        json!({"count": "five"}),
        json!({"discoverWeekly": "no"}),
        json!({"pinned": vec!["pop"; 21]}),
        json!({"names": {"nope@xx": "A"}}),
        json!({"names": {"pop": "x".repeat(81)}}),
        json!({"comment": "a\u{7}b"}),
    ] {
        let (status, body) = put(&state, "anna", bad.clone()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}: {body}");
    }
    assert!(state.taste_listeners.all().is_empty());
}

#[tokio::test]
async fn members_listeners_and_signed_out_callers_neither_read_nor_change_anyones_genres() {
    let state = AppState::for_tests(AppSettings::default());
    let refused: Vec<Caller> = [
        AdminCallerKind::FamilyMember,
        AdminCallerKind::FamilyManager,
        AdminCallerKind::Listener,
        AdminCallerKind::Recovery,
    ]
    .into_iter()
    .map(as_kind)
    .chain([None])
    .collect();

    for caller in refused {
        let (status, body) = answer(get_listeners(State(state.clone()), caller.clone()).await).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
        assert_eq!(body["error"], SIGN_IN_FOR_TASTE);
        let (status, body) = answer(
            put_listener(
                State(state.clone()),
                caller,
                Path("anna".to_string()),
                Bytes::from(json!({"discoverWeekly": false}).to_string()),
            )
            .await,
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    }
    assert!(state.taste_listeners.all().is_empty());
}

#[tokio::test]
async fn with_the_dashboard_sign_in_off_the_owner_changes_choices_but_sees_no_ones_listening() {
    use crate::controllers::admin::test_app;
    use crate::services::library::taste_listener_store::DetectedBucket;
    use axum::http::Method;

    let state = AppState::for_tests(AppSettings::default());
    state.taste_listeners.record_detected(
        "bob",
        None,
        vec![DetectedBucket {
            key: "taste:hip-hop@dach".into(),
            name: "Deutschrap".into(),
            share: 41.5,
            plays: 120,
        }],
        Some(7.0),
        true,
    );
    let app = test_app::app(state.clone());

    let read = test_app::get(&app, "/api/admin/taste/listeners").await;
    assert_eq!(read.status, StatusCode::OK, "{}", read.text());
    let hidden = |body: &Value| {
        let bob = body["people"]
            .as_array()
            .and_then(|people| people.iter().find(|p| p["user"] == "bob"))
            .expect("bob is listed");
        assert_eq!(bob["profileHidden"], true, "{bob}");
        assert_eq!(bob["detected"], json!([]), "{bob}");
        assert_eq!(bob["hoursPerWeek"], Value::Null, "{bob}");
        assert_eq!(bob["profileReady"], Value::Null, "{bob}");
    };
    hidden(&read.json());

    let saved = test_app::admin_write(
        &app,
        Method::PUT,
        "/api/admin/taste/listeners/bob",
        Some(r#"{"discoverWeekly":false}"#),
    )
    .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.text());
    hidden(&saved.json());
    assert_eq!(
        state
            .taste_listeners
            .get("bob")
            .map(|row| row.choices.discover_weekly),
        Some(Some(false))
    );
}

#[tokio::test]
async fn a_save_for_someone_navidrome_does_not_have_or_for_no_one_is_refused() {
    let state = AppState::for_tests(AppSettings::default());
    state
        .taste_listeners
        .reconcile(&[("1".to_string(), "anna".to_string())], &BTreeMap::new());

    let (status, body) = put(&state, "ghost", json!({"count": 5})).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    let (status, body) = put(&state, "  ", json!({"count": 5})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(state.taste_listeners.all().is_empty());

    let (status, body) = put(&state, "Anna", json!({"count": 5})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        state
            .taste_listeners
            .get("anna")
            .and_then(|row| row.choices.count),
        Some(5)
    );
}

#[tokio::test]
async fn a_save_the_disk_refuses_is_an_error_and_not_a_success() {
    let dir = tempfile::TempDir::new().unwrap();
    let config = dir.path().join("config");
    std::fs::create_dir(&config).unwrap();
    let state = AppState::for_tests_with(
        AppSettings::default(),
        crate::app::TestServices {
            config_dir: Some(config.clone()),
            ..Default::default()
        },
    );
    std::fs::remove_dir_all(&config).unwrap();
    std::fs::write(&config, b"not a folder").unwrap();

    let (status, body) = put(&state, "anna", json!({"count": 5})).await;

    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
    assert_eq!(body["error"], SAVE_FAILED_WORDS);
    assert_eq!(state.taste_listeners.get("anna"), None);
}

#[tokio::test]
async fn the_queue_is_for_whoever_changes_the_dashboards_settings() {
    let state = AppState::for_tests(AppSettings::default());
    let (status, body) = answer(get_queue(State(state.clone()), admin()).await).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body,
        json!({"atOnce": 2, "running": [], "waiting": [], "next": []})
    );
    let (status, _) = answer(get_queue(State(state), as_kind(AdminCallerKind::FamilyMember)).await).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}
