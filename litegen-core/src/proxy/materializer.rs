use std::sync::Arc;
use std::collections::HashMap;
use bytes::Bytes;
use base64::{Engine, engine::general_purpose::STANDARD as B64};

use crate::capabilities::*;
use crate::providers::ProviderError;
use crate::proxy::model3d_source::SourceError;
use crate::proxy::ref_publish::PublishError;
use crate::types::*;
use crate::util::content::{base64_image_type, data_uri_mime, decode_base64, image_mime};
use crate::util::room::{NoRoom, Room};
use crate::util::ssrf::{self, FetchError};
// Moved to `util::content`; kept at this path for the adapters.
pub use crate::util::content::{base64_data_uri, image_content_type as sniff_image_mime, strip_data_prefix};

#[derive(Debug, thiserror::Error)]
pub enum MaterializeError {
    #[error("ref image: {0}")]
    Ref(String),

    #[error("fetch failed: {why}")]
    Fetch { url: String, why: String },

    #[error("decode failed: {0}")]
    Decode(String),

    /// Nothing is wrong with it: there is no [`Room`] for it, or it can't be
    /// stored for its vendor just now. Refused as any source of a request is.
    #[error("{}", .0.message())]
    Source(SourceError),
}

impl From<NoRoom> for MaterializeError {
    fn from(why: NoRoom) -> Self {
        Self::Source(why.into())
    }
}

impl MaterializeError {
    /// Why the file at `url` isn't here.
    pub fn unfetched(url: &str, e: FetchError) -> Self {
        match e {
            FetchError::NoRoom(why) => why.into(),
            e => Self::Fetch { url: url.to_string(), why: e.to_string() },
        }
    }
}

impl From<PublishError> for MaterializeError {
    fn from(e: PublishError) -> Self {
        match e {
            PublishError::Refused(why) => Self::Ref(why),
            PublishError::NotNow => Self::Source(SourceError::Unavailable(e.to_string())),
        }
    }
}

#[derive(Debug, Default, Clone)]
pub struct MaterializeContext {
    /// Blob field name → (bytes, content type). Populated by the multipart extractor.
    pub blob_parts: HashMap<String, (Bytes, String)>,
    /// Where the files the request names are held, and each copy made of one.
    pub room: Room,
    /// How a mask among its images marks what to edit: white, unless the request
    /// came the way OpenAI's clients send one.
    pub marks: MaskConvention,
}

#[derive(Debug)]
pub struct MaterializedRef {
    pub role: String,
    pub form: MaterializedRefForm,
    /// A `keyframe` reference's time, seconds from the start of the clip.
    pub time_s: Option<f64>,
}

#[derive(Debug)]
pub enum MaterializedRefForm {
    Url(String),
    Base64(String),
    MultipartField { field_name: String, bytes: Bytes, content_type: String },
}

/// An image as a vendor's field takes it, whichever form it came in.
impl MaterializedRefForm {
    /// Whether it is a URL to fetch, not the image itself.
    pub fn is_link(&self) -> bool {
        matches!(self, Self::Url(url) if !url.starts_with("data:"))
    }

    /// How long the text is that carries the image itself: 0 for a link, and
    /// for bytes, which every copy shares.
    fn text_len(&self) -> usize {
        match self {
            Self::Url(text) | Self::Base64(text) if !self.is_link() => text.len(),
            _ => 0,
        }
    }

    /// For a field that takes a URL: its own, or a `data:` URI of its bytes,
    /// typed by what they are (PNG when they don't say).
    pub fn to_url(&self) -> String {
        match self {
            Self::Url(url) => url.clone(),
            Self::Base64(b64) => base64_data_uri(strip_data_prefix(b64), Some("image/png")),
            Self::MultipartField { bytes, content_type, .. } => base64_data_uri(&B64.encode(bytes), Some(content_type)),
        }
    }

    /// For a field that takes either base64 or a URL.
    pub fn to_base64(&self) -> String {
        match self {
            // A `data:` URI's base64; any other URL as it is.
            Self::Url(text) | Self::Base64(text) => strip_data_prefix(text).to_string(),
            Self::MultipartField { bytes, .. } => B64.encode(bytes),
        }
    }

    /// For a file field of a multipart form: a file called `name`, typed and
    /// named as the image it is.
    pub fn to_part(&self, name: &str) -> Result<reqwest::multipart::Part, ProviderError> {
        let bytes = self.bytes().ok_or_else(|| ProviderError::InvalidRequest(format!("this model takes its images as files, and `{name}` is a URL")))?;
        let mime: &str = match self {
            Self::MultipartField { content_type, .. } => content_type,
            _ => self.image_type().unwrap_or("image/png"),
        };
        reqwest::multipart::Part::stream(bytes)
            .file_name(format!("{name}.{}", crate::store::image_format(mime)))
            .mime_str(mime)
            .map_err(|e| ProviderError::InvalidRequest(format!("`{name}` was sent as `{mime}`, which is no media type: {e}")))
    }

    /// Its bytes. `None` for a URL to fetch, and for base64 that isn't.
    pub fn bytes(&self) -> Option<Bytes> {
        match self {
            link if link.is_link() => None,
            Self::Url(text) | Self::Base64(text) => decode_base64(text).ok().map(Bytes::from),
            Self::MultipartField { bytes, .. } => Some(bytes.clone()),
        }
    }

    /// The size it is shown at ([`crate::util::content::shown_size`]), when its
    /// bytes are at hand.
    pub fn shown_size(&self) -> Option<(u32, u32)> {
        crate::util::content::shown_size(&self.bytes()?)
    }

    /// Its type, as its first bytes say. `None` for a URL to fetch, and for
    /// bytes that say none.
    pub fn image_type(&self) -> Option<&'static str> {
        match self {
            Self::Url(url) => data_uri_mime(url).and_then(image_mime),
            Self::Base64(b64) => base64_image_type(strip_data_prefix(b64)),
            Self::MultipartField { bytes, .. } => sniff_image_mime(bytes),
        }
    }
}

#[derive(Default)]
pub struct MaterializedRequest {
    pub refs: Vec<MaterializedRef>,
}

impl MaterializedRequest {
    /// The role of each image.
    pub fn roles(&self) -> Vec<&str> {
        self.refs.iter().map(|r| r.role.as_str()).collect()
    }
}

/// Puts each reference image of a request in the form its vendor takes.
#[derive(Default)]
pub struct Materializer {
    /// Publishes an uploaded reference for a vendor that refuses `data:` URIs
    /// (`ref_inputs.data_uri: false`). Set once the asset store exists.
    publisher: std::sync::OnceLock<Arc<crate::proxy::ref_publish::RefPublisher>>,
}

impl Materializer {
    pub fn new() -> Self {
        Self::default()
    }

    /// The same materializer, publishing references with `publisher`.
    pub fn with_publisher(self, publisher: Arc<crate::proxy::ref_publish::RefPublisher>) -> Self {
        let _ = self.publisher.set(publisher);
        self
    }

    /// Publish references with `publisher` from now on (once; later calls
    /// are ignored).
    pub fn set_publisher(&self, publisher: Arc<crate::proxy::ref_publish::RefPublisher>) {
        let _ = self.publisher.set(publisher);
    }

    /// The publisher, for the route that serves what it published.
    pub fn publisher(&self) -> Option<&Arc<crate::proxy::ref_publish::RefPublisher>> {
        self.publisher.get()
    }

    /// An uploaded reference as the URL a URL-taking vendor receives: inline
    /// as a `data:` URI where it takes one, else published at litegen's own
    /// URL (L4).
    async fn as_url(&self, bytes: &[u8], mime: &str, data_uri: bool, room: &Room) -> Result<String, MaterializeError> {
        if data_uri {
            return Ok(room.base64_copy(&format!("data:{mime};base64,"), bytes)?);
        }
        let publisher = self.publisher.get().ok_or_else(|| {
            MaterializeError::Ref("this model fetches its references by URL and litegen cannot publish one here; send a public image URL".into())
        })?;
        Ok(publisher.publish(bytes, mime).await?)
    }

    #[tracing::instrument(
        skip(self, schema, refs, ctx),
        fields(model = %schema.id, ref_count = refs.len())
    )]
    pub async fn materialize(
        &self,
        schema: &ModelSchema,
        refs: Vec<ReferenceImage>,
        ctx: &MaterializeContext,
    ) -> Result<MaterializedRequest, MaterializeError> {
        let Some(ri) = schema.ref_inputs.as_ref() else {
            return Ok(MaterializedRequest::default());
        };
        let mut out_refs = Vec::with_capacity(refs.len());
        for r in refs {
            let role = r.role.clone().or_else(|| ri.default_role.clone())
                .ok_or_else(|| MaterializeError::Ref("ref missing role".into()))?;
            let time_s = r.time_s;
            let form = self.convert(&role, r, &ri.provider_format, ri.data_uri, ctx).await?;
            // An image that travels as text is held twice more while its
            // vendor's request is written: in the JSON it is put into, and in
            // the text of that, which is sent.
            ctx.room.copy(2 * form.text_len() as u64)?;
            out_refs.push(MaterializedRef { role, form, time_s });
        }
        Ok(MaterializedRequest { refs: out_refs })
    }

    async fn convert(
        &self,
        role: &str,
        r: ReferenceImage,
        target: &RefProviderFormat,
        data_uri: bool,
        ctx: &MaterializeContext,
    ) -> Result<MaterializedRefForm, MaterializeError> {
        // A generation reference is read back into bytes by the handler, which
        // holds the storage and the caller's access, before this runs.
        match (r.kind, target) {
            (RefImageKind::Generation | RefImageKind::Upload, _) => Err(MaterializeError::Ref(format!(
                "reference '{}' names a stored file that was not read before materialising", r.value
            ))),
            (RefImageKind::Url, RefProviderFormat::Url) => Ok(MaterializedRefForm::Url(r.value)),
            (RefImageKind::Base64, RefProviderFormat::Base64) => {
                let mut text = r.value;
                text.drain(..text.len() - strip_data_prefix(&text).len());
                Ok(MaterializedRefForm::Base64(text))
            }
            (RefImageKind::Blob, RefProviderFormat::Multipart(form)) => {
                let (bytes, ct) = ctx.blob_parts.get(&r.value).cloned().ok_or_else(|| {
                    MaterializeError::Ref(format!("blob part '{}' not present", r.value))
                })?;
                file_field(form, role, bytes, Some(&ct))
            }
            (RefImageKind::Url, RefProviderFormat::Base64) => {
                let (bytes, _) = self.fetch(&r.value, &ctx.room).await?;
                Ok(MaterializedRefForm::Base64(ctx.room.base64("", bytes.into())?))
            }
            (RefImageKind::Url, RefProviderFormat::Multipart(form)) => {
                let (bytes, ct) = self.fetch(&r.value, &ctx.room).await?;
                file_field(form, role, bytes.into(), ct.as_deref())
            }
            // An uploaded image bound for a URL-taking vendor travels INLINE, as a
            // `data:` URI. Uploading it to temp storage instead cannot work: the
            // local store mints `local://` URLs no vendor can fetch, and even a
            // public bucket would race an async vendor — the temp object is
            // deleted when the submit returns, while a queued job (fal) fetches
            // its input only once a runner picks it up.
            // @see <https://fal.ai/docs/documentation/model-apis/fal-cdn> (data URIs)
            (RefImageKind::Base64, RefProviderFormat::Url) => {
                let bytes = decode_base64(&r.value).map_err(|e| MaterializeError::Decode(e.to_string()))?;
                if data_uri {
                    // The URI carries the caller's text, already in the form a
                    // data URI needs.
                    return Ok(MaterializedRefForm::Url(base64_data_uri(strip_data_prefix(&r.value).trim(), data_uri_mime(&r.value))));
                }
                let mime = sniff_image_mime(&bytes).or_else(|| data_uri_mime(&r.value)).unwrap_or("image/png");
                Ok(MaterializedRefForm::Url(self.as_url(&bytes, mime, false, &ctx.room).await?))
            }
            (RefImageKind::Base64, RefProviderFormat::Multipart(form)) => {
                let bytes = decode_base64(&r.value).map_err(|e| MaterializeError::Decode(e.to_string()))?;
                file_field(form, role, bytes.into(), data_uri_mime(&r.value))
            }
            // Inline for the same reason as a base64 upload above.
            (RefImageKind::Blob, RefProviderFormat::Url) => {
                let (bytes, ct) = ctx.blob_parts.get(&r.value).cloned().ok_or_else(|| {
                    MaterializeError::Ref(format!("blob part '{}' not present", r.value))
                })?;
                let mime = sniff_image_mime(&bytes).or_else(|| image_mime(&ct)).unwrap_or("application/octet-stream");
                Ok(MaterializedRefForm::Url(self.as_url(&bytes, mime, data_uri, &ctx.room).await?))
            }
            (RefImageKind::Blob, RefProviderFormat::Base64) => {
                let (bytes, _ct) = ctx.blob_parts.get(&r.value).cloned().ok_or_else(|| {
                    MaterializeError::Ref(format!("blob part '{}' not present", r.value))
                })?;
                Ok(MaterializedRefForm::Base64(ctx.room.base64_copy("", &bytes)?))
            }
        }
    }

    /// The bytes at `url`, held in `room`, and the type its host gives them.
    pub(crate) async fn fetch(&self, url: &str, room: &Room) -> Result<(Vec<u8>, Option<String>), MaterializeError> {
        ssrf::fetch(url, MAX_REF_IMAGE_BYTES as u64, ssrf::time_for(MAX_REF_IMAGE_BYTES as u64), room).await.map_err(|e| MaterializeError::unfetched(url, e))
    }
}

/// An image as the file `form` has for its role, typed by its own bytes; where
/// they don't say, as it was `declared`. OpenAI refuses an image it is sent as
/// `application/octet-stream`, and PixVerse wants "an image MIME type, not
/// application/octet-stream".
/// @see <https://docs.platform.pixverse.ai/upload-image-13016631e0.md> (2026-12-23)
fn file_field(form: &RefProviderFormatMultipart, role: &str, bytes: Bytes, declared: Option<&str>) -> Result<MaterializedRefForm, MaterializeError> {
    let field_name = form.field_map.get(role).cloned().ok_or_else(|| MaterializeError::Ref(format!("no field_map entry for role '{role}'")))?;
    let content_type = sniff_image_mime(&bytes).or(declared).unwrap_or("application/octet-stream").to_string();
    Ok(MaterializedRefForm::MultipartField { field_name, bytes, content_type })
}

/// The largest image litegen is sent, or fetches, as a reference and sends on
/// itself (docs/uploads.md).
pub(crate) const MAX_REF_IMAGE_BYTES: usize = 20 * 1024 * 1024; // 20 MiB
