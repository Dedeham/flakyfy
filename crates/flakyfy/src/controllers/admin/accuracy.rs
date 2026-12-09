//! `api/admin/accuracy`: how right each download source has been, from the people's verdicts.
//! Totals only: no peer, video or file leaves the server.

use axum::extract::{RawQuery, State};
use axum::response::Response;
use axum::routing::get;

use super::plumbing::{ok, query_value};
use crate::app::AppState;
use crate::http::routes::RouteSet;

pub fn routes() -> RouteSet {
    RouteSet::new().route("/api/admin/accuracy", get(accuracy))
}

/// `?account=name` narrows the totals to what that account asked for; without it, everyone's.
async fn accuracy(State(state): State<AppState>, RawQuery(raw): RawQuery) -> Response {
    let account = query_value(raw.as_deref(), "account");
    ok(&state.accuracy.report(account.as_deref()))
}
