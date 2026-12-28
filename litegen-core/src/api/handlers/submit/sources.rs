//! The files a request names instead of sending: an upload (docs/uploads.md),
//! a litegen generation's own file, or a URL (3D doc §2 rule 2). A reference
//! image, a clip (`source_video`, §5) and a mesh (`source_model`, §3A) are all
//! read here, so each is held to the same rules: no larger than its model
//! takes, refused before anything is reserved or billed, and read only where
//! there is [`Room`] for it, in its request's own share of the budget request
//! bodies are read within (`api::middleware::body`). The share pays, until the
//! request ends, for the file or for what it was made into (an image's base64,
//! a mesh converted for its vendor), once for each time the request names it,
//! and for the text of it where its vendor takes it inside a JSON
//! ([`Room::in_json`]).

use super::*;
use crate::api::errors::error_body;
use crate::api::handlers::convert::{mesh_work, slot_count, MEMORY_WAIT};
use crate::api::middleware::validator::{err_body, ValidationRejection};
use crate::capabilities::{ParamSpec, ParamSpecSourceModel};
use crate::proxy::model3d_source::{max_mesh_bytes, SourceError, MAX_SOURCE_BYTES};
use crate::store::ImageStorage;
use crate::types::{Generation, GenerationAsset, SourceKind, SourceRef};
use crate::util::heavy;
use crate::util::room::Room;
use crate::util::ssrf::time_for;
use bytes::Bytes;

/// The refusal of `param`, an input a request names, as its caller gets it.
/// One that says to try again has nothing against the input, and names none.
pub(in crate::api::handlers) fn source_refusal(e: &SourceError, param: &str, model: &str) -> ValidationRejection {
    let status = StatusCode::from_u16(e.status()).unwrap_or(StatusCode::UNPROCESSABLE_ENTITY);
    let body = match e {
        SourceError::Busy | SourceError::Unavailable(_) => error_body(status, e.code(), &e.message()),
        _ => err_body(e.code(), &e.message(), Some(param), model),
    };
    ValidationRejection(status, body)
}

/// What `reading` a file of at most `max` bytes out of its storage comes to,
/// within the time such a file has ([`time_for`]). `what` names it in the
/// error, and in the log.
pub(crate) async fn in_its_time<T>(max: u64, what: &str, reading: impl std::future::Future<Output = Result<T, SourceError>>) -> Result<T, SourceError> {
    let limit = time_for(max);
    tokio::time::timeout(limit, reading).await.unwrap_or_else(|_| {
        tracing::warn!(file = what, limit_s = limit.as_secs(), "a file did not arrive in time");
        Err(SourceError::Unavailable(format!("{what} did not arrive in time; try again")))
    })
}

/// The file whose store `says` it is so long, as it comes in `pieces`: whole,
/// unless it is over `max` bytes. It takes room as it arrives, as a body does:
/// `hold` is asked with what each piece makes of it. What its store says of its
/// length is only said, and no memory is set aside by it.
pub(crate) async fn read_pieces<E: std::fmt::Display>(
    says: Option<u64>,
    pieces: impl futures::Stream<Item = Result<Bytes, E>>,
    max: u64,
    mut hold: impl FnMut(u64) -> Result<(), crate::util::room::NoRoom>,
    what: &str,
) -> Result<Bytes, SourceError> {
    use futures::StreamExt;
    let within = |bytes: u64| if bytes > max { Err(SourceError::TooLarge { bytes, max }) } else { Ok(bytes) };
    within(says.unwrap_or(0))?;
    let (mut pieces, mut read) = (std::pin::pin!(pieces), Vec::new());
    while let Some(piece) = pieces.next().await {
        let piece = piece.map_err(|e| unreadable(what, &e))?;
        hold(within((read.len() + piece.len()) as u64)?)?;
        read.extend_from_slice(&piece);
    }
    // It grew by doubling, and what is empty of it counts nowhere.
    read.shrink_to_fit();
    Ok(read.into())
}

fn unreadable(what: &str, why: &dyn std::fmt::Display) -> SourceError {
    tracing::warn!(file = what, error = %why, "could not read a stored file back");
    SourceError::Unavailable(format!("{what} could not be read from its storage; try again"))
}

/// The file at `key` and its content type, whole, unless it is over `max`
/// bytes, takes too long to come ([`in_its_time`]) or there is no `room` for it
/// ([`read_pieces`]). `None` when nothing is there. `what` names it in an
/// error.
pub(in crate::api) async fn read_stored(store: &dyn ImageStorage, key: &str, max: u64, room: &Room, what: &str) -> Result<Option<(Bytes, String)>, SourceError> {
    let read = async {
        let Some(file) = store.open(key, None).await.map_err(|e| unreadable(what, &e))? else { return Ok(None) };
        let bytes = read_pieces(file.len, file.body, max, room.for_a_file(), what).await?;
        Ok(Some((bytes, file.content_type)))
    };
    in_its_time(max, what, read).await
}

/// `asset`, one of `gen`'s kept files, and its content type, from whichever
/// store has it: the app's own bucket or litegen's. `what` is what it is
/// ("video", "mesh").
pub(in crate::api) async fn read_asset(
    state: &AppState,
    gen: &Generation,
    asset: &GenerationAsset,
    what: &str,
    max: u64,
    room: &Room,
) -> Result<(Bytes, String), SourceError> {
    let named = format!("generation {}'s {what}", gen.id);
    if let Some(why) = crate::proxy::retention::why_deleted(gen, &state.router.config.image_storage) {
        return Err(SourceError::NotFound(format!("{named} is no longer stored: the generation's files {why}")));
    }
    // The look for its store asks each that may have it, a tenant's among them.
    let read = async {
        let stores = crate::proxy::retention::stores_for(&crate::access::present::Presenting::of(state), gen.app_id.as_deref()).await;
        let found = stores.find(&gen.id, &crate::store::KeptFile::of(gen, &asset.url)).await.map_err(|why| {
            tracing::warn!(generation_id = %gen.id, reason = %why, "could not look for a stored file");
            SourceError::Unavailable(format!("{named} could not be read from its storage; try again"))
        })?;
        let Some((store, key)) = found else { return Err(SourceError::NotFound(format!("{named} is not held by litegen's storage"))) };
        let read = read_stored(store, &key, max, room, &named).await?;
        read.ok_or_else(|| SourceError::NotFound(format!("{named} is no longer stored")))
    };
    in_its_time(max, &named, read).await
}

/// Why the file at `url`, which a request names, can't be had. Where it is one that litegen keeps itself, with what names
/// it instead: litegen fetches public addresses alone, and a link of its own may name this very computer, or ask for a
/// key. A generation's id stands for its clip, its mesh or, as a reference image (`as_picture`), its first picture.
pub(in crate::api::handlers) fn unfetched(state: &AppState, url: &str, why: &str, as_picture: bool) -> String {
    let link = url.split(['?', '#']).next().unwrap_or(url);
    let file_route = format!("{}/v1/generations/", state.router.config.server.public_base_url());
    let (generation, first) = match link.strip_prefix(&file_route).and_then(|rest| rest.split_once("/assets/")) {
        Some((id, index)) => (id.to_string(), index.split('/').next() == Some("0")),
        None => {
            let key = state.router.model3d_store.key_of(link);
            let Some((key, id)) = key.as_deref().and_then(|key| Some((key, crate::store::generation_of(key)?))) else { return why.to_string() };
            (id.to_string(), key.rsplit('/').next().is_some_and(|name| name.starts_with("image_0")))
        }
    };
    if as_picture && !(first && generation.starts_with("litegen-img-")) {
        return format!("{why}. LiteGen keeps that file itself: send it through POST /v1/uploads, and name what that answers instead");
    }
    format!("{why}. LiteGen keeps that file itself: name its generation instead, as {{\"type\": \"generation\", \"value\": \"{generation}\"}}")
}

/// What a public URL answers, unless it is over `max` bytes or there is no
/// `room` for it.
async fn read_url(url: &str, max: u64, room: &Room) -> Result<Bytes, SourceError> {
    let (bytes, _) = crate::util::ssrf::fetch(url, max, time_for(max), room).await?;
    Ok(bytes.into())
}

/// A file the request holds as base64 (a `data:` prefix is allowed). It came
/// in the body, which is charged already.
fn read_base64(value: &str, max: u64) -> Result<Bytes, SourceError> {
    let bytes = crate::util::content::decode_base64(value).map_err(|e| SourceError::FormatUnsupported(format!("the source is not base64: {e}")))?;
    if bytes.len() as u64 > max {
        return Err(SourceError::TooLarge { bytes: bytes.len() as u64, max });
    }
    Ok(Bytes::from(bytes))
}

/// The bytes of a source that isn't a generation.
async fn read_source(state: &AppState, key_ctx: Option<&KeyContext>, src: &SourceRef, max: u64, room: &Room) -> Result<Bytes, SourceError> {
    match src.kind {
        SourceKind::Upload => crate::api::handlers::uploads::read(state, key_ctx, &src.value, max, room).await,
        SourceKind::Base64 => read_base64(&src.value, max),
        SourceKind::Url => read_url(&src.value, max, room).await.map_err(|e| match e {
            SourceError::Fetch(why) => SourceError::Fetch(unfetched(state, &src.value, &why, false)),
            e => e,
        }),
        SourceKind::Generation => Err(SourceError::NotFound(format!("generation {} is not one you can read", src.value))),
    }
}

// ─── A clip ───────────────────────────────────────────────────────────────────

/// Read a video operation's `source_video` (3D doc §5), if the request has
/// one: a generation after the same access check `GET /v1/generations/{id}`
/// makes, an upload, a URL fetched as a public one, or base64; then measured,
/// and refused before billing when the model cannot take it — another
/// account's clip where only the vendor's own chain (`source_not_chainable`),
/// a clip litegen cannot read or of a size or length the model doesn't take,
/// or a `time_range` past its end. Where the price follows the clip, its length is
/// measured as strictly as a price needs (`video_probe::measure`), and the
/// bytes measured are the ones the adapter sends: never the caller's URL,
/// which could answer differently the next time. `own_key` is whether the job
/// runs on the org's own vendor account.
pub(in crate::api::handlers) async fn resolve_source_video(
    state: &Arc<AppState>,
    key_ctx: Option<&KeyContext>,
    validated: &ValidatedVideo,
    own_key: bool,
    gate: &FileGate<'_>,
) -> Result<Option<crate::providers::VideoSource>, axum::response::Response> {
    let Some(src) = validated.request.source_video.as_ref() else { return Ok(None) };
    let (schema, time_range, room) = (&*validated.schema, validated.request.time_range, &validated.ctx.room);
    // Which vendor account the job runs on: a vendor that extends only its
    // own generations takes only those made on this account.
    let vendor_account = vendor_account(key_ctx, own_key);
    let refuse = |e: SourceError| source_refusal(&e, "source_video", &schema.id).into_response();
    let spec = match schema.params.get("source_video") {
        Some(ParamSpec::SourceVideo(s)) => s,
        _ => return Err(refuse(SourceError::FormatUnsupported("this model takes no source_video".into()))),
    };
    let not_chainable = |msg: String| {
        (StatusCode::BAD_REQUEST, Json(err_body("source_not_chainable", &msg, Some("source_video"), &schema.id))).into_response()
    };
    // A vendor that works only on its own earlier generations takes no URL
    // or upload: refused before anything is fetched.
    if spec.own_generations_only && src.kind != SourceKind::Generation {
        return Err(not_chainable(format!("'{}' works only on its own vendor's generations, made on this account: send one's generation id", schema.id)));
    }
    let max = spec.max_bytes.unwrap_or(MAX_SOURCE_BYTES).min(MAX_SOURCE_BYTES);
    let (bytes, content_type) = match src.kind {
        SourceKind::Generation => {
            let gen = chainable_generation(state, key_ctx, &src.value).await.map_err(refuse)?;
            if gen.media_type != "video" {
                return Err(refuse(SourceError::NotFound(format!("generation {} is not a video", gen.id))));
            }
            if gen.status != GenerationStatus::Completed {
                return Err(refuse(SourceError::NotReady(format!("generation {} has not finished", gen.id))));
            }
            // The account that made it: rows from before it was recorded ran
            // on the platform's.
            let made_on = gen.metadata.as_ref().and_then(|m| m.get("vendor_account")).and_then(|v| v.as_str()).unwrap_or("platform");
            let own = gen.provider == schema.provider && made_on == vendor_account;
            if spec.own_generations_only && !own {
                return Err(not_chainable(format!(
                    "'{}' works only on its own vendor's generations, made on this account; {} was made by {} on another",
                    schema.id, gen.id, gen.provider
                )));
            }
            let asset = generation_assets(&gen)
                .into_iter()
                .find(|a| a.kind == "video")
                .ok_or_else(|| refuse(SourceError::NotFound(format!("generation {} has no stored video", gen.id))))?;
            gate.allows(key_ctx, &gen, &asset).await?;
            read_asset(state, &gen, &asset, "video", max, room).await.map_err(refuse)?
        }
        _ => (read_source(state, key_ctx, src, max, room).await.map_err(refuse)?, video_content_type(src.format.as_deref())),
    };
    // What the bytes are, whatever the request or the store calls them: the
    // vendor reads the bytes, and so does the price.
    let takes = |formats: &[&str]| spec.formats.iter().any(|f| formats.contains(&f.as_str()));
    let named = video_container(&content_type).map(|c| vec![c]).unwrap_or_default();
    if let Some(is) = [container_of(&bytes).to_vec(), named].into_iter().find(|is| !is.is_empty() && !takes(is)) {
        let what = if src.kind == SourceKind::Generation { format!("generation {}", src.value) } else { "the source".to_string() };
        let why = format!("{what} is a {}; this model takes {}", is[0], spec.formats.join(" or "));
        return Err(refuse(SourceError::FormatUnsupported(why)));
    }
    // Reading a clip walks all of it, so not on a thread that serves others.
    let (clip, priced) = (bytes.clone(), crate::capabilities::pricing::priced_by_source(schema));
    let read = tokio::task::spawn_blocking(move || {
        if priced { crate::proxy::video_probe::measure(&clip) } else { Ok(crate::proxy::video_probe::probe(&clip)) }
    });
    let media = read
        .await
        .unwrap_or_else(|e| {
            tracing::error!(error = %e, "reading a source clip failed");
            Err("litegen cannot read this clip".into())
        })
        .map_err(|why| refuse(SourceError::FormatUnsupported(why)))?;
    let duration_s = media
        .duration_s
        .filter(|d| *d > 0.0)
        .ok_or_else(|| refuse(SourceError::FormatUnsupported("litegen cannot read the source clip's length".into())))?;
    if let Some(min) = spec.min_duration_s.filter(|min| duration_s < *min - 1e-6) {
        return Err(refuse(SourceError::FormatUnsupported(format!("the source is {duration_s} s; this model takes at least {min} s"))));
    }
    if let Some(max) = spec.max_duration_s.filter(|max| duration_s > *max + GRACE_S + 1e-6) {
        return Err(refuse(SourceError::FormatUnsupported(format!("the source is {duration_s} s; this model takes at most {max} s"))));
    }
    if let Some(r) = time_range.filter(|r| r.end_s > duration_s + 1e-6) {
        let msg = format!("time_range ends at {} s; the source is {duration_s} s long", r.end_s);
        return Err((StatusCode::BAD_REQUEST, Json(err_body("param_out_of_range", &msg, Some("time_range"), &schema.id))).into_response());
    }
    Ok(Some(crate::providers::VideoSource { bytes, content_type, duration_s, fps: media.fps, width: media.width, height: media.height }))
}

/// How far past a model's longest source a clip may run: one made to last 8 s
/// often holds a frame more. (Kling's own page has "3-30s" as "Max duration:
/// 30.05s".)
const GRACE_S: f64 = 0.05;

/// The container a stored video's content type names, of those a model lists.
fn video_container(content_type: &str) -> Option<&'static str> {
    match content_type.split(';').next().unwrap_or_default().trim() {
        "video/mp4" => Some("mp4"),
        "video/quicktime" => Some("mov"),
        "video/webm" => Some("webm"),
        "image/gif" => Some("gif"),
        _ => None,
    }
}

/// A video container's content type from its format name.
fn video_content_type(format: Option<&str>) -> String {
    match format.map(str::to_ascii_lowercase).as_deref() {
        Some("gif") => "image/gif",
        Some("webm") => "video/webm",
        Some("mov") => "video/quicktime",
        _ => "video/mp4",
    }
    .to_string()
}

/// The formats a video's first bytes may be, or none when litegen doesn't know
/// them. MP4 and MOV are one family of boxes, told apart by a brand that half
/// the world's files get wrong, so either name does for them.
fn container_of(bytes: &[u8]) -> &'static [&'static str] {
    match bytes {
        [b'G', b'I', b'F', b'8', ..] => &["gif"],
        [0x1a, 0x45, 0xdf, 0xa3, ..] => &["webm"],
        [_, _, _, _, b'f', b't', b'y', b'p', ..] => &["mp4", "mov"],
        _ => &[],
    }
}

// ─── A mesh ───────────────────────────────────────────────────────────────────

/// Source meshes read and converted at once, process-wide. As many as the free
/// converter runs, since the same reader and writer, on the same kind of file,
/// take the same time; but never its slots: what is paid for waits for nobody
/// who converts for free.
fn source_slots() -> &'static tokio::sync::Semaphore {
    static SLOTS: std::sync::OnceLock<tokio::sync::Semaphore> = std::sync::OnceLock::new();
    SLOTS.get_or_init(|| tokio::sync::Semaphore::new(slot_count()))
}

/// Read an operation's `source_model` and get it ready for the vendor (3D doc
/// §3A): a generation is read back from storage after the same access check
/// `GET /v1/generations/{id}` makes, an upload or a URL is read, base64 is
/// decoded; then litegen's own reader refuses what the vendor would refuse and
/// converts the rest to a container the model takes. Returns the adapter's
/// input and the lineage its row records.
pub(in crate::api::handlers) async fn resolve_source_model(
    state: &Arc<AppState>,
    key_ctx: Option<&KeyContext>,
    validated: &ValidatedModel3d,
    spec: &ParamSpecSourceModel,
    src: &SourceRef,
    vendor_account: &str,
    gate: &FileGate<'_>,
) -> Result<(crate::providers::SourceInput, serde_json::Value), ChainRefusal> {
    use crate::proxy::model3d_source::{pick_source_mesh, prepare};
    let (provider, room) = (validated.schema.provider.as_str(), &validated.ctx.room);
    // As large as litegen reads any: its own, which has been paid for, on every
    // machine.
    let most = if src.kind == SourceKind::Generation { crate::mesh::MAX_INPUT_BYTES as u64 } else { max_mesh_bytes() };
    // One that will be converted is held to its vendor's size as it goes to
    // the vendor (`prepare`), and may be larger as it is sent.
    let most_as = |sent: &str| match spec.formats.iter().any(|taken| taken.eq_ignore_ascii_case(sent)) {
        true => spec.max_bytes.unwrap_or(u64::MAX).min(most),
        false => most,
    };
    let (bytes, format, origin) = match src.kind {
        SourceKind::Generation => {
            let gen = chainable_generation(state, key_ctx, &src.value).await?;
            // The engine picks the mesh; the operator's hook is asked about
            // that one before it is read.
            let pick = pick_source_mesh(&gen, spec)?;
            gate.allows(key_ctx, &gen, &pick).await.map_err(ChainRefusal::Hook)?;
            let (bytes, _) = read_asset(state, &gen, &pick, "mesh", most_as(&pick.format), room).await?;
            (bytes, pick.format, Some(gen))
        }
        _ => {
            let format = src.format.clone().unwrap_or_default();
            (read_source(state, key_ctx, src, most_as(&format), room).await?, format, None)
        }
    };
    let received = bytes.len() as u64;
    let format = format.to_ascii_lowercase();
    let spec_owned = spec.clone();
    // The caller's bytes, read under the server's `mesh.draco` settings, as
    // the converter and delivery read theirs.
    let draco = state.router.config.mesh.draco.options();
    let slot = tokio::time::timeout(MEMORY_WAIT, source_slots().acquire()).await.map_err(|_| SourceError::Busy)?;
    let own = src.kind == SourceKind::Generation;
    let work = move |memory: Option<usize>| {
        let _held = &slot;
        // One that a generation made is worked on whatever it takes: with all
        // there is to itself, nothing bounds it. So it asks for no more.
        let memory = memory.filter(|has| !own || heavy::in_all().is_some_and(|most| (*has as u64) < most));
        prepare(bytes.clone(), &format, &spec_owned, most, draco, memory)
    };
    let needed: fn(&SourceError) -> Option<usize> = if own {
        |e| e.memory_needed().map(|needs| heavy::in_all().map_or(needs, |all| needs.min(all as usize)))
    } else {
        SourceError::memory_needed
    };
    let prepared = mesh_work(received as usize, needed, work).await.map_err(|e| match e {
        heavy::NotDone::NoRoom => SourceError::Busy,
        heavy::NotDone::Broke(e) => {
            tracing::error!(error = %e, "reading a source mesh failed");
            SourceError::FormatUnsupported("litegen could not read the source".into())
        }
    })??;
    // One converted to a container the model takes is held in its place.
    room.grow(received, prepared.bytes.len() as u64).map_err(SourceError::from)?;
    // The vendor's own task id, when it made the source on this same account.
    // An animation's own task is no rig: one chained from an animation (or a
    // chain of them) gets the rig it came from, its recorded source, which is
    // what Tripo and Meshy animate.
    let mut chain_from = origin.clone();
    for _ in 0..8 {
        let Some(g) = chain_from.as_ref() else { break };
        let animation = state
            .registry
            .resolve(&g.model)
            .or_else(|| state.registry.retired(&g.model))
            .is_some_and(|m| m.task == crate::capabilities::ModelTask::Animate);
        if !animation {
            break;
        }
        let up = g.metadata.as_ref().and_then(|m| m["source"]["generation_id"].as_str()).map(str::to_string);
        chain_from = match up {
            Some(id) => state.db.get_generation(&id).await.ok().flatten(),
            None => None,
        };
    }
    let own = chain_from
        .as_ref()
        .filter(|g| g.provider == provider)
        .filter(|g| g.metadata.as_ref().and_then(|m| m.get("vendor_account")).and_then(|v| v.as_str()) == Some(vendor_account));
    // And the joint naming that rig was delivered in (3D doc §3B), from the
    // plan its row recorded, whichever provider made it: the vendor
    // animates the rig as it stored it, in its own names, so an animation
    // of it is delivered in this naming (`DeliveryPlan::for_request`). A
    // row whose plan is missing or does not read names none.
    let joint_naming = chain_from
        .as_ref()
        .and_then(|g| g.metadata.as_ref()?["delivery"]["joint_naming"].as_str().map(str::to_string));
    // Where the source's delivered mesh faces, by its own manifest: an
    // operation that keeps its source's axes faces there too.
    let front = origin.as_ref().and_then(|g| {
        g.metadata.as_ref()?["assets"]
            .as_array()?
            .iter()
            .find(|a| a["kind"] == "mesh")?["scene"]["front"]
            .as_str()
            .map(str::to_string)
    });
    let mut record = serde_json::json!({
        "generation_id": origin.as_ref().map(|g| g.id.clone()),
        "sha256": prepared.sha256,
        "format": prepared.format,
        "received_format": prepared.received_format,
        "facts": prepared.facts,
        "front": front,
    });
    if let Some(naming) = &joint_naming {
        record["joint_naming"] = serde_json::json!(naming);
    }
    let input = crate::providers::SourceInput {
        bytes: prepared.bytes,
        format: prepared.format,
        sha256: prepared.sha256,
        facts: prepared.facts,
        vendor_task_id: own.and_then(|g| g.provider_job_id.clone()),
        vendor_key: own.map(crate::providers::JobKey::of_row).unwrap_or_default(),
        front,
        joint_naming,
        delivered: Default::default(),
    };
    Ok((input, record))
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{ByteRange, ImageStoreError, Served, StoredFile};
    use futures::StreamExt;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A store with one file, of `chunks`, which says it is `len` bytes long,
    /// and may never come to its end.
    struct Shelf {
        len: Option<u64>,
        chunks: Vec<&'static [u8]>,
        read: Arc<AtomicUsize>,
        stalls: bool,
    }

    impl Shelf {
        fn new(len: Option<u64>, chunks: &[&'static [u8]]) -> Self {
            Shelf { len, chunks: chunks.to_vec(), read: Default::default(), stalls: false }
        }
    }

    #[async_trait::async_trait]
    impl ImageStorage for Shelf {
        async fn put(&self, key: &str, _: &Bytes, _: &str) -> Result<String, ImageStoreError> {
            Ok(key.to_string())
        }
        async fn delete(&self, _: &str) -> Result<(), ImageStoreError> {
            Ok(())
        }
        async fn open(&self, key: &str, _: Option<ByteRange>) -> Result<Option<StoredFile>, ImageStoreError> {
            let (chunks, read) = (self.chunks.clone(), self.read.clone());
            let body = futures::stream::iter(chunks).map(move |c| {
                read.fetch_add(c.len(), Ordering::SeqCst);
                Ok(Bytes::from_static(c))
            });
            let body = if self.stalls { body.chain(futures::stream::pending()).boxed() } else { body.boxed() };
            Ok((key == "there").then(|| StoredFile { content_type: "video/mp4".into(), len: self.len, served: Served::Whole, accepts_ranges: false, body }))
        }
    }

    /// The room of a request to a server that has `kib` KiB for bodies: it may
    /// name files of half as much.
    async fn room_of(kib: usize) -> Room {
        let budget = crate::api::middleware::body::BodyBudget::new(1, kib * 1024, std::time::Duration::from_secs(1));
        budget.read(axum::body::Body::empty(), 0).await.unwrap().room()
    }

    /// 300 bytes can name a file of
    /// 256 MiB. It is refused by the size its store says before a byte of it
    /// is read, and a store that says nothing, or too little, doesn't get past
    /// the limit either.
    #[tokio::test]
    async fn a_named_file_is_held_to_a_size_before_it_is_read() {
        let room = room_of(1024).await;
        let shelf = Shelf::new(Some(11), &[b"hello world"]);
        let (bytes, content_type) = read_stored(&shelf, "there", 11, &room, "it").await.unwrap().unwrap();
        assert_eq!((&bytes[..], content_type.as_str()), (&b"hello world"[..], "video/mp4"));
        assert_eq!(read_stored(&shelf, "gone", 11, &room, "it").await, Ok(None));

        let large = Shelf::new(Some(300 << 20), &[b"hello world"]);
        assert_eq!(read_stored(&large, "there", 256 << 20, &room, "it").await, Err(SourceError::TooLarge { bytes: 300 << 20, max: 256 << 20 }));
        assert_eq!(large.read.load(Ordering::SeqCst), 0, "nothing was read");

        for says in [None, Some(3)] {
            let shelf = Shelf::new(says, &[b"hello", b" world", b"!"]);
            assert_eq!(read_stored(&shelf, "there", 10, &room, "it").await, Err(SourceError::TooLarge { bytes: 11, max: 10 }), "{says:?}");
        }
    }

    /// The buffer it is read into grows by doubling, and half of it may be
    /// empty: held as long as the file is, and counted nowhere.
    #[tokio::test]
    async fn a_named_file_is_held_in_no_more_than_it_takes() {
        let pieces = futures::stream::iter([(); 3].map(|()| Ok::<_, std::io::Error>(Bytes::from(vec![7; 100 * 1024]))));
        let read = read_pieces(None, pieces, 1 << 20, |_| Ok(()), "it").await.unwrap();
        assert_eq!((read.len(), Vec::from(read).capacity()), (300 * 1024, 300 * 1024));
    }

    /// And its memory comes out of its request's share of the budget request
    /// bodies are read within, whatever becomes of the bytes: a copy of them
    /// lives on in what the vendor is sent.
    #[tokio::test]
    async fn a_named_file_takes_its_share_of_the_servers_memory() {
        static KIB_8: [u8; 8 * 1024] = [7; 8 * 1024];
        let room = room_of(64).await;
        let shelf = Shelf::new(Some(16 * 1024), &[&KIB_8, &KIB_8]);
        let read = || read_stored(&shelf, "there", 1 << 20, &room, "it");
        for _ in 0..2 {
            drop(read().await.unwrap().expect("within its request's share"));
        }
        let before = shelf.read.load(Ordering::SeqCst);
        assert_eq!(read().await, Err(SourceError::TooMuchNamed { most: 32 * 1024 }));
        assert_eq!(shelf.read.load(Ordering::SeqCst), before + KIB_8.len(), "it is let go at its first piece");
    }

    /// What a store says of a file's length takes no room: a tenant runs the
    /// server behind its bucket, and a few files that never come would have
    /// kept everybody's bodies out. What it sends does, as it arrives, and it
    /// has a time to send it in.
    #[tokio::test(start_paused = true)]
    async fn a_file_takes_room_as_it_arrives_and_has_a_time_to() {
        const MIB: usize = 1024 * 1024;
        let second = std::time::Duration::from_secs(1);
        let budget = crate::api::middleware::body::BodyBudget::new(1, MIB, second);
        let room = budget.read(axum::body::Body::empty(), 0).await.unwrap().room();
        let slow = Shelf { stalls: true, ..Shelf::new(Some(MIB as u64), &[b"hello"]) };
        let somebody_elses = async {
            tokio::time::sleep(second).await;
            budget.read(vec![b'x'; MIB - 2 * 1024].into(), MIB).await.map(drop)
        };
        let both = async { tokio::join!(read_stored(&slow, "there", MIB as u64, &room, "it"), somebody_elses) };
        let (read, body) = tokio::time::timeout(3600 * second, both).await.expect("a file that doesn't come is given up");
        assert!(body.is_ok(), "{body:?}");
        assert!(matches!(&read, Err(SourceError::Unavailable(why)) if why.contains("in time")), "{read:?}");
    }

    /// Having no room for a source right now says nothing against the
    /// request, so it is answered as an overloaded server is, for a client to
    /// send again. A request that names more than one may ever hold is told so.
    #[tokio::test]
    async fn a_source_with_no_room_now_is_answered_as_an_overloaded_server() {
        let ValidationRejection(status, body) = source_refusal(&SourceError::TooMuchNamed { most: 1024 }, "source_video", "m");
        assert_eq!((status, body["error"]["code"].as_str(), body["error"]["param"].as_str()), (StatusCode::UNPROCESSABLE_ENTITY, Some("source_too_large"), Some("source_video")));
        assert!(body["error"]["message"].as_str().is_some_and(|m| m.contains("1024 bytes")), "{body}");

        let busy = source_refusal(&SourceError::Busy, "source_video", "m").into_response();
        let retry_after = busy.headers().get("retry-after").and_then(|v| v.to_str().ok()).map(str::to_string);
        assert_eq!((busy.status(), retry_after.as_deref()), (StatusCode::SERVICE_UNAVAILABLE, Some("1")));
        let body: serde_json::Value = serde_json::from_slice(&axum::body::to_bytes(busy.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!((&body["error"]["type"], &body["error"]["code"]), (&"service_unavailable".into(), &"server_at_capacity".into()), "{body}");
        assert!(body["error"].get("param").is_none(), "no field is at fault: {body}");
    }

    #[test]
    fn a_clip_is_known_by_its_bytes() {
        assert_eq!(container_of(b"GIF89a.."), ["gif"]);
        assert_eq!(container_of(&[0x1a, 0x45, 0xdf, 0xa3, 1]), ["webm"]);
        assert_eq!(container_of(b"\0\0\0\x18ftypisom"), ["mp4", "mov"]);
        assert!(container_of(b"what is this").is_empty());
    }

    #[test]
    fn a_source_in_the_request_is_held_to_the_models_size_too() {
        assert_eq!(read_base64("data:video/mp4;base64,aGVsbG8=", 5), Ok(Bytes::from_static(b"hello")));
        assert_eq!(read_base64("aGVsbG8=", 4), Err(SourceError::TooLarge { bytes: 5, max: 4 }));
        assert!(matches!(read_base64("not base64!", 100), Err(SourceError::FormatUnsupported(_))));
    }
}
