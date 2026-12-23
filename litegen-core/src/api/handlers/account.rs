use axum::{
    extract::{Extension, Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::Arc;
use uuid::Uuid;

use crate::api::middleware::{make_clear_session_cookies, AppState, KeyContext};
use crate::auth::permissions::Permission;
use crate::auth::password::PasswordError;
use crate::types::Session;

// ─── Helpers ─────────────────────────────────────────────────────────────────

fn err(code: StatusCode, error_code: &str, message: &str) -> Response {
    (
        code,
        Json(json!({
            "error": {
                "code": error_code,
                "message": message,
                "type": "request_error"
            }
        })),
    )
        .into_response()
}

/// The 401 for a write refused because the sign-in sending it ended while
/// the request ran (review round 5, finding 1; round 6, finding 2): nothing
/// was written.
pub(crate) fn sign_in_ended() -> Response {
    err(
        StatusCode::UNAUTHORIZED,
        "sign_in_ended",
        "Your sign-in ended while this request ran (a reset, a deactivation or another password change): sign in again",
    )
}

/// A 500 that keeps its class (`error_code`: `db_error`, `hash_error`, ...)
/// but not its text (SEC-DBERR): the detail goes to the server log, the
/// caller gets "internal server error". A database error names tables and
/// constraints.
fn internal(error_code: &str, detail: &dyn std::fmt::Display) -> Response {
    tracing::error!(error = %detail, code = error_code, "internal error");
    err(StatusCode::INTERNAL_SERVER_ERROR, error_code, "internal server error")
}

fn forbidden_perm(perm: &str) -> Response {
    err(
        StatusCode::FORBIDDEN,
        "forbidden_permission",
        &format!("Permission '{}' required", perm),
    )
}

/// Public user view for account responses.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct AccountUser {
    pub id: String,
    pub email: String,
    pub role: String,
    pub is_active: bool,
    pub created_at: String,
    pub last_login_at: Option<String>,
}

impl From<crate::types::User> for AccountUser {
    fn from(u: crate::types::User) -> Self {
        Self {
            id: u.id,
            email: u.email,
            role: u.role.as_str().to_string(),
            is_active: u.is_active,
            created_at: u.created_at.to_rfc3339(),
            last_login_at: u.last_login_at.map(|t| t.to_rfc3339()),
        }
    }
}

/// Public session info. `id` is the SHA-256 hash of the session token, never
/// the token: it is all the database keeps of the session, and sent as the
/// `litegen_session` cookie it doesn't sign in. So neither a response body
/// (e.g. an XSS, which HttpOnly is meant to stop) nor a copy of the database
/// yields a working session. Revoking takes this id.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct SessionInfo {
    /// SHA-256 fingerprint of the session token (safe to expose; used for revoke).
    pub id: String,
    pub created_at: String,
    pub expires_at: String,
    pub ip: Option<String>,
    pub user_agent: Option<String>,
}

impl From<Session> for SessionInfo {
    fn from(s: Session) -> Self {
        Self {
            // The stored id, already the token's hash (migration 044).
            id: s.id,
            created_at: s.created_at.to_rfc3339(),
            expires_at: s.expires_at.to_rfc3339(),
            ip: s.ip,
            user_agent: s.user_agent,
        }
    }
}

/// Record a change to the caller's own account, under the org they act in.
/// A hosted account that belongs to no org acts in none: filed under no org
/// (`api::audit::audit_org`), never the default org's.
fn log_audit_account(
    state: &AppState,
    ctx: &KeyContext,
    action: &str,
    target_id: &str,
) {
    let db = state.db.clone();
    let actor_key_id = ctx.key_id.map(|id| id.to_string());
    let actor_label = ctx
        .user
        .as_ref()
        .map(|u| u.email.clone())
        .or_else(|| ctx.key_id.map(|id| id.to_string()))
        .unwrap_or_else(|| "master-key".to_string());
    let action = action.to_string();
    let target_id = target_id.to_string();
    let org_id = crate::api::audit::audit_org(state.mode, ctx.org_id.clone());
    tokio::spawn(async move {
        let entry = crate::types::AuditLogEntry {
            id: format!("audit-{}", Uuid::new_v4()),
            actor_key_id,
            actor_label,
            action,
            target_type: "user".to_string(),
            target_id,
            before_json: None,
            after_json: None,
            created_at: chrono::Utc::now(),
            org_id,
        };
        let _ = db.insert_audit_log(&entry).await;
    });
}

// ─── GET /v1/account ─────────────────────────────────────────────────────────

/// GET /v1/account — Get the current user's profile.
#[utoipa::path(
    get,
    path = "/v1/account",
    responses(
        (status = 200, description = "Current user profile", body = AccountUser),
        (status = 401, description = "Not authenticated", body = crate::types::ErrorResponse),
    ),
    tag = "Account"
)]
pub async fn get_account(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<KeyContext>,
) -> Response {
    if !ctx.permissions.contains(&Permission::UserReadSelf) {
        return forbidden_perm("user:read:self");
    }

    let user_id = match ctx.user.as_ref() {
        Some(u) => u.user_id.clone(),
        None => return err(StatusCode::UNAUTHORIZED, "not_authenticated", "Not authenticated"),
    };

    match state.db.get_user_by_id(&user_id).await {
        Ok(Some(user)) => (StatusCode::OK, Json(AccountUser::from(user))).into_response(),
        Ok(None) => err(StatusCode::NOT_FOUND, "user_not_found", "User not found"),
        Err(e) => internal("db_error", &e),
    }
}

// ─── PATCH /v1/account ───────────────────────────────────────────────────────

#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct PatchAccountRequest {
    pub current_password: Option<String>,
    pub new_password: Option<String>,
}

/// PATCH /v1/account — Update the current user's account (e.g. change password).
#[utoipa::path(
    patch,
    path = "/v1/account",
    request_body = PatchAccountRequest,
    responses(
        (status = 200, description = "Password changed: in the same step your other sessions end, your apps' OAuth sign-ins and their unredeemed codes are revoked, and the unused reset links you issued are deleted; the session that sent this stays signed in. The invitations you sent stay pending (a reset or a deactivation revokes them, a password change doesn't): `GET /v1/orgs/{id}/invitations` lists them, and `DELETE /v1/orgs/{id}/invitations/{invitation_id}` (or the Members page) revokes one you don't want.", body = AccountUser),
        (status = 400, description = "Bad request (no changes or missing fields)", body = crate::types::ErrorResponse),
        (status = 401, description = "Not authenticated, a wrong current password (`wrong_password`), or `sign_in_ended`: your sign-in ended while the change ran (a reset, a deactivation or another password change committed, or the session is gone), and nothing was written.", body = crate::types::ErrorResponse),
    ),
    tag = "Account"
)]
pub async fn patch_account(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<KeyContext>,
    Json(body): Json<PatchAccountRequest>,
) -> Response {
    if !ctx.permissions.contains(&Permission::UserReadSelf) {
        return forbidden_perm("user:read:self");
    }

    let user_id = match ctx.user.as_ref() {
        Some(u) => u.user_id.clone(),
        None => return err(StatusCode::UNAUTHORIZED, "not_authenticated", "Not authenticated"),
    };

    // The session sending the change: the write holds only at its sign-in
    // epoch, and it is the one kept (review round 5, finding 1).
    let Some(keep_session) = ctx.session_id.as_deref() else {
        return sign_in_ended();
    };

    // Only password change is supported for now
    if body.new_password.is_none() {
        return err(StatusCode::BAD_REQUEST, "no_changes", "No changes requested");
    }

    // Require current_password when changing password
    let current_password = match body.current_password {
        Some(p) => p,
        None => {
            return err(
                StatusCode::BAD_REQUEST,
                "current_password_required",
                "current_password is required to change your password",
            );
        }
    };

    let user = match state.db.get_user_by_id(&user_id).await {
        Ok(Some(u)) => u,
        Ok(None) => return err(StatusCode::NOT_FOUND, "user_not_found", "User not found"),
        Err(e) => return internal("db_error", &e),
    };

    // Verify current password
    let phc = match user.password_hash.as_deref() {
        Some(h) => h.to_string(),
        None => {
            return err(
                StatusCode::BAD_REQUEST,
                "no_password_set",
                "No password set on this account; use OAuth to sign in",
            );
        }
    };

    match crate::auth::password::verify_password_async(current_password.clone(), phc.clone()).await {
        Ok(true) => {}
        Ok(false) => {
            return err(StatusCode::UNAUTHORIZED, "wrong_password", "Current password is incorrect");
        }
        Err(e) => return internal("verify_error", &e),
    }

    let new_hash = match crate::auth::password::hash_password_async(body.new_password.clone().unwrap_or_default()).await {
        Ok(h) => h,
        Err(PasswordError::TooShort) => {
            return err(
                StatusCode::BAD_REQUEST,
                "password_too_short",
                &crate::auth::password::too_short_message(),
            );
        }
        Err(e) => return internal("hash_error", &e),
    };

    // One transaction (review round 4, finding 6): the password written, the
    // sign-in epoch moved on, and every other sign-in ended: the other
    // sessions, the apps' OAuth sign-ins and their unredeemed codes. This
    // session stays, re-stamped with the new epoch. A failure leaves all of
    // it as it was.
    match state.db.change_own_password(&user_id, &new_hash, &phc, keep_session).await {
        Ok(crate::db::PasswordChange::Done) => {
            tracing::info!(user_id = %user_id, "password changed — other sign-ins ended");
            log_audit_account(&state, &ctx, "account.change_password", &user_id);
            match state.db.get_user_by_id(&user_id).await {
                Ok(Some(updated)) => (StatusCode::OK, Json(AccountUser::from(updated))).into_response(),
                Ok(None) => err(StatusCode::NOT_FOUND, "user_not_found", "User not found"),
                Err(e) => internal("db_error", &e),
            }
        }
        Ok(crate::db::PasswordChange::SignInEnded) => sign_in_ended(),
        Err(e) => internal("db_error", &e),
    }
}

// ─── GET /v1/account/sessions ─────────────────────────────────────────────────

/// GET /v1/account/sessions — List the current user's active sessions.
#[utoipa::path(
    get,
    path = "/v1/account/sessions",
    responses(
        (status = 200, description = "List of active sessions", body = Vec<SessionInfo>),
        (status = 401, description = "Not authenticated", body = crate::types::ErrorResponse),
    ),
    tag = "Account"
)]
pub async fn list_sessions(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<KeyContext>,
) -> Response {
    if !ctx.permissions.contains(&Permission::SessionRevokeOwn) {
        return forbidden_perm("session:revoke:own");
    }

    let user_id = match ctx.user.as_ref() {
        Some(u) => u.user_id.clone(),
        None => return err(StatusCode::UNAUTHORIZED, "not_authenticated", "Not authenticated"),
    };

    match state.db.list_user_sessions(&user_id).await {
        Ok(sessions) => {
            let infos: Vec<SessionInfo> = sessions.into_iter().map(SessionInfo::from).collect();
            (StatusCode::OK, Json(infos)).into_response()
        }
        Err(e) => internal("db_error", &e),
    }
}

// ─── DELETE /v1/account/sessions/{id} ────────────────────────────────────────

/// DELETE /v1/account/sessions/{id} — Revoke one of the current user's sessions.
#[utoipa::path(
    delete,
    path = "/v1/account/sessions/{id}",
    params(("id" = String, Path, description = "Session ID to revoke")),
    responses(
        (status = 204, description = "Session revoked"),
        (status = 401, description = "Not authenticated", body = crate::types::ErrorResponse),
        (status = 403, description = "Missing session:revoke:own permission", body = crate::types::ErrorResponse),
        (status = 404, description = "Session not found (or not one of the caller's own sessions)", body = crate::types::ErrorResponse),
    ),
    tag = "Account"
)]
pub async fn revoke_session(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<KeyContext>,
    Path(id): Path<String>,
) -> Response {
    if !ctx.permissions.contains(&Permission::SessionRevokeOwn) {
        return forbidden_perm("session:revoke:own");
    }

    let user_id = match ctx.user.as_ref() {
        Some(u) => u.user_id.clone(),
        None => return err(StatusCode::UNAUTHORIZED, "not_authenticated", "Not authenticated"),
    };

    // `id` is a session's stored id, as list_sessions shows it (the hash of
    // its token, never the token). Looking it up among the caller's own
    // sessions scopes revocation to the user.
    let sessions = match state.db.list_user_sessions(&user_id).await {
        Ok(s) => s,
        Err(e) => return internal("db_error", &e),
    };
    let session = match sessions.into_iter().find(|s| s.id == id) {
        Some(s) => s,
        None => return err(StatusCode::NOT_FOUND, "session_not_found", "Session not found"),
    };

    if let Err(e) = state.db.delete_session(&session.id).await {
        return internal("db_error", &e);
    }

    // If revoking the current session, clear both cookies: the context
    // carries its stored id too. Appended, as a header array would insert
    // the second `Set-Cookie` over the first.
    if ctx.session_id.as_deref() == Some(id.as_str()) {
        let (sc, cc) = make_clear_session_cookies();
        let mut resp = StatusCode::NO_CONTENT.into_response();
        resp.headers_mut().append("set-cookie", sc);
        resp.headers_mut().append("set-cookie", cc);
        return resp;
    }

    StatusCode::NO_CONTENT.into_response()
}

// ─── Tests ────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::prelude::*;
    use axum::{
        body::Body,
        http::{Request, StatusCode},
        middleware,
        routing::{delete, get},
        Router,
    };
    use tower::ServiceExt;

    use crate::api::middleware::{auth_middleware, AppState};
    use crate::auth::password::hash_password;
    use crate::auth::tokens::{generate_csrf_token, generate_session_token};
    use crate::capabilities::CapabilityRegistry;
    use crate::config::{AppConfig, CacheGlobalConfig};
    use crate::db::sqlite::SqliteDatabase;
    use crate::db::DatabaseStore;
    use crate::proxy::cache::GenerationCache;
    use crate::proxy::materializer::{Materializer, MaterializeError, TempStorage};
    use crate::proxy::registry::ProviderRegistry;
    use crate::proxy::router::ProxyRouter;
    use crate::proxy::storage::LocalStore;
    use crate::types::{Role, Session, User};
    use bytes::Bytes;

    struct NoopStorage;
    #[async_trait::async_trait]
    impl TempStorage for NoopStorage {
        async fn put(&self, key: &str, _bytes: Bytes, _ct: &str) -> Result<String, MaterializeError> {
            Ok(format!("local://{}", key))
        }
        async fn delete(&self, _key: &str) -> Result<(), MaterializeError> {
            Ok(())
        }
    }

    async fn build_db() -> Arc<SqliteDatabase> {
        Arc::new(SqliteDatabase::connect("sqlite::memory:").await.expect("in-memory db"))
    }

    async fn build_state(db: Arc<SqliteDatabase>) -> Arc<AppState> {
        let registry = Arc::new(ProviderRegistry::new());
        let config = Arc::new(AppConfig::default());
        let cache = Arc::new(GenerationCache::new(&CacheGlobalConfig::default()));
        let image_store = Arc::new(LocalStore);
        let router = Arc::new(ProxyRouter::new(registry, cache, config, image_store));
        let materializer = Arc::new(Materializer::new(Arc::new(NoopStorage), reqwest::Client::new()));
        let mut p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        p.pop();
        p.push("models");
        let cap_registry = Arc::new(CapabilityRegistry::from_dir(&p).expect("models"));
        Arc::new(AppState {
            router,
            db,
            master_key: Some("master".to_string()),
            registry: cap_registry,
            materializer,
            rate_limiter: Arc::new(crate::api::middleware::rate_limit::RateLimiter::new()),
            in_flight: Arc::new(crate::api::middleware::backpressure::InFlightLimit::new(64)),
            oauth: crate::auth::oauth::OAuthConfig::default(),
            mode: crate::config::Mode::SingleTenant,
            secrets_key: None,
            dev: crate::config::DevFlags::default(),
            allow_password: true,
        })
    }

    async fn seed_user_with_session(
        db: &Arc<SqliteDatabase>,
        role: Role,
        email: &str,
        with_password: Option<&str>,
    ) -> (User, String, String) {
        let password_hash = with_password.map(|pw| hash_password(pw).expect("hash"));
        let user = User {
            id: format!("u-{}", Uuid::new_v4()),
            email: email.to_string(),
            password_hash,
            role,
            oauth_github_id: None,
            oauth_google_id: None,
            created_at: chrono::Utc::now(),
            updated_at: chrono::Utc::now(),
            last_login_at: None,
            is_active: true,
            sign_in_epoch: 0,
        };
        db.create_user(&user).await.expect("create user");
        // Every account joins the default org at signup or invitation; the role
        // it holds there is the one its permissions come from.
        db.add_org_member(crate::api::middleware::DEFAULT_ORG_ID, &user.id, role).await.expect("join the default org");

        let session_token = generate_session_token();
        let csrf_token = generate_csrf_token();
        let sess = Session {
            id: session_token.clone(),
            user_id: user.id.clone(),
            created_at: chrono::Utc::now(),
            expires_at: chrono::Utc::now() + chrono::Duration::days(7),
            ip: None,
            user_agent: None,
            csrf_token: csrf_token.clone(),
        };
        db.create_session(&sess).await.expect("create session");
        (user, session_token, csrf_token)
    }

    fn build_account_router(state: Arc<AppState>) -> Router {
        let auth_state = state.clone();
        Router::new()
            .route("/v1/account", get(get_account).patch(patch_account))
            .route("/v1/account/sessions", get(list_sessions))
            .route("/v1/account/sessions/{id}", delete(revoke_session))
            .layer(middleware::from_fn(move |req: axum::extract::Request, next: middleware::Next| {
                let s = auth_state.clone();
                async move {
                    let headers = req.headers().clone();
                    auth_middleware(headers, s, req, next).await
                }
            }))
            .with_state(state)
    }

    // ── GET /v1/account ───────────────────────────────────────────────────────

    #[tokio::test]
    async fn get_account_returns_current_user() {
        let db = build_db().await;
        let (user, session_tok, _) = seed_user_with_session(&db, Role::Member, "me@test.com", None).await;
        let app = build_account_router(build_state(db).await);

        let req = Request::builder()
            .uri("/v1/account")
            .header("cookie", format!("litegen_session={}", session_tok))
            .body(Body::empty())
            .unwrap();
        let resp = app.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(json["email"], user.email);
        assert_eq!(json["id"], user.id);
    }

    // ── PATCH /v1/account ─────────────────────────────────────────────────────

    #[tokio::test]
    async fn patch_account_changes_password_when_current_matches() {
        let db = build_db().await;
        let (user, session_tok, csrf_tok) =
            seed_user_with_session(&db, Role::Member, "pw@test.com", Some("correct-horse-battery-1")).await;
        let app = build_account_router(build_state(db.clone()).await);

        let body = serde_json::to_vec(&serde_json::json!({
            "current_password": "correct-horse-battery-1",
            "new_password": "new-super-secure-pw-99"
        }))
        .unwrap();
        let req = Request::builder()
            .method("PATCH")
            .uri("/v1/account")
            .header("cookie", format!("litegen_session={}", session_tok))
            .header("x-csrf-token", csrf_tok)
            .header("content-type", "application/json")
            .body(Body::from(body))
            .unwrap();
        let resp = app.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        // Verify hash changed
        let updated = db.get_user_by_id(&user.id).await.unwrap().unwrap();
        assert!(updated.password_hash.is_some());
        let new_hash = updated.password_hash.unwrap();
        assert!(crate::auth::password::verify_password("new-super-secure-pw-99", &new_hash).unwrap());
    }

    /// Review round 4, finding 6: changing your own password ends your other
    /// sign-ins in the same transaction: the other sessions, your apps' OAuth
    /// sign-ins and their codes not yet redeemed. The session that changed
    /// it stays valid (re-stamped with the new sign-in epoch).
    #[tokio::test]
    async fn changing_your_password_ends_your_other_sign_ins_and_keeps_this_one() {
        use crate::mcp::oauth::store::{Grant, TokenKind, TokenRow};
        let db = build_db().await;
        let (user, session_tok, csrf_tok) = seed_user_with_session(&db, Role::Member, "mine@test.com", Some("correct-horse-battery-1")).await;
        let other = Session {
            id: generate_session_token(),
            user_id: user.id.clone(),
            created_at: chrono::Utc::now(),
            expires_at: chrono::Utc::now() + chrono::Duration::days(7),
            ip: None,
            user_agent: None,
            csrf_token: generate_csrf_token(),
        };
        db.create_session(&other).await.unwrap();
        let oauth = db.mcp_oauth().expect("an OAuth store");
        let now = chrono::Utc::now();
        let grant = Grant {
            id: "grant-thief".into(),
            client_id: "lgc-thief".into(),
            user_id: user.id.clone(),
            org_id: crate::api::middleware::DEFAULT_ORG_ID.into(),
            app_id: None,
            surface: crate::mcp::Surface::Ai,
            scopes: vec!["ai:read".into()],
            created_at: now,
            last_used_at: None,
            revoked_at: None,
            sign_in_epoch: 0,
        };
        oauth.insert_grant(&grant).await.unwrap();
        oauth
            .insert_token(&TokenRow { token_hash: "tok-thief".into(), grant_id: grant.id.clone(), kind: TokenKind::Refresh, created_at: now, expires_at: now + chrono::Duration::days(30), rotated_at: None, revoked_at: None })
            .await
            .unwrap();
        let app = build_account_router(build_state(db.clone()).await);
        let body = serde_json::to_vec(&serde_json::json!({ "current_password": "correct-horse-battery-1", "new_password": "new-super-secure-pw-99" })).unwrap();
        let req = Request::builder()
            .method("PATCH")
            .uri("/v1/account")
            .header("cookie", format!("litegen_session={session_tok}"))
            .header("x-csrf-token", &csrf_tok)
            .header("content-type", "application/json")
            .body(Body::from(body))
            .unwrap();
        assert_eq!(app.clone().oneshot(req).await.unwrap().status(), StatusCode::OK);

        assert!(db.get_session(&crate::auth::tokens::token_hash(&other.id)).await.unwrap().is_none(), "the other session ends");
        assert!(oauth.get_grant(&grant.id).await.unwrap().is_some_and(|g| g.revoked_at.is_some()), "the OAuth sign-in ends");
        assert!(oauth.get_token("tok-thief").await.unwrap().is_some_and(|t| t.revoked_at.is_some()), "and its refresh token");
        let me = Request::builder().uri("/v1/account").header("cookie", format!("litegen_session={session_tok}")).body(Body::empty()).unwrap();
        assert_eq!(app.oneshot(me).await.unwrap().status(), StatusCode::OK, "this session stays valid");
    }

    #[tokio::test]
    async fn patch_account_with_wrong_current_password_returns_401() {
        let db = build_db().await;
        let (_, session_tok, csrf_tok) =
            seed_user_with_session(&db, Role::Member, "wrong@test.com", Some("correct-horse-battery-1")).await;
        let app = build_account_router(build_state(db).await);

        let body = serde_json::to_vec(&serde_json::json!({
            "current_password": "wrong-password-here-1",
            "new_password": "new-super-secure-pw-99"
        }))
        .unwrap();
        let req = Request::builder()
            .method("PATCH")
            .uri("/v1/account")
            .header("cookie", format!("litegen_session={}", session_tok))
            .header("x-csrf-token", csrf_tok)
            .header("content-type", "application/json")
            .body(Body::from(body))
            .unwrap();
        let resp = app.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    }

    // ── GET /v1/account/sessions ──────────────────────────────────────────────

    #[tokio::test]
    async fn list_account_sessions_returns_own_only() {
        let db = build_db().await;
        let (user, sess1, _) = seed_user_with_session(&db, Role::Member, "sess@test.com", None).await;
        // Create a second session for the same user
        let sess2 = generate_session_token();
        let s2 = Session {
            id: sess2.clone(),
            user_id: user.id.clone(),
            created_at: chrono::Utc::now(),
            expires_at: chrono::Utc::now() + chrono::Duration::days(7),
            ip: None,
            user_agent: None,
            csrf_token: generate_csrf_token(),
        };
        db.create_session(&s2).await.unwrap();

        // Create another user + session (should not appear)
        seed_user_with_session(&db, Role::Viewer, "other@test.com", None).await;

        let app = build_account_router(build_state(db).await);

        let req = Request::builder()
            .uri("/v1/account/sessions")
            .header("cookie", format!("litegen_session={}", sess1))
            .body(Body::empty())
            .unwrap();
        let resp = app.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert!(json.is_array());
        // Only this user's sessions (2 sessions)
        assert_eq!(json.as_array().unwrap().len(), 2);
    }

    // ── DELETE /v1/account/sessions/{id} ──────────────────────────────────────

    #[tokio::test]
    async fn delete_account_session_succeeds_for_own() {
        let db = build_db().await;
        let (user, sess1, csrf1) = seed_user_with_session(&db, Role::Member, "del@test.com", None).await;
        // Create a second session to delete
        let sess2 = generate_session_token();
        let s2 = Session {
            id: sess2.clone(),
            user_id: user.id.clone(),
            created_at: chrono::Utc::now(),
            expires_at: chrono::Utc::now() + chrono::Duration::days(7),
            ip: None,
            user_agent: None,
            csrf_token: generate_csrf_token(),
        };
        db.create_session(&s2).await.unwrap();

        let app = build_account_router(build_state(db.clone()).await);

        // Sessions are addressed by their SHA-256 fingerprint (never the raw
        // token), which is also the id the database keeps.
        let fp2 = crate::auth::secrets::sha256_hex(&sess2);
        assert!(db.get_session(&fp2).await.unwrap().is_some(), "stored under its fingerprint");
        let req = Request::builder()
            .method("DELETE")
            .uri(format!("/v1/account/sessions/{}", fp2))
            .header("cookie", format!("litegen_session={}", sess1))
            .header("x-csrf-token", csrf1)
            .body(Body::empty())
            .unwrap();
        let resp = app.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::NO_CONTENT);

        // Session deleted
        let s = db.get_session(&fp2).await.unwrap();
        assert!(s.is_none());
    }

    /// SEC-DBERR: a database error revoking a session answers a fixed 500
    /// (`db_error`), not the database's text.
    #[tokio::test]
    async fn a_database_error_revoking_a_session_is_not_shown() {
        let db = build_db().await;
        let (user, sess1, csrf1) = seed_user_with_session(&db, Role::Member, "dberr@test.com", None).await;
        let sess2 = generate_session_token();
        db.create_session(&Session {
            id: sess2.clone(),
            user_id: user.id.clone(),
            created_at: chrono::Utc::now(),
            expires_at: chrono::Utc::now() + chrono::Duration::days(7),
            ip: None,
            user_agent: None,
            csrf_token: generate_csrf_token(),
        })
        .await
        .unwrap();
        sqlx::query("CREATE TRIGGER refuse_session_deletes BEFORE DELETE ON sessions BEGIN SELECT RAISE(ABORT, 'disk full'); END;")
            .execute(db.pool())
            .await
            .unwrap();
        let app = build_account_router(build_state(db).await);
        let req = Request::builder()
            .method("DELETE")
            .uri(format!("/v1/account/sessions/{}", crate::auth::secrets::sha256_hex(&sess2)))
            .header("cookie", format!("litegen_session={}", sess1))
            .header("x-csrf-token", csrf1)
            .body(Body::empty())
            .unwrap();
        let resp = app.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let text = String::from_utf8_lossy(&body).to_string();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json["error"]["code"], "db_error", "{text}");
        assert!(!text.contains("disk full") && !text.contains("database"), "{text}");
    }

    #[tokio::test]
    async fn delete_account_session_for_other_user_returns_404() {
        let db = build_db().await;
        let (_, sess1, csrf1) = seed_user_with_session(&db, Role::Member, "user1@test.com", None).await;
        let (_, sess2, _) = seed_user_with_session(&db, Role::Member, "user2@test.com", None).await;

        let app = build_account_router(build_state(db).await);

        // user1 tries to delete user2's session by its fingerprint. Revocation
        // only searches the caller's own sessions, so it resolves to 404 (and
        // doesn't reveal that another user's session exists).
        let fp2 = crate::auth::secrets::sha256_hex(&sess2);
        let req = Request::builder()
            .method("DELETE")
            .uri(format!("/v1/account/sessions/{}", fp2))
            .header("cookie", format!("litegen_session={}", sess1))
            .header("x-csrf-token", csrf1)
            .body(Body::empty())
            .unwrap();
        let resp = app.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    }

    /// Revoking the session you're signed in with, by the id the list shows
    /// (the hash of its token, never the token), ends it and clears its
    /// cookies.
    #[tokio::test]
    async fn revoking_the_current_session_clears_its_cookies() {
        let db = build_db().await;
        let (_, sess, csrf) = seed_user_with_session(&db, Role::Member, "current@test.com", None).await;
        let app = build_account_router(build_state(db).await);
        let signed_in = |method: &str, uri: &str| {
            Request::builder()
                .method(method)
                .uri(uri)
                .header("cookie", format!("litegen_session={sess}"))
                .header("x-csrf-token", &csrf)
                .body(Body::empty())
                .unwrap()
        };
        let listed = app.clone().oneshot(signed_in("GET", "/v1/account/sessions")).await.unwrap();
        let listed: serde_json::Value = serde_json::from_slice(&axum::body::to_bytes(listed.into_body(), usize::MAX).await.unwrap()).unwrap();
        let id = listed[0]["id"].as_str().expect("the session's id").to_string();
        assert_eq!(id, crate::auth::tokens::token_hash(&sess), "the list shows the token's hash");

        let resp = app.clone().oneshot(signed_in("DELETE", &format!("/v1/account/sessions/{id}"))).await.unwrap();
        assert_eq!(resp.status(), StatusCode::NO_CONTENT);
        let cookies: Vec<&str> = resp.headers().get_all("set-cookie").iter().filter_map(|v| v.to_str().ok()).collect();
        assert!(cookies.iter().any(|c| c.starts_with("litegen_session=;") && c.contains("Max-Age=0")), "the session cookie is cleared: {cookies:?}");
        assert_eq!(app.oneshot(signed_in("GET", "/v1/account")).await.unwrap().status(), StatusCode::UNAUTHORIZED, "the session ended");
    }

    // ── P1: Password change revokes other sessions ─────────────────────────────

    /// Build a router that includes both account and auth (me) routes,
    /// so we can verify the second session is invalidated end-to-end.
    fn build_combined_router(state: Arc<AppState>) -> Router {
        use crate::api::handlers::auth_password::me;
        use axum::routing::get as axum_get;
        use crate::api::middleware::csrf_middleware;
        let auth_state = state.clone();
        Router::new()
            .route("/v1/account", get(get_account).patch(patch_account))
            .route("/v1/account/sessions", get(list_sessions))
            .route("/v1/account/sessions/{id}", delete(revoke_session))
            .route("/v1/auth/me", axum_get(me))
            .layer(middleware::from_fn_with_state(state.clone(), csrf_middleware))
            .layer(middleware::from_fn(move |req: axum::extract::Request, next: middleware::Next| {
                let s = auth_state.clone();
                async move {
                    let headers = req.headers().clone();
                    auth_middleware(headers, s, req, next).await
                }
            }))
            .with_state(state)
    }

    #[tokio::test]
    async fn changing_password_revokes_other_sessions_but_keeps_current() {
        let db = build_db().await;
        // Create user with password
        let (user, sess_a, csrf_a) =
            seed_user_with_session(&db, Role::Member, "pwchange@test.com", Some("old-strong-password-12")).await;

        // Create a second session (sess_b) for the same user
        let sess_b = generate_session_token();
        let csrf_b = generate_csrf_token();
        let sess_b_record = Session {
            id: sess_b.clone(),
            user_id: user.id.clone(),
            created_at: chrono::Utc::now(),
            expires_at: chrono::Utc::now() + chrono::Duration::days(7),
            ip: None,
            user_agent: None,
            csrf_token: csrf_b.clone(),
        };
        db.create_session(&sess_b_record).await.expect("create sess_b");

        let app = build_combined_router(build_state(db.clone()).await);

        // Change password using sess_a
        let body = serde_json::to_vec(&serde_json::json!({
            "current_password": "old-strong-password-12",
            "new_password": "new-strong-password-12"
        }))
        .unwrap();
        let req = Request::builder()
            .method("PATCH")
            .uri("/v1/account")
            .header("cookie", format!("litegen_session={}", sess_a))
            .header("x-csrf-token", &csrf_a)
            .header("content-type", "application/json")
            .body(Body::from(body))
            .unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "Password change should return 200");

        // sess_a (current session) must still be alive
        let me_req_a = Request::builder()
            .method("GET")
            .uri("/v1/auth/me")
            .header("cookie", format!("litegen_session={}", sess_a))
            .body(Body::empty())
            .unwrap();
        let resp_a = app.clone().oneshot(me_req_a).await.unwrap();
        assert_eq!(resp_a.status(), StatusCode::OK, "Current session (A) must remain valid after password change");

        // sess_b (other session) must be revoked
        let me_req_b = Request::builder()
            .method("GET")
            .uri("/v1/auth/me")
            .header("cookie", format!("litegen_session={}", sess_b))
            .body(Body::empty())
            .unwrap();
        let resp_b = app.oneshot(me_req_b).await.unwrap();
        assert_eq!(resp_b.status(), StatusCode::UNAUTHORIZED, "Other session (B) must be revoked after password change");
    }
}
