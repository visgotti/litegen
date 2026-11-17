use super::*;

/// The image handler's [`crate::proxy::cache::HitCheck`]: a cached answer is
/// served only while the generation it came from has its row and its files.
/// Once they are deleted (`DELETE /v1/generations/{id}`, retention) the
/// cache drops the answer and the vendor answers afresh. The row it read is
/// kept for the handler, which answers a hit from it.
pub(super) struct KeptGeneration {
    db: Arc<dyn crate::db::DatabaseStore>,
    row: std::sync::Mutex<Option<crate::types::Generation>>,
}

impl KeptGeneration {
    pub(super) fn new(db: Arc<dyn crate::db::DatabaseStore>) -> Self {
        Self { db, row: std::sync::Mutex::new(None) }
    }

    /// The row of the generation the check let be served, if it let one.
    pub(super) fn take_row(&self) -> Option<crate::types::Generation> {
        self.row.lock().unwrap_or_else(|p| p.into_inner()).take()
    }
}

#[async_trait::async_trait]
impl crate::proxy::cache::HitCheck for KeptGeneration {
    async fn servable(&self, answer: &ImageGenerationResponse) -> bool {
        match self.db.get_generation(&answer.id).await {
            Ok(Some(row)) if row.files_deleted_at.is_none() => {
                *self.row.lock().unwrap_or_else(|p| p.into_inner()) = Some(row);
                true
            }
            Ok(_) => false,
            // Unknown, so not served (and dropped): a miss costs a vendor
            // call, a deleted image served can't be taken back.
            Err(e) => {
                tracing::warn!(generation_id = %answer.id, error = %e, "could not read a cached answer's generation; answering afresh");
                false
            }
        }
    }
}

/// [`cache_scope`], narrowed to whoever may read a hit. A cache hit hands back
/// the earlier generation's image, bytes included, and its id, with no read
/// check of its own. So:
/// - a key gets its own scope where the app keeps files to the key that made
///   them (`signed` or `private`, `owner_scope: key`): two keys sharing an
///   entry would let one have the other's image, which the file route
///   refuses it;
/// - a person (a session or OAuth grant) without `generation:read:any`
///   (Member, Viewer) gets their own scope: they may read only their own
///   generations.
pub(super) fn cache_scope_for(ctx: &KeyContext, policy: crate::access::AccessPolicy) -> String {
    let scope = cache_scope(ctx);
    let kept_to_the_key = policy.mode != crate::access::AccessMode::Public && policy.owner_scope == crate::access::OwnerScope::Key;
    match (ctx.key_id, ctx.user.as_ref()) {
        (Some(kid), None) if kept_to_the_key => format!("{scope}/k:{kid}"),
        (_, Some(user)) if !ctx.permissions.contains(&crate::auth::permissions::Permission::GenerationReadAny) => {
            format!("{scope}/u:{}", user.user_id)
        }
        _ => scope,
    }
}

/// Cache scope for the process-global generation cache. Distinct principals must
/// never collide: prefer org+app, fall back to org, and when no tenant context
/// is resolved scope to the principal itself rather than a shared global bucket
/// — otherwise one caller could receive another's cached image for an identical
/// request. (The generation routes refuse a person with no org, and in hosted
/// mode every caller with none, so only a single-tenant key with no org could
/// come here without one: none is made today.)
fn cache_scope(ctx: &KeyContext) -> String {
    match (ctx.org_id.as_deref(), ctx.app_id.as_deref()) {
        (Some(org), Some(app)) => format!("o:{org}/a:{app}"),
        (Some(org), None) => format!("o:{org}"),
        (None, _) => {
            if let Some(kid) = ctx.key_id {
                format!("k:{kid}")
            } else if let Some(u) = ctx.user.as_ref() {
                format!("u:{}", u.user_id)
            } else {
                "master".to_string()
            }
        }
    }
}

/// Store an image response's images and record it as a `completed` generation
/// (PixelGenie L3). Inline (`b64_json`) images are written to litegen's asset
/// store, the app's own bucket when it has one; an image already returned by
/// URL (an S3 image store) is recorded by that URL. Best-effort: the caller
/// already has the images. Returns what it recorded, in order (each entry's
/// `index` is its image's in the response); nothing when no row was written.
/// With `keep` false the row is written with no assets and nothing is stored.
pub(super) async fn keep_image_result(
    state: &Arc<AppState>,
    key_ctx: Option<&crate::api::middleware::KeyContext>,
    response: &ImageGenerationResponse,
    validated: &ValidatedImage,
    cost: f64,
    end_user: Option<&str>,
    keep: bool,
) -> Vec<crate::types::GenerationAsset> {
    use base64::Engine;
    let app_id = key_ctx.and_then(|c| c.app_id.clone());
    let org_id = key_ctx.and_then(|c| c.org_id.clone());
    let target = match app_id.as_deref().filter(|_| keep) {
        Some(app) => match app_store_for_writing(&state.db, state.secrets_key, &state.router.config.aws, tenant_bucket_of(state), app).await {
            Ok(found) => Some(found.unwrap_or_else(|| (state.router.model3d_store.clone(), None))),
            // Its bucket is down and litegen's store may not stand in: the
            // caller has the images, and the row records none.
            Err(reason) => {
                tracing::warn!(generation_id = %response.id, reason = %reason, "an image result was not kept: the app's bucket can't be reached");
                None
            }
        },
        None => Some((state.router.model3d_store.clone(), None)),
    };
    let write = keep && target.is_some();
    let (store, prefix) = target.unwrap_or_else(|| (state.router.model3d_store.clone(), None));
    let mut assets: Vec<crate::types::GenerationAsset> = Vec::new();
    for (i, img) in response.data.iter().enumerate().filter(|_| write) {
        let format = crate::proxy::storage::image_format(&img.content_type);
        let asset = if let Some(b64) = img.b64_json.as_deref() {
            let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(b64) else { continue };
            let key = format!(
                "{}/{}/image_{i}.{format}",
                prefix.as_deref().unwrap_or(crate::proxy::storage::IMAGE_RESULT_PATH_PREFIX).trim_matches('/'),
                response.id
            );
            match store.put(&key, &bytes::Bytes::from(bytes.clone()), &img.content_type).await {
                Ok(url) => crate::types::GenerationAsset {
                    expires_at: None,
                    index: i as u32,
                    kind: "image".into(),
                    format: format.into(),
                    url,
                    size_bytes: Some(bytes.len() as u64),
                    sha256: Some(crate::proxy::router::sha256_hex(&bytes)),
                    width: None,
                    height: None,
                    duration_s: None,
                    fps: None,
                    has_audio: None,
                    kept: true,
                },
                Err(e) => {
                    tracing::warn!(generation_id = %response.id, error = %e, "could not keep an image result");
                    continue;
                }
            }
        } else if let Some(url) = img.url.as_deref() {
            crate::types::GenerationAsset {
                expires_at: None,
                index: i as u32,
                kind: "image".into(),
                format: format.into(),
                url: url.to_string(),
                size_bytes: None,
                sha256: None,
                width: None,
                height: None,
                duration_s: None,
                fps: None,
                has_audio: None,
                kept: true,
            }
        } else {
            continue;
        };
        assets.push(asset);
    }
    let key_id = key_ctx.and_then(|c| c.key_id);
    if let Err(e) = state.db.insert_generation(
        &response.id, key_id.as_ref(), &response.model, &response.provider, "image", None, cost,
        org_id.as_deref(), app_id.as_deref(),
    ).await {
        tracing::warn!(generation_id = %response.id, error = %e, "could not record the image result");
        // An app (or org) deleted while the image was kept: Postgres refuses
        // the row, and what was kept is recorded for deletion.
        crate::proxy::tenant_files::record_files_of_a_vanished_generation(
            &*state.db, &response.id, org_id.as_deref(), app_id.as_deref(), None, Some(&serde_json::json!({ "assets": assets })),
        )
        .await;
        return Vec::new();
    }
    let request = request_record(&validated.request.base, None, &validated.ctx);
    let mut metadata = serde_json::json!({ "assets": assets, "request": request, "end_user": end_user });
    if !keep {
        metadata["keep_outputs"] = false.into();
    }
    if let Err(e) = state.db.update_generation_if_active(
        &response.id, "completed", 100, assets.first().map(|a| a.url.as_str()), None, Some(chrono::Utc::now()),
        Some(&metadata),
    ).await {
        tracing::warn!(generation_id = %response.id, error = %e, "could not complete the image result's row");
    }
    assets
}

#[cfg(test)]
mod cache_scope_tests {
    use super::*;
    use crate::api::middleware::UserContext;
    use crate::types::Role;

    fn ctx(key_id: Option<uuid::Uuid>, user: Option<&str>, org: Option<&str>, app: Option<&str>) -> KeyContext {
        KeyContext {
            key_id,
            scopes: vec![],
            rpm_limit: None,
            quota_remaining: None,
            webhook_url: None,
            user: user.map(|u| UserContext { user_id: u.to_string(), email: "e@example.com".into(), role: Role::Member }),
            permissions: vec![],
            session_id: None,
            org_id: org.map(String::from),
            app_id: app.map(String::from),
            oauth_grant_id: None,
        }
    }

    /// Security fix 5 (2026-11-05, and its review). A cache hit hands back an
    /// earlier generation's image with no read check, so a caller who couldn't
    /// read that generation must not share its bucket:
    /// - a key, where the app keeps files to the key that made them;
    /// - a session or OAuth grant holding only `generation:read:own`.
    #[test]
    fn cache_scope_for_follows_who_may_read_the_hit() {
        use crate::access::{AccessMode, AccessPolicy, OwnerScope, SignedLinks};
        use crate::auth::permissions::Permission;
        let policy = |mode, owner_scope| AccessPolicy {
            mode,
            owner_scope,
            ttl: std::time::Duration::from_secs(3600),
            keep_outputs: true,
            retention_days: 0,
            signed_links: SignedLinks::default(),
        };
        let kid = uuid::Uuid::new_v4();
        let key = ctx(Some(kid), None, Some("orgA"), Some("app1"));
        let app_scope = cache_scope(&key);
        let with_perms = |perms: Vec<Permission>| KeyContext { permissions: perms, ..ctx(None, Some("u1"), Some("orgA"), Some("app1")) };
        let member = with_perms(vec![Permission::GenerationCreate, Permission::GenerationReadOwn]);
        let admin = with_perms(vec![Permission::GenerationCreate, Permission::GenerationReadAny]);

        for mode in [AccessMode::Signed, AccessMode::Private] {
            assert_eq!(cache_scope_for(&key, policy(mode, OwnerScope::Key)), format!("{app_scope}/k:{kid}"), "{mode:?}");
            assert_eq!(cache_scope_for(&key, policy(mode, OwnerScope::App)), app_scope, "{mode:?}: app scope shares");
        }
        assert_eq!(cache_scope_for(&key, policy(AccessMode::Public, OwnerScope::Key)), app_scope, "public shares");
        for mode in [AccessMode::Public, AccessMode::Signed, AccessMode::Private] {
            let p = policy(mode, OwnerScope::Key);
            assert_eq!(cache_scope_for(&member, p), format!("{}/u:u1", cache_scope(&member)), "{mode:?}: read:own reads only its own");
            assert_eq!(cache_scope_for(&admin, p), cache_scope(&admin), "{mode:?}: read:any may read any hit");
        }
    }

    #[test]
    fn distinct_principals_never_share_a_bucket() {
        let kid = uuid::Uuid::new_v4();
        let scopes = [
            cache_scope(&ctx(None, Some("u1"), Some("orgA"), Some("app1"))),
            cache_scope(&ctx(None, Some("u1"), Some("orgA"), None)),       // org-scoped ≠ app-scoped
            cache_scope(&ctx(None, Some("u2"), Some("orgB"), Some("app1"))), // different org
            cache_scope(&ctx(Some(kid), None, None, None)),                // bearer key, no tenant
            cache_scope(&ctx(None, Some("u3"), None, None)),               // session, no org
            cache_scope(&ctx(None, None, None, None)),                     // master key
        ];
        let unique: std::collections::HashSet<_> = scopes.iter().collect();
        assert_eq!(unique.len(), scopes.len(), "cache scopes collided: {scopes:?}");
    }

    #[test]
    fn same_tenant_is_stable_and_distinct_from_global() {
        // Two members of the same org+app share a bucket (cache hits per tenant)...
        assert_eq!(
            cache_scope(&ctx(None, Some("u1"), Some("orgA"), Some("app1"))),
            cache_scope(&ctx(None, Some("u2"), Some("orgA"), Some("app1"))),
        );
        // ...but a real tenant never collides with the master/global bucket.
        assert_ne!(
            cache_scope(&ctx(None, Some("u1"), Some("orgA"), None)),
            cache_scope(&ctx(None, None, None, None)),
        );
    }
}

#[cfg(test)]
mod cache_row_window_tests {
    //! A fresh answer becomes a hit only with its generation's row behind it
    //! (review 2026-11-15 round 3, finding 4). A hit is served only while its
    //! generation's row exists, so an answer cached before its row was
    //! written got dropped by an identical request arriving in between, and
    //! that request paid the vendor again.
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt;

    /// The whole app over an in-memory database, with the mock vendor and the
    /// image cache on.
    async fn caching_app() -> (axum::Router, Arc<AppState>) {
        let db = Arc::new(crate::db::sqlite::SqliteDatabase::connect("sqlite::memory:").await.unwrap());
        let registry = Arc::new(crate::proxy::registry::ProviderRegistry::new());
        let mut mock = crate::providers::image::mock::MockProvider::new();
        crate::providers::ImageProvider::configure(&mut mock, Default::default());
        registry.register_mock_image(Arc::new(mock)).await;
        let mut config = crate::config::AppConfig::default();
        config.cache.enabled = true;
        let router = Arc::new(crate::proxy::router::ProxyRouter::new(
            registry,
            Arc::new(crate::proxy::cache::GenerationCache::new(&config.cache)),
            Arc::new(config),
            Arc::new(crate::proxy::storage::LocalStore),
        ));
        struct NoTemp;
        #[async_trait::async_trait]
        impl crate::proxy::materializer::TempStorage for NoTemp {
            async fn put(&self, k: &str, _b: bytes::Bytes, _c: &str) -> Result<String, crate::proxy::materializer::MaterializeError> {
                Ok(format!("local://{k}"))
            }
            async fn delete(&self, _k: &str) -> Result<(), crate::proxy::materializer::MaterializeError> {
                Ok(())
            }
        }
        let mut models = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        models.pop();
        models.push("models");
        let state = Arc::new(AppState {
            router,
            db,
            master_key: None,
            registry: Arc::new(crate::capabilities::CapabilityRegistry::from_dir(&models).unwrap()),
            materializer: Arc::new(crate::proxy::materializer::Materializer::new(Arc::new(NoTemp), reqwest::Client::new())),
            rate_limiter: Arc::new(crate::api::middleware::rate_limit::RateLimiter::new()),
            in_flight: Arc::new(crate::api::middleware::backpressure::InFlightLimit::new(8)),
            oauth: crate::auth::oauth::OAuthConfig::default(),
            mode: crate::config::Mode::SingleTenant,
            secrets_key: None,
            dev: crate::config::DevFlags::default(),
            allow_password: true,
        });
        (crate::api::create_router(state.clone()), state)
    }

    /// One `mock/image-gen` image for "a crane": its `X-Litegen-Cache` and id.
    async fn ask(app: &axum::Router) -> (String, String) {
        let body = serde_json::json!({ "model": "mock/image-gen", "prompt": "a crane" });
        let req = Request::post("/v1/images/generations").header("content-type", "application/json").body(Body::from(body.to_string())).unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let cache = resp.headers().get("x-litegen-cache").map(|v| v.to_str().unwrap().to_string()).unwrap_or_default();
        let bytes = axum::body::to_bytes(resp.into_body(), 1 << 24).await.unwrap();
        let answer: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        (cache, answer["id"].as_str().unwrap_or_default().to_string())
    }

    /// The first request's answer is held right where it enters the cache.
    /// An identical request then is a hit on it: the answer entered with its
    /// row behind it, so it isn't dropped as a deleted generation's, and the
    /// vendor isn't paid again. A later request still hits the same answer.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_identical_request_as_an_answer_enters_the_cache_is_a_hit_on_it() {
        let (app, state) = caching_app().await;
        let pause = state.router.cache.pause_next_put();
        let first = tokio::spawn({
            let app = app.clone();
            async move { ask(&app).await }
        });
        tokio::time::timeout(std::time::Duration::from_secs(10), pause.reached.notified()).await.expect("the first answer reached the cache");

        let (cache, second) = ask(&app).await;
        pause.resume.notify_one();
        let (first_cache, first) = first.await.unwrap();
        assert_eq!(first_cache, "miss");
        assert_eq!((cache.as_str(), second.as_str()), ("hit", first.as_str()), "the second request is served the first one's answer");
        let (cache, third) = ask(&app).await;
        assert_eq!((cache.as_str(), third.as_str()), ("hit", first.as_str()), "and the entry is still there");
    }
}
