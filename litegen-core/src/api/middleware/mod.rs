pub mod address_limit;
pub mod backpressure;
pub mod body;
pub(crate) mod openai_edit;
pub(crate) mod refusals;
pub mod idempotency;
pub mod rate_limit;
pub mod recorded;
pub(crate) mod turns;
pub mod validator;
#[cfg(test)] mod validator_tests;
#[cfg(test)] mod e2e_tests;
#[cfg(test)] mod auth_tests;
#[cfg(test)] mod session_auth_tests;

use axum::{
    extract::Request,
    http::{HeaderMap, StatusCode},
    middleware::Next,
    response::Response,
};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use uuid::Uuid;

use crate::api::errors::{error, field_error, forbidden, internal, missing_permission, missing_scope, not_looked_up, retry_later};
use crate::auth::oauth::OAuthConfig;
use crate::auth::permissions::{permissions_for, Permission};
use crate::auth::tokens::constant_time_eq;
use crate::config::Mode;
use crate::db::{in_time, DatabaseStore};
use crate::proxy::materializer::Materializer;
use crate::proxy::router::ProxyRouter;
use crate::types::{Role, Suspension};
use crate::util::words::listed;
use crate::api::middleware::backpressure::InFlightLimit;
use crate::api::middleware::rate_limit::RateLimiter;

/// Around whatever changes something: a change that has begun goes to its end.
/// The server drops a request whose caller hangs up, between any two steps of
/// its handler, and then a key would be revoked in the database and go on
/// working here, or an organization be there with no word of it in the audit
/// log. A stop waits for it, and what it was sent has its share of the memory
/// until then. What only reads ends with its caller.
pub(crate) async fn finish_changes(req: Request, next: Next) -> Response {
    use tracing::Instrument as _;
    if req.method().is_safe() {
        return next.run(req).await;
    }
    let share = req.extensions().get::<body::UntilAnswered>().cloned();
    let change = async move {
        let answer = next.run(req).await;
        drop(share);
        answer
    };
    match crate::shutdown::spawn_tracked(change.in_current_span()).await {
        Ok(answer) => answer,
        Err(e) => match e.try_into_panic() {
            Ok(panic) => std::panic::resume_unwind(panic),
            // The runtime is going away, and nobody hears this.
            Err(_) => internal("the server stopped"),
        },
    }
}

// ─── Default tenant ids (single-tenant) ───────────────────────────────────────

/// Default organization id created by migration 0008. In `single_tenant` mode
/// the master key and dev bypass are scoped to this org.
pub const DEFAULT_ORG_ID: &str = "00000000-0000-0000-0000-000000000001";
/// Default application id created by migration 0008.
pub const DEFAULT_APP_ID: &str = "00000000-0000-0000-0000-000000000002";

// ─── Scope ───────────────────────────────────────────────────────────────────

/// Scopes control which routes a key can access.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Generate,
    Read,
    Admin,
}

impl Scope {
    pub fn as_str(self) -> &'static str {
        match self {
            Scope::Generate => "generate",
            Scope::Read => "read",
            Scope::Admin => "admin",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim() {
            "generate" => Some(Scope::Generate),
            "read" => Some(Scope::Read),
            "admin" => Some(Scope::Admin),
            _ => None,
        }
    }
}

// ─── UserContext ──────────────────────────────────────────────────────────────

/// Authenticated user, populated when a session cookie is used.
#[derive(Debug, Clone)]
pub struct UserContext {
    pub user_id: String,
    pub email: String,
    pub role: Role,
}

/// The person an API key acts for: who made it, or who rotated it last.
#[derive(Debug, Clone)]
pub struct OwnerContext {
    pub user_id: String,
    /// Their role in the key's organization.
    pub role: Role,
}

// ─── KeyContext ───────────────────────────────────────────────────────────────

/// Auth context injected into request extensions by `auth_middleware`.
/// Handlers and downstream middleware read this to know who is calling.
#[derive(Debug, Clone)]
pub struct KeyContext {
    /// None for master key; Some(id) for DB-backed keys.
    pub key_id: Option<Uuid>,
    /// The person the key acts for, read with it. None for a key of its org's
    /// own, and without a key.
    pub owner: Option<OwnerContext>,
    pub scopes: Vec<Scope>,
    pub rpm_limit: Option<u32>,
    /// Remaining quota in USD. None = unlimited (either no quota set or master key).
    pub quota_remaining: Option<f64>,
    pub webhook_url: Option<String>,
    /// Populated when session cookie auth is used.
    pub user: Option<UserContext>,
    /// Role-derived permissions (populated for cookie-auth sessions).
    pub permissions: Vec<Permission>,
    /// The session's stored id (`sessions.id`, the hash of its cookie, never
    /// the cookie), for the CSRF lookup and the session methods. Some only
    /// when cookie auth was used.
    pub session_id: Option<String>,
    /// Active organization id for this request (tenant context).
    /// None for platform-admin (hosted master key) until a tenant is selected.
    pub org_id: Option<String>,
    /// Active application id for this request (tenant context).
    pub app_id: Option<String>,
    /// Set when the caller signed in to MCP through OAuth: the grant it acts
    /// under. Such a principal acts as its `user`, confined to `org_id` and to
    /// `scopes` (see [`within_grant`] and [`check_grant_scope`]).
    pub oauth_grant_id: Option<String>,
}

impl KeyContext {
    /// The person behind the request, by their account's id, and what their role lets them do there: whoever is signed in,
    /// or whom the key acts for. What they may do with their own alone, their key may do with theirs alone. `None` for the
    /// master key, dev mode and a key of its organization's own, which nobody's role holds back.
    pub(crate) fn person(&self) -> Option<(&str, &[Permission])> {
        match (&self.user, &self.owner) {
            (Some(user), _) => Some((&user.user_id, &self.permissions)),
            (None, Some(owner)) => Some((&owner.user_id, permissions_for(owner.role))),
            (None, None) => None,
        }
    }
}

/// The principal an in-process caller already resolved (MCP, for an OAuth
/// access token). Request extensions cannot come from the network, so only
/// code in this process can set one; [`auth_middleware`] then takes it as is.
#[derive(Debug, Clone)]
pub(crate) struct McpPrincipal(pub KeyContext);

/// One call of an MCP tool, on every request it makes through the router. A tool
/// that replaces something reads what is there first, one that converts a mesh
/// what made it, and a picture beside an answer is read for that answer: all of
/// it counts as one of its key's requests a minute, the first of them. Like
/// [`McpPrincipal`], it can't come from the network.
#[derive(Debug, Clone, Default)]
pub(crate) struct OneCall(Arc<std::sync::atomic::AtomicU8>);

impl OneCall {
    /// What it was counted as: a question about a job, of which a key has more
    /// ([`QUESTIONS`]), or one of its requests.
    const A_QUESTION: u8 = 1;
    const A_REQUEST: u8 = 2;

    /// Whether that covers `request` too. A question covers what is read beside
    /// its answer, and nothing that is made or changed.
    fn covers(&self, request: &Request) -> bool {
        match self.0.load(std::sync::atomic::Ordering::Relaxed) {
            Self::A_REQUEST => true,
            Self::A_QUESTION => *request.method() == axum::http::Method::GET,
            _ => false,
        }
    }

    fn count(&self, a_question: bool) {
        let what = if a_question { Self::A_QUESTION } else { Self::A_REQUEST };
        self.0.store(what, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Whether `ctx` may act on `org_id`: every principal may try (the handler's
/// own checks decide), except an OAuth one, which stays in the org its grant
/// names.
pub fn within_grant(ctx: &KeyContext, org_id: &str) -> bool {
    ctx.oauth_grant_id.is_none() || ctx.org_id.as_deref() == Some(org_id)
}

/// The only org of its person that an app connected through OAuth sees, the one
/// its grant is for; `None` for everybody else, who see each of theirs.
pub fn granted_org(ctx: &KeyContext) -> Option<&str> {
    ctx.oauth_grant_id.as_ref().map(|_| ctx.org_id.as_deref().unwrap_or_default())
}

/// For an OAuth principal, the scope its grant must hold for the request:
/// `read` (or `admin`) to look, `admin` to change. Sessions hold every scope
/// and API keys are checked by their routes' own scope layers, so only OAuth
/// principals are checked here. Layered on the route groups that authorize
/// people by role (accounts, orgs, members, management).
pub async fn check_grant_scope(request: Request, next: Next) -> Response {
    let read = matches!(*request.method(), axum::http::Method::GET | axum::http::Method::HEAD);
    // Any signed-in app may ask whose account it acts for.
    let whoami = read && request.uri().path() == "/v1/auth/me";
    let refused = !whoami
        && request.extensions().get::<KeyContext>().filter(|c| c.oauth_grant_id.is_some()).is_some_and(|ctx| {
            let has = |s: Scope| ctx.scopes.contains(&s);
            !(has(Scope::Admin) || (read && has(Scope::Read)))
        });
    if refused {
        return error(StatusCode::FORBIDDEN, "forbidden_scope", "This app's sign-in does not include the scope this call needs");
    }
    next.run(request).await
}

/// The platform admin (master key) is the only principal bound to no tenant:
/// no session user, no DB API key, and no session id. A tenant session always
/// carries `user`/`session_id`; a DB-backed API key always carries `key_id`.
/// In hosted mode there is no dev/no-auth bypass, so this uniquely identifies
/// the master key. (In single-tenant dev mode the no-auth context also matches,
/// which is harmless — that context already carries all permissions.)
pub(crate) fn is_platform_admin(ctx: &KeyContext) -> bool {
    ctx.user.is_none() && ctx.key_id.is_none() && ctx.session_id.is_none()
}

/// The sign-in `ctx` acts under, for a write that must land only while it is
/// live (review round 6, finding 2): its session, or its app's OAuth grant;
/// for the master key (and dev mode) none to check, so the write is
/// unconditional. `None` for a principal that names no sign-in: an API key,
/// which the routes that ask refuse before they write.
pub(crate) fn sign_in_of(ctx: &KeyContext) -> Option<crate::db::SignIn<'_>> {
    use crate::db::SignIn;
    match (ctx.session_id.as_deref(), ctx.oauth_grant_id.as_deref()) {
        (Some(session), _) => Some(SignIn::Session(session)),
        (None, Some(grant)) => Some(SignIn::Grant(grant)),
        (None, None) if is_platform_admin(ctx) => Some(SignIn::MasterKey),
        (None, None) => None,
    }
}

/// Whether `ctx` may read what concerns the whole deployment rather than one
/// tenant (the process's metrics; `/health`): in hosted mode only the
/// platform admin (the master key); in single-tenant mode a caller with the
/// `read` scope acting in the deployment's org.
pub(crate) fn is_deployment_reader(ctx: &KeyContext, mode: Mode) -> bool {
    match mode {
        Mode::Hosted => is_platform_admin(ctx),
        Mode::SingleTenant => ctx.scopes.contains(&Scope::Read) && acts_in_default_org(ctx),
    }
}

/// Middleware: lets a deployment reader through ([`is_deployment_reader`]);
/// anyone else, and a request with no credential context, gets 403. Layer it
/// inside the auth layer, with the deployment's mode as its state.
pub async fn require_deployment_reader(axum::extract::State(mode): axum::extract::State<Mode>, request: Request, next: Next) -> Response {
    match request.extensions().get::<KeyContext>() {
        Some(ctx) if is_deployment_reader(ctx, mode) => next.run(request).await,
        _ => error(
            StatusCode::FORBIDDEN,
            "forbidden_scope",
            "Reading the deployment's own state takes the master key, or, in single-tenant mode, the read scope in the deployment's org",
        ),
    }
}

/// Whether `ctx` acts in the default org. In single-tenant mode that org is
/// the deployment, and deployment-wide authority (the gateway, the users
/// table, the cache) is held only from it: a session's permissions are its
/// role in the org it acts in, and an Owner of any other org is just that.
pub(crate) fn acts_in_default_org(ctx: &KeyContext) -> bool {
    ctx.org_id.as_deref() == Some(DEFAULT_ORG_ID)
}

/// Whether a signed-in person acting as `ctx` holds `perm`: their role where
/// they act has it (`ctx.permissions`, as [`auth_middleware`] sets it from
/// the membership, never from the account's own role), and a deployment
/// permission ([`Permission::is_deployment_wide`]) counts only in
/// single-tenant mode, acting in the default org; in hosted mode those are
/// the platform admin's alone. Every check of a deployment permission asks
/// this (the gateway, the users table, the cache), and `GET /v1/auth/me`
/// serves what it answers for each org ([`permissions_held_in`]).
pub(crate) fn person_holds(mode: Mode, ctx: &KeyContext, perm: Permission) -> bool {
    ctx.permissions.contains(&perm) && (!perm.is_deployment_wide() || (mode == Mode::SingleTenant && acts_in_default_org(ctx)))
}

/// What a person holds acting in `org_id`, where their role is `role`: the
/// context a session acting there carries (its role's permissions, that org;
/// [`auth_middleware`]), each permission kept as [`person_holds`] judges it.
/// What `GET /v1/auth/me` serves, so it can't drift from the checks.
pub(crate) fn permissions_held_in(mode: Mode, ctx: &KeyContext, org_id: &str, role: Role) -> Vec<Permission> {
    let acting = KeyContext { org_id: Some(org_id.to_string()), permissions: permissions_for(role).to_vec(), ..ctx.clone() };
    permissions_for(role).iter().copied().filter(|&p| person_holds(mode, &acting, p)).collect()
}

/// What the key `ctx` stands for may do, in the words [`permissions_held_in`]
/// has for a person: a permission is there when the routes that ask a person for
/// it let this key through, by its scopes and by the role of whom it acts for.
/// What `GET /v1/auth/key` serves, so that a client offers no more than will be
/// answered.
pub(crate) fn permissions_of_key(mode: Mode, ctx: &KeyContext) -> Vec<Permission> {
    use Permission::*;
    let has = |scope: Scope| ctx.scopes.contains(&scope);
    let (operator, acts) = (is_platform_admin(ctx), ctx.org_id.is_some());
    let held = |p: &Permission| match p {
        // One's own account, which a key has none of.
        UserReadSelf | SessionRevokeOwn | SessionRevokeAny => false,
        GenerationCreate | GenerationCancelOwn | GenerationDeleteOwn => acts && has(Scope::Generate),
        // Another key's, only where the app's owner scope says so.
        GenerationCancelAny | GenerationDeleteAny => false,
        GenerationReadOwn | GenerationReadAny => acts && (has(Scope::Generate) || has(Scope::Read)),
        KeyReadOwn | KeyReadAny | KeyWriteOwn | KeyWriteAny | KeyDeleteOwn | KeyDeleteAny | KeyTestWebhookOwn | KeyTestWebhookAny => acts && has(Scope::Admin),
        OrgRead => has(Scope::Read) || has(Scope::Admin),
        OrgWrite | AuditRead => has(Scope::Admin),
        SystemConfig | CacheClear => operator || (mode == Mode::SingleTenant && acts_in_default_org(ctx) && has(Scope::Admin)),
        InvitationSend => operator && acts,
        // The accounts, and an organization's people, applications and vendor keys: a person's, and the master key's.
        UserReadAny | UserWriteAny | UserDeleteAny | SystemTransferOwner | InvitationRevoke | OrgDelete | OrgTransferOwner | AppRead | AppWrite | AppDelete
        | MemberRead | MemberInvite | MemberWrite | MemberRemove | ProviderCredRead | ProviderCredWrite | ProviderCredDelete | StorageCredRead
        | StorageCredWrite | StorageCredDelete => operator,
    };
    let its_person_may = |p: &Permission| ctx.person().is_none_or(|(_, may)| may.contains(p));
    // An Owner's are all there are.
    permissions_for(Role::Owner).iter().copied().filter(|p| held(p) && its_person_may(p)).collect()
}

/// The scopes `ctx` may give an API key it creates or edits. Whoever manages the org's keys may give all three: the
/// master key, a person with `key:write:any` (an Owner or Admin), and a key with the `admin` scope, which rotating
/// hands any key's new secret too. Anyone else gives `generate` and `read` at most, and a key without `admin` only what
/// it holds itself: `admin` passes every permission check made of a key, so nobody without it may hand it out. What a
/// key can do is held to its owner's role at each request as well (`resolve_db_key`).
pub fn grantable_scopes(ctx: &KeyContext) -> Vec<Scope> {
    let manages_keys = match &ctx.user {
        Some(_) => ctx.permissions.contains(&Permission::KeyWriteAny),
        None => is_platform_admin(ctx) || ctx.scopes.contains(&Scope::Admin),
    };
    match (manages_keys, &ctx.user) {
        (true, _) => vec![Scope::Generate, Scope::Read, Scope::Admin],
        (false, Some(_)) => vec![Scope::Generate, Scope::Read],
        (false, None) => ctx.scopes.clone(),
    }
}

/// Refuse a scope list naming an unknown scope (400, so a typo is not a silently
/// missing scope) or a scope `ctx` may not grant (403, [`grantable_scopes`]).
/// Runs when a key is created and when its scopes are edited.
pub(crate) fn validate_grant(ctx: &KeyContext, scopes_csv: &str) -> Result<(), Response> {
    let grantable = grantable_scopes(ctx);
    for token in scopes_csv.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        match Scope::parse(token) {
            Some(scope) if grantable.contains(&scope) => {}
            Some(_) => {
                let own = listed(grantable.iter().map(|scope| scope.as_str()), "and");
                return Err(forbidden(&format!("you may not give a key the scope '{token}': you may give {own}")))
            }
            None => {
                let message = format!("unknown scope '{token}': a key's scopes are generate, read and admin");
                return Err(field_error(StatusCode::BAD_REQUEST, "invalid_request_error", &message, Some("scopes")))
            }
        }
    }
    Ok(())
}

/// What a key's owner's role must hold for the key to hold a scope, as
/// `resolve_db_key` applies it at every request: `admin` while the role can
/// grant it, `generate` while it may start generations (a Viewer only reads).
const OWNER_MUST_HOLD: [(Scope, &str, Permission, &str); 2] = [
    (Scope::Admin, "admin", Permission::KeyWriteAny, "can't grant it"),
    (Scope::Generate, "generate", Permission::GenerationCreate, "can't start generations"),
];

/// Refuse `admin` or `generate` in `scopes_csv` for a DB key whose owner's
/// role in the key's org can't hold it ([`OWNER_MUST_HOLD`]).
/// `resolve_db_key` drops such a scope from the key on every request, so the
/// edit would answer 200 and change nothing. A key with no owner (the org's)
/// can hold any scope its editor may grant.
pub(crate) async fn validate_owner_can_hold(state: &AppState, key: &crate::types::ApiKey, scopes_csv: &str) -> Result<(), Response> {
    let wanted: Vec<Scope> = scopes_csv.split(',').map(str::trim).filter_map(Scope::parse).collect();
    let asked: Vec<_> = OWNER_MUST_HOLD.iter().filter(|(scope, ..)| wanted.contains(scope)).collect();
    let Some(owner) = key.owner_user_id.as_deref().filter(|_| !asked.is_empty()) else { return Ok(()) };
    let role = match owner_org(state, key.org_id.as_deref()) {
        Some(org_id) => owner_role(state, owner, org_id).await,
        None => Ok(None),
    };
    let role = match role {
        Ok(role) => role,
        Err(e) => return Err(internal(&e)),
    };
    for (_, name, permission, why) in asked {
        if !role.is_some_and(|role| permissions_for(role).contains(permission)) {
            return Err(forbidden(&format!("the key's owner can't hold scope '{name}': their role in its organization {why}")));
        }
    }
    Ok(())
}

// ─── AppState ────────────────────────────────────────────────────────────────

/// Shared application state passed to all handlers.
pub struct AppState {
    pub router: Arc<ProxyRouter>,
    pub db: Arc<dyn DatabaseStore>,
    pub master_key: Option<String>,
    pub registry: Arc<crate::capabilities::CapabilityRegistry>,
    pub materializer: Arc<Materializer>,
    pub rate_limiter: Arc<RateLimiter>,
    pub in_flight: Arc<InFlightLimit>,
    pub oauth: OAuthConfig,
    pub mode: crate::config::Mode,
    pub secrets_key: Option<[u8; 32]>,
    pub dev: crate::config::DevFlags,
    /// Whether email/password signup + login is enabled. Default `true`.
    /// When `false` (OAuth-only hosted deployments), the password endpoints
    /// reject with 403 `password_auth_disabled`.
    pub allow_password: bool,
}

// ─── Auth middleware ─────────────────────────────────────────────────────────

/// Authentication middleware.
/// If a master_key is configured, all requests must provide a valid key.
/// Sets a `KeyContext` in the request extensions.
pub async fn auth_middleware(
    headers: HeaderMap,
    state: Arc<AppState>,
    mut request: Request,
    next: Next,
) -> Response {
    // A principal MCP resolved in this process (an OAuth access token) is
    // taken as is: it carries no credentials to check again.
    if let Some(McpPrincipal(ctx)) = request.extensions_mut().remove::<McpPrincipal>() {
        // Whether its organization is suspended didn't come with it. Only a change asks.
        let org: Vec<String> = ctx.org_id.iter().filter(|_| !request.method().is_safe()).cloned().collect();
        let suspended = match in_time(state.db.suspensions_of(&org)).await {
            Ok(found) => found.into_values().next(),
            Err(e) => return not_looked_up(&e),
        };
        return run_rate_limited(Acting { ctx, suspended }, state, request, next).await;
    }

    let auth_header = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .map(|v| v.strip_prefix("Bearer ").unwrap_or(v));

    // Try Bearer token first: the master key, the dev bypass, or a DB key.
    if let Some(api_key) = auth_header.filter(|k| !k.is_empty()) {
        return match resolve_bearer(&state, api_key).await {
            Ok(acting) => run_rate_limited(acting, state, request, next).await,
            Err(resp) => resp,
        };
    }

    // Try session cookie auth
    if let Some(cookie) = cookie_value(request.headers(), "litegen_session") {
        // The session and its user in one read (review 2026-11-11, P14),
        // found by the cookie's hash. From here on the session goes by its
        // stored id, `sess.id`, never the cookie (migration 044).
        let found = match in_time(state.db.get_session_with_user(&cookie)).await {
            Ok(found) => found,
            Err(e) => return not_looked_up(&e),
        };
        if let Some((sess, user)) = found {
            if sess.expires_at < chrono::Utc::now() {
                let _ = state.db.delete_session(&sess.id).await;
                return unauthorized_response("Session expired");
            }
            if let Some(user) = user {
                if !user.is_active {
                    return unauthorized_response("Account inactive");
                }
                // Used, a session starts its days again, once a day, and the
                // browser gets its cookies again: theirs run out with the old expiry.
                let mut renewed = None;
                if sess.expires_at < chrono::Utc::now() + chrono::Duration::days(SESSION_DAYS - 1) {
                    let until = chrono::Utc::now() + chrono::Duration::days(SESSION_DAYS);
                    match state.db.bump_session_expiry(&sess.id, until).await {
                        Ok(()) => {
                            let secure = cookies_are_secure(&state.router.config, &address_limit::Visitor::of(request.extensions(), &headers));
                            renewed = Some(make_session_cookies(&cookie, &sess.csrf_token, secure));
                        }
                        Err(e) => tracing::warn!(error = %e, "a session in use could not be extended"),
                    }
                }

                // TODO(perf): this issues up to ~2 extra DB queries per session request; cache the active tenant per session if it becomes hot.
                // ─── Resolve active org/app + per-org permissions ───────────
                // Active org: explicit header (validated membership) -> first
                // org -> default(single_tenant)/none(hosted).
                let header_org = request
                    .headers()
                    .get("x-litegen-org-id")
                    .and_then(|v| v.to_str().ok())
                    .map(|s| s.to_string());
                let (org_id, membership_role, suspended) = match in_time(state.db.standing(&user.id, header_org.as_deref())).await {
                    Ok(Some(there)) => (Some(there.org_id), Some(there.role), there.suspended),
                    Ok(None) if header_org.is_some() => return forbidden("Not a member of the requested organization"),
                    // No membership: the person acts in no org. Hosted:
                    // their last org was deleted, or they were removed
                    // from it or left it (a signup that fails makes no
                    // account). Single-tenant: every account joins the
                    // default org at signup or invitation, so having none
                    // means its member was removed.
                    Ok(None) => (None, None, None),
                    // A lookup that failed says nothing about membership:
                    // answer 5xx (retryable).
                    Err(e) => return not_looked_up(&e),
                };
                // Active app: explicit header (validated to belong to org) ->
                // first app of org -> default(single_tenant)/none.
                let header_app = request
                    .headers()
                    .get("x-litegen-app-id")
                    .and_then(|v| v.to_str().ok())
                    .map(|s| s.to_string());
                let app_id = match (&org_id, header_app) {
                    (Some(o), Some(a)) => match in_time(state.db.get_application(&a)).await {
                        Ok(Some(app)) if &app.org_id == o => Some(a),
                        Ok(_) => return forbidden(
                            "Application does not belong to the active organization",
                        ),
                        Err(e) => return not_looked_up(&e),
                    },
                    (Some(o), None) => {
                        if o == DEFAULT_ORG_ID {
                            Some(DEFAULT_APP_ID.to_string())
                        } else {
                            match in_time(state.db.first_app_of(o)).await {
                                Ok(first) => first,
                                Err(e) => return not_looked_up(&e),
                            }
                        }
                    }
                    _ => None,
                };
                // Permissions: the membership role where the person acts.
                // Without one they act in no org, and their account's own
                // role (Owner at every hosted signup) grants nothing: in
                // hosted mode they keep only what an account with no org
                // needs (`NO_ORG_PERMISSIONS`); a single-tenant account
                // removed from the default org holds nothing, or removal
                // would leave its role in force.
                let perms = match (membership_role, state.mode) {
                    (Some(role), _) => permissions_for(role).to_vec(),
                    (None, Mode::Hosted) => NO_ORG_PERMISSIONS.to_vec(),
                    (None, Mode::SingleTenant) => Vec::new(),
                };

                let ctx = KeyContext {
                    key_id: None,
                    scopes: vec![Scope::Generate, Scope::Read, Scope::Admin],
                    rpm_limit: None,
                    quota_remaining: None,
                    webhook_url: None,
                    user: Some(UserContext {
                        user_id: user.id,
                        email: user.email,
                        role: user.role,
                    }),
                    permissions: perms,
                    session_id: Some(sess.id),
                    org_id,
                    app_id,
                    oauth_grant_id: None,
                    owner: None,
                };
                let mut response = run_as(&state, Acting { ctx, suspended }, request, next).await;
                // Never over what the handler set: signing out clears them.
                if let Some((session, csrf)) = renewed.filter(|_| !response.headers().contains_key(axum::http::header::SET_COOKIE)) {
                    response.headers_mut().append(axum::http::header::SET_COOKIE, session);
                    response.headers_mut().append(axum::http::header::SET_COOKIE, csrf);
                }
                return response;
            }
        }
        // Session not found or user not found → 401
        return unauthorized_response("Invalid session");
    }

    // No Bearer and no session cookie.
    // In dev mode (no master key), allow through with an all-scopes context.
    // Only enabled in single_tenant mode; hosted mode requires real auth.
    if let Some(ctx) = dev_bypass_context(&state) {
        return run_as(&state, ctx.into(), request, next).await;
    }

    missing_credentials_response()
}

/// Who sends a request, and whether the organization they act in is suspended.
struct Acting {
    ctx: KeyContext,
    suspended: Option<Suspension>,
}

impl From<KeyContext> for Acting {
    fn from(ctx: KeyContext) -> Self {
        Self { ctx, suspended: None }
    }
}

/// Run `request` as whoever is `acting`, unless their organization is suspended
/// and this would change something. Its answer says whose it is, for the room
/// it takes until it is read ([`crate::api::unread`]).
async fn run_as(state: &AppState, acting: Acting, mut request: Request, next: Next) -> Response {
    let whose = crate::api::unread::Whose::of(&acting.ctx);
    crate::api::requests::made_by(&acting.ctx);
    crate::api::requests::came_to(&state.router.config, request.headers());
    if let Some(named) = held_by_a_suspension(&acting.ctx, &request) {
        if let Some(refused) = refused_while_suspended(state, &acting, &named).await {
            return refused;
        }
    }
    request.extensions_mut().insert(acting.ctx);
    let mut answer = next.run(request).await;
    answer.extensions_mut().insert(whose);
    answer
}

// ─── A suspended organization ────────────────────────────────────────────────

/// A `POST` that changes nothing: it asks for a price.
const QUOTES: [&str; 3] = ["/v1/images/cost", "/v1/videos/cost", "/v1/models3d/cost"];

/// What is a person's own, whichever organization they act in: their account,
/// their sign-ins and the apps they connected.
const A_PERSONS_OWN: [&str; 3] = ["/v1/account", "/v1/auth/", "/v1/oauth/"];

/// Taking a key out of use, which its people may do meanwhile: stolen ones are
/// a reason to suspend an organization, and would work again once it is resumed.
const THE_END_OF_A_KEY: [(axum::http::Method, &str); 2] =
    [(axum::http::Method::DELETE, "/v1/keys/{id}"), (axum::http::Method::POST, "/v1/keys/{id}/block")];

/// What a request's address names, for the two kinds of routes that are about
/// one organization, whichever the caller acts in.
enum Names {
    Org(String),
    App(String),
    /// Neither: it is about the one they act in.
    Nothing,
}

/// Whether `request` is one that a suspended organization is refused, and what
/// its address names. Every request that brings a credential is judged here,
/// so one to a route that is added tomorrow is refused as well. `None` for what
/// goes on: reading, the operator's requests with the master key, and what is
/// listed above.
fn held_by_a_suspension(ctx: &KeyContext, request: &Request) -> Option<Names> {
    let (method, route) = (request.method(), crate::api::requests::route_of(request));
    if method.is_safe() || is_platform_admin(ctx) || QUOTES.contains(&route) || A_PERSONS_OWN.iter().any(|own| route.starts_with(own)) {
        return None;
    }
    if ctx.user.is_some() && THE_END_OF_A_KEY.iter().any(|(by, at)| by == method && *at == route) {
        return None;
    }
    // As the handler reads it: decoded.
    let id = || request.uri().path().split('/').nth(3).and_then(|id| urlencoding::decode(id).ok()).map(|id| id.into_owned()).unwrap_or_default();
    Some(match route {
        _ if route.starts_with("/v1/orgs/{") => Names::Org(id()),
        _ if route.starts_with("/v1/apps/{") => Names::App(id()),
        _ => Names::Nothing,
    })
}

/// The refusal of a change ([`held_by_a_suspension`]) in an organization that
/// the gateway's operator has suspended (`POST /v1/admin/orgs/{id}/suspend`).
async fn refused_while_suspended(state: &AppState, acting: &Acting, named: &Names) -> Option<Response> {
    let org = match named {
        Names::Nothing => None,
        Names::Org(id) => Some(id.clone()),
        Names::App(id) => match in_time(state.db.get_application(id)).await {
            Ok(app) => app.map(|app| app.org_id),
            Err(e) => return Some(not_looked_up(&e)),
        },
    };
    let suspended = match (org.filter(|org| acting.ctx.org_id.as_ref() != Some(org)), &acting.ctx.user) {
        (None, _) => acting.suspended.clone(),
        // A person changes one organization while they act in another. That it is suspended is told to those who belong to it.
        (Some(org), Some(user)) => match in_time(state.db.standing(&user.user_id, Some(&org))).await {
            Ok(there) => there.and_then(|there| there.suspended),
            Err(e) => return Some(not_looked_up(&e)),
        },
        (Some(_), None) => None,
    };
    suspended.map(|suspended| org_suspended(&suspended))
}

/// 403 `org_suspended`, with the reason its operator gave.
fn org_suspended(suspended: &Suspension) -> Response {
    let why = suspended.reason.as_deref().map(|why| why.trim().trim_end_matches('.')).filter(|why| !why.is_empty());
    let message = format!(
        "This organization is suspended{}. It can read and download what it has, and makes and changes nothing until the gateway's operator resumes it",
        why.map(|why| format!(": {why}")).unwrap_or_default()
    );
    error(StatusCode::FORBIDDEN, "org_suspended", &message)
}

/// What a hosted person who belongs to no org holds (FU-NOORG): their own
/// account (`GET`/`PATCH /v1/account`) and their own sessions (`GET`/`DELETE
/// /v1/account/sessions`). Signing out, `GET /v1/auth/me`, listing and making
/// orgs and accepting an invitation check no permission. Anything that acts in
/// an org needs one: in hosted mode no org is not the default org, which is
/// the operator's.
const NO_ORG_PERMISSIONS: [Permission; 2] = [Permission::UserReadSelf, Permission::SessionRevokeOwn];

/// The 401 for a request that brought no credentials at all.
pub(crate) fn missing_credentials_response() -> Response {
    unauthorized_response("Missing API key. Provide via Authorization: Bearer <key>")
}

/// Whether this is a server that takes whoever reaches it for its operator: a
/// single-tenant one without a master key. (`api::keyless` says who doesn't.)
pub(crate) fn asks_for_no_key(state: &AppState) -> bool {
    state.master_key.is_none() && state.mode == Mode::SingleTenant
}

/// The context of every request in dev mode (single-tenant, no master key):
/// all scopes, the default org and app, no credentials needed. `None` in any
/// other configuration.
pub(crate) fn dev_bypass_context(state: &AppState) -> Option<KeyContext> {
    asks_for_no_key(state).then(|| KeyContext {
        key_id: None,
        scopes: vec![Scope::Generate, Scope::Read, Scope::Admin],
        rpm_limit: None,
        quota_remaining: None,
        webhook_url: None,
        user: None,
        permissions: vec![],
        session_id: None,
        org_id: Some(DEFAULT_ORG_ID.to_string()),
        app_id: Some(DEFAULT_APP_ID.to_string()),
        oauth_grant_id: None,
        owner: None,
    })
}

/// The master key's context. Its tenant scope depends on the mode:
/// single-tenant → god within the default org/app; hosted → the platform
/// admin, bound to no tenant.
fn master_key_context(state: &AppState) -> KeyContext {
    let (org_id, app_id) = match state.mode {
        Mode::SingleTenant => (Some(DEFAULT_ORG_ID.to_string()), Some(DEFAULT_APP_ID.to_string())),
        Mode::Hosted => (None, None),
    };
    KeyContext {
        key_id: None,
        scopes: vec![Scope::Generate, Scope::Read, Scope::Admin],
        rpm_limit: None,
        quota_remaining: None,
        webhook_url: None,
        user: None,
        permissions: vec![],
        session_id: None,
        org_id,
        app_id,
        oauth_grant_id: None,
        owner: None,
    }
}

/// Resolve a Bearer token exactly as `auth_middleware` does, minus the
/// per-minute rate limit: the master key (compared in constant time), the dev
/// bypass (single-tenant without a master key: any token), or a DB key, which
/// must be unexpired. Anything else is a 401.
pub(crate) async fn resolve_api_key(state: &AppState, token: &str) -> Result<KeyContext, Response> {
    resolve_bearer(state, token).await.map(|acting| acting.ctx)
}

async fn resolve_bearer(state: &AppState, token: &str) -> Result<Acting, Response> {
    if let Some(master) = &state.master_key {
        if constant_time_eq(token, master.as_str()) {
            return Ok(master_key_context(state).into());
        }
    }
    if let Some(ctx) = dev_bypass_context(state) {
        return Ok(ctx.into());
    }
    resolve_db_key(state, token).await
}

fn unauthorized_response(msg: &str) -> Response {
    error(StatusCode::UNAUTHORIZED, "authentication_error", msg)
}

pub fn cookie_value(headers: &HeaderMap, name: &str) -> Option<String> {
    let cookie_header = headers.get("cookie")?.to_str().ok()?;
    cookie_header
        .split(';')
        .map(|s| s.trim())
        .find_map(|kv| {
            let (k, v) = kv.split_once('=')?;
            if k == name { Some(v.to_string()) } else { None }
        })
}

/// Look a DB key up by its hash and build its context: refused (401) when it
/// is unknown, inactive or expired.
async fn resolve_db_key(state: &AppState, api_key: &str) -> Result<Acting, Response> {
    let hash = {
        let mut hasher = Sha256::new();
        hasher.update(api_key.as_bytes());
        hex::encode(hasher.finalize())
    };

    // The key, where its maker stands and whether its organization is
    // suspended, in one read (review 2026-11-11, P14): nothing is cached, so a
    // removal still ends a key at once, and a suspension holds it.
    let crate::db::FoundKey { key, owner, suspended } = match in_time(state.db.lookup_api_key_with_owner(&hash, owner_org(state, None))).await {
        Ok(Some(found)) => found,
        Ok(None) => return Err(unauthorized_response("Invalid or inactive API key")),
        Err(e) => return Err(not_looked_up(&e)),
    };

    // Check expiry
    if let Some(exp) = key.expires_at {
        if exp < chrono::Utc::now() {
            return Err(unauthorized_response("API key expired"));
        }
    }

    // Only a request that would be billed is refused for it
    // (`management::enforce::admit`): a key that spent its quota still reads,
    // polls and cancels what it paid for.
    let quota_remaining = key.token_quota.map(|quota| quota - key.tokens_used);

    let mut scopes: Vec<Scope> = key.scopes
        .split(',')
        .filter_map(Scope::parse)
        .collect();

    // A key acts for the person who made it (`owner_user_id`). It works only
    // while they're an active member of the key's org, holds `admin` only
    // while their role there could still grant it (`grantable_scopes`), and
    // holds `generate` only while that role may start generations (a Viewer
    // only reads, as their sessions and sign-ins do: review 2026-11-12), so
    // removing, deactivating or demoting someone ends what their keys can do.
    // Where they may read only their own, so does it ([`KeyContext::person`]).
    // Keys made with the master key have no owner: they belong to the org.
    let owner = match owner {
        crate::db::KeyOwner::None => None,
        crate::db::KeyOwner::Member(role) => {
            if !permissions_for(role).contains(&Permission::KeyWriteAny) {
                scopes.retain(|s| *s != Scope::Admin);
            }
            if !permissions_for(role).contains(&Permission::GenerationCreate) {
                scopes.retain(|s| *s != Scope::Generate);
            }
            key.owner_user_id.map(|user_id| OwnerContext { user_id, role })
        }
        crate::db::KeyOwner::Gone => {
            return Err(unauthorized_response(
                "API key is inactive: the person who made it is no longer an active member of its organization",
            ))
        }
    };

    let ctx = KeyContext {
        key_id: Some(key.id),
        scopes,
        rpm_limit: key.rpm_limit,
        quota_remaining,
        webhook_url: key.webhook_url,
        user: None,
        permissions: vec![],
        session_id: None,
        org_id: key.org_id.clone(),
        app_id: key.app_id.clone(),
        oauth_grant_id: None,
        owner,
    };
    Ok(Acting { ctx, suspended })
}

/// The org a key's owner must belong to: the key's own. A key with no org (none
/// is made today: migration 0008 backfilled them) counts as the default org's
/// in single-tenant mode, where that org is the deployment. A hosted
/// deployment's default org is nobody's, so there it counts as no org at all,
/// and no membership vouches for the key.
fn owner_org<'a>(state: &AppState, key_org: Option<&'a str>) -> Option<&'a str> {
    match key_org {
        Some(org_id) => Some(org_id),
        None if state.mode == crate::config::Mode::Hosted => None,
        None => Some(DEFAULT_ORG_ID),
    }
}

/// The role a key's maker holds in `org_id`, or `None` when they're no longer
/// an active member of it: what a key edit checks (`validate_owner_can_hold`).
/// Authenticating a key reads the same in one statement
/// (`DatabaseStore::lookup_api_key_with_owner`).
async fn owner_role(state: &AppState, user_id: &str, org_id: &str) -> Result<Option<Role>, sqlx::Error> {
    match state.db.get_user_by_id(user_id).await? {
        Some(user) if user.is_active => state.db.get_membership(org_id, user_id).await,
        _ => Ok(None),
    }
}


/// The routes that say how one job is doing.
const JOB_STATES: [&str; 4] = ["/v1/images/{id}", "/v1/videos/{id}", "/v1/models3d/{id}", "/v1/generations/{id}"];

/// How many times its `rpm_limit` a key may ask how its jobs are doing. Whoever
/// waits for a job asks about it every few seconds: counted with the rest, two
/// jobs would take a key's whole allowance, and nothing new could be made.
pub(crate) const QUESTIONS: u32 = 10;

/// The bucket of those questions, beside the key's own.
fn questions_of(key_id: Uuid) -> Uuid {
    crate::util::uuid_of(&format!("questions about jobs\n{key_id}"))
}

/// Run the request as `ctx`, applying a DB key's per-minute rate limit (429
/// with `Retry-After` once exhausted; 503 `rate_limit_unverifiable` when Redis
/// is out and fail-closed is on) and reporting it in `X-RateLimit-*`. The
/// master key, the dev bypass and keys without an `rpm_limit` are unlimited,
/// and get no such headers.
async fn run_rate_limited(acting: Acting, state: Arc<AppState>, request: Request, next: Next) -> Response {
    let Some((key_id, rpm)) = acting.ctx.key_id.zip(acting.ctx.rpm_limit) else { return run_as(&state, acting, request, next).await };
    let call = request.extensions().get::<OneCall>().cloned().unwrap_or_default();
    if call.covers(&request) {
        return run_as(&state, acting, request, next).await;
    }
    let route = request.extensions().get::<axum::extract::MatchedPath>().map(axum::extract::MatchedPath::as_str);
    let asks_about_a_job = *request.method() == axum::http::Method::GET && route.is_some_and(|route| JOB_STATES.contains(&route));

    // The take also says what is left in the bucket, which is what the headers
    // on a served request report: one round trip to Redis per limited request,
    // and nothing that can fail after the take and leave the header wrong. The
    // reset time is fixed here too, since the handler may run for a while.
    let limiter = &state.rate_limiter;
    let taken = if asks_about_a_job {
        // It takes nothing of what is left for new ones, and reports that.
        let (asked, left) = tokio::join!(limiter.try_take(questions_of(key_id), rpm.saturating_mul(QUESTIONS)), limiter.snapshot(key_id, rpm));
        asked.map(|_| left)
    } else {
        limiter.try_take(key_id, rpm).await
    };
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
    let (mut response, remaining, reset_in) = match taken {
        Ok(left) => {
            call.count(asks_about_a_job);
            (run_as(&state, acting, request, next).await, left.remaining, left.reset_in.as_secs())
        }
        Err(rate_limit::LimitRefusal::Unverifiable) => return rate_limit::unverifiable_response(),
        Err(rate_limit::LimitRefusal::Exceeded { retry_after_secs }) => {
            let what = if asks_about_a_job { "Too many questions about jobs: ask less often." } else { "Rate limit exceeded." };
            let message = format!("{what} Retry after {retry_after_secs} seconds.");
            (retry_later(StatusCode::TOO_MANY_REQUESTS, "rate_limit_exceeded", &message, retry_after_secs), 0, retry_after_secs)
        }
    };
    let headers = response.headers_mut();
    headers.insert("x-ratelimit-limit", rpm.into());
    headers.insert("x-ratelimit-remaining", remaining.into());
    headers.insert("x-ratelimit-reset", (now + reset_in).into());
    response
}

// ─── Scope middleware ─────────────────────────────────────────────────────────

/// For the routes that start or change generations, on top of their scope
/// (their router gives the deployment's mode as state): a generation belongs
/// to an organization, so the caller needs one to act in, and a person (a
/// dashboard session or an OAuth grant) needs `generation:create` there.
/// A session keeps every scope whatever its role, so without this a person
/// who belongs to no org would still generate, on the deployment's own vendor
/// keys, outside every budget, model allowlist and rate cap, since those hang
/// off the org. In hosted mode the master key acts in no org either (it is
/// bound to no tenant), and its generations landed in the default org, the
/// operator's, whose members read them and it could not (FU-NOORG): there
/// every caller needs an org, as `/mcp` shows it (only the catalog). In
/// single-tenant mode the master key and keys act in the default org already.
pub async fn check_generation_principal(axum::extract::State(mode): axum::extract::State<Mode>, request: Request, next: Next) -> Response {
    if let Some(ctx) = request.extensions().get::<KeyContext>() {
        let person = ctx.user.is_some() && ctx.key_id.is_none();
        if ctx.org_id.is_none() && (person || mode == Mode::Hosted) {
            return no_active_org_response();
        }
        // A Viewer lacks it (read-only), so these routes' status reads and
        // quotes refuse them too; `GET /v1/generations/{id}` still reads.
        if person && !ctx.permissions.contains(&Permission::GenerationCreate) {
            return missing_permission(Permission::GenerationCreate.as_str());
        }
    }
    next.run(request).await
}

/// 403 `no_active_org`: the request acts in an organization and the caller
/// acts in none (a person who belongs to no org; in hosted mode, the master
/// key too). Never a reason to act in the default org instead.
pub(crate) fn no_active_org_response() -> Response {
    error(StatusCode::FORBIDDEN, "no_active_org", "No active organization")
}

/// The refusal of what needs an application, to a caller who acts in none: their organization has none, or they act in no organization either.
pub(crate) fn no_application_response(ctx: Option<&KeyContext>) -> Response {
    let Some(org) = ctx.and_then(|ctx| ctx.org_id.as_deref()) else { return no_active_org_response() };
    let says = format!("Your organization has no application, and an API key belongs to one: make one on the dashboard's Organization page, or with POST /v1/orgs/{org}/apps");
    error(StatusCode::FORBIDDEN, "no_active_app", &says)
}

/// The answer of a route that serves a person, to a caller who isn't one: 403 `session_required` to a key, whose
/// credentials are good but name nobody, and 401 `not_authenticated` to a request with no credentials at all, which dev
/// mode lets through, so that a browser knows to sign in.
pub(crate) fn person_required(state: &AppState, ctx: &KeyContext) -> Response {
    if state.master_key.is_none() && is_platform_admin(ctx) {
        return error(StatusCode::UNAUTHORIZED, "not_authenticated", "Not signed in");
    }
    error(StatusCode::FORBIDDEN, "session_required", "This is for a signed-in person, not an API key")
}

/// The same answer to a key where the master key would do as well: no scope opens such a route, so naming one, or a
/// permission, would only send whoever holds the key looking for it.
pub(crate) fn person_or_master_key_required() -> Response {
    error(StatusCode::FORBIDDEN, "session_required", "This takes the master key or the sign-in of a person, not an API key")
}

/// Axum middleware function that checks the `KeyContext` for the required scope.
/// Returns 403 if the scope is missing, 401 if there's no context.
pub async fn check_scope(required: Scope, request: Request, next: Next) -> Response {
    check_any_scope(std::slice::from_ref(&required), request, next).await
}

/// [`check_scope`] for routes several scopes may call: passes when the context
/// holds any of `required`.
pub async fn check_any_scope(required: &[Scope], request: Request, next: Next) -> Response {
    let ctx = request.extensions().get::<KeyContext>().cloned();
    match ctx {
        Some(ctx) if required.iter().any(|s| ctx.scopes.contains(s)) => next.run(request).await,
        Some(_) => missing_scope(&listed(required.iter().map(|scope| scope.as_str()), "or")),
        None => error(StatusCode::UNAUTHORIZED, "authentication_error", "Not authenticated"),
    }
}

// ─── CSRF middleware ─────────────────────────────────────────────────────────

/// CSRF enforcement middleware for session-cookie-authenticated requests.
/// For mutating verbs (POST/PUT/PATCH/DELETE), if the request used cookie auth
/// (session_id is Some), the `X-CSRF-Token` header must match the stored token.
/// Bearer-token requests bypass CSRF entirely.
pub async fn csrf_middleware(
    axum::extract::State(state): axum::extract::State<Arc<AppState>>,
    req: Request,
    next: Next,
) -> Response {
    let method = req.method().clone();
    // Only check on mutating methods
    if !matches!(
        method,
        axum::http::Method::POST
            | axum::http::Method::PUT
            | axum::http::Method::PATCH
            | axum::http::Method::DELETE
    ) {
        return next.run(req).await;
    }

    let ctx = req.extensions().get::<KeyContext>().cloned();
    let Some(ctx) = ctx else {
        return next.run(req).await;
    };

    // Bearer-authenticated requests skip CSRF (no session_id)
    let Some(ref sid) = ctx.session_id else {
        return next.run(req).await;
    };

    let header_token = req
        .headers()
        .get("x-csrf-token")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());

    let Some(header_token) = header_token else {
        return error(StatusCode::FORBIDDEN, "csrf_error", "CSRF token missing");
    };

    let sess = match in_time(state.db.get_session(sid)).await {
        Ok(Some(sess)) => sess,
        Ok(None) => return unauthorized_response("Session not found"),
        Err(e) => return not_looked_up(&e),
    };

    if !constant_time_eq(&sess.csrf_token, &header_token) {
        return error(StatusCode::FORBIDDEN, "csrf_error", "Invalid CSRF token");
    }

    next.run(req).await
}

// ─── Session helper ──────────────────────────────────────────────────────────

/// Whether the cookies of a sign-in by `visitor` go over HTTPS only (`Secure`). A browser throws such a cookie away that
/// came over plain HTTP, and the sign-in with it, so they don't where that protects nobody: on the browser's own
/// computer, which no network lies in front of, and where the operator named a plain address for litegen themselves
/// ([`AppConfig::signs_in_over_plain_http`](crate::config::AppConfig::signs_in_over_plain_http)).
pub fn cookies_are_secure(config: &crate::config::AppConfig, visitor: &address_limit::Visitor) -> bool {
    !visitor.on_their_own_computer && !config.signs_in_over_plain_http()
}

/// Cookie security: set `litegen_session` and `litegen_csrf` cookies, for HTTPS only when `secure`
/// ([`cookies_are_secure`]). Returns `(session_cookie_value, csrf_cookie_value)` as header values.
pub fn make_session_cookies(
    session_token: &str,
    csrf_token: &str,
    secure: bool,
) -> (axum::http::HeaderValue, axum::http::HeaderValue) {
    let secure_str = if secure { "; Secure" } else { "" };
    let session_val = format!(
        "litegen_session={}; Path=/; HttpOnly; SameSite=Lax; Max-Age=604800{}",
        session_token, secure_str
    );
    let csrf_val = format!(
        "litegen_csrf={}; Path=/; SameSite=Lax; Max-Age=604800{}",
        csrf_token, secure_str
    );
    (
        axum::http::HeaderValue::from_str(&session_val)
            .unwrap_or_else(|_| axum::http::HeaderValue::from_static("")),
        axum::http::HeaderValue::from_str(&csrf_val)
            .unwrap_or_else(|_| axum::http::HeaderValue::from_static("")),
    )
}

/// Cookie values that clear both session cookies (Max-Age=0).
pub fn make_clear_session_cookies() -> (axum::http::HeaderValue, axum::http::HeaderValue) {
    let session_val = "litegen_session=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0";
    let csrf_val = "litegen_csrf=; Path=/; SameSite=Lax; Max-Age=0";
    (
        axum::http::HeaderValue::from_static(session_val),
        axum::http::HeaderValue::from_static(csrf_val),
    )
}

/// How long a sign-in lasts from its last use, to the day.
const SESSION_DAYS: i64 = 7;

/// Open a session for `user_id`, signed in from `visitor`: its tokens, and the `Set-Cookie` values that hand them over.
/// `epoch` is the account's sign-in epoch read when the sign-in began, before the password was checked: a reset, a
/// deactivation or a password change that committed meanwhile moved it on, and the session is refused. `None` takes the
/// account's own, for one made in this request. `secure` is for the cookies ([`cookies_are_secure`]).
pub async fn create_session_cookies(
    db: &Arc<dyn crate::db::DatabaseStore>,
    user_id: &str,
    visitor: &address_limit::Visitor,
    epoch: Option<i64>,
    secure: bool,
) -> Result<(String, String, axum::http::HeaderValue, axum::http::HeaderValue), sqlx::Error> {
    use crate::auth::tokens::{generate_session_token, generate_csrf_token};
    use crate::types::Session;

    let session_token = generate_session_token();
    let csrf_token = generate_csrf_token();
    let sess = Session {
        id: session_token.clone(),
        user_id: user_id.to_string(),
        created_at: chrono::Utc::now(),
        expires_at: chrono::Utc::now() + chrono::Duration::days(SESSION_DAYS),
        ip: visitor.ip.map(|ip| ip.to_string()),
        user_agent: visitor.user_agent.clone(),
        csrf_token: csrf_token.clone(),
    };
    match epoch {
        Some(epoch) => db.create_session_at_epoch(&sess, epoch).await?,
        None => db.create_session(&sess).await?,
    }
    let (sc, cc) = make_session_cookies(&session_token, &csrf_token, secure);
    Ok((session_token, csrf_token, sc, cc))
}

#[cfg(test)]
mod scope_grant_tests {
    use super::*;
    use crate::auth::permissions::{permissions_for, Permission};
    use crate::types::Role;

    fn session_ctx(role: Role) -> KeyContext {
        KeyContext {
            key_id: None,
            scopes: vec![Scope::Generate, Scope::Read, Scope::Admin],
            rpm_limit: None,
            quota_remaining: None,
            webhook_url: None,
            user: Some(UserContext {
                user_id: "u1".into(),
                email: "u@example.com".into(),
                role,
            }),
            permissions: permissions_for(role).to_vec(),
            session_id: Some("sess-1".into()),
            org_id: Some("org-1".into()),
            app_id: Some("app-1".into()),
            oauth_grant_id: None,
            owner: None,
        }
    }

    fn bearer_ctx(scopes: Vec<Scope>) -> KeyContext {
        KeyContext {
            key_id: Some(uuid::Uuid::new_v4()),
            scopes,
            rpm_limit: None,
            quota_remaining: None,
            webhook_url: None,
            user: None,
            permissions: vec![],
            session_id: None,
            org_id: Some("org-1".into()),
            app_id: Some("app-1".into()),
            oauth_grant_id: None,
            owner: None,
        }
    }

    /// An org owner signed in to MCP through OAuth, with a grant holding `scopes`.
    fn oauth_ctx(scopes: Vec<Scope>) -> KeyContext {
        KeyContext { scopes, session_id: None, oauth_grant_id: Some("grant-1".into()), ..session_ctx(Role::Owner) }
    }

    #[tokio::test]
    async fn an_oauth_principal_needs_its_grants_scope_where_roles_decide() {
        use axum::body::Body;
        use axum::routing::get;
        use tower::ServiceExt;
        let status = |ctx: KeyContext, method: &str, path: &str| {
            let app = axum::Router::new()
                .route("/v1/orgs/o1", get(|| async { "ok" }).patch(|| async { "ok" }))
                .route("/v1/auth/me", get(|| async { "me" }))
                .layer(axum::middleware::from_fn(check_grant_scope))
                .layer(axum::Extension(ctx));
            let req = Request::builder().method(method).uri(path).body(Body::empty()).unwrap();
            async move { app.oneshot(req).await.unwrap().status() }
        };
        let ok = StatusCode::OK;
        let refused = StatusCode::FORBIDDEN;

        assert_eq!(status(oauth_ctx(vec![Scope::Read]), "GET", "/v1/orgs/o1").await, ok);
        assert_eq!(status(oauth_ctx(vec![Scope::Read]), "PATCH", "/v1/orgs/o1").await, refused, "a read grant changes nothing");
        assert_eq!(status(oauth_ctx(vec![Scope::Admin]), "PATCH", "/v1/orgs/o1").await, ok);
        assert_eq!(status(oauth_ctx(vec![Scope::Admin]), "GET", "/v1/orgs/o1").await, ok, "admin covers reads");
        assert_eq!(status(oauth_ctx(vec![Scope::Generate]), "GET", "/v1/orgs/o1").await, refused, "an AI grant reads no org data");
        assert_eq!(status(oauth_ctx(vec![Scope::Generate]), "GET", "/v1/auth/me").await, ok, "but may ask who it is");

        // Sessions hold every scope and keys answer to their routes' own layers.
        assert_eq!(status(session_ctx(Role::Viewer), "PATCH", "/v1/orgs/o1").await, ok);
        assert_eq!(status(bearer_ctx(vec![Scope::Read]), "PATCH", "/v1/orgs/o1").await, ok);
    }

    #[test]
    fn an_oauth_principal_stays_in_its_grants_org() {
        assert!(within_grant(&oauth_ctx(vec![Scope::Admin]), "org-1"));
        assert!(!within_grant(&oauth_ctx(vec![Scope::Admin]), "org-2"));
        assert!(within_grant(&session_ctx(Role::Owner), "org-2"), "a session's handlers check membership themselves");
        assert!(within_grant(&bearer_ctx(vec![Scope::Admin]), "org-2"), "a key's handlers check its org themselves");
    }

    #[test]
    fn member_session_cannot_grant_admin_scope() {
        let g = grantable_scopes(&session_ctx(Role::Member));
        assert!(!g.contains(&Scope::Admin), "a Member must not be able to mint an admin-scope key");
        assert!(g.contains(&Scope::Generate) && g.contains(&Scope::Read));
    }

    #[test]
    fn admin_session_can_grant_admin_scope() {
        assert!(grantable_scopes(&session_ctx(Role::Admin)).contains(&Scope::Admin));
        assert!(grantable_scopes(&session_ctx(Role::Owner)).contains(&Scope::Admin));
    }

    /// A key without `admin` gives only what it holds, so it can't make itself an admin key; one with it gives
    /// what an Admin may.
    #[test]
    fn a_key_grants_what_it_holds_and_an_admin_key_every_scope() {
        for held in [vec![Scope::Generate, Scope::Read], vec![Scope::Read], vec![]] {
            assert_eq!(grantable_scopes(&bearer_ctx(held.clone())), held);
        }
        for held in [vec![Scope::Admin], vec![Scope::Read, Scope::Admin]] {
            assert_eq!(grantable_scopes(&bearer_ctx(held)), [Scope::Generate, Scope::Read, Scope::Admin]);
        }
    }

    #[test]
    fn platform_master_key_can_grant_admin() {
        let mut ctx = bearer_ctx(vec![]);
        ctx.key_id = None; // master key: no user, no key_id, no session
        assert!(grantable_scopes(&ctx).contains(&Scope::Admin));
    }

    // Guard against the permission model drifting: the whole check hinges on
    // Member lacking KeyWriteAny while Admin/Owner hold it.
    #[test]
    fn member_lacks_key_write_any() {
        assert!(!permissions_for(Role::Member).contains(&Permission::KeyWriteAny));
        assert!(permissions_for(Role::Admin).contains(&Permission::KeyWriteAny));
    }
}

#[cfg(test)]
mod deployment_reader_tests {
    use super::*;

    fn ctx(key_id: Option<Uuid>, scopes: Vec<Scope>, org_id: Option<&str>) -> KeyContext {
        KeyContext {
            key_id,
            scopes,
            rpm_limit: None,
            quota_remaining: None,
            webhook_url: None,
            user: None,
            permissions: vec![],
            session_id: None,
            org_id: org_id.map(str::to_string),
            app_id: None,
            oauth_grant_id: None,
            owner: None,
        }
    }

    /// The deployment-reader rule (rulings, cross-area): hosted, only the
    /// master key; single-tenant, `read` in the deployment's org.
    #[test]
    fn only_the_deployments_own_readers_read_it() {
        let all = || vec![Scope::Generate, Scope::Read, Scope::Admin];
        let key = || Some(Uuid::new_v4());
        assert!(is_deployment_reader(&ctx(None, all(), None), Mode::Hosted), "the hosted master key");
        assert!(!is_deployment_reader(&ctx(key(), all(), Some("org-a")), Mode::Hosted), "a tenant's key, whatever its scopes");
        assert!(is_deployment_reader(&ctx(None, all(), Some(DEFAULT_ORG_ID)), Mode::SingleTenant), "the master key");
        assert!(is_deployment_reader(&ctx(key(), vec![Scope::Read], Some(DEFAULT_ORG_ID)), Mode::SingleTenant), "a read key");
        assert!(!is_deployment_reader(&ctx(key(), vec![Scope::Generate], Some(DEFAULT_ORG_ID)), Mode::SingleTenant), "a key without read");
        assert!(!is_deployment_reader(&ctx(key(), vec![Scope::Read], Some("org-b")), Mode::SingleTenant), "a key acting in another org");
    }

    #[tokio::test]
    async fn a_request_with_no_credential_context_is_refused_403() {
        use tower::ServiceExt;
        let app = axum::Router::new()
            .route("/m", axum::routing::get(|| async { "metrics" }))
            .layer(axum::middleware::from_fn_with_state(Mode::SingleTenant, require_deployment_reader));
        let resp = app.oneshot(axum::http::Request::get("/m").body(axum::body::Body::empty()).unwrap()).await.unwrap();
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);
    }
}
