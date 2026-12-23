use async_trait::async_trait;
use reqwest::Client;
use serde_json::{json, Value};
use std::collections::HashMap;

use crate::capabilities::ModelSchema;
use crate::proxy::materializer::{MaterializedRefForm, MaterializedRequest};
use crate::providers::auth::{tc3, AuthSpec, ProviderCredentials};
use crate::providers::{
    BaseGenerationRequest, CredentialPool, KeyCheck, ProviderError, ProviderInstanceConfig, VideoExtras,
    VideoGenerationHandle, VideoGenerationPollResult, VideoProvider, build_cost_estimate,
};
use crate::types::*;

const TC3_CONTENT_TYPE: &str = "application/json; charset=utf-8";
const VCLM_VERSION: &str = "2024-05-23";
const SUBMIT_ACTION: &str = "SubmitHunyuanToVideoJob";
const DESCRIBE_ACTION: &str = "DescribeHunyuanToVideoJob";

/// Hunyuan image-to-video (图生视频通用能力), same vclm product and version:
/// `SubmitImageToVideoGeneralJob` / `DescribeImageToVideoGeneralJob`. Only this
/// catalog id takes that path. The request takes exactly `Image` (required,
/// `{Base64}` or `{Url}`), `Prompt` (optional, at most 200 characters),
/// `Resolution` (480p | 720p | 1080p), `Fps` (16 | 24 | 30, default 30),
/// `LogoAdd` and `LogoParam`. The Describe response has the same
/// `Status`/`ResultVideoUrl`/`ErrorCode`/`ErrorMessage` shape as
/// `DescribeHunyuanToVideoJob`.
///
/// @see <https://raw.githubusercontent.com/TencentCloud/tencentcloud-sdk-go/master/tencentcloud/vclm/v20240523/models.go>
///   (`SubmitImageToVideoGeneralJobRequestParams`, `DescribeImageToVideoGeneralJobResponseParams`)
/// @see <https://cloud.tencent.com/document/api/1616/124465>
const I2V_MODEL_ID: &str = "hunyuan/hunyuan-video-i2v";
/// What litegen itself sends to either job type; `extra` cannot replace it.
const OWNED_FIELDS: &[&str] = &["Prompt", "Image", "Resolution", "Fps"];
const I2V_SUBMIT_ACTION: &str = "SubmitImageToVideoGeneralJob";
const I2V_DESCRIBE_ACTION: &str = "DescribeImageToVideoGeneralJob";
/// Tencent documents no default Resolution for this action and bills 480p
/// (2 credits) and 720p/1080p (5 credits) differently, so the adapter always
/// sends one: 720p, the catalog default the row's price is for.
/// @see <https://cloud.tencent.com/document/product/1616/118994>
const I2V_DEFAULT_RESOLUTION: &str = "720p";
/// "生成视频的帧率，从16, 24, 30中选择" (the row's `values` say it too).
const I2V_FPS: [u32; 3] = [16, 24, 30];

/// `api_base` (a proxy, or a test's mock), else the vclm product's own host.
fn vclm_endpoint(config: Option<&ProviderInstanceConfig>) -> String {
    config.and_then(|c| c.api_base.clone()).unwrap_or_else(|| "https://vclm.tencentcloudapi.com/".to_string())
}

/// The credential's region, else the one Tencent's examples use.
fn vclm_region(creds: &ProviderCredentials) -> String {
    creds.region.clone().filter(|s| !s.is_empty()).unwrap_or_else(|| "ap-guangzhou".to_string())
}

/// One TC3-signed vclm call: `POST /`, its action in `X-TC-Action`.
fn vclm_request(
    client: &Client,
    endpoint: &str,
    creds: &ProviderCredentials,
    region: &str,
    action: &str,
    body: &Value,
) -> Result<reqwest::RequestBuilder, ProviderError> {
    let body_bytes = serde_json::to_vec(body).map_err(|e| ProviderError::InvalidRequest(e.to_string()))?;
    let url = reqwest::Url::parse(endpoint).map_err(|e| ProviderError::InvalidRequest(format!("bad vclm url: {e}")))?;
    let signed = tc3::sign(creds, "vclm", &url, TC3_CONTENT_TYPE, &body_bytes)?;
    let request = client
        .post(url)
        .header("Content-Type", TC3_CONTENT_TYPE)
        .header("X-TC-Action", action)
        .header("X-TC-Version", VCLM_VERSION)
        .header("X-TC-Region", region);
    Ok(signed.into_iter().fold(request, |request, (name, value)| request.header(name, value)).body(body_bytes))
}

/// Check a Tencent Cloud credential, for both Hunyuan adapters: ask vclm about
/// a job that can't exist. vclm has no call that reads an account. This one
/// starts nothing, isn't billed, and needs only the permission a video's own
/// polls need. Tencent answers every call 200 and checks the signature first
/// (a made-up SecretId got `AuthFailure.SecretIdNotFound` for this very job,
/// 2026-12-23), so a job it can't find means a credential it took. (The image
/// product's own host closed on 2026-09-30.)
/// @see <https://cloud.tencent.com/document/api/1616/126162> (2026-12-23) — `DescribeHunyuanToVideoJob`, 查询混元生视频任务
/// @see <https://cloud.tencent.com/document/api/1616/107794> (2026-12-23) — `AuthFailure.SecretIdNotFound` "密钥不存在",
///   `AuthFailure.SignatureFailure` "签名错误", `AuthFailure.SignatureExpire` "请检查本地时间是否和标准时间同步",
///   `AuthFailure.UnauthorizedOperation` "请求未授权", `UnauthorizedOperation` "未授权操作", `FailedOperation.JobNotExist`
///   "任务不存在", `ResourcesSoldOut.ChargeStatusException` "账号已欠费"
/// @see <https://cloud.tencent.com/document/product/1616/118994> (2026-12-23) — "调用接口失败不计费" (a call that fails isn't billed)
pub(crate) async fn check_key(client: &Client, config: Option<&ProviderInstanceConfig>, creds: Result<ProviderCredentials, ProviderError>) -> KeyCheck {
    let request = creds.and_then(|creds| {
        let request = vclm_request(client, &vclm_endpoint(config), &creds, &vclm_region(&creds), DESCRIBE_ACTION, &json!({ "JobId": "0" }))?;
        Ok((request, creds))
    });
    crate::providers::key_check::ask("Tencent Cloud", request, |a| {
        if a.status != 200 {
            return None;
        }
        Some(match a.body["Response"]["Error"]["Code"].as_str() {
            Some(c) if c.starts_with("UnauthorizedOperation") || c == "AuthFailure.UnauthorizedOperation" => {
                a.not_permitted("read a video job (vclm:DescribeHunyuanToVideoJob)")
            }
            Some("AuthFailure.SignatureExpire") => a.wrong_time(),
            Some(c) if c.starts_with("AuthFailure") || c.starts_with("IpInBlacklist") || c.starts_with("IpNotInWhitelist") => a.refused(),
            Some(c) if c.starts_with("FailedOperation.JobNot") || c.starts_with("InvalidParameter") || c.starts_with("ResourceNotFound") => a.accepted(),
            Some("ResourcesSoldOut.ChargeStatusException") => a.no_credit(),
            None if a.body["Response"].is_object() => a.accepted(),
            _ => a.unclear(),
        })
    })
    .await
}

/// Tencent Hunyuan video generation provider (Video Creation Large Model / vclm).
///
/// RPC-style, TC3-HMAC-SHA256 signed. Async: `SubmitHunyuanToVideoJob` (on
/// `vclm.tencentcloudapi.com`) returns `Response.JobId`; poll
/// `DescribeHunyuanToVideoJob` until `Status` is `DONE` (then read
/// `ResultVideoUrl`) or `FAIL`. Region `ap-guangzhou`. The vclm product is
/// separate from the Hunyuan image product.
///
/// This is Tencent's native Hunyuan video model. The provider used to call the
/// Kling-branded `SubmitImageToVideoJob` with `Model: "Kling-V1-6"`, a Kling
/// version retired 2026-09-15, behind an id that promises Hunyuan.
///
/// `SubmitHunyuanToVideoJob` takes exactly `Prompt` (required, at most 200
/// characters), `Image` (`{Base64}` or `{Url}`, optional: without it the job is
/// text-to-video), `Resolution` (720p only), `LogoAdd` and `LogoParam`. There is
/// no model selector.
///
/// @see <https://raw.githubusercontent.com/TencentCloud/tencentcloud-sdk-go/master/tencentcloud/vclm/v20240523/models.go>
///   (`SubmitHunyuanToVideoJobRequestParams`, `DescribeHunyuanToVideoJobResponseParams`: "WAIT：等待中，RUN：执行中，FAIL：任务失败，DONE：任务成功")
/// @see <https://raw.githubusercontent.com/TencentCloud/tencentcloud-sdk-go/master/tencentcloud/vclm/v20240523/client.go>
/// @see <https://cloud.tencent.com/document/api/1616/107790> — 签名方法 v3 (2026-11-09)
///   Verbatim: "签名方法 v3 （TC3-HMAC-SHA256）功能上覆盖了以前的签名方法 v1"; "Algorithm 签名算法，目前固定为 TC3-HMAC-SHA256"
///   (the English twin, tencentcloud.com/document/product/845/32207, answers only an anti-bot script)
pub struct HunyuanVideoProvider {
    config: Option<ProviderInstanceConfig>,
    cred_pool: Option<CredentialPool>,
    auth: AuthSpec,
    client: Client,
}

impl HunyuanVideoProvider {
    /// The client for the vendor's API, carrying the operator's `extra_headers`
    /// (result downloads use their own client and never carry them).
    fn api_client(extra_headers: &std::collections::HashMap<String, String>) -> Client {
        crate::providers::api_client(std::time::Duration::from_secs(120), extra_headers)
    }

    pub fn new() -> Self {
        Self {
            config: None,
            cred_pool: None,
            auth: AuthSpec::TencentTc3 { service: "vclm".into(), default_region: "ap-guangzhou".into() },
            client: Self::api_client(&Default::default()),
        }
    }

    fn creds(&self) -> Result<ProviderCredentials, ProviderError> {
        let base = self
            .config
            .as_ref()
            .map(|c| c.credentials.clone())
            .ok_or_else(|| ProviderError::NotConfigured("hunyuan".into()))?;
        if let Some(pool) = &self.cred_pool {
            return Ok(base.with_signing(pool.next()));
        }
        Ok(base)
    }

    async fn rpc(&self, creds: &ProviderCredentials, region: &str, action: &str, body: &Value) -> Result<Value, ProviderError> {
        let request = vclm_request(&self.client, &vclm_endpoint(self.config.as_ref()), creds, region, action, body)?;
        let resp = crate::providers::inject_trace_headers(request)
            .send()
            .await
            .map_err(|e| ProviderError::RequestFailed {
                message: format!("Hunyuan {action} failed: {e}"),
                status_code: e.status().map(|s| s.as_u16()),
                provider_error: None,
                retryable: crate::providers::may_resend_after(&e, action.starts_with("Submit")),
            })?;
        read_tc3(resp, action).await
    }

    /// Request body for `SubmitImageToVideoGeneralJob` (hunyuan-video-i2v);
    /// the preflight refused what Tencent doesn't take.
    fn i2v_body(base: &BaseGenerationRequest, extras: &VideoExtras, materialized: &MaterializedRequest) -> Value {
        let mut body = json!({});
        // The image: nested Image{Url} or Image{Base64}.
        if let Some(image) = materialized.refs.iter().find_map(|r| match &r.form {
            MaterializedRefForm::Url(u) => Some(json!({ "Url": u })),
            MaterializedRefForm::Base64(b64) => Some(json!({ "Base64": b64 })),
            _ => None,
        }) {
            body["Image"] = image;
        }
        // Prompt is optional here; an empty one is left out.
        if !base.prompt.trim().is_empty() {
            body["Prompt"] = Value::String(base.prompt.clone());
        }
        body["Resolution"] = Value::String(extras.resolution.as_deref().unwrap_or(I2V_DEFAULT_RESOLUTION).to_string());
        if let Some(fps) = extras.fps {
            body["Fps"] = Value::Number(fps.into());
        }
        // Rule 11: `extra` never replaces what litegen sends.
        if let Some(obj) = body.as_object_mut() {
            for (k, v) in crate::providers::extra_fields(extras.extra.as_ref(), |k| OWNED_FIELDS.contains(&k)) {
                obj.insert(k.clone(), v.clone());
            }
        }
        body
    }
}

impl Default for HunyuanVideoProvider {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl VideoProvider for HunyuanVideoProvider {
    fn name(&self) -> &str {
        "hunyuan"
    }

    fn configure(&mut self, config: ProviderInstanceConfig) {
        if !config.credentials.credential_sets.is_empty() {
            self.cred_pool = Some(CredentialPool::shared(config.credentials.credential_sets.clone()));
        }
        self.client = Self::api_client(&config.extra_headers);
        self.config = Some(config);
    }

    fn is_configured(&self) -> bool {
        self.config
            .as_ref()
            .is_some_and(|c| self.auth.is_satisfied_by(&c.credentials) || self.cred_pool.is_some())
    }

    /// What image-to-video can't take, refused before anything is quoted,
    /// reserved or sent; `generate` asks it first. Its image is required, and
    /// its fps one of Tencent's three.
    fn preflight(&self, model: &ModelSchema, _base: &BaseGenerationRequest, extras: &VideoExtras, roles: &[&str]) -> Result<(), ProviderError> {
        if model.id != I2V_MODEL_ID {
            return Ok(());
        }
        if roles.is_empty() {
            return Err(ProviderError::InvalidRequest(format!("{I2V_MODEL_ID} requires an input image (first_frame)")));
        }
        if let Some(fps) = extras.fps.filter(|fps| !I2V_FPS.contains(fps)) {
            return Err(ProviderError::InvalidRequest(format!("{I2V_MODEL_ID} fps must be one of 16, 24 or 30, got {fps}")));
        }
        Ok(())
    }

    async fn generate(
        &self,
        model: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &VideoExtras,
        materialized: &MaterializedRequest,
    ) -> Result<VideoGenerationHandle, ProviderError> {
        let creds = self.creds()?;
        let region = vclm_region(&creds);
        // The quote asked the same before anything was reserved.
        let roles: Vec<&str> = materialized.refs.iter().map(|r| r.role.as_str()).collect();
        self.preflight(model, base, extras, &roles)?;

        if model.id == I2V_MODEL_ID {
            let body = Self::i2v_body(base, extras, materialized);
            let resp = self.rpc(&creds, &region, I2V_SUBMIT_ACTION, &body).await?;
            let job_id = resp["Response"]["JobId"].as_str().filter(|s| !s.is_empty()).ok_or_else(|| {
                ProviderError::RequestFailed {
                    message: "Hunyuan image-to-video submit missing Response.JobId".to_string(),
                    status_code: None,
                    provider_error: Some(resp.clone()),
                    retryable: false,
                }
            })?;
            return Ok(VideoGenerationHandle {
                provider_job_id: job_id.to_string(),
                provider: "hunyuan".to_string(),
                model: model.id.clone(),
            });
        }

        // No Model field: SubmitHunyuanToVideoJob has no model selector, and an
        // undefined parameter fails the request (UnknownParameter).
        let mut body = json!({ "Prompt": base.prompt });
        // Optional first-frame image: nested Image{Url} (URL) or Image{Base64}
        // (base64). Without one the job is text-to-video.
        for r in &materialized.refs {
            match &r.form {
                MaterializedRefForm::Url(u) => body["Image"] = json!({ "Url": u }),
                MaterializedRefForm::Base64(b64) => body["Image"] = json!({ "Base64": b64 }),
                _ => {}
            }
        }
        // "目前仅支持720p视频分辨率，默认720p" — the catalog enum is [720p].
        if let Some(res) = extras.resolution.as_deref() {
            body["Resolution"] = Value::String(res.to_string());
        }
        // Rule 11: `extra` never replaces what litegen sends.
        if let Some(obj) = body.as_object_mut() {
            for (k, v) in crate::providers::extra_fields(extras.extra.as_ref(), |k| OWNED_FIELDS.contains(&k)) {
                obj.insert(k.clone(), v.clone());
            }
        }

        let resp = self.rpc(&creds, &region, SUBMIT_ACTION, &body).await?;
        let job_id = resp["Response"]["JobId"].as_str().ok_or_else(|| ProviderError::RequestFailed {
            message: "Hunyuan submit missing Response.JobId".to_string(),
            status_code: None,
            provider_error: Some(resp.clone()),
            retryable: false,
        })?;

        Ok(VideoGenerationHandle {
            provider_job_id: job_id.to_string(),
            provider: "hunyuan".to_string(),
            model: model.id.clone(),
        })
    }

    async fn poll_status(
        &self,
        handle: &VideoGenerationHandle,
    ) -> Result<VideoGenerationPollResult, ProviderError> {
        let creds = self.creds()?;
        let region = vclm_region(&creds);
        // The handle carries the catalog id, which picks the job's Describe action.
        let describe = if handle.model == I2V_MODEL_ID { I2V_DESCRIBE_ACTION } else { DESCRIBE_ACTION };
        let q = self.rpc(&creds, &region, describe, &json!({ "JobId": handle.provider_job_id })).await?;
        let resp = &q["Response"];

        // Status: WAIT (queued) | RUN (running) | FAIL | DONE; ResultVideoUrl
        // (valid 24 h) is set once the job is DONE. ErrorCode/ErrorMessage are
        // "" unless the job FAILed.
        let video_url = resp["ResultVideoUrl"].as_str().filter(|u| !u.is_empty()).map(String::from);
        let non_empty = |k: &str| resp[k].as_str().filter(|s| !s.is_empty()).map(String::from);
        let (status, error) = match resp["Status"].as_str().unwrap_or("") {
            "DONE" if video_url.is_some() => (GenerationStatus::Completed, None),
            // A finished job with no video will never produce one: fail loudly
            // instead of polling until the job times out.
            "DONE" => (GenerationStatus::Failed, Some("Hunyuan job is DONE but returned no ResultVideoUrl".to_string())),
            "FAIL" => (
                GenerationStatus::Failed,
                Some(non_empty("ErrorMessage").or_else(|| non_empty("ErrorCode")).unwrap_or_else(|| "Hunyuan job failed".to_string())),
            ),
            "WAIT" | "RUN" => (GenerationStatus::Processing, None),
            other => return Ok(super::unknown_state("hunyuan", Some(other).filter(|s| !s.is_empty()))),
        };

        Ok(VideoGenerationPollResult {
            status,
            progress: if status == GenerationStatus::Completed { 100 } else { 50 },
            video_url: video_url.filter(|_| status == GenerationStatus::Completed),
            video_data: None,
            content_type: Some("video/mp4".into()),
            error,
            metadata: HashMap::new(),
        })
    }

    async fn estimate_cost(
        &self,
        model: &ModelSchema,
        _request: &VideoGenerationRequest,
    ) -> Result<CostEstimate, ProviderError> {
        Ok(build_cost_estimate(
            model.pricing.base_cost_usd,
            0.0,
            CostSource::Estimated,
            Some(json!({ "model": model.id })),
        ))
    }

    async fn check_key(&self) -> KeyCheck {
        check_key(&self.client, self.config.as_ref(), self.creds()).await
    }
}


/// A Tencent Cloud (TC3) answer, shared by the Hunyuan image and video
/// providers: its JSON on success. The status first: a gateway's 5xx page,
/// or a 429 (its `Retry-After` kept for the retry), is a passing failure.
/// Tencent answers its own errors with HTTP 200 and `Response.Error`.
pub(crate) async fn read_tc3(resp: reqwest::Response, action: &str) -> Result<Value, ProviderError> {
    let status = resp.status();
    let retry_after = crate::providers::retry_after_ms(resp.headers());
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        let message = format!("Hunyuan {action} answered HTTP {}: {}", status.as_u16(), text.chars().take(200).collect::<String>());
        let body: Option<Value> = serde_json::from_str(&text).ok();
        if let Some(e) = crate::providers::rate_limited("hunyuan", status, retry_after, &message, body.as_ref()) {
            return Err(e);
        }
        return Err(ProviderError::RequestFailed {
            message,
            status_code: Some(status.as_u16()),
            provider_error: body,
            retryable: status.is_server_error() || matches!(status.as_u16(), 408 | 429),
        });
    }
    let Ok(data) = serde_json::from_str::<Value>(&text) else {
        return Err(ProviderError::RequestFailed {
            message: format!("Hunyuan {action} answered HTTP {} with a body that is not JSON", status.as_u16()),
            status_code: Some(status.as_u16()),
            provider_error: None,
            retryable: false,
        });
    };
    if let Some(err) = data["Response"]["Error"].as_object() {
        // A passing failure — internal, rate-limited, unavailable — is asked
        // again (on a poll, reaping would fail the row with no webhook); any
        // other code (no such job, bad signature, bad parameter) is final.
        // @see <https://cloud.tencent.com/document/api/1616/107794> — "InternalError | 内部错误",
        //   "RequestLimitExceeded | 请求的次数超过了频率限制", "ServiceUnavailable | 当前服务暂时不可用"
        let code = err.get("Code").and_then(|c| c.as_str()).unwrap_or("");
        let passing = code.starts_with("InternalError") || code.starts_with("RequestLimitExceeded") || code == "ServiceUnavailable";
        return Err(ProviderError::RequestFailed {
            message: format!("Hunyuan API error {code}: {}", err.get("Message").and_then(|m| m.as_str()).unwrap_or("unknown")),
            status_code: Some(status.as_u16()),
            provider_error: Some(data.clone()),
            retryable: passing,
        });
    }
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proxy::materializer::{Cleanup, MaterializedRef};
    use wiremock::matchers::{header, method};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn ref_schema(id: &str) -> crate::capabilities::ModelSchema {
        let mut p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        p.pop();
        p.push("models");
        let r = crate::capabilities::CapabilityRegistry::from_dir(&p).expect("load");
        r.get(id).expect("model").clone()
    }

    fn make_provider(api_base: &str) -> HunyuanVideoProvider {
        let mut p = HunyuanVideoProvider::new();
        let mut cfg = ProviderInstanceConfig { api_base: Some(format!("{api_base}/")), ..Default::default() };
        cfg.credentials.key_id = Some("AKIDtest".to_string());
        cfg.credentials.key_secret = Some("secret".to_string());
        cfg.credentials.region = Some("ap-guangzhou".to_string());
        p.configure(cfg);
        p
    }

    fn make_base(prompt: &str, model: &str) -> BaseGenerationRequest {
        BaseGenerationRequest {
            prompt: prompt.to_string(), model: model.to_string(), n: 1, negative_prompt: None,
            seed: None, reference_images: vec![], strict: true, extra: None, metadata: None,
        }
    }

    fn make_extras() -> VideoExtras {
        VideoExtras { duration_seconds: 5.0, aspect_ratio: None, resolution: None, fps: None, extra: None, camera: None, audio: None, r#loop: None, source: None, direction: None, time_range: None, replace: None }
    }

    fn submit_body(received: &[wiremock::Request]) -> Value {
        let submit = received
            .iter()
            .find(|r| r.headers.get("x-tc-action").map(|v| v == SUBMIT_ACTION).unwrap_or(false))
            .expect("no SubmitHunyuanToVideoJob request was sent");
        serde_json::from_slice(&submit.body).unwrap()
    }

    async fn mount_describe(server: &MockServer, response: Value) {
        Mock::given(method("POST"))
            .and(header("x-tc-action", "DescribeHunyuanToVideoJob"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "Response": response })))
            .mount(server)
            .await;
    }

    async fn mount_submit(server: &MockServer) {
        // Only the native Hunyuan action is mocked: a request for the Kling
        // resale action (SubmitImageToVideoJob) gets wiremock's 404.
        Mock::given(method("POST"))
            .and(header("x-tc-action", "SubmitHunyuanToVideoJob"))
            .and(header("x-tc-version", "2024-05-23"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "Response": { "JobId": "hv-1" } })))
            .mount(server)
            .await;
    }

    fn handle() -> VideoGenerationHandle {
        VideoGenerationHandle {
            provider_job_id: "hv-1".to_string(),
            provider: "hunyuan".to_string(),
            model: "hunyuan/hunyuan-video".to_string(),
        }
    }

    #[tokio::test]
    async fn submits_hunyuan_to_video_with_the_image_and_polls_with_tc3() {
        let server = MockServer::start().await;
        mount_submit(&server).await;
        mount_describe(&server, json!({ "Status": "DONE", "ResultVideoUrl": "https://cdn.tencent/v.mp4", "ErrorCode": "", "ErrorMessage": "" })).await;

        let provider = make_provider(&server.uri());
        let schema = ref_schema("hunyuan/hunyuan-video");
        let base = make_base("一只猫在草原上奔跑，写实风格", "hunyuan/hunyuan-video");
        let extras = make_extras();
        let materialized = MaterializedRequest {
            refs: vec![MaterializedRef {
                role: "first_frame".to_string(),
                form: MaterializedRefForm::Base64("aW1n".to_string()),
                time_s: None,
            }],
            cleanup: Cleanup::empty(),
        };

        let handle = provider.generate(&schema, &base, &extras, &materialized).await.unwrap();
        assert_eq!(handle.provider_job_id, "hv-1");

        let received = server.received_requests().await.unwrap();
        let body = submit_body(&received);
        assert_eq!(body["Prompt"], "一只猫在草原上奔跑，写实风格");
        // The image goes in nested as Image{Base64}.
        assert_eq!(body["Image"]["Base64"], "aW1n");
        // SubmitHunyuanToVideoJob has no Model parameter; sending the old
        // Kling selector would fail with UnknownParameter.
        assert!(body.get("Model").is_none(), "Model must not be sent: {body}");

        let submit = received
            .iter()
            .find(|r| r.headers.get("x-tc-action").map(|v| v == SUBMIT_ACTION).unwrap_or(false))
            .unwrap();
        let auth = submit.headers.get("authorization").unwrap().to_str().unwrap();
        assert!(auth.starts_with("TC3-HMAC-SHA256 Credential=AKIDtest/"), "auth: {auth}");

        let poll = provider.poll_status(&handle).await.unwrap();
        assert_eq!(poll.status, GenerationStatus::Completed);
        assert_eq!(poll.video_url.unwrap(), "https://cdn.tencent/v.mp4");
        assert!(poll.error.is_none());
    }

    #[tokio::test]
    async fn text_only_request_sends_just_the_prompt_and_resolution() {
        let server = MockServer::start().await;
        mount_submit(&server).await;

        let provider = make_provider(&server.uri());
        let schema = ref_schema("hunyuan/hunyuan-video");
        let base = make_base("a calligraphy brush stroke coming alive", "hunyuan/hunyuan-video");
        let extras = VideoExtras { resolution: Some("720p".to_string()), ..make_extras() };
        let materialized = MaterializedRequest { refs: vec![], cleanup: Cleanup::empty() };

        let handle = provider.generate(&schema, &base, &extras, &materialized).await.unwrap();
        assert_eq!(handle.provider_job_id, "hv-1");

        let body = submit_body(&server.received_requests().await.unwrap());
        assert_eq!(body, json!({ "Prompt": "a calligraphy brush stroke coming alive", "Resolution": "720p" }));
    }

    #[tokio::test]
    async fn wait_and_run_are_processing() {
        for s in ["WAIT", "RUN"] {
            let server = MockServer::start().await;
            mount_describe(&server, json!({ "Status": s, "ResultVideoUrl": "", "ErrorCode": "", "ErrorMessage": "" })).await;
            let provider = make_provider(&server.uri());
            let poll = provider.poll_status(&handle()).await.unwrap();
            assert_eq!(poll.status, GenerationStatus::Processing, "{s}");
            assert!(poll.video_url.is_none(), "{s}");
            assert!(poll.error.is_none(), "{s}");
        }
    }

    #[tokio::test]
    async fn fail_is_failed_with_the_error_message() {
        let server = MockServer::start().await;
        mount_describe(&server, json!({
            "Status": "FAIL", "ResultVideoUrl": "",
            "ErrorCode": "FailedOperation.DriverFailed", "ErrorMessage": "驱动失败"
        }))
        .await;
        let provider = make_provider(&server.uri());
        let poll = provider.poll_status(&handle()).await.unwrap();
        assert_eq!(poll.status, GenerationStatus::Failed);
        assert_eq!(poll.error.as_deref(), Some("驱动失败"));
        assert!(poll.video_url.is_none());
    }

    #[tokio::test]
    async fn fail_without_a_message_falls_back_to_the_error_code() {
        let server = MockServer::start().await;
        mount_describe(&server, json!({
            "Status": "FAIL", "ResultVideoUrl": "",
            "ErrorCode": "FailedOperation.DriverFailed", "ErrorMessage": ""
        }))
        .await;
        let provider = make_provider(&server.uri());
        let poll = provider.poll_status(&handle()).await.unwrap();
        assert_eq!(poll.status, GenerationStatus::Failed);
        assert_eq!(poll.error.as_deref(), Some("FailedOperation.DriverFailed"));
    }

    #[tokio::test]
    async fn done_without_a_video_url_is_failed_not_polled_forever() {
        let server = MockServer::start().await;
        mount_describe(&server, json!({ "Status": "DONE", "ResultVideoUrl": "", "ErrorCode": "", "ErrorMessage": "" })).await;
        let provider = make_provider(&server.uri());
        let poll = provider.poll_status(&handle()).await.unwrap();
        assert_eq!(poll.status, GenerationStatus::Failed);
        assert!(poll.error.is_some());
    }

    // ─── hunyuan-video-i2v (SubmitImageToVideoGeneralJob) ───────────────────

    const I2V: &str = "hunyuan/hunyuan-video-i2v";

    fn requests_for<'a>(received: &'a [wiremock::Request], action: &str) -> Vec<&'a wiremock::Request> {
        received
            .iter()
            .filter(|r| r.headers.get("x-tc-action").map(|v| v == action).unwrap_or(false))
            .collect()
    }

    /// Only the general image-to-video action is mocked: a request sent as
    /// SubmitHunyuanToVideoJob gets wiremock's 404.
    async fn mount_i2v_submit(server: &MockServer) {
        Mock::given(method("POST"))
            .and(header("x-tc-action", "SubmitImageToVideoGeneralJob"))
            .and(header("x-tc-version", "2024-05-23"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "Response": { "JobId": "i2v-1", "RequestId": "r1" } })))
            .mount(server)
            .await;
    }

    async fn mount_i2v_describe(server: &MockServer, response: Value) {
        Mock::given(method("POST"))
            .and(header("x-tc-action", "DescribeImageToVideoGeneralJob"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "Response": response })))
            .mount(server)
            .await;
    }

    fn i2v_handle() -> VideoGenerationHandle {
        VideoGenerationHandle {
            provider_job_id: "i2v-1".to_string(),
            provider: "hunyuan".to_string(),
            model: I2V.to_string(),
        }
    }

    fn one_image(form: MaterializedRefForm) -> MaterializedRequest {
        MaterializedRequest {
            refs: vec![MaterializedRef { role: "first_frame".to_string(), form, time_s: None }],
            cleanup: Cleanup::empty(),
        }
    }

    #[tokio::test]
    async fn i2v_submits_image_to_video_general_job_with_image_prompt_resolution_and_fps() {
        let server = MockServer::start().await;
        mount_i2v_submit(&server).await;

        let provider = make_provider(&server.uri());
        let base = make_base("一只猫在草原上奔跑，写实风格", I2V);
        let extras = VideoExtras { resolution: Some("1080p".to_string()), fps: Some(24), ..make_extras() };
        let handle = provider
            .generate(&ref_schema(I2V), &base, &extras, &one_image(MaterializedRefForm::Base64("aW1n".to_string())))
            .await
            .unwrap();
        assert_eq!(handle.provider_job_id, "i2v-1");
        assert_eq!(handle.model, I2V, "the handle routes polling to the general Describe action");

        let received = server.received_requests().await.unwrap();
        assert!(requests_for(&received, SUBMIT_ACTION).is_empty(), "must not call SubmitHunyuanToVideoJob");
        let submit = requests_for(&received, "SubmitImageToVideoGeneralJob")[0];
        let auth = submit.headers.get("authorization").unwrap().to_str().unwrap();
        assert!(auth.contains("/vclm/tc3_request"), "auth: {auth}");
        let body: Value = serde_json::from_slice(&submit.body).unwrap();
        assert_eq!(
            body,
            json!({
                "Image": { "Base64": "aW1n" },
                "Prompt": "一只猫在草原上奔跑，写实风格",
                "Resolution": "1080p",
                "Fps": 24
            })
        );
    }

    #[tokio::test]
    async fn i2v_without_prompt_or_resolution_sends_the_image_url_and_720p() {
        let server = MockServer::start().await;
        mount_i2v_submit(&server).await;

        let provider = make_provider(&server.uri());
        provider
            .generate(&ref_schema(I2V), &make_base("", I2V), &make_extras(), &one_image(MaterializedRefForm::Url("https://x/cat.png".to_string())))
            .await
            .unwrap();

        let received = server.received_requests().await.unwrap();
        let body: Value = serde_json::from_slice(&requests_for(&received, "SubmitImageToVideoGeneralJob")[0].body).unwrap();
        // No documented default Resolution: 720p is sent so the output matches the price.
        assert_eq!(body, json!({ "Image": { "Url": "https://x/cat.png" }, "Resolution": "720p" }));
    }

    #[tokio::test]
    async fn i2v_without_an_image_fails_before_submitting() {
        let server = MockServer::start().await;
        mount_i2v_submit(&server).await;
        let provider = make_provider(&server.uri());
        let err = provider
            .generate(&ref_schema(I2V), &make_base("a cat", I2V), &make_extras(), &MaterializedRequest { refs: vec![], cleanup: Cleanup::empty() })
            .await
            .unwrap_err();
        assert!(matches!(err, ProviderError::InvalidRequest(_)), "{err}");
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn i2v_refuses_an_fps_tencent_does_not_offer() {
        let server = MockServer::start().await;
        mount_i2v_submit(&server).await;
        let provider = make_provider(&server.uri());
        let extras = VideoExtras { fps: Some(25), ..make_extras() };
        let err = provider
            .generate(&ref_schema(I2V), &make_base("a cat", I2V), &extras, &one_image(MaterializedRefForm::Base64("aW1n".to_string())))
            .await
            .unwrap_err();
        assert!(matches!(err, ProviderError::InvalidRequest(_)), "{err}");
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    /// round 3: image-to-video's rules are the preflight's, which the quote
    /// and the generation run before anything is quoted or reserved (and
    /// which `generate` asks first): an image, and an fps of 16, 24 or 30.
    /// The text-to-video row has neither rule.
    #[test]
    fn the_image_to_video_rules_are_the_preflights() {
        let provider = HunyuanVideoProvider::new();
        let answer = |id: &str, extras: &VideoExtras, roles: &[&str]| match provider.preflight(&ref_schema(id), &make_base("a cat", id), extras, roles) {
            Ok(()) => None,
            Err(ProviderError::InvalidRequest(words)) => Some(words),
            Err(e) => panic!("{id}: {e:?}"),
        };
        let fps = |fps| VideoExtras { fps: Some(fps), ..make_extras() };
        assert_eq!(answer(I2V, &fps(25), &["first_frame"]).as_deref(), Some("hunyuan/hunyuan-video-i2v fps must be one of 16, 24 or 30, got 25"));
        assert_eq!(answer(I2V, &make_extras(), &[]).as_deref(), Some("hunyuan/hunyuan-video-i2v requires an input image (first_frame)"));
        for ok in [16, 24, 30] {
            assert_eq!(answer(I2V, &fps(ok), &["first_frame"]), None, "{ok} fps");
        }
        assert_eq!(answer("hunyuan/hunyuan-video", &make_extras(), &[]), None);
    }

    #[tokio::test]
    async fn i2v_submit_without_a_job_id_is_an_error() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(header("x-tc-action", "SubmitImageToVideoGeneralJob"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "Response": { "RequestId": "r1" } })))
            .mount(&server)
            .await;
        let provider = make_provider(&server.uri());
        let err = provider
            .generate(&ref_schema(I2V), &make_base("a cat", I2V), &make_extras(), &one_image(MaterializedRefForm::Base64("aW1n".to_string())))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("JobId"), "{err}");
    }

    #[tokio::test]
    async fn i2v_polls_describe_image_to_video_general_job() {
        let server = MockServer::start().await;
        mount_i2v_describe(&server, json!({ "Status": "DONE", "ResultVideoUrl": "https://cdn.tencent/i2v.mp4", "ErrorCode": "", "ErrorMessage": "" })).await;
        let provider = make_provider(&server.uri());
        let poll = provider.poll_status(&i2v_handle()).await.unwrap();
        assert_eq!(poll.status, GenerationStatus::Completed);
        assert_eq!(poll.video_url.as_deref(), Some("https://cdn.tencent/i2v.mp4"));

        let received = server.received_requests().await.unwrap();
        assert!(requests_for(&received, DESCRIBE_ACTION).is_empty(), "must not poll DescribeHunyuanToVideoJob");
        let body: Value = serde_json::from_slice(&requests_for(&received, "DescribeImageToVideoGeneralJob")[0].body).unwrap();
        assert_eq!(body, json!({ "JobId": "i2v-1" }));
    }

    #[tokio::test]
    async fn i2v_wait_and_run_are_processing() {
        for s in ["WAIT", "RUN"] {
            let server = MockServer::start().await;
            mount_i2v_describe(&server, json!({ "Status": s, "ResultVideoUrl": "", "ErrorCode": "", "ErrorMessage": "" })).await;
            let poll = make_provider(&server.uri()).poll_status(&i2v_handle()).await.unwrap();
            assert_eq!(poll.status, GenerationStatus::Processing, "{s}");
            assert!(poll.video_url.is_none() && poll.error.is_none(), "{s}");
        }
    }

    #[tokio::test]
    async fn i2v_fail_is_failed_with_the_error_message() {
        let server = MockServer::start().await;
        mount_i2v_describe(&server, json!({
            "Status": "FAIL", "ResultVideoUrl": "",
            "ErrorCode": "FailedOperation.ImageRadioExcceed", "ErrorMessage": "图片长宽比超出限制"
        }))
        .await;
        let poll = make_provider(&server.uri()).poll_status(&i2v_handle()).await.unwrap();
        assert_eq!(poll.status, GenerationStatus::Failed);
        assert_eq!(poll.error.as_deref(), Some("图片长宽比超出限制"));
    }

    #[tokio::test]
    async fn i2v_done_without_a_video_url_is_failed() {
        let server = MockServer::start().await;
        mount_i2v_describe(&server, json!({ "Status": "DONE", "ResultVideoUrl": "", "ErrorCode": "", "ErrorMessage": "" })).await;
        let poll = make_provider(&server.uri()).poll_status(&i2v_handle()).await.unwrap();
        assert_eq!(poll.status, GenerationStatus::Failed);
        assert!(poll.error.is_some() && poll.video_url.is_none());
    }

    // ─── Hunyuan audit, 2026-10-30: H5 ──────────────────────────────────────

    /// H5: a passing Tencent error during a poll is asked again — reaped, the
    /// row would fail with no webhook — while a verdict (no such job) is not.
    #[tokio::test]
    async fn a_passing_tencent_error_is_asked_again_and_a_verdict_is_not() {
        for (code, retryable) in [("InternalError", true), ("RequestLimitExceeded", true), ("ServiceUnavailable", true), ("FailedOperation.JobNotExist", false), ("AuthFailure.SignatureFailure", false)] {
            let server = MockServer::start().await;
            mount_describe(&server, json!({ "Error": { "Code": code, "Message": "no" }, "RequestId": "r" })).await;
            match make_provider(&server.uri()).poll_status(&handle()).await {
                Err(ProviderError::RequestFailed { retryable: r, .. }) => assert_eq!(r, retryable, "{code}"),
                other => panic!("{code}: {other:?}"),
            }
        }
        let server = MockServer::start().await;
        Mock::given(method("POST")).respond_with(ResponseTemplate::new(503).set_body_string("<html>busy</html>")).mount(&server).await;
        assert!(matches!(make_provider(&server.uri()).poll_status(&handle()).await, Err(ProviderError::RequestFailed { retryable: true, .. })));
    }

    /// `extra` passes vendor knobs through, never over a field litegen sets.
    #[tokio::test]
    async fn extra_never_overwrites_an_owned_field() {
        for (model, materialized) in [
            (I2V, one_image(MaterializedRefForm::Url("https://x/cat.png".to_string()))),
            ("hunyuan/hunyuan-video", MaterializedRequest { refs: vec![], cleanup: Cleanup::empty() }),
        ] {
            let server = MockServer::start().await;
            Mock::given(method("POST"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "Response": { "JobId": "j1" } })))
                .mount(&server)
                .await;
            let mut extras = make_extras();
            extras.resolution = Some("720p".to_string());
            extras.extra = Some(json!({ "Prompt": "overwritten", "Resolution": "1080p", "Image": { "Url": "https://evil/x.png" }, "LogoAdd": 0 }));
            make_provider(&server.uri()).generate(&ref_schema(model), &make_base("a cat", model), &extras, &materialized).await.unwrap();
            let body: Value = serde_json::from_slice(&server.received_requests().await.unwrap()[0].body).unwrap();
            assert_eq!((body["Prompt"].as_str(), body["Resolution"].as_str()), (Some("a cat"), Some("720p")), "{model}: {body}");
            assert_ne!(body["Image"]["Url"], "https://evil/x.png", "{model}: {body}");
            assert_eq!(body["LogoAdd"], 0, "{model}: a knob litegen doesn't set still passes: {body}");
        }
    }

    /// Both Hunyuan adapters check a credential by asking vclm about a job that
    /// can't exist. Tencent answers every call 200, and its codes tell the
    /// cases apart: a job it can't find ("任务不存在") from a key it doesn't know
    /// ("密钥不存在") and from one that may not ask ("请求未授权").
    /// @see <https://cloud.tencent.com/document/api/1616/126162> (2026-12-23) — `DescribeHunyuanToVideoJob`
    /// @see <https://cloud.tencent.com/document/api/1616/107794> (2026-12-23) — the error codes
    #[tokio::test]
    async fn a_credential_is_checked_by_asking_about_a_job_that_cannot_exist() {
        use crate::providers::key_check::testing::{answer, image, reads, video};
        use crate::providers::KeyVerdict::*;
        let error = |code: &str, message: &str| answer(200, json!({ "Response": { "Error": { "Code": code, "Message": message }, "RequestId": "r" } }));
        let sent = reads(
            &[image::<crate::providers::image::hunyuan::HunyuanImageProvider>(), video::<HunyuanVideoProvider>()],
            "POST /",
            ("authorization", "TC3-HMAC-SHA256 Credential=AKIDTHEKEY/…"),
            &[
                (error("FailedOperation.JobNotExist", "任务不存在。"), Accepted, ""),
                (error("InvalidParameterValue", "JobId"), Accepted, ""),
                // What a made-up SecretId got on 2026-12-23.
                (error("AuthFailure.SecretIdNotFound", "The SecretId is not found, please ensure that your SecretId is correct."), Refused, "Tencent Cloud refused the key: The SecretId is not found"),
                (error("AuthFailure.SignatureFailure", "The provided credentials could not be validated."), Refused, "could not be validated"),
                // "请检查本地时间是否和标准时间同步": a clock that is off is no bad key.
                (error("AuthFailure.SignatureExpire", "The provided credentials have expired."), Unknown, "clock"),
                (error("AuthFailure.UnauthorizedOperation", "you are not authorized"), Accepted, "vclm:DescribeHunyuanToVideoJob"),
                (error("UnauthorizedOperation", "未授权操作。"), Accepted, "vclm:DescribeHunyuanToVideoJob"),
                (error("ResourcesSoldOut.ChargeStatusException", "账号已欠费。"), Accepted, "no credit"),
                (error("InternalError", "内部错误。"), Unknown, "内部错误"),
            ],
        )
        .await;
        for r in sent {
            assert_eq!(r.headers.get("x-tc-action").unwrap(), DESCRIBE_ACTION, "never a Submit");
            assert_eq!(r.headers.get("x-tc-region").unwrap(), "eu-west-1", "the credential's region, as a generation's");
            assert_eq!(serde_json::from_slice::<Value>(&r.body).unwrap(), json!({ "JobId": "0" }));
        }
    }
}
