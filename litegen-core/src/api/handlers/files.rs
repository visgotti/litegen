use super::*;
use crate::api::errors::{error, retry_later};

/// How long a caller litegen let in may keep the file it was sent.
pub(super) const FOR_ITS_CALLER: &str = "private, max-age=86400";

/// Marks an answer that is a file litegen passes on. What it says of its type
/// and its length is the word of whoever keeps the file, and behind an app's
/// own bucket that is a tenant's server: it isn't read as JSON because it says
/// so, nor given room for the length it says.
#[derive(Debug, Clone, Copy)]
pub struct FileAnswer;

/// The headers litegen serves every file from its own origin with: never
/// sniffed into anything else, and sandboxed if a browser renders it (an SVG
/// can carry script).
pub(super) fn own_origin_file_headers(content_type: String, cache_control: &str) -> [(axum::http::HeaderName, String); 4] {
    [
        (axum::http::header::CONTENT_TYPE, content_type),
        (axum::http::header::CACHE_CONTROL, cache_control.to_string()),
        (axum::http::header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
        (axum::http::header::CONTENT_SECURITY_POLICY, "sandbox".to_string()),
    ]
}

/// The one byte range a request's `Range` header asks for, or `None` when
/// the whole file is served: no header, several ranges, an `If-Range`, or a
/// header litegen can't read (RFC 9110 §14.2 lets a server ignore any of
/// these and answer 200).
pub(super) fn requested_range(headers: &axum::http::HeaderMap) -> Option<crate::store::ByteRange> {
    use crate::store::ByteRange;
    if headers.contains_key(axum::http::header::IF_RANGE) {
        return None;
    }
    let value = headers.get(axum::http::header::RANGE)?.to_str().ok()?.trim();
    // RFC 9110 §14.1: a range unit is matched without regard to case.
    let spec = value.get(..6).filter(|unit| unit.eq_ignore_ascii_case("bytes=")).map(|_| &value[6..])?;
    if spec.contains(',') {
        return None;
    }
    let (first, last) = spec.split_once('-')?;
    match (first.trim(), last.trim()) {
        ("", "") => None,
        ("", n) => n.parse().ok().map(ByteRange::Last),
        (a, "") => a.parse().ok().map(ByteRange::From),
        (a, b) => {
            let (a, b) = (a.parse().ok()?, b.parse().ok()?);
            (a <= b).then_some(ByteRange::FromTo(a, b))
        }
    }
}

/// A stored file as a GET's answer, streamed as the store reads it, never
/// held whole: `headers` (its type and the route's own), `Content-Length`
/// when the store knows it, `Accept-Ranges` from a store that reads ranges,
/// and one asked-for range answered 206 with `Content-Range`, or 416 when
/// it lies outside the file.
fn stored_file_response(
    file: crate::store::StoredFile,
    headers: impl IntoIterator<Item = (axum::http::HeaderName, String)>,
) -> axum::response::Response {
    use crate::store::Served;
    use axum::http::{header, HeaderValue};
    let (status, length, content_range) = match file.served {
        Served::Whole => (StatusCode::OK, file.len, None),
        Served::Part { start, end } => {
            // The span a store's 206 named, and a hosted tenant runs the
            // bucket on the other end: refused unless it lies within the file
            // (payloads review #2), never a length worked out from it.
            let length = end.checked_sub(start).and_then(|n| n.checked_add(1)).filter(|_| file.len.is_none_or(|len| end < len));
            let Some(length) = length else {
                error!(start, end, len = ?file.len, "a store answered a range with a span outside the file");
                return error(StatusCode::BAD_GATEWAY, "storage_unreadable", "The asset could not be read from storage");
            };
            let of = file.len.map_or_else(|| "*".to_string(), |n| n.to_string());
            (StatusCode::PARTIAL_CONTENT, Some(length), Some(format!("bytes {start}-{end}/{of}")))
        }
        Served::Unsatisfiable => {
            let mut resp = error(StatusCode::RANGE_NOT_SATISFIABLE, "range_not_satisfiable", "the requested range lies outside the file");
            // Only a length the store reported: never one made up.
            if let Some(Ok(v)) = file.len.map(|n| HeaderValue::from_str(&format!("bytes */{n}"))) {
                resp.headers_mut().insert(header::CONTENT_RANGE, v);
            }
            return resp;
        }
    };
    let mut resp = axum::response::Response::new(axum::body::Body::from_stream(file.body));
    *resp.status_mut() = status;
    resp.extensions_mut().insert(FileAnswer);
    let out = resp.headers_mut();
    for (name, value) in headers {
        if let Ok(v) = HeaderValue::from_str(&value) {
            out.insert(name, v);
        }
    }
    if let Some(n) = length {
        out.insert(header::CONTENT_LENGTH, HeaderValue::from(n));
    }
    if let Some(Ok(v)) = content_range.map(|r| HeaderValue::from_str(&r)) {
        out.insert(header::CONTENT_RANGE, v);
    }
    if file.accepts_ranges {
        out.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    }
    resp
}

/// The bytes of one of `gen`'s files, from whichever store has it (the app's
/// own bucket when it has one, else litegen's), or streamed from the vendor
/// when litegen kept no copy. A stored file streams, and answers `range` (see
/// [`stored_file_response`]).
pub(super) async fn serve_generation_file(
    state: &Arc<AppState>,
    gen: &crate::types::Generation,
    asset: GenerationAsset,
    range: Option<crate::store::ByteRange>,
) -> axum::response::Response {
    if let Some(why) = crate::proxy::retention::why_deleted(gen, &state.router.config.image_storage) {
        let left = match gen.files_left.unwrap_or(0) {
            0 => String::new(),
            1 => "; 1 file was in none of the stores litegen uses, and stays where it is".to_string(),
            n => format!("; {n} files were in none of the stores litegen uses, and stay where they are"),
        };
        return error(StatusCode::GONE, "files_deleted", &format!("this generation's files {why}{left}"));
    }
    if !asset.kept {
        return vendor_file_response(state, &asset.url).await;
    }
    let unreadable = |why: &str| {
        error!(generation_id = %gen.id, reason = %why, "a stored asset could not be read");
        error(StatusCode::BAD_GATEWAY, "storage_unreadable", "The asset could not be read from storage")
    };
    let stores = crate::proxy::retention::stores_for(&crate::access::present::Presenting::of(state), gen.app_id.as_deref()).await;
    let found = match stores.find(&gen.id, &crate::store::KeptFile::of(gen, &asset.url)).await {
        Ok(found) => found,
        // Try again later, rather than being sent to the bucket's own URL.
        Err(why) => return unreadable(&why),
    };
    if let Some((store, key)) = found {
        return match store.open(&key, range).await {
            Ok(Some(file)) => {
                let headers = own_origin_file_headers(file.content_type.clone(), FOR_ITS_CALLER);
                stored_file_response(file, headers)
            }
            Ok(None) => error(StatusCode::NOT_FOUND, "asset_not_found", "The asset is no longer stored"),
            Err(e) => unreadable(&e.to_string()),
        };
    }
    if asset.url.starts_with("https://") || asset.url.starts_with("http://") {
        return (StatusCode::TEMPORARY_REDIRECT, [(axum::http::header::LOCATION, asset.url)]).into_response();
    }
    error(StatusCode::NOT_FOUND, "asset_not_found", "Asset not found")
}

/// The most of a vendor's file litegen streams through: a video's cap.
const MAX_VENDOR_FILE_BYTES: u64 = 1024 * 1024 * 1024;

/// Stream a vendor's own file (`kept: false`) to a caller litegen let in, so
/// the vendor's link never leaves litegen. Only a public host is fetched, with
/// no redirects; a vendor that no longer has the file answers 410.
async fn vendor_file_response(state: &Arc<AppState>, url: &str) -> axum::response::Response {
    use futures::StreamExt;
    let failed = |status: StatusCode, code: &str, message: String| error(status, code, &message);
    if !state.router.config.storage_access.unchecked_vendor_hosts {
        if let Err(e) = crate::util::ssrf::check_public_url(url).await {
            return failed(StatusCode::BAD_GATEWAY, "vendor_file_unreachable", format!("the vendor's link is not a public URL litegen fetches: {e}"));
        }
    }
    let resp = match crate::proxy::router::vendor_download_client().get(url).send().await {
        Ok(r) => r,
        Err(e) => return failed(StatusCode::BAD_GATEWAY, "vendor_file_unreachable", format!("the vendor's file could not be fetched: {}", e.without_url())),
    };
    match resp.status().as_u16() {
        200 => {}
        403 | 404 | 410 => {
            return failed(
                StatusCode::GONE,
                "vendor_file_gone",
                "the vendor no longer has this file, and litegen kept no copy (keep_outputs: false)".into(),
            )
        }
        other => return failed(StatusCode::BAD_GATEWAY, "vendor_file_unreachable", format!("the vendor answered HTTP {other} for this file")),
    }
    let len = resp.content_length();
    if len.is_some_and(|n| n > MAX_VENDOR_FILE_BYTES) {
        return failed(StatusCode::BAD_GATEWAY, "vendor_file_unreachable", "the vendor's file is larger than litegen serves".into());
    }
    let content_type = resp
        .headers()
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("application/octet-stream")
        .to_string();
    // Counted as it streams, so a vendor that sends more than it announced
    // is cut off at the cap.
    let mut sent: u64 = 0;
    let body = resp.bytes_stream().map(move |chunk| {
        let chunk = chunk.map_err(std::io::Error::other)?;
        sent += chunk.len() as u64;
        if sent > MAX_VENDOR_FILE_BYTES {
            return Err(std::io::Error::other("the vendor's file is larger than litegen serves"));
        }
        Ok(chunk)
    });
    let mut answer = (StatusCode::OK, Extension(FileAnswer), own_origin_file_headers(content_type, FOR_ITS_CALLER), axum::body::Body::from_stream(body)).into_response();
    if let Some(len) = len {
        answer.headers_mut().insert(axum::http::header::CONTENT_LENGTH, len.into());
    }
    answer
}

/// GET /mock/video/{id} — Serve animated GIF produced by mock/visual-video-gen.
/// No auth required (mock-only endpoint, same as /metrics).
pub async fn get_mock_video_bytes(
    ApiPath(id): ApiPath<String>,
) -> impl IntoResponse {
    use crate::providers::video::visual_mock::global_store;

    match global_store().get(&id).await {
        Some(bytes) => (
            StatusCode::OK,
            [(axum::http::header::CONTENT_TYPE, "image/gif")],
            bytes,
        ).into_response(),
        None => (StatusCode::NOT_FOUND, "not found").into_response(),
    }
}

// ─── 3D asset bytes route ───────────────────────────────────────────────────

/// The query a signed link to a stored file carries (`docs/storage-access.md`).
#[derive(Debug, Default, serde::Deserialize)]
pub struct AssetLinkQuery {
    /// Unix seconds after which the link no longer works.
    pub expires: Option<String>,
    /// Unix milliseconds the link was issued at, which a revocation compares
    /// against. Absent on a link minted before links carried it.
    pub issued: Option<String>,
    /// Hex HMAC over the file's key, `issued` and `expires`.
    pub signature: Option<String>,
}

/// GET /v1/models3d/assets/{key} — Serve a result file litegen keeps, from
/// its store (disk, or the bucket of an S3 deployment), as a stream; one
/// `Range` is answered. Only a file its generation names and still keeps, and
/// who may open it follows the app's access mode (`docs/storage-access.md`).
pub async fn get_model3d_asset_bytes(
    State(state): State<Arc<AppState>>,
    ApiPath(key): ApiPath<String>,
    ApiQuery(link): ApiQuery<AssetLinkQuery>,
    headers: axum::http::HeaderMap,
) -> impl IntoResponse {
    use crate::access::AccessMode;
    let not_found = || (StatusCode::NOT_FOUND, "not found").into_response();
    // Only litegen's own result files: never anything else under the asset
    // directory or in the bucket, and never a published reference, whose own
    // route checks its expiry.
    let prefix = crate::store::RESULT_PREFIXES.into_iter().find(|p| key.strip_prefix(p).is_some_and(|rest| rest.starts_with('/')));
    let Some(prefix) = prefix else { return not_found() };
    if key.split('/').any(|part| part == ".." || part.is_empty()) {
        return not_found();
    }
    // Every file lives under its generation's id, and the generation names
    // the app whose access mode decides who may open it.
    let Some(generation_id) = key[prefix.len() + 1..].split('/').next().filter(|id| !id.is_empty()) else {
        return not_found();
    };
    // The generation's app, that app's access settings and the files it names,
    // in one read (review 2026-11-11, P14): an unsigned request needs them
    // whatever the order, since the mode that decides whether a signature is
    // needed is the app's.
    let access = match state.db.generation_file_access(generation_id).await {
        // Anyone can build such a path from a generation's id. What a cancelled
        // job's delivery stored, or what its owner had deleted, is nobody's to
        // open, though the file may still be there for a moment.
        Ok(Some(found)) if found.files.iter().any(|file| file.has_key(&key)) => found,
        // Nor is a file of a generation that is gone (its app or org deleted).
        Ok(_) => return not_found(),
        Err(e) => {
            error!(generation_id = %generation_id, error = %e, "could not look up a stored file's generation");
            return error(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", "could not check who may open this file");
        }
    };
    let policy = crate::access::effective(&state.router.config.storage_access, &state.router.overrides().gateway, access.settings.as_ref());
    let cache_control = match policy.mode {
        // Meshes are immutable once written and keyed by generation id.
        AccessMode::Public => "public, max-age=31536000, immutable".to_string(),
        // Only the file route, which checks who is asking; not even a link
        // signed while the app was `signed`.
        AccessMode::Private => return not_found(),
        AccessMode::Signed => {
            let (Some(expires), Some(signature)) = (link.expires.as_deref().and_then(|e| e.parse::<i64>().ok()), link.signature.as_deref()) else {
                return not_found();
            };
            let issued = match link.issued.as_deref().map(str::parse::<i64>) {
                Some(Ok(i)) => Some(i),
                Some(Err(_)) => return not_found(),
                None => None,
            };
            if !state.router.link_signer.verify_local(&key, issued, expires, signature) {
                return not_found();
            }
            match revocation_check(&state, access.app_id.as_deref(), generation_id, issued).await {
                Ok(()) => {}
                Err(resp) => return resp,
            }
            let remaining = expires - state.router.link_signer.now().timestamp();
            if remaining < 0 {
                return error(StatusCode::FORBIDDEN, "link_expired", "this link has expired; read the generation again for a fresh one");
            }
            // Never cached past the link's own life.
            format!("private, max-age={}", remaining.min(3600))
        }
    };
    // Streamed, never read whole (see `stored_file_response`).
    match state.router.model3d_store.open(&key, requested_range(&headers)).await {
        Ok(Some(file)) => {
            let headers = own_origin_file_headers(file.content_type.clone(), &cache_control);
            stored_file_response(file, headers)
        }
        Ok(None) => not_found(),
        Err(e) => {
            error!(key = %key, error = %e, "a stored file could not be read");
            error(StatusCode::BAD_GATEWAY, "storage_unreadable", "The file could not be read from storage")
        }
    }
}

/// GET /v1/refs/{token} — A reference litegen published for a vendor that
/// fetches its inputs only by URL (L4), as a stream; one `Range` is answered.
/// No auth: vendors fetch it without litegen's keys, and the token is
/// unguessable and expires within the hour.
pub async fn get_published_ref(
    State(state): State<Arc<AppState>>,
    ApiPath(token): ApiPath<String>,
    headers: axum::http::HeaderMap,
) -> axum::response::Response {
    let not_found = || (StatusCode::NOT_FOUND, "not found").into_response();
    let Some(publisher) = state.materializer.publisher() else { return not_found() };
    match publisher.open(&token, requested_range(&headers)).await {
        Ok(Some(file)) => {
            let headers = own_origin_file_headers(file.content_type.clone(), "private, max-age=3600");
            stored_file_response(file, headers)
        }
        Ok(None) => not_found(),
        Err(e) => {
            // Without the token, which opens the image for whoever reads the log.
            error!(error = %e, "a published reference could not be read");
            retry_later(StatusCode::SERVICE_UNAVAILABLE, "source_unavailable", "the image could not be read from its storage; try again", 1)
        }
    }
}

#[cfg(test)]
mod stored_file_tests {
    use super::*;
    use crate::store::{ByteRange, Served, StoredFile};
    use futures::StreamExt as _;

    fn no_headers() -> std::iter::Empty<(axum::http::HeaderName, String)> {
        std::iter::empty()
    }

    /// A store's 206 naming bytes `start`..=`end` of a file `len` long.
    fn part(start: u64, end: u64, len: Option<u64>) -> StoredFile {
        StoredFile { content_type: "video/mp4".into(), len, served: Served::Part { start, end }, accepts_ranges: true, body: futures::stream::empty().boxed() }
    }

    /// Payloads review #2: a 206 from a bucket (a hosted tenant's runs the
    /// server on the other end) whose `Content-Range` names no span of the
    /// file, its last byte before its first (`bytes 5-3/10`) or past the
    /// end (`bytes 0-12/10`), is refused as a bad answer from storage (502).
    /// The length was worked out as `end - start + 1`: a panic in a debug
    /// build, a wrapped `Content-Length` in release.
    #[test]
    fn a_partial_answer_whose_span_is_malformed_is_refused() {
        for (start, end, len) in [(0, 12, Some(10)), (5, 3, Some(10)), (5, 3, None)] {
            let answered = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| stored_file_response(part(start, end, len), no_headers())));
            let status = answered.map(|r| r.status()).map_err(|_| "it panicked");
            assert_eq!(status, Ok(StatusCode::BAD_GATEWAY), "bytes {start}-{end}/{len:?}");
        }
        let fine = stored_file_response(part(0, 3, Some(10)), no_headers());
        assert_eq!((fine.status(), fine.headers()["content-length"].to_str().unwrap()), (StatusCode::PARTIAL_CONTENT, "4"), "a span within the file is served");
    }

    /// A store that reads whole files only: the trait's default `open`.
    struct WholeFilesOnly;

    #[async_trait::async_trait]
    impl crate::proxy::storage::ImageStorage for WholeFilesOnly {
        async fn put(&self, _key: &str, _bytes: &bytes::Bytes, _content_type: &str) -> Result<String, crate::proxy::storage::ImageStoreError> {
            Ok(String::new())
        }
        async fn delete(&self, _key: &str) -> Result<(), crate::proxy::storage::ImageStoreError> {
            Ok(())
        }
        async fn get(&self, _key: &str) -> Result<Option<(bytes::Bytes, String)>, crate::proxy::storage::ImageStoreError> {
            Ok(Some((bytes::Bytes::from_static(b"0123456789"), "video/mp4".into())))
        }
    }

    /// Payloads review #7 (the check's item 3): a store that can't read part
    /// of a file answers a range request with the whole file, a 200, and no
    /// `Accept-Ranges`: it promises nothing it can't do.
    #[tokio::test]
    async fn a_store_that_reads_whole_files_only_promises_no_ranges() {
        use crate::proxy::storage::ImageStorage as _;
        let file = WholeFilesOnly.open("k", Some(ByteRange::FromTo(0, 3))).await.unwrap().expect("found");
        let resp = stored_file_response(file, no_headers());
        assert_eq!(resp.status(), StatusCode::OK);
        assert!(resp.headers().get(axum::http::header::ACCEPT_RANGES).is_none(), "{:?}", resp.headers());
        assert!(resp.headers().get(axum::http::header::CONTENT_RANGE).is_none(), "{:?}", resp.headers());
        let body = axum::body::to_bytes(resp.into_body(), 1024).await.unwrap();
        assert_eq!(&body[..], b"0123456789", "the whole file");
    }
}
