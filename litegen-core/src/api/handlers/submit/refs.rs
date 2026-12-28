use super::*;
use crate::api::middleware::backpressure::Place;
use crate::proxy::materializer::{MaterializeContext, MaterializeError, MaterializedRequest};
use crate::proxy::model3d_source::SourceError;
use crate::proxy::router::{LeftAlone, NotReady};
use crate::util::room::Room;

/// What a generation request that names a stored generation as an input
/// hands the operator's `file_access` hooks (SEC-FILEHOOK): the hooks the
/// router installed, if any, and the request's method and URI. Its headers
/// come from the handler's own `HeaderMap`.
#[derive(Default)]
pub struct ChainRequest {
    hooks: Option<Arc<crate::hooks::HookSet>>,
    method: axum::http::Method,
    uri: axum::http::Uri,
}

impl<S> axum::extract::FromRequestParts<S> for ChainRequest
where
    S: Send + Sync,
{
    type Rejection = std::convert::Infallible;

    fn from_request_parts(parts: &mut axum::http::request::Parts, _state: &S) -> impl std::future::Future<Output = Result<Self, Self::Rejection>> + Send {
        let chain = ChainRequest { hooks: parts.extensions.get::<Arc<crate::hooks::HookSet>>().cloned(), method: parts.method.clone(), uri: parts.uri.clone() };
        async move { Ok(chain) }
    }
}

/// What a `file_access` hook sees of a stored file: `gen`'s asset at `index`.
pub(in crate::api::handlers) fn file_view(gen: &crate::types::Generation, index: usize, asset: &crate::types::GenerationAsset) -> serde_json::Value {
    let end_user = gen.metadata.as_ref().and_then(|m| m.get("end_user")).and_then(|v| v.as_str());
    serde_json::json!({
        "generation_id": gen.id,
        "index": index,
        "kind": asset.kind,
        "format": asset.format,
        "size_bytes": asset.size_bytes,
        "media_type": gen.media_type,
        "model": gen.model,
        "created_at": gen.created_at,
        "created_by": {
            "key_id": gen.key_id.map(|k| k.to_string()),
            "app_id": gen.app_id,
            "org_id": gen.org_id,
            "end_user": end_user,
        },
    })
}

/// The operator's `file_access` hooks, for a request that names a stored
/// generation as an input (SEC-FILEHOOK): the hooks, if any, and the request
/// as `pre_call` left it.
pub(in crate::api::handlers) struct FileGate<'a> {
    hooks: Option<&'a crate::hooks::HookSet>,
    method: &'a axum::http::Method,
    uri: &'a axum::http::Uri,
    headers: &'a axum::http::HeaderMap,
}

impl<'a> FileGate<'a> {
    pub(in crate::api::handlers) fn of(chain: &'a ChainRequest, headers: &'a axum::http::HeaderMap) -> Self {
        FileGate { hooks: chain.hooks.as_deref(), method: &chain.method, uri: &chain.uri, headers }
    }

    /// May the caller read `asset`, the file of `gen` this request has chosen
    /// to read? Asked once litegen's own checks passed, as the file route
    /// asks; `Err` is the hook's own answer (`refused_by_hook`, `hook_failed`).
    pub(in crate::api::handlers) async fn allows(
        &self,
        key_ctx: Option<&KeyContext>,
        gen: &crate::types::Generation,
        asset: &crate::types::GenerationAsset,
    ) -> Result<(), axum::response::Response> {
        let Some(hooks) = self.hooks else { return Ok(()) };
        let file = file_view(gen, asset.index as usize, asset);
        crate::hooks::file_access(hooks, self.method, self.uri, self.headers, key_ctx, file).await
    }
}

/// Why a request can't use a stored generation it names as an input.
pub(in crate::api::handlers) enum ChainRefusal {
    /// litegen's own refusal, answered in the input's error shape.
    Source(SourceError),
    /// The operator's `file_access` hook's answer, sent as it is.
    Hook(axum::response::Response),
}

impl From<SourceError> for ChainRefusal {
    fn from(e: SourceError) -> Self {
        ChainRefusal::Source(e)
    }
}

/// Build a small summary of reference images for artifact storage.
/// Intentionally omits actual bytes — just role, kind, and a size hint.
pub(in crate::api::handlers) fn build_refs_meta(refs: &[crate::types::ReferenceImage]) -> Option<serde_json::Value> {
    if refs.is_empty() {
        return None;
    }
    let summaries: Vec<serde_json::Value> = refs
        .iter()
        .map(|r| {
            let source_summary = match r.kind {
                crate::types::RefImageKind::Url => format!("url {}", r.value.chars().take(80).collect::<String>()),
                crate::types::RefImageKind::Base64 => format!("blob {}KB", r.value.len() / 1024),
                crate::types::RefImageKind::Blob => format!("field {}", r.value.chars().take(40).collect::<String>()),
                crate::types::RefImageKind::Generation => format!("generation {}", r.value.chars().take(80).collect::<String>()),
                crate::types::RefImageKind::Upload => format!("upload {}", r.value.chars().take(80).collect::<String>()),
            };
            serde_json::json!({
                "role": r.role,
                "kind": format!("{:?}", r.kind).to_lowercase(),
                "source_summary": source_summary,
            })
        })
        .collect();
    Some(serde_json::json!(summaries))
}

/// How long the files a request names may take to come before the log says
/// whose request it is.
const SLOW: std::time::Duration = std::time::Duration::from_secs(20);

/// What a request holds while it only waits, beside what it has said: its task,
/// and a connection at either end.
const WAITING: u64 = 160 * 1024;

/// What `fetching` a request's files comes to. It runs nothing until they are
/// there, so another request has its `place`, and what it holds counts in its
/// `room`. Then it goes on, once there is a place for it again. `full` is the
/// answer when there is no room, or no place in time.
async fn while_it_waits<T, E>(
    (place, room): (&Place, &Room),
    key_ctx: Option<&KeyContext>,
    fetching: impl std::future::Future<Output = Result<T, E>>,
    full: impl Fn() -> E,
) -> Result<T, E> {
    let mut fetching = std::pin::pin!(fetching);
    if let std::task::Poll::Ready(done) = futures::poll!(fetching.as_mut()) {
        return done;
    }
    room.copy(WAITING).map_err(|_| full())?;
    let began = std::time::Instant::now();
    let fetched = place.free_while(fetching).await;
    let took = began.elapsed();
    if took > SLOW {
        let (org, key) = (key_ctx.and_then(|c| c.org_id.as_deref()), key_ctx.and_then(|c| c.key_id).map(|id| id.to_string()));
        tracing::warn!(org, key, seconds = took.as_secs(), "the files that a request names were slow to come");
    }
    let fetched = fetched?;
    if place.again().await {
        Ok(fetched)
    } else {
        Err(full())
    }
}

/// [`while_it_waits`], for what a request needs before anything is sent.
pub(in crate::api::handlers) async fn fetched<T>(
    held: (&Place, &Room),
    key_ctx: Option<&KeyContext>,
    fetching: impl std::future::Future<Output = Result<T, axum::response::Response>>,
) -> Result<T, axum::response::Response> {
    while_it_waits(held, key_ctx, fetching, || crate::api::middleware::validator::at_capacity().into_response()).await
}

/// `refs`, a request's references, read and in the form `schema`'s vendor
/// takes. `Err` is the caller's answer.
pub(in crate::api::handlers) async fn ready_references(
    state: &Arc<AppState>,
    key_ctx: Option<&KeyContext>,
    schema: &crate::capabilities::ModelSchema,
    refs: &[crate::types::ReferenceImage],
    ctx: &MaterializeContext,
    gate: &FileGate<'_>,
) -> Result<MaterializedRequest, axum::response::Response> {
    let refused = |e: SourceError| source_refusal(&e, "reference_images", &schema.id).into_response();
    let unusable = |why: &str| param_rejection("validation_error", "reference_images", why, &schema.id);
    let ready = in_one_time(async {
        let refs = resolve_generation_refs(state, key_ctx, refs, gate, &ctx.room).await.map_err(|why| match why {
            ChainRefusal::Source(e) => refused(e),
            ChainRefusal::Hook(answer) => answer,
        })?;
        state.materializer.materialize(schema, refs, ctx).await.map_err(|e| match e {
            MaterializeError::Source(e) => refused(e),
            MaterializeError::Fetch { ref url, .. } => unusable(&unfetched(state, url, &e.to_string(), true)),
            e => unusable(&e.to_string()),
        })
    });
    ready.await.unwrap_or_else(|late| Err(refused(late)))
}

/// What `reading` the images a request names comes to, within one time for all
/// of them together: whoever sent it may run the servers that have them.
async fn in_one_time<T>(reading: impl std::future::Future<Output = T>) -> Result<T, SourceError> {
    in_its_time(MAX_KEPT_IMAGE_BYTES, "what the request names", async { Ok(reading.await) }).await
}

/// Makes a request ready for a deployment that runs a row of its own
/// ([`MakeReady`](crate::proxy::router::MakeReady)): what it sent is read once
/// more, in the form that row's vendor takes. What was read before isn't kept
/// for it: few requests come to a second row. What it reads are copies of what
/// the request holds already, and take its room as such.
pub(in crate::api::handlers) struct ForAnotherRow<'a> {
    pub(in crate::api::handlers) state: &'a Arc<AppState>,
    pub(in crate::api::handlers) key_ctx: Option<&'a KeyContext>,
    pub(in crate::api::handlers) gate: &'a FileGate<'a>,
    /// The references as the caller sent them, and the form's parts.
    pub(in crate::api::handlers) sent: &'a [crate::types::ReferenceImage],
    pub(in crate::api::handlers) ctx: &'a MaterializeContext,
    pub(in crate::api::handlers) place: &'a Place,
}

impl ForAnotherRow<'_> {
    /// [`while_it_waits`], for a deployment whose turn has come.
    pub(in crate::api::handlers) async fn fetched<T>(&self, fetching: impl std::future::Future<Output = Result<T, NotReady>>) -> Result<T, NotReady> {
        let fetched = while_it_waits((self.place, &self.ctx.room), self.key_ctx, fetching, || not_ready(&SourceError::Busy)).await;
        // Without it the next deployment is asked, which takes a place as well.
        self.place.taken().await;
        fetched
    }

    /// `read`, the references as `schema`'s row reads them, with their content:
    /// `which` says which of the caller's each is.
    pub(in crate::api::handlers) async fn references(
        &self,
        schema: &crate::capabilities::ModelSchema,
        read: &[crate::types::ReferenceImage],
        which: &[usize],
    ) -> Result<MaterializedRequest, NotReady> {
        let refs: Vec<crate::types::ReferenceImage> =
            read.iter().zip(which).filter_map(|(r, at)| Some(crate::types::ReferenceImage { value: self.sent.get(*at)?.value.clone(), ..r.clone() })).collect();
        let ctx = MaterializeContext { room: self.ctx.room.for_copies(), ..self.ctx.clone() };
        let ready = in_one_time(async {
            let refs = resolve_generation_refs(self.state, self.key_ctx, &refs, self.gate, &ctx.room).await.map_err(|why| match why {
                ChainRefusal::Source(e) => not_ready(&e),
                // A hook that failed, or says so itself, refused nothing.
                ChainRefusal::Hook(answer) if answer.status().is_server_error() => {
                    NotReady::Now(LeftAlone::HookFailed, "a hook that has to allow a file it names failed".to_string())
                }
                ChainRefusal::Hook(_) => NotReady::Ever("a hook refused a file it names".to_string()),
            })?;
            self.state.materializer.materialize(schema, refs, &ctx).await.map_err(|e| match e {
                MaterializeError::Source(e) => not_ready(&e),
                e => NotReady::Ever(e.to_string()),
            })
        });
        ready.await.unwrap_or_else(|late| Err(not_ready(&late)))
    }
}

/// Whether what a source is refused for passes with time.
pub(in crate::api::handlers) fn not_ready(e: &SourceError) -> NotReady {
    match e {
        SourceError::Busy => NotReady::Now(LeftAlone::NoRoom, e.message()),
        SourceError::Unavailable(_) => NotReady::Now(LeftAlone::Unreadable, e.message()),
        e => NotReady::Ever(e.message()),
    }
}

/// `r` with the image it names, read back from storage into `room`, in it:
/// every vendor form (`url`, `base64`, `multipart`) takes an inline one.
fn inlined(r: &crate::types::ReferenceImage, content_type: &str, image: bytes::Bytes, room: &Room) -> Result<crate::types::ReferenceImage, SourceError> {
    let value = room.base64(&format!("data:{content_type};base64,"), image)?;
    Ok(crate::types::ReferenceImage { kind: crate::types::RefImageKind::Base64, value, ..r.clone() })
}

/// The largest upload a reference may name: what an image by URL may be.
const MAX_IMAGE_BYTES: u64 = crate::proxy::materializer::MAX_REF_IMAGE_BYTES as u64;

/// The largest image of a generation one may. Its vendor made it, so it may be
/// larger than one litegen is sent: a 4K picture is over 20 MiB. It lies in its
/// app's own bucket, perhaps, where a tenant can put anything in its place.
const MAX_KEPT_IMAGE_BYTES: u64 = 64 * 1024 * 1024;

/// Read every `reference_images` entry that names a stored image generation
/// or an upload back into bytes (3D doc §2 rule 2): a generation after the
/// same access check `GET /v1/generations/{id}` makes, an upload from the
/// caller's own app. The entry becomes an inline `base64` reference, so every
/// vendor form (`url`, `base64`, `multipart`) takes it. One that several
/// entries name is read, and takes `room`, for each.
async fn resolve_generation_refs(
    state: &Arc<AppState>,
    key_ctx: Option<&crate::api::middleware::KeyContext>,
    refs: &[crate::types::ReferenceImage],
    gate: &FileGate<'_>,
    room: &Room,
) -> Result<Vec<crate::types::ReferenceImage>, ChainRefusal> {
    let mut out = Vec::with_capacity(refs.len());
    for r in refs {
        if r.kind == crate::types::RefImageKind::Upload {
            let bytes = crate::api::handlers::uploads::read(state, key_ctx, &r.value, MAX_IMAGE_BYTES, room).await?;
            let Some(content_type) = crate::util::content::image_content_type(&bytes) else {
                return Err(SourceError::FormatUnsupported(format!("upload {} is not a PNG, JPEG, WebP or GIF image", r.value)).into());
            };
            out.push(inlined(r, content_type, bytes, room)?);
            continue;
        }
        if r.kind != crate::types::RefImageKind::Generation {
            // An image in the request itself is held twice from here on.
            room.copy(r.value.len() as u64).map_err(SourceError::from)?;
            out.push(r.clone());
            continue;
        }
        let gen = chainable_generation(state, key_ctx, &r.value).await?;
        if gen.media_type != "image" {
            return Err(SourceError::NotFound(format!("generation {} is not an image", gen.id)).into());
        }
        if !gen.status.is_terminal() {
            return Err(SourceError::NotReady(format!("generation {} has not finished yet", gen.id)).into());
        }
        let asset = generation_assets(&gen)
            .into_iter()
            .find(|a| a.kind == "image")
            .ok_or_else(|| SourceError::NotFound(format!("generation {} has no stored image", gen.id)))?;
        gate.allows(key_ctx, &gen, &asset).await.map_err(ChainRefusal::Hook)?;
        let (bytes, kept_as) = read_asset(state, &gen, &asset, "image", MAX_KEPT_IMAGE_BYTES, room).await?;
        let content_type = match crate::util::content::image_content_type(&bytes) {
            Some(known) => known,
            // A drawing is text, which any first bytes may be.
            None if kept_as.starts_with("image/svg+xml") => "image/svg+xml",
            None => return Err(SourceError::FormatUnsupported(format!("what is kept as generation {}'s image isn't one", gen.id)).into()),
        };
        out.push(inlined(r, content_type, bytes, room)?);
    }
    Ok(out)
}
