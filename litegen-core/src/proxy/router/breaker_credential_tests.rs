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
    config.providers.insert("fal".into(), serde_json::from_value(serde_json::json!({ "api_key": "operator-key", "api_base": server.uri() })).unwrap());
    config.model_routes = vec![crate::config::ModelRouteConfig {
        model: "fal/flux-dev".into(),
        deployments: vec![crate::config::DeploymentConfig {
            provider: "fal".into(),
            model: None,
            weight: 1,
            max_retries: 0,
            timeout_seconds: 30,
            rpm_limit: 0,
        }],
        strategy: Some("fallback".into()),
        cache: None,
    }];
    config.circuit_breaker = crate::config::CircuitBreakerConfig { threshold: 1, open_for_seconds: 60 };
    let registry = Arc::new(crate::proxy::registry::ProviderRegistry::new());
    registry.init_from_config(&config).await;
    let router =
        ProxyRouter::new(registry, Arc::new(crate::proxy::cache::GenerationCache::new(&crate::config::CacheGlobalConfig::default())), Arc::new(config));
    let schema = crate::capabilities::CapabilityRegistry::shipped().get("fal/flux-dev").unwrap().clone();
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
    let materialized = MaterializedRequest { refs: vec![] };
    let tenants_key = ProviderCredentials { api_key: Some("a-tenants-revoked-key".into()), ..Default::default() };

    let refused = router.generate_image(&schema, &base, &extras, &materialized, OrgCredentials::of("fal", Some(tenants_key)), None).await;
    assert!(refused.is_err(), "the vendor refused the tenant's key");
    assert!(router.let_be("fal", "fal/flux-dev", true).await.is_none(), "one tenant's revoked key opened the breaker for every tenant");

    let refused = router.generate_image(&schema, &base, &extras, &materialized, OrgCredentials::default(), None).await;
    assert!(refused.is_err(), "the vendor refused the platform's key");
    assert!(router.let_be("fal", "fal/flux-dev", true).await.is_some(), "a refused platform key counts toward the breaker");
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
            .map(|p| crate::config::DeploymentConfig { provider: p.to_string(), model: None, weight: 1, max_retries: 0, timeout_seconds: 30, rpm_limit: 0 })
            .collect(),
        strategy: Some(strategy.into()),
        cache: None,
    }];
    config.circuit_breaker = crate::config::CircuitBreakerConfig { threshold, open_for_seconds: 60 };
    let registry = Arc::new(crate::proxy::registry::ProviderRegistry::new());
    registry.init_from_config(&config).await;
    ProxyRouter::new(registry, Arc::new(crate::proxy::cache::GenerationCache::new(&crate::config::CacheGlobalConfig::default())), Arc::new(config))
}

/// round 3: the adapters' own refusals are asked before anything is
/// quoted or reserved (`video_preflight`). Without a route the model's
/// own adapter answers; with one, a request is refused only when every
/// deployment's adapter would refuse it, in the first one's words, since
/// a route sends a refused request on to its next deployment.
#[tokio::test]
async fn a_video_preflight_refuses_only_what_every_adapter_it_may_reach_refuses() {
    let id = "tokenhub/kling-video-v2.6";
    let catalog = crate::capabilities::CapabilityRegistry::shipped();
    let schema = catalog.get(id).unwrap().clone();
    // What the adapters `router` may reach say of native audio at `resolution`.
    let asked = async |router: &ProxyRouter, resolution: Option<&str>| {
        let request: VideoGenerationRequest = serde_json::from_value(
            serde_json::json!({ "prompt": "a lighthouse", "model": id, "duration_seconds": 5, "audio": true, "resolution": resolution }),
        )
        .unwrap();
        let plan = router.plan_video(&catalog, &schema, &request).await;
        router.video_preflight(&schema, &request, &plan).await
    };
    let tokenhub = || ("tokenhub", serde_json::json!({ "api_key": "k" }));
    // "audio=native 时仅支持 1080p": native audio at the row's default 720p.
    let words = "tokenhub/kling-video-v2.6: native audio needs resolution 1080p, and no last frame";
    let direct = routed("other/model", &["mock"], &[tokenhub(), ("mock", serde_json::json!({ "api_key": "k" }))], 5).await;
    let refused = asked(&direct, None).await;
    assert!(matches!(&refused, Err(ProviderError::InvalidRequest(m)) if m == words), "direct: {refused:?}");
    let only = routed(id, &["tokenhub"], &[tokenhub()], 5).await;
    let refused = asked(&only, None).await;
    assert!(matches!(&refused, Err(ProviderError::InvalidRequest(m)) if m == words), "a route over TokenHub alone: {refused:?}");
    let either = routed(id, &["tokenhub", "mock"], &[tokenhub(), ("mock", serde_json::json!({ "api_key": "k" }))], 5).await;
    let passed = asked(&either, None).await;
    assert!(passed.is_ok(), "a route that may send it to an adapter without the rule: {passed:?}");
    assert!(asked(&direct, Some("1080p")).await.is_ok(), "native audio at 1080p");
}

/// round 3: an image request's adapter refusals (`image_preflight`) are
/// asked as a video request's are: the model's own adapter, or every
/// deployment's on a model route, refused only when all would refuse.
#[tokio::test]
async fn an_image_preflight_refuses_only_what_every_adapter_it_may_reach_refuses() {
    let id = "tokenhub/seedream-image-v5.0-pro";
    let catalog = crate::capabilities::CapabilityRegistry::shipped();
    let schema = catalog.get(id).unwrap().clone();
    // What the adapters `router` may reach say of an exact size, with or without a `resolution`.
    let asked = async |router: &ProxyRouter, resolution: Option<&str>| {
        let request: ImageGenerationRequest =
            serde_json::from_value(serde_json::json!({ "prompt": "a lighthouse", "model": id, "size": "2048x2048", "resolution": resolution })).unwrap();
        let plan = router.plan_image(&catalog, &schema, &request).await;
        router.image_preflight(&schema, &request, &plan).await
    };
    let tokenhub = || ("tokenhub", serde_json::json!({ "api_key": "k" }));
    // "方式 1 … 分辨率档位 … 方式 2 … 宽高像素值 … 不可混用": a tier and a size.
    let words = "tokenhub: Seedream takes a resolution tier or an exact size, not both (\"不可混用\")";
    let direct = routed("other/model", &["mock"], &[tokenhub(), ("mock", serde_json::json!({ "api_key": "k" }))], 5).await;
    let refused = asked(&direct, Some("2K")).await;
    assert!(matches!(&refused, Err(ProviderError::InvalidRequest(m)) if m == words), "direct: {refused:?}");
    let only = routed(id, &["tokenhub"], &[tokenhub()], 5).await;
    let refused = asked(&only, Some("2K")).await;
    assert!(matches!(&refused, Err(ProviderError::InvalidRequest(m)) if m == words), "a route over TokenHub alone: {refused:?}");
    let either = routed(id, &["tokenhub", "mock"], &[tokenhub(), ("mock", serde_json::json!({ "api_key": "k" }))], 5).await;
    let passed = asked(&either, Some("2K")).await;
    assert!(passed.is_ok(), "a route that may send it to an adapter without the rule: {passed:?}");
    assert!(asked(&direct, None).await.is_ok(), "an exact size alone");
}

/// One `fal/flux-dev` image through `router` on `creds`.
async fn flux_dev(router: &ProxyRouter, creds: OrgCredentials) -> Result<ImageGenerationResponse, ProxyError> {
    let schema = crate::capabilities::CapabilityRegistry::shipped().get("fal/flux-dev").unwrap().clone();
    let base: BaseGenerationRequest = serde_json::from_value(serde_json::json!({ "prompt": "a lighthouse", "model": "fal/flux-dev" })).unwrap();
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
        response_format: "b64_json".to_string(),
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
    let materialized = MaterializedRequest { refs: vec![] };
    router.generate_image(&schema, &base, &extras, &materialized, creds, None).await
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
    let schema = crate::capabilities::CapabilityRegistry::shipped().get("luma/ray-2").unwrap().clone();
    let base: BaseGenerationRequest = serde_json::from_value(serde_json::json!({ "prompt": "a lighthouse", "model": "luma/ray-2" })).unwrap();
    let extras = crate::providers::VideoExtras {
        duration_seconds: 5.0,
        aspect_ratio: None,
        resolution: None,
        fps: None,
        extra: None,
        camera: None,
        audio: None,
        r#loop: None,
        source: None,
        direction: None,
        time_range: None,
        replace: None,
    };
    let materialized = MaterializedRequest { refs: vec![] };
    router.generate_video(&schema, &base, &extras, &materialized, creds).await
}

/// Registry review #8: the video twin of
/// `a_routes_deployment_gets_only_its_own_providers_org_key`, for every
/// strategy. A route
/// sends `luma/ray-2` to an xAI deployment: the org's Luma key never reaches
/// xAI; the deployment runs on the org's xAI key when it stored one, else on
/// the platform's, as a direct request would.
#[tokio::test]
async fn a_video_routes_deployment_gets_only_its_own_providers_org_key() {
    for strategy in ["fallback", "weighted_round_robin", "lowest_cost", "lowest_latency"] {
        let xai = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/videos/generations"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({ "request_id": "video_1" })))
            .mount(&xai)
            .await;
        let platform = serde_json::json!({ "api_key": "platform-xai-key", "api_base": format!("{}/v1", xai.uri()) });
        let router = routed_with(strategy, "luma/ray-2", &["xai"], &[("xai", platform)], 5).await;
        let r = ray_2(&router, OrgCredentials::of("luma", Some(key("org-luma-key")))).await;
        assert!(r.is_ok(), "{strategy}: {:?}", r.err());
        let mut both = OrgCredentials::of("luma", Some(key("org-luma-key")));
        both.insert("xai", key("org-xai-key"));
        let r = ray_2(&router, both).await;
        assert!(r.is_ok(), "{strategy}: {:?}", r.err());
        let sent = authorizations(&xai).await;
        assert!(!sent.iter().any(|a| a.contains("org-luma-key")), "{strategy}: the org's Luma key reached the route's xAI deployment: {sent:?}");
        assert_eq!(sent, ["Bearer platform-xai-key", "Bearer org-xai-key"], "{strategy}");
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
    assert!(
        router.let_be("openai", "fal/flux-dev", true).await.is_none(),
        "one tenant's revoked key on a route's deployment opened its breaker for every tenant"
    );
    assert_eq!(authorizations(&openai).await, ["Bearer org-revoked-openai-key"], "the deployment ran on the org's own OpenAI key");
    // The platform's own key refused still counts, as for a direct request.
    let r = flux_dev(&router, OrgCredentials::default()).await;
    assert!(r.is_err(), "the vendor refused the platform's key");
    assert!(router.let_be("openai", "fal/flux-dev", true).await.is_some(), "a refused platform key counts toward the breaker");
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
    assert!(router.let_be("fal", "fal/flux-dev", true).await.is_none(), "two 429s to one tenant's own key opened the breaker for every tenant");
    for i in 0..2 {
        let r = flux_dev(&router, OrgCredentials::default()).await;
        assert!(r.is_err(), "call {i}: the vendor rate-limited the platform's key");
    }
    assert!(router.let_be("fal", "fal/flux-dev", true).await.is_some(), "the platform's key rate-limited counts toward the breaker");
}

/// What a refused, unpaid or rate-limited key says, it says of the calls on
/// that key: an org that brought its own goes on being served while the
/// gateway's is in trouble. (Now that the breaker stands in front of every
/// request, it would have shut out every org at once.)
#[tokio::test]
async fn the_gateways_key_in_trouble_holds_up_no_org_on_its_own() {
    let openai = MockServer::start().await;
    for (sent, answer) in [
        ("platform-openai-key", ResponseTemplate::new(402).set_body_json(serde_json::json!({ "error": { "message": "You exceeded your current quota" } }))),
        ("org-openai-key", ResponseTemplate::new(200).set_body_json(serde_json::json!({ "created": 1, "data": [{ "b64_json": "aW1n" }] }))),
    ] {
        Mock::given(method("POST"))
            .and(path("/v1/images/generations"))
            .and(wiremock::matchers::header("authorization", format!("Bearer {sent}").as_str()))
            .respond_with(answer)
            .mount(&openai)
            .await;
    }
    let platform = serde_json::json!({ "api_key": "platform-openai-key", "api_base": format!("{}/v1", openai.uri()) });
    let router = routed("fal/flux-dev", &["openai"], &[("openai", platform)], 1).await;
    assert!(flux_dev(&router, OrgCredentials::default()).await.is_err(), "the gateway's key is out of credit");
    let own = flux_dev(&router, OrgCredentials::of("openai", Some(key("org-openai-key")))).await;
    assert!(own.is_ok(), "the org's own key works: {:?}", own.err());
    let refused = flux_dev(&router, OrgCredentials::default()).await.expect_err("the gateway's still doesn't");
    assert_eq!((refused.status_code(), refused.reached_vendor()), (503, false), "{refused:?}");
    assert_eq!(authorizations(&openai).await, ["Bearer platform-openai-key", "Bearer org-openai-key"], "nor is that one tried again at once");
}

/// The shipped catalog's row `id`.
fn row(id: &str) -> ModelSchema {
    crate::capabilities::CapabilityRegistry::shipped().get(id).unwrap_or_else(|| panic!("no row {id}")).clone()
}

/// One request of kind `what` for a fal model, sent through `router`.
async fn ask_fal(router: &ProxyRouter, what: &str) -> Result<(), ProxyError> {
    use crate::api::middleware::validator::{image_extras, video_extras};
    let materialized = MaterializedRequest { refs: vec![] };
    match what {
        "image" => {
            let (schema, req) = (row("fal/flux-dev"), serde_json::json!({ "prompt": "a lighthouse", "model": "fal/flux-dev" }));
            let req: ImageGenerationRequest = serde_json::from_value(req).unwrap();
            router.generate_image(&schema, &req.base, &image_extras(&schema, &req), &materialized, OrgCredentials::default(), None).await.map(drop)
        }
        "video" => {
            let (schema, req) = (row("fal/ltx-2.5-fast"), serde_json::json!({ "prompt": "a lighthouse", "model": "fal/ltx-2.5-fast" }));
            let req: VideoGenerationRequest = serde_json::from_value(req).unwrap();
            router.generate_video(&schema, &req.base, &video_extras(&schema, &req, None), &materialized, OrgCredentials::default()).await.map(drop)
        }
        "model3d" => {
            let schema = row("fal/meshy-t3-preview");
            let base: BaseGenerationRequest = serde_json::from_value(serde_json::json!({ "prompt": "a lighthouse", "model": schema.id })).unwrap();
            let extras = Model3dExtras {
                output_formats: vec!["glb".into()],
                texture: None,
                pbr: None,
                target_polycount: None,
                symmetry: None,
                topology: None,
                rig: None,
                extra: None,
                source: None,
                animations: Vec::new(),
                fps: None,
                skeleton: None,
                joint_naming: None,
                height_m: None,
                preflight: None,
                fbx_color_space: None,
                fbx_light_units: None,
                fbx_encoding: None,
                usd_light_units: None,
                dae_morphs: None,
                usdz_root: None,
                usd_clips: None,
                format_source: None,
                output_packages: None,
                ktx2_textures: None,
                texture_resolution: None,
                keep_uvs: None,
                ground: None,
                center: None,
            };
            router.generate_model3d(&schema, &base, &extras, &materialized, None).await.map(drop)
        }
        _ => {
            let schema = row("fal/sam-3");
            let input = crate::providers::SegmentationInput {
                image: bytes::Bytes::from_static(b"\x89PNG\r\n\x1a\n"),
                content_type: "image/png".into(),
                width: 64,
                height: 64,
                prompts: vec![SegmentationPrompt::Text { text: "the door".into() }],
                max_masks: 1,
            };
            router.segment_image(&schema, &input, &OrgCredentials::default()).await.map(drop)
        }
    }
}

/// The breaker stands in front of every vendor call, not a route's
/// alone. With no routes, every request to a vendor that was down waited out
/// its retries and timeouts against it, each holding a slot.
#[tokio::test]
async fn a_vendor_that_keeps_failing_is_let_be_whatever_is_asked_of_it() {
    for what in ["image", "video", "model3d", "segmentation"] {
        let down = MockServer::start().await;
        Mock::given(wiremock::matchers::any()).respond_with(ResponseTemplate::new(500)).mount(&down).await;
        let mut config = crate::config::AppConfig::default();
        let fal = serde_json::json!({ "api_key": "k", "api_base": down.uri() });
        config.providers.insert("fal".into(), serde_json::from_value(fal).unwrap());
        config.retries.max_retries = 0;
        config.circuit_breaker = crate::config::CircuitBreakerConfig { threshold: 1, open_for_seconds: 60 };
        let registry = Arc::new(crate::proxy::registry::ProviderRegistry::new());
        registry.init_from_config(&config).await;
        let cache = Arc::new(crate::proxy::cache::GenerationCache::new(&crate::config::CacheGlobalConfig::default()));
        let router = ProxyRouter::new(registry, cache, Arc::new(config));

        let first = ask_fal(&router, what).await.expect_err("the vendor is down");
        assert!(first.reached_vendor(), "{what}: {first:?}");
        let asked = down.received_requests().await.unwrap().len();
        let second = ask_fal(&router, what).await.expect_err("and still is");
        assert_eq!((second.status_code(), second.reached_vendor()), (503, false), "{what}: {second:?}");
        assert!(second.retry_after_secs().is_some_and(|s| (1..=60).contains(&s)), "{what}: {second:?}");
        assert_eq!(down.received_requests().await.unwrap().len(), asked, "{what}: the vendor was asked again at once");
    }
}

/// A hub serves hundreds of models, and one of them failing says nothing of
/// the others. Judged as one, two requests for a broken model (three tries
/// each, five failures in a row) stopped every tenant's calls to all of them.
#[tokio::test]
async fn a_model_that_keeps_failing_holds_up_no_other_of_its_vendor() {
    let mut config = crate::config::AppConfig::default();
    config.retries.max_retries = 0;
    config.circuit_breaker = crate::config::CircuitBreakerConfig { threshold: 1, open_for_seconds: 60 };
    let registry = Arc::new(crate::proxy::registry::ProviderRegistry::new());
    let (fal, _calls) = Makes::new("fal");
    registry.register_image_provider_named("fal", Arc::new(Makes { broken: Some("fal/flux-dev"), ..fal })).await;
    let cache = Arc::new(crate::proxy::cache::GenerationCache::new(&crate::config::CacheGlobalConfig::default()));
    let router = ProxyRouter::new(registry, cache, Arc::new(config));
    let ask = async |id: &str| {
        let (schema, materialized) = (row(id), MaterializedRequest { refs: vec![] });
        let req: ImageGenerationRequest = serde_json::from_value(serde_json::json!({ "prompt": "a lighthouse", "model": id })).unwrap();
        let extras = crate::api::middleware::validator::image_extras(&schema, &req);
        router.generate_image(&schema, &req.base, &extras, &materialized, OrgCredentials::default(), None).await
    };
    assert!(ask("fal/flux-dev").await.is_err_and(|e| e.reached_vendor()), "the model is broken");
    assert!(ask("fal/flux-dev").await.is_err_and(|e| !e.reached_vendor() && e.status_code() == 503), "and is left alone");
    let other = ask("fal/flux-2-pro").await;
    assert!(other.is_ok(), "another of fal's models works: {:?}", other.err());
}

/// On a model route a failure counts on the model that ran, not on the one that
/// was asked for: that one's own vendor made nothing of it, and another request
/// for the one that failed is what should be spared.
#[tokio::test]
async fn a_failure_on_a_route_counts_on_the_model_that_ran() {
    use super::plan::{MakeReady, Reading};
    use crate::api::middleware::validator::image_extras;
    struct AsRead;
    #[async_trait::async_trait]
    impl MakeReady<ImageGenerationRequest, image::ReadyImage> for AsRead {
        async fn make_ready(&self, reading: &Reading<ImageGenerationRequest>) -> Result<image::ReadyImage, super::plan::NotReady> {
            let materialized = MaterializedRequest { refs: vec![] };
            Ok(image::ReadyImage { extras: image_extras(&reading.schema, &reading.request), materialized })
        }
    }
    let mut config = crate::config::AppConfig::default();
    config.circuit_breaker = crate::config::CircuitBreakerConfig { threshold: 1, open_for_seconds: 60 };
    let route = serde_json::json!({ "model": "openai/gpt-image-2", "deployments": [{ "provider": "fal", "model": "fal/flux-dev", "max_retries": 0 }] });
    config.model_routes = vec![serde_json::from_value(route).unwrap()];
    let registry = Arc::new(crate::proxy::registry::ProviderRegistry::new());
    let (fal, calls) = Makes::new("fal");
    registry.register_image_provider_named("fal", Arc::new(Makes { broken: Some("fal/flux-dev"), ..fal })).await;
    let cache = Arc::new(crate::proxy::cache::GenerationCache::new(&crate::config::CacheGlobalConfig::default()));
    let router = ProxyRouter::new(registry, cache, Arc::new(config));
    let (catalog, schema) = (crate::capabilities::CapabilityRegistry::shipped(), row("openai/gpt-image-2"));
    let request: ImageGenerationRequest = serde_json::from_value(serde_json::json!({ "model": "openai/gpt-image-2", "prompt": "a lighthouse" })).unwrap();
    let (plan, extras) = (router.plan_image(&catalog, &schema, &request).await, image_extras(&schema, &request));
    let materialized = MaterializedRequest { refs: vec![] };
    let call = ImageCall { schema: &schema, base: &request.base, extras: &extras, materialized: &materialized, plan: &plan, ready: &AsRead };
    assert!(router.generate_image_cached(call, &OrgCredentials::default(), Looked::default()).await.is_err(), "the one deployment is down");
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert!(router.let_be("fal", "fal/flux-dev", true).await.is_some(), "the model that failed is left alone");
    assert!(router.let_be("fal", "openai/gpt-image-2", true).await.is_none(), "the one that was asked for never ran there");
}

/// A deployment at its rate limit is passed over before the request is made
/// ready for it. A route that spills over, which is what a limit is for, would
/// have read every image once more for nothing, and held it till the end.
#[tokio::test]
async fn a_deployment_at_its_limit_is_handed_nothing() {
    use super::plan::{MakeReady, NotReady, Reading};
    use crate::api::middleware::validator::image_extras;
    use std::sync::atomic::{AtomicUsize, Ordering};
    struct Counted(AtomicUsize);
    #[async_trait::async_trait]
    impl MakeReady<ImageGenerationRequest, image::ReadyImage> for Counted {
        async fn make_ready(&self, reading: &Reading<ImageGenerationRequest>) -> Result<image::ReadyImage, NotReady> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(image::ReadyImage { extras: image_extras(&reading.schema, &reading.request), materialized: MaterializedRequest { refs: vec![] } })
        }
    }
    let mut config = crate::config::AppConfig::default();
    let deployments = serde_json::json!([{ "provider": "fal", "model": "fal/flux-dev", "rpm_limit": 1 }, { "provider": "fal", "model": "fal/flux-2-pro" }]);
    config.model_routes =
        vec![serde_json::from_value(serde_json::json!({ "model": "openai/gpt-image-2", "strategy": "fallback", "deployments": deployments })).unwrap()];
    let registry = Arc::new(crate::proxy::registry::ProviderRegistry::new());
    let (fal, calls) = Makes::new("fal");
    registry.register_image_provider_named("fal", Arc::new(fal)).await;
    let cache = Arc::new(crate::proxy::cache::GenerationCache::new(&crate::config::CacheGlobalConfig::default()));
    let router = ProxyRouter::new(registry, cache, Arc::new(config));
    let (catalog, schema) = (crate::capabilities::CapabilityRegistry::shipped(), row("openai/gpt-image-2"));
    let request: ImageGenerationRequest = serde_json::from_value(serde_json::json!({ "model": "openai/gpt-image-2", "prompt": "a lighthouse" })).unwrap();
    let (extras, materialized, ready) = (image_extras(&schema, &request), MaterializedRequest { refs: vec![] }, Counted(AtomicUsize::new(0)));
    for made in 1..=3 {
        let plan = router.plan_image(&catalog, &schema, &request).await;
        let call = ImageCall { schema: &schema, base: &request.base, extras: &extras, materialized: &materialized, plan: &plan, ready: &ready };
        let answer = router.generate_image_cached(call, &OrgCredentials::default(), Looked::default()).await;
        assert!(answer.is_ok(), "{:?}", answer.err());
        assert_eq!((calls.load(Ordering::SeqCst), ready.0.load(Ordering::SeqCst)), (made, made), "ready once for the one that is called");
    }
}

/// A router with one route for `asked`, over vendors that answer every call, and how often each was called.
async fn limited(
    asked: &str,
    deployments: serde_json::Value,
    shared: Option<Arc<crate::shared::SharedRedis>>,
) -> (ProxyRouter, HashMap<&'static str, Arc<std::sync::atomic::AtomicUsize>>) {
    let route = serde_json::from_value(serde_json::json!({ "model": asked, "strategy": "fallback", "deployments": deployments })).unwrap();
    let config = crate::config::AppConfig { model_routes: vec![route], ..Default::default() };
    let registry = Arc::new(crate::proxy::registry::ProviderRegistry::new());
    let mut called = HashMap::new();
    for name in ["fal", "bfl"] {
        let (makes, calls) = Makes::new(name);
        registry.register_image_provider_named(name, Arc::new(makes)).await;
        called.insert(name, calls);
    }
    let cache = Arc::new(crate::proxy::cache::GenerationCache::new(&crate::config::CacheGlobalConfig::default()));
    let router = ProxyRouter::new(registry, cache, Arc::new(config));
    (
        match shared {
            Some(shared) => router.with_shared(shared),
            None => router,
        },
        called,
    )
}

/// `router`'s answer to a prompt for `model`, whose images `ready` hands to a deployment's own row.
async fn asked_of(router: &ProxyRouter, model: &str, ready: &dyn super::plan::MakeReady<ImageGenerationRequest, image::ReadyImage>) -> Result<(), ProxyError> {
    asked_for(router, model, "a lighthouse", ready).await
}

/// [`asked_of`], for the picture that `prompt` says.
async fn asked_for(
    router: &ProxyRouter,
    model: &str,
    prompt: &str,
    ready: &dyn super::plan::MakeReady<ImageGenerationRequest, image::ReadyImage>,
) -> Result<(), ProxyError> {
    let (catalog, schema) = (crate::capabilities::CapabilityRegistry::shipped(), row(model));
    let request: ImageGenerationRequest = serde_json::from_value(serde_json::json!({ "model": model, "prompt": prompt })).unwrap();
    let extras = crate::api::middleware::validator::image_extras(&schema, &request);
    let materialized = MaterializedRequest { refs: vec![] };
    let plan = router.plan_image(&catalog, &schema, &request).await;
    let call = ImageCall { schema: &schema, base: &request.base, extras: &extras, materialized: &materialized, plan: &plan, ready };
    router.generate_image_cached(call, &OrgCredentials::default(), Looked::default()).await.map(|_| ())
}

/// Hands a deployment's own row the request as that row reads it.
struct ReadAsItsOwn;
#[async_trait::async_trait]
impl super::plan::MakeReady<ImageGenerationRequest, image::ReadyImage> for ReadAsItsOwn {
    async fn make_ready(&self, reading: &super::plan::Reading<ImageGenerationRequest>) -> Result<image::ReadyImage, super::plan::NotReady> {
        let extras = crate::api::middleware::validator::image_extras(&reading.schema, &reading.request);
        Ok(image::ReadyImage { extras, materialized: MaterializedRequest { refs: vec![] } })
    }
}

/// What a deployment's adapter refuses is sent to nobody, so it takes nothing
/// of the deployment's limit, whichever row runs there, and no image is read
/// again for it. It costs its caller nothing either: anybody could keep
/// everybody off the cheaper vendor with it.
#[tokio::test]
async fn a_request_an_adapter_refuses_takes_nothing_of_its_deployments_limit() {
    use std::sync::atomic::Ordering::SeqCst;
    for first in [serde_json::json!({ "provider": "fal", "rpm_limit": 1 }), serde_json::json!({ "provider": "fal", "model": "fal/flux-dev", "rpm_limit": 1 })] {
        let (router, called) = limited("fal/flux-2-pro", serde_json::json!([first, { "provider": "bfl" }]), None).await;
        for made in 1..=2 {
            assert!(asked_for(&router, "fal/flux-2-pro", NOT_FOR_FAL, &ReadAsItsOwn).await.is_ok(), "{first}");
            assert_eq!((called["fal"].load(SeqCst), called["bfl"].load(SeqCst)), (0, made), "{first}: the next vendor makes it");
        }
        assert!(asked_of(&router, "fal/flux-2-pro", &ReadAsItsOwn).await.is_ok(), "{first}");
        assert_eq!((called["fal"].load(SeqCst), called["bfl"].load(SeqCst)), (1, 2), "{first}: one it takes still finds its place");
    }
}

/// A deployment's limit counts what its vendor is sent. A request that turns
/// out not to be for it, or that there is no room for, takes none of it.
#[tokio::test]
async fn a_request_that_is_never_sent_takes_nothing_of_a_deployments_limit() {
    use super::plan::{MakeReady, NotReady, Reading};
    use crate::api::middleware::validator::image_extras;
    use std::sync::atomic::{AtomicUsize, Ordering};
    /// Not ready the first two times.
    struct AtLast(AtomicUsize);
    #[async_trait::async_trait]
    impl MakeReady<ImageGenerationRequest, image::ReadyImage> for AtLast {
        async fn make_ready(&self, reading: &Reading<ImageGenerationRequest>) -> Result<image::ReadyImage, NotReady> {
            match self.0.fetch_add(1, Ordering::SeqCst) {
                0 => Err(NotReady::Ever("too wide for it".into())),
                1 => Err(NotReady::Now(LeftAlone::NoRoom, "litegen is full".into())),
                _ => Ok(image::ReadyImage { extras: image_extras(&reading.schema, &reading.request), materialized: MaterializedRequest { refs: vec![] } }),
            }
        }
    }
    let (router, called) = limited("openai/gpt-image-2", serde_json::json!([{ "provider": "fal", "model": "fal/flux-dev", "rpm_limit": 1 }]), None).await;
    let ready = AtLast(AtomicUsize::new(0));
    let codes: Vec<_> = [asked_of(&router, "openai/gpt-image-2", &ready).await, asked_of(&router, "openai/gpt-image-2", &ready).await]
        .into_iter()
        .map(|answer| answer.expect_err("not ready").code())
        .collect();
    assert_eq!(codes, ["request_unsupported", "server_at_capacity"]);
    asked_of(&router, "openai/gpt-image-2", &ready).await.expect("the first request that it is sent");
    assert_eq!(called["fal"].load(Ordering::SeqCst), 1);
    let over = asked_of(&router, "openai/gpt-image-2", &ready).await.expect_err("one a minute");
    assert_eq!((over.code(), ready.0.load(Ordering::SeqCst)), ("route_rate_limited", 3), "{over}: and nothing is read for a deployment at its limit");
}

/// A deployment that runs the model of the same name at its vendor has one
/// limit for all the models of its route, as the vendor has for its key.
#[tokio::test]
async fn a_deployments_limit_is_one_for_every_model_of_its_route() {
    use std::sync::atomic::Ordering;
    let (router, called) = limited("bfl/*", serde_json::json!([{ "provider": "fal", "rpm_limit": 1 }, { "provider": "bfl" }]), None).await;
    for model in ["bfl/flux-dev", "bfl/flux-2-pro"] {
        asked_of(&router, model, &ReadAsItsOwn).await.expect(model);
    }
    assert_eq!((called["fal"].load(Ordering::SeqCst), called["bfl"].load(Ordering::SeqCst)), (1, 1));
}

/// With Redis out, a deployment that refuses what it can't count says that,
/// and not that its limit was reached: nobody was sent anything, and no image
/// was read for it.
#[tokio::test]
async fn a_limit_nobody_can_count_is_not_called_reached() {
    struct ForNothing;
    #[async_trait::async_trait]
    impl super::plan::MakeReady<ImageGenerationRequest, image::ReadyImage> for ForNothing {
        async fn make_ready(&self, _reading: &super::plan::Reading<ImageGenerationRequest>) -> Result<image::ReadyImage, super::plan::NotReady> {
            panic!("the request's images are read for a deployment that can't be asked")
        }
    }
    let shared = crate::shared::testing::dead_redis(true).await;
    let (router, called) =
        limited("openai/gpt-image-2", serde_json::json!([{ "provider": "fal", "model": "fal/flux-dev", "rpm_limit": 5 }]), Some(shared)).await;
    let refused = asked_of(&router, "openai/gpt-image-2", &ForNothing).await.expect_err("it can't be counted");
    assert_eq!((refused.code(), refused.status_code(), refused.retry_after_secs()), ("rate_limit_unverifiable", 503, Some(1)), "{refused}");
    assert_eq!(called["fal"].load(std::sync::atomic::Ordering::SeqCst), 0);
}

/// What a quote says is what the call is charged, `region` included.
/// The quote priced the request, which has a `region`; the reservation and the
/// charge priced the extras built from it, which had none.
#[tokio::test]
async fn a_region_edit_is_charged_what_it_was_quoted() {
    let catalog = crate::capabilities::CapabilityRegistry::shipped();
    let priced_by_region = [("google/gemini-nano-banana-3", "google"), ("fal/nano-banana-3", "fal"), ("fal/z-image-turbo", "fal")];
    for (id, provider) in priced_by_region {
        let schema = row(id);
        let (makes, _calls) = Makes::new(provider);
        let registry = Arc::new(crate::proxy::registry::ProviderRegistry::new());
        registry.register_image_provider_named(provider, Arc::new(makes)).await;
        let cache = Arc::new(crate::proxy::cache::GenerationCache::new(&crate::config::CacheGlobalConfig::default()));
        let router = ProxyRouter::new(registry, cache, Arc::new(crate::config::AppConfig::default()));
        let request: ImageGenerationRequest = serde_json::from_value(serde_json::json!({
            "model": id, "prompt": "a red door",
            "reference_images": [{ "type": "url", "value": "https://pictures.example/house.png", "role": "init" }],
            "region": { "x": 10, "y": 10, "w": 300, "h": 300 },
        }))
        .unwrap();
        let plan = router.plan_image(&catalog, &schema, &request).await;
        let quoted = router.quote_image(&schema, &request, &plan, &OrgCredentials::default()).await.unwrap().total_cost_usd;
        let extras = crate::api::middleware::validator::image_extras(&schema, &request);
        let materialized = MaterializedRequest { refs: vec![] };
        let call =
            ImageCall { schema: &schema, base: &request.base, extras: &extras, materialized: &materialized, plan: &plan, ready: &image::NoRowsOfTheirOwn };
        let made = router.generate_image_cached(call, &OrgCredentials::default(), Looked::default()).await.unwrap().response;
        let charged = made.usage.unwrap().cost_usd;
        assert!((quoted - charged).abs() < 1e-9, "{id}: quoted ${quoted}, charged ${charged}");
        assert!(charged > unit_price(&schema, &request.base, &extras), "{id}: the region costs something here");
    }
}

/// A prompt that `fal`, as [`Makes`] plays it, takes for no model.
const NOT_FOR_FAL: &str = "a layout fal does not take";

/// An image provider under any name that answers every call, and counts them.
struct Makes {
    name: &'static str,
    /// The model it fails for, if one: a hub's that is down.
    broken: Option<&'static str>,
    calls: Arc<std::sync::atomic::AtomicUsize>,
}

impl Makes {
    fn new(name: &'static str) -> (Self, Arc<std::sync::atomic::AtomicUsize>) {
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        (Self { name, broken: None, calls: calls.clone() }, calls)
    }
}

#[async_trait::async_trait]
impl crate::providers::ImageProvider for Makes {
    fn name(&self) -> &str {
        self.name
    }
    fn configure(&mut self, _config: crate::providers::ProviderInstanceConfig) {}
    fn is_configured(&self) -> bool {
        true
    }
    fn preflight(&self, _model: &ModelSchema, base: &BaseGenerationRequest, _extras: &ImageExtras, _roles: &[&str]) -> Result<(), ProviderError> {
        if self.name == "fal" && base.prompt == NOT_FOR_FAL {
            return Err(ProviderError::InvalidRequest("fal takes no such layout".into()));
        }
        Ok(())
    }
    async fn generate(
        &self,
        model: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &ImageExtras,
        _r: &MaterializedRequest,
    ) -> Result<GenerationOutput, ProviderError> {
        self.preflight(model, base, extras, &[])?;
        self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if self.broken == Some(model.id.as_str()) {
            return Err(ProviderError::RequestFailed { message: "internal error".into(), status_code: Some(500), provider_error: None, retryable: true });
        }
        Ok(GenerationOutput { data: vec![0u8; 4], content_type: "image/png".into(), metadata: HashMap::new(), more: Vec::new() })
    }
    async fn check_key(&self) -> crate::providers::KeyCheck {
        crate::providers::KeyCheck::accepted("ok")
    }
}

/// A vendor that was sent a request and hung up may be making it, and bills it
/// then, just as one that didn't answer in time may. One whose image can't be
/// fetched has made it. So nobody else is sent it: on a route the next vendor
/// was, and both could be paid for one image.
#[tokio::test]
async fn a_request_whose_answer_was_lost_goes_to_no_other_vendor() {
    use crate::providers::vendor_call::{raw_ok, raw_vendor};
    for (what, vendor) in [
        ("it hung up", raw_vendor(|_| Vec::new()).await),
        ("its answer broke off", raw_vendor(|_| b"HTTP/1.1 200 OK\r\ncontent-length: 4096\r\n\r\n{\"images\": [".to_vec()).await),
        ("a web page answered", raw_vendor(|_| raw_ok("text/html", b"<html>back soon</html>")).await),
        ("its image can't be fetched", raw_vendor(|_| raw_ok("application/json", br#"{"images": [{"url": "http://127.0.0.1:9/image.png"}]}"#)).await),
        ("its image can't be read", raw_vendor(|_| raw_ok("application/json", br#"{"images": [{"url": "data:image/png;base64,%%"}]}"#)).await),
        ("its answer says nothing of an image", raw_vendor(|_| raw_ok("application/json", br#"{"seed": 7}"#)).await),
    ] {
        let fal = serde_json::json!({ "api_key": "k", "api_base": vendor });
        let router = routed("fal/flux-dev", &["fal", "other"], &[("fal", fal)], 5).await;
        let (other, asked) = Makes::new("other");
        router.registry.register_image_provider_named("other", Arc::new(other)).await;
        let answer = ask_fal(&router, "image").await;
        assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 0, "{what}: a second vendor was sent the request too");
        let e = answer.expect_err(what);
        assert_eq!((e.status_code(), e.reached_vendor(), e.retryable(), e.made()), (502, true, false, crate::providers::Made::Maybe), "{what}: {e:?}");
    }
}

/// Takes the work, by its vendor's own answer, and then fails as if it had been
/// turned away: what a new adapter may well do.
struct SaysTooLittle {
    vendor: String,
    calls: Arc<std::sync::atomic::AtomicUsize>,
}

#[async_trait::async_trait]
impl crate::providers::ImageProvider for SaysTooLittle {
    fn name(&self) -> &str {
        "careless"
    }
    fn configure(&mut self, _config: crate::providers::ProviderInstanceConfig) {}
    fn is_configured(&self) -> bool {
        true
    }
    async fn generate(
        &self,
        _m: &ModelSchema,
        _b: &BaseGenerationRequest,
        _e: &ImageExtras,
        _r: &MaterializedRequest,
    ) -> Result<GenerationOutput, ProviderError> {
        use crate::providers::vendor_call::{send, Call};
        self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let answer = send(reqwest::Client::new().post(&self.vendor), "Careless", Call::Billed).await?.json()?;
        Err(ProviderError::RequestFailed { message: format!("no image in {answer}"), status_code: Some(503), provider_error: None, retryable: true })
    }
    async fn check_key(&self) -> crate::providers::KeyCheck {
        crate::providers::KeyCheck::accepted("ok")
    }
}

/// A vendor that answered a billed call with a success has taken it. However its
/// adapter words what went wrong after that, the work isn't sent again, here or
/// elsewhere, and is taken to be billed. One that is turned away is neither.
#[tokio::test]
async fn work_a_vendor_took_is_billed_whatever_its_adapter_says() {
    use crate::providers::vendor_call::{raw_ok, raw_vendor};
    use crate::providers::Made::{Maybe, Nothing};
    use std::sync::atomic::Ordering::SeqCst;
    let turned_away = || b"HTTP/1.1 503 Busy\r\nconnection: close\r\ncontent-length: 2\r\n\r\n{}".to_vec();
    for (what, vendor, sent, others, made) in [
        ("taken", raw_vendor(|_| raw_ok("application/json", br#"{"done": true}"#)).await, 1, 0, Some(Maybe)),
        ("turned away", raw_vendor(move |_| turned_away()).await, 3, 1, None),
    ] {
        let router = routed("fal/flux-dev", &["careless", "other"], &[], 5).await;
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        router.registry.register_image_provider_named("careless", Arc::new(SaysTooLittle { vendor, calls: calls.clone() })).await;
        let (other, asked) = Makes::new("other");
        router.registry.register_image_provider_named("other", Arc::new(other)).await;
        let answer = ask_fal(&router, "image").await;
        assert!(
            calls.load(SeqCst) <= sent && asked.load(SeqCst) == others,
            "{what}: sent {} times, and {} times elsewhere",
            calls.load(SeqCst),
            asked.load(SeqCst)
        );
        assert_eq!(answer.as_ref().err().map(|e| e.made()), made, "{what}: {:?}", answer.err());
    }
    let refused = failure(
        "m",
        "p",
        Some(ProviderError::RequestFailed { message: "no".into(), status_code: Some(503), provider_error: None, retryable: true }),
        None,
        false,
    );
    assert_eq!(refused.made(), Nothing);
}

/// A vendor that answers without an image has refused the request, as one that
/// answers with a 422 has: the next deployment is asked.
#[tokio::test]
async fn a_vendor_that_answers_without_an_image_has_refused_and_the_next_one_is_asked() {
    use crate::providers::vendor_call::{raw_ok, raw_vendor};
    let vendor = raw_vendor(|_| raw_ok("application/json", br#"{"images": []}"#)).await;
    let router = routed("fal/flux-dev", &["fal", "other"], &[("fal", serde_json::json!({ "api_key": "k", "api_base": vendor }))], 5).await;
    let (other, asked) = Makes::new("other");
    router.registry.register_image_provider_named("other", Arc::new(other)).await;
    ask_fal(&router, "image").await.expect("the other vendor's image");
    assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 1);
}

/// `lowest_latency` tries a deployment nobody has timed yet. One
/// with no sample sorted behind every other, so it was never asked while the
/// first worked, and never got a sample.
#[tokio::test]
async fn a_deployment_nobody_has_timed_is_tried() {
    let deployment = |provider: &str| crate::config::DeploymentConfig {
        provider: provider.into(),
        model: None,
        weight: 1,
        max_retries: 0,
        timeout_seconds: 30,
        rpm_limit: 0,
    };
    let config = crate::config::AppConfig {
        model_routes: vec![crate::config::ModelRouteConfig {
            model: "mock/image-gen".into(),
            deployments: vec![deployment("timed"), deployment("untimed")],
            strategy: Some("lowest_latency".into()),
            cache: None,
        }],
        ..Default::default()
    };
    let ((timed, _), (untimed, tried)) = (Makes::new("timed"), Makes::new("untimed"));
    let registry = Arc::new(crate::proxy::registry::ProviderRegistry::new());
    registry.register_image_provider_named("timed", Arc::new(timed)).await;
    registry.register_image_provider_named("untimed", Arc::new(untimed)).await;
    let cache = Arc::new(crate::proxy::cache::GenerationCache::new(&crate::config::CacheGlobalConfig::default()));
    let router = ProxyRouter::new(registry, cache, Arc::new(config));
    let schema = row("mock/image-gen");
    let request: ImageGenerationRequest = serde_json::from_value(serde_json::json!({ "model": "mock/image-gen", "prompt": "x" })).unwrap();
    let extras = crate::api::middleware::validator::image_extras(&schema, &request);
    let materialized = MaterializedRequest { refs: vec![] };
    for _ in 0..4 {
        router.generate_image(&schema, &request.base, &extras, &materialized, OrgCredentials::default(), None).await.unwrap();
    }
    assert!(tried.load(std::sync::atomic::Ordering::SeqCst) > 0, "four requests, and it was never asked");
}

/// The operator takes a key out of the settings while a request is under way: the request still counts on it, and the pool has
/// only the one that turned the request down already. Given that one again, the request is at its end.
#[tokio::test]
async fn a_key_that_comes_round_again_ends_the_search_for_another() {
    let router =
        routed("fal/flux-dev", &["fal"], &[("fal", serde_json::json!({ "api_keys": "taken-out,refused", "api_base": "http://127.0.0.1:9" }))], 5).await;
    let mut ring = router.ring_of("fal", "fal/flux-dev", &OrgCredentials::default(), None).await;
    let left = crate::providers::ApiKeyPool::new(vec![crate::types::ApiKeyEntry { key: "refused".into(), weight: 1, label: None }]);
    let job = ring.next();
    let mut calls = 0;
    loop {
        ring.choose(&job);
        job.scope(async { left.next().len() }).await;
        calls += 1;
        let refusal = ProviderError::RequestFailed { message: "Invalid key".into(), status_code: Some(401), provider_error: None, retryable: false };
        if !router.turned_down(&mut ring, &job, crate::providers::KeyTrouble::Refused, refusal).await {
            break;
        }
        assert!(calls < 9, "it asks on and on");
    }
    assert_eq!(calls, 2);
    assert!(ring.told().is_some(), "what the vendor said is the answer");
}
