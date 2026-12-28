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
use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use uuid::Uuid;

use super::management::err;
use crate::api::extract::{ApiPath, ApiQuery};
use crate::api::middleware::body::BodyError;
use crate::api::middleware::{AppState, KeyContext};
use crate::db::{DatabaseStore, UploadReservation};
use crate::proxy::model3d_source::SourceError;
use crate::proxy::storage::SpoolFile;
use crate::types::{SourceKind, Upload, UploadKind, UploadLink, UploadReference};
use crate::util::blocking::image_work;
use crate::util::content::{beside_the_pixels, image_size_on_disk, png_size};
use crate::util::room::Room;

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

/// How long an image waits for its turn to be measured, which it has among all
/// work on pictures. Then its upload is answered without its size.
const MEASURED_WITHIN: std::time::Duration = std::time::Duration::from_secs(20);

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

/// The bytes of the caller's upload `id`, unless they are over `max` or there
/// is no `room` for them (`submit::read_stored`). One that was never sent,
/// that is gone, or that is another app's gets the same answer.
pub(crate) async fn read(state: &AppState, ctx: Option<&KeyContext>, id: &str, max: u64, room: &Room) -> Result<bytes::Bytes, SourceError> {
    let missing = || {
        SourceError::NotFound(format!(
            "upload {id} is not there: send its file to the link POST /v1/uploads gave for it, or make a new one \
             (litegen deletes an upload after 24 hours)"
        ))
    };
    let key = store_key(&owner_of(ctx), Uuid::parse_str(id).map_err(|_| missing())?);
    let store = state.router.model3d_store.as_ref();
    let read = super::submit::read_stored(store, &key, max, room, &format!("upload {id}")).await?;
    read.map(|(bytes, _)| bytes).ok_or_else(missing)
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

/// The format of a mesh by its first bytes. An obj, stl, gltf or dae, which are
/// text, don't say it there.
pub(crate) fn mesh_format(file: &[u8]) -> Option<crate::mesh::MeshFormat> {
    match recognise(&file[..file.len().min(4096)]) {
        (UploadKind::Model3d, _, Some(format)) => crate::mesh::MeshFormat::parse(format),
        _ => None,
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

// ─── The routes ───────────────────────────────────────────────────────────────

/// POST /v1/uploads — A link that takes one file from your machine, to use as an input.
///
/// `PUT` the raw file to `upload_url` within 15 minutes
/// (`curl -T photo.png "<upload_url>"`; no other header is needed), then pass
/// `{ "type": "upload", "value": "<id>" }` in `reference_images`, or as
/// `source_video` or `source_model` with its `format`. Only your own app can
/// use it, and litegen deletes it 24 hours later.
///
/// Live: `curl -X POST http://localhost:4000/v1/uploads -H "Authorization: Bearer sk_live_..."`
#[utoipa::path(
    post,
    path = "/v1/uploads",
    responses(
        (status = 201, description = "The link", body = UploadLink),
        (status = 401, description = "No valid key or session", body = crate::types::ErrorResponse),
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
/// Live: `curl -T photo.png "http://localhost:4000/v1/uploads/{id}?owner=...&expires=...&signature=..."`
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
    ApiPath(id): ApiPath<String>,
    ApiQuery(link): ApiQuery<UploadLinkQuery>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let invalid =
        || err(StatusCode::FORBIDDEN, "upload_link_invalid", "this is not an upload link of this server; make one with POST /v1/uploads and use it as it is");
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
    let store = &*state.router.model3d_store;
    let Some(url) = store.url_of(&key) else { return unavailable() };
    let file = crate::store::KeptFile::at(store, &key, &url);
    let (scope, tenant) = scope_of(owner);
    let expires_at = chrono::Utc::now() + KEPT_FOR;
    let room = announced.unwrap_or(MAX_BYTES) as i64;
    let row = match state.db.reserve_upload(scope, tenant, &id.to_string(), &file, room, KEPT_FOR, MAX_HELD_BYTES).await {
        Ok(UploadReservation::Reserved(row)) => row,
        Ok(UploadReservation::Used) => {
            return err(
                StatusCode::CONFLICT,
                "upload_already_used",
                "this upload link has taken its file; make another with POST /v1/uploads for another file",
            );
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
        UploadKind::Image => match png_size(&received.head) {
            Some(size) => Some(size),
            None => {
                let measured = image_work(beside_the_pixels(received.bytes), move || image_size_on_disk(&path));
                tokio::time::timeout(MEASURED_WITHIN, measured).await.ok().and_then(Result::ok).flatten()
            }
        },
        _ => None,
    };

    // From here the row stays, whatever happens: the file may be in the store.
    // The rest is done to its end even if the caller hangs up: its link would
    // otherwise have taken a file that isn't there.
    reservation.row = None;
    let size_bytes = received.bytes;
    let storing = keep(state.clone(), id, key, row, received, content_type.unwrap_or("application/octet-stream"));
    match crate::management::runtime::finish_even_if_dropped_with(storing).await {
        Some(Kept::Stored) => {}
        Some(Kept::Vanished) => return invalid(),
        Some(Kept::Failed) | None => return unavailable(),
    }
    let answer = Upload {
        id: id.to_string(),
        object: "upload".into(),
        kind,
        content_type: content_type.map(str::to_string),
        format: format.map(str::to_string),
        size_bytes,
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

/// What became of an upload that arrived whole.
enum Kept {
    Stored,
    /// Its app or org was deleted while it arrived.
    Vanished,
    /// The store didn't take it; the link is good again.
    Failed,
}

/// Put `received` in the store at `key` and its size on its `row`.
async fn keep(state: Arc<AppState>, id: Uuid, key: String, row: i64, received: Received, content_type: &'static str) -> Kept {
    let store = &state.router.model3d_store;
    if let Err(e) = store.put_file(&key, received.spool.path(), content_type).await {
        tracing::warn!(upload_id = %id, error = %e, "could not store an upload");
        // Nothing half-stored is left, and the link is good again. Where the
        // store can't say so, the row deletes what is there in a day.
        if store.delete(&key).await.is_ok() {
            if let Err(e) = state.db.finish_tenant_file_deletion(row).await {
                tracing::warn!(upload_id = %id, error = %e, "could not give back the link of an upload that wasn't stored");
            }
        }
        return Kept::Failed;
    }
    match state.db.settle_upload(row, received.bytes as i64).await {
        Ok(true) => {}
        // The row went with its app or org: nothing else would delete this file.
        Ok(false) => {
            if let Err(e) = store.delete(&key).await {
                tracing::warn!(upload_id = %id, key = %key, error = %e, "could not delete the upload of a deleted app or org");
            }
            return Kept::Vanished;
        }
        // The row still holds the size announced, and deletes the file in time.
        Err(e) => tracing::warn!(upload_id = %id, error = %e, "could not record an upload's size"),
    }
    Kept::Stored
}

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
    crate::api::errors::internal(crate::api::errors::Cause::from(e).of(format_args!("could not {what}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{ByteRange, ImageStorage, ImageStoreError, Served, StoredFile};
    use futures::StreamExt;
    use std::collections::HashMap;
    use std::sync::Mutex;
    use tokio::sync::Notify;

    /// A store that says when a file starts to arrive, and takes it only when
    /// it is told to.
    #[derive(Default)]
    struct SlowStore {
        started: Notify,
        go_on: Notify,
        files: Mutex<HashMap<String, bytes::Bytes>>,
    }

    #[async_trait::async_trait]
    impl ImageStorage for SlowStore {
        async fn put(&self, key: &str, _: &bytes::Bytes, _: &str) -> Result<String, ImageStoreError> {
            Ok(format!("slow://{key}"))
        }
        async fn delete(&self, key: &str) -> Result<(), ImageStoreError> {
            self.files.lock().unwrap().remove(key);
            Ok(())
        }
        async fn put_file(&self, key: &str, path: &std::path::Path, _: &str) -> Result<String, ImageStoreError> {
            self.started.notify_one();
            self.go_on.notified().await;
            let bytes = std::fs::read(path).map_err(|e| ImageStoreError::UploadFailed(e.to_string()))?;
            self.files.lock().unwrap().insert(key.to_string(), bytes.into());
            Ok(format!("slow://{key}"))
        }
        async fn open(&self, key: &str, _: Option<ByteRange>) -> Result<Option<StoredFile>, ImageStoreError> {
            let file = self.files.lock().unwrap().get(key).cloned();
            Ok(file.map(|bytes| StoredFile {
                content_type: "image/png".into(),
                len: Some(bytes.len() as u64),
                served: Served::Whole,
                accepts_ranges: false,
                body: futures::stream::once(async move { Ok(bytes) }).boxed(),
            }))
        }
        fn url_of(&self, key: &str) -> Option<String> {
            Some(format!("slow://{key}"))
        }
    }

    async fn state_with(store: Arc<dyn ImageStorage>) -> Arc<AppState> {
        state_of(store, Default::default()).await
    }

    async fn state_of(store: Arc<dyn ImageStorage>, config: crate::config::AppConfig) -> Arc<AppState> {
        let db = Arc::new(crate::db::sqlite::SqliteDatabase::connect("sqlite::memory:").await.unwrap());
        let mut router = crate::proxy::router::ProxyRouter::new(
            Arc::new(crate::proxy::registry::ProviderRegistry::new()),
            Arc::new(crate::proxy::cache::GenerationCache::new(&Default::default())),
            Arc::new(config),
        );
        router.model3d_store = store;
        Arc::new(AppState {
            router: Arc::new(router),
            db,
            master_key: None,
            registry: Arc::new(crate::capabilities::CapabilityRegistry::shipped()),
            materializer: Arc::new(crate::proxy::materializer::Materializer::new()),
            rate_limiter: Arc::new(crate::api::middleware::rate_limit::RateLimiter::new()),
            in_flight: Arc::new(crate::api::middleware::backpressure::InFlightLimit::new(4)),
            oauth: Default::default(),
            mode: crate::config::Mode::SingleTenant,
            secrets_key: None,
            dev: Default::default(),
            allow_password: true,
        })
    }

    /// A slow store and a caller with a
    /// short patience left a link that had "taken its file" and a file that
    /// wasn't there.
    #[tokio::test]
    async fn a_caller_that_hangs_up_while_its_file_is_stored_still_has_it() {
        let store = Arc::new(SlowStore::default());
        let state = state_with(store.clone()).await;
        let id = Uuid::new_v4().to_string();
        let expires = (chrono::Utc::now() + LINK_LIFE).timestamp();
        let query = state.router.link_signer.upload_query("platform", &id, expires);
        let link = ApiQuery(axum::extract::Query::<UploadLinkQuery>::try_from_uri(&format!("/?{query}").parse().unwrap()).unwrap().0);
        let file = b"\x89PNG\r\n\x1a\nthe rest of it";
        let sent = tokio::spawn(put_upload(State(state.clone()), ApiPath(id.clone()), link, HeaderMap::new(), Body::from(&file[..])));
        store.started.notified().await;
        sent.abort();
        let _ = sent.await;
        store.go_on.notify_one();
        let read_back = async {
            loop {
                match read(&state, None, &id, 1 << 20, &Room::default()).await {
                    Ok(bytes) => return bytes,
                    Err(_) => tokio::time::sleep(std::time::Duration::from_millis(5)).await,
                }
            }
        };
        let bytes = tokio::time::timeout(std::time::Duration::from_secs(5), read_back).await.expect("the file was stored all the same");
        assert_eq!(&bytes[..], file);
    }

    /// A store that hands out any file, forty seconds after it is asked.
    struct FortySeconds;

    #[async_trait::async_trait]
    impl ImageStorage for FortySeconds {
        async fn put(&self, key: &str, _: &bytes::Bytes, _: &str) -> Result<String, ImageStoreError> {
            Ok(format!("slow://{key}"))
        }
        async fn delete(&self, _: &str) -> Result<(), ImageStoreError> {
            Ok(())
        }
        async fn open(&self, _: &str, _: Option<ByteRange>) -> Result<Option<StoredFile>, ImageStoreError> {
            tokio::time::sleep(std::time::Duration::from_secs(40)).await;
            let png = crate::providers::image::mock::MockProvider::placeholder_png();
            let body = futures::stream::once(async move { Ok(png.into()) }).boxed();
            Ok(Some(StoredFile { content_type: "image/png".into(), len: None, served: Served::Whole, accepts_ranges: false, body }))
        }
    }

    /// A tenant may run the server that has the files a request names. Fifty,
    /// each within the time one may take, kept it waiting for over an hour.
    #[tokio::test]
    async fn all_the_files_a_request_names_have_one_time_together() {
        use crate::api::handlers::submit::{ready_references, ChainRequest, FileGate};
        let state = state_with(Arc::new(FortySeconds)).await;
        let schema = state.registry.resolve("mock/base64-refs-image").unwrap();
        let named = |n: usize| -> Vec<crate::types::ReferenceImage> {
            let one = |_| serde_json::json!({ "type": "upload", "value": Uuid::new_v4().to_string(), "role": "init" });
            serde_json::from_value((0..n).map(one).collect()).unwrap()
        };
        let (chain, headers) = (ChainRequest::default(), HeaderMap::new());
        tokio::time::pause();
        for (files, answered) in [(1, true), (4, false)] {
            let read = ready_references(&state, None, &schema, &named(files), &Default::default(), &FileGate::of(&chain, &headers)).await;
            let Err(refused) = read else {
                assert!(answered, "{files} files of forty seconds each were waited for");
                continue;
            };
            assert!(!answered && refused.status() == StatusCode::SERVICE_UNAVAILABLE, "{files}: {}", refused.status());
            let body: serde_json::Value = serde_json::from_slice(&axum::body::to_bytes(refused.into_body(), 4096).await.unwrap()).unwrap();
            assert_eq!(body["error"]["code"], "source_unavailable", "{body}");
        }
    }

    /// What a store waits for until it is told to go on.
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum WaitsTo {
        Read,
        /// A file it has handed out once already.
        ReadAgain,
        Write,
    }

    /// A store that has any file, and waits.
    struct WhenTold {
        waits: WaitsTo,
        read: Mutex<std::collections::HashSet<String>>,
        asked: std::sync::atomic::AtomicUsize,
        told: tokio::sync::watch::Receiver<bool>,
    }

    impl WhenTold {
        async fn wait(&self) {
            self.asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let _ = self.told.clone().wait_for(|told| *told).await;
        }
    }

    #[async_trait::async_trait]
    impl ImageStorage for WhenTold {
        async fn put(&self, key: &str, _: &bytes::Bytes, _: &str) -> Result<String, ImageStoreError> {
            if self.waits == WaitsTo::Write {
                self.wait().await;
            }
            Ok(format!("slow://{key}"))
        }
        async fn delete(&self, _: &str) -> Result<(), ImageStoreError> {
            Ok(())
        }
        async fn open(&self, key: &str, _: Option<ByteRange>) -> Result<Option<StoredFile>, ImageStoreError> {
            let first = self.read.lock().unwrap().insert(key.to_string());
            if self.waits == WaitsTo::Read || (self.waits == WaitsTo::ReadAgain && !first) {
                self.wait().await;
            }
            let png = crate::providers::image::mock::MockProvider::placeholder_png();
            let body = futures::stream::once(async move { Ok(png.into()) }).boxed();
            Ok(Some(StoredFile { content_type: "image/png".into(), len: None, served: Served::Whole, accepts_ranges: false, body }))
        }
    }

    /// A request that waits for a file it names, or for its image to be
    /// written, runs nothing meanwhile, and leaves its place to one that does.
    /// The server that has the file, or takes it, may be anybody's: with a slow
    /// one, as many requests as may run at once, for hardly any money, turned
    /// everybody else's away.
    #[tokio::test]
    async fn a_request_that_waits_for_a_file_leaves_its_place_to_another() {
        use tower::ServiceExt as _;
        let mut turned_away = Vec::new();
        for waits in [WaitsTo::Read, WaitsTo::ReadAgain, WaitsTo::Write] {
            let (tell, told) = tokio::sync::watch::channel(false);
            let store = Arc::new(WhenTold { waits, read: Mutex::default(), asked: Default::default(), told });
            // To another row, which reads the pictures again in a form of its own.
            let route = serde_json::json!({ "model": "mock/base64-refs-image", "deployments": [{ "provider": "mock", "model": "mock/multipart-refs-image" }] });
            let routes = if waits == WaitsTo::ReadAgain { vec![serde_json::from_value(route).unwrap()] } else { Vec::new() };
            let state = state_of(store.clone(), crate::config::AppConfig { model_routes: routes, ..Default::default() }).await;
            state.router.registry.register_image_provider_named("mock", Arc::new(crate::providers::image::mock::MockProvider::new())).await;
            let places = state.in_flight.capacity();
            let app = crate::api::handlers::create_router(state);
            let ask = |refs: serde_json::Value, keep: bool| {
                let body = serde_json::json!({ "model": "mock/base64-refs-image", "prompt": "a hill", "reference_images": refs }).to_string();
                let mut request = axum::http::Request::post("/v1/images/generations").header("content-type", "application/json");
                if !keep {
                    request = request.header("x-litegen-keep-outputs", "false");
                }
                let (app, request) = (app.clone(), request.body(Body::from(body)).unwrap());
                async move {
                    let answer = app.oneshot(request).await.unwrap();
                    let status = answer.status();
                    (
                        status,
                        String::from_utf8_lossy(&axum::body::to_bytes(answer.into_body(), usize::MAX).await.unwrap()).chars().take(200).collect::<String>(),
                    )
                }
            };
            let upload = || serde_json::json!([{ "type": "upload", "value": Uuid::new_v4().to_string(), "role": "init" }]);
            let waiting: Vec<_> = (0..places).map(|_| tokio::spawn(ask(upload(), true))).collect();
            let asked = async {
                while store.asked.load(std::sync::atomic::Ordering::SeqCst) < places {
                    tokio::time::sleep(std::time::Duration::from_millis(5)).await
                }
            };
            tokio::time::timeout(std::time::Duration::from_secs(20), asked).await.unwrap_or_else(|_| panic!("{waits:?}: each comes to the store"));
            let png = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, crate::providers::image::mock::MockProvider::placeholder_png());
            let (status, body) = ask(serde_json::json!([{ "type": "base64", "value": png, "role": "init" }]), false).await;
            if status != StatusCode::OK {
                turned_away.push(format!("{waits:?}: {body}"));
            }
            tell.send(true).unwrap();
            for one in waiting {
                let (status, body) = one.await.unwrap();
                assert_eq!(status, StatusCode::OK, "{waits:?}, it goes on once the store does: {body}");
            }
        }
        assert_eq!(turned_away, Vec::<String>::new());
    }

    /// A deployment whose row can't be made ready is passed over, and the next
    /// one is asked. The request ran on without a place then.
    #[tokio::test]
    async fn a_request_goes_on_to_its_next_deployment_with_a_place() {
        use crate::api::handlers::submit::{ChainRequest, FileGate, ForAnotherRow};
        use crate::proxy::router::NotReady;
        let state = state_with(Arc::new(FortySeconds)).await;
        let places = crate::api::middleware::backpressure::InFlightLimit::new(1);
        let place = places.place().unwrap();
        let (chain, headers, ctx) = (ChainRequest::default(), HeaderMap::new(), Default::default());
        let row = ForAnotherRow { state: &state, key_ctx: None, gate: &FileGate::of(&chain, &headers), sent: &[], ctx: &ctx, place: &place };
        let gone = async {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            assert!(!places.is_full(), "another's while it is waited for");
            Err::<(), _>(NotReady::Ever("the file is gone".into()))
        };
        assert_eq!(row.fetched(gone).await, Err(NotReady::Ever("the file is gone".into())));
        assert!(places.is_full(), "it goes on without a place");
    }
}
