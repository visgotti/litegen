//! Whether a vendor takes a key that is stored: an organization's own (`POST /v1/orgs/{org_id}/provider-credentials/{provider}/check`)
//! and the gateway's (`POST /v1/admin/providers/{name}/check`). A wrong one looked like a good one until a generation failed. The
//! vendor is asked with a request that costs nothing, and a key is stored whatever it answers.

use litegen::config::{AppConfig, Mode};
use people::{on_each_database, Gateway, Person};
use serde_json::{json, Value};
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::people;

const GOOD: &str = "bfl-good-key-1212eeee";
const BAD: &str = "bfl-bad-key-3434abcd";
const EMPTY: &str = "bfl-empty-key-5656cafe";

/// BFL, standing in for any vendor: its free credits call takes [`GOOD`] and refuses any other key in its own words. Nothing else
/// is there to call.
async fn bfl() -> MockServer {
    let vendor = MockServer::start().await;
    let credits = || Mock::given(method("GET")).and(path("/v1/credits"));
    credits().and(header("x-key", GOOD)).respond_with(ResponseTemplate::new(200).set_body_json(json!({ "credits": 12.5 }))).mount(&vendor).await;
    credits().respond_with(ResponseTemplate::new(403).set_body_json(json!({ "detail": "Not authenticated" }))).with_priority(9).mount(&vendor).await;
    vendor
}

/// The operator says where BFL is, and gives the gateway no key of its own for it.
fn bfl_at(c: &mut AppConfig, vendor: &str) {
    c.providers.insert("bfl".into(), serde_json::from_value(json!({ "api_base": vendor })).unwrap());
}

fn keys_of(org: &str) -> String {
    format!("/v1/orgs/{org}/provider-credentials")
}

fn check_of(org: &str) -> String {
    format!("{}/bfl/check", keys_of(org))
}

async fn store(g: &Gateway, who: &Person, credentials: Value) {
    g.person(who, "POST", &keys_of(&who.org), Some(json!({ "provider": "bfl", "credentials": credentials }))).await.ok();
}

#[track_caller]
fn says(answer: &Value, verdict: &str, said: &str) {
    assert_eq!(answer["vendor"]["verdict"], verdict, "{answer}");
    assert!(answer["vendor"]["message"].as_str().is_some_and(|m| m.contains(said)), "{answer}");
    assert!(!answer.to_string().contains(GOOD) && !answer.to_string().contains(BAD), "an answer holds no key: {answer}");
}

#[tokio::test]
async fn an_organization_learns_whether_its_own_key_works() {
    let vendor = bfl().await;
    on_each_database(
        Mode::Hosted,
        |c| bfl_at(c, &vendor.uri()),
        async |g| {
            let ann = g.sign_up("ann@example.com").await;
            assert_eq!(g.person(&ann, "POST", &check_of(&ann.org), None).await.said(), (404, "credential_not_found"));
            for (credentials, verdict, said) in [
                (json!({ "api_key": GOOD }), "accepted", "BFL accepted the key"),
                (json!({ "api_key": BAD }), "refused", "Not authenticated"),
                (json!({ "api_keys": [{ "key": GOOD, "weight": 3 }, { "key": BAD }] }), "refused", "1 of 2 keys, the first of them …abcd"),
                (json!({ "api_keys": [{ "key": GOOD, "weight": 3 }] }), "accepted", "BFL accepted the key"),
            ] {
                store(g, &ann, credentials).await;
                says(&g.person(&ann, "POST", &check_of(&ann.org), None).await.ok(), verdict, said);
            }
            // The operator helps with the same question.
            says(&g.operator("POST", &check_of(&ann.org), None).await.ok(), "accepted", "BFL accepted the key");
        },
    )
    .await;
}

/// A new account at a vendor often has a good key and no credit: the key is accepted, and nothing can be made on it.
#[tokio::test]
async fn an_account_that_cannot_pay_is_said_to_have_no_credit() {
    let vendor = bfl().await;
    let broke = ResponseTemplate::new(200).set_body_json(json!({ "credits": 0.0 }));
    Mock::given(method("GET")).and(path("/v1/credits")).and(header("x-key", EMPTY)).respond_with(broke).mount(&vendor).await;
    on_each_database(
        Mode::Hosted,
        |c| bfl_at(c, &vendor.uri()),
        async |g| {
            let ann = g.sign_up("ann@example.com").await;
            for (credentials, no_credit, said) in [
                (json!({ "api_key": EMPTY }), true, "BFL accepted the key, but the account has no credit"),
                (json!({ "api_key": GOOD }), false, "BFL accepted the key"),
                // Of several it is the worst that counts, wherever it stands.
                (json!({ "api_keys": [{ "key": GOOD }, { "key": EMPTY }] }), true, "1 of 2 keys, the first of them …cafe"),
                (json!({ "api_keys": [{ "key": EMPTY }, { "key": BAD }] }), false, "1 of 2 keys, the first of them …abcd"),
            ] {
                store(g, &ann, credentials.clone()).await;
                let answer = g.person(&ann, "POST", &check_of(&ann.org), None).await.ok();
                assert_eq!(answer["vendor"]["no_credit"], no_credit, "{answer}");
                says(&answer, if credentials.to_string().contains(BAD) { "refused" } else { "accepted" }, said);
            }
        },
    )
    .await;
}

/// Asking is for those who may change the key.
#[tokio::test]
async fn only_those_who_may_store_a_key_ask_about_it() {
    let vendor = bfl().await;
    on_each_database(
        Mode::Hosted,
        |c| bfl_at(c, &vendor.uri()),
        async |g| {
            let (ann, eve) = (g.sign_up("ann@example.com").await, g.sign_up("eve@example.com").await);
            store(g, &ann, json!({ "api_key": GOOD })).await;
            let (_, key) = g.key_of(&ann).await;
            let check = check_of(&ann.org);
            for role in ["member", "viewer"] {
                let theirs = g.invited(&ann, &format!("{role}@example.com"), role).await;
                assert_eq!(g.person(&theirs, "POST", &check, None).await.said(), (403, "forbidden_permission"), "{role}");
            }
            let admin = g.invited(&ann, "admin@example.com", "admin").await;
            says(&g.person(&admin, "POST", &check, None).await.ok(), "accepted", "BFL");
            assert_eq!(g.person(&eve, "POST", &check, None).await.status, 403, "another organization's");
            assert_eq!(g.bearer(&key, "POST", &check, None).await.said(), (403, "session_required"));
            for who in [&ann, &eve] {
                assert_eq!(g.person(who, "POST", "/v1/admin/providers/bfl/check", None).await.status, 403, "the gateway's is the operator's");
            }
            assert_eq!(vendor.received_requests().await.unwrap().iter().filter(|r| r.url.path() != "/v1/credits").count(), 0);
        },
    )
    .await;
}

/// Each question is a call to the vendor from the gateway's address, so an organization asks so many a minute.
#[tokio::test]
async fn an_organization_asks_so_often_a_minute() {
    let vendor = bfl().await;
    on_each_database(
        Mode::Hosted,
        |c| bfl_at(c, &vendor.uri()),
        async |g| {
            let (ann, bob) = (g.sign_up("ann@example.com").await, g.sign_up("bob@example.com").await);
            for who in [&ann, &bob] {
                store(g, who, json!({ "api_key": GOOD })).await;
            }
            let mut answered = 0;
            let refused = loop {
                let answer = g.person(&ann, "POST", &check_of(&ann.org), None).await;
                if answer.status != 200 {
                    break answer;
                }
                answered += 1;
                assert!(answered < 60, "nothing holds it");
            };
            assert_eq!(refused.said(), (429, "rate_limit_exceeded"));
            assert!(refused.headers["retry-after"].to_str().unwrap().parse::<u64>().unwrap() > 0);
            assert!(answered >= 5, "a few at once are fine: {answered}");
            says(&g.person(&bob, "POST", &check_of(&bob.org), None).await.ok(), "accepted", "BFL");
        },
    )
    .await;
}

#[tokio::test]
async fn the_operator_learns_whether_the_gateways_key_works() {
    let vendor = bfl().await;
    on_each_database(
        Mode::SingleTenant,
        |_| {},
        async |g| {
            let check = "/v1/admin/providers/bfl/check";
            assert_eq!(g.operator("POST", check, None).await.said(), (404, "credential_not_found"), "there is none yet");
            assert_eq!(g.operator("POST", "/v1/admin/providers/nobody/check", None).await.said(), (404, "provider_not_found"));
            for (config, verdict, said) in [
                (json!({ "api_key": BAD }), "refused", "Not authenticated"),
                (json!({ "api_key": GOOD }), "accepted", "BFL accepted the key"),
                (json!({ "api_keys": format!("{GOOD}:3,{BAD}:1") }), "refused", "1 of 2 keys, the first of them …abcd"),
                // Before it is switched on is the time to ask.
                (json!({ "api_key": GOOD, "enabled": false }), "accepted", "BFL accepted the key"),
            ] {
                let mut config = config;
                config["api_base"] = json!(vendor.uri());
                g.operator("PUT", "/v1/admin/providers/bfl", Some(config)).await.ok();
                says(&g.operator("POST", check, None).await.ok(), verdict, said);
            }
            // Nobody could be asked: that says nothing about the key.
            g.operator("PUT", "/v1/admin/providers/bfl", Some(json!({ "api_key": GOOD, "api_base": "http://127.0.0.1:1" }))).await.ok();
            says(&g.operator("POST", check, None).await.ok(), "unknown", "BFL");
        },
    )
    .await;
}

/// A key from the environment or `litegen.yaml` is the gateway's as one stored since is.
#[tokio::test]
async fn a_key_of_the_config_file_is_asked_about_too() {
    let vendor = bfl().await;
    let of_the_file = |c: &mut AppConfig| {
        c.providers.insert("bfl".into(), serde_json::from_value(json!({ "api_key": BAD, "api_base": vendor.uri() })).unwrap());
    };
    on_each_database(Mode::SingleTenant, of_the_file, async |g| {
        says(&g.operator("POST", "/v1/admin/providers/bfl/check", None).await.ok(), "refused", "Not authenticated");
    })
    .await;
}
