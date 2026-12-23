//! Uploads (docs/uploads.md): a file from the caller's machine, to use as an
//! input. An agent on `/mcp` can't hand over a file on its user's disk: base64
//! in a tool argument would pass every byte through the model.
//!
//! `POST /v1/uploads` answers a signed link that stores nothing yet;
//! `PUT` on it takes the raw file once; and `{ "type": "upload", "value": id }`
//! is then a reference image, a source clip or a source mesh ([`read`]).
//!
//! The file is litegen's own, for a day. Before its first byte, a row of the
//! file-deletion queue (`proxy::tenant_files`) records it, the room it takes
//! and when it goes. That row is the reservation, the mark that the link was
//! used, and the clean-up, so a crash at any point leaves nothing behind.
//! No route serves the file back.

use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use uuid::Uuid;

use super::management::err;
use crate::api::middleware::body::BodyError;
use crate::api::middleware::{AppState, KeyContext};
use crate::db::{DatabaseStore, UploadReservation};
use crate::proxy::model3d_source::SourceError;
use crate::proxy::storage::SpoolFile;
use crate::types::{SourceKind, Upload, UploadKind, UploadLink, UploadReference};

/// How long an upload's link takes the file.
const LINK_LIFE: chrono::Duration = chrono::Duration::minutes(15);

/// How long litegen keeps the file.
const KEPT_FOR: chrono::Duration = chrono::Duration::hours(24);

/// The largest file: what a source clip or mesh may be.
const MAX_BYTES: u64 = crate::proxy::model3d_source::MAX_SOURCE_BYTES;

/// The largest image: what an image reference by URL may be.
const MAX_IMAGE_BYTES: u64 = crate::proxy::materializer::MAX_REF_IMAGE_BYTES as u64;

/// The most one owner's uploads take at once. They cost nothing, so without a
/// bound anyone who can sign up could fill the disk.
const MAX_HELD_BYTES: i64 = 2 * 1024 * 1024 * 1024;

/// How much of the file's start [`recognise`] reads.
const HEAD_BYTES: usize = 512;

// ─── Whose it is ──────────────────────────────────────────────────────────────

/// Whose the caller's uploads are, as their links and keys name it: its app's
/// (`app:<id>`), with no app its org's (`org:<id>`), else the deployment's
/// (`platform`: the master key acting for no tenant).
fn owner_of(ctx: Option<&KeyContext>) -> String {
    match ctx.map(|c| (c.app_id.as_deref(), c.org_id.as_deref())) {
        Some((Some(app), _)) => format!("app:{app}"),
        Some((None, Some(org))) => format!("org:{org}"),
        _ => "platform".to_string(),
    }
}

/// `owner` as the file-deletion queue's scope and tenant id.
fn scope_of(owner: &str) -> (&str, &str) {
    owner.split_once(':').unwrap_or((owner, owner))
}

/// Where an upload's file is kept in litegen's own store. The owner is in the
/// key, so a caller only ever reads its own: another's id finds nothing.
fn store_key(owner: &str, id: Uuid) -> String {
    let (scope, tenant) = scope_of(owner);
    format!("litegen/uploads/{scope}/{tenant}/{id}")
}

/// Whether `owner` still exists: a deleted app's or org's link takes nothing.
async fn stands(db: &dyn DatabaseStore, owner: &str) -> Result<bool, sqlx::Error> {
    match scope_of(owner) {
        ("app", app) => Ok(db.get_application(app).await?.is_some()),
        ("org", org) => Ok(db.get_organization(org).await?.is_some()),
        _ => Ok(true),
    }
}

/// The bytes of the caller's upload `id`. One that was never sent, that is
/// gone, or that is another app's gets the same answer.
pub(crate) async fn read(state: &AppState, ctx: Option<&KeyContext>, id: &str) -> Result<bytes::Bytes, SourceError> {
    let missing = || {
        SourceError::NotFound(format!(
            "upload {id} is not there: send its file to the link POST /v1/uploads gave for it, or make a new one \
             (litegen deletes an upload after 24 hours)"
        ))
    };
    let key = store_key(&owner_of(ctx), Uuid::parse_str(id).map_err(|_| missing())?);
    match state.router.model3d_store.get(&key).await {
        Ok(Some((bytes, _))) => Ok(bytes),
        Ok(None) => Err(missing()),
        Err(e) => {
            tracing::warn!(upload_id = %id, error = %e, "could not read an upload back");
            Err(SourceError::Fetch(format!("upload {id} could not be read from litegen's store; try again")))
        }
    }
}

// ─── What it is ───────────────────────────────────────────────────────────────

/// What a file is by its first bytes: its kind, content type and container.
fn recognise(head: &[u8]) -> (UploadKind, Option<&'static str>, Option<&'static str>) {
    if let Some(content_type) = crate::util::content::image_content_type(head) {
        return (UploadKind::Image, Some(content_type), content_type.strip_prefix("image/"));
    }
    let model = |format: &'static str| (UploadKind::Model3d, Some(crate::store::model3d_content_type(format, "application/octet-stream")), Some(format));
    match head {
        // ISO base media: `ftyp` and the brand after the box's length.
        [_, _, _, _, b'f', b't', b'y', b'p', b'q', b't', b' ', b' ', ..] => (UploadKind::Video, Some("video/quicktime"), Some("mov")),
        [_, _, _, _, b'f', b't', b'y', b'p', ..] => (UploadKind::Video, Some("video/mp4"), Some("mp4")),
        [0x1a, 0x45, 0xdf, 0xa3, ..] => (UploadKind::Video, Some("video/webm"), Some("webm")),
        [b'g', b'l', b'T', b'F', ..] => model("glb"),
        [b'p', b'l', b'y', b'\n' | b'\r', ..] => model("ply"),
        _ if head.starts_with(b"Kaydara FBX Binary") => model("fbx"),
        _ if head.starts_with(b"PXR-USDC") => model("usdc"),
        _ if head.starts_with(b"#usda ") => model("usda"),
        // A zip's first entry is a package's root layer in a usdz.
        [b'P', b'K', 3, 4, ..] => {
            let len = head.get(26..28).map_or(0, |n| usize::from(u16::from_le_bytes([n[0], n[1]])));
            let first = head.get(30..30 + len).unwrap_or_default();
            match first.rsplit(|b| *b == b'.').next() {
                Some(b"usd" | b"usda" | b"usdc") => model("usdz"),
                Some(b"model" | b"xml" | b"rels") => model("3mf"),
                _ => (UploadKind::Unknown, None, None),
            }
        }
        _ => (UploadKind::Unknown, None, None),
    }
}

/// The name of an image format no model takes, when the file is one: what a
/// phone (HEIC) or a camera makes. The first two share MP4's container, so
/// this is asked before [`recognise`].
fn unusable_image(head: &[u8]) -> Option<&'static str> {
    match head {
        [_, _, _, _, b'f', b't', b'y', b'p', brand @ ..] => match brand.get(..4)? {
            b"heic" | b"heix" | b"heim" | b"heis" | b"hevc" | b"hevx" | b"mif1" | b"msf1" => Some("HEIC"),
            b"avif" | b"avis" => Some("AVIF"),
            _ => None,
        },
        [b'I', b'I', b'*', 0, ..] | [b'M', b'M', 0, b'*', ..] => Some("TIFF"),
        _ => None,
    }
}

/// An image's size, from its header.
fn image_size(path: &std::path::Path) -> Option<(u32, u32)> {
    image::ImageReader::open(path).ok()?.with_guessed_format().ok()?.into_dimensions().ok()
}

// ─── The routes ───────────────────────────────────────────────────────────────

/// POST /v1/uploads — A link that takes one file from your machine, to use as an input.
///
/// `PUT` the raw file to `upload_url` within 15 minutes
/// (`curl -T photo.png "<upload_url>"`; no other header is needed), then pass
/// `{ "type": "upload", "value": "<id>" }` in `reference_images`, or as
/// `source_video` or `source_model` with its `format`. Only your own app can
/// use it, and litegen deletes it 24 hours later.
///
/// Live: `curl -X POST https://app.litegen.ai/api/v1/uploads -H "Authorization: Bearer sk_live_..."`
#[utoipa::path(
    post,
    path = "/v1/uploads",
    responses(
        (status = 201, description = "The link", body = UploadLink),
        (status = 401, description = "No valid key or session", body = crate::types::ErrorResponse),
        (status = 403, description = "The key can't generate", body = crate::types::ErrorResponse),
        (status = 503, description = "This server's store can't hold uploads (`uploads_unavailable`)", body = crate::types::ErrorResponse),
    ),
    tag = "Uploads"
)]
pub async fn create_upload(State(state): State<Arc<AppState>>, ctx: Option<Extension<KeyContext>>) -> Response {
    let owner = owner_of(ctx.as_ref().map(|Extension(c)| c));
    let id = Uuid::new_v4();
    if state.router.model3d_store.url_of(&store_key(&owner, id)).is_none() {
        return unavailable();
    }
    // Whole seconds, as the link carries.
    let expires = (chrono::Utc::now() + LINK_LIFE).timestamp();
    let query = state.router.link_signer.upload_query(&owner, &id.to_string(), expires);
    let link = UploadLink {
        id: id.to_string(),
        object: "upload".into(),
        upload_url: format!("{}/v1/uploads/{id}?{query}", state.router.config.server.public_base_url()),
        upload_url_expires_at: chrono::DateTime::from_timestamp(expires, 0).unwrap_or_default(),
        max_bytes: MAX_BYTES,
    };
    (StatusCode::CREATED, Json(link)).into_response()
}

/// What an upload link carries in its query. Read as text, so a mangled link
/// gets the answer a forged one does.
#[derive(Debug, Default, serde::Deserialize)]
pub struct UploadLinkQuery {
    #[serde(default)]
    owner: String,
    #[serde(default)]
    expires: String,
    #[serde(default)]
    signature: String,
}

/// PUT /v1/uploads/{id} — Send the file an upload link takes.
///
/// The body is the raw file; the link `POST /v1/uploads` gave is the
/// permission, so no key is sent. It takes one file: a try that fails (the
/// connection broke, the file was too large) leaves it good for another.
///
/// Live: `curl -T photo.png "https://app.litegen.ai/api/v1/uploads/{id}?owner=...&expires=...&signature=..."`
#[utoipa::path(
    put,
    path = "/v1/uploads/{id}",
    params(
        ("id" = String, Path, description = "The upload's id"),
        ("owner" = String, Query, description = "From the link"),
        ("expires" = String, Query, description = "From the link"),
        ("signature" = String, Query, description = "From the link"),
    ),
    request_body(content = inline(UploadBytes), content_type = "application/octet-stream", description = "The file, raw, not a form. Any other Content-Type is accepted: litegen reads what the file is from its bytes."),
    responses(
        (status = 201, description = "The file is stored", body = Upload),
        (status = 400, description = "No file in the body (`upload_empty`), or it broke off (`body_unreadable`)", body = crate::types::ErrorResponse),
        (status = 403, description = "Not a link this server made, or its app was deleted (`upload_link_invalid`)", body = crate::types::ErrorResponse),
        (status = 408, description = "The file took too long to arrive (`body_timeout`)", body = crate::types::ErrorResponse),
        (status = 409, description = "The link has taken a file, or is taking one now (`upload_already_used`)", body = crate::types::ErrorResponse),
        (status = 410, description = "The link is over 15 minutes old (`upload_link_expired`)", body = crate::types::ErrorResponse),
        (status = 413, description = "An image over 20 MiB, or a file over the link's `max_bytes` (`upload_too_large`)", body = crate::types::ErrorResponse),
        (status = 415, description = "An image format no model takes, such as a phone's HEIC (`upload_unsupported_image`): convert it to PNG, JPEG, WebP or GIF and send that to the same link. Or a form (`upload_is_form`): send the raw file", body = crate::types::ErrorResponse),
        (status = 429, description = "Your uploads take 2 GiB already (`uploads_full`); each is deleted 24 hours after it was sent", body = crate::types::ErrorResponse),
        (status = 503, description = "The file couldn't be stored (`uploads_unavailable`); try again", body = crate::types::ErrorResponse),
    ),
    tag = "Uploads"
)]
pub async fn put_upload(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Query(link): Query<UploadLinkQuery>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let invalid = || err(StatusCode::FORBIDDEN, "upload_link_invalid", "this is not an upload link of this server; make one with POST /v1/uploads and use it as it is");
    let owner = link.owner.as_str();
    let (Ok(id), Ok(expires)) = (Uuid::parse_str(&id), link.expires.parse::<i64>()) else { return invalid() };
    if !state.router.link_signer.verify_upload(owner, &id.to_string(), expires, &link.signature) {
        return invalid();
    }
    if chrono::Utc::now().timestamp() >= expires {
        return err(StatusCode::GONE, "upload_link_expired", "this upload link is over 15 minutes old; make a new one with POST /v1/uploads");
    }
    match stands(&*state.db, owner).await {
        Ok(true) => {}
        Ok(false) => return invalid(),
        Err(e) => return failed("read an upload's owner", &e),
    }
    let header = |name| headers.get(name).and_then(|v| v.to_str().ok());
    if header(header::CONTENT_TYPE).is_some_and(|v| v.trim_start().to_ascii_lowercase().starts_with("multipart/")) {
        return err(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "upload_is_form",
            "the body is a form; send the file itself as the body, to the same link: curl --fail-with-body -T FILE \"<upload_url>\"",
        );
    }
    let announced = header(header::CONTENT_LENGTH).and_then(|v| v.parse::<u64>().ok());
    match announced {
        Some(0) => return empty(),
        Some(n) if n > MAX_BYTES => return too_large(MAX_BYTES),
        _ => {}
    }

    let key = store_key(owner, id);
    let Some(url) = state.router.model3d_store.url_of(&key) else { return unavailable() };
    let (scope, tenant) = scope_of(owner);
    let expires_at = chrono::Utc::now() + KEPT_FOR;
    let room = announced.unwrap_or(MAX_BYTES) as i64;
    let row = match state.db.reserve_upload(scope, tenant, &id.to_string(), &url, room, KEPT_FOR, MAX_HELD_BYTES).await {
        Ok(UploadReservation::Reserved(row)) => row,
        Ok(UploadReservation::Used) => {
            return err(StatusCode::CONFLICT, "upload_already_used", "this upload link has taken its file; make another with POST /v1/uploads for another file");
        }
        Ok(UploadReservation::Full) => {
            return err(
                StatusCode::TOO_MANY_REQUESTS,
                "uploads_full",
                "your uploads take up all of the 2 GiB they may; each is deleted 24 hours after it was sent",
            );
        }
        Err(e) => return failed("reserve room for an upload", &e),
    };
    // Given back unless the file gets as far as the store, so the link is
    // good for another try: before a refusal is answered, and when the caller
    // hangs up and this request is dropped where it stands.
    let mut reservation = Reservation { db: state.db.clone(), row: Some(row) };

    let received = match receive(body, state.router.model3d_store.spool_dir(), state.router.config.server.request_body_timeout()).await {
        Ok(received) => received,
        Err(refusal) => {
            reservation.give_back().await;
            return refusal;
        }
    };
    let (kind, content_type, format) = recognise(&received.head);
    let path = received.spool.path().to_path_buf();
    let size = match kind {
        UploadKind::Image => tokio::task::spawn_blocking(move || image_size(&path)).await.ok().flatten(),
        _ => None,
    };

    // From here the row stays, whatever happens: the file may be in the store.
    reservation.row = None;
    if let Err(e) = state.router.model3d_store.put_file(&key, received.spool.path(), content_type.unwrap_or("application/octet-stream")).await {
        tracing::warn!(upload_id = %id, error = %e, "could not store an upload");
        // Nothing half-stored is left, and the link is good again.
        if state.router.model3d_store.delete(&key).await.is_ok() {
            let _ = state.db.finish_tenant_file_deletion(row).await;
        }
        return unavailable();
    }
    match state.db.settle_upload(row, received.bytes as i64).await {
        Ok(true) => {}
        // Its app or org was deleted while the file arrived, and the row with
        // it: nothing else would delete this file.
        Ok(false) => {
            if let Err(e) = state.router.model3d_store.delete(&key).await {
                tracing::warn!(upload_id = %id, key = %key, error = %e, "could not delete the upload of a deleted app or org");
            }
            return invalid();
        }
        // The row still holds the size announced, and deletes the file in time.
        Err(e) => tracing::warn!(upload_id = %id, error = %e, "could not record an upload's size"),
    }
    let answer = Upload {
        id: id.to_string(),
        object: "upload".into(),
        kind,
        content_type: content_type.map(str::to_string),
        format: format.map(str::to_string),
        size_bytes: received.bytes,
        width: size.map(|(w, _)| w),
        height: size.map(|(_, h)| h),
        expires_at,
        reference: UploadReference {
            kind: SourceKind::Upload,
            value: id.to_string(),
            // A reference image has no `format`; a source needs one.
            format: format.filter(|_| kind != UploadKind::Image).map(str::to_string),
        },
    };
    (StatusCode::CREATED, Json(answer)).into_response()
}

/// The raw body, for the OpenAPI document.
#[derive(utoipa::ToSchema)]
#[schema(value_type = String, format = Binary)]
#[allow(dead_code)]
pub struct UploadBytes(Vec<u8>);

/// An upload's reservation, given back when dropped while it still holds one.
struct Reservation {
    db: Arc<dyn DatabaseStore>,
    row: Option<i64>,
}

impl Reservation {
    async fn give_back(&mut self) {
        let Some(row) = self.row.take() else { return };
        // One that can't be given back frees itself in a day.
        if let Err(e) = self.db.finish_tenant_file_deletion(row).await {
            tracing::warn!(error = %e, "could not give back the room of an upload that failed");
        }
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        if self.row.is_some() {
            let mut left = Reservation { db: self.db.clone(), row: self.row.take() };
            tokio::spawn(async move { left.give_back().await });
        }
    }
}

/// A body received whole into a spool file.
struct Received {
    spool: SpoolFile,
    head: Vec<u8>,
    bytes: u64,
}

/// Read `body` into a spool file, never into memory, refusing it as soon as
/// it is over what a file of its kind may be.
async fn receive(body: Body, spool_dir: Option<std::path::PathBuf>, within: std::time::Duration) -> Result<Received, Response> {
    use futures::StreamExt;
    use tokio::io::AsyncWriteExt;
    let spooling = |e: std::io::ErrorKind| {
        tracing::warn!(error = %e, "could not spool an upload");
        unavailable()
    };
    let (spool, mut file) = SpoolFile::create(spool_dir).await.map_err(spooling)?;
    let deadline = tokio::time::Instant::now() + within;
    let mut stream = body.into_data_stream();
    let (mut head, mut bytes) = (Vec::with_capacity(HEAD_BYTES), 0u64);
    loop {
        let chunk = match tokio::time::timeout_at(deadline, stream.next()).await {
            Err(_) => return Err(BodyError::TimedOut(within).into_response()),
            Ok(None) => break,
            Ok(Some(Err(e))) => return Err(BodyError::Unreadable(e.to_string()).into_response()),
            Ok(Some(Ok(chunk))) => chunk,
        };
        bytes += chunk.len() as u64;
        head.extend_from_slice(&chunk[..chunk.len().min(HEAD_BYTES - head.len())]);
        let most = if crate::util::content::image_content_type(&head).is_some() { MAX_IMAGE_BYTES } else { MAX_BYTES };
        if bytes > most {
            return Err(too_large(most));
        }
        file.write_all(&chunk).await.map_err(|e| spooling(e.kind()))?;
    }
    file.flush().await.map_err(|e| spooling(e.kind()))?;
    if bytes == 0 {
        return Err(empty());
    }
    if let Some(format) = unusable_image(&head) {
        return Err(err(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "upload_unsupported_image",
            &format!(
                "this is a {format} image, and models take PNG, JPEG, WebP or GIF: convert it and send that to the same link \
                 (on a Mac: sips -s format jpeg IN --out OUT.jpg; elsewhere ImageMagick: magick IN OUT.jpg)"
            ),
        ));
    }
    Ok(Received { spool, head, bytes })
}

// ─── Refusals ─────────────────────────────────────────────────────────────────

fn empty() -> Response {
    err(StatusCode::BAD_REQUEST, "upload_empty", "the body is empty: send the file itself, as curl -T <file> \"<upload_url>\" does")
}

fn too_large(most: u64) -> Response {
    let what = if most == MAX_IMAGE_BYTES { "an image" } else { "an upload" };
    err(StatusCode::PAYLOAD_TOO_LARGE, "upload_too_large", &format!("{what} may be at most {} MiB", most / (1024 * 1024)))
}

fn unavailable() -> Response {
    err(StatusCode::SERVICE_UNAVAILABLE, "uploads_unavailable", "litegen could not store the upload; try again, or ask its operator to check image_storage")
}

fn failed(what: &str, e: &sqlx::Error) -> Response {
    tracing::error!(error = %e, "could not {what}");
    unavailable()
}
