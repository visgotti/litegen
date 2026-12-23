use async_trait::async_trait;
use reqwest::Client;
use serde_json::{json, Value};
use std::collections::HashMap;

use crate::capabilities::ModelSchema;
use crate::proxy::materializer::{MaterializedRefForm, MaterializedRequest};
use crate::providers::key_check::Question;
use crate::providers::auth::{AuthSpec, ProviderCredentials};
use crate::providers::{
    ApiKeyPool, BaseGenerationRequest, GenerationOutput, ImageExtras, ImageProvider,
    KeyCheck, ProviderError, ProviderInstanceConfig, build_cost_estimate,
};
use crate::types::*;

/// Kling's free question about a key: the account's resource packages of the
/// last day. Kling answers 429 for an account that can't pay as well as for
/// one request too many, so its own code is read.
/// @see <https://kling.ai/document-api/api/assets/account-usage.md> (2026-12-23) — `GET /account/costs`: "This API is free to
///   call and allows you to query the list and balance of resource packages under your account. Please note to control the
///   request rate (QPS<=1)"
/// @see <https://kling.ai/document-api/api/get-started/error-codes.md> (2026-12-23) — 401: 1000 to 1004 "Authentication
///   failed"; 429: 1100 "Abnormal account status", 1101 "Account in arrears", 1102 "Resource pack exhausted or expired",
///   1304 "IP whitelist policy"; 403: 1103 "Unauthorized access to requested resource". A made-up key got 401, code 1002
///   (2026-12-23)
pub(crate) const KEY_QUESTION: Question = Question::get("Kling", "/account/costs", |a| match a.body["code"].as_i64() {
    Some(0) => Some(a.accepted()),
    Some(1100 | 1304) => Some(a.refused()),
    Some(1101 | 1102) => Some(a.no_credit()),
    Some(1103) => Some(a.not_permitted("read the account's usage")),
    _ => (a.status == 200).then(|| a.unclear()),
})
.with(|request| {
    let now = chrono::Utc::now().timestamp_millis();
    request.query(&[("start_time", now - 86_400_000), ("end_time", now)])
});

/// Kling (Kuaishou) image generation provider, on the two designs Kling
/// serves side by side. Both are async and take the account's API key,
/// `Authorization: Bearer <key>` ([`AuthSpec::bearer`]), from the dashboard's
/// `api_keys` pool (Kling's access/secret-key JWT works only on the legacy
/// one, and no Kling adapter uses it since 2026-11-03):
///
/// - legacy (Image 2.1 and 3.0): `POST /v1/images/generations` with the model
///   as `model_name` returns `data.task_id`; poll
///   `GET /v1/images/generations/{task_id}` until `data.task_status ==
///   "succeed"`, then download `data.task_result.images[0].url`;
/// - current (Image 4.0, 3.0 Omni and O1, [`path_model`]):
///   `POST /image-generation/<model>` (`contents`, `settings`) returns
///   `data.id`; poll `GET /tasks?task_ids=<id>` until `data[0].status ==
///   "succeeded"`, then download the `outputs[]` entry of `type: image`.
///
/// @see <https://kling.ai/document-api/api/get-started/authentication.md> (2026-11-03)
///   Verbatim: "API Key (for all models) … API Key authentication must be used to call Kling AI API"
///   Verbatim: "Format: **Authorization = "Bearer XXX"**, where XXX is the **API Key**"
/// @see <https://kling.ai/document-api/api/image/2-1/image-generation.md> (2026-12-23)
///   Verbatim: "- Path: `/v1/images/generations` - Auth: `Authorization: Bearer <API_KEY>`"
///   (response envelope {code, message, data:{task_id, task_status, task_result}})
/// @see <https://kling.ai/document-api/api/image/4-0/image-generation.md> (2026-12-23)
///   Verbatim: "- Method: `POST` - Path: `/image-generation/kling-4.0`"
///   Verbatim (Query Task): "- Method: `GET` - Path: `/tasks`", "Task status, Enum values: submitted, processing,
///   succeeded, failed"
pub struct KlingImageProvider {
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

impl KlingImageProvider {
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
            // "The API endpoint has been changed from https://api.klingai.com to
            // https://api-singapore.klingai.com."
            .unwrap_or("https://api-singapore.klingai.com")
    }

    fn creds(&self) -> Result<ProviderCredentials, ProviderError> {
        let base = self
            .config
            .as_ref()
            .map(|c| c.credentials.clone())
            .ok_or_else(|| ProviderError::NotConfigured("kling".into()))?;
        if let Some(pool) = &self.key_pool {
            return Ok(base.with_api_key(pool.next().to_string()));
        }
        if base.api_key.as_deref().is_some_and(|k| !k.is_empty()) {
            return Ok(base);
        }
        // An access/secret key pair says to store an API key, as on video.
        Err(crate::providers::video::kling::no_api_key(&base))
    }

    fn resolve_model(model_id: &str) -> &str {
        model_id.strip_prefix("kling/").unwrap_or(model_id)
    }

    /// Poll an accepted task until its image URL is known, on the design it
    /// was submitted to (`current`: [`path_model`]'s rows).
    async fn poll_task(&self, task_id: &str, current: bool) -> Result<String, ProviderError> {
        let creds = self.creds()?;
        let url = if current {
            reqwest::Url::parse_with_params(&format!("{}/tasks", self.api_base()), &[("task_ids", task_id)])
                .map_err(|e| ProviderError::RequestFailed { message: format!("Kling poll URL: {e}"), status_code: None, provider_error: None, retryable: false })?
                .to_string()
        } else {
            format!("{}/v1/images/generations/{}", self.api_base(), task_id)
        };
        // As long as litegen waits for this call (the vendor timeout,
        // docs/gateway-settings.md); 180 s when called directly.
        let started = std::time::Instant::now();
        let mut budget = crate::providers::PollBudget::new(std::time::Duration::from_secs(180), std::time::Duration::from_secs(2));
        while budget.next().await {
            let builder = crate::providers::auth::apply(&self.auth, &creds, self.client.get(&url))?;
            let resp = match crate::providers::inject_trace_headers(builder).send().await {
                Ok(resp) => resp,
                // The job is Kling's now; a dropped poll is asked again.
                Err(_) => continue,
            };
            // The status, then Kling's code: a passing failure (5xx, 429, a
            // rate-limit or server code) is asked again; any other is final.
            let data = match crate::providers::video::kling::read_kling(resp, "image poll").await {
                Ok(data) => data,
                Err(ProviderError::RequestFailed { retryable: true, .. } | ProviderError::RateLimited { .. }) => continue,
                Err(e) => return Err(e),
            };
            // Each design's task, its state and its reason: `data` with
            // `task_status` submitted | processing | succeed | failed, or
            // `data[]` with `status` submitted | processing | succeeded | failed.
            let verdict = |message: String, data: &Value| ProviderError::RequestFailed { message, status_code: None, provider_error: Some(data.clone()), retryable: false };
            let (state, why, image) = if current {
                // A task the answer does not list can never be learned.
                let tasks = data["data"].as_array().map(Vec::as_slice).unwrap_or_default();
                let Some(task) = tasks.iter().find(|t| t["id"].as_str() == Some(task_id)).or(tasks.first()) else {
                    return Err(verdict(format!("Kling knows no task {task_id}"), &data));
                };
                let image = task["outputs"].as_array().and_then(|outs| outs.iter().find(|o| o["type"] == "image")).and_then(|o| o["url"].as_str());
                (task["status"].as_str(), task["message"].as_str(), image)
            } else {
                let task = &data["data"];
                (task["task_status"].as_str(), task["task_status_msg"].as_str(), task["task_result"]["images"][0]["url"].as_str())
            };
            match state {
                Some("succeed") | Some("succeeded") => {
                    return image.map(str::to_string).ok_or_else(|| verdict("Kling finished the task with no image URL".to_string(), &data))
                }
                Some("failed") => return Err(verdict(format!("Kling task failed: {}", why.unwrap_or("")), &data)),
                Some("submitted") | Some("processing") => continue,
                other => return Err(super::unknown_state("kling", other)),
            }
        }
        Err(ProviderError::Timeout { timeout_ms: budget.total_ms(started) })
    }

    async fn fetch_image_bytes(&self, url: &str) -> Result<Vec<u8>, ProviderError> {
        super::fetch_result(&self.asset_client, url, self.public_assets_only, "kling image").await
    }
}

impl Default for KlingImageProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl KlingImageProvider {
    /// A finished job's result, as `generate` returns it: its image
    /// downloaded, with the vendor's ids.
    async fn finish(&self, task_id: &str, image_url: String) -> Result<GenerationOutput, ProviderError> {
        let bytes = self.fetch_image_bytes(&image_url).await?;
        let mut metadata = HashMap::new();
        metadata.insert("task_id".to_string(), Value::String(task_id.to_string()));
        metadata.insert("url".to_string(), Value::String(image_url));
        // Kling names no output format: the bytes say what they are.
        let content_type = crate::util::content::image_content_type(&bytes).unwrap_or("image/png").to_string();

        Ok(GenerationOutput { data: bytes, content_type, metadata, more: Vec::new() })
    }

    /// Send a create and read Kling's envelope.
    async fn submit(&self, creds: &ProviderCredentials, url: &str, body: &Value) -> Result<Value, ProviderError> {
        let builder = crate::providers::auth::apply(
            &self.auth,
            creds,
            self.client.post(url).header("Content-Type", "application/json").json(body),
        )?;
        let resp = crate::providers::inject_trace_headers(builder)
            .send()
            .await
            .map_err(|e| ProviderError::RequestFailed {
                message: format!("Kling request failed: {e}"),
                status_code: e.status().map(|s| s.as_u16()),
                provider_error: None,
                // A call that timed out may still run, and bill.
                retryable: e.is_connect(),
            })?;
        crate::providers::video::kling::read_kling(resp, "image submit").await
    }

    /// The image of an accepted create, whose task id is `data.<id_field>`.
    async fn deliver(&self, extras: &ImageExtras, submit: &Value, id_field: &str, current: bool) -> Result<GenerationOutput, ProviderError> {
        let task_id = submit["data"][id_field].as_str().filter(|id| !id.is_empty()).ok_or_else(|| ProviderError::RequestFailed {
            message: format!("Kling response missing data.{id_field}"),
            status_code: None,
            provider_error: Some(submit.clone()),
            retryable: false,
        })?;
        // Accepted: from here on a failure must not re-send the job (L1).
        extras.vendor_job.record(task_id);

        let url = self.poll_task(task_id, current).await?;
        self.finish(task_id, url).await
    }

    /// A generation on the current design: `contents` holds the prompt and
    /// each reference image, named `image_1`, `image_2`, … in the caller's
    /// order so a prompt can cite it ("Reference ID for this input, used to
    /// reference it in the prompt; must be unique within the task");
    /// `settings` the tier and the ratio, and one image ("`settings.result_type`
    /// … `single`", "`settings.n`").
    /// @see <https://kling.ai/document-api/api/image/4-0/image-generation.md> (2026-12-23)
    async fn generate_current(
        &self,
        model: &ModelSchema,
        native: &str,
        base: &BaseGenerationRequest,
        extras: &ImageExtras,
        materialized: &MaterializedRequest,
    ) -> Result<GenerationOutput, ProviderError> {
        let creds = self.creds()?;
        let mut contents = vec![json!({ "type": "prompt", "text": base.prompt })];
        let images = materialized.refs.iter().filter_map(|r| crate::providers::video::kling::kling_image(&r.form, false));
        contents.extend(images.enumerate().map(|(i, url)| json!({ "type": "refer_image", "url": url, "id": format!("image_{}", i + 1) })));
        // One image: litegen returns and bills one, whatever `n` was.
        let mut settings = json!({ "result_type": "single", "n": 1 });
        // The row's default when none is asked: the image is made at the tier
        // it was quoted and charged at.
        if let Some(tier) = extras.resolution.as_deref().or(model.string_default("resolution")).and_then(kling_resolution) {
            settings["resolution"] = Value::String(tier.into());
        }
        if let Some(ratio) = extras.aspect_ratio.as_deref() {
            settings["aspect_ratio"] = Value::String(ratio.to_string());
        }
        if let Some(obj) = settings.as_object_mut() {
            let owned = |k: &str| matches!(k, "result_type" | "n" | "series_amount" | "resolution" | "aspect_ratio");
            for (k, v) in crate::providers::extra_fields(extras.extra.as_ref(), owned) {
                obj.insert(k.clone(), v.clone());
            }
        }
        let wire = crate::providers::wire_model(self.config.as_ref(), &model.id, native);
        let url = format!("{}/image-generation/{wire}", self.api_base());
        let submit = self.submit(&creds, &url, &json!({ "contents": contents, "settings": settings })).await?;
        self.deliver(extras, &submit, "id", true).await
    }
}

/// The path model of a catalog row on Kling's current image design
/// (`POST /image-generation/<model>`); `None` for one on the legacy
/// `/v1/images/generations`, which names its model as `model_name`.
/// @see <https://kling.ai/document-api/api/image/4-0/image-generation.md> (2026-12-23) — "Path: `/image-generation/kling-4.0`"
/// @see <https://kling.ai/document-api/api/image/3-0-omni/image-omni.md> (2026-12-23) — "Path: `/image-generation/kling-3.0-omni`"
/// @see <https://kling.ai/document-api/api/image/o1/image-generation.md> (2026-12-23) — "Path: `/image-generation/kling-image-o1`"
/// Prices: <https://kling.ai/document-api/pricing/base/image.md>.
pub(crate) fn path_model(model_id: &str) -> Option<&'static str> {
    match model_id {
        "kling/kling-v4" => Some("kling-4.0"),
        "kling/kling-v3-omni" => Some("kling-3.0-omni"),
        "kling/kling-image-o1" => Some("kling-image-o1"),
        _ => None,
    }
}

/// litegen's tier as Kling's: "`1k`, `2k`" on Image 2.1 and 3.0, up to 4k on
/// 3.0 Omni and "`2k`, `4k`, `8k`" on 4.0 (whose 8k no row offers).
/// @see <https://kling.ai/document-api/api/image/2-1/image-generation.md> (2026-12-23)
/// @see <https://kling.ai/document-api/api/image/4-0/image-generation.md> (2026-12-23)
fn kling_resolution(resolution: &str) -> Option<&'static str> {
    match resolution {
        "1K" => Some("1k"),
        "2K" => Some("2k"),
        "4K" => Some("4k"),
        _ => None,
    }
}

/// With more than this many reference images, Image 4.0's prompt limit drops
/// to [`MANY_REFERENCES_PROMPT`].
const MANY_REFERENCES: usize = 7;
/// "8–10 reference images and elements in total: English-only prompts must not
/// exceed 10,000 characters, and non-English-only prompts must not exceed 4,200
/// characters": 4,200 holds in any language.
/// @see <https://kling.ai/document-api/api/image/4-0/image-generation.md> (2026-12-23)
const MANY_REFERENCES_PROMPT: usize = 4200;

#[async_trait]
impl ImageProvider for KlingImageProvider {
    fn name(&self) -> &str {
        "kling"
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

    /// What Kling's image API can't take, refused before anything is
    /// quoted, reserved or sent; `generate` asks it first: "In the
    /// Image-to-Image scenario (when the "image" field is not empty),
    /// negative prompts are not supported", a tier Kling names, and Image
    /// 4.0's shorter prompt beside 8 to 10 references.
    /// @see <https://kling.ai/document-api/api/image/2-1/image-generation.md>
    /// @see <https://kling.ai/document-api/api/image/4-0/image-generation.md> (2026-12-23)
    fn preflight(&self, model: &ModelSchema, base: &BaseGenerationRequest, extras: &ImageExtras, roles: &[&str]) -> Result<(), ProviderError> {
        if base.negative_prompt.is_some() && !roles.is_empty() {
            return Err(ProviderError::InvalidRequest(format!("{}: a negative_prompt cannot go with a reference image", model.id)));
        }
        if let Some(tier) = extras.resolution.as_deref().filter(|t| kling_resolution(t).is_none()) {
            return Err(ProviderError::InvalidRequest(format!("{}: Kling has no image resolution {tier}", model.id)));
        }
        if path_model(&model.id) == Some("kling-4.0") && roles.len() > MANY_REFERENCES && base.prompt.chars().count() > MANY_REFERENCES_PROMPT {
            return Err(ProviderError::InvalidRequest(format!(
                "{}: a prompt with more than {MANY_REFERENCES} reference images is at most {MANY_REFERENCES_PROMPT} characters",
                model.id
            )));
        }
        Ok(())
    }

    async fn generate(
        &self,
        model: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &ImageExtras,
        materialized: &MaterializedRequest,
    ) -> Result<GenerationOutput, ProviderError> {
        // The quote asked the same before anything was reserved.
        let roles: Vec<&str> = materialized.refs.iter().map(|r| r.role.as_str()).collect();
        self.preflight(model, base, extras, &roles)?;
        if let Some(native) = path_model(&model.id) {
            return self.generate_current(model, native, base, extras, materialized).await;
        }
        let creds = self.creds()?;
        let native = Self::resolve_model(&model.id);
        let url = format!("{}/v1/images/generations", self.api_base());
        // One image: litegen returns and bills one, whatever `n` was.
        let mut body = json!({
            "model_name": crate::providers::wire_model(self.config.as_ref(), &model.id, native),
            "prompt": base.prompt,
            "n": 1,
        });
        if let Some(np) = base.negative_prompt.as_deref() {
            body["negative_prompt"] = Value::String(np.to_string());
        }
        if let Some(ar) = extras.aspect_ratio.as_deref() {
            body["aspect_ratio"] = Value::String(ar.to_string());
        }
        if let Some(r) = extras.resolution.as_deref().and_then(kling_resolution) {
            body["resolution"] = Value::String(r.into());
        }
        // Reference image as base64 (no data: prefix) or URL. A `subject` is
        // Kling's subject reference ("`image_reference` … `subject`, `face`");
        // without it the image is plain image-to-image. The type the caller
        // names (`extra.image_reference`, allowlisted) is the one sent.
        let named = extras.extra.as_ref().and_then(|e| e.get("image_reference")).and_then(Value::as_str);
        for r in &materialized.refs {
            match &r.form {
                MaterializedRefForm::Base64(b64) => body["image"] = Value::String(b64.clone()),
                MaterializedRefForm::Url(u) => body["image"] = Value::String(u.clone()),
                _ => continue,
            }
            if let Some(kind) = named.or((r.role == "subject").then_some("subject")) {
                body["image_reference"] = Value::String(kind.into());
            }
        }
        // `extra` adds the endpoint's own fields; it cannot replace one litegen
        // sets (rule 11).
        if let Some(obj) = body.as_object_mut() {
            let owned = |k: &str| matches!(k, "model_name" | "prompt" | "n" | "negative_prompt" | "aspect_ratio" | "resolution" | "image" | "image_reference");
            for (k, v) in crate::providers::extra_fields(extras.extra.as_ref(), owned) {
                obj.insert(k.clone(), v.clone());
            }
        }

        let submit = self.submit(&creds, &url, &body).await?;
        self.deliver(extras, &submit, "task_id", false).await
    }

    fn resumable(&self, _model: &ModelSchema) -> bool {
        true
    }

    /// One look at an accepted job, read as `generate`'s own poll loop reads it.
    async fn poll_job(&self, model: &str, job: &str, _resume: Option<&Value>) -> Result<crate::providers::ImageJobPoll, ProviderError> {
        match super::poll_once(self.poll_task(job, path_model(model).is_some())).await {
            Ok(Some(url)) => self.finish(job, url).await.map(crate::providers::ImageJobPoll::Done),
            Ok(None) => Ok(crate::providers::ImageJobPoll::Running),
            Err(e) => super::job_failed(e),
        }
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
    use wiremock::matchers::{method, path, path_regex};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn ref_schema(id: &str) -> crate::capabilities::ModelSchema {
        let mut p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        p.pop();
        p.push("models");
        let r = crate::capabilities::CapabilityRegistry::from_dir(&p).expect("load");
        r.get(id).expect("model").clone()
    }

    /// "API Key authentication must be used to call Kling AI API": the
    /// dashboard's pool (`api_keys`), as a BYO credential arrives.
    fn make_provider(api_base: &str) -> KlingImageProvider {
        let mut p = KlingImageProvider::new();
        let cfg = ProviderInstanceConfig {
            api_base: Some(api_base.to_string()),
            api_keys: vec![crate::types::ApiKeyEntry { key: "kling-key".into(), weight: 1, label: None }],
            ..Default::default()
        };
        p.configure(cfg);
        // The mock vendor serves results from loopback.
        p.public_assets_only = false;
        p
    }

    #[tokio::test]
    async fn fetch_image_bytes_errors_on_non_success_status() {
        // An expired/throttled presigned CDN URL returns a non-2xx with a short
        // error body. Draining it as if it were the image would store an XML/JSON
        // error blob to S3 and bill the customer for a broken asset, so the fetch
        // must surface an error instead of returning the body as bytes.
        let cdn = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/expired.png"))
            .respond_with(
                ResponseTemplate::new(403)
                    .set_body_string("<?xml version=\"1.0\"?><Error><Code>AccessDenied</Code></Error>"),
            )
            .mount(&cdn)
            .await;

        let p = make_provider("http://unused.invalid");
        let result = p.fetch_image_bytes(&format!("{}/expired.png", cdn.uri())).await;
        assert!(
            result.is_err(),
            "fetch_image_bytes must error on HTTP 403, got Ok with {:?} bytes",
            result.map(|b| b.len())
        );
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
            size: None, resolution: None, aspect_ratio: Some("16:9".to_string()), quality: None, style: None,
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
    async fn generates_with_api_key_auth_and_poll() {
        let server = MockServer::start().await;
        let image_server = MockServer::start().await;
        let image_url = format!("{}/k.png", image_server.uri());

        Mock::given(method("POST"))
            .and(path("/v1/images/generations"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "code": 0, "message": "SUCCEED", "data": { "task_id": "kl-1", "task_status": "submitted" }
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path_regex(r"/v1/images/generations/kl-1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "code": 0, "data": { "task_status": "succeed",
                    "task_result": { "images": [{ "index": 0, "url": image_url.clone() }] } }
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"KLINGPNG".to_vec()).insert_header("content-type", "image/png"))
            .mount(&image_server)
            .await;

        let provider = make_provider(&server.uri());
        let schema = ref_schema("kling/kling-v2-1");
        let base = make_base("a jade dragon", "kling/kling-v2-1");
        let extras = make_extras();
        let materialized = MaterializedRequest { refs: vec![], cleanup: Cleanup::empty() };

        let result = provider.generate(&schema, &base, &extras, &materialized).await;
        // The vendor accepted the job before the poll: the router must never re-send it.
        assert_eq!(extras.vendor_job.get().as_deref(), Some("kl-1"));
        assert!(result.is_ok(), "generate failed: {:?}", result.err());
        assert_eq!(result.unwrap().data, b"KLINGPNG");

        let received = server.received_requests().await.unwrap();
        let post = received.iter().find(|r| r.method == wiremock::http::Method::POST).unwrap();
        // "Authorization = "Bearer XXX"" with the pooled API key, not a JWT.
        // @see <https://kling.ai/document-api/api/get-started/authentication.md> (2026-11-03)
        let auth = post.headers.get("authorization").unwrap().to_str().unwrap();
        assert_eq!(auth, "Bearer kling-key");
        let body: Value = serde_json::from_slice(&post.body).unwrap();
        assert_eq!(body["model_name"], "kling-v2-1");
        assert_eq!(body["prompt"], "a jade dragon");
    }

    // ─── Kling audit, 2026-10-30: K8–K10, K12 ───────────────────────────────

    fn subject_ref() -> crate::proxy::materializer::MaterializedRequest {
        crate::proxy::materializer::MaterializedRequest {
            refs: vec![crate::proxy::materializer::MaterializedRef { role: "subject".into(), form: MaterializedRefForm::Url("https://x/face.png".into()), time_s: None }],
            cleanup: crate::proxy::materializer::Cleanup::empty(),
        }
    }

    /// K8, K10: one image is asked for, and a `subject` reference is sent as
    /// Kling's subject reference ("`image_reference` … `subject`, `face`").
    #[tokio::test]
    async fn one_image_is_asked_for_and_a_subject_is_sent_as_one() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "code": 1, "message": "stop here" })))
            .mount(&server)
            .await;
        let mut base = make_base("a knight", "kling/kling-v2-1");
        base.n = 4;
        let _ = make_provider(&server.uri()).generate(&ref_schema("kling/kling-v2-1"), &base, &make_extras(), &subject_ref()).await;
        let body: Value = serde_json::from_slice(&server.received_requests().await.unwrap()[0].body).unwrap();
        assert_eq!((body["n"].as_u64(), body["image_reference"].as_str()), (Some(1), Some("subject")), "{body}");
    }

    /// K10: a caller who names the reference type (`extra.image_reference`,
    /// allowlisted: "`subject`, `face`") gets it; `subject` is only the
    /// default for a `subject` reference that names none.
    #[tokio::test]
    async fn a_face_reference_the_caller_names_is_sent_as_one() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "code": 1, "message": "stop here" })))
            .mount(&server)
            .await;
        let mut extras = make_extras();
        extras.extra = Some(json!({ "image_reference": "face" }));
        let base = make_base("a knight", "kling/kling-v2-1");
        let _ = make_provider(&server.uri()).generate(&ref_schema("kling/kling-v2-1"), &base, &extras, &subject_ref()).await;
        let body: Value = serde_json::from_slice(&server.received_requests().await.unwrap()[0].body).unwrap();
        assert_eq!(body["image_reference"].as_str(), Some("face"), "{body}");
    }

    /// K9: "In the Image-to-Image scenario … negative prompts are not
    /// supported" — refused before any call.
    #[tokio::test]
    async fn a_negative_prompt_with_a_reference_is_refused() {
        let server = MockServer::start().await;
        let mut base = make_base("a knight", "kling/kling-v2-1");
        base.negative_prompt = Some("blur".into());
        let err = make_provider(&server.uri()).generate(&ref_schema("kling/kling-v2-1"), &base, &make_extras(), &subject_ref()).await.unwrap_err();
        assert!(matches!(err, ProviderError::InvalidRequest(_)), "{err:?}");
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    /// K12: a submit Kling turned away (rate limit, server error) may be
    /// sent again; one it refused may not.
    #[tokio::test]
    async fn a_turned_away_submit_may_be_sent_again() {
        for (status, code, retryable) in [(429, 1302, true), (500, 5000, true), (400, 1201, false)] {
            let server = MockServer::start().await;
            Mock::given(method("POST"))
                .respond_with(ResponseTemplate::new(status).set_body_json(json!({ "code": code, "message": "no" })))
                .mount(&server)
                .await;
            let err = make_provider(&server.uri())
                .generate(&ref_schema("kling/kling-v2-1"), &make_base("x", "kling/kling-v2-1"), &make_extras(), &crate::proxy::materializer::MaterializedRequest::default())
                .await
                .unwrap_err();
            assert!(matches!(err, ProviderError::RequestFailed { retryable: r, .. } if r == retryable), "{code}: {err:?}");
        }
    }

    /// "API Key authentication must be used to call Kling AI API"; an access /
    /// secret key pair is "only applicable to legacy version design
    /// standards". A credential that is only such a pair (an org's stored
    /// pair) is refused before any call, saying what to store instead.
    /// @see <https://kling.ai/document-api/api/get-started/authentication.md> (2026-11-03)
    #[tokio::test]
    async fn a_stored_key_pair_is_refused_naming_the_api_key_kling_needs() {
        let server = MockServer::start().await;
        let mut p = KlingImageProvider::new();
        p.configure(ProviderInstanceConfig {
            api_base: Some(server.uri()),
            credentials: ProviderCredentials { key_id: Some("ak".into()), key_secret: Some("sk".into()), ..Default::default() },
            ..Default::default()
        });
        let schema = ref_schema("kling/kling-v2-1");
        let materialized = MaterializedRequest { refs: vec![], cleanup: Cleanup::empty() };
        let err = p.generate(&schema, &make_base("x", "kling/kling-v2-1"), &make_extras(), &materialized).await.unwrap_err();
        assert!(matches!(&err, ProviderError::NotConfigured(m) if m.contains("API key") && m.contains("access/secret key pair")), "{err:?}");
        assert!(server.received_requests().await.unwrap().is_empty(), "nothing was sent");
    }

    /// Kling's image tiers, "`1k`, `2k`" and, on 3.0 Omni and 4.0, `4k` —
    /// litegen's `1K`, `2K` and `4K`. Every tier a Kling image row declares
    /// maps; nothing else does (4.0's `8k` is not offered).
    /// @see <https://kling.ai/document-api/api/image/2-1/image-generation.md> (2026-12-23)
    /// @see <https://kling.ai/document-api/api/image/4-0/image-generation.md> (2026-12-23)
    #[test]
    fn every_declared_resolution_is_one_of_klings() {
        let mut dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        dir.pop();
        dir.push("models");
        let reg = crate::capabilities::CapabilityRegistry::from_dir(&dir).expect("load");
        let mut seen = 0;
        for m in reg.for_provider("kling").filter(|m| m.media_type == crate::capabilities::MediaType::Image) {
            if let Some(crate::capabilities::ParamSpec::String(s)) = m.params.get("resolution") {
                for v in &s.enum_values {
                    seen += 1;
                    assert!(matches!(kling_resolution(v), Some("1k" | "2k" | "4k")), "{}: {v}", m.id);
                }
            }
        }
        assert!(seen > 0, "no Kling image row declares a resolution");
        assert_eq!((kling_resolution("8K"), kling_resolution("1k")), (None, None));
    }

    // ─── Kling's current image design, 2026-12-23 ───────────────────────────

    fn init_refs(n: usize) -> MaterializedRequest {
        MaterializedRequest {
            refs: (0..n)
                .map(|i| crate::proxy::materializer::MaterializedRef { role: "init".into(), form: MaterializedRefForm::Url(format!("https://x/{i}.png")), time_s: None })
                .collect(),
            cleanup: Cleanup::empty(),
        }
    }

    /// Image 4.0, 3.0 Omni and O1 go to their own paths ("Path:
    /// `/image-generation/kling-4.0`"): the prompt and each reference as
    /// `contents`, the reference with the `id` a prompt cites, one image at the
    /// row's tier in `settings`. The task comes back as `data.id`, is asked
    /// after at `GET /tasks`, and names its image in `outputs`; a JPEG answer
    /// is labelled as one.
    /// @see <https://kling.ai/document-api/api/image/4-0/image-generation.md> (2026-12-23)
    #[tokio::test]
    async fn the_current_design_sends_contents_and_reads_the_image_from_tasks() {
        let server = MockServer::start().await;
        let cdn = MockServer::start().await;
        let jpeg = vec![0xFF, 0xD8, 0xFF, 0xE0, 0, 0x10, b'J', b'F', b'I', b'F', 0, 1];
        Mock::given(method("GET")).and(path("/k.jpg")).respond_with(ResponseTemplate::new(200).set_body_bytes(jpeg.clone())).mount(&cdn).await;
        Mock::given(method("POST"))
            .and(path("/image-generation/kling-4.0"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "code": 0, "message": "SUCCEED", "data": { "id": "img-1", "status": "submitted" } })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/tasks"))
            .and(wiremock::matchers::query_param("task_ids", "img-1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "code": 0, "data": [{ "id": "img-1", "status": "succeeded", "outputs": [{ "type": "image", "url": format!("{}/k.jpg", cdn.uri()) }] }]
            })))
            .mount(&server)
            .await;
        let id = "kling/kling-v4";
        let mut extras = make_extras();
        extras.aspect_ratio = Some("21:9".into());
        extras.extra = Some(json!({ "n": 9, "result_type": "series" }));
        let mut base = make_base("the dog in @image_1 rides the bike in @image_2", id);
        base.n = 4;
        let out = make_provider(&server.uri()).generate(&ref_schema(id), &base, &extras, &init_refs(2)).await.unwrap();
        assert_eq!((out.data, out.content_type.as_str()), (jpeg, "image/jpeg"));
        assert_eq!(extras.vendor_job.get().as_deref(), Some("img-1"), "the router must never re-send an accepted job");
        let received = server.received_requests().await.unwrap();
        assert_eq!(received[0].headers.get("authorization").unwrap(), "Bearer kling-key");
        let body: Value = serde_json::from_slice(&received[0].body).unwrap();
        assert_eq!(
            body,
            json!({
                "contents": [
                    { "type": "prompt", "text": "the dog in @image_1 rides the bike in @image_2" },
                    { "type": "refer_image", "url": "https://x/0.png", "id": "image_1" },
                    { "type": "refer_image", "url": "https://x/1.png", "id": "image_2" },
                ],
                "settings": { "result_type": "single", "n": 1, "resolution": "2k", "aspect_ratio": "21:9" },
            })
        );
    }

    /// Every Kling image row goes where Kling documents its model: the legacy
    /// endpoint for the two its `model_name` enum lists ("`kling-v2-1`,
    /// `kling-v3`"), its own path for the rest.
    /// @see <https://kling.ai/document-api/api/image/2-1/image-generation.md> (2026-12-23)
    #[test]
    fn every_kling_image_row_has_an_endpoint() {
        let mut dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        dir.pop();
        dir.push("models");
        let reg = crate::capabilities::CapabilityRegistry::from_dir(&dir).expect("load");
        let mut sent: Vec<String> = reg
            .for_provider("kling")
            .filter(|m| m.media_type == crate::capabilities::MediaType::Image)
            .map(|m| path_model(&m.id).map_or_else(|| format!("model_name {}", KlingImageProvider::resolve_model(&m.id)), |p| format!("/image-generation/{p}")))
            .collect();
        sent.sort();
        assert_eq!(sent, ["/image-generation/kling-3.0-omni", "/image-generation/kling-4.0", "/image-generation/kling-image-o1", "model_name kling-v2-1", "model_name kling-v3"]);
    }

    /// `GET /tasks` answers "Task status, Enum values: submitted, processing,
    /// succeeded, failed" per task: a failure carries Kling's `message`, a
    /// success with no image and a task Kling does not list are final, and a
    /// running one is asked again (a job resumed by its row's model).
    /// @see <https://kling.ai/document-api/api/image/4-0/image-generation.md> (Query Task, 2026-12-23)
    #[tokio::test]
    async fn a_job_on_the_current_design_is_read_from_tasks() {
        use crate::providers::ImageJobPoll;
        for (tasks, want) in [
            (json!([{ "id": "t1", "status": "failed", "message": "content risk control" }]), Some("content risk control")),
            (json!([{ "id": "t1", "status": "succeeded", "outputs": [] }]), Some("no image")),
            (json!([]), Some("knows no task t1")),
            (json!([{ "id": "t1", "status": "processing" }]), None),
        ] {
            let server = MockServer::start().await;
            Mock::given(method("GET")).and(path("/tasks")).respond_with(ResponseTemplate::new(200).set_body_json(json!({ "code": 0, "data": tasks }))).mount(&server).await;
            let got = make_provider(&server.uri()).poll_job("kling/kling-image-o1", "t1", None).await.unwrap();
            match (want, got) {
                (Some(why), ImageJobPoll::Failed(e)) => assert!(e.contains(why), "{tasks}: {e}"),
                (None, ImageJobPoll::Running) => {}
                (want, got) => panic!("{tasks}: wanted {want:?}, got {got:?}"),
            }
        }
    }

    /// "8–10 reference images and elements in total: … non-English-only prompts
    /// must not exceed 4,200 characters": refused before any call, and the
    /// row's 21,000 stands with 7 or fewer.
    /// @see <https://kling.ai/document-api/api/image/4-0/image-generation.md> (2026-12-23)
    #[test]
    fn a_long_prompt_beside_eight_references_is_refused() {
        let p = make_provider("http://unused.invalid");
        let id = "kling/kling-v4";
        let (schema, extras) = (ref_schema(id), make_extras());
        let ask = |chars: usize, references: usize| p.preflight(&schema, &make_base(&"图".repeat(chars), id), &extras, &vec!["init"; references]);
        assert!(matches!(ask(4201, 8), Err(ProviderError::InvalidRequest(why)) if why.contains("at most 4200 characters")));
        assert!(ask(4200, 10).is_ok());
        assert!(ask(21000, 7).is_ok());
    }

    /// The tier goes as Kling's own `resolution`, and `extra` cannot replace it.
    #[tokio::test]
    async fn the_tier_goes_as_klings_resolution_and_extra_cannot_replace_it() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(400).set_body_json(json!({ "code": 1201, "message": "stop" })))
            .mount(&server)
            .await;
        let mut extras = make_extras();
        extras.resolution = Some("2K".into());
        extras.extra = Some(json!({ "resolution": "1k" }));
        let materialized = MaterializedRequest { refs: vec![], cleanup: Cleanup::empty() };
        let _ = make_provider(&server.uri()).generate(&ref_schema("kling/kling-v3"), &make_base("x", "kling/kling-v3"), &extras, &materialized).await;
        let body: Value = serde_json::from_slice(&server.received_requests().await.unwrap()[0].body).unwrap();
        assert_eq!(body["resolution"], "2k", "{body}");
    }

    /// Both Kling adapters check a key by asking for the account's resource
    /// packages of the last day: "This API is free to call". Kling answers 429
    /// for an account that can't pay as well as for a request too many, so
    /// its own code is read.
    /// @see <https://kling.ai/document-api/api/assets/account-usage.md> (2026-12-23)
    /// @see <https://kling.ai/document-api/api/get-started/error-codes.md> (2026-12-23)
    #[tokio::test]
    async fn a_key_is_checked_by_asking_for_the_accounts_packages() {
        use crate::providers::key_check::testing::{answer, image, reads, video};
        use crate::providers::KeyVerdict::*;
        let coded = |code: i64, message: &str| json!({ "code": code, "message": message, "request_id": "r" });
        let sent = reads(
            &[image::<KlingImageProvider>(), video::<crate::providers::video::kling::KlingVideoProvider>()],
            "GET /account/costs?start_time=…",
            ("authorization", "Bearer the-key"),
            &[
                (answer(200, json!({ "code": 0, "message": "SUCCEED", "request_id": "r", "data": { "code": 0, "msg": "SUCCEED", "resource_pack_subscribe_infos": [] } })), Accepted, ""),
                // What a made-up key got on 2026-12-23.
                (answer(401, coded(1002, "The token was expected to have 3 parts, but got 0.")), Refused, "The token was expected to have 3 parts"),
                (answer(429, coded(1101, "Account in arrears")), Accepted, "no credit: Account in arrears"),
                (answer(429, coded(1102, "Resource pack exhausted or expired")), Accepted, "no credit"),
                (answer(429, coded(1100, "Abnormal account status")), Refused, "Abnormal account status"),
                (answer(429, coded(1302, "Too many requests")), Unknown, "HTTP 429"),
                (answer(429, coded(1304, "Trigger the platform's IP whitelist policy")), Refused, "IP whitelist"),
                (answer(403, coded(1103, "Unauthorized access to requested resource")), Accepted, "may not read the account's usage"),
                (answer(403, coded(1305, "The request IP address is not in the whitelist")), Refused, "not in the whitelist"),
                (answer(200, coded(1201, "Invalid parameter: start_time")), Unknown, "Invalid parameter"),
            ],
        )
        .await;
        let asked: std::collections::HashMap<_, _> = sent[0].url.query_pairs().into_owned().collect();
        let at = |k: &str| asked[k].parse::<i64>().unwrap();
        assert_eq!(at("end_time") - at("start_time"), 86_400_000, "one day, in ms: {asked:?}");
        assert!((chrono::Utc::now().timestamp_millis() - at("end_time")).abs() < 60_000, "{asked:?}");
    }
}
