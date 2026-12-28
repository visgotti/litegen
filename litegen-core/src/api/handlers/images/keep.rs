use super::*;
use crate::db::{until_it_stands, SoFar};
use std::time::Duration;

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
/// - a person without `generation:read:any` (Member, Viewer) gets their own
///   scope, and so does a key that acts for them: they may read only their own
///   generations.
pub(super) fn cache_scope_for(ctx: &KeyContext, policy: crate::access::AccessPolicy) -> String {
    let scope = cache_scope(ctx);
    let kept_to_the_key = policy.mode != crate::access::AccessMode::Public && policy.owner_scope == crate::access::OwnerScope::Key;
    match (ctx.key_id, ctx.person()) {
        (Some(kid), _) if kept_to_the_key => format!("{scope}/k:{kid}"),
        (_, Some((person, may))) if !may.contains(&crate::auth::permissions::Permission::GenerationReadAny) => format!("{scope}/u:{person}"),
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

/// The store that a request's images are kept in, and the prefix they have there. `None` where nothing is kept, and an error where
/// the app's own bucket can't be used.
pub(super) type Home = Result<Option<(Arc<dyn crate::store::ImageStorage>, Option<String>)>, String>;

/// The [`Home`] of what is made for `app_id`: its own bucket when it has one, else litegen's store.
pub(super) async fn home_of(state: &AppState, app_id: Option<&str>) -> Home {
    let own = match app_id {
        Some(app) => app_store_for_writing(&state.db, state.secrets_key, &state.router.config.aws, tenant_bucket_of(state), app).await?,
        None => None,
    };
    Ok(Some(own.unwrap_or_else(|| state.router.image_home())))
}

/// What was kept of an answer's images.
pub(super) struct KeptImages {
    /// Their files, in order (each one's `index` is its image's in the answer); none when no row can ever be written.
    pub(super) files: Vec<crate::types::GenerationAsset>,
    /// Whether their generation has its row. If not, it has one as soon as that can be written.
    pub(super) recorded: bool,
}

/// Keep a fresh answer's `images` and record it as a `completed` generation
/// (PixelGenie L3), and put in `response` what its caller sees of each
/// ([`show`]). They go `home`: to the app's own bucket when it has one, else to
/// litegen's store. An image that can't be kept is given inline. With no
/// `home` the row is written with no assets and nothing is stored.
///
/// The row is tried until it stands ([`until_it_stands`]), and the answer waits
/// for the first try alone. Its files stay meanwhile, since it may stand
/// already. Only when it can't be written (its app or org was deleted) do they
/// go.
#[allow(clippy::too_many_arguments)]
pub(super) async fn keep_image_result(
    state: &Arc<AppState>,
    key_ctx: Option<&crate::api::middleware::KeyContext>,
    response: &mut ImageGenerationResponse,
    images: Vec<bytes::Bytes>,
    validated: &ValidatedImage,
    cost: f64,
    attributed: &crate::management::types::Attribution,
    home: Home,
) -> KeptImages {
    let keep = !matches!(home, Ok(None));
    // What couldn't be told before the vendor was called may be by now.
    let home = match home {
        Err(_) => home_of(state, key_ctx.and_then(|c| c.app_id.as_deref())).await,
        known => known,
    };
    // Its bucket is down and litegen's store may not stand in: the caller gets
    // the images, and the row records none.
    let home = home.unwrap_or_else(|reason| {
        tracing::warn!(generation_id = %response.id, reason = %reason, "an image result was not kept: the app's bucket can't be reached");
        None
    });
    let mut files = match &home {
        Some((store, prefix)) => {
            let names = state.router.file_names(&response.id, crate::store::IMAGE_PATH_PREFIX, prefix.as_deref());
            keep_images(&**store, &names, response, &images).await
        }
        None => Vec::new(),
    };
    let request = request_record(&validated.request.base, None, &validated.ctx);
    let mut metadata = serde_json::json!({ "assets": files, "request": request, "end_user": attributed.end_user });
    if !keep {
        metadata["keep_outputs"] = false.into();
    }
    if let Some((store, _)) = &home {
        crate::store::record_places(&mut metadata, &**store);
    }
    let by_url = home.as_ref().is_some_and(|(store, _)| store.answers_by_url());
    let (told, so_far) = tokio::sync::oneshot::channel();
    let writing = crate::shutdown::spawn_tracked({
        let (state, key_ctx, attributed) = (state.clone(), key_ctx.cloned(), attributed.clone());
        let (id, model, provider) = (response.id.clone(), response.model.clone(), response.provider.clone());
        let (metadata, urls) = (crate::db::merge_metadata(None, &metadata), files.iter().map(|file| file.url.clone()).collect::<Vec<_>>());
        async move {
            let app_id = key_ctx.as_ref().and_then(|c| c.app_id.as_deref());
            // `completed` from the start, in one statement: a row that said `pending`
            // first, and lost its second write, would be reaped two hours on, and the
            // image its caller has refunded.
            let made = crate::db::NewJob {
                id: &id,
                attributed: &attributed,
                model: &model,
                provider: &provider,
                media_type: "image",
                provider_job_id: None,
                cost_usd: cost,
                org_id: key_ctx.as_ref().and_then(|c| c.org_id.as_deref()),
                app_id,
                metadata: &metadata,
                start: crate::db::JobStart::Completed { result_url: urls.first().map(String::as_str) },
            };
            let mut late = false;
            let tell = |so_far| {
                late = so_far == SoFar::NotYet;
                _ = told.send(so_far);
            };
            let not_yet = |e: &sqlx::Error| tracing::warn!(generation_id = %id, error = %e, "an image result can't be recorded just now; it is tried again until it is");
            match until_it_stands(Duration::ZERO, tell, not_yet, || state.db.record_job(&made)).await {
                // Its app or org may have been deleted since the request looked.
                Ok(()) if late => _ = crate::proxy::tenant_files::forget_a_request_of_a_vanished_tenant(&*state.db, key_ctx.as_ref(), &id, Some(&id), &urls).await,
                Ok(()) => {}
                // With no row, nothing names what was kept.
                Err(e) => {
                    tracing::warn!(generation_id = %id, error = %e, "could not record the image result; what was kept of it goes");
                    if let Some((store, _)) = home {
                        crate::proxy::tenant_files::delete_unnamed(&*state.db, store, app_id, &id, &urls).await;
                    }
                }
            }
        }
    });
    let so_far = so_far.await.unwrap_or(SoFar::Never);
    if so_far == SoFar::Never {
        _ = writing.await;
        files.clear();
    }
    let recorded = so_far == SoFar::Stands;
    show(&mut response.data, &images, &files, Shown { by_url, recorded, asked: &validated.request.response_format });
    KeptImages { files, recorded }
}

/// `images`, those of `response`, in `store`: what was kept of them. The store
/// may be anybody's bucket, and they are in memory while it takes them, so they
/// have the time together that one file as large has to come.
async fn keep_images(
    store: &dyn crate::store::ImageStorage,
    names: &crate::store::FileNames,
    response: &ImageGenerationResponse,
    images: &[bytes::Bytes],
) -> Vec<crate::types::GenerationAsset> {
    let by = tokio::time::Instant::now() + crate::util::ssrf::time_for(images.iter().map(|image| image.len() as u64).sum());
    let mut kept = Vec::with_capacity(images.len());
    for (i, (image, shown)) in images.iter().zip(&response.data).enumerate() {
        let keeping = crate::store::keep_image(store, names, i, image, &shown.content_type);
        match tokio::time::timeout_at(by, keeping).await {
            Ok(Ok(asset)) => kept.push(asset),
            Ok(Err(e)) => tracing::warn!(generation_id = %response.id, error = %e, "could not keep an image result"),
            Err(_) => {
                tracing::warn!(generation_id = %response.id, kept = kept.len(), of = images.len(), "an image result was not kept: its store took too long over it");
                break;
            }
        }
    }
    kept
}

/// How an answer has its images.
struct Shown<'a> {
    /// The store answers by URL.
    by_url: bool,
    /// Their generation has its row, without which their URLs lead nowhere.
    recorded: bool,
    /// The `response_format` that was asked for.
    asked: &'a str,
}

/// What the caller sees of each image: the URL of its file, from a store that
/// answers by it or when they asked for one; and the image itself, inline, from
/// any other store, when they asked for it, when it was not kept, and while its
/// URL doesn't work yet.
fn show(data: &mut [crate::types::ImageResult], images: &[bytes::Bytes], kept: &[crate::types::GenerationAsset], how: Shown<'_>) {
    let Shown { by_url, recorded, asked } = how;
    for (i, (shown, image)) in data.iter_mut().zip(images).enumerate() {
        let file = kept.iter().find(|a| a.index as usize == i);
        shown.url = file.filter(|_| by_url || asked == "url").map(|a| a.url.clone());
        let inline = file.is_none() || !by_url || asked == "b64_json" || !recorded;
        shown.b64_json = inline.then(|| crate::util::content::encode_base64(image));
    }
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
            owner: None,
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
            retention_days: None,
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
        ));
        let state = Arc::new(AppState {
            router,
            db,
            master_key: None,
            registry: Arc::new(crate::capabilities::CapabilityRegistry::shipped()),
            materializer: Arc::new(crate::proxy::materializer::Materializer::new()),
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

#[cfg(test)]
mod tests {
    use super::*;

    /// An app's bucket may be anybody's, and as slow as they like: it had an hour
    /// for each image, in which the request kept its place or its memory. The
    /// images have the time together that a file as large has to come, and what
    /// isn't there by then goes to the caller as it is.
    #[tokio::test(start_paused = true)]
    async fn a_bucket_that_takes_its_images_too_slowly_goes_without() {
        /// Takes one file at once, and is never done with another.
        #[derive(Default)]
        struct TakesOne(std::sync::atomic::AtomicBool);
        #[async_trait::async_trait]
        impl crate::store::ImageStorage for TakesOne {
            async fn put(&self, key: &str, _: &bytes::Bytes, _: &str) -> Result<String, crate::store::ImageStoreError> {
                if self.0.swap(true, std::sync::atomic::Ordering::SeqCst) {
                    std::future::pending::<()>().await;
                }
                Ok(format!("slow://{key}"))
            }
            async fn delete(&self, _: &str) -> Result<(), crate::store::ImageStoreError> {
                Ok(())
            }
        }
        let shown = |index: u32| serde_json::json!({ "content_type": "image/png", "index": index });
        let response: ImageGenerationResponse =
            serde_json::from_value(serde_json::json!({ "id": "gen", "created": 0, "model": "m", "provider": "p", "data": [shown(0), shown(1), shown(2)] })).unwrap();
        let images = [bytes::Bytes::from(vec![7u8; 4 << 20]), bytes::Bytes::from(vec![8u8; 4 << 20]), bytes::Bytes::from(vec![9u8; 4 << 20])];
        let began = tokio::time::Instant::now();
        let store = TakesOne::default();
        let names = crate::store::FileNames::tagged_t("litegen/images/gen");
        let keeping = keep_images(&store, &names, &response, &images);
        let kept = tokio::time::timeout(std::time::Duration::from_secs(4000), keeping).await.expect("it is given up");
        assert_eq!(kept.iter().map(|asset| asset.index).collect::<Vec<_>>(), [0]);
        assert_eq!(began.elapsed().as_secs(), 30 + 12, "for all of them, half a minute and a second a MiB");
    }

    /// Timing, run alone: the image a vendor made is encoded for its
    /// answer off the async workers: a task queued behind it waited as long as
    /// that took.
    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn answering_with_a_large_image_leaves_the_runtime_free() {
        // As large as it takes for a stall to show on this machine.
        let encoding = |mib: usize| {
            let image = bytes::Bytes::from(vec![7u8; mib * 1024 * 1024]);
            let started = std::time::Instant::now();
            let encoded = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &image).len();
            (started.elapsed(), encoded, image)
        };
        let (alone, encoded, image) =
            [24, 48, 96, 192].into_iter().map(encoding).find(|(took, ..)| took.as_millis() >= 200).expect("one of them takes 200 ms to encode");

        let shown: crate::types::ImageResult = serde_json::from_value(serde_json::json!({ "content_type": "image/png", "index": 0 })).unwrap();
        let answering = async move {
            let mut data = [shown];
            show(&mut data, &[image], &[], Shown { by_url: false, recorded: true, asked: "url" });
            data
        };
        let ([shown], stall) = crate::util::blocking::longest_stall_while(answering).await;
        assert_eq!((shown.url, shown.b64_json.map(|b64| b64.len())), (None, Some(encoded)), "not kept anywhere, so inline");
        assert!(stall < alone / 4, "the runtime stalled {stall:?} while encoding it (that alone takes {alone:?})");
    }
}
