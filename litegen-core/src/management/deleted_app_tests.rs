//! What a deleted application leaves behind: what its requests came to, for the reports, and nothing of who asked for what. And
//! what it takes back from the budgets that stay: the price of the jobs that ran.
//!
//! Asked of both stores, of Postgres where `LITEGEN_PG_TEST_URL` is set.

use chrono::{DateTime, Utc};
use futures::FutureExt as _;
use uuid::Uuid;

use super::types::*;
use crate::db::upgrade_tests::{drop_database, empty_database};
use crate::db::{DatabaseStore, JobEnd, JobStart, LoggedRequest, NewJob, PostgresDatabase, SqliteDatabase};
use crate::types::{Application, GenerationStatus, Organization};

fn uid(prefix: &str) -> String {
    format!("{prefix}-{}", Uuid::new_v4().simple())
}

fn at(time: &str) -> DateTime<Utc> {
    time.parse().unwrap()
}

/// An organization with two applications: its id, and theirs.
async fn org_with_two_apps(db: &dyn DatabaseStore) -> (String, String, String) {
    let (now, org) = (Utc::now(), uid("org"));
    db.create_organization(&Organization {
        id: org.clone(),
        name: org.clone(),
        slug: org.clone(),
        plan: "free".into(),
        status: "active".into(),
        created_at: now,
        updated_at: now,
    })
    .await
    .unwrap();
    let mut apps = Vec::new();
    for name in ["stays", "goes"] {
        let id = uid(name);
        db.create_application(&Application {
            id: id.clone(),
            org_id: org.clone(),
            name: name.into(),
            slug: id.clone(),
            status: "active".into(),
            created_at: now,
            updated_at: now,
        })
        .await
        .unwrap();
        apps.push(id);
    }
    let goes = apps.pop().unwrap();
    (org, apps.pop().unwrap(), goes)
}

fn request<'a>(id: &'a str, org: &'a str, app: &'a str, whose: &'a Attribution) -> LoggedRequest<'a> {
    LoggedRequest {
        id,
        model: "mock/a",
        provider: "mock",
        status: "completed",
        media_type: "image",
        cost_usd: 1.0,
        latency_ms: 100,
        org_id: Some(org),
        app_id: Some(app),
        attributed: Some(whose),
        ..Default::default()
    }
}

/// The sums of a deleted application's requests stand in for them in each report, on the day they were made. `made_at` stamps a
/// row of the log with a time.
async fn the_sums_stand_in_for_the_rows(db: &dyn DatabaseStore, made_at: impl AsyncFn(&str, &str)) {
    let store = db.management().unwrap();
    let (org, stays, goes) = org_with_two_apps(db).await;
    let whose = Attribution { key_id: Some("k1".into()), user_id: Some("ann".into()), end_user: Some("cust-1".into()), tags: vec!["spring".into()] };
    let ids: Vec<String> = (0..5).map(|_| uid("req")).collect();
    let rows = [
        (request(&ids[0], &org, &goes, &whose), "2001-10-03T11:00:00Z"),
        (LoggedRequest { status: "failed", cost_usd: 0.0, ..request(&ids[1], &org, &goes, &whose) }, "2001-10-03T23:30:00Z"),
        (
            LoggedRequest { model: "mock/b", media_type: "video", cost_usd: 2.0, latency_ms: 400, ..request(&ids[2], &org, &goes, &whose) },
            "2001-10-05T00:10:00Z",
        ),
        (LoggedRequest { cost_usd: 4.0, ..request(&ids[3], &org, &stays, &whose) }, "2001-10-03T12:00:00Z"),
    ];
    for (row, when) in &rows {
        db.log(row).await.unwrap();
        made_at(row.id, when).await;
    }

    let all = SpendFilter { org_id: Some(org.clone()), ..Default::default() };
    let between = |from: &str, to: &str| SpendFilter { from: Some(at(from)), to: Some(at(to)), ..all.clone() };
    let asked = [
        all.clone(),
        between("2001-10-03T00:00:00Z", "2001-10-03T23:59:59Z"),
        between("2001-10-04T00:00:00Z", "2001-10-05T23:59:59Z"),
        // The same day five hours west of Greenwich, and nine east of it.
        between("2001-10-03T05:00:00Z", "2001-10-04T04:59:59Z"),
        between("2001-10-02T15:00:00Z", "2001-10-03T14:59:59Z"),
        SpendFilter { model: Some("mock/b".into()), ..all.clone() },
        SpendFilter { provider: Some("mock".into()), status: Some("failed".into()), ..all.clone() },
    ];
    let known = [SpendGroupBy::Day, SpendGroupBy::Model, SpendGroupBy::Provider, SpendGroupBy::MediaType, SpendGroupBy::Status, SpendGroupBy::Org];
    let report = async |filter: &SpendFilter, by: SpendGroupBy| {
        store.spend_report(filter, by).await.unwrap().0.into_iter().map(|r| (r.group, r.requests, r.failed_requests, r.cost_usd)).collect::<Vec<_>>()
    };
    let mut before = Vec::new();
    for filter in &asked {
        for by in known {
            before.push(report(filter, by).await);
        }
    }

    db.delete_application(&goes).await.unwrap();
    for (n, was) in before.iter().enumerate() {
        let (filter, by) = (n / known.len(), known[n % known.len()]);
        // Of a sum only the day is known. It counts where that day has its noon, so that in days, weeks and months that begin
        // elsewhere each is still in one: here with the request that was made later that day.
        if filter != 4 {
            assert_eq!(*was, report(&asked[filter], by).await, "{:?} by {by:?}", asked[filter]);
        }
    }
    for (filter, requests, cost) in [(0, 4, 7.0), (1, 3, 5.0), (2, 1, 2.0), (3, 3, 5.0), (4, 3, 5.0), (5, 1, 2.0), (6, 1, 0.0)] {
        assert_eq!(store.spend_totals(&asked[filter]).await.unwrap(), (requests, cost), "{:?}", asked[filter]);
    }
    let apps = report(&all, SpendGroupBy::App).await;
    assert_eq!(apps, [(Some(stays.clone()), 1, 0, 4.0), (None, 3, 1, 3.0)]);
    for of in [
        SpendFilter { app_id: Some(goes.clone()), ..all.clone() },
        SpendFilter { id: Some(ids[0].clone()), ..all.clone() },
        SpendFilter { key_id: Some("k1".into()), app_id: Some(goes.clone()), ..all.clone() },
    ] {
        assert_eq!(store.spend_totals(&of).await.unwrap(), (0, 0.0), "{of:?}");
    }
    for of in [
        SpendFilter { key_id: Some("k1".into()), ..all.clone() },
        SpendFilter { user_id: Some("ann".into()), ..all.clone() },
        SpendFilter { end_user: Some("cust-1".into()), ..all.clone() },
        SpendFilter { tag: Some("spring".into()), ..all.clone() },
    ] {
        assert_eq!(store.spend_totals(&of).await.unwrap(), (1, 4.0), "only the row that is there says whose it is: {of:?}");
    }

    // One that ends after its application was deleted leaves no row either, and is counted once.
    let late = LoggedRequest { cost_usd: 8.0, ..request(&ids[4], &org, &goes, &whose) };
    db.log(&late).await.expect("it is counted, though its application is gone");
    db.forget_request_rows(None, late.id).await.unwrap();
    assert_eq!(store.spend_totals(&all).await.unwrap(), (5, 15.0));
    assert_eq!(store.spend_logs(&all, None, 1, 10).await.unwrap().1, 1, "of the rows only the other application's is left");

    // The next application's go into the same sums, and an organization's stay when it goes.
    db.delete_application(&stays).await.unwrap();
    assert_eq!(report(&between("2001-10-03T00:00:00Z", "2001-10-03T23:59:59Z"), SpendGroupBy::Model).await, [(Some("mock/a".into()), 3, 1, 5.0)]);
    db.delete_organization(&org, None).await.unwrap();
    assert_eq!(report(&all, SpendGroupBy::Org).await, [(Some(org.clone()), 5, 1, 15.0)]);

    // They are as old as the rows they stand in for.
    db.purge_request_logs(at("2001-10-05T00:00:00Z"), 1000).await.unwrap();
    assert_eq!(report(&SpendFilter { to: Some(at("2001-12-31T00:00:00Z")), ..all.clone() }, SpendGroupBy::Day).await, [(Some("2001-10-05".into()), 1, 0, 2.0)]);
}

/// What `id` of kind `t` has spent.
async fn spent(db: &dyn DatabaseStore, t: EntityType, id: &str) -> f64 {
    db.management().unwrap().get_limits(t, id).await.unwrap().unwrap().spend_usd
}

/// The jobs that run when their application goes are given back to every budget that stays, as a cancel gives them back: the
/// gateway's operator's keeps them, whose vendor may have made them. What ended before stays charged.
async fn running_jobs_are_given_back(db: &dyn DatabaseStore) {
    let store = db.management().unwrap();
    let (org, _, goes) = org_with_two_apps(db).await;
    let (member, end_user) = (member_entity_id(&org, "ann"), end_user_entity_id(&org, "cust-1"));
    let stay = [(EntityType::Org, org.clone()), (EntityType::Member, member), (EntityType::EndUser, end_user)];
    let now = Utc::now();
    let limits = LimitsInput { max_budget_usd: Some(Some(100.0)), ..Default::default() };
    for (t, id) in stay.iter().cloned().chain([(EntityType::OrgCap, org.clone()), (EntityType::App, goes.clone())]) {
        store.save_limits(t, &id, Some(&org), &limits, None, now, None).await.unwrap();
        store.charge_limits_spend(t, &id, 7.0).await.unwrap();
    }
    let mut billed: Vec<_> = stay.iter().map(|(t, id)| serde_json::json!({ "entity_type": t, "entity_id": id })).collect();
    billed.push(serde_json::json!({ "entity_type": "app", "entity_id": goes }));
    let metadata = serde_json::json!({ "billing": { "limits": billed, "org_cap": org } });
    let job = |id: &str| -> (String, NewJob<'static>) {
        // Leaked: a test's few strings, so that a job can be handed about.
        let id: &'static str = Box::leak(id.to_string().into_boxed_str());
        let (org, app): (&'static str, &'static str) = (Box::leak(org.clone().into_boxed_str()), Box::leak(goes.clone().into_boxed_str()));
        let (metadata, attributed) = (Box::leak(Box::new(metadata.clone())), Box::leak(Box::new(Attribution::default())));
        (
            id.to_string(),
            NewJob {
                id,
                attributed,
                model: "mock/v",
                provider: "mock",
                media_type: "video",
                provider_job_id: Some("j"),
                cost_usd: 2.0,
                org_id: Some(org),
                app_id: Some(app),
                metadata,
                start: JobStart::Submitted { latency_ms: 1, metadata: None },
            },
        )
    };
    let ids: Vec<String> = (0..4).map(|_| uid("job")).collect();
    for id in &ids[..3] {
        db.record_job(&job(id).1).await.unwrap();
    }
    let done = JobEnd { status: GenerationStatus::Completed, progress: Some(100), result_url: None, failure: None, metadata: None, yields_to: None };
    db.end_job(&ids[0], &done).await.unwrap();
    db.update_generation_if_active(&ids[1], "processing", 10, None, None, None, None).await.unwrap();

    let mut cancelled = db.delete_application(&goes).await.unwrap().expect("it was there");
    cancelled.sort();
    let mut ran = ids[1..3].to_vec();
    ran.sort();
    assert_eq!(cancelled, ran, "the jobs whose vendors are to be asked to stop");
    for (t, id) in &stay {
        assert_eq!(spent(db, *t, id).await, 3.0, "{t:?}: two of the three, at $2 each");
    }
    assert_eq!(spent(db, EntityType::OrgCap, &org).await, 7.0, "the operator's");
    let ended = store.spend_report(&SpendFilter { org_id: Some(org.clone()), ..Default::default() }, SpendGroupBy::Status).await.unwrap().0;
    let ended: Vec<_> = ended.into_iter().map(|r| (r.group.unwrap(), r.requests, r.cost_usd)).collect();
    assert_eq!(ended, [("completed".to_string(), 1, 2.0), ("cancelled".to_string(), 2, 0.0)]);

    // One taken at that very moment has a row on SQLite, where nothing ties it to its application. Its caller is told that it
    // failed, so what it was charged goes back too.
    let (id, late) = job(&ids[3]);
    if db.record_job(&late).await.is_ok() {
        for (t, id) in &stay {
            store.charge_limits_spend(*t, id, 2.0).await.unwrap();
        }
        db.forget_request_rows(Some(&id), &id).await.unwrap();
    }
    for (t, id) in &stay {
        assert_eq!(spent(db, *t, id).await, 3.0, "{t:?}");
    }
}

#[tokio::test]
async fn sqlite_keeps_what_a_deleted_app_came_to() {
    let db = SqliteDatabase::connect("sqlite::memory:").await.unwrap();
    the_sums_stand_in_for_the_rows(&db, async |id, when| {
        let when = at(when).format("%Y-%m-%d %H:%M:%S").to_string();
        sqlx::query("UPDATE request_logs SET created_at = ? WHERE id = ?").bind(when).bind(id).execute(db.pool()).await.unwrap();
    })
    .await;
    running_jobs_are_given_back(&db).await;
}

#[tokio::test]
async fn postgres_keeps_what_a_deleted_app_came_to() {
    let Ok(url) = std::env::var("LITEGEN_PG_TEST_URL") else {
        eprintln!("skipping postgres_keeps_what_a_deleted_app_came_to: LITEGEN_PG_TEST_URL not set");
        return;
    };
    // One of its own: another test's purge takes every old row of the shared one.
    let (server, name, own) = empty_database(&url).await;
    let found = std::panic::AssertUnwindSafe(async {
        let db = PostgresDatabase::connect(&own).await.expect("connect + migrate");
        the_sums_stand_in_for_the_rows(&db, async |id, when| {
            sqlx::query("UPDATE request_logs SET created_at = $1 WHERE id = $2").bind(at(when)).bind(id).execute(db.pool()).await.unwrap();
        })
        .await;
        running_jobs_are_given_back(&db).await;
    })
    .catch_unwind()
    .await;
    drop_database(&server, &name).await;
    if let Err(failed) = found {
        std::panic::resume_unwind(failed);
    }
}
