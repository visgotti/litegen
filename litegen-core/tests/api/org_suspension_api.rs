//! An organization that the gateway's operator suspends (`docs/management-api.md`): one that abuses the gateway, doesn't pay, or had
//! its keys stolen. It reads and downloads what it has and its running jobs finish, but nothing is made or changed until it is
//! resumed. The only way to stop one used to be to delete it, with everything it had.

use std::collections::BTreeSet;

use litegen::api::middleware::DEFAULT_ORG_ID;
use litegen::config::Mode;
use mcp_support::Mcp;
use people::{on_each_database, recorded, Gateway, Person};
use serde_json::{json, Value};
use utoipa::OpenApi;

use crate::{mcp_support, people};

const WHY: &str = "The invoice of November is open";

fn suspension(org: &str) -> String {
    format!("/v1/admin/orgs/{org}/suspend")
}

fn resumption(org: &str) -> String {
    format!("/v1/admin/orgs/{org}/resume")
}

fn asks(model: &str) -> Value {
    json!({ "model": model, "prompt": "a lighthouse" })
}

/// What `who`'s browser is told of `org` by the routes that show an organization.
async fn seen_by(g: &Gateway, who: &Person, org: &str) -> Vec<(&'static str, Value)> {
    let one = |list: &Value| list.as_array().unwrap().iter().find(|o| o["id"] == org).unwrap_or_else(|| panic!("{list}")).clone();
    let whole = g.person(who, "GET", &format!("/v1/orgs/{org}"), None).await.ok();
    let listed = one(&g.person(who, "GET", "/v1/orgs", None).await.ok());
    let me = one(&g.person(who, "GET", "/v1/auth/me", None).await.ok()["orgs"]);
    [("GET /v1/orgs/{id}", whole), ("GET /v1/orgs", listed), ("GET /v1/auth/me", me)]
        .into_iter()
        .map(|(at, o)| (at, o.get("suspended").unwrap_or_else(|| panic!("{at} doesn't say: {o}")).clone()))
        .collect()
}

#[tokio::test]
async fn a_suspended_organization_reads_what_it_has_and_makes_nothing_new() {
    on_each_database(
        Mode::Hosted,
        |_| {},
        async |g| {
            let ann = g.sign_up("ann@example.com").await;
            let (_, key) = g.key_of(&ann).await;
            let picture = g.bearer(&key, "POST", "/v1/images/generations", Some(asks("mock/image-gen"))).await.ok()["id"].as_str().unwrap().to_string();
            let clip = g.bearer(&key, "POST", "/v1/videos/generations", Some(asks("mock/video-gen"))).await.ok()["id"].as_str().unwrap().to_string();
            for (at, said) in seen_by(g, &ann, &ann.org).await {
                assert!(said.is_null(), "{at}: {said}");
            }

            let suspended = g.operator("POST", &suspension(&ann.org), Some(json!({ "reason": WHY }))).await.ok();
            assert_eq!(
                (suspended["id"].as_str(), suspended["status"].as_str(), suspended["suspended"]["reason"].as_str()),
                (Some(&*ann.org), Some("suspended"), Some(WHY)),
                "{suspended}"
            );
            assert!(suspended["suspended"]["at"].is_string(), "{suspended}");
            for (at, said) in seen_by(g, &ann, &ann.org).await {
                assert_eq!(said, suspended["suspended"], "{at}");
            }
            let every = g.operator("GET", "/v1/admin/orgs/limits", None).await.ok();
            assert_eq!(every["data"][0]["suspended"], suspended["suspended"], "{every}");

            for refused in [
                g.bearer(&key, "POST", "/v1/images/generations", Some(asks("mock/image-gen"))).await,
                g.bearer(&key, "POST", "/v1/keys", Some(json!({ "name": "another" }))).await,
                g.person(&ann, "POST", "/v1/videos/generations", Some(asks("mock/video-gen"))).await,
                g.person(&ann, "PATCH", &format!("/v1/orgs/{}", ann.org), Some(json!({ "name": "Another" }))).await,
                g.person(&ann, "PUT", &format!("/v1/apps/{}/access", ann.app), Some(json!({ "mode": "public" }))).await,
            ] {
                assert_eq!(refused.said(), (403, "org_suspended"), "{}", refused.body);
                assert!(refused.message().contains(WHY), "the reason is the operator's word to them: {}", refused.message());
            }
            let ai = Mcp::new(&g.app, "/mcp").bearer(&key);
            let tried = ai.call("generate_image", asks("mock/image-gen")).await;
            assert!(tried["isError"].as_bool() == Some(true) && tried.to_string().contains(WHY), "{tried}");

            // What it has is its own, a quote changes nothing, and what runs already is paid for.
            for path in
                [format!("/v1/generations/{picture}"), format!("/v1/generations/{picture}/assets/0"), "/v1/logs".into(), "/v1/models".into(), "/v1/keys".into()]
            {
                for (who, read) in [("a key", g.bearer(&key, "GET", &path, None).await), ("its Owner", g.person(&ann, "GET", &path, None).await)] {
                    assert_eq!(read.status, 200, "{who}, {path}: {}", read.body);
                }
            }
            g.bearer(&key, "POST", "/v1/images/cost", Some(asks("mock/image-gen"))).await.ok();
            let mut finished = Value::Null;
            for _ in 0..50 {
                finished = g.bearer(&key, "GET", &format!("/v1/videos/{clip}"), None).await.ok();
                if finished["status"] == "completed" {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
            assert_eq!(finished["status"], "completed", "{finished}");

            let resumed = g.operator("POST", &resumption(&ann.org), None).await.ok();
            assert_eq!((resumed["status"].as_str(), &resumed["suspended"]), (Some("active"), &Value::Null), "{resumed}");
            g.bearer(&key, "POST", "/v1/images/generations", Some(asks("mock/image-gen"))).await.ok();
            g.person(&ann, "PATCH", &format!("/v1/orgs/{}", ann.org), Some(json!({ "name": "Another" }))).await.ok();
            // Its people read who stopped it, when and why.
            let [entry] = &g.audited(&ann, "org.suspend", 1).await[..] else { unreachable!() };
            assert_eq!(
                (entry["target_id"].as_str(), entry["actor_label"].as_str(), recorded(entry, "after_json")["reason"].as_str()),
                (Some(&*ann.org), Some("master-key"), Some(WHY)),
                "{entry}"
            );
            g.audited(&ann, "org.resume", 1).await;
        },
    )
    .await;
}

/// Every operation that changes something, by what the document of the API lists: refused, but for a quote, a person's own account and
/// sign-ins, and taking keys out of use (somebody may have stolen them). A route added tomorrow is refused too.
#[tokio::test]
async fn every_change_is_refused_but_for_a_persons_own_and_the_end_of_a_key() {
    const QUOTES: [&str; 3] = ["POST /v1/images/cost", "POST /v1/models3d/cost", "POST /v1/videos/cost"];
    const NO_ONE_IS_SIGNED_IN: [&str; 6] = [
        "POST /v1/auth/invitations/{token}/accept",
        "POST /v1/auth/login",
        "POST /v1/auth/password-reset/confirm",
        "POST /v1/auth/password-reset/request",
        "POST /v1/auth/signup",
        "PUT /v1/uploads/{id}",
    ];
    const THEIR_OWN: [&str; 9] = [
        "DELETE /v1/account/connections/{provider}",
        "DELETE /v1/account/sessions/{id}",
        "DELETE /v1/oauth/grants/{id}",
        "PATCH /v1/account",
        "POST /v1/account/connections/{provider}",
        "POST /v1/account/invitations/{token}/accept",
        "POST /v1/auth/logout",
        "POST /v1/oauth/requests/{id}/approve",
        "POST /v1/oauth/requests/{id}/deny",
    ];
    const THE_END_OF_A_KEY: [&str; 2] = ["DELETE /v1/keys/{id}", "POST /v1/keys/{id}/block"];

    on_each_database(
        Mode::Hosted,
        |_| {},
        async |g| {
            let ann = g.sign_up("ann@example.com").await;
            let (_, key) = g.key_of(&ann).await;
            g.operator("POST", &suspension(&ann.org), None).await.ok();
            let doc = serde_json::to_value(litegen::api::openapi::ApiDoc::openapi()).unwrap();
            let mut open = [BTreeSet::new(), BTreeSet::new()];
            for (path, item) in doc["paths"].as_object().unwrap() {
                for method in ["post", "put", "patch", "delete"].into_iter().filter(|m| item.get(m).is_some()) {
                    let operation = format!("{} {path}", method.to_uppercase());
                    let mut at = path.replace("{app_id}", &ann.app).replace("{org_id}", &ann.org);
                    if at.starts_with("/v1/orgs/{id}") {
                        at = at.replacen("{id}", &ann.org, 1);
                    }
                    let at = at.split('/').map(|part| if part.starts_with('{') { "0" } else { part }).collect::<Vec<_>>().join("/");
                    let body = (method != "delete").then(|| json!({}));
                    // Signing out ends the browser that asks, so each person's request has one of its own.
                    let sign_in = if path == "/v1/auth/logout" { g.log_in(&ann.email, people::PASSWORD).await.sign_in() } else { ann.sign_in.clone() };
                    let answers = [
                        g.browser(&sign_in, Some(&ann.org), &method.to_uppercase(), &at, body.clone()).await,
                        g.bearer(&key, &method.to_uppercase(), &at, body).await,
                    ];
                    for (open, answer) in open.iter_mut().zip(answers) {
                        if answer.said() != (403, "org_suspended") {
                            open.insert(operation.clone());
                        }
                    }
                }
            }
            let set = |groups: &[&[&str]]| groups.iter().flat_map(|g| g.iter().map(|o| o.to_string())).collect::<BTreeSet<_>>();
            let [person, key] = open;
            assert_eq!(person, set(&[&QUOTES, &NO_ONE_IS_SIGNED_IN, &THEIR_OWN, &THE_END_OF_A_KEY]), "signed in");
            assert_eq!(key, set(&[&QUOTES, &NO_ONE_IS_SIGNED_IN, &THEIR_OWN]), "with a key");
        },
    )
    .await;
}

/// Somebody may belong to more than one, and the others go on, whichever of them the browser is in.
#[tokio::test]
async fn a_persons_other_organizations_go_on() {
    on_each_database(
        Mode::Hosted,
        |_| {},
        async |g| {
            let ann = g.sign_up("ann@example.com").await;
            let other = g.person(&ann, "POST", "/v1/orgs", Some(json!({ "name": "Other" }))).await.ok()["id"].as_str().unwrap().to_string();
            let eve = g.sign_up("eve@example.com").await;
            g.operator("POST", &suspension(&ann.org), None).await.ok();

            let rename = async |acting_in: &str, org: &str| {
                let answer = g.browser(&ann.sign_in, Some(acting_in), "PATCH", &format!("/v1/orgs/{org}"), Some(json!({ "name": "Renamed" }))).await;
                (answer.status, answer.code().to_string())
            };
            for acting_in in [&ann.org, &other] {
                assert_eq!(rename(acting_in, &ann.org).await, (403, "org_suspended".to_string()), "from {acting_in}");
                assert_eq!(rename(acting_in, &other).await, (200, String::new()), "from {acting_in}");
            }
            let image = Some(asks("mock/image-gen"));
            assert_eq!(g.browser(&ann.sign_in, Some(&other), "POST", "/v1/images/generations", image.clone()).await.status, 200);
            // Without a word on where, a request acts in the person's first one.
            assert_eq!(g.browser(&ann.sign_in, None, "POST", "/v1/images/generations", image).await.said(), (403, "org_suspended"));
            // Nobody else learns of it.
            let stranger = g.person(&eve, "PATCH", &format!("/v1/orgs/{}", ann.org), Some(json!({ "name": "Renamed" }))).await;
            assert_eq!((stranger.status, stranger.message().contains("suspended")), (403, false), "{}", stranger.body);
        },
    )
    .await;
}

/// Suspending is the operator's: in either mode, for any organization but the one a deployment runs on.
#[tokio::test]
async fn only_the_operator_suspends_and_never_the_deployments_own() {
    on_each_database(
        Mode::Hosted,
        |_| {},
        async |g| {
            let ann = g.sign_up("ann@example.com").await;
            let (_, key) = g.key_of(&ann).await;
            for path in [suspension(&ann.org), resumption(&ann.org)] {
                assert_eq!(g.person(&ann, "POST", &path, None).await.status, 403, "{path}");
                assert_eq!(g.bearer(&key, "POST", &path, None).await.status, 403, "{path}");
                assert_eq!(g.operator("POST", &path.replace(&ann.org, "no-such-org"), None).await.said(), (404, "org_not_found"), "{path}");
            }
            assert_eq!(g.operator("POST", &suspension(DEFAULT_ORG_ID), None).await.said(), (409, "cannot_suspend_default_org"));

            // Again changes the reason, not when it began. The operator goes on looking after it, and may delete it.
            let first = g.operator("POST", &suspension(&ann.org), None).await.ok();
            assert_eq!((first["suspended"]["at"].is_string(), &first["suspended"]["reason"]), (true, &Value::Null), "{first}");
            let again = g.operator("POST", &suspension(&ann.org), Some(json!({ "reason": WHY }))).await.ok();
            assert_eq!((&again["suspended"]["at"], again["suspended"]["reason"].as_str()), (&first["suspended"]["at"], Some(WHY)), "{again}");
            g.operator("PUT", &format!("/v1/admin/orgs/{}/limits", ann.org), Some(json!({ "max_budget_usd": 1 }))).await.ok();
            for _ in 0..2 {
                assert_eq!(g.operator("POST", &resumption(&ann.org), None).await.ok()["suspended"], Value::Null);
            }
            g.operator("POST", &suspension(&ann.org), None).await.ok();
            assert!((200..300).contains(&g.operator("DELETE", &format!("/v1/orgs/{}", ann.org), None).await.status));
        },
    )
    .await;

    on_each_database(
        Mode::SingleTenant,
        |_| {},
        async |g| {
            let ann = g.sign_up("ann@example.com").await;
            assert_eq!(g.person(&ann, "POST", &suspension(DEFAULT_ORG_ID), None).await.said(), (409, "cannot_suspend_default_org"));
            let other = g.person(&ann, "POST", "/v1/orgs", Some(json!({ "name": "Other" }))).await.ok()["id"].as_str().unwrap().to_string();
            g.person(&ann, "POST", &suspension(&other), None).await.ok();
            let image = Some(asks("mock/image-gen"));
            assert_eq!(g.browser(&ann.sign_in, Some(&other), "POST", "/v1/images/generations", image.clone()).await.said(), (403, "org_suspended"));
            g.person(&ann, "POST", "/v1/images/generations", image).await.ok();
        },
    )
    .await;
}
