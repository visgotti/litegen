//! The vendor keys that organizations stored, on a gateway that can't open them: it was started without its secrets key, on
//! one replica or on all, or with another one. What an organization asks for on a key of its own is its own to pay, so
//! nobody makes it on the operator's instead.

use std::sync::{Arc, Mutex};

use litegen::config::{AppConfig, Mode};
use people::{on_each_database, Gateway, Person};
use serde_json::{json, Value};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::harness::{self, ReplicaOptions};
use crate::people;

const FLARE: &str = "openai/gpt-image-2.6-flare";
const THEIRS: &str = "sk-the-customers-own";
const OURS: &str = "sk-the-operators-own";

/// An OpenAI that makes every picture, and the keys it was asked on.
async fn openai() -> (MockServer, Arc<Mutex<Vec<String>>>) {
    let (server, asked) = (MockServer::start().await, Arc::new(Mutex::new(Vec::new())));
    let keys = asked.clone();
    let made = move |request: &wiremock::Request| {
        let key = request.headers.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or_default();
        keys.lock().unwrap().push(key.trim_start_matches("Bearer ").to_string());
        ResponseTemplate::new(200).set_body_json(json!({ "created": 1, "data": [{ "b64_json": "aW1n" }] }))
    };
    Mock::given(method("POST")).and(path("/v1/images/generations")).respond_with(made).mount(&server).await;
    let models = ResponseTemplate::new(200).set_body_json(json!({ "object": "list", "data": [] }));
    Mock::given(method("GET")).and(path("/v1/models")).respond_with(models).mount(&server).await;
    (server, asked)
}

fn on_our_key(c: &mut AppConfig, openai: &str) {
    c.providers.insert("openai".into(), serde_json::from_value(json!({ "enabled": true, "api_key": OURS, "api_base": format!("{openai}/v1") })).unwrap());
}

/// `g`'s gateway started again on its database, with `secrets_key` as its secrets key.
async fn restarted(g: &Gateway, openai: &str, secrets_key: Option<[u8; 32]>) -> Gateway {
    use base64::Engine as _;
    let (files, mode) = (tempfile::tempdir().unwrap().keep(), g.state.mode);
    let (app, state) = harness::replica(g.db.clone(), None, &files, ReplicaOptions::default(), |c| {
        c.master_key = Some(people::MASTER.into());
        c.mode = mode;
        c.secrets_key = secrets_key.map(|key| base64::engine::general_purpose::STANDARD.encode(key));
        on_our_key(c, openai);
    })
    .await;
    Gateway { app, state, db: g.db.clone() }
}

fn a_fox() -> Option<Value> {
    Some(json!({ "model": FLARE, "prompt": "a fox", "response_format": "b64_json" }))
}

fn keys_of(who: &Person) -> String {
    format!("/v1/orgs/{}/provider-credentials", who.org)
}

/// Started without the key, a gateway made the pictures of whoever had stored one of their own on the operator's, and said
/// nothing. Started with another one it refused, as it should.
#[tokio::test]
async fn a_stored_key_that_cannot_be_opened_is_never_replaced_by_the_gateways() {
    let (vendor, asked) = openai().await;
    let uri = vendor.uri();
    let on = async |g: &Gateway| {
        let ann = g.sign_up("ann@example.com").await;
        g.person(&ann, "POST", &keys_of(&ann), Some(json!({ "provider": "openai", "credentials": { "api_key": THEIRS } }))).await.ok();
        let (_, key) = g.key_of(&ann).await;
        g.bearer(&key, "POST", "/v1/images/generations", a_fox()).await.ok();
        assert_eq!(std::mem::take(&mut *asked.lock().unwrap()), [THEIRS]);
        for (secrets_key, which) in [(None, "none"), (Some([9u8; 32]), "another")] {
            let later = restarted(g, &uri, secrets_key).await;
            for (verb, at, body) in
                [("POST", "/v1/images/generations", a_fox()), ("POST", "/v1/images/cost", a_fox()), ("POST", &*format!("{}/openai/check", keys_of(&ann)), None)]
            {
                let answer = if at.starts_with("/v1/orgs") { later.person(&ann, verb, at, body).await } else { later.bearer(&key, verb, at, body).await };
                assert_eq!(answer.said(), (500, "internal_error"), "{which}, {at}: {}", answer.body);
                assert!(answer.message().contains("the key stored for this provider can't be opened any more"), "{which}, {at}: {}", answer.message());
            }
            assert_eq!(asked.lock().unwrap().len(), 0, "{which}: {:?}", asked.lock().unwrap());
            // On a single-tenant gateway the organization is its operator's, and the health report says it. Nobody can be asked about the key.
            let health = later.operator("GET", "/health", None).await;
            let saved: Vec<&Value> = health.body["providers"].as_array().unwrap().iter().filter(|entry| entry["whose"] == "organization").collect();
            if g.state.mode == Mode::Hosted {
                assert_eq!((health.status, saved.len()), (200, 0), "{which}, a customer's: {}", health.body);
            } else {
                assert_eq!((health.status, saved.len()), (503, 1), "{which}: {}", health.body);
                assert_eq!(
                    (saved[0]["provider"].as_str(), saved[0]["healthy"].as_bool(), saved[0]["key"].as_str()),
                    (Some("openai"), Some(false), Some("unknown")),
                    "{}",
                    saved[0]
                );
                assert!(
                    saved[0]["message"].as_str().is_some_and(|said| said.starts_with("Saved under Providers: ") && said.contains("can't be opened any more")),
                    "{}",
                    saved[0]
                );
            }
            // Nor is it said that this organization has no way to the model.
            let models = later.bearer(&key, "GET", "/v1/models?provider=openai", None).await.ok();
            assert!(models["data"].as_array().unwrap().iter().all(|model| model["is_available"] == true), "{which}: {models}");
            // Deleted, it stands in nobody's way.
            if which == "another" {
                assert_eq!(later.person(&ann, "DELETE", &format!("{}/openai", keys_of(&ann)), None).await.status, 204);
                later.bearer(&key, "POST", "/v1/images/generations", a_fox()).await.ok();
                assert_eq!(std::mem::take(&mut *asked.lock().unwrap()), [OURS]);
            }
            harness::stop_replica(&later.state);
        }
    };
    for mode in [Mode::Hosted, Mode::SingleTenant] {
        on_each_database(mode, |c| on_our_key(c, &uri), &on).await;
    }
}

/// Nobody has to have a secrets key: where no key is stored, everything goes on without one.
#[tokio::test]
async fn a_gateway_without_a_secrets_key_and_without_stored_keys_goes_on() {
    let (vendor, asked) = openai().await;
    on_each_database(
        Mode::Hosted,
        |c| on_our_key(c, &vendor.uri()),
        async |g| {
            let (ann, bob) = (g.sign_up("ann@example.com").await, g.sign_up("bob@example.com").await);
            g.person(&ann, "POST", &keys_of(&ann), Some(json!({ "provider": "openai", "credentials": { "api_key": THEIRS } }))).await.ok();
            let (_, key) = g.key_of(&bob).await;
            let later = restarted(g, &vendor.uri(), None).await;
            later.bearer(&key, "POST", "/v1/images/generations", a_fox()).await.ok();
            assert_eq!(std::mem::take(&mut *asked.lock().unwrap()), [OURS], "another organization's stored key is none of theirs");
            assert_eq!(later.person(&bob, "POST", &format!("{}/openai/check", keys_of(&bob)), None).await.said(), (404, "credential_not_found"));
            harness::stop_replica(&later.state);
        },
    )
    .await;
}
