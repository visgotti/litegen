//! [`ManagementStore`] contract tests, run against every backend: SQLite
//! always, Postgres when `LITEGEN_PG_TEST_URL` is set (like `db::postgres_tests`).
//! Ids are unique per run so a shared Postgres database can be reused.

use chrono::{Duration, Utc};
use uuid::Uuid;

use super::budget::DefaultBudget;
use super::store::BudgetKind;
use super::types::*;
use crate::db::{DatabaseStore, LoggedRequest};

fn uid(prefix: &str) -> String {
    format!("{prefix}-{}", Uuid::new_v4().simple())
}

fn limits(t: EntityType, id: &str, org: &str) -> EntityLimits {
    let now = Utc::now();
    EntityLimits {
        entity_type: t,
        entity_id: id.to_string(),
        org_id: Some(org.to_string()),
        max_budget_usd: Some(10.0),
        soft_budget_usd: Some(8.0),
        budget_duration: Some("1d".into()),
        spend_usd: 0.0,
        budget_reset_at: Some(now + Duration::days(1)),
        budget_day: None,
        soft_budget_alerted_at: None,
        hard_budget_alerted_at: None,
        allowed_models: Some(vec!["mock/image-gen".into()]),
        max_parallel_requests: Some(3),
        rpm_limit: Some(60),
        metadata: Some((&serde_json::json!({ "team": "a" })).into()),
        follows_default: false,
        created_at: now,
        updated_at: now,
        entity_name: None,
        left_out: Vec::new(),
    }
}

async fn seed_org(db: &dyn DatabaseStore) -> String {
    let now = Utc::now();
    let id = uid("org");
    db.create_organization(&crate::types::Organization {
        id: id.clone(),
        name: "Store Test".into(),
        slug: id.clone(),
        plan: "free".into(),
        status: "active".into(),
        created_at: now,
        updated_at: now,
    })
    .await
    .unwrap();
    id
}

async fn limits_contract(db: &dyn DatabaseStore) {
    let store = db.management().expect("backend has a management store");
    let org = seed_org(db).await;
    let key = uid("key");
    let row = limits(EntityType::Key, &key, &org);

    assert!(store.get_limits(EntityType::Key, &key).await.unwrap().is_none());
    assert!(store.insert_limits(&row).await.unwrap());
    assert!(!store.insert_limits(&EntityLimits { max_budget_usd: Some(1.0), ..row.clone() }).await.unwrap(), "a row that is there stays");
    let got = store.get_limits(EntityType::Key, &key).await.unwrap().unwrap();
    assert_eq!(got.allowed_models, row.allowed_models);
    assert_eq!(got.metadata, row.metadata);
    assert_eq!((got.max_parallel_requests, got.rpm_limit), (Some(3), Some(60)));
    assert_eq!(got.budget_duration.as_deref(), Some("1d"));
    assert!((got.budget_reset_at.unwrap() - row.budget_reset_at.unwrap()).num_seconds().abs() < 1);

    // Reservation honours the cap atomically.
    assert!(store.reserve_limits_spend(EntityType::Key, &key, 6.0).await.unwrap());
    assert!(!store.reserve_limits_spend(EntityType::Key, &key, 6.0).await.unwrap(), "would pass max_budget_usd");
    assert!(store.reserve_limits_spend(EntityType::Key, &key, 4.0).await.unwrap(), "exactly at the cap is allowed");
    assert!(!store.reserve_limits_spend(EntityType::Key, &uid("nope"), 1.0).await.unwrap(), "missing row");
    assert_eq!(store.charge_limits_spend(EntityType::Key, &key, -2.5).await.unwrap(), Some(7.5));
    assert_eq!(store.charge_limits_spend(EntityType::Key, &uid("nope"), 1.0).await.unwrap(), None);
    // A refund for a job charged in an earlier window, after the reset, never
    // leaves the new window below zero — credit the cap would then grant.
    assert_eq!(store.charge_limits_spend(EntityType::Key, &key, -20.0).await.unwrap(), Some(0.0));
    assert_eq!(store.charge_limits_spend(EntityType::Key, &key, 7.5).await.unwrap(), Some(7.5));

    // Each alert is recorded once per window.
    let now = Utc::now();
    for budget in [BudgetKind::Soft, BudgetKind::Hard] {
        assert!(store.mark_budget_alerted(EntityType::Key, &key, budget, now).await.unwrap(), "{budget:?}");
        assert!(!store.mark_budget_alerted(EntityType::Key, &key, budget, now).await.unwrap(), "{budget:?}");
    }

    // Window roll is conditional on the expected reset time.
    let current = store.get_limits(EntityType::Key, &key).await.unwrap().unwrap();
    let next = Some(now + Duration::days(2));
    assert!(!store.roll_limits_window(EntityType::Key, &key, Some(now - Duration::days(9)), next, None).await.unwrap());
    assert!(store.roll_limits_window(EntityType::Key, &key, current.budget_reset_at, next, Some(31)).await.unwrap());
    let rolled = store.get_limits(EntityType::Key, &key).await.unwrap().unwrap();
    assert_eq!(rolled.spend_usd, 0.0);
    assert_eq!((rolled.soft_budget_alerted_at, rolled.hard_budget_alerted_at), (None, None));
    assert_eq!(rolled.budget_day, Some(31), "the day that the window goes by is kept with its end");
    assert!(!store.roll_limits_window(EntityType::Key, &key, current.budget_reset_at, next, Some(31)).await.unwrap(), "second roller loses");

    // A lifetime budget (NULL reset time) still rolls NULL-safely.
    let life = uid("app");
    let mut lifetime = limits(EntityType::App, &life, &org);
    lifetime.budget_duration = None;
    lifetime.budget_reset_at = None;
    store.insert_limits(&lifetime).await.unwrap();
    assert!(store.roll_limits_window(EntityType::App, &life, None, None, None).await.unwrap());

    // Unlimited rows still track spend.
    let open = uid("member");
    let mut uncapped = limits(EntityType::Member, &open, &org);
    uncapped.max_budget_usd = None;
    store.insert_limits(&uncapped).await.unwrap();
    assert!(store.reserve_limits_spend(EntityType::Member, &open, 1_000.0).await.unwrap());

    // Listing, by org and type, a page at a time.
    let (all, total) = store.list_limits(Some(&org), None, &[], 1, 50).await.unwrap();
    assert_eq!((all.len(), total), (3, 3));
    let (apps, total) = store.list_limits(Some(&org), Some(EntityType::App), &[], 1, 50).await.unwrap();
    assert_eq!((apps.len(), total), (1, 1));
    let mut paged = Vec::new();
    for page in 1..=3 {
        let (rows, total) = store.list_limits(Some(&org), None, &[], page, 1).await.unwrap();
        assert_eq!((rows.len(), total), (1, 3));
        paged.extend(rows);
    }
    let ids = |rows: &[EntityLimits]| rows.iter().map(|l| l.entity_id.clone()).collect::<Vec<_>>();
    assert_eq!(ids(&paged), ids(&all), "the pages are the list");
    assert!(store.list_limits(None, None, &[], 1, 1).await.unwrap().1 >= 3);
    let mut named = ids(&store.limits_of(EntityType::Key, &[key.clone(), uid("nope")]).await.unwrap());
    named.extend(ids(&store.limits_of(EntityType::Key, &[]).await.unwrap()));
    assert_eq!(named, std::slice::from_ref(&key));

    // A save writes the configuration, and leaves what is counted alone.
    let at = Utc::now();
    store.charge_limits_spend(EntityType::Key, &key, 7.5).await.unwrap();
    for budget in [BudgetKind::Soft, BudgetKind::Hard] {
        store.mark_budget_alerted(EntityType::Key, &key, budget, at).await.unwrap();
    }
    let before = store.get_limits(EntityType::Key, &key).await.unwrap().unwrap();
    let asked = |max, soft, duration: Option<&str>| LimitsInput {
        max_budget_usd: Some(max),
        soft_budget_usd: soft,
        budget_duration: duration.map(str::to_string),
        ..Default::default()
    };
    let later = at + Duration::days(3);
    let kept = store.save_limits(EntityType::Key, &key, Some(&org), &asked(Some(9.0), Some(7.0), Some("1d")), Some(later), at, None).await.unwrap();
    assert_eq!((kept.spend_usd, kept.budget_reset_at), (7.5, before.budget_reset_at), "the same window goes on");
    assert_eq!((kept.max_budget_usd, kept.soft_budget_usd, kept.allowed_models.clone(), kept.rpm_limit), (Some(9.0), Some(7.0), None, None));
    assert!(kept.soft_budget_alerted_at.is_some() && kept.hard_budget_alerted_at.is_some(), "neither budget was raised: {kept:?}");
    assert_eq!(kept, store.get_limits(EntityType::Key, &key).await.unwrap().unwrap(), "it answers the row");
    let raised = store.save_limits(EntityType::Key, &key, Some(&org), &asked(Some(20.0), Some(8.0), Some("1d")), Some(later), at, None).await.unwrap();
    assert_eq!((raised.soft_budget_alerted_at, raised.hard_budget_alerted_at), (None, None), "higher budgets alert again");
    let fresh = store.save_limits(EntityType::Key, &key, Some(&org), &asked(Some(20.0), None, Some("1w")), Some(later), at, None).await.unwrap();
    assert_eq!(fresh.spend_usd, 0.0, "a new window starts with nothing spent");
    assert!((fresh.budget_reset_at.unwrap() - later).num_seconds().abs() < 1);
    let new = uid("key");
    let made = store.save_limits(EntityType::Key, &new, Some(&org), &asked(None, None, None), None, at, None).await.unwrap();
    assert_eq!((made.spend_usd, made.budget_reset_at, made.max_budget_usd), (0.0, None, None), "a row is made where there is none");

    // A reset is one statement too, for the duration it was worked out from.
    store.charge_limits_spend(EntityType::Key, &key, 2.0).await.unwrap();
    assert!(store.restart_limits(EntityType::Key, &key, Some("1d"), Some(later), at, None).await.unwrap().is_none(), "its duration is 1w now");
    let reset = store.restart_limits(EntityType::Key, &key, Some("1w"), Some(later), at, None).await.unwrap().unwrap();
    assert_eq!((reset.spend_usd, reset.max_budget_usd), (0.0, Some(20.0)));
    assert!(store.restart_limits(EntityType::Key, &uid("nope"), None, None, at, None).await.unwrap().is_none());

    assert!(store.delete_limits(EntityType::Key, &key, None).await.unwrap());
    assert!(!store.delete_limits(EntityType::Key, &key, None).await.unwrap());
}

/// Whoever has no limits of its own follows the gateway's default: one
/// statement makes its row or changes the budget on it, and what the row
/// counts stays.
async fn default_contract(db: &dyn DatabaseStore) {
    let store = db.management().unwrap();
    let org = seed_org(db).await;
    let t = EntityType::OrgCap;
    let at = Utc::now();
    let ends = |days| Some(at + Duration::days(days));
    let default = |max_usd, duration: Option<&str>| DefaultBudget { max_usd, duration: duration.map(str::to_string) };
    let about = |a: Option<chrono::DateTime<Utc>>, b: Option<chrono::DateTime<Utc>>| (a.unwrap() - b.unwrap()).num_seconds().abs() < 1;

    let made = store.follow_default(t, &org, &org, &default(5.0, Some("30d")), ends(30), at).await.unwrap().expect("a row for whoever has none");
    assert_eq!(
        (made.entity_id.as_str(), made.org_id.as_deref(), made.max_budget_usd, made.spend_usd, made.follows_default),
        (org.as_str(), Some(org.as_str()), Some(5.0), 0.0, true)
    );
    assert!(made.budget_duration.as_deref() == Some("30d") && about(made.budget_reset_at, ends(30)), "{made:?}");
    store.charge_limits_spend(t, &org, 4.0).await.unwrap();
    store.mark_budget_alerted(t, &org, BudgetKind::Hard, at).await.unwrap();
    let lowered = store.follow_default(t, &org, &org, &default(3.0, Some("30d")), ends(40), at).await.unwrap().unwrap();
    assert_eq!(
        (lowered.max_budget_usd, lowered.spend_usd, lowered.budget_reset_at, lowered.hard_budget_alerted_at.is_some()),
        (Some(3.0), 4.0, made.budget_reset_at, true),
        "the same window goes on"
    );
    let raised = store.follow_default(t, &org, &org, &default(9.0, Some("30d")), ends(40), at).await.unwrap().unwrap();
    assert_eq!((raised.max_budget_usd, raised.spend_usd, raised.hard_budget_alerted_at), (Some(9.0), 4.0, None), "raised, it can be reached again");
    let shorter = store.follow_default(t, &org, &org, &default(9.0, Some("1d")), ends(1), at).await.unwrap().unwrap();
    assert!(shorter.spend_usd == 4.0 && about(shorter.budget_reset_at, ends(1)), "another window, and what is spent stays spent: {shorter:?}");
    let for_good = store.follow_default(t, &org, &org, &default(9.0, None), None, at).await.unwrap().unwrap();
    assert_eq!((for_good.spend_usd, for_good.budget_duration, for_good.budget_reset_at), (4.0, None, None));

    // With no default of its kind, it holds nobody and is listed nowhere.
    let listed = async |without: &[EntityType]| store.list_limits(Some(&org), None, without, 1, 50).await.unwrap();
    assert_eq!((listed(&[]).await.1, listed(&[EntityType::EndUser]).await.1), (1, 1));
    let (rows, total) = listed(&[EntityType::EndUser, t]).await;
    assert_eq!((rows.len(), total), (0, 0));

    // Limits somebody sets end it, and are nobody's to change by default.
    let own = store.save_limits(t, &org, Some(&org), &LimitsInput { max_budget_usd: Some(Some(50.0)), ..Default::default() }, None, at, None).await.unwrap();
    assert_eq!((own.max_budget_usd, own.spend_usd, own.follows_default), (Some(50.0), 4.0, false));
    assert!(store.follow_default(t, &org, &org, &default(1.0, None), None, at).await.unwrap().is_none());
    assert_eq!(store.get_limits(t, &org).await.unwrap().unwrap(), own);
    assert_eq!(listed(&[t]).await.1, 1, "its own are listed, default or not");

    // Nobody follows in an org that is gone.
    assert!(store.follow_default(t, "nowhere", "nowhere", &default(1.0, None), None, at).await.unwrap().is_none());
    assert!(store.get_limits(t, "nowhere").await.unwrap().is_none());
    // Two first requests at once make one row.
    let ann = end_user_entity_id(&org, "ann");
    let five = default(5.0, None);
    let first = || store.follow_default(EntityType::EndUser, &ann, &org, &five, None, at);
    let (a, b) = tokio::join!(first(), first());
    assert_eq!((a.unwrap().unwrap().entity_id, b.unwrap().unwrap().entity_id), (ann.clone(), ann));
    assert_eq!(listed(&[]).await.1, 2);

    // The gateway's organizations, a page at a time, newest first.
    let newer = seed_org(db).await;
    let (first, total) = store.list_organizations(None, None, 1, 500).await.unwrap();
    let place = |id: &str| first.iter().position(|(listed, _)| listed == id).expect("a new organization is on the first page");
    assert!(place(&newer) < place(&org) && total >= 2, "newest first");
    assert_eq!(first[place(&org)].1.row, "Store Test");
    // It counts them all, and not the page. More can't be said on a Postgres where other tests delete theirs meanwhile.
    let (one, all) = store.list_organizations(None, None, 1, 1).await.unwrap();
    assert!(one.len() == 1 && all >= 2, "{one:?} of {all}");
}

/// A job gives its price back to everyone its submit charged, and to what the
/// gateway's operator lets its org use on its vendor's word alone. A server of
/// the version before knew no `org_cap` and wrote the list alone.
async fn refund_contract(db: &dyn DatabaseStore) {
    use crate::db::{JobEnd, JobStart, NewJob};
    use crate::providers::Failure;
    let store = db.management().unwrap();
    let org = seed_org(db).await;
    for t in [EntityType::Org, EntityType::OrgCap] {
        store.insert_limits(&EntityLimits { spend_usd: 5.0, ..limits(t, &org, &org) }).await.unwrap();
    }
    let left_after = async |billing: serde_json::Value, failure: Failure| {
        let id = uid("job");
        let metadata = serde_json::json!({ "billing": billing });
        let job = NewJob {
            id: &id,
            attributed: &Attribution::default(),
            model: "mock/v",
            provider: "mock",
            media_type: "video",
            provider_job_id: Some("j"),
            cost_usd: 2.0,
            org_id: Some(&org),
            app_id: None,
            metadata: &metadata,
            start: JobStart::Submitted { latency_ms: 1, metadata: None },
        };
        db.record_job(&job).await.unwrap();
        let failed = JobEnd {
            status: crate::types::GenerationStatus::Failed,
            progress: None,
            result_url: None,
            failure: Some(&failure),
            metadata: None,
            yields_to: None,
        };
        db.end_job(&id, &failed).await.unwrap();
        (
            store.get_limits(EntityType::Org, &org).await.unwrap().unwrap().spend_usd,
            store.get_limits(EntityType::OrgCap, &org).await.unwrap().unwrap().spend_usd,
        )
    };
    let of_org = serde_json::json!([{ "entity_type": "org", "entity_id": org }]);
    assert_eq!(left_after(serde_json::json!({ "limits": of_org, "org_cap": org }), Failure::by_vendor("no")).await, (3.0, 3.0));
    assert_eq!(left_after(serde_json::json!({ "limits": of_org }), Failure::by_vendor("no")).await, (1.0, 3.0), "as the version before recorded it");
    assert_eq!(
        left_after(serde_json::json!({ "limits": of_org, "org_cap": org }), "no".into()).await,
        (0.0, 3.0),
        "its vendor may bill the gateway for it; and nothing falls below 0"
    );
}

async fn end_user_contract(db: &dyn DatabaseStore) {
    let store = db.management().unwrap();
    let org = seed_org(db).await;
    let now = Utc::now();
    store.touch_end_user(&org, "u1", now).await.unwrap();
    let u = store.get_end_user(&org, "u1").await.unwrap().unwrap();
    assert!(!u.blocked);
    assert!(u.last_seen_at.is_some());

    let change = |alias: Option<&str>, metadata: Option<serde_json::Value>| UpdateEndUserRequest {
        alias: alias.map(|a| Some(a.to_string())),
        blocked: None,
        metadata: metadata.map(Some),
    };
    let edited = store.update_end_user(&org, "u1", &change(Some("Alias"), Some(serde_json::json!({ "tier": 2 }))), now).await.unwrap().unwrap();
    assert!(store.set_end_user_blocked(&org, "u1", true, now).await.unwrap().blocked);
    // Only what a change names changes; an empty alias takes the alias away.
    let named = store.update_end_user(&org, "u1", &change(None, None), now).await.unwrap().unwrap();
    assert_eq!((named.alias.as_deref(), named.blocked), (Some("Alias"), true));
    assert_eq!(store.update_end_user(&org, "u1", &change(Some(""), None), now).await.unwrap().unwrap().alias, None);
    store.update_end_user(&org, "u1", &change(Some("Alias"), None), now).await.unwrap();
    let cleared = UpdateEndUserRequest { alias: Some(None), blocked: None, metadata: Some(None) };
    let cleared = store.update_end_user(&org, "u1", &cleared, now).await.unwrap().unwrap();
    assert_eq!((cleared.alias, cleared.metadata, cleared.blocked), (None, None, true), "null clears");
    store.update_end_user(&org, "u1", &change(Some("Alias"), Some(serde_json::json!({ "tier": 2 }))), now).await.unwrap();
    assert!(store.update_end_user(&org, "nobody", &change(None, None), now).await.unwrap().is_none());
    assert!(!store.insert_end_user(&EndUser { blocked: false, ..edited.clone() }).await.unwrap(), "one that is there stays");
    // A later touch only bumps last_seen_at.
    store.touch_end_user(&org, "u1", now + Duration::minutes(5)).await.unwrap();
    let got = store.get_end_user(&org, "u1").await.unwrap().unwrap();
    assert_eq!((got.alias.as_deref(), got.blocked), (Some("Alias"), true));
    assert_eq!(got.metadata, edited.metadata);
    assert!(got.last_seen_at.unwrap() > u.last_seen_at.unwrap());

    store.touch_end_user(&org, "u0", now).await.unwrap();
    assert!(store.set_end_user_blocked(&org, "u2", true, now + Duration::minutes(9)).await.unwrap().blocked, "one never seen is registered");
    let mut ids = Vec::new();
    for page in 1..=2 {
        let (users, total) = store.list_end_users(&org, page, 2).await.unwrap();
        assert_eq!(total, 3);
        ids.extend(users.into_iter().map(|u| u.id));
    }
    assert_eq!(ids, ["u2", "u0", "u1"], "newest first, then by id");
    assert!(store.get_end_user(&seed_org(db).await, "u1").await.unwrap().is_none(), "scoped per org");
    assert!(store.delete_end_user(&org, "u1").await.unwrap());
    assert!(!store.delete_end_user(&org, "u1").await.unwrap());
}

async fn spend_contract(db: &dyn DatabaseStore) {
    let store = db.management().unwrap();
    let org = seed_org(db).await;
    let rows = [
        ("k1", Some("eu-a"), "mock/a", "completed", 1.0, vec!["x", "y"]),
        ("k1", Some("eu-b"), "mock/a", "completed", 2.0, vec!["y"]),
        ("k2", None, "mock/b", "failed", 0.0, vec![]),
    ];
    let mut ids = Vec::new();
    for (key, eu, model, status, cost, tags) in rows {
        let id = uid("req");
        let whose = Attribution {
            key_id: Some(key.into()),
            user_id: Some("user-1".into()),
            end_user: eu.map(str::to_string),
            tags: tags.into_iter().map(str::to_string).collect(),
        };
        let request = LoggedRequest {
            id: &id,
            model,
            provider: "mock",
            status,
            media_type: "image",
            cost_usd: cost,
            latency_ms: 10,
            org_id: Some(&org),
            attributed: Some(&whose),
            ..Default::default()
        };
        db.log(&request).await.unwrap();
        ids.push(id);
    }

    let f = SpendFilter { org_id: Some(org.clone()), ..Default::default() };
    let (by_key, _) = store.spend_report(&f, SpendGroupBy::Key).await.unwrap();
    assert_eq!(by_key[0], SpendReportRow { group: Some("k1".into()), name: None, requests: 2, failed_requests: 0, cost_usd: 3.0, ..Default::default() });
    assert_eq!(by_key[1], SpendReportRow { group: Some("k2".into()), name: None, requests: 1, failed_requests: 1, cost_usd: 0.0, ..Default::default() });
    let (by_tag, _) = store.spend_report(&f, SpendGroupBy::Tag).await.unwrap();
    assert_eq!(by_tag[0], SpendReportRow { group: Some("y".into()), name: None, requests: 2, failed_requests: 0, cost_usd: 3.0, ..Default::default() });
    let (by_day, _) = store.spend_report(&f, SpendGroupBy::Day).await.unwrap();
    assert_eq!(by_day.len(), 1);
    assert_eq!(by_day[0].group.as_deref(), Some(Utc::now().format("%Y-%m-%d").to_string().as_str()));
    let (by_hour, cut) = store.spend_report(&f, SpendGroupBy::Hour).await.unwrap();
    assert_eq!((by_hour.iter().map(|r| r.requests).sum::<u64>(), cut), (3, false));
    let hour = by_hour[0].group.clone().unwrap();
    assert!((Utc::now() - hour.parse::<chrono::DateTime<Utc>>().unwrap()).num_minutes() < 121 && hour.ends_with(":00:00Z"), "{hour}");
    assert_eq!(store.spend_totals(&f).await.unwrap(), (3, 3.0));
    assert_eq!(store.spend_totals(&SpendFilter { tag: Some("nope".into()), ..f.clone() }).await.unwrap(), (0, 0.0));
    let (eu, _) = store.spend_report(&SpendFilter { end_user: Some("eu-b".into()), ..f.clone() }, SpendGroupBy::Model).await.unwrap();
    assert_eq!(eu, vec![SpendReportRow { group: Some("mock/a".into()), name: None, requests: 1, failed_requests: 0, cost_usd: 2.0, ..Default::default() }]);
    let (tagged, _) = store.spend_report(&SpendFilter { tag: Some("x".into()), ..f.clone() }, SpendGroupBy::Status).await.unwrap();
    assert_eq!(tagged.iter().map(|r| r.requests).sum::<u64>(), 1);
    let (future, _) = store.spend_report(&SpendFilter { from: Some(Utc::now() + Duration::days(1)), ..f.clone() }, SpendGroupBy::Model).await.unwrap();
    assert!(future.is_empty());
    let (past, _) = store
        .spend_report(&SpendFilter { from: Some(Utc::now() - Duration::days(1)), to: Some(Utc::now() + Duration::days(1)), ..f.clone() }, SpendGroupBy::Model)
        .await
        .unwrap();
    assert_eq!(past.iter().map(|r| r.requests).sum::<u64>(), 3);

    let (page, total) = store.spend_logs(&f, None, 1, 2).await.unwrap();
    assert_eq!((page.len(), total), (2, 3));
    let (all, _) = store.spend_logs(&f, None, 1, 10).await.unwrap();
    let first = all.iter().find(|r| r.id == ids[0]).unwrap();
    assert_eq!(first.tags, vec!["x", "y"]);
    assert_eq!(first.end_user.as_deref(), Some("eu-a"));
    assert_eq!(first.user_id.as_deref(), Some("user-1"));
    let one = async |filter: SpendFilter, errors_of: Option<&str>| store.spend_logs(&filter, errors_of, 1, 10).await.unwrap().0;
    let by_id = one(SpendFilter { id: Some(ids[0].clone()), ..f.clone() }, None).await;
    assert_eq!((by_id.len(), by_id[0].id == ids[0]), (1, true));
    assert!(one(SpendFilter { status: Some("failed".into()), ..f.clone() }, None)
        .await
        .iter()
        .all(|r| r.status == "failed" && r.key_id.as_deref() == Some("k2")));
    let (k2, n) = store.spend_logs(&SpendFilter { key_id: Some("k2".into()), ..f.clone() }, None, 1, 10).await.unwrap();
    assert_eq!((n, k2[0].status.as_str(), k2[0].tags.len()), (1, "failed", 0));
}

async fn config_contract(db: &dyn DatabaseStore) {
    let store = db.management().unwrap();
    let id = format!("mock/{}", uid("rt"));
    store.upsert_runtime_model(&id, "{\"a\":1}", Some("admin")).await.unwrap();
    store.upsert_runtime_model(&id, "{\"a\":2}", None).await.unwrap();
    let models = store.list_runtime_models().await.unwrap();
    let m = models.iter().find(|m| m.id == id).unwrap();
    assert_eq!((m.schema_json.as_str(), m.updated_by.as_deref()), ("{\"a\":2}", None));
    assert!(store.delete_runtime_model(&id).await.unwrap());
    assert!(!store.delete_runtime_model(&id).await.unwrap());

    store.set_model_state(&id, true).await.unwrap();
    assert!(store.list_model_states().await.unwrap().contains(&(id.clone(), true)));
    store.set_model_state(&id, false).await.unwrap();
    assert!(store.list_model_states().await.unwrap().contains(&(id.clone(), false)));

    let name = uid("prov");
    let now = Utc::now();
    let cfg = StoredProviderConfig {
        provider: name.clone(),
        ciphertext: Some("ct".into()),
        nonce: Some("n".into()),
        display_hint: Some("…1234".into()),
        settings_json: "{\"api_base\":\"https://x\"}".into(),
        created_at: now,
        updated_at: now,
    };
    store.upsert_provider_config(&cfg).await.unwrap();
    store.upsert_provider_config(&StoredProviderConfig { ciphertext: None, nonce: None, display_hint: None, ..cfg.clone() }).await.unwrap();
    let got = store.get_provider_config(&name).await.unwrap().unwrap();
    assert_eq!((got.ciphertext, got.settings_json.as_str()), (None, "{\"api_base\":\"https://x\"}"));
    assert!(store.list_provider_configs().await.unwrap().iter().any(|c| c.provider == name));
    assert!(store.delete_provider_config(&name).await.unwrap());
    assert!(store.get_provider_config(&name).await.unwrap().is_none());

    // A reseal (provider-secrets, 2026-11-15) writes over the row it read and
    // keeps its updated_at; once a save has landed since, it writes nothing.
    let name = uid("prov");
    let at = now - Duration::days(2);
    let plain = StoredProviderConfig {
        provider: name.clone(),
        ciphertext: None,
        nonce: None,
        display_hint: None,
        settings_json: "{\"extra_headers\":{\"x-a\":\"v\"}}".into(),
        created_at: at,
        updated_at: at,
    };
    store.upsert_provider_config(&plain).await.unwrap();
    let read = store.get_provider_config(&name).await.unwrap().unwrap();
    let sealed = StoredProviderConfig {
        ciphertext: Some("ct-1".into()),
        nonce: Some("n-1".into()),
        settings_json: "{\"extra_headers\":{\"x-a\":\"[redacted]\"}}".into(),
        ..read.clone()
    };
    assert!(store.reseal_provider_config(&read, &sealed).await.unwrap(), "the row is as it was read");
    let got = store.get_provider_config(&name).await.unwrap().unwrap();
    assert_eq!(
        (got.ciphertext.as_deref(), got.nonce.as_deref(), got.settings_json.as_str(), got.updated_at),
        (Some("ct-1"), Some("n-1"), sealed.settings_json.as_str(), read.updated_at)
    );
    for saved in [
        StoredProviderConfig { ciphertext: Some("ct-saved".into()), nonce: Some("n-saved".into()), updated_at: Utc::now(), ..got.clone() },
        StoredProviderConfig { settings_json: "{\"enabled\":false}".into(), updated_at: Utc::now(), ..got.clone() },
    ] {
        store.upsert_provider_config(&got).await.unwrap();
        store.upsert_provider_config(&saved).await.unwrap();
        let resealed = StoredProviderConfig { ciphertext: Some("ct-2".into()), nonce: Some("n-2".into()), ..got.clone() };
        assert!(!store.reseal_provider_config(&got, &resealed).await.unwrap(), "a save landed since the read");
        let now_stored = store.get_provider_config(&name).await.unwrap().unwrap();
        assert_eq!((now_stored.ciphertext, now_stored.settings_json), (saved.ciphertext, saved.settings_json), "the save stands");
    }
    assert!(store.delete_provider_config(&name).await.unwrap());

    let key = uid("setting");
    assert!(store.get_setting(&key).await.unwrap().is_none());
    store.set_setting(&key, "1").await.unwrap();
    store.set_setting(&key, "2").await.unwrap();
    assert_eq!(store.get_setting(&key).await.unwrap().as_deref(), Some("2"));
    assert!(store.delete_setting(&key).await.unwrap());
    assert!(!store.delete_setting(&key).await.unwrap());
}

async fn run_all(db: &dyn DatabaseStore) {
    limits_contract(db).await;
    default_contract(db).await;
    refund_contract(db).await;
    end_user_contract(db).await;
    spend_contract(db).await;
    config_contract(db).await;
}

#[tokio::test]
async fn sqlite_management_store() {
    let db = crate::db::SqliteDatabase::connect("sqlite::memory:").await.unwrap();
    run_all(&db).await;
}

#[tokio::test]
async fn postgres_management_store() {
    let Ok(url) = std::env::var("LITEGEN_PG_TEST_URL") else {
        eprintln!("skipping postgres_management_store: LITEGEN_PG_TEST_URL not set");
        return;
    };
    let db = crate::db::PostgresDatabase::connect(&url).await.expect("connect to LITEGEN_PG_TEST_URL");
    run_all(&db).await;
}
