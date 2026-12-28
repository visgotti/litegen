use super::*;
use crate::api::audit::{audit, Change};
use crate::api::errors::{error, failed, missing_permission, somebody_elses, Cause};
use crate::api::narrow::{self, said};
use crate::auth::permissions::Permission;
mod cancel;
pub use cancel::*;

/// A presenter for `owner`'s files as the caller may use them
/// (`docs/storage-access.md`).
pub(super) async fn presenter_for(state: &AppState, key_ctx: Option<&KeyContext>, owner: &FileOwner) -> crate::access::present::Presenter {
    crate::access::present::Presenting::of(state).presenter(owner, crate::access::present::Viewer::Caller(key_ctx)).await
}

/// GET /v1/generations/{id} — Poll DB-backed generation status.
/// Live: `curl http://localhost:4000/v1/generations/litegen-vid-... -H "Authorization: Bearer sk_live_..."`
#[utoipa::path(
    get,
    path = "/v1/generations/{id}",
    params(("id" = String, Path, description = "Generation ID (litegen-vid-...)")),
    responses(
        (status = 200, description = "Generation detail", body = crate::types::Generation),
        (status = 403, description = "`forbidden_permission`: somebody else made it, and the caller may read only their own (a Member, a Viewer, a key that acts for one). `no_active_org`: the caller acts in no organization", body = ErrorResponse),
        (status = 404, description = "`generation_not_found`: the caller has none by that id. An API key has its application's alone, unless another one's owner scope is `org`", body = ErrorResponse),
    ),
    tag = "Generations"
)]
pub async fn get_generation(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    ApiPath(id): ApiPath<String>,
) -> impl IntoResponse {
    // The whole row may be megabytes, and many wait for the database at once. So
    // who may see it and how its files go out are settled first, and once it is
    // here nothing is waited for but the signing of its links.
    let owner = match readable_owner(&state, key_ctx.as_ref(), &id).await {
        Ok(owner) => owner,
        Err(resp) => return resp,
    };
    let presenter = presenter_for(&state, key_ctx.as_ref(), &owner).await;
    match state.db.get_generation(&id).await {
        Ok(Some(mut gen)) => {
            presenter.present_row(&mut gen).await;
            Json(gen).into_response()
        }
        Ok(None) => generation_not_found(),
        Err(e) => internal_error_response("Failed to get generation", &e),
    }
}

/// The 404 for a generation the caller has none of by its id. The answer to a
/// request that failed at once names one (`generation_id`), and there is none:
/// that is in the request log.
pub(super) fn generation_not_found() -> axum::response::Response {
    let message = "Generation not found. A request that failed at once made none: GET /v1/logs/{id} says why it failed";
    error(StatusCode::NOT_FOUND, "generation_not_found", message)
}

/// What a caller does with a generation.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum GenerationUse {
    Read,
    /// Revoking its links or deleting its files.
    Delete,
    /// Cancelling it (SEC-CANCEL: a change, not a read).
    Cancel,
}

impl GenerationUse {
    /// The permission it takes for everybody's, and the one for one's own.
    fn takes(self) -> (Permission, Permission) {
        match self {
            Self::Read => (Permission::GenerationReadAny, Permission::GenerationReadOwn),
            Self::Delete => (Permission::GenerationDeleteAny, Permission::GenerationDeleteOwn),
            Self::Cancel => (Permission::GenerationCancelAny, Permission::GenerationCancelOwn),
        }
    }
}

/// Whether `ctx` may know of what `of` made, as its lists have it: what was
/// made in the organization it acts in and, for an API key, in its
/// application. An application whose owner scope is `org` lets every key of
/// the organization in (`docs/storage-access.md`).
pub(super) async fn may_know_of(state: &AppState, ctx: &KeyContext, of: &FileOwner) -> bool {
    use crate::access::OwnerScope;
    // The application is asked only where its word decides.
    let by = |scope| may_know_by(ctx, of, scope);
    by(OwnerScope::Key) || (by(OwnerScope::Org) && by(crate::access::policy_for(state, of.app_id.as_deref()).await.owner_scope))
}

/// [`may_know_of`], where the owner scope of its application is at hand.
pub(super) fn may_know_by(ctx: &KeyContext, of: &FileOwner, scope: crate::access::OwnerScope) -> bool {
    let another_apps = ctx.key_id.is_some() && ctx.app_id.is_some() && ctx.app_id != of.app_id;
    ctx.org_id.is_some() && ctx.org_id == of.org_id && (!another_apps || scope == crate::access::OwnerScope::Org)
}

/// May the caller put the generation that `of` made to this use? Every route
/// about one generation asks here. If not, the answer to send instead:
/// - 404 for one they may not know of ([`may_know_of`]);
/// - 403 `forbidden_permission` for somebody else's, when they are held to
///   their own, as [`listed_makers`]'s lists are;
/// - 403 `not_file_owner` for a change by an API key outside the app's owner
///   scope, which keeps it from the files too.
pub(super) async fn authorize_generation(
    state: &AppState,
    key_ctx: Option<&KeyContext>,
    of: &FileOwner,
    by: GenerationUse,
) -> Result<(), axum::response::Response> {
    let Some(ctx) = key_ctx.filter(|c| c.org_id.is_some()) else { return Err(no_active_org_response()) };
    if !may_know_of(state, ctx, of).await {
        return Err(generation_not_found());
    }
    let (any, own) = by.takes();
    // What the key itself made, which it asks about most, is its person's.
    let its_own = ctx.key_id.is_some() && ctx.key_id == of.key_id;
    if let Some(person) = listed_makers(key_ctx, any, own)?.filter(|_| !its_own) {
        match state.db.generation_made_by(&of.generation_id, person).await {
            Ok(true) => {}
            Ok(false) => return Err(somebody_elses(any.as_str())),
            // Unknown is no permission, and no refusal either: a 500 can be
            // tried again, where a 403 would be wrong about their own.
            Err(e) => return Err(internal_error_response("Failed to check whose a generation is", &e)),
        }
    }
    if by != GenerationUse::Read && ctx.user.is_none() {
        let scope = crate::access::policy_for(state, of.app_id.as_deref()).await.owner_scope;
        if !crate::access::present::in_owner_scope(scope, key_ctx, of) {
            return Err(error(
                StatusCode::FORBIDDEN,
                "not_file_owner",
                &format!("this generation belongs to another key than the app's owner scope ({}) allows", scope.as_str()),
            ));
        }
    }
    Ok(())
}

/// Who made generation `id`, which the caller may read, or the answer to send
/// instead ([`authorize_generation`]).
pub(super) async fn readable_owner(state: &AppState, key_ctx: Option<&KeyContext>, id: &str) -> Result<FileOwner, axum::response::Response> {
    if key_ctx.is_none_or(|c| c.org_id.is_none()) {
        return Err(no_active_org_response());
    }
    match state.db.generation_owner(id).await {
        Ok(Some(owner)) => authorize_generation(state, key_ctx, &owner, GenerationUse::Read).await.map(|()| owner),
        Ok(None) => Err(generation_not_found()),
        Err(e) => Err(internal_error_response("Failed to get generation", &e)),
    }
}

/// Generation `id`, which the caller may put to this use, for a route that does
/// something with its job or its files: without what was asked for
/// (`metadata.request`). Else the answer to send instead ([`authorize_generation`]).
async fn generation_for(
    state: &AppState,
    key_ctx: Option<&KeyContext>,
    id: &str,
    by: GenerationUse,
) -> Result<crate::types::Generation, axum::response::Response> {
    if key_ctx.is_none_or(|c| c.org_id.is_none()) {
        return Err(no_active_org_response());
    }
    match state.db.generation_without_request(id).await {
        Ok(Some(gen)) => authorize_generation(state, key_ctx, &FileOwner::of(&gen), by).await.map(|()| gen),
        Ok(None) => Err(generation_not_found()),
        Err(e) => Err(internal_error_response("Failed to get generation", &e)),
    }
}

/// A generation whose stored file the caller may feed into a new job: one they
/// may read and, where the app keeps files to their
/// owners (`signed`, `private`), inside its owner scope, as the file route
/// (`get_generation_asset`) holds it. Under `public` the stored URL is open
/// to any reader of the generation anyway. Why not is not said, except that
/// it couldn't be looked up now.
pub(super) async fn chainable_generation(
    state: &Arc<AppState>,
    key_ctx: Option<&crate::api::middleware::KeyContext>,
    id: &str,
) -> Result<crate::types::Generation, crate::proxy::model3d_source::SourceError> {
    use crate::proxy::model3d_source::SourceError;
    let not_theirs = || SourceError::NotFound(format!("generation {id} is not one you can read"));
    let gen = generation_for(state, key_ctx, id, GenerationUse::Read).await.map_err(|answer| {
        if answer.status().is_server_error() {
            SourceError::Unavailable(format!("generation {id} could not be looked up; try again"))
        } else {
            not_theirs()
        }
    })?;
    let policy = crate::access::policy_for(state, gen.app_id.as_deref()).await;
    let kept_to_owners = policy.mode != crate::access::AccessMode::Public;
    if kept_to_owners && !crate::access::present::in_owner_scope(policy.owner_scope, key_ctx, &FileOwner::of(&gen)) {
        return Err(not_theirs());
    }
    Ok(gen)
}

/// GET /v1/generations/{id}/assets — Every file litegen kept for a generation.
#[utoipa::path(
    get,
    path = "/v1/generations/{id}/assets",
    params(("id" = String, Path, description = "Generation ID")),
    responses(
        (status = 200, description = "The generation's stored files, in order. `files_kept_until` says how long litegen keeps them", body = GenerationAssetList),
        (status = 403, description = "`forbidden_permission`: somebody else made it, and the caller may read only their own (a Member, a Viewer, a key that acts for one). `no_active_org`: the caller acts in no organization", body = ErrorResponse),
        (status = 404, description = "`generation_not_found`: the caller has none by that id. An API key has its application's alone, unless another one's owner scope is `org`", body = ErrorResponse),
    ),
    tag = "Generations"
)]
pub async fn list_generation_assets(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    ApiPath(id): ApiPath<String>,
) -> impl IntoResponse {
    match generation_for(&state, key_ctx.as_ref(), &id, GenerationUse::Read).await {
        Ok(gen) => {
            let mut data = generation_assets(&gen);
            let presenter = presenter_for(&state, key_ctx.as_ref(), &FileOwner::of(&gen)).await;
            presenter.present_assets(&mut data).await;
            let files_kept_until = presenter.row_kept_until(&gen).await;
            Json(crate::types::GenerationAssetList { generation_id: gen.id, data, files_kept_until, files_deleted_at: gen.files_deleted_at }).into_response()
        }
        Err(resp) => resp,
    }
}

#[derive(Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct AssetQuery {
    /// `true`: a picture small, for the row of a list: at most 96 pixels wide and high, a JPEG, or a PNG where part of
    /// it is transparent. What has none (a clip, a mesh, a picture that is as small already, one litegen didn't keep)
    /// comes as it is.
    pub thumbnail: Option<bool>,
}

/// GET /v1/generations/{id}/assets/{index} — The bytes of one stored file.
#[utoipa::path(
    get,
    path = "/v1/generations/{id}/assets/{index}",
    params(
        ("id" = String, Path, description = "Generation ID"),
        ("index" = u32, Path, description = "The asset's `index` in `GET /v1/generations/{id}/assets`"),
        AssetQuery,
    ),
    responses(
        (status = 200, description = "The file, with its content type. A file litegen keeps carries `Accept-Ranges: bytes`"),
        (status = 206, description = "The bytes one `Range: bytes=…` header asked for, with `Content-Range`; several ranges, or an `If-Range`, get the whole file (200)"),
        (status = 307, description = "The file is held by storage litegen does not read back (an S3 image store); follow `Location`"),
        (status = 403, description = "`forbidden_scope`: the key or sign-in holds neither the `generate` nor the `read` scope; `no_active_org`: the caller acts in no organization; `forbidden_permission`: somebody else made it, and the caller may read only their own; `not_file_owner`: the file belongs to a key, app or org outside the app's owner scope; `refused_by_hook`: an operator's hook refused (403 unless the hook names another status from 400 to 599)", body = ErrorResponse),
        (status = 404, description = "The caller has no such generation (an API key has its application's alone, unless another one's owner scope is `org`), it has no such file, or the file is no longer in its store", body = ErrorResponse),
        (status = 410, description = "`files_deleted`: the generation's files were deleted, on request or after their retention (`files_deleted_at`); `vendor_file_gone`: the vendor no longer has a file litegen didn't keep (`keep_outputs: false`)", body = ErrorResponse),
        (status = 416, description = "`range_not_satisfiable`: the range starts past the end of the file; `Content-Range: bytes */<length>` when the length is known", body = ErrorResponse),
        (status = 500, description = "The generation could not be read; retry shortly", body = ErrorResponse),
        (status = 502, description = "litegen could not read the file from its store or the app's bucket, or a store answered a range outside the file (`storage_unreadable`); `vendor_file_unreachable`: a file litegen didn't keep could not be fetched from the vendor (not a public address, a network error, a status other than 200, 403, 404 or 410, or over 1 GiB)", body = ErrorResponse),
        (status = 503, description = "`hook_failed`: an operator's hook on this route (its `file_access`, or a `pre_call` or `post_call` whose `routes` name `files`) failed, and its `on_error` is `refuse`", body = ErrorResponse),
    ),
    tag = "Generations"
)]
pub async fn get_generation_asset(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    ApiPath((id, index)): ApiPath<(String, usize)>,
    ApiQuery(query): ApiQuery<AssetQuery>,
    hooks: Option<Extension<Arc<crate::hooks::HookSet>>>,
    uri: axum::http::Uri,
    headers: axum::http::HeaderMap,
) -> impl IntoResponse {
    let gen = match generation_for(&state, key_ctx.as_ref(), &id, GenerationUse::Read).await {
        Ok(g) => g,
        Err(resp) => return resp,
    };
    // Who may read a generation may not open its files yet: that follows the
    // app's owner scope too (`docs/storage-access.md`), in every access mode.
    let owner = FileOwner::of(&gen);
    let policy = crate::access::policy_for(&state, gen.app_id.as_deref()).await;
    if !crate::access::present::in_owner_scope(policy.owner_scope, key_ctx.as_ref(), &owner) {
        let whose = match policy.owner_scope {
            crate::access::OwnerScope::Key => "another key",
            crate::access::OwnerScope::App => "another app",
            crate::access::OwnerScope::Org => "another org",
        };
        return error(
            StatusCode::FORBIDDEN,
            "not_file_owner",
            &format!("this file belongs to {whose}; the app's owner scope is {}", policy.owner_scope.as_str()),
        );
    }
    let Some(asset) = generation_assets(&gen).into_iter().nth(index) else {
        return error(StatusCode::NOT_FOUND, "asset_not_found", "Asset not found");
    };
    // Then the operator's own rule, which can only narrow what passed.
    if let Some(Extension(hooks)) = hooks.as_ref() {
        let file = file_view(&gen, index, &asset);
        if let Err(response) = crate::hooks::file_access(hooks, &axum::http::Method::GET, &uri, &headers, key_ctx.as_ref(), file).await {
            return response;
        }
    }
    if query.thumbnail == Some(true) {
        if let Some(small) = thumbnail::thumbnail(&state, &gen, index, &asset).await {
            return small;
        }
    }
    serve_generation_file(&state, &gen, asset, requested_range(&headers)).await
}

/// GET /v1/generations/{id}/assets/{index}/signed — One file, through a link litegen signed.
#[utoipa::path(
    get,
    path = "/v1/generations/{id}/assets/{index}/signed",
    params(
        ("id" = String, Path, description = "Generation ID"),
        ("index" = u32, Path, description = "The asset's `index` in `GET /v1/generations/{id}/assets`"),
        ("expires" = i64, Query, description = "When the link stops working (unix seconds)"),
        ("issued" = i64, Query, description = "When litegen issued the link (unix milliseconds)"),
        ("signature" = String, Query, description = "litegen's signature over the file, `issued` and `expires`"),
    ),
    responses(
        (status = 200, description = "The file, with its content type. No credentials: the signature is the permission. A file litegen keeps carries `Accept-Ranges: bytes`"),
        (status = 206, description = "The bytes one `Range: bytes=…` header asked for, with `Content-Range`; several ranges, or an `If-Range`, get the whole file (200)"),
        (status = 307, description = "The file is held by storage litegen does not read back (an S3 image store); follow `Location`"),
        (status = 403, description = "`invalid_link`, `link_expired` or `link_revoked`", body = ErrorResponse),
        (status = 404, description = "No such generation or asset, the app's files are `private` (the file route only), or the file is no longer in its store", body = ErrorResponse),
        (status = 410, description = "`files_deleted`: the generation's files were deleted, on request or after their retention (`files_deleted_at`); `vendor_file_gone`: the vendor no longer has a file litegen didn't keep (`keep_outputs: false`)", body = ErrorResponse),
        (status = 416, description = "`range_not_satisfiable`: the range starts past the end of the file; `Content-Range: bytes */<length>` when the length is known", body = ErrorResponse),
        (status = 500, description = "The generation, or whether its links were revoked, could not be read; retry shortly", body = ErrorResponse),
        (status = 502, description = "litegen could not read the file from its store or the app's bucket, or a store answered a range outside the file (`storage_unreadable`); `vendor_file_unreachable`: a file litegen didn't keep could not be fetched from the vendor (not a public address, a network error, a status other than 200, 403, 404 or 410, or over 1 GiB)", body = ErrorResponse),
    ),
    tag = "Generations"
)]
pub async fn get_signed_generation_asset(
    State(state): State<Arc<AppState>>,
    ApiPath((id, index)): ApiPath<(String, usize)>,
    ApiQuery(query): ApiQuery<std::collections::HashMap<String, String>>,
    headers: axum::http::HeaderMap,
) -> axum::response::Response {
    let refuse = |code: &str, message: &str| error(StatusCode::FORBIDDEN, code, message);
    let number = |k: &str| query.get(k).and_then(|v| v.parse::<i64>().ok());
    let (Some(expires), Some(issued), Some(signature)) = (number("expires"), number("issued"), query.get("signature")) else {
        return refuse("invalid_link", "this link is not one litegen signed: it needs expires, issued and signature");
    };
    if !state.router.link_signer.verify_file_route(&id, index, issued, expires, signature) {
        return refuse("invalid_link", "this link is not one litegen signed for this file");
    }
    if expires < state.router.link_signer.now().timestamp() {
        return refuse("link_expired", "this link has expired; read the generation again for a fresh one");
    }
    let gen = match state.db.generation_without_request(&id).await {
        Ok(Some(g)) => g,
        Ok(None) => return generation_not_found(),
        Err(e) => {
            return internal_error_response(&format!("could not read the generation {id} of a signed link"), &e);
        }
    };
    if let Err(resp) = revocation_check(&state, gen.app_id.as_deref(), &gen.id, Some(issued)).await {
        return resp;
    }
    // Private means the file route only: a link signed while the app was
    // `signed` closes with it, as the local store's do.
    if crate::access::policy_for(&state, gen.app_id.as_deref()).await.mode == crate::access::AccessMode::Private {
        return generation_not_found();
    }
    let Some(asset) = generation_assets(&gen).into_iter().nth(index) else {
        return error(StatusCode::NOT_FOUND, "asset_not_found", "Asset not found");
    };
    serve_generation_file(&state, &gen, asset, requested_range(&headers)).await
}

/// 403 `link_revoked` when a revocation covering `generation_id` (its own, its
/// app's or the gateway's) came after the link was issued.
pub(super) async fn revocation_check(state: &AppState, app_id: Option<&str>, generation_id: &str, issued: Option<i64>) -> Result<(), axum::response::Response> {
    match state.db.links_revoked_at(app_id, generation_id).await {
        Ok(at) if crate::access::link_is_revoked(issued, at) => {
            Err(error(StatusCode::FORBIDDEN, "link_revoked", "this link was revoked; read the generation again for a fresh one"))
        }
        Ok(_) => Ok(()),
        Err(e) => Err(internal_error_response(&format!("could not check whether a link to {generation_id} was revoked"), &e)),
    }
}

/// POST /v1/generations/{id}/revoke-links — end every litegen link to one generation's files.
#[utoipa::path(
    post,
    path = "/v1/generations/{id}/revoke-links",
    params(("id" = String, Path, description = "Generation ID")),
    responses(
        (status = 200, description = "litegen's links to this generation's files issued before `revoked_at` no longer work. A bucket's own presigned links work until they expire.", body = crate::access::LinksRevoked),
        (status = 403, description = "`forbidden_permission`: somebody else made it, and the caller may change only their own (a Member, a Viewer, a key that acts for one). `no_active_org`: the caller acts in no organization. `not_file_owner`: a key outside the app's owner scope", body = ErrorResponse),
        (status = 404, description = "`generation_not_found`: the caller has none by that id. An API key has its application's alone, unless another one's owner scope is `org`", body = ErrorResponse),
    ),
    tag = "Generations"
)]
pub async fn revoke_generation_links(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    ApiPath(id): ApiPath<String>,
) -> axum::response::Response {
    let gen = match generation_for(&state, key_ctx.as_ref(), &id, GenerationUse::Delete).await {
        Ok(g) => g,
        Err(resp) => return resp,
    };
    let revoked = match crate::access::revoke_links(&*state.db, "generation", &gen.id).await {
        Ok(revoked) => revoked,
        Err(e) => {
            return internal_error_response(&format!("could not revoke the links to {id}"), &e);
        }
    };
    audit(&state, key_ctx.as_ref(), None, "generation.revoke_links", "generation", &id, Some(serde_json::json!(revoked)));
    (StatusCode::OK, Json(revoked)).into_response()
}

/// DELETE /v1/generations/{id} — delete a finished generation's files and request.
#[utoipa::path(
    delete,
    path = "/v1/generations/{id}",
    params(("id" = String, Path, description = "Generation ID")),
    responses(
        (status = 200, description = "The generation as it now stands: its kept files deleted (`files_deleted_at`), its request (prompt and params) removed from it and from the request log, including the artifacts of the cache hits it answered, which carry the same request. The billing records stay, the hits' too. Files in an app's own bucket are deleted too; a vendor's own files (`kept: false`) are the vendor's. `files_left` says how many files were in none of the stores litegen uses now (in a bucket the app has given up, say) and stay where they are; absent when there were none.", body = Generation),
        (status = 403, description = "`forbidden_permission`: somebody else made it, and the caller may change only their own (a Member, a Viewer, a key that acts for one). `no_active_org`: the caller acts in no organization. `not_file_owner`: a key outside the app's owner scope", body = ErrorResponse),
        (status = 404, description = "`generation_not_found`: the caller has none by that id. An API key has its application's alone, unless another one's owner scope is `org`", body = ErrorResponse),
        (status = 409, description = "`generation_running`: cancel it first", body = ErrorResponse),
        (status = 502, description = "`files_delete_failed`: a file could not be deleted; nothing was marked, so try again", body = ErrorResponse),
    ),
    tag = "Generations"
)]
pub async fn delete_generation(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    ApiPath(id): ApiPath<String>,
) -> axum::response::Response {
    let gen = match generation_for(&state, key_ctx.as_ref(), &id, GenerationUse::Delete).await {
        Ok(g) => g,
        Err(resp) => return resp,
    };
    if !gen.status.is_terminal() {
        return error(StatusCode::CONFLICT, "generation_running", &format!("generation {id} is still running; cancel it first (PATCH /v1/generations/{id})"));
    }
    // What litegen's own disk let go was nobody's wish: this is.
    if gen.files_deleted_at.is_none() || gen.files_deleted_reason.as_deref() == Some(crate::db::LET_GO_BY_THE_DISK) {
        let stores = crate::proxy::retention::stores_for(&crate::access::present::Presenting::of(&state), gen.app_id.as_deref()).await;
        let kept = crate::store::kept_files(gen.result_url.as_deref(), gen.metadata.as_ref());
        let files = match crate::proxy::retention::delete_generation_files(&stores, &gen.id, &kept).await {
            Ok(files) => files,
            Err(e) => {
                return error(StatusCode::BAD_GATEWAY, "files_delete_failed", &format!("the files could not all be deleted, so nothing was marked; try again ({e}). If the app's own bucket stays unusable, fix its settings or remove them (`DELETE /v1/apps/{{app_id}}/storage`) first."));
            }
        };
        if let Err(e) = state.db.mark_files_deleted(&id, chrono::Utc::now(), "deleted", files.left).await {
            return failed("the files are deleted, but the generation could not be updated; try again", Cause::from(e).of(&id));
        }
    }
    if let Err(e) = state.db.redact_generation_request(&id).await {
        return failed("the files are deleted, but the request could not be removed; try again", Cause::from(e).of(&id));
    }
    let what = serde_json::json!({ "model": gen.model, "media_type": gen.media_type, "created_at": gen.created_at, "key_id": gen.key_id });
    audit(&state, key_ctx.as_ref(), None, "generation.delete", "generation", &id, Change::of(what));
    let mut gen = match state.db.get_generation(&id).await {
        Ok(Some(g)) => g,
        _ => gen,
    };
    presenter_for(&state, key_ctx.as_ref(), &FileOwner::of(&gen)).await.present_row(&mut gen).await;
    Json(gen).into_response()
}

#[derive(Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct GenerationsQuery {
    /// Only generations of this status
    #[param(value_type = GenerationStatus, inline, required = false)]
    pub status: Option<String>,
    /// Only this medium
    #[param(value_type = MediaType, inline, required = false)]
    pub media_type: Option<String>,
    /// Only this model's
    pub model: Option<String>,
    /// Only what was made with this API key, by the key's id
    pub key_id: Option<String>,
    /// Only what this person made, signed in or with a key that was theirs, by the account's id
    pub user_id: Option<String>,
    /// Only what was made for this end user (`X-Litegen-End-User`), as far back as the request log goes
    pub end_user: Option<String>,
    /// Only what was made with this tag (`X-Litegen-Tags`), as far back as the request log goes
    pub tag: Option<String>,
    /// From when: an RFC 3339 time, or a day (`YYYY-MM-DD`, in UTC) from its start
    pub from: Option<String>,
    /// Until when, included: an RFC 3339 time, or a day (`YYYY-MM-DD`, in UTC) to its end
    pub to: Option<String>,
    /// The master key only: the organization whose generations to read
    pub org_id: Option<String>,
}

/// GET /v1/generations — Paginated list of generations. A person who may read
/// only their own (a Member or a Viewer) finds those they made, signed in or
/// with an API key they own, and so does such a key. What is large isn't in a
/// list: a row whose request is over 16 KiB says so in `left_out`, and `GET
/// /v1/generations/{id}` has it.
/// Live: `curl "http://localhost:4000/v1/generations?status=failed&per_page=50" -H "Authorization: Bearer sk_live_..."`
#[utoipa::path(
    get,
    path = "/v1/generations",
    params(crate::api::pagination::PageQuery, GenerationsQuery),
    responses(
        (status = 200, description = "Paginated generations. The master key reads another organization's without what was asked for and what came of it (`metadata`, `result_url`, `files_kept_until`), and at most 2 KB of an `error_message`", body = PaginatedResponse<crate::types::Generation>),
        (status = 400, description = "`invalid_status`, `invalid_media_type`: no generation can have that one; the message lists them. `unknown_model`: litegen has none by that name, and nothing was made with one. `invalid_key_id`, `invalid_user_id`: it is a public id or an e-mail address, and not the id. `invalid_date`: `from` or `to` is neither a day nor an RFC 3339 time, or `from` is after `to`", body = ErrorResponse),
        (status = 403, description = "`no_active_org`: the caller acts in no organization, and named none in `org_id`. `forbidden`: `org_id` names another organization than the caller's", body = ErrorResponse),
    ),
    tag = "Generations"
)]
pub async fn list_generations(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<KeyContext>,
    ApiQuery(page): ApiQuery<crate::api::pagination::PageQuery>,
    ApiQuery(query): ApiQuery<GenerationsQuery>,
) -> axum::response::Response {
    let (page, per_page) = page.page();
    let asked = async {
        let reader = reader(Some(&ctx), said(&query.org_id), Permission::GenerationReadAny, Permission::GenerationReadOwn)?;
        let status = narrow::status(said(&query.status), &narrow::GENERATED)?;
        let media_type = narrow::media_type(said(&query.media_type))?;
        let (key_id, user_id) = (narrow::key_id(said(&query.key_id))?, narrow::user_id(said(&query.user_id))?);
        let range = crate::api::date_range::parse_range(query.from.as_deref(), query.to.as_deref())?;
        // One that litegen no longer has may have left some.
        if let Some(model) = said(&query.model).filter(|id| !management::limits::known_model(&state, id)) {
            let of_it = crate::db::GenerationFilter { model: Some(model), ..Default::default() };
            match state.db.list_generations_page(reader.org_id, None, &of_it, 1, 1).await {
                Ok((_, 0)) => return Err(narrow::no_such_model(model)),
                Ok(_) => {}
                Err(e) => return Err(internal_error_response("Failed to look for a model's generations", &e)),
            }
        }
        Ok((reader, status, media_type, key_id, user_id, range))
    };
    let (reader, status, media_type, key_id, user_id, (from, to)) = match asked.await {
        Ok(asked) => asked,
        Err(resp) => return resp,
    };
    let filter = crate::db::GenerationFilter {
        made_by: reader.made_by,
        status: status.as_deref(),
        media_type: media_type.map(MediaType::as_str),
        model: said(&query.model),
        key_id: key_id.as_deref(),
        user_id: user_id.as_deref(),
        end_user: said(&query.end_user),
        tag: said(&query.tag),
        from,
        to,
    };
    match state.db.list_generations_page(reader.org_id, reader.app_id, &filter, page, per_page).await {
        Ok((rows, total)) => {
            let presenting = crate::access::present::Presenting::of(&state);
            // Each app's policy and stores are resolved once for the whole page.
            let mut cache = crate::access::present::PresenterCache::default();
            let mut written = crate::api::pagination::PageWriter::default();
            for row in rows {
                let mut gen = row.read();
                if reader.outside {
                    seen_from_outside(&mut gen);
                } else {
                    let viewer = crate::access::present::Viewer::Caller(Some(&ctx));
                    presenting.presenter_cached(&FileOwner::of(&gen), viewer, &mut cache).await.present_row(&mut gen).await;
                }
                written.push(&gen);
            }
            written.answer(total, page, per_page)
        }
        Err(e) => internal_error_response("Failed to list generations", &e),
    }
}

/// Take out of `gen` what whoever runs the gateway doesn't read of an organization that isn't theirs ([`Reader::outside`]).
fn seen_from_outside(gen: &mut crate::types::Generation) {
    (gen.metadata, gen.result_url) = (None, None);
    gen.error_message = gen.error_message.take().map(|error| crate::db::listed::beginning(error, crate::management::sql::MOST_OF_AN_ERROR));
}

/// Whose rows a list shows the caller. `None`, everybody's, for the master key,
/// an API key of the organization's own, and a person who holds `any`; the
/// person themselves when they hold only `own`: what they made signed in, or
/// with an API key they own; 403 when they hold neither. A key that acts for
/// a person ([`KeyContext::person`]) is shown what they are.
pub(super) fn listed_makers(key_ctx: Option<&KeyContext>, any: Permission, own: Permission) -> Result<Option<&str>, axum::response::Response> {
    let Some((person, may)) = key_ctx.and_then(KeyContext::person) else { return Ok(None) };
    if may.contains(&any) {
        Ok(None)
    } else if may.contains(&own) {
        Ok(Some(person))
    } else {
        Err(missing_permission(own.as_str()))
    }
}
