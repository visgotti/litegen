use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use reqwest::multipart::{Form, Part};
use reqwest::Client;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::time::Duration;

use crate::capabilities::ModelSchema;
use crate::proxy::materializer::{base64_data_uri, strip_data_prefix, MaterializedRef, MaterializedRefForm, MaterializedRequest};
use crate::providers::auth::{AuthSpec, ProviderCredentials};
use crate::providers::key_check::{KeyCheck, KeyVerdict, Question};
use crate::providers::{
    build_cost_estimate, ApiKeyPool, BaseGenerationRequest, CancelOutcome, GenerationOutput, ImageExtras, ImageJobPoll, ImageProvider,
    ProviderError, ProviderInstanceConfig, VideoSource,
};
use crate::types::*;

// ─── Model Studio: the host, the key and the answers ────────────────────────
//
// What the image and video adapters share.

/// A region of Alibaba Cloud Model Studio (DashScope, Bailian). "Each region
/// has its own access domain, API Key, and model list, which cannot be used
/// across regions."
/// @see <https://www.alibabacloud.com/help/en/model-studio/regions> (2026-12-23)
struct Region {
    id: &'static str,
    /// The host its workspaces share, where there is one: it "Accepts an API
    /// Key from any workspace in the same region". (The regions page calls
    /// Virginia's "Not supported", the base URL page lists it, and it answers.)
    /// @see <https://www.alibabacloud.com/help/en/model-studio/base-url> (2026-12-23)
    shared: Option<&'static str>,
    /// It keeps a file for a request, on that host: "This feature is available
    /// in the Singapore and China (Beijing) regions."
    /// @see <https://www.alibabacloud.com/help/en/model-studio/get-temporary-file-url> (2026-12-23)
    keeps_files: bool,
}

/// Singapore first: the international region is the default, and the one the
/// catalog's prices are from.
const REGIONS: [Region; 6] = [
    Region { id: "ap-southeast-1", shared: Some("https://dashscope-intl.aliyuncs.com"), keeps_files: true },
    Region { id: "cn-beijing", shared: Some("https://dashscope.aliyuncs.com"), keeps_files: true },
    Region { id: "cn-hongkong", shared: Some("https://cn-hongkong.dashscope.aliyuncs.com"), keeps_files: false },
    Region { id: "us-east-1", shared: Some("https://dashscope-us.aliyuncs.com"), keeps_files: false },
    Region { id: "eu-central-1", shared: None, keeps_files: false },
    Region { id: "ap-northeast-1", shared: None, keeps_files: false },
];

/// The credential field naming the workspace a key belongs to
/// (`DASHSCOPE_WORKSPACE`). It is part of the credential, so an org's own key
/// is never sent to the operator's workspace, whose host "Requires an API Key
/// that belongs to the target workspace".
const WORKSPACE_FIELD: &str = "workspace_id";

/// `GET /models` lists what a key's region serves, for nothing.
/// @see <https://www.alibabacloud.com/help/en/model-studio/list-models> (2026-12-23)
/// @see <https://www.alibabacloud.com/help/en/model-studio/error-code> (2026-12-23) —
///   Arrearage: "The Alibaba Cloud account that owns the API Key has an overdue payment"
const KEY_QUESTION: Question = Question::get("Alibaba", "/models?page_no=1&page_size=1", |answer| match answer.body["code"].as_str() {
    Some("Arrearage") => Some(answer.no_credit()),
    _ => None,
});

/// The config, the key pool and the client of an Alibaba adapter, and from
/// them where each call goes.
///
/// @see <https://www.alibabacloud.com/help/en/model-studio/manage-asynchronous-tasks> (2026-12-23) — tasks
pub(crate) struct ModelStudio {
    config: Option<ProviderInstanceConfig>,
    key_pool: Option<ApiKeyPool>,
    auth: AuthSpec,
    client: Client,
    timeout: Duration,
    /// Sends a file to the storage address Alibaba's answer names. It connects
    /// only to public addresses, follows no redirect, and carries no key and
    /// none of the operator's headers.
    pub(crate) uploads: Client,
    /// Whether that address must be a public one before anything is sent (an
    /// IP literal never reaches the client's resolver). Tests turn it off.
    pub(crate) public_uploads_only: bool,
}

/// `X-DashScope-Async: enable`: queue the call as a task.
const QUEUED: (&str, &str) = ("X-DashScope-Async", "enable");
/// "you must explicitly add the parameter `X-DashScope-OssResourceResolve:
/// enable`" to a call that names a stored file.
const READS_FILES: (&str, &str) = ("X-DashScope-OssResourceResolve", "enable");

impl ModelStudio {
    pub(crate) fn new(timeout: Duration) -> Self {
        Self {
            config: None,
            key_pool: None,
            auth: AuthSpec::bearer(),
            client: crate::providers::api_client(timeout, &Default::default()),
            timeout,
            uploads: crate::util::ssrf::public_only_upload_client(Duration::from_secs(300)),
            public_uploads_only: true,
        }
    }

    pub(crate) fn configure(&mut self, config: ProviderInstanceConfig) {
        if !config.api_keys.is_empty() {
            self.key_pool = Some(ApiKeyPool::shared(config.api_keys.clone()));
        }
        self.client = crate::providers::api_client(self.timeout, &config.extra_headers);
        self.config = Some(config);
    }

    pub(crate) fn is_configured(&self) -> bool {
        self.config.as_ref().is_some_and(|c| self.auth.is_satisfied_by(&c.credentials) || self.key_pool.is_some())
    }

    /// `native`, or the id the operator mapped the row to.
    pub(crate) fn wire_model<'a>(&'a self, row: &str, native: &'a str) -> &'a str {
        crate::providers::wire_model(self.config.as_ref(), row, native)
    }

    fn creds(&self) -> Result<ProviderCredentials, ProviderError> {
        let base = self.config.as_ref().map(|c| c.credentials.clone()).ok_or_else(|| ProviderError::NotConfigured("alibaba".into()))?;
        Ok(match &self.key_pool {
            Some(pool) => base.with_api_key(pool.next().to_string()),
            None => base,
        })
    }

    /// The operator's `api_base`, which wins over region and workspace.
    fn own_base(&self) -> Option<&str> {
        self.config.as_ref().and_then(|c| given(c.api_base.as_deref()))
    }

    /// The region a credential's key is for.
    fn region(creds: &ProviderCredentials) -> Result<&'static Region, ProviderError> {
        let Some(id) = given(creds.region.as_deref()) else { return Ok(&REGIONS[0]) };
        REGIONS.iter().find(|r| r.id.eq_ignore_ascii_case(id)).ok_or_else(|| {
            let known: Vec<&str> = REGIONS.iter().map(|r| r.id).collect();
            ProviderError::NotConfigured(format!("alibaba: '{id}' is not a Model Studio region. They are {}", known.join(", ")))
        })
    }

    /// Where a call with `creds` goes: the operator's `api_base`, else the
    /// credential's workspace on its region's gateway, else the host the
    /// region's workspaces share. Region and workspace become part of a host
    /// name, and an org's credential brings its own: the one must be on the
    /// list, the other a single DNS label.
    fn api_base(&self, creds: &ProviderCredentials) -> Result<String, ProviderError> {
        if let Some(base) = self.own_base() {
            return Ok(base.trim_end_matches('/').to_string());
        }
        let region = Self::region(creds)?;
        match (given(creds.extra.get(WORKSPACE_FIELD).map(String::as_str)), region.shared) {
            (Some(workspace), _) if is_host_label(workspace) => Ok(format!("https://{workspace}.{}.maas.aliyuncs.com/api/v1", region.id)),
            (Some(_), _) => Err(ProviderError::NotConfigured(
                "alibaba: workspace_id must be a workspace's ID as the Model Studio console shows it (letters, digits and hyphens)".into(),
            )),
            (None, Some(host)) => Ok(format!("{host}/api/v1")),
            (None, None) => Err(ProviderError::NotConfigured(format!("alibaba: {} is reached through the key's workspace. {NAME_WORKSPACE}", region.id))),
        }
    }

    /// Refuse a call for `model`, which no shared host serves, when the
    /// credential names no workspace. An `api_base` is the operator's to know.
    pub(crate) fn needs_workspace(&self, model: &str) -> Result<(), ProviderError> {
        let named = self.config.as_ref().and_then(|c| given(c.credentials.extra.get(WORKSPACE_FIELD).map(String::as_str)));
        if self.own_base().is_some() || named.is_some() {
            return Ok(());
        }
        Err(ProviderError::NotConfigured(format!("alibaba serves {model} only on the key's own workspace host. {NAME_WORKSPACE}")))
    }

    async fn send(&self, request: reqwest::RequestBuilder, creds: &ProviderCredentials, billed: bool) -> Result<reqwest::Response, ProviderError> {
        let request = crate::providers::auth::apply(&self.auth, creds, request)?;
        crate::providers::inject_trace_headers(request).send().await.map_err(|e| ProviderError::RequestFailed {
            message: format!("Alibaba request failed: {e}"),
            status_code: e.status().map(|s| s.as_u16()),
            provider_error: None,
            retryable: !billed || crate::providers::may_resend_after(&e, billed),
        })
    }

    /// `POST {path}`: Model Studio's answer, or with `background` the task it
    /// queued for it (`X-DashScope-Async: enable`).
    pub(crate) async fn post(&self, path: &str, body: &Value, background: bool) -> Result<Value, ProviderError> {
        self.post_as(&self.creds()?, path, body, if background { &[QUEUED] } else { &[] }).await
    }

    async fn post_as(&self, creds: &ProviderCredentials, path: &str, body: &Value, headers: &[(&str, &str)]) -> Result<Value, ProviderError> {
        let mut request = self.client.post(format!("{}{path}", self.api_base(creds)?)).json(body);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        crate::providers::read_vendor_json(self.send(request, creds, true).await?, "Alibaba").await
    }

    /// Queue `body` as a task: its id.
    pub(crate) async fn submit(&self, path: &str, body: &Value) -> Result<String, ProviderError> {
        task_id(self.post(path, body, true).await?)
    }

    /// Queue a task on a clip, whose body `body` makes from the clip's address:
    /// a model takes a video by its address alone, and a clip litegen holds has
    /// none Alibaba can reach in every deployment, so it goes to Model Studio's
    /// own temporary storage first. One key does both, since "API keys of
    /// different primary accounts cannot read files across accounts" and a
    /// pool may hold several.
    pub(crate) async fn submit_on_clip(&self, path: &str, model: &str, clip: &VideoSource, body: impl FnOnce(&str) -> Value) -> Result<String, ProviderError> {
        let creds = self.creds()?;
        let address = self.store(&creds, model, clip).await?;
        task_id(self.post_as(&creds, path, &body(&address), &[QUEUED, READS_FILES]).await?)
    }

    /// Put a clip in Model Studio's temporary storage, where `model` alone can
    /// read it, on this account alone, for 48 hours: `oss://{key}`. `GET
    /// /uploads?action=getPolicy` answers a form to fill in, and where to POST
    /// it. Neither call bills, so either may be made again.
    ///
    /// The storage address comes from an answer, so it must be public before
    /// anything is sent there. The form is a credential: it is in no error.
    ///
    /// @see <https://www.alibabacloud.com/help/en/model-studio/get-temporary-file-url> (2026-12-23) — Verbatim: "The file
    ///   URL concatenation logic: `oss://` + `key`"
    async fn store(&self, creds: &ProviderCredentials, model: &str, clip: &VideoSource) -> Result<String, ProviderError> {
        let host = match self.own_base() {
            Some(base) => base.trim_end_matches('/').to_string(),
            None => match Self::region(creds)? {
                Region { shared: Some(host), keeps_files: true, .. } => format!("{host}/api/v1"),
                Region { id, .. } => {
                    return Err(ProviderError::InvalidRequest(format!(
                        "alibaba takes a clip by its address, and stores one for a request in ap-southeast-1 and cn-beijing only, not {id}: use a key of one of those"
                    )));
                }
            },
        };
        let request = self.client.get(format!("{host}/uploads")).query(&[("action", "getPolicy"), ("model", model)]);
        let answer = crate::providers::read_vendor_json(self.send(request, creds, false).await?, "Alibaba").await?;
        let policy = &answer["data"];
        let given = |name: &str| given(policy[name].as_str()).ok_or_else(|| failed(format!("Alibaba's upload form has no {name}"), None));
        if let Some(most) = policy["max_file_size_mb"].as_u64().filter(|mb| clip.bytes.len() as u64 > mb.saturating_mul(1_000_000)) {
            return Err(failed(format!("Alibaba stores a clip of at most {most} MB for a request; this one is {} MB", clip.bytes.len().div_ceil(1_000_000)), None));
        }
        let at = given("upload_host")?;
        if self.public_uploads_only {
            use crate::util::ssrf::UrlCheckError;
            crate::util::ssrf::check_public_url(at).await.map_err(|why| {
                let (message, retryable) = match why {
                    UrlCheckError::Lookup(e) => (format!("Alibaba's upload address could not be looked up: {e}"), true),
                    UrlCheckError::Refused(e) => (format!("Alibaba's upload address is not a public one: {e}"), false),
                };
                ProviderError::RequestFailed { message, status_code: None, provider_error: None, retryable }
            })?;
        }
        let format = if clip.content_type.starts_with("video/quicktime") { "mov" } else { "mp4" };
        let key = format!("{}/{}.{format}", given("upload_dir")?.trim_end_matches('/'), uuid::Uuid::new_v4());
        // The file goes last: storage reads no field after it.
        let form = [
            ("OSSAccessKeyId", given("oss_access_key_id")?),
            ("Signature", given("signature")?),
            ("policy", given("policy")?),
            ("x-oss-object-acl", given("x_oss_object_acl")?),
            ("x-oss-forbid-overwrite", given("x_oss_forbid_overwrite")?),
            ("key", key.as_str()),
            ("success_action_status", "200"),
        ]
        .into_iter()
        .fold(Form::new(), |form, (name, value)| form.text(name, value.to_string()));
        let file = Part::stream_with_length(clip.bytes.clone(), clip.bytes.len() as u64)
            .file_name(format!("clip.{format}"))
            .mime_str(if format == "mov" { "video/quicktime" } else { "video/mp4" })
            .map_err(|e| failed(format!("alibaba clip type: {e}"), None))?;
        let sent = self.uploads.post(at).multipart(form.part("file", file)).send().await.map_err(|e| ProviderError::RequestFailed {
            message: format!("Alibaba's storage took no clip: {}", e.without_url()),
            status_code: None,
            provider_error: None,
            retryable: true,
        })?;
        if !sent.status().is_success() {
            return Err(ProviderError::RequestFailed {
                message: format!("Alibaba's storage refused the clip: HTTP {}", sent.status()),
                status_code: Some(sent.status().as_u16()),
                provider_error: None,
                retryable: sent.status().is_server_error(),
            });
        }
        Ok(format!("oss://{key}"))
    }

    /// `GET /tasks/{id}`: a task as it stands.
    pub(crate) async fn task(&self, id: &str) -> Result<Value, ProviderError> {
        let creds = self.creds()?;
        let request = self.client.get(format!("{}/tasks/{id}", self.api_base(&creds)?));
        crate::providers::video::read_poll_json(self.send(request, &creds, false).await?, "alibaba").await
    }

    /// `POST /tasks/{id}/cancel`. "Only tasks in `PENDING` state (queued, not
    /// started) can be canceled"; any other is a 400 `UnsupportedOperation`,
    /// and what became of the task says which kind of no it is.
    /// @see <https://www.alibabacloud.com/help/en/model-studio/manage-asynchronous-tasks> (2026-12-23)
    pub(crate) async fn cancel(&self, id: &str) -> Result<CancelOutcome, ProviderError> {
        let creds = self.creds()?;
        let request = self.client.post(format!("{}/tasks/{id}/cancel", self.api_base(&creds)?));
        match crate::providers::read_vendor_json(self.send(request, &creds, false).await?, "Alibaba").await {
            Ok(_) => Ok(CancelOutcome::Requested),
            Err(ProviderError::RequestFailed { status_code: Some(404), .. }) => Ok(CancelOutcome::NotFound),
            Err(ProviderError::RequestFailed { status_code: Some(400), .. }) => Ok(match task_state(&self.task(id).await?) {
                TaskState::Succeeded | TaskState::Over(_) => CancelOutcome::AlreadyFinished,
                TaskState::Gone => CancelOutcome::NotFound,
                _ => CancelOutcome::Unsupported,
            }),
            Err(e) => Err(e),
        }
    }

    /// Whether Alibaba takes the key. It refuses another region's key exactly
    /// as it refuses a wrong one (`InvalidApiKey`: "Region mismatch: The API
    /// Key and the Base URL belong to different regions"), so a refusal says
    /// where the key was tried.
    /// @see <https://www.alibabacloud.com/help/en/model-studio/error-code> (2026-12-23)
    pub(crate) async fn check_key(&self) -> KeyCheck {
        let creds = self.creds();
        let base = match creds.as_ref().map(|c| self.api_base(c)) {
            Ok(Err(e)) => return KeyCheck::unknown(e.to_string()),
            Ok(Ok(base)) => base,
            Err(_) => String::new(),
        };
        let region = creds.as_ref().ok().filter(|_| self.own_base().is_none()).and_then(|c| Self::region(c).ok());
        let mut check = KEY_QUESTION.ask(&self.client, &base, &self.auth, creds).await;
        if check.verdict == KeyVerdict::Refused {
            let tried = match region {
                Some(region) => format!(", and this one was tried in {}", region.id),
                None => ": api_base must be in the key's".to_string(),
            };
            check.message = format!("{}. A key works in its own region only{tried}", check.message.trim_end_matches('.'));
        }
        check
    }
}

const NAME_WORKSPACE: &str =
    "Name the workspace: DASHSCOPE_WORKSPACE or credentials_extra.workspace_id for the gateway's key, workspace_id beside an organization's";

/// `value`, unless it is blank.
fn given(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|v| !v.is_empty())
}

/// Whether `s` is one DNS label, which can't end a host name and start another.
fn is_host_label(s: &str) -> bool {
    s.len() <= 63 && !s.starts_with('-') && !s.ends_with('-') && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// The task an answer names.
fn task_id(answer: Value) -> Result<String, ProviderError> {
    answer["output"]["task_id"].as_str().filter(|id| !id.is_empty()).map(String::from).ok_or_else(|| {
        failed(format!("Alibaba named no task: {}", words(&answer).unwrap_or_else(|| "its answer has no task_id".into())), Some(answer.clone()))
    })
}

/// A failure of a call Alibaba took: never sent again.
fn failed(message: String, answer: Option<Value>) -> ProviderError {
    ProviderError::RequestFailed { message, status_code: None, provider_error: answer, retryable: false }
}

/// An error in Alibaba's words, `code: message`, from an answer or a task's
/// `output`.
fn words(v: &Value) -> Option<String> {
    let said: Vec<&str> = ["code", "message"].iter().filter_map(|k| given(v[*k].as_str())).collect();
    (!said.is_empty()).then(|| said.join(": "))
}

/// A task's `task_status`: "PENDING: The task is queued. … RUNNING: The task is
/// being processed. … SUCCEEDED … FAILED … CANCELED … UNKNOWN: The task does not
/// exist or its status is unknown."
/// @see <https://www.alibabacloud.com/help/en/model-studio/happywan-video-generation-api-reference> (2026-12-23)
#[derive(Debug, PartialEq)]
pub(crate) enum TaskState {
    Queued,
    Running,
    Succeeded,
    /// Failed or canceled, and why.
    Over(String),
    /// Alibaba doesn't know the task: it keeps one for 24 hours.
    Gone,
    /// A status its docs don't list, or none.
    Undocumented(Option<String>),
}

/// What [`TaskState::Gone`] means for whoever waits on the task.
pub(crate) const GONE: &str = "Alibaba no longer knows this task (UNKNOWN): it keeps one for 24 hours";

pub(crate) fn task_state(answer: &Value) -> TaskState {
    let output = &answer["output"];
    match output["task_status"].as_str() {
        Some("PENDING") => TaskState::Queued,
        Some("RUNNING") => TaskState::Running,
        Some("SUCCEEDED") => TaskState::Succeeded,
        Some("FAILED") => TaskState::Over(words(output).unwrap_or_else(|| "Alibaba gave no reason".into())),
        Some("CANCELED") => TaskState::Over("the task was canceled".into()),
        Some("UNKNOWN") => TaskState::Gone,
        other => TaskState::Undocumented(other.map(String::from)),
    }
}

/// A reference image as Model Studio takes one: a public URL, or
/// `data:{MIME_type};base64,{base64_data}` with the bytes' own type.
pub(crate) fn image_url(image: &MaterializedRef) -> String {
    match &image.form {
        MaterializedRefForm::Url(url) => url.clone(),
        MaterializedRefForm::Base64(data) => base64_data_uri(strip_data_prefix(data), Some("image/png")),
        MaterializedRefForm::MultipartField { bytes, .. } => base64_data_uri(&B64.encode(bytes), Some("image/png")),
    }
}

/// The vendor fields a call sends: the request's, over the defaults its row
/// declares. The row's are always sent, because Alibaba's own differ: it
/// rewrites prompts (`prompt_extend`) and signs HappyHorse's videos
/// (`watermark`) unless told not to.
pub(crate) fn vendor_fields(model: &ModelSchema, extra: Option<&Value>, owned: &[&str]) -> Map<String, Value> {
    let declared = model.extra_allowlist.iter().filter_map(|k| {
        let default = crate::capabilities::pricing::param_default(model.extra_params.get(k)?)?;
        Some((k.clone(), default))
    });
    let asked = crate::providers::extra_fields(extra, |k| owned.contains(&k)).filter(|(_, v)| !v.is_null());
    declared.chain(asked.map(|(k, v)| (k.clone(), v.clone()))).collect()
}

// ─── Images ─────────────────────────────────────────────────────────────────

/// Answered in the call.
const IMAGE_CALL: &str = "/services/aigc/multimodal-generation/generation";
/// The same body, queued as a task.
const IMAGE_TASK: &str = "/services/aigc/image-generation/generation";

/// What litegen sends itself; `extra` can't replace it. Wan's image sets
/// (`enable_sequential`) make and bill several images a call.
const OWNED: &[&str] = &["n", "size", "seed", "negative_prompt", "response_format", "enable_sequential"];

/// How often a queued image is asked about. "Rate limit: 20 QPS per Alibaba
/// Cloud account", every task of the account together.
/// @see <https://www.alibabacloud.com/help/en/model-studio/manage-asynchronous-tasks> (2026-12-23)
const POLL_EVERY: Duration = Duration::from_secs(3);
/// How long, when litegen sets no deadline (the adapter called directly).
const POLL_FOR: Duration = Duration::from_secs(180);

/// Alibaba's image models by the API each speaks. Every one takes
/// `messages` (images, then one text) and `parameters`, and answers with
/// `choices[].message.content[].image`.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Family {
    /// Qwen-Image 2.0, 2.1 and 3.0, called synchronously. Their page also
    /// documents tasks, but the error page says "Some models (such as
    /// `qwen-image-3.0-pro`) do not support asynchronous calls. When this
    /// request header is set, even a single request returns 429."
    /// @see <https://www.alibabacloud.com/help/en/model-studio/qwen-image-generation-and-editing-api-reference> (2026-12-23)
    /// @see <https://www.alibabacloud.com/help/en/model-studio/error-code> (2026-12-23)
    Qwen,
    /// Wan 2.7's image models, run as tasks: "Suitable for time-consuming
    /// tasks."
    /// @see <https://www.alibabacloud.com/help/en/model-studio/wan-image-generation-and-editing-api-reference> (2026-12-23)
    Wan,
    /// Z-Image, text to image only, synchronous only.
    /// @see <https://www.alibabacloud.com/help/en/model-studio/z-image-api-reference> (2026-12-23)
    ZImage,
    /// Vidu's image model, resold; tasks only, at the sizes it lists.
    /// @see <https://www.alibabacloud.com/help/en/model-studio/vidu-image-generation-api-reference> (2026-12-23)
    Vidu,
}

/// A row's id at Alibaba, which is what follows `alibaba/` but for Vidu's, and
/// its API. `None` for a model whose API litegen doesn't speak: refused, never
/// sent to one that would answer something else.
fn vendor_model(row: &str) -> Option<(&str, Family)> {
    let id = row.strip_prefix("alibaba/").unwrap_or(row);
    if id == "vidu-image" {
        return Some(("vidu/vidu-image_reference2image", Family::Vidu));
    }
    let family = [("qwen-image-", Family::Qwen), ("wan2.7-image", Family::Wan), ("z-image-", Family::ZImage)];
    family.into_iter().find(|(prefix, _)| id.starts_with(prefix)).map(|(_, family)| (id, family))
}

/// The pixels of a tier. Wan's: "Total pixels per specification: 1K:
/// 1024*1024, 2K: 2048*2048, 4K: 4096*4096"; Z-Image's sizes come at
/// 1024x1024 and 1536x1536 among others.
/// @see <https://www.alibabacloud.com/help/en/model-studio/wan-image-generation-and-editing-api-reference> (2026-12-23)
/// @see <https://www.alibabacloud.com/help/en/model-studio/z-image-api-reference> (2026-12-23)
fn tier_pixels(tier: &str) -> Option<u64> {
    match tier {
        "1K" => Some(1024 * 1024),
        "1.5K" => Some(1536 * 1536),
        "2K" => Some(2048 * 2048),
        "4K" => Some(4096 * 4096),
        _ => None,
    }
}

/// The largest `width*height` of the shape `w`:`h` within `pixels`, its sides
/// multiples of 16 and at most `side`, and never longer than the 8:1 the
/// models stop at.
fn largest(w: u64, h: u64, pixels: u64, side: u64) -> Option<String> {
    let (long, short) = (w.max(h), w.min(h).max(1));
    let (long, short) = if long > 8 * short { (8, 1) } else { (long, short) };
    let first = ((pixels as f64 * short as f64 / long as f64).sqrt() / 16.0).ceil() as u64 * 16;
    let (l, s) = (1..=first / 16).rev().map(|n| (n * 16 * long / short / 16 * 16, n * 16)).find(|(l, s)| l * s <= pixels && *l <= side)?;
    Some(if w >= h { format!("{l}*{s}") } else { format!("{s}*{l}") })
}

/// A ratio's two sides ("16:9").
fn sides(ratio: &str) -> Option<(u64, u64)> {
    let (w, h) = ratio.split_once(':')?;
    Some((w.trim().parse().ok()?, h.trim().parse().ok()?)).filter(|(w, h)| *w > 0 && *h > 0)
}

/// The shape a request's last image is shown in, which an edit keeps: "The
/// aspect ratio of the output image is based on the last image."
/// @see <https://www.alibabacloud.com/help/en/model-studio/qwen-image-edit-api> (2026-12-23)
fn last_shape(images: &[MaterializedRef]) -> Option<(u64, u64)> {
    let bytes = match &images.last()?.form {
        MaterializedRefForm::Base64(data) => B64.decode(strip_data_prefix(data)).ok()?,
        MaterializedRefForm::MultipartField { bytes, .. } => bytes.to_vec(),
        MaterializedRefForm::Url(_) => return None,
    };
    let (w, h) = crate::util::content::shown_size(&bytes)?;
    Some((w.into(), h.into())).filter(|(w, h)| *w > 0 && *h > 0)
}

/// Vidu's "Supported Image Sizes" of a ratio, at 1K, 2K and 4K.
/// @see <https://www.alibabacloud.com/help/en/model-studio/vidu-image-generation-api-reference> (2026-12-23)
fn vidu_size(tier: &str, ratio: &str) -> Option<&'static str> {
    let sizes = match ratio {
        "1:1" => ["1024*1024", "2048*2048", "2880*2880"],
        "1:2" => ["720*1440", "1088*2160", "1440*2880"],
        "2:1" => ["1440*720", "2160*1088", "2880*1440"],
        "4:3" => ["1024*768", "2736*2048", "3312*2480"],
        "3:4" => ["768*1024", "2048*2736", "2480*3312"],
        "16:9" => ["1920*1088", "2560*1440", "3840*2160"],
        "9:16" => ["1088*1920", "1440*2560", "2160*3840"],
        "3:2" => ["1536*1024", "3072*2048", "3520*2352"],
        "2:3" => ["1024*1536", "2048*3072", "2352*3520"],
        "21:9" => ["1920*816", "2560*1104", "3840*1648"],
        "9:21" => ["816*1920", "1104*2560", "1648*3840"],
        _ => return None,
    };
    ["1K", "2K", "4K"].iter().position(|t| *t == tier).map(|i| sizes[i])
}

/// `size` as Alibaba writes it: the exact size asked, else the tier's (the
/// row's own when none is named) in the ratio asked. Wan then takes the tier
/// itself and keeps its last image's shape, or makes a square; Qwen-Image and
/// Z-Image have no tiers, and left to themselves pick a size, which sets what
/// Qwen-Image 3.0 Pro costs, so theirs is always worked out here.
fn size(family: Family, model: &ModelSchema, extras: &ImageExtras, images: &[MaterializedRef]) -> Option<String> {
    if let Some(size) = extras.size.as_deref() {
        return Some(size.replace(['x', 'X'], "*"));
    }
    let tier = extras.resolution.as_deref().or(model.string_default("resolution"))?;
    if family == Family::Vidu {
        return vidu_size(tier, extras.aspect_ratio.as_deref().unwrap_or("1:1")).map(String::from);
    }
    let ratio = extras.aspect_ratio.as_deref().and_then(sides);
    if family == Family::Wan && ratio.is_none() {
        return Some(tier.to_string());
    }
    let (w, h) = ratio.or_else(|| last_shape(images)).unwrap_or((1, 1));
    // Z-Image: "Range: 512×512 to 2048×2048", read as each side's; Wan's
    // recommended 4K sizes stop there too ("4096*2304" at 16:9).
    let side = match family {
        Family::ZImage => 2048,
        Family::Wan => 4096,
        Family::Qwen | Family::Vidu => u64::MAX,
    };
    largest(w, h, tier_pixels(tier)?, side)
}

/// Alibaba's image models: Qwen-Image, Wan 2.7 and Z-Image, and the Vidu one it
/// resells.
///
/// Verbatim: "POST https://{WorkspaceId}.ap-southeast-1.maas.aliyuncs.com/api/v1/services/aigc/multimodal-generation/generation"
/// Verbatim: "Authenticates the request with a Model Studio API key. Example: Bearer sk-xxxx."
/// @see <https://www.alibabacloud.com/help/en/model-studio/qwen-image-edit-api> (2026-12-23)
pub struct AlibabaImageProvider {
    studio: ModelStudio,
    /// Result downloads: no redirects, so a URL that passed the public-address
    /// check cannot bounce into a private one.
    asset_client: Client,
    /// Whether a result URL must resolve to a public address. Only the tests,
    /// whose mock vendor runs on loopback, turn it off.
    pub(crate) public_assets_only: bool,
    /// [`POLL_EVERY`], but in tests.
    poll_every: Duration,
}

impl AlibabaImageProvider {
    pub fn new() -> Self {
        Self {
            studio: ModelStudio::new(Duration::from_secs(600)),
            asset_client: crate::util::ssrf::public_only_download_client(Duration::from_secs(120), Duration::from_secs(30)),
            public_assets_only: true,
            poll_every: POLL_EVERY,
        }
    }

    fn body(&self, model: &ModelSchema, base: &BaseGenerationRequest, extras: &ImageExtras, images: &[MaterializedRef]) -> Option<Value> {
        let (native, family) = vendor_model(&model.id)?;
        let mut parameters = vendor_fields(model, extras.extra.as_ref(), OWNED);
        // A rewriting mode asks for the rewriting it is a mode of.
        let asked = |k: &str| extras.extra.as_ref().is_some_and(|e| !e[k].is_null());
        if asked("prompt_extend_mode") && !asked("prompt_extend") {
            parameters.insert("prompt_extend".into(), json!(true));
        }
        if let Some(size) = size(family, model, extras, images) {
            parameters.insert("size".into(), json!(size));
        }
        if let Some(seed) = base.seed {
            parameters.insert("seed".into(), json!(seed));
        }
        if let Some(negative) = base.negative_prompt.as_deref() {
            parameters.insert("negative_prompt".into(), json!(negative));
        }
        if family != Family::ZImage {
            parameters.insert("n".into(), json!(1));
        }
        let content: Vec<Value> =
            images.iter().map(|i| json!({ "image": image_url(i) })).chain(std::iter::once(json!({ "text": base.prompt }))).collect();
        Some(json!({
            "model": self.studio.wire_model(&model.id, native),
            "input": { "messages": [{ "role": "user", "content": content }] },
            "parameters": parameters,
        }))
    }

    /// A queued image's answer once it is over.
    async fn wait(&self, id: &str) -> Result<Value, ProviderError> {
        let started = std::time::Instant::now();
        let mut budget = crate::providers::PollBudget::new(POLL_FOR, self.poll_every);
        while budget.next().await {
            let answer = match self.studio.task(id).await {
                Ok(answer) => answer,
                // The task is Alibaba's now, and billed: a poll that failed in
                // passing is asked again.
                Err(e) if e.is_retryable() => continue,
                Err(e) => return Err(e),
            };
            match task_state(&answer) {
                TaskState::Succeeded => return Ok(answer),
                TaskState::Queued | TaskState::Running => {}
                TaskState::Over(why) => return Err(failed(format!("Alibaba image task failed: {why}"), Some(answer))),
                TaskState::Gone => return Err(failed(GONE.into(), Some(answer))),
                TaskState::Undocumented(state) => return Err(super::unknown_state("alibaba", state.as_deref())),
            }
        }
        Err(ProviderError::Timeout { timeout_ms: budget.total_ms(started) })
    }

    /// The image an answer or a finished task holds: a link that works for 24
    /// hours, downloaded now. Z-Image also returns the prompt it used, which
    /// is news when it isn't the `prompt` it was sent.
    async fn finish(&self, answer: &Value, prompt: Option<&str>) -> Result<GenerationOutput, ProviderError> {
        let part = |kind: &str| {
            let mut parts = answer["output"]["choices"].as_array()?.iter().filter_map(|c| c["message"]["content"].as_array()).flatten();
            parts.find_map(|part| given(part[kind].as_str()))
        };
        let url = part("image").ok_or_else(|| {
            failed(format!("Alibaba answered without an image: {}", words(answer).unwrap_or_else(|| "no reason given".into())), Some(answer.clone()))
        })?;
        let data = super::fetch_result(&self.asset_client, url, self.public_assets_only, "alibaba image").await?;
        let content_type = crate::util::content::image_content_type(&data).unwrap_or("image/png").to_string();
        let mut metadata = HashMap::from([("url".to_string(), json!(url))]);
        if let Some(rewritten) = part("text").filter(|text| prompt.is_some_and(|sent| sent.trim() != *text)) {
            metadata.insert("revised_prompt".to_string(), json!(rewritten));
        }
        Ok(GenerationOutput { data, content_type, metadata, more: Vec::new() })
    }
}

impl Default for AlibabaImageProvider {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl ImageProvider for AlibabaImageProvider {
    fn name(&self) -> &str {
        "alibaba"
    }

    fn configure(&mut self, config: ProviderInstanceConfig) {
        self.studio.configure(config);
    }

    fn is_configured(&self) -> bool {
        self.studio.is_configured()
    }

    /// What Alibaba can't make of a request its row takes, refused before
    /// anything is quoted, reserved or sent; `generate` asks it first.
    ///
    /// - A size and a tier or ratio: "Two methods are supported and cannot be
    ///   mixed".
    /// - Wan's largest images from images: "wan2.7-image-pro supports 4K
    ///   resolution only in text-to-image scenarios; image editing and image
    ///   set generation support up to 2K resolution".
    /// - Qwen-Image's agentic rewriting from images: "passing `agent` in an
    ///   image-to-image (I2I) scenario returns a 400 error".
    ///
    /// @see <https://www.alibabacloud.com/help/en/model-studio/wan-image-generation-and-editing-api-reference> (2026-12-23)
    /// @see <https://www.alibabacloud.com/help/en/model-studio/qwen-image-generation-and-editing-api-reference> (2026-12-23)
    fn preflight(&self, model: &ModelSchema, _base: &BaseGenerationRequest, extras: &ImageExtras, roles: &[&str]) -> Result<(), ProviderError> {
        let refuse = |why: &str| Err(ProviderError::InvalidRequest(format!("{}: {why}", model.id)));
        let Some((_, family)) = vendor_model(&model.id) else {
            return Err(ProviderError::ModelNotSupported { model: model.id.clone(), provider: "alibaba".into() });
        };
        if extras.size.is_some() && (extras.resolution.is_some() || extras.aspect_ratio.is_some()) {
            return refuse("send an exact size, or resolution and/or aspect_ratio");
        }
        if !roles.is_empty() && family != Family::Vidu {
            let pixels = extras.size.as_deref().and_then(|s| s.split_once(['x', 'X'])).and_then(|(w, h)| Some(w.parse::<u64>().ok()? * h.parse::<u64>().ok()?));
            if extras.resolution.as_deref() == Some("4K") || pixels.is_some_and(|p| p > 2048 * 2048) {
                return refuse("with images it makes at most 2048x2048 pixels: send resolution 1K or 2K");
            }
            if extras.extra.as_ref().is_some_and(|e| e["prompt_extend_mode"] == "agent") {
                return refuse("prompt_extend_mode agent is for text-to-image only");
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
        let roles: Vec<&str> = materialized.refs.iter().map(|r| r.role.as_str()).collect();
        self.preflight(model, base, extras, &roles)?;
        let body = self
            .body(model, base, extras, &materialized.refs)
            .ok_or_else(|| ProviderError::ModelNotSupported { model: model.id.clone(), provider: "alibaba".into() })?;
        if !self.resumable(model) {
            return self.finish(&self.studio.post(IMAGE_CALL, &body, false).await?, Some(&base.prompt)).await;
        }
        let id = self.studio.submit(IMAGE_TASK, &body).await?;
        // Accepted: from here on a failure must not re-send the job (L1).
        extras.vendor_job.record(&id);
        self.finish(&self.wait(&id).await?, Some(&base.prompt)).await
    }

    fn resumable(&self, model: &ModelSchema) -> bool {
        matches!(vendor_model(&model.id), Some((_, Family::Wan | Family::Vidu)))
    }

    /// One look at a queued image, read as `generate`'s own loop reads it.
    async fn poll_job(&self, _model: &str, job: &str, _resume: Option<&Value>) -> Result<ImageJobPoll, ProviderError> {
        match super::poll_once(self.wait(job)).await {
            Ok(Some(task)) => self.finish(&task, None).await.map(ImageJobPoll::Done),
            Ok(None) => Ok(ImageJobPoll::Running),
            Err(e) => super::job_failed(e),
        }
    }

    async fn estimate_cost(&self, model: &ModelSchema, _request: &ImageGenerationRequest) -> Result<CostEstimate, ProviderError> {
        Ok(build_cost_estimate(model.pricing.base_cost_usd, 0.0, CostSource::Estimated, Some(json!({ "model": model.id }))))
    }

    async fn check_key(&self) -> KeyCheck {
        self.studio.check_key().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capabilities::{CapabilityRegistry, MediaType, ParamSpec};
    use crate::proxy::materializer::Cleanup;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, Request, ResponseTemplate};

    fn catalog() -> CapabilityRegistry {
        let mut dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        dir.pop();
        dir.push("models");
        CapabilityRegistry::from_dir(&dir).expect("load models/")
    }

    fn row(id: &str) -> ModelSchema {
        catalog().get(id).unwrap_or_else(|| panic!("no row {id}")).clone()
    }

    /// Configured as a dashboard or BYO credential arrives: a pool, no single
    /// key.
    fn make_provider(api_base: &str) -> AlibabaImageProvider {
        let mut p = AlibabaImageProvider::new();
        p.configure(stored(
            ProviderInstanceConfig { api_base: Some(api_base.to_string()), ..Default::default() },
            json!({ "api_keys": [{ "key": "sk-pooled" }] }),
        ));
        // The mock vendor serves results from loopback.
        p.public_assets_only = false;
        p.poll_every = Duration::from_millis(5);
        p
    }

    fn base(model: &str, prompt: &str) -> BaseGenerationRequest {
        serde_json::from_value(json!({ "model": model, "prompt": prompt })).unwrap()
    }

    fn extras() -> ImageExtras {
        ImageExtras {
            vendor_job: Default::default(),
            size: None, resolution: None, aspect_ratio: None, quality: None, style: None, steps: None, guidance_scale: None, strength: None,
            response_format: "url".to_string(), extra: None, edit: None, views: Vec::new(), output_format: None, background: None,
            expand: None, layout: None, mask_prompt: None, preserve_unmasked: None, feather_px: None, palette: None, directions: None,
        }
    }

    /// An `init` image of `w` × `h`, as its row's `base64` form hands it over.
    fn photo(w: u32, h: u32) -> MaterializedRef {
        let mut png = Vec::new();
        image::RgbImage::new(w, h).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        MaterializedRef { role: "init".into(), form: MaterializedRefForm::Base64(B64.encode(png)), time_s: None }
    }

    fn with(refs: Vec<MaterializedRef>) -> MaterializedRequest {
        MaterializedRequest { refs, cleanup: Cleanup::empty() }
    }

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n-the-image";

    /// `choices[].message.content[].image`, where every one of these models
    /// puts its picture.
    fn choices(server: &MockServer) -> Value {
        json!([{ "finish_reason": "stop", "message": { "role": "assistant", "content": [{ "image": format!("{}/result.png", server.uri()) }] } }])
    }

    /// A Model Studio that answers a call at once and serves the picture.
    async fn answering() -> MockServer {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path(IMAGE_CALL))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "output": { "choices": choices(&server) }, "request_id": "r" })))
            .mount(&server)
            .await;
        Mock::given(method("GET")).and(path("/result.png")).respond_with(ResponseTemplate::new(200).set_body_bytes(PNG)).mount(&server).await;
        server
    }

    /// Have `server` queue task `t-1` and answer each poll with the next of
    /// `polls`, the last one from then on.
    async fn queue_on(server: &MockServer, polls: Vec<ResponseTemplate>) {
        Mock::given(method("POST"))
            .and(path(IMAGE_TASK))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "output": { "task_status": "PENDING", "task_id": "t-1" }, "request_id": "r" })))
            .mount(server)
            .await;
        let last = polls.len() - 1;
        for (i, poll) in polls.into_iter().enumerate() {
            let mock = Mock::given(method("GET")).and(path("/tasks/t-1")).respond_with(poll).with_priority(i as u8 + 1);
            if i < last { mock.up_to_n_times(1).mount(server).await } else { mock.mount(server).await }
        }
        Mock::given(method("GET")).and(path("/result.png")).respond_with(ResponseTemplate::new(200).set_body_bytes(PNG)).mount(server).await;
    }

    fn task(output: Value) -> ResponseTemplate {
        ResponseTemplate::new(200).set_body_json(json!({ "request_id": "r", "output": output }))
    }

    async fn sent(server: &MockServer) -> Vec<Request> {
        server.received_requests().await.unwrap()
    }

    fn body(request: &Request) -> Value {
        serde_json::from_slice(&request.body).unwrap()
    }

    // ─── Model Studio: hosts, keys, tasks ───────────────────────────────────

    fn studio(config: ProviderInstanceConfig) -> ModelStudio {
        let mut s = ModelStudio::new(Duration::from_secs(5));
        s.configure(config);
        s
    }

    /// The config of a credential stored as `v`, over the operator's `base`.
    fn stored(base: ProviderInstanceConfig, v: Value) -> ProviderInstanceConfig {
        base.with_credentials(ProviderCredentials::from_json(&v))
    }

    fn base_of(s: &ModelStudio) -> Result<String, ProviderError> {
        s.api_base(&s.creds()?)
    }

    /// Singapore's shared host unless told otherwise; a region's own shared
    /// host; the workspace's own on its region's gateway; and the operator's
    /// `api_base` over all of them.
    /// @see <https://www.alibabacloud.com/help/en/model-studio/base-url> (2026-12-23)
    #[test]
    fn a_call_goes_to_its_keys_region_and_workspace() {
        for (credential, want) in [
            (json!({ "api_key": "k" }), "https://dashscope-intl.aliyuncs.com/api/v1"),
            (json!({ "api_key": "k", "region": "cn-beijing" }), "https://dashscope.aliyuncs.com/api/v1"),
            (json!({ "api_key": "k", "region": "cn-hongkong" }), "https://cn-hongkong.dashscope.aliyuncs.com/api/v1"),
            (json!({ "api_key": "k", "region": " US-East-1 " }), "https://dashscope-us.aliyuncs.com/api/v1"),
            (json!({ "api_key": "k", "workspace_id": "llm-1a2B" }), "https://llm-1a2B.ap-southeast-1.maas.aliyuncs.com/api/v1"),
            (json!({ "api_key": "k", "workspace_id": "llm-1", "region": "eu-central-1" }), "https://llm-1.eu-central-1.maas.aliyuncs.com/api/v1"),
            (json!({ "api_key": "k", "workspace_id": "  ", "region": "" }), "https://dashscope-intl.aliyuncs.com/api/v1"),
        ] {
            assert_eq!(base_of(&studio(stored(Default::default(), credential.clone()))).unwrap(), want, "{credential}");
        }
        let proxied = ProviderInstanceConfig { api_base: Some("https://proxy.example/api/v1/".into()), ..Default::default() };
        let s = studio(stored(proxied, json!({ "api_key": "k", "region": "somewhere", "workspace_id": "llm-1" })));
        assert_eq!(base_of(&s).unwrap(), "https://proxy.example/api/v1");
    }

    /// Region and workspace come with an org's own credential and become part
    /// of a host name: neither can name another host, and each refusal says
    /// what to set, before anything is sent.
    #[test]
    fn a_region_or_workspace_that_could_name_another_host_is_refused() {
        let long = "w".repeat(64);
        for (field, value, says) in [
            ("region", "evil.example/", "not a Model Studio region"),
            ("region", "us-west-2", "ap-southeast-1, cn-beijing"),
            ("region", "ap-northeast-1", "ap-northeast-1 is reached through the key's workspace"),
            ("workspace_id", "evil.example/#", "letters, digits and hyphens"),
            ("workspace_id", "user@evil", "letters, digits and hyphens"),
            ("workspace_id", "-llm", "letters, digits and hyphens"),
            ("workspace_id", long.as_str(), "letters, digits and hyphens"),
        ] {
            let mut credential = json!({ "api_key": "k" });
            credential[field] = json!(value);
            let err = base_of(&studio(stored(Default::default(), credential))).unwrap_err();
            assert!(matches!(&err, ProviderError::NotConfigured(why) if why.contains(says)), "{field} {value}: {err}");
            assert!(err.before_any_call());
        }
    }

    /// The operator's workspace is a field of the operator's credential: an
    /// org's own key replaces both, so it never goes to a workspace that
    /// "Requires an API Key that belongs to the target workspace".
    /// @see <https://www.alibabacloud.com/help/en/model-studio/base-url> (2026-12-23)
    #[test]
    fn an_orgs_own_key_never_goes_to_the_operators_workspace() {
        let operator = stored(Default::default(), json!({ "api_key": "ours", "workspace_id": "llm-ours" }));
        assert_eq!(base_of(&studio(operator.clone())).unwrap(), "https://llm-ours.ap-southeast-1.maas.aliyuncs.com/api/v1");
        let orgs = stored(operator.clone(), json!({ "api_keys": [{ "key": "theirs" }] }));
        assert_eq!(base_of(&studio(orgs)).unwrap(), "https://dashscope-intl.aliyuncs.com/api/v1");
        let orgs = stored(operator, json!({ "api_keys": [{ "key": "theirs" }], "workspace_id": "llm-theirs", "region": "cn-beijing" }));
        assert_eq!(base_of(&studio(orgs)).unwrap(), "https://llm-theirs.cn-beijing.maas.aliyuncs.com/api/v1");
    }

    /// "PENDING: The task is queued. … UNKNOWN: The task does not exist or its
    /// status is unknown."
    /// @see <https://www.alibabacloud.com/help/en/model-studio/happywan-video-generation-api-reference> (2026-12-23)
    #[test]
    fn a_tasks_status_reads_as_alibaba_documents_it() {
        let state = |output: Value| task_state(&json!({ "request_id": "r", "output": output }));
        assert_eq!(state(json!({ "task_status": "PENDING" })), TaskState::Queued);
        assert_eq!(state(json!({ "task_status": "RUNNING" })), TaskState::Running);
        assert_eq!(state(json!({ "task_status": "SUCCEEDED" })), TaskState::Succeeded);
        let refused = state(json!({ "task_status": "FAILED", "code": "InvalidParameter", "message": "The size is not match xxxxxx" }));
        assert_eq!(refused, TaskState::Over("InvalidParameter: The size is not match xxxxxx".into()));
        assert!(matches!(state(json!({ "task_status": "FAILED" })), TaskState::Over(why) if why.contains("no reason")));
        assert!(matches!(state(json!({ "task_status": "CANCELED" })), TaskState::Over(why) if why.contains("canceled")));
        assert_eq!(state(json!({ "task_status": "UNKNOWN" })), TaskState::Gone);
        assert_eq!(state(json!({ "task_status": "SUSPENDED" })), TaskState::Undocumented(Some("SUSPENDED".into())));
        assert_eq!(state(json!({})), TaskState::Undocumented(None));
    }

    /// The model list is the question, for the image and the video adapter
    /// alike. An overdue account has a good key; a key Alibaba refuses may only
    /// be another region's, which it doesn't say ("Region mismatch: The API Key
    /// and the Base URL belong to different regions"), so the message does.
    /// @see <https://www.alibabacloud.com/help/en/model-studio/list-models> (2026-12-23)
    /// @see <https://www.alibabacloud.com/help/en/model-studio/error-code> (2026-12-23)
    #[tokio::test]
    async fn a_key_is_checked_by_listing_one_model() {
        use crate::providers::key_check::{testing, KeyVerdict::*};
        let error = |status, code: &str, message: &str| testing::answer(status, json!({ "code": code, "message": message, "request_id": "r" }));
        testing::reads(
            &[testing::image::<AlibabaImageProvider>(), testing::video::<crate::providers::video::alibaba::AlibabaVideoProvider>()],
            "GET /models?page_no=1&page_size=1",
            ("authorization", "Bearer the-key"),
            &[
                (testing::answer(200, json!({ "success": true, "output": { "total": 168, "models": [{ "model": "qwen3.8-max" }] } })), Accepted, ""),
                (error(400, "Arrearage", "Access denied, please make sure your account is in good standing."), Accepted, "no credit: Access denied"),
                (error(401, "InvalidApiKey", "Invalid API-key provided."), Refused, "Invalid API-key provided. A key works in its own region only"),
                (error(403, "AccessDenied.Unpurchased", "Access to model denied."), Refused, "Access to model denied."),
                (error(404, "WorkSpaceNotFound", "WorkSpace can not be found."), Unknown, "WorkSpace can not be found."),
                (error(429, "Throttling", "Requests throttling triggered."), Unknown, "HTTP 429"),
            ],
        )
        .await;
    }

    /// With nowhere to ask (a region that needs the workspace), the check says
    /// what to set and asks nobody.
    #[tokio::test]
    async fn a_key_with_no_host_to_ask_is_left_unknown() {
        let check = studio(stored(Default::default(), json!({ "api_key": "k", "region": "eu-central-1" }))).check_key().await;
        assert_eq!(check.verdict, KeyVerdict::Unknown);
        assert!(check.message.contains("DASHSCOPE_WORKSPACE"), "{}", check.message);
        assert!(check.latency_ms.is_none());
    }

    // ─── Images ─────────────────────────────────────────────────────────────

    /// Every image row is sent by its own id (Vidu's by its longer one), to an
    /// API litegen speaks; an id of none is refused.
    #[test]
    fn every_image_row_is_a_model_of_alibabas() {
        let reg = catalog();
        let rows: Vec<&ModelSchema> = reg.for_provider("alibaba").filter(|m| m.media_type == MediaType::Image).collect();
        assert!(rows.len() >= 10, "{} rows", rows.len());
        for m in rows {
            let (native, family) = vendor_model(&m.id).unwrap_or_else(|| panic!("{}: no API", m.id));
            match family {
                Family::Vidu => assert_eq!(native, "vidu/vidu-image_reference2image"),
                _ => assert_eq!(format!("alibaba/{native}"), m.id),
            }
        }
        assert!(vendor_model("alibaba/not-a-model").is_none());
    }

    /// Qwen-Image from text: one synchronous call whose whole body is this,
    /// authorized by the pooled key, then the picture fetched from its link
    /// without it. The prompt goes unrewritten and unsigned, and at the row's
    /// 1K, which is what it was priced at.
    /// @see <https://www.alibabacloud.com/help/en/model-studio/qwen-image-generation-and-editing-api-reference> (2026-12-23)
    #[tokio::test]
    async fn qwen_image_makes_one_image_in_the_call() {
        let server = answering().await;
        let id = "alibaba/qwen-image-3.0-pro";
        let mut request = base(id, "a menu for a tea house");
        request.seed = Some(7);
        request.negative_prompt = Some("blurry".into());
        let out = make_provider(&server.uri()).generate(&row(id), &request, &extras(), &with(vec![])).await.unwrap();
        assert_eq!((out.data.as_slice(), out.content_type.as_str()), (PNG, "image/png"));

        let requests = sent(&server).await;
        assert_eq!(requests.len(), 2, "the call and the download");
        assert_eq!(requests[0].headers["authorization"], "Bearer sk-pooled");
        assert!(!requests[0].headers.contains_key("x-dashscope-async"), "qwen-image-3.0-pro answers 429 to it");
        assert_eq!(
            body(&requests[0]),
            json!({
                "model": "qwen-image-3.0-pro",
                "input": { "messages": [{ "role": "user", "content": [{ "text": "a menu for a tea house" }] }] },
                "parameters": { "n": 1, "size": "1024*1024", "seed": 7, "negative_prompt": "blurry", "prompt_extend": false, "watermark": false },
            })
        );
        assert!(!requests[1].headers.contains_key("authorization"), "the link needs no key");
    }

    /// An edit sends its images in order, then the one text, and keeps the last
    /// image's shape at the tier: "The aspect ratio of the output image is based
    /// on the last image."
    /// @see <https://www.alibabacloud.com/help/en/model-studio/qwen-image-edit-api> (2026-12-23)
    #[tokio::test]
    async fn an_edit_keeps_the_last_images_shape() {
        let server = answering().await;
        let id = "alibaba/qwen-image-2.1-turbo";
        let refs = vec![photo(400, 400), photo(1600, 900)];
        make_provider(&server.uri()).generate(&row(id), &base(id, "put the cat on the sofa"), &extras(), &with(refs)).await.unwrap();
        let sent = body(&sent(&server).await[0]);
        let content = sent["input"]["messages"][0]["content"].as_array().unwrap();
        assert_eq!(content.len(), 3);
        assert!(content[..2].iter().all(|c| c["image"].as_str().is_some_and(|u| u.starts_with("data:image/png;base64,"))), "{sent}");
        assert_eq!(content[2], json!({ "text": "put the cat on the sofa" }));
        assert_eq!(sent["parameters"]["size"], "1360*768");
    }

    /// A phone stores a portrait on its side with a note to turn it: an edit of
    /// one keeps the shape people see.
    #[test]
    fn an_edit_of_a_phones_portrait_stays_a_portrait() {
        let mut jpeg = Vec::new();
        image::GrayImage::new(1600, 900).write_to(&mut std::io::Cursor::new(&mut jpeg), image::ImageFormat::Jpeg).unwrap();
        // An Exif segment with one tag, Orientation (0x0112) = 6: turn it a quarter clockwise.
        let exif = b"Exif\0\0MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";
        let segment = [&[0xFF, 0xE1][..], &(exif.len() as u16 + 2).to_be_bytes(), exif].concat();
        let turned = [&jpeg[..2], &segment, &jpeg[2..]].concat();
        for (stored, want) in [(jpeg, "1360*768"), (turned, "768*1360")] {
            let image = MaterializedRef { role: "init".into(), form: MaterializedRefForm::Base64(B64.encode(stored)), time_s: None };
            assert_eq!(size(Family::Qwen, &row("alibaba/qwen-image-3.0"), &extras(), &[image]).as_deref(), Some(want));
        }
    }

    /// A size as asked, a ratio at its tier, and no shape a model can't make:
    /// every tier and ratio every row offers lands inside its documented
    /// pixels, sides and 8:1, on the price tier it is quoted at.
    #[test]
    fn every_size_sent_is_one_its_model_makes() {
        let mut exact = extras();
        exact.size = Some("1536x1024".into());
        assert_eq!(size(Family::Qwen, &row("alibaba/qwen-image-3.0"), &exact, &[]).as_deref(), Some("1536*1024"));
        // An input of 10:1, "the ratio of the long side to the short side must
        // not exceed 10:1", still comes back at most 8:1; and an image whose
        // header says nothing gives a square.
        assert_eq!(size(Family::Qwen, &row("alibaba/qwen-image-3.0"), &extras(), &[photo(1000, 100)]).as_deref(), Some("2816*352"));
        let unreadable = MaterializedRef { role: "init".into(), form: MaterializedRefForm::Base64(B64.encode(b"HEIC")), time_s: None };
        assert_eq!(size(Family::Qwen, &row("alibaba/qwen-image-3.0"), &extras(), &[unreadable]).as_deref(), Some("1024*1024"));

        let reg = catalog();
        for m in reg.for_provider("alibaba").filter(|m| m.media_type == MediaType::Image) {
            let family = vendor_model(&m.id).unwrap().1;
            let Some(ParamSpec::String(tiers)) = m.params.get("resolution") else { panic!("{}: no tiers", m.id) };
            let Some(ParamSpec::AspectRatio(ratios)) = m.params.get("aspect_ratio") else { panic!("{}: no ratios", m.id) };
            let bounds = match m.params.get("size") {
                Some(ParamSpec::Size(crate::capabilities::schema::SizeSpec::Freeform(bounds))) => Some(bounds),
                _ => None,
            };
            // Only Vidu's model takes no size but the ones it lists.
            assert_eq!(bounds.is_none(), family == Family::Vidu, "{}", m.id);
            for tier in &tiers.enum_values {
                for ratio in &ratios.allowed {
                    let asked = ImageExtras { resolution: Some(tier.clone()), aspect_ratio: Some(ratio.clone()), ..extras() };
                    let made = size(family, m, &asked, &[]).unwrap_or_else(|| panic!("{} {tier} {ratio}: no size", m.id));
                    let (w, h) = made.split_once('*').map(|(w, h)| (w.parse::<u64>().unwrap(), h.parse::<u64>().unwrap())).unwrap();
                    let (rw, rh) = sides(ratio).unwrap();
                    let off = (w as f64 / h as f64) / (rw as f64 / rh as f64);
                    assert!((0.98..1.02).contains(&off), "{} {tier} {ratio}: {made}", m.id);
                    let Some(bounds) = bounds else { continue };
                    assert!((bounds.min_width as u64..=bounds.max_width as u64).contains(&w) && (bounds.min_height as u64..=bounds.max_height as u64).contains(&h), "{} {made}", m.id);
                    assert!(w * h >= bounds.min_pixels.unwrap_or(0) && w * h <= bounds.max_pixels.unwrap_or(u64::MAX), "{} {made}", m.id);
                    // "area ≤ 2,250,000 is `qima_output_1k`".
                    if family == Family::Qwen {
                        assert_eq!(w * h > 2_250_000, tier == "2K", "{} {tier} {ratio}: {made}", m.id);
                    }
                }
            }
        }
        // Many are the very sizes Alibaba's pages recommend for the shape.
        for (family, ratio, tier, want) in [
            (Family::Wan, "16:9", "4K", "4096*2304"), (Family::Wan, "3:4", "4K", "3072*4096"), (Family::ZImage, "16:9", "1.5K", "2048*1152"),
            (Family::ZImage, "3:2", "1.5K", "1872*1248"), (Family::ZImage, "2:3", "1K", "832*1248"),
        ] {
            let asked = ImageExtras { resolution: Some(tier.into()), aspect_ratio: Some(ratio.into()), ..extras() };
            assert_eq!(size(family, &row("alibaba/z-image-turbo"), &asked, &[]).as_deref(), Some(want), "{family:?} {ratio} {tier}");
        }
    }

    /// The extras a row offers replace its defaults, a rewriting mode turns the
    /// rewriting on, and no extra stands in for what litegen sends: the count it
    /// bills, the size it priced, or a link instead of a set of images.
    #[tokio::test]
    async fn extras_replace_the_rows_defaults_and_nothing_litegen_sends() {
        let server = answering().await;
        let id = "alibaba/qwen-image-3.0";
        let mut asked = extras();
        asked.extra = Some(json!({
            "watermark": true, "prompt_extend_mode": "agent", "enable_thinking": false,
            "n": 6, "size": "2048*2048", "response_format": "b64_json", "enable_sequential": true, "callback_url": "https://attacker.example",
        }));
        make_provider(&server.uri()).generate(&row(id), &base(id, "x"), &asked, &with(vec![])).await.unwrap();
        assert_eq!(
            body(&sent(&server).await[0])["parameters"],
            json!({ "n": 1, "size": "1024*1024", "watermark": true, "prompt_extend": true, "prompt_extend_mode": "agent", "enable_thinking": false })
        );
    }

    /// Z-Image makes one image and has no count to say so, and returns the
    /// prompt it used: news only when it rewrote it.
    /// @see <https://www.alibabacloud.com/help/en/model-studio/z-image-api-reference> (2026-12-23)
    #[tokio::test]
    async fn z_image_returns_the_prompt_it_rewrote() {
        let id = "alibaba/z-image-turbo";
        for (rewrite, text, revised) in [(false, "a cat", None), (true, "A ginger cat in soft light", Some("A ginger cat in soft light"))] {
            let server = MockServer::start().await;
            let mut picture = choices(&server);
            picture[0]["message"]["content"].as_array_mut().unwrap().push(json!({ "text": text }));
            Mock::given(method("POST"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "output": { "choices": picture } })))
                .mount(&server)
                .await;
            Mock::given(method("GET")).respond_with(ResponseTemplate::new(200).set_body_bytes(PNG)).mount(&server).await;
            let mut asked = extras();
            asked.aspect_ratio = Some("16:9".into());
            asked.extra = Some(json!({ "prompt_extend": rewrite }));
            let out = make_provider(&server.uri()).generate(&row(id), &base(id, "a cat"), &asked, &with(vec![])).await.unwrap();
            assert_eq!(body(&sent(&server).await[0])["parameters"], json!({ "size": "1360*768", "prompt_extend": rewrite }));
            assert_eq!(out.metadata.get("revised_prompt").and_then(Value::as_str), revised);
        }
    }

    /// Wan 2.7 runs as a task: queued with the header that says so, its id kept
    /// before the wait, asked about until it is done, a poll that failed in
    /// passing included. Its tier goes as it is, and keeps the last image's
    /// shape or makes a square.
    /// @see <https://www.alibabacloud.com/help/en/model-studio/wan-image-generation-and-editing-api-reference> (2026-12-23)
    #[tokio::test]
    async fn wan_images_are_queued_and_waited_for() {
        let server = MockServer::start().await;
        let done = json!({ "task_status": "SUCCEEDED", "choices": choices(&server) });
        queue_on(&server, vec![task(json!({ "task_status": "PENDING" })), ResponseTemplate::new(503), task(json!({ "task_status": "RUNNING" })), task(done)]).await;
        let id = "alibaba/wan2.7-image-pro";
        let asked = extras();
        let out = make_provider(&server.uri()).generate(&row(id), &base(id, "a boat"), &asked, &with(vec![photo(64, 64)])).await.unwrap();
        assert_eq!(out.data, PNG);
        assert_eq!(asked.vendor_job.get().as_deref(), Some("t-1"));

        let requests = sent(&server).await;
        assert_eq!(requests.iter().filter(|r| r.url.path() == "/tasks/t-1").count(), 4);
        assert!(requests[..5].iter().all(|r| r.headers["authorization"] == "Bearer sk-pooled"));
        assert_eq!(requests[0].headers["x-dashscope-async"], "enable");
        let sent = body(&requests[0]);
        assert_eq!(sent["parameters"], json!({ "n": 1, "size": "2K", "thinking_mode": true, "watermark": false }));
        assert_eq!(sent["input"]["messages"][0]["content"][1], json!({ "text": "a boat" }));
    }

    /// A finished task's image is downloaded; a failed, canceled or forgotten
    /// one ends the call with Alibaba's reason, never to be sent again; and one
    /// look at a job reads the same answers.
    #[tokio::test]
    async fn a_wan_task_ends_with_its_image_or_its_reason() {
        let id = "alibaba/wan2.7-image";
        for (output, says) in [
            (json!({ "task_status": "FAILED", "code": "DataInspectionFailed", "message": "Output data may contain inappropriate content." }), "DataInspectionFailed: Output data"),
            (json!({ "task_status": "CANCELED" }), "canceled"),
            (json!({ "task_status": "UNKNOWN" }), "24 hours"),
            (json!({ "task_status": "SUCCEEDED", "choices": [] }), "without an image"),
        ] {
            let server = MockServer::start().await;
            queue_on(&server, vec![task(output.clone())]).await;
            let p = make_provider(&server.uri());
            match p.poll_job(id, "t-1", None).await {
                Ok(ImageJobPoll::Failed(why)) => assert!(why.contains(says), "{output}: {why}"),
                Err(e) if output["task_status"] == "SUCCEEDED" => assert!(e.to_string().contains(says) && !e.is_retryable(), "{e}"),
                other => panic!("{output}: {other:?}"),
            }
        }
        let server = MockServer::start().await;
        let done = task(json!({ "task_status": "SUCCEEDED", "choices": choices(&server) }));
        queue_on(&server, vec![done]).await;
        match make_provider(&server.uri()).poll_job(id, "t-1", None).await {
            Ok(ImageJobPoll::Done(out)) => assert_eq!(out.data, PNG),
            other => panic!("{other:?}"),
        }
    }

    /// Vidu's model, resold: a task like Wan's, by its own long id, at the size
    /// it lists for the tier and ratio, given its images as links.
    /// @see <https://www.alibabacloud.com/help/en/model-studio/vidu-image-generation-api-reference> (2026-12-23)
    #[tokio::test]
    async fn vidus_image_model_is_a_task_at_a_listed_size() {
        let server = MockServer::start().await;
        queue_on(&server, vec![task(json!({ "task_status": "SUCCEEDED", "finished": true, "choices": choices(&server) }))]).await;
        let id = "alibaba/vidu-image";
        let mut asked = extras();
        (asked.resolution, asked.aspect_ratio) = (Some("4K".into()), Some("16:9".into()));
        let link = MaterializedRef { role: "init".into(), form: MaterializedRefForm::Url("https://cdn/menu.png".into()), time_s: None };
        let out = make_provider(&server.uri()).generate(&row(id), &base(id, "a poster"), &asked, &with(vec![link])).await.unwrap();
        assert_eq!((out.data.as_slice(), asked.vendor_job.get().as_deref()), (PNG, Some("t-1")));
        assert_eq!(
            body(&sent(&server).await[0]),
            json!({
                "model": "vidu/vidu-image_reference2image",
                "input": { "messages": [{ "role": "user", "content": [{ "image": "https://cdn/menu.png" }, { "text": "a poster" }] }] },
                "parameters": { "n": 1, "size": "3840*2160", "watermark": false },
            })
        );
        // Its own default, and the row's: a square at 1K.
        assert_eq!(size(Family::Vidu, &row(id), &extras(), &[]).as_deref(), Some("1024*1024"));
    }

    /// Alibaba's refusal is final and says why; a 429 or a gateway's page may be
    /// sent again.
    /// @see <https://www.alibabacloud.com/help/en/model-studio/error-code> (2026-12-23)
    #[tokio::test]
    async fn a_refusal_is_final_and_a_busy_host_is_not() {
        let id = "alibaba/qwen-image-2.0";
        let error = |code: &str, message: &str| json!({ "code": code, "message": message, "request_id": "r" });
        for (answer, retryable, says) in [
            (ResponseTemplate::new(400).set_body_json(error("DataInspectionFailed", "Input data may contain inappropriate content.")), false, "inappropriate content"),
            (ResponseTemplate::new(401).set_body_json(error("InvalidApiKey", "Invalid API-key provided.")), false, "Invalid API-key"),
            (ResponseTemplate::new(429).set_body_json(error("Throttling.RateQuota", "Requests rate limit exceeded")), true, "rate limit"),
            (ResponseTemplate::new(502).set_body_string("<html>bad gateway</html>"), true, "bad gateway"),
        ] {
            let server = MockServer::start().await;
            Mock::given(method("POST")).respond_with(answer).mount(&server).await;
            let err = make_provider(&server.uri()).generate(&row(id), &base(id, "x"), &extras(), &with(vec![])).await.unwrap_err();
            assert_eq!(err.is_retryable(), retryable, "{err}");
            assert!(err.to_string().contains(says), "{err}");
        }
    }

    /// A call that timed out may still run, and bill: it is never sent again.
    #[tokio::test]
    async fn a_timed_out_call_is_never_sent_again() {
        let server = MockServer::start().await;
        Mock::given(method("POST")).respond_with(ResponseTemplate::new(200).set_delay(Duration::from_secs(5))).mount(&server).await;
        let id = "alibaba/qwen-image-2.0";
        let mut p = make_provider(&server.uri());
        p.studio.client = reqwest::Client::builder().timeout(Duration::from_millis(100)).build().unwrap();
        let err = p.generate(&row(id), &base(id, "x"), &extras(), &with(vec![])).await.unwrap_err();
        assert!(matches!(err, ProviderError::RequestFailed { retryable: false, .. }), "{err:?}");
    }

    /// What Alibaba can't make of a request its row takes is refused in the
    /// quote's words before any call.
    #[tokio::test]
    async fn what_alibaba_cannot_make_is_refused_before_any_call() {
        let server = answering().await;
        let p = make_provider(&server.uri());
        let ask = |f: fn(&mut ImageExtras)| {
            let mut e = extras();
            f(&mut e);
            e
        };
        for (id, asked, images, says) in [
            ("alibaba/qwen-image-3.0", ask(|e| (e.size, e.resolution) = (Some("1024x1024".into()), Some("2K".into()))), 0, "an exact size, or resolution"),
            ("alibaba/z-image-turbo", ask(|e| (e.size, e.aspect_ratio) = (Some("1024x1024".into()), Some("1:1".into()))), 0, "an exact size, or resolution"),
            ("alibaba/wan2.7-image-pro", ask(|e| e.resolution = Some("4K".into())), 1, "at most 2048x2048 pixels"),
            ("alibaba/wan2.7-image-pro", ask(|e| e.size = Some("4096x2304".into())), 1, "at most 2048x2048 pixels"),
            ("alibaba/qwen-image-2.1-pro", ask(|e| e.extra = Some(json!({ "prompt_extend_mode": "agent" }))), 1, "text-to-image only"),
        ] {
            let refs: Vec<MaterializedRef> = (0..images).map(|_| photo(8, 8)).collect();
            let roles: Vec<&str> = refs.iter().map(|r| r.role.as_str()).collect();
            let quoted = p.preflight(&row(id), &base(id, "x"), &asked, &roles).unwrap_err().to_string();
            assert!(quoted.contains(says), "{id}: {quoted}");
            let refused = p.generate(&row(id), &base(id, "x"), &asked, &with(refs)).await.unwrap_err();
            assert!(matches!(refused, ProviderError::InvalidRequest(_)), "{refused:?}");
            assert_eq!(refused.to_string(), quoted);
        }
        let unknown = ModelSchema { id: "alibaba/not-a-model".into(), ..row("alibaba/qwen-image-3.0") };
        assert!(matches!(p.generate(&unknown, &base("x", "x"), &extras(), &with(vec![])).await, Err(ProviderError::ModelNotSupported { .. })));
        assert!(sent(&server).await.is_empty(), "nothing was sent");
    }
}
