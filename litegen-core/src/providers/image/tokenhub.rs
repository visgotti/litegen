use async_trait::async_trait;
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

/// Tencent TokenHub's production API base. Every TokenHub endpoint litegen
/// calls is under it: `/wand/hunyuan-image/…`, `/wand/hunyuan-video/…`,
/// `/api/3d/…`.
///
/// @see <https://cloud.tencent.com/document/product/1823/135745>
///   Verbatim: "接口： POST https://tokenhub.tencentmaas.com/v1/wand/hunyuan-image/v35-generation"
pub(crate) const TOKENHUB_API_BASE: &str = "https://tokenhub.tencentmaas.com/v1";

/// TokenHub's free question about a key: the models it serves.
/// @see <https://cloud.tencent.com/document/product/1823/130078> (2026-12-23) — `GET /v1/models`, Verbatim: "未携带认证信息或
///   API KEY 无效时，接口将返回 HTTP 401 错误", which a made-up key got, code 401002 (2026-12-23)
/// @see <https://cloud.tencent.com/document/product/1823/131595> (2026-12-23) — a 402 is an account that can't pay (403004
///   "in arrears"), a 403 one that is blocked or an address off the key's allowlist
pub(crate) const KEY_QUESTION: Question = Question::get("TokenHub", "/models", |_| None);

/// The endpoint and wire `model` of a TokenHub image row; `None` for any id
/// the catalog does not carry (never a default model: a typo would bill as
/// another model).
///
/// @see <https://cloud.tencent.com/document/product/1823/135745> — Hy-Image-3.5-preview (2026-11-09)
///   Verbatim: "接口： POST https://tokenhub.tencentmaas.com/v1/wand/hunyuan-image/v35-generation"
///   Verbatim: "model | 是 | string | 模型 ID。取值：hy-image-v3.5-preview"
/// @see <https://cloud.tencent.com/document/product/1823/130055> — "0.15 元/张" (1K, 2K), "0.2 元/张" (4K) (2026-11-09)
fn route(model_id: &str) -> Option<(&'static str, &'static str, Shape)> {
    match model_id {
        "tokenhub/hy-image-v3.5-preview" => Some(("/wand/hunyuan-image/v35-generation", "hy-image-v3.5-preview", Shape::HyImagePreview)),
        // The release: "接口：POST https://tokenhub.tencentmaas.com/v1/wand/hunyuan-image/generation",
        // "model … 取值：hy-image-v3.5".
        // @see <https://cloud.tencent.com/document/product/1823/135745> (2026-12-23)
        "tokenhub/hy-image-v3.5" => Some(("/wand/hunyuan-image/generation", "hy-image-v3.5", Shape::HyImage35)),
        // Seedream resold: "POST https://tokenhub.tencentmaas.com/v1/wand/si-image/generation",
        // "model … 取值： seedream-image-v5.5 seedream-image-v5.0-pro seedream-image-v5.0-lite
        // seedream-image-v5.0-flash".
        // @see <https://cloud.tencent.com/document/product/1823/136609> (2026-12-23)
        "tokenhub/seedream-image-v5.5" => Some(("/wand/si-image/generation", "seedream-image-v5.5", Shape::Seedream)),
        "tokenhub/seedream-image-v5.0-pro" => Some(("/wand/si-image/generation", "seedream-image-v5.0-pro", Shape::Seedream)),
        "tokenhub/seedream-image-v5.0-flash" => Some(("/wand/si-image/generation", "seedream-image-v5.0-flash", Shape::Seedream)),
        // Kling resold: "POST https://tokenhub.tencentmaas.com/v1/wand/kling-image/generation",
        // "model … 取值：kling-image-v3" / "kling-image-o1、kling-image-v3-omni".
        // @see <https://cloud.tencent.com/document/product/1823/138803> (2026-11-09)
        "tokenhub/kling-image-v3" => Some(("/wand/kling-image", "kling-image-v3", Shape::KlingImage)),
        "tokenhub/kling-image-o1" => Some(("/wand/kling-image", "kling-image-o1", Shape::KlingImage)),
        "tokenhub/kling-image-v3-omni" => Some(("/wand/kling-image", "kling-image-v3-omni", Shape::KlingImage)),
        // Kling 4.0: "POST …/v1/wand/kling-image/image-generation" and "…/long-image-generation", polled
        // where the others are ("共用同一个查询接口").
        // @see <https://cloud.tencent.com/document/product/1823/138803> (2026-12-23)
        "tokenhub/kling-image-v4" => Some(("/wand/kling-image", "kling-image-v4", Shape::KlingImage4)),
        "tokenhub/kling-image-v4-long" => Some(("/wand/kling-image", "kling-image-v4-long", Shape::KlingImage4)),
        // MiniMax resold: "POST https://tokenhub.tencentmaas.com/v1/wand/minimax-image/generation", with
        // images "…/minimax-image/edits"; "取值 minimax-image-h3 或 minimax-image-h3-highspeed".
        // @see <https://cloud.tencent.com/document/product/1823/140911> (2026-12-23)
        "tokenhub/minimax-image-h3" => Some(("/wand/minimax-image", "minimax-image-h3", Shape::MiniMaxImage)),
        "tokenhub/minimax-image-h3-highspeed" => Some(("/wand/minimax-image", "minimax-image-h3-highspeed", Shape::MiniMaxImage)),
        // HiDream resold: "POST https://tokenhub.tencentmaas.com/v1/wand/hidream-image/images/generations"
        // ("取值：hidream-image-o1-1.5") and "…/images/edits" ("取值：hidream-image-o1-1.5-edit").
        // @see <https://cloud.tencent.com/document/product/1823/140689> (2026-12-23)
        "tokenhub/hidream-image-o1-1.5" => Some(("/wand/hidream-image/images/generations", "hidream-image-o1-1.5", Shape::HiDream)),
        "tokenhub/hidream-image-o1-1.5-edit" => Some(("/wand/hidream-image/images/edits", "hidream-image-o1-1.5-edit", Shape::HiDream)),
        // Vidu resold: "POST https://tokenhub.tencentmaas.com/v1/wand/vidu-image/generation", "取值：vidu-image-q2".
        // @see <https://cloud.tencent.com/document/product/1823/135746> (2026-11-09)
        "tokenhub/vidu-image-q2" => Some(("/wand/vidu-image", "vidu-image-q2", Shape::ViduImage)),
        _ => None,
    }
}

/// The vendor's spelling of a litegen tier on an asynchronous route: Kling's
/// "1k（1K 标清）、2k（2K 高清）、4k（4K 超高清）" ("4K 仅 kling-image-v3-omni 支持"), Kling
/// 4.0's "2k（默认）、4k、8k" and its long images' "1k（默认）、2k" (each row says
/// which it offers), Vidu's "1080p / 2K / 4K" (litegen's 1K is its lowest,
/// 1080p).
/// @see <https://cloud.tencent.com/document/product/1823/138803> (2026-12-23)
/// @see <https://cloud.tencent.com/document/product/1823/135746> (2026-11-09)
fn async_tier(model_id: &str, tier: &str) -> Option<&'static str> {
    match (model_id, tier) {
        ("tokenhub/kling-image-v3" | "tokenhub/kling-image-o1" | "tokenhub/kling-image-v3-omni", "1K") => Some("1k"),
        ("tokenhub/kling-image-v3" | "tokenhub/kling-image-o1" | "tokenhub/kling-image-v3-omni", "2K") => Some("2k"),
        ("tokenhub/kling-image-v3-omni", "4K") => Some("4k"),
        ("tokenhub/kling-image-v4", "2K") => Some("2k"),
        ("tokenhub/kling-image-v4", "4K") => Some("4k"),
        ("tokenhub/kling-image-v4-long", "1K") => Some("1k"),
        ("tokenhub/vidu-image-q2", "1K") => Some("1080p"),
        ("tokenhub/vidu-image-q2", "2K") => Some("2K"),
        ("tokenhub/vidu-image-q2", "4K") => Some("4K"),
        _ => None,
    }
}

/// The ratio a Kling omni text-to-image request goes with when the caller
/// names none. TokenHub's own default is refused there: "默认值 auto。注：文生图
/// 场景（未传 image_list）不支持 auto". 16:9 is the default the same guide gives
/// kling-image-v3 ("默认值 16:9"). A request with images still sends no ratio,
/// so `auto` follows them. Not a row default: the dashboard fills a row's
/// default in on every request, images or not.
/// @see <https://cloud.tencent.com/document/product/1823/138803> (2026-11-09)
const KLING_OMNI_TEXT_TO_IMAGE_RATIO: &str = "16:9";

/// How a TokenHub image API is spoken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    /// Hy-Image-3.5-preview: OpenAI Chat-style `messages`; the image at
    /// `choices[0].delta.image.url`.
    HyImagePreview,
    /// Hy-Image-3.5: the same, with a `task_type` and a `generation_mode`.
    HyImage35,
    /// Seedream resold: Ark's image body (`images`, `size` tier or WxH,
    /// `response_format`); the image at `data[0].b64_json` (or `url`).
    Seedream,
    /// Kling's image API resold: submit, then poll `task_status`
    /// (`video::kling::read_kling` envelope); the image at
    /// `task_result.images[0].url`.
    KlingImage,
    /// Kling Image 4.0 and its long images: `contents` and `settings`; submit
    /// (`data.id`), then poll `data[0].status`, the image at `outputs[0].url`.
    KlingImage4,
    /// Vidu's image API resold: submit, then poll `state`; the image at
    /// `creations[0].url`.
    ViduImage,
    /// MiniMax H3-Image resold, OpenAI Images-style: an `area` tier or a
    /// `size`; the image at `data[0].url`.
    MiniMaxImage,
    /// HiDream-O1 resold, OpenAI Images-style: one of seven sizes; the image
    /// at `data[0].url`.
    HiDream,
}

impl Shape {
    /// Whether the API takes a job and is polled for it.
    fn polls(self) -> bool {
        matches!(self, Shape::KlingImage | Shape::KlingImage4 | Shape::ViduImage)
    }
}

/// `generate_max_pixels` for a litegen tier: "支持 3 个枚举档位：1048576（1K，1024×1024）、
/// 2359296（1.5K，默认）、4194304（2K）" (Hy-Image-3.5-preview). 4K is reached only
/// with an exact `size` ("generate_max_pixels 最高档位为 2K（4194304），要出 4K 必须走
/// size 参数").
/// @see <https://cloud.tencent.com/document/product/1823/135745> (2026-11-09)
fn generate_max_pixels(tier: &str) -> Option<u64> {
    match tier {
        "1K" => Some(1_048_576),
        "1.5K" => Some(2_359_296),
        "2K" => Some(4_194_304),
        _ => None,
    }
}

/// The tier sent beside a ratio-shaped size when no `resolution` is asked
/// for: the vendor's own default.
const DEFAULT_TIER: &str = "1.5K";

/// A `size` of exactly `ratio` ("W:H"), about 1 MP, with both sides in the
/// vendor's [256, 8192] ("宽、高均为正整数，取值范围 [256, 8192]") and at most
/// 16,777,216 px. Sent beside `generate_max_pixels`, it says only the shape:
/// "size + generate_max_pixels：最终宽高由内部逻辑综合计算，尽量贴近 size 的宽高比例与
/// generate_max_pixels 的面积档位".
/// @see <https://cloud.tencent.com/document/product/1823/135745> (2026-11-09)
fn ratio_size(ratio: &str) -> Option<String> {
    let (w, h) = ratio.split_once(':')?;
    let (w, h) = (w.trim().parse::<u64>().ok()?, h.trim().parse::<u64>().ok()?);
    if w == 0 || h == 0 {
        return None;
    }
    let k = ((1_048_576.0 / (w * h) as f64).sqrt().round() as u64).max(1);
    let (sw, sh) = (w * k, h * k);
    let side = 256..=8192;
    (side.contains(&sw) && side.contains(&sh) && sw * sh <= 16_777_216).then(|| format!("{sw}x{sh}"))
}

/// Hy-Image-3.5's area for a litegen tier: "档位为 2359296（1K）、4194304（2K，默认）".
/// @see <https://cloud.tencent.com/document/product/1823/135745> (2026-12-23)
fn hy_image_area(tier: &str) -> Option<u64> {
    match tier {
        "1K" => Some(2_359_296),
        "2K" => Some(4_194_304),
        _ => None,
    }
}

/// The largest size of `ratio` ("W:H") within `area`, both sides multiples of
/// 16 ("建议直接传 16 的倍数；非对齐值就近取 16 的倍数") and within "256～8192 像素":
/// Hy-Image-3.5 has no ratio field, and "传入 size 时强制按指定尺寸出图".
/// @see <https://cloud.tencent.com/document/product/1823/135745> (2026-12-23)
fn size_within(ratio: &str, area: u64) -> Option<String> {
    let (w, h) = ratio.split_once(':')?;
    let (w, h) = (w.trim().parse::<u64>().ok()?, h.trim().parse::<u64>().ok()?);
    let (long, short) = (w.max(h), w.min(h));
    if short == 0 {
        return None;
    }
    let mut s = ((area as f64 * short as f64 / long as f64).sqrt() / 16.0).ceil() as u64 * 16;
    while s >= 256 {
        let l = s * long / short / 16 * 16;
        if l <= 8192 && s * l <= area {
            return Some(if w >= h { format!("{l}x{s}") } else { format!("{s}x{l}") });
        }
        s -= 16;
    }
    None
}

/// HiDream-O1's size for a ratio: "支持 7 档：2048x2048（1:1）、2304x1728（4:3）、
/// 1728x2304（3:4）、2560x1440（16:9）、1440x2560（9:16）、2496x1664（3:2）、1664x2496（2:3）".
/// @see <https://cloud.tencent.com/document/product/1823/140689> (2026-12-23)
fn hidream_size(ratio: &str) -> Option<&'static str> {
    match ratio {
        "1:1" => Some("2048x2048"),
        "4:3" => Some("2304x1728"),
        "3:4" => Some("1728x2304"),
        "16:9" => Some("2560x1440"),
        "9:16" => Some("1440x2560"),
        "3:2" => Some("2496x1664"),
        "2:3" => Some("1664x2496"),
        _ => None,
    }
}

/// The most characters of a prompt beside eight images or more on Kling Image
/// 4.0: "8–10 reference images and elements in total: … non-English-only
/// prompts must not exceed 4,200 characters" (the row's 21,000 holds below).
/// @see <https://kling.ai/document-api/api/image/4-0/image-generation/create-image-generation.md> (2026-12-23)
const KLING_4_PROMPT_BESIDE_EIGHT_IMAGES: usize = 4_200;

/// An image as a `data:` URI ("格式要求：data:image/<图片格式>;base64,<Base64 编码>": the
/// bytes' own type), or the link it came as.
fn image_uri(form: &MaterializedRefForm) -> Option<String> {
    match form {
        MaterializedRefForm::Base64(b64) => Some(crate::proxy::materializer::base64_data_uri(b64, Some("image/png"))),
        MaterializedRefForm::Url(u) => Some(u.clone()),
        MaterializedRefForm::MultipartField { .. } => None,
    }
}

/// An image as raw base64 ("Base64 方式无须添加 data:image/png;base64, 前缀，直接传 Base64
/// 字符串本身"), or the link it came as.
fn image_base64(form: &MaterializedRefForm) -> Option<String> {
    match form {
        MaterializedRefForm::Base64(b64) => Some(b64.clone()),
        MaterializedRefForm::Url(u) => Some(u.clone()),
        MaterializedRefForm::MultipartField { .. } => None,
    }
}

/// The vendor's reason from a failure frame or an error answer:
/// `{error: {type, code, message}}` ("仅失败终态帧才带，OpenAI 风格 {type, code,
/// message, request_id}"), or the video and 3D APIs' `{error: {code, message}}`
/// ("统一错误信封").
pub(crate) fn vendor_reason(body: &Value) -> Option<String> {
    let e = body.get("error").filter(|e| e.is_object())?;
    let code = e["code"].as_str().map(str::to_string).or_else(|| e["code"].as_i64().map(|c| c.to_string()));
    match (code, e["message"].as_str()) {
        (Some(c), Some(m)) => Some(format!("{c}: {m}")),
        (Some(c), None) => Some(c),
        (None, Some(m)) => Some(m.to_string()),
        (None, None) => None,
    }
}

/// Tencent TokenHub image models: Hunyuan's new home ("腾讯混元大模型相关功能将逐步
/// 迁移至 TokenHub。迁移后，原平台将不再新增模型能力，并停止支持新购模型服务"; the old
/// Tencent Cloud API stays as the `hunyuan` provider for its existing buyers).
///
/// Hy-Image, Seedream, MiniMax and HiDream are synchronous: one POST answers
/// with the image or its URL (a signed COS link), which is downloaded without
/// credentials. Kling and Vidu take a job and are polled for it.
///
/// @see <https://cloud.tencent.com/document/product/1823/135745> — auth, endpoint, fields (2026-12-23)
///   Verbatim: "下文所有示例中的 YOUR_API_KEY 均需替换为您自己的 API Key，鉴权方式为请求头 Authorization: Bearer YOUR_API_KEY。"
///   Verbatim: "三个模型均为同步调用：一次请求直接返回生成结果，无需提交任务与轮询。"
///   Verbatim: "choices[0].delta.image.url 即为本次生图的最终交付 URL，客户端应优先读取此字段。"
///   Verbatim: "HTTP 状态码 400 请求格式有误 … 401 鉴权不通过 … 422 输入、输出审核不通过（内容安全拦截）… 429 请求并发数超过限额 … 500 内部错误"
/// @see <https://cloud.tencent.com/document/product/1729/105925> — the migration notice (2026-11-09)
pub struct TokenHubImageProvider {
    config: Option<ProviderInstanceConfig>,
    key_pool: Option<ApiKeyPool>,
    auth: AuthSpec,
    client: Client,
    asset_client: Client,
    pub(crate) public_assets_only: bool,
}

impl TokenHubImageProvider {
    /// HiDream's one call "通常为 30~120 秒，请将客户端超时时间设置为不低于 300 秒"; the gateway's
    /// own `vendor_timeout_seconds` ends a slow one sooner.
    /// @see <https://cloud.tencent.com/document/product/1823/140689> (2026-12-23)
    fn api_client(extra_headers: &HashMap<String, String>) -> Client {
        crate::providers::api_client(std::time::Duration::from_secs(300), extra_headers)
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
        self.config.as_ref().and_then(|c| c.api_base.as_deref()).unwrap_or(TOKENHUB_API_BASE)
    }

    fn creds(&self) -> Result<ProviderCredentials, ProviderError> {
        let base = self
            .config
            .as_ref()
            .map(|c| c.credentials.clone())
            .ok_or_else(|| ProviderError::NotConfigured("tokenhub".into()))?;
        if let Some(pool) = &self.key_pool {
            return Ok(base.with_api_key(pool.next().to_string()));
        }
        Ok(base)
    }
}

impl TokenHubImageProvider {
    /// POST `body` to an endpoint. A call that timed out may still run, and
    /// bill: only a connection that never opened is sent again.
    async fn post(&self, path: &str, body: &Value) -> Result<reqwest::Response, ProviderError> {
        let url = format!("{}{path}", self.api_base());
        let builder = crate::providers::auth::apply(&self.auth, &self.creds()?, self.client.post(&url).header("Content-Type", "application/json").json(body))?;
        crate::providers::inject_trace_headers(builder).send().await.map_err(|e| ProviderError::RequestFailed {
            message: format!("TokenHub request failed: {e}"),
            status_code: e.status().map(|s| s.as_u16()),
            provider_error: None,
            retryable: e.is_connect(),
        })
    }

    /// [`Self::post`], and the JSON of a synchronous answer.
    async fn ask(&self, path: &str, body: &Value) -> Result<Value, ProviderError> {
        crate::providers::read_vendor_json(self.post(path, body).await?, "TokenHub").await
    }

    /// The image a synchronous answer names: inline, or at a link downloaded
    /// without credentials. An answer with neither is the vendor's verdict,
    /// or names nothing `at` the place it should.
    async fn image_of(&self, native: &str, answer: Value, b64: Option<String>, link: Option<String>, at: &str) -> Result<GenerationOutput, ProviderError> {
        let final_error = |message: String, answer: Option<Value>| ProviderError::RequestFailed { message, status_code: None, provider_error: answer, retryable: false };
        let bytes = match (b64, link.filter(|u| !u.is_empty())) {
            (Some(b64), _) => {
                use base64::Engine;
                base64::engine::general_purpose::STANDARD.decode(b64).map_err(|e| final_error(format!("TokenHub {native}: undecodable b64_json: {e}"), None))?
            }
            (None, Some(url)) => super::fetch_result(&self.asset_client, &url, self.public_assets_only, "tokenhub image").await?,
            (None, None) => {
                let why = vendor_reason(&answer).unwrap_or_else(|| format!("the answer names no image ({at})"));
                return Err(final_error(format!("TokenHub {native}: {why}"), Some(answer)));
            }
        };
        let mut metadata = HashMap::from([("model".to_string(), json!(native))]);
        if let Some(tokens) = answer["tokenhub_usage"]["total_tokens"].as_u64() {
            metadata.insert("tokenhub_tokens".to_string(), json!(tokens));
        }
        if let Some(revised) = answer["data"][0]["revised_prompt"].as_str() {
            metadata.insert("revised_prompt".to_string(), json!(revised));
        }
        // The bytes say what they are; else the answer's output_format, else
        // each API's own default (Seedream's jpeg, Hy-Image's png).
        let content_type = crate::util::content::image_content_type(&bytes).unwrap_or(match answer["data"][0]["output_format"].as_str() {
            Some("png") => "image/png",
            _ if answer["data"].is_array() => "image/jpeg",
            _ => "image/png",
        });
        Ok(GenerationOutput { data: bytes, content_type: content_type.to_string(), metadata, more: Vec::new() })
    }

    /// An OpenAI Images-style answer: `data[0]`, its `b64_json` or its `url`.
    async fn data_image(&self, native: &str, answer: Value) -> Result<GenerationOutput, ProviderError> {
        let text = |field: &str| answer["data"][0][field].as_str().map(str::to_string);
        let (b64, link) = (text("b64_json"), text("url"));
        self.image_of(native, answer, b64, link, "data[0]").await
    }

    /// Hy-Image's answer: "choices[0].delta.image.url 即为本次生图的最终交付 URL，客户端应优先读取
    /// 此字段。"; "仅在内容安全拦截 / 业务错误时会为 error 等非空值".
    async fn chat_image(&self, native: &str, answer: Value) -> Result<GenerationOutput, ProviderError> {
        let link = answer["choices"][0]["delta"]["image"]["url"].as_str().map(str::to_string);
        self.image_of(native, answer, None, link, "choices[0].delta.image.url").await
    }
}

/// A body holding only the vendor's own fields from `extra`, none of them
/// `owned`: what litegen sets is written after, so `extra` can't replace it
/// (rule 11).
fn body_with_extra(extras: &ImageExtras, owned: &[&str]) -> Value {
    Value::Object(crate::providers::extra_fields(extras.extra.as_ref(), |k| owned.contains(&k)).map(|(k, v)| (k.clone(), v.clone())).collect())
}

/// Seedream resold on TokenHub, synchronous, in Ark's image shape.
///
/// @see <https://cloud.tencent.com/document/product/1823/136609> (2026-12-23)
///   Verbatim: "size … 方式 1（推荐）：指定分辨率档位 … 可选值：1K、1.5K、2K 方式 2：指定宽高像素值（宽 x 高）"; "不可混用"
///   Verbatim: "response_format … url：返回图片下载链接 … b64_json：以 Base64 编码字符串的 JSON 格式返回图像数据。"
fn seedream_body(native: &str, base: &BaseGenerationRequest, extras: &ImageExtras, materialized: &MaterializedRequest) -> Value {
    let mut body = body_with_extra(
        extras,
        &["model", "prompt", "images", "size", "response_format", "output_format", "background", "sequential_image_generation", "layer_decomposition"],
    );
    body["model"] = json!(native);
    body["prompt"] = json!(base.prompt);
    // Inline, so nothing is fetched server-side.
    body["response_format"] = json!("b64_json");
    if let Some(size) = extras.size.as_deref().or(extras.resolution.as_deref()) {
        body["size"] = json!(size);
    }
    if let Some(format) = extras.output_format.as_deref() {
        body["output_format"] = json!(format);
    }
    if let Some(bg) = extras.background.as_deref() {
        body["background"] = json!(bg);
    }
    let images: Vec<String> = materialized.refs.iter().filter_map(|r| image_uri(&r.form)).collect();
    if !images.is_empty() {
        body["images"] = json!(images);
    }
    body
}

/// One user message: the prompt, then each image as an image_url part ("type |
/// 是 | string | 内容类型，text 或 image_url"; "image_url … 结构为 {"url": "..."}").
fn message_parts(prompt: &str, materialized: &MaterializedRequest) -> Vec<Value> {
    let images = materialized.refs.iter().filter_map(|r| image_uri(&r.form));
    std::iter::once(json!({ "type": "text", "text": prompt })).chain(images.map(|url| json!({ "type": "image_url", "image_url": { "url": url } }))).collect()
}

/// Hy-Image-3.5-preview's body. A size beside `generate_max_pixels` says only
/// the shape ([`ratio_size`]); an exact one goes alone.
/// @see <https://cloud.tencent.com/document/product/1823/135745> (2026-12-23)
fn hy_image_preview_body(native: &str, base: &BaseGenerationRequest, extras: &ImageExtras, materialized: &MaterializedRequest) -> Value {
    let max_pixels = extras.resolution.as_deref().and_then(generate_max_pixels);
    let mut body = body_with_extra(extras, &["model", "messages", "size", "seed", "generate_max_pixels"]);
    body["model"] = json!(native);
    body["messages"] = json!([{ "role": "user", "content": message_parts(&base.prompt, materialized) }]);
    match (extras.size.as_deref(), extras.aspect_ratio.as_deref()) {
        // "传入具体值时强制按指定尺寸出图": an exact size.
        (Some(size), _) => body["size"] = json!(size),
        (None, Some(ratio)) => {
            // A ratio with no size was refused by the preflight.
            if let Some(size) = ratio_size(ratio) {
                body["size"] = json!(size);
            }
            body["generate_max_pixels"] = json!(max_pixels.or_else(|| generate_max_pixels(DEFAULT_TIER)));
        }
        (None, None) => {
            if let Some(px) = max_pixels {
                body["generate_max_pixels"] = json!(px);
            }
        }
    }
    // "生成种子，int64 类型，范围 [0, 2^63-1]"; the row starts it at 1 (0 is random).
    if let Some(seed) = base.seed {
        body["seed"] = json!(seed);
    }
    body
}

/// Hy-Image-3.5's body: `task_type` ("text2image 表示文生图，image2image 表示参考生图或编辑。带参考图
/// 时请显式传 image2image。"), text alone as a plain string, `background:
/// transparent` as the mode "transparent_normal", and an exact `size` (asked,
/// or the ratio's at its tier) or the tier's `generate_max_pixels`. It makes
/// one image: `allow_auto_multi` stays off ("省略本字段或传 false 都不会自动生成组图").
/// @see <https://cloud.tencent.com/document/product/1823/135745> (2026-12-23)
fn hy_image_body(model: &ModelSchema, native: &str, base: &BaseGenerationRequest, extras: &ImageExtras, materialized: &MaterializedRequest) -> Value {
    let mut body = body_with_extra(extras, &["model", "task_type", "messages", "size", "seed", "generate_max_pixels", "allow_auto_multi", "skip_llm"]);
    let text_only = materialized.refs.is_empty();
    let content = if text_only { json!(base.prompt) } else { Value::Array(message_parts(&base.prompt, materialized)) };
    body["model"] = json!(native);
    body["task_type"] = json!(if text_only { "text2image" } else { "image2image" });
    body["messages"] = json!([{ "role": "user", "content": content }]);
    if extras.background.as_deref() == Some("transparent") {
        body["generation_mode"] = json!("transparent_normal");
    }
    let area = extras.resolution.as_deref().or(model.string_default("resolution")).and_then(hy_image_area);
    let size = extras.size.clone().or_else(|| size_within(extras.aspect_ratio.as_deref()?, area?));
    match size {
        Some(size) => body["size"] = json!(size),
        None => body["generate_max_pixels"] = json!(area),
    }
    if let Some(seed) = base.seed {
        body["seed"] = json!(seed);
    }
    body
}

/// MiniMax H3-Image's body: a `size`, or an `area` (the row's 4K, "默认 4K", when
/// none is asked) with an optional ratio; images as `images[].image_url`.
/// @see <https://cloud.tencent.com/document/product/1823/140911> (2026-12-23)
fn minimax_body(model: &ModelSchema, native: &str, base: &BaseGenerationRequest, extras: &ImageExtras, materialized: &MaterializedRequest) -> Value {
    let mut body = body_with_extra(extras, &["model", "prompt", "n", "size", "aspect_ratio", "area", "images", "output_format", "response_format"]);
    body["model"] = json!(native);
    body["prompt"] = json!(base.prompt);
    body["response_format"] = json!("url");
    if let Some(size) = extras.size.as_deref() {
        body["size"] = json!(size);
    } else {
        body["area"] = json!(extras.resolution.as_deref().or(model.string_default("resolution")));
        if let Some(ratio) = extras.aspect_ratio.as_deref() {
            body["aspect_ratio"] = json!(ratio);
        }
    }
    if let Some(format) = extras.output_format.as_deref() {
        body["output_format"] = json!(format);
    }
    let images: Vec<Value> = materialized.refs.iter().filter_map(|r| image_uri(&r.form)).map(|url| json!({ "image_url": url })).collect();
    if !images.is_empty() {
        body["images"] = Value::Array(images);
    }
    body
}

/// HiDream-O1's body: a size of its seven, asked for or its ratio's, or none
/// ("不传时由模型自适应决定输出尺寸"); the edit model's images.
/// @see <https://cloud.tencent.com/document/product/1823/140689> (2026-12-23)
fn hidream_body(native: &str, base: &BaseGenerationRequest, extras: &ImageExtras, materialized: &MaterializedRequest) -> Value {
    let mut body = json!({ "model": native, "prompt": base.prompt });
    if let Some(size) = extras.size.as_deref().or(extras.aspect_ratio.as_deref().and_then(hidream_size)) {
        body["size"] = json!(size);
    }
    let images: Vec<String> = materialized.refs.iter().filter_map(|r| image_uri(&r.form)).collect();
    if !images.is_empty() {
        body["images"] = json!(images);
    }
    body
}

/// Kling Image 4.0's body: `contents` (the prompt, then each image with the id
/// a prompt names it by: "通过 @id 引用该素材") and `settings`, one image. A long
/// page (`kling-image-v4-long`) is "ecommerce 为电商详情页（搭配 refer_image 商品参考图）" from
/// product photos (`init`), and "webpage 为网页设计（支持 style_refer_image 风格参考图与
/// subject_refer_image 主体参考图）" from anything else; `length` is "仅
/// `skill=ecommerce` 生效".
/// @see <https://cloud.tencent.com/document/product/1823/138803> (2026-12-23)
fn kling_4_body(model: &ModelSchema, native: &str, base: &BaseGenerationRequest, extras: &ImageExtras, materialized: &MaterializedRequest) -> Value {
    let images = materialized.refs.iter().filter_map(|r| {
        let kind = match r.role.as_str() {
            "style" => "style_refer_image",
            "subject" => "subject_refer_image",
            _ => "refer_image",
        };
        Some((kind, image_base64(&r.form)?))
    });
    let mut contents = vec![json!({ "type": "prompt", "text": base.prompt })];
    contents.extend(images.enumerate().map(|(i, (kind, url))| json!({ "type": kind, "url": url, "id": format!("image_{}", i + 1) })));
    let tier = extras.resolution.as_deref().or(model.string_default("resolution")).and_then(|t| async_tier(&model.id, t));
    let settings = if is_kling_long(&model.id) {
        let product_page = materialized.refs.iter().any(|r| r.role == "init");
        let mut settings = json!({ "skill": if product_page { "ecommerce" } else { "webpage" }, "resolution": tier });
        if let Some(length) = extras.extra.as_ref().and_then(|e| e.get("length")).filter(|_| product_page) {
            settings["length"] = length.clone();
        }
        settings
    } else {
        let mut settings = json!({ "result_type": "single", "n": 1, "resolution": tier });
        if let Some(ratio) = extras.aspect_ratio.as_deref() {
            settings["aspect_ratio"] = json!(ratio);
        }
        settings
    };
    json!({ "model": native, "contents": contents, "settings": settings })
}

fn is_kling_long(model_id: &str) -> bool {
    model_id == "tokenhub/kling-image-v4-long"
}

/// Kling Image 3's and O1's body.
/// @see <https://cloud.tencent.com/document/product/1823/138803> (2026-12-23)
fn kling_body(model: &ModelSchema, route: &str, native: &str, base: &BaseGenerationRequest, extras: &ImageExtras, materialized: &MaterializedRequest) -> Value {
    // One image: litegen returns and bills one, whatever `n` was.
    let mut body = json!({ "model": native, "prompt": base.prompt, "n": 1 });
    let images: Vec<String> = materialized.refs.iter().filter_map(|r| image_base64(&r.form)).collect();
    if route == "kling-image-v3" {
        // Never with an image (the preflight refused that).
        if let Some(np) = base.negative_prompt.as_deref() {
            body["negative_prompt"] = json!(np);
        }
        if let Some(first) = images.into_iter().next() {
            body["image"] = json!(first);
        }
    } else {
        if !images.is_empty() {
            body["image_list"] = json!(images);
        } else if extras.aspect_ratio.is_none() {
            body["aspect_ratio"] = json!(KLING_OMNI_TEXT_TO_IMAGE_RATIO);
        }
        // "result_type … single（单图，默认）、series（组图）": litegen delivers one.
        body["result_type"] = json!("single");
    }
    with_ratio_and_tier(body, model, extras)
}

/// Vidu Image's body, images as data URIs.
/// @see <https://cloud.tencent.com/document/product/1823/135746> (2026-11-09)
fn vidu_body(model: &ModelSchema, native: &str, base: &BaseGenerationRequest, extras: &ImageExtras, materialized: &MaterializedRequest) -> Value {
    let mut body = json!({ "model": native, "prompt": base.prompt });
    let images: Vec<String> = materialized.refs.iter().filter_map(|r| image_uri(&r.form)).collect();
    if !images.is_empty() {
        body["images"] = json!(images);
    }
    if let Some(seed) = base.seed {
        body["seed"] = json!(seed);
    }
    with_ratio_and_tier(body, model, extras)
}

/// `body` with the ratio and the tier asked for, as Kling's and Vidu's image
/// APIs name them. A tier with no vendor name was refused by the preflight.
fn with_ratio_and_tier(mut body: Value, model: &ModelSchema, extras: &ImageExtras) -> Value {
    if let Some(ratio) = extras.aspect_ratio.as_deref() {
        body["aspect_ratio"] = json!(ratio);
    }
    if let Some(tier) = extras.resolution.as_deref().and_then(|t| async_tier(&model.id, t)) {
        body["resolution"] = json!(tier);
    }
    body
}

impl TokenHubImageProvider {
    /// Kling's and Vidu's image APIs resold: submit, record the accepted task
    /// (a timeout from here is never sent again), poll within litegen's
    /// deadline, download the image.
    async fn run_job(&self, shape: Shape, prefix: &str, endpoint: &str, native: &str, body: &Value, extras: &ImageExtras) -> Result<GenerationOutput, ProviderError> {
        let resp = self.post(&format!("{prefix}/{endpoint}"), body).await?;
        let (task_id, answer) = if shape == Shape::ViduImage {
            let data = crate::providers::read_vendor_json(resp, "TokenHub").await?;
            (data["task_id"].as_str().map(str::to_string), data)
        } else {
            // "v3 / o1 / v3-omni 为 data.task_id，v4 / v4-long 为 data.id".
            let data = crate::providers::video::kling::read_kling(resp, "via TokenHub image submit").await?;
            let field = if shape == Shape::KlingImage4 { "id" } else { "task_id" };
            (data["data"][field].as_str().map(str::to_string), data)
        };
        let Some(task_id) = task_id.filter(|t| !t.is_empty()) else {
            return Err(ProviderError::RequestFailed {
                message: format!("TokenHub {native} answer names no task_id"),
                status_code: None,
                provider_error: Some(answer),
                retryable: false,
            });
        };
        // Accepted: from here on a failure must not re-send the job (L1).
        extras.vendor_job.record(task_id.clone());
        let url = self.poll_async(shape, prefix, &task_id).await?;
        self.finish_async(native, &task_id, &url).await
    }

    /// Poll an accepted task until its image URL is known, within litegen's
    /// deadline (180 s when called directly). Kling: "submitted / processing /
    /// succeed / failed", 4.0 "succeeded"; Vidu: "created / queueing / processing
    /// / success / failed". A dropped or passing failure is asked again; a
    /// verdict is final.
    async fn poll_async(&self, shape: Shape, prefix: &str, task_id: &str) -> Result<String, ProviderError> {
        let creds = self.creds()?;
        let url = format!("{}{prefix}/tasks/{task_id}", self.api_base());
        let started = std::time::Instant::now();
        let mut budget = crate::providers::PollBudget::new(std::time::Duration::from_secs(180), std::time::Duration::from_secs(2));
        while budget.next().await {
            let builder = crate::providers::auth::apply(&self.auth, &creds, self.client.get(&url))?;
            let Ok(resp) = crate::providers::inject_trace_headers(builder).send().await else { continue };
            let read = if shape == Shape::ViduImage {
                crate::providers::read_vendor_json(resp, "TokenHub").await
            } else {
                crate::providers::video::kling::read_kling(resp, "via TokenHub image poll").await
            };
            let data = match read {
                Ok(data) => data,
                Err(ProviderError::RequestFailed { retryable: true, .. } | ProviderError::RateLimited { .. }) => continue,
                Err(e) => return Err(e),
            };
            let failed = |why: String| ProviderError::RequestFailed { message: format!("TokenHub task {task_id} failed: {why}"), status_code: None, provider_error: Some(data.clone()), retryable: false };
            if shape == Shape::KlingImage {
                match data["data"]["task_status"].as_str() {
                    Some("succeed") => {
                        return data["data"]["task_result"]["images"][0]["url"].as_str().map(str::to_string).ok_or_else(|| failed("finished with no image (task_result.images[0].url)".into()))
                    }
                    Some("failed") => return Err(failed(data["data"]["task_status_msg"].as_str().unwrap_or("no reason given").to_string())),
                    Some("submitted") | Some("processing") => continue,
                    other => return Err(super::unknown_state("tokenhub", other)),
                }
            } else if shape == Shape::KlingImage4 {
                // The query's `data` lists the one task; its submit's is the task.
                let task = data["data"].get(0).unwrap_or(&data["data"]);
                match task["status"].as_str() {
                    Some("succeeded") => return task["outputs"][0]["url"].as_str().map(str::to_string).ok_or_else(|| failed("finished with no image (outputs[0].url)".into())),
                    Some("failed") => return Err(failed(task["message"].as_str().filter(|m| !m.is_empty()).unwrap_or("no reason given").to_string())),
                    Some("submitted") | Some("processing") => continue,
                    other => return Err(super::unknown_state("tokenhub", other)),
                }
            } else {
                match data["state"].as_str() {
                    Some("success") => return data["creations"][0]["url"].as_str().map(str::to_string).ok_or_else(|| failed("finished with no image (creations[0].url)".into())),
                    Some("failed") => return Err(failed(data["err_code"].as_str().or(data["message"].as_str()).unwrap_or("no reason given").to_string())),
                    Some("created") | Some("queueing") | Some("processing") => continue,
                    other => return Err(super::unknown_state("tokenhub", other)),
                }
            }
        }
        // Still running at litegen's deadline: the task id is recorded, so the
        // router delivers it later instead of sending it again (late delivery).
        Err(ProviderError::Timeout { timeout_ms: budget.total_ms(started) })
    }

    /// A finished task's image, downloaded without credentials.
    async fn finish_async(&self, native: &str, task_id: &str, url: &str) -> Result<GenerationOutput, ProviderError> {
        let bytes = super::fetch_result(&self.asset_client, url, self.public_assets_only, "tokenhub image").await?;
        let mut metadata = HashMap::new();
        metadata.insert("model".to_string(), Value::String(native.to_string()));
        metadata.insert("task_id".to_string(), Value::String(task_id.to_string()));
        let content_type = crate::util::content::image_content_type(&bytes).unwrap_or("image/png").to_string();
        Ok(GenerationOutput { data: bytes, content_type, metadata, more: Vec::new() })
    }
}

impl Default for TokenHubImageProvider {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl ImageProvider for TokenHubImageProvider {
    fn name(&self) -> &str {
        "tokenhub"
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

    /// What TokenHub's image APIs can't take, refused before anything is
    /// quoted, reserved or sent; `generate` asks it first:
    /// - Seedream: a tier or an exact size ("方式 1 … 分辨率档位 … 方式 2 …
    ///   宽高像素值 … 不可混用");
    /// - Hy-Image: an exact size, or a tier and/or a ratio, since a size beside
    ///   either would be read as a ratio ("size + generate_max_pixels：最终宽高由
    ///   内部逻辑综合计算"); a tier and a ratio it has a size for;
    /// - Kling and Vidu: a tier they name; Kling image v3 no negative prompt
    ///   with an image ("仅文生图支持；图生图（image 不为空）场景下不支持负向提示词。"); Kling 4.0
    ///   a shorter prompt beside eight images or more, and a page length only for
    ///   a product page;
    /// - Hy-Image-3.5: a mode its `task_type` takes ("两者必须匹配，否则返回参数错误");
    /// - MiniMax: a size, or an area and/or a ratio ("size … 此时不能再传 aspect_ratio 或
    ///   area"); HiDream a size or a ratio, and the edit model an image.
    fn preflight(&self, model: &ModelSchema, base: &BaseGenerationRequest, extras: &ImageExtras, roles: &[&str]) -> Result<(), ProviderError> {
        let Some((_, native, shape)) = route(&model.id) else { return Ok(()) };
        let refuse = |why: String| Err(ProviderError::InvalidRequest(why));
        let sized_twice = extras.size.is_some() && (extras.resolution.is_some() || extras.aspect_ratio.is_some());
        let asked = |field: &str| extras.extra.as_ref().and_then(|e| e[field].as_str());
        match shape {
            Shape::Seedream => {
                if extras.size.is_some() && extras.resolution.is_some() {
                    return refuse("tokenhub: Seedream takes a resolution tier or an exact size, not both (\"不可混用\")".into());
                }
            }
            Shape::KlingImage | Shape::KlingImage4 | Shape::ViduImage => {
                if let Some(t) = extras.resolution.as_deref().filter(|t| async_tier(&model.id, t).is_none()) {
                    return refuse(format!("{}: no resolution tier {t}", model.id));
                }
                if native == "kling-image-v3" && base.negative_prompt.is_some() && !roles.is_empty() {
                    return refuse(format!("{}: a negative_prompt cannot go with a reference image", model.id));
                }
                if is_kling_long(&model.id) {
                    if asked("length").is_some() && !roles.contains(&"init") {
                        return refuse(format!("{}: extra.length is an ecommerce page's; send 1 to 3 product photos as init images", model.id));
                    }
                } else if shape == Shape::KlingImage4 && roles.len() >= 8 && base.prompt.chars().count() > KLING_4_PROMPT_BESIDE_EIGHT_IMAGES {
                    return refuse(format!("{}: a prompt beside 8 images or more is at most {KLING_4_PROMPT_BESIDE_EIGHT_IMAGES} characters", model.id));
                }
            }
            Shape::HiDream => {
                if extras.size.is_some() && extras.aspect_ratio.is_some() {
                    return refuse(format!("{}: send a size or an aspect_ratio, not both", model.id));
                }
                if let Some(ratio) = extras.aspect_ratio.as_deref().filter(|r| hidream_size(r).is_none()) {
                    return refuse(format!("{}: no size for aspect ratio '{ratio}'", model.id));
                }
                if native.ends_with("-edit") && roles.is_empty() {
                    return refuse(format!("{} edits an image: send one to six as init images", model.id));
                }
            }
            _ if sized_twice => {
                return refuse("tokenhub: send an exact size, or resolution and/or aspect_ratio — not size with either".into());
            }
            Shape::MiniMaxImage => {}
            Shape::HyImage35 => {
                let area = extras.resolution.as_deref().or(model.string_default("resolution")).and_then(hy_image_area);
                let Some(area) = area else {
                    return refuse(format!("{}: no resolution tier {}", model.id, extras.resolution.as_deref().unwrap_or_default()));
                };
                if let Some(ratio) = extras.aspect_ratio.as_deref().filter(|r| size_within(r, area).is_none()) {
                    return refuse(format!("{}: no size for aspect ratio '{ratio}'", model.id));
                }
                match asked("generation_mode") {
                    Some(_) if extras.background.is_some() => {
                        return refuse(format!("{}: a transparent background is a generation_mode of its own; send one or the other", model.id));
                    }
                    Some(mode @ ("single_non_local_edit" | "single_local_edit")) if roles.is_empty() => {
                        return refuse(format!("{}: generation_mode {mode} works on an image you send", model.id));
                    }
                    Some(mode @ ("single_realistic" | "single_non_realistic")) if !roles.is_empty() => {
                        return refuse(format!("{}: generation_mode {mode} makes an image from text alone", model.id));
                    }
                    _ => {}
                }
            }
            Shape::HyImagePreview => {
                if let Some(t) = extras.resolution.as_deref().filter(|t| generate_max_pixels(t).is_none()) {
                    return refuse(format!("tokenhub: no resolution tier '{t}'"));
                }
                if let Some(ratio) = extras.aspect_ratio.as_deref().filter(|r| extras.size.is_none() && ratio_size(r).is_none()) {
                    return refuse(format!("tokenhub: no size for aspect ratio '{ratio}'"));
                }
            }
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
        let (endpoint, native, shape) = route(&model.id).ok_or_else(|| ProviderError::ModelNotSupported {
            model: model.id.clone(),
            provider: "tokenhub".into(),
        })?;
        // The quote asked the same before anything was reserved.
        let roles: Vec<&str> = materialized.refs.iter().map(|r| r.role.as_str()).collect();
        self.preflight(model, base, extras, &roles)?;
        // The operator may map the model to another id (`model_mapping`).
        let wire = crate::providers::wire_model(self.config.as_ref(), &model.id, native);
        match shape {
            Shape::HyImagePreview => {
                let answer = self.ask(endpoint, &hy_image_preview_body(wire, base, extras, materialized)).await?;
                self.chat_image(native, answer).await
            }
            Shape::HyImage35 => {
                let answer = self.ask(endpoint, &hy_image_body(model, wire, base, extras, materialized)).await?;
                self.chat_image(native, answer).await
            }
            Shape::Seedream => self.data_image(native, self.ask(endpoint, &seedream_body(wire, base, extras, materialized)).await?).await,
            Shape::MiniMaxImage => {
                let call = if materialized.refs.is_empty() { "generation" } else { "edits" };
                let body = minimax_body(model, wire, base, extras, materialized);
                self.data_image(native, self.ask(&format!("{endpoint}/{call}"), &body).await?).await
            }
            Shape::HiDream => self.data_image(native, self.ask(endpoint, &hidream_body(wire, base, extras, materialized)).await?).await,
            Shape::KlingImage4 => {
                let call = if is_kling_long(&model.id) { "long-image-generation" } else { "image-generation" };
                self.run_job(shape, endpoint, call, native, &kling_4_body(model, wire, base, extras, materialized), extras).await
            }
            Shape::KlingImage => {
                let body = kling_body(model, native, wire, base, extras, materialized);
                self.run_job(shape, endpoint, "generation", native, &body, extras).await
            }
            Shape::ViduImage => self.run_job(shape, endpoint, "generation", native, &vidu_body(model, wire, base, extras, materialized), extras).await,
        }
    }

    fn resumable(&self, model: &ModelSchema) -> bool {
        route(&model.id).is_some_and(|(_, _, shape)| shape.polls())
    }

    /// One look at an accepted task, read as `generate`'s own poll loop reads it.
    async fn poll_job(&self, model: &str, job: &str, _resume: Option<&Value>) -> Result<crate::providers::ImageJobPoll, ProviderError> {
        let Some((prefix, native, shape)) = route(model).filter(|(_, _, s)| s.polls()) else {
            return Err(ProviderError::ModelNotSupported { model: model.to_string(), provider: "tokenhub".into() });
        };
        match super::poll_once(self.poll_async(shape, prefix, job)).await {
            Ok(Some(url)) => self.finish_async(native, job, &url).await.map(crate::providers::ImageJobPoll::Done),
            Ok(None) => Ok(crate::providers::ImageJobPoll::Running),
            Err(e) => super::job_failed(e),
        }
    }

    async fn estimate_cost(
        &self,
        model: &ModelSchema,
        _request: &ImageGenerationRequest,
    ) -> Result<CostEstimate, ProviderError> {
        Ok(build_cost_estimate(model.pricing.base_cost_usd, 0.0, CostSource::Estimated, Some(json!({ "model": model.id }))))
    }

    async fn check_key(&self) -> KeyCheck {
        KEY_QUESTION.ask(&self.client, self.api_base(), &self.auth, self.creds()).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proxy::materializer::{Cleanup, MaterializedRef};
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const ID: &str = "tokenhub/hy-image-v3.5-preview";
    const PATH: &str = "/wand/hunyuan-image/v35-generation";
    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nTOKENHUB";

    fn ref_schema(id: &str) -> ModelSchema {
        let mut p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        p.pop();
        p.push("models");
        crate::capabilities::CapabilityRegistry::from_dir(&p).expect("load").get(id).expect("model").clone()
    }

    /// A provider whose key comes from a dashboard pool, as a BYO credential does.
    fn pooled(api_base: &str) -> TokenHubImageProvider {
        let mut p = TokenHubImageProvider::new();
        p.configure(ProviderInstanceConfig {
            api_base: Some(api_base.to_string()),
            api_keys: vec![ApiKeyEntry { key: "th-pooled".into(), weight: 1, label: None }],
            ..Default::default()
        });
        p.public_assets_only = false;
        p
    }

    fn base(prompt: &str) -> BaseGenerationRequest {
        BaseGenerationRequest {
            prompt: prompt.to_string(), model: ID.to_string(), n: 1, negative_prompt: None,
            seed: None, reference_images: vec![], strict: true, extra: None, metadata: None,
        }
    }

    fn extras() -> ImageExtras {
        ImageExtras {
            vendor_job: Default::default(),
            size: None, resolution: None, aspect_ratio: None, quality: None, style: None,
            steps: None, guidance_scale: None, strength: None, response_format: "url".to_string(), extra: None,
            edit: None, views: Vec::new(), output_format: None, background: None, expand: None,
            layout: None, mask_prompt: None, preserve_unmasked: None, feather_px: None,
            palette: None, directions: None,
        }
    }

    fn no_refs() -> MaterializedRequest {
        MaterializedRequest { refs: vec![], cleanup: Cleanup::empty() }
    }

    /// The vendor's success answer, naming the image at `url`.
    fn answer(url: &str) -> Value {
        json!({
            "id": "1374200352-WandImage-085e", "object": "image.chat.completion.chunk", "created": 1789720599,
            "model": "HY-Image-3.5-preview-4090-Tob-v1.2", "round": 0,
            "choices": [{ "index": 0, "delta": { "type": "image", "image": { "url": url, "width": 1024, "height": 1024, "source": "generate" } }, "finish_reason": null }],
            "usage": { "total_tokens": 15000 }, "tokenhub_usage": { "total_tokens": 15000 }, "request_id": "a1c0"
        })
    }

    async fn vendor() -> MockServer {
        let server = MockServer::start().await;
        Mock::given(method("GET")).and(path("/result/main.png"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(PNG.to_vec()))
            .mount(&server).await;
        Mock::given(method("POST")).and(path(PATH))
            .respond_with(ResponseTemplate::new(200).set_body_json(answer(&format!("{}/result/main.png", server.uri()))))
            .mount(&server).await;
        server
    }

    async fn sent_body(server: &MockServer) -> Value {
        let received = server.received_requests().await.unwrap();
        let submit = received.iter().find(|r| r.url.path() == PATH).expect("a submit");
        serde_json::from_slice(&submit.body).unwrap()
    }

    /// "以 OpenAI Chat 风格的 messages 协议提交 … 服务端会取数组中最后一个 role=user 的消息作为本轮
    /// 生图指令"; "鉴权方式为请求头 Authorization: Bearer YOUR_API_KEY"; the answer's
    /// choices[0].delta.image.url is the image, downloaded.
    /// @see <https://cloud.tencent.com/document/product/1823/135745> (2026-11-09)
    #[tokio::test]
    async fn hy_image_3_5_sends_its_prompt_as_one_user_message_with_the_pooled_key() {
        let server = vendor().await;
        let out = pooled(&server.uri())
            .generate(&ref_schema(ID), &base("a golden retriever on a beach at dusk"), &extras(), &no_refs())
            .await
            .expect("generated");
        assert_eq!(out.data, PNG);
        assert_eq!(out.content_type, "image/png");

        let received = server.received_requests().await.unwrap();
        let submit = received.iter().find(|r| r.url.path() == PATH).expect("a submit");
        assert_eq!(submit.headers.get("authorization").unwrap(), "Bearer th-pooled");
        let body: Value = serde_json::from_slice(&submit.body).unwrap();
        assert_eq!(
            body,
            json!({
                "model": "hy-image-v3.5-preview",
                "messages": [{ "role": "user", "content": [{ "type": "text", "text": "a golden retriever on a beach at dusk" }] }]
            }),
            "nothing else: no size, tier or seed was asked for"
        );
    }

    /// Images go after the text as `image_url` parts: "支持 http(s) 公网 URL 或
    /// data:image/...;base64,... 形态".
    #[tokio::test]
    async fn references_go_as_image_url_parts_after_the_text() {
        let server = vendor().await;
        let refs = MaterializedRequest {
            refs: vec![
                MaterializedRef { role: "init".into(), form: MaterializedRefForm::Base64("iVBORw0KGgoAAAANSUhEUg==".into()), time_s: None },
                MaterializedRef { role: "init".into(), form: MaterializedRefForm::Base64("/9j/4AAQSkZJRgABAQ==".into()), time_s: None },
            ],
            cleanup: Cleanup::empty(),
        };
        pooled(&server.uri()).generate(&ref_schema(ID), &base("paint the cat in this style"), &extras(), &refs).await.expect("generated");
        let content = &sent_body(&server).await["messages"][0]["content"];
        assert_eq!(content[0], json!({ "type": "text", "text": "paint the cat in this style" }));
        assert_eq!(content[1], json!({ "type": "image_url", "image_url": { "url": "data:image/png;base64,iVBORw0KGgoAAAANSUhEUg==" } }));
        assert_eq!(content[2], json!({ "type": "image_url", "image_url": { "url": "data:image/jpeg;base64,/9j/4AAQSkZJRgABAQ==" } }));
        assert_eq!(content.as_array().map(Vec::len), Some(3));
    }

    /// `resolution` → generate_max_pixels ("1048576（1K）、2359296（1.5K，默认）、
    /// 4194304（2K）"); `aspect_ratio` → a size of that ratio beside it ("size +
    /// generate_max_pixels：… 尽量贴近 size 的宽高比例与 generate_max_pixels 的面积档位"), the
    /// tier asked for or the default 1.5K; an exact `size` alone; `seed` as is.
    #[tokio::test]
    async fn the_tier_goes_as_generate_max_pixels_and_a_ratio_as_a_size_beside_it() {
        let server = vendor().await;
        let p = pooled(&server.uri());
        let schema = ref_schema(ID);
        // (size, resolution, aspect_ratio) → what goes out.
        type Case<'a> = (Option<&'a str>, Option<&'a str>, Option<&'a str>, Value);
        let cases: [Case; 4] = [
            (None, Some("2K"), None, json!({ "generate_max_pixels": 4194304 })),
            (None, None, Some("16:9"), json!({ "size": "1360x765", "generate_max_pixels": 2359296 })),
            (None, Some("1K"), Some("9:21"), json!({ "size": "666x1554", "generate_max_pixels": 1048576 })),
            (Some("4096x4096"), None, None, json!({ "size": "4096x4096" })),
        ];
        for (size, tier, ratio, want) in cases {
            server.reset().await;
            let server_uri = server.uri();
            Mock::given(method("GET")).and(path("/result/main.png")).respond_with(ResponseTemplate::new(200).set_body_bytes(PNG.to_vec())).mount(&server).await;
            Mock::given(method("POST")).and(path(PATH)).respond_with(ResponseTemplate::new(200).set_body_json(answer(&format!("{server_uri}/result/main.png")))).mount(&server).await;
            let mut e = extras();
            e.size = size.map(str::to_string);
            e.resolution = tier.map(str::to_string);
            e.aspect_ratio = ratio.map(str::to_string);
            let mut b = base("a lighthouse");
            b.seed = Some(42);
            p.generate(&schema, &b, &e, &no_refs()).await.expect("generated");
            let body = sent_body(&server).await;
            for k in ["size", "generate_max_pixels"] {
                assert_eq!(body.get(k), want.get(k), "{size:?} {tier:?} {ratio:?}: {k}");
            }
            assert_eq!(body["seed"], 42);
        }
    }

    /// An exact size beside a tier or a ratio would be read as a ratio by the
    /// vendor, so the pair is refused before any call.
    #[tokio::test]
    async fn a_size_with_a_tier_or_a_ratio_is_refused_before_any_call() {
        let server = MockServer::start().await;
        let p = pooled(&server.uri());
        for (tier, ratio) in [(Some("2K"), None), (None, Some("1:1"))] {
            let mut e = extras();
            e.size = Some("1024x1024".into());
            e.resolution = tier.map(str::to_string);
            e.aspect_ratio = ratio.map(str::to_string);
            let err = p.generate(&ref_schema(ID), &base("x"), &e, &no_refs()).await.expect_err("refused");
            assert!(matches!(err, ProviderError::InvalidRequest(ref m) if m.contains("size")), "{err:?}");
        }
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    /// Every tier and ratio the row declares maps to a value inside the
    /// vendor's bounds: a tier of generate_max_pixels' three, a size with both
    /// sides in [256, 8192] and at most 16,777,216 px, of exactly that ratio.
    #[test]
    fn every_declared_tier_and_ratio_maps_inside_the_vendors_bounds() {
        use crate::capabilities::schema::ParamSpec;
        let schema = ref_schema(ID);
        let Some(ParamSpec::String(tiers)) = schema.params.get("resolution") else { panic!("no resolution") };
        for t in &tiers.enum_values {
            assert!(matches!(generate_max_pixels(t), Some(1048576 | 2359296 | 4194304)), "{t}");
        }
        let Some(ParamSpec::AspectRatio(ratios)) = schema.params.get("aspect_ratio") else { panic!("no aspect_ratio") };
        for r in &ratios.allowed {
            let size = ratio_size(r).unwrap_or_else(|| panic!("{r} maps to no size"));
            let (w, h) = size.split_once('x').map(|(w, h)| (w.parse::<u64>().unwrap(), h.parse::<u64>().unwrap())).unwrap();
            assert!((256..=8192).contains(&w) && (256..=8192).contains(&h) && w * h <= 16_777_216, "{r} → {size}");
            let (rw, rh) = r.split_once(':').map(|(a, b)| (a.parse::<u64>().unwrap(), b.parse::<u64>().unwrap())).unwrap();
            assert_eq!(w * rh, h * rw, "{r} → {size} keeps the ratio exactly");
        }
        assert_eq!(generate_max_pixels("4K"), None, "4K is a size, not a tier");
        assert_eq!(ratio_size("0:1"), None);
    }

    const SEEDREAM: &str = "tokenhub/seedream-image-v5.0-pro";
    const SI: &str = "/wand/si-image/generation";

    async fn seedream_vendor(answer: Value) -> MockServer {
        let server = MockServer::start().await;
        Mock::given(method("POST")).and(path(SI)).respond_with(ResponseTemplate::new(200).set_body_json(answer)).mount(&server).await;
        server
    }

    fn b64(bytes: &[u8]) -> String {
        use base64::Engine;
        base64::engine::general_purpose::STANDARD.encode(bytes)
    }

    async fn si_body(server: &MockServer) -> Value {
        let received = server.received_requests().await.unwrap();
        serde_json::from_slice(&received.iter().find(|r| r.url.path() == SI).expect("a call").body).unwrap()
    }

    /// Seedream resold on TokenHub: Ark's image shape at /wand/si-image/generation;
    /// a tier goes as `size` "1K" | "1.5K" | "2K", an exact size as "WxH" (never
    /// both); images as data URIs; the image comes back inline (b64_json).
    /// @see <https://cloud.tencent.com/document/product/1823/136609> (2026-11-09)
    #[tokio::test]
    async fn seedream_sends_arks_shape_with_a_tier_or_a_size() {
        let server = seedream_vendor(json!({ "created": 1, "data": [{ "b64_json": b64(PNG), "output_format": "png" }], "request_id": "r" })).await;
        let p = pooled(&server.uri());
        let mut e = extras();
        e.resolution = Some("1.5K".into());
        e.output_format = Some("png".into());
        e.background = Some("transparent".into());
        let refs = MaterializedRequest {
            refs: vec![MaterializedRef { role: "init".into(), form: MaterializedRefForm::Base64("iVBORw0KGgoAAAANSUhEUg==".into()), time_s: None }],
            cleanup: Cleanup::empty(),
        };
        let mut b = base("a red bicycle");
        b.model = SEEDREAM.into();
        let out = p.generate(&ref_schema(SEEDREAM), &b, &e, &refs).await.expect("generated");
        assert_eq!((out.data.as_slice(), out.content_type.as_str()), (PNG, "image/png"));
        assert_eq!(
            si_body(&server).await,
            json!({
                "model": "seedream-image-v5.0-pro", "prompt": "a red bicycle", "response_format": "b64_json",
                "size": "1.5K", "output_format": "png", "background": "transparent",
                "images": ["data:image/png;base64,iVBORw0KGgoAAAANSUhEUg=="]
            })
        );
        server.reset().await;
        Mock::given(method("POST")).and(path(SI)).respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": [{ "b64_json": b64(PNG) }] }))).mount(&server).await;
        let mut e = extras();
        e.size = Some("2560x1440".into());
        p.generate(&ref_schema(SEEDREAM), &b, &e, &no_refs()).await.expect("generated");
        let body = si_body(&server).await;
        assert_eq!(body["size"], "2560x1440");
        assert!(body.get("images").is_none(), "{body}");
    }

    /// "不可混用": a tier and an exact size together are refused before any call;
    /// `extra` cannot replace an owned field; an answer with no image is final.
    #[tokio::test]
    async fn seedream_refuses_a_tier_with_a_size_and_keeps_its_owned_fields() {
        let server = seedream_vendor(json!({ "data": [{ "b64_json": b64(PNG) }] })).await;
        let p = pooled(&server.uri());
        let mut e = extras();
        e.resolution = Some("2K".into());
        e.size = Some("2048x2048".into());
        assert!(matches!(p.generate(&ref_schema(SEEDREAM), &base("x"), &e, &no_refs()).await, Err(ProviderError::InvalidRequest(_))));
        assert!(server.received_requests().await.unwrap().is_empty());
        let mut e = extras();
        e.extra = Some(json!({ "model": "other", "response_format": "url", "size": "1K", "prompt": "y", "watermark": false }));
        p.generate(&ref_schema(SEEDREAM), &base("x"), &e, &no_refs()).await.expect("generated");
        let body = si_body(&server).await;
        assert_eq!((body["model"].as_str(), body["response_format"].as_str(), body["prompt"].as_str()), (Some("seedream-image-v5.0-pro"), Some("b64_json"), Some("x")));
        assert!(body.get("size").is_none() && body["watermark"] == false, "{body}");
        server.reset().await;
        Mock::given(method("POST")).and(path(SI)).respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": [] }))).mount(&server).await;
        let err = p.generate(&ref_schema(SEEDREAM), &base("x"), &extras(), &no_refs()).await.expect_err("no image");
        assert!(!err.is_retryable(), "{err:?}");
    }

    /// Kling's image API resold on TokenHub: submit at /wand/kling-image/generation
    /// (`model`, one image asked for, v3's single `image` as raw base64 — "无须添加
    /// data:image/png;base64, 前缀"), record the task, then poll
    /// /wand/kling-image/tasks/{task_id} ("submitted / processing / succeed / failed")
    /// and download `task_result.images[0].url`.
    /// @see <https://cloud.tencent.com/document/product/1823/138803> (2026-11-09)
    #[tokio::test]
    async fn kling_image_submits_polls_and_downloads() {
        let server = MockServer::start().await;
        let uri = server.uri();
        Mock::given(method("POST")).and(path("/wand/kling-image/generation"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "code": 0, "message": "SUCCEED", "data": { "task_id": "ki1", "task_status": "submitted" } })))
            .mount(&server).await;
        Mock::given(method("GET")).and(path("/wand/kling-image/tasks/ki1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "code": 0, "data": { "task_id": "ki1", "task_status": "succeed", "task_result": { "images": [{ "index": 0, "url": format!("{uri}/result/main.png") }] } } })))
            .mount(&server).await;
        Mock::given(method("GET")).and(path("/result/main.png")).respond_with(ResponseTemplate::new(200).set_body_bytes(PNG.to_vec())).mount(&server).await;
        let id = "tokenhub/kling-image-v3";
        let mut e = extras();
        e.resolution = Some("2K".into());
        e.aspect_ratio = Some("21:9".into());
        let refs = MaterializedRequest {
            refs: vec![MaterializedRef { role: "init".into(), form: MaterializedRefForm::Base64("iVBORw0KGgoAAAANSUhEUg==".into()), time_s: None }],
            cleanup: Cleanup::empty(),
        };
        let mut b = base("a robot in the rain");
        b.n = 4;
        let out = pooled(&server.uri()).generate(&ref_schema(id), &b, &e, &refs).await.expect("generated");
        assert_eq!(out.data, PNG);
        assert_eq!(e.vendor_job.get().as_deref(), Some("ki1"), "the accepted task is recorded before polling");
        let received = server.received_requests().await.unwrap();
        let body: Value = serde_json::from_slice(&received.iter().find(|r| r.url.path() == "/wand/kling-image/generation").unwrap().body).unwrap();
        assert_eq!(
            body,
            json!({ "model": "kling-image-v3", "prompt": "a robot in the rain", "n": 1, "resolution": "2k", "aspect_ratio": "21:9", "image": "iVBORw0KGgoAAAANSUhEUg==" })
        );
    }

    /// The omni models take `image_list` (raw base64, ≤ 10) and a single result
    /// ("result_type … single（单图，默认）"); a failed task ends with its message.
    #[tokio::test]
    async fn kling_omni_images_go_as_a_list_and_a_failure_names_its_reason() {
        let server = MockServer::start().await;
        Mock::given(method("POST")).and(path("/wand/kling-image/generation"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "code": 0, "data": { "task_id": "ko1", "task_status": "submitted" } })))
            .mount(&server).await;
        Mock::given(method("GET")).and(path("/wand/kling-image/tasks/ko1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "code": 0, "data": { "task_id": "ko1", "task_status": "failed", "task_status_msg": "risk control" } })))
            .mount(&server).await;
        let refs = MaterializedRequest {
            refs: vec![
                MaterializedRef { role: "init".into(), form: MaterializedRefForm::Base64("AAAA".into()), time_s: None },
                MaterializedRef { role: "init".into(), form: MaterializedRefForm::Base64("BBBB".into()), time_s: None },
            ],
            cleanup: Cleanup::empty(),
        };
        let mut e = extras();
        e.resolution = Some("4K".into());
        match pooled(&server.uri()).generate(&ref_schema("tokenhub/kling-image-v3-omni"), &base("merge <<<image_1>>> into <<<image_2>>>"), &e, &refs).await {
            Err(ProviderError::RequestFailed { message, retryable: false, .. }) => assert!(message.contains("risk control"), "{message}"),
            other => panic!("{other:?}"),
        }
        let received = server.received_requests().await.unwrap();
        let body: Value = serde_json::from_slice(&received.iter().find(|r| r.url.path() == "/wand/kling-image/generation").unwrap().body).unwrap();
        assert_eq!((body["image_list"].clone(), body["resolution"].as_str(), body["result_type"].as_str()), (json!(["AAAA", "BBBB"]), Some("4k"), Some("single")));
        assert!(body.get("image").is_none() && body.get("negative_prompt").is_none(), "{body}");
    }

    /// The omni models' `aspect_ratio`: "默认值 auto。注：文生图场景（未传 image_list）
    /// 不支持 auto" (the default is auto, which text-to-image without
    /// `image_list` does not take). A text-only request that names no ratio goes
    /// with the row's default; one with images still sends none, so `auto`
    /// follows them.
    /// @see <https://cloud.tencent.com/document/product/1823/138803> (2026-11-09)
    #[tokio::test]
    async fn kling_omni_text_to_image_never_rides_on_the_auto_default() {
        for id in ["tokenhub/kling-image-o1", "tokenhub/kling-image-v3-omni"] {
            let server = MockServer::start().await;
            Mock::given(method("POST")).and(path("/wand/kling-image/generation"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "code": 0, "data": { "task_id": "ko2", "task_status": "submitted" } })))
                .mount(&server).await;
            Mock::given(method("GET")).and(path("/wand/kling-image/tasks/ko2"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "code": 0, "data": { "task_id": "ko2", "task_status": "failed", "task_status_msg": "stop" } })))
                .mount(&server).await;
            let p = pooled(&server.uri());
            let _ = p.generate(&ref_schema(id), &base("a lighthouse"), &extras(), &no_refs()).await;
            let one = MaterializedRequest {
                refs: vec![MaterializedRef { role: "init".into(), form: MaterializedRefForm::Base64("AAAA".into()), time_s: None }],
                cleanup: Cleanup::empty(),
            };
            let _ = p.generate(&ref_schema(id), &base("the same, at dusk"), &extras(), &one).await;
            let bodies: Vec<Value> = server
                .received_requests()
                .await
                .unwrap()
                .iter()
                .filter(|r| r.url.path() == "/wand/kling-image/generation")
                .map(|r| serde_json::from_slice(&r.body).unwrap())
                .collect();
            assert_eq!(bodies[0]["aspect_ratio"], "16:9", "{id} text-to-image: {}", bodies[0]);
            assert!(bodies[1].get("aspect_ratio").is_none(), "{id} with images: {}", bodies[1]);
            match ref_schema(id).params.get("aspect_ratio") {
                Some(crate::capabilities::ParamSpec::AspectRatio(a)) => {
                    assert!(a.allowed.iter().any(|r| r == KLING_OMNI_TEXT_TO_IMAGE_RATIO), "{id}: {:?}", a.allowed)
                }
                other => panic!("{id} aspect_ratio is {other:?}"),
            }
        }
    }

    /// Vidu's image API resold: `images` as data URIs (≤ 7), litegen's 1K as
    /// Vidu's "1080p"; polled at /wand/vidu-image/tasks/{task_id} ("created /
    /// queueing / processing / success / failed"), `creations[0].url`.
    /// @see <https://cloud.tencent.com/document/product/1823/135746> (2026-11-09)
    #[tokio::test]
    async fn vidu_image_submits_polls_and_downloads() {
        let server = MockServer::start().await;
        let uri = server.uri();
        Mock::given(method("POST")).and(path("/wand/vidu-image/generation"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "task_id": "vi1", "state": "created" })))
            .mount(&server).await;
        Mock::given(method("GET")).and(path("/wand/vidu-image/tasks/vi1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "state": "success", "creations": [{ "url": format!("{uri}/result/main.png") }] })))
            .mount(&server).await;
        Mock::given(method("GET")).and(path("/result/main.png")).respond_with(ResponseTemplate::new(200).set_body_bytes(PNG.to_vec())).mount(&server).await;
        let mut e = extras();
        e.resolution = Some("1K".into());
        let mut b = base("a lantern festival");
        b.seed = Some(9);
        pooled(&server.uri()).generate(&ref_schema("tokenhub/vidu-image-q2"), &b, &e, &no_refs()).await.expect("generated");
        let received = server.received_requests().await.unwrap();
        let body: Value = serde_json::from_slice(&received.iter().find(|r| r.url.path() == "/wand/vidu-image/generation").unwrap().body).unwrap();
        assert_eq!(body, json!({ "model": "vidu-image-q2", "prompt": "a lantern festival", "resolution": "1080p", "seed": 9 }));
    }

    // ─── The 2026-12-23 drift run's models ───────────────────────────────────

    const GOLDEN: &str = "iVBORw0KGgoAAAANSUhEUg==";

    fn image(role: &str) -> MaterializedRef {
        MaterializedRef { role: role.into(), form: MaterializedRefForm::Base64(GOLDEN.into()), time_s: None }
    }

    fn with(refs: Vec<MaterializedRef>) -> MaterializedRequest {
        MaterializedRequest { refs, cleanup: Cleanup::empty() }
    }

    /// Generate `id` against a vendor whose submit at `at` answers `submit`
    /// and whose GETs answer `poll` (`{uri}` in either is the vendor's own
    /// address, where `/result/main.png` is the image); the body it was sent
    /// and the outcome.
    async fn asked(
        id: &str,
        at: &str,
        submit: Value,
        poll: Option<(&str, Value)>,
        b: &BaseGenerationRequest,
        e: &ImageExtras,
        refs: &MaterializedRequest,
    ) -> (Value, Result<GenerationOutput, ProviderError>) {
        let server = MockServer::start().await;
        let here = |v: Value| -> Value { serde_json::from_str(&v.to_string().replace("{uri}", &server.uri())).unwrap() };
        Mock::given(method("GET")).and(path("/result/main.png")).respond_with(ResponseTemplate::new(200).set_body_bytes(PNG.to_vec())).mount(&server).await;
        Mock::given(method("POST")).and(path(at.to_string())).respond_with(ResponseTemplate::new(200).set_body_json(here(submit))).mount(&server).await;
        if let Some((task, answer)) = poll {
            Mock::given(method("GET")).and(path(task.to_string())).respond_with(ResponseTemplate::new(200).set_body_json(here(answer))).mount(&server).await;
        }
        let out = pooled(&server.uri()).generate(&ref_schema(id), b, e, refs).await;
        let received = server.received_requests().await.unwrap();
        let body = received.iter().find(|r| r.url.path() == at).map(|r| serde_json::from_slice(&r.body).unwrap()).unwrap_or(Value::Null);
        (body, out)
    }

    /// Refused before anything reaches the vendor, in words holding `words`.
    async fn refused(id: &str, b: &BaseGenerationRequest, e: &ImageExtras, refs: &MaterializedRequest, words: &str) {
        let server = MockServer::start().await;
        match pooled(&server.uri()).generate(&ref_schema(id), b, e, refs).await {
            Err(ProviderError::InvalidRequest(m)) => assert!(m.contains(words), "{id}: {m}"),
            other => panic!("{id}: wanted a refusal naming {words:?}, got {other:?}"),
        }
        assert!(server.received_requests().await.unwrap().is_empty(), "{id}: nothing is sent");
    }

    const HY35: &str = "tokenhub/hy-image-v3.5";
    const HY35_PATH: &str = "/wand/hunyuan-image/generation";

    /// Hy-Image-3.5 at its own endpoint: `task_type` ("text2image 表示文生图，
    /// image2image 表示参考生图或编辑。带参考图时请显式传 image2image。"), one user message
    /// ("常规请求使用 {"role":"user","content":"画一只白猫"}。图文混合时，content 改为数组"),
    /// and the row's 2K tier when none is asked ("4194304（2K，默认）").
    /// @see <https://cloud.tencent.com/document/product/1823/135745> (2026-12-23)
    #[tokio::test]
    async fn hy_image_3_5_names_its_task_and_its_tier() {
        let answer = json!({ "status": "succeeded", "choices": [{ "index": 0, "delta": { "type": "image", "image": { "url": "{uri}/result/main.png", "seed": 1 } }, "finish_reason": null }], "tokenhub_usage": { "total_tokens": 20000 } });
        let mut b = base("a white cat");
        b.seed = Some(7);
        let (body, out) = asked(HY35, HY35_PATH, answer.clone(), None, &b, &extras(), &no_refs()).await;
        let out = out.expect("generated");
        assert_eq!((out.data.as_slice(), out.metadata.get("tokenhub_tokens")), (PNG, Some(&json!(20000))));
        assert_eq!(
            body,
            json!({ "model": "hy-image-v3.5", "task_type": "text2image", "messages": [{ "role": "user", "content": "a white cat" }], "generate_max_pixels": 4194304, "seed": 7 })
        );
        let mut e = extras();
        e.resolution = Some("1K".into());
        e.extra = Some(json!({ "footnote": "litegen", "task_type": "text2image", "allow_auto_multi": true }));
        let (body, out) = asked(HY35, HY35_PATH, answer, None, &base("at dusk"), &e, &with(vec![image("init")])).await;
        out.expect("edited");
        assert_eq!(body["task_type"], "image2image");
        assert_eq!(
            body["messages"][0]["content"],
            json!([{ "type": "text", "text": "at dusk" }, { "type": "image_url", "image_url": { "url": format!("data:image/png;base64,{GOLDEN}") } }])
        );
        assert_eq!((body["generate_max_pixels"].as_i64(), body["footnote"].as_str()), (Some(2359296), Some("litegen")));
        assert!(body.get("allow_auto_multi").is_none(), "one image is billed, so a set is never allowed: {body}");
    }

    /// "传入 size 时强制按指定尺寸出图", and `generate_max_pixels` counts "仅在 size 省略
    /// 或为空串时生效": a ratio goes as an exact size at its tier's area, both
    /// sides multiples of 16 ("建议直接传 16 的倍数；非对齐值就近取 16 的倍数") within
    /// "256～8192 像素，乘积不超过 4,194,304".
    #[tokio::test]
    async fn hy_image_3_5_makes_a_ratio_an_exact_size_at_its_tier() {
        use crate::capabilities::schema::ParamSpec;
        let schema = ref_schema(HY35);
        let Some(ParamSpec::AspectRatio(ratios)) = schema.params.get("aspect_ratio") else { panic!("no aspect_ratio") };
        let Some(ParamSpec::String(tiers)) = schema.params.get("resolution") else { panic!("no resolution") };
        assert_eq!(tiers.enum_values, ["1K", "2K"]);
        for (tier, area) in [("1K", 2_359_296u64), ("2K", 4_194_304)] {
            for r in &ratios.allowed {
                let mut e = extras();
                e.aspect_ratio = Some(r.clone());
                e.resolution = Some(tier.into());
                let (body, _) = asked(HY35, HY35_PATH, json!({}), None, &base("x"), &e, &no_refs()).await;
                let size = body["size"].as_str().unwrap_or_else(|| panic!("{r} at {tier}: {body}"));
                let (w, h) = size.split_once('x').map(|(w, h)| (w.parse::<u64>().unwrap(), h.parse::<u64>().unwrap())).unwrap();
                assert!(w % 16 == 0 && h % 16 == 0 && (256..=8192).contains(&w) && (256..=8192).contains(&h), "{r} at {tier}: {size}");
                assert!(w * h <= area && w * h > area * 95 / 100, "{r} at {tier} fills its tier: {size}");
                let (rw, rh) = r.split_once(':').map(|(a, b)| (a.parse::<f64>().unwrap(), b.parse::<f64>().unwrap())).unwrap();
                assert!(((w as f64 / h as f64) / (rw / rh) - 1.0).abs() < 0.02, "{r} at {tier}: {size}");
                assert!(body.get("generate_max_pixels").is_none(), "ignored beside a size: {body}");
            }
        }
        let mut e = extras();
        e.aspect_ratio = Some("16:9".into());
        let (body, _) = asked(HY35, HY35_PATH, json!({}), None, &base("x"), &e, &no_refs()).await;
        assert_eq!(body["size"], "2720x1536", "the 2K default");
        e.size = Some("1024x1024".into());
        refused(HY35, &base("x"), &e, &no_refs(), "exact size").await;
    }

    /// `background: transparent` is the mode "transparent_normal" ("输出一张透明背景
    /// 图片"); the four single modes go as `extra.generation_mode`, each with the
    /// task it belongs to ("两者必须匹配，否则返回参数错误").
    #[tokio::test]
    async fn hy_image_3_5_asks_for_a_mode_its_task_takes() {
        let mut e = extras();
        e.background = Some("transparent".into());
        let (body, _) = asked(HY35, HY35_PATH, json!({}), None, &base("a sticker"), &e, &no_refs()).await;
        assert_eq!(body["generation_mode"], "transparent_normal");
        let mode = |m: &str| {
            let mut e = extras();
            e.extra = Some(json!({ "generation_mode": m }));
            e
        };
        let (body, _) = asked(HY35, HY35_PATH, json!({}), None, &base("x"), &mode("single_realistic"), &no_refs()).await;
        assert_eq!(body["generation_mode"], "single_realistic");
        let (body, _) = asked(HY35, HY35_PATH, json!({}), None, &base("x"), &mode("single_local_edit"), &with(vec![image("init")])).await;
        assert_eq!(body["generation_mode"], "single_local_edit");
        refused(HY35, &base("x"), &mode("single_local_edit"), &no_refs(), "works on an image you send").await;
        refused(HY35, &base("x"), &mode("single_realistic"), &with(vec![image("init")]), "makes an image from text alone").await;
        let mut both = mode("single_realistic");
        both.background = Some("transparent".into());
        refused(HY35, &base("x"), &both, &no_refs(), "generation_mode").await;
    }

    /// Kling Image 4.0: `contents` (the prompt, then each image as
    /// `refer_image` with an id the prompt can name) and `settings`, one image
    /// ("settings.n … 默认 1"); the task is `data.id`, read at
    /// `data[].outputs[].url` ("v4 / v4-long 为 status = succeeded，从 outputs[] 获取图片地址").
    /// @see <https://cloud.tencent.com/document/product/1823/138803> (2026-12-23)
    #[tokio::test]
    async fn kling_image_4_sends_contents_and_reads_its_outputs() {
        let id = "tokenhub/kling-image-v4";
        let at = "/wand/kling-image/image-generation";
        let submit = json!({ "code": 0, "message": "SUCCEED", "data": { "id": "k4", "status": "submitted" } });
        let done = json!({ "code": 0, "data": [{ "id": "k4", "status": "succeeded", "outputs": [{ "type": "image", "url": "{uri}/result/main.png" }] }] });
        let mut e = extras();
        e.resolution = Some("4K".into());
        e.aspect_ratio = Some("21:9".into());
        let mut b = base("the dog of @image_1 in the room of @image_2");
        b.n = 4;
        let (body, out) = asked(id, at, submit.clone(), Some(("/wand/kling-image/tasks/k4", done.clone())), &b, &e, &with(vec![image("init"), image("init")])).await;
        assert_eq!(out.expect("generated").data, PNG);
        assert_eq!(e.vendor_job.get().as_deref(), Some("k4"), "the accepted task is recorded before polling");
        assert_eq!(
            body,
            json!({
                "model": "kling-image-v4",
                "contents": [
                    { "type": "prompt", "text": "the dog of @image_1 in the room of @image_2" },
                    { "type": "refer_image", "url": GOLDEN, "id": "image_1" },
                    { "type": "refer_image", "url": GOLDEN, "id": "image_2" }
                ],
                "settings": { "result_type": "single", "n": 1, "resolution": "4k", "aspect_ratio": "21:9" }
            })
        );
        let (body, _) = asked(id, at, submit.clone(), Some(("/wand/kling-image/tasks/k4", done)), &base("x"), &extras(), &no_refs()).await;
        assert_eq!(body["settings"], json!({ "result_type": "single", "n": 1, "resolution": "2k" }), "the row's 2K; no ratio is `auto`");
        let failed = json!({ "code": 0, "data": [{ "id": "k4", "status": "failed", "message": "risk control" }] });
        let (_, out) = asked(id, at, submit, Some(("/wand/kling-image/tasks/k4", failed)), &base("x"), &extras(), &no_refs()).await;
        assert!(matches!(&out, Err(ProviderError::RequestFailed { message, retryable: false, .. }) if message.contains("risk control")), "{out:?}");
    }

    /// Kling Image 4.0 Long makes one long page: product photos (`init`) make
    /// "ecommerce 为电商详情页（搭配 refer_image 商品参考图）", anything else "webpage 为网页设计
    /// （支持 style_refer_image 风格参考图与 subject_refer_image 主体参考图）". `length` counts
    /// "仅 `skill=ecommerce` 生效".
    #[tokio::test]
    async fn kling_image_4_long_picks_its_page_from_the_images() {
        let id = "tokenhub/kling-image-v4-long";
        let at = "/wand/kling-image/long-image-generation";
        let submit = json!({ "code": 0, "data": { "id": "kl", "status": "submitted" } });
        let done = || Some(("/wand/kling-image/tasks/kl", json!({ "code": 0, "data": [{ "id": "kl", "status": "succeeded", "outputs": [{ "type": "image", "url": "{uri}/result/main.png" }] }] })));
        let mut e = extras();
        e.extra = Some(json!({ "length": "short", "skill": "webpage" }));
        let (body, out) = asked(id, at, submit.clone(), done(), &base("a page for @image_1"), &e, &with(vec![image("init")])).await;
        assert_eq!(out.expect("generated").data, PNG);
        assert_eq!(body["settings"], json!({ "skill": "ecommerce", "length": "short", "resolution": "1k" }));
        assert_eq!(body["contents"][1], json!({ "type": "refer_image", "url": GOLDEN, "id": "image_1" }));
        let (body, _) = asked(id, at, submit, done(), &base("a coffee brand's site"), &extras(), &with(vec![image("style"), image("subject")])).await;
        assert_eq!(body["settings"], json!({ "skill": "webpage", "resolution": "1k" }));
        assert_eq!((body["contents"][1]["type"].as_str(), body["contents"][2]["type"].as_str()), (Some("style_refer_image"), Some("subject_refer_image")));
        refused(id, &base("x"), &e, &no_refs(), "ecommerce page").await;
    }

    /// Kling's own page: "8–10 reference images and elements in total: …
    /// non-English-only prompts must not exceed 4,200 characters".
    /// @see <https://kling.ai/document-api/api/image/4-0/image-generation/create-image-generation.md> (2026-12-23)
    #[tokio::test]
    async fn kling_image_4_takes_a_shorter_prompt_with_eight_images_or_more() {
        let id = "tokenhub/kling-image-v4";
        refused(id, &base(&"y".repeat(4201)), &extras(), &with((0..8).map(|_| image("init")).collect()), "at most 4200 characters").await;
        let p = pooled("http://127.0.0.1:9");
        assert!(p.preflight(&ref_schema(id), &base(&"y".repeat(4201)), &extras(), &["init"; 7]).is_ok(), "seven images keep the long limit");
    }

    /// MiniMax H3-Image: text at /generation, images at /edits as `image_url`
    /// data URIs; an `area` tier with an optional ratio, or an exact `size`
    /// ("此时不能再传 aspect_ratio 或 area"); the answer's `data[0].url`.
    /// @see <https://cloud.tencent.com/document/product/1823/140911> (2026-12-23)
    #[tokio::test]
    async fn minimax_h3_image_sends_an_area_or_a_size() {
        let id = "tokenhub/minimax-image-h3";
        let answer = json!({ "created": 1, "data": [{ "revised_prompt": "The image is …", "size": "2720x1536", "url": "{uri}/result/main.png" }], "output_format": "jpeg", "tokenhub_usage": { "total_tokens": 15310 } });
        let mut e = extras();
        e.resolution = Some("2K".into());
        e.aspect_ratio = Some("16:9".into());
        e.output_format = Some("webp".into());
        e.extra = Some(json!({ "aigc_watermark": false, "output_compression": 80, "area": "4K", "n": 3 }));
        let (body, out) = asked(id, "/wand/minimax-image/generation", answer.clone(), None, &base("an orange cat"), &e, &no_refs()).await;
        let out = out.expect("generated");
        assert_eq!((out.data.as_slice(), out.metadata.get("revised_prompt")), (PNG, Some(&json!("The image is …"))));
        assert_eq!(
            body,
            json!({ "model": "minimax-image-h3", "prompt": "an orange cat", "response_format": "url", "area": "2K", "aspect_ratio": "16:9", "output_format": "webp", "aigc_watermark": false, "output_compression": 80 })
        );
        let (body, _) = asked("tokenhub/minimax-image-h3-highspeed", "/wand/minimax-image/edits", answer.clone(), None, &base("a beach"), &extras(), &with(vec![image("init"), image("init")])).await;
        assert_eq!((body["model"].as_str(), body["area"].as_str()), (Some("minimax-image-h3-highspeed"), Some("4K")), "the row's 4K, TokenHub's own default");
        let uri = format!("data:image/png;base64,{GOLDEN}");
        assert_eq!(body["images"], json!([{ "image_url": uri }, { "image_url": uri }]));
        let mut e = extras();
        e.size = Some("2720x1536".into());
        let (body, _) = asked(id, "/wand/minimax-image/generation", answer, None, &base("x"), &e, &no_refs()).await;
        assert!(body["size"] == "2720x1536" && body.get("area").is_none(), "{body}");
        e.aspect_ratio = Some("16:9".into());
        refused(id, &base("x"), &e, &no_refs(), "exact size").await;
    }

    /// HiDream-O1: seven sizes, one a ratio ("支持 7 档：2048x2048（1:1）、2304x1728（4:3）…"),
    /// none left to the model ("传 auto 或不传时由模型自适应决定输出尺寸"); the edit model
    /// at its own endpoint, with `images`.
    /// @see <https://cloud.tencent.com/document/product/1823/140689> (2026-12-23)
    #[tokio::test]
    async fn hidream_sends_one_of_its_seven_sizes() {
        use crate::capabilities::schema::{ParamSpec, SizeSpec};
        let (id, at) = ("tokenhub/hidream-image-o1-1.5", "/wand/hidream-image/images/generations");
        let answer = json!({ "created": 1, "data": [{ "item_index": 0, "url": "{uri}/result/main.png" }], "tokenhub_usage": { "total_tokens": 60000 } });
        let (body, out) = asked(id, at, answer.clone(), None, &base("a golden retriever"), &extras(), &no_refs()).await;
        assert_eq!(out.expect("generated").data, PNG);
        assert_eq!(body, json!({ "model": "hidream-image-o1-1.5", "prompt": "a golden retriever" }), "no size: the model picks one");
        let schema = ref_schema(id);
        let Some(ParamSpec::AspectRatio(ratios)) = schema.params.get("aspect_ratio") else { panic!("no aspect_ratio") };
        let Some(ParamSpec::Size(SizeSpec::Enum(sizes))) = schema.params.get("size") else { panic!("no size list") };
        assert_eq!(ratios.allowed.len(), 7);
        for r in &ratios.allowed {
            let mut e = extras();
            e.aspect_ratio = Some(r.clone());
            let (body, _) = asked(id, at, answer.clone(), None, &base("x"), &e, &no_refs()).await;
            let (w, h) = body["size"].as_str().and_then(|s| s.split_once('x')).map(|(w, h)| (w.parse::<u32>().unwrap(), h.parse::<u32>().unwrap())).unwrap_or_else(|| panic!("{r}: {body}"));
            assert!(sizes.values.contains(&(w, h)), "{r} → {w}x{h} is one of the seven");
            let (rw, rh) = r.split_once(':').map(|(a, b)| (a.parse::<u32>().unwrap(), b.parse::<u32>().unwrap())).unwrap();
            assert_eq!(w * rh, h * rw, "{r} → {w}x{h}");
        }
        let mut e = extras();
        e.size = Some("2560x1440".into());
        let edit = "tokenhub/hidream-image-o1-1.5-edit";
        let (body, out) = asked(edit, "/wand/hidream-image/images/edits", answer, None, &base("a red dress"), &e, &with(vec![image("init")])).await;
        out.expect("edited");
        assert_eq!(body, json!({ "model": "hidream-image-o1-1.5-edit", "prompt": "a red dress", "size": "2560x1440", "images": [format!("data:image/png;base64,{GOLDEN}")] }));
        refused(edit, &base("x"), &extras(), &no_refs(), "edits an image").await;
        e.aspect_ratio = Some("16:9".into());
        refused(id, &base("x"), &e, &no_refs(), "a size or an aspect_ratio").await;
    }

    /// Seedream 5.5 speaks the 5.0 rows' shape.
    /// @see <https://cloud.tencent.com/document/product/1823/136609> (2026-12-23)
    #[tokio::test]
    async fn seedream_5_5_speaks_the_same_shape() {
        let mut e = extras();
        e.resolution = Some("2K".into());
        e.background = Some("transparent".into());
        let (body, out) = asked("tokenhub/seedream-image-v5.5", SI, json!({ "data": [{ "b64_json": b64(PNG) }] }), None, &base("a red bicycle"), &e, &no_refs()).await;
        assert_eq!(out.expect("generated").data, PNG);
        assert_eq!(body, json!({ "model": "seedream-image-v5.5", "prompt": "a red bicycle", "response_format": "b64_json", "size": "2K", "background": "transparent" }));
    }

    /// Each async route's tier table maps every declared tier to the vendor's spelling.
    #[test]
    fn every_async_tier_is_one_of_the_vendors() {
        use crate::capabilities::schema::ParamSpec;
        for id in ["tokenhub/kling-image-v3", "tokenhub/kling-image-o1", "tokenhub/kling-image-v3-omni", "tokenhub/kling-image-v4", "tokenhub/vidu-image-q2"] {
            let Some(ParamSpec::String(tiers)) = ref_schema(id).params.get("resolution").cloned() else { panic!("{id}") };
            for t in &tiers.enum_values {
                let wire = async_tier(id, t).unwrap_or_else(|| panic!("{id}: no wire tier for {t}"));
                assert!(["1k", "2k", "4k", "1080p", "2K", "4K"].contains(&wire), "{id}: {t} → {wire}");
            }
        }
        assert_eq!(async_tier("tokenhub/kling-image-o1", "4K"), None, "4K is v3-omni's only");
    }

    /// Every TokenHub image row resolves to an endpoint; nothing else does.
    #[test]
    fn every_tokenhub_image_row_has_an_endpoint() {
        let mut p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        p.pop();
        p.push("models");
        let reg = crate::capabilities::CapabilityRegistry::from_dir(&p).expect("load");
        let rows: Vec<_> = reg.for_provider("tokenhub").filter(|m| m.media_type == crate::capabilities::MediaType::Image).collect();
        assert!(!rows.is_empty());
        for m in rows {
            assert!(route(&m.id).is_some(), "{} has no endpoint", m.id);
        }
        assert!(route("tokenhub/hy-image-v3").is_none(), "retired 2026-11-12, not carried");
        assert!(route("tokenhub/seedream-image-v5.0-lite").is_none(), "retires 2026-11-24, not carried");
    }

    /// A failure frame ("仅失败终态帧才带，OpenAI 风格 {type, code, message, request_id}")
    /// and the documented refusals (422 moderation) end the call with the
    /// vendor's reason, not sent again; a 429 or 500 may be sent again.
    #[tokio::test]
    async fn a_failure_frame_or_a_refusal_names_the_vendors_reason() {
        let server = MockServer::start().await;
        Mock::given(method("POST")).and(path(PATH)).and(header("authorization", "Bearer th-pooled"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id": "abc123", "object": "image.chat.completion.chunk", "round": 0,
                "choices": [{ "index": 0, "delta": {}, "finish_reason": "error" }],
                "error": { "type": "invalid_request_error", "code": "content_filter", "message": "input moderation rejected", "request_id": "x" }
            })))
            .mount(&server).await;
        let p = pooled(&server.uri());
        match p.generate(&ref_schema(ID), &base("x"), &extras(), &no_refs()).await {
            Err(ProviderError::RequestFailed { message, retryable: false, .. }) => {
                assert!(message.contains("content_filter") && message.contains("input moderation rejected"), "{message}");
            }
            other => panic!("{other:?}"),
        }
        for (status, retryable) in [(422, false), (401, false), (429, true), (500, true)] {
            server.reset().await;
            Mock::given(method("POST")).and(path(PATH))
                .respond_with(ResponseTemplate::new(status).set_body_json(json!({ "error": { "code": "1300", "message": "Trigger the platform strategy" } })))
                .mount(&server).await;
            let err = p.generate(&ref_schema(ID), &base("x"), &extras(), &no_refs()).await.expect_err("failed");
            assert_eq!(err.is_retryable(), retryable, "HTTP {status}: {err:?}");
            assert!(err.to_string().contains("Trigger the platform strategy"), "HTTP {status}: {err}");
        }
    }

    /// `extra` adds the endpoint's own fields (footnote, use_search_tool) and
    /// cannot replace one litegen sets.
    #[tokio::test]
    async fn extra_adds_fields_but_cannot_replace_what_litegen_sets() {
        let server = vendor().await;
        let mut e = extras();
        e.extra = Some(json!({ "model": "hy-image-v3", "messages": [], "size": "512x512", "footnote": "litegen", "use_search_tool": { "value": true } }));
        pooled(&server.uri()).generate(&ref_schema(ID), &base("a fox"), &e, &no_refs()).await.expect("generated");
        let body = sent_body(&server).await;
        assert_eq!(body["model"], "hy-image-v3.5-preview");
        assert_eq!(body["messages"][0]["content"][0]["text"], "a fox");
        assert!(body.get("size").is_none(), "{body}");
        assert_eq!(body["footnote"], "litegen");
        assert_eq!(body["use_search_tool"], json!({ "value": true }));
    }

    /// TokenHub's three adapters check a key by listing the models: "未携带认证信息或
    /// API KEY 无效时，接口将返回 HTTP 401 错误".
    /// @see <https://cloud.tencent.com/document/product/1823/130078> (2026-12-23) — `GET /v1/models`
    /// @see <https://cloud.tencent.com/document/product/1823/131595> (2026-12-23) — the error codes
    #[tokio::test]
    async fn a_key_is_checked_by_listing_models() {
        use crate::providers::key_check::testing::{answer, image, mesh, reads, video};
        use crate::providers::KeyVerdict::*;
        let error = |code: &str, message: &str| json!({ "error": { "type": "gateway_error", "code": code, "message": message, "request_id": "r" } });
        reads(
            &[
                image::<TokenHubImageProvider>(),
                video::<crate::providers::video::tokenhub::TokenHubVideoProvider>(),
                mesh::<crate::providers::model3d::tokenhub::TokenHubModel3dProvider>(),
            ],
            "GET /models",
            ("authorization", "Bearer the-key"),
            &[
                (answer(200, json!({ "object": "list", "data": [{ "id": "hy4", "object": "model", "name": "hy4", "created": 1783267200, "status": "online" }] })), Accepted, ""),
                // What a made-up key got on 2026-12-23.
                (
                    answer(401, json!({ "error": { "type": "authentication_error", "code": "401002", "message": "The API Key does not exist or signature verification failed. Please check whether the API Key is correct. See: https://console.cloud.tencent.com/tokenhub/apikey", "message_zh": "API Key 不存在或签名校验失败，请检查 API Key 是否正确，查看链接：https://console.cloud.tencent.com/tokenhub/apikey", "source": "gateway", "request_id": "r" } })),
                    Refused,
                    "The API Key does not exist",
                ),
                (answer(402, error("403004", "The account associated with the API Key is in arrears")), Accepted, "no credit"),
                (answer(403, error("403005", "Source IP 203.0.113.9 is not in the API Key allowlist.")), Refused, "allowlist"),
            ],
        )
        .await;
    }
}
