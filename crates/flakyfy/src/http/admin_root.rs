//! `GET` and `HEAD /admin` (and `/admin/`, since a trailing slash is ignored) redirect to the
//! dashboard page. The web player asks with HEAD whether the dashboard opens from its address.
//! Other methods reach the catch-all, which answers 404 for this Flakyfy-owned path.

use axum::body::Body;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::Response;
use axum::routing::get;

use super::routes::RouteSet;

pub fn routes() -> RouteSet {
    RouteSet::new().route_with_head("/admin", get(admin_root))
}

/// The redirect to `/admin/index.html`: a 302 with an empty body.
pub async fn admin_root() -> Response {
    let mut res = Response::new(Body::empty());
    *res.status_mut() = StatusCode::FOUND;
    res.headers_mut()
        .insert(header::LOCATION, HeaderValue::from_static("/admin/index.html"));
    res
}
