//! `/api/admin/taste/listeners`: each person's genre lists on the dashboard's Genres & Playlists
//! page: what the taste refresh found they play, and the choices that override the server's
//! GeneratedPlaylists settings for them. Owner and co-admins only (the Listening page's gate):
//! what someone plays is theirs.

use std::collections::BTreeMap;
use std::ops::RangeInclusive;

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use flakyfy_core::settings::generated_playlist::{
    TASTE_DOWNLOADS_PER_WEEK, TASTE_MIX_COUNTS, TASTE_MIX_SIZES, TASTE_REFRESH_DAYS, TasteSource,
};
use serde::Deserialize;
use serde_json::{Value, json};
use tracing::info;

use super::listening::{Scope, scope_of};
use super::plumbing::{error_json, object_result, ok};
use crate::app::AppState;
use crate::middleware::admin_sign_in_gate::{Caller, caller_of};
use crate::services::admin::AdminCallerKind;
use crate::services::family::FamilyService;
use crate::services::library::taste_listener_store::{self, EffectiveTaste, TasteChoices, bucket_key};

/// The words a caller who may not see anyone's genres is answered with.
pub const SIGN_IN_FOR_TASTE: &str = "Sign in with your Navidrome admin account to see each person's genres.";

/// The sources a save may name, as the settings spell them.
pub const SOURCES: [(&str, TasteSource); 3] = [
    ("LibraryAndDownload", TasteSource::LibraryAndDownload),
    ("LibraryOnly", TasteSource::LibraryOnly),
    ("ChartsOnly", TasteSource::ChartsOnly),
];
/// The most pinned, blocked or named genres one person can have.
const MAX_KEYS: usize = 20;
const MAX_NAME: usize = 80;
const MAX_COMMENT: usize = 200;

fn source_name(source: TasteSource) -> &'static str {
    SOURCES
        .iter()
        .find(|(_, s)| *s == source)
        .map_or("LibraryAndDownload", |(name, _)| name)
}

fn effective_json(mine: &EffectiveTaste) -> Value {
    json!({
        "tasteMixes": mine.on,
        "count": mine.count,
        "size": mine.size,
        "refreshDays": mine.refresh_days,
        "source": source_name(mine.source),
        "downloadsPerWeek": mine.downloads_per_week,
        "autoDownloads": mine.auto_downloads,
        "activeHoursPerWeek": mine.active_hours_per_week,
        "discoverWeekly": mine.discover_weekly,
        "pinned": mine.pinned,
        "blocked": mine.blocked,
        "names": mine.names,
        "comment": mine.comment,
    })
}

/// Everyone whose genres can be chosen: Navidrome's people when Navidrome answers with the whole
/// list (which also brings the rows in line with it), else everyone Flakyfy knows of: plays,
/// rows, the owner and the members. Once each, whatever the case, sorted.
async fn taste_people(state: &AppState) -> Vec<String> {
    let store = &state.taste_listeners;
    let seen = store.revisions();
    let mut names: Vec<String> = match state.navidrome_admin.verified_users().await {
        Some(users) => {
            let people: Vec<(String, String)> = users
                .iter()
                .map(|user| (user.id().to_string(), user.user_name().to_string()))
                .collect();
            store.reconcile(&people, &seen);
            people.into_iter().map(|(_, name)| name).collect()
        }
        None => {
            let listening = state.listening.clone();
            let mut names: Vec<String> = tokio::task::spawn_blocking(move || {
                listening.people().into_iter().map(|(_, name)| name).collect()
            })
            .await
            .unwrap_or_default();
            names.extend(store.all().into_iter().map(|(user, _)| user));
            names.push(state.family_store.owner());
            names.extend(state.family_store.members().into_iter().map(|m| m.username));
            names.retain(|name| !name.trim().is_empty() && store.is_known(name));
            names
        }
    };
    names.sort_by_key(|name| name.to_lowercase());
    names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    names
}

async fn listeners_value(state: &AppState, show_profile: bool) -> Value {
    let settings = state.settings.current().generated_playlists.clone();
    let people: Vec<Value> = taste_people(state)
        .await
        .into_iter()
        .map(|user| {
            let row = state.taste_listeners.get(&user);
            let mine = taste_listener_store::effective(row.as_ref(), &settings);
            let row = row.unwrap_or_default();
            let mut person = json!({
                "user": user,
                "role": FamilyService::role_of(state, &user),
                "revision": row.revision,
                "choices": row.choices,
                "effective": effective_json(&mine),
                "detected": row.detected,
                "hoursPerWeek": row.hours_per_week,
                "profileReady": row.profile_ready,
                "updatedAt": row.updated_at,
            });
            // What someone listens to stays behind the Listening page's rule; the choices do not.
            if !show_profile {
                person["detected"] = json!([]);
                person["hoursPerWeek"] = Value::Null;
                person["profileReady"] = Value::Null;
                person["profileHidden"] = json!(true);
            }
            person
        })
        .collect();
    json!({
        "people": people,
        "server": effective_json(&taste_listener_store::effective(None, &settings)),
        "sources": SOURCES.iter().map(|(name, _)| *name).collect::<Vec<_>>(),
        "limits": {
            "count": bounds(&TASTE_MIX_COUNTS),
            "size": bounds(&TASTE_MIX_SIZES),
            "refreshDays": bounds(&TASTE_REFRESH_DAYS),
            "downloadsPerWeek": bounds(&TASTE_DOWNLOADS_PER_WEEK),
        },
    })
}

/// Whether a caller may see what each person listens to: whoever sees everyone's listening.
fn may_see_taste(caller: &Caller) -> bool {
    scope_of(caller_of(caller)) == Ok(Scope::Everyone)
}

/// Whether a caller may change anyone's genre choices: whoever may change the dashboard's other
/// settings, so the owner can with the dashboard sign-in off too.
fn may_edit_taste(caller: &Caller) -> bool {
    caller_of(caller).is_some_and(|caller| {
        matches!(
            caller.kind,
            AdminCallerKind::Dashboard | AdminCallerKind::NavidromeAdmin | AdminCallerKind::SignInOff
        )
    })
}

/// `GET /api/admin/taste/listeners`: every person, with what was chosen, and what was found for
/// callers who may see everyone's listening.
pub async fn get_listeners(State(state): State<AppState>, caller: Caller) -> Response {
    if !may_edit_taste(&caller) {
        return error_json(StatusCode::FORBIDDEN, SIGN_IN_FOR_TASTE);
    }
    ok(&listeners_value(&state, may_see_taste(&caller)).await)
}

/// A save as the page sends it. Every choice may be null, which follows the server.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct TasteSave {
    /// The revision of the person's row the page was showing; 0 when it had none.
    revision: u64,
    taste_mixes: Option<bool>,
    count: Option<i64>,
    size: Option<i64>,
    refresh_days: Option<i64>,
    source: Option<String>,
    downloads_per_week: Option<i64>,
    auto_downloads: Option<bool>,
    discover_weekly: Option<bool>,
    pinned: Vec<String>,
    blocked: Vec<String>,
    names: BTreeMap<String, String>,
    comment: Option<String>,
}

fn bounds(range: &RangeInclusive<i32>) -> [i32; 2] {
    [*range.start(), *range.end()]
}

/// A number in `range`, or the words that say so.
fn in_range(value: Option<i64>, range: &RangeInclusive<i32>, what: &str) -> Result<Option<i32>, String> {
    let [low, high] = bounds(range);
    match value {
        None => Ok(None),
        Some(n) if (i64::from(low)..=i64::from(high)).contains(&n) => Ok(Some(n as i32)),
        Some(_) => Err(format!("{what}: {low} to {high}.")),
    }
}

fn keys(list: &[String], what: &str) -> Result<Vec<String>, String> {
    if list.len() > MAX_KEYS {
        return Err(format!("{what}: at most {MAX_KEYS} genres."));
    }
    list.iter()
        .map(|raw| bucket_key(raw).ok_or_else(|| format!("Not a genre: {}.", raw.trim())))
        .collect()
}

fn plain_text(text: &str, most: usize) -> bool {
    text.chars().count() <= most && !text.chars().any(char::is_control)
}

/// The choices a save asks for, or the words that say what is wrong with it.
fn choices_of(save: TasteSave) -> Result<TasteChoices, String> {
    let source = match save.source.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(asked) => Some(
            SOURCES
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(asked))
                .map(|(_, source)| *source)
                .ok_or("Source is LibraryAndDownload, LibraryOnly or ChartsOnly.")?,
        ),
    };
    if save.names.len() > MAX_KEYS {
        return Err(format!("Names: at most {MAX_KEYS} genres."));
    }
    let mut names = BTreeMap::new();
    for (key, name) in save.names {
        let key = bucket_key(&key).ok_or_else(|| format!("Not a genre: {}.", key.trim()))?;
        if !plain_text(&name, MAX_NAME) {
            return Err(format!(
                "A list name is at most {MAX_NAME} characters, on one line."
            ));
        }
        names.insert(key, name);
    }
    if let Some(comment) = &save.comment
        && !plain_text(comment, MAX_COMMENT)
    {
        return Err(format!(
            "The comment is at most {MAX_COMMENT} characters, on one line."
        ));
    }
    Ok(TasteChoices {
        taste_mixes: save.taste_mixes,
        count: in_range(save.count, &TASTE_MIX_COUNTS, "Lists")?,
        size: in_range(save.size, &TASTE_MIX_SIZES, "Songs per list")?,
        refresh_days: in_range(save.refresh_days, &TASTE_REFRESH_DAYS, "Draw again every")?,
        source,
        downloads_per_week: in_range(
            save.downloads_per_week,
            &TASTE_DOWNLOADS_PER_WEEK,
            "Songs fetched a week",
        )?,
        auto_downloads: save.auto_downloads,
        discover_weekly: save.discover_weekly,
        pinned: keys(&save.pinned, "Always")?,
        blocked: keys(&save.blocked, "Never")?,
        names,
        comment: save.comment,
    })
}

/// `PUT /api/admin/taste/listeners/{name}` with the choices and `revision`: saves that person's
/// choices and answers as the GET does. A row changed since `revision` is left alone and the
/// answer is a 409 with the latest.
pub async fn put_listener(
    State(state): State<AppState>,
    caller: Caller,
    Path(name): Path<String>,
    body: Bytes,
) -> Response {
    if !may_edit_taste(&caller) {
        return error_json(StatusCode::FORBIDDEN, SIGN_IN_FOR_TASTE);
    }
    let show_profile = may_see_taste(&caller);
    let user = name.trim().to_string();
    if user.is_empty() {
        return error_json(StatusCode::BAD_REQUEST, "Name the person.");
    }
    if !state.taste_listeners.is_known(&user) {
        return error_json(StatusCode::NOT_FOUND, "Navidrome has no such person.");
    }
    let Ok(save) = serde_json::from_slice::<TasteSave>(&body) else {
        return error_json(StatusCode::BAD_REQUEST, "Send the person's genre choices.");
    };
    let revision = save.revision;
    let choices = match choices_of(save) {
        Ok(choices) => choices,
        Err(words) => return error_json(StatusCode::BAD_REQUEST, &words),
    };
    if state.taste_listeners.update_if(&user, revision, choices).is_err() {
        let mut latest = listeners_value(&state, show_profile).await;
        latest["error"] = json!("Changed elsewhere just now; showing the latest.");
        return object_result(StatusCode::CONFLICT, &latest);
    }
    info!("Genre lists for {user} set on the dashboard");
    ok(&listeners_value(&state, show_profile).await)
}

#[cfg(test)]
#[path = "taste_listeners_tests.rs"]
mod tests;
