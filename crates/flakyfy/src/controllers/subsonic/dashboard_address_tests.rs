//! `getDashboardAddress` and the scrobble-link refusals as the web player reads them.

use wiremock::matchers::method;
use wiremock::{Mock, MockServer, Request as MockRequest};

use super::test_app::*;
use crate::services::admin::deploy_facts::DeployFacts;

/// Navidrome with the admin `winters` and the listener `sam`; only the token `good` signs in.
async fn navidrome() -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(|request: &MockRequest| {
            let query = query_of(request);
            if query.get("t").map(String::as_str) != Some("good") {
                return navidrome_json(NAVIDROME_WRONG_PASSWORD);
            }
            let user = query.get("u").cloned().unwrap_or_default();
            if request.url.path().starts_with("/rest/getUser") {
                let admin = user == "winters";
                return navidrome_json(&format!(
                    r#"{{"subsonic-response":{{"status":"ok","version":"1.16.1","user":{{"username":"{user}","adminRole":{admin}}}}}}}"#
                ));
            }
            navidrome_json(NAVIDROME_OK)
        })
        .mount(&server)
        .await;
    server
}

fn uri(endpoint: &str, user: &str, token: &str) -> String {
    format!("/rest/{endpoint}?{}&f=json", auth(user, token, "FlakyfyWeb"))
}

#[tokio::test]
async fn only_an_admin_is_told_the_dashboards_port() {
    let navidrome = navidrome().await;
    for (port, split) in [(5275, true), (0, false)] {
        let state = state_with(settings(&navidrome.uri()), |_| {});
        let facts = DeployFacts {
            admin_port: port,
            ..DeployFacts::unset()
        };
        assert!(state.deploy.set(facts).is_ok());
        let app = app(&state);
        let told = get(&app, &uri("getDashboardAddress", "winters", "good"))
            .await
            .envelope();
        assert_eq!(told["dashboardAddress"]["split"], split, "{told}");
        assert_eq!(told["dashboardAddress"]["port"].as_u64(), split.then_some(5275));
        let listener = get(&app, &uri("getDashboardAddress", "sam", "good"))
            .await
            .envelope();
        assert_eq!(listener["error"]["code"], 50);
        let wrong = get(&app, &uri("getDashboardAddress", "winters", "bad"))
            .await
            .envelope();
        assert_eq!(wrong["error"]["code"], 40);
    }
}

#[tokio::test]
async fn linking_from_the_player_says_where_it_is_done() {
    let navidrome = navidrome().await;
    let state = state_with(settings(&navidrome.uri()), |_| {});
    let app = app(&state);
    for endpoint in ["getScrobbleLinks", "linkLastFm", "unlinkListenBrainz"] {
        for (user, words) in [("winters", "Open its"), ("sam", "Ask your admin")] {
            let answer = get(&app, &uri(endpoint, user, "good")).await.envelope();
            assert_eq!(answer["status"], "failed");
            assert_eq!(
                answer["error"]["octoCode"],
                super::dashboard_address::LINKS_NOT_HERE
            );
            assert!(
                answer["error"]["message"]
                    .as_str()
                    .is_some_and(|m| m.contains(words)),
                "{answer}"
            );
        }
    }
}
