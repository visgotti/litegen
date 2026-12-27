use super::*;
use crate::proxy::delivery_lease::{claim_delivery, claim_file_delivery, Delivery, DeliveryClaim, DeliveryGate, GateState, Observer, OutOfTime};
use crate::proxy::poller::{AnswerBudget, Asking};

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

impl From<OutOfTime> for RehostError {
    /// The next poll starts afresh, on a network or a store that may do better.
    fn from(late: OutOfTime) -> Self {
        RehostError::Transient(late.to_string())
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

/// The client a vendor's video or file is downloaded with: one for every
/// vendor (its resolver holds no state; its pool is keyed by host). Public
/// addresses only, no redirects, no proxy; a transfer may run 600 s, and one
/// silent for 60 s is cut off.
pub(crate) fn vendor_download_client() -> reqwest::Client {
    crate::util::ssrf::public_only_download_client(std::time::Duration::from_secs(600), std::time::Duration::from_secs(60))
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

/// What an observer's poll of a job found, and its claim on the delivery of
/// one that has finished.
pub(crate) struct ClaimedPoll<P> {
    pub poll: P,
    pub claim: Option<DeliveryClaim>,
    /// The job has finished, but this observer may not deliver it now: another
    /// is at it, or no slot came free. `poll` says it is still processing.
    pub stood_aside: bool,
}

/// A poll that failed, with the claim it had taken, for an observer that ends
/// the job on it.
pub(crate) type FailedPoll = (ProviderError, Option<DeliveryClaim>);

/// Poll a video job as `observer` (the client's poll or the poller) and, for
/// a finished video that is kept, claim the right to keep it before any of it
/// is downloaded: an adapter that downloads in its poll (Bedrock's)
/// asks the gate; for one that names a link, the claim is taken here, after
/// the poll and before [`rehost_video`] downloads it. An observer without the
/// claim stands aside. Keeping nothing (`keep` false) claims nothing: the
/// vendor's link is handed out and nothing is downloaded.
///
/// A claim that took [`REFRESH_LINKS_AFTER`](crate::providers::REFRESH_LINKS_AFTER)
/// or more to come reads the job again, since a vendor's link (Replicate's)
/// can expire while it waits.
pub(crate) async fn poll_video_claimed(
    provider: &Arc<dyn crate::providers::VideoProvider>,
    handle: &VideoGenerationHandle,
    keep: bool,
    job: Delivery<'_>,
    observer: Observer,
    asking: &Asking,
) -> Result<ClaimedPoll<crate::providers::VideoGenerationPollResult>, FailedPoll> {
    if !keep {
        let check = AnswerBudget::whole(asking);
        let poll = check.answer(provider.poll_status_gated(handle, &check)).await.map_err(|e| (e, None))?;
        return Ok(ClaimedPoll { poll, claim: None, stood_aside: false });
    }
    let gate = DeliveryGate::for_video(job, observer);
    let check = AnswerBudget::gated(asking, &gate);
    let mut poll = match check.answer(provider.poll_status_gated(handle, &check)).await {
        Ok(poll) => poll,
        Err(e) => return Err((e, gate.into_claim())),
    };
    let (claim, stood_aside) = match gate.into_outcome() {
        GateState::Claimed(claim) => (Some(claim), false),
        GateState::Refused => (None, true),
        GateState::NotAsked if poll.status == GenerationStatus::Completed => {
            asking.answered();
            let started = tokio::time::Instant::now();
            let claim = claim_file_delivery(job, observer).await;
            if claim.is_some() && poll.video_data.is_none() && started.elapsed() >= crate::providers::REFRESH_LINKS_AFTER {
                let check = AnswerBudget::whole(asking);
                match check.answer(provider.poll_status_gated(handle, &check)).await {
                    Ok(again) if again.status == GenerationStatus::Completed => poll = again,
                    _ => {}
                }
            }
            let stood_aside = claim.is_none();
            (claim, stood_aside)
        }
        GateState::NotAsked => (None, false),
    };
    if stood_aside {
        stand_aside_video(&mut poll);
    }
    Ok(ClaimedPoll { poll, claim, stood_aside })
}

/// [`poll_video_claimed`] for a 3D job: its finished files are claimed before
/// its adapter downloads them (an adapter that downloads nothing never asks,
/// and is claimed for after the poll), and a job that keeps nothing
/// (`links_only`) only has its links checked.
pub(crate) async fn poll_model3d_claimed(
    provider: &Arc<dyn crate::providers::Model3dProvider>,
    handle: &Model3dGenerationHandle,
    links_only: bool,
    job: Delivery<'_>,
    observer: Observer,
    asking: &Asking,
) -> Result<ClaimedPoll<crate::providers::Model3dGenerationPollResult>, FailedPoll> {
    let gate = DeliveryGate::new(job, observer).links_only(links_only);
    let check = AnswerBudget::gated(asking, &gate);
    let mut poll = match check.answer(provider.poll_status_gated(handle, &check)).await {
        Ok(poll) => poll,
        Err(e) => return Err((e, gate.into_claim())),
    };
    let (claim, stood_aside) = match gate.into_outcome() {
        GateState::Claimed(claim) => (Some(claim), false),
        GateState::Refused => (None, true),
        GateState::NotAsked if crate::proxy::model3d_deliver::needs_delivery(&poll) => {
            asking.answered();
            let claim = claim_delivery(job, observer).await;
            let stood_aside = claim.is_none();
            (claim, stood_aside)
        }
        GateState::NotAsked => (None, false),
    };
    if stood_aside {
        crate::proxy::model3d_deliver::stand_aside(&mut poll);
    }
    Ok(ClaimedPoll { poll, claim, stood_aside })
}

/// What reading a finished clip stopped with. A panic's text names code: the
/// log has it, not whoever reads the job.
fn unread_video(e: tokio::task::JoinError) -> RehostError {
    tracing::error!(error = %e, "reading a finished video stopped");
    RehostError::Transient("could not read the video".into())
}

/// Keep a finished video on litegen storage (PixelGenie L3): the vendor's own
/// URL may expire within the hour (Replicate), need the vendor's key (Bedrock),
/// or vanish with the job. Uses the file the adapter already downloaded when
/// it has one, or the mock's bytes (moved into the store, hashed and probed on a
/// blocking thread), else fetches `url`, which must be a public http(s) URL: streamed
/// to a spool file (the store's [`spool_dir`](crate::proxy::storage::ImageStorage::spool_dir),
/// else [`video_spool_dir`](crate::proxy::storage::video_spool_dir)), hashed
/// as it arrives, probed from disk and handed to the store from there, so a
/// video of up to 1 GiB costs a chunk of memory. Every local disk failure is
/// passing (the next poll tries again).
///
/// With `keep` false (`keep_outputs: false`), hand out the vendor's own link
/// and store nothing. A video that came back without a link has none to hand
/// out, so keeping nothing fails it.
///
/// `public_only` is false only where `storage_access.unchecked_vendor_hosts`
/// says so (a test's vendor on loopback): the link is then not checked.
pub async fn rehost_video(
    store: &Arc<dyn crate::proxy::storage::ImageStorage>,
    names: &crate::store::FileNames,
    data: Option<crate::providers::VideoData>,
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
    let key_of = |format: &str| names.key("video", format);
    // From its file on disk: probed there, and handed to the store.
    let from_disk = async |at: &std::path::Path, len: u64, sha256: String, ct: &str| {
        let (format, path) = (format_of(ct), at.to_path_buf());
        let media = tokio::task::spawn_blocking(move || crate::proxy::video_probe::probe_file(&path))
            .await
            .map_err(unread_video)?;
        let url = store
            .put_file(&key_of(format), at, crate::proxy::storage::model3d_content_type(format, ct))
            .await
            .map_err(|e| RehostError::Transient(format!("could not store the video: {e}")))?;
        Ok(StoredVideo { asset: kept_video_asset(format, &url, len, sha256, media), url })
    };
    let Some(data) = data else {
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
        let (spool, mut file) = crate::proxy::storage::SpoolFile::create(store.spool_dir())
            .await
            .map_err(|e| RehostError::Transient(format!("could not make a spool file for the video ({e})")))?;
        let got = crate::util::ssrf::download_to_file(&vendor_download_client(), url, MAX_VIDEO_BYTES as u64, &mut file)
            .await
            .map_err(download_failure)?;
        drop(file);
        let ct = got.content_type.or_else(|| content_type.map(str::to_string)).unwrap_or_else(|| "video/mp4".into());
        return from_disk(spool.path(), got.len, got.sha256, &ct).await;
    };
    let ct = content_type.unwrap_or("video/mp4").to_string();
    let bytes = match data {
        crate::providers::VideoData::File(clip) => return from_disk(clip.file.path(), clip.len, clip.sha256.clone(), &ct).await,
        crate::providers::VideoData::Bytes(bytes) => bytes,
    };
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
    .map_err(unread_video)?;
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

