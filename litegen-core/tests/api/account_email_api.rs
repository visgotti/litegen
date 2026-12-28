//! The address of an account: changed by its owner with their password (`PATCH /v1/account`), or by whoever looks after the accounts
//! (`PATCH /v1/users/{id}`). A mistyped one used to stay for good. And when somebody last signed in, which begins with signing up.

use litegen::config::Mode;
use litegen::types::{Role, User};
use people::{on_each_database, recorded, PASSWORD};
use serde_json::{json, Value};

use crate::people;

const MISTYPED: &str = "ann@exmaple.com";
const RIGHT: &str = "ann@example.com";

fn to(email: &str) -> Option<Value> {
    Some(json!({ "email": email, "current_password": PASSWORD }))
}

#[tokio::test]
async fn a_person_corrects_their_own_address() {
    on_each_database(
        Mode::Hosted,
        |_| {},
        async |g| {
            let ann = g.sign_up(MISTYPED).await;
            let elsewhere = g.log_in(MISTYPED, PASSWORD).await.sign_in();
            let changed = g.person(&ann, "PATCH", "/v1/account", to(" Ann@Example.com ")).await.ok();
            assert_eq!((changed["id"].as_str(), changed["email"].as_str()), (Some(&*ann.id), Some(RIGHT)), "{changed}");

            assert_eq!(g.log_in(MISTYPED, PASSWORD).await.said(), (401, "invalid_credentials"));
            assert_eq!(g.log_in(RIGHT, PASSWORD).await.status, 200);
            // As after a new password: this browser stays signed in, and no other.
            assert_eq!(g.person(&ann, "GET", "/v1/account", None).await.ok()["email"], RIGHT);
            assert_eq!(g.browser(&elsewhere, None, "GET", "/v1/account", None).await.status, 401);
            let [entry] = &g.audited(&ann, "account.change_email", 1).await[..] else { unreachable!() };
            assert_eq!((recorded(entry, "before_json"), recorded(entry, "after_json")), (json!({ "email": MISTYPED }), json!({ "email": RIGHT })), "{entry}");
            // The address left behind is anybody's again.
            assert_eq!(g.sign_up(MISTYPED).await.email, MISTYPED);
        },
    )
    .await;
}

#[tokio::test]
async fn an_address_and_a_password_change_together_or_not_at_all() {
    on_each_database(
        Mode::Hosted,
        |_| {},
        async |g| {
            let (ann, bob) = (g.sign_up(MISTYPED).await, g.sign_up("bob@example.com").await);
            let both = |email: &str| Some(json!({ "email": email, "current_password": PASSWORD, "new_password": "another-long-password-2" }));
            assert_eq!(g.person(&ann, "PATCH", "/v1/account", both(&bob.email)).await.said(), (409, "email_taken"));
            assert_eq!(g.log_in(MISTYPED, PASSWORD).await.status, 200, "neither changed");
            g.person(&ann, "PATCH", "/v1/account", both(RIGHT)).await.ok();
            assert_eq!(g.log_in(RIGHT, PASSWORD).await.said(), (401, "invalid_credentials"));
            assert_eq!(g.log_in(RIGHT, "another-long-password-2").await.status, 200);
        },
    )
    .await;
}

#[tokio::test]
async fn an_address_that_cannot_be_theirs_is_refused() {
    on_each_database(
        Mode::Hosted,
        |_| {},
        async |g| {
            let (ann, bob) = (g.sign_up(MISTYPED).await, g.sign_up("bob@example.com").await);
            for (body, refusal) in [
                (json!({ "email": RIGHT }), (400, "current_password_required")),
                (json!({ "email": RIGHT, "current_password": "not-the-password-1" }), (400, "wrong_password")),
                (json!({ "email": "ann at example", "current_password": PASSWORD }), (400, "invalid_email")),
                (json!({ "email": "Bob@Example.com", "current_password": PASSWORD }), (409, "email_taken")),
                (json!({ "email": "Ann@Exmaple.com", "current_password": PASSWORD }), (400, "no_changes")),
                (json!({ "current_password": PASSWORD }), (400, "no_changes")),
            ] {
                let answer = g.person(&ann, "PATCH", "/v1/account", Some(body.clone())).await;
                assert_eq!(answer.said(), refusal, "{body}: {}", answer.body);
            }
            // Who signs in with GitHub alone has no password to say it is them with.
            let now = chrono::Utc::now();
            let user = User {
                id: format!("user-{}", uuid::Uuid::new_v4()),
                email: "carl@example.com".into(),
                password_hash: None,
                role: Role::Member,
                oauth_github_id: Some("4711".into()),
                oauth_google_id: None,
                created_at: now,
                updated_at: now,
                last_login_at: None,
                is_active: true,
                sign_in_epoch: 0,
            };
            g.db.create_user(&user).await.unwrap();
            let session = litegen::types::Session {
                id: "carls-session-token".into(),
                user_id: user.id.clone(),
                created_at: now,
                expires_at: now + chrono::Duration::days(1),
                ip: None,
                user_agent: None,
                csrf_token: "carls".into(),
            };
            g.db.create_session(&session).await.unwrap();
            let carl = people::SignIn { session: session.id, csrf: session.csrf_token };
            let answer = g.browser(&carl, None, "PATCH", "/v1/account", to("carl@elsewhere.example")).await;
            assert_eq!(answer.said(), (400, "no_password_set"), "{}", answer.body);
            assert!(answer.message().contains("administrator"), "who can help: {}", answer.message());
            assert_eq!(g.log_in(&bob.email, PASSWORD).await.status, 200);
            assert_eq!(g.log_in(MISTYPED, PASSWORD).await.status, 200, "nothing changed");
        },
    )
    .await;
}

/// The operator of a hosted gateway corrects it for who can't sign in, and those who signed in as who it was are out.
#[tokio::test]
async fn whoever_looks_after_the_accounts_corrects_one() {
    on_each_database(
        Mode::Hosted,
        |_| {},
        async |g| {
            let (ann, bob) = (g.sign_up(MISTYPED).await, g.sign_up("bob@example.com").await);
            let account = format!("/v1/users/{}", ann.id);
            assert_eq!(g.person(&bob, "PATCH", &account, Some(json!({ "email": RIGHT }))).await.status, 403);
            for (email, refusal) in [("bob@example.com", (409, "email_taken")), ("ann", (400, "invalid_email"))] {
                assert_eq!(g.operator("PATCH", &account, Some(json!({ "email": email }))).await.said(), refusal, "{email}");
            }
            assert_eq!(g.person(&ann, "GET", "/v1/account", None).await.status, 200, "a refusal ends nothing");
            let changed = g.operator("PATCH", &account, Some(json!({ "email": "Ann@example.com" }))).await.ok();
            assert_eq!(
                (changed["email"].as_str(), changed["role"].as_str(), changed["is_active"].as_bool()),
                (Some(RIGHT), Some("owner"), Some(true)),
                "{changed}"
            );
            assert_eq!(g.person(&ann, "GET", "/v1/account", None).await.status, 401);
            assert_eq!(g.log_in(MISTYPED, PASSWORD).await.said(), (401, "invalid_credentials"));
            assert_eq!(g.log_in(RIGHT, PASSWORD).await.status, 200);
        },
    )
    .await;
}

/// In a single-tenant deployment its Owner and Admins look after the accounts, each those below them.
#[tokio::test]
async fn an_admin_corrects_the_address_of_who_is_below_them() {
    on_each_database(
        Mode::SingleTenant,
        |_| {},
        async |g| {
            let owner = g.sign_up("owner@example.com").await;
            let admin = g.invited(&owner, "admin@example.com", "admin").await;
            let member = g.invited(&owner, "membr@example.com", "member").await;
            let correct = async |who: &people::Person, whose: &people::Person, email: &str| {
                let answer = g.person(who, "PATCH", &format!("/v1/users/{}", whose.id), Some(json!({ "email": email }))).await;
                let own = who.id == whose.id;
                assert_eq!(answer.message().contains("PATCH /v1/account"), own, "where one's own is changed: {}", answer.body);
                (answer.status, answer.code().to_string())
            };
            let refused = (403, "forbidden_permission".to_string());
            assert_eq!(correct(&admin, &owner, "gone@example.com").await, refused, "the Owner's");
            assert_eq!(correct(&member, &admin, "gone@example.com").await, refused, "above them");
            assert_eq!(correct(&admin, &admin, "gone@example.com").await, refused, "their own has a way of its own");
            assert_eq!(correct(&admin, &member, "member@example.com").await, (200, String::new()));
            assert_eq!(g.log_in("member@example.com", PASSWORD).await.status, 200);
            let [entry] = &g.audited(&owner, "user.update", 1).await[..] else { unreachable!() };
            assert_eq!(
                (recorded(entry, "before_json")["email"].as_str(), recorded(entry, "after_json")["email"].as_str()),
                (Some("membr@example.com"), Some("member@example.com")),
                "{entry}"
            );
        },
    )
    .await;
}

/// Signing up signs in, and so does accepting an invitation: "Never" is for who never did.
#[tokio::test]
async fn a_first_sign_in_counts_as_one() {
    on_each_database(
        Mode::Hosted,
        |_| {},
        async |g| {
            let body = json!({ "email": "ann@example.com", "password": PASSWORD });
            let signed_up = g.send("POST", "/v1/auth/signup", Some(body), &[]).await;
            assert!(signed_up.body["user"]["last_login_at"].is_string(), "{}", signed_up.body);
            let org = signed_up.body["org"]["id"].as_str().unwrap().to_string();
            let account = g.browser(&signed_up.sign_in(), Some(&org), "GET", "/v1/account", None).await.ok();
            assert!(account["last_login_at"].is_string(), "{account}");

            let bob = g.sign_up("bob@example.com").await;
            let new = g.invited(&bob, "new@example.com", "member").await;
            // An account from before signing up counted, which joins with its password.
            let last = async |id: &str| g.db.get_user_by_id(id).await.unwrap().unwrap().last_login_at;
            assert!(last(&new.id).await.is_some());
            let before = last(&bob.id).await.expect("he signed up");
            tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
            let ann = g.log_in("ann@example.com", PASSWORD).await.sign_in();
            let invited = g
                .browser(&ann, Some(&org), "POST", &format!("/v1/orgs/{org}/members"), Some(json!({ "email": "bob@example.com", "role": "member" })))
                .await
                .ok();
            let token = invited["_dev_token"].as_str().unwrap();
            g.send("POST", &format!("/v1/auth/invitations/{token}/accept"), Some(json!({ "password": PASSWORD })), &[]).await.ok();
            assert!(last(&bob.id).await.unwrap() > before, "he signed in with it");
        },
    )
    .await;
}

/// The link comes in a chat or a mail of somebody's own. Whoever opens it is told what they would join, and who asks them to.
#[tokio::test]
async fn an_invitation_says_to_what_and_from_whom() {
    on_each_database(
        Mode::Hosted,
        |_| {},
        async |g| {
            let ann = g.sign_up("ann@example.com").await;
            let org = g.person(&ann, "PATCH", &format!("/v1/orgs/{}", ann.org), Some(json!({ "name": "Acme Studios" }))).await.ok();
            assert_eq!(org["name"], "Acme Studios");
            let invite = async |by_ann: bool, email: &str| {
                let (path, body) = (format!("/v1/orgs/{}/members", ann.org), Some(json!({ "email": email, "role": "member" })));
                let made = if by_ann { g.person(&ann, "POST", &path, body).await } else { g.operator("POST", &path, body).await };
                let token = made.ok()["token"].as_str().unwrap().to_string();
                g.send("GET", &format!("/v1/auth/invitations/{token}"), None, &[]).await.ok()
            };
            let said = invite(true, "bob@example.com").await;
            assert_eq!(
                (&said["org_name"], &said["invited_by"], &said["email"], &said["role"]),
                (&json!("Acme Studios"), &json!("ann@example.com"), &json!("bob@example.com"), &json!("member")),
                "{said}"
            );
            // The operator's key is nobody's.
            let said = invite(false, "carl@example.com").await;
            assert_eq!((&said["org_name"], &said["invited_by"]), (&json!("Acme Studios"), &Value::Null), "{said}");
            assert!(said.as_object().unwrap().contains_key("invited_by"), "{said}");
        },
    )
    .await;
}

/// Whoever changes their password shuts out everybody who had a way into the account. A link that sets another was one of them.
#[tokio::test]
async fn a_new_password_ends_the_reset_link_that_was_made_before_it() {
    const NEW: &str = "another-long-password-2";
    for mode in [Mode::Hosted, Mode::SingleTenant] {
        on_each_database(
            mode,
            |_| {},
            async |g| {
                let owner = g.sign_up("owner@example.com").await;
                let ann = g.invited(&owner, RIGHT, "member").await;
                let link =
                    async || g.person(&owner, "POST", &format!("/v1/users/{}/password-reset", ann.id), None).await.ok()["token"].as_str().unwrap().to_string();
                let opened = async |token: String| {
                    g.send("POST", "/v1/auth/password-reset/confirm", Some(json!({ "token": token, "new_password": "a-third-long-password-3" })), &[]).await
                };

                let before = link().await;
                g.person(&ann, "PATCH", "/v1/account", Some(json!({ "current_password": PASSWORD, "new_password": NEW }))).await.ok();
                assert_eq!(opened(before).await.said(), (400, "invalid_token"));
                assert_eq!(g.log_in(RIGHT, NEW).await.status, 200, "the password they chose is the one that works");

                // One made since is as good as any.
                let after = link().await;
                assert_eq!(opened(after).await.status, 204);
                assert_eq!(g.log_in(RIGHT, "a-third-long-password-3").await.status, 200);
            },
        )
        .await;
    }
}
