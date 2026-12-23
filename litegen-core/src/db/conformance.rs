use super::traits::{key_owner_by_lookups, DatabaseStore, KeyOwner, PasswordChange, SignIn};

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
    db.remove_org_member(ORG, &id("removed")).await.unwrap();

    // The keys: (name, maker), each in the default org and this run's app.
    let mut hashes = Vec::new();
    for (name, maker) in [("none", None), ("admin", Some("admin")), ("viewer", Some("viewer")), ("inactive", Some("inactive")), ("removed", Some("removed")), ("nullorg", Some("admin")), ("revoked", Some("admin"))] {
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
    let owner_of = |found: Option<(ApiKey, KeyOwner)>| found.map(|(k, o)| (k.id, k.org_id, o));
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
    let session = Session { id: id("session"), user_id: id("admin"), created_at: now, expires_at: now + chrono::Duration::days(7), ip: None, user_agent: None, csrf_token: id("csrf") };
    db.create_session(&session).await.unwrap();
    let (got, user) = db.get_session_with_user(&session.id).await.unwrap().expect("the session");
    let looked = db.get_session(&crate::auth::tokens::token_hash(&session.id)).await.unwrap().expect("the session, by its stored id");
    let looked_user = db.get_user_by_id(&looked.user_id).await.unwrap();
    assert_eq!((got.id, got.user_id, got.expires_at.timestamp(), got.csrf_token), (looked.id, looked.user_id, looked.expires_at.timestamp(), looked.csrf_token));
    let fields = |u: Option<User>| u.map(|u| (u.id, u.email, u.role, u.is_active, u.created_at.timestamp()));
    assert_eq!(fields(user), fields(looked_user));
    assert!(db.get_session_with_user(&id("no-such-session")).await.unwrap().is_none());

    // A generation's app and that app's access settings.
    for (gen, app_id) in [("gen-app", Some(app.id.as_str())), ("gen-none", None)] {
        db.insert_generation(&id(gen), None, "mock/mesh-3d", "mock", "model3d", Some("j"), 0.0, Some(ORG), app_id).await.unwrap();
    }
    let access = |found: Option<(Option<String>, Option<crate::types::AppFileAccessRow>)>| {
        found.map(|(a, row)| (a, row.map(|r| (r.app_id, r.mode, r.owner_scope, r.signed_url_ttl_seconds, r.keep_outputs, r.retention_days, r.signed_links))))
    };
    let lookups = async |gen: &str| -> Option<(Option<String>, Option<crate::types::AppFileAccessRow>)> {
        let g = db.get_generation(gen).await.unwrap()?;
        let row = match g.app_id.as_deref() {
            Some(a) => db.get_app_file_access(a).await.unwrap(),
            None => None,
        };
        Some((g.app_id, row))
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
    let (_, row) = db.generation_file_access(&id("gen-app")).await.unwrap().unwrap();
    assert_eq!(row.and_then(|r| r.mode).as_deref(), Some("signed"));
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
    let mut listed: Vec<String> = db.list_user_sessions(&user.id).await.unwrap().into_iter().map(|s| s.id).collect();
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
    assert_eq!(db.change_own_password(&user.id, "changed", "verified", &first_id).await.unwrap(), PasswordChange::Done);
    assert_eq!(stored_ids(&user.id).await, [first_id.as_str()], "the other session ended");
    assert!(db.get_session_with_user(&first).await.unwrap().is_some(), "the kept session still signs in");
    db.create_session(&session(&second)).await.unwrap();
    assert_eq!(db.delete_user_sessions(&user.id, Some(&first_id)).await.unwrap(), 1, "all but the stored id named");
    db.delete_session(&first_id).await.unwrap();
    assert!(stored_ids(&user.id).await.is_empty(), "deleted by the stored id");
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
    let org = Organization { id: format!("org-up-{tag}"), name: "Up".into(), slug: format!("up-{tag}"), plan: "free".into(), status: "active".into(), created_at: now, updated_at: now };
    db.create_organization(&org).await.unwrap();
    let mut apps = Vec::new();
    for n in 0..2 {
        let app = Application { id: format!("app-up-{tag}-{n}"), org_id: org.id.clone(), name: "a".into(), slug: format!("up-{tag}-{n}"), status: "active".into(), created_at: now, updated_at: now };
        db.create_application(&app).await.unwrap();
        apps.push(app.id);
    }
    let reserve = async |app: &str, id: &str, size: i64| db.reserve_upload("app", app, id, &format!("http://h/{id}"), size, day, 100).await.unwrap();
    let due = async |scope: &str, id: &str| {
        let mut got: Vec<_> = db.claim_tenant_file_deletions(Some((scope, id)), 100, chrono::Duration::seconds(60)).await.unwrap().into_iter().map(|d| (d.id, d.url)).collect();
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

    assert!(db.delete_application(&apps[0]).await.unwrap());
    assert_eq!(due("app", &apps[0]).await, [(first, "http://h/u1".to_string()), (third, "http://h/u2".to_string())], "due with the app");
    assert!(!db.settle_upload(third, 90).await.unwrap(), "a file that arrives now is the caller's to delete");

    assert!(db.delete_organization(&org.id).await.unwrap());
    assert_eq!(due("org", &org.id).await.into_iter().map(|(_, url)| url).collect::<Vec<_>>(), ["http://h/u1"], "an org takes its apps' uploads");
    for id in [first, third] {
        db.finish_tenant_file_deletion(id).await.unwrap();
    }
}
