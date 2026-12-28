//! Signing in with GitHub and Google through the real router, with a server of the test's own in their place.

use super::*;

use axum::body::Body;
use axum::http::Request;
use axum::Router;
use tower::ServiceExt;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::api::handlers::create_router;
use crate::capabilities::CapabilityRegistry;
use crate::config::{AppConfig, CacheGlobalConfig};
use crate::db::prelude::*;
use crate::db::sqlite::SqliteDatabase;
use crate::proxy::cache::GenerationCache;
use crate::proxy::materializer::Materializer;
use crate::proxy::registry::ProviderRegistry;
use crate::proxy::router::ProxyRouter;
use crate::types::Invitation;

// ─── A deployment, the providers, and a browser ──────────────────────────────

struct Deployment {
    app: Router,
    db: Arc<SqliteDatabase>,
}

/// Both providers set up, their addresses `at`'s.
fn both_at(at: &str) -> OAuthConfig {
    let config = |id: &str| Some(ProviderConfig { client_id: id.into(), client_secret: "a-client-secret".into() });
    OAuthConfig {
        github: config("gh-id"),
        google: config("g-id"),
        callback_base: Some("https://app.example.com".into()),
        github_api_base: Some(at.into()),
        github_token_base: Some(at.into()),
        google_token_base: Some(at.into()),
        google_userinfo_base: Some(at.into()),
        ..Default::default()
    }
}

async fn deployment(mode: Mode, oauth: OAuthConfig) -> Deployment {
    deployment_with(mode, oauth, AppConfig::default()).await
}

async fn deployment_with(mode: Mode, oauth: OAuthConfig, config: AppConfig) -> Deployment {
    let allow_password = config.auth.allow_password;
    let db = Arc::new(SqliteDatabase::connect("sqlite::memory:").await.unwrap());
    let cache = Arc::new(GenerationCache::new(&CacheGlobalConfig::default()));
    let state = AppState {
        router: Arc::new(ProxyRouter::new(Arc::new(ProviderRegistry::new()), cache, Arc::new(config))),
        db: db.clone(),
        master_key: Some("test-master-key".into()),
        registry: Arc::new(CapabilityRegistry::shipped()),
        materializer: Arc::new(Materializer::new()),
        rate_limiter: Arc::new(crate::api::middleware::rate_limit::RateLimiter::new()),
        in_flight: Arc::new(crate::api::middleware::backpressure::InFlightLimit::new(64)),
        oauth,
        mode,
        secrets_key: None,
        dev: crate::config::DevFlags::default(),
        allow_password,
    };
    Deployment { app: create_router(Arc::new(state)), db }
}

/// GitHub and Google, both saying that whoever comes is `id` with `email`.
async fn providers(id: &str, email: &str) -> MockServer {
    providers_answering(
        id,
        json!([{ "email": "other@x.com", "primary": false, "verified": true }, { "email": email, "primary": true, "verified": true }]),
        json!(true),
    )
    .await
}

async fn providers_answering(id: &str, github_emails: Value, google_verified: Value) -> MockServer {
    let server = MockServer::start().await;
    let email = github_emails.as_array().and_then(|all| all.last()).map(|e| e["email"].clone()).unwrap_or_default();
    let github_id: Value = id.parse::<u64>().map_or(json!(id), |n| json!(n));
    for (how, at, answer) in [
        ("POST", "/login/oauth/access_token", json!({ "access_token": "a-token", "token_type": "bearer", "scope": "user:email" })),
        ("GET", "/user", json!({ "id": github_id, "login": "someone" })),
        ("GET", "/user/emails", github_emails),
        ("POST", "/token", json!({ "access_token": "a-token", "id_token": "an-id-token", "expires_in": 3600, "token_type": "Bearer" })),
        ("GET", "/v1/userinfo", json!({ "sub": id, "email": email, "email_verified": google_verified, "name": "Someone" })),
    ] {
        Mock::given(method(how)).and(path(at)).respond_with(ResponseTemplate::new(200).set_body_json(answer)).mount(&server).await;
    }
    server
}

struct Answer {
    status: StatusCode,
    /// `Location`, or "".
    to: String,
    cookies: Vec<String>,
    body: String,
}

impl Answer {
    /// The value it sets the cookie `name` to; `None` when it doesn't, or clears it.
    fn sets(&self, name: &str) -> Option<String> {
        self.cookies.iter().find_map(|c| c.strip_prefix(&format!("{name}=")).map(|c| c.split(';').next().unwrap_or("").to_string())).filter(|v| !v.is_empty())
    }

    fn clears(&self, name: &str) -> bool {
        self.cookies.iter().any(|c| c.starts_with(&format!("{name}=;")) && c.contains("Max-Age=0"))
    }

    /// A redirect to `to` with no session, and nothing left of the round trip.
    fn is_refused_to(&self, to: &str, what: &str) {
        assert_eq!((self.status, self.to.as_str()), (StatusCode::FOUND, to), "{what}: {}", self.body);
        assert_eq!(self.sets("litegen_session"), None, "{what}: nobody signs in");
        for name in ROUND_TRIP {
            assert!(self.clears(name), "{what}: {name} is cleared: {:?}", self.cookies);
        }
    }

    /// A redirect to `to`, signed in, with nothing left of the round trip: the session's cookies.
    fn is_signed_in_at(&self, to: &str, what: &str) -> String {
        assert_eq!((self.status, self.to.as_str()), (StatusCode::FOUND, to), "{what}: {}", self.body);
        for name in ROUND_TRIP {
            assert!(self.clears(name), "{what}: {name} is cleared: {:?}", self.cookies);
        }
        let session = self.sets("litegen_session").unwrap_or_else(|| panic!("{what}: no session in {:?}", self.cookies));
        format!("litegen_session={session}; litegen_csrf={}", self.sets("litegen_csrf").unwrap())
    }
}

impl Deployment {
    async fn send(&self, how: &str, uri: &str, headers: &[(&str, &str)]) -> Answer {
        let mut request = Request::builder().method(how).uri(uri);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let mut request = request.body(Body::empty()).unwrap();
        request.extensions_mut().insert(axum::extract::ConnectInfo(std::net::SocketAddr::from(([203, 0, 113, 5], 40000))));
        let answer = self.app.clone().oneshot(request).await.unwrap();
        let text = |v: &HeaderValue| v.to_str().unwrap_or("").to_string();
        let (status, to) = (answer.status(), answer.headers().get("location").map(text).unwrap_or_default());
        let cookies = answer.headers().get_all("set-cookie").iter().map(text).collect();
        let body = axum::body::to_bytes(answer.into_body(), usize::MAX).await.unwrap();
        Answer { status, to, cookies, body: String::from_utf8_lossy(&body).to_string() }
    }

    /// The provider sends the browser back with a code, `cookies` beside the round trip's own.
    async fn come_back(&self, from: Provider, cookies: &str) -> Answer {
        let cookies = format!("litegen_oauth_state=s; litegen_oauth_provider={}; {cookies}", from.name());
        self.send("GET", "/auth/redirect?code=c&state=s", &[("cookie", &cookies), ("user-agent", "Firefox/200 (a test)")]).await
    }

    async fn account(&self, email: &str, password: Option<&str>, github: Option<&str>, google: Option<&str>) -> User {
        let now = chrono::Utc::now();
        let account = User {
            id: format!("user-{}", uuid::Uuid::new_v4()),
            email: email.into(),
            password_hash: password.map(str::to_string),
            role: Role::Member,
            oauth_github_id: github.map(str::to_string),
            oauth_google_id: google.map(str::to_string),
            created_at: now,
            updated_at: now,
            last_login_at: None,
            is_active: true,
            sign_in_epoch: 0,
        };
        self.db.create_user(&account).await.unwrap();
        account
    }

    /// `account` with a session: its cookie, its CSRF token.
    async fn signed_in(&self, account: &User) -> (String, String) {
        let db: Arc<dyn crate::db::DatabaseStore> = self.db.clone();
        let (session, csrf, _, _) = create_session_cookies(&db, &account.id, &Visitor::default(), None, true).await.unwrap();
        (session, csrf)
    }

    /// An org whose Owner invites `email` to `role`: the org, its Owner and the invitation, whose token is `invtok`.
    async fn invites(&self, email: &str, role: Role) -> (String, User, Invitation) {
        let owner = self.account("inviter@x.com", None, Some("inviter-github"), None).await;
        let db: Arc<dyn crate::db::DatabaseStore> = self.db.clone();
        create_org_for_user(&db, crate::db::OrgOwner::Existing(&owner.id), "inviter@x.com", Some("Acme".into())).await.unwrap();
        let org = self.db.list_orgs_for_user(&owner.id, None, 1, 100).await.unwrap().0[0].0.id.clone();
        let now = chrono::Utc::now();
        let sent = Invitation {
            id: uuid::Uuid::new_v4().to_string(),
            email: email.into(),
            role,
            token: "invtok".into(),
            invited_by: Some(owner.id.clone()),
            org_id: org.clone(),
            expires_at: now + chrono::Duration::days(7),
            used_at: None,
            created_at: now,
        };
        self.db.create_invitation(&sent).await.unwrap();
        (org, owner, sent)
    }

    async fn invitation_is_unused(&self) -> bool {
        self.db.get_invitation("invtok").await.unwrap().is_some_and(|i| i.used_at.is_none())
    }
}

const INVITED: &str = "litegen_oauth_invite=invtok";

// ─── Signing in ───────────────────────────────────────────────────────────────

#[tokio::test]
async fn whoever_is_connected_signs_in_whichever_the_provider() {
    let server = providers("12345", "alice@x.com").await;
    for provider in Provider::ALL {
        let d = deployment(Mode::SingleTenant, both_at(&server.uri())).await;
        let connected = |p: Provider| (p == provider).then_some("12345");
        let alice = d.account("alice@x.com", None, connected(Provider::GitHub), connected(Provider::Google)).await;
        d.come_back(provider, "").await.is_signed_in_at("/", provider.name());
        // The address and the browser tell her sessions apart.
        let sessions = d.db.list_user_sessions(&alice.id, 1, 100).await.unwrap().0;
        assert_eq!((sessions[0].ip.as_deref(), sessions[0].user_agent.as_deref()), (Some("203.0.113.5"), Some("Firefox/200 (a test)")));
        assert!(d.db.get_user_by_id(&alice.id).await.unwrap().unwrap().last_login_at.is_some());
    }
}

/// A sign-in that fails ends on the sign-in page with a code, whatever went wrong.
#[tokio::test]
async fn whoever_may_not_sign_in_is_sent_back_with_the_reason() {
    for provider in Provider::ALL {
        let what = provider.name();
        let server = providers("12345", "alice@x.com").await;
        let d = deployment(Mode::SingleTenant, both_at(&server.uri())).await;
        d.come_back(provider, "").await.is_refused_to("/login?error=account_not_invited", what);
        // The page they were on their way to stays with them.
        d.come_back(provider, "litegen_oauth_next=%2Fkeys%3Fid%3Dk1").await.is_refused_to("/login?error=account_not_invited&next=%2Fkeys%3Fid%3Dk1", what);
        d.come_back(provider, "litegen_oauth_next=%2F%5Cevil.example").await.is_refused_to("/login?error=account_not_invited", what);

        let alice = d.account("alice@x.com", Some("a-hash"), None, None).await;
        d.come_back(provider, "").await.is_refused_to("/login?error=email_password_account", what);
        assert!(d.db.get_user_by_oauth(what, "12345").await.unwrap().is_none(), "{what}: an address nobody verified connects nothing");
        d.db.link_oauth(&alice.id, what, "12345").await.unwrap();
        d.db.update_user(&alice.id, None, Some(false), None).await.unwrap();
        d.come_back(provider, "").await.is_refused_to("/login?error=account_inactive", what);

        let unverified = providers_answering("12345", json!([{ "email": "alice@x.com", "primary": true, "verified": false }]), json!(false)).await;
        let d = deployment(Mode::Hosted, both_at(&unverified.uri())).await;
        d.come_back(provider, "").await.is_refused_to("/login?error=no_verified_email", what);
        let not_an_address = providers("12345", "owner\u{fe0f}@example.com").await;
        let d = deployment(Mode::Hosted, both_at(&not_an_address.uri())).await;
        d.come_back(provider, "").await.is_refused_to("/login?error=invalid_email", what);
        assert_eq!(d.db.count_users().await.unwrap(), 0, "{what}: and makes no account");
    }
}

/// What the provider says no to, or doesn't answer, and a round trip this browser didn't begin.
#[tokio::test]
async fn a_round_trip_that_goes_wrong_ends_on_the_page_it_began_on() {
    let server = providers("12345", "alice@x.com").await;
    let d = deployment(Mode::Hosted, both_at(&server.uri())).await;
    let ours = "litegen_oauth_state=s; litegen_oauth_provider=github";
    for (cookies, query, code) in [
        (ours, "error=access_denied&error_description=no&state=s", "access_denied"),
        (ours, "error=server_error&state=s", "oauth_upstream_error"),
        (ours, "code=c&state=another", "sign_in_expired"),
        (ours, "code=c", "sign_in_expired"),
        (ours, "state=s", "sign_in_expired"),
        (ours, "", "sign_in_expired"),
        ("", "code=c&state=s", "sign_in_expired"),
        ("litegen_oauth_state=s", "code=c&state=s", "sign_in_expired"),
        ("litegen_oauth_state=; litegen_oauth_provider=github", "code=c&state=", "sign_in_expired"),
        ("litegen_oauth_state=s; litegen_oauth_provider=elsewhere", "code=c&state=s", "sign_in_expired"),
    ] {
        let uri = format!("/auth/redirect?{query}");
        d.send("GET", &uri, &[("cookie", cookies)]).await.is_refused_to(&format!("/login?error={code}"), query);
        let invited = format!("{cookies}; {INVITED}");
        d.send("GET", &uri, &[("cookie", &invited)]).await.is_refused_to(&format!("/invite/invtok?invite_error={code}"), query);
        let connecting = format!("{cookies}; litegen_oauth_connect=a-session");
        d.send("GET", &uri, &[("cookie", &connecting)]).await.is_refused_to(&format!("/account?connect_error={code}"), query);
    }
    assert_eq!(d.db.count_users().await.unwrap(), 0);

    // A provider that refuses the code, answers something else, or can't be reached.
    let refuses = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/login/oauth/access_token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "error": "bad_verification_code" })))
        .mount(&refuses)
        .await;
    Mock::given(method("POST"))
        .and(path("/token"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({ "error": "invalid_grant" })))
        .mount(&refuses)
        .await;
    for at in [refuses.uri(), "http://127.0.0.1:1".to_string()] {
        let d = deployment(Mode::Hosted, both_at(&at)).await;
        for provider in Provider::ALL {
            d.come_back(provider, "").await.is_refused_to("/login?error=oauth_upstream_error", &at);
        }
    }
}

/// SEC-DBERR: anyone can open the callback, so what a database says stays in the log.
#[tokio::test]
async fn a_database_error_in_a_callback_is_not_shown() {
    let server = providers("12345", "alice@x.com").await;
    let d = deployment(Mode::SingleTenant, both_at(&server.uri())).await;
    d.account("alice@x.com", None, Some("12345"), None).await;
    sqlx::query("CREATE TRIGGER refuse_sessions BEFORE INSERT ON sessions BEGIN SELECT RAISE(ABORT, 'disk full'); END").execute(d.db.pool()).await.unwrap();
    let answer = d.come_back(Provider::GitHub, "").await;
    answer.is_refused_to("/login?error=server_error", "no session stored");
    assert!(!answer.body.contains("disk full"));
    sqlx::query("ALTER TABLE invitations RENAME TO invitations_away").execute(d.db.pool()).await.unwrap();
    d.come_back(Provider::GitHub, INVITED).await.is_refused_to("/invite/invtok?invite_error=server_error", "no invitations table");
}

#[tokio::test]
async fn a_newcomer_to_a_hosted_deployment_gets_an_account_and_an_organization() {
    let server = providers("778899", "Newbie@Example.com").await;
    for provider in Provider::ALL {
        let d = deployment(Mode::Hosted, both_at(&server.uri())).await;
        d.come_back(provider, "litegen_oauth_next=%2Fkeys").await.is_signed_in_at("/keys", provider.name());
        let made = d.db.get_user_by_oauth(provider.name(), "778899").await.unwrap().expect("an account");
        assert_eq!((made.email.as_str(), made.password_hash.as_deref(), made.role), ("newbie@example.com", None, Role::Owner));
        let orgs = d.db.list_orgs_for_user(&made.id, None, 1, 100).await.unwrap().0;
        assert_eq!((orgs.len(), orgs[0].1), (1, Role::Owner));
        let apps = d.db.list_apps_for_org(&orgs[0].0.id, 1, 100).await.unwrap().0;
        assert_eq!(apps.iter().map(|a| a.slug.as_str()).collect::<Vec<_>>(), ["default"]);
    }
}

/// An address alone lets no provider in: the account signs in the way it did before, and connects the other from inside.
/// Otherwise whoever holds somebody's GitHub account would hold what they made here with Google.
#[tokio::test]
async fn an_address_alone_lets_no_provider_in() {
    let server = providers("4242", "ann@example.com").await;
    for mode in [Mode::Hosted, Mode::SingleTenant] {
        let d = deployment(mode, both_at(&server.uri())).await;
        d.account("ann@example.com", None, None, Some("anns-google")).await;
        d.come_back(Provider::GitHub, "").await.is_refused_to("/login?error=account_exists", "made with Google");
        assert!(d.db.get_user_by_oauth("github", "4242").await.unwrap().is_none(), "nothing connected");
        assert_eq!(d.db.count_users().await.unwrap(), 1, "no second account");
    }
}

/// Nor does an address that an account got later, which litegen can't know anybody reads. The account's own GitHub goes on
/// signing in, whatever its address there.
#[tokio::test]
async fn an_address_that_changed_lets_nobody_in_and_keeps_nobody_out() {
    let (hers, somebodys) = (providers("777", "old@example.com").await, providers("4242", "ann@example.com").await);
    for mode in [Mode::Hosted, Mode::SingleTenant] {
        let oauth = OAuthConfig { google_token_base: Some(somebodys.uri()), google_userinfo_base: Some(somebodys.uri()), ..both_at(&hers.uri()) };
        let d = deployment(mode, oauth).await;
        let ann = d.account("old@example.com", None, Some("777"), None).await;
        let change = crate::db::AccountChange { email: Some("ann@example.com"), ..Default::default() };
        let (changed, _) = d.db.update_account(&ann.id, change, None).await.unwrap().expect("her account");
        assert_eq!(changed.email, "ann@example.com");
        d.come_back(Provider::Google, "").await.is_refused_to("/login?error=account_exists", "a Google account with her new address");
        assert!(d.db.get_user_by_oauth("google", "4242").await.unwrap().is_none(), "nothing connected");
        d.come_back(Provider::GitHub, "").await.is_signed_in_at("/", "her own GitHub, which has her old one");
        assert_eq!(d.db.count_users().await.unwrap(), 1, "no second account");
    }
}

#[tokio::test]
async fn an_account_with_both_connected_signs_in_with_either() {
    let server = providers("4242", "ann@example.com").await;
    let d = deployment(Mode::SingleTenant, both_at(&server.uri())).await;
    let ann = d.account("ann@example.com", None, Some("4242"), Some("4242")).await;
    for provider in Provider::ALL {
        d.come_back(provider, "").await.is_signed_in_at("/", provider.name());
    }
    assert_eq!(d.db.list_user_sessions(&ann.id, 1, 100).await.unwrap().0.len(), 2);
}

// ─── Accepting an invitation ──────────────────────────────────────────────────

#[tokio::test]
async fn an_invitation_is_accepted_with_a_new_account_or_ones_own() {
    let server = providers("12345", "alice@x.com").await;
    for has_account in [false, true] {
        let d = deployment(Mode::SingleTenant, both_at(&server.uri())).await;
        let (org, _, _) = d.invites("alice@x.com", Role::Admin).await;
        let own = if has_account { Some(d.account("alice@x.com", None, Some("12345"), None).await.id) } else { None };
        d.come_back(Provider::GitHub, INVITED).await.is_signed_in_at("/", "joined");
        let alice = d.db.get_user_by_oauth("github", "12345").await.unwrap().expect("alice");
        assert_eq!(alice.email, "alice@x.com");
        assert!(own.is_none_or(|own| own == alice.id), "with the account she has");
        let orgs: Vec<_> = d.db.list_orgs_for_user(&alice.id, None, 1, 100).await.unwrap().0.into_iter().map(|(o, role)| (o.row.id, role)).collect();
        assert_eq!(orgs, [(org, Role::Admin)], "the invited org, and none of her own");
        assert!(!d.invitation_is_unused().await);
        d.come_back(Provider::GitHub, INVITED).await.is_refused_to("/invite/invtok?invite_error=invitation_invalid", "a second time");
    }
}

/// Somebody whose account signs in another way than they tried is told so on the invitation's page. Signed in as before,
/// they accept it as they are, and come out in the organization.
#[tokio::test]
async fn an_invitation_is_accepted_from_inside_when_its_page_cannot() {
    let server = providers("12345", "alice@x.com").await;
    let d = deployment(Mode::SingleTenant, both_at(&server.uri())).await;
    let (org, _, _) = d.invites("alice@x.com", Role::Admin).await;
    let alice = d.account("alice@x.com", None, None, Some("12345")).await;
    d.come_back(Provider::GitHub, INVITED).await.is_refused_to("/invite/invtok?invite_error=account_exists", "GitHub, which she never connected");
    let cookies =
        d.come_back(Provider::Google, "litegen_oauth_next=%2Finvite%2Finvtok").await.is_signed_in_at("/invite/invtok", "Google, back to the invitation");
    let csrf = cookies.split("litegen_csrf=").nth(1).unwrap().to_string();
    let joined = d.send("POST", "/v1/account/invitations/invtok/accept", &[("cookie", &cookies), ("x-csrf-token", &csrf)]).await;
    assert_eq!(joined.status, StatusCode::OK, "{}", joined.body);
    assert_eq!(d.db.get_membership(&org, &alice.id).await.unwrap(), Some(Role::Admin));
    assert!(!d.invitation_is_unused().await);
    let me = d.send("GET", "/v1/auth/me", &[("cookie", &cookies)]).await;
    assert!(me.body.contains(&org), "the organization is hers to act in: {}", me.body);
}

/// An address the provider lists but hasn't verified is nobody's, so it accepts no invitation.
#[tokio::test]
async fn an_invitation_that_cannot_be_accepted_says_why_on_its_page() {
    let verified = providers("12345", "alice@x.com").await;
    let unverified = providers_answering("12345", json!([{ "email": "alice@x.com", "primary": true, "verified": false }]), json!(false)).await;
    let each = [
        ("an address nobody verified", "no_verified_email"),
        ("another address", "email_mismatch"),
        ("run out", "invitation_invalid"),
        ("its sender demoted", "invitation_revoked"),
        ("a password account", "email_password_account"),
        ("an account the other provider made", "account_exists"),
        ("a deactivated account", "account_inactive"),
    ];
    for (provider, (what, code)) in Provider::ALL.into_iter().flat_map(|provider| each.map(|case| (provider, case))) {
        let server = if code == "no_verified_email" { &unverified } else { &verified };
        let d = deployment(Mode::SingleTenant, both_at(&server.uri())).await;
        let to = if what == "another address" { "eve@x.com" } else { "alice@x.com" };
        let (org, owner, sent) = d.invites(to, Role::Member).await;
        match what {
            "run out" => {
                sqlx::query("UPDATE invitations SET expires_at = '2026-01-01T00:00:00+00:00'").execute(d.db.pool()).await.unwrap();
            }
            "its sender demoted" => {
                let heir = d.account("heir@x.com", None, Some("heir"), None).await;
                d.db.add_org_member(&org, &heir.id, Role::Member).await.unwrap();
                assert!(d.db.transfer_org_owner(&org, &heir.id).await.unwrap());
                d.db.change_member_role(&org, &owner.id, Role::Admin, Role::Member).await.unwrap().unwrap();
                // In flight while the demotion revoked their others, it lands after it.
                d.db.create_invitation(&sent).await.unwrap();
            }
            "a password account" => {
                d.account("alice@x.com", Some("a-hash"), None, None).await;
            }
            "a deactivated account" => {
                let connected = |p: Provider| (p == provider).then_some("12345");
                let alice = d.account("alice@x.com", None, connected(Provider::GitHub), connected(Provider::Google)).await;
                d.db.update_user(&alice.id, None, Some(false), None).await.unwrap();
            }
            "an account the other provider made" => {
                let connected = |p: Provider| (p != provider).then_some("alice-elsewhere");
                d.account("alice@x.com", None, connected(Provider::GitHub), connected(Provider::Google)).await;
            }
            _ => {}
        }
        let what = format!("{}: {what}", provider.name());
        let accounts = d.db.count_users().await.unwrap();
        let connected = d.db.get_user_by_oauth(provider.name(), "12345").await.unwrap().map(|u| u.id);
        d.come_back(provider, INVITED).await.is_refused_to(&format!("/invite/invtok?invite_error={code}"), &what);
        assert_eq!(d.db.count_users().await.unwrap(), accounts, "{what}: no account made");
        assert_eq!(d.db.get_user_by_oauth(provider.name(), "12345").await.unwrap().map(|u| u.id), connected, "{what}: nothing connected");
        assert!(d.invitation_is_unused().await, "{what}: the invitation still stands");
    }
}

// ─── Connecting a provider to one's own account ───────────────────────────────

/// A person signed in with a password connects GitHub or Google, and signs in with it from then on.
#[tokio::test]
async fn an_account_with_a_password_is_connected_from_within() {
    let server = providers("12345", "Pat@x.com").await;
    for provider in Provider::ALL {
        let what = provider.name();
        let d = deployment(Mode::SingleTenant, both_at(&server.uri())).await;
        let pat = d.account("pat@x.com", Some("a-hash"), None, None).await;
        d.db.add_org_member(crate::api::middleware::DEFAULT_ORG_ID, &pat.id, Role::Viewer).await.unwrap();
        let (session, csrf) = d.signed_in(&pat).await;
        let signed_in = format!("litegen_session={session}");
        let start = format!("/v1/account/connections/{what}");

        // A change, so it takes the CSRF token; and a person, not a key.
        assert_eq!(d.send("POST", &start, &[("cookie", &signed_in)]).await.status, StatusCode::FORBIDDEN);
        let by_key = d.send("POST", &start, &[("authorization", "Bearer test-master-key")]).await;
        assert_eq!(by_key.status, StatusCode::FORBIDDEN);
        assert!(by_key.body.contains("session_required"), "{}", by_key.body);
        let began = d.send("POST", &start, &[("cookie", &signed_in), ("x-csrf-token", &csrf)]).await;
        assert_eq!(began.status, StatusCode::OK, "{}", began.body);
        let page: Value = serde_json::from_str(&began.body).unwrap();
        let page = page["authorize_url"].as_str().unwrap();
        let nonce = began.sets(STATE).unwrap();
        assert!(page.contains(&format!("state={nonce}")) && page.contains("redirect_uri=https%3A%2F%2Fapp.example.com%2Fauth%2Fredirect"), "{page}");
        assert_eq!((began.sets(PROVIDER).as_deref(), began.clears(NEXT), began.clears(INVITE)), (Some(what), true, true));
        let carried =
            format!("{signed_in}; litegen_oauth_state={nonce}; litegen_oauth_provider={what}; litegen_oauth_connect={}", began.sets(CONNECT).unwrap());

        let back = d.send("GET", &format!("/auth/redirect?code=c&state={nonce}"), &[("cookie", &carried)]).await;
        back.is_refused_to(&format!("/account?connected={what}"), "connected: no new session, and the round trip is over");
        assert_eq!(d.db.get_user_by_oauth(what, "12345").await.unwrap().unwrap().id, pat.id);
        d.come_back(provider, "").await.is_signed_in_at("/", what);
        let account: Value = serde_json::from_str(&d.send("GET", "/v1/account", &[("cookie", &signed_in)]).await.body).unwrap();
        assert_eq!((&account["has_password"], &account["connected_providers"]), (&json!(true), &json!([what])), "{account}");
        let log = d.db.audit_log(crate::api::middleware::DEFAULT_ORG_ID).await;
        let entry = log.iter().find(|e| e.action == "account.connect").expect("an audit entry");
        assert_eq!(
            (entry.actor_label.as_str(), entry.target_id.as_str(), entry.after_json.as_deref()),
            ("pat@x.com", pat.id.as_str(), Some(format!(r#"{{"provider":"{what}"}}"#).as_str()))
        );
    }
}

/// Whoever closes the browser on the way back is connected, and the log says so, or neither.
#[tokio::test]
async fn nobody_is_connected_without_a_word_in_the_log() {
    let server = providers("12345", "pat@x.com").await;
    let d = deployment(Mode::SingleTenant, both_at(&server.uri())).await;
    let pat = d.account("pat@x.com", Some("a-hash"), None, None).await;
    d.db.add_org_member(crate::api::middleware::DEFAULT_ORG_ID, &pat.id, Role::Viewer).await.unwrap();
    let (session, _) = d.signed_in(&pat).await;
    let cookies = format!("litegen_session={session}; litegen_oauth_connect={}", crate::auth::tokens::token_hash(&session));
    let said = async || d.db.audit_log(crate::api::middleware::DEFAULT_ORG_ID).await.iter().filter(|e| e.action == "account.connect").count();
    let take_off = async || sqlx::query("UPDATE users SET oauth_github_id = NULL").execute(d.db.pool()).await.map(drop).unwrap();
    // They go after one look at the request, after two, and so on, until one is answered. On a busy machine nobody may go just
    // after the account was connected: then all that again.
    let (mut rounds, mut gone_late) = (0, 0);
    while gone_late == 0 && rounds < 50 {
        rounds += 1;
        for looks in 1.. {
            let before = said().await;
            let mut asked = Box::pin(d.come_back(Provider::GitHub, &cookies));
            let mut answered = false;
            for _ in 0..looks {
                answered = futures::poll!(&mut asked).is_ready();
                if answered {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(3)).await;
            }
            drop(asked);
            if answered {
                take_off().await;
                break;
            }
            // Whatever goes on without them has some time.
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            let connected = usize::from(d.db.get_user_by_oauth("github", "12345").await.unwrap().is_some());
            for _ in 0..100 {
                if said().await - before == connected {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
            assert_eq!(said().await - before, connected, "gone after {looks} looks");
            gone_late += connected;
            take_off().await;
        }
    }
    assert!(gone_late > 0, "nobody went late enough for this to show anything");
}

/// What may not be connected isn't: a stranger's address, somebody else's provider account, or in a browser
/// that has signed out or in as someone else since.
#[tokio::test]
async fn a_connection_needs_the_same_session_and_the_accounts_own_address() {
    let server = providers("12345", "pat@x.com").await;
    let d = deployment(Mode::Hosted, both_at(&server.uri())).await;
    let pat = d.account("pat@x.com", Some("a-hash"), None, None).await;
    let eve = d.account("eve@x.com", Some("a-hash"), None, None).await;
    let ((pats, _), (eves, _)) = (d.signed_in(&pat).await, d.signed_in(&eve).await);
    let began_in = |session: &str| format!("litegen_oauth_connect={}", crate::auth::tokens::token_hash(session));
    let refused = async |cookies: String, code: &str, what: &str| {
        d.come_back(Provider::GitHub, &cookies).await.is_refused_to(&format!("/account?connect_error={code}"), what);
        assert!(d.db.get_user_by_oauth("github", "12345").await.unwrap().is_none_or(|u| u.id != eve.id && u.id != pat.id), "{what}");
    };
    refused(format!("litegen_session={eves}; {}", began_in(&eves)), "email_mismatch", "the provider's address is Pat's").await;
    refused(began_in(&pats), "sign_in_expired", "signed out meanwhile").await;
    refused(format!("litegen_session={eves}; {}", began_in(&pats)), "sign_in_expired", "signed in as someone else meanwhile").await;
    let theirs = d.account("third@x.com", None, Some("12345"), None).await;
    refused(format!("litegen_session={pats}; {}", began_in(&pats)), "provider_in_use", "another account has it").await;
    d.db.link_oauth(&theirs.id, "github", "their-other").await.unwrap();
    sqlx::query("UPDATE sessions SET expires_at = '2026-01-01T00:00:00+00:00'").execute(d.db.pool()).await.unwrap();
    refused(format!("litegen_session={pats}; {}", began_in(&pats)), "sign_in_expired", "the session ran out").await;

    // The same person, with a new account at the provider: it takes the old one's place.
    let (again, _) = d.signed_in(&pat).await;
    d.db.link_oauth(&pat.id, "github", "an-older-one").await.unwrap();
    d.come_back(Provider::GitHub, &format!("litegen_session={again}; {}", began_in(&again))).await.is_refused_to("/account?connected=github", "connected");
    assert_eq!(d.db.get_user_by_oauth("github", "12345").await.unwrap().unwrap().id, pat.id);
}

/// A person takes GitHub or Google off their account: the wrong one, or one that was stolen. It signs in here no more, and
/// the sign-ins its holder made meanwhile end with it.
#[tokio::test]
async fn a_disconnected_provider_signs_in_no_more_and_its_sign_ins_end() {
    let server = providers("12345", "pat@x.com").await;
    for provider in Provider::ALL {
        let what = provider.name();
        let d = deployment(Mode::SingleTenant, both_at(&server.uri())).await;
        let connected = |p: Provider| (p == provider).then_some("12345");
        let pat = d.account("pat@x.com", Some("a-hash"), connected(Provider::GitHub), connected(Provider::Google)).await;
        d.db.add_org_member(crate::api::middleware::DEFAULT_ORG_ID, &pat.id, Role::Viewer).await.unwrap();
        let (session, csrf) = d.signed_in(&pat).await;
        let hers = format!("litegen_session={session}");
        let the_thiefs = d.come_back(provider, "").await.is_signed_in_at("/", what);
        let route = format!("/v1/account/connections/{what}");

        // A change, so it takes the CSRF token; and a person, not a key.
        let bare = d.send("DELETE", &route, &[("cookie", &hers)]).await;
        assert_eq!((bare.status, bare.body.contains("csrf_error")), (StatusCode::FORBIDDEN, true), "{}", bare.body);
        let by_key = d.send("DELETE", &route, &[("authorization", "Bearer test-master-key")]).await;
        assert_eq!((by_key.status, by_key.body.contains("session_required")), (StatusCode::FORBIDDEN, true), "{}", by_key.body);
        let done = d.send("DELETE", &route, &[("cookie", &hers), ("x-csrf-token", &csrf)]).await;
        assert_eq!(done.status, StatusCode::NO_CONTENT, "{}", done.body);

        assert!(d.db.get_user_by_oauth(what, "12345").await.unwrap().is_none());
        assert_eq!(d.send("GET", "/v1/auth/me", &[("cookie", &the_thiefs)]).await.status, StatusCode::UNAUTHORIZED, "{what}: what it signed in is out");
        assert_eq!(d.send("GET", "/v1/auth/me", &[("cookie", &hers)]).await.status, StatusCode::OK, "{what}: the one that asked stays");
        d.come_back(provider, "").await.is_refused_to("/login?error=email_password_account", what);
        let again = d.send("DELETE", &route, &[("cookie", &hers), ("x-csrf-token", &csrf)]).await;
        assert_eq!((again.status, again.body.contains("not_connected")), (StatusCode::NOT_FOUND, true), "{}", again.body);

        let log = d.db.audit_log(crate::api::middleware::DEFAULT_ORG_ID).await;
        let entry = log.iter().find(|e| e.action == "account.disconnect").expect("an audit entry");
        assert_eq!(
            (entry.actor_label.as_str(), entry.target_id.as_str(), entry.after_json.as_deref()),
            ("pat@x.com", pat.id.as_str(), Some(format!(r#"{{"provider":"{what}"}}"#).as_str()))
        );
    }
}

/// Nobody locks themselves out: what is taken off is never the only way an account signs in here. A password counts where
/// password sign-in is on, the other provider where the deployment has set it up.
#[tokio::test]
async fn the_only_way_to_sign_in_is_not_taken_off() {
    let server = providers("12345", "pat@x.com").await;
    for (what, password, google, google_set_up, passwords_on, taken_off) in [
        ("nothing else", None, None, true, true, false),
        ("Google too", None, Some("pats-google"), true, true, true),
        ("Google too, not set up here", None, Some("pats-google"), false, true, false),
        ("a password too", Some("a-hash"), None, true, true, true),
        ("a password too, where passwords are off", Some("a-hash"), None, true, false, false),
    ] {
        let mut oauth = both_at(&server.uri());
        if !google_set_up {
            oauth.google = None;
        }
        let mut config = AppConfig::default();
        config.auth.allow_password = passwords_on;
        let d = deployment_with(Mode::Hosted, oauth, config).await;
        let pat = d.account("pat@x.com", password, Some("12345"), google).await;
        let (session, csrf) = d.signed_in(&pat).await;
        let cookie = format!("litegen_session={session}");
        let r = d.send("DELETE", "/v1/account/connections/github", &[("cookie", &cookie), ("x-csrf-token", &csrf)]).await;
        if taken_off {
            assert_eq!(r.status, StatusCode::NO_CONTENT, "{what}: {}", r.body);
        } else {
            assert_eq!((r.status, r.body.contains("last_sign_in_method")), (StatusCode::CONFLICT, true), "{what}: {}", r.body);
        }
        assert_eq!(d.db.get_user_by_oauth("github", "12345").await.unwrap().is_none(), taken_off, "{what}");
        if taken_off {
            // Whoever holds that GitHub account has the address too, and gets no further with it.
            let refused = if password.is_some() { "email_password_account" } else { "account_exists" };
            d.come_back(Provider::GitHub, "").await.is_refused_to(&format!("/login?error={refused}"), what);
            assert!(d.db.get_user_by_oauth("github", "12345").await.unwrap().is_none(), "{what}: and is not connected again");
        }
    }
}

#[tokio::test]
async fn a_provider_the_deployment_has_not_set_up_is_refused_where_it_was_asked_for() {
    let d = deployment(Mode::Hosted, OAuthConfig::default()).await;
    for provider in Provider::ALL {
        let start = format!("/v1/auth/oauth/{}/start", provider.name());
        for (query, to) in [
            ("", "/login?error=oauth_not_configured"),
            ("?next=%2Fkeys", "/login?error=oauth_not_configured&next=%2Fkeys"),
            ("?invite=0a1b", "/invite/0a1b?invite_error=oauth_not_configured"),
        ] {
            d.send("GET", &format!("{start}{query}"), &[]).await.is_refused_to(to, query);
        }
        d.come_back(provider, "").await.is_refused_to("/login?error=oauth_not_configured", "switched off meanwhile");
    }
    let pat = d.account("pat@x.com", Some("a-hash"), None, None).await;
    let (session, csrf) = d.signed_in(&pat).await;
    for provider in ["github", "gitlab"] {
        let cookie = format!("litegen_session={session}");
        let answer = d.send("POST", &format!("/v1/account/connections/{provider}"), &[("cookie", &cookie), ("x-csrf-token", &csrf)]).await;
        assert_eq!(answer.status, StatusCode::NOT_FOUND, "{provider}");
        assert!(answer.body.contains("oauth_not_configured"), "{}", answer.body);
    }
}

// ─── The start, and the page to open ──────────────────────────────────────────

#[tokio::test]
async fn a_start_sends_the_browser_to_the_provider() {
    let d = deployment(Mode::Hosted, OAuthConfig { github_authorize_base: None, ..both_at("http://127.0.0.1:1") }).await;
    for (provider, want) in [
        (Provider::GitHub, "https://github.com/login/oauth/authorize?client_id=gh-id&redirect_uri=https%3A%2F%2Fapp.example.com%2Fauth%2Fredirect&scope=user:email&state="),
        (
            Provider::Google,
            "https://accounts.google.com/o/oauth2/v2/auth?client_id=g-id&redirect_uri=https%3A%2F%2Fapp.example.com%2Fauth%2Fredirect&response_type=code&scope=openid%20email%20profile&state=",
        ),
    ] {
        let answer = d.send("GET", &format!("/v1/auth/oauth/{}/start", provider.name()), &[]).await;
        let nonce = answer.sets(STATE).expect("a nonce");
        assert_eq!((answer.status, answer.to), (StatusCode::FOUND, format!("{want}{nonce}")));
        assert_eq!(answer.cookies.iter().filter(|c| c.contains("Max-Age=600")).count(), 2, "the nonce and the provider: {:?}", answer.cookies);
        assert!(answer.cookies.iter().all(|c| c.contains("HttpOnly") && c.contains("SameSite=Lax")), "{:?}", answer.cookies);
        assert_ne!(d.send("GET", &format!("/v1/auth/oauth/{}/start", provider.name()), &[]).await.sets(STATE), Some(nonce), "another each time");
    }
}

/// The provider sends the browser back to the callback's address, so that says whether a cookie for HTTPS alone would
/// still be there.
#[tokio::test]
async fn the_cookies_of_a_round_trip_last_on_ones_own_computer() {
    let server = providers("77", "p@example.com").await;
    for (callback_base, secure) in [("http://localhost:4000", false), ("https://app.example.com/api", true)] {
        let d = deployment(Mode::Hosted, OAuthConfig { callback_base: Some(callback_base.into()), ..both_at(&server.uri()) }).await;
        for (what, answer) in [("the start", d.send("GET", "/v1/auth/oauth/github/start", &[]).await), ("the end", d.come_back(Provider::GitHub, "").await)] {
            let set: Vec<&String> = answer.cookies.iter().filter(|c| !c.contains("Max-Age=0")).collect();
            assert!(set.len() >= 2 && set.iter().all(|c| c.contains("; Secure") == secure), "{what} at {callback_base}: {set:?}");
        }
    }
}

/// Each start sets every round-trip cookie or clears it, so an abandoned one's invitation (they live ten minutes) never
/// carries into the next, and keeps only a normalized page of the dashboard and a hex token.
#[tokio::test]
async fn a_start_keeps_only_a_safe_page_and_a_hex_token() {
    let d = deployment(Mode::Hosted, both_at("http://127.0.0.1:1")).await;
    for provider in Provider::ALL {
        for (query, next, invite) in [
            ("", None, None),
            ("?next=%2Fkeys", Some("%2Fkeys"), None),
            ("?next=%2Fa%2F..%2Fb", Some("%2Fb"), None),
            ("?next=%2F%09%2Fevil.example", None, None),
            ("?next=%2F%0A%2Fevil.example", None, None),
            ("?next=%2F%0D%2Fevil.example", None, None),
            ("?next=%2F%5Cevil.example", None, None),
            ("?invite=0a1b2c", None, Some("0a1b2c")),
            ("?invite=0a1b2c&next=%2Fkeys", Some("%2Fkeys"), Some("0a1b2c")),
            ("?invite=x%3B%20Domain%3Dlitegen.ai", None, None),
            ("?invite=", None, None),
        ] {
            let answer = d.send("GET", &format!("/v1/auth/oauth/{}/start{query}", provider.name()), &[]).await;
            for (name, want) in [(NEXT, next), (INVITE, invite), (CONNECT, None)] {
                assert_eq!((answer.sets(name).as_deref(), answer.clears(name)), (want, want.is_none()), "{query}: {name}: {:?}", answer.cookies);
            }
        }
    }
}

/// Two settings can say where the API is mounted. `public_base_url` is needed only for MCP, and the production compose
/// file leaves it empty. The callback base must be the API's public base, because GitHub and Google check it, so it is
/// right wherever social sign-in works. Either one alone must keep `next` out of the API.
#[tokio::test]
async fn the_api_mount_is_kept_out_whichever_setting_names_it() {
    let server = providers("7790", "mount@example.com").await;
    for (named_by, public_base_url, callback_base) in [
        ("public_base_url", Some("https://app.example.com/api".to_string()), "https://app.example.com"),
        ("callback_base", None, "https://app.example.com/api"),
    ] {
        let mut config = AppConfig::default();
        config.server.public_base_url = public_base_url;
        let oauth = OAuthConfig { callback_base: Some(callback_base.into()), ..both_at(&server.uri()) };
        let d = deployment_with(Mode::Hosted, oauth, config).await;
        for (next, kept) in [("%2Fapi%2Foauth%2Fauthorize%3Fclient_id%3Dlgc_x", false), ("%2FAPI%2Fx", false), ("%2Fapis", true)] {
            let start = d.send("GET", &format!("/v1/auth/oauth/github/start?next={next}"), &[]).await;
            assert_eq!(start.sets(NEXT).is_some(), kept, "{named_by}: {next}");
            let to = if kept { "/apis" } else { "/" };
            d.come_back(Provider::GitHub, &format!("litegen_oauth_next={next}")).await.is_signed_in_at(to, named_by);
        }
    }
}

/// Browsers strip tab, line feed and carriage return before parsing a URL, so `/<TAB>/evil.example` becomes
/// `//evil.example`, another host.
#[test]
fn safe_next_keeps_only_same_origin_paths() {
    for (raw, want) in [
        ("/", "/"),
        ("/keys", "/keys"),
        ("/generations?id=g1&tab=files#x", "/generations?id=g1&tab=files#x"),
        ("/a/../b", "/b"),
        ("/\u{ff0f}/evil.example", "/%EF%BC%8F/evil.example"),
    ] {
        assert_eq!(safe_next(raw, &[]).as_deref(), Some(want), "{raw:?}");
    }
    for raw in [
        "",
        "keys",
        "//evil.example",
        "/\\evil.example",
        "/\t/evil.example",
        "/\n/evil.example",
        "/\r/evil.example",
        "/\r\n/evil.example",
        "\t//evil.example",
        " /keys",
        "/keys\u{0}",
        "/a b",
        "/keys\u{7f}",
        "/.//evil.example",
        "/%2e//evil.example",
        "/a/..//evil.example",
        "https://evil.example",
        "javascript:alert(1)",
    ] {
        assert_eq!(safe_next(raw, &[]), None, "{raw:?}");
    }
}

/// The gateway's own API (`/api` in production) answers with redirects of its own: MCP's authorize sends errors to a
/// client's registered URI, so a `next` there could still end off site after a genuine sign-in. No dashboard page lives
/// under it.
#[test]
fn safe_next_never_points_into_the_api_mount() {
    let api = ["/api".to_string()];
    for raw in ["/api", "/api/", "/api/oauth/authorize?client_id=lgc_x", "/API/oauth/authorize", "/%61pi/oauth/authorize", "/./api/x", "/x/../api/x"] {
        assert_eq!(safe_next(raw, &api), None, "{raw:?}");
    }
    for raw in ["/apis", "/apikeys", "/keys", "/oauth/consent?request=r1"] {
        assert_eq!(safe_next(raw, &api).as_deref(), Some(raw), "{raw:?}");
    }
    // With the API at the root there's no mount to keep out.
    assert_eq!(safe_next("/api/x", &[]).as_deref(), Some("/api/x"));
    // Every mount is kept out, and each is compared decoded.
    let two = ["/api".to_string(), api_mount_of("https://app.litegen.ai/my%20api")];
    for raw in ["/api/x", "/my%20api/x", "/MY%20API"] {
        assert_eq!(safe_next(raw, &two), None, "{raw:?}");
    }
    assert_eq!(safe_next("/my%20apis", &two).as_deref(), Some("/my%20apis"));
}

#[test]
fn the_api_mount_is_a_base_urls_decoded_path() {
    for (base, mount) in [
        ("https://app.litegen.ai/api", "/api"),
        ("https://app.litegen.ai/api/", "/api"),
        ("http://127.0.0.1:4000", ""),
        ("not a url", ""),
        ("https://app.litegen.ai/my%20api", "/my api"),
    ] {
        assert_eq!(api_mount_of(base), mount, "{base}");
    }
}

#[test]
fn somebody_comes_back_to_the_page_they_wanted_whatever_letters_its_address_has() {
    assert_eq!(redirect("/logs?end_user=Zoë").headers()[axum::http::header::LOCATION].as_bytes(), "/logs?end_user=Zoë".as_bytes());
}
