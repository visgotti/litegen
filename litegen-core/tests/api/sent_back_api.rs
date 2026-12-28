//! What a `GET` answered can be changed and sent back whole. Its request doesn't take all of it, and the rest has to come back as it is: what
//! somebody changed there came to nothing, with a 200. A budget lowered in the `limits` of a key stayed as high as it was.
//!
//! Each test runs over SQLite, and over a Postgres database of its own where `LITEGEN_PG_TEST_URL` is set.

use std::collections::BTreeSet;

use litegen::config::Mode;
use serde_json::{json, Map, Value};

use crate::people::{on_each_database, Person, Reply, PASSWORD};

/// `view` with something changed in it.
fn with(view: &Value, change: impl FnOnce(&mut Value)) -> Value {
    let mut back = view.clone();
    change(&mut back);
    back
}

/// That `r` refuses what was changed in `field`, which its request doesn't take.
#[track_caller]
fn refuses(r: &Reply, field: &str, what: &str) {
    assert_eq!((r.said(), &r.body["error"]["param"]), ((400, "unknown_field"), &json!(field)), "{what}: {}", r.body);
    assert!(r.message().contains(&format!("`{field}`")), "{what}: {}", r.message());
}

/// `view` as a program in JavaScript writes it, which has one kind of number.
fn from_javascript(view: &Value) -> Value {
    match view {
        Value::Number(n) if n.as_f64().is_some_and(|n| n.fract() == 0.0) => json!(n.as_f64().unwrap() as i64),
        Value::Array(list) => list.iter().map(from_javascript).collect(),
        Value::Object(fields) => fields.iter().map(|(name, value)| (name.clone(), from_javascript(value))).collect(),
        _ => view.clone(),
    }
}

/// The settings of the limits in `view`: not what is spent of them, nor when.
fn set_of(view: &Value) -> Value {
    let fields = ["max_budget_usd", "soft_budget_usd", "budget_duration", "allowed_models", "rpm_limit", "max_parallel_requests", "metadata"];
    fields.iter().map(|field| (field.to_string(), view["limits"][*field].clone())).collect()
}

/// "I read a key, lowered its budget in the answer and sent the whole back": 200, and the budget was as high as before. The refusal says
/// where limits are set.
#[tokio::test]
async fn limits_changed_in_an_answer_are_refused_where_they_are_not_set() {
    on_each_database(
        Mode::SingleTenant,
        |_| {},
        async |g| {
            let limits = json!({
                "max_budget_usd": 5, "soft_budget_usd": 4.5, "budget_duration": "1mo", "allowed_models": ["mock/image-gen", "mock/priced-image"],
                "rpm_limit": 1000, "max_parallel_requests": 3, "metadata": { "for": "the shop", "renewed_at": 7 }
            });
            let key = g.operator("POST", "/v1/keys", Some(json!({ "name": "shop", "scopes": "generate", "limits": limits }))).await.ok();
            g.operator("POST", "/v1/end-users", Some(json!({ "id": "ann", "limits": limits }))).await.ok();
            let one = format!("/v1/keys/{}", key["id"].as_str().unwrap());
            for (path, name, set_by) in [(&*one, "name", "PUT /v1/keys/{id}/limits"), ("/v1/end-users/ann", "alias", "PUT /v1/end-users/{end_user_id}/limits")]
            {
                let (list, id) = path.rsplit_once('/').unwrap();
                let read = g.operator("GET", path, None).await.ok();
                let rows = g.operator("GET", list, None).await.ok();
                let row = rows["data"].as_array().unwrap().iter().find(|row| row["id"] == id).unwrap();
                for view in [&read, row] {
                    for (field, other) in [
                        ("max_budget_usd", json!(1)),
                        ("max_budget_usd", json!(50)),
                        ("max_budget_usd", Value::Null),
                        ("soft_budget_usd", json!(1)),
                        ("budget_duration", json!("1d")),
                        ("allowed_models", json!(["mock/image-gen"])),
                        ("allowed_models", Value::Null),
                        ("rpm_limit", json!(7)),
                        ("max_parallel_requests", json!(9)),
                        ("metadata", json!({ "for": "the shop", "renewed_at": 8 })),
                        ("metadata", json!({ "for": "the shop", "renewed_at": 7, "and": "more" })),
                    ] {
                        let back = with(view, |v| {
                            v[name] = json!("another name");
                            v["limits"][field] = other.clone();
                        });
                        let r = g.operator("PATCH", path, Some(back)).await;
                        refuses(&r, "limits", &format!("{path}, {field}: {other}"));
                        assert!(r.message().contains(set_by), "{}", r.message());
                    }
                    refuses(&g.operator("PATCH", path, Some(with(view, |v| v["limits"] = Value::Null))).await, "limits", "all of them taken off");
                    // Another gateway's word for it.
                    refuses(
                        &g.operator("PATCH", path, Some(with(view, |v| v["limits"]["max_budget"] = json!(1)))).await,
                        "limits",
                        "a name that limits don't have",
                    );
                }
                let now = g.operator("GET", path, None).await.ok();
                assert_eq!((set_of(&now), &now[name]), (set_of(&read), &read[name]), "what is refused changes nothing");
            }

            // One without limits says so, and is given none.
            let bare = g.operator("POST", "/v1/keys", Some(json!({ "name": "bare", "scopes": "generate" }))).await.ok();
            let path = format!("/v1/keys/{}", bare["id"].as_str().unwrap());
            let view = g.operator("GET", &path, None).await.ok();
            assert_eq!(view["limits"], Value::Null);
            refuses(
                &g.operator("PATCH", &path, Some(with(&view, |v| v["limits"] = json!({ "max_budget": 1 })))).await,
                "limits",
                "a budget by a name there isn't",
            );
            let view = g.operator("GET", &path, None).await.ok();
            assert_eq!(view["limits"], Value::Null);
            refuses(&g.operator("PATCH", &path, Some(with(&view, |v| v["limits"] = json!({ "max_budget_usd": 1 })))).await, "limits", "a first budget");
            assert_eq!(g.operator("PATCH", &path, Some(with(&view, |v| v["name"] = json!("still bare")))).await.ok()["name"], "still bare");
        },
    )
    .await;
}

/// An answer that comes back with its limits as they were is taken, whatever is spent of them by then and whichever window runs, by
/// whatever program it was written, and as often as it is sent.
#[tokio::test]
async fn an_answer_comes_back_with_its_limits_as_they_were() {
    on_each_database(Mode::SingleTenant, |_| {}, async |g| {
        let limits = json!({ "max_budget_usd": 5, "budget_duration": "1mo", "allowed_models": ["mock/priced-image"], "metadata": { "for": "the shop", "floor": 3 } });
        let key = g.operator("POST", "/v1/keys", Some(json!({ "name": "shop", "scopes": "generate", "limits": limits }))).await.ok();
        g.operator("POST", "/v1/end-users", Some(json!({ "id": "ann", "limits": limits }))).await.ok();
        let one = format!("/v1/keys/{}", key["id"].as_str().unwrap());
        let paths = [(&*one, "name"), ("/v1/end-users/ann", "alias")];
        let mut before = Vec::new();
        for (path, _) in paths {
            before.push(g.operator("GET", path, None).await.ok());
        }
        let secret = format!("Bearer {}", key["key"].as_str().unwrap());
        g.send("POST", "/v1/images/generations", Some(json!({ "model": "mock/priced-image", "prompt": "a fox" })), &[("authorization", &secret), ("x-litegen-end-user", "ann")]).await.ok();
        for ((path, name), unspent) in paths.into_iter().zip(&before) {
            let spent = g.operator("GET", path, None).await.ok();
            assert_ne!(spent["limits"]["spend_usd"], unspent["limits"]["spend_usd"], "{spent}");
            // Its window begins anew.
            g.operator("POST", &format!("{path}/limits/reset"), None).await.ok();
            let without_nulls = with(unspent, |v| v["limits"].as_object_mut().unwrap().retain(|_, value| !value.is_null()));
            // A row of a long list may have had no room for something, and says so.
            let cut = with(unspent, |v| {
                v["limits"]["metadata"] = Value::Null;
                v["limits"]["left_out"] = json!(["metadata"]);
            });
            for (n, back) in [unspent.clone(), spent, from_javascript(unspent), without_nulls, cut].iter().enumerate() {
                for again in [false, true] {
                    let to = json!(format!("the {n}th"));
                    let now = g.operator("PATCH", path, Some(with(back, |v| v[name] = to.clone()))).await.ok();
                    assert_eq!((&now[name], set_of(&now)), (&to, set_of(unspent)), "{path}, sent again: {again}");
                }
            }
        }
    })
    .await;
}

// ─── Every other field that only an answer has ──────────────────────────────

/// What of an answer is passed over, whatever it says when it comes back: sums and times, which nobody sets, and what follows from something else,
/// which an earlier request may have changed. Everything else that only the answer has is held to what it is.
const MOVES: [(&str, &[&str]); 11] = [
    // Whether it works follows from what the request may set, and from the time. That somebody revoked it doesn't: see below. How its secret begins
    // follows from the last rotation.
    ("PATCH /v1/keys/{id}", &["created_at", "key_prefix", "last_used_at", "prefix", "public_id", "status", "tokens_used"]),
    ("PATCH /v1/end-users/{end_user_id}", &["created_at", "last_seen_at", "updated_at"]),
    ("PATCH /v1/orgs/{id}", &[]),
    ("PATCH /v1/apps/{app_id}", &["created_at", "updated_at"]),
    ("PATCH /v1/orgs/{id}/members/{user_id}", &["created_at"]),
    ("PATCH /v1/users/{id}", &["created_at", "last_login_at"]),
    ("PATCH /v1/account", &["created_at", "last_login_at"]),
    ("PATCH /v1/admin/models/{id}", &[]),
    // They follow from the settings, which this request makes, and from the keys, which no answer has. The media a provider makes change
    // with a release: somebody may keep its row from before.
    ("PUT /v1/admin/providers/{name}", &["active", "has_secret", "key_hint", "modalities", "source", "updated_at"]),
    ("PATCH /v1/admin/providers/{name}", &["active", "has_secret", "key_hint", "modalities", "source", "updated_at"]),
    // The last is what AWS says litegen is, each time it is asked.
    ("PUT /v1/apps/{app_id}/storage", &["access_key_id_hint", "configured", "updated_at", "litegen_principal_arn"]),
];

/// The API document as the gateway serves it.
struct Document(Value);

impl Document {
    fn at<'a>(&'a self, mut schema: &'a Value) -> &'a Value {
        while let Some(name) = schema["$ref"].as_str() {
            schema = self.0.pointer(name.trim_start_matches('#')).unwrap();
        }
        schema
    }

    /// The names of the fields that `schema` has.
    fn fields(&self, schema: &Value) -> BTreeSet<String> {
        let schema = self.at(schema);
        let own = schema["properties"].as_object().into_iter().flat_map(Map::keys).cloned();
        own.chain(schema["allOf"].as_array().into_iter().flatten().flat_map(|part| self.fields(part))).collect()
    }

    /// The schema of what `operation` answers when all goes well.
    fn answer<'a>(&'a self, operation: &'a Value) -> &'a Value {
        ["200", "201"].iter().map(|status| json_of(&operation["responses"][*status])).find(|schema| !schema.is_null()).unwrap_or(&Value::Null)
    }

    /// The schema of a row of what `list` answers.
    fn row<'a>(&'a self, list: &'a Value) -> &'a Value {
        let answer = self.at(self.answer(list));
        if answer["type"] == "array" {
            &answer["items"]
        } else {
            &self.at(&answer["properties"]["data"])["items"]
        }
    }

    /// Each `PUT` and `PATCH` that takes an answer back, with the fields that only a `GET` of the same address has, and those that only a row of
    /// the list one up has.
    fn taking_answers_back(&self) -> Vec<(String, [BTreeSet<String>; 2])> {
        let mut all = Vec::new();
        for (path, item) in self.0["paths"].as_object().unwrap() {
            for method in ["put", "patch"] {
                let takes = json_of(&item[method]["requestBody"]);
                if takes.is_null() {
                    continue;
                }
                let own = self.fields(takes);
                let list = &self.0["paths"][path.rsplit_once('/').unwrap().0]["get"];
                let beside = [self.answer(&item["get"]), self.row(list)].map(|shown| {
                    let shown = self.fields(shown);
                    // One that has none of the request's own says nothing to it, and is refused.
                    if own.is_disjoint(&shown) {
                        BTreeSet::new()
                    } else {
                        shown.into_iter().filter(|name| !own.contains(name) && name != "left_out").collect()
                    }
                });
                if beside.iter().any(|names| !names.is_empty()) {
                    all.push((format!("{} {path}", method.to_uppercase()), beside));
                }
            }
        }
        all
    }
}

fn json_of(body: &Value) -> &Value {
    &body["content"]["application/json"]["schema"]
}

/// Another value of the same kind.
fn other(value: &Value) -> Value {
    match value {
        Value::Null => json!("x"),
        Value::Bool(yes) => json!(!yes),
        Value::Number(n) => json!(n.as_f64().unwrap() + 1.0),
        Value::String(text) => json!(format!("{text}x")),
        Value::Array(list) => list.iter().cloned().chain([json!("x")]).collect(),
        Value::Object(fields) => fields.iter().map(|(name, value)| (name.clone(), other(value))).collect(),
    }
}

/// Whether an application's slug, the plan of an organization, a member's address or a model's price: whoever changes in an answer what its
/// request doesn't take, and sends it back, is told so, by the field. It was a 200, and nothing was changed. Only [`MOVES`] is passed over.
#[tokio::test]
async fn nothing_changed_in_an_answer_comes_to_nothing_in_silence() {
    on_each_database(
        Mode::SingleTenant,
        |_| {},
        async |g| {
            let owner = g.sign_up("owner@example.com").await;
            let mark = g.invited(&owner, "mark@example.com", "member").await;
            let limits = json!({ "max_budget_usd": 5 });
            let key = g.person(&owner, "POST", "/v1/keys", Some(json!({ "name": "shop", "scopes": "generate", "limits": limits }))).await.ok();
            g.operator("POST", "/v1/end-users", Some(json!({ "id": "ann", "limits": limits }))).await.ok();
            g.operator("PATCH", "/v1/admin/providers/mock", Some(json!({ "extra_headers": { "x-team": "a" } }))).await.ok();
            let (org, app) = (format!("/v1/orgs/{}", owner.org), format!("/v1/apps/{}", owner.app));
            let storage = json!({ "bucket_name": "b", "endpoint_url": "http://127.0.0.1:9", "access_key_id": "AKIAEXAMPLE", "secret_access_key": "s" });
            g.operator("PUT", &format!("{app}/storage"), Some(storage)).await.ok();

            // The address of one of each, and what a row of its list is told by.
            let things: [(&str, String, &str, Option<&Person>); 11] = [
                ("PATCH /v1/keys/{id}", format!("/v1/keys/{}", key["id"].as_str().unwrap()), "id", None),
                ("PATCH /v1/end-users/{end_user_id}", "/v1/end-users/ann".into(), "id", None),
                ("PATCH /v1/orgs/{id}", org.clone(), "id", Some(&owner)),
                ("PATCH /v1/apps/{app_id}", app.clone(), "id", None),
                ("PATCH /v1/orgs/{id}/members/{user_id}", format!("{org}/members/{}", mark.id), "user_id", Some(&owner)),
                ("PATCH /v1/users/{id}", format!("/v1/users/{}", mark.id), "id", None),
                ("PATCH /v1/account", "/v1/account".into(), "", Some(&mark)),
                ("PATCH /v1/admin/models/{id}", "/v1/admin/models/mock/image-gen".into(), "id", None),
                ("PUT /v1/admin/providers/{name}", "/v1/admin/providers/mock".into(), "name", None),
                ("PATCH /v1/admin/providers/{name}", "/v1/admin/providers/mock".into(), "name", None),
                ("PUT /v1/apps/{app_id}/storage", format!("{app}/storage"), "", None),
            ];
            let document = Document(g.operator("GET", "/openapi.json", None).await.ok());
            let mut asked = 0;
            for (route, [read, listed]) in document.taking_answers_back() {
                // Limits say whose they are, and what is spent. Those of one are sent to another as they are: see below.
                // A generation is cancelled, whatever stands beside `status`. A model's row is read as the files of `models/` are.
                if route.ends_with("/limits") || ["PATCH /v1/generations/{id}", "PUT /v1/admin/models/{id}"].contains(&&*route) {
                    continue;
                }
                let (_, path, told_by, who) =
                    things.iter().find(|(of, ..)| *of == route).unwrap_or_else(|| panic!("{route} takes an answer back: say here which, and what of it moves"));
                let (method, moves) = (route.split(' ').next().unwrap(), MOVES.iter().find(|(of, _)| *of == route).unwrap().1);
                let send = async |method: &str, path: &str, body: Option<Value>| match who {
                    Some(who) => g.person(who, method, path, body).await,
                    None => g.operator(method, path, body).await,
                };
                for (beside, of_a_list) in [(read, false), (listed, true)] {
                    if beside.is_empty() {
                        continue;
                    }
                    let view = if of_a_list {
                        let list = if route.contains("/admin/models/") { "/v1/admin/models" } else { path.rsplit_once('/').unwrap().0 };
                        let rows = send("GET", list, None).await.ok();
                        let rows = rows.as_array().or(rows["data"].as_array()).unwrap();
                        rows.iter().find(|row| row[*told_by].as_str().is_some_and(|id| path.ends_with(id))).unwrap().clone()
                    } else {
                        send("GET", path, None).await.ok()
                    };
                    let as_it_is = send(method, path, Some(view.clone())).await;
                    assert_ne!(as_it_is.code(), "unknown_field", "{route}, as it was read: {}", as_it_is.body);
                    for name in &beside {
                        let r = send(method, path, Some(with(&view, |v| v[name] = other(&view[name])))).await;
                        if moves.contains(&&**name) {
                            assert_eq!(r.said(), as_it_is.said(), "{route}, {name} moves: {}", r.body);
                        } else {
                            refuses(&r, name, &route);
                        }
                        asked += 1;
                    }
                }
            }
            assert!(asked > 70, "{asked}");
        },
    )
    .await;
}

/// What a program does with an answer that it keeps: it switches a key off and on again, renames an organization twice, sends a header anew. What
/// it kept says what was before the first of these, and that is no reason to refuse the second.
#[tokio::test]
async fn an_answer_that_a_program_keeps_can_be_sent_more_than_once() {
    on_each_database(
        Mode::SingleTenant,
        |_| {},
        async |g| {
            let owner = g.sign_up("owner@example.com").await;
            let made = g.person(&owner, "POST", "/v1/keys", Some(json!({ "name": "shop", "scopes": "generate" }))).await.ok();
            let key = format!("/v1/keys/{}", made["id"].as_str().unwrap());
            let kept = g.operator("GET", &key, None).await.ok();
            for on in [false, false, true, false] {
                let now = g.operator("PATCH", &key, Some(with(&kept, |v| v["is_active"] = json!(on)))).await.ok();
                assert_eq!(now["status"], if on { "active" } else { "blocked" });
            }
            // Another request revokes it, and that lasts, whatever a program has kept.
            for (field, revoked) in [("status", json!("revoked")), ("revoked_at", json!("2026-12-01T00:00:00Z"))] {
                refuses(&g.operator("PATCH", &key, Some(with(&kept, |v| v[field] = revoked.clone()))).await, field, "a key is revoked otherwise");
            }
            g.operator("PATCH", &key, Some(kept.clone())).await.ok();
            g.operator("DELETE", &key, None).await.ok();
            assert_eq!(g.operator("PATCH", &key, Some(kept.clone())).await.said(), (409, "key_revoked"));
            let revoked = g.operator("GET", &key, None).await.ok();
            assert_eq!(g.operator("PATCH", &key, Some(with(&revoked, |v| v["name"] = json!("the old one")))).await.ok()["status"], "revoked");

            let org = format!("/v1/orgs/{}", owner.org);
            let kept = g.person(&owner, "GET", &org, None).await.ok();
            for name in ["Acme", "Acme", "Acme & Sons"] {
                assert_eq!(g.person(&owner, "PATCH", &org, Some(with(&kept, |v| v["name"] = json!(name)))).await.ok()["name"], name);
            }

            let mock = "/v1/admin/providers/mock";
            let kept = g.operator("GET", mock, None).await.ok();
            for headers in [json!({ "x-team": "a" }), json!({ "x-team": "b", "x-more": "c" })] {
                let back = with(&kept, |v| v["extra_headers"] = headers.clone());
                g.operator("PATCH", mock, Some(back)).await.ok();
            }
            // The names alone take none away.
            let kept = g.operator("GET", mock, None).await.ok();
            assert_eq!(kept["extra_header_names"], json!(["x-more", "x-team"]));
            refuses(
                &g.operator("PATCH", mock, Some(with(&kept, |v| v["extra_header_names"] = json!(["x-team"])))).await,
                "extra_header_names",
                "a header stays",
            );
        },
    )
    .await;
}

/// Whose a key is follows from who makes it and who rotates it. Whoever writes somebody else into the row that says so, or takes them out, is told
/// that this gives the key to nobody. The address that stands beside them may be another by then: that is theirs to change.
#[tokio::test]
async fn a_key_changes_hands_by_no_answer_that_says_whose_it_is() {
    on_each_database(
        Mode::SingleTenant,
        |_| {},
        async |g| {
            let owner = g.sign_up("owner@example.com").await;
            let mark = g.invited(&owner, "mark@example.com", "member").await;
            let made = json!({ "name": "k", "scopes": "generate" });
            let nobodys = g.operator("POST", "/v1/keys", Some(made.clone())).await.ok()["id"].clone();
            let theirs = g.person(&owner, "POST", "/v1/keys", Some(made)).await.ok()["id"].clone();
            let rows = g.operator("GET", "/v1/keys", None).await.ok();
            let row = |id: &Value| rows["data"].as_array().unwrap().iter().find(|row| row["id"] == *id).unwrap().clone();
            assert_eq!((&row(&nobodys)["owner"], row(&theirs)["owner"]["user_id"].as_str()), (&Value::Null, Some(&*owner.id)));
            let marks = json!({ "user_id": mark.id, "email": mark.email });
            for (id, others) in [(&nobodys, vec![marks.clone(), json!(mark.id), json!(mark.email)]), (&theirs, vec![marks, json!(owner.id), Value::Null])] {
                let path = format!("/v1/keys/{}", id.as_str().unwrap());
                for other in others {
                    refuses(&g.operator("PATCH", &path, Some(with(&row(id), |v| v["owner"] = other.clone()))).await, "owner", &other.to_string());
                }
                g.operator("PATCH", &path, Some(row(id))).await.ok();
            }
            let moved = with(&row(&theirs), |v| v["owner"]["email"] = json!("owner@old.example.com"));
            g.operator("PATCH", &format!("/v1/keys/{}", theirs.as_str().unwrap()), Some(moved)).await.ok();
        },
    )
    .await;
}

/// Everybody who signs up to a hosted gateway is an Owner, of an organization of their own, and so the row that shows them says. Whoever runs the gateway
/// and corrects an address in it gives nobody that role, and was refused for it.
#[tokio::test]
async fn an_owners_address_is_corrected_in_the_row_that_shows_it() {
    for mode in [Mode::Hosted, Mode::SingleTenant] {
        on_each_database(
            mode,
            |_| {},
            async |g| {
                let ann = g.sign_up("ann@example.com").await;
                let mark = g.invited(&ann, "mark@example.com", "member").await;
                let rows = g.operator("GET", "/v1/users", None).await.ok();
                let rows = rows.as_array().or(rows["data"].as_array()).unwrap();
                let row = |who: &Person| rows.iter().find(|row| row["id"] == *who.id).unwrap().clone();
                assert_eq!(row(&ann)["role"], "owner");
                let now = g.operator("PATCH", &format!("/v1/users/{}", ann.id), Some(with(&row(&ann), |v| v["email"] = json!("anne@example.com")))).await.ok();
                assert_eq!((&now["email"], &now["role"], &now["is_active"]), (&json!("anne@example.com"), &json!("owner"), &json!(true)));
                // The role itself is handed over by its Owner alone.
                let r = g.operator("PATCH", &format!("/v1/users/{}", mark.id), Some(with(&row(&mark), |v| v["role"] = json!("owner")))).await;
                assert_eq!(r.said(), (400, "cannot_assign_owner"), "{}", r.body);
            },
        )
        .await;
    }
}

/// The limits of one key, sent to another as they were read, are set there: nothing of them is lost.
#[tokio::test]
async fn the_limits_of_one_are_sent_to_another_as_they_are() {
    on_each_database(
        Mode::SingleTenant,
        |_| {},
        async |g| {
            let mut held = Vec::new();
            for limits in
                [json!({ "max_budget_usd": 5, "budget_duration": "1mo", "rpm_limit": 60, "metadata": { "for": "all" } }), json!({ "max_budget_usd": 1 })]
            {
                let key = g.operator("POST", "/v1/keys", Some(json!({ "name": "k", "scopes": "generate", "limits": limits }))).await.ok();
                held.push(format!("/v1/keys/{}/limits", key["id"].as_str().unwrap()));
            }
            let first = g.operator("GET", &held[0], None).await.ok();
            for to in [&*held[1], "/v1/end-users/ann/limits"] {
                let now = g.operator("PUT", to, Some(first.clone())).await.ok();
                assert_ne!(now["entity_id"], first["entity_id"]);
                assert_eq!(set_of(&json!({ "limits": now })), set_of(&json!({ "limits": first })), "{to}");
            }
        },
    )
    .await;
}

/// Somebody signed in changes their own account, and what they may not say of it is no change either.
#[tokio::test]
async fn an_account_is_changed_with_the_answer_that_shows_it() {
    on_each_database(
        Mode::Hosted,
        |_| {},
        async |g| {
            let ann = g.sign_up("ann@example.com").await;
            let view = g.person(&ann, "GET", "/v1/account", None).await.ok();
            let back = |change: &dyn Fn(&mut Value)| {
                Some(with(&view, |v| {
                    v["email"] = json!("ann@new.example.com");
                    v["current_password"] = json!(PASSWORD);
                    change(v);
                }))
            };
            refuses(&g.person(&ann, "PATCH", "/v1/account", back(&|v| v["role"] = json!("admin"))).await, "role", "a role is given by others");
            assert_eq!(g.person(&ann, "PATCH", "/v1/account", back(&|_| {})).await.ok()["email"], "ann@new.example.com");
        },
    )
    .await;
}
