# Image adapter template

This is an annotated skeleton for an async-polling image vendor, the most
involved image flow. If your vendor answers in the call itself, there is no
`look` and nothing to record: send the call as `Call::Billed` and read the
image with `super::image_at` or `super::inline_image` (`image/bytedance.rs`,
`image/xai.rs`). "Acme" is a placeholder:
replace every URL, field and status with what the vendor's docs actually say,
and quote them in the `@see … Verbatim:` lines. Adapt it rather than pasting
it whole. For a real file in the same style, read `providers/image/bfl.rs`.

## Contents

- [Adapter](#adapter-litegen-coresrcprovidersimageacmers)
- [Tests](#tests-same-file)
- [Catalog row](#catalog-row-modelsacmeyaml)
- [Live test](#live-test-litegen-coretestslive_providersrs)

## Adapter (`litegen-core/src/providers/image/acme.rs`)

```rust
use async_trait::async_trait;
use reqwest::{Client, Method};
use serde_json::{json, Value};
use std::collections::HashMap;

use crate::capabilities::ModelSchema;
use crate::proxy::materializer::MaterializedRequest;
use crate::providers::auth::AuthSpec;
use crate::providers::{
    BaseGenerationRequest, Failure, GenerationOutput, ImageExtras,
    ImageJobPoll, ImageProvider, KeyCheck, ProviderError,
    ProviderInstanceConfig,
};
use crate::providers::key_check::Question;
use crate::providers::vendor_api::VendorApi;
use crate::providers::vendor_call::{job_id, send, with_json, Call};
use crate::types::*;

/// Acme's free question about a key, which every Acme adapter asks (rule 19):
/// the account's credits.
///
/// @see <https://docs.acme.example/reference/get-credits> (2026-12-23) — `GET /v2/credits`
/// @see <https://docs.acme.example/errors> (2026-12-23) — "401 | The API key is missing or invalid"
pub(crate) const KEY_QUESTION: Question = Question::get("Acme", "/v2/credits", |a| {
    a.body["credits"].as_f64().is_some_and(|credits| credits <= 0.0).then(|| a.no_credit())
});

/// The vendor's API host. Our key never goes to any other host, except the
/// configured `api_base` host.
const ACME_API_HOST: &str = "api.acme.example";
/// What litegen itself sends in the CreateImageRequest body; `extra` cannot
/// replace it (rule 11).
const OWNED_FIELDS: &[&str] = &["model", "prompt", "output_format", "seed", "negative_prompt", "aspect_ratio", "image", "style_images"];

/// Acme image provider.
///
/// Async: `POST {api_base}/v2/images` returns `{id, polling_url}`. Poll the
/// returned `polling_url` until `status == "ready"`, then download
/// `result.url`, a signed URL that expires after 10 min. Auth is
/// `Authorization: Bearer <key>`.
///
/// @see <https://docs.acme.example/reference/create-image> — submit
///   Verbatim: "POST https://api.acme.example/v2/images"
///   Verbatim: "Authorization: Bearer $ACME_API_KEY"
/// @see <https://docs.acme.example/reference/get-image> — poll
///   Verbatim: "status: one of queued, running, ready, failed, moderated"
/// @see <https://docs.acme.example/errors> — error envelope `{"error": {"code", "message"}}`
pub struct AcmeImageProvider {
    /// Where Acme's API is, and the key and client it is called with.
    api: VendorApi,
    /// Result downloads (`super::fetch_result`).
    asset_client: Client,
    /// Whether a result URL must resolve to a public address. Only the tests,
    /// whose mock vendor runs on loopback, turn it off, and one test proves
    /// the refusal.
    pub(crate) public_assets_only: bool,
}

impl Default for AcmeImageProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl AcmeImageProvider {
    pub fn new() -> Self {
        Self {
            // Waits as long as an operator can let a call run, so litegen's
            // own limit is the one that ends a slow image.
            api: VendorApi::new("acme", "https://api.acme.example", AuthSpec::bearer(), super::LONGEST_CALL),
            asset_client: super::download_client(),
            public_assets_only: true,
        }
    }

    /// Whether our key may be sent to `url`: only Acme's API host or the
    /// configured `api_base` host. A vendor-returned URL is untrusted input.
    fn is_trusted_api_url(&self, url: &str) -> bool {
        let host = |u: &str| reqwest::Url::parse(u).ok().and_then(|u| u.host_str().map(str::to_string));
        match host(url) {
            Some(h) => h == ACME_API_HOST || Some(h) == host(self.api.base()),
            None => false,
        }
    }

    /// Maps a catalog id to the `model` value Acme documents. There is one
    /// arm per image row in `models/acme.yaml`. An unknown id is an error and
    /// never falls back to a default model, which would bill a typo as some
    /// other model. When catalog suffixes equal vendor ids, a verbatim
    /// pass-through (`id.strip_prefix("acme/")`) is fine instead.
    fn resolve_model(id: &str) -> Result<&'static str, ProviderError> {
        match id {
            // @see <https://docs.acme.example/models/photo-2> — API page
            // @see <https://docs.acme.example/openapi.json> (2026-10-12) — CreateImageRequest
            // @see <https://acme.example/pricing.md> (2026-10-12) — "$0.04 per image"
            "acme/photo-2" => Ok("photo-2"),
            other => Err(ProviderError::ModelNotSupported {
                model: other.to_string(),
                provider: "acme".into(),
            }),
        }
    }

    /// Builds the CreateImageRequest body.
    ///
    /// `extra` goes in FIRST (only its allowlisted keys arrive), through
    /// `providers::extra_fields`, which drops `OWNED_FIELDS` and every field
    /// litegen keeps for itself (`capabilities::gateway_owned_extra`: vendor
    /// callbacks, storage, publishing). Everything this adapter owns is
    /// written afterwards and wins. `n` is never forwarded: litegen returns
    /// and bills one image.
    fn build_body(
        &self,
        native: &str,
        model: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &ImageExtras,
        materialized: &MaterializedRequest,
    ) -> Result<Value, ProviderError> {
        let mut body = Value::Object(
            crate::providers::extra_fields(extras.extra.as_ref(), |k| OWNED_FIELDS.contains(&k))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
        );
        // The operator's `model_mapping` may rename the model on the wire.
        body["model"] = json!(self.api.wire_model(&model.id, native));
        body["prompt"] = json!(base.prompt);
        // We ask for PNG, so `content_type: image/png` below is true.
        body["output_format"] = json!("png");
        if let Some(seed) = base.seed {
            body["seed"] = json!(seed); // CreateImageRequest.seed
        }
        if let Some(neg) = base.negative_prompt.as_deref() {
            body["negative_prompt"] = json!(neg);
        }
        if let Some(ar) = extras.aspect_ratio.as_deref() {
            body["aspect_ratio"] = json!(ar); // the YAML `allowed` list IS the vendor enum
        }

        // `to_base64` for a field that takes base64, `to_url` for one that takes
        // a URL or a data URI: whichever form the image came in.
        let mut styles = Vec::new();
        for r in &materialized.refs {
            match r.role.as_str() {
                "init" => body["image"] = json!(r.form.to_base64()), // CreateImageRequest.image (image-to-image)
                "style" => styles.push(json!(r.form.to_base64())),   // CreateImageRequest.style_images
                other => {
                    return Err(ProviderError::InvalidRequest(format!(
                        "{}: unsupported reference role '{other}'", model.id
                    )))
                }
            }
        }
        if !styles.is_empty() {
            body["style_images"] = Value::Array(styles);
        }
        Ok(body)
    }

    /// Ask about a job: its answer once it is ready, `None` while it is still
    /// being made. A final error is Acme's word on the job, or a state the docs
    /// don't list. An answer that says nothing (a dropped connection, a 5xx, a
    /// 429) comes back as an error that may pass: the wait asks again.
    /// @see <https://docs.acme.example/reference/get-image>
    async fn look(&self, polling_url: &str) -> Result<Option<Value>, ProviderError> {
        // For a path of the API: `self.api.get(&format!("v2/images/{job}"))?`.
        let question = self.api.request_to(Method::GET, polling_url)?;
        let data = super::ask(question, "Acme").await?.json()?;
        match data["status"].as_str() {
            Some("ready") => Ok(Some(data)),
            Some("queued" | "running") => Ok(None),
            // By Acme's word it made nothing, and bills nothing for either (its
            // pricing page, quoted here). An ending it bills is words alone:
            // `super::failed("…", &data)`.
            Some(ending @ ("failed" | "moderated")) => {
                let why = data["error"]["message"].as_str().unwrap_or("no reason given");
                Err(super::failed(Failure::by_vendor(format!("Acme job {ending}: {why}")), &data))
            }
            other => Err(super::unknown_state("acme", other)),
        }
    }

    /// A finished job's image, downloaded without the key: `result.url` is a
    /// signed link to Acme's CDN. `generate` and a later look both end here.
    async fn finish(&self, job: &str, done: Value) -> Result<GenerationOutput, super::NoImage> {
        let url = done["result"]["url"].as_str().ok_or_else(|| super::failed("Acme's job is ready but names no result.url", &done))?;
        let bytes = super::fetch_result(&self.asset_client, url, self.public_assets_only, "acme image").await?;
        let mut metadata = HashMap::from([("acme_job_id".to_string(), json!(job))]);
        if let Some(rp) = done["result"]["revised_prompt"].as_str() {
            metadata.insert("revised_prompt".to_string(), json!(rp)); // the router surfaces this key
        }
        // Typed by its bytes; `image/png` only if they don't say.
        Ok(super::output(bytes, "image/png", metadata))
    }
}

#[async_trait]
impl ImageProvider for AcmeImageProvider {
    fn name(&self) -> &str {
        "acme"
    }

    fn configure(&mut self, config: ProviderInstanceConfig) {
        self.api.configure(config);
    }

    fn is_configured(&self) -> bool {
        self.api.is_configured()
    }

    async fn generate(
        &self,
        model: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &ImageExtras,
        materialized: &MaterializedRequest,
    ) -> Result<GenerationOutput, ProviderError> {
        let native = Self::resolve_model(&model.id)?;
        let body = self.build_body(native, model, base, extras, materialized)?;

        // `with_json` writes a body with pictures in it off the async workers.
        let submit = with_json(self.api.post("v2/images")?, &body);
        // `Billed`: once it may have arrived it is never sent again, and only a
        // status that turned it away (429, 408, 5xx) may be. `send` reads the
        // answer whole, adds the trace headers and keeps a 429's `Retry-After`.
        // A vendor that refuses in a 200 of its own: `json_unless(refusal)`.
        let taken = send(submit, "Acme", Call::Billed).await?.json()?;
        let id = job_id(&taken, "/id", "Acme")?;
        // Prefer the URL Acme hands back, but only if our key may go there;
        // otherwise use the documented path on our own api_base.
        let polling_url = taken["polling_url"]
            .as_str()
            .filter(|u| self.is_trusted_api_url(u))
            .map(str::to_string)
            .unwrap_or_else(|| format!("{}/v2/images/{id}", self.api.base()));
        // On record at once: from here on the router never sends it again, and
        // an image that outlasts the call is delivered later. `record(&id)` is
        // enough when the id alone finds the job.
        extras.vendor_job.record_resumable(id.clone(), json!({ "polling_url": polling_url }));
        // Every call asks the pool, which gives one job one key: a pool's keys
        // may be of different accounts.
        super::wait_for(super::ASK_EVERY, || self.look(&polling_url), |done| self.finish(&id, done)).await
    }

    fn resumable(&self, _model: &ModelSchema) -> bool {
        true
    }

    /// One look at an accepted job, read as `generate` reads it.
    async fn poll_job(&self, _model: &str, job: &str, resume: Option<&Value>) -> Result<ImageJobPoll, ProviderError> {
        let polling_url = resume
            .and_then(|r| r["polling_url"].as_str())
            .map(str::to_string)
            .unwrap_or_else(|| format!("{}/v2/images/{job}", self.api.base()));
        super::look_again(self.look(&polling_url), |done| self.finish(job, done)).await
    }

    /// One line in each of the vendor's adapters. A vendor that already has a
    /// `KEY_QUESTION` in another family's adapter: ask that one.
    async fn check_key(&self) -> KeyCheck {
        self.api.check_key(&KEY_QUESTION).await
    }
}
```

## Tests (same file)

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::capabilities::{CapabilityRegistry, MediaType};
    use crate::proxy::materializer::{MaterializedRef, MaterializedRefForm};
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn registry() -> CapabilityRegistry {
        let mut p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        p.pop();
        p.push("models");
        CapabilityRegistry::from_dir(&p).expect("load models/")
    }

    fn ref_schema(id: &str) -> ModelSchema {
        registry().get(id).expect("model").clone()
    }

    fn make_provider(api_base: &str) -> AcmeImageProvider {
        let mut p = AcmeImageProvider::new();
        let mut cfg = ProviderInstanceConfig { api_base: Some(api_base.into()), ..Default::default() };
        cfg.credentials.api_key = Some("acme-key".into());
        p.configure(cfg);
        p.public_assets_only = false; // wiremock serves downloads from 127.0.0.1
        p
    }

    fn make_base(model: &str) -> BaseGenerationRequest {
        BaseGenerationRequest {
            prompt: "a lighthouse at dusk".into(),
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

    fn make_extras() -> ImageExtras {
        ImageExtras {
            vendor_job: Default::default(),
            size: None, resolution: None, aspect_ratio: None, quality: None, style: None, steps: None,
            guidance_scale: None, strength: None, response_format: "url".into(), extra: None,
            edit: None, views: Vec::new(), output_format: None, background: None,
            expand: None, layout: None, mask_prompt: None, preserve_unmasked: None, feather_px: None,
            palette: None, directions: None,
        }
    }

    fn no_refs() -> MaterializedRequest {
        MaterializedRequest { refs: vec![] }
    }

    /// submit → poll (ready) → download, all on one mock server.
    async fn mount_happy_path(server: &MockServer) {
        let base = server.uri();
        Mock::given(method("POST")).and(path("/v2/images"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id": "job-1", "polling_url": format!("{base}/v2/images/job-1")
            })))
            .mount(server).await;
        Mock::given(method("GET")).and(path("/v2/images/job-1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "status": "ready", "result": { "url": format!("{base}/cdn/out.png") }
            })))
            .mount(server).await;
        Mock::given(method("GET")).and(path("/cdn/out.png"))
            .respond_with(ResponseTemplate::new(200)
                .insert_header("content-type", "image/png")
                .set_body_bytes(b"\x89PNG-bytes".to_vec()))
            .mount(server).await;
    }

    async fn submitted_body(server: &MockServer) -> Value {
        let reqs = server.received_requests().await.unwrap();
        let post = reqs.iter().find(|r| r.method == wiremock::http::Method::POST).expect("a submit");
        serde_json::from_slice(&post.body).unwrap()
    }

    #[test]
    fn every_catalogued_acme_image_model_resolves() {
        let reg = registry();
        let ids: Vec<String> = reg
            .for_provider("acme")
            .filter(|m| m.media_type == MediaType::Image)
            .map(|m| m.id.clone())
            .collect();
        assert!(!ids.is_empty(), "models/acme.yaml has no image rows");
        for id in &ids {
            assert!(AcmeImageProvider::resolve_model(id).is_ok(), "{id} has no resolution arm");
        }
        assert!(AcmeImageProvider::resolve_model("acme/not-a-model").is_err(), "unknown ids must not fall back");
    }

    #[tokio::test]
    async fn generates_photo_2_with_its_declared_params_on_the_wire() {
        let server = MockServer::start().await;
        mount_happy_path(&server).await;
        let mut base = make_base("acme/photo-2");
        base.seed = Some(7);
        base.negative_prompt = Some("blurry".into());
        let mut extras = make_extras();
        extras.aspect_ratio = Some("16:9".into());

        let out = make_provider(&server.uri())
            .generate(&ref_schema("acme/photo-2"), &base, &extras, &no_refs())
            .await
            .expect("generate");
        assert_eq!(out.data, b"\x89PNG-bytes");
        assert_eq!(out.content_type, "image/png");

        let body = submitted_body(&server).await;
        assert_eq!(body["model"], "photo-2");
        assert_eq!(body["seed"], 7);                 // vendor name AND value
        assert_eq!(body["negative_prompt"], "blurry");
        assert_eq!(body["aspect_ratio"], "16:9");
    }

    #[tokio::test]
    async fn a_pooled_dashboard_key_authenticates_the_submit() {
        let server = MockServer::start().await;
        mount_happy_path(&server).await;
        let mut p = AcmeImageProvider::new();
        p.configure(
            ProviderInstanceConfig { api_base: Some(server.uri()), ..Default::default() }.with_credentials(
                crate::providers::ProviderCredentials::from_json(&json!({ "api_keys": [{ "key": "pooled" }] })),
            ),
        );
        p.public_assets_only = false;
        assert!(p.is_configured(), "a pool-only BYO credential must configure the adapter");
        p.generate(&ref_schema("acme/photo-2"), &make_base("acme/photo-2"), &make_extras(), &no_refs())
            .await
            .expect("generate");
        let reqs = server.received_requests().await.unwrap();
        let post = reqs.iter().find(|r| r.method == wiremock::http::Method::POST).unwrap();
        assert_eq!(post.headers.get("authorization").unwrap(), "Bearer pooled");
    }

    #[tokio::test]
    async fn n_is_never_forwarded_and_extra_cannot_override_the_model() {
        let server = MockServer::start().await;
        mount_happy_path(&server).await;
        let mut base = make_base("acme/photo-2");
        base.n = 4; // the input that WOULD produce the field
        let mut extras = make_extras();
        extras.extra = Some(json!({
            "model": "photo-ultra", "output_format": "webp",
            "callback_url": "https://cb.example", "safety_tolerance": 2,
        }));
        make_provider(&server.uri())
            .generate(&ref_schema("acme/photo-2"), &base, &extras, &no_refs())
            .await
            .expect("generate");
        let body = submitted_body(&server).await;
        assert!(body.get("n").is_none(), "n must not reach the vendor");
        assert_eq!(body["model"], "photo-2", "extra must not choose the billed model");
        assert_eq!(body["output_format"], "png", "extra must not change the format content_type claims");
        assert!(body.get("callback_url").is_none(), "where results go is litegen's (gateway_owned_extra)");
        assert_eq!(body["safety_tolerance"], 2, "an allowlisted vendor field still arrives");
    }

    #[tokio::test]
    async fn an_init_reference_is_sent_as_the_image_field() {
        let server = MockServer::start().await;
        mount_happy_path(&server).await;
        let refs = MaterializedRequest {
            refs: vec![MaterializedRef { role: "init".into(), form: MaterializedRefForm::Base64("QUJD".into()), time_s: None }],
        };
        make_provider(&server.uri())
            .generate(&ref_schema("acme/photo-2"), &make_base("acme/photo-2"), &make_extras(), &refs)
            .await
            .expect("generate");
        assert_eq!(submitted_body(&server).await["image"], "QUJD");
    }

    #[tokio::test]
    async fn a_moderated_job_fails_with_the_vendor_reason_and_is_not_retried() {
        let server = MockServer::start().await;
        let base = server.uri();
        Mock::given(method("POST")).and(path("/v2/images"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id": "job-2", "polling_url": format!("{base}/v2/images/job-2")
            })))
            .mount(&server).await;
        Mock::given(method("GET")).and(path("/v2/images/job-2"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "status": "moderated", "error": { "message": "prompt flagged" }
            })))
            .mount(&server).await;
        let err = make_provider(&server.uri())
            .generate(&ref_schema("acme/photo-2"), &make_base("acme/photo-2"), &make_extras(), &no_refs())
            .await
            .unwrap_err();
        assert!(!err.is_retryable(), "a retry would re-submit a billed job");
        assert!(err.to_string().contains("prompt flagged"), "{err}");
    }

    #[tokio::test]
    async fn the_key_never_goes_to_an_untrusted_polling_url() {
        let server = MockServer::start().await; // stands in for api_base
        let elsewhere = MockServer::start().await; // a host the response names
        let base = server.uri();
        Mock::given(method("POST")).and(path("/v2/images"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id": "job-3", "polling_url": "https://evil.example/poll/job-3"
            })))
            .mount(&server).await;
        Mock::given(method("GET")).and(path("/v2/images/job-3"))   // the documented fallback on api_base
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "status": "ready", "result": { "url": format!("{base}/cdn/out.png") }
            })))
            .mount(&server).await;
        Mock::given(method("GET")).and(path("/cdn/out.png"))
            .respond_with(ResponseTemplate::new(200).insert_header("content-type", "image/png").set_body_bytes(b"\x89PNG".to_vec()))
            .mount(&server).await;
        make_provider(&server.uri())
            .generate(&ref_schema("acme/photo-2"), &make_base("acme/photo-2"), &make_extras(), &no_refs())
            .await
            .expect("falls back to the api_base poll path");
        assert!(elsewhere.received_requests().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_download_url_on_a_private_address_is_refused() {
        let server = MockServer::start().await;
        mount_happy_path(&server).await; // its result.url points at 127.0.0.1
        let mut p = make_provider(&server.uri());
        p.public_assets_only = true; // production behaviour
        let err = p
            .generate(&ref_schema("acme/photo-2"), &make_base("acme/photo-2"), &make_extras(), &no_refs())
            .await
            .unwrap_err();
        assert!(err.to_string().contains("refused"), "{err}");
    }

    #[tokio::test]
    async fn a_4xx_on_submit_carries_the_vendor_message_and_is_not_retried() {
        let server = MockServer::start().await;
        Mock::given(method("POST")).and(path("/v2/images"))
            .respond_with(ResponseTemplate::new(422).set_body_json(json!({
                "error": { "code": "invalid_aspect_ratio", "message": "aspect_ratio 5:4 is not supported" }
            })))
            .mount(&server).await;
        let err = make_provider(&server.uri())
            .generate(&ref_schema("acme/photo-2"), &make_base("acme/photo-2"), &make_extras(), &no_refs())
            .await
            .unwrap_err();
        assert!(!err.is_retryable());
        assert!(err.to_string().contains("aspect_ratio 5:4"), "{err}");
    }
}
```

Each polling test waits one `super::ASK_EVERY`, which is 2 s. What a wait does
with a passing failure, a deadline or a download that breaks off is
`image/mod.rs`'s, and tested there; the sweeps in
`proxy/config_conformance.rs` hold your adapter to it once its answers are in
their tables.

## Catalog row (`models/acme.yaml`)

```yaml
models:
  # Acme (api.acme.example). Auth: Authorization: Bearer <ACME_API_KEY>. Images
  # are async (submit + poll). Video is planned; see video-provider path B.
  # ─── Image ────────────────────────────────────────────────────────────────
  # Acme Photo 2 on POST /v2/images (model `photo-2`).
  # @see https://docs.acme.example/openapi.json (2026-10-12) — CreateImageRequest
  - id: acme/photo-2
    provider: acme
    media_type: image
    display_name: Acme Photo 2
    description: Acme Photo 2 text-to-image and image-to-image with style references.
    docs_url: https://docs.acme.example/models/photo-2
    # "$0.04 per image" at any aspect ratio; no size tiers.
    # @see https://acme.example/pricing.md (2026-10-12)
    pricing: { base_cost_usd: 0.04 }
    capabilities: { text_to_image: true, image_to_image: true }
    # CreateImageRequest.prompt: "maxLength: 2000"
    prompt: { required: true, max_length: 2000 }
    params:
      aspect_ratio:
        kind: aspect_ratio
        allowed: ["1:1", "16:9", "9:16", "4:3", "3:4"]
        default: "1:1"
      # CreateImageRequest.seed: "minimum: 0, maximum: 2147483647"
      seed: { kind: seed, min: 0, max: 2147483647 }
      negative_prompt: { kind: string, max_length: 1000 }
    ref_inputs:
      max_total: 4
      default_role: init
      provider_format: { form: base64 }
      roles:
        init:  { required: false, min_count: 0, max_count: 1 }
        style: { required: false, min_count: 0, max_count: 3 }
    # CreateImageRequest also takes `safety_tolerance` (0–6). It has no
    # canonical param, so it is a passthrough, typed as the schema states it.
    extra_allowlist: [safety_tolerance]
    extra_params:
      # From CreateImageRequest.safety_tolerance: "integer, minimum 0, maximum 6".
      safety_tolerance: { kind: int, min: 0, max: 6 }
    tags: [text-to-image, image-to-image]
```

## Live test (`litegen-core/tests/live_providers.rs`)

```rust
#[tokio::test]
#[ignore = "live: set ACME_API_KEY"]
async fn live_acme_image() {
    skip_if_missing!("ACME_API_KEY");
    let mut p = litegen::providers::image::acme::AcmeImageProvider::new();
    p.configure(api_key_cfg(&env("ACME_API_KEY").unwrap()));
    let out = p
        .generate(&schema("acme/photo-2"), &base("a lighthouse at dusk", "acme/photo-2"), &img_extras(), &empty_mat())
        .await
        .expect("acme image");
    // Prove the bytes are what content_type claims, not just non-empty.
    assert!(out.data.starts_with(b"\x89PNG"), "expected PNG, got {} bytes as {}", out.data.len(), out.content_type);
}
```

Also add `ACME_API_KEY=` to `litegen-core/.env.example`, and map the env var
in `VENDOR_VARIABLES`.
