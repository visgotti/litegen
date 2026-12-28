use super::*;
use crate::providers::Model3dFile;
use crate::proxy::storage::LocalModel3dStorage;
use crate::types::Model3dAssetKind;

fn mesh_file() -> Model3dFile {
    Model3dFile {
        kind: Model3dAssetKind::Mesh,
        format: "glb".into(),
        content_type: "model/gltf-binary".into(),
        bytes: b"glTF\x02\x00\x00\x00fake".to_vec(),
        polycount: Some(12),
        width: None,
        height: None,
        manifest: None,
        source_url: None,
        size_bytes: None,
    }
}

#[test]
fn keeping_nothing_lists_the_vendors_3d_files_and_refuses_one_without_a_link() {
    let mut mesh = mesh_file();
    mesh.source_url = Some("https://cdn.vendor.example/a/model.GLB?sig=1".into());
    let mut preview = preview_file();
    preview.source_url = Some("https://cdn.vendor.example/a/preview.png".into());
    let assets = keep_nothing_model3d_assets(&[mesh.clone(), preview]).expect("both have links");
    assert_eq!(assets.len(), 2);
    assert_eq!(assets[0].url, "https://cdn.vendor.example/a/model.GLB?sig=1");
    assert_eq!(assets[0].format, "glb", "the format is normalised, the link is not");
    assert!(assets.iter().all(|a| !a.kept && a.size_bytes.is_none() && a.sha256.is_none() && a.scene.is_none()));
    mesh.source_url = None;
    assert!(keep_nothing_model3d_assets(&[mesh.clone()]).unwrap_err().contains("keeps nothing"));
    mesh.source_url = Some("javascript:alert(1)".into());
    assert!(keep_nothing_model3d_assets(&[mesh]).is_err(), "only http(s) links are handed out");
}

/// A file whose link was checked instead of downloaded carries the size
/// its host reported, and a job that keeps nothing hands that size out.
#[test]
fn keeping_nothing_hands_out_the_size_the_link_check_found() {
    let mut mesh = mesh_file();
    mesh.source_url = Some("https://cdn.vendor.example/a/model.glb?sig=1".into());
    mesh.bytes = Vec::new();
    mesh.size_bytes = Some(7_340_032);
    let assets = keep_nothing_model3d_assets(&[mesh]).expect("a link");
    assert_eq!(assets[0].size_bytes, Some(7_340_032));
}

fn preview_file() -> Model3dFile {
    Model3dFile {
        kind: Model3dAssetKind::Preview,
        format: "png".into(),
        content_type: "image/png".into(),
        bytes: b"\x89PNG\r\n\x1a\n".to_vec(),
        polycount: None,
        width: Some(512),
        height: Some(512),
        manifest: None,
        source_url: None,
        size_bytes: None,
    }
}

/// A router whose job `id` is the finished Tripo rig of
/// `TripoModel3dProvider::finished_rig_for_tests`, with its row in `db`.
async fn tripo_job(
    db: &Arc<dyn crate::db::DatabaseStore>,
    tripo: crate::providers::model3d::tripo::TripoModel3dProvider,
    id: &str,
) -> (Arc<crate::proxy::registry::ProviderRegistry>, ProxyRouter) {
    tripo_job_planned(db, tripo, id, crate::proxy::model3d_deliver::DeliveryPlan::default()).await
}

/// [`tripo_job`], its delivery planned as `delivery`.
async fn tripo_job_planned(
    db: &Arc<dyn crate::db::DatabaseStore>,
    tripo: crate::providers::model3d::tripo::TripoModel3dProvider,
    id: &str,
    delivery: crate::proxy::model3d_deliver::DeliveryPlan,
) -> (Arc<crate::proxy::registry::ProviderRegistry>, ProxyRouter) {
    let registry = Arc::new(crate::proxy::registry::ProviderRegistry::new());
    let provider: Arc<dyn crate::providers::Model3dProvider> = Arc::new(tripo);
    registry.register_mock_model3d(provider.clone()).await;
    let router = ProxyRouter::new(
        registry.clone(),
        Arc::new(crate::proxy::cache::GenerationCache::new(&crate::config::CacheGlobalConfig::default())),
        Arc::new(crate::config::AppConfig::default()),
    );
    router.model3d_jobs.write().await.insert(
        id.to_string(),
        Model3dJob {
            handle: Model3dGenerationHandle {
                provider_job_id: "rig-1".into(),
                provider: "mock".into(),
                model: "tripo/rig".into(),
                stage_context: Some(serde_json::json!({ "task_id": "rig-1" })),
            },
            usage: None,
            delivery,
            provider,
            key: Default::default(),
            created: chrono::Utc::now().timestamp(),
        },
    );
    db.insert_generation(id, None, "tripo/rig", "mock", "model3d", Some("rig-1"), 0.0, None, None).await.unwrap();
    (registry, router)
}

fn local_store() -> Arc<dyn crate::proxy::storage::ImageStorage> {
    Arc::new(LocalModel3dStorage::new(crate::util::test_folders::a_folder(), "https://assets.test".into()))
}

/// Review 2026-11-11 P5: a client's poll that does not hold the delivery
/// downloads nothing.
#[tokio::test]
async fn a_client_poll_downloads_nothing_while_another_observer_delivers() {
    use crate::providers::model3d::tripo::TripoModel3dProvider;
    let db: Arc<dyn crate::db::DatabaseStore> = Arc::new(crate::db::SqliteDatabase::connect("sqlite::memory:").await.unwrap());
    let (server, tripo) = TripoModel3dProvider::finished_rig_for_tests().await;
    let (_registry, router) = tripo_job(&db, tripo, "g-tripo").await;
    assert!(db.lease_generation_work("g-tripo", "delivery", "elsewhere", chrono::Duration::minutes(5)).await.unwrap());

    let resp = router.get_model3d_status("g-tripo", Some(local_store()), None, &db).await.unwrap();
    assert_eq!(resp.status, GenerationStatus::Processing, "{resp:?}");
    let n = TripoModel3dProvider::rig_downloads_for_tests(&server).await;
    assert_eq!(n, 0, "the mesh was downloaded {n} time(s) while another observer held the delivery");
}

/// Review 2026-11-11 P5: the client's poll and the poller both see the job
/// finish; only the one that delivers it downloads it.
#[tokio::test]
async fn a_finished_job_is_downloaded_once_by_the_observer_that_delivers_it() {
    use crate::providers::model3d::tripo::TripoModel3dProvider;
    let db: Arc<dyn crate::db::DatabaseStore> = Arc::new(crate::db::SqliteDatabase::connect("sqlite::memory:").await.unwrap());
    let (server, tripo) = TripoModel3dProvider::finished_rig_for_tests().await;
    let (registry, router) = tripo_job(&db, tripo, "g-tripo").await;
    let store = local_store();

    let (client, _) = tokio::join!(
        router.get_model3d_status_claimed(crate::proxy::delivery_lease::Delivery { db: &db, id: "g-tripo", org_id: None }, Some(store.clone()), None),
        crate::proxy::poller::poll_once(&db, &registry, None, crate::config::Mode::SingleTenant, &store),
    );
    let Polled3d { resp: client, claim, .. } = client.expect("the client's poll answers");
    if client.status == GenerationStatus::Completed {
        // The client won: its handler writes the outcome while it holds
        // the claim, as here.
        let url = client.mesh().map(|m| m.url.clone());
        db.update_generation_if_active("g-tripo", "completed", 100, url.as_deref(), None, Some(chrono::Utc::now()), None).await.unwrap();
    }
    drop(claim);
    let n = TripoModel3dProvider::rig_downloads_for_tests(&server).await;
    assert_eq!(n, 1, "the finished job's mesh was downloaded {n} times; only the observer that delivers it should");
    let row = db.get_generation("g-tripo").await.unwrap().unwrap();
    assert_eq!(row.status, GenerationStatus::Completed, "{:?}", row.error_message);
}

/// A client's poll of a finished job that keeps nothing hands out the
/// vendor's own link with the file's size, and downloads nothing: the
/// delivery gate says links only, so Tripo's adapter checks the link with
/// a one-byte GET. The poll still holds the delivery claim, so its
/// handler alone writes the outcome.
#[tokio::test]
async fn a_client_poll_of_a_job_that_keeps_nothing_checks_its_links_and_downloads_nothing() {
    use crate::providers::model3d::tripo::TripoModel3dProvider;
    let db: Arc<dyn crate::db::DatabaseStore> = Arc::new(crate::db::SqliteDatabase::connect("sqlite::memory:").await.unwrap());
    let (server, tripo) = TripoModel3dProvider::finished_rig_for_tests().await;
    let plan = crate::proxy::model3d_deliver::DeliveryPlan { requested_formats: vec!["glb".into()], keep_nothing: true, ..Default::default() };
    let (_registry, router) = tripo_job_planned(&db, tripo, "g-tripo-kn", plan).await;

    let Polled3d { resp, claim, stored, .. } = router
        .get_model3d_status_claimed(crate::proxy::delivery_lease::Delivery { db: &db, id: "g-tripo-kn", org_id: None }, Some(local_store()), None)
        .await
        .unwrap();
    assert!(stored.is_empty(), "the vendor's own file is not litegen's to delete: {stored:?}");
    assert_eq!(resp.status, GenerationStatus::Completed, "{:?}", resp.error);
    let mesh = resp.mesh().expect("the mesh");
    assert_eq!(mesh.url, format!("{}/files/rigged.glb", server.uri()), "Tripo's own link");
    assert!(!mesh.kept);
    let size = crate::providers::model3d::glb::generate_cube_glb("a rig").len() as u64;
    assert_eq!(mesh.size_bytes, Some(size), "the size the link check found");
    assert!(claim.is_some(), "the poll that delivers the job holds its claim");
    let ranges = TripoModel3dProvider::rig_ranges_for_tests(&server).await;
    assert_eq!(ranges, [Some("bytes=0-0".to_string())], "one one-byte GET, and no download");
}

/// Timing, run alone: a mesh, up to 128 MiB, is hashed off the
/// async workers as it is stored.
#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn hashing_a_stored_mesh_leaves_the_runtime_free() {
    let mesh = crate::providers::Model3dFile { bytes: vec![7u8; 32 * 1024 * 1024], ..mesh_file() };
    let started = std::time::Instant::now();
    let sha256 = sha256_hex(&mesh.bytes);
    let alone = started.elapsed();
    assert!(alone >= std::time::Duration::from_millis(200), "too light to show a stall: {alone:?}");
    let store = local_store();
    let (assets, stall) = crate::util::blocking::longest_stall_while(async move {
        rehost_model3d_files(&store, &crate::store::FileNames::tagged_t("litegen/3d/litegen-3d-big"), vec![mesh]).await.unwrap()
    })
    .await;
    assert_eq!(assets[0].sha256.as_deref(), Some(sha256.as_str()));
    assert!(stall < alone / 4, "the runtime stalled {stall:?} while storing it (the hash alone takes {alone:?})");
}

#[tokio::test]
async fn rehost_writes_each_file_under_its_name_and_returns_absolute_urls() {
    let store: Arc<dyn crate::proxy::storage::ImageStorage> =
        Arc::new(LocalModel3dStorage::new(crate::util::test_folders::a_folder(), "https://cdn.example.com".into()));

    let assets = rehost_model3d_files(&store, &crate::store::FileNames::tagged_t("litegen/3d/litegen-3d-42"), vec![mesh_file(), preview_file()]).await.unwrap();

    assert_eq!(assets.len(), 2);
    let mesh = assets.iter().find(|a| a.kind == Model3dAssetKind::Mesh).unwrap();
    assert_eq!(mesh.url, "https://cdn.example.com/v1/models3d/assets/litegen/3d/litegen-3d-42/model-t.glb");
    assert_eq!(mesh.format, "glb");
    assert_eq!(mesh.polycount, Some(12));
    assert_eq!(mesh.size_bytes, Some(mesh_file().bytes.len() as u64));

    let preview = assets.iter().find(|a| a.kind == Model3dAssetKind::Preview).unwrap();
    assert!(preview.url.ends_with("/litegen-3d-42/preview-t.png"), "got {}", preview.url);
    assert_eq!(preview.width, Some(512));
    assert_eq!(preview.polycount, None);

    for a in &assets {
        assert!(a.url.starts_with("https://"), "asset urls must be absolute: {}", a.url);
    }
}

#[tokio::test]
async fn rehost_numbers_multiple_files_of_the_same_kind() {
    let store: Arc<dyn crate::proxy::storage::ImageStorage> =
        Arc::new(LocalModel3dStorage::new(crate::util::test_folders::a_folder(), "https://cdn.example.com".into()));
    let mut a = preview_file();
    a.format = "png".into();
    let b = preview_file();
    let assets = rehost_model3d_files(&store, &crate::store::FileNames::tagged_t("litegen/3d/litegen-3d-7"), vec![mesh_file(), a, b]).await.unwrap();
    let urls: Vec<&str> = assets.iter().map(|x| x.url.as_str()).collect();
    assert_eq!(urls.len(), 3);
    assert_eq!(urls.iter().collect::<std::collections::HashSet<_>>().len(), 3, "keys must not collide: {urls:?}");
}

#[tokio::test]
async fn rehost_honours_a_per_app_path_prefix() {
    let store: Arc<dyn crate::proxy::storage::ImageStorage> =
        Arc::new(LocalModel3dStorage::new(crate::util::test_folders::a_folder(), "https://cdn.example.com".into()));
    let signer = crate::access::signing::LinkSigner::from_secrets_key(None);
    let names = crate::store::FileNames::of("g1", crate::store::MODEL3D_PATH_PREFIX, Some("/tenant-9/meshes/"), &signer);
    let assets = rehost_model3d_files(&store, &names, vec![mesh_file()]).await.unwrap();
    assert!(assets[0].url.contains("/tenant-9/meshes/g1/model-"), "got {}", assets[0].url);
}

/// A package is stored as `package_<container>.zip`, beside the mesh of
/// the same container, and lists the container as its format.
#[tokio::test]
async fn rehost_stores_a_package_as_a_zip_named_for_its_container() {
    let store: Arc<dyn crate::proxy::storage::ImageStorage> =
        Arc::new(LocalModel3dStorage::new(crate::util::test_folders::a_folder(), "https://cdn.example.com".into()));
    let mut obj = mesh_file();
    obj.format = "obj".into();
    let package = |format: &str| Model3dFile {
        kind: Model3dAssetKind::Package,
        format: format.into(),
        content_type: "application/zip".into(),
        bytes: b"PK\x03\x04 a zip".to_vec(),
        ..mesh_file()
    };
    let assets = rehost_model3d_files(&store, &crate::store::FileNames::tagged_t("litegen/3d/g3"), vec![obj, package("obj"), package("dae")]).await.unwrap();
    let urls: Vec<&str> = assets.iter().map(|a| a.url.as_str()).collect();
    assert!(urls[0].ends_with("/g3/model-t.obj"), "{urls:?}");
    assert!(urls[1].ends_with("/g3/package_obj-t.zip"), "{urls:?}");
    assert!(urls[2].ends_with("/g3/package_dae-t.zip"), "{urls:?}");
    assert_eq!((assets[1].kind, assets[1].format.as_str()), (Model3dAssetKind::Package, "obj"));
    assert_eq!(assets[1].sha256.as_deref(), Some(sha256_hex(b"PK\x03\x04 a zip").as_str()));
}

// ─── The instance that submitted a job is the one that polls it ─────────

async fn test_db() -> Arc<dyn crate::db::DatabaseStore> {
    Arc::new(crate::db::sqlite::SqliteDatabase::connect("sqlite::memory:").await.unwrap())
}

async fn router_with_operator_fal(server: &wiremock::MockServer) -> ProxyRouter {
    let mut config = crate::config::AppConfig::default();
    config.providers.insert("fal".into(), serde_json::from_value(serde_json::json!({ "api_key": "operator-key", "api_base": server.uri() })).unwrap());
    let registry = Arc::new(crate::proxy::registry::ProviderRegistry::new());
    registry.init_from_config(&config).await;
    ProxyRouter::new(registry, Arc::new(crate::proxy::cache::GenerationCache::new(&crate::config::CacheGlobalConfig::default())), Arc::new(config))
}

fn trellis() -> crate::capabilities::ModelSchema {
    crate::capabilities::CapabilityRegistry::shipped().get("fal/trellis").unwrap().clone()
}

fn org_key() -> crate::providers::ProviderCredentials {
    crate::providers::ProviderCredentials { api_key: Some("org-key".into()), ..Default::default() }
}

async fn submit_byo(router: &ProxyRouter) -> Model3dGenerationResponse {
    let base = crate::types::BaseGenerationRequest {
        prompt: String::new(),
        model: "fal/trellis".into(),
        n: 1,
        negative_prompt: None,
        seed: None,
        reference_images: vec![],
        strict: true,
        extra: None,
        metadata: None,
    };
    let extras = crate::providers::Model3dExtras {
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
    let refs = crate::proxy::materializer::MaterializedRequest {
        refs: vec![crate::proxy::materializer::MaterializedRef {
            role: "init".into(),
            form: crate::proxy::materializer::MaterializedRefForm::Url("https://example.com/robot.png".into()),
            time_s: None,
        }],
    };
    router.generate_model3d(&trellis(), &base, &extras, &refs, Some(org_key())).await.expect("submit")
}

#[tokio::test]
async fn a_byo_job_is_polled_with_the_credential_that_submitted_it() {
    // Polling through the platform-default instance asked fal about an org's
    // job with the OPERATOR's key, so `GET /v1/models3d/{id}` could never
    // advance a BYO job. fal knows a request only under the key that made it.
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};
    let server = MockServer::start().await;
    let job = format!("{}/fal-ai/trellis/requests/byo-1", server.uri());
    Mock::given(method("POST"))
        .and(path("/fal-ai/trellis"))
        .and(header("authorization", "Key org-key"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "request_id": "byo-1", "status_url": format!("{job}/status"), "response_url": job,
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/fal-ai/trellis/requests/byo-1/status"))
        .and(header("authorization", "Key org-key"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({ "status": "IN_PROGRESS" })))
        .mount(&server)
        .await;

    let router = router_with_operator_fal(&server).await;
    let submitted = submit_byo(&router).await;
    let polled = router.get_model3d_status(&submitted.id, None, None, &test_db().await).await.expect("polled with the org key");
    assert_eq!(polled.status, GenerationStatus::Processing);
    assert_eq!(polled.created, submitted.created, "`created` is the submit time on every poll");

    for r in server.received_requests().await.unwrap() {
        assert_eq!(r.headers.get("authorization").unwrap(), "Key org-key", "{} went out under another key", r.url);
    }
}

#[tokio::test]
async fn forgetting_a_job_hands_back_what_cancels_it_at_the_vendor() {
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/fal-ai/trellis"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({ "request_id": "byo-2" })))
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path("/fal-ai/trellis/requests/byo-2/cancel"))
        .and(header("authorization", "Key org-key"))
        .respond_with(ResponseTemplate::new(202).set_body_json(serde_json::json!({ "status": "CANCELLATION_REQUESTED" })))
        .mount(&server)
        .await;

    let router = router_with_operator_fal(&server).await;
    let submitted = submit_byo(&router).await;
    let (handle, provider) = router.forget_model3d_job(&submitted.id).await.expect("tracked");
    assert_eq!(provider.cancel(&handle).await.unwrap(), crate::providers::CancelOutcome::Requested);
    assert!(router.forget_model3d_job(&submitted.id).await.is_none(), "forgotten once");
    assert!(matches!(router.get_model3d_status(&submitted.id, None, None, &test_db().await).await, Err(ProxyError::NotFound(_))));
}

// ─── A submit that times out is never sent again ─────────────────────────

/// Counts submits and never answers, like a vendor that accepted the job
/// but whose reply never arrives.
struct NeverAnswers(Arc<std::sync::atomic::AtomicUsize>);

#[async_trait::async_trait]
impl crate::providers::Model3dProvider for NeverAnswers {
    fn name(&self) -> &str {
        "mock"
    }
    fn configure(&mut self, _c: crate::providers::ProviderInstanceConfig) {}
    fn is_configured(&self) -> bool {
        true
    }
    async fn generate(
        &self,
        _m: &crate::capabilities::ModelSchema,
        _b: &crate::types::BaseGenerationRequest,
        _e: &crate::providers::Model3dExtras,
        _r: &crate::proxy::materializer::MaterializedRequest,
    ) -> Result<crate::providers::Model3dGenerationHandle, crate::providers::ProviderError> {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        tokio::time::sleep(std::time::Duration::from_secs(3600)).await;
        unreachable!("the router times the submit out first")
    }
    async fn poll_status(
        &self,
        _h: &crate::providers::Model3dGenerationHandle,
    ) -> Result<crate::providers::Model3dGenerationPollResult, crate::providers::ProviderError> {
        unreachable!()
    }
    async fn check_key(&self) -> crate::providers::KeyCheck {
        unreachable!()
    }
}

#[tokio::test(start_paused = true)]
async fn a_timed_out_3d_submit_is_not_resubmitted() {
    // The vendor may already have queued (and will bill) the first submit;
    // resubmitting would start more jobs that nothing tracks.
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let registry = Arc::new(crate::proxy::registry::ProviderRegistry::new());
    registry.register_mock_model3d(Arc::new(NeverAnswers(calls.clone()))).await;
    let router = ProxyRouter::new(
        registry,
        Arc::new(crate::proxy::cache::GenerationCache::new(&crate::config::CacheGlobalConfig::default())),
        Arc::new(crate::config::AppConfig::default()),
    );
    let schema = crate::capabilities::ModelSchema {
        id: "mock/slow-3d".into(),
        provider: "mock".into(),
        media_type: crate::capabilities::MediaType::Model3d,
        task: Default::default(),
        native_orientation: None,
        preserves_unmasked: None,
        display_name: "slow".into(),
        description: String::new(),
        docs_url: None,
        needs_setting: None,
        pricing: crate::capabilities::ModelPricing { base_cost_usd: 0.0, variable_pricing: Vec::new(), markup_percent: None },
        capabilities: crate::capabilities::ModelCapabilityFlags { text_to_3d: true, ..Default::default() },
        prompt: crate::capabilities::PromptSpec { required: true, min_length: None, max_length: None, required_for_text_to_video: false },
        params: Default::default(),
        ref_inputs: None,
        extra_allowlist: vec![],
        extra_params: Default::default(),
        litegen_params: Default::default(),
        tags: vec![],
        deprecated_at: None,
        retires_at: None,
        replaced_by: None,
        status: Default::default(),
    };
    let base = crate::types::BaseGenerationRequest {
        prompt: "a fox".into(),
        model: "mock/slow-3d".into(),
        n: 1,
        negative_prompt: None,
        seed: None,
        reference_images: vec![],
        strict: true,
        extra: None,
        metadata: None,
    };
    let extras = crate::providers::Model3dExtras {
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
    let refs = crate::proxy::materializer::MaterializedRequest { refs: vec![] };

    let out = router.generate_model3d(&schema, &base, &extras, &refs, None).await;
    assert!(matches!(out, Err(ProxyError::VendorTimeout { .. })), "{:?}", out.err());
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1, "a timed-out submit must not be sent again");
}

/// A vendor whose free preflight is down.
struct PreflightOutage;

#[async_trait::async_trait]
impl crate::providers::Model3dProvider for PreflightOutage {
    fn name(&self) -> &str {
        "mock"
    }
    fn configure(&mut self, _c: crate::providers::ProviderInstanceConfig) {}
    fn is_configured(&self) -> bool {
        true
    }
    async fn preflight(
        &self,
        _m: &crate::capabilities::ModelSchema,
        _e: &crate::providers::Model3dExtras,
    ) -> Result<crate::providers::Preflight, crate::providers::ProviderError> {
        Err(crate::providers::ProviderError::RequestFailed {
            message: "rig-check answered HTTP 503".into(),
            status_code: Some(503),
            provider_error: None,
            retryable: true,
        })
    }
    async fn generate(
        &self,
        _m: &crate::capabilities::ModelSchema,
        _b: &crate::types::BaseGenerationRequest,
        _e: &crate::providers::Model3dExtras,
        _r: &crate::proxy::materializer::MaterializedRequest,
    ) -> Result<crate::providers::Model3dGenerationHandle, crate::providers::ProviderError> {
        unreachable!("a failed preflight submits nothing")
    }
    async fn poll_status(
        &self,
        _h: &crate::providers::Model3dGenerationHandle,
    ) -> Result<crate::providers::Model3dGenerationPollResult, crate::providers::ProviderError> {
        unreachable!()
    }
    async fn check_key(&self) -> crate::providers::KeyCheck {
        unreachable!()
    }
}

/// The preflight bills nothing (3D doc §3B) and a request no deployment
/// was asked to run reached no vendor, so neither failure spends an
/// `Idempotency-Key`: the client's retry runs again instead of replaying
/// the failure for 24 hours.
#[tokio::test]
async fn a_failed_preflight_or_an_unattempted_request_never_reached_a_billed_call() {
    assert!(!ProxyError::AllDeploymentsFailed { model: "m".into(), last_error: None }.reached_vendor());
    let registry = Arc::new(crate::proxy::registry::ProviderRegistry::new());
    registry.register_mock_model3d(Arc::new(PreflightOutage)).await;
    let router = ProxyRouter::new(
        registry,
        Arc::new(crate::proxy::cache::GenerationCache::new(&crate::config::CacheGlobalConfig::default())),
        Arc::new(crate::config::AppConfig::default()),
    );
    let schema = crate::capabilities::ModelSchema {
        id: "mock/rig-3d".into(),
        provider: "mock".into(),
        media_type: crate::capabilities::MediaType::Model3d,
        task: Default::default(),
        native_orientation: None,
        preserves_unmasked: None,
        display_name: "rig".into(),
        description: String::new(),
        docs_url: None,
        needs_setting: None,
        pricing: crate::capabilities::ModelPricing { base_cost_usd: 0.0, variable_pricing: Vec::new(), markup_percent: None },
        capabilities: Default::default(),
        prompt: crate::capabilities::PromptSpec { required: false, min_length: None, max_length: None, required_for_text_to_video: false },
        params: Default::default(),
        ref_inputs: None,
        extra_allowlist: vec![],
        extra_params: Default::default(),
        litegen_params: Default::default(),
        tags: vec![],
        deprecated_at: None,
        retires_at: None,
        replaced_by: None,
        status: Default::default(),
    };
    let extras = crate::providers::Model3dExtras {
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
    let err = router.preflight_model3d(&schema, &extras, &OrgCredentials::default()).await.unwrap_err();
    assert!(!err.reached_vendor(), "{err:?}");
    assert_eq!(err.status_code(), 502, "a retryable outage: {err:?}");
}
