use super::traits::{key_owner_by_lookups, DatabaseStore, KeyOwner, OwnChange, SignIn};

use super::testing::TestStore as _;
use crate::store::{KeptFile, Place};
use crate::types::*;

/// Review 2026-11-11 P14: `db`'s one-statement reads answer as the lookups
/// they replace did, case by case. Shared by the SQLite and Postgres tests;
/// `tag` keeps one run's rows apart on a shared database, and `clear_org`
/// sets a key's `org_id` to NULL (no API makes such a key today).
#[cfg(test)]
pub(crate) async fn one_statement_reads_answer_as_the_lookups(db: &dyn DatabaseStore, tag: &str, clear_org: impl AsyncFn(&str)) {
    use crate::api::middleware::DEFAULT_ORG_ID as ORG;
    let now = chrono::Utc::now();
    let id = |what: &str| format!("{what}-{tag}");
    let person = |who: &str| User {
        id: id(who),
        email: format!("{}@example.com", id(who)),
        password_hash: None,
        role: Role::Member,
        oauth_github_id: None,
        oauth_google_id: None,
        created_at: now,
        updated_at: now,
        last_login_at: None,
        is_active: true,
        sign_in_epoch: 0,
    };
    // An app of its own, so its access row is this run's.
    let app = Application { id: id("app"), org_id: ORG.into(), name: id("app"), slug: id("app"), status: "active".into(), created_at: now, updated_at: now };
    db.create_application(&app).await.unwrap();
    for (who, role) in [("admin", Role::Admin), ("viewer", Role::Viewer), ("inactive", Role::Member), ("removed", Role::Member)] {
        db.create_user(&person(who)).await.unwrap();
        db.add_org_member(ORG, &id(who), role).await.unwrap();
    }
    db.update_user(&id("inactive"), None, Some(false), None).await.unwrap();
    db.remove_org_member(ORG, &id("removed"), Role::Member).await.unwrap().unwrap();

    // The keys: (name, maker), each in the default org and this run's app.
    let mut hashes = Vec::new();
    for (name, maker) in [
        ("none", None),
        ("admin", Some("admin")),
        ("viewer", Some("viewer")),
        ("inactive", Some("inactive")),
        ("removed", Some("removed")),
        ("nullorg", Some("admin")),
        ("revoked", Some("admin")),
    ] {
        let hash = id(&format!("hash-{name}"));
        let key = db
            .create_api_key_scoped(ORG, &app.id, &id(&format!("pub-{name}")), name, &hash, "lg-x", None, None, "generate,read,admin", None, None)
            .await
            .unwrap();
        if let Some(maker) = maker {
            db.set_api_key_owner(&key.id, &id(maker)).await.unwrap();
        }
        if name == "nullorg" {
            clear_org(&key.id.to_string()).await;
        }
        if name == "revoked" {
            db.revoke_api_key(&key.id).await.unwrap();
        }
        hashes.push((name, hash));
    }
    let owner_of = |found: Option<crate::db::FoundKey>| found.map(|k| (k.key.id, (k.key.org_id, k.suspended), k.owner));
    for (name, hash) in &hashes {
        for null_org in [Some(ORG), None] {
            let joined = owner_of(db.lookup_api_key_with_owner(hash, null_org).await.unwrap());
            let looked = owner_of(key_owner_by_lookups(db, hash, null_org).await.unwrap());
            assert_eq!(joined, looked, "{name}, a key with no org counting as {null_org:?}'s");
            let want = match (*name, null_org) {
                ("revoked", _) => None,
                ("none", _) => Some(KeyOwner::None),
                ("admin", _) | ("nullorg", Some(_)) => Some(KeyOwner::Member(Role::Admin)),
                ("viewer", _) => Some(KeyOwner::Member(Role::Viewer)),
                _ => Some(KeyOwner::Gone),
            };
            assert_eq!(joined.map(|(_, _, o)| o), want, "{name}, {null_org:?}");
        }
    }
    assert!(db.lookup_api_key_with_owner(&id("no-such-hash"), Some(ORG)).await.unwrap().is_none());

    // A session and its user.
    let session = Session {
        id: id("session"),
        user_id: id("admin"),
        created_at: now,
        expires_at: now + chrono::Duration::days(7),
        ip: None,
        user_agent: None,
        csrf_token: id("csrf"),
    };
    db.create_session(&session).await.unwrap();
    let (got, user) = db.get_session_with_user(&session.id).await.unwrap().expect("the session");
    let looked = db.get_session(&crate::auth::tokens::token_hash(&session.id)).await.unwrap().expect("the session, by its stored id");
    let looked_user = db.get_user_by_id(&looked.user_id).await.unwrap();
    assert_eq!(
        (got.id, got.user_id, got.expires_at.timestamp(), got.csrf_token),
        (looked.id, looked.user_id, looked.expires_at.timestamp(), looked.csrf_token)
    );
    let fields = |u: Option<User>| u.map(|u| (u.id, u.email, u.role, u.is_active, u.created_at.timestamp()));
    assert_eq!(fields(user), fields(looked_user));
    assert!(db.get_session_with_user(&id("no-such-session")).await.unwrap().is_none());

    // A generation's app and that app's access settings.
    for (gen, app_id) in [("gen-app", Some(app.id.as_str())), ("gen-none", None)] {
        db.insert_generation(&id(gen), None, "mock/mesh-3d", "mock", "model3d", Some("j"), 0.0, Some(ORG), app_id).await.unwrap();
    }
    let access = |found: Option<super::FileAccess>| {
        found.map(|f| {
            (f.app_id, f.settings.map(|r| (r.app_id, r.mode, r.owner_scope, r.signed_url_ttl_seconds, r.keep_outputs, r.retention_days, r.signed_links)))
        })
    };
    let lookups = async |gen: &str| -> Option<super::FileAccess> {
        let g = db.get_generation(gen).await.unwrap()?;
        let settings = match g.app_id.as_deref() {
            Some(a) => db.get_app_file_access(a).await.unwrap(),
            None => None,
        };
        Some(super::FileAccess { app_id: g.app_id, settings, files: Vec::new() })
    };
    for stage in ["no row", "a row"] {
        if stage == "a row" {
            db.put_app_file_access(&crate::types::AppFileAccessUpsert {
                app_id: app.id.clone(),
                mode: Some("signed".into()),
                owner_scope: Some("app".into()),
                signed_url_ttl_seconds: Some(120),
                keep_outputs: Some(false),
                retention_days: Some(30),
                signed_links: Some("litegen".into()),
            })
            .await
            .unwrap();
        }
        for gen in ["gen-app", "gen-none", "no-such-gen"] {
            let joined = access(db.generation_file_access(&id(gen)).await.unwrap());
            assert_eq!(joined, access(lookups(&id(gen)).await), "{gen}, {stage}");
        }
    }
    let found = db.generation_file_access(&id("gen-app")).await.unwrap().unwrap();
    assert_eq!(found.settings.and_then(|r| r.mode).as_deref(), Some("signed"));
}

/// Sessions are kept by their token's hash (migration 044), so a copy of the
/// database holds no session that works. `create_session` and
/// `create_session_at_epoch` store the `token_hash` of the token they're
/// handed; `get_session_with_user` takes the cookie (the token) and hands
/// the session back with its stored id; every other session method takes
/// that stored id as it is. The stored id, sent as the cookie, finds
/// nothing. Shared by the SQLite and Postgres tests: `tag` keeps one run's
/// rows apart on a shared database, and `stored_ids` reads a user's
/// `sessions.id` values straight from the database, sorted.
#[cfg(test)]
pub(crate) async fn sessions_are_kept_by_their_tokens_hash(db: &dyn DatabaseStore, tag: &str, stored_ids: impl AsyncFn(&str) -> Vec<String>) {
    use crate::auth::tokens::token_hash;
    let now = chrono::Utc::now();
    let user = User {
        id: format!("hashed-sessions-{tag}"),
        email: format!("hashed-sessions-{tag}@example.com"),
        password_hash: Some("verified".into()),
        role: Role::Admin,
        oauth_github_id: None,
        oauth_google_id: None,
        created_at: now,
        updated_at: now,
        last_login_at: None,
        is_active: true,
        sign_in_epoch: 0,
    };
    db.create_user(&user).await.unwrap();
    let session = |token: &str| Session {
        id: token.to_string(),
        user_id: user.id.clone(),
        created_at: now,
        expires_at: now + chrono::Duration::days(7),
        ip: None,
        user_agent: None,
        csrf_token: format!("csrf-{token}"),
    };
    let (first, second) = (format!("first-{tag}"), format!("second-{tag}"));
    db.create_session(&session(&first)).await.unwrap();
    let epoch = db.sign_in_epoch(&user.id).await.unwrap().expect("the account");
    db.create_session_at_epoch(&session(&second), epoch).await.unwrap();
    let (first_id, second_id) = (token_hash(&first), token_hash(&second));
    let mut both = vec![first_id.clone(), second_id.clone()];
    both.sort();
    assert_eq!(stored_ids(&user.id).await, both, "the database keeps each token's hash, never the token");

    // The cookie finds its session, handed back with its stored id. The
    // stored id, sent as the cookie, finds nothing.
    for (token, id) in [(&first, &first_id), (&second, &second_id)] {
        let (found, owner) = db.get_session_with_user(token).await.unwrap().expect("the cookie finds its session");
        assert_eq!((found.id.as_str(), found.csrf_token), (id.as_str(), format!("csrf-{token}")), "{token}");
        assert_eq!(owner.map(|u| u.id), Some(user.id.clone()), "{token}");
        assert!(db.get_session_with_user(id).await.unwrap().is_none(), "{token}: a stored id is no cookie");
    }

    // Every other session method takes the stored id as it is.
    assert!(db.get_session(&first_id).await.unwrap().is_some(), "get_session by the stored id");
    assert!(db.get_session(&first).await.unwrap().is_none(), "get_session doesn't take the cookie");
    assert_eq!(db.session_epoch(&first_id).await.unwrap(), Some(epoch));
    let later = now + chrono::Duration::days(14);
    db.bump_session_expiry(&first_id, later).await.unwrap();
    assert_eq!(db.get_session(&first_id).await.unwrap().map(|s| s.expires_at.timestamp()), Some(later.timestamp()), "bumped by the stored id");
    let mut listed: Vec<String> = db.list_user_sessions(&user.id, 1, 100).await.unwrap().0.into_iter().map(|s| s.id).collect();
    listed.sort();
    assert_eq!(listed, both, "listed by their stored ids");
    let invitation = |what: &str| Invitation {
        id: format!("{what}-{tag}"),
        email: format!("{what}-{tag}@example.com"),
        role: Role::Member,
        token: format!("{what}-{tag}"),
        invited_by: Some(user.id.clone()),
        org_id: crate::api::middleware::DEFAULT_ORG_ID.to_string(),
        expires_at: now + chrono::Duration::days(7),
        used_at: None,
        created_at: now,
    };
    assert!(db.create_invitation_from(&invitation("from-the-stored-id"), SignIn::Session(&first_id)).await.unwrap(), "a session's stored id is its sign-in");
    assert!(!db.create_invitation_from(&invitation("from-the-cookie"), SignIn::Session(&first)).await.unwrap(), "its cookie is not");

    // A password change keeps the session it names by its stored id, and
    // ends the other one; deleting by the stored id ends the last.
    assert_eq!(db.change_own_password(&user.id, "changed", "verified", &first_id).await.unwrap(), OwnChange::Done);
    assert_eq!(stored_ids(&user.id).await, [first_id.as_str()], "the other session ended");
    assert!(db.get_session_with_user(&first).await.unwrap().is_some(), "the kept session still signs in");
    db.create_session(&session(&second)).await.unwrap();
    assert_eq!(db.delete_user_sessions(&user.id, Some(&first_id)).await.unwrap(), 1, "all but the stored id named");
    db.delete_session(&first_id).await.unwrap();
    assert!(stored_ids(&user.id).await.is_empty(), "deleted by the stored id");
}

/// What a person who may read only their own sees: the generations and requests
/// they made signed in, and those of the API keys they own, whoever owned the
/// key before. The lists filter and count in the database, so the total is the
/// whole of it and the pages neither repeat a row nor miss one.
#[cfg(test)]
pub(crate) async fn a_persons_list_is_what_they_and_their_keys_made(db: &dyn DatabaseStore, tag: &str) {
    use super::traits::{GenerationFilter, JobStart, NewJob, RequestLogFilter};
    use crate::management::types::Attribution;
    use std::collections::BTreeSet;
    let now = chrono::Utc::now();
    let id = |what: &str| format!("{what}-{tag}");
    let org = Organization {
        id: id("makers"),
        name: id("makers"),
        slug: id("makers"),
        plan: "free".into(),
        status: "active".into(),
        created_at: now,
        updated_at: now,
    };
    db.create_organization(&org).await.unwrap();
    let app = Application {
        id: id("made-in"),
        org_id: org.id.clone(),
        name: id("made-in"),
        slug: id("made-in"),
        status: "active".into(),
        created_at: now,
        updated_at: now,
    };
    db.create_application(&app).await.unwrap();
    let mut keys = Vec::new();
    for who in ["ann", "bo"] {
        let user = User {
            id: id(who),
            email: format!("{}@example.com", id(who)),
            password_hash: None,
            role: Role::Member,
            oauth_github_id: None,
            oauth_google_id: None,
            created_at: now,
            updated_at: now,
            last_login_at: None,
            is_active: true,
            sign_in_epoch: 0,
        };
        db.create_user(&user).await.unwrap();
        let (public, hash) = (id(&format!("pub-{who}")), id(&format!("hash-{who}")));
        let key = db.create_api_key_scoped(&org.id, &app.id, &public, who, &hash, "lg-x", None, None, "generate", None, None).await.unwrap();
        db.set_api_key_owner(&key.id, &user.id).await.unwrap();
        keys.push(key.id);
    }
    let (ann, bo) = (id("ann"), id("bo"));
    let metadata = serde_json::json!({});
    // The job, the key and the person its submit records.
    let made = [
        ("signed-in-1", None, Some(&ann)),
        ("signed-in-2", None, Some(&ann)),
        ("with-anns-key", Some(&keys[0]), Some(&ann)),
        ("with-bos-key", Some(&keys[1]), Some(&bo)),
        // Written before a generation named its person.
        ("older", Some(&keys[0]), None),
        ("by-the-master-key", None, None),
    ];
    for (name, key_id, user_id) in made {
        let id = id(name);
        let maker = Attribution { key_id: key_id.map(|k| k.to_string()), user_id: user_id.cloned(), ..Default::default() };
        db.record_job(&NewJob {
            id: &id,
            attributed: &maker,
            model: "mock/v",
            provider: "mock",
            media_type: "video",
            provider_job_id: None,
            cost_usd: 0.0,
            org_id: Some(&org.id),
            app_id: Some(&app.id),
            metadata: &metadata,
            start: JobStart::Submitted { latency_ms: 1, metadata: None },
        })
        .await
        .unwrap();
    }
    let names = |of: &[&str]| of.iter().map(|n| id(n)).collect::<BTreeSet<_>>();
    let anns = ["signed-in-1", "signed-in-2", "with-anns-key", "older"];
    for (person, theirs) in [(&ann, &anns[..]), (&bo, &["with-bos-key"][..]), (&id("nobody"), &[][..])] {
        let (rows, total) = db.list_generations_page(&org.id, None, &GenerationFilter { made_by: Some(person), ..Default::default() }, 1, 50).await.unwrap();
        assert_eq!((rows.iter().map(|g| g.id().to_string()).collect(), total), (names(theirs), theirs.len() as u64), "{person}'s generations");
        let filter = RequestLogFilter { made_by: Some(person), ..Default::default() };
        let (rows, total) = db.get_request_logs_for_tenant_filtered(&org.id, None, &filter, 1, 50).await.unwrap();
        assert_eq!((rows.iter().map(|r| r.id.clone()).collect(), total), (names(theirs), theirs.len() as u64), "{person}'s requests");
        let stats = db.get_stats_for_tenant(&org.id, Some(&app.id), Some(person), &[], 30).await.unwrap();
        assert_eq!(stats.total_requests, theirs.len() as u64, "the figures over {person}'s requests");
        for (name, ..) in made {
            let yes = theirs.contains(&name);
            assert_eq!(db.generation_made_by(&id(name), person).await.unwrap(), yes, "generation {name}, {person}");
            assert_eq!(db.request_made_by(&id(name), person).await.unwrap(), yes, "request {name}, {person}");
        }
    }
    // Rows of one moment come in one order, so the pages add up to the whole.
    let (_, everything) = db.list_generations_page(&org.id, Some(&app.id), &GenerationFilter::default(), 1, 50).await.unwrap();
    assert_eq!(everything, made.len() as u64, "with no person named, all of the app's");
    let mut paged = Vec::new();
    for page in 1..=2 {
        paged.extend(
            db.list_generations_page(&org.id, None, &GenerationFilter { made_by: Some(&ann), ..Default::default() }, page, 2)
                .await
                .unwrap()
                .0
                .iter()
                .map(|g| g.id().to_string()),
        );
    }
    assert_eq!((paged.len(), paged.into_iter().collect()), (anns.len(), names(&anns)), "two pages of two");
}

/// What narrows the lists to whose a request was, what it was for and when, and what the ids that say so are called.
/// Shared by the SQLite and Postgres tests; `tag` keeps one run's rows apart.
#[cfg(test)]
pub(crate) async fn a_request_is_found_by_whose_it_was(db: &dyn DatabaseStore, tag: &str) {
    use super::traits::{ExportFrom, GenerationFilter, JobStart, Named, NewJob, RequestLogFilter};
    use crate::management::types::{Attribution, EndUser, SpendFilter};
    let now = chrono::Utc::now();
    let id = |what: &str| format!("{what}-{tag}");
    let (org, app) = org_and_app(db, &id("whose")).await;
    let (other, _) = org_and_app(db, &id("others")).await;
    let key = key_of(db, (&org, &app), &id("whose"), None).await;
    let (ann, eve) = (id("whose-ann"), id("whose-eve"));
    for who in [&ann, &eve] {
        let user = User {
            id: who.clone(),
            email: format!("{who}@example.com"),
            password_hash: None,
            role: Role::Member,
            oauth_github_id: None,
            oauth_google_id: None,
            created_at: now,
            updated_at: now,
            last_login_at: None,
            is_active: true,
            sign_in_epoch: 0,
        };
        db.create_user(&user).await.unwrap();
    }
    db.add_org_member(&org, &ann, Role::Member).await.unwrap();
    db.set_api_key_owner(&key, &ann).await.unwrap();

    let by_key = key.to_string();
    let asked: [(&str, &str, &str, Attribution); 3] = [
        (
            "a",
            "image",
            "failed",
            Attribution {
                key_id: Some(by_key.clone()),
                user_id: Some(ann.clone()),
                end_user: Some("alice".into()),
                tags: vec!["web".into(), "spring sale".into()],
            },
        ),
        ("b", "video", "completed", Attribution { key_id: None, user_id: Some(eve.clone()), end_user: Some("alice".into()), tags: vec!["web".into()] }),
        ("c", "video", "pending", Attribution::default()),
    ];
    for (name, media_type, status, whose) in &asked {
        let (row, model) = (id(name), format!("mock/{name}"));
        db.record_job(&NewJob {
            id: &row,
            attributed: whose,
            model: &model,
            provider: "mock",
            media_type,
            provider_job_id: None,
            cost_usd: 0.0,
            org_id: Some(&org),
            app_id: Some(&app),
            metadata: &serde_json::json!({}),
            start: JobStart::Submitted { latency_ms: 1, metadata: None },
        })
        .await
        .unwrap();
        if *status != "pending" {
            let error = (*status == "failed").then_some("no foxes");
            db.update_generation_if_active(&row, status, 100, None, error, Some(now), None).await.unwrap();
            db.update_request_log_status(&row, status, error).await.unwrap();
        }
    }

    let mock_b = "mock/b";
    for (what, filter, want) in [
        ("a key", RequestLogFilter { key_id: Some(&by_key), ..Default::default() }, vec!["a"]),
        ("a person", RequestLogFilter { user_id: Some(&eve), ..Default::default() }, vec!["b"]),
        ("an end user", RequestLogFilter { end_user: Some("alice"), ..Default::default() }, vec!["a", "b"]),
        ("a tag", RequestLogFilter { tag: Some("web"), ..Default::default() }, vec!["a", "b"]),
        ("a tag and a medium", RequestLogFilter { tag: Some("web"), media_type: Some("video"), ..Default::default() }, vec!["b"]),
        ("a status", RequestLogFilter { status: Some("failed"), ..Default::default() }, vec!["a"]),
        ("nobody's", RequestLogFilter { end_user: Some("bob"), ..Default::default() }, vec![]),
    ] {
        let want: Vec<String> = want.into_iter().map(id).collect();
        let (mut rows, total) = db.get_request_logs_for_tenant_filtered(&org, Some(&app), &filter, 1, 50).await.unwrap();
        rows.sort_by(|a, b| a.id.cmp(&b.id));
        assert_eq!((rows.iter().map(|r| r.id.clone()).collect::<Vec<_>>(), total), (want.clone(), want.len() as u64), "{what}");
        for exported in [db.export_request_logs(&org, Some(&app), &filter, &ExportFrom::Offset(0), 50).await.unwrap().rows, rows] {
            for row in exported {
                let (.., whose) = asked.iter().find(|(name, ..)| id(name) == row.id).unwrap();
                let mut tags = whose.tags.clone();
                tags.sort();
                assert_eq!(
                    (&row.key_id, &row.user_id, &row.end_user, &row.tags),
                    (&whose.key_id, &whose.user_id, &whose.end_user, &tags),
                    "{what}: {}",
                    row.id
                );
            }
        }
        assert_eq!(db.get_request_logs_for_tenant_filtered(&other, None, &filter, 1, 50).await.unwrap().1, 0, "{what}, of another org's");
    }
    let (soon, past) = (now + chrono::Duration::hours(1), now - chrono::Duration::hours(1));
    for (what, filter, want) in [
        ("a key", GenerationFilter { key_id: Some(&by_key), ..Default::default() }, vec!["a"]),
        ("a person", GenerationFilter { made_by: Some(&ann), ..Default::default() }, vec!["a"]),
        ("another", GenerationFilter { user_id: Some(&eve), ..Default::default() }, vec!["b"]),
        ("an end user", GenerationFilter { end_user: Some("alice"), ..Default::default() }, vec!["a", "b"]),
        ("a tag", GenerationFilter { tag: Some("web"), ..Default::default() }, vec!["a", "b"]),
        ("a tag of an end user's", GenerationFilter { tag: Some("spring sale"), end_user: Some("alice"), ..Default::default() }, vec!["a"]),
        ("a tag of nobody's", GenerationFilter { tag: Some("spring"), ..Default::default() }, vec![]),
        ("a status", GenerationFilter { status: Some("completed"), ..Default::default() }, vec!["b"]),
        ("a medium", GenerationFilter { media_type: Some("video"), ..Default::default() }, vec!["b", "c"]),
        ("a model", GenerationFilter { model: Some(mock_b), ..Default::default() }, vec!["b"]),
        ("a time", GenerationFilter { from: Some(past), to: Some(soon), ..Default::default() }, vec!["a", "b", "c"]),
        ("a time to come", GenerationFilter { from: Some(soon), ..Default::default() }, vec![]),
        ("a time gone by", GenerationFilter { to: Some(past), end_user: Some("alice"), ..Default::default() }, vec![]),
    ] {
        let want: Vec<String> = want.into_iter().map(id).collect();
        let (rows, total) = db.list_generations_page(&org, None, &filter, 1, 50).await.unwrap();
        let mut found: Vec<String> = rows.iter().map(|g| g.id().to_string()).collect();
        found.sort();
        assert_eq!((found, total), (want.clone(), want.len() as u64), "{what}");
    }

    let store = db.management().unwrap();
    let alice = EndUser {
        id: "alice".into(),
        org_id: org.clone(),
        alias: Some("Jane & Co".into()),
        blocked: false,
        metadata: None,
        created_at: now,
        updated_at: now,
        last_seen_at: None,
        left_out: vec![],
    };
    assert!(store.insert_end_user(&alice).await.unwrap());
    assert!(store.insert_end_user(&EndUser { id: "bob".into(), alias: None, ..alice }).await.unwrap());
    // More than one statement asks for, the one there is among the last.
    let and = |id: &str| (0..700).map(|n| format!("nobody-{n}")).chain([id.to_string()]).collect::<Vec<_>>();
    for (what, ids, theirs, anywhere) in [
        (Named::Key, and(&by_key), vec![id("whose")], vec![id("whose")]),
        (Named::Person, vec![ann.clone(), eve.clone()], vec![format!("{ann}@example.com")], vec![format!("{ann}@example.com"), format!("{eve}@example.com")]),
        (Named::App, vec![app.clone()], vec![id("whose")], vec![id("whose")]),
        (Named::Org, vec![org.clone(), other.clone()], vec![id("whose")], vec![id("others"), id("whose")]),
        (Named::EndUser, vec!["alice".into(), "bob".into()], vec!["Jane & Co".into()], vec![]),
    ] {
        for (within, want) in [(Some(org.as_str()), theirs), (None, anywhere)] {
            // Another run's end users may be called the same.
            if what == Named::EndUser && within.is_none() {
                continue;
            }
            let mut names: Vec<String> = db.names_of(what, &ids, within).await.unwrap().into_iter().map(|row| row.name).collect();
            names.sort();
            assert_eq!(names, want, "{what:?} within {within:?}");
        }
    }
    assert_eq!(db.names_of(Named::Key, std::slice::from_ref(&by_key), Some(&other)).await.unwrap(), vec![], "another org's");
    assert_eq!(db.names_of(Named::Key, std::slice::from_ref(&by_key), None).await.unwrap()[0].owner.as_ref(), Some(&ann));

    let of = SpendFilter { org_id: Some(org.clone()), ..Default::default() };
    let failed = SpendFilter { status: Some("failed".into()), ..of.clone() };
    for (errors_of, says) in [(None, true), (Some(ann.as_str()), true), (Some(eve.as_str()), false)] {
        let (rows, total) = store.spend_logs(&failed, errors_of, 1, 10).await.unwrap();
        assert_eq!((rows[0].id.clone(), total, rows[0].error.as_deref()), (id("a"), 1, says.then_some("no foxes")), "{errors_of:?}");
    }
    let (one, _) = store.spend_logs(&SpendFilter { id: Some(id("b")), ..of }, None, 1, 10).await.unwrap();
    assert_eq!((one.len(), one[0].id.clone(), &one[0].error), (1, id("b"), &None));
    // The tests that claim jobs share this database, and would be given it.
    db.cancel_generation(&id("c")).await.unwrap();
}

/// An audit entry is found by who did it, under whichever name, and by what it was done to. Shared by the SQLite and
/// Postgres tests.
#[cfg(test)]
pub(crate) async fn an_entry_is_found_by_who_did_it_and_to_what(db: &dyn DatabaseStore, tag: &str) {
    use super::traits::{AuditLogOrg, TenantAuditFilter};
    let (org, _) = org_and_app(db, &format!("audited-{tag}")).await;
    let key = uuid::Uuid::new_v4().to_string();
    let bea = User {
        id: format!("audited-bea-{tag}"),
        email: format!("audited-bea-{tag}@example.com"),
        password_hash: None,
        role: Role::Member,
        oauth_github_id: None,
        oauth_google_id: None,
        created_at: chrono::Utc::now(),
        updated_at: chrono::Utc::now(),
        last_login_at: None,
        is_active: true,
        sign_in_epoch: 0,
    };
    db.create_user(&bea).await.unwrap();
    // An entry of an earlier litegen has the address and no account; one of today has both, under another address since.
    for (n, (key_id, user_id, label, target)) in [
        (None, None, "Ann@example.com", "app-1"),
        (Some(&key), None, key.as_str(), "app-1"),
        (None, None, "master-key", "key-1"),
        (None, None, bea.email.as_str(), "key-2"),
        (None, Some(&bea.id), "bea-before@example.com", "key-2"),
    ]
    .into_iter()
    .enumerate()
    {
        let entry = AuditLogEntry {
            id: format!("audited-{n}-{tag}"),
            actor_key_id: key_id.cloned(),
            actor_user_id: user_id.cloned(),
            actor_label: label.into(),
            action: "limits.update".into(),
            target_type: "application".into(),
            target_id: target.into(),
            before_json: None,
            after_json: None,
            created_at: chrono::Utc::now(),
            org_id: Some(org.clone()),
            left_out: vec![],
        };
        db.insert_audit_log(&entry).await.unwrap();
    }
    for (filter, want) in [
        (TenantAuditFilter { actor: Some("ann@EXAMPLE.com"), ..Default::default() }, vec![0]),
        (TenantAuditFilter { actor: Some(&key.to_uppercase()), ..Default::default() }, vec![1]),
        (TenantAuditFilter { actor: Some(&bea.id), ..Default::default() }, vec![3, 4]),
        (TenantAuditFilter { actor: Some(&bea.email), ..Default::default() }, vec![3]),
        (TenantAuditFilter { target_id: Some("app-1"), ..Default::default() }, vec![0, 1]),
        (TenantAuditFilter { target_id: Some("app-1"), actor: Some("master-key"), ..Default::default() }, vec![]),
        (TenantAuditFilter { action: Some("limits.update"), actor: Some("master-key"), ..Default::default() }, vec![2]),
    ] {
        let (rows, total) = db.list_audit_log_for_tenant_filtered(AuditLogOrg::Org(&org), &filter, 1, 50).await.unwrap();
        let mut ids: Vec<String> = rows.into_iter().map(|row| row.id).collect();
        ids.sort();
        assert_eq!((ids, total), (want.iter().map(|n| format!("audited-{n}-{tag}")).collect(), want.len() as u64), "{:?} {:?}", filter.actor, filter.target_id);
    }
}

/// A key has its owner and its limits from the first moment, and the window of its budget runs from then. Shared by the SQLite
/// and Postgres tests.
#[cfg(test)]
pub(crate) async fn a_key_is_made_with_all_it_has(db: &dyn DatabaseStore, tag: &str) {
    use super::traits::NewApiKey;
    use crate::management::types::{EntityType, LimitsInput};
    let now = chrono::Utc::now();
    let id = |what: &str| format!("{what}-{tag}");
    let (org, app) = org_and_app(db, &id("whole")).await;
    let owner = User {
        id: id("whole-ann"),
        email: format!("{}@example.com", id("whole-ann")),
        password_hash: None,
        role: Role::Member,
        oauth_github_id: None,
        oauth_google_id: None,
        created_at: now,
        updated_at: now,
        last_login_at: None,
        is_active: true,
        sign_in_epoch: 0,
    };
    db.create_user(&owner).await.unwrap();
    let ends = now + chrono::Duration::days(1);
    let limits = LimitsInput {
        max_budget_usd: Some(Some(5.0)),
        budget_duration: Some("1d".into()),
        allowed_models: Some(vec!["mock/image-gen".into()]),
        max_parallel_requests: Some(2),
        ..Default::default()
    };
    let (public_id, another, hash) = (id("whole-pk"), id("whole-pk-2"), id("whole-hash"));
    let new = NewApiKey {
        org_id: &org,
        app_id: &app,
        public_id: &public_id,
        name: "whole",
        key_hash: &hash,
        key_prefix: "lg-w",
        token_quota: Some(9.0),
        rpm_limit: Some(7),
        scopes: "generate",
        webhook_url: Some(""),
        expires_at: Some(ends),
        owner_user_id: Some(&owner.id),
        limits: Some((&limits, Some(ends))),
    };
    let key = db.make_api_key(&new).await.unwrap();
    assert_eq!(
        (key.owner_user_id.as_deref(), key.webhook_url.as_deref(), key.token_quota, key.rpm_limit, key.scopes.as_str()),
        (Some(owner.id.as_str()), None, Some(9.0), Some(7), "generate")
    );
    let store = db.management().unwrap();
    let held = store.get_limits(EntityType::Key, &key.id.to_string()).await.unwrap().expect("its limits");
    assert_eq!(
        (
            held.org_id.as_deref(),
            held.max_budget_usd,
            held.spend_usd,
            held.budget_reset_at.map(|at| at.timestamp()),
            held.max_parallel_requests,
            held.allowed_models
        ),
        (Some(org.as_str()), Some(5.0), 0.0, Some(ends.timestamp()), Some(2), limits.allowed_models.clone())
    );
    // A second one with the same secret is no key.
    assert!(db.make_api_key(&NewApiKey { public_id: &another, ..new }).await.is_err());
    assert_eq!(db.list_api_keys_for_app(&app, &Default::default(), 1, 50).await.unwrap().1, 1);
}

/// Keys are found by their name, their public id or what is shown of their secret, and by whether they work, and each
/// says when a request was last made with it. Shared by the SQLite and Postgres tests.
#[cfg(test)]
pub(crate) async fn a_key_is_found_and_says_when_it_was_used(db: &dyn DatabaseStore, tag: &str) {
    use super::traits::ApiKeyFilter;
    use crate::management::types::Attribution;
    let now = chrono::Utc::now();
    let id = |what: &str| format!("{what}-{tag}");
    let (org, app) = org_and_app(db, &id("found")).await;
    let (hour, past) = (chrono::Duration::hours(1), now - chrono::Duration::hours(1));
    let mut keys = std::collections::HashMap::new();
    for (name, expires_at) in [("iOS app", None), ("Nightly 100%", Some(now + hour)), ("Trial_1", Some(past)), ("Paused", None), ("Gone", Some(past))] {
        let slug = name.split([' ', '_']).next().unwrap().to_lowercase();
        let key = db
            .create_api_key_scoped(
                &org,
                &app,
                &format!("pk_{slug}_{tag}"),
                name,
                &id(&format!("hash-{slug}")),
                &format!("sk_{slug}"),
                None,
                None,
                "generate",
                None,
                expires_at,
            )
            .await
            .unwrap();
        keys.insert(name, key.id);
    }
    db.switch_api_key(&keys["Paused"], false, "master-key", true).await.unwrap();
    db.revoke_api_key(&keys["Gone"]).await.unwrap();
    for (n, name) in ["iOS app", "iOS app", "Trial_1"].iter().enumerate() {
        let request = id(&format!("used-{n}"));
        let whose = Attribution { key_id: Some(keys[name].to_string()), ..Default::default() };
        let request = crate::db::LoggedRequest {
            id: &request,
            model: "mock/v",
            provider: "mock",
            status: "completed",
            media_type: "video",
            latency_ms: 1,
            org_id: Some(&org),
            app_id: Some(&app),
            attributed: Some(&whose),
            ..Default::default()
        };
        db.log(&request).await.unwrap();
    }
    let find = async |q: Option<&str>, status: Option<KeyStatus>| {
        let (rows, total) = db.list_api_keys_for_app(&app, &ApiKeyFilter { q, status, ..Default::default() }, 1, 50).await.unwrap();
        assert!(status.is_none_or(|status| rows.iter().all(|key| key.status() == status)), "{q:?}, {status:?}");
        let mut names: Vec<String> = rows.iter().map(|key| key.name.clone()).collect();
        names.sort();
        assert_eq!(names.len() as u64, total);
        names
    };
    let all = ["Gone", "Nightly 100%", "Paused", "Trial_1", "iOS app"];
    assert_eq!(find(None, None).await, all);
    for (q, want) in
        [("IOS", &["iOS app"][..]), ("100%", &["Nightly 100%"]), ("pk_trial", &["Trial_1"]), ("SK_paus", &["Paused"]), ("_", &all), ("nobody", &[])]
    {
        assert_eq!(find(Some(q), None).await, want, "{q}");
    }
    for (status, want) in [
        (KeyStatus::Active, &["Nightly 100%", "iOS app"][..]),
        (KeyStatus::Blocked, &["Paused"]),
        (KeyStatus::Expired, &["Trial_1"]),
        (KeyStatus::Revoked, &["Gone"]),
    ] {
        assert_eq!(find(None, Some(status)).await, want, "{status:?}");
        assert!(find(Some("nobody"), Some(status)).await.is_empty());
    }
    // A page of two, of the five there are.
    let (page, total) = db.list_api_keys_for_app(&app, &ApiKeyFilter::default(), 2, 2).await.unwrap();
    assert_eq!((page.len(), total), (2, 5));
    let (rows, _) = db.list_api_keys_for_app(&app, &ApiKeyFilter::default(), 1, 50).await.unwrap();
    for key in rows {
        let used = key.last_used_at.map(|at| (chrono::Utc::now() - at).num_seconds().abs() < 60);
        assert_eq!(used, ["iOS app", "Trial_1"].contains(&key.name.as_str()).then_some(true), "{}", key.name);
    }
}

/// Uploads (migration 045, docs/uploads.md): a reservation takes its room out
/// of its owner's cap and marks the upload used; giving it back frees both; a
/// settled one holds the file's own size and is due when it was said to be.
/// An owner deleted meanwhile makes it due at once, as its own, and a file
/// that then turns up is not settled, so the caller deletes it. Shared by the
/// SQLite and Postgres tests; `tag` keeps one run's rows apart.
#[cfg(test)]
pub(crate) async fn uploads_hold_room_until_they_are_deleted(db: &dyn DatabaseStore, tag: &str) {
    use super::traits::UploadReservation::{Full, Reserved, Used};
    let day = chrono::Duration::hours(24);
    let now = chrono::Utc::now();
    let org = Organization {
        id: format!("org-up-{tag}"),
        name: "Up".into(),
        slug: format!("up-{tag}"),
        plan: "free".into(),
        status: "active".into(),
        created_at: now,
        updated_at: now,
    };
    db.create_organization(&org).await.unwrap();
    let mut apps = Vec::new();
    for n in 0..2 {
        let app = Application {
            id: format!("app-up-{tag}-{n}"),
            org_id: org.id.clone(),
            name: "a".into(),
            slug: format!("up-{tag}-{n}"),
            status: "active".into(),
            created_at: now,
            updated_at: now,
        };
        db.create_application(&app).await.unwrap();
        apps.push(app.id);
    }
    let file = |id: &str| KeptFile { url: format!("http://h/{id}"), place: Some(Place { store: "local".into(), key: format!("litegen/uploads/{id}") }) };
    let reserve = async |app: &str, id: &str, size: i64| db.reserve_upload("app", app, id, &file(id), size, day, 100).await.unwrap();
    let due = async |scope: &str, id: &str| {
        let mut got: Vec<_> = db
            .claim_tenant_file_deletions(Some((scope, id)), 100, chrono::Duration::seconds(60))
            .await
            .unwrap()
            .into_iter()
            .map(|d| (d.id, d.url, d.object_key.unwrap_or_default()))
            .collect();
        got.sort_by(|a, b| a.1.cmp(&b.1));
        got
    };

    let Reserved(first) = reserve(&apps[0], "u1", 60).await else { panic!("room for the first") };
    assert_eq!(reserve(&apps[0], "u1", 1).await, Used, "a link takes one file");
    assert_eq!(reserve(&apps[0], "u2", 41).await, Full, "60 of 100 are held");
    assert!(matches!(reserve(&apps[1], "u1", 100).await, Reserved(_)), "another app's room, and its own ids");
    assert!(db.settle_upload(first, 10).await.unwrap());
    let Reserved(second) = reserve(&apps[0], "u2", 90).await else { panic!("the first turned out to be 10 bytes") };
    assert!(db.finish_tenant_file_deletion(second).await.unwrap(), "given back");
    let Reserved(third) = reserve(&apps[0], "u2", 90).await else { panic!("with its room and its link") };
    assert!(due("app", &apps[0]).await.is_empty(), "none is due for a day");

    assert!(db.delete_application(&apps[0]).await.unwrap().is_some());
    let due_with_it = |id: i64, upload: &str| (id, format!("http://h/{upload}"), format!("litegen/uploads/{upload}"));
    assert_eq!(due("app", &apps[0]).await, [due_with_it(first, "u1"), due_with_it(third, "u2")], "due with the app");
    assert!(!db.settle_upload(third, 90).await.unwrap(), "a file that arrives now is the caller's to delete");

    assert!(db.delete_organization(&org.id, None).await.unwrap());
    assert_eq!(due("org", &org.id).await.into_iter().map(|(_, url, _)| url).collect::<Vec<_>>(), ["http://h/u1"], "an org takes its apps' uploads");
    for id in [first, third] {
        db.finish_tenant_file_deletion(id).await.unwrap();
    }
}

/// A row says where each of its files is, and how many a delete couldn't reach. Serving one goes by the files its row
/// names, until they are deleted. A deleted app's files are queued with their places, and one queued for later is nobody's
/// until then. Shared by the SQLite and Postgres tests; `tag` keeps one run's rows apart.
#[cfg(test)]
pub(crate) async fn a_kept_file_is_known_by_its_place(db: &dyn DatabaseStore, tag: &str) {
    use super::traits::JobEnd;
    let (org, app) = org_and_app(db, &format!("place-{tag}")).await;
    let ids = ["kept", "deleted", "half"].map(|n| format!("place-{n}-{tag}"));
    let file = |id: &str| KeptFile {
        url: format!("https://old.example/{id}/model.glb"),
        place: Some(Place { store: "s3:ours".into(), key: format!("litegen/3d/{id}/model.glb") }),
    };
    let named = async |id: &str| db.generation_file_access(id).await.unwrap().expect("its row").files;
    for id in &ids {
        job_of(db, (&org, &app), None, id).await;
        let kept = file(id);
        let vendors = serde_json::json!({ "kind": "preview", "url": "https://cdn.vendor.example/p.png", "kept": false });
        let metadata = serde_json::json!({ "assets": [{ "kind": "mesh", "url": kept.url, "place": kept.place }, vendors] });
        let end = JobEnd {
            status: GenerationStatus::Completed,
            progress: Some(100),
            result_url: Some(&kept.url),
            failure: None,
            metadata: Some(&metadata),
            yields_to: None,
        };
        db.end_job(id, &end).await.unwrap();
        assert_eq!(named(id).await, [kept]);
    }
    for (id, left, says) in [(&ids[1], 0, None), (&ids[2], 2, Some(2))] {
        db.mark_files_deleted(id, chrono::Utc::now(), "deleted", left).await.unwrap();
        let row = db.get_generation(id).await.unwrap().unwrap();
        assert_eq!((row.files_deleted_at.is_some(), row.files_left), (true, says));
        assert!(named(id).await.is_empty(), "its files were deleted");
    }

    let hold = chrono::Duration::seconds(60);
    let places = |queued: &[super::TenantFileDeletion]| {
        queued.iter().map(|d| (d.generation_id.clone(), d.file(&crate::store::LocalModel3dStorage::new("no-such-folder", String::new())))).collect::<Vec<_>>()
    };
    assert!(db.delete_application(&app).await.unwrap().is_some());
    let queued = db.claim_tenant_file_deletions(Some(("app", &app)), 10, hold).await.unwrap();
    assert_eq!(places(&queued), [(ids[0].clone(), file(&ids[0]))]);

    let unplaced = KeptFile { url: "https://old.example/x".into(), place: None };
    let later = db.record_tenant_file_deletions("generation", &app, &ids[0], &[file(&ids[0]), unplaced.clone()], hold).await.unwrap();
    assert_eq!(places(&later), [(ids[0].clone(), file(&ids[0])), (ids[0].clone(), unplaced)]);
    let due = async || {
        db.claim_tenant_file_deletions(Some(("generation", &app)), 10, hold).await.unwrap().into_iter().map(|d| (d.id, d.attempts)).collect::<Vec<_>>()
    };
    assert!(due().await.is_empty(), "not for a minute");
    assert!(db.retry_tenant_file_deletion(later[1].id, later[1].attempts, -hold, "its minute is over").await.unwrap());
    assert_eq!(due().await, [(later[1].id, 1)]);
    for d in queued.iter().chain(&later) {
        db.finish_tenant_file_deletion(d.id).await.unwrap();
    }
}

/// An org with one app: (org id, app id).
#[cfg(test)]
async fn org_and_app(db: &dyn DatabaseStore, name: &str) -> (String, String) {
    let now = chrono::Utc::now();
    let org = Organization {
        id: format!("org-{name}"),
        name: name.into(),
        slug: format!("org-{name}"),
        plan: "free".into(),
        status: "active".into(),
        created_at: now,
        updated_at: now,
    };
    db.create_organization(&org).await.unwrap();
    let app = Application {
        id: format!("app-{name}"),
        org_id: org.id.clone(),
        name: name.into(),
        slug: format!("app-{name}"),
        status: "active".into(),
        created_at: now,
        updated_at: now,
    };
    db.create_application(&app).await.unwrap();
    (org.id, app.id)
}

/// A key of `app`, with `webhook` as its webhook_url.
#[cfg(test)]
async fn key_of(db: &dyn DatabaseStore, (org, app): (&str, &str), name: &str, webhook: Option<&str>) -> uuid::Uuid {
    db.create_api_key_scoped(org, app, &format!("pk-{name}"), name, &format!("hash-{name}"), "lg-k", None, None, "generate,read", webhook, None)
        .await
        .unwrap()
        .id
}

/// A job of `key`'s in `app`, taken by its vendor.
#[cfg(test)]
async fn job_of(db: &dyn DatabaseStore, (org, app): (&str, &str), key: Option<&uuid::Uuid>, id: &str) {
    use super::traits::{JobStart, NewJob};
    let job = NewJob {
        id,
        attributed: &crate::management::types::Attribution { key_id: key.map(|k| k.to_string()), ..Default::default() },
        model: "mock/v",
        provider: "mock",
        media_type: "video",
        provider_job_id: Some("j"),
        cost_usd: 0.0,
        org_id: Some(org),
        app_id: Some(app),
        metadata: &serde_json::json!({}),
        start: JobStart::Submitted { latency_ms: 1, metadata: None },
    };
    db.record_job(&job).await.unwrap();
}

/// An attempt to deliver `generation`'s webhook, answered with `reply`.
#[cfg(test)]
fn attempt_for(key: &uuid::Uuid, generation: &str, id: &str, reply: &str) -> WebhookDelivery {
    WebhookDelivery {
        id: id.into(),
        key_id: key.to_string(),
        generation_id: generation.into(),
        url: "https://hooks.example/h".into(),
        attempt_number: 1,
        status_code: Some(500),
        success: false,
        response_body: Some(reply.into()),
        error_message: Some(reply.into()),
        payload_json: "{}".into(),
        created_at: chrono::Utc::now(),
        delivery_id: None,
        left_out: Vec::new(),
    }
}

/// A vendor's failure, a webhook's reply or a prompt can hold U+0000, which Postgres's text can't. Each is stored
/// without it, on both databases: a job whose failure quotes one still ends (and is refunded), and a request that carried one
/// still leaves its row. Shared by the SQLite and Postgres tests; `tag` keeps one run's rows apart.
#[cfg(test)]
pub(crate) async fn text_from_outside_is_stored_without_nul(db: &dyn DatabaseStore, tag: &str) {
    use super::traits::{JobEnd, JobEnded, OutboxAttempt, OutboxOutcome, RequestLogFilter};
    let (org, app) = org_and_app(db, &format!("nul-{tag}")).await;
    let here = (org.as_str(), app.as_str());
    let key = key_of(db, here, &format!("nul-{tag}"), Some("https://hooks.example/h")).await;
    let id = |what: &str| format!("{what}-{tag}");
    let (said, kept) = ("refused: a \u{0}cube\u{0}", "refused: a cube");

    // A job's end, and the delivery that tells of it.
    let ended = id("ended");
    job_of(db, here, Some(&key), &ended).await;
    let failure = said.into();
    let end = JobEnd { status: GenerationStatus::Failed, progress: None, result_url: None, failure: Some(&failure), metadata: None, yields_to: None };
    match db.end_job(&ended, &end).await.expect("the job ends") {
        JobEnded::Here { row, .. } => assert_eq!(row.error_message.as_deref(), Some(kept)),
        other => panic!("the job is still in flight: {other:?}"),
    }
    let hold = chrono::Duration::seconds(60);
    let delivery = db.claim_webhook_delivery_of(&ended, "nul-test", hold).await.unwrap().expect("a delivery was recorded");
    let attempt = OutboxAttempt { attempts: 1, outcome: OutboxOutcome::Failed, status_code: Some(500), error: Some(said), payload_json: Some(said) };
    assert!(db.finish_webhook_attempt(&delivery.id, "nul-test", &attempt).await.expect("the attempt is settled"));
    let settled = db.webhook_outbox_of(&ended).await.unwrap().unwrap();
    assert_eq!((settled.last_error.as_deref(), settled.payload_json.as_deref()), (Some(kept), Some(kept)));
    let sent = id("wh");
    db.insert_webhook_delivery(&attempt_for(&key, &ended, &sent, said)).await.expect("the attempt is listed");
    let (attempts, _) = db.list_webhook_deliveries(&key.to_string(), 1, 10).await.unwrap();
    assert_eq!(attempts.iter().map(|a| (a.response_body.as_deref(), a.error_message.as_deref())).collect::<Vec<_>>(), [(Some(kept), Some(kept))]);

    // A poll that found it still running, with something to say.
    let running = id("running");
    job_of(db, here, None, &running).await;
    db.update_generation_if_active(&running, "processing", 10, None, Some(said), None, None).await.expect("the poll is recorded");
    assert_eq!(db.get_generation(&running).await.unwrap().unwrap().error_message.as_deref(), Some(kept));

    // A request: its log row, its prompt and what the caller tagged it with.
    let request = id("request");
    let tagged = serde_json::json!({ "shop": "a\u{0}b", "campaign": "spring" });
    db.log_request(&request, "mock/x", "mock", "failed", "image", 0.0, 1, Some(said), Some(&tagged), Some(&org), Some(&app))
        .await
        .expect("the request is logged");
    db.update_request_log_status(&request, "failed", Some(said)).await.expect("and its outcome");
    let artifact = RequestArtifact {
        request_id: request.clone(),
        media_type: "image".into(),
        prompt: Some(said.into()),
        negative_prompt: Some(said.into()),
        params_json: None,
        refs_meta_json: None,
        output_kind: "error".into(),
        output_value: None,
        output_mime: None,
        output_truncated: false,
        error_message: Some(said.into()),
        created_at: chrono::Utc::now(),
        org_id: Some(org.clone()),
        app_id: Some(app.clone()),
    };
    db.insert_request_artifact(&artifact).await.expect("and its prompt");
    let got = db.get_request_artifact(&request).await.unwrap().expect("the artifact");
    assert_eq!([got.prompt, got.negative_prompt, got.error_message], [Some(kept.to_string()), Some(kept.to_string()), Some(kept.to_string())]);

    // Its tag breaks nobody's filter.
    let plain = id("plain");
    db.log_request(&plain, "mock/x", "mock", "completed", "image", 0.0, 1, None, Some(&serde_json::json!({ "shop": "b" })), Some(&org), Some(&app))
        .await
        .unwrap();
    let metadata = [("shop".to_string(), "b".to_string())];
    let filter = RequestLogFilter { metadata: &metadata, ..Default::default() };
    let (rows, total) = db.get_request_logs_for_tenant_filtered(&org, None, &filter, 1, 10).await.expect("the filter reads past it");
    assert_eq!((rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), total), (vec![plain.as_str()], 1));
    assert_eq!(db.get_stats_for_tenant(&org, None, None, &metadata, 30).await.expect("and so do the stats").total_requests, 1);

    // The error of a file that couldn't be deleted.
    let unplaced = KeptFile { url: "http://h/f".into(), place: None };
    db.record_tenant_file_deletions("app", &app, &ended, &[unplaced], chrono::Duration::zero()).await.unwrap();
    let file = db.claim_tenant_file_deletions(Some(("app", &app)), 1, hold).await.unwrap().remove(0);
    assert!(db.retry_tenant_file_deletion(file.id, file.attempts, hold, said).await.expect("the failed delete is noted"));
    db.finish_tenant_file_deletion(file.id).await.unwrap();
}

/// A key's requests per minute read back as they were set, up to the most the API takes. On SQLite a limit over
/// 2,147,483,647 was saved and could then not be read, and neither could any list with that key in it.
#[cfg(test)]
pub(crate) async fn a_key_reads_back_any_limit_it_was_given(db: &dyn DatabaseStore, tag: &str) {
    let (org, app) = org_and_app(db, &format!("rpm-{tag}")).await;
    let limits = [None, Some(60), Some(i32::MAX as u32), Some(i32::MAX as u32 + 1), Some(u32::MAX)];
    for (n, limit) in limits.into_iter().enumerate() {
        let name = format!("rpm-{n}-{tag}");
        let key = db
            .create_api_key_scoped(&org, &app, &format!("pk-{name}"), &name, &format!("hash-{name}"), "lg-r", None, limit, "generate", None, None)
            .await
            .unwrap_or_else(|e| panic!("{limit:?}: {e}"));
        assert_eq!(key.rpm_limit, limit);
        let found = db.lookup_api_key_with_owner(&format!("hash-{name}"), None).await.unwrap().expect("the key signs in").key;
        assert_eq!(found.rpm_limit, limit);
    }
    let listed = db.list_api_keys_for_app(&app, &Default::default(), 1, 100).await.expect("the app's keys are listed").0;
    assert_eq!(listed.len(), limits.len());
    let raise = |to: u32| UpdateApiKeyRequest {
        rpm_limit: Some(Some(to)),
        name: None,
        token_quota: None,
        scopes: None,
        webhook_url: None,
        expires_at: None,
        is_active: None,
    };
    let changed = db.update_api_key(&listed[0].id, &raise(u32::MAX), crate::db::KeyWriter::MASTER).await.unwrap().expect("the key");
    assert_eq!(changed.rpm_limit, Some(u32::MAX));
}

/// An account is found by the GitHub or the Google account linked to it, each by its own id. Nothing else ran these
/// two on Postgres: social sign-in needs a provider to come back from.
#[cfg(test)]
pub(crate) async fn an_account_is_found_by_the_login_linked_to_it(db: &dyn DatabaseStore, tag: &str) {
    let now = chrono::Utc::now();
    let id = |what: &str| format!("{what}-{tag}");
    for who in ["linked", "other"] {
        let user = User {
            id: id(who),
            email: format!("{}@example.com", id(who)),
            password_hash: None,
            role: Role::Member,
            oauth_github_id: None,
            oauth_google_id: None,
            created_at: now,
            updated_at: now,
            last_login_at: None,
            is_active: true,
            sign_in_epoch: 0,
        };
        db.create_user(&user).await.unwrap();
    }
    for (who, provider, login) in [("linked", "github", "gh-1"), ("linked", "google", "go-1"), ("other", "google", "go-2")] {
        db.link_oauth(&id(who), provider, &id(login)).await.unwrap();
    }
    for (provider, login, who) in [
        ("github", "gh-1", Some("linked")),
        ("google", "go-1", Some("linked")),
        ("google", "go-2", Some("other")),
        ("google", "gh-1", None),
        ("github", "nobody", None),
    ] {
        let found = db.get_user_by_oauth(provider, &id(login)).await.unwrap();
        assert_eq!(found.map(|u| u.id), who.map(id), "{provider} {login}");
    }
}

/// A suspended organization is one wherever it is asked about: with the key or
/// the person that acts in it, and in a list. Shared by the SQLite and Postgres
/// tests.
#[cfg(test)]
pub(crate) async fn a_suspension_is_told_with_whoever_acts_there(db: &dyn DatabaseStore, tag: &str) {
    let now = chrono::Utc::now();
    let id = |what: &str| format!("{what}-{tag}");
    let org = |name: &str, age: i64| Organization {
        id: id(name),
        name: "a".into(),
        slug: id(name),
        plan: "free".into(),
        status: "active".into(),
        created_at: now - chrono::Duration::hours(age),
        updated_at: now,
    };
    let (first, second) = (org("sus-first", 2), org("sus-second", 1));
    let user = User {
        id: id("sus-ann"),
        email: format!("{}@example.com", id("sus-ann")),
        password_hash: None,
        role: Role::Member,
        oauth_github_id: None,
        oauth_google_id: None,
        created_at: now,
        updated_at: now,
        last_login_at: None,
        is_active: true,
        sign_in_epoch: 0,
    };
    db.create_user(&user).await.unwrap();
    for (org, role) in [(&first, Role::Admin), (&second, Role::Owner)] {
        db.create_organization(org).await.unwrap();
        db.add_org_member(&org.id, &user.id, role).await.unwrap();
    }
    let app =
        Application { id: id("sus"), org_id: first.id.clone(), name: "a".into(), slug: id("sus"), status: "active".into(), created_at: now, updated_at: now };
    db.create_application(&app).await.unwrap();
    db.create_api_key_scoped(&first.id, &app.id, &id("pub-sus"), "k", &id("hash-sus"), "lg-x", None, None, "generate", None, None).await.unwrap();
    let of_the_key = async || {
        let found = db.lookup_api_key_with_owner(&id("hash-sus"), None).await.unwrap().unwrap().suspended;
        assert_eq!(found, key_owner_by_lookups(db, &id("hash-sus"), None).await.unwrap().unwrap().suspended);
        found
    };
    let stands = async |org: Option<&str>| db.standing(&user.id, org).await.unwrap();
    let there = |org: &Organization, role: Role, suspended: Option<Suspension>| Some(crate::db::traits::Standing { org_id: org.id.clone(), role, suspended });

    assert_eq!((of_the_key().await, stands(None).await), (None, there(&first, Role::Admin, None)), "the first they joined");
    assert_eq!(stands(Some(&second.id)).await, there(&second, Role::Owner, None));
    assert_eq!(stands(Some("nobodys")).await, None);
    assert_eq!(db.standing("nobody", None).await.unwrap(), None);
    assert_eq!(db.suspend_organization("nobodys", None).await.unwrap(), None);

    let begun = db.suspend_organization(&first.id, None).await.unwrap().expect("it is there");
    assert_eq!((&begun.reason, (begun.at - now).num_seconds().abs() < 60), (&None, true), "{begun:?}");
    let again = db.suspend_organization(&first.id, Some("an open invoice")).await.unwrap().unwrap();
    assert_eq!(again, Suspension { at: begun.at, reason: Some("an open invoice".into()) }, "it began when it began");
    let told = Some(again.clone());
    assert_eq!(
        (of_the_key().await, stands(None).await, stands(Some(&first.id)).await),
        (told.clone(), there(&first, Role::Admin, told.clone()), there(&first, Role::Admin, told.clone()))
    );
    assert_eq!(stands(Some(&second.id)).await, there(&second, Role::Owner, None), "the other goes on");
    let among = db.suspensions_of(&[first.id.clone(), second.id.clone(), "nobodys".into()]).await.unwrap();
    assert_eq!(among.into_iter().collect::<Vec<_>>(), [(first.id.clone(), again.clone())]);
    assert!(db.suspensions_of(&[]).await.unwrap().is_empty());
    assert_eq!(db.get_organization(&first.id).await.unwrap().unwrap().status, "suspended");

    assert_eq!(db.resume_organization(&first.id).await.unwrap(), told, "what it was");
    assert_eq!(db.resume_organization(&first.id).await.unwrap(), None);
    assert_eq!((of_the_key().await, stands(None).await), (None, there(&first, Role::Admin, None)));
    assert_eq!(db.get_organization(&first.id).await.unwrap().unwrap().status, "active");
}

/// The budgets of a deleted app and of its keys go with it, and an org's (its own, and what the gateway's operator let it use)
/// with all of its apps', keys', members' and end users'; another org's stay. A webhook attempt that was under way while they were deleted is recorded for nobody.
#[cfg(test)]
pub(crate) async fn a_deleted_tenant_leaves_no_budget_and_no_webhook_attempt(db: &dyn DatabaseStore, tag: &str) {
    use crate::management::types::{end_user_entity_id, member_entity_id, EntityLimits, EntityType};
    let now = chrono::Utc::now();
    let budgets = db.management().unwrap();
    let left = async |org: &str| {
        let mut left: Vec<String> = budgets.list_limits(Some(org), None, &[], 1, 200).await.unwrap().0.into_iter().map(|l| l.entity_id).collect();
        left.sort();
        left
    };
    let mut orgs = Vec::new();
    for which in ["going", "staying"] {
        let (org, first) = org_and_app(db, &format!("{which}-{tag}")).await;
        let second = Application {
            id: format!("app-2-{which}-{tag}"),
            org_id: org.clone(),
            name: "2".into(),
            slug: format!("app-2-{which}-{tag}"),
            status: "active".into(),
            created_at: now,
            updated_at: now,
        };
        db.create_application(&second).await.unwrap();
        let keys =
            [key_of(db, (&org, &first), &format!("1-{which}-{tag}"), None).await, key_of(db, (&org, &second.id), &format!("2-{which}-{tag}"), None).await];
        let of_org = [
            (EntityType::Org, org.clone()),
            (EntityType::OrgCap, org.clone()),
            (EntityType::Member, member_entity_id(&org, "ann")),
            (EntityType::EndUser, end_user_entity_id(&org, "ann@example.com")),
        ];
        let of_apps = [
            (EntityType::App, first.clone()),
            (EntityType::App, second.id.clone()),
            (EntityType::Key, keys[0].to_string()),
            (EntityType::Key, keys[1].to_string()),
        ];
        for (entity_type, entity_id) in of_org.into_iter().chain(of_apps) {
            let limits = EntityLimits {
                entity_type,
                entity_id,
                org_id: Some(org.clone()),
                max_budget_usd: Some(5.0),
                soft_budget_usd: None,
                budget_duration: None,
                spend_usd: 0.0,
                budget_reset_at: None,
                budget_day: None,
                soft_budget_alerted_at: None,
                hard_budget_alerted_at: None,
                allowed_models: None,
                max_parallel_requests: None,
                rpm_limit: None,
                metadata: None,
                follows_default: false,
                created_at: now,
                updated_at: now,
                entity_name: None,
                left_out: Vec::new(),
            };
            assert!(budgets.insert_limits(&limits).await.unwrap());
        }
        orgs.push((org, [first, second.id], keys));
    }
    let (org, apps, keys) = orgs.remove(0);
    let everything = left(&orgs[0].0).await;
    assert_eq!(everything.len(), 8);

    let job = format!("job-{tag}");
    job_of(db, (&org, &apps[0]), Some(&keys[0]), &job).await;
    assert!(db.delete_application(&apps[0]).await.unwrap().is_some());
    let mut others =
        vec![org.clone(), org.clone(), member_entity_id(&org, "ann"), end_user_entity_id(&org, "ann@example.com"), apps[1].clone(), keys[1].to_string()];
    others.sort();
    assert_eq!(left(&org).await, others, "the app's budget and its key's are gone");
    // Refused, or nothing to record it for: either way it leaves no row.
    let _ = db.insert_webhook_delivery(&attempt_for(&keys[0], &job, &format!("wh-late-{tag}"), "no")).await;
    assert_eq!(db.list_webhook_deliveries(&keys[0].to_string(), 1, 10).await.unwrap().1, 0, "an attempt of a deleted app's");

    assert!(db.delete_organization(&org, None).await.unwrap());
    assert_eq!(left(&org).await, Vec::<String>::new(), "nothing of the org's is left");
    assert_eq!(left(&orgs[0].0).await, everything, "and all of the other's is");
}

/// Migration 050: a gateway alert waits in the outbox as a job's webhook does.
/// The replica that raised it claims it at once and any other once its grace
/// is over, what it sends comes with the claim, a failed attempt leaves it to
/// be sent again, and it goes with the org it is about.
#[cfg(test)]
pub(crate) async fn an_alert_waits_in_the_outbox(db: &dyn DatabaseStore, tag: &str) {
    use super::traits::{OutboxAlert, OutboxAttempt, OutboxOutcome};
    use chrono::Duration;
    let now = chrono::Utc::now();
    let id = |what: &str| format!("{what}-{tag}");
    let org = Organization {
        id: id("alerted"),
        name: id("alerted"),
        slug: id("alerted"),
        plan: "free".into(),
        status: "active".into(),
        created_at: now,
        updated_at: now,
    };
    db.create_organization(&org).await.unwrap();
    let alert = OutboxAlert { event: "budget.soft_limit_reached".into(), payload_json: r#"{"spend_usd":5.0}"#.into() };
    let (first, second, hold) = (id("whd-1"), id("whd-2"), Duration::seconds(60));
    assert!(db.queue_webhook_alert(&first, Some(&org.id), &alert, Duration::seconds(30)).await.unwrap());
    let again = OutboxAlert { event: "vendor.failing".into(), payload_json: "{}".into() };
    assert!(!db.queue_webhook_alert(&first, None, &again, Duration::seconds(-1)).await.unwrap(), "the first of that id stays");
    assert!(db.queue_webhook_alert(&second, None, &alert, Duration::seconds(-1)).await.unwrap());

    let due = db.claim_due_webhook_deliveries(&id("another"), 1000, 1000, hold).await.unwrap();
    assert!(!due.iter().any(|d| d.id == first), "it is the raising replica's for its grace");
    let taken = due.iter().find(|d| d.id == second).expect("one that is due is anybody's");
    assert_eq!((&taken.alert, &taken.org_id, taken.attempts), (&Some(alert.clone()), &None, 0));

    let mine = db.claim_webhook_delivery_of(&first, &id("raiser"), hold).await.unwrap().expect("within its grace");
    assert_eq!((&mine.alert, mine.org_id.as_deref()), (&Some(alert), Some(org.id.as_str())));
    let failed =
        OutboxAttempt { attempts: 1, outcome: OutboxOutcome::Retry { after: Duration::seconds(-1) }, status_code: Some(503), error: None, payload_json: None };
    assert!(db.finish_webhook_attempt(&first, &id("raiser"), &failed).await.unwrap());
    let again = db.claim_due_webhook_deliveries(&id("another"), 1000, 1000, hold).await.unwrap();
    assert!(again.iter().any(|d| d.id == first && d.attempts == 1 && d.alert == mine.alert), "{again:?}");

    db.delete_organization(&org.id, None).await.unwrap();
    assert_eq!(db.webhook_outbox_of(&first).await.unwrap(), None, "gone with its org");
    // So no dispatcher of another test's finds it.
    let done = OutboxAttempt { attempts: 1, outcome: OutboxOutcome::Delivered, status_code: Some(200), error: None, payload_json: None };
    assert!(db.finish_webhook_attempt(&second, &id("another"), &done).await.unwrap());
}

/// Once a generation is deleted, nothing of what was asked for is left in the webhook log: a delivery keeps the payload
/// it sent last, and an attempt sent from memory, or before 029, its own. What became of the job stays readable there.
#[cfg(test)]
pub(crate) async fn a_deleted_generations_request_leaves_the_webhook_log(db: &dyn DatabaseStore, tag: &str) {
    use super::traits::{OutboxAttempt, OutboxOutcome};
    let (org, app) = org_and_app(db, &format!("log-{tag}")).await;
    let key = key_of(db, (&org, &app), &format!("log-{tag}"), Some("https://hooks.example/x")).await;
    let ids = [format!("g-gone-{tag}"), format!("g-stays-{tag}")];
    for id in &ids {
        job_of(db, (&org, &app), Some(&key), id).await;
        db.update_generation_if_active(id, "completed", 100, None, None, Some(chrono::Utc::now()), None).await.unwrap();
        let sent =
            serde_json::json!({ "id": id, "status": "completed", "metadata": { "request": { "prompt": "a secret garden" }, "customer": "ann" } }).to_string();
        let delivery = db.claim_webhook_delivery_of(id, "replica", chrono::Duration::seconds(30)).await.unwrap().expect("its end is to be delivered");
        let answered = OutboxAttempt { attempts: 1, outcome: OutboxOutcome::Delivered, status_code: Some(200), error: None, payload_json: Some(&sent) };
        assert!(db.finish_webhook_attempt(&delivery.id, "replica", &answered).await.unwrap());
        db.insert_webhook_delivery(&WebhookDelivery { payload_json: sent, ..attempt_for(&key, id, &format!("at-{id}"), "ok") }).await.unwrap();
    }

    db.redact_generation_request(&ids[0]).await.unwrap();
    let (attempts, _) = db.list_webhook_deliveries(&key.to_string(), 1, 10).await.unwrap();
    for (id, kept) in ids.iter().zip([false, true]) {
        let last = db.webhook_outbox_of(id).await.unwrap().unwrap().payload_json.expect("the payload sent last");
        let own = &attempts.iter().find(|a| a.generation_id == *id).expect("its attempt").payload_json;
        for (what, payload) in [("the delivery", &last), ("the attempt", own)] {
            assert_eq!(payload.contains("a secret garden"), kept, "{what} of {id}: {payload}");
            assert!(payload.contains("completed") && payload.contains("ann"), "{what} of {id} says what became of it: {payload}");
        }
    }
}

/// A list has each text of a row up to a size, and names those it left out; a
/// row by itself has them. Shared by the SQLite and Postgres tests; `tag` keeps
/// one run's rows apart.
#[cfg(test)]
pub(crate) async fn a_list_names_what_it_left_out(db: &dyn DatabaseStore, tag: &str) {
    use super::traits::{AuditLogOrg, JobStart, NewJob, RequestLogFilter, TenantAuditFilter};
    use crate::management::types::{EndUser, EntityLimits, EntityType};
    use serde_json::json;
    let now = chrono::Utc::now();
    let id = |what: &str| format!("{what}-{tag}");
    let text = |kib: usize| "x".repeat(kib * 1024);
    let long = "\u{e9}".repeat(300);
    let cut = format!("{}…", "\u{e9}".repeat(255));
    let org =
        Organization { id: id("large"), name: long.clone(), slug: id("large"), plan: "free".into(), status: "active".into(), created_at: now, updated_at: now };
    db.create_organization(&org).await.unwrap();
    let app = Application {
        id: id("large-app"),
        org_id: org.id.clone(),
        name: long.clone(),
        slug: id("large-app"),
        status: "active".into(),
        created_at: now,
        updated_at: now,
    };
    db.create_application(&app).await.unwrap();
    let listed = db.list_apps_for_org(&org.id, 1, 100).await.unwrap().0.remove(0);
    assert_eq!((&listed.name, &*listed.left_out), (&cut, &["name".to_string()][..]), "a name is cut, and says so");
    assert_eq!(db.get_application(&app.id).await.unwrap().unwrap().name, long);

    // What a job's row holds, what its list leaves out of it, and what it keeps.
    let jobs = [
        ("small", json!({ "request": { "prompt": "a fox" }, "end_user": "ann" }), "", vec!["end_user", "request"]),
        ("asked", json!({ "request": { "prompt": text(20) }, "end_user": "ann" }), "metadata.request", vec!["end_user"]),
        ("each", json!({ "request": { "prompt": text(10) }, "source": { "url": text(20) } }), "", vec!["request", "source"]),
        ("rest", json!({ "request": { "prompt": "a fox" }, "source": { "url": text(40) } }), "metadata", vec![]),
        ("no-request", json!({ "source": { "url": text(20) } }), "", vec!["source"]),
    ];
    for (name, metadata, ..) in &jobs {
        let job = NewJob {
            id: &id(name),
            attributed: &Default::default(),
            model: "mock/v",
            provider: "mock",
            media_type: "video",
            provider_job_id: None,
            cost_usd: 0.0,
            org_id: Some(&org.id),
            app_id: Some(&app.id),
            metadata,
            start: JobStart::Submitted { latency_ms: 1, metadata: None },
        };
        db.record_job(&job).await.unwrap();
    }
    // A text with U+0000 in it, from before that was refused: Postgres can't
    // read the JSON, and leaves out all of it.
    db.update_generation_metadata(&id("no-request"), &json!({ "request": { "prompt": format!("{}\0", text(20)) }, "source": 1 })).await.unwrap();
    let ids: Vec<String> = jobs.iter().map(|(name, ..)| id(name)).collect();
    let (page, total) = db.list_generations_page(&org.id, None, &Default::default(), 1, 50).await.unwrap();
    assert_eq!(total, jobs.len() as u64);
    for rows in [page, db.listed_generations(&ids).await.unwrap()] {
        let rows: Vec<Generation> = rows.into_iter().map(super::GenerationText::read).collect();
        assert_eq!(rows.len(), jobs.len());
        for (name, whole, left_out, keeps) in jobs.iter().filter(|(name, ..)| *name != "no-request") {
            let row = rows.iter().find(|row| row.id == id(name)).unwrap();
            assert_eq!(row.left_out.join(" "), *left_out, "{name}");
            let kept: Vec<&String> = row.metadata.iter().flat_map(|m| m.as_object().unwrap().keys()).collect();
            assert_eq!(kept, *keeps, "{name}");
            let alone = db.get_generation(&id(name)).await.unwrap().unwrap();
            assert_eq!((alone.metadata.as_ref(), alone.left_out.len()), (Some(whole), 0), "{name} by itself is whole");
        }
        let nul = rows.iter().find(|row| row.id == id("no-request")).unwrap();
        assert!(nul.left_out[0].starts_with("metadata") && nul.metadata.as_ref().is_none_or(|m| m.get("request").is_none()), "{:?}", nul.left_out);
    }

    let large = json!({ "note": text(20) }).to_string();
    db.log_request(&id("logged"), "mock/v", "mock", "failed", "video", 0.0, 1, Some(&large), None, Some(&org.id), Some(&app.id)).await.unwrap();
    let logs = async |filter: RequestLogFilter<'_>| {
        db.get_request_logs_for_tenant_filtered(&org.id, None, &filter, 1, 50).await.unwrap().0.into_iter().find(|row| row.id == id("logged")).unwrap()
    };
    let (listed, alone) = (logs(RequestLogFilter::default()).await, logs(RequestLogFilter { id: Some(&id("logged")), ..Default::default() }).await);
    assert_eq!((listed.error, listed.left_out), (None, vec!["error".to_string()]));
    assert_eq!((alone.error, alone.left_out), (Some(large.clone()), vec![]));

    let entry = AuditLogEntry {
        id: id("entry"),
        actor_key_id: None,
        actor_user_id: None,
        actor_label: long.clone(),
        action: "end_user.update".into(),
        target_type: "end_user".into(),
        target_id: "e".into(),
        before_json: Some(large.clone()),
        after_json: Some("{}".into()),
        created_at: now,
        org_id: Some(org.id.clone()),
        left_out: vec![],
    };
    db.insert_audit_log(&entry).await.unwrap();
    let audit =
        async |filter: TenantAuditFilter<'_>| db.list_audit_log_for_tenant_filtered(AuditLogOrg::Org(&org.id), &filter, 1, 50).await.unwrap().0.remove(0);
    let (listed, alone) = (audit(TenantAuditFilter::default()).await, audit(TenantAuditFilter { id: Some(&entry.id), ..Default::default() }).await);
    assert_eq!(
        (listed.actor_label, listed.before_json, listed.after_json.as_deref(), listed.left_out),
        (cut.clone(), None, Some("{}"), vec!["actor_label".to_string(), "before_json".to_string()])
    );
    assert_eq!((alone.actor_label, alone.before_json, alone.left_out), (long.clone(), Some(large.clone()), vec![]));

    let store = db.management().unwrap();
    let notes = crate::types::free_json::FreeJson::stored(large.clone());
    let user = EndUser {
        id: "e".into(),
        org_id: org.id.clone(),
        alias: Some(long.clone()),
        blocked: false,
        metadata: notes.clone(),
        created_at: now,
        updated_at: now,
        last_seen_at: None,
        left_out: vec![],
    };
    assert!(store.insert_end_user(&user).await.unwrap());
    let listed = store.list_end_users(&org.id, 1, 50).await.unwrap().0.remove(0);
    assert_eq!((listed.alias, listed.metadata, listed.left_out), (Some(cut), None, vec!["alias".to_string(), "metadata".to_string()]));
    let alone = store.get_end_user(&org.id, "e").await.unwrap().unwrap();
    assert_eq!((alone.alias, alone.metadata, alone.left_out), (Some(long), notes.clone(), vec![]));
    let limits: EntityLimits = serde_json::from_value(json!({
        "entity_type": "app", "entity_id": app.id, "org_id": org.id, "spend_usd": 1.0, "metadata": { "note": text(20) },
        "allowed_models": vec!["mock/a-model-of-some-length"; 1000], "created_at": now, "updated_at": now,
    }))
    .unwrap();
    assert!(store.insert_limits(&limits).await.unwrap());
    let rows = store.list_limits(Some(&org.id), Some(EntityType::App), &[], 1, 50).await.unwrap().0;
    for listed in rows.into_iter().chain(store.limits_of(EntityType::App, std::slice::from_ref(&app.id)).await.unwrap()) {
        assert_eq!(
            (listed.metadata, listed.allowed_models.map(|m| m.len()), listed.left_out),
            (None, Some(1000), vec!["metadata".to_string()]),
            "an allowlist has room for every model"
        );
    }
    assert_eq!(store.get_limits(EntityType::App, &app.id).await.unwrap().unwrap().metadata, notes);
}

/// What litegen reads of many jobs for itself, to poll them or to stop them, has
/// all that it needs of each and not what was asked for, which is most of a row.
/// The one job, read by itself, has that too. Shared by the SQLite and Postgres
/// tests.
#[cfg(test)]
pub(crate) async fn jobs_are_taken_without_what_was_asked_for(db: &dyn DatabaseStore, tag: &str) {
    use super::traits::{JobStart, NewJob};
    use serde_json::json;
    let now = chrono::Utc::now();
    let id = |what: &str| format!("{what}-{tag}");
    let org = Organization {
        id: id("unasked"),
        name: "a".into(),
        slug: id("unasked"),
        plan: "free".into(),
        status: "active".into(),
        created_at: now,
        updated_at: now,
    };
    db.create_organization(&org).await.unwrap();
    let app = Application {
        id: id("unasked"),
        org_id: org.id.clone(),
        name: "a".into(),
        slug: id("unasked"),
        status: "active".into(),
        created_at: now,
        updated_at: now,
    };
    db.create_application(&app).await.unwrap();
    let needed = json!({
        "vendor_account": "platform", "vendor_model": "v/model", "keep_outputs": false, "requested_formats": ["glb"],
        "stage_context": { "cancel_url": "https://vendor.example/x", "seed": 18_446_744_073_709_551_615u64, "strength": 0.35 },
    });
    let asked = |request: serde_json::Value| {
        let mut metadata = needed.clone();
        metadata["request"] = request;
        metadata
    };
    let large = "x".repeat(40 * 1024);
    let jobs = [
        ("small", asked(json!({ "prompt": "a fox" }))),
        ("large", asked(json!({ "prompt": large }))),
        // A text with U+0000 in it, from before that was refused.
        ("nul", asked(json!({ "prompt": format!("{large}\0") }))),
        ("none", needed.clone()),
    ];
    for (name, metadata) in &jobs {
        let job = NewJob {
            id: &id(name),
            attributed: &Default::default(),
            model: "mock/v",
            provider: "mock",
            media_type: "video",
            provider_job_id: Some("job-1"),
            cost_usd: 0.0,
            org_id: Some(&org.id),
            app_id: Some(&app.id),
            metadata: &needed,
            start: JobStart::Submitted { latency_ms: 1, metadata: None },
        };
        db.record_job(&job).await.unwrap();
        db.update_generation_metadata(&id(name), metadata).await.unwrap();
    }
    db.insert_generation(&id("bare"), None, "mock/v", "mock", "video", None, 0.0, Some(&org.id), Some(&app.id)).await.unwrap();
    // Room for every active row of a database that other tests write to.
    let claimed = db.claim_active_generations(100_000, &id("claimant"), chrono::Duration::seconds(30), &Default::default()).await.unwrap();
    db.release_poll_claims(&id("claimant")).await.unwrap();
    for (rows, by) in [(claimed, "a poller"), (db.list_active_generations_for_tenant(&org.id, None).await.unwrap(), "a tenant's deletion")] {
        let row = |name: &str| rows.iter().find(|row| row.id == id(name)).unwrap_or_else(|| panic!("{by} has no {name}"));
        for (name, _) in &jobs {
            assert_eq!(row(name).metadata.as_ref(), Some(&needed), "{by}, {name}");
            assert_eq!((row(name).provider_job_id.as_deref(), row(name).app_id.as_deref()), (Some("job-1"), Some(&*app.id)), "{by}, {name}");
        }
        assert_eq!(row("bare").metadata, None, "{by}");
    }
    for (name, metadata) in &jobs {
        assert_eq!(db.get_generation(&id(name)).await.unwrap().unwrap().metadata.as_ref(), Some(metadata), "{name} by itself is whole");
        assert_eq!(db.generation_without_request(&id(name)).await.unwrap().unwrap().metadata.as_ref(), Some(&needed), "{name}, for its files");
        let owner = db.generation_owner(&id(name)).await.unwrap().unwrap();
        assert_eq!((owner.generation_id, owner.key_id, owner.app_id.as_deref(), owner.org_id.as_deref()), (id(name), None, Some(&*app.id), Some(&*org.id)));
    }
    assert!(db.generation_owner(&id("nobodys")).await.unwrap().is_none() && db.generation_without_request(&id("nobodys")).await.unwrap().is_none());
    for name in jobs.iter().map(|(name, _)| *name).chain(["bare"]) {
        db.update_generation_status(&id(name), "failed", 0, None, None, Some(now)).await.unwrap();
    }
}

/// The retention sweep is told the files of each job that is due, as its whole
/// row names them, and nothing else of it. Shared by the SQLite and Postgres
/// tests.
#[cfg(test)]
pub(crate) async fn a_sweep_is_told_the_files_of_each_job(db: &dyn DatabaseStore, tag: &str) {
    use serde_json::json;
    let now = chrono::Utc::now();
    let id = |what: &str| format!("{what}-{tag}");
    let org = Organization { id: id("due"), name: "a".into(), slug: id("due"), plan: "free".into(), status: "active".into(), created_at: now, updated_at: now };
    db.create_organization(&org).await.unwrap();
    let app =
        Application { id: id("due"), org_id: org.id.clone(), name: "a".into(), slug: id("due"), status: "active".into(), created_at: now, updated_at: now };
    db.create_application(&app).await.unwrap();
    let large = "x".repeat(40 * 1024);
    let two = json!([
        { "index": 0, "url": "https://files.example/a.png", "place": { "store": "s3:files.example/b", "key": "a.png" } },
        { "index": 1, "url": "https://vendor.example/b.png", "kept": false },
        { "index": 2, "url": "https://files.example/c.png" },
    ]);
    let jobs = [
        ("small", Some(json!({ "request": { "prompt": "a fox" }, "assets": two })), 2),
        ("large", Some(json!({ "request": { "prompt": large }, "assets": two })), 2),
        ("nul", Some(json!({ "request": { "prompt": format!("{large}\0") }, "assets": two })), 2),
        // One from before litegen recorded assets, and one that kept nothing.
        ("url", Some(json!({ "request": { "prompt": large } })), 1),
        ("nothing", Some(json!({ "request": { "prompt": large }, "keep_outputs": false })), 0),
        ("bare", None, 1),
    ];
    for (name, metadata, _) in &jobs {
        db.insert_generation(&id(name), None, "mock/i", "mock", "image", None, 0.0, Some(&org.id), Some(&app.id)).await.unwrap();
        db.update_generation_status(&id(name), "completed", 100, Some("https://files.example/r.png"), None, Some(now)).await.unwrap();
        if let Some(metadata) = metadata {
            db.update_generation_metadata(&id(name), metadata).await.unwrap();
        }
    }
    let due = db.generations_due_for_retention(Some(&app.id), now + chrono::Duration::days(1), 100).await.unwrap();
    assert_eq!(due.len(), jobs.len());
    for (name, _, files) in jobs {
        let told = due.iter().find(|job| job.id == id(name)).unwrap();
        let whole = db.get_generation(&id(name)).await.unwrap().unwrap();
        assert_eq!(told.files, crate::store::kept_files(whole.result_url.as_deref(), whole.metadata.as_ref()), "{name}");
        assert_eq!((told.files.len(), told.app_id.as_deref()), (files, Some(&*app.id)), "{name}");
    }
}

/// The batches of an export add up to its list: each row once and in its order,
/// whatever is written between two of them, and the first says how many there
/// are. Shared by the SQLite and Postgres tests.
#[cfg(test)]
pub(crate) async fn an_export_is_its_list_in_batches(db: &dyn DatabaseStore, tag: &str) {
    use super::traits::{AuditLogOrg, ExportFrom, RequestLogFilter, TenantAuditFilter, EXPORT_BATCH_BYTES, EXPORT_BATCH_ROWS};
    let now = chrono::Utc::now();
    let id = |what: &str| format!("{what}-{tag}");
    let org = Organization {
        id: id("exports"),
        name: "Exports".into(),
        slug: id("exports"),
        plan: "free".into(),
        status: "active".into(),
        created_at: now,
        updated_at: now,
    };
    db.create_organization(&org).await.unwrap();
    let app = Application {
        id: id("exports"),
        org_id: org.id.clone(),
        name: "a".into(),
        slug: id("exports"),
        status: "active".into(),
        created_at: now,
        updated_at: now,
    };
    db.create_application(&app).await.unwrap();
    let project = serde_json::json!({ "project": "castle" });
    let write = async |n: usize| {
        // A few of them are large, so that a batch ends for its size too.
        let note = "x".repeat(if n % 100 < 9 { 15 * 1024 } else { 10 });
        let entry = AuditLogEntry {
            id: format!("e{n:04}-{tag}"),
            actor_key_id: None,
            actor_user_id: None,
            actor_label: "ann@example.com".into(),
            action: "end_user.update".into(),
            target_type: "end_user".into(),
            target_id: "e".into(),
            before_json: Some(note.clone()),
            after_json: None,
            created_at: now,
            org_id: Some(org.id.clone()),
            left_out: vec![],
        };
        db.insert_audit_log(&entry).await.unwrap();
        db.log_request(&entry.id, "mock/v", "mock", "failed", "video", 0.0, 1, Some(&note), Some(&project), Some(&org.id), Some(&app.id)).await.unwrap();
    };
    for n in 0..600 {
        write(n).await;
    }
    let metadata = [("project".to_string(), "castle".to_string())];
    let logs = RequestLogFilter { metadata: &metadata, status: Some("failed"), to: Some(now + chrono::Duration::hours(1)), ..Default::default() };
    let entries = TenantAuditFilter { action: Some("end_user.update"), from: Some(now - chrono::Duration::hours(1)), ..Default::default() };
    let of = AuditLogOrg::Org(&org.id);
    let mut written = 600;
    for audit in [true, false] {
        // The ids of a batch, how much text it has, how many rows there are in all, and where the next goes on.
        let read = async |from: &ExportFrom, most: u32| {
            if audit {
                let batch = db.export_audit_log(of, &entries, from, most).await.unwrap();
                let bytes: usize = batch.rows.iter().filter_map(|row| row.before_json.as_ref()).map(String::len).sum();
                (batch.rows.into_iter().map(|row| row.id).collect::<Vec<_>>(), bytes, batch.total, batch.last)
            } else {
                let batch = db.export_request_logs(&org.id, Some(&app.id), &logs, from, most).await.unwrap();
                let bytes: usize = batch.rows.iter().filter_map(|row| row.error.as_ref()).map(String::len).sum();
                (batch.rows.into_iter().map(|row| row.id).collect(), bytes, batch.total, batch.last)
            }
        };
        let mut listed: Vec<String> = Vec::new();
        for page in 1..=2 {
            if audit {
                listed.extend(db.list_audit_log_for_tenant_filtered(of, &entries, page, 500).await.unwrap().0.into_iter().map(|row| row.id));
            } else {
                listed.extend(db.get_request_logs_for_tenant_filtered(&org.id, Some(&app.id), &logs, page, 500).await.unwrap().0.into_iter().map(|row| row.id));
            }
        }
        assert_eq!(listed.len(), written);
        let (mut exported, mut from, mut batches) = (Vec::new(), ExportFrom::Offset(0), 0);
        loop {
            let (ids, bytes, total, last) = read(&from, 10_000).await;
            assert_eq!(total, if batches == 0 { listed.len() as u64 } else { 0 }, "batch {batches}");
            assert!(ids.len() <= EXPORT_BATCH_ROWS as usize && bytes < EXPORT_BATCH_BYTES + 16 * 1024, "batch {batches}: {} rows, {bytes} bytes", ids.len());
            exported.extend(ids);
            batches += 1;
            let Some(last) = last else { break };
            from = ExportFrom::After(last);
            // Behind all of them by its id, and written now: newer than what was read, or as old as the newest of it.
            tokio::time::sleep(std::time::Duration::from_millis(if batches == 1 { 1100 } else { 0 })).await;
            write(10_000 + written).await;
            written += 1;
        }
        assert!(batches > 3, "{batches} batches");
        assert!(exported == listed, "each row once, in its order: {} for {}", exported.len(), listed.len());
        // Another page of it, its end, and one behind that.
        let (ids, _, total, _) = read(&ExportFrom::Offset(5), 3).await;
        assert_eq!((ids.len(), total), (3, written as u64));
        let (ids, _, total, last) = read(&ExportFrom::Offset(written as u64 - 2), 10_000).await;
        assert_eq!((ids, total, last), (listed[listed.len() - 2..].to_vec(), written as u64, None));
        let (ids, _, total, last) = read(&ExportFrom::Offset(5000), 10_000).await;
        assert_eq!((ids.len(), total, last), (0, written as u64, None));
    }
}

/// An export of what few requests carry is that list too, in its order, batch after batch, and nothing of the others. Shared by
/// the SQLite and Postgres tests; `tag` keeps one run's rows apart.
#[cfg(test)]
pub(crate) async fn an_export_of_a_tag_is_its_list_in_batches(db: &dyn DatabaseStore, tag: &str) {
    use super::traits::{ExportFrom, LoggedRequest, RequestLogFilter};
    use crate::management::types::Attribution;
    let (org, app) = org_and_app(db, &format!("tagged-{tag}")).await;
    let few = format!("few-{tag}");
    for n in 0..30 {
        let whose = Attribution { tags: if n % 3 == 0 { vec![few.clone(), "all".into()] } else { vec!["all".into()] }, ..Default::default() };
        let id = uuid::Uuid::new_v4().to_string();
        db.log(&LoggedRequest {
            id: &id,
            model: "m",
            provider: "p",
            status: "completed",
            media_type: "image",
            org_id: Some(&org),
            app_id: Some(&app),
            attributed: Some(&whose),
            ..Default::default()
        })
        .await
        .unwrap();
    }
    for (narrowed, rows) in [(Some(few.as_str()), 10), (Some("all"), 30), (Some("nobodys"), 0)] {
        let filter = || RequestLogFilter { tag: narrowed, ..Default::default() };
        let (listed, total) = db.get_request_logs_for_tenant_filtered(&org, Some(&app), &filter(), 1, 100).await.unwrap();
        let listed: Vec<String> = listed.into_iter().map(|row| row.id).collect();
        assert_eq!((listed.len(), total), (rows, rows as u64), "{narrowed:?}");
        let (mut exported, mut from) = (Vec::new(), ExportFrom::Offset(0));
        loop {
            let batch = db.export_request_logs(&org, Some(&app), &filter(), &from, 4).await.unwrap();
            assert!(batch.rows.len() <= 4);
            assert_eq!(batch.total, if exported.is_empty() { total } else { 0 }, "{narrowed:?}");
            exported.extend(batch.rows.into_iter().map(|row| row.id));
            let Some(last) = batch.last else { break };
            from = ExportFrom::After(last);
        }
        assert_eq!(exported, listed, "{narrowed:?}");
    }
}

/// The lists that the API brings ten thousand rows at a time: each row is on one
/// page, rows of one moment too, and the total counts what may be listed and
/// nothing else. Shared by the SQLite and Postgres tests; `tag` keeps one run's
/// rows apart.
#[cfg(test)]
pub(crate) async fn every_list_has_pages(db: &dyn DatabaseStore, tag: &str) {
    use super::traits::ApiKeyFilter;
    use crate::mcp::oauth::store::Grant;
    use crate::mcp::Surface;
    let now = chrono::Utc::now();
    let (soon, past) = (now + chrono::Duration::days(1), now - chrono::Duration::days(1));
    let id = |what: &str| format!("{what}-{tag}");
    // Every row of a list on pages of two, and the total that each of them says.
    macro_rules! read {
        ($list:ident($($of:expr),*), $id:expr) => {{
            let (mut ids, mut said): (Vec<String>, _) = (Vec::new(), None);
            for page in 1.. {
                let (rows, total) = db.$list($($of,)* page, 2).await.unwrap();
                assert_eq!(*said.get_or_insert(total), total, "page {page} says so too");
                let on_page = rows.len();
                ids.extend(rows.into_iter().map($id));
                if on_page == 0 {
                    break;
                }
                assert_eq!(on_page, 2.min(total as usize - 2 * (page as usize - 1)), "page {page} is full, or the last");
            }
            let (all, total) = db.$list($($of,)* 1, 100).await.unwrap();
            assert_eq!((all.into_iter().map($id).collect::<Vec<String>>(), Some(total)), (ids.clone(), said), "the whole of it in one");
            assert_eq!(ids.len() as u64, total);
            ids
        }};
    }
    let sorted = |ids: &[String]| {
        let mut sorted = ids.to_vec();
        sorted.sort();
        sorted
    };
    let newest_first = |ids: &[String]| sorted(ids).into_iter().rev().collect::<Vec<_>>();

    // Three organizations of ann, each with an application, and one of them with others.
    let mut orgs = Vec::new();
    for n in 1..=3 {
        orgs.push(org_and_app(db, &id(&format!("pages{n}"))).await);
    }
    let (org, app) = &orgs[1];
    let person = |who: String, role| User {
        email: format!("{who}@example.com"),
        id: who,
        password_hash: None,
        role,
        oauth_github_id: None,
        oauth_google_id: None,
        created_at: now,
        updated_at: now,
        last_login_at: None,
        is_active: true,
        sign_in_epoch: 0,
    };
    let ann = id("ann");
    db.create_user(&person(ann.clone(), Role::Owner)).await.unwrap();
    for (n, (org, _)) in orgs.iter().enumerate() {
        db.add_org_member(org, &ann, [Role::Viewer, Role::Owner, Role::Member][n]).await.unwrap();
    }
    let mine = read!(list_orgs_for_user(&ann, None), |(org, _)| org.row.id);
    assert_eq!(mine, orgs.iter().map(|(org, _)| org.clone()).collect::<Vec<_>>(), "the oldest first");
    assert_eq!(read!(list_orgs_for_user(&ann, Some(org)), |(org, _)| org.row.id), std::slice::from_ref(org));
    assert!(read!(list_orgs_for_user(&ann, Some("")), |(org, _)| org.row.id).is_empty());
    let roles = [Role::Viewer, Role::Owner, Role::Member];
    assert_eq!(db.memberships_of(&ann, 100).await.unwrap(), mine.into_iter().zip(roles).collect::<Vec<_>>());
    assert_eq!(db.memberships_of(&ann, 1).await.unwrap(), [(orgs[0].0.clone(), Role::Viewer)]);
    assert!(db.memberships_of(&id("nobody"), 1).await.unwrap().is_empty());

    let mut apps = vec![app.clone()];
    for n in 1..=4 {
        let slug = ["web", "web-2", "webshop", "we"][n - 1];
        let app = Application {
            id: id(&format!("zapp{n}")),
            org_id: org.clone(),
            name: "web".into(),
            slug: slug.into(),
            status: "active".into(),
            created_at: soon,
            updated_at: soon,
        };
        db.create_application(&app).await.unwrap();
        apps.push(app.id);
    }
    assert_eq!(read!(list_apps_for_org(org), |app| app.row.id), apps, "the oldest first");
    assert_eq!(db.first_app_of(org).await.unwrap().as_ref(), apps.first());
    assert_eq!(db.first_app_of(&id("nobody")).await.unwrap(), None);
    assert_eq!(sorted(&db.app_slugs(org, "web").await.unwrap()), ["web", "web-2", "webshop"]);
    assert!(db.app_slugs(org, "%").await.unwrap().is_empty() && db.app_slugs(&orgs[0].0, "web").await.unwrap().is_empty());

    let mut members = vec![ann.clone()];
    for n in 1..=4 {
        let bob = person(id(&format!("bob{n}")), Role::Member);
        db.create_user(&bob).await.unwrap();
        db.add_org_member(org, &bob.id, Role::Member).await.unwrap();
        members.push(bob.id);
    }
    assert_eq!(sorted(&read!(list_org_members(org), |m| m.row.user_id)), members);
    let (by_membership, by_account) = db.owners_of(org).await.unwrap();
    assert_eq!((by_membership, by_account.contains(&ann), by_account.contains(&members[1])), (vec![ann.clone()], true, false));
    let (accounts, all) = db.list_users(1, 2).await.unwrap();
    assert!(accounts.len() == 2 && all >= 5 && all == db.count_users().await.unwrap() as u64, "{all}");

    let mut keys = Vec::new();
    for n in 1..=5 {
        let key = key_of(db, (org, app), &id(&format!("pages{n}")), None).await;
        if n % 2 == 1 {
            db.set_api_key_owner(&key, &ann).await.unwrap();
        }
        keys.push(key.to_string());
    }
    let listed = read!(list_api_keys_for_app(app, &ApiKeyFilter::default()), |key| key.id.to_string());
    assert_eq!(sorted(&listed), sorted(&keys));
    let hers = [&keys[0], &keys[2], &keys[4]].map(String::clone);
    assert_eq!(sorted(&read!(list_api_keys_for_app(app, &ApiKeyFilter { owner: Some(&ann), ..Default::default() }), |key| key.id.to_string())), sorted(&hers));

    let mut open = Vec::new();
    for (n, expires_at) in [soon, soon, soon, past].into_iter().enumerate() {
        let what = id(&format!("invited{n}"));
        let invitation = Invitation {
            id: what.clone(),
            email: format!("{what}@example.com"),
            role: Role::Member,
            token: what.clone(),
            invited_by: None,
            org_id: org.clone(),
            expires_at,
            used_at: None,
            created_at: now,
        };
        db.create_invitation(&invitation).await.unwrap();
        open.extend((expires_at > now).then_some(what));
    }
    assert_eq!(read!(list_unused_invitations(org, now), |i| i.row.id), newest_first(&open), "but for the one that has expired");

    let mut sessions = Vec::new();
    for (n, expires_at) in [soon, soon, soon, past].into_iter().enumerate() {
        let token = id(&format!("session{n}"));
        db.create_session(&Session {
            id: token.clone(),
            user_id: ann.clone(),
            created_at: now,
            expires_at,
            ip: None,
            user_agent: None,
            csrf_token: "c".into(),
        })
        .await
        .unwrap();
        sessions.extend((expires_at > now).then(|| crate::auth::tokens::token_hash(&token)));
    }
    assert_eq!(read!(list_user_sessions(&ann), |s| s.id), newest_first(&sessions));

    let connected = db.mcp_oauth().expect("both databases keep sign-ins");
    let mut grants = Vec::new();
    for (n, revoked_at) in [None, None, None, Some(now)].into_iter().enumerate() {
        let grant = Grant {
            id: id(&format!("grant{n}")),
            client_id: id(&format!("client{n}")),
            user_id: ann.clone(),
            org_id: orgs[n % 2].0.clone(),
            app_id: None,
            surface: Surface::Ai,
            scopes: vec!["ai:read".into()],
            created_at: now,
            last_used_at: None,
            revoked_at,
            sign_in_epoch: 0,
        };
        connected.insert_grant(&grant).await.unwrap();
        grants.extend(revoked_at.is_none().then_some(grant.id));
    }
    let page = async |org: Option<&str>, page: u32| {
        let (grants, total) = connected.list_grants_for_user(&ann, org, page, 2).await.unwrap();
        (grants.into_iter().map(|(grant, _)| grant.id).collect::<Vec<_>>(), total)
    };
    let all = newest_first(&grants);
    assert_eq!((page(None, 1).await, page(None, 2).await), ((all[..2].to_vec(), 3), (all[2..].to_vec(), 3)));
    assert_eq!(page(Some(org), 1).await, (vec![grants[1].clone()], 1));
}

/// What the sweeps of litegen's own disk go by: the generations no retention
/// holds, whose the files of a folder are, and since when this database is in
/// use. Shared by the SQLite and Postgres tests.
#[cfg(test)]
pub(crate) async fn the_disks_sweeps_are_told_whose_a_file_is(db: &dyn DatabaseStore, tag: &str) {
    use super::LET_GO_BY_THE_DISK;
    use serde_json::json;
    let now = chrono::Utc::now();
    let id = |what: &str| format!("{what}-{tag}");
    let org =
        Organization { id: id("disk"), name: "a".into(), slug: id("disk"), plan: "free".into(), status: "active".into(), created_at: now, updated_at: now };
    db.create_organization(&org).await.unwrap();
    let app = |name: &str| Application {
        id: id(name),
        org_id: org.id.clone(),
        name: "a".into(),
        slug: id(name),
        status: "active".into(),
        created_at: now,
        updated_at: now,
    };
    let (plain, set) = (app("disk-plain"), app("disk-set"));
    for app in [&plain, &set] {
        db.create_application(app).await.unwrap();
    }
    let sets = |days: Option<i64>| AppFileAccessUpsert {
        app_id: set.id.clone(),
        mode: None,
        owner_scope: None,
        signed_url_ttl_seconds: None,
        keep_outputs: None,
        retention_days: days,
        signed_links: None,
    };
    db.put_app_file_access(&sets(Some(0))).await.unwrap();
    // Side by side in the order of the ids, whatever another run has left in the database.
    let gen = |n: u32| format!("dsk-{tag}-{n}");
    let file = |of: &str| format!("https://files.example/{of}.glb");
    for (n, app, status) in [(1, &plain, "completed"), (2, &set, "completed"), (3, &plain, "failed"), (4, &plain, "processing"), (5, &plain, "completed")] {
        let (id, url) = (gen(n), file(&gen(n)));
        db.insert_generation(&id, None, "mock/m", "mock", "model3d", None, 0.0, Some(&org.id), Some(&app.id)).await.unwrap();
        db.update_generation_metadata(&id, &json!({ "assets": [{ "index": 0, "url": url }] })).await.unwrap();
        db.update_generation_status(&id, status, 100, Some(&url), None, Some(now)).await.unwrap();
    }
    let later = now + chrono::Duration::days(1);
    let mine = async |after: &str, limit: i64| {
        let rows = db.generations_without_a_retention(after, later, limit).await.unwrap();
        rows.into_iter().map(|r| r.id).filter(|r| r.contains(tag)).collect::<Vec<_>>()
    };
    let before = gen(0);
    assert_eq!(mine(&before, 2).await, [gen(1), gen(3)], "finished ones, of apps that set nothing, by their ids");
    assert_eq!(mine(&gen(3), 100_000).await, [gen(5)], "from where the last batch ended");
    assert!(
        db.generations_without_a_retention(&before, now - chrono::Duration::days(1), 100_000).await.unwrap().iter().all(|r| !r.id.contains(tag)),
        "none that old"
    );
    db.put_app_file_access(&sets(None)).await.unwrap();
    assert!(mine(&before, 100_000).await.contains(&gen(2)), "a retention that was taken away holds nothing");

    // Its files went, for want of a retention. One set later finds it again, once.
    db.mark_files_deleted(&gen(1), now, LET_GO_BY_THE_DISK, 0).await.unwrap();
    assert!(!mine(&before, 100_000).await.contains(&gen(1)));
    let due = async || db.generations_due_for_retention(Some(&plain.id), later, 10).await.unwrap().into_iter().map(|r| r.id).collect::<Vec<_>>();
    assert!(due().await.contains(&gen(1)));
    db.note_files_delete_failed(&gen(1)).await.unwrap();
    assert_eq!(due().await.last(), Some(&gen(1)), "a try that failed goes behind the others");
    db.mark_files_deleted(&gen(1), later, "retention", 0).await.unwrap();
    assert!(!due().await.contains(&gen(1)));
    let row = db.get_generation(&gen(1)).await.unwrap().unwrap();
    assert_eq!(
        (row.files_deleted_reason.as_deref(), row.files_deleted_at.map(|at| at.timestamp())),
        (Some("retention"), Some(now.timestamp())),
        "they went when they went"
    );
    db.mark_files_deleted(&gen(1), later, "deleted", 0).await.unwrap();
    assert_eq!(db.get_generation(&gen(1)).await.unwrap().unwrap().files_deleted_reason.as_deref(), Some("retention"), "said once");

    let mut named = db.files_named_by(&[gen(1), gen(5), id("nobodys")]).await.unwrap();
    named.sort_by(|a, b| a.0.cmp(&b.0));
    let named: Vec<_> = named.into_iter().map(|(id, files)| (id, files.into_iter().map(|f| f.url).collect::<Vec<_>>())).collect();
    assert_eq!(named, [(gen(1), vec![]), (gen(5), vec![file(&gen(5))])]);
    assert!(db.files_named_by(&[]).await.unwrap().is_empty());
    let first = db.first_generation_at().await.unwrap().expect("there are some");
    assert!(first <= db.get_generation(&gen(5)).await.unwrap().unwrap().created_at);
}

/// What is made one after the other is listed so, the newest first, however short the time between: SQLite keeps the second
/// of a row, and what was made within one stood in the order of their random ids. Shared by the SQLite and Postgres tests;
/// `tag` keeps one run's rows apart.
#[cfg(test)]
pub(crate) async fn what_is_made_one_after_the_other_is_listed_so(db: &dyn DatabaseStore, tag: &str) {
    use super::traits::{ApiKeyFilter, AuditLogOrg, GenerationFilter, RequestLogFilter, TenantAuditFilter};
    use crate::management::types::SpendFilter;
    let (org, app) = org_and_app(db, &format!("in-turn-{tag}")).await;
    let key = key_of(db, (&org, &app), &format!("in-turn-{tag}"), None).await;
    let id = || uuid::Uuid::new_v4().to_string();
    let (mut keys, mut jobs, mut entries, mut attempts) = (vec![format!("in-turn-{tag}")], Vec::new(), Vec::new(), Vec::new());
    for n in 0..8 {
        keys.push(format!("{n}-{tag}"));
        key_of(db, (&org, &app), &keys[n + 1], None).await;
        jobs.push(id());
        job_of(db, (&org, &app), Some(&key), &jobs[n]).await;
        entries.push(id());
        let entry = AuditLogEntry {
            id: entries[n].clone(),
            actor_key_id: None,
            actor_user_id: None,
            actor_label: "ann@example.com".into(),
            action: "key.update".into(),
            target_type: "api_key".into(),
            target_id: key.to_string(),
            before_json: None,
            after_json: None,
            created_at: chrono::Utc::now(),
            org_id: Some(org.clone()),
            left_out: vec![],
        };
        db.insert_audit_log(&entry).await.unwrap();
        attempts.push(id());
        db.insert_webhook_delivery(&attempt_for(&key, &jobs[n], &attempts[n], "no")).await.unwrap();
    }
    for made in [&mut keys, &mut jobs, &mut entries, &mut attempts] {
        made.reverse();
    }
    let (listed, _) = db.list_api_keys_for_app(&app, &ApiKeyFilter::default(), 1, 50).await.unwrap();
    assert_eq!(listed.iter().map(|key| key.name.clone()).collect::<Vec<_>>(), keys, "keys");
    let (listed, _) = db.list_generations_page(&org, Some(&app), &GenerationFilter::default(), 1, 50).await.unwrap();
    assert_eq!(listed.iter().map(|job| job.id().to_string()).collect::<Vec<_>>(), jobs, "generations");
    let (listed, _) = db.get_request_logs_for_tenant_filtered(&org, Some(&app), &RequestLogFilter::default(), 1, 50).await.unwrap();
    assert_eq!(listed.into_iter().map(|row| row.id).collect::<Vec<_>>(), jobs, "the request log");
    let spent = SpendFilter { org_id: Some(org.clone()), ..Default::default() };
    let (listed, _) = db.management().unwrap().spend_logs(&spent, None, 1, 50).await.unwrap();
    assert_eq!(listed.into_iter().map(|row| row.id).collect::<Vec<_>>(), jobs, "the spend log");
    let (listed, _) = db.list_audit_log_for_tenant_filtered(AuditLogOrg::Org(&org), &TenantAuditFilter::default(), 1, 50).await.unwrap();
    assert_eq!(listed.into_iter().map(|entry| entry.id).collect::<Vec<_>>(), entries, "the audit log");
    let (listed, _) = db.list_webhook_deliveries(&key.to_string(), 1, 50).await.unwrap();
    assert_eq!(listed.into_iter().map(|attempt| attempt.id).collect::<Vec<_>>(), attempts, "a key's webhook deliveries");
}

/// What `GET /health` says of the last minutes: each provider's requests by media type, those that failed, and neither what
/// the cache answered nor what is older.
#[cfg(test)]
pub(crate) async fn the_last_minutes_requests_are_counted_by_provider(db: &dyn DatabaseStore, tag: &str) {
    let (org, app) = org_and_app(db, &format!("recent-{tag}")).await;
    // The deployment's requests are counted, not one organization's: so a provider of this run's own.
    let provider = format!("vendor-{tag}");
    for (n, (media, status)) in
        [("image", "completed"), ("image", "failed"), ("image", "completed"), ("video", "failed"), ("video", "pending")].into_iter().enumerate()
    {
        let request = super::LoggedRequest {
            id: &format!("recent-{n}-{tag}"),
            model: "m",
            provider: &provider,
            status,
            media_type: media,
            cost_usd: 0.0,
            latency_ms: 1,
            error: None,
            metadata: None,
            org_id: Some(&org),
            app_id: Some(&app),
            attributed: None,
            cache_hit: n == 2,
        };
        db.log(&request).await.unwrap();
    }
    let counted = async |minutes| {
        let mut found = db.recent_requests(minutes).await.unwrap();
        found.retain(|recent| recent.provider == provider);
        found.sort_by(|a, b| a.media_type.cmp(&b.media_type));
        found.into_iter().map(|recent| (recent.media_type, recent.requests, recent.failed)).collect::<Vec<_>>()
    };
    assert_eq!(counted(15).await, [("image".to_string(), 2, 1), ("video".to_string(), 2, 1)]);
}

/// A request's work ends where it stands when its caller hangs up. Whatever step of a change that is, the change is made whole or
/// not at all, and what is written next is kept. `db` has one connection that writes, and `beside` reads the same database, as
/// everybody else sees it. A transaction left open on that connection took all that came after it: each write was answered as
/// done, seen by nobody else, and gone with the connection. Shared by the SQLite and Postgres tests; `tag` keeps one run's rows
/// apart.
#[cfg(test)]
pub(crate) async fn whoever_leaves_in_the_middle_of_a_change_leaves_nothing_open(db: &dyn DatabaseStore, beside: &dyn DatabaseStore, tag: &str) {
    let (org, app) = org_and_app(db, &format!("leaves-{tag}")).await;
    // Each begins its transaction in another way.
    for which in ["an organization's models", "an application's models"] {
        let mut ended = false;
        for steps in 1.. {
            assert!(steps < 400, "{which}: it never came to its end");
            let models = [format!("mock/a-{steps}"), format!("mock/b-{steps}")];
            let pool = OrgAllowedModels { mode: "select".into(), models: models.to_vec() };
            let mut change: futures::future::BoxFuture<'_, Result<(), sqlx::Error>> = match which {
                "an organization's models" => Box::pin(db.set_org_model_pool(&org, &pool)),
                _ => Box::pin(db.set_app_model_access(&app, "select", &models)),
            };
            for _ in 0..steps {
                if let std::task::Poll::Ready(done) = futures::poll!(change.as_mut()) {
                    done.unwrap();
                    ended = true;
                    break;
                }
                // What it waits for comes in the meantime.
                tokio::time::sleep(std::time::Duration::from_millis(3)).await;
            }
            drop(change);

            let name = format!("{steps} steps");
            db.update_organization(&org, Some(&name)).await.unwrap_or_else(|e| panic!("{which}, left after {steps} steps: {e}"));
            let seen = beside.get_organization(&org).await.unwrap().unwrap().name;
            assert_eq!(seen, name, "{which}, left after {steps} steps: what was written next isn't kept");
            let (of_org, of_app) = beside.models_allowed(Some(&org), Some(&app)).await.unwrap();
            let allowed = if which == "an organization's models" { of_org.models } else { of_app.models };
            assert!(allowed.is_empty() || allowed.len() == 2, "{which}, left after {steps} steps: made by half: {allowed:?}");
            if ended {
                assert_eq!(allowed, models, "{which}: it came to its end");
                break;
            }
        }
        assert!(ended);
    }
}
