use super::*;
use crate::proxy::storage::{FileNames, ImageStorage, LocalModel3dStorage};
use crate::util::ssrf::CappedDownloadError;

/// Review 2026-11-11 P4: a video kept from its link reports the hash and
/// the media of what was stored, and leaves no spool file behind.
#[tokio::test]
async fn a_kept_video_reports_the_hash_and_media_of_what_was_stored() {
    use wiremock::{matchers::method, Mock, MockServer, ResponseTemplate};
    let gif = crate::providers::video::visual_mock::generate_sprite_gif(2.0, 4, true);
    let server = MockServer::start().await;
    Mock::given(method("GET")).respond_with(ResponseTemplate::new(200).set_body_raw(gif.clone(), "image/gif")).mount(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let store: Arc<dyn ImageStorage> = Arc::new(LocalModel3dStorage::new(dir.path(), "https://h".into()));
    let url = format!("{}/v.gif", server.uri());
    let Ok(kept) = rehost_video(&store, &FileNames::tagged_t("litegen/video/g"), None, Some(&url), None, true, false).await else { panic!("kept") };
    assert_eq!(kept.url, "https://h/v1/models3d/assets/litegen/video/g/video-t.gif");
    let a = &kept.asset;
    assert_eq!((a.format.as_str(), a.size_bytes, a.kept), ("gif", Some(gif.len() as u64), true));
    assert_eq!(a.sha256.as_deref(), Some(sha256_hex(&gif).as_str()));
    let media = crate::proxy::video_probe::probe(&gif);
    assert_eq!((a.width, a.height, a.duration_s, a.fps, a.has_audio), (media.width, media.height, media.duration_s, media.fps, media.has_audio));
    assert!(a.duration_s.is_some(), "the media was read: {a:?}");
    assert_eq!(std::fs::read(dir.path().join("litegen/video/g/video-t.gif")).unwrap(), gif);
    let left: Vec<_> = std::fs::read_dir(dir.path().join("litegen/.spool")).unwrap().flatten().collect();
    assert!(left.is_empty(), "the spool file is gone: {left:?}");

    // A download that fails leaves nothing in the spool either.
    let gone = format!("{}/missing", MockServer::start().await.uri());
    assert!(rehost_video(&store, &FileNames::tagged_t("litegen/video/g2"), None, Some(&gone), None, true, false).await.is_err());
    assert_eq!(std::fs::read_dir(dir.path().join("litegen/.spool")).unwrap().count(), 0);
}

/// Payloads review #3: a spool failure's text names no server path. A
/// keep that keeps failing ends at the reaper, which stores this text as
/// the generation's error for its caller to read; the path is the log's.
#[tokio::test]
async fn a_spool_failure_names_no_server_path() {
    let link = Some("http://127.0.0.1:9/v.mp4");
    // `litegen` is a file, so the spool directory under it can't be made.
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("litegen"), b"not a directory").unwrap();
    let store: Arc<dyn ImageStorage> = Arc::new(LocalModel3dStorage::new(dir.path(), "https://h".into()));
    let failed = rehost_video(&store, &FileNames::tagged_t("litegen/video/g"), None, link, None, true, false).await;
    let Err(RehostError::Transient(why)) = &failed else { panic!("a passing failure: {:?}", failed.as_ref().err()) };
    let root = dir.path().display().to_string();
    assert!(!why.contains(&root), "the spool directory's failure names a server path: {why}");

    // A spool directory litegen may not write in (not for root, whom no
    // mode stops: then this half can't be set up).
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let spool = dir.path().join("litegen/.spool");
        std::fs::create_dir_all(&spool).unwrap();
        std::fs::set_permissions(&spool, std::fs::Permissions::from_mode(0o555)).unwrap();
        if std::fs::File::create(spool.join("probe")).is_ok() {
            eprintln!("the spool's mode doesn't stop this user (root): the unwritable-spool half is skipped");
        } else {
            let store: Arc<dyn ImageStorage> = Arc::new(LocalModel3dStorage::new(dir.path(), "https://h".into()));
            let failed = rehost_video(&store, &FileNames::tagged_t("litegen/video/g"), None, link, None, true, false).await;
            let _ = std::fs::set_permissions(&spool, std::fs::Permissions::from_mode(0o755));
            let Err(RehostError::Transient(why)) = &failed else { panic!("a passing failure: {:?}", failed.as_ref().err()) };
            let root = dir.path().display().to_string();
            assert!(!why.contains(&root), "the spool file's failure names a server path: {why}");
        }
        let _ = std::fs::set_permissions(&spool, std::fs::Permissions::from_mode(0o755));
    }
}

/// A store that counts what it keeps, by bytes or by file.
struct Counting {
    inner: Arc<dyn ImageStorage>,
    puts: std::sync::atomic::AtomicUsize,
}

#[async_trait::async_trait]
impl ImageStorage for Counting {
    async fn put(&self, key: &str, bytes: &bytes::Bytes, content_type: &str) -> Result<String, crate::proxy::storage::ImageStoreError> {
        self.puts.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.inner.put(key, bytes, content_type).await
    }
    async fn put_file(&self, key: &str, path: &std::path::Path, content_type: &str) -> Result<String, crate::proxy::storage::ImageStoreError> {
        self.puts.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.inner.put_file(key, path, content_type).await
    }
    async fn delete(&self, key: &str) -> Result<(), crate::proxy::storage::ImageStoreError> {
        self.inner.delete(key).await
    }
}

/// Review 2026-11-11 P4: the client's poll and the poller both see the
/// video finish; one of them keeps it, and the row completes.
#[tokio::test]
async fn two_observers_keep_a_finished_video_exactly_once() {
    use crate::providers::VideoProvider;
    let db: Arc<dyn crate::db::DatabaseStore> = Arc::new(crate::db::SqliteDatabase::connect("sqlite::memory:").await.unwrap());
    let mut mock = crate::providers::video::mock::MockVideoProvider::new();
    mock.configure(crate::providers::ProviderInstanceConfig::default());
    let provider: Arc<dyn VideoProvider> = Arc::new(mock);
    let registry = Arc::new(crate::proxy::registry::ProviderRegistry::new());
    registry.register_mock_video(provider.clone()).await;
    let router = ProxyRouter::new(
        registry.clone(),
        Arc::new(crate::proxy::cache::GenerationCache::new(&crate::config::CacheGlobalConfig::default())),
        Arc::new(crate::config::AppConfig::default()),
    );
    let id = "g-vid-twice";
    let handle = VideoGenerationHandle { provider_job_id: "mock-video-job-1".into(), provider: "mock".into(), model: "mock/video-gen".into() };
    router.video_jobs.write().await.insert(
        id.into(),
        VideoJob { handle, model: "mock/video-gen".into(), usage: None, provider, key: Default::default(), submitted: tokio::time::Instant::now() },
    );
    db.insert_generation(id, None, "mock/video-gen", "mock", "video", Some("mock-video-job-1"), 0.0, None, None).await.unwrap();
    let counting =
        Arc::new(Counting { inner: Arc::new(LocalModel3dStorage::new(crate::util::test_folders::a_folder(), "https://h".into())), puts: Default::default() });
    let store: Arc<dyn ImageStorage> = counting.clone();

    let (client, _) = tokio::join!(
        router.get_video_status_claimed(crate::proxy::delivery_lease::Delivery { db: &db, id, org_id: None }, Some(store.clone()), None, true),
        crate::proxy::poller::poll_once(&db, &registry, None, crate::config::Mode::SingleTenant, &store),
    );
    let PolledVideo { resp: client, assets, claim, .. } = client.expect("the client's poll answers");
    if client.status == GenerationStatus::Completed {
        // The client won: its handler writes the outcome while it holds
        // the claim, as here.
        assert!(claim.is_some());
        db.update_generation_if_active(id, "completed", 100, client.video_url.as_deref(), None, Some(chrono::Utc::now()), assets.as_ref()).await.unwrap();
    } else {
        assert_eq!(client.status, GenerationStatus::Processing, "{client:?}");
        assert!(client.video_url.is_none());
    }
    drop(claim);
    assert_eq!(counting.puts.load(std::sync::atomic::Ordering::SeqCst), 1, "one observer kept the video");
    let row = db.get_generation(id).await.unwrap().unwrap();
    assert_eq!(row.status, GenerationStatus::Completed, "{:?}", row.error_message);
}

#[test]
fn download_failures_are_permanent_or_transient() {
    let permanent = |e: CappedDownloadError| matches!(download_failure(e), RehostError::Permanent(_));
    assert!(permanent(CappedDownloadError::Status(reqwest::StatusCode::NOT_FOUND)), "gone");
    assert!(permanent(CappedDownloadError::Status(reqwest::StatusCode::FORBIDDEN)), "needs the vendor's key");
    assert!(permanent(CappedDownloadError::TooLarge { bytes: 9, max: 1 }));
    assert!(!permanent(CappedDownloadError::Status(reqwest::StatusCode::SERVICE_UNAVAILABLE)));
    assert!(!permanent(CappedDownloadError::Status(reqwest::StatusCode::TOO_MANY_REQUESTS)));
    assert!(!permanent(CappedDownloadError::Status(reqwest::StatusCode::REQUEST_TIMEOUT)));
    assert!(!permanent(CappedDownloadError::Transport("connection reset".into())));
}

#[tokio::test]
async fn keeping_nothing_hands_out_the_vendor_link_and_stores_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let store: Arc<dyn ImageStorage> = Arc::new(LocalModel3dStorage::new(dir.path(), "http://127.0.0.1:4000".into()));
    let url = "https://cdn.vendor.example/out/clip.webm?sig=abc";
    let Ok(kept) = rehost_video(&store, &FileNames::tagged_t("litegen/video/g"), None, Some(url), Some("video/webm"), false, true).await else {
        panic!("a link to hand out")
    };
    assert_eq!((kept.url.as_str(), kept.asset.url.as_str()), (url, url));
    assert!(!kept.asset.kept, "litegen kept no copy");
    assert_eq!(kept.asset.format, "webm");
    assert!(kept.asset.size_bytes.is_none() && kept.asset.sha256.is_none(), "nothing was read");
    // Bytes and a link: the link, and still nothing written.
    let Ok(kept) = rehost_video(
        &store,
        &FileNames::tagged_t("litegen/video/g"),
        Some(crate::providers::VideoData::Bytes(b"GIF89a".to_vec())),
        Some("https://cdn.vendor.example/a"),
        Some("image/gif"),
        false,
        true,
    )
    .await
    else {
        panic!("the link")
    };
    assert_eq!(kept.asset.format, "gif");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0, "nothing written");
}

#[tokio::test]
async fn keeping_nothing_fails_a_video_without_an_http_link() {
    let dir = tempfile::tempdir().unwrap();
    let store: Arc<dyn ImageStorage> = Arc::new(LocalModel3dStorage::new(dir.path(), "http://127.0.0.1:4000".into()));
    match rehost_video(
        &store,
        &FileNames::tagged_t("litegen/video/g"),
        Some(crate::providers::VideoData::Bytes(b"GIF89a".to_vec())),
        None,
        Some("image/gif"),
        false,
        true,
    )
    .await
    {
        Err(RehostError::Permanent(why)) => assert!(why.contains("keeps nothing"), "{why}"),
        Err(RehostError::Transient(why)) => panic!("transient: {why}"),
        Ok(_) => panic!("bytes alone have no link to hand out"),
    }
    for url in [Some("javascript:alert(1)"), Some("/mock/video/1"), None] {
        assert!(
            matches!(rehost_video(&store, &FileNames::tagged_t("litegen/video/g"), None, url, None, false, true).await, Err(RehostError::Permanent(_))),
            "{url:?}"
        );
    }
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0, "nothing written");
}

#[tokio::test]
async fn nothing_to_keep_or_a_refused_url_is_permanent_and_a_lookup_or_store_failure_transient() {
    let dir = tempfile::tempdir().unwrap();
    let store: Arc<dyn ImageStorage> = Arc::new(LocalModel3dStorage::new(dir.path(), "http://127.0.0.1:4000".into()));
    for (url, what) in [(None, "no video, no URL"), (Some("http://127.0.0.1:9/v.mp4"), "a private URL"), (Some("ftp://example.com/v.mp4"), "not http")] {
        assert!(
            matches!(rehost_video(&store, &FileNames::tagged_t("litegen/video/g"), None, url, None, true, true).await, Err(RehostError::Permanent(_))),
            "{what}"
        );
    }
    // A host that can't be looked up right now is a passing failure (a DNS
    // blip), not a verdict on the video: `.invalid` never resolves (RFC 6761).
    assert!(
        matches!(
            rehost_video(&store, &FileNames::tagged_t("litegen/video/g"), None, Some("https://video.invalid/v.mp4"), None, true, true).await,
            Err(RehostError::Transient(_))
        ),
        "a failed lookup is retried"
    );
    // litegen's own store failing is litegen's problem, not the video's.
    let file = dir.path().join("not-a-dir");
    std::fs::write(&file, b"x").unwrap();
    let broken: Arc<dyn ImageStorage> = Arc::new(LocalModel3dStorage::new(&file, "http://127.0.0.1:4000".into()));
    assert!(matches!(
        rehost_video(
            &broken,
            &FileNames::tagged_t("litegen/video/g"),
            Some(crate::providers::VideoData::Bytes(b"GIF89a".to_vec())),
            None,
            Some("image/gif"),
            true,
            true
        )
        .await,
        Err(RehostError::Transient(_))
    ));
}
