//! Whose a generation and a request are: the person's who made them, signed in or with an API key of theirs
//! (README, "Roles"; docs/storage-access.md, "Who may open a file"). One rule for the lists, for one by its id, for its
//! files and for its log, on the real routes, and the same for the keys that act for that person. A key has only its
//! application's of it.

use std::collections::BTreeSet;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{HeaderMap, Request};
use axum::Router;
use litegen::config::Mode;
use litegen::db::prelude::*;
use litegen::db::sqlite::SqliteDatabase;
use litegen::db::testing::TestStore;
use litegen::types::Role;
use serde_json::{json, Value};
use tower::ServiceExt;

use crate::harness;

const MASTER: &str = "test-master-key";
const PASSWORD: &str = "a-long-test-password-1";
const ORG: &str = litegen::api::middleware::DEFAULT_ORG_ID;
const APP: &str = litegen::api::middleware::DEFAULT_APP_ID;

struct Reply {
    status: u16,
    headers: HeaderMap,
    body: Value,
    text: String,
}

impl Reply {
    /// The status, with the code of a refusal and what it says.
    fn said(&self) -> (u16, &str, &str) {
        let of = |field: &str| self.body["error"][field].as_str().unwrap_or_default();
        (self.status, of("code"), of("message"))
    }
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
        self.key_by(&by.signed_in).await
    }

    /// A key that `by` makes, in the application they act in.
    async fn key_by(&self, by: &Caller) -> Caller {
        let r = self.send(by, "POST", "/v1/keys", Some(json!({ "name": "k" }))).await;
        bearer(r.body["key"].as_str().unwrap_or_else(|| panic!("a key: {}", r.text)))
    }

    /// The job `by` starts at `path`, by its id.
    async fn job(&self, by: &Caller, path: &str, model: &str) -> String {
        let r = self.send(by, "POST", path, Some(json!({ "model": model, "prompt": "a job" }))).await;
        assert_eq!(r.status, 200, "{}", r.text);
        r.body["id"].as_str().unwrap().to_string()
    }

    /// Which of the application's keys may open a file through litegen: `key`, `app` or `org`.
    async fn owner_scope(&self, by: &Person, scope: &str) {
        let r = self.send(&by.signed_in, "PUT", &format!("/v1/apps/{APP}/access"), Some(json!({ "owner_scope": scope }))).await;
        assert_eq!(r.status, 200, "{}", r.text);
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

/// What somebody may ask of image generation `id`, and the permission it takes for one that somebody else made.
fn asked_of(id: &str) -> Vec<(&'static str, String, Option<Value>, &'static str)> {
    let (read, delete) = ("generation:read:any", "generation:delete:any");
    vec![
        ("GET", format!("/v1/generations/{id}"), None, read),
        ("GET", format!("/v1/images/{id}"), None, read),
        ("GET", format!("/v1/generations/{id}/assets"), None, read),
        ("GET", format!("/v1/generations/{id}/assets/0"), None, read),
        ("GET", format!("/v1/logs/{id}/artifact"), None, read),
        ("PATCH", format!("/v1/generations/{id}"), Some(json!({ "status": "cancelled" })), "generation:cancel:any"),
        ("POST", format!("/v1/generations/{id}/revoke-links"), None, delete),
        ("DELETE", format!("/v1/generations/{id}"), None, delete),
    ]
}

/// A request for an image that is made from the one of generation `id`.
fn reuse(id: &str) -> Value {
    json!({ "model": "mock/base64-refs-image", "prompt": "again", "reference_images": [{ "type": "generation", "value": id, "role": "init" }] })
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

/// By id, for reading, for the files, for the prompt in its log, for cancelling, for deleting and as an input of a new job.
/// Whoever is refused hears what it takes: they were told the permission for their own, which they have. A key made by
/// somebody who reads only their own read everybody's.
#[tokio::test]
async fn people_and_their_keys_open_change_and_reuse_only_what_they_made() {
    for by_key in [false, true] {
        let t = studio().await;
        // As far as the owner scope goes, each key of the application may open every file.
        t.s.owner_scope(&t.owner, "app").await;
        let (s, ann) = (&t.s, if by_key { &t.anns_key } else { &t.ann.signed_in });
        let who = if by_key { "Ann's key" } else { "Ann" };
        let bos = &t.bo.signed_in;
        let jobs = [
            ("GET", format!("/v1/videos/{}", s.job(bos, "/v1/videos/generations", "mock/video-gen").await), None, "generation:read:any"),
            ("GET", format!("/v1/models3d/{}", s.job(bos, "/v1/models3d/generations", "mock/mesh-3d").await), None, "generation:read:any"),
        ];
        for (method, path, body, takes) in t.others.iter().flat_map(|id| asked_of(id)).chain(jobs) {
            let r = s.send(ann, method, &path, body).await;
            let (status, code, message) = r.said();
            assert_eq!((status, code), (403, "forbidden_permission"), "{who}: {method} {path}: {}", r.text);
            assert!(message.contains(&format!("'{takes}'")), "{who}: {method} {path}: {message}");
        }
        for id in &t.others {
            let r = s.send(ann, "POST", "/v1/images/generations", Some(reuse(id))).await;
            assert_eq!((r.status, r.body["error"]["code"].as_str()), (404, Some("source_not_found")), "{who}: {}", r.text);
            assert!(s.get(&t.owner.signed_in, &format!("/v1/generations/{id}")).await.body["files_deleted_at"].is_null(), "still there");
        }
        for id in &t.anns {
            for (method, path, ..) in asked_of(id).into_iter().filter(|(method, ..)| *method == "GET") {
                let r = s.send(ann, method, &path, None).await;
                assert_eq!(r.status, 200, "{who}: {path}: {}", r.text);
            }
            let r = s.send(ann, "POST", "/v1/images/generations", Some(reuse(id))).await;
            assert_eq!(r.status, 200, "{who}: {}", r.text);
            let r = s.send(ann, "DELETE", &format!("/v1/generations/{id}"), None).await;
            assert_eq!(r.status, 200, "{who}: {}", r.text);
        }
    }
}

/// A Member who reads their own requests alone made themselves a key, and read everybody's with it. A key's lists are what
/// they are for the person it acts for. Those of an Owner's key, and of a key of the organization's own, are its
/// application's, whoever made it.
#[tokio::test]
async fn a_persons_key_lists_what_that_person_made() {
    let t = studio().await;
    let (s, ann, owner) = (&t.s, &t.ann.signed_in, &t.owner.signed_in);
    for who in [ann, &t.bo.signed_in] {
        let failed = s.send(who, "POST", "/v1/images/generations", Some(json!({ "model": "mock/base64-refs-image", "prompt": "job_ms=1 job_fails" }))).await;
        assert_ne!(failed.status, 200, "{}", failed.text);
    }
    let everybodys = s.listed(owner, "/v1/logs").await;
    assert_eq!(everybodys.1, 7);
    // Why a request failed: in the spend log, which everybody reads, for whoever may read that request.
    let failures = async |who: &Caller| {
        let log = s.get(who, "/v1/spend/logs").await;
        assert_eq!((log.status, log.body["total"].as_u64()), (200, Some(7)), "what was spent is everybody's to read: {}", log.text);
        log.body["data"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| !row["error"].is_null())
            .map(|row| row["id"].as_str().unwrap().to_string())
            .collect::<BTreeSet<_>>()
    };
    let second = s.key(&t.ann).await;
    for (key, like) in [(&t.anns_key, ann), (&second, ann), (&s.key(&t.owner).await, owner), (&s.key_by(&bearer(MASTER)).await, owner)] {
        for list in ["/v1/generations", "/v1/logs", "/v1/logs?status=failed", "/v1/logs?tag=nobodys"] {
            assert_eq!(s.listed(key, list).await, s.listed(like, list).await, "{list}");
        }
        let lines = async |who| s.get(who, "/v1/logs?format=csv").await.text.lines().count();
        assert_eq!(lines(key).await, lines(like).await, "the export is the same list");
        assert_eq!(failures(key).await, failures(like).await);
        for id in &everybodys.0 {
            assert_eq!(s.get(key, &format!("/v1/logs/{id}")).await.status, s.get(like, &format!("/v1/logs/{id}")).await.status, "{id}");
            assert_eq!(s.get(key, &format!("/v1/logs/{id}/artifact")).await.status, s.get(like, &format!("/v1/logs/{id}/artifact")).await.status, "{id}");
        }
    }
    assert_eq!((s.listed(&second, "/v1/logs").await.1, failures(&second).await.len()), (3, 1), "Ann's two images and what failed her");
}

/// The role is read with the key each time: an Admin's key reads as a Member's from the moment the Admin is one, and is
/// told so.
#[tokio::test]
async fn a_key_reads_by_the_role_its_person_has_now() {
    let t = studio().await;
    let ada = t.s.join(&t.owner, "ada@example.com", "admin").await;
    let key = t.s.key(&ada).await;
    let hers = t.s.image(&key, "by ada's key").await;
    let told = async |permission: &str| t.s.get(&key, "/v1/auth/key").await.body["permissions"].as_array().unwrap().iter().any(|p| p == permission);
    assert_eq!((t.s.listed(&key, "/v1/generations").await.1, told("generation:read:any").await), (6, true));
    for role in ["member", "viewer"] {
        let r = t.s.send(&t.owner.signed_in, "PATCH", &format!("/v1/orgs/{ORG}/members/{}", ada.id), Some(json!({ "role": role }))).await;
        assert_eq!(r.status, 200, "{}", r.text);
        assert_eq!(t.s.listed(&key, "/v1/generations").await, (these([&hers]), 1), "{role}");
        assert_eq!((told("generation:read:any").await, told("generation:read:own").await), (false, true), "{role}");
    }
}

/// A key is an application's. Its lists had nothing of another one, and by an id it read that one's generations, prompts
/// included. An application whose owner scope is `org` opens what it made to the organization's other keys.
#[tokio::test]
async fn a_key_finds_nothing_of_another_application() {
    let t = studio().await;
    let (s, owner) = (&t.s, &t.owner.signed_in);
    let made = s.send(owner, "POST", &format!("/v1/orgs/{ORG}/apps"), Some(json!({ "name": "Shop" }))).await;
    let mut in_the_shop = owner.clone();
    in_the_shop.0.push(("x-litegen-app-id", made.body["id"].as_str().unwrap_or_else(|| panic!("an app: {}", made.text)).to_string()));
    let shops = s.key_by(&in_the_shop).await;
    let its_own = s.image(&shops, "of the shop").await;
    let id = &t.others[0];
    let video = format!("/v1/videos/{}", s.job(owner, "/v1/videos/generations", "mock/video-gen").await);
    let mesh = format!("/v1/models3d/{}", s.job(owner, "/v1/models3d/generations", "mock/mesh-3d").await);
    let reads: Vec<String> = asked_of(id).into_iter().filter(|(method, ..)| *method == "GET").map(|(_, path, ..)| path).chain([video, mesh]).collect();

    for (method, path, body, _) in asked_of(id).into_iter().chain(reads.iter().map(|path| ("GET", path.clone(), None, ""))) {
        let r = s.send(&shops, method, &path, body).await;
        assert_eq!(r.status, 404, "{method} {path}: {}", r.text);
    }
    let r = s.send(&shops, "POST", "/v1/images/generations", Some(reuse(id))).await;
    assert_eq!((r.status, r.said().1), (404, "source_not_found"), "{}", r.text);

    s.owner_scope(&t.owner, "org").await;
    for path in &reads {
        let r = s.get(&shops, path).await;
        assert_eq!(r.status, 200, "{path}: {}", r.text);
    }
    let r = s.send(&shops, "POST", "/v1/images/generations", Some(reuse(id))).await;
    assert_eq!(r.status, 200, "{}", r.text);
    // Its lists stay its application's, and a request in the log is found where the list has it.
    let of_the_shop = these([&its_own, &r.body["id"].as_str().unwrap().to_string()]);
    assert_eq!(s.listed(&shops, "/v1/generations").await.0, of_the_shop);
    assert_eq!(s.listed(&shops, "/v1/logs").await.0, of_the_shop);
    assert_eq!(s.get(&shops, &format!("/v1/logs/{id}")).await.status, 404);
    let r = s.send(&shops, "DELETE", &format!("/v1/generations/{id}"), None).await;
    assert_eq!(r.status, 200, "{}", r.text);

    // People act in the whole organization, and so does the deployment's master key.
    for (who, id) in [(&in_the_shop, &t.others[1]), (owner, &its_own), (&bearer(MASTER), &its_own)] {
        let r = s.get(who, &format!("/v1/generations/{id}")).await;
        assert_eq!(r.status, 200, "{}", r.text);
    }
}

/// The same of an API key that is somebody else's. Who may not do it with a key of their own either hears that.
#[tokio::test]
async fn somebody_elses_key_is_refused_by_the_permission_it_takes() {
    let t = studio().await;
    let made = t.s.send(&t.bo.signed_in, "POST", "/v1/keys", Some(json!({ "name": "bo's" }))).await;
    let key = format!("/v1/keys/{}", made.body["id"].as_str().unwrap_or_else(|| panic!("a key: {}", made.text)));
    let rename = || Some(json!({ "name": "another" }));
    for (method, path, body, takes) in [
        ("GET", key.clone(), None, "key:read:any"),
        ("PATCH", key.clone(), rename(), "key:write:any"),
        ("POST", format!("{key}/rotate"), None, "key:write:any"),
        ("POST", format!("{key}/test-webhook"), None, "key:test_webhook:any"),
        ("GET", format!("{key}/webhook-deliveries"), None, "key:read:any"),
        ("GET", format!("{key}/limits"), None, "key:read:any"),
        ("PUT", format!("{key}/limits"), Some(json!({ "max_budget_usd": 1 })), "key:write:any"),
        ("POST", format!("{key}/block"), None, "key:write:any"),
        ("DELETE", key.clone(), None, "key:delete:any"),
    ] {
        let r = t.s.send(&t.ann.signed_in, method, &path, body).await;
        let (status, code, message) = r.said();
        assert_eq!((status, code), (403, "forbidden_permission"), "{method} {path}: {}", r.text);
        assert!(message.contains(&format!("'{takes}'")) && message.contains("somebody else's"), "{method} {path}: {message}");
    }
    let r = t.s.send(&t.owner.signed_in, "PATCH", &format!("/v1/orgs/{ORG}/members/{}", t.bo.id), Some(json!({ "role": "viewer" }))).await;
    assert_eq!(r.status, 200, "{}", r.text);
    for (method, path, body) in [("PATCH", key.clone(), rename()), ("PUT", format!("{key}/limits"), Some(json!({ "max_budget_usd": 1 })))] {
        let r = t.s.send(&t.bo.signed_in, method, &path, body).await;
        assert!(r.status == 403 && r.said().2.contains("'key:write:own'"), "a Viewer changes no key: {method} {path}: {}", r.text);
    }
}

/// A key that changes hands takes what it made along, and what its first owner made with it stays theirs too.
#[tokio::test]
async fn a_key_that_changes_hands_leaves_what_was_made_with_whoever_made_it() {
    let t = studio().await;
    let key =
        t.s.db
            .list_api_keys_for_app(litegen::api::middleware::DEFAULT_APP_ID, &Default::default(), 1, 100)
            .await
            .unwrap()
            .0
            .into_iter()
            .find(|k| k.owner_user_id.as_deref() == Some(t.ann.id.as_str()))
            .unwrap();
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
    for id in &t.others {
        assert_eq!(t.s.get(&t.owner.signed_in, &row(id)).await.status, 200);
    }
}
