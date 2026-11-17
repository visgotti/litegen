use super::*;

/// How a stored video was named, and what a generation row records about it.
pub struct StoredVideo {
    pub url: String,
    pub asset: GenerationAsset,
}

/// Largest vendor video litegen downloads to keep.
const MAX_VIDEO_BYTES: usize = 1024 * 1024 * 1024;

/// Why a finished video could not be kept, and whether trying again could help.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RehostError {
    /// The vendor handed over nothing litegen can keep: no bytes and no URL, a
    /// URL that isn't public http(s), one that answers 4xx (gone, or needing
    /// the vendor's key), or a file over litegen's limit. The generation has
    /// failed; asking again changes nothing.
    Permanent(String),
    /// A passing failure: the URL's host could not be looked up, the download
    /// broke off, the host answered 5xx, 408 or 429, or litegen's own store
    /// failed. The next poll tries again.
    Transient(String),
}

impl std::fmt::Display for RehostError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RehostError::Permanent(why) | RehostError::Transient(why) => f.write_str(why),
        }
    }
}

/// A failed download of the vendor's video, classified.
pub(super) fn download_failure(e: crate::util::ssrf::CappedDownloadError) -> RehostError {
    use crate::util::ssrf::CappedDownloadError;
    match e {
        CappedDownloadError::Transport(why) => RehostError::Transient(format!("download failed: {why}")),
        CappedDownloadError::Status(status) if status.is_client_error() && !matches!(status.as_u16(), 408 | 429) => {
            RehostError::Permanent(format!("download answered HTTP {status}"))
        }
        CappedDownloadError::Status(status) => RehostError::Transient(format!("download answered HTTP {status}")),
        CappedDownloadError::TooLarge { .. } => RehostError::Permanent("the video is larger than litegen keeps".into()),
    }
}

/// The container a video's link or label names: its path's extension, else
/// its content type, else mp4.
fn video_format_of(url: &str, content_type: Option<&str>) -> &'static str {
    let path = url.split(['?', '#']).next().unwrap_or("");
    let ext = path.rsplit_once('/').map_or(path, |(_, last)| last).rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    match (ext.as_deref(), content_type.and_then(|c| c.split(';').next()).map(str::trim)) {
        (Some("webm"), _) | (_, Some("video/webm")) => "webm",
        (Some("mov"), _) | (_, Some("video/quicktime")) => "mov",
        (Some("gif"), _) | (_, Some("image/gif")) => "gif",
        _ => "mp4",
    }
}

/// The client a vendor's video or file is downloaded with: one for the
/// process (its resolver holds no state; its pool is keyed by host). Public
/// addresses only, no redirects, no proxy; a transfer may run 600 s, and one
/// silent for 60 s is cut off.
pub(crate) fn vendor_download_client() -> reqwest::Client {
    static CLIENT: once_cell::sync::Lazy<reqwest::Client> = once_cell::sync::Lazy::new(|| {
        crate::util::ssrf::public_only_download_client(std::time::Duration::from_secs(600), std::time::Duration::from_secs(60))
    });
    CLIENT.clone()
}

/// What an observer without the claim reports for a finished video: still
/// processing, short of done, with no link, no bytes and no error.
fn stand_aside_video(poll: &mut crate::providers::VideoGenerationPollResult) {
    poll.status = GenerationStatus::Processing;
    poll.progress = poll.progress.min(99);
    poll.video_url = None;
    poll.video_data = None;
    poll.error = None;
}

/// Poll a video job as `observer` (the client's poll or the poller) and, for
/// a finished video that is kept, claim the right to keep it before any of it
/// is downloaded: an adapter that downloads in its poll (Veo, Bedrock, Sora)
/// asks the gate; for one that names a link, the claim is taken here, after
/// the poll and before [`rehost_video`] downloads it. An observer without the
/// claim stands aside. Keeping nothing (`keep` false) claims nothing: the
/// vendor's link is handed out and nothing is downloaded.
///
/// A claim the poller waited [`REFRESH_LINKS_AFTER`](crate::providers::REFRESH_LINKS_AFTER)
/// or more for reads the job again, since a vendor's link (Replicate's) can
/// expire while it waits.
///
/// `budget` is how long the vendor has to answer each check (the poller's
/// [`AnswerBudget`](crate::proxy::poller::AnswerBudget)); `None`, a client's
/// poll, waits as long as the check takes.
pub(crate) async fn poll_video_claimed(
    provider: &Arc<dyn crate::providers::VideoProvider>,
    handle: &VideoGenerationHandle,
    keep: bool,
    db: &Arc<dyn crate::db::DatabaseStore>,
    id: &str,
    observer: crate::proxy::delivery_lease::Observer,
    budget: Option<std::time::Duration>,
) -> Result<(crate::providers::VideoGenerationPollResult, Option<crate::proxy::delivery_lease::DeliveryClaim>), ProviderError> {
    use crate::proxy::delivery_lease::{claim_video_delivery, DeliveryGate, GateState};
    use crate::proxy::poller::AnswerBudget;
    if !keep {
        // `poll_status` is the gated poll with a gate that always says go.
        let check = AnswerBudget::gated(budget, &crate::providers::AlwaysFetch);
        return Ok((check.answer(provider.poll_status_gated(handle, &check)).await?, None));
    }
    let gate = DeliveryGate::for_video(db, id, observer);
    let check = AnswerBudget::gated(budget, &gate);
    let mut poll = check.answer(provider.poll_status_gated(handle, &check)).await?;
    let claim = match gate.into_outcome() {
        GateState::Claimed(claim) => Some(claim),
        GateState::Refused => None,
        GateState::NotAsked if poll.status == GenerationStatus::Completed => {
            let started = tokio::time::Instant::now();
            let claim = claim_video_delivery(db, id, observer).await;
            if claim.is_some() && poll.video_data.is_none() && started.elapsed() >= crate::providers::REFRESH_LINKS_AFTER {
                let check = AnswerBudget::gated(budget, &crate::providers::AlwaysFetch);
                match check.answer(provider.poll_status_gated(handle, &check)).await {
                    Ok(again) if again.status == GenerationStatus::Completed => poll = again,
                    _ => {}
                }
            }
            claim
        }
        GateState::NotAsked => None,
    };
    if claim.is_none() && poll.status == GenerationStatus::Completed {
        stand_aside_video(&mut poll);
    }
    Ok((poll, claim))
}

/// Keep a finished video on litegen storage (PixelGenie L3): the vendor's own
/// URL may expire within the hour (Replicate), need the vendor's key (Veo),
/// or vanish with the job. Uses the bytes the adapter already downloaded when
/// it has them (moved into the store, hashed and probed on a blocking
/// thread), else fetches `url`, which must be a public http(s) URL: streamed
/// to a spool file (the store's [`spool_dir`](crate::proxy::storage::ImageStorage::spool_dir),
/// else [`video_spool_dir`](crate::proxy::storage::video_spool_dir)), hashed
/// as it arrives, probed from disk and handed to the store from there, so a
/// video of up to 1 GiB costs a chunk of memory. Every local disk failure is
/// passing (the next poll tries again).
///
/// With `keep` false (`keep_outputs: false`), hand out the vendor's own link
/// and store nothing. A video that came back as bytes alone has no link to
/// hand out, so keeping nothing fails it.
///
/// `public_only` is false only where `storage_access.unchecked_vendor_hosts`
/// says so (a test's vendor on loopback): the link is then not checked.
#[allow(clippy::too_many_arguments)]
pub async fn rehost_video(
    store: &Arc<dyn crate::proxy::storage::ImageStorage>,
    path_prefix: Option<&str>,
    generation_id: &str,
    data: Option<Vec<u8>>,
    url: Option<&str>,
    content_type: Option<&str>,
    keep: bool,
    public_only: bool,
) -> Result<StoredVideo, RehostError> {
    if !keep {
        let url = url
            .filter(|u| u.starts_with("https://") || u.starts_with("http://"))
            .ok_or_else(|| RehostError::Permanent(
                "this generation keeps nothing (keep_outputs: false), and the vendor returned no http(s) link to the video to hand out".into(),
            ))?;
        return Ok(StoredVideo {
            asset: GenerationAsset {
                expires_at: None,
                index: 0,
                kind: "video".into(),
                format: video_format_of(url, content_type).into(),
                url: url.to_string(),
                size_bytes: None,
                sha256: None,
                width: None,
                height: None,
                duration_s: None,
                fps: None,
                has_audio: None,
                kept: false,
            },
            url: url.to_string(),
        });
    }
    let format_of = |ct: &str| match ct.split(';').next().unwrap_or("").trim() {
        "image/gif" => "gif",
        "video/webm" => "webm",
        "video/quicktime" => "mov",
        _ => "mp4",
    };
    let key_of = |format: &str| {
        format!("{}/{generation_id}/video.{format}", path_prefix.unwrap_or(crate::proxy::storage::VIDEO_PATH_PREFIX).trim_matches('/'))
    };
    let Some(bytes) = data else {
        let url = url.ok_or_else(|| RehostError::Permanent("the vendor returned neither the video nor its URL".into()))?;
        if public_only {
            crate::util::ssrf::check_public_url(url).await.map_err(|e| match e {
                // A resolver blip, not a verdict on the video: as the 3D download.
                crate::util::ssrf::UrlCheckError::Lookup(why) => RehostError::Transient(format!("the video's host could not be looked up: {why}")),
                crate::util::ssrf::UrlCheckError::Refused(why) => RehostError::Permanent(why),
            })?;
        }
        // Streamed to a spool file on disk, hashed as it arrives, then handed
        // to the store from there: the video is never held in memory.
        let spool = SpoolFile::create(store.spool_dir().unwrap_or_else(crate::proxy::storage::video_spool_dir)).await?;
        // The path is the log's (payloads review #3), as in `SpoolFile::create`.
        let mut file = tokio::fs::File::create(&spool.0).await.map_err(|e| {
            tracing::warn!(dir = %spool.dir().display(), error = %e, "could not open a video spool file");
            RehostError::Transient("could not open a spool file for the video".into())
        })?;
        let got = crate::util::ssrf::download_to_file(&vendor_download_client(), url, MAX_VIDEO_BYTES as u64, &mut file)
            .await
            .map_err(download_failure)?;
        drop(file);
        let ct = got.content_type.or_else(|| content_type.map(str::to_string)).unwrap_or_else(|| "video/mp4".into());
        let format = format_of(&ct);
        let path = spool.0.clone();
        let media = tokio::task::spawn_blocking(move || crate::proxy::video_probe::probe_file(&path))
            .await
            .map_err(|e| RehostError::Transient(format!("could not read the video: {e}")))?;
        let url = store
            .put_file(&key_of(format), &spool.0, crate::proxy::storage::model3d_content_type(format, &ct))
            .await
            .map_err(|e| RehostError::Transient(format!("could not store the video: {e}")))?;
        return Ok(StoredVideo { asset: kept_video_asset(format, &url, got.len, got.sha256, media), url });
    };
    let ct = content_type.unwrap_or("video/mp4").to_string();
    let format = format_of(&ct);
    let key = key_of(format);
    // What came back, read from the bytes (PixelGenie L10), and its hash: on
    // a blocking thread, since a video may be 1 GiB. The bytes then move into
    // the store, never copied.
    let (bytes, sha256, media) = tokio::task::spawn_blocking(move || {
        let sha256 = sha256_hex(&bytes);
        let media = crate::proxy::video_probe::probe(&bytes);
        (bytes, sha256, media)
    })
    .await
    .map_err(|e| RehostError::Transient(format!("could not read the video: {e}")))?;
    let size = bytes.len() as u64;
    let url = store
        .put(&key, &bytes::Bytes::from(bytes), crate::proxy::storage::model3d_content_type(format, &ct))
        .await
        .map_err(|e| RehostError::Transient(format!("could not store the video: {e}")))?;
    Ok(StoredVideo { asset: kept_video_asset(format, &url, size, sha256, media), url })
}

/// What a generation row records about a video litegen kept.
fn kept_video_asset(format: &str, url: &str, size: u64, sha256: String, media: crate::types::VideoMedia) -> GenerationAsset {
    GenerationAsset {
        expires_at: None,
        index: 0,
        kind: "video".into(),
        format: format.into(),
        url: url.to_string(),
        size_bytes: Some(size),
        sha256: Some(sha256),
        width: media.width,
        height: media.height,
        duration_s: media.duration_s,
        fps: media.fps,
        has_audio: media.has_audio,
        kept: true,
    }
}

/// A file a kept video waits in between its download and the store
/// (`litegen-video-<uuid>.part` in the spool), removed when dropped: on every
/// path, a failure included. After a rename into place there is nothing left
/// to remove. A crash leaves it to `proxy::storage::sweep_spool`.
struct SpoolFile(std::path::PathBuf);

impl SpoolFile {
    async fn create(dir: std::path::PathBuf) -> Result<Self, RehostError> {
        // The path is the log's: this text can end up as the generation's
        // stored error, which its caller reads (payloads review #3).
        tokio::fs::create_dir_all(&dir).await.map_err(|e| {
            tracing::warn!(dir = %dir.display(), error = %e, "could not make the video spool directory");
            RehostError::Transient("could not make the spool directory for the video".into())
        })?;
        let name = format!(
            "{}{}{}",
            crate::proxy::storage::SPOOL_FILE_PREFIX,
            uuid::Uuid::new_v4().simple(),
            crate::proxy::storage::SPOOL_FILE_SUFFIX
        );
        Ok(Self(dir.join(name)))
    }

    fn dir(&self) -> &std::path::Path {
        self.0.parent().unwrap_or(&self.0)
    }
}

impl Drop for SpoolFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
