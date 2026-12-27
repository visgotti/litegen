//! Signing in with GitHub or Google, joining an organization with one through an invitation, and connecting one to the
//! account a person is signed in to.
//!
//! One round trip serves all three and both providers ([`Provider`] holds what differs between those). It starts by
//! sending the browser to the provider, with what has to come back kept in cookies ([`ROUND_TRIP`]), and ends at
//! `/auth/redirect`, where the provider sends the browser with a code. A person is looking at that browser, so every
//! answer there is a page of the dashboard: the one they asked for, or the one they started from with a code for what
//! went wrong ([`Refused`]), which that page puts into words.
//!
//! The providers' addresses come from `AppState.oauth`, so a test can put a server of its own in their place.

use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Extension, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::api::audit::{self, Actor};
use crate::api::errors::{error, internal, missing_permission};
use crate::api::handlers::auth_password::create_org_for_user;
use crate::api::middleware::address_limit::Visitor;
use crate::api::middleware::{cookie_value, cookies_are_secure, create_session_cookies, person_required, AppState, KeyContext};
use crate::auth::oauth::{OAuthConfig, ProviderConfig};
use crate::auth::permissions::Permission;
use crate::auth::tokens::{constant_time_eq, generate_session_token};
use crate::config::Mode;
use crate::db::{Accepted, Disconnected, SignInWays};
use crate::types::{Role, User};
use crate::api::extract::{ApiPath, ApiQuery};

// ─── The providers ────────────────────────────────────────────────────────────

/// Whom people sign in with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Provider {
    GitHub,
    Google,
}

/// Who a provider says signed in.
struct Identity {
    provider: Provider,
    /// Theirs at the provider, which stays the same when their name or address changes.
    id: String,
    /// An address the provider has verified, in lower case, as accounts store theirs.
    email: String,
}

#[derive(Deserialize)]
struct TokenAnswer {
    access_token: Option<String>,
    error: Option<String>,
}

#[derive(Deserialize)]
struct GitHubUser {
    /// A number, so far.
    id: Value,
}

#[derive(Deserialize)]
struct GitHubEmail {
    email: String,
    primary: bool,
    verified: bool,
}

#[derive(Deserialize)]
struct GoogleUser {
    sub: String,
    email: String,
    /// `true`, or "true" from some versions of its API.
    email_verified: Option<Value>,
}

/// How long one call to a provider may take. A person is waiting for the page.
const PROVIDER_TIMEOUT: Duration = Duration::from_secs(15);

impl Provider {
    const ALL: [Self; 2] = [Self::GitHub, Self::Google];

    fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.name() == name)
    }

    /// What an address, a cookie and the database call it.
    fn name(self) -> &'static str {
        match self {
            Self::GitHub => "github",
            Self::Google => "google",
        }
    }

    /// Its client id and secret, where the deployment has them.
    fn config(self, oauth: &OAuthConfig) -> Option<&ProviderConfig> {
        match self {
            Self::GitHub => oauth.github.as_ref(),
            Self::Google => oauth.google.as_ref(),
        }
    }

    /// Its page that asks the person, which sends them back with `nonce`.
    fn authorize_url(self, oauth: &OAuthConfig, config: &ProviderConfig, nonce: &str) -> String {
        let (page, asks) = match self {
            Self::GitHub => {
                (format!("{}/login/oauth/authorize", oauth.github_authorize_base.as_deref().unwrap_or("https://github.com")), "scope=user:email")
            }
            Self::Google => (
                format!("{}/o/oauth2/v2/auth", oauth.google_authorize_base.as_deref().unwrap_or("https://accounts.google.com")),
                "response_type=code&scope=openid%20email%20profile",
            ),
        };
        format!(
            "{page}?client_id={}&redirect_uri={}&{asks}&state={}",
            urlencoding::encode(&config.client_id),
            urlencoding::encode(&redirect_uri(oauth)),
            urlencoding::encode(nonce)
        )
    }

    /// Who `code` stands for.
    async fn identity(self, oauth: &OAuthConfig, code: &str) -> Result<Identity, Refused> {
        let config = self.config(oauth).ok_or(Refused::NotConfigured)?;
        let http = crate::util::ssrf::no_redirect_client_with_timeout(PROVIDER_TIMEOUT);
        match self {
            Self::GitHub => {
                let tokens = oauth.github_token_base.as_deref().unwrap_or("https://github.com");
                let body = json!({ "client_id": config.client_id, "client_secret": config.client_secret, "code": code });
                let token = access_token(http.post(format!("{tokens}/login/oauth/access_token")).json(&body)).await?;
                let api = oauth.github_api_base.as_deref().unwrap_or("https://api.github.com");
                let about = |path: &str| http.get(format!("{api}{path}")).bearer_auth(&token).header(header::USER_AGENT, "litegen");
                let user: GitHubUser = ask(about("/user")).await?;
                let emails: Vec<GitHubEmail> = ask(about("/user/emails")).await?;
                let email = emails.into_iter().find(|e| e.primary && e.verified).ok_or(Refused::NoVerifiedEmail)?.email;
                let id = match user.id {
                    Value::Number(id) => id.to_string(),
                    Value::String(id) => id,
                    _ => return Err(Refused::Upstream),
                };
                Ok(Identity { provider: self, id, email: email.to_lowercase() })
            }
            Self::Google => {
                let tokens = oauth.google_token_base.as_deref().unwrap_or("https://oauth2.googleapis.com");
                let body = format!(
                    "grant_type=authorization_code&code={}&client_id={}&client_secret={}&redirect_uri={}",
                    urlencoding::encode(code),
                    urlencoding::encode(&config.client_id),
                    urlencoding::encode(&config.client_secret),
                    urlencoding::encode(&redirect_uri(oauth))
                );
                let request = http.post(format!("{tokens}/token")).header(header::CONTENT_TYPE, "application/x-www-form-urlencoded").body(body);
                let token = access_token(request).await?;
                let userinfo = oauth.google_userinfo_base.as_deref().unwrap_or("https://openidconnect.googleapis.com");
                let user: GoogleUser = ask(http.get(format!("{userinfo}/v1/userinfo")).bearer_auth(&token)).await?;
                if !matches!(&user.email_verified, Some(Value::Bool(true))) && user.email_verified != Some(json!("true")) {
                    return Err(Refused::NoVerifiedEmail);
                }
                Ok(Identity { provider: self, id: user.sub, email: user.email.to_lowercase() })
            }
        }
    }
}

/// Where both providers send the browser back to: the address to register with them.
fn redirect_uri(oauth: &OAuthConfig) -> String {
    format!("{}/auth/redirect", oauth.callback_base.as_deref().unwrap_or(""))
}

/// One call to a provider: its JSON answer.
async fn ask<T: DeserializeOwned>(request: reqwest::RequestBuilder) -> Result<T, Refused> {
    let answer = async { request.header(header::ACCEPT, "application/json").send().await?.json().await }.await;
    answer.map_err(|e: reqwest::Error| {
        tracing::warn!(error = %e, "a provider people sign in with did not answer as expected");
        Refused::Upstream
    })
}

/// The access token a provider gives for a code.
async fn access_token(request: reqwest::RequestBuilder) -> Result<String, Refused> {
    match ask(request).await? {
        TokenAnswer { access_token: Some(token), error: None } if !token.is_empty() => Ok(token),
        TokenAnswer { error, .. } => {
            tracing::warn!(error = error.as_deref().unwrap_or("none given"), "a provider people sign in with gave no access token for a code");
            Err(Refused::Upstream)
        }
    }
}

// ─── What a round trip carries, and where it ends ─────────────────────────────

/// The nonce the provider hands back, so only a round trip this browser started ends in it.
const STATE: &str = "litegen_oauth_state";
/// The provider it went to: both send the browser back to one address.
const PROVIDER: &str = "litegen_oauth_provider";
/// The page to open once signed in.
const NEXT: &str = "litegen_oauth_next";
/// The token of the invitation being accepted.
const INVITE: &str = "litegen_oauth_invite";
/// The session, by its stored id, whose account the provider is being connected to.
const CONNECT: &str = "litegen_oauth_connect";

/// Every cookie of a round trip. Each start and each end sets or clears all of them, so nothing of an abandoned one
/// (they live ten minutes) is carried into the next.
const ROUND_TRIP: [&str; 5] = [STATE, PROVIDER, NEXT, INVITE, CONNECT];

/// Whether the cookies of a round trip and of the sign-in at its end go over HTTPS only: by the address the provider sends
/// the browser back to, since that is where they are read.
fn secure(state: &AppState) -> bool {
    let back_home = state.oauth.callback_base.as_deref().is_some_and(crate::config::is_plain_and_local);
    cookies_are_secure(&state.router.config, &Visitor { on_their_own_computer: back_home, ..Default::default() })
}

/// Set the cookies `given`, whose values hold nothing a cookie can't, and clear the round trip's others.
fn set_round_trip(response: &mut Response, given: &[(&str, String)], secure: bool) {
    let secure = if secure { "; Secure" } else { "" };
    for name in ROUND_TRIP {
        let cookie = match given.iter().find(|(n, _)| *n == name) {
            Some((_, value)) => format!("{name}={value}; Path=/; HttpOnly; SameSite=Lax; Max-Age=600{secure}"),
            None => format!("{name}=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0"),
        };
        if let Ok(cookie) = HeaderValue::from_str(&cookie) {
            response.headers_mut().append(header::SET_COOKIE, cookie);
        }
    }
}

/// Why a round trip ended without what it was for. [`code`](Self::code) goes to the page it started from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Refused {
    /// The person said no at the provider.
    AccessDenied,
    /// Its cookies are gone, or another round trip's: it took over ten minutes, or began in another browser.
    Expired,
    /// The deployment has no client id and secret for this provider.
    NotConfigured,
    /// The provider couldn't be reached, or refused the code.
    Upstream,
    /// The provider knows no address of theirs that it has verified.
    NoVerifiedEmail,
    /// Single-tenant: no account has this address, and only an invitation makes one.
    NotInvited,
    /// An account with a password has this address. Its owner signs in with that and connects the provider.
    PasswordAccount,
    /// An account that signs in with the other provider has this address. The same goes for its owner.
    AccountExists,
    /// Their account is deactivated.
    AccountInactive,
    /// The provider's address isn't one an account can be made with.
    InvalidEmail,
    /// The provider's address isn't the one invited, or the one of the account to connect to.
    EmailMismatch,
    /// The invitation was used, revoked or ran out, or there is none by this token.
    InvitationInvalid,
    /// Whoever sent the invitation may no longer invite to its role.
    InvitationRevoked,
    /// Another account is connected to this GitHub or Google account.
    ProviderInUse,
    /// Something failed inside litegen; the log says what.
    Server,
}

impl Refused {
    fn code(self) -> &'static str {
        match self {
            Self::AccessDenied => "access_denied",
            Self::Expired => "sign_in_expired",
            Self::NotConfigured => "oauth_not_configured",
            Self::Upstream => "oauth_upstream_error",
            Self::NoVerifiedEmail => "no_verified_email",
            Self::NotInvited => "account_not_invited",
            Self::PasswordAccount => "email_password_account",
            Self::AccountExists => "account_exists",
            Self::AccountInactive => "account_inactive",
            Self::InvalidEmail => "invalid_email",
            Self::EmailMismatch => "email_mismatch",
            Self::InvitationInvalid => "invitation_invalid",
            Self::InvitationRevoked => "invitation_revoked",
            Self::ProviderInUse => "provider_in_use",
            Self::Server => "server_error",
        }
    }
}

impl From<sqlx::Error> for Refused {
    fn from(e: sqlx::Error) -> Self {
        tracing::error!(error = %e, "signing in with GitHub or Google failed inside litegen");
        Self::Server
    }
}

/// Where a round trip started, which is where a person who gets nowhere is sent back to.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Origin {
    /// The sign-in page, on the way to `next`.
    Login { next: Option<String> },
    /// The page of the invitation with this token.
    Invitation(String),
    /// The account page of the session with this stored id.
    Account(String),
}

impl Origin {
    /// By the cookies it left.
    fn of(headers: &HeaderMap, next: Option<String>) -> Self {
        match (cookie_value(headers, CONNECT), cookie_value(headers, INVITE)) {
            (Some(session), _) => Self::Account(session),
            (None, Some(token)) => Self::Invitation(token),
            (None, None) => Self::Login { next },
        }
    }

    fn refused(&self, why: Refused) -> Response {
        let code = why.code();
        go_to(&match self {
            Self::Login { next: Some(next) } if next != "/" => format!("/login?error={code}&next={}", urlencoding::encode(next)),
            Self::Login { .. } => format!("/login?error={code}"),
            Self::Invitation(token) => format!("/invite/{}?invite_error={code}", urlencoding::encode(token)),
            Self::Account(_) => format!("/account?connect_error={code}"),
        })
    }
}

/// A redirect to `location` that ends the round trip.
fn go_to(location: &str) -> Response {
    let mut response = redirect(location);
    set_round_trip(&mut response, &[], true);
    response
}

fn redirect(location: &str) -> Response {
    (StatusCode::FOUND, [(header::LOCATION, crate::util::header_value(location).unwrap_or(HeaderValue::from_static("/")))]).into_response()
}

// ─── The page to open once signed in ──────────────────────────────────────────

/// Where the gateway's own API is mounted on the origin a `next` lands on.
/// Two settings can say so, and either may be the one that's set:
/// - `oauth.callback_base`: the callback answers there, so the relative
///   `Location` resolves on its origin. It must be the API's public base,
///   since GitHub and Google check it, so it's right wherever social sign-in
///   works.
/// - `public_base_url` (`/api` in production): needed only for MCP, and the
///   production compose file leaves it empty.
///
/// A setting at the root gives no mount.
fn api_mounts(state: &AppState) -> Vec<String> {
    let mut mounts = Vec::new();
    for base in [state.oauth.callback_base.clone(), Some(state.router.config.server.public_base_url())].into_iter().flatten() {
        let mount = api_mount_of(&base);
        if !mount.is_empty() && !mounts.contains(&mount) {
            mounts.push(mount);
        }
    }
    mounts
}

/// The path of a base URL, decoded (so it compares with the decoded path
/// [`safe_next`] judges) and without its trailing `/`, or "" at the root.
fn api_mount_of(base_url: &str) -> String {
    reqwest::Url::parse(base_url)
        .map(|u| String::from_utf8_lossy(&urlencoding::decode_binary(u.path().as_bytes())).trim_end_matches('/').to_string())
        .unwrap_or_default()
}

/// The page a `next` value may name, normalized, or `None`. A start judges it
/// before it goes into the cookie, and the callback again before it goes out
/// as `Location`.
///
/// Browsers resolve some values that look like paths to another host:
/// `/\evil.example`, because they read `\` as `/`, and
/// `/<TAB>/evil.example`, because they strip tab, line feed and carriage
/// return before parsing, which leaves `//evil.example`. So `\`, every control
/// character, space and DEL are refused outright. The value must then resolve
/// on a fixed origin, and what goes out is its normalized path, never a `//`
/// one: `/.//evil.example` would normalize to that.
///
/// Nor may it point into the gateway's own API, under any of `api_mounts`
/// ([`api_mounts`]). Its routes answer with redirects of their own (MCP's
/// authorize sends errors to a client's registered URI), so a `next` there
/// could still end off site after a genuine sign-in. No dashboard page lives
/// under it. The path is judged decoded and case-folded, as a proxy might
/// route it.
fn safe_next(raw: &str, api_mounts: &[String]) -> Option<String> {
    if !raw.starts_with('/') || raw.starts_with("//") || raw.bytes().any(|b| b < 0x21 || b == 0x7f || b == b'\\') {
        return None;
    }
    let base = reqwest::Url::parse("https://litegen.invalid/").ok()?;
    let url = base.join(raw).ok()?;
    if url.origin() != base.origin() || url.path().starts_with("//") {
        return None;
    }
    if !api_mounts.is_empty() {
        let page = urlencoding::decode(url.path()).ok()?.to_ascii_lowercase();
        for mount in api_mounts {
            let mount = mount.to_ascii_lowercase();
            if page == mount || page.starts_with(&format!("{mount}/")) {
                return None;
            }
        }
    }
    let mut path = url.path().to_string();
    if let Some(query) = url.query() {
        path.push('?');
        path.push_str(query);
    }
    if let Some(fragment) = url.fragment() {
        path.push('#');
        path.push_str(fragment);
    }
    Some(path)
}

// ─── The start ────────────────────────────────────────────────────────────────

#[derive(Debug, Default, Deserialize)]
pub struct StartParams {
    /// The page to open once signed in.
    pub next: Option<String>,
    /// The token of an invitation to accept with this sign-in.
    pub invite: Option<String>,
}

/// GET /v1/auth/oauth/github/start — Sign in with GitHub: a redirect to its page.
#[utoipa::path(
    get,
    path = "/v1/auth/oauth/github/start",
    params(
        ("next" = Option<String>, Query, description = "The page of the dashboard to open once signed in: a path on its own origin"),
        ("invite" = Option<String>, Query, description = "The token of an invitation to accept with this sign-in"),
    ),
    responses(
        (status = 302, description = "To GitHub, or, where the deployment has no GitHub sign-in, back to `/login?error=oauth_not_configured`"),
    ),
    tag = "Auth"
)]
pub async fn github_start(State(state): State<Arc<AppState>>, ApiQuery(params): ApiQuery<StartParams>) -> Response {
    start(&state, Provider::GitHub, params)
}

/// GET /v1/auth/oauth/google/start — Sign in with Google: a redirect to its page.
#[utoipa::path(
    get,
    path = "/v1/auth/oauth/google/start",
    params(
        ("next" = Option<String>, Query, description = "The page of the dashboard to open once signed in: a path on its own origin"),
        ("invite" = Option<String>, Query, description = "The token of an invitation to accept with this sign-in"),
    ),
    responses(
        (status = 302, description = "To Google, or, where the deployment has no Google sign-in, back to `/login?error=oauth_not_configured`"),
    ),
    tag = "Auth"
)]
pub async fn google_start(State(state): State<Arc<AppState>>, ApiQuery(params): ApiQuery<StartParams>) -> Response {
    start(&state, Provider::Google, params)
}

fn start(state: &AppState, provider: Provider, params: StartParams) -> Response {
    let next = params.next.as_deref().and_then(|next| safe_next(next, &api_mounts(state)));
    // Invitations' tokens are hex. Anything else could add attributes to the cookie it is written into.
    let invite = params.invite.filter(|token| !token.is_empty() && token.bytes().all(|b| b.is_ascii_alphanumeric()));
    let Some((page, mut cookies)) = send_to(state, provider) else {
        let origin = match invite {
            Some(token) => Origin::Invitation(token),
            None => Origin::Login { next },
        };
        return origin.refused(Refused::NotConfigured);
    };
    cookies.extend(next.map(|next| (NEXT, urlencoding::encode(&next).into_owned())));
    cookies.extend(invite.map(|token| (INVITE, token)));
    let mut response = redirect(&page);
    set_round_trip(&mut response, &cookies, secure(state));
    response
}

/// The provider's page that asks the person, and the cookies that go with being sent there. `None` where the deployment
/// has no sign-in with it.
fn send_to(state: &AppState, provider: Provider) -> Option<(String, Vec<(&'static str, String)>)> {
    let config = provider.config(&state.oauth)?;
    let nonce = generate_session_token();
    let page = provider.authorize_url(&state.oauth, config, &nonce);
    Some((page, vec![(STATE, nonce), (PROVIDER, provider.name().to_string())]))
}

/// Where to send the browser to connect a provider.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ConnectionStart {
    /// The provider's page. It sends the browser back to `/account?connected=<provider>`, or to
    /// `/account?connect_error=<code>`: `access_denied`, `sign_in_expired`, `oauth_upstream_error`, `no_verified_email`,
    /// `email_mismatch` (the provider's address isn't the account's), `provider_in_use` (another account is connected to
    /// it), or `server_error`.
    pub authorize_url: String,
}

/// POST /v1/account/connections/{provider} — Connect GitHub or Google to your account, to sign in with it from then on.
#[utoipa::path(
    post,
    path = "/v1/account/connections/{provider}",
    params(("provider" = String, Path, description = "`github` or `google`")),
    responses(
        (status = 200, description = "Send the browser that sent this to `authorize_url`: the answer sets the cookies it needs there, which last ten minutes", body = ConnectionStart),
        (status = 401, description = "Not authenticated", body = crate::types::ErrorResponse),
        (status = 403, description = "`session_required`: only a person signed in to the dashboard connects one", body = crate::types::ErrorResponse),
        (status = 404, description = "`oauth_not_configured`: this deployment has no sign-in with this provider", body = crate::types::ErrorResponse),
    ),
    tag = "Account"
)]
pub async fn connect_provider(State(state): State<Arc<AppState>>, Extension(ctx): Extension<KeyContext>, ApiPath(provider): ApiPath<String>) -> Response {
    let Some(session) = ctx.session_id.clone() else {
        return person_required(&state, &ctx);
    };
    if !ctx.permissions.contains(&Permission::UserReadSelf) {
        return missing_permission("user:read:self");
    }
    let Some((authorize_url, mut cookies)) = Provider::named(&provider).and_then(|provider| send_to(&state, provider)) else {
        return error(StatusCode::NOT_FOUND, "oauth_not_configured", "This deployment has no sign-in with this provider");
    };
    cookies.push((CONNECT, session));
    let mut response = Json(ConnectionStart { authorize_url }).into_response();
    set_round_trip(&mut response, &cookies, secure(&state));
    response
}

/// DELETE /v1/account/connections/{provider} — Take GitHub or Google off your account: it signs in here no more.
///
/// Every other sign-in of yours ends with it, your connected apps' too, since whoever holds that GitHub or Google account
/// may have made one. The session you ask from stays, and so do your API keys.
#[utoipa::path(
    delete,
    path = "/v1/account/connections/{provider}",
    params(("provider" = String, Path, description = "`github` or `google`")),
    responses(
        (status = 204, description = "Taken off, and your other sign-ins ended"),
        (status = 401, description = "Not authenticated, or `sign_in_ended`: your sign-in ended while this request ran, and nothing changed", body = crate::types::ErrorResponse),
        (status = 403, description = "`session_required`: only a person signed in to the dashboard takes one off", body = crate::types::ErrorResponse),
        (status = 404, description = "`not_connected`: your account isn't connected to this provider", body = crate::types::ErrorResponse),
        (status = 409, description = "`last_sign_in_method`: you have no other way to sign in here. Connect the other provider first, or ask an administrator for a password reset link, which gives you a password.", body = crate::types::ErrorResponse),
    ),
    tag = "Account"
)]
pub async fn disconnect_provider(State(state): State<Arc<AppState>>, Extension(ctx): Extension<KeyContext>, ApiPath(provider): ApiPath<String>) -> Response {
    let (Some(session), Some(person)) = (ctx.session_id.as_deref(), ctx.user.as_ref()) else {
        return person_required(&state, &ctx);
    };
    if !ctx.permissions.contains(&Permission::UserReadSelf) {
        return missing_permission("user:read:self");
    }
    let ways = SignInWays { password: state.allow_password, github: state.oauth.github.is_some(), google: state.oauth.google.is_some() };
    match state.db.disconnect_oauth(&person.user_id, &provider, ways, session).await {
        Ok(Disconnected::Done) => {
            audit_connection(&state, "account.disconnect", &person.user_id, &person.email, &provider).await;
            StatusCode::NO_CONTENT.into_response()
        }
        Ok(Disconnected::NotConnected) => error(StatusCode::NOT_FOUND, "not_connected", "Your account isn't connected to this provider"),
        Ok(Disconnected::LastWayIn) => {
            let message = "This is the only way you sign in here. Connect the other provider first, or ask an administrator for a password reset link.";
            error(StatusCode::CONFLICT, "last_sign_in_method", message)
        }
        Ok(Disconnected::SignInEnded) => super::account::sign_in_ended(),
        Err(e) => internal(&e),
    }
}

// ─── The end ──────────────────────────────────────────────────────────────────

/// What a provider sends the browser back with: a code, or an error, and the nonce.
#[derive(Debug, Default, Deserialize)]
pub struct CallbackParams {
    pub code: Option<String>,
    pub state: Option<String>,
    pub error: Option<String>,
}

/// GET /auth/redirect — Where GitHub and Google send the browser back to.
///
/// Register this address at both, `{callback base}/auth/redirect`, with the base of `LITEGEN__OAUTH__CALLBACK_BASE`. A
/// proxy that serves the API under a prefix strips it, so `/api/auth/redirect` arrives here as `/auth/redirect`.
#[utoipa::path(
    get,
    path = "/auth/redirect",
    params(
        ("code" = Option<String>, Query, description = "The provider's authorization code"),
        ("state" = Option<String>, Query, description = "What the start sent the provider, checked against its cookie"),
        ("error" = Option<String>, Query, description = "Why the provider gives no code: `access_denied` when the person said no"),
    ),
    responses(
        (status = 302, description = "To the page asked for, signed in. Otherwise to the page this started from, with a code for what went wrong: `/login?error=<code>` (with its `next`), `/invite/{token}?invite_error=<code>`, or `/account?connect_error=<code>`. The codes: `access_denied`, `sign_in_expired`, `oauth_not_configured`, `oauth_upstream_error`, `no_verified_email`, `account_not_invited`, `email_password_account` and `account_exists` (an account has this address already, with a password or the other provider: sign in with that, then connect this one on the account page), `account_inactive`, `invalid_email`, `server_error`; of an invitation also `email_mismatch`, `invitation_invalid` and `invitation_revoked`; of a connection also `email_mismatch` and `provider_in_use`."),
    ),
    tag = "Auth"
)]
pub async fn oauth_redirect(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    visitor: Visitor,
    ApiQuery(params): ApiQuery<CallbackParams>,
) -> Response {
    let next = cookie_value(&headers, NEXT)
        .and_then(|next| urlencoding::decode(&next).ok().map(|next| next.into_owned()))
        .and_then(|next| safe_next(&next, &api_mounts(&state)));
    let origin = Origin::of(&headers, next.clone());
    let ended = async {
        let who = who_came_back(&state, &headers, params).await?;
        let account = match &origin {
            Origin::Login { .. } => sign_in(&state, &who).await?,
            Origin::Invitation(token) => join(&state, &who, token).await?,
            Origin::Account(session) => {
                connect(&state, &who, session, &headers).await?;
                return Ok(go_to(&format!("/account?connected={}", who.provider.name())));
            }
        };
        let _ = state.db.touch_last_login(&account.id).await;
        // The epoch comes from the row this sign-in was judged by: a reset, a
        // deactivation or a password change that commits after it refuses the
        // session.
        let (_, _, session, csrf) = create_session_cookies(&state.db, &account.id, &visitor, Some(account.sign_in_epoch), secure(&state)).await?;
        let mut response = go_to(next.as_deref().unwrap_or("/"));
        response.headers_mut().append(header::SET_COOKIE, session);
        response.headers_mut().append(header::SET_COOKIE, csrf);
        Ok(response)
    };
    ended.await.unwrap_or_else(|why: Refused| origin.refused(why))
}

/// Who came back from the provider this browser was sent to.
async fn who_came_back(state: &AppState, headers: &HeaderMap, params: CallbackParams) -> Result<Identity, Refused> {
    if let Some(error) = params.error {
        if error == "access_denied" {
            return Err(Refused::AccessDenied);
        }
        tracing::warn!(error = %error.chars().take(200).collect::<String>(), "a provider people sign in with sent somebody back with an error");
        return Err(Refused::Upstream);
    }
    let provider = cookie_value(headers, PROVIDER).as_deref().and_then(Provider::named).ok_or(Refused::Expired)?;
    let (Some(sent), Some(state_back), Some(code)) = (cookie_value(headers, STATE), params.state, params.code) else {
        return Err(Refused::Expired);
    };
    if sent.is_empty() || !constant_time_eq(&sent, &state_back) {
        return Err(Refused::Expired);
    }
    provider.identity(&state.oauth, &code).await
}

/// The account connected to `who`; `None` when nobody here is and no account has their address. An address alone never lets
/// a provider in: it says who holds it there, not that the account's owner wants to sign in that way, and whoever holds
/// somebody's GitHub account would hold their account here too. Its owner signs in as before and connects the provider.
async fn account_of(state: &AppState, who: &Identity) -> Result<Option<User>, Refused> {
    if let Some(account) = state.db.get_user_by_oauth(who.provider.name(), &who.id).await? {
        return Ok(Some(account));
    }
    match state.db.get_user_by_email(&who.email).await? {
        Some(account) if account.password_hash.is_some() => Err(Refused::PasswordAccount),
        Some(_) => Err(Refused::AccountExists),
        None => Ok(None),
    }
}

/// An account for somebody a provider vouches for, before it is stored.
fn new_account(who: &Identity, role: Role) -> User {
    let now = chrono::Utc::now();
    let at = |provider: Provider| (who.provider == provider).then(|| who.id.clone());
    User {
        id: format!("user-{}", uuid::Uuid::new_v4()),
        email: who.email.clone(),
        password_hash: None,
        role,
        oauth_github_id: at(Provider::GitHub),
        oauth_google_id: at(Provider::Google),
        created_at: now,
        updated_at: now,
        last_login_at: None,
        is_active: true,
        sign_in_epoch: 0,
    }
}

/// The account that `who` signs in to: theirs, or, in hosted mode, a new one with an organization of its own.
async fn sign_in(state: &AppState, who: &Identity) -> Result<User, Refused> {
    if let Some(account) = account_of(state, who).await? {
        return if account.is_active { Ok(account) } else { Err(Refused::AccountInactive) };
    }
    if state.mode != Mode::Hosted {
        return Err(Refused::NotInvited);
    }
    // The provider verifies the address, but an account is made only with one signup and invitations would take.
    let email = crate::auth::email::account_email(&who.email).map_err(|_| Refused::InvalidEmail)?;
    let account = User { email: email.clone(), ..new_account(who, Role::Owner) };
    create_org_for_user(&state.db, crate::db::OrgOwner::New(&account), &email, None).await?;
    Ok(account)
}

/// The account that `who` joins the invitation's organization with: theirs, or a new one, stored with the membership.
async fn join(state: &AppState, who: &Identity, token: &str) -> Result<User, Refused> {
    let invitation = state.db.get_invitation(token).await?.filter(|i| i.used_at.is_none() && i.expires_at > chrono::Utc::now());
    let invitation = invitation.ok_or(Refused::InvitationInvalid)?;
    if invitation.email.to_lowercase() != who.email {
        return Err(Refused::EmailMismatch);
    }
    let own = account_of(state, who).await?;
    let is_new = own.is_none();
    let account = own.unwrap_or_else(|| new_account(who, invitation.role));
    match state.db.accept_invitation(token, is_new.then_some(&account), &account.id).await? {
        Accepted::Joined => {}
        Accepted::Unusable | Accepted::Expired => return Err(Refused::InvitationInvalid),
        Accepted::SenderRevoked => return Err(Refused::InvitationRevoked),
        Accepted::AccountInactive => return Err(Refused::AccountInactive),
    }
    Ok(account)
}

/// Connect `who` to the account of the session this began in, which this browser must still have. Only with the
/// account's own address: a browser may be signed in to GitHub or Google as somebody else, who would then get in here.
async fn connect(state: &Arc<AppState>, who: &Identity, began_in: &str, headers: &HeaderMap) -> Result<(), Refused> {
    let provider = who.provider.name();
    let cookie = cookie_value(headers, "litegen_session").ok_or(Refused::Expired)?;
    let account = match state.db.get_session_with_user(&cookie).await? {
        Some((session, Some(account))) if session.id == began_in && session.expires_at > chrono::Utc::now() => account,
        _ => return Err(Refused::Expired),
    };
    if !account.is_active {
        return Err(Refused::AccountInactive);
    }
    if account.email.to_lowercase() != who.email {
        return Err(Refused::EmailMismatch);
    }
    if state.db.get_user_by_oauth(provider, &who.id).await?.is_some_and(|theirs| theirs.id != account.id) {
        return Err(Refused::ProviderInUse);
    }
    // Both, once it has begun, also for whoever closes the browser meanwhile.
    let connected = {
        let (state, id) = (state.clone(), who.id.clone());
        async move {
            state.db.link_oauth(&account.id, provider, &id).await?;
            audit_connection(&state, "account.connect", &account.id, &account.email, provider).await;
            Ok(())
        }
    };
    crate::shutdown::spawn_tracked(connected).await.unwrap_or(Err(Refused::Server))
}

/// In the audit log of each organization the account belongs to: a provider was connected to it, or taken off.
async fn audit_connection(state: &AppState, action: &str, account_id: &str, email: &str, provider: &str) {
    let orgs = match state.db.memberships_of(account_id, crate::api::pagination::MOST_ROWS).await {
        Ok(orgs) if orgs.is_empty() => vec![audit::audit_org(state.mode, None)],
        Ok(orgs) => orgs.into_iter().map(|(org, _)| Some(org)).collect(),
        Err(e) => {
            tracing::error!(error = %e, action, account_id, "could not tell whose audit log this belongs in");
            vec![None]
        }
    };
    let after = json!({ "provider": provider });
    let entries = orgs.into_iter().map(|org| audit::entry(Actor::account(account_id, email), org, action, "user", account_id, Some(after.clone()))).collect();
    let _ = audit::record(state.db.clone(), entries).await;
}

#[cfg(test)]
mod tests;
