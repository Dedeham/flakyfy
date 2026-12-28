//! What the web player asks about the server around it: where the dashboard answers
//! (`getDashboardAddress`, told to admins only), and linking Last.fm or ListenBrainz
//! (`getScrobbleLinks` and its four actions), which here is done on the dashboard, so each is
//! refused with where to go. The names and answers are Octo's in Navidrome mode.

use axum::extract::{Request, State};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use serde_json::json;

use super::caller_checks::{SubsonicCall, check_caller, listener_name_of};
use super::extensions::caller_admin;
use crate::app::AppState;
use crate::http::routes::RouteSet;

/// The `octoCode` of the refusal to link from the player, which the web player keys on.
pub const LINKS_NOT_HERE: &str = "scrobble-links-not-octo";
const NOT_ADMIN: &str = "Only an admin can open the server dashboard.";
const LINK_ON_DASHBOARD: &str = "Last.fm and ListenBrainz are linked on the dashboard, for you and for everyone else. Open its Last.fm or ListenBrainz page.";
const ASK_ADMIN: &str = "Last.fm and ListenBrainz are linked on the dashboard. Ask your admin to link yours.";

pub fn routes() -> RouteSet {
    let mut set = RouteSet::new().subsonic(
        "getDashboardAddress",
        get(get_dashboard_address).post(get_dashboard_address),
    );
    for name in [
        "getScrobbleLinks",
        "linkLastFm",
        "unlinkLastFm",
        "linkListenBrainz",
        "unlinkListenBrainz",
    ] {
        set = set.subsonic(name, get(links_not_here).post(links_not_here));
    }
    set
}

/// Whether Navidrome says the caller is one of its admins, asked with the caller's own sign-in.
/// False when no name is known or Navidrome cannot say.
async fn is_admin(state: &AppState, call: &SubsonicCall) -> bool {
    let name = listener_name_of(state, &call.parameters, &call.proxy, call.headers()).await;
    caller_admin(call, &name).await.admin
}

async fn get_dashboard_address(State(state): State<AppState>, req: Request) -> Response {
    let call = match SubsonicCall::read(&state, req).await {
        Ok(call) => call,
        Err(response) => return response,
    };
    if let Some(refused) = check_caller(&state, &call).await {
        return refused;
    }
    let format = call.format();
    let builder = &state.subsonic_response_builder;
    if !is_admin(&state, &call).await {
        return builder.create_error(&format, 50, NOT_ADMIN).into_response();
    }
    let port = Some(state.deploy_facts().admin_port).filter(|port| *port > 0);
    let mut address = json!({ "split": port.is_some() });
    if let Some(port) = port {
        address["port"] = json!(port);
    }
    builder
        .create_merged_response(&format, "dashboardAddress", &address)
        .into_response()
}

async fn links_not_here(State(state): State<AppState>, req: Request) -> Response {
    let call = match SubsonicCall::read(&state, req).await {
        Ok(call) => call,
        Err(response) => return response,
    };
    if let Some(refused) = check_caller(&state, &call).await {
        return refused;
    }
    let words = if is_admin(&state, &call).await {
        LINK_ON_DASHBOARD
    } else {
        ASK_ADMIN
    };
    state
        .subsonic_response_builder
        .create_coded_error(&call.format(), 0, LINKS_NOT_HERE, words)
        .into_response()
}
