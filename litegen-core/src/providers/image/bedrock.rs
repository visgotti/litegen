use async_trait::async_trait;
use reqwest::Client;
use serde_json::json;
use std::collections::HashMap;

use crate::capabilities::ModelSchema;
use crate::providers::auth::{sigv4, AuthSpec, ProviderCredentials};
use crate::providers::vendor_call::{send, Call};
use crate::providers::{
    BaseGenerationRequest, CredentialPool, Failure, GenerationOutput, ImageExtras, ImageProvider, KeyCheck, Made, ProviderError, ProviderInstanceConfig,
};
use crate::proxy::materializer::MaterializedRequest;

/// Check an AWS credential, for both Bedrock adapters: list one of the
/// account's asynchronous jobs at `base`, Bedrock's runtime host, signed for
/// `region` as the adapter's generations are. It runs no model. It takes
/// `bedrock:ListAsyncInvokes`, which a credential made for generating may
/// lack: AWS then says `AccessDeniedException`, of a credential it knows.
/// (STS's `GetCallerIdentity` needs no permission, but it is another host
/// than the one the operator configured.)
/// @see <https://docs.aws.amazon.com/bedrock/latest/APIReference/API_runtime_ListAsyncInvokes.html> (2026-12-23) —
///   "GET /async-invoke?maxResults=…"; "AccessDeniedException The request is denied because you do not have sufficient
///   permissions to perform the requested action."
/// @see <https://docs.aws.amazon.com/bedrock/latest/APIReference/CommonErrors.html> (2026-12-23) — "UnrecognizedClientException
///   The X.509 certificate or AWS access key ID you provided doesn't exist in our records.", which AWS's own example
///   credential got as a 403, named in `x-amzn-errortype` (2026-12-23)
/// @see <https://docs.aws.amazon.com/service-authorization/latest/reference/list_amazonbedrock.html> (2026-12-23) —
///   "ListAsyncInvokes Grants permission to get a list of asynchronous invocations that you have submitted"
/// @see <https://docs.aws.amazon.com/IAM/latest/UserGuide/reference_sigv-troubleshooting.html> (2026-12-23) — "Signature
///   expired: date is now earlier than date", "Signature not yet current: date is still later than date"
pub(crate) async fn check_key(client: &Client, base: &str, region: &str, creds: Result<ProviderCredentials, ProviderError>) -> KeyCheck {
    let request = creds.and_then(|creds| {
        let url =
            reqwest::Url::parse(&format!("{base}/async-invoke?maxResults=1")).map_err(|e| ProviderError::InvalidRequest(format!("bad bedrock url: {e}")))?;
        let signed = sigv4::sign(&creds, "bedrock", region, "GET", &url, &[], b"")?;
        Ok((signed.into_iter().fold(client.get(url), |request, (name, value)| request.header(name, value)), creds))
    });
    crate::providers::key_check::ask("AWS", request, |a| {
        let error = a.headers.get("x-amzn-errortype").and_then(|v| v.to_str().ok()).unwrap_or_default();
        if a.words().is_some_and(|w| w.starts_with("Signature expired") || w.starts_with("Signature not yet current")) {
            return Some(a.wrong_time());
        }
        matches!(error.split(':').next(), Some("AccessDeniedException" | "NotAuthorized"))
            .then(|| a.not_permitted("list Bedrock's asynchronous jobs (bedrock:ListAsyncInvokes)"))
    })
    .await
}

/// Amazon Bedrock image provider: Stability AI's text-to-image models.
///
/// Synchronous: `POST /model/{modelId}/invoke` with Stability's own JSON body
/// (Nova Canvas's `taskType` body went with Nova's end of life on
/// 2026-09-30); the answer holds base64 image(s) at `images[]`. Authenticated
/// with AWS Signature V4 (service `bedrock`) over the exact request body,
/// using the access key id (key_id) and secret access key (key_secret). Every
/// model here runs In-Region in us-west-2 only, so the call goes to (and is
/// signed for) us-west-2 whatever region the credential names.
///
/// @see <https://docs.aws.amazon.com/bedrock/latest/APIReference/API_runtime_InvokeModel.html>
///   Verbatim: "POST /model/{modelId}/invoke HTTP/1.1"
/// @see <https://docs.aws.amazon.com/bedrock/latest/userguide/model-parameters-stability-diffusion.md> (2026-11-04)
///   Verbatim: "Amazon Bedrock supports the following Stability AI models and image services. … Support for all other Stability AI models are in the process of being deprecated."
///   Verbatim: "finish_reasons – Enum indicating whether the request was filtered or not. `null` will indicate that the request was successful. Current possible values: \"Filter reason: prompt\", \"Filter reason: output image\", \"Filter reason: input image\", \"Inference error\", null."
/// @see <https://docs.aws.amazon.com/bedrock/latest/userguide/model-card-stability-ai-stable-diffusion-3-5-large.md> — "us-west-2 (Oregon)" In-Region; no Geo or Global id (2026-11-04)
pub struct BedrockImageProvider {
    config: Option<ProviderInstanceConfig>,
    cred_pool: Option<CredentialPool>,
    auth: AuthSpec,
    client: Client,
}

impl BedrockImageProvider {
    pub fn new() -> Self {
        Self {
            config: None,
            cred_pool: None,
            auth: AuthSpec::AwsSigV4 { service: "bedrock".into(), default_region: "us-east-1".into() },
            client: crate::providers::api_client(super::LONGEST_CALL, &Default::default()),
        }
    }

    fn creds(&self) -> Result<ProviderCredentials, ProviderError> {
        let base = self.config.as_ref().map(|c| c.credentials.clone()).ok_or_else(|| ProviderError::NotConfigured("bedrock".into()))?;
        if let Some(pool) = &self.cred_pool {
            return Ok(base.with_signing(pool.next()));
        }
        Ok(base)
    }

    /// `api_base` (a proxy, or a test's mock), else Bedrock's runtime host in
    /// `region`.
    fn host_base(&self, region: &str) -> String {
        self.config.as_ref().and_then(|c| c.api_base.clone()).unwrap_or_else(|| format!("https://bedrock-runtime.{region}.amazonaws.com"))
    }

    fn endpoint(&self, region: &str, model: &str) -> String {
        format!("{}/model/{model}/invoke", self.host_base(region))
    }

    fn resolve_model(model_id: &str) -> &str {
        model_id.strip_prefix("bedrock/").unwrap_or(model_id)
    }
}

/// The Stability models Bedrock hosts, by the request body each takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stability {
    /// SD3.5 Large: `mode` text-to-image | image-to-image; image-to-image
    /// "requires the prompt, image, and strength parameters".
    Sd35Large,
    /// Stable Image Core: text-to-image only.
    Core,
    /// Stable Image Ultra: text-to-image, or `image` + `strength`
    /// ("Default: 0.35").
    Ultra,
}

/// The Stability model a Bedrock model id names; `None` for any other id
/// (never a default model: a typo would bill as another model).
///
/// @see <https://docs.aws.amazon.com/bedrock/latest/userguide/model-parameters-diffusion-3-5-large.md> — "modelId='stability.sd3-5-large-v1:0'" (2026-11-09)
/// @see <https://docs.aws.amazon.com/bedrock/latest/userguide/model-parameters-diffusion-stable-image-core-text-image-request-response.md> — "modelId='stability.stable-image-core-v1:1'" (2026-11-09)
/// @see <https://docs.aws.amazon.com/bedrock/latest/userguide/model-parameters-diffusion-stable-ultra-text-image-request-response.md> — "modelId='stability.stable-image-ultra-v1:1'" (2026-11-09)
/// @see <https://aws.amazon.com/bedrock/pricing/> — "Stability AI model | Price per generated image": $0.08 (Stable Diffusion
///   3.5 Large), $0.04 (Stable Image Core), $0.14 (Stable Image Ultra), read from AWS's metered unit map for us-west-2,
///   <https://b0.p.awsstatic.com/pricing/2.0/meteredUnitMaps/bedrockfoundationmodels/USD/current/bedrockfoundationmodels.json>
///   (2026-11-09; the request pages carry no price)
fn stability_model(native: &str) -> Option<Stability> {
    match native {
        "stability.sd3-5-large-v1:0" => Some(Stability::Sd35Large),
        "stability.stable-image-core-v1:1" => Some(Stability::Core),
        "stability.stable-image-ultra-v1:1" => Some(Stability::Ultra),
        _ => None,
    }
}

/// The one region every Stability model on Bedrock runs in ("us-west-2
/// (Oregon)": In-Region only, no Geo or Global inference id).
const STABILITY_REGION: &str = "us-west-2";

/// The SD3.5 image-to-image strength sent when none is asked: the field is
/// required there.
const DEFAULT_STRENGTH: f64 = 0.5;

impl Default for BedrockImageProvider {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl ImageProvider for BedrockImageProvider {
    fn name(&self) -> &str {
        "bedrock"
    }

    fn configure(&mut self, config: ProviderInstanceConfig) {
        self.cred_pool = CredentialPool::of(&config.credentials);
        self.client = crate::providers::api_client(super::LONGEST_CALL, &config.extra_headers);
        self.config = Some(config);
    }

    fn is_configured(&self) -> bool {
        self.config.as_ref().is_some_and(|c| self.auth.is_satisfied_by(&c.credentials) || self.cred_pool.is_some())
    }

    /// What Bedrock's Stability models can't take, refused before anything
    /// is quoted, reserved or sent; `generate` asks it first: Stable Image
    /// Core makes images from text only.
    fn preflight(&self, model: &ModelSchema, _base: &BaseGenerationRequest, _extras: &ImageExtras, roles: &[&str]) -> Result<(), ProviderError> {
        if stability_model(Self::resolve_model(&model.id)) == Some(Stability::Core) && roles.contains(&"init") {
            return Err(ProviderError::InvalidRequest("bedrock: Stable Image Core does text-to-image only".into()));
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
        let roles = materialized.roles();
        self.preflight(model, base, extras, &roles)?;
        let native = Self::resolve_model(&model.id);
        let kind = stability_model(native).ok_or_else(|| ProviderError::ModelNotSupported { model: model.id.clone(), provider: "bedrock".into() })?;
        let creds = self.creds()?;
        // Not the credential's region: these models run in us-west-2 only (a
        // fixed host, so no tenant value reaches it).
        let region = STABILITY_REGION.to_string();
        let endpoint = self.endpoint(&region, crate::providers::wire_model(self.config.as_ref(), &model.id, native));

        // One image per call: Stability's body has no count field, so `n`
        // never goes out (rule 12).
        let mut body = json!({ "prompt": base.prompt });
        // "negative_prompt … Maximum 10,000 characters."
        if let Some(np) = base.negative_prompt.as_deref().filter(|n| !n.is_empty()) {
            body["negative_prompt"] = json!(np);
        }
        // "seed … Range 0 to 4294967294. Default 0 (random seed)." (Core/Ultra: to 4294967295)
        if let Some(seed) = base.seed {
            body["seed"] = json!(seed);
        }
        // "output_format … Enum: jpeg, png, webp. Default png." (Core/Ultra: JPEG, PNG)
        if let Some(format) = extras.output_format.as_deref() {
            body["output_format"] = json!(format);
        }
        let image = materialized.refs.iter().find(|r| r.role == "init").map(|r| r.form.to_base64());
        match (kind, image) {
            // "image-to-image requires the prompt, image, and strength parameters".
            (Stability::Sd35Large, Some(image)) => {
                body["mode"] = json!("image-to-image");
                body["image"] = json!(image);
                body["strength"] = json!(extras.strength.unwrap_or(DEFAULT_STRENGTH));
            }
            // "strength … Default: 0.35": sent only when asked.
            (Stability::Ultra, Some(image)) => {
                body["image"] = json!(image);
                if let Some(strength) = extras.strength {
                    body["strength"] = json!(strength);
                }
            }
            // "aspect_ratio … Valid for text-to-image requests only." Core
            // makes images from text only (the preflight refused an image).
            (Stability::Core, _) | (_, None) => {
                if let Some(ratio) = extras.aspect_ratio.as_deref() {
                    body["aspect_ratio"] = json!(ratio);
                }
            }
        }
        let body_bytes = serde_json::to_vec(&body).map_err(|e| ProviderError::InvalidRequest(e.to_string()))?;

        let url = reqwest::Url::parse(&endpoint).map_err(|e| ProviderError::InvalidRequest(format!("bad bedrock url: {e}")))?;
        let signed = sigv4::sign(&creds, "bedrock", &region, "POST", &url, &[("content-type".to_string(), "application/json".to_string())], &body_bytes)?;

        let mut req = self.client.post(url).header("content-type", "application/json");
        for (k, v) in &signed {
            req = req.header(k, v);
        }
        let answer = send(req.body(body_bytes), "Bedrock", Call::Billed).await?.json()?;

        // "`null` will indicate that the request was successful": anything else
        // is the vendor's refusal ("Filter reason: prompt", …), not sent again.
        if let Some(reason) = answer["finish_reasons"][0].as_str() {
            // "Filter reason: output image" is of one it made, and nothing says
            // that this isn't billed.
            // @see <https://docs.aws.amazon.com/bedrock/latest/userguide/model-parameters-diffusion-stable-ultra-text-image-request-response.html> (2026-12-26)
            let made = if reason.contains("output") { Made::Maybe } else { Made::Nothing };
            return Err(super::failed(Failure::new(format!("Bedrock {native} refused the request: {reason}"), made), &answer));
        }
        let b64 =
            answer["images"][0].as_str().ok_or_else(|| super::failed(super::by_its_list(&answer["images"], "Bedrock response missing images[0]"), &answer))?;
        let bytes = super::inline_image(b64, "Bedrock")?;
        let mut metadata = HashMap::from([("model".to_string(), json!(native))]);
        if let Some(seed) = answer["seeds"][0].as_u64() {
            metadata.insert("seed".to_string(), json!(seed));
        }
        // "output_format … Default png."
        Ok(super::output(bytes, "image/png", metadata))
    }

    async fn check_key(&self) -> KeyCheck {
        check_key(&self.client, &self.host_base(STABILITY_REGION), STABILITY_REGION, self.creds()).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proxy::materializer::MaterializedRefForm;
    use crate::types::*;
    use base64::{engine::general_purpose::STANDARD as B64, Engine};
    use serde_json::Value;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn ref_schema(id: &str) -> crate::capabilities::ModelSchema {
        crate::capabilities::CapabilityRegistry::shipped().get(id).expect("model").clone()
    }

    /// A credential naming us-east-1, the adapter's default region: the
    /// Stability rows still go to (and sign for) us-west-2.
    fn make_provider(api_base: &str) -> BedrockImageProvider {
        let mut p = BedrockImageProvider::new();
        let mut cfg = ProviderInstanceConfig { api_base: Some(api_base.to_string()), ..Default::default() };
        cfg.credentials.key_id = Some("AKIDEXAMPLE".to_string());
        cfg.credentials.key_secret = Some("secretkey".to_string());
        cfg.credentials.region = Some("us-east-1".to_string());
        p.configure(cfg);
        p
    }

    #[test]
    fn configure_with_credential_pool_cycles_and_is_configured() {
        let mut p = BedrockImageProvider::new();
        let cfg = ProviderInstanceConfig {
            credentials: ProviderCredentials {
                credential_sets: vec![
                    CredentialEntry { key_id: "AKIA1".into(), key_secret: "s1".into(), region: Some("us-east-1".into()), weight: 1, label: None },
                    CredentialEntry { key_id: "AKIA2".into(), key_secret: "s2".into(), region: Some("eu-west-1".into()), weight: 1, label: None },
                ],
                ..Default::default()
            },
            ..Default::default()
        };
        p.configure(cfg);
        assert!(p.is_configured(), "a credential pool alone configures the provider");

        let c1 = p.creds().unwrap();
        let c2 = p.creds().unwrap();
        let c3 = p.creds().unwrap();
        assert_ne!(c1.key_id, c2.key_id, "consecutive credential sets differ");
        assert_eq!(c1.key_id, c3.key_id, "round-robin wraps");
        // The matching secret + region travel with the selected set.
        assert_eq!(c1.key_id.as_deref(), Some("AKIA1"));
        assert_eq!(c1.key_secret.as_deref(), Some("s1"));
        assert_eq!(c1.region.as_deref(), Some("us-east-1"));
    }

    fn make_base(prompt: &str, model: &str) -> BaseGenerationRequest {
        BaseGenerationRequest {
            prompt: prompt.to_string(),
            model: model.to_string(),
            n: 3,
            negative_prompt: Some("blurry".into()),
            seed: Some(7),
            reference_images: vec![],
            strict: true,
            extra: None,
            metadata: None,
        }
    }

    fn make_extras() -> ImageExtras {
        ImageExtras {
            vendor_job: Default::default(),
            size: None,
            resolution: None,
            aspect_ratio: None,
            quality: None,
            style: None,
            steps: None,
            guidance_scale: None,
            strength: None,
            response_format: "url".to_string(),
            extra: None,
            edit: None,
            views: Vec::new(),
            output_format: None,
            background: None,
            expand: None,
            layout: None,
            mask_prompt: None,
            preserve_unmasked: None,
            feather_px: None,
            palette: None,
            directions: None,
        }
    }

    const SD35: &str = "bedrock/stability.sd3-5-large-v1:0";
    const CORE: &str = "bedrock/stability.stable-image-core-v1:1";
    const ULTRA: &str = "bedrock/stability.stable-image-ultra-v1:1";
    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nSTABILITY";

    async fn answering(model: &str, answer: Value) -> MockServer {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path(format!("/model/{model}/invoke")))
            .respond_with(ResponseTemplate::new(200).set_body_json(answer))
            .mount(&server)
            .await;
        server
    }

    fn ok_answer() -> Value {
        json!({ "seeds": [7], "finish_reasons": [null], "images": [B64.encode(PNG)] })
    }

    fn no_refs() -> MaterializedRequest {
        MaterializedRequest { refs: vec![] }
    }

    fn init_image() -> MaterializedRequest {
        MaterializedRequest {
            refs: vec![crate::proxy::materializer::MaterializedRef {
                role: "init".into(),
                form: MaterializedRefForm::Base64(B64.encode(b"SOURCE")),
                time_s: None,
            }],
        }
    }

    /// Text-to-image: Stability's own body ("prompt", "negative_prompt",
    /// "seed", "aspect_ratio", "output_format") to InvokeModel, SigV4-signed for
    /// us-west-2 (the only region that serves it) although the credential
    /// names us-east-1; one image is asked for whatever `n` says; the answer's
    /// images[0] is the image.
    /// @see <https://docs.aws.amazon.com/bedrock/latest/userguide/model-parameters-diffusion-3-5-large.md> (2026-11-04)
    #[tokio::test]
    async fn sd3_5_large_sends_stabilitys_body_signed_for_us_west_2() {
        let server = answering("stability.sd3-5-large-v1:0", ok_answer()).await;
        let mut extras = make_extras();
        extras.aspect_ratio = Some("16:9".into());
        extras.output_format = Some("webp".into());
        let out = make_provider(&server.uri())
            .generate(&ref_schema(SD35), &make_base("a car made out of vegetables", SD35), &extras, &no_refs())
            .await
            .expect("generated");
        assert_eq!(out.data, PNG);
        assert_eq!(out.content_type, "image/png", "the bytes say what they are");

        let received = server.received_requests().await.unwrap();
        let auth = received[0].headers.get("authorization").unwrap().to_str().unwrap();
        assert!(auth.starts_with("AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/") && auth.contains("/us-west-2/bedrock/aws4_request"), "auth: {auth}");
        let body: Value = serde_json::from_slice(&received[0].body).unwrap();
        assert_eq!(
            body,
            json!({ "prompt": "a car made out of vegetables", "negative_prompt": "blurry", "seed": 7, "aspect_ratio": "16:9", "output_format": "webp" }),
            "no count, no mode for text-to-image"
        );
    }

    /// Image-to-image: SD3.5 Large takes `mode: image-to-image` with `image`
    /// and `strength` ("image-to-image requires the prompt, image, and strength
    /// parameters": 0.5 when none is asked); Ultra takes `image` and `strength`
    /// ("Default: 0.35": left out when none is asked). Neither gets
    /// `aspect_ratio` ("Valid for text-to-image requests only").
    #[tokio::test]
    async fn image_to_image_sends_the_image_and_strength_and_no_ratio() {
        let mut extras = make_extras();
        extras.aspect_ratio = Some("1:1".into());
        let server = answering("stability.sd3-5-large-v1:0", ok_answer()).await;
        make_provider(&server.uri()).generate(&ref_schema(SD35), &make_base("in watercolor", SD35), &extras, &init_image()).await.expect("generated");
        let body: Value = serde_json::from_slice(&server.received_requests().await.unwrap()[0].body).unwrap();
        assert_eq!(
            (body["mode"].as_str(), body["image"].as_str(), body["strength"].as_f64()),
            (Some("image-to-image"), Some(B64.encode(b"SOURCE").as_str()), Some(0.5))
        );
        assert!(body.get("aspect_ratio").is_none(), "{body}");

        let server = answering("stability.stable-image-ultra-v1:1", ok_answer()).await;
        make_provider(&server.uri()).generate(&ref_schema(ULTRA), &make_base("in watercolor", ULTRA), &extras, &init_image()).await.expect("generated");
        let body: Value = serde_json::from_slice(&server.received_requests().await.unwrap()[0].body).unwrap();
        assert_eq!(body["image"].as_str(), Some(B64.encode(b"SOURCE").as_str()));
        assert!(body.get("strength").is_none() && body.get("mode").is_none() && body.get("aspect_ratio").is_none(), "{body}");
        extras.strength = Some(0.8);
        let server = answering("stability.stable-image-ultra-v1:1", ok_answer()).await;
        make_provider(&server.uri()).generate(&ref_schema(ULTRA), &make_base("in watercolor", ULTRA), &extras, &init_image()).await.expect("generated");
        let body: Value = serde_json::from_slice(&server.received_requests().await.unwrap()[0].body).unwrap();
        assert_eq!(body["strength"], 0.8);
    }

    /// A finish reason that is not null ("Filter reason: prompt", "Filter
    /// reason: output image", "Filter reason: input image", "Inference error")
    /// is the vendor's refusal, not sent again. One output was made first.
    #[tokio::test]
    async fn a_filtered_answer_is_a_refusal_with_its_reason() {
        for (reason, made) in [("Filter reason: prompt", Made::Nothing), ("Filter reason: output image", Made::Maybe), ("Inference error", Made::Nothing)] {
            let server = answering("stability.stable-image-core-v1:1", json!({ "finish_reasons": [reason] })).await;
            let e = make_provider(&server.uri()).generate(&ref_schema(CORE), &make_base("x", CORE), &make_extras(), &no_refs()).await.expect_err(reason);
            assert!(e.to_string().contains(reason) && !e.is_retryable(), "{e:?}");
            assert_eq!(e.made(true), made, "{e:?}");
        }
    }

    /// Every Bedrock image row is a Stability model this adapter speaks; any
    /// other id is refused before a call (never a default model).
    #[tokio::test]
    async fn every_bedrock_row_is_a_model_this_adapter_speaks() {
        let reg = crate::capabilities::CapabilityRegistry::shipped();
        let rows: Vec<_> = reg.for_provider("bedrock").filter(|m| m.media_type == crate::capabilities::MediaType::Image).collect();
        assert_eq!(rows.len(), 3);
        for m in rows {
            assert!(stability_model(BedrockImageProvider::resolve_model(&m.id)).is_some(), "{}", m.id);
        }
        let server = MockServer::start().await;
        let mut gone = ref_schema(CORE);
        gone.id = "bedrock/amazon.nova-canvas-v1:0".into();
        assert!(make_provider(&server.uri()).generate(&gone, &make_base("x", &gone.id), &make_extras(), &no_refs()).await.is_err());
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    /// Both Bedrock adapters check a credential by listing one asynchronous
    /// job, signed for the one region they generate in. That takes
    /// `bedrock:ListAsyncInvokes`, which a credential made for generating may
    /// lack: AWS says `AccessDeniedException` then, and
    /// `UnrecognizedClientException` for a key it doesn't know.
    /// @see <https://docs.aws.amazon.com/bedrock/latest/APIReference/API_runtime_ListAsyncInvokes.html> (2026-12-23)
    /// @see <https://docs.aws.amazon.com/bedrock/latest/APIReference/CommonErrors.html> (2026-12-23)
    /// @see <https://docs.aws.amazon.com/service-authorization/latest/reference/list_amazonbedrock.html> (2026-12-23)
    #[tokio::test]
    async fn a_credential_is_checked_by_listing_one_job() {
        use crate::providers::key_check::testing::{answer, image, reads, video};
        use crate::providers::KeyVerdict::*;
        let error = |kind: &str, message: &str| {
            answer(403, json!({ "message": message }))
                .insert_header("x-amzn-errortype", format!("{kind}:http://internal.amazon.com/coral/com.amazon.coral.service/"))
        };
        let sent = reads(
            &[image::<BedrockImageProvider>(), video::<crate::providers::video::bedrock::BedrockVideoProvider>()],
            "GET /async-invoke?maxResults=1",
            ("authorization", "AWS4-HMAC-SHA256 Credential=AKIDTHEKEY/…"),
            &[
                (answer(200, json!({ "asyncInvokeSummaries": [] })), Accepted, ""),
                // What AWS's own example credential got on 2026-12-23.
                (
                    error("UnrecognizedClientException", "The security token included in the request is invalid."),
                    Refused,
                    "The security token included in the request is invalid",
                ),
                (error("ExpiredTokenException", "The security token included in the request is expired"), Refused, "expired"),
                // A clock that is off is no bad key.
                // @see https://docs.aws.amazon.com/IAM/latest/UserGuide/reference_sigv-troubleshooting.html (2026-12-23)
                (error("InvalidSignatureException", "Signature expired: 20261223T150000Z is now earlier than 20261223T161433Z"), Unknown, "clock"),
                (error("InvalidSignatureException", "Signature not yet current: 20261223T180000Z is still later than 20261223T161433Z"), Unknown, "clock"),
                (
                    error("InvalidSignatureException", "The request signature we calculated does not match the signature you provided."),
                    Refused,
                    "does not match",
                ),
                (
                    error("AccessDeniedException", "User: arn:aws:iam::123456789012:user/x is not authorized to perform: bedrock:ListAsyncInvokes"),
                    Accepted,
                    "bedrock:ListAsyncInvokes",
                ),
            ],
        )
        .await;
        for r in sent {
            let auth = r.headers.get("authorization").unwrap().to_str().unwrap();
            assert!(auth.contains("/us-west-2/bedrock/aws4_request"), "signed where generations run, not in the credential's region: {auth}");
        }
    }
}
