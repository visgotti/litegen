//! What the reports, the budgets and the alerts say of money where there is more to it than one request at one price: an
//! application that is deleted, several organizations at once, a budget used up to the cent, an answer from the cache, a markup.
//!
//! Each test runs over SQLite, and over a Postgres database of its own where `LITEGEN_PG_TEST_URL` is set.

use std::time::Duration;

use litegen::config::Mode;
use serde_json::{json, Value};

use crate::people::{on_each_database, Gateway, Person, Reply};

/// $0.10 an image.
const IMAGE: &str = "mock/priced-image";
/// $5.00 an image.
const DEAR: &str = "mock/expensive-image";
/// $0.25 a clip that its vendor never finishes.
const HELD: &str = "mock/held-video";

fn asks(model: &str) -> Option<Value> {
    Some(json!({ "model": model, "prompt": "a lighthouse" }))
}

/// `usd` to the cent, as nobody reads the rest of what floating point makes of it.
fn cents(usd: &Value) -> i64 {
    (usd.as_f64().unwrap_or_else(|| panic!("no amount: {usd}")) * 100.0).round() as i64
}

/// An application of `who`'s organization beside the first, with a key of its own: its id, and the key's id and secret.
async fn second_app(g: &Gateway, who: &Person) -> (String, String, String) {
    let app = g.person(who, "POST", &format!("/v1/orgs/{}/apps", who.org), Some(json!({ "name": "Second" }))).await.ok();
    let app = app["id"].as_str().unwrap().to_string();
    let key = g.in_app(who, &app, "POST", "/v1/keys", Some(json!({ "name": "second", "scopes": "generate,read" }))).await.ok();
    (app, key["id"].as_str().unwrap().to_string(), key["key"].as_str().unwrap().to_string())
}

/// The spend report `query` asks for, as `who` reads it, or the operator.
async fn report(g: &Gateway, who: Option<&Person>, query: &str) -> Value {
    let path = format!("/v1/spend/report?{query}");
    match who {
        Some(who) => g.person(who, "GET", &path, None).await,
        None => g.operator("GET", &path, None).await,
    }
    .ok()
}

/// `answer` with its amounts as people read them: a sum may be added up in another order, and end in another last digit.
fn read(mut answer: Value) -> Value {
    match &mut answer {
        Value::Number(n) if n.is_f64() => answer = json!((n.as_f64().unwrap() * 1e6).round() / 1e6),
        Value::Array(items) => items.iter_mut().for_each(|item| *item = read(item.take())),
        Value::Object(fields) => fields.values_mut().for_each(|field| *field = read(field.take())),
        _ => {}
    }
    answer
}

/// What the budget at `path` has counted.
async fn spent(g: &Gateway, who: Option<&Person>, path: &str) -> i64 {
    let limits = match who {
        Some(who) => g.person(who, "GET", path, None).await,
        None => g.operator("GET", path, None).await,
    };
    cents(&limits.ok()["spend_usd"])
}

/// Whoever bills by the reports still finds in them what an application spent that somebody has deleted since, and what a deleted
/// organization did: in every grouping that a sum knows, and as one row where it can't say whose or when. Nothing of it tells who
/// asked for what.
#[tokio::test]
async fn what_a_deleted_application_spent_stays_in_every_report() {
    on_each_database(
        Mode::Hosted,
        |_| {},
        async |g| {
            let ann = g.sign_up("ann@example.com").await;
            let (app, key, secret) = second_app(g, &ann).await;
            g.person(&ann, "POST", "/v1/images/generations", asks(IMAGE)).await.ok();
            let theirs =
                [("authorization", format!("Bearer {secret}")), ("x-litegen-end-user", "cust-1".to_string()), ("x-litegen-tags", "spring".to_string())];
            let theirs: Vec<(&str, &str)> = theirs.iter().map(|(name, value)| (*name, value.as_str())).collect();
            for model in [IMAGE, IMAGE, "mock/image-gen"] {
                g.send("POST", "/v1/images/generations", asks(model), &theirs).await.ok();
            }
            let mesh = g.send("POST", "/v1/models3d/generations", asks("mock/priced-fail-3d"), &theirs).await.ok();
            for _ in 0..100 {
                if g.send("GET", &format!("/v1/models3d/{}", mesh["id"].as_str().unwrap()), None, &theirs).await.ok()["status"] == "failed" {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }

            let of = format!("org_id={}", ann.org);
            let every = async || {
                let mut all = Vec::new();
                for by in ["day", "model", "provider", "media_type", "status", "org"] {
                    all.push(report(g, Some(&ann), &format!("group_by={by}")).await);
                    all.push(report(g, None, &format!("group_by={by}&{of}")).await);
                    all.push(report(g, None, &format!("group_by={by}")).await);
                }
                for narrowed in ["model=mock/priced-image", "provider=mock&status=failed", "from=2020-01-01&to=2099-12-31"] {
                    all.push(report(g, Some(&ann), narrowed).await);
                }
                let mut stats = g.operator("GET", &format!("/v1/stats?{of}"), None).await.ok();
                for now in ["since", "requests_per_minute", "latency_percentiles"] {
                    stats.as_object_mut().unwrap().remove(now);
                }
                all.push(stats);
                all
            };
            let before = every().await;
            assert_eq!((before[0]["total_requests"].as_u64(), cents(&before[0]["total_cost_usd"])), (Some(5), 30), "{}", before[0]);

            assert_eq!(g.person(&ann, "DELETE", &format!("/v1/apps/{app}"), None).await.status, 204);
            for (was, is) in before.into_iter().zip(every().await) {
                assert_eq!(read(was), read(is), "a deletion changes no sum");
            }
            for by in ["hour", "app", "key", "user", "end_user", "tag"] {
                let r = report(g, Some(&ann), &format!("group_by={by}")).await;
                assert_eq!((r["total_requests"].as_u64(), cents(&r["total_cost_usd"])), (Some(5), 30), "by {by}: {r}");
                let gone: Vec<&Value> = r["data"].as_array().unwrap().iter().filter(|row| row["deleted"] == true).collect();
                assert_eq!(gone.len(), 1, "one row for what was deleted, by {by}: {r}");
                assert_eq!(
                    (&gone[0]["group"], &gone[0]["name"], gone[0]["requests"].as_u64(), gone[0]["failed_requests"].as_u64(), cents(&gone[0]["cost_usd"])),
                    (&Value::Null, &Value::Null, Some(4), Some(1), 20),
                    "by {by}: {r}"
                );
                for told in [&app, &key, "cust-1", "spring", "Second"] {
                    assert!(!r.to_string().contains(told), "by {by}, it still says {told}: {r}");
                }
            }
            // Whoever asks for one application, key, end user or tag asks for what a sum doesn't say.
            for alone in [format!("app_id={app}"), format!("key_id={key}"), format!("user_id={}", ann.id), "end_user=cust-1".into(), "tag=spring".into()] {
                let r = report(g, Some(&ann), &alone).await;
                assert!(r["total_requests"].as_u64() <= Some(1) && !r.to_string().contains("deleted"), "{alone}: {r}");
            }

            assert_eq!(g.person(&ann, "DELETE", &format!("/v1/orgs/{}", ann.org), None).await.status, 204);
            let r = report(g, None, "group_by=org").await;
            let row = r["data"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["group"] == ann.org.as_str())
                .unwrap_or_else(|| panic!("the organization isn't in the report: {r}"));
            assert_eq!((&row["name"], row["requests"].as_u64(), cents(&row["cost_usd"])), (&Value::Null, Some(5), 30), "{r}");
        },
    )
    .await;
}

/// A deletion stops the jobs that run, and nobody gets anything of them. They are given back as cancelled ones are, to everybody
/// they were charged against.
#[tokio::test]
async fn a_deleted_applications_running_jobs_are_given_back() {
    on_each_database(
        Mode::Hosted,
        |_| {},
        async |g| {
            let ann = g.sign_up("ann@example.com").await;
            let (org, member, cap) = (
                format!("/v1/orgs/{}/limits", ann.org),
                format!("/v1/orgs/{}/members/{}/limits", ann.org, ann.id),
                format!("/v1/admin/orgs/{}/limits", ann.org),
            );
            for path in [&org, &member, "/v1/end-users/cust-1/limits"] {
                g.person(&ann, "PUT", path, Some(json!({ "max_budget_usd": 50 }))).await.ok();
            }
            g.operator("PUT", &cap, Some(json!({ "max_budget_usd": 50 }))).await.ok();
            let (app, _, secret) = second_app(g, &ann).await;
            let theirs = [("authorization", format!("Bearer {secret}")), ("x-litegen-end-user", "cust-1".to_string())];
            let theirs: Vec<(&str, &str)> = theirs.iter().map(|(name, value)| (*name, value.as_str())).collect();
            g.send("POST", "/v1/images/generations", asks(IMAGE), &theirs).await.ok();
            for _ in 0..2 {
                g.send("POST", "/v1/videos/generations", asks(HELD), &theirs).await.ok();
            }
            let counted =
                async || [spent(g, Some(&ann), &org).await, spent(g, Some(&ann), &member).await, spent(g, Some(&ann), "/v1/end-users/cust-1/limits").await];
            assert_eq!((counted().await, spent(g, None, &cap).await), ([60; 3], 60));

            assert_eq!(g.person(&ann, "DELETE", &format!("/v1/apps/{app}"), None).await.status, 204);
            assert_eq!(counted().await, [10; 3], "what is left is the picture's");
            // The vendor says that they never ran, and it is asked after the answer.
            let mut left = 0;
            for _ in 0..200 {
                left = spent(g, None, &cap).await;
                if left == 10 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            assert_eq!(left, 10, "and so is what the operator lets the organization use");
            let r = report(g, Some(&ann), "group_by=status").await;
            let mut ended: Vec<(&str, u64, i64)> = r["data"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| (row["group"].as_str().unwrap(), row["requests"].as_u64().unwrap(), cents(&row["cost_usd"])))
                .collect();
            ended.sort_unstable();
            assert_eq!(ended, [("cancelled", 2, 0), ("completed", 1, 10)], "{r}");
        },
    )
    .await;
}

/// A picture whose application is deleted while its vendor makes it is handed over and charged, so the reports have it.
#[tokio::test]
async fn what_ends_after_its_application_was_deleted_is_counted_as_it_was_charged() {
    on_each_database(
        Mode::Hosted,
        |_| {},
        async |g| {
            let ann = g.sign_up("ann@example.com").await;
            let org = format!("/v1/orgs/{}/limits", ann.org);
            g.person(&ann, "PUT", &org, Some(json!({ "max_budget_usd": 50 }))).await.ok();
            let (app, _, secret) = second_app(g, &ann).await;
            let slow = Some(json!({ "model": IMAGE, "prompt": "a lighthouse job_ms=700" }));
            let (picture, deleted) = tokio::join!(g.bearer(&secret, "POST", "/v1/images/generations", slow), async {
                tokio::time::sleep(Duration::from_millis(150)).await;
                g.person(&ann, "DELETE", &format!("/v1/apps/{app}"), None).await.status
            });
            assert_eq!((picture.status, deleted), (200, 204), "{}", picture.body);
            let r = report(g, Some(&ann), "group_by=status").await;
            assert_eq!((spent(g, Some(&ann), &org).await, r["total_requests"].as_u64(), cents(&r["total_cost_usd"])), (10, Some(1), 10), "{r}");
        },
    )
    .await;
}

/// Two customers may each have an end user `42`. In the operator's report over all of them they were one, whose spend was
/// everybody's; and of nine rows called "Default" nobody could say whose application each was.
#[tokio::test]
async fn a_report_over_every_organization_says_whose_each_row_is() {
    on_each_database(
        Mode::Hosted,
        |_| {},
        async |g| {
            let (ann, bob) = (g.sign_up("ann@example.com").await, g.sign_up("bob@example.com").await);
            for (who, name) in [(&ann, "Alpha"), (&bob, "Beta")] {
                g.person(who, "PATCH", &format!("/v1/orgs/{}", who.org), Some(json!({ "name": name }))).await.ok();
            }
            let ((ann_key, ann_secret), (bob_key, bob_secret)) = (g.key_of(&ann).await, g.key_of(&bob).await);
            for (secret, times) in [(&ann_secret, 3), (&bob_secret, 1)] {
                for _ in 0..times {
                    g.send("POST", "/v1/images/generations", asks(IMAGE), &[("authorization", &format!("Bearer {secret}")), ("x-litegen-end-user", "42")])
                        .await
                        .ok();
                }
            }
            for (by, ids) in
                [("end_user", ["42", "42"]), ("app", [ann.app.as_str(), &bob.app]), ("key", [ann_key.as_str(), &bob_key]), ("user", [ann.id.as_str(), &bob.id])]
            {
                let r = report(g, None, &format!("group_by={by}")).await;
                let mut rows: Vec<[&Value; 5]> =
                    r["data"].as_array().unwrap().iter().map(|row| [&row["org_name"], &row["org_id"], &row["group"], &row["requests"], &row["name"]]).collect();
                rows.sort_by_key(|row| row[0].to_string());
                assert_eq!(rows.len(), 2, "by {by}: {r}");
                let of = |n: usize| (rows[n][0].as_str(), rows[n][1].as_str(), rows[n][2].as_str(), rows[n][3].as_u64());
                assert_eq!(of(0), (Some("Alpha"), Some(ann.org.as_str()), Some(ids[0]), Some(3)), "by {by}: {r}");
                assert_eq!(of(1), (Some("Beta"), Some(bob.org.as_str()), Some(ids[1]), Some(1)), "by {by}: {r}");
                assert_eq!((r["total_requests"].as_u64(), cents(&r["total_cost_usd"])), (Some(4), 40), "{r}");
                // Whose a report of one organization is, whoever asked for it knows.
                for one in [report(g, None, &format!("group_by={by}&org_id={}", ann.org)).await, report(g, Some(&ann), &format!("group_by={by}")).await] {
                    assert!(one["data"][0].get("org_id").is_none() && one["data"][0].get("org_name").is_none(), "by {by}: {one}");
                }
            }
        },
    )
    .await;
}

/// What `hook` has been told, once there are `n` of it or two seconds are over.
async fn told(hook: &wiremock::MockServer, n: usize) -> Vec<Value> {
    for _ in 0..100 {
        if hook.received_requests().await.unwrap_or_default().len() >= n {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    let sent = hook.received_requests().await.unwrap_or_default();
    sent.iter().map(|request| serde_json::from_slice(&request.body).unwrap()).collect()
}

/// What `alerts` say to whoever reads them, in the order of the alphabet: they are sent side by side.
fn texts(alerts: &[Value]) -> Vec<String> {
    let mut texts: Vec<String> = alerts.iter().map(|alert| alert["text"].as_str().unwrap().to_string()).collect();
    texts.sort_unstable();
    texts
}

/// A receiver of the operator's alerts, which the gateway tells from now on.
async fn told_to(g: &Gateway) -> wiremock::MockServer {
    let hook = wiremock::MockServer::start().await;
    wiremock::Mock::given(wiremock::matchers::method("POST")).respond_with(wiremock::ResponseTemplate::new(200)).mount(&hook).await;
    g.operator("PUT", "/v1/admin/settings", Some(json!({ "alert_webhook_url": hook.uri() }))).await.ok();
    hook
}

/// Each request that a budget refuses has read it before the others were let in. The alert, which comes once a window, told what
/// the budget had counted by then: nothing.
#[tokio::test]
async fn an_alert_of_a_used_up_budget_says_what_was_spent_of_it() {
    on_each_database(
        Mode::SingleTenant,
        |_| {},
        async |g| {
            let hook = told_to(g).await;
            let key = g.operator("POST", "/v1/keys", Some(json!({ "name": "burst", "scopes": "generate", "limits": { "max_budget_usd": 0.75 } }))).await.ok();
            let secret = key["key"].as_str().unwrap();
            let asked: Vec<Reply> = futures::future::join_all((0..30).map(|_| g.bearer(secret, "POST", "/v1/images/generations", asks(IMAGE)))).await;
            assert_eq!(asked.iter().filter(|r| r.status == 200).count(), 7, "of $0.75, at $0.10 each");
            let alerts = told(&hook, 1).await;
            assert_eq!(alerts.len(), 1, "one a window: {alerts:?}");
            assert!(cents(&alerts[0]["spend_usd"]) > 65, "there was no room for $0.10 more: {}", alerts[0]);
            let says = alerts[0]["text"].as_str().unwrap();
            assert!(says.contains("has spent $0.7") && says.contains("of its $0.75 budget"), "{says}");
            let entries = g.operator("GET", "/v1/audit?action=budget.hard_limit_reached", None).await.ok();
            let noted: Value = serde_json::from_str(entries["data"][0]["after_json"].as_str().unwrap()).unwrap();
            assert_eq!(noted["spend_usd"], alerts[0]["spend_usd"], "and so does the audit log");
        },
    )
    .await;
}

/// What requests under way may come to counts against a budget, or they would pass it together. The alerts went by that too: they
/// said that a budget was used up when nothing was spent and all of it failed, and then, being once a window, they didn't come
/// when the money was really gone.
#[tokio::test]
async fn a_budget_that_requests_under_way_hold_is_not_used_up() {
    on_each_database(
        Mode::SingleTenant,
        |_| {},
        async |g| {
            let hook = told_to(g).await;
            let limits = json!({ "max_budget_usd": 0.35, "soft_budget_usd": 0.25 });
            let key = g.operator("POST", "/v1/keys", Some(json!({ "name": "race", "scopes": "generate", "limits": limits }))).await.ok();
            let secret = key["key"].as_str().unwrap();
            let picture = async |after: u64, prompt: &str| {
                tokio::time::sleep(Duration::from_millis(after)).await;
                g.bearer(secret, "POST", "/v1/images/generations", Some(json!({ "model": IMAGE, "prompt": prompt }))).await.status
            };
            // Two take three seconds to fail. Meanwhile one is made, and the next finds no room beside them.
            let failing = "a fox job_ms=3000 job_fails";
            let (one, two, made, refused) = tokio::join!(picture(0, failing), picture(0, failing), picture(600, "an owl"), picture(1500, "an owl"));
            assert_eq!((made, refused), (200, 402));
            assert!(one != 200 && two != 200, "{one} {two}");
            assert_eq!(told(&hook, 0).await, Vec::<Value>::new(), "$0.10 is spent of $0.35, with a threshold at $0.25");

            // There was room again for the one that was turned away, so it is no reason to alert once another has used that room.
            let dearer = g.bearer(secret, "POST", "/v1/images/generations", Some(json!({ "model": IMAGE, "prompt": "an owl", "quality": "hd" }))).await;
            assert_eq!(dearer.status, 200);
            let threshold = "litegen: the key 'race' has spent $0.30 and reached its alert threshold of $0.25. Its budget is $0.35.";
            assert_eq!(texts(&told(&hook, 1).await), [threshold]);
            assert_eq!((picture(0, "an owl").await, picture(0, "an owl").await), (402, 402));
            let refuses = "litegen: the key 'race' has spent $0.30 of its $0.35 budget; requests that cost more than is left are now refused.";
            assert_eq!(texts(&told(&hook, 2).await), [threshold, refuses]);
        },
    )
    .await;
}

/// One that is turned away while others are under way may be the last to ask in the window. The alert comes all the same, once
/// they are made and have used up what it needed.
#[tokio::test]
async fn a_budget_alerts_once_what_is_under_way_has_used_it() {
    on_each_database(
        Mode::SingleTenant,
        |_| {},
        async |g| {
            let hook = told_to(g).await;
            let key = g.operator("POST", "/v1/keys", Some(json!({ "name": "last", "scopes": "generate", "limits": { "max_budget_usd": 0.25 } }))).await.ok();
            let secret = key["key"].as_str().unwrap();
            let slow = g.bearer(secret, "POST", "/v1/images/generations", Some(json!({ "model": IMAGE, "prompt": "an owl job_ms=1500", "quality": "hd" })));
            let refused = async {
                tokio::time::sleep(Duration::from_millis(600)).await;
                let refused = g.bearer(secret, "POST", "/v1/images/generations", asks(IMAGE)).await.status;
                (refused, texts(&told(&hook, 0).await))
            };
            let (made, (refused, meanwhile)) = tokio::join!(slow, refused);
            assert_eq!((made.status, refused), (200, 402));
            assert_eq!(meanwhile, [""; 0], "nothing is spent yet");
            assert_eq!(
                texts(&told(&hook, 1).await),
                ["litegen: the key 'last' has spent $0.20 of its $0.25 budget; requests that cost more than is left are now refused."]
            );
        },
    )
    .await;
}

/// A request that costs more than the whole budget says nothing of what is left of it. Its refusal used up the one alert there is a window ("has
/// spent $0.00 of its $0.25 budget"), and nobody was told when the money was really gone.
#[tokio::test]
async fn a_request_dearer_than_the_whole_budget_is_no_reason_to_alert() {
    on_each_database(Mode::Hosted, |_| {}, async |g| {
        let hook = told_to(g).await;
        let ann = g.sign_up("ann@example.com").await;
        g.person(&ann, "PATCH", &format!("/v1/orgs/{}", ann.org), Some(json!({ "name": "Acme" }))).await.ok();
        let (cap, budget) = (format!("/v1/admin/orgs/{}/limits", ann.org), Some(json!({ "max_budget_usd": 0.25 })));
        let key = async |name: &str, limits: Value| g.person(&ann, "POST", "/v1/keys", Some(json!({ "name": name, "scopes": "generate", "limits": limits }))).await.ok()["key"].as_str().unwrap().to_string();
        // The budget of a key, and what the operator lets an organization use.
        let of_the_key = "litegen: the key 'dear' of the organization 'Acme' has spent $0.20 of its $0.25 budget; requests that cost more than is left are now refused.";
        let of_the_org = "litegen: the organization 'Acme' has used $0.20 of the $0.25 it may use of the gateway's vendor keys; requests that cost more than is left are now refused.";
        let mut told_so_far: Vec<String> = Vec::new();
        for (secret, capped, says, kind) in [(key("dear", budget.clone().unwrap()).await, false, of_the_key, "key"), (key("free", json!({})).await, true, of_the_org, "org_cap")] {
            if capped {
                g.operator("PUT", &cap, budget.clone()).await.ok();
            }
            let ask = async |model: &str| g.bearer(&secret, "POST", "/v1/images/generations", asks(model)).await;
            let refused = ask(DEAR).await;
            assert!(refused.said() == (402, "budget_exceeded") && refused.message().contains("needs $5.00") && refused.message().contains("$0.25 left"), "{}", refused.body);
            assert_eq!(texts(&told(&hook, 0).await), told_so_far, "nothing is spent");
            assert_eq!((ask(IMAGE).await.status, ask(DEAR).await.status, ask(IMAGE).await.status, ask(DEAR).await.status), (200, 402, 200, 402));
            assert_eq!(texts(&told(&hook, 0).await), told_so_far, "$0.05 is left, for whoever asks for that much");
            assert_eq!(ask(IMAGE).await.status, 402);
            told_so_far.push(says.to_string());
            told_so_far.sort_unstable();
            assert_eq!(texts(&told(&hook, told_so_far.len()).await), told_so_far);
            let entries = g.operator("GET", &format!("/v1/audit?action=budget.hard_limit_reached&org_id={}", ann.org), None).await.ok();
            let of_it: Vec<i64> = entries["data"].as_array().unwrap().iter().filter(|e| e["target_type"] == format!("{kind}_limits")).map(|e| cents(&crate::people::recorded(e, "after_json")["spend_usd"])).collect();
            assert_eq!(of_it, [20], "{entries}");
        }
    })
    .await;
}

/// A budget of $0 lets nothing be spent, and is never used up. Each window had an alert that it was ("has spent $0.00 of its $0.00 budget").
#[tokio::test]
async fn there_is_no_reaching_a_budget_of_nothing() {
    on_each_database(
        Mode::SingleTenant,
        |_| {},
        async |g| {
            let hook = told_to(g).await;
            let key = g.operator("POST", "/v1/keys", Some(json!({ "name": "none", "scopes": "generate", "limits": { "max_budget_usd": 0 } }))).await.ok();
            let secret = key["key"].as_str().unwrap();
            for _ in 0..2 {
                let refused = g.bearer(secret, "POST", "/v1/images/generations", asks(IMAGE)).await;
                assert_eq!((refused.said(), refused.message()), ((402, "budget_exceeded"), "the API key's budget of $0.00 is used up"));
            }
            assert_eq!(g.bearer(secret, "POST", "/v1/images/generations", asks("mock/image-gen")).await.status, 200, "what costs nothing is made");
            assert_eq!(texts(&told(&hook, 0).await), [""; 0]);
            assert_eq!(g.operator("GET", "/v1/audit?action=budget.hard_limit_reached", None).await.ok()["total"], 0);
        },
    )
    .await;
}

/// Ten times $0.10 is a little less than $1 in floating point. The holds allow for it, and what is said of a budget has to as well:
/// it alerted only at the eleventh, whose refusal said that $0.00 was left.
#[tokio::test]
async fn a_budget_used_up_to_the_cent_is_used_up() {
    on_each_database(
        Mode::SingleTenant,
        |_| {},
        async |g| {
            let hook = told_to(g).await;
            let mut secrets = Vec::new();
            for (name, made) in [
                ("soft", json!({ "limits": { "max_budget_usd": 5, "soft_budget_usd": 1 } })),
                ("hard", json!({ "limits": { "max_budget_usd": 1 } })),
                ("quota", json!({ "token_quota": 1 })),
            ] {
                let mut body = json!({ "name": name, "scopes": "generate" });
                body.as_object_mut().unwrap().extend(made.as_object().unwrap().clone());
                secrets.push(g.operator("POST", "/v1/keys", Some(body)).await.ok()["key"].as_str().unwrap().to_string());
            }
            for secret in &secrets {
                for n in 0..10 {
                    assert_eq!(g.bearer(secret, "POST", "/v1/images/generations", asks(IMAGE)).await.status, 200, "the {n}th of ten");
                }
            }
            assert_eq!(
                texts(&told(&hook, 2).await),
                [
                    "litegen: the key 'hard' has spent $1.00 of its $1.00 budget; its requests are now refused.",
                    "litegen: the key 'soft' has spent $1.00 and reached its alert threshold of $1.00. Its budget is $5.00."
                ]
            );
            for (secret, why) in [
                (&secrets[1], "the API key's budget of $1.00 is used up"),
                (
                    &secrets[2],
                    "the API key's quota of $1.00 is used up. A quota is for the key's whole life and doesn't start again: for so much a month, set a budget",
                ),
            ] {
                let refused = g.bearer(secret, "POST", "/v1/images/generations", asks(IMAGE)).await;
                assert_eq!((refused.status, refused.message()), (402, why));
            }
            assert_eq!(told(&hook, 3).await.len(), 2, "and it was told of already");
        },
    )
    .await;
}

/// Every sign-up's first application is called "Default", and keys are called "production". Whoever runs a hosted gateway reads
/// whose they are.
#[tokio::test]
async fn an_alert_of_a_hosted_gateway_says_whose_budget_it_is() {
    on_each_database(
        Mode::Hosted,
        |_| {},
        async |g| {
            let hook = told_to(g).await;
            let ann = g.sign_up("ann@example.com").await;
            g.person(&ann, "PATCH", &format!("/v1/orgs/{}", ann.org), Some(json!({ "name": "Acme" }))).await.ok();
            let (key, secret) = g.key_of(&ann).await;
            for path in [
                format!("/v1/keys/{key}/limits"),
                format!("/v1/apps/{}/limits", ann.app),
                format!("/v1/orgs/{}/members/{}/limits", ann.org, ann.id),
                "/v1/end-users/42/limits".into(),
                format!("/v1/orgs/{}/limits", ann.org),
            ] {
                g.person(&ann, "PUT", &path, Some(json!({ "max_budget_usd": 0.1 }))).await.ok();
            }
            g.send("POST", "/v1/images/generations", asks(IMAGE), &[("authorization", &format!("Bearer {secret}")), ("x-litegen-end-user", "42")]).await.ok();
            let mut who: Vec<String> =
                told(&hook, 5).await.iter().map(|alert| alert["content"].as_str().unwrap().split(" has spent ").next().unwrap().to_string()).collect();
            who.sort_unstable();
            assert_eq!(
                who,
                [
                    "litegen: the application 'Default' of the organization 'Acme'",
                    "litegen: the end user '42' of the organization 'Acme'",
                    "litegen: the key 'k' of the organization 'Acme'",
                    "litegen: the member 'ann@example.com' of the organization 'Acme'",
                    "litegen: the organization 'Acme'",
                ]
            );
        },
    )
    .await;
}

/// A hit that is free asks for nothing, so a budget with nothing left refuses none. What isn't in the cache costs, and is refused
/// as ever before a vendor is asked.
#[tokio::test]
async fn a_free_answer_from_the_cache_needs_no_budget() {
    on_each_database(
        Mode::Hosted,
        |_| {},
        async |g| {
            g.operator("PUT", "/v1/admin/settings", Some(json!({ "cache_enabled": true, "cache_charge_hits": false }))).await.ok();
            let ann = g.sign_up("ann@example.com").await;
            let cap = format!("/v1/admin/orgs/{}/limits", ann.org);
            for (what, key, org) in [
                ("a little left of its quota", json!({ "token_quota": 0.15 }), None),
                ("nothing left of its quota", json!({ "token_quota": 0.1 }), None),
                ("a little left of its budget", json!({ "limits": { "max_budget_usd": 0.15 } }), None),
                ("nothing left of its budget", json!({ "limits": { "max_budget_usd": 0.1 } }), None),
                ("nothing left of the operator's", json!({}), Some(0.1)),
            ] {
                g.operator("PUT", &cap, Some(json!({ "max_budget_usd": org }))).await.ok();
                g.operator("POST", &format!("{cap}/reset"), None).await.ok();
                let mut body = json!({ "name": what, "scopes": "generate,read" });
                body.as_object_mut().unwrap().extend(key.as_object().unwrap().clone());
                let secret = g.person(&ann, "POST", "/v1/keys", Some(body)).await.ok()["key"].as_str().unwrap().to_string();
                let ask = async |prompt: &str| {
                    g.bearer(&secret, "POST", "/v1/images/generations", Some(json!({ "model": IMAGE, "prompt": format!("{prompt}, for a key with {what}") })))
                        .await
                };
                let says = |r: &Reply| r.headers.get("x-litegen-cache").map(|v| v.to_str().unwrap().to_string());

                let first = ask("a fox").await;
                assert_eq!((first.status, says(&first).as_deref()), (200, Some("miss")), "{what}: {}", first.body);
                let again = ask("a fox").await;
                assert_eq!((again.status, says(&again).as_deref()), (200, Some("hit")), "{what}: {}", again.body);
                assert_eq!((&again.body["id"], cents(&again.body["usage"]["cost_usd"])), (&first.body["id"], 0), "{what}");
                let another = ask("an owl").await;
                assert_eq!(another.status, 402, "{what}: {}", another.body);
                let made = report(g, Some(&ann), &format!("group_by=status&key_id={}", key_id(g, &secret).await)).await;
                assert_eq!((made["total_requests"].as_u64(), cents(&made["total_cost_usd"])), (Some(2), 10), "{what}: {made}");
            }
            // A hit that is charged needs what it costs.
            g.operator("PUT", "/v1/admin/settings", Some(json!({ "cache_enabled": true }))).await.ok();
            g.operator("PUT", &cap, Some(json!({ "max_budget_usd": null }))).await.ok();
            let secret = g.person(&ann, "POST", "/v1/keys", Some(json!({ "name": "charged", "scopes": "generate", "token_quota": 0.15 }))).await.ok()["key"]
                .as_str()
                .unwrap()
                .to_string();
            for status in [200, 402] {
                assert_eq!(g.bearer(&secret, "POST", "/v1/images/generations", asks(IMAGE)).await.status, status);
            }
        },
    )
    .await;
}

/// The id of the key whose secret this is.
async fn key_id(g: &Gateway, secret: &str) -> String {
    g.bearer(secret, "GET", "/v1/auth/key", None).await.ok()["id"].as_str().unwrap().to_string()
}

/// With a markup set, every price a model is listed with is less than what is charged, so the list says what comes on top, and how
/// the two make the quote.
#[tokio::test]
async fn a_listed_price_says_what_the_gateway_adds() {
    on_each_database(
        Mode::SingleTenant,
        |_| {},
        async |g| {
            let listed = async || g.operator("GET", "/v1/models?media_type=video&provider=mock", None).await.ok();
            let of = |list: &Value| list["data"].as_array().unwrap().iter().find(|m| m["id"] == "mock/priced-video").unwrap()["pricing"].clone();
            let plain = listed().await;
            assert!(of(&plain).get("markup_percent").is_none(), "nothing is added: {}", of(&plain));

            g.operator("PUT", "/v1/admin/settings", Some(json!({ "cost_markup_percent": 20 }))).await.ok();
            let marked = listed().await;
            let one = g.operator("GET", "/v1/models/mock/priced-video", None).await.ok();
            for pricing in [&of(&marked), &one["pricing"]] {
                assert_eq!(
                    (pricing["markup_percent"].as_f64(), &pricing["base_cost_usd"]),
                    (Some(20.0), &of(&plain)["base_cost_usd"]),
                    "beside the vendor's price: {pricing}"
                );
            }
            assert_ne!(marked["catalog_version"], plain["catalog_version"], "whoever kept the list by its version asks again");
            let quote = g.operator("POST", "/v1/videos/cost", asks("mock/priced-video")).await.ok();
            let listed = of(&marked);
            assert_eq!(
                cents(&quote["total_cost_usd"]),
                (listed["base_cost_usd"].as_f64().unwrap() * (100.0 + listed["markup_percent"].as_f64().unwrap())).round() as i64
            );
        },
    )
    .await;
}
