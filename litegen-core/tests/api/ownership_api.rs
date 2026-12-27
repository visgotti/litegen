//! Whose a generation and a request are: the person's who made them, signed in or with an API key of theirs
//! (README, "Roles"; docs/storage-access.md, "Who may open a file"). One rule for the lists, for one by its id, for its
//! files and for its log, on the real routes.

use std::collections::BTreeSet;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{HeaderMap, Request};
use axum::Router;
use litegen::config::Mode;
use litegen::db::prelude::*;
use litegen::db::testing::TestStore;
use litegen::db::sqlite::SqliteDatabase;
use litegen::types::Role;
use serde_json::{json, Value};
use tower::ServiceExt;

use crate::harness;

const MASTER: &str = "test-master-key";
const PASSWORD: &str = "a-long-test-password-1";
const ORG: &str = litegen::api::middleware::DEFAULT_ORG_ID;

struct Reply {
    status: u16,
    headers: HeaderMap,
    body: Value,
    text: String,
}

/// How a caller proves who they are: a session's cookies with its CSRF token, or a key.
#[derive(Clone)]
struct Caller(Vec<(&'static str, String)>);

fn bearer(key: &str) -> Caller {
    Caller(vec![("authorization", format!("Bearer {key}"))])
}

struct Person {
    id: String,
    signed_in: Caller,
}

struct Server {
    app: Router,
    db: Arc<SqliteDatabase>,
    _dir: tempfile::TempDir,
}

async fn server() -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(SqliteDatabase::connect("sqlite::memory:").await.unwrap());
    let app = harness::app_over_with(db.clone(), dir.path(), |_| {}, Some(MASTER), Mode::SingleTenant).await;
    Server { app, db, _dir: dir }
}

impl Server {
    async fn send(&self, who: &Caller, method: &str, path: &str, body: Option<Value>) -> Reply {
        let mut req = Request::builder().method(method).uri(path);
        for (k, v) in &who.0 {
            req = req.header(*k, v);
        }
        let req = match body {
            Some(b) => req.header("content-type", "application/json").body(Body::from(b.to_string())),
            None => req.body(Body::empty()),
        }
        .unwrap();
        let resp = self.app.clone().oneshot(req).await.unwrap();
        let (status, headers) = (resp.status().as_u16(), resp.headers().clone());
        let bytes = axum::body::to_bytes(resp.into_body(), 32 * 1024 * 1024).await.unwrap();
        let text = String::from_utf8_lossy(&bytes).to_string();
        Reply { status, headers, body: serde_json::from_str(&text).unwrap_or(Value::Null), text }
    }

    async fn get(&self, who: &Caller, path: &str) -> Reply {
        self.send(who, "GET", path, None).await
    }

    /// Someone just signed in by `answer`, an account's signup or an accepted invitation.
    async fn person(&self, answer: &Reply) -> Person {
        assert_eq!(answer.status, 200, "{}", answer.text);
        let cookie = |name: &str| {
            answer
                .headers
                .get_all("set-cookie")
                .iter()
                .filter_map(|v| v.to_str().ok()?.split(';').next()?.split_once('='))
                .find(|(k, _)| *k == name)
                .map(|(_, v)| v.to_string())
                .expect(name)
        };
        let (session, csrf) = (cookie("litegen_session"), cookie("litegen_csrf"));
        let signed_in = Caller(vec![("cookie", format!("litegen_session={session}; litegen_csrf={csrf}")), ("x-csrf-token", csrf)]);
        let me = self.get(&signed_in, "/v1/auth/me").await;
        Person { id: me.body["user"]["id"].as_str().expect("the account's id").to_string(), signed_in }
    }

    /// The deployment's Owner: its first signup.
    async fn owner(&self) -> Person {
        let r = self.send(&Caller(vec![]), "POST", "/v1/auth/signup", Some(json!({ "email": "owner@example.com", "password": PASSWORD }))).await;
        self.person(&r).await
    }

    /// `email`, invited by `by` as `role`, and signed in.
    async fn join(&self, by: &Person, email: &str, role: &str) -> Person {
        let invited = self.send(&by.signed_in, "POST", &format!("/v1/orgs/{ORG}/members"), Some(json!({ "email": email, "role": role }))).await;
        let token = invited.body["token"].as_str().unwrap_or_else(|| panic!("an invitation: {}", invited.text));
        let r = self.send(&Caller(vec![]), "POST", &format!("/v1/auth/invitations/{token}/accept"), Some(json!({ "password": PASSWORD }))).await;
        self.person(&r).await
    }

    /// A key `by` makes for themselves.
    async fn key(&self, by: &Person) -> Caller {
        let r = self.send(&by.signed_in, "POST", "/v1/keys", Some(json!({ "name": "k" }))).await;
        bearer(r.body["key"].as_str().unwrap_or_else(|| panic!("a key: {}", r.text)))
    }

    /// An image `by` makes: its generation's id, which is its log row's too.
    async fn image(&self, by: &Caller, prompt: &str) -> String {
        let r = self.send(by, "POST", "/v1/images/generations", Some(json!({ "model": "mock/image-gen", "prompt": prompt }))).await;
        assert_eq!(r.status, 200, "{}", r.text);
        r.body["id"].as_str().unwrap().to_string()
    }

    /// The ids `path` lists for `who`, and the total it says there are.
    async fn listed(&self, who: &Caller, path: &str) -> (BTreeSet<String>, u64) {
        let r = self.get(who, path).await;
        assert_eq!(r.status, 200, "{path}: {}", r.text);
        let ids = r.body["data"].as_array().unwrap().iter().map(|row| row["id"].as_str().unwrap().to_string()).collect();
        (ids, r.body["total"].as_u64().unwrap())
    }
}

fn these<'a>(ids: impl IntoIterator<Item = &'a String>) -> BTreeSet<String> {
    ids.into_iter().cloned().collect()
}

/// An Owner, two Members, and an image from each way of making one.
struct Studio {
    s: Server,
    owner: Person,
    ann: Person,
    bo: Person,
    /// Ann's own key.
    anns_key: Caller,
    /// Made by Ann signed in, and by her key.
    anns: [String; 2],
    /// Made by the Owner, by Bo and with the master key.
    others: [String; 3],
}

async fn studio() -> Studio {
    let s = server().await;
    let owner = s.owner().await;
    let ann = s.join(&owner, "ann@example.com", "member").await;
    let bo = s.join(&owner, "bo@example.com", "member").await;
    let anns_key = s.key(&ann).await;
    let anns = [s.image(&ann.signed_in, "by ann").await, s.image(&anns_key, "by ann's key").await];
    let others = [s.image(&owner.signed_in, "by the owner").await, s.image(&bo.signed_in, "by bo").await, s.image(&bearer(MASTER), "by nobody").await];
    Studio { s, owner, ann, bo, anns_key, anns, others }
}

/// What a person makes signed in has no API key. By id it counted as everyone's, so any Member could
/// read and delete it; in the list as no one's, so its maker never saw it.
#[tokio::test]
async fn people_list_what_they_made_signed_in_or_with_a_key() {
    let t = studio().await;
    assert_eq!(t.s.listed(&t.ann.signed_in, "/v1/generations").await, (these(&t.anns), 2));
    assert_eq!(t.s.listed(&t.bo.signed_in, "/v1/generations").await, (these([&t.others[1]]), 1));
    assert_eq!(t.s.listed(&t.owner.signed_in, "/v1/generations").await, (these(t.anns.iter().chain(&t.others)), 5), "an Owner reads any");
    // A page of one still counts them all.
    let page = t.s.get(&t.ann.signed_in, "/v1/generations?per_page=1&page=2").await;
    assert_eq!((page.body["data"].as_array().unwrap().len(), page.body["total"].as_u64(), page.body["total_pages"].as_u64()), (1, Some(2), Some(2)));
}

/// By id, for reading, for the files, for the prompt in its log, for deleting and as an input of a new job.
#[tokio::test]
async fn people_open_change_and_reuse_only_what_they_made() {
    let t = studio().await;
    let (s, ann) = (&t.s, &t.ann.signed_in);
    let reuse = |id: &str| json!({ "model": "mock/base64-refs-image", "prompt": "again", "reference_images": [{ "type": "generation", "value": id, "role": "init" }] });
    for id in &t.others {
        for (method, path) in [
            ("GET", format!("/v1/generations/{id}")),
            ("GET", format!("/v1/generations/{id}/assets")),
            ("GET", format!("/v1/generations/{id}/assets/0")),
            ("GET", format!("/v1/logs/{id}/artifact")),
            ("POST", format!("/v1/generations/{id}/revoke-links")),
            ("DELETE", format!("/v1/generations/{id}")),
        ] {
            let r = s.send(ann, method, &path, None).await;
            assert_eq!(r.status, 403, "{method} {path}: {}", r.text);
        }
        let r = s.send(ann, "POST", "/v1/images/generations", Some(reuse(id))).await;
        assert_eq!((r.status, r.body["error"]["code"].as_str()), (404, Some("source_not_found")), "{}", r.text);
        assert!(s.get(&t.owner.signed_in, &format!("/v1/generations/{id}")).await.body["files_deleted_at"].is_null(), "still there");
    }
    for id in &t.anns {
        for path in [format!("/v1/generations/{id}"), format!("/v1/generations/{id}/assets/0"), format!("/v1/logs/{id}/artifact")] {
            let r = s.get(ann, &path).await;
            assert_eq!(r.status, 200, "{path}: {}", r.text);
        }
        let r = s.send(ann, "POST", "/v1/images/generations", Some(reuse(id))).await;
        assert_eq!(r.status, 200, "{}", r.text);
        let r = s.send(ann, "DELETE", &format!("/v1/generations/{id}"), None).await;
        assert_eq!(r.status, 200, "{}", r.text);
    }
}

/// A key that changes hands takes what it made along, and what its first owner made with it stays theirs too.
#[tokio::test]
async fn a_key_that_changes_hands_leaves_what_was_made_with_whoever_made_it() {
    let t = studio().await;
    let key = t.s.db.list_api_keys_for_app(litegen::api::middleware::DEFAULT_APP_ID, &Default::default(), 1, 100).await.unwrap().0.into_iter().find(|k| k.owner_user_id.as_deref() == Some(t.ann.id.as_str())).unwrap();
    t.s.db.set_api_key_owner(&key.id, &t.bo.id).await.unwrap();
    assert_eq!(t.s.listed(&t.ann.signed_in, "/v1/generations").await.0, these(&t.anns), "Ann made both");
    assert_eq!(t.s.listed(&t.bo.signed_in, "/v1/generations").await.0, these([&t.others[1], &t.anns[1]]), "Bo's own, and his key's");
}

/// A Member's Logs page was always empty, whatever they had made. A Viewer keeps the log of what they
/// made before.
#[tokio::test]
async fn members_and_viewers_see_the_log_of_what_they_made() {
    let t = studio().await;
    let ann = &t.ann.signed_in;
    // A request that made nothing has no generation, only its log row and its prompt.
    let refused = t.s.send(ann, "POST", "/v1/images/generations", Some(json!({ "model": "mock/base64-refs-image", "prompt": "job_ms=1 job_fails" }))).await;
    assert_ne!(refused.status, 200, "{}", refused.text);
    let failed = t.s.listed(&t.owner.signed_in, "/v1/logs?status=failed").await.0;
    assert_eq!(failed.len(), 1);
    let mine: BTreeSet<String> = t.anns.iter().chain(&failed).cloned().collect();
    assert_eq!(t.s.listed(ann, "/v1/logs").await, (mine.clone(), mine.len() as u64));
    assert_eq!(t.s.listed(ann, "/v1/logs?model=mock/image-gen").await, (these(&t.anns), 2), "filters still narrow it");
    let csv = t.s.get(ann, "/v1/logs?format=csv").await;
    assert_eq!((csv.status, csv.text.lines().count()), (200, 1 + mine.len()), "the export is the same list: {}", csv.text);
    for id in &mine {
        let r = t.s.get(ann, &format!("/v1/logs/{id}/artifact")).await;
        assert_eq!(r.status, 200, "{}", r.text);
    }

    t.s.db.update_user_with_revoked(&t.ann.id, Some(Role::Viewer), None, None, Some((ORG, Some(Role::Member)))).await.unwrap();
    assert_eq!(t.s.listed(ann, "/v1/logs").await.0, mine);
    assert_eq!(t.s.listed(&t.bo.signed_in, "/v1/logs").await.0, these([&t.others[1]]));
    assert_eq!(t.s.listed(&t.owner.signed_in, "/v1/logs").await.1, 3 + mine.len() as u64, "an Owner sees every request");
}

/// One log row by its id, for whoever finds it in the list, so an old one can be opened.
#[tokio::test]
async fn one_log_is_read_by_whoever_the_list_shows_it_to() {
    let t = studio().await;
    let row = |id: &str| format!("/v1/logs/{id}");
    let listed = t.s.get(&t.ann.signed_in, "/v1/logs").await.body["data"].as_array().unwrap().clone();
    for id in &t.anns {
        let r = t.s.get(&t.ann.signed_in, &row(id)).await;
        assert_eq!(r.status, 200, "{}", r.text);
        assert!(listed.contains(&r.body), "the list's own row: {}", r.text);
    }
    for id in t.others.iter().chain([&"litegen-img-none".to_string()]) {
        assert_eq!(t.s.get(&t.ann.signed_in, &row(id)).await.status, 404, "not in Ann's list");
    }
    // A key's list is its app's, whoever made the requests.
    for id in &t.others {
        assert_eq!(t.s.get(&t.anns_key, &row(id)).await.status, 200);
        assert_eq!(t.s.get(&t.owner.signed_in, &row(id)).await.status, 200);
    }
}
