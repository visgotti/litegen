pub mod auth_key;
pub mod auth_password;
pub mod oauth;
pub mod users;
pub mod account;
pub mod orgs;
pub mod convert;
pub mod management;
pub mod uploads;

pub use auth_password::{
    auth_config, csrf_token, login, logout, me, password_reset_confirm, password_reset_request,
    signup,
};
pub use oauth::{github_start, google_start, oauth_redirect};
pub use users::{
    accept_invitation, delete_user, get_invitation, invite_user, list_users, patch_user,
    transfer_owner,
};
pub use account::{
    get_account, list_sessions, patch_account, revoke_session,
};

mod extract;
pub use extract::*;
mod respond;
use respond::*;
#[cfg(test)]
mod tests;
mod catalog;
pub use catalog::*;
mod system;
pub use system::*;
mod logs;
pub use logs::*;
mod keys;
pub use keys::*;
mod webhooks;
pub use webhooks::*;
mod buckets;
pub(crate) use buckets::*;
mod files;
pub use files::*;
mod thumbnail;
mod generations;
pub use generations::*;
mod submit;
pub use submit::*;
mod videos;
pub use videos::*;
mod models3d;
pub use models3d::*;
mod images;
pub use images::*;

use crate::access::present::FileOwner;
use crate::api::extract::{ApiChange, ApiJson, ApiPath, ApiQuery, SentBack};
use axum::{
    extract::{Extension, Json, State},
    http::StatusCode,
    response::IntoResponse,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tracing::error;
use uuid::Uuid;

use crate::types::UpdateApiKeyRequest;
// Pure reads of a generation row, now in types (engine boundary, D4); kept at
// these paths for the handlers and their callers.
pub(crate) use crate::types::generation::{generation_assets, model3d_response_from_row, row_requested_formats, usage_from_row_cost};

use crate::providers::{ImageExtras, Model3dExtras, VideoExtras};
use crate::types::*;

use super::middleware::{no_active_org_response, AppState, KeyContext};
use super::middleware::validator::{ValidatedImage, ValidatedModel3d, ValidatedVideo, dropped_header};

/// The router with no generation call hooks.
pub fn create_router(state: Arc<AppState>) -> axum::Router {
    create_router_with_hooks(state, None)
}

/// The router with generation call hooks (`docs/hooks.md`) around the
/// `Generate` routes: `pre_call` before authentication, on the raw request,
/// and `post_call` on the finished response.
/// With `None` the routes are exactly as [`create_router`] makes them.
pub fn create_router_with_hooks(state: Arc<AppState>, hooks: Option<Arc<crate::hooks::HookSet>>) -> axum::Router {
    use axum::routing::{delete, get, patch, post, put};
    use axum::middleware;
    use super::extract::known_names_only;
    use super::metrics::metrics_handler;
    use super::middleware::{address_limit, auth_middleware, check_any_scope, check_generation_principal, check_scope, csrf_middleware, Scope};

    // The request fields the validator knows (E2) come from the OpenAPI
    // document: build them now, so no request waits for the document and a
    // router that builds has read every request schema.
    for name in crate::api::openapi::REQUEST_SCHEMAS {
        crate::api::openapi::request_fields(name);
    }

    // What the router finds out from now on goes to the alert webhook.
    state.router.tells(crate::management::alerts::ToTheOperator::of(&state));

    let auth_state = state.clone();
    let csrf_state = state.clone();

    // Generate routes — require Scope::Generate
    // Every billed POST honours an `Idempotency-Key`. Layered per route, so it
    // runs inside authentication and sees whose key it is.
    let idempotent = || middleware::from_fn_with_state(state.clone(), super::middleware::idempotency::idempotency_middleware);
    // In the route groups a hook entry's `routes:` names (docs/hooks.md): each
    // group gets hook layers of its own below, which run only the hooks whose
    // `routes:` name it. A route added here joins one of the groups.
    let generation_routes = axum::Router::new()
        .route("/v1/images/generations", post(generate_image).route_layer(idempotent()))
        .route("/v1/images/edits", post(edit_image).route_layer(idempotent()))
        .route("/v1/images/segmentations", post(segment_image).route_layer(idempotent()))
        .route("/v1/videos/generations", post(generate_video).route_layer(idempotent()))
        .route("/v1/models3d/generations", post(generate_3d).route_layer(idempotent()));
    let cost_routes = axum::Router::new()
        .route("/v1/images/cost", post(estimate_image_cost))
        .route("/v1/videos/cost", post(estimate_video_cost))
        .route("/v1/models3d/cost", post(estimate_3d_cost));
    let status_routes = axum::Router::new()
        // The literal segments beside it (`generations`, `cost`, …) go before
        // this capture, as for the 3D routes below.
        .route("/v1/images/{id}", get(get_image_status))
        .route("/v1/videos/{id}", get(get_video_status))
        // axum/matchit gives the literal segments of `/v1/models3d/generations`
        // and `/v1/models3d/cost` precedence over this capture, wherever they
        // are registered. The only theoretical collision is a generation id
        // literally equal to "assets" — unreachable, since ids are minted
        // `litegen-3d-{uuid}`.
        .route("/v1/models3d/{id}", get(get_3d_status));
    // Standalone conversion: no provider, no generation row, no billing.
    // Behind Generate rather than Read because it is CPU work on
    // caller-supplied bytes, not a lookup.
    let convert_routes = axum::Router::new().route("/v1/utils/models3d/convert", post(convert::convert_model3d));
    // What each of those groups carries inside its hook and auth layers.
    let generate_layers = |routes: axum::Router<Arc<AppState>>| {
        routes
            // An org to act in (a person's; in hosted mode every caller's) and a
            // person's `generation:create` (runs after the scope check).
            .layer(middleware::from_fn_with_state(state.mode, check_generation_principal))
            .layer(middleware::from_fn(|req: axum::extract::Request, next: middleware::Next| async {
                check_scope(Scope::Generate, req, next).await
            }))
            // CSRF: no-ops for safe methods and Bearer/API-key auth; only enforces
            // on mutating cookie-session requests. Same layer as auth_required_routes.
            .layer(middleware::from_fn_with_state(
                csrf_state.clone(),
                csrf_middleware,
            ))
    };

    // AI read routes — the model catalog and the caller's generations. Open to
    // `generate` as well as `read`, so a `generate` key is a complete AI-only
    // key (LiteLLM's `llm_api` key type) and `read` stays the scope for the
    // management reads below.
    let ai_read_routes = axum::Router::new()
        .route("/v1/models", get(list_models))
        .route("/v1/models/{*id}", get(get_model_schema))
        .route("/v1/providers", get(list_providers))
        .route("/v1/utils/models3d/formats", get(convert::list_model3d_convert_formats))
        .route("/v1/generations", get(list_generations))
        .route("/v1/generations/{id}/assets", get(list_generation_assets))
        .layer(middleware::from_fn(|req: axum::extract::Request, next: middleware::Next| async {
            check_any_scope(&[Scope::Generate, Scope::Read], req, next).await
        }))
        // CSRF: no-ops for safe methods and Bearer/API-key auth; only enforces
        // on mutating cookie-session requests.
        .layer(middleware::from_fn_with_state(
            csrf_state.clone(),
            csrf_middleware,
        ));

    // Reading one generation, open to the same scopes as the reads above. A
    // hook can cover it (the `jobs` group below): an image that runs on after
    // its request is found nowhere else.
    let generation_read_route = axum::Router::new()
        .route("/v1/generations/{id}", get(get_generation))
        .layer(middleware::from_fn(|req: axum::extract::Request, next: middleware::Next| async {
            check_any_scope(&[Scope::Generate, Scope::Read], req, next).await
        }))
        .layer(middleware::from_fn_with_state(
            csrf_state.clone(),
            csrf_middleware,
        ));

    // What else a key that can make generations may do: change one
    // (cancelling it, or its files or links: docs/storage-access.md) that its
    // app's owner scope lets it change, and make a link that takes a file to
    // use as an input (docs/uploads.md).
    let generation_change_routes = axum::Router::new()
        .route("/v1/uploads", post(uploads::create_upload))
        .route("/v1/generations/{id}/revoke-links", post(revoke_generation_links))
        .route("/v1/generations/{id}", delete(delete_generation).patch(cancel_generation))
        .layer(middleware::from_fn(super::middleware::finish_changes))
        .layer(middleware::from_fn_with_state(state.mode, check_generation_principal))
        .layer(middleware::from_fn(|req: axum::extract::Request, next: middleware::Next| async {
            check_scope(Scope::Generate, req, next).await
        }))
        .layer(middleware::from_fn_with_state(
            csrf_state.clone(),
            csrf_middleware,
        ));

    // What the gateway was asked, and the figures over it: for `read` and, as
    // the spend and the limits are, for `admin`.
    let read_routes = axum::Router::new()
        // The gateway's own vendor keys, checked: the deployment's to read
        // (P1, code review 2026-11-11), and with `read` alone. `route_layer`,
        // so it wraps this route only.
        .merge(
            axum::Router::new()
                .route("/health", get(health_check))
                .route_layer(middleware::from_fn_with_state(state.mode, super::middleware::require_deployment_reader)),
        )
        .route("/v1/stats", get(get_stats))
        .route("/v1/logs", get(get_logs_filtered))
        .route("/v1/logs/{id}", get(get_log))
        .route("/v1/logs/{id}/artifact", get(get_log_artifact))
        .layer(middleware::from_fn(|req: axum::extract::Request, next: middleware::Next| async {
            check_any_scope(&[Scope::Read, Scope::Admin], req, next).await
        }))
        // CSRF: no-ops for safe methods and Bearer/API-key auth; same layer as
        // the other route groups.
        .layer(middleware::from_fn_with_state(
            csrf_state.clone(),
            csrf_middleware,
        ));

    // Admin routes — require Scope::Admin
    let admin_routes = axum::Router::new()
        .route("/v1/keys", post(create_api_key))
        .route("/v1/keys", get(list_api_keys))
        .route("/v1/keys/{id}", delete(revoke_api_key))
        .route("/v1/keys/{id}", get(get_api_key_handler))
        .route("/v1/keys/{id}", patch(patch_api_key_handler))
        .route("/v1/keys/{id}/rotate", post(rotate_api_key))
        .route("/v1/keys/{id}/test-webhook", post(test_webhook))
        .route("/v1/keys/{id}/webhook-deliveries", get(list_webhook_deliveries))
        .route("/v1/keys/{id}/webhook-deliveries/{attempt_id}", get(get_webhook_delivery))
        .route("/v1/keys/{id}/webhook-deliveries/{delivery_id}/redeliver", post(redeliver_webhook_delivery))
        .route("/v1/cache", delete(clear_cache))
        .route("/v1/audit", get(list_audit))
        .route("/v1/audit/{id}", get(get_audit_entry))
        .layer(axum::Extension(super::extract::KnownFieldsOnly))
        .layer(middleware::from_fn(|req: axum::extract::Request, next: middleware::Next| async {
            check_scope(Scope::Admin, req, next).await
        }))
        // CSRF: no-ops for safe methods and Bearer/API-key auth; only enforces
        // on mutating cookie-session requests (POST/DELETE/PATCH /v1/keys,
        // DELETE /v1/cache, etc.). Same layer as auth_required_routes.
        .layer(middleware::from_fn_with_state(
            csrf_state.clone(),
            csrf_middleware,
        ));

    // Auth-required routes (auth middleware inserts KeyContext)
    let auth_required_routes = axum::Router::new()
        .route("/v1/auth/logout", post(logout))
        .route("/v1/auth/me", get(me))
        .route("/v1/auth/key", get(auth_key::who_am_i))
        .route("/v1/auth/csrf", get(csrf_token))
        // User management. The GLOBAL (non-org-scoped) endpoints — list_users,
        // patch_user, delete_user, transfer_owner — are restricted to the
        // platform admin (master key) in hosted mode (see
        // authorize_global_user_admin); tenants manage members via
        // /v1/orgs/{id}/members. invite_user is org-scoped (uses ctx.org_id).
        .route("/v1/users", get(list_users).post(invite_user))
        .route("/v1/users/transfer-owner", post(transfer_owner))
        .route("/v1/users/{id}", patch(patch_user).delete(delete_user))
        .route("/v1/users/{id}/password-reset", post(users::issue_password_reset))
        // Account self-service
        .route("/v1/account", get(get_account).patch(patch_account))
        .route("/v1/account/sessions", get(list_sessions))
        .route("/v1/account/sessions/{id}", delete(revoke_session))
        .route("/v1/account/connections/{provider}", post(oauth::connect_provider).delete(oauth::disconnect_provider))
        .route("/v1/account/invitations/{token}/accept", post(users::accept_invitation_signed_in))
        // ─── Organizations / Applications / Members / Provider credentials ──
        // Session-authed; each handler authorizes against the PATH org via the
        // caller's membership role (not the active-org header).
        .route("/v1/orgs", get(orgs::list_orgs).post(orgs::create_org))
        .route("/v1/orgs/{id}", get(orgs::get_org).patch(orgs::patch_org).delete(orgs::delete_org))
        .route("/v1/orgs/{id}/members", get(orgs::list_members).post(orgs::invite_member))
        .route("/v1/orgs/{id}/members/{user_id}", patch(orgs::patch_member).delete(orgs::remove_member))
        .route("/v1/orgs/{id}/invitations", get(orgs::list_invitations))
        .route("/v1/orgs/{id}/invitations/{invitation_id}", delete(orgs::revoke_invitation))
        .route("/v1/orgs/{id}/transfer-owner", post(orgs::transfer_owner))
        .route("/v1/orgs/{id}/apps", get(orgs::list_apps).post(orgs::create_app))
        .route("/v1/apps/{app_id}", get(orgs::get_app).patch(orgs::patch_app).delete(orgs::delete_app))
        .route(
            "/v1/orgs/{org_id}/provider-credentials",
            get(orgs::list_org_provider_credentials).post(orgs::create_org_provider_credential),
        )
        .route(
            "/v1/orgs/{org_id}/provider-credentials/{provider}",
            delete(orgs::delete_org_provider_credential),
        )
        .route("/v1/orgs/{org_id}/provider-credentials/{provider}/check", post(orgs::check_org_provider_credential))
        .route(
            "/v1/apps/{app_id}/storage",
            get(orgs::get_app_storage)
                .put(orgs::put_app_storage)
                .delete(orgs::delete_app_storage),
        )
        .route("/v1/apps/{app_id}/access", get(orgs::get_app_access).put(orgs::put_app_access))
        .route("/v1/apps/{app_id}/access/revoke-links", post(orgs::revoke_app_links))
        .route(
            "/v1/orgs/{id}/allowed-models",
            get(orgs::get_org_allowed_models).put(orgs::put_org_allowed_models),
        )
        .route(
            "/v1/apps/{app_id}/allowed-models",
            get(orgs::get_app_allowed_models).put(orgs::put_app_allowed_models),
        )
        // MCP OAuth consent: the dashboard's consent page reads a sign-in
        // request and records the signed-in person's decision.
        .route("/v1/oauth/requests/{id}", get(crate::mcp::oauth::authorize::get_request))
        .route("/v1/oauth/requests/{id}/approve", post(crate::mcp::oauth::authorize::approve_request))
        .route("/v1/oauth/requests/{id}/deny", post(crate::mcp::oauth::authorize::deny_request))
        // The apps a person has connected through OAuth.
        .route("/v1/oauth/grants", get(crate::mcp::oauth::grants::list_grants))
        .route("/v1/oauth/grants/{id}", delete(crate::mcp::oauth::grants::revoke_grant))
        .layer(axum::Extension(super::extract::KnownFieldsOnly))
        .layer(middleware::from_fn_with_state(
            csrf_state.clone(),
            csrf_middleware,
        ));

    // Open to anyone, and each may check or set a password, which costs 64 MiB
    // and a good part of a second: an address gets so many a minute, over all
    // five together. `route_layer`, as for the metrics below.
    let sign_in_routes = axum::Router::new()
        .route("/v1/auth/signup", post(signup))
        .route("/v1/auth/login", post(login))
        .route("/v1/auth/password-reset/request", post(password_reset_request))
        .route("/v1/auth/password-reset/confirm", post(password_reset_confirm))
        .route("/v1/auth/invitations/{token}/accept", post(accept_invitation))
        .route_layer(axum::Extension(super::extract::MostBytes(address_limit::SIGN_IN_MAX_BYTES)))
        .route_layer(middleware::from_fn_with_state(address_limit::SignInLimit::of(&state), address_limit::limit_sign_in));

    // Unauthenticated auth routes
    let unauth_routes = axum::Router::new()
        .merge(sign_in_routes)
        .route("/v1/auth/config", get(auth_config))
        .route("/v1/auth/invitations/{token}", get(get_invitation))
        // OAuth routes — no auth middleware, no CSRF
        .route("/v1/auth/oauth/github/start", get(github_start))
        .route("/v1/auth/oauth/google/start", get(google_start))
        // Where both send the browser back to. A proxy in front strips `/api`,
        // so `…/api/auth/redirect` arrives here as `/auth/redirect`.
        .route("/auth/redirect", get(oauth_redirect))
        .layer(middleware::from_fn(known_names_only))
        .layer(middleware::from_fn(super::middleware::finish_changes));

    // Auth middleware only wraps routes that need authentication/authorization context.
    // Unauthenticated routes (signup, login, invitations, oauth, health probes) are kept separate.
    let auth_layer = middleware::from_fn(move |req: axum::extract::Request, next: middleware::Next| {
        let s = auth_state.clone();
        async move {
            let headers = req.headers().clone();
            auth_middleware(headers, s, req, next).await
        }
    });

    // litegen's file route (`docs/storage-access.md`): open to `generate` and
    // `read` like the other AI reads (a generate-only key fetches its own
    // outputs), and hooked like the generation routes, so custom auth
    // reaches a file and `file_access` can narrow who opens it.
    let file_routes = axum::Router::new()
        .route("/v1/generations/{id}/assets/{index}", get(get_generation_asset))
        .layer(middleware::from_fn(|req: axum::extract::Request, next: middleware::Next| async {
            check_any_scope(&[Scope::Generate, Scope::Read], req, next).await
        }))
        .layer(middleware::from_fn_with_state(
            csrf_state.clone(),
            csrf_middleware,
        ));

    // Each group of hooked routes carries its own auth layer so hooks can sit
    // around it: `pre_call` outside, on the request before authentication;
    // `post_call` inside, where the authenticated caller is known. Both run
    // only the hooks whose `routes:` name the group.
    let places = state.in_flight.clone();
    let hooked = |group: crate::hooks::RouteGroup, routes: axum::Router<Arc<AppState>>| {
        // Of a query, what the hooks leave: they may have names of their own there.
        let routes = routes.layer(middleware::from_fn(known_names_only));
        match hooks.clone() {
            // The hooks themselves too: the file route asks `file_access`, and so
            // does a request that names a stored generation as an input
            // (SEC-FILEHOOK), whatever the hooks' `routes:`.
            Some(hooks) => routes
                .layer(Extension(hooks.clone()))
                .layer(middleware::from_fn_with_state((hooks.clone(), group, places.clone()), crate::hooks::post_call_layer))
                .layer(auth_layer.clone())
                .layer(middleware::from_fn_with_state((hooks, group, places.clone()), crate::hooks::pre_call_layer)),
            None => routes.layer(auth_layer.clone()),
        }
    };
    let file_routes = hooked(crate::hooks::RouteGroup::Files, file_routes);
    let job_routes = hooked(crate::hooks::RouteGroup::Jobs, generation_read_route.merge(generation_change_routes));
    let generate_routes = axum::Router::new()
        .merge(hooked(crate::hooks::RouteGroup::Generations, generate_layers(generation_routes)))
        .merge(hooked(crate::hooks::RouteGroup::Cost, generate_layers(cost_routes)))
        .merge(hooked(crate::hooks::RouteGroup::Status, generate_layers(status_routes)))
        .merge(hooked(crate::hooks::RouteGroup::Convert, generate_layers(convert_routes)));

    // The groups that authorize people by role carry no scope layer of their
    // own (a browser session holds every scope); an OAuth principal still
    // needs its grant's scope for each call there.
    let grant_scope = || middleware::from_fn(super::middleware::check_grant_scope);

    // The process's metrics (docs/monitoring.md): where the config puts them,
    // or nowhere; behind a credential that may read the deployment, or the
    // token made for them, when the config asks for one. `route_layer`, not `layer`:
    // a layer would also wrap this router's fallback, which `api` takes over
    // from the last router merged into it, putting every path litegen
    // doesn't serve behind the same credential.
    let observability = &state.router.config.observability;
    let metrics_routes = if !observability.metrics_enabled {
        axum::Router::new()
    } else if observability.metrics_are_guarded() {
        let guarded = axum::Router::new()
            .route(&observability.metrics_path, get(metrics_handler))
            .route_layer(middleware::from_fn_with_state(state.mode, super::middleware::require_deployment_reader))
            .route_layer(auth_layer.clone());
        match observability.metrics_token().map(Arc::<str>::from) {
            Some(token) => guarded.route_layer(middleware::from_fn(move |req: axum::extract::Request, next: middleware::Next| super::metrics::open_to(token.clone(), req, next))),
            None => guarded,
        }
    } else {
        axum::Router::new().route(&observability.metrics_path, get(metrics_handler))
    };

    let authenticated_routes = axum::Router::new()
        .merge(ai_read_routes)
        .merge(read_routes)
        .merge(admin_routes)
        .merge(auth_required_routes.layer(grant_scope()))
        .merge(management::routes(csrf_state.clone()).layer(grant_scope()))
        .layer(middleware::from_fn(known_names_only))
        .layer(middleware::from_fn(super::middleware::finish_changes))
        // Within a list's turn, so no more are compressed at once than are made.
        .layer(middleware::from_fn(super::packed::reads))
        // Only a few lists are made at once: inside authentication, which says
        // whose each is.
        .layer(middleware::from_fn_with_state(state.clone(), super::middleware::turns::one_of_a_few))
        .layer(auth_layer);

    let api = axum::Router::new()
        .merge(generate_routes)
        .merge(file_routes)
        .merge(job_routes)
        .merge(authenticated_routes)
        // Unauth routes — no auth middleware needed, no CSRF
        .merge(unauth_routes)
        .merge(metrics_routes)
        // Health probes, openapi, and mock video bytes don't require auth
        .route("/health/live", get(liveness))
        .route("/health/ready", get(readiness))
        .route("/openapi.json", get(openapi_spec))
        .route("/mock/video/{id}", get(get_mock_video_bytes))
        // Wildcard capture: 3D asset keys contain slashes (litegen/3d/{gen}/{name}.ext).
        // `/v1/models3d/generations`, `/v1/models3d/cost`, and `/v1/models3d/{id}`
        // (see `generate_routes` above) are merged into this same route table;
        // axum/matchit gives the static "assets" segment precedence over the
        // single-segment `{id}` capture, so these don't collide (the only
        // theoretical collision — a generation id literally equal to "assets" —
        // is unreachable, since ids are minted `litegen-3d-{uuid}`).
        .route("/v1/models3d/assets/{*key}", get(get_model3d_asset_bytes))
        // A link litegen signed is its own permission, so no auth layer.
        .route("/v1/generations/{id}/assets/{index}/signed", get(get_signed_generation_asset))
        .route("/v1/refs/{token}", get(get_published_ref))
        // An upload link is its own permission too, and its body is read by
        // the handler, straight to disk.
        .route("/v1/uploads/{id}", put(uploads::put_upload))
        // What no route takes.
        .fallback(|method: axum::http::Method, uri: axum::http::Uri| async move { super::unrouted::no_such_route(&method, &uri) })
        .method_not_allowed_fallback(super::unrouted::wrong_method)
        .with_state(state.clone())
        .layer(middleware::from_fn(super::middleware::body::until_answered))
        .layer(middleware::from_fn(super::addresses::without_nul))
        .layer(middleware::from_fn(answer_panics));

    // MCP (`/mcp`, `/admin/mcp`) replays every tool call through `api`, the
    // router above, so it gets the HTTP API's own checks.
    let answers = state.in_flight.answers().clone();
    let keyless = super::keyless::Keyless::of(&state);
    let all = if state.router.config.mcp.enabled {
        let mcp = crate::mcp::router(state, api.clone());
        api.merge(mcp.layer(middleware::from_fn(super::addresses::without_nul)).layer(middleware::from_fn(answer_panics)))
    } else {
        api
    };
    let all = match keyless {
        Some(keyless) => all.layer(middleware::from_fn_with_state(keyless, super::keyless::from_here_alone)),
        None => all,
    };
    // The last thing done with an answer: it waits for its reader.
    all.layer(middleware::from_fn(move |req: axum::extract::Request, next: middleware::Next| {
        let (answers, reads) = (answers.clone(), req.method().is_safe());
        async move { answers.hand_on(next.run(req).await, reads) }
    }))
    // Whoever refused it.
    .layer(middleware::from_fn(crate::api::errors::say_whether_to_send_again))
}
