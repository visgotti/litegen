use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use reqwest::Client;
use serde_json::{json, Value};
use std::collections::HashMap;

use crate::capabilities::ModelSchema;
use crate::proxy::materializer::{MaterializedRefForm, MaterializedRequest};
use crate::providers::key_check::Question;
use crate::providers::auth::{AuthSpec, ProviderCredentials};
use crate::providers::{
    ApiKeyPool, BaseGenerationRequest, GenerationOutput, ImageExtras,
    ImageProvider, KeyCheck, ProviderError, ProviderInstanceConfig, build_cost_estimate,
};
use crate::types::*;

/// ModelArk's free question about a key: one of the account's video tasks. A
/// key it doesn't take gets a 401; a 403 is about the account or the
/// resource.
/// @see <https://docs.byteplus.com/en/docs/modelark/list-video-generation-tasks-api> (2026-12-23)
/// @see <https://docs.byteplus.com/en/docs/modelark/error-codes> (2026-12-23) — "401 | Unauthorized | AuthenticationError |
///   The API key or AK/SK in the request is missing or invalid"; "403 | Forbidden | AccountOverdueError | The request failed
///   because your account has an overdue balance"; "403 | Forbidden | AccessDenied | … you do not have access to the
///   requested resource". A made-up key got 401 `AuthenticationError` "The API key doesn't exist" (2026-12-23)
pub(crate) const KEY_QUESTION: Question =
    Question::get("ModelArk", "/contents/generations/tasks?page_num=1&page_size=1", |a| match a.body["error"]["code"].as_str()? {
        "AccountOverdueError" | "OperationDenied.ServiceOverdue" => Some(a.no_credit()),
        "AccessDenied" => Some(a.not_permitted("list video tasks")),
        _ => None,
    });

/// The `model` value an Ark host documents for one of our catalog ids.
///
/// The two Ark hosts list the same models under different ids: BytePlus
/// ModelArk (international — the default `api_base`) documents
/// `seedream-4-0-250828` and `seedance-1-0-pro-250528`, while Volcengine Ark
/// (China, `*.volces.com`) documents `doubao-seedream-4-0-250828` and
/// `doubao-seedance-1-0-pro-250528`. Catalog ids keep whichever form they were
/// published with (the public id never changes), so the id sent is derived
/// from the host instead of copied from the catalog. Shared with the video
/// provider.
///
/// Newer BytePlus ids carry a BytePlus brand prefix where Volcengine has
/// `doubao-`: BytePlus `dreamina-seedance-2-0-mini-260615` /
/// `dola-seedream-5-0-pro-260628` are Volcengine
/// `doubao-seedance-2-0-mini-260615` / `doubao-seedream-5-0-pro-260628`. The
/// catalog keeps the BytePlus form (the default host sends it verbatim); for
/// Volcengine the BytePlus brand is swapped for `doubao-`, never stacked
/// (`doubao-dreamina-…` is not a Volcengine id).
///
/// @see <https://docs.byteplus.com/en/docs/modelark/model-list> — BytePlus model list (no `doubao-` ids)
/// @see <https://www.volcengine.com/docs/82379/1330310> — Volcengine model list (`doubao-` ids)
pub(crate) fn ark_model_id(model_id: &str, api_base: &str) -> String {
    let bare = model_id.strip_prefix("bytedance/").unwrap_or(model_id);
    let bare = bare.strip_prefix("doubao-").unwrap_or(bare);
    let volcengine = reqwest::Url::parse(api_base)
        .ok()
        .and_then(|u| u.host_str().map(|h| h == "volces.com" || h.ends_with(".volces.com")))
        .unwrap_or(false);
    if volcengine {
        let unbranded = ["dreamina-", "dola-"]
            .into_iter()
            .find_map(|brand| bare.strip_prefix(brand))
            .unwrap_or(bare);
        format!("doubao-{unbranded}")
    } else {
        bare.to_string()
    }
}

/// ByteDance Seedream image provider (Volcengine Ark / BytePlus ModelArk).
///
/// Synchronous, OpenAI-compatible: `POST /api/v3/images/generations` returns
/// `{data: [{url | b64_json}]}`. Bearer auth with the Ark API key. Host via
/// api_base (BytePlus `ark.ap-southeast.bytepluses.com/api/v3` international or
/// Volcengine `ark.cn-beijing.volces.com/api/v3` China).
///
/// @see <https://docs.byteplus.com/en/docs/modelark/base-url-and-authentication> (2026-11-09) — base + Bearer auth
///   Verbatim: "Data plane API: https://ark.ap-southeast.bytepluses.com/api/v3"
///   Verbatim: "Authorization: Bearer $ARK_API_KEY"
/// @see <https://docs.byteplus.com/en/docs/modelark/recommended-models-seedream-4-0> (2026-11-09)
///   Verbatim: "Model Version" — "seedream-4-0-250828"; "Charged based on the actual number of generated images; no charge for failed generation."
///   Verbatim: "Unit price is 0.03USD / image." (the model-pricing table lists it the same way: $0.03 per image, input images free)
pub struct ByteDanceImageProvider {
    config: Option<ProviderInstanceConfig>,
    key_pool: Option<ApiKeyPool>,
    auth: AuthSpec,
    client: Client,
    /// Result downloads: no redirects, so a URL that passed the public-address
    /// check cannot bounce into a private one.
    asset_client: Client,
    /// Whether a result URL must resolve to a public address. Only the tests,
    /// whose mock vendor runs on loopback, turn it off.
    pub(crate) public_assets_only: bool,
}

impl ByteDanceImageProvider {
    /// The client for the vendor's API, carrying the operator's `extra_headers`
    /// (result downloads use their own client and never carry them).
    fn api_client(extra_headers: &std::collections::HashMap<String, String>) -> Client {
        crate::providers::api_client(std::time::Duration::from_secs(180), extra_headers)
    }

    pub fn new() -> Self {
        Self {
            config: None,
            key_pool: None,
            auth: AuthSpec::bearer(),
            client: Self::api_client(&Default::default()),
            asset_client: crate::util::ssrf::public_only_download_client(
                std::time::Duration::from_secs(120),
                std::time::Duration::from_secs(30),
            ),
            public_assets_only: true,
        }
    }

    fn api_base(&self) -> &str {
        self.config
            .as_ref()
            .and_then(|c| c.api_base.as_deref())
            .unwrap_or("https://ark.ap-southeast.bytepluses.com/api/v3")
    }

    fn creds(&self) -> Result<ProviderCredentials, ProviderError> {
        let base = self
            .config
            .as_ref()
            .map(|c| c.credentials.clone())
            .ok_or_else(|| ProviderError::NotConfigured("bytedance".into()))?;
        if let Some(pool) = &self.key_pool {
            return Ok(base.with_api_key(pool.next().to_string()));
        }
        Ok(base)
    }
}

impl Default for ByteDanceImageProvider {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl ImageProvider for ByteDanceImageProvider {
    fn name(&self) -> &str {
        "bytedance"
    }

    fn configure(&mut self, config: ProviderInstanceConfig) {
        if !config.api_keys.is_empty() {
            self.key_pool = Some(ApiKeyPool::shared(config.api_keys.clone()));
        }
        self.client = Self::api_client(&config.extra_headers);
        self.config = Some(config);
    }

    fn is_configured(&self) -> bool {
        self.config
            .as_ref()
            .is_some_and(|c| self.auth.is_satisfied_by(&c.credentials) || self.key_pool.is_some())
    }

    async fn generate(
        &self,
        model: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &ImageExtras,
        materialized: &MaterializedRequest,
    ) -> Result<GenerationOutput, ProviderError> {
        let creds = self.creds()?;
        let native = ark_model_id(&model.id, self.api_base());
        let url = format!("{}/images/generations", self.api_base());

        let mut body = json!({
            "model": crate::providers::wire_model(self.config.as_ref(), &model.id, &native),
            "prompt": base.prompt,
            "response_format": "b64_json",
        });
        if let Some(size) = extras.size.as_deref() {
            body["size"] = Value::String(size.to_string());
        }
        // `output_format` (png | jpeg) is a Seedream 5.x field: "Default `png`"
        // on 5.5, "Default `jpeg`" on 5.0 pro, flash and lite; those four rows
        // declare it. No `seed` goes out: the Image generation API documents
        // none for any Seedream model we carry.
        // @see https://docs.byteplus.com/en/docs/modelark/image-generation-api (2026-12-23)
        if let Some(format) = extras.output_format.as_deref() {
            body["output_format"] = Value::String(format.to_string());
        }
        // "Seedream-5.5: Default `auto`; Options `auto`, `transparent`,
        // `opaque`"; only its row declares it (5.0 pro and flash take one alpha
        // input image for it).
        // @see https://docs.byteplus.com/en/docs/modelark/image-generation-api (2026-12-23)
        if let Some(background) = extras.background.as_deref() {
            body["background"] = Value::String(background.to_string());
        }
        // image-to-image / multi-reference: `image` accepts url or base64 data URI.
        let mut images: Vec<String> = Vec::new();
        for r in &materialized.refs {
            match &r.form {
                MaterializedRefForm::Url(u) => images.push(u.clone()),
                // "data:image/<image format>;base64,…": the bytes' own type.
                MaterializedRefForm::Base64(b64) => images.push(crate::proxy::materializer::base64_data_uri(b64, Some("image/png"))),
                _ => {}
            }
        }
        if images.len() == 1 {
            body["image"] = Value::String(images.remove(0));
        } else if !images.is_empty() {
            body["image"] = Value::Array(images.into_iter().map(Value::String).collect());
        }
        // `extra` adds the endpoint's own fields; it cannot replace one litegen
        // sets (rule 11) — `response_format: url` would have the image fetched
        // server-side instead of answered inline.
        if let Some(obj) = body.as_object_mut() {
            let owned = |k: &str| matches!(k, "model" | "prompt" | "response_format" | "image" | "size" | "seed" | "output_format" | "background");
            for (k, v) in crate::providers::extra_fields(extras.extra.as_ref(), owned) {
                obj.insert(k.clone(), v.clone());
            }
        }

        let builder = crate::providers::auth::apply(
            &self.auth,
            &creds,
            self.client.post(&url).header("Content-Type", "application/json").json(&body),
        )?;
        let resp = crate::providers::inject_trace_headers(builder)
            .send()
            .await
            .map_err(|e| ProviderError::RequestFailed {
                message: format!("ByteDance request failed: {e}"),
                status_code: e.status().map(|s| s.as_u16()),
                provider_error: None,
                // A call that timed out may still run, and bill: only a
                // connection that never opened is sent again.
                retryable: e.is_connect(),
            })?;

        let data = crate::providers::read_vendor_json(resp, "ByteDance").await?;

        let first = data["data"].get(0).ok_or_else(|| ProviderError::RequestFailed {
            message: "ByteDance response missing data[0]".to_string(),
            status_code: None,
            provider_error: Some(data.clone()),
            retryable: false,
        })?;
        let bytes = if let Some(b64) = first["b64_json"].as_str() {
            B64.decode(b64).map_err(|e| ProviderError::RequestFailed {
                message: format!("Failed to decode ByteDance b64_json: {e}"),
                status_code: None,
                provider_error: None,
                retryable: false,
            })?
        } else if let Some(u) = first["url"].as_str() {
            super::fetch_result(&self.asset_client, u, self.public_assets_only, "bytedance image").await?
        } else {
            return Err(ProviderError::RequestFailed {
                message: "ByteDance data[0] has neither b64_json nor url".to_string(),
                status_code: None,
                provider_error: Some(data.clone()),
                retryable: false,
            });
        };

        let mut metadata = HashMap::new();
        metadata.insert("model".to_string(), Value::String(native));
        // The bytes say what they are; else the answer's own `output_format`
        // ("The output image format (`png` or `jpeg`)"); else jpeg, most rows'
        // default.
        let content_type = crate::util::content::image_content_type(&bytes).map_or_else(
            || if first["output_format"] == "png" { "image/png".to_string() } else { "image/jpeg".to_string() },
            str::to_string,
        );

        Ok(GenerationOutput { data: bytes, content_type, metadata, more: Vec::new() })
    }

    async fn estimate_cost(
        &self,
        model: &ModelSchema,
        _request: &ImageGenerationRequest,
    ) -> Result<CostEstimate, ProviderError> {
        Ok(build_cost_estimate(
            model.pricing.base_cost_usd,
            0.0,
            CostSource::Estimated,
            Some(json!({ "model": model.id })),
        ))
    }

    async fn check_key(&self) -> KeyCheck {
        KEY_QUESTION.ask(&self.client, self.api_base(), &self.auth, self.creds()).await
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::proxy::materializer::Cleanup;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn ref_schema(id: &str) -> crate::capabilities::ModelSchema {
        let mut p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        p.pop();
        p.push("models");
        let r = crate::capabilities::CapabilityRegistry::from_dir(&p).expect("load");
        r.get(id).expect("model").clone()
    }

    fn make_provider(api_base: &str) -> ByteDanceImageProvider {
        let mut p = ByteDanceImageProvider::new();
        let mut cfg = ProviderInstanceConfig { api_key: "ark-key".to_string(), api_base: Some(api_base.to_string()), ..Default::default() };
        cfg.credentials.api_key = Some("ark-key".to_string());
        p.configure(cfg);
        // The mock vendor serves results from loopback.
        p.public_assets_only = false;
        p
    }

    fn make_base(prompt: &str, model: &str) -> BaseGenerationRequest {
        BaseGenerationRequest {
            prompt: prompt.to_string(), model: model.to_string(), n: 1, negative_prompt: None,
            seed: None, reference_images: vec![], strict: true, extra: None, metadata: None,
        }
    }

    fn make_extras() -> ImageExtras {
        ImageExtras {
            vendor_job: Default::default(),
            size: Some("2048x2048".to_string()), resolution: None, aspect_ratio: None, quality: None, style: None,
            steps: None, guidance_scale: None, strength: None, response_format: "url".to_string(), extra: None,
            edit: None, views: Vec::new(),
            output_format: None, background: None,
            expand: None,
            layout: None, mask_prompt: None,
            preserve_unmasked: None, feather_px: None,
            palette: None, directions: None,
        }
    }

    #[tokio::test]
    async fn generates_seedream() {
        let server = MockServer::start().await;
        let png = b"SEEDREAMPNG";
        let b64 = B64.encode(png);
        Mock::given(method("POST"))
            .and(path("/images/generations"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "model": "seedream-4-0-250828", "created": 1700000000,
                "data": [{ "b64_json": b64 }]
            })))
            .mount(&server)
            .await;

        let provider = make_provider(&server.uri());
        let schema = ref_schema("bytedance/seedream-4-0-250828");
        let base = make_base("an ornate ancient map", "bytedance/seedream-4-0-250828");
        let extras = make_extras();
        let materialized = MaterializedRequest { refs: vec![], cleanup: Cleanup::empty() };

        let result = provider.generate(&schema, &base, &extras, &materialized).await;
        assert!(result.is_ok(), "generate failed: {:?}", result.err());
        assert_eq!(result.unwrap().data, png);

        let received = server.received_requests().await.unwrap();
        assert_eq!(received[0].headers.get("authorization").unwrap(), "Bearer ark-key");
        let body: Value = serde_json::from_slice(&received[0].body).unwrap();
        assert_eq!(body["model"], "seedream-4-0-250828");
        assert_eq!(body["size"], "2048x2048");
        assert_eq!(body["response_format"], "b64_json");
    }

    /// BytePlus lists `seedream-4-0-250828` / `seedance-1-0-pro-250528`;
    /// Volcengine lists the same models with a `doubao-` prefix. Each host
    /// must get its own documented id, whatever form the catalog id has.
    /// @see <https://docs.byteplus.com/en/docs/modelark/model-list>
    /// @see <https://www.volcengine.com/docs/82379/1330310>
    #[test]
    fn ark_model_id_sends_each_hosts_documented_id() {
        let byteplus = "https://ark.ap-southeast.bytepluses.com/api/v3";
        let volcengine = "https://ark.cn-beijing.volces.com/api/v3";
        assert_eq!(ark_model_id("bytedance/seedream-4-0-250828", byteplus), "seedream-4-0-250828");
        assert_eq!(ark_model_id("bytedance/seedream-4-0-250828", volcengine), "doubao-seedream-4-0-250828");
        assert_eq!(
            ark_model_id("bytedance/doubao-seedance-1-0-pro-250528", byteplus),
            "seedance-1-0-pro-250528"
        );
        assert_eq!(
            ark_model_id("bytedance/doubao-seedance-1-0-pro-250528", volcengine),
            "doubao-seedance-1-0-pro-250528"
        );
    }

    /// BytePlus documents Seedance 2.0 mini as `dreamina-seedance-2-0-mini-260615`;
    /// Volcengine documents the same model as `doubao-seedance-2-0-mini-260615`.
    /// Prefixing `doubao-` onto the BytePlus id sent the non-existent
    /// `doubao-dreamina-seedance-2-0-mini-260615` to a China host.
    /// @see <https://docs.byteplus.com/en/docs/modelark/model-list>
    /// @see <https://www.volcengine.com/docs/82379/1330310>
    #[test]
    fn ark_model_id_swaps_the_byteplus_brand_prefix_for_volcengine() {
        let byteplus = "https://ark.ap-southeast.bytepluses.com/api/v3";
        let volcengine = "https://ark.cn-beijing.volces.com/api/v3";
        assert_eq!(
            ark_model_id("bytedance/dreamina-seedance-2-0-mini-260615", byteplus),
            "dreamina-seedance-2-0-mini-260615"
        );
        assert_eq!(
            ark_model_id("bytedance/dreamina-seedance-2-0-mini-260615", volcengine),
            "doubao-seedance-2-0-mini-260615"
        );
        assert_eq!(ark_model_id("bytedance/seedream-5-0-lite-260128", byteplus), "seedream-5-0-lite-260128");
        assert_eq!(
            ark_model_id("bytedance/seedream-5-0-lite-260128", volcengine),
            "doubao-seedream-5-0-lite-260128"
        );
        assert_eq!(
            ark_model_id("bytedance/seedance-1-0-pro-fast-251015", byteplus),
            "seedance-1-0-pro-fast-251015"
        );
        assert_eq!(ark_model_id("bytedance/seedream-4-5-251128", byteplus), "seedream-4-5-251128");
        // Seedream 5.0 pro / flash: "dola-seedream-5-0-pro-260628",
        // "dola-seedream-5-0-flash-260915" on BytePlus (2026-11-03).
        assert_eq!(ark_model_id("bytedance/dola-seedream-5-0-flash-260915", byteplus), "dola-seedream-5-0-flash-260915");
        assert_eq!(ark_model_id("bytedance/dola-seedream-5-0-flash-260915", volcengine), "doubao-seedream-5-0-flash-260915");
    }

    /// Every ByteDance row goes to BytePlus under an id of its own, spelled as
    /// the catalog spells it; `doubao-` is the one form BytePlus does not use.
    /// @see <https://docs.byteplus.com/en/docs/modelark/model-list> (2026-12-23)
    #[test]
    fn every_bytedance_row_has_its_own_byteplus_id() {
        let mut p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        p.pop();
        p.push("models");
        let reg = crate::capabilities::CapabilityRegistry::from_dir(&p).expect("load");
        let sent: std::collections::BTreeSet<String> =
            reg.for_provider("bytedance").map(|m| ark_model_id(&m.id, "https://ark.ap-southeast.bytepluses.com/api/v3")).collect();
        assert_eq!(sent.len(), reg.for_provider("bytedance").count(), "two rows send one id: {sent:?}");
        for id in ["dola-seedream-5-5-261028", "dreamina-seedance-2-6-261215", "dreamina-seedance-2-6-flash-261215", "dreamina-seedance-2-5-flash-261115", "dreamina-seedance-2-5-260628", "dreamina-seedance-2-0-260128", "dreamina-seedance-2-0-fast-260128"] {
            assert!(sent.contains(id), "no row sends {id}: {sent:?}");
        }
        assert!(sent.iter().all(|id| !id.starts_with("doubao-")), "{sent:?}");
    }

    // ─── ByteDance/MiniMax/Vidu audit, 2026-10-30: W8, W13 ──────────────────

    /// W8, W13: litegen asks for base64 — `extra` cannot switch it to a URL
    /// fetched server-side — and an init image goes as a data URI of its own
    /// type.
    #[tokio::test]
    async fn the_answer_comes_inline_and_a_reference_goes_with_its_own_type() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/images/generations"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": [{ "b64_json": B64.encode(b"IMG") }] })))
            .mount(&server)
            .await;
        let mut extras = make_extras();
        extras.extra = Some(json!({ "response_format": "url", "model": "seedream-4-5-251128", "watermark": false }));
        let jpeg = B64.encode([0xFF, 0xD8, 0xFF, 0xE0, 0, 0x10, b'J', b'F', b'I', b'F', 0, 1]);
        let refs = crate::proxy::materializer::MaterializedRequest {
            refs: vec![crate::proxy::materializer::MaterializedRef { role: "init".into(), form: MaterializedRefForm::Base64(jpeg), time_s: None }],
            cleanup: crate::proxy::materializer::Cleanup::empty(),
        };
        make_provider(&server.uri()).generate(&ref_schema("bytedance/seedream-4-0-250828"), &make_base("x", "bytedance/seedream-4-0-250828"), &extras, &refs).await.unwrap();
        let body: Value = serde_json::from_slice(&server.received_requests().await.unwrap()[0].body).unwrap();
        assert_eq!((body["response_format"].as_str(), body["model"].as_str(), body["watermark"].as_bool()), (Some("b64_json"), Some("seedream-4-0-250828"), Some(false)), "{body}");
        let image = body["image"].as_str().or_else(|| body["image"][0].as_str()).unwrap_or("");
        assert!(image.starts_with("data:image/jpeg;base64,"), "{body}");
    }

    // ─── Vendor audit, 2026-11-03 ───────────────────────────────────────────

    /// "output_format `string` `Default: jpeg` … Valid values: `png`, `jpeg`"
    /// (supported models: Seedream 5.0 pro, 5.0 flash and 5.0 lite): the caller's choice
    /// goes as the vendor's own field, `extra` cannot replace it, and the image
    /// is labelled by what came back — a JPEG answer is not a PNG.
    /// @see <https://docs.byteplus.com/en/docs/modelark/image-generation-api> (2026-11-03)
    #[tokio::test]
    async fn the_output_format_goes_as_its_own_field_and_labels_the_image() {
        let server = MockServer::start().await;
        let jpeg = [0xFF, 0xD8, 0xFF, 0xE0, 0, 0x10, b'J', b'F', b'I', b'F', 0, 1];
        Mock::given(method("POST"))
            .and(path("/images/generations"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": [{ "b64_json": B64.encode(jpeg) }] })))
            .mount(&server)
            .await;
        let id = "bytedance/seedream-5-0-lite-260128";
        let provider = make_provider(&server.uri());
        let none = MaterializedRequest { refs: vec![], cleanup: Cleanup::empty() };
        let out = provider.generate(&ref_schema(id), &make_base("x", id), &make_extras(), &none).await.unwrap();
        assert_eq!(out.content_type, "image/jpeg", "the vendor's default answer is a JPEG");
        let mut extras = make_extras();
        extras.output_format = Some("png".to_string());
        extras.extra = Some(json!({ "output_format": "jpeg", "watermark": false }));
        provider.generate(&ref_schema(id), &make_base("x", id), &extras, &none).await.unwrap();
        let received = server.received_requests().await.unwrap();
        let unnamed: Value = serde_json::from_slice(&received[0].body).unwrap();
        let named: Value = serde_json::from_slice(&received[1].body).unwrap();
        assert!(unnamed.get("output_format").is_none(), "none named, none sent: {unnamed}");
        assert_eq!(named["output_format"], "png", "the declared param wins over extra: {named}");
        assert_eq!(named["watermark"], false, "{named}");
    }

    /// "Seedream-5.5: Default `auto`; Options `auto`, `transparent`,
    /// `opaque`": the caller's choice goes as Ark's own `background`, `extra`
    /// cannot replace it, and none named leaves the vendor's `auto`.
    /// @see <https://docs.byteplus.com/en/docs/modelark/image-generation-api> (2026-12-23)
    #[tokio::test]
    async fn a_transparent_background_goes_as_arks_own_field() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/images/generations"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": [{ "b64_json": B64.encode(b"\x89PNG\r\n\x1a\n"), "output_format": "png" }] })))
            .mount(&server)
            .await;
        let id = "bytedance/dola-seedream-5-5-261028";
        let provider = make_provider(&server.uri());
        let none = MaterializedRequest { refs: vec![], cleanup: Cleanup::empty() };
        let out = provider.generate(&ref_schema(id), &make_base("a sticker of a fox", id), &make_extras(), &none).await.unwrap();
        assert_eq!(out.content_type, "image/png", "5.5 answers a PNG by default");
        let mut extras = make_extras();
        extras.background = Some("transparent".to_string());
        extras.extra = Some(json!({ "background": "opaque" }));
        provider.generate(&ref_schema(id), &make_base("a sticker of a fox", id), &extras, &none).await.unwrap();
        let received = server.received_requests().await.unwrap();
        let unnamed: Value = serde_json::from_slice(&received[0].body).unwrap();
        let named: Value = serde_json::from_slice(&received[1].body).unwrap();
        assert_eq!(unnamed["model"], "dola-seedream-5-5-261028", "{unnamed}");
        assert!(unnamed.get("background").is_none(), "none named, none sent: {unnamed}");
        assert_eq!(named["background"], "transparent", "the declared param wins over extra: {named}");
    }

    /// The Image generation API documents no `seed` for any Seedream model we
    /// carry (it was a Seedream 3.0 / SeedEdit 3.0 field): one never goes out.
    /// @see <https://docs.byteplus.com/en/docs/modelark/image-generation-api> (2026-11-03)
    #[tokio::test]
    async fn a_seed_never_reaches_seedream() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/images/generations"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": [{ "b64_json": B64.encode(b"IMG") }] })))
            .mount(&server)
            .await;
        let id = "bytedance/seedream-4-5-251128";
        let mut base = make_base("x", id);
        base.seed = Some(7);
        let none = MaterializedRequest { refs: vec![], cleanup: Cleanup::empty() };
        make_provider(&server.uri()).generate(&ref_schema(id), &base, &make_extras(), &none).await.unwrap();
        let body: Value = serde_json::from_slice(&server.received_requests().await.unwrap()[0].body).unwrap();
        assert!(body.get("seed").is_none(), "{body}");
        assert_eq!(body["model"], "seedream-4-5-251128", "{body}");
    }

    /// W14: a submit that timed out may still run, and bill, at the vendor:
    /// it is never sent again.
    #[tokio::test]
    async fn a_timed_out_submit_is_never_sent_again() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({})).set_delay(std::time::Duration::from_secs(5)))
            .mount(&server)
            .await;
        let mut p = make_provider(&server.uri());
        p.client = reqwest::Client::builder().timeout(std::time::Duration::from_millis(100)).build().unwrap();
        let err = p.generate(&ref_schema("bytedance/seedream-4-0-250828"), &make_base("x", "bytedance/seedream-4-0-250828"), &make_extras(), &crate::proxy::materializer::MaterializedRequest::default()).await.unwrap_err();
        assert!(matches!(err, ProviderError::RequestFailed { retryable: false, .. }), "{err:?}");
    }

    /// W14: a gateway's 5xx page is not JSON and a 429 turned the call away;
    /// both are judged by their status before any parse and may be sent again.
    #[tokio::test]
    async fn a_gateway_page_or_a_rate_limit_may_be_sent_again() {
        for (status, body) in [(502, "<html>bad gateway</html>"), (429, "too many requests")] {
            let server = MockServer::start().await;
            Mock::given(method("POST")).respond_with(ResponseTemplate::new(status).set_body_string(body)).mount(&server).await;
            let materialized = MaterializedRequest { refs: vec![], cleanup: Cleanup::empty() };
            let err = make_provider(&server.uri())
                .generate(&ref_schema("bytedance/seedream-4-0-250828"), &make_base("x", "bytedance/seedream-4-0-250828"), &make_extras(), &materialized)
                .await
                .unwrap_err();
            assert!(err.is_retryable(), "{status}: {err:?}");
        }
    }

    /// Both ModelArk adapters check a key by listing one video task. A 403 can
    /// be about the account or the resource, never the key: a bad key gets a
    /// 401 `AuthenticationError`.
    /// @see <https://docs.byteplus.com/en/docs/modelark/list-video-generation-tasks-api> (2026-12-23)
    /// @see <https://docs.byteplus.com/en/docs/modelark/error-codes> (2026-12-23)
    #[tokio::test]
    async fn a_key_is_checked_by_listing_one_video_task() {
        use crate::providers::key_check::testing::{answer, image, reads, video};
        use crate::providers::KeyVerdict::*;
        let error = |code: &str, message: &str| json!({ "error": { "code": code, "message": message, "param": "", "type": "Forbidden" } });
        reads(
            &[image::<ByteDanceImageProvider>(), video::<crate::providers::video::bytedance::ByteDanceVideoProvider>()],
            "GET /contents/generations/tasks?page_num=1&page_size=1",
            ("authorization", "Bearer the-key"),
            &[
                (answer(200, json!({ "items": [], "total": 0 })), Accepted, ""),
                // What a made-up key got on 2026-12-23.
                (answer(401, json!({ "error": { "code": "AuthenticationError", "message": "The API key doesn't exist. Request id: 0217", "param": "", "type": "Unauthorized" } })), Refused, "The API key doesn't exist"),
                (answer(401, error("InvalidAccountStatus", "There is an issue with your account status.")), Refused, "account status"),
                (answer(403, error("AccountOverdueError", "The request failed because your account has an overdue balance.")), Accepted, "no credit"),
                (answer(403, error("AccessDenied", "The request failed because you do not have access to the requested resource.")), Accepted, "may not list video tasks"),
            ],
        )
        .await;
    }
}
