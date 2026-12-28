//! The first poll of a client (`GET /v1/models3d/{id}`, `GET /v1/videos/{id}`)
//! to see its job finished delivers it, though the client hangs up meanwhile.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use super::super::*;
use crate::capabilities::{CapabilityRegistry, ModelSchema};
use crate::config::{AppConfig, CacheGlobalConfig};
use crate::db::sqlite::SqliteDatabase;
use crate::providers::{
    AlwaysFetch, Fetch, FetchGate, KeyCheck, Model3dExtras, Model3dFile, Model3dGenerationHandle, Model3dGenerationPollResult, Model3dProvider, ProviderError,
    ProviderInstanceConfig, VideoExtras, VideoGenerationHandle, VideoGenerationPollResult, VideoProvider,
};
use crate::proxy::cache::GenerationCache;
use crate::proxy::materializer::{MaterializedRequest, Materializer};
use crate::proxy::registry::ProviderRegistry;
use crate::proxy::router::ProxyRouter;
use axum::body::Body;
use axum::http::Request;
use tower::ServiceExt;

/// A vendor whose jobs are done, and that hands their file over in the poll,
/// as Tripo and Bedrock do. A download takes a while, and is counted.
#[derive(Default)]
struct SlowVendor {
    downloads: AtomicUsize,
}

impl SlowVendor {
    /// Whether it is this observer's turn: then the file has been downloaded.
    async fn download(&self, gate: &dyn FetchGate) -> bool {
        if gate.ask().await == Fetch::StandAside {
            return false;
        }
        self.downloads.fetch_add(1, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(300)).await;
        true
    }
    fn downloads(&self) -> usize {
        self.downloads.load(Ordering::SeqCst)
    }
}

#[async_trait::async_trait]
impl VideoProvider for SlowVendor {
    fn name(&self) -> &str {
        "mock"
    }
    fn configure(&mut self, _c: ProviderInstanceConfig) {}
    fn is_configured(&self) -> bool {
        true
    }
    async fn generate(
        &self,
        m: &ModelSchema,
        _b: &BaseGenerationRequest,
        _e: &VideoExtras,
        _r: &MaterializedRequest,
    ) -> Result<VideoGenerationHandle, ProviderError> {
        Ok(VideoGenerationHandle { provider_job_id: "job-1".into(), provider: "mock".into(), model: m.id.clone() })
    }
    async fn poll_status(&self, h: &VideoGenerationHandle) -> Result<VideoGenerationPollResult, ProviderError> {
        VideoProvider::poll_status_gated(self, h, &AlwaysFetch).await
    }
    async fn poll_status_gated(&self, _h: &VideoGenerationHandle, gate: &dyn FetchGate) -> Result<VideoGenerationPollResult, ProviderError> {
        if !self.download(gate).await {
            return Ok(crate::providers::video::standing_aside());
        }
        Ok(VideoGenerationPollResult {
            status: GenerationStatus::Completed,
            progress: 100,
            video_data: Some(crate::providers::VideoData::Bytes(b"a clip".to_vec())),
            content_type: Some("video/mp4".into()),
            ..crate::providers::video::standing_aside()
        })
    }
    async fn check_key(&self) -> KeyCheck {
        KeyCheck::accepted("ok")
    }
}

#[async_trait::async_trait]
impl Model3dProvider for SlowVendor {
    fn name(&self) -> &str {
        "mock"
    }
    fn configure(&mut self, _c: ProviderInstanceConfig) {}
    fn is_configured(&self) -> bool {
        true
    }
    async fn generate(
        &self,
        m: &ModelSchema,
        _b: &BaseGenerationRequest,
        _e: &Model3dExtras,
        _r: &MaterializedRequest,
    ) -> Result<Model3dGenerationHandle, ProviderError> {
        Ok(Model3dGenerationHandle { provider_job_id: "job-1".into(), provider: "mock".into(), model: m.id.clone(), stage_context: None })
    }
    async fn poll_status(&self, h: &Model3dGenerationHandle) -> Result<Model3dGenerationPollResult, ProviderError> {
        Model3dProvider::poll_status_gated(self, h, &AlwaysFetch).await
    }
    async fn poll_status_gated(&self, _h: &Model3dGenerationHandle, gate: &dyn FetchGate) -> Result<Model3dGenerationPollResult, ProviderError> {
        if !self.download(gate).await {
            return Ok(Model3dGenerationPollResult::standing_aside(Default::default()));
        }
        let mut done = Model3dGenerationPollResult::at(GenerationStatus::Completed, 100, Default::default());
        done.files.push(Model3dFile {
            kind: crate::types::Model3dAssetKind::Mesh,
            format: "glb".into(),
            content_type: "model/gltf-binary".into(),
            bytes: crate::providers::model3d::glb::generate_cube_glb("a crate"),
            polycount: None,
            width: None,
            height: None,
            manifest: None,
            source_url: None,
            size_bytes: None,
        });
        Ok(done)
    }
    async fn check_key(&self) -> KeyCheck {
        KeyCheck::accepted("ok")
    }
}

/// The two families' routes over `vendor`, keeping files in `dir`.
async fn app_over(vendor: Arc<SlowVendor>, dir: &std::path::Path) -> axum::Router {
    use axum::routing::{get, post};
    let registry = Arc::new(ProviderRegistry::new());
    registry.register_mock_video(vendor.clone()).await;
    registry.register_mock_model3d(vendor).await;
    let mut config = AppConfig::default();
    config.image_storage.local_dir = Some(dir.display().to_string());
    let router = Arc::new(ProxyRouter::new(registry, Arc::new(GenerationCache::new(&CacheGlobalConfig::default())), Arc::new(config)));
    let state = Arc::new(AppState {
        router,
        db: Arc::new(SqliteDatabase::connect("sqlite::memory:").await.unwrap()),
        master_key: None,
        registry: Arc::new(CapabilityRegistry::shipped()),
        materializer: Arc::new(Materializer::new()),
        rate_limiter: Arc::new(crate::api::middleware::rate_limit::RateLimiter::new()),
        in_flight: Arc::new(crate::api::middleware::backpressure::InFlightLimit::new(8)),
        oauth: crate::auth::oauth::OAuthConfig::default(),
        mode: crate::config::Mode::SingleTenant,
        secrets_key: None,
        dev: crate::config::DevFlags::default(),
        allow_password: true,
    });
    let auth_state = state.clone();
    axum::Router::new()
        .route("/v1/models3d/generations", post(generate_3d))
        .route("/v1/models3d/{id}", get(get_3d_status))
        .route("/v1/videos/generations", post(generate_video))
        .route("/v1/videos/{id}", get(get_video_status))
        .layer(axum::middleware::from_fn(move |req: axum::extract::Request, next: axum::middleware::Next| {
            let state = auth_state.clone();
            async move {
                let headers = req.headers().clone();
                crate::api::middleware::auth_middleware(headers, state, req, next).await
            }
        }))
        .with_state(state)
}

async fn answer(app: &axum::Router, request: Request<Body>) -> serde_json::Value {
    let resp = app.clone().oneshot(request).await.unwrap();
    let body = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap();
    serde_json::from_slice(&body).unwrap()
}

/// A client that hangs up while its poll downloads the finished
/// job's file finds the job completed later on, from that one download. The
/// download went with the connection, so an impatient client paid for one at
/// every poll and never saw the end of any.
async fn a_hung_up_poll_delivers(family: &str, model: &str) {
    let dir = tempfile::tempdir().unwrap();
    let vendor = Arc::new(SlowVendor::default());
    let app = app_over(vendor.clone(), dir.path()).await;
    let submit = Request::post(format!("/v1/{family}/generations"))
        .header("content-type", "application/json")
        .body(Body::from(serde_json::json!({ "model": model, "prompt": "a crate" }).to_string()))
        .unwrap();
    let submitted = answer(&app, submit).await;
    let id = submitted["id"].as_str().unwrap_or_else(|| panic!("{submitted}"));
    let poll = || answer(&app, Request::get(format!("/v1/{family}/{id}")).body(Body::empty()).unwrap());
    let runs = |seen: &serde_json::Value| matches!(seen["status"].as_str(), Some("pending" | "processing"));

    // One that finds no delivery slot free says so, and downloads nothing.
    while vendor.downloads() == 0 {
        tokio::select! {
            seen = poll() => assert!(runs(&seen), "{seen}"),
            () = async { while vendor.downloads() == 0 { tokio::time::sleep(Duration::from_millis(5)).await } } => {}
        }
    }

    let ended = async {
        loop {
            let seen = poll().await;
            if !runs(&seen) {
                return seen;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    let ended = tokio::time::timeout(Duration::from_secs(20), ended).await.expect("the job ends");
    assert_eq!(ended["status"], "completed", "{ended}");
    assert_eq!(vendor.downloads(), 1, "its file was downloaded again");
}

#[tokio::test]
async fn a_client_that_hangs_up_finds_its_mesh_at_a_later_poll() {
    a_hung_up_poll_delivers("models3d", "mock/mesh-3d").await;
}

#[tokio::test]
async fn a_client_that_hangs_up_finds_its_video_at_a_later_poll() {
    a_hung_up_poll_delivers("videos", "mock/video-gen").await;
}
