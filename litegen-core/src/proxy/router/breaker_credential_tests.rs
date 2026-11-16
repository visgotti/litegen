use super::*;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// E9: a 401 or 403 counts toward a deployment's breaker only when the
/// call used the platform's own credential. A tenant's own revoked key
/// must not cut the provider off for every tenant.
#[tokio::test]
async fn a_tenants_refused_key_does_not_open_the_breaker_for_everyone() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/fal-ai/flux/dev"))
        .respond_with(ResponseTemplate::new(401).set_body_json(serde_json::json!({ "detail": "Invalid key" })))
        .mount(&server)
        .await;
    let mut config = crate::config::AppConfig::default();
    config.providers.insert(
        "fal".into(),
        serde_json::from_value(serde_json::json!({ "api_key": "operator-key", "api_base": server.uri() })).unwrap(),
    );
    config.model_routes = vec![crate::config::ModelRouteConfig {
        model: "fal/flux-dev".into(),
        deployments: vec![crate::config::DeploymentConfig { provider: "fal".into(), weight: 1, max_retries: 0, timeout_seconds: 30, rpm_limit: 0 }],
        strategy: Some("fallback".into()),
        cache: None,
    }];
    config.circuit_breaker = crate::config::CircuitBreakerConfig { threshold: 1, open_for_seconds: 60 };
    let registry = Arc::new(crate::proxy::registry::ProviderRegistry::new());
    registry.init_from_config(&config).await;
    let router = ProxyRouter::new(
        registry,
        Arc::new(crate::proxy::cache::GenerationCache::new(&crate::config::CacheGlobalConfig::default())),
        Arc::new(config),
        Arc::new(crate::proxy::storage::LocalStore),
    );
    let mut models = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    models.pop();
    models.push("models");
    let schema = crate::capabilities::CapabilityRegistry::from_dir(&models).unwrap().get("fal/flux-dev").unwrap().clone();
    let base = crate::types::BaseGenerationRequest {
        prompt: "a lighthouse".into(),
        model: "fal/flux-dev".into(),
        n: 1,
        negative_prompt: None,
        seed: None,
        reference_images: vec![],
        strict: true,
        extra: None,
        metadata: None,
    };
    let extras = ImageExtras {
        vendor_job: Default::default(),
        size: None,
        resolution: None,
        aspect_ratio: None,
        quality: None,
        style: None,
        steps: None,
        guidance_scale: None,
        strength: None,
        response_format: "url".to_string(),
        edit: None,
        views: Vec::new(),
        extra: None,
        output_format: None,
        background: None,
        expand: None,
        layout: None,
        mask_prompt: None,
        preserve_unmasked: None,
        feather_px: None,
        palette: None,
        directions: None,
    };
    let materialized = MaterializedRequest { refs: vec![], cleanup: crate::proxy::materializer::Cleanup::empty() };
    let tenants_key = ProviderCredentials { api_key: Some("a-tenants-revoked-key".into()), ..Default::default() };

    let refused = router.generate_image(&schema, &base, &extras, &materialized, OrgCredentials::of("fal", Some(tenants_key)), None, None).await;
    assert!(refused.is_err(), "the vendor refused the tenant's key");
    assert!(!router.circuit_breaker.is_open("fal").await, "one tenant's revoked key opened the breaker for every tenant");

    let refused = router.generate_image(&schema, &base, &extras, &materialized, OrgCredentials::default(), None, None).await;
    assert!(refused.is_err(), "the vendor refused the platform's key");
    assert!(router.circuit_breaker.is_open("fal").await, "a refused platform key counts toward the breaker");
}

/// A router whose route for `model` tries `deployments` in order, once
/// each, over the providers `providers` (name, config) registered as the
/// platform's, with a breaker that opens after `threshold` failures.
async fn routed(model: &str, deployments: &[&str], providers: &[(&str, serde_json::Value)], threshold: u32) -> ProxyRouter {
    routed_with("fallback", model, deployments, providers, threshold).await
}

/// [`routed`], with the route's `strategy` (`fallback`,
/// `weighted_round_robin`, `lowest_cost` or `lowest_latency`).
async fn routed_with(strategy: &str, model: &str, deployments: &[&str], providers: &[(&str, serde_json::Value)], threshold: u32) -> ProxyRouter {
    let mut config = crate::config::AppConfig::default();
    for (name, cfg) in providers {
        config.providers.insert(name.to_string(), serde_json::from_value(cfg.clone()).unwrap());
    }
    config.model_routes = vec![crate::config::ModelRouteConfig {
        model: model.into(),
        deployments: deployments
            .iter()
            .map(|p| crate::config::DeploymentConfig { provider: p.to_string(), weight: 1, max_retries: 0, timeout_seconds: 30, rpm_limit: 0 })
            .collect(),
        strategy: Some(strategy.into()),
        cache: None,
    }];
    config.circuit_breaker = crate::config::CircuitBreakerConfig { threshold, open_for_seconds: 60 };
    let registry = Arc::new(crate::proxy::registry::ProviderRegistry::new());
    registry.init_from_config(&config).await;
    ProxyRouter::new(
        registry,
        Arc::new(crate::proxy::cache::GenerationCache::new(&crate::config::CacheGlobalConfig::default())),
        Arc::new(config),
        Arc::new(crate::proxy::storage::LocalStore),
    )
}

/// round 3: the adapters' own refusals are asked before anything is
/// quoted or reserved (`video_preflight`). Without a route the model's
/// own adapter answers; with one, a request is refused only when every
/// deployment's adapter would refuse it, in the first one's words, since
/// a route sends a refused request on to its next deployment.
#[tokio::test]
async fn a_video_preflight_refuses_only_what_every_adapter_it_may_reach_refuses() {
    let mut models = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    models.pop();
    models.push("models");
    let id = "tokenhub/kling-video-v2.6";
    let schema = crate::capabilities::CapabilityRegistry::from_dir(&models).unwrap().get(id).unwrap().clone();
    let base: BaseGenerationRequest = serde_json::from_value(serde_json::json!({ "prompt": "a lighthouse", "model": id })).unwrap();
    // "audio=native 时仅支持 1080p": native audio at the row's default 720p.
    let extras = VideoExtras {
        duration_seconds: 5.0, aspect_ratio: None, resolution: None, fps: None, extra: None,
        camera: None, audio: Some(true), r#loop: None,
        source: None, direction: None, time_range: None, replace: None,
    };
    let tokenhub = || ("tokenhub", serde_json::json!({ "api_key": "k" }));
    let words = "tokenhub/kling-video-v2.6: native audio needs resolution 1080p, and no last frame";
    let direct = routed("other/model", &["mock"], &[tokenhub(), ("mock", serde_json::json!({ "api_key": "k" }))], 5).await;
    let refused = direct.video_preflight(&schema, &base, &extras, &[]).await;
    assert!(matches!(&refused, Err(ProviderError::InvalidRequest(m)) if m == words), "direct: {refused:?}");
    let only = routed(id, &["tokenhub"], &[tokenhub()], 5).await;
    let refused = only.video_preflight(&schema, &base, &extras, &[]).await;
    assert!(matches!(&refused, Err(ProviderError::InvalidRequest(m)) if m == words), "a route over TokenHub alone: {refused:?}");
    let either = routed(id, &["tokenhub", "mock"], &[tokenhub(), ("mock", serde_json::json!({ "api_key": "k" }))], 5).await;
    let passed = either.video_preflight(&schema, &base, &extras, &[]).await;
    assert!(passed.is_ok(), "a route that may send it to an adapter without the rule: {passed:?}");
    let at_1080p = VideoExtras { resolution: Some("1080p".into()), ..extras };
    assert!(direct.video_preflight(&schema, &base, &at_1080p, &[]).await.is_ok(), "native audio at 1080p");
}

/// round 3: an image request's adapter refusals (`image_preflight`) are
/// asked as a video request's are: the model's own adapter, or every
/// deployment's on a model route, refused only when all would refuse.
#[tokio::test]
async fn an_image_preflight_refuses_only_what_every_adapter_it_may_reach_refuses() {
    let mut models = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    models.pop();
    models.push("models");
    let id = "tokenhub/seedream-image-v5.0-pro";
    let schema = crate::capabilities::CapabilityRegistry::from_dir(&models).unwrap().get(id).unwrap().clone();
    let base: BaseGenerationRequest = serde_json::from_value(serde_json::json!({ "prompt": "a lighthouse", "model": id })).unwrap();
    // "方式 1 … 分辨率档位 … 方式 2 … 宽高像素值 … 不可混用": a tier and a size.
    let extras = ImageExtras {
        vendor_job: Default::default(),
        size: Some("2048x2048".into()), resolution: Some("2K".into()), aspect_ratio: None, quality: None, style: None,
        steps: None, guidance_scale: None, strength: None, response_format: "url".to_string(),
        edit: None, views: Vec::new(), extra: None, output_format: None, background: None,
        expand: None, layout: None, mask_prompt: None, preserve_unmasked: None, feather_px: None,
        palette: None, directions: None,
    };
    let tokenhub = || ("tokenhub", serde_json::json!({ "api_key": "k" }));
    let words = "tokenhub: Seedream takes a resolution tier or an exact size, not both (\"不可混用\")";
    let direct = routed("other/model", &["mock"], &[tokenhub(), ("mock", serde_json::json!({ "api_key": "k" }))], 5).await;
    let refused = direct.image_preflight(&schema, &base, &extras, &[]).await;
    assert!(matches!(&refused, Err(ProviderError::InvalidRequest(m)) if m == words), "direct: {refused:?}");
    let only = routed(id, &["tokenhub"], &[tokenhub()], 5).await;
    let refused = only.image_preflight(&schema, &base, &extras, &[]).await;
    assert!(matches!(&refused, Err(ProviderError::InvalidRequest(m)) if m == words), "a route over TokenHub alone: {refused:?}");
    let either = routed(id, &["tokenhub", "mock"], &[tokenhub(), ("mock", serde_json::json!({ "api_key": "k" }))], 5).await;
    let passed = either.image_preflight(&schema, &base, &extras, &[]).await;
    assert!(passed.is_ok(), "a route that may send it to an adapter without the rule: {passed:?}");
    let size_alone = ImageExtras { resolution: None, ..extras };
    assert!(direct.image_preflight(&schema, &base, &size_alone, &[]).await.is_ok(), "an exact size alone");
}

/// One `fal/flux-dev` image through `router` on `creds`.
async fn flux_dev(router: &ProxyRouter, creds: OrgCredentials) -> Result<ImageGenerationResponse, ProxyError> {
    let mut models = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    models.pop();
    models.push("models");
    let schema = crate::capabilities::CapabilityRegistry::from_dir(&models).unwrap().get("fal/flux-dev").unwrap().clone();
    let base: BaseGenerationRequest = serde_json::from_value(serde_json::json!({ "prompt": "a lighthouse", "model": "fal/flux-dev" })).unwrap();
    let extras = ImageExtras {
        vendor_job: Default::default(),
        size: None, resolution: None, aspect_ratio: None, quality: None, style: None, steps: None,
        guidance_scale: None, strength: None, response_format: "b64_json".to_string(),
        edit: None, views: Vec::new(), extra: None, output_format: None, background: None,
        expand: None, layout: None, mask_prompt: None, preserve_unmasked: None, feather_px: None,
        palette: None, directions: None,
    };
    let materialized = MaterializedRequest { refs: vec![], cleanup: crate::proxy::materializer::Cleanup::empty() };
    router.generate_image(&schema, &base, &extras, &materialized, creds, None, None).await
}

/// The `Authorization` each request to `server` carried, in order.
async fn authorizations(server: &MockServer) -> Vec<String> {
    server
        .received_requests()
        .await
        .unwrap_or_default()
        .iter()
        .map(|r| r.headers.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("").to_string())
        .collect()
}

fn key(k: &str) -> ProviderCredentials {
    ProviderCredentials { api_key: Some(k.into()), ..Default::default() }
}

/// BYO-ROUTE (code review 2026-11-11, security): a route's deployment
/// gets the org's credential for its own provider only. The credential
/// resolved for the model's provider (fal here) went to every
/// deployment, so a route that sends a fal model to OpenAI sent the
/// org's fal key to OpenAI.
#[tokio::test]
async fn a_routes_deployment_gets_only_its_own_providers_org_key() {
    let openai = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/images/generations"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({ "created": 1, "data": [{ "b64_json": "aW1n" }] })))
        .mount(&openai)
        .await;
    let platform = serde_json::json!({ "api_key": "platform-openai-key", "api_base": format!("{}/v1", openai.uri()) });
    let router = routed("fal/flux-dev", &["openai"], &[("openai", platform)], 5).await;
    // The org stored a fal key only: the OpenAI deployment runs on the
    // platform's OpenAI key, as a direct OpenAI request would.
    let r = flux_dev(&router, OrgCredentials::of("fal", Some(key("org-fal-key")))).await;
    assert!(r.is_ok(), "{:?}", r.err());
    // With an OpenAI key of its own stored too, on that one.
    let mut both = OrgCredentials::of("fal", Some(key("org-fal-key")));
    both.insert("openai", key("org-openai-key"));
    let r = flux_dev(&router, both).await;
    assert!(r.is_ok(), "{:?}", r.err());
    let sent = authorizations(&openai).await;
    assert!(!sent.iter().any(|a| a.contains("org-fal-key")), "the org's fal key reached the route's OpenAI deployment: {sent:?}");
    assert_eq!(sent, ["Bearer platform-openai-key", "Bearer org-openai-key"]);
}

/// Registry review #8: BYO-ROUTE holds whatever the route's strategy.
/// Each strategy orders the deployments its own way (`lowest_cost` quotes
/// each through `app_creds.get(&d.provider)`) and then dispatches; every
/// one hands a deployment only the org's key for its own provider. The
/// fallback strategy is the test above.
#[tokio::test]
async fn every_route_strategy_gives_an_image_deployment_only_its_own_providers_org_key() {
    for strategy in ["weighted_round_robin", "lowest_cost", "lowest_latency"] {
        let openai = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/images/generations"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({ "created": 1, "data": [{ "b64_json": "aW1n" }] })))
            .mount(&openai)
            .await;
        let platform = serde_json::json!({ "api_key": "platform-openai-key", "api_base": format!("{}/v1", openai.uri()) });
        let router = routed_with(strategy, "fal/flux-dev", &["openai"], &[("openai", platform)], 5).await;
        let r = flux_dev(&router, OrgCredentials::of("fal", Some(key("org-fal-key")))).await;
        assert!(r.is_ok(), "{strategy}: {:?}", r.err());
        let mut both = OrgCredentials::of("fal", Some(key("org-fal-key")));
        both.insert("openai", key("org-openai-key"));
        let r = flux_dev(&router, both).await;
        assert!(r.is_ok(), "{strategy}: {:?}", r.err());
        assert_eq!(authorizations(&openai).await, ["Bearer platform-openai-key", "Bearer org-openai-key"], "{strategy}");
    }
}

/// One `luma/ray-2` video through `router` on `creds`.
async fn ray_2(router: &ProxyRouter, creds: OrgCredentials) -> Result<VideoGenerationResponse, ProxyError> {
    let mut models = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    models.pop();
    models.push("models");
    let schema = crate::capabilities::CapabilityRegistry::from_dir(&models).unwrap().get("luma/ray-2").unwrap().clone();
    let base: BaseGenerationRequest = serde_json::from_value(serde_json::json!({ "prompt": "a lighthouse", "model": "luma/ray-2" })).unwrap();
    let extras = crate::providers::VideoExtras {
        duration_seconds: 5.0,
        aspect_ratio: None,
        resolution: None,
        fps: None,
        extra: None,
        camera: None, audio: None, r#loop: None,
        source: None, direction: None, time_range: None, replace: None,
    };
    let materialized = MaterializedRequest { refs: vec![], cleanup: crate::proxy::materializer::Cleanup::empty() };
    router.generate_video(&schema, &base, &extras, &materialized, creds).await
}

/// Registry review #8: the video twin of
/// `a_routes_deployment_gets_only_its_own_providers_org_key`, for every
/// strategy (`fallback_video`, and the `lowest_cost` quotes). A route
/// sends `luma/ray-2` to an OpenAI (Sora) deployment: the org's Luma key
/// never reaches OpenAI; the deployment runs on the org's OpenAI key when
/// it stored one, else on the platform's, as a direct request would.
#[tokio::test]
async fn a_video_routes_deployment_gets_only_its_own_providers_org_key() {
    for strategy in ["fallback", "weighted_round_robin", "lowest_cost", "lowest_latency"] {
        let openai = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/videos"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({ "id": "video_1", "status": "queued", "model": "sora-2" })))
            .mount(&openai)
            .await;
        let platform = serde_json::json!({ "api_key": "platform-openai-key", "api_base": format!("{}/v1", openai.uri()) });
        let router = routed_with(strategy, "luma/ray-2", &["openai"], &[("openai", platform)], 5).await;
        let r = ray_2(&router, OrgCredentials::of("luma", Some(key("org-luma-key")))).await;
        assert!(r.is_ok(), "{strategy}: {:?}", r.err());
        let mut both = OrgCredentials::of("luma", Some(key("org-luma-key")));
        both.insert("openai", key("org-openai-key"));
        let r = ray_2(&router, both).await;
        assert!(r.is_ok(), "{strategy}: {:?}", r.err());
        let sent = authorizations(&openai).await;
        assert!(!sent.iter().any(|a| a.contains("org-luma-key")), "{strategy}: the org's Luma key reached the route's OpenAI deployment: {sent:?}");
        assert_eq!(sent, ["Bearer platform-openai-key", "Bearer org-openai-key"], "{strategy}");
    }
}

/// BYO-ROUTE with E9: whether a deployment's 401 counts toward its
/// breaker is judged by the credential that deployment used. A tenant's
/// revoked OpenAI key on a route's OpenAI deployment must not open that
/// breaker for every tenant, though the model's own provider (fal) would
/// run on the platform's key.
#[tokio::test]
async fn a_tenants_revoked_key_on_a_routes_deployment_does_not_open_its_breaker() {
    let openai = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/images/generations"))
        .respond_with(ResponseTemplate::new(401).set_body_json(serde_json::json!({ "error": { "message": "Incorrect API key provided" } })))
        .mount(&openai)
        .await;
    let platform = serde_json::json!({ "api_key": "platform-openai-key", "api_base": format!("{}/v1", openai.uri()) });
    let router = routed("fal/flux-dev", &["openai"], &[("openai", platform)], 1).await;
    let r = flux_dev(&router, OrgCredentials::of("openai", Some(key("org-revoked-openai-key")))).await;
    assert!(r.is_err(), "the vendor refused the tenant's key");
    assert!(!router.circuit_breaker.is_open("openai").await, "one tenant's revoked key on a route's deployment opened its breaker for every tenant");
    assert_eq!(authorizations(&openai).await, ["Bearer org-revoked-openai-key"], "the deployment ran on the org's own OpenAI key");
    // The platform's own key refused still counts, as for a direct request.
    let r = flux_dev(&router, OrgCredentials::default()).await;
    assert!(r.is_err(), "the vendor refused the platform's key");
    assert!(router.circuit_breaker.is_open("openai").await, "a refused platform key counts toward the breaker");
}

/// Ruled 2026-11-12 (handlers review should-fix 1): a vendor's 429 counts
/// toward the breaker only when the call used the platform's credential,
/// as a 401 or 403 does since E9. A tenant spending its own key's rate
/// limit says nothing about the provider for everyone else.
#[tokio::test]
async fn a_tenants_429s_leave_the_breaker_closed_and_the_platforms_open_it() {
    let fal = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/fal-ai/flux/dev"))
        .respond_with(ResponseTemplate::new(429).set_body_json(serde_json::json!({ "detail": "Rate limit exceeded" })))
        .mount(&fal)
        .await;
    let platform = serde_json::json!({ "api_key": "operator-key", "api_base": fal.uri() });
    let router = routed("fal/flux-dev", &["fal"], &[("fal", platform)], 2).await;
    for i in 0..2 {
        let r = flux_dev(&router, OrgCredentials::of("fal", Some(key("a-tenants-key")))).await;
        assert!(r.is_err(), "call {i}: the vendor rate-limited the tenant's key");
    }
    assert!(!router.circuit_breaker.is_open("fal").await, "two 429s to one tenant's own key opened the breaker for every tenant");
    for i in 0..2 {
        let r = flux_dev(&router, OrgCredentials::default()).await;
        assert!(r.is_err(), "call {i}: the vendor rate-limited the platform's key");
    }
    assert!(router.circuit_breaker.is_open("fal").await, "the platform's key rate-limited counts toward the breaker");
}
