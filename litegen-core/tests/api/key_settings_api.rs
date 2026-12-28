//! What is set of an API key: who may take back what somebody else set of it, that every answer which shows a key says what
//! holds it, and that the audit log keeps no more of its webhook's address than anybody may read there.

use chrono::Timelike;
use litegen::config::Mode;
use people::{on_each_database, recorded, Gateway, Person, MASTER};
use serde_json::{json, Value};

use crate::people;

/// A key that `who` makes for themselves, with what `more` says: its id and its secret.
async fn key(g: &Gateway, who: &Person, more: Value) -> (String, String) {
    let mut asked = json!({ "name": "theirs", "scopes": "generate,read" });
    asked.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    let made = g.person(who, "POST", "/v1/keys", Some(asked)).await.ok();
    (made["id"].as_str().unwrap().to_string(), made["key"].as_str().unwrap().to_string())
}

/// `body` with another `value` of `field`.
fn with(body: &Value, field: &str, value: Value) -> Value {
    let mut other = body.clone();
    other[field] = value;
    other
}

/// The Owner of an organization, and Mia, who may write no keys but her own.
async fn owner_and_mia(g: &Gateway) -> (Person, Person) {
    let owner = g.sign_up("owner@example.com").await;
    let mia = g.invited(&owner, "mia@example.com", "member").await;
    (owner, mia)
}

fn limits() -> Value {
    json!({
        "max_budget_usd": 5.0, "soft_budget_usd": 4.0, "budget_duration": "1mo", "allowed_models": ["mock/image-gen", "mock/svg-image"],
        "rpm_limit": 10, "max_parallel_requests": 3
    })
}

fn terms() -> Value {
    json!({ "token_quota": 20.0, "rpm_limit": 60, "expires_at": "2099-01-01T00:00:00Z", "scopes": "generate" })
}

/// The Owner's budget on a Member's key bound nobody: the Member took it off, and the model list, the quota and the rate with it.
#[tokio::test]
async fn what_somebody_else_set_of_a_key_its_person_tightens_and_never_loosens() {
    on_each_database(Mode::Hosted, |_| {}, async |g| {
        let (owner, mia) = owner_and_mia(g).await;
        let (id, _) = key(g, &mia, json!({})).await;
        let (key, held) = (format!("/v1/keys/{id}"), format!("/v1/keys/{id}/limits"));
        g.person(&owner, "PUT", &held, Some(limits())).await.ok();
        g.person(&owner, "PATCH", &key, Some(terms())).await.ok();
        let before = (g.person(&mia, "GET", &held, None).await.ok(), g.person(&mia, "GET", &key, None).await.ok());

        let looser = [
            ("max_budget_usd", json!(5.01)),
            ("soft_budget_usd", json!(4.5)),
            ("budget_duration", json!("1d")),
            ("allowed_models", json!(["mock/image-gen", "mock/video-gen"])),
            ("rpm_limit", json!(11)),
            ("max_parallel_requests", json!(4)),
        ];
        for (field, looser) in looser {
            for value in [looser, Value::Null] {
                let r = g.person(&mia, "PUT", &held, Some(with(&limits(), field, value.clone()))).await;
                assert_eq!((r.said(), &r.body["error"]["param"]), ((403, "limited_by_another"), &json!(field)), "{field}: {value}: {}", r.body);
                assert!(r.message().contains("ask the Owner or an Admin of its organization"), "{}", r.body);
            }
        }
        for (method, path) in [("DELETE", held.clone()), ("POST", format!("{held}/reset"))] {
            let r = g.person(&mia, method, &path, None).await;
            assert_eq!(r.said(), (403, "limited_by_another"), "{method} {path}: {}", r.body);
        }
        for (field, looser) in [("token_quota", json!(20.5)), ("rpm_limit", json!(61)), ("expires_at", json!("2099-01-02T00:00:00Z")), ("scopes", json!("generate,read"))] {
            let mut values = vec![looser];
            // Of scopes, none says nothing.
            if field != "scopes" {
                values.push(Value::Null);
            }
            for value in values {
                // The key is switched off with none of it.
                let r = g.person(&mia, "PATCH", &key, Some(json!({ "is_active": false, field: value }))).await;
                assert_eq!((r.said(), &r.body["error"]["param"]), ((403, "limited_by_another"), &json!(field)), "{field}: {value}: {}", r.body);
            }
        }
        let after = (g.person(&mia, "GET", &held, None).await.ok(), g.person(&mia, "GET", &key, None).await.ok());
        assert_eq!(after, before, "what was refused changed nothing");

        // Tighter is hers to choose, and so is the way back to what the Owner set.
        let tighter = json!({
            "max_budget_usd": 3, "soft_budget_usd": 2, "budget_duration": "1mo", "allowed_models": ["mock/svg-image"], "rpm_limit": 1, "max_parallel_requests": 1
        });
        for body in [tighter, limits()] {
            let now = g.person(&mia, "PUT", &held, Some(body.clone())).await.ok();
            assert_eq!((now["max_budget_usd"].as_f64(), &now["allowed_models"]), (body["max_budget_usd"].as_f64(), &body["allowed_models"]), "{now}");
        }
        for body in [json!({ "token_quota": 1, "rpm_limit": 1, "expires_at": "2098-01-01T00:00:00Z" }), terms(), json!({ "name": "renamed" })] {
            g.person(&mia, "PATCH", &key, Some(body)).await.ok();
        }
    })
    .await;
}

/// What nobody else set is the key's person's own, beside what somebody did.
#[tokio::test]
async fn a_persons_own_limits_stay_theirs() {
    on_each_database(
        Mode::Hosted,
        |_| {},
        async |g| {
            let (owner, mia) = owner_and_mia(g).await;
            let (id, _) = key(g, &mia, json!({ "token_quota": 5, "rpm_limit": 5, "limits": { "max_budget_usd": 1, "budget_duration": "1d" } })).await;
            let (key, held) = (format!("/v1/keys/{id}"), format!("/v1/keys/{id}/limits"));
            for body in [json!({ "token_quota": 50, "rpm_limit": 50 }), json!({ "token_quota": null, "rpm_limit": null })] {
                g.person(&mia, "PATCH", &key, Some(body)).await.ok();
            }
            g.person(&mia, "PUT", &held, Some(json!({ "max_budget_usd": 100, "budget_duration": "1w" }))).await.ok();
            g.person(&mia, "POST", &format!("{held}/reset"), None).await.ok();
            g.person(&mia, "DELETE", &held, None).await.ok();

            // The Owner names two models, and sets nothing of money: what she adds of that she takes off again.
            let models = json!({ "allowed_models": ["mock/image-gen"] });
            g.person(&owner, "PUT", &held, Some(models.clone())).await.ok();
            g.person(&mia, "PUT", &held, Some(with(&models, "max_budget_usd", json!(2)))).await.ok();
            g.person(&mia, "POST", &format!("{held}/reset"), None).await.ok();
            g.person(&mia, "PUT", &held, Some(models)).await.ok();
            assert_eq!(g.person(&mia, "DELETE", &held, None).await.said(), (403, "limited_by_another"));

            // Once the Owner takes a limit off again it holds nobody.
            g.person(&owner, "PATCH", &key, Some(json!({ "token_quota": 1, "rpm_limit": 1 }))).await.ok();
            assert_eq!(g.person(&mia, "PATCH", &key, Some(json!({ "token_quota": 2 }))).await.said(), (403, "limited_by_another"));
            g.person(&owner, "PATCH", &key, Some(json!({ "token_quota": null }))).await.ok();
            g.person(&mia, "PATCH", &key, Some(json!({ "token_quota": 2 }))).await.ok();
            assert_eq!(g.person(&mia, "PATCH", &key, Some(json!({ "rpm_limit": 2 }))).await.said(), (403, "limited_by_another"));
            g.person(&owner, "DELETE", &held, None).await.ok();
            g.person(&mia, "PUT", &held, Some(json!({ "max_budget_usd": 100 }))).await.ok();
            g.person(&mia, "DELETE", &held, None).await.ok();
        },
    )
    .await;
}

/// A key as its person makes it, with everything of it that others might set.
fn hers() -> Value {
    json!({ "token_quota": 7, "rpm_limit": 30, "expires_at": "2098-01-01T00:00:00Z", "scopes": "generate", "limits": limits() })
}

/// What loosens each setting of [`hers`].
fn looser() -> [(&'static str, Value); 4] {
    [("token_quota", json!(8)), ("rpm_limit", json!(60)), ("expires_at", json!("2099-01-01T00:00:00Z")), ("scopes", json!("generate,read"))]
}

/// The Owner only renamed a Member's key, or noted something beside its limits, and sent all of it: an answer can come back whole, and a `PUT` clears
/// what it leaves out. What the Member had set herself was the Owner's from then on, and she could raise none of it.
#[tokio::test]
async fn what_comes_back_as_it_was_stays_its_persons_own() {
    on_each_database(
        Mode::Hosted,
        |_| {},
        async |g| {
            let (owner, mia) = owner_and_mia(g).await;
            for of_a_list in [false, true] {
                let (id, _) = key(g, &mia, hers()).await;
                let (key, held) = (format!("/v1/keys/{id}"), format!("/v1/keys/{id}/limits"));
                let view = if of_a_list {
                    g.person(&owner, "GET", "/v1/keys", None).await.ok()["data"].as_array().unwrap().iter().find(|row| row["id"] == id).unwrap().clone()
                } else {
                    g.person(&owner, "GET", &key, None).await.ok()
                };
                g.person(&owner, "PATCH", &key, Some(with(&view, "name", json!("renamed")))).await.ok();
                let shown = g.person(&owner, "GET", &held, None).await.ok();
                g.person(&owner, "PUT", &held, Some(with(&shown, "metadata", json!({ "for": "the shop" })))).await.ok();

                for (field, value) in looser() {
                    g.person(&mia, "PATCH", &key, Some(json!({ field: value }))).await.ok();
                }
                g.person(&mia, "PUT", &held, Some(json!({ "max_budget_usd": 100, "budget_duration": "1d", "rpm_limit": 1000 }))).await.ok();
                g.person(&mia, "POST", &format!("{held}/reset"), None).await.ok();
                g.person(&mia, "DELETE", &held, None).await.ok();
            }
        },
    )
    .await;
}

/// Many programs keep the milliseconds of a time alone. A key's expiry that comes back so is the one it has: it holds nobody anew, and one that has
/// passed by then is no new one that is refused for it.
#[tokio::test]
async fn an_expiry_that_comes_back_to_the_millisecond_is_no_other() {
    on_each_database(
        Mode::Hosted,
        |_| {},
        async |g| {
            let (owner, mia) = owner_and_mia(g).await;
            for soon in [false, true] {
                let ends = chrono::Utc::now() + if soon { chrono::Duration::milliseconds(700) } else { chrono::Duration::days(30) };
                let ends = ends.with_nanosecond(987_654_321).unwrap();
                let (id, _) = key(g, &mia, json!({ "expires_at": ends })).await;
                let key = format!("/v1/keys/{id}");
                if soon {
                    tokio::time::sleep((ends - chrono::Utc::now()).to_std().unwrap_or_default() + std::time::Duration::from_millis(50)).await;
                }
                let view = g.person(&owner, "GET", &key, None).await.ok();
                assert_eq!(view["status"], if soon { "expired" } else { "active" });
                let cut = with(&with(&view, "name", json!("renamed")), "expires_at", json!(ends.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)));
                assert_eq!(g.person(&owner, "PATCH", &key, Some(cut)).await.ok()["name"], "renamed");
                g.person(&mia, "PATCH", &key, Some(json!({ "expires_at": null }))).await.ok();
            }
        },
    )
    .await;
}

/// What the Owner changes of a key holds its person, and nothing that stood beside it does. An amount is held with its window, since in another its
/// spend would count from nothing again, and whoever sets the window sets both amounts.
#[tokio::test]
async fn what_somebody_else_changes_holds_and_nothing_beside_it() {
    on_each_database(
        Mode::Hosted,
        |_| {},
        async |g| {
            let (owner, mia) = owner_and_mia(g).await;
            for (changed, value) in
                [("token_quota", json!(6)), ("rpm_limit", json!(20)), ("expires_at", json!("2097-01-01T00:00:00Z")), ("scopes", json!("read"))]
            {
                let (id, _) = key(g, &mia, hers()).await;
                let key = format!("/v1/keys/{id}");
                let view = g.person(&owner, "GET", &key, None).await.ok();
                g.person(&owner, "PATCH", &key, Some(with(&view, changed, value))).await.ok();
                for (field, looser) in looser() {
                    let r = g.person(&mia, "PATCH", &key, Some(json!({ field: looser }))).await;
                    assert_eq!(
                        r.said(),
                        if field == changed { (403, "limited_by_another") } else { (200, "") },
                        "the Owner changed {changed}, Mia {field}: {}",
                        r.body
                    );
                }
            }

            let (amount, window) = ("max_budget_usd", "budget_duration");
            let changes: [(&str, Value, &[&str]); 7] = [
                (amount, json!(4.5), &[amount, window]),
                ("soft_budget_usd", json!(3.5), &["soft_budget_usd", window]),
                (window, json!("1w"), &[amount, "soft_budget_usd", window]),
                ("allowed_models", json!(["mock/image-gen"]), &["allowed_models"]),
                ("rpm_limit", json!(5), &["rpm_limit"]),
                ("max_parallel_requests", json!(2), &["max_parallel_requests"]),
                // The same models in another order are no others.
                ("allowed_models", json!(["mock/svg-image", "mock/image-gen"]), &[]),
            ];
            for (changed, value, holds) in changes {
                let (id, _) = key(g, &mia, hers()).await;
                let held = format!("/v1/keys/{id}/limits");
                let now = with(&limits(), changed, value);
                g.person(&owner, "PUT", &held, Some(now.clone())).await.ok();
                let more = json!(now["soft_budget_usd"].as_f64().unwrap() + 0.25);
                for (field, looser) in [
                    (amount, json!(100)),
                    ("soft_budget_usd", more),
                    (window, json!("1d")),
                    ("allowed_models", json!(["mock/image-gen", "mock/svg-image", "mock/video-gen"])),
                    ("rpm_limit", json!(100)),
                    ("max_parallel_requests", json!(100)),
                ] {
                    let r = g.person(&mia, "PUT", &held, Some(with(&now, field, looser))).await;
                    if holds.contains(&field) {
                        assert_eq!(
                            (r.said(), &r.body["error"]["param"]),
                            ((403, "limited_by_another"), &json!(field)),
                            "the Owner changed {changed}: {}",
                            r.body
                        );
                    } else {
                        assert_eq!(r.said(), (200, ""), "the Owner changed {changed}, Mia {field}: {}", r.body);
                        g.person(&mia, "PUT", &held, Some(now.clone())).await.ok();
                    }
                }
                let off = g.person(&mia, "DELETE", &held, None).await;
                assert_eq!(off.said(), if holds.is_empty() { (200, "") } else { (403, "limited_by_another") }, "the Owner changed {changed}");
            }
        },
    )
    .await;
}

/// What others had set holds as far as they had set it, through whatever comes back unchanged afterwards: neither the Owner who renames the key nor
/// its person, who is an Admin for a while, makes it another's by sending it as it is.
#[tokio::test]
async fn what_others_had_set_stays_theirs_when_it_comes_back() {
    on_each_database(
        Mode::Hosted,
        |_| {},
        async |g| {
            let (owner, mia) = owner_and_mia(g).await;
            let (id, _) = key(g, &mia, json!({})).await;
            let (key, held) = (format!("/v1/keys/{id}"), format!("/v1/keys/{id}/limits"));
            let (quota, budget) = (|usd: u32| Some(json!({ "token_quota": usd })), |usd: u32| Some(json!({ "max_budget_usd": usd })));
            g.person(&owner, "PATCH", &key, quota(20)).await.ok();
            g.person(&owner, "PUT", &held, budget(5)).await.ok();
            // She tightens both, and may go back up.
            g.person(&mia, "PATCH", &key, quota(10)).await.ok();
            g.person(&mia, "PUT", &held, budget(3)).await.ok();
            let member = format!("/v1/orgs/{}/members/{}", owner.org, mia.id);
            for who in [&owner, &mia] {
                g.person(&owner, "PATCH", &member, Some(json!({ "role": "admin" }))).await.ok();
                let view = g.person(who, "GET", &key, None).await.ok();
                g.person(who, "PATCH", &key, Some(with(&view, "name", json!("renamed")))).await.ok();
                g.person(who, "PUT", &held, Some(with(&view["limits"], "metadata", json!({ "for": "the shop" })))).await.ok();
                g.person(&owner, "PATCH", &member, Some(json!({ "role": "member" }))).await.ok();

                assert_eq!(g.person(&mia, "PATCH", &key, quota(21)).await.said(), (403, "limited_by_another"), "sent back by {}", who.email);
                assert_eq!(g.person(&mia, "PUT", &held, budget(6)).await.said(), (403, "limited_by_another"), "sent back by {}", who.email);
                for (usd, most) in [(20, 5), (10, 3)] {
                    g.person(&mia, "PATCH", &key, quota(usd)).await.ok();
                    g.person(&mia, "PUT", &held, budget(most)).await.ok();
                }
            }
        },
    )
    .await;
}

/// A key that its person has blocked is blocked by them, and theirs to unblock, also when the Owner gives it another name and sends the rest as it is.
#[tokio::test]
async fn a_block_that_comes_back_as_it_was_stays_its_makers() {
    on_each_database(
        Mode::Hosted,
        |_| {},
        async |g| {
            let (owner, mia) = owner_and_mia(g).await;
            let (id, _) = key(g, &mia, json!({})).await;
            let key = format!("/v1/keys/{id}");
            let unblock = async || g.person(&mia, "POST", &format!("{key}/unblock"), None).await;
            g.person(&mia, "POST", &format!("{key}/block"), None).await.ok();
            let view = g.person(&owner, "GET", &key, None).await.ok();
            assert_eq!((&view["is_active"], &view["status"]), (&json!(false), &json!("blocked")));
            g.person(&owner, "PATCH", &key, Some(with(&view, "name", json!("renamed")))).await.ok();
            unblock().await.ok();

            // One that the Owner makes is the Owner's: by switching the key off, or on top of hers.
            let on = g.person(&owner, "GET", &key, None).await.ok();
            g.person(&owner, "PATCH", &key, Some(with(&on, "is_active", json!(false)))).await.ok();
            assert_eq!(unblock().await.said(), (403, "blocked_by_another"));
            g.person(&owner, "POST", &format!("{key}/unblock"), None).await.ok();
            g.person(&mia, "POST", &format!("{key}/block"), None).await.ok();
            g.person(&owner, "POST", &format!("{key}/block"), None).await.ok();
            assert_eq!(unblock().await.said(), (403, "blocked_by_another"));
        },
    )
    .await;
}

/// A key keeps the scopes it was given when its person's role changes, though it can't use them all any more. Whoever sends them back as they are, with
/// another name, gives it none.
#[tokio::test]
async fn scopes_that_come_back_as_they_were_are_given_by_nobody() {
    on_each_database(
        Mode::Hosted,
        |_| {},
        async |g| {
            let owner = g.sign_up("owner@example.com").await;
            let ada = g.invited(&owner, "ada@example.com", "admin").await;
            let (id, _) = g.key_of(&ada).await;
            let (plain, _) = key(g, &ada, json!({})).await;
            g.person(&owner, "PATCH", &format!("/v1/orgs/{}/members/{}", owner.org, ada.id), Some(json!({ "role": "member" }))).await.ok();
            let path = format!("/v1/keys/{id}");
            for (who, name) in [(&owner, "Ada's"), (&ada, "mine")] {
                let view = g.person(who, "GET", &path, None).await.ok();
                assert_eq!(view["scopes"], "generate,read,admin");
                let now = g.person(who, "PATCH", &path, Some(with(&view, "name", json!(name)))).await.ok();
                assert_eq!((&now["name"], &now["scopes"]), (&json!(name), &view["scopes"]));
            }
            for who in [&owner, &ada] {
                let r = g.person(who, "PATCH", &format!("/v1/keys/{plain}"), Some(json!({ "scopes": "generate,read,admin" }))).await;
                assert_eq!(r.said(), (403, "forbidden"), "{}", r.body);
            }
        },
    )
    .await;
}

/// Whoever else sets it, by whichever way in, and as long as the key's person may write no others.
#[tokio::test]
async fn a_limit_holds_whoever_set_it_until_the_keys_person_may_write_every_key() {
    on_each_database(
        Mode::Hosted,
        |_| {},
        async |g| {
            let (owner, mia) = owner_and_mia(g).await;
            let (_, owners_key) = g.key_of(&owner).await;
            let (id, _) = key(g, &mia, json!({})).await;
            let (key, held) = (format!("/v1/keys/{id}"), format!("/v1/keys/{id}/limits"));
            let quota = |usd: Value| Some(json!({ "token_quota": usd }));
            g.bearer(&owners_key, "PATCH", &key, quota(json!(3))).await.ok();
            assert_eq!(g.person(&mia, "PATCH", &key, quota(json!(4))).await.said(), (403, "limited_by_another"), "by a key of the Owner's");
            g.operator("PUT", &held, Some(json!({ "max_budget_usd": 3 }))).await.ok();
            assert_eq!(g.person(&mia, "PUT", &held, Some(json!({ "max_budget_usd": 4 }))).await.said(), (403, "limited_by_another"), "by the master key");

            // As an Admin she writes any key, her own too, and what she sets is hers.
            let role = |role: &str| Some(json!({ "role": role }));
            let member = format!("/v1/orgs/{}/members/{}", owner.org, mia.id);
            g.person(&owner, "PATCH", &member, role("admin")).await.ok();
            g.person(&mia, "PATCH", &key, quota(json!(4))).await.ok();
            g.person(&owner, "PATCH", &member, role("member")).await.ok();
            g.person(&mia, "PATCH", &key, quota(Value::Null)).await.ok();
            // Of the limits she left the operator's as they were.
            assert_eq!(g.person(&mia, "DELETE", &held, None).await.said(), (403, "limited_by_another"));
        },
    )
    .await;
}

/// The Owner limits the key at the moment its person raises the limit: whoever comes first, what the Owner set holds.
#[tokio::test]
async fn two_who_set_a_limit_at_once_leave_the_one_that_holds() {
    on_each_database(
        Mode::Hosted,
        |_| {},
        async |g| {
            let (owner, mia) = owner_and_mia(g).await;
            let budget = |usd: u32| Some(json!({ "max_budget_usd": usd }));
            let quota = |usd: u32| Some(json!({ "token_quota": usd }));
            for round in 0..12 {
                let (id, _) = key(g, &mia, json!({})).await;
                let (key, held) = (format!("/v1/keys/{id}"), format!("/v1/keys/{id}/limits"));
                let (theirs, hers, quota_theirs, quota_hers) = tokio::join!(
                    g.person(&owner, "PUT", &held, budget(5)),
                    g.person(&mia, "PUT", &held, budget(500)),
                    g.person(&owner, "PATCH", &key, quota(5)),
                    g.person(&mia, "PATCH", &key, quota(500)),
                );
                theirs.ok();
                quota_theirs.ok();
                for r in [hers, quota_hers] {
                    assert!(matches!(r.said(), (200, _) | (403, "limited_by_another")), "round {round}: {}", r.body);
                }
                let (limits, key) = (g.person(&mia, "GET", &held, None).await.ok(), g.person(&mia, "GET", &key, None).await.ok());
                assert_eq!((limits["max_budget_usd"].as_f64(), key["token_quota"].as_f64()), (Some(5.0), Some(5.0)), "round {round}");
            }
        },
    )
    .await;
}

/// "Which of our keys have no budget?" was answered wrongly: a key with one looked in every answer like a key without.
#[tokio::test]
async fn a_key_is_shown_with_the_limits_that_hold_it() {
    on_each_database(
        Mode::Hosted,
        |_| {},
        async |g| {
            let (owner, mia) = owner_and_mia(g).await;
            let made = g
                .person(
                    &mia,
                    "POST",
                    "/v1/keys",
                    Some(json!({ "name": "build", "scopes": "generate", "limits": { "max_budget_usd": 20, "budget_duration": "1mo" } })),
                )
                .await
                .ok();
            let free = g.person(&owner, "POST", "/v1/keys", Some(json!({ "name": "free", "scopes": "generate" }))).await.ok();
            let id = made["id"].as_str().unwrap().to_string();
            let key = format!("/v1/keys/{id}");
            let own = g.person(&mia, "GET", &format!("{key}/limits"), None).await.ok();
            assert_eq!((own["max_budget_usd"].as_f64(), own["budget_duration"].as_str()), (Some(20.0), Some("1mo")), "{own}");
            assert_eq!(made["limits"], own, "{made}");
            let known = |answer: &Value| answer.as_object().unwrap().get("limits").cloned();
            assert_eq!(known(&free), Some(Value::Null), "a key without says so: {free}");

            for (who, sees) in [(&owner, 2), (&mia, 1)] {
                let list = g.person(who, "GET", "/v1/keys", None).await.ok();
                let rows = list["data"].as_array().unwrap();
                assert_eq!(rows.len(), sees, "{list}");
                for row in rows {
                    assert_eq!(known(row), Some(if row["id"] == id { own.clone() } else { Value::Null }), "{row}");
                }
            }
            assert_eq!(g.person(&owner, "GET", &key, None).await.ok()["limits"], own);
            assert_eq!(g.person(&mia, "PATCH", &key, Some(json!({ "name": "the build server" }))).await.ok()["limits"], own);
            assert_eq!(g.person(&mia, "POST", &format!("{key}/rotate"), None).await.ok()["limits"], own);
            // The log of what was changed isn't the place for what wasn't.
            let [entry] = &g.audited(&owner, "key.update", 1).await[..] else { unreachable!() };
            assert!(!entry.to_string().contains("max_budget_usd"), "{entry}");
        },
    )
    .await;
}

/// The address of a key's webhook can hold a secret, in its path or its query. The audit log had all of it, for good, and is read
/// by who may not read the key.
#[tokio::test]
async fn the_audit_log_names_only_the_host_of_a_keys_webhook() {
    on_each_database(
        Mode::Hosted,
        |_| {},
        async |g| {
            let owner = g.sign_up("owner@example.com").await;
            let hook = |path: &str| json!(format!("https://user:SECRET@93.184.215.14/hooks/{path}?sig=SECRET"));
            let (id, _) = key(g, &owner, json!({ "webhook_url": hook("SECRET-1") })).await;
            let path = format!("/v1/keys/{id}");
            for url in [hook("SECRET-2"), Value::Null, json!("https://93.184.215.14/hooks/SECRET-3")] {
                let now = g.person(&owner, "PATCH", &path, Some(json!({ "webhook_url": url }))).await.ok();
                assert_eq!(now["webhook_url"], url, "whoever may read the key reads all of it");
            }
            let [made] = &g.audited(&owner, "key.create", 1).await[..] else { unreachable!() };
            assert_eq!(recorded(made, "after_json")["webhook_url"], "93.184.215.14", "{made}");
            let changed = g.audited(&owner, "key.update", 3).await;
            let said = |entry: &Value| {
                ["before_json", "after_json"].map(|side| recorded(entry, side)["webhook_url"].as_str().unwrap_or("none").to_string()).join(" -> ")
            };
            let mut said: Vec<String> = changed.iter().map(said).collect();
            said.sort();
            // From one address to another of the same host there would be no difference to read, so the entry says it.
            assert_eq!(said, ["93.184.215.14 -> 93.184.215.14 (another address there)", "93.184.215.14 -> none", "none -> 93.184.215.14"]);
            for audit in ["/v1/audit?per_page=100", "/v1/audit?format=csv"] {
                let all = g.send("GET", &format!("{audit}&org_id={}", owner.org), None, &[("authorization", &format!("Bearer {MASTER}"))]).await;
                assert!(all.status == 200 && !all.text.contains("SECRET") && all.text.contains("93.184.215.14"), "{audit}: {}", all.text);
            }
        },
    )
    .await;
}
