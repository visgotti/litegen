//! The account writes on both databases (Postgres when `LITEGEN_PG_TEST_URL` is set): what each leaves when another
//! change came first, or comes at the same time.

use std::sync::Arc;

use super::testing::TestStore;
use super::{Accepted, DatabaseStore, KeySwitch, PostgresDatabase, SqliteDatabase};
use crate::auth::lockout::{PasswordCheck, WINDOW};
use crate::types::*;

/// Each database to test against, by name. A shared Postgres may hold other runs' rows, so every test makes its own.
async fn stores() -> Vec<(&'static str, Arc<dyn DatabaseStore>)> {
    let mut stores: Vec<(&'static str, Arc<dyn DatabaseStore>)> = vec![("sqlite", Arc::new(SqliteDatabase::connect("sqlite::memory:").await.unwrap()))];
    match std::env::var("LITEGEN_PG_TEST_URL") {
        Ok(url) => stores.push(("postgres", Arc::new(PostgresDatabase::connect(&url).await.unwrap()))),
        Err(_) => eprintln!("skipping the Postgres half: set LITEGEN_PG_TEST_URL"),
    }
    stores
}

fn person(name: &str) -> User {
    let now = chrono::Utc::now();
    let id = format!("{name}-{}", uuid::Uuid::new_v4());
    User {
        email: format!("{id}@example.com"),
        id,
        password_hash: Some("not-a-hash".into()),
        role: Role::Member,
        oauth_github_id: None,
        oauth_google_id: None,
        created_at: now,
        updated_at: now,
        last_login_at: None,
        is_active: true,
        sign_in_epoch: 0,
    }
}

/// A new org with these members: its id, and theirs in the order given.
async fn org(db: &dyn DatabaseStore, members: &[(&str, Role)]) -> (String, Vec<User>) {
    let now = chrono::Utc::now();
    let id = uuid::Uuid::new_v4().to_string();
    db.create_organization(&Organization {
        id: id.clone(),
        name: "Org".into(),
        slug: id.clone(),
        plan: "free".into(),
        status: "active".into(),
        created_at: now,
        updated_at: now,
    })
    .await
    .unwrap();
    let mut people = Vec::new();
    for (name, role) in members {
        let user = person(name);
        db.create_user(&user).await.unwrap();
        db.add_org_member(&id, &user.id, *role).await.unwrap();
        people.push(user);
    }
    (id, people)
}

fn link(user: &User, expires_in: chrono::Duration) -> PasswordReset {
    let now = chrono::Utc::now();
    PasswordReset {
        token: uuid::Uuid::new_v4().to_string(),
        user_id: user.id.clone(),
        expires_at: now + expires_in,
        used_at: None,
        created_at: now,
        issued_by: None,
    }
}

fn invitation(org: &str, email: &str, role: Role, from: Option<&User>) -> Invitation {
    let now = chrono::Utc::now();
    Invitation {
        id: uuid::Uuid::new_v4().to_string(),
        email: email.into(),
        role,
        token: uuid::Uuid::new_v4().to_string(),
        invited_by: from.map(|u| u.id.clone()),
        org_id: org.into(),
        expires_at: now + chrono::Duration::days(7),
        used_at: None,
        created_at: now,
    }
}

/// A password check is recorded before it runs, sees the email's others, and goes once it is too old to
/// count or never ran.
#[tokio::test]
async fn password_checks_are_counted_by_email_and_forgotten() {
    for (name, db) in stores().await {
        let email = format!("{}@example.com", uuid::Uuid::new_v4());
        let now = chrono::Utc::now();
        let check = |email: &str, address: Option<&str>, ago: chrono::Duration| PasswordCheck {
            id: uuid::Uuid::new_v4().to_string(),
            email: email.into(),
            address: address.map(str::to_string),
            // As precise as both databases keep it.
            at: chrono::DateTime::from_timestamp_micros((now - ago).timestamp_micros()).unwrap(),
            passed: false,
        };
        let minute = chrono::Duration::minutes(1);
        let (old, first, second) =
            (check(&email, None, WINDOW + minute), check(&email, Some("203.0.113.5"), minute), check(&email, None, chrono::Duration::zero()));
        assert_eq!(db.record_password_check(&old, now - WINDOW * 2).await.unwrap(), []);
        assert_eq!(db.record_password_check(&first, now - WINDOW).await.unwrap(), [], "{name}: the old one no longer counts, and is gone");
        assert_eq!(
            db.record_password_check(&check("someone@else.example.com", None, minute), now - WINDOW * 2)
                .await
                .unwrap()
                .iter()
                .filter(|c| c.email == email)
                .count(),
            0
        );
        assert_eq!(db.record_password_check(&second, now - WINDOW * 2).await.unwrap(), std::slice::from_ref(&first), "{name}: without itself");
        db.password_check_passed(&first.id).await.unwrap();
        db.forget_password_check(&second.id).await.unwrap();
        let third = check(&email, None, chrono::Duration::zero());
        assert_eq!(db.record_password_check(&third, now - WINDOW * 2).await.unwrap(), [PasswordCheck { passed: true, ..first }], "{name}");
    }
}

/// Organizations given the same name at the same moment each get a slug of their own, and none of their makers an error:
/// a slug is looked for and then written, and somebody else can write it in between.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn organizations_named_alike_at_once_each_get_a_slug() {
    use crate::api::handlers::auth_password::create_org_for_user;
    use crate::db::OrgOwner;
    for (name, db) in stores().await {
        let alike = format!("Alike {}", uuid::Uuid::new_v4());
        let makers: Vec<User> = (0..8).map(|_| person("maker")).collect();
        for maker in &makers {
            db.create_user(maker).await.unwrap();
        }
        let made = futures::future::join_all(makers.iter().map(|m| create_org_for_user(&db, OrgOwner::Existing(&m.id), &m.email, Some(alike.clone())))).await;
        let mut slugs: Vec<String> = made.into_iter().map(|org| org.unwrap_or_else(|e| panic!("{name}: {e}")).slug).collect();
        slugs.sort();
        slugs.dedup();
        assert_eq!(slugs.len(), makers.len(), "{name}: {slugs:?}");
    }
}

/// A session's row says where someone was and in which browser, so it goes once the session has run out, whoever signs in
/// next: nothing else deletes the rows of somebody who never comes back.
#[tokio::test]
async fn a_sign_in_deletes_every_session_that_has_run_out() {
    use crate::auth::tokens::token_hash;
    for (name, db) in stores().await {
        let (_, people) = org(&*db, &[("gone", Role::Member), ("here", Role::Member)]).await;
        let now = chrono::Utc::now();
        let session = |token: &str, of: &User, expires_in: chrono::Duration| Session {
            id: format!("{token}-{}", of.id),
            user_id: of.id.clone(),
            created_at: now - chrono::Duration::days(8),
            expires_at: now + expires_in,
            ip: Some("203.0.113.5".into()),
            user_agent: Some("Firefox/200 (a test)".into()),
            csrf_token: "csrf".into(),
        };
        let run_out = session("run-out", &people[0], chrono::Duration::seconds(-1));
        let works = session("works", &people[0], chrono::Duration::hours(1));
        for s in [&run_out, &works] {
            db.create_session(s).await.unwrap();
        }
        db.create_session_at_epoch(&session("next", &people[1], chrono::Duration::days(7)), 0).await.unwrap();
        assert!(db.get_session(&token_hash(&run_out.id)).await.unwrap().is_none(), "{name}: the one that ran out is gone");
        assert!(db.get_session(&token_hash(&works.id)).await.unwrap().is_some(), "{name}: the other still works");
    }
}

/// Accounts design §4.9, items 1 and 12: a removal or a role change that finds a new Owner, handed the org
/// after its caller looked, leaves them as they are. So does one whose member has another role by now.
#[tokio::test]
async fn a_removal_or_a_role_change_never_takes_the_owner() {
    for (name, db) in stores().await {
        let (org, people) = org(&*db, &[("owner", Role::Owner), ("admin", Role::Admin), ("member", Role::Member)]).await;
        let (owner, admin, member) = (&people[0].id, &people[1].id, &people[2].id);
        assert!(db.transfer_org_owner(&org, admin).await.unwrap(), "{name}");
        for judged in [Role::Admin, Role::Owner] {
            assert_eq!(db.change_member_role(&org, admin, judged, Role::Viewer).await.unwrap(), None, "{name}: a role change judged by {judged:?}");
            assert_eq!(db.remove_org_member(&org, admin, judged).await.unwrap(), None, "{name}: a removal judged by {judged:?}");
        }
        assert_eq!(db.get_membership(&org, admin).await.unwrap(), Some(Role::Owner), "{name}");

        assert_eq!(db.change_member_role(&org, member, Role::Viewer, Role::Admin).await.unwrap(), None, "{name}: judged as a Viewer");
        assert_eq!(db.remove_org_member(&org, member, Role::Viewer).await.unwrap(), None, "{name}");
        assert_eq!(db.get_membership(&org, member).await.unwrap(), Some(Role::Member), "{name}");

        assert_eq!(db.change_member_role(&org, owner, Role::Admin, Role::Viewer).await.unwrap(), Some(vec![]), "{name}: the former Owner, an Admin now");
        assert_eq!(db.remove_org_member(&org, owner, Role::Viewer).await.unwrap(), Some(vec![]), "{name}");
        assert_eq!(db.get_membership(&org, owner).await.unwrap(), None, "{name}");
    }
}

/// Accounts design §4.9 (item 2): a deactivation or a role change of an account that finds the deployment's new Owner writes nothing.
#[tokio::test]
async fn a_deactivation_never_takes_the_deployments_owner() {
    for (name, db) in stores().await {
        let (org, people) = org(&*db, &[("owner", Role::Owner), ("admin", Role::Admin)]).await;
        let admin = &people[1].id;
        assert!(db.transfer_org_owner(&org, admin).await.unwrap(), "{name}");
        for judged in [Some(Role::Admin), Some(Role::Owner), None] {
            for (role, active) in [(None, Some(false)), (Some(Role::Viewer), None)] {
                let r = db.update_user_with_revoked(admin, role, active, None, Some((&org, judged))).await;
                assert!(matches!(r, Err(sqlx::Error::RowNotFound)), "{name}, judged by {judged:?}: {r:?}");
            }
        }
        let account = db.get_user_by_id(admin).await.unwrap().unwrap();
        assert_eq!((account.is_active, account.role, db.get_membership(&org, admin).await.unwrap()), (true, Role::Member, Some(Role::Owner)), "{name}");
        // Bringing a deactivated Owner back takes nothing from them.
        db.update_user(admin, None, Some(false), None).await.unwrap();
        let (back, _) = db.update_user_with_revoked(admin, None, Some(true), None, Some((&org, Some(Role::Owner)))).await.unwrap().unwrap();
        assert!(back.is_active, "{name}");
    }
}

/// Accounts design §4.9 (item 12): ownership goes only to a member who can sign in, and a refusal moves nothing.
#[tokio::test]
async fn ownership_goes_to_no_one_who_cannot_sign_in() {
    for (name, db) in stores().await {
        let (org, people) = org(&*db, &[("owner", Role::Owner), ("member", Role::Member)]).await;
        db.update_user(&people[1].id, None, Some(false), None).await.unwrap();
        assert!(!db.transfer_org_owner(&org, &people[1].id).await.unwrap(), "{name}: deactivated");
        assert!(matches!(db.transfer_org_owner(&org, "no-such-account").await, Err(sqlx::Error::RowNotFound)), "{name}: no member");
        assert_eq!(db.get_membership(&org, &people[0].id).await.unwrap(), Some(Role::Owner), "{name}");
        assert_eq!(db.get_membership(&org, &people[1].id).await.unwrap(), Some(Role::Member), "{name}");
    }
}

/// A person who leaves an org, or may no longer invite, takes their pending invitations with them in the same
/// transaction: those they sent there and, when they leave, those to them. Deactivated, those they sent anywhere. Used
/// ones and other people's stay.
#[tokio::test]
async fn pending_invitations_go_with_the_change_that_ends_them() {
    for (name, db) in stores().await {
        let (here, people) = org(&*db, &[("owner", Role::Owner), ("leaver", Role::Admin), ("demoted", Role::Admin)]).await;
        let (elsewhere, _) = org(&*db, &[]).await;
        let (owner, leaver, demoted) = (&people[0], &people[1], &people[2]);
        db.add_org_member(&elsewhere, &leaver.id, Role::Admin).await.unwrap();
        let unique = |who: &str| format!("{who}-{}@example.com", uuid::Uuid::new_v4());
        let send = async |org: &str, email: &str, from: &User| {
            let inv = invitation(org, email, Role::Member, Some(from));
            db.create_invitation(&inv).await.unwrap();
            inv
        };
        let to_leaver = send(&here, &leaver.email, owner).await;
        let sent_here = send(&here, &unique("a"), leaver).await;
        let sent_there = send(&elsewhere, &unique("b"), leaver).await;
        let used = send(&here, &unique("c"), leaver).await;
        assert_eq!(db.accept_for_a_new_account(&used.token).await.unwrap(), Accepted::Joined, "{name}");
        let others = send(&here, &unique("d"), owner).await;
        let by_demoted = send(&here, &unique("e"), demoted).await;
        let ids = |revoked: Vec<Invitation>| revoked.into_iter().map(|i| i.id).collect::<std::collections::BTreeSet<_>>();
        let these = |some: &[&Invitation]| some.iter().map(|i| i.id.clone()).collect::<std::collections::BTreeSet<_>>();

        let revoked = db.change_member_role(&here, &demoted.id, Role::Admin, Role::Member).await.unwrap().unwrap();
        assert_eq!(ids(revoked), these(&[&by_demoted]), "{name}: moved to a role that can't invite");
        let revoked = db.remove_org_member(&here, &leaver.id, Role::Admin).await.unwrap().unwrap();
        assert_eq!(ids(revoked), these(&[&to_leaver, &sent_here]), "{name}: left");
        for gone in [&to_leaver, &sent_here, &by_demoted] {
            assert!(db.get_invitation(&gone.token).await.unwrap().is_none(), "{name}: {}", gone.email);
        }
        let revoked = db.update_user_with_revoked(&leaver.id, None, Some(false), None, None).await.unwrap().unwrap().1;
        assert_eq!(ids(revoked), these(&[&sent_there]), "{name}: deactivated");
        assert!(db.get_invitation(&used.token).await.unwrap().is_some(), "{name}: a used one stays");
        assert!(db.get_invitation(&others.token).await.unwrap().is_some_and(|i| i.used_at.is_none()), "{name}: someone else's stays");
    }
}

/// Accounts design §4.9 (items 7 and 11): what an invitation needs is judged where it is used up, and a refusal leaves it as it was.
#[tokio::test]
async fn an_invitation_is_judged_as_it_is_used_up() {
    for (name, db) in stores().await {
        let (org, people) = org(&*db, &[("owner", Role::Owner), ("admin", Role::Admin), ("member", Role::Member)]).await;
        let guest = person("guest");
        db.create_user(&guest).await.unwrap();
        let store = async |inv: Invitation| {
            db.create_invitation(&inv).await.unwrap();
            inv.token
        };
        // Refused: the token, and an account that would have joined.
        let expired =
            store(Invitation { expires_at: chrono::Utc::now() - chrono::Duration::minutes(1), ..invitation(&org, &guest.email, Role::Member, None) }).await;
        let outranked = store(invitation(&org, &guest.email, Role::Admin, Some(&people[1]))).await;
        let may_not_invite = store(invitation(&org, &guest.email, Role::Viewer, Some(&people[2]))).await;
        for (token, want) in [
            (expired, Accepted::Expired),
            (outranked, Accepted::SenderRevoked),
            (may_not_invite, Accepted::SenderRevoked),
            ("no-such-token".into(), Accepted::Unusable),
        ] {
            assert_eq!(db.accept_invitation(&token, None, &guest.id).await.unwrap(), want, "{name}");
            let newcomer = person("newcomer");
            assert_eq!(db.accept_invitation(&token, Some(&newcomer), &newcomer.id).await.unwrap(), want, "{name}");
            assert!(db.get_user_by_id(&newcomer.id).await.unwrap().is_none(), "{name}, {want:?}: no account");
            if want != Accepted::Unusable {
                assert!(db.get_invitation(&token).await.unwrap().unwrap().used_at.is_none(), "{name}, {want:?}: still unused");
            }
        }
        db.update_user(&guest.id, None, Some(false), None).await.unwrap();
        let good = store(invitation(&org, &guest.email, Role::Member, Some(&people[1]))).await;
        assert_eq!(db.accept_invitation(&good, None, &guest.id).await.unwrap(), Accepted::AccountInactive, "{name}");
        assert_eq!(db.get_membership(&org, &guest.id).await.unwrap(), None, "{name}: nobody joined");

        db.update_user(&guest.id, None, Some(true), None).await.unwrap();
        assert_eq!(db.accept_invitation(&good, None, &guest.id).await.unwrap(), Accepted::Joined, "{name}");
        assert_eq!(db.accept_invitation(&good, None, &guest.id).await.unwrap(), Accepted::Unusable, "{name}: once");
        assert_eq!(db.get_membership(&org, &guest.id).await.unwrap(), Some(Role::Member), "{name}");
    }
}

/// A revoke is for good, and a key's owner lifts only a block of their own.
#[tokio::test]
async fn a_revoke_outlasts_every_switch_and_a_block_its_maker() {
    for (name, db) in stores().await {
        let (_, people) = org(&*db, &[("owner", Role::Admin)]).await;
        let owner = &people[0].id;
        let hash = || uuid::Uuid::new_v4().to_string();
        let key_hash = hash();
        let key = db.create_api_key("k", &key_hash, "sk_live_x", None, None, "generate", None).await.unwrap();
        db.set_api_key_owner(&key.id, owner).await.unwrap();
        let works =
            async || db.lookup_api_key_by_hash(&key_hash).await.unwrap().is_some() && db.lookup_api_key_with_owner(&key_hash, None).await.unwrap().is_some();
        let switch = async |on: bool, by: &str, any: bool| db.switch_api_key(&key.id, on, by, any).await.unwrap().unwrap();

        assert_eq!((switch(false, owner, false).await, works().await), (KeySwitch::Done, false), "{name}: blocked");
        assert_eq!((switch(true, owner, false).await, works().await), (KeySwitch::Done, true), "{name}: their own block");
        assert_eq!(switch(false, "master-key", true).await, KeySwitch::Done, "{name}");
        for any in [false, true] {
            assert_eq!((switch(true, owner, any).await, works().await), (KeySwitch::BlockedByAnother, false), "{name}: whoever they are");
        }
        assert_eq!(switch(false, owner, false).await, KeySwitch::Done, "{name}: blocked by them too");
        assert_eq!(switch(true, owner, false).await, KeySwitch::BlockedByAnother, "{name}: which doesn't make the block theirs");
        assert_eq!((switch(true, "somebody-else", true).await, works().await), (KeySwitch::Done, true), "{name}");

        assert!(db.revoke_api_key(&key.id).await.unwrap(), "{name}");
        let revoked_at = db.get_api_key(&key.id).await.unwrap().unwrap().revoked_at.expect("when");
        assert_eq!((switch(true, "master-key", true).await, works().await), (KeySwitch::Revoked, false), "{name}");
        assert_eq!(switch(false, "master-key", true).await, KeySwitch::Done, "{name}: off is where it is");
        assert_eq!((switch(true, "master-key", true).await, works().await), (KeySwitch::Revoked, false), "{name}: still for good");
        assert!(db.rotate_api_key(&key.id, "pk_live_y", &hash(), "sk_live_y", None).await.unwrap().is_none(), "{name}: and gets no new secret");
        assert!(db.revoke_api_key(&key.id).await.unwrap(), "{name}: again");
        assert_eq!(db.get_api_key(&key.id).await.unwrap().unwrap().revoked_at, Some(revoked_at), "{name}: since the first time");
        assert_eq!(db.switch_api_key(&uuid::Uuid::new_v4(), true, owner, true).await.unwrap(), None, "{name}: no such key");
    }
}

/// The Owner of a key's organization lifts any block on their own key, for as long as they are its Owner. Owning
/// another organization gives nobody that.
#[tokio::test]
async fn an_owner_lifts_any_block_on_their_own_key() {
    let id = || uuid::Uuid::new_v4().to_string();
    for (name, db) in stores().await {
        let (org_id, people) = org(&*db, &[("owner", Role::Owner), ("admin", Role::Admin)]).await;
        let (_, elsewhere) = org(&*db, &[("owner-elsewhere", Role::Owner)]).await;
        db.add_org_member(&org_id, &elsewhere[0].id, Role::Admin).await.unwrap();
        let app = Application {
            id: id(),
            org_id: org_id.clone(),
            name: "App".into(),
            slug: "app".into(),
            status: "active".into(),
            created_at: chrono::Utc::now(),
            updated_at: chrono::Utc::now(),
        };
        db.create_application(&app).await.unwrap();
        let lifts = async |who: &User| {
            let key =
                db.create_api_key_scoped(&org_id, &app.id, &format!("pk_{}", id()), "k", &id(), "sk_live_x", None, None, "generate", None, None).await.unwrap();
            db.set_api_key_owner(&key.id, &who.id).await.unwrap();
            assert_eq!(db.switch_api_key(&key.id, false, "somebody-else", true).await.unwrap(), Some(KeySwitch::Done), "{name}");
            db.switch_api_key(&key.id, true, &who.id, true).await.unwrap().unwrap()
        };
        assert_eq!(lifts(&people[0]).await, KeySwitch::Done, "{name}: the Owner");
        assert_eq!(lifts(&people[1]).await, KeySwitch::BlockedByAnother, "{name}: an Admin");
        assert_eq!(lifts(&elsewhere[0]).await, KeySwitch::BlockedByAnother, "{name}: the Owner of another organization");
        assert!(db.transfer_org_owner(&org_id, &people[1].id).await.unwrap(), "{name}");
        assert_eq!(lifts(&people[0]).await, KeySwitch::BlockedByAnother, "{name}: no longer the Owner");
        assert_eq!(lifts(&people[1]).await, KeySwitch::Done, "{name}: the Owner now");
    }
}

/// Nobody is recorded for a block from before migration 046, so whoever may write every key of the org lifts it.
#[tokio::test]
async fn an_unsigned_block_is_lifted_by_whoever_may_write_every_key() {
    let db = SqliteDatabase::connect("sqlite::memory:").await.unwrap();
    let (_, people) = org(&db, &[("owner", Role::Member)]).await;
    use super::prelude::*;
    let key = db.create_api_key("k", "hash", "sk_live_x", None, None, "generate", None).await.unwrap();
    db.set_api_key_owner(&key.id, &people[0].id).await.unwrap();
    sqlx::query("UPDATE api_keys SET is_active = 0").execute(db.pool()).await.unwrap();
    assert_eq!(db.switch_api_key(&key.id, true, &people[0].id, false).await.unwrap(), Some(KeySwitch::BlockedByAnother));
    assert_eq!(db.switch_api_key(&key.id, true, &people[0].id, true).await.unwrap(), Some(KeySwitch::Done));
}

/// Accounts design §4.9 (item 9): a reset link's expiry is judged where the link is used up.
#[tokio::test]
async fn an_expired_link_sets_no_password() {
    for (name, db) in stores().await {
        let (_, people) = org(&*db, &[("member", Role::Member)]).await;
        let expired = link(&people[0], chrono::Duration::minutes(-1));
        db.create_password_reset(&expired).await.unwrap();
        let _ = db.confirm_password_reset(&expired.token, "a-new-hash", crate::config::Mode::Hosted).await.unwrap();
        assert_eq!(db.get_user_by_id(&people[0].id).await.unwrap().unwrap().password_hash.as_deref(), Some("not-a-hash"), "{name}");
    }
}

/// Accounts design §4.9 (item 10): of two links issued at once for one account, one works.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_links_issued_at_once_leave_one() {
    for (name, db) in stores().await {
        for round in 0..20 {
            let (_, people) = org(&*db, &[("member", Role::Member)]).await;
            let links: Vec<_> = (0..4).map(|_| link(&people[0], chrono::Duration::hours(1))).collect();
            let issues: Vec<_> = links
                .iter()
                .cloned()
                .map(|l| {
                    let db = db.clone();
                    tokio::spawn(async move { db.create_password_reset(&l).await })
                })
                .collect();
            for issue in issues {
                issue.await.unwrap().unwrap();
            }
            let mut usable = 0;
            for l in &links {
                usable += usize::from(db.get_password_reset(&l.token).await.unwrap().is_some_and(|l| l.used_at.is_none()));
            }
            assert_eq!(usable, 1, "{name}, round {round}");
        }
    }
}

/// GitHub and Google taken off an account at once: one of them stays, since the account has no other way in. And
/// a session that has ended takes nothing off.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_disconnects_at_once_leave_a_way_in() {
    use super::{Disconnected, SignInWays};
    use crate::auth::tokens::token_hash;
    let ways = SignInWays { password: true, github: true, google: true };
    for (name, db) in stores().await {
        for round in 0..5 {
            let mut pat = person("pat");
            pat.password_hash = None;
            pat.oauth_github_id = Some(format!("github-{}", pat.id));
            pat.oauth_google_id = Some(format!("google-{}", pat.id));
            db.create_user(&pat).await.unwrap();
            let now = chrono::Utc::now();
            let session = Session {
                id: format!("cookie-{}", pat.id),
                user_id: pat.id.clone(),
                created_at: now,
                expires_at: now + chrono::Duration::days(7),
                ip: None,
                user_agent: None,
                csrf_token: "csrf".into(),
            };
            db.create_session(&session).await.unwrap();
            let asking = token_hash(&session.id);
            let (github, google) = tokio::join!(db.disconnect_oauth(&pat.id, "github", ways, &asking), db.disconnect_oauth(&pat.id, "google", ways, &asking));
            let got = [github.unwrap(), google.unwrap()];
            assert!(got.contains(&Disconnected::Done) && got.contains(&Disconnected::LastWayIn), "{name}, round {round}: {got:?}");
            let after = db.get_user_by_id(&pat.id).await.unwrap().unwrap();
            assert_ne!(after.oauth_github_id.is_some(), after.oauth_google_id.is_some(), "{name}: one is left: {after:?}");

            let left = if after.oauth_github_id.is_some() { "github" } else { "google" };
            db.delete_session(&asking).await.unwrap();
            assert_eq!(db.disconnect_oauth(&pat.id, left, ways, &asking).await.unwrap(), Disconnected::SignInEnded, "{name}");
        }
    }
}

/// Accounts design §4.9 (item 4): ending a person's sign-ins while they disconnect their apps locks both the same way round.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ending_sign_ins_and_revoking_grants_do_not_deadlock() {
    use crate::mcp::oauth::store::{Grant, OAuthClient, Registration, TokenKind, TokenRow};
    for (name, db) in stores().await {
        for round in 0..25 {
            let (org, people) = org(&*db, &[("member", Role::Member)]).await;
            let store = db.mcp_oauth().unwrap();
            let now = chrono::Utc::now();
            let mut grants = Vec::new();
            for i in 0..6 {
                let client = OAuthClient {
                    client_id: uuid::Uuid::new_v4().to_string(),
                    registration: Registration::Dcr,
                    client_name: format!("app {i}"),
                    redirect_uris: vec!["http://127.0.0.1/cb".into()],
                    logo_uri: None,
                    client_uri: None,
                    metadata: serde_json::Value::Null,
                    created_at: now,
                    refreshed_at: now,
                    last_used_at: None,
                };
                store.upsert_client(&client).await.unwrap();
                let grant = Grant {
                    id: uuid::Uuid::new_v4().to_string(),
                    client_id: client.client_id,
                    user_id: people[0].id.clone(),
                    org_id: org.clone(),
                    app_id: None,
                    surface: crate::mcp::Surface::Ai,
                    scopes: vec!["ai:read".into()],
                    created_at: now,
                    last_used_at: None,
                    revoked_at: None,
                    sign_in_epoch: 0,
                };
                store.insert_grant(&grant).await.unwrap();
                for kind in [TokenKind::Access, TokenKind::Refresh] {
                    let token = TokenRow {
                        token_hash: uuid::Uuid::new_v4().to_string(),
                        grant_id: grant.id.clone(),
                        kind,
                        created_at: now,
                        expires_at: now + chrono::Duration::hours(1),
                        rotated_at: None,
                        revoked_at: None,
                    };
                    store.insert_token(&token).await.unwrap();
                }
                grants.push(grant.id);
            }
            let user = people[0].id.clone();
            let ending = {
                let db = db.clone();
                tokio::spawn(async move { db.update_user(&user, None, Some(false), None).await.map(|_| ()) })
            };
            let revoking: Vec<_> = grants
                .into_iter()
                .map(|id| {
                    let db = db.clone();
                    tokio::spawn(async move { db.mcp_oauth().unwrap().revoke_grant(&id, chrono::Utc::now()).await.map(|_| ()) })
                })
                .collect();
            ending.await.unwrap().unwrap_or_else(|e| panic!("{name}, round {round}, ending the sign-ins: {e}"));
            for r in revoking {
                r.await.unwrap().unwrap_or_else(|e| panic!("{name}, round {round}, revoking a grant: {e}"));
            }
        }
    }
}

/// The keys migration 046 meets: `(key, whether it is on, what the audit log says of it, oldest first, whether it then
/// counts as revoked)`.
const KEYS_BEFORE_046: [(&str, bool, &[&str], bool); 9] = [
    ("on", true, &[], false),
    ("on again", true, &["key.block", "key.unblock"], false),
    ("blocked", false, &["key.block"], false),
    ("blocked again", false, &["key.block", "key.unblock", "key.block"], false),
    ("revoked", false, &["key.revoke"], true),
    ("blocked, then revoked", false, &["key.block", "key.revoke"], true),
    ("switched off by an edit", false, &["key.update"], true),
    ("unblocked, then switched off", false, &["key.block", "key.unblock"], true),
    ("off, and nobody said why", false, &[], true),
];

/// Runs the migrations before 046 on an empty database, puts [`KEYS_BEFORE_046`] and a sign-in attempt in, and runs the
/// rest: the keys that then count as revoked, and how many attempts are left.
macro_rules! through_046 {
    ($pool:expr, $migrations:literal) => {{
        let pool = $pool;
        let mut before = sqlx::migrate!($migrations);
        before.migrations = std::borrow::Cow::Owned(before.migrations.iter().filter(|m| m.version < 20240101000046).cloned().collect());
        before.run(&pool).await.expect("the migrations before 046");
        let mut rows = vec!["INSERT INTO login_attempts (email, success) VALUES ('someone@example.com', FALSE)".to_string()];
        for (key, on, log, _) in KEYS_BEFORE_046 {
            rows.push(format!("INSERT INTO api_keys (id, name, key_hash, key_prefix, is_active) VALUES ('{key}', '{key}', '{key}', 'lg-k', {on})"));
            for (n, action) in log.iter().enumerate() {
                rows.push(format!(
                    "INSERT INTO audit_log (id, actor_label, action, target_type, target_id, created_at) \
                     VALUES ('{key} {n}', 'owner@example.com', '{action}', 'api_key', '{key}', '2026-12-0{} 10:00:00')",
                    n + 1
                ));
            }
        }
        for row in rows {
            sqlx::query(&row).execute(&pool).await.unwrap_or_else(|e| panic!("{row}: {e}"));
        }
        sqlx::migrate!($migrations).run(&pool).await.expect("046 and those after it");
        let mut revoked: Vec<String> = sqlx::query_scalar("SELECT id FROM api_keys WHERE revoked_at IS NOT NULL").fetch_all(&pool).await.unwrap();
        revoked.sort();
        let attempts: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM login_attempts").fetch_one(&pool).await.unwrap();
        pool.close().await;
        (revoked, attempts)
    }};
}

/// Until 046 a revoke wrote only what a block writes, so the audit log says which an inactive key is. Taken for
/// blocked, a revoked key could be switched on again.
#[tokio::test]
async fn migration_0046_tells_revoked_keys_from_blocked_ones() {
    let mut expected: Vec<&str> = KEYS_BEFORE_046.iter().filter(|(.., revoked)| *revoked).map(|(key, ..)| *key).collect();
    expected.sort_unstable();
    let one = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1);
    let (revoked, attempts) = through_046!(one.connect("sqlite::memory:").await.unwrap(), "./migrations/sqlite");
    assert_eq!((revoked.iter().map(String::as_str).collect::<Vec<_>>(), attempts), (expected.clone(), 0), "sqlite");

    let Ok(url) = std::env::var("LITEGEN_PG_TEST_URL") else {
        eprintln!("skipping the Postgres half: set LITEGEN_PG_TEST_URL");
        return;
    };
    let server = sqlx::PgPool::connect(&url).await.unwrap();
    let name = format!("litegen_mig0046_{}", uuid::Uuid::new_v4().simple());
    sqlx::query(&format!("CREATE DATABASE {name}")).execute(&server).await.unwrap();
    let mut scratch = reqwest::Url::parse(&url).unwrap();
    scratch.set_path(&format!("/{name}"));
    let one = sqlx::postgres::PgPoolOptions::new().max_connections(1);
    let (revoked, attempts) = through_046!(one.connect(scratch.as_str()).await.unwrap(), "./migrations/postgres");
    sqlx::query(&format!("DROP DATABASE {name} WITH (FORCE)")).execute(&server).await.unwrap();
    assert_eq!((revoked.iter().map(String::as_str).collect::<Vec<_>>(), attempts), (expected, 0), "postgres");
}
