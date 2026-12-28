use async_trait::async_trait;
use reqwest::multipart::Form;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::Duration;

use crate::capabilities::ModelSchema;
use crate::providers::auth::AuthSpec;
use crate::providers::vendor_api::VendorApi;
use crate::providers::vendor_call::{job_id, send, with_json, Call};
use crate::providers::{
    BaseGenerationRequest, Failure, KeyCheck, ProviderError, ProviderInstanceConfig, VideoExtras, VideoGenerationHandle, VideoGenerationPollResult,
    VideoProvider,
};
use crate::proxy::materializer::{MaterializedRefForm, MaterializedRequest};
use crate::types::*;

/// Ideogram video: the models Ideogram resells on its v2 API, on the same
/// `Api-Key` as its images (image/ideogram.rs).
///
/// Asynchronous, one endpoint a model: `POST /v2/video/generate/{model}`, where
/// "What the request does follows from the inputs you send" (a prompt alone;
/// `image` and an optional `end_image`, or Kling 4.0's `frames`;
/// `reference_images`). It answers a `generation_id`; `GET
/// /v2/generations/{generation_id}` says pending | completed | failed, and a
/// completed one carries a `video.generation` with "The direct link to the
/// generated video". A prompt alone goes as JSON, as the pages' samples send
/// it; images are "Multipart requests only".
///
/// Until 2026-12 each mode had an endpoint of its own
/// (`{model}-{text,image,reference}-to-video`); the docs and the spec no longer
/// name those.
///
/// @see <https://developer.ideogram.ai/v2/ideogram-api/video.md> (2026-12-23)
///   Verbatim: "Each model has one endpoint, `POST /v2/video/generate/{model}`."
/// @see <https://developer.ideogram.ai/openapi/ideogram-api-v2.json> (2026-12-23)
pub struct IdeogramVideoProvider {
    api: VendorApi,
}

/// A video model Ideogram resells: its endpoint's slug and what it takes.
/// @see <https://developer.ideogram.ai/openapi/ideogram-api-v2.json> (2026-12-23)
struct Model {
    /// `/v2/video/generate/{slug}`.
    slug: &'static str,
    /// Takes `reference_images` (all but Kling 3.0).
    reference: bool,
    /// Takes them beside frames: "Frames and references can't be combined in
    /// one request, except on `kling-4`."
    mixes: bool,
    /// Takes `aspect_ratio` beside a first frame (Seedance 2.0 and Kling 4.0).
    /// The others "take the shape from the first frame and refuse a set ratio".
    frame_aspect: bool,
}

const MODELS: &[(&str, Model)] = &[
    ("ideogram/kling-3-standard", Model { slug: "kling-3-standard", reference: false, mixes: false, frame_aspect: false }),
    ("ideogram/kling-4", Model { slug: "kling-4", reference: true, mixes: true, frame_aspect: true }),
    ("ideogram/minimax-h3", Model { slug: "minimax-h3", reference: true, mixes: false, frame_aspect: false }),
    ("ideogram/seedance-2", Model { slug: "seedance-2", reference: true, mixes: false, frame_aspect: true }),
    ("ideogram/seedance-2-5", Model { slug: "seedance-2-5", reference: true, mixes: false, frame_aspect: false }),
];

/// What litegen sends; `extra` cannot replace it. `webhook_url` is never sent
/// (litegen fires its own webhooks), nor `reference_audios`.
const OWNED_FIELDS: &[&str] = &[
    "prompt",
    "negative_prompt",
    "aspect_ratio",
    "resolution",
    "duration",
    "generate_audio",
    "image",
    "end_image",
    "frames",
    "reference_images",
    "reference_audios",
    "webhook_url",
];

impl IdeogramVideoProvider {
    pub fn new() -> Self {
        Self { api: VendorApi::new("ideogram", "https://api.ideogram.ai", AuthSpec::raw_header("Api-Key"), Duration::from_secs(180)) }
    }

    /// The model's endpoint for a litegen id; `None` for an id with no arm,
    /// which is refused rather than run as another model (L13).
    fn resolve_model(model_id: &str) -> Option<&'static Model> {
        MODELS.iter().find(|(id, _)| *id == model_id).map(|(_, m)| m)
    }

    /// What the model's endpoint would refuse of the request's images. One
    /// copy: the `preflight` the quote runs and the submit both ask it, so a
    /// request is refused at both or at neither, in the same words.
    fn check(model: &ModelSchema, m: &Model, roles: &[&str]) -> Result<(), ProviderError> {
        let refuse = |why: &str| Err(ProviderError::InvalidRequest(format!("{}: {why}", model.id)));
        let has = |role: &str| roles.contains(&role);
        if has("reference") && !m.reference {
            return refuse("takes no reference images");
        }
        if has("last_frame") && !has("first_frame") {
            return refuse("a last frame needs a first frame (\"An end image needs a first frame\")");
        }
        if has("reference") && has("first_frame") && !m.mixes {
            return refuse("frames and reference images can't be combined in one request: send one or the other");
        }
        Ok(())
    }

    /// The submit's body as text fields (JSON or multipart alike).
    fn fields(model: &ModelSchema, m: &Model, from_frame: bool, base: &BaseGenerationRequest, extras: &VideoExtras) -> Vec<(String, Value)> {
        use crate::capabilities::schema::ParamSpec;
        let default = |param: &str| match model.params.get(param) {
            Some(ParamSpec::AspectRatio(a)) => a.default.clone(),
            Some(ParamSpec::String(s)) => s.default.clone(),
            _ => None,
        };
        let mut out: Vec<(String, Value)> = vec![("prompt".into(), json!(base.prompt))];
        if let Some(n) = base.negative_prompt.as_deref().filter(|n| !n.is_empty()) {
            out.push(("negative_prompt".into(), json!(n)));
        }
        // "16:9" → Ideogram's "16x9", where this request takes one.
        let takes_aspect = !from_frame || m.frame_aspect;
        if let Some(aspect) = extras.aspect_ratio.clone().or_else(|| default("aspect_ratio")).filter(|_| takes_aspect) {
            out.push(("aspect_ratio".into(), json!(aspect.replace(':', "x"))));
        }
        if let Some(tier) = extras.resolution.clone().or_else(|| default("resolution")) {
            out.push(("resolution".into(), json!(tier)));
        }
        // Always: on Seedance "When omitted, the model picks the best
        // duration", and litegen bills the duration it asks for.
        out.push(("duration".into(), json!(extras.duration_seconds.round() as u64)));
        if let Some(audio) = extras.audio {
            out.push(("generate_audio".into(), json!(audio)));
        }
        for (k, v) in crate::providers::extra_fields(extras.extra.as_ref(), |k| OWNED_FIELDS.contains(&k)) {
            out.push((k.clone(), v.clone()));
        }
        out
    }
}

impl Default for IdeogramVideoProvider {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl VideoProvider for IdeogramVideoProvider {
    fn name(&self) -> &str {
        "ideogram"
    }

    fn configure(&mut self, config: ProviderInstanceConfig) {
        self.api.configure(config);
    }

    fn is_configured(&self) -> bool {
        self.api.is_configured()
    }

    /// What Ideogram would refuse of the images: [`IdeogramVideoProvider::check`],
    /// which the submit asks too. An id with no arm is the submit's
    /// `ModelNotSupported`, not this.
    fn preflight(&self, model: &ModelSchema, _base: &BaseGenerationRequest, _extras: &VideoExtras, roles: &[&str]) -> Result<(), ProviderError> {
        let Some(m) = Self::resolve_model(&model.id) else { return Ok(()) };
        Self::check(model, m, roles)
    }

    /// Submit to the model's endpoint.
    async fn generate(
        &self,
        model: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &VideoExtras,
        materialized: &MaterializedRequest,
    ) -> Result<VideoGenerationHandle, ProviderError> {
        let m = Self::resolve_model(&model.id).ok_or_else(|| ProviderError::ModelNotSupported { model: model.id.clone(), provider: "ideogram".into() })?;
        // Refused as the quote refused it.
        let roles = materialized.roles();
        Self::check(model, m, &roles)?;
        let fields = Self::fields(model, m, roles.contains(&"first_frame"), base, extras);
        let request = self.api.post(&format!("v2/video/generate/{}", m.slug))?;
        let request = if materialized.refs.is_empty() {
            let body: serde_json::Map<String, Value> = fields.into_iter().collect();
            with_json(request, Value::Object(body))
        } else {
            let mut form = Form::new();
            for (k, v) in fields {
                form = form.text(k, v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()));
            }
            // In timeline order: the first frame, then the last (`image` and
            // `end_image`, or both as Kling 4.0's `frames`, where "The first
            // opens the video and, with two or more, the last closes it");
            // then the references in prompt order.
            let mut refs: Vec<_> = materialized.refs.iter().collect();
            refs.sort_by_key(|r| match r.role.as_str() {
                "first_frame" => 0,
                "last_frame" => 1,
                _ => 2,
            });
            for r in refs {
                if let MaterializedRefForm::MultipartField { field_name, .. } = &r.form {
                    form = form.part(field_name.clone(), r.form.to_part(field_name)?);
                }
            }
            request.multipart(form)
        };
        let data = send(request, "Ideogram", Call::Billed).await?.json()?;
        Ok(VideoGenerationHandle { provider_job_id: job_id(&data, "/generation_id", "Ideogram")?, provider: "ideogram".to_string(), model: model.id.clone() })
    }

    /// `GET /v2/generations/{generation_id}`.
    async fn poll_status(&self, handle: &VideoGenerationHandle) -> Result<VideoGenerationPollResult, ProviderError> {
        let builder = self.api.get(&format!("v2/generations/{}", handle.provider_job_id))?;
        let data = send(builder, "Ideogram", Call::Free).await?.json()?;
        let result = |status, progress, video_url: Option<String>, error: Option<Failure>| VideoGenerationPollResult {
            status,
            progress,
            video_url,
            video_data: None,
            content_type: (status == GenerationStatus::Completed).then(|| "video/mp4".to_string()),
            error,
            metadata: HashMap::new(),
        };
        // status "pending" | "completed" | "failed".
        Ok(match data["status"].as_str() {
            Some("pending") => result(GenerationStatus::Processing, 50, None, None),
            Some("failed") => result(
                GenerationStatus::Failed,
                100,
                None,
                // "A generation that fails is not billed, with one exception for
                // multi-step workflows", which no clip runs as: those say so in
                // `generation_kind`, and no video endpoint's answer has one.
                // @see <https://developer.ideogram.ai/v2/ideogram-api/errors.md> (2026-12-26)
                // @see <https://developer.ideogram.ai/openapi/ideogram-api-v2.json> (2026-12-26)
                Some(Failure::by_vendor(data["failure_reason"].as_str().unwrap_or("Ideogram failed the generation without a reason"))),
            ),
            Some("completed") => {
                let video = data["data"].as_array().into_iter().flatten().find(|d| d["object_type"] == "video.generation").and_then(|d| d["url"].as_str());
                match video {
                    Some(url) => result(GenerationStatus::Completed, 100, Some(url.to_string()), None),
                    // A null url is an output that didn't pass Ideogram's safety
                    // checks. A request "is billed when it completes, including
                    // when an image is withheld by the safety check".
                    // @see <https://developer.ideogram.ai/v2/ideogram-api/errors.md> (2026-12-26)
                    None => result(GenerationStatus::Failed, 100, None, Some(format!("Ideogram finished without a video link: {}", data["data"]).into())),
                }
            }
            other => super::unknown_state("ideogram", other),
        })
    }

    async fn check_key(&self) -> KeyCheck {
        self.api.check_key(&crate::providers::image::ideogram::KEY_QUESTION).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proxy::materializer::{MaterializedRef, MaterializedRefForm};
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn ref_schema(id: &str) -> crate::capabilities::ModelSchema {
        crate::capabilities::CapabilityRegistry::shipped().get(id).expect("model").clone()
    }

    /// A pooled key, as the dashboard stores it.
    fn make_provider(api_base: &str) -> IdeogramVideoProvider {
        let mut p = IdeogramVideoProvider::new();
        p.configure(ProviderInstanceConfig {
            api_base: Some(api_base.to_string()),
            api_keys: vec![crate::types::ApiKeyEntry { key: "id-key".into(), weight: 1, label: None }],
            ..Default::default()
        });
        p
    }

    fn base(prompt: &str, model: &str) -> BaseGenerationRequest {
        BaseGenerationRequest {
            prompt: prompt.into(),
            model: model.into(),
            n: 1,
            negative_prompt: None,
            seed: None,
            reference_images: vec![],
            strict: true,
            extra: None,
            metadata: None,
        }
    }

    fn extras(aspect: Option<&str>, resolution: Option<&str>, duration: f64, audio: Option<bool>, extra: Option<Value>) -> VideoExtras {
        VideoExtras {
            duration_seconds: duration,
            aspect_ratio: aspect.map(str::to_string),
            resolution: resolution.map(str::to_string),
            fps: None,
            extra,
            camera: None,
            audio,
            r#loop: None,
            source: None,
            direction: None,
            time_range: None,
            replace: None,
        }
    }

    /// Refs as the materializer hands them over for the rows' multipart
    /// field_map: first_frame → image, last_frame → end_image, reference →
    /// reference_images.
    fn refs(roles: &[&str]) -> MaterializedRequest {
        refs_as(roles, |role| match role {
            "first_frame" => "image",
            "last_frame" => "end_image",
            _ => "reference_images",
        })
    }

    /// [`refs`] for Kling 4.0, whose two frames both go as `frames`.
    fn kling_4_refs(roles: &[&str]) -> MaterializedRequest {
        refs_as(roles, |role| if role == "reference" { "reference_images" } else { "frames" })
    }

    fn refs_as(roles: &[&str], field: impl Fn(&str) -> &'static str) -> MaterializedRequest {
        MaterializedRequest {
            refs: roles
                .iter()
                .enumerate()
                .map(|(i, role)| MaterializedRef {
                    role: role.to_string(),
                    form: MaterializedRefForm::MultipartField {
                        field_name: field(role).into(),
                        bytes: format!("\u{89}PNG\r\n\u{1a}\n{role}{i}").into_bytes().into(),
                        content_type: "application/octet-stream".into(),
                    },
                    time_s: None,
                })
                .collect(),
        }
    }

    async fn accepting() -> MockServer {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "generation_id": "gen_1", "created": "2026-11-10T00:00:00Z" })))
            .mount(&server)
            .await;
        server
    }

    /// The multipart parts of a request: (name, value) for text, (name, "<file>") for files.
    fn parts(r: &wiremock::Request) -> Vec<(String, String)> {
        let ct = r.headers.get("content-type").unwrap().to_str().unwrap().to_string();
        let boundary = ct.split("boundary=").nth(1).unwrap().trim_matches('"').to_string();
        let body = String::from_utf8_lossy(&r.body).to_string();
        body.split(&format!("--{boundary}"))
            .filter_map(|part| {
                let name = part.split("name=\"").nth(1)?.split('"').next()?.to_string();
                let file = part.contains("filename=");
                let value = part.split("\r\n\r\n").nth(1)?.trim_end_matches("\r\n").to_string();
                Some((name, if file { "<file>".to_string() } else { value }))
            })
            .collect()
    }

    /// L13: every catalog row has its own arm, and an id with none is refused.
    #[test]
    fn every_catalog_row_resolves_and_an_unknown_id_does_not() {
        let catalog = crate::capabilities::CapabilityRegistry::shipped();
        let rows: Vec<_> = catalog.for_provider("ideogram").filter(|m| m.media_type == crate::capabilities::MediaType::Video).collect();
        assert_eq!(rows.len(), 5);
        for m in rows {
            assert!(IdeogramVideoProvider::resolve_model(&m.id).is_some(), "{} has no arm", m.id);
        }
        assert!(IdeogramVideoProvider::resolve_model("ideogram/kling-4-5-preview").is_none());
    }

    /// "Each model has one endpoint, `POST /v2/video/generate/{model}`": a
    /// prompt alone goes there as JSON, with the Api-Key header from the pool:
    /// the prompt, duration (always), aspect_ratio as "16x9", the tier spelled
    /// Ideogram's way, generate_audio and negative_prompt where the row has
    /// them, allowlisted extras; never webhook_url.
    /// @see <https://developer.ideogram.ai/v2/ideogram-api/video.md> (2026-12-23)
    #[tokio::test]
    async fn text_to_video_is_json_with_the_fields_its_endpoint_takes() {
        let server = accepting().await;
        let p = make_provider(&server.uri());
        let mut b = base("a fox in snow", "ideogram/kling-3-standard");
        b.negative_prompt = Some("blur".into());
        let h = p
            .generate(
                &ref_schema("ideogram/kling-3-standard"),
                &b,
                &extras(Some("9:16"), None, 10.0, Some(true), Some(json!({ "shot_type": "intelligent", "webhook_url": "https://x", "prompt": "other" }))),
                &refs(&[]),
            )
            .await
            .unwrap();
        assert_eq!((h.provider_job_id.as_str(), h.provider.as_str()), ("gen_1", "ideogram"));
        let _ = p
            .generate(
                &ref_schema("ideogram/minimax-h3"),
                &base("a fox", "ideogram/minimax-h3"),
                &extras(None, None, 5.0, None, Some(json!({ "prompt_expansion_mode": "fast" }))),
                &refs(&[]),
            )
            .await
            .unwrap();
        let _ = p
            .generate(&ref_schema("ideogram/seedance-2-5"), &base("a fox", "ideogram/seedance-2-5"), &extras(None, Some("1080p"), 30.0, None, None), &refs(&[]))
            .await
            .unwrap();

        let sent = server.received_requests().await.unwrap();
        assert_eq!(sent[0].url.path(), "/v2/video/generate/kling-3-standard");
        assert_eq!(sent[0].headers.get("api-key").unwrap(), "id-key");
        let body: Value = serde_json::from_slice(&sent[0].body).unwrap();
        assert_eq!(
            body,
            json!({ "prompt": "a fox in snow", "duration": 10, "aspect_ratio": "9x16", "generate_audio": true, "negative_prompt": "blur", "shot_type": "intelligent" })
        );
        assert_eq!(sent[1].url.path(), "/v2/video/generate/minimax-h3");
        let body: Value = serde_json::from_slice(&sent[1].body).unwrap();
        assert_eq!(body, json!({ "prompt": "a fox", "duration": 5, "aspect_ratio": "16x9", "resolution": "2K", "prompt_expansion_mode": "fast" }));
        // Seedance's aspect defaults to the vendor's "auto": none is sent unless asked.
        let body: Value = serde_json::from_slice(&sent[2].body).unwrap();
        assert_eq!(body, json!({ "prompt": "a fox", "duration": 30, "resolution": "1080p" }));
    }

    /// Images go multipart to the same endpoint: a start frame (and an
    /// optional last one) as `image` and `end_image`, references as
    /// `reference_images`. With a frame, "Seedance 2.5, Kling v3 Standard and
    /// MiniMax H3 take the shape from the first frame and refuse a set ratio",
    /// so none is sent there.
    /// @see <https://developer.ideogram.ai/v2/ideogram-api/video.md> (2026-12-23)
    #[tokio::test]
    async fn frames_and_references_go_multipart_to_the_models_endpoint() {
        let server = accepting().await;
        let p = make_provider(&server.uri());
        let _ = p
            .generate(
                &ref_schema("ideogram/minimax-h3"),
                &base("a fox", "ideogram/minimax-h3"),
                &extras(Some("1:1"), Some("768P"), 6.0, None, None),
                &refs(&["last_frame", "first_frame"]),
            )
            .await
            .unwrap();
        let _ = p
            .generate(
                &ref_schema("ideogram/minimax-h3"),
                &base("a fox", "ideogram/minimax-h3"),
                &extras(Some("1:1"), None, 5.0, None, Some(json!({ "prompt_expansion_mode": "fast" }))),
                &refs(&["reference", "reference"]),
            )
            .await
            .unwrap();
        let _ = p
            .generate(
                &ref_schema("ideogram/seedance-2"),
                &base("a fox", "ideogram/seedance-2"),
                &extras(Some("21:9"), None, 4.0, Some(false), None),
                &refs(&["first_frame"]),
            )
            .await
            .unwrap();

        let sent = server.received_requests().await.unwrap();
        assert_eq!(sent[0].url.path(), "/v2/video/generate/minimax-h3");
        let mut got = parts(&sent[0]);
        got.sort();
        assert_eq!(
            got,
            vec![
                ("duration".into(), "6".into()),
                ("end_image".into(), "<file>".into()),
                ("image".into(), "<file>".into()),
                ("prompt".into(), "a fox".into()),
                ("resolution".into(), "768P".into()),
            ]
        );
        assert_eq!(sent[1].url.path(), "/v2/video/generate/minimax-h3");
        let mut got = parts(&sent[1]);
        got.sort();
        assert_eq!(
            got,
            vec![
                ("aspect_ratio".into(), "1x1".into()),
                ("duration".into(), "5".into()),
                ("prompt".into(), "a fox".into()),
                ("prompt_expansion_mode".into(), "fast".into()),
                ("reference_images".into(), "<file>".into()),
                ("reference_images".into(), "<file>".into()),
                ("resolution".into(), "2K".into()),
            ]
        );
        // Seedance 2.0 does take an aspect beside a frame.
        assert_eq!(sent[2].url.path(), "/v2/video/generate/seedance-2");
        let got = parts(&sent[2]);
        assert!(got.contains(&("aspect_ratio".into(), "21x9".into())) && got.contains(&("generate_audio".into(), "false".into())), "{got:?}");
    }

    /// Kling 4.0 (`POST /v2/video/generate/kling-4`): its frames go as one
    /// `frames` list in timeline order ("The first opens the video and, with
    /// two or more, the last closes it"), references beside them, and an asked
    /// ratio with either; unasked, it picks "the ratio nearest the first
    /// frame's shape". It takes no generate_audio: "Every video has sound."
    /// @see <https://developer.ideogram.ai/openapi/ideogram-api-v2.json> (2026-12-23)
    /// @see <https://ideogram.ai/api/usage-pricing/catalog> (2026-12-23)
    #[tokio::test]
    async fn kling_4_takes_its_frames_as_one_list_beside_references() {
        let server = accepting().await;
        let p = make_provider(&server.uri());
        let id = "ideogram/kling-4";
        let all = kling_4_refs(&["reference", "last_frame", "reference", "first_frame"]);
        let _ = p.generate(&ref_schema(id), &base("[Image1] turns", id), &extras(Some("21:9"), Some("720p"), 12.0, None, None), &all).await.unwrap();
        let _ = p.generate(&ref_schema(id), &base("a fox", id), &extras(None, None, 10.0, None, None), &kling_4_refs(&["first_frame"])).await.unwrap();
        let _ = p.generate(&ref_schema(id), &base("a fox", id), &extras(None, None, 10.0, None, None), &kling_4_refs(&[])).await.unwrap();
        let sent = server.received_requests().await.unwrap();
        assert!(sent.iter().all(|r| r.url.path() == "/v2/video/generate/kling-4"));
        let names: Vec<String> = parts(&sent[0]).into_iter().map(|(k, v)| if v == "<file>" { k } else { format!("{k}={v}") }).collect();
        assert_eq!(
            names,
            ["prompt=[Image1] turns", "aspect_ratio=21x9", "resolution=720p", "duration=12", "frames", "frames", "reference_images", "reference_images"]
        );
        let body = String::from_utf8_lossy(&sent[0].body).to_string();
        let at = |tag: &str| body.find(tag).unwrap_or_else(|| panic!("{tag} missing"));
        assert!(
            at("first_frame3") < at("last_frame1") && at("last_frame1") < at("reference0") && at("reference0") < at("reference2"),
            "timeline order, then the references"
        );
        let framed: Vec<String> = parts(&sent[1]).into_iter().map(|(k, _)| k).collect();
        assert_eq!(framed, ["prompt", "resolution", "duration", "frames"], "no ratio is made up for it");
        let text: Value = serde_json::from_slice(&sent[2].body).unwrap();
        assert_eq!(text, json!({ "prompt": "a fox", "duration": 10, "resolution": "1080p" }));
    }

    /// Requests no endpoint takes are refused before any call: frames with
    /// references anywhere but on Kling 4.0, a last frame alone ("An end image
    /// needs a first frame"), references on Kling 3.0.
    #[tokio::test]
    async fn a_request_no_endpoint_takes_is_refused_before_any_call() {
        let server = accepting().await;
        let p = make_provider(&server.uri());
        for (id, materialized, extra) in [
            ("ideogram/minimax-h3", refs(&["first_frame", "reference"]), None),
            ("ideogram/seedance-2", refs(&["last_frame"]), None),
            ("ideogram/kling-4", kling_4_refs(&["last_frame"]), None),
            ("ideogram/kling-3-standard", refs(&["reference"]), None),
        ] {
            let err = p.generate(&ref_schema(id), &base("x", id), &extras(None, None, 5.0, None, extra), &materialized).await.unwrap_err();
            assert!(matches!(err, ProviderError::InvalidRequest(_)), "{id}: {err:?}");
        }
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    /// `GET /v2/generations/{generation_id}`: pending → processing; completed
    /// → the `video.generation` url; failed → its `failure_reason`; a
    /// completed one without a url (unsafe output) fails; an undocumented
    /// state fails; a 401 / 404 is final, a 503 or 429 asked again.
    /// @see <https://developer.ideogram.ai/openapi/ideogram-api-v2.json> (2026-11-10)
    #[tokio::test]
    async fn a_poll_says_what_ideogram_said() {
        let handle = VideoGenerationHandle { provider_job_id: "gen_1".into(), provider: "ideogram".into(), model: "ideogram/seedance-2".into() };
        let done = json!({ "generation_id": "gen_1", "status": "completed", "created": "2026-11-10T00:00:00Z", "response_type": "url",
            "data": [{ "object_type": "video.generation", "url": "https://ideogram.ai/api/videos/v.mp4", "prompt": "x", "resolution": "720p", "aspect_ratio": "16:9", "duration": 5 }] });
        for (reply, want) in [
            (
                ResponseTemplate::new(200).set_body_json(json!({ "generation_id": "gen_1", "status": "pending", "created": "x" })),
                Ok((GenerationStatus::Processing, None)),
            ),
            (ResponseTemplate::new(200).set_body_json(done.clone()), Ok((GenerationStatus::Completed, Some("https://ideogram.ai/api/videos/v.mp4")))),
            (
                ResponseTemplate::new(200)
                    .set_body_json(json!({ "generation_id": "gen_1", "status": "failed", "created": "x", "failure_reason": "content_policy_violation" })),
                Ok((GenerationStatus::Failed, None)),
            ),
            (
                ResponseTemplate::new(200)
                    .set_body_json(json!({ "generation_id": "gen_1", "status": "completed", "data": [{ "object_type": "video.generation", "url": null }] })),
                Ok((GenerationStatus::Failed, None)),
            ),
            (ResponseTemplate::new(200).set_body_json(json!({ "generation_id": "gen_1", "status": "cancelled" })), Ok((GenerationStatus::Failed, None))),
            (ResponseTemplate::new(404).set_body_json(json!({ "error": "not found" })), Err(false)),
            (ResponseTemplate::new(401).set_body_json(json!({ "error": "bad key" })), Err(false)),
            (ResponseTemplate::new(503).set_body_string("busy"), Err(true)),
        ] {
            let server = MockServer::start().await;
            Mock::given(method("GET")).and(path("/v2/generations/gen_1")).respond_with(reply).mount(&server).await;
            match (make_provider(&server.uri()).poll_status(&handle).await, want) {
                (Ok(p), Ok((status, url))) => {
                    assert_eq!((p.status, p.video_url.as_deref()), (status, url));
                    if status == GenerationStatus::Failed {
                        assert!(p.error.is_some());
                    }
                    if status == GenerationStatus::Completed {
                        assert_eq!((p.progress, p.content_type.as_deref()), (100, Some("video/mp4")));
                    }
                }
                (Err(ProviderError::RequestFailed { retryable, .. }), Err(want)) => assert_eq!(retryable, want),
                (got, want) => panic!("{got:?} for {want:?}"),
            }
        }
    }

    /// A submit Ideogram turns away says why; a 429 or 5xx may be sent again,
    /// any other 4xx not; an answer without a generation_id is final.
    #[tokio::test]
    async fn a_refused_submit_says_why() {
        for (reply, retryable) in [
            (ResponseTemplate::new(422).set_body_json(json!({ "error": "duration out of range" })), Some(false)),
            (ResponseTemplate::new(503).set_body_string("busy"), Some(true)),
            (ResponseTemplate::new(200).set_body_json(json!({ "created": "x" })), None),
        ] {
            let server = MockServer::start().await;
            Mock::given(method("POST")).respond_with(reply).mount(&server).await;
            let err = make_provider(&server.uri())
                .generate(&ref_schema("ideogram/seedance-2"), &base("x", "ideogram/seedance-2"), &extras(None, None, 5.0, None, None), &refs(&[]))
                .await
                .unwrap_err();
            match err {
                ProviderError::RequestFailed { retryable: r, .. } => assert_eq!(Some(r), retryable),
                ProviderError::RateLimited { .. } => assert_eq!(retryable, Some(true)),
                // It took the job and didn't say which: never sent again.
                ProviderError::Lost { .. } => assert_eq!(retryable, None),
                other => panic!("{other:?}"),
            }
        }
    }
}
