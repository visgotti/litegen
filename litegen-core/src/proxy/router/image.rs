use super::dispatch::VendorCall;
use super::plan::{MakeReady, Plan, Reading};
use super::*;
use crate::api::middleware::validator::{image_extras, image_roles};
use crate::providers::{ImageProvider, VendorJobSink};
use crate::proxy::cache::HitCheck;
use crate::util::blocking::image_work;
use crate::util::content::{memory_for, picture_memory};
use ::image;

/// An image request on its way to a vendor, as the row that was asked for
/// reads it.
pub struct ImageCall<'a> {
    pub schema: &'a ModelSchema,
    pub base: &'a BaseGenerationRequest,
    pub extras: &'a ImageExtras,
    pub materialized: &'a MaterializedRequest,
    pub plan: &'a Plan<ImageGenerationRequest>,
    /// For a deployment that runs a row of its own.
    pub ready: &'a dyn MakeReady<ImageGenerationRequest, ReadyImage>,
}

/// What an image adapter is handed of a request, beside its row.
pub struct ReadyImage {
    pub extras: ImageExtras,
    pub materialized: MaterializedRequest,
}

#[async_trait::async_trait]
impl VendorCall for ImageCall<'_> {
    const MAKES: &'static str = "image";
    type Adapter = dyn ImageProvider;
    type Request = ImageGenerationRequest;
    type Ready = ReadyImage;
    type Answer = GenerationOutput;

    async fn adapter(registry: &ProviderRegistry, provider: &str, creds: Option<ProviderCredentials>) -> Option<Arc<dyn ImageProvider>> {
        registry.image_provider_for_request(provider, creds).await
    }

    fn settings_fault(adapter: &dyn ImageProvider) -> Option<String> {
        adapter.settings_fault()
    }

    async fn preflight(registry: &ProviderRegistry, provider: &str, row: &ModelSchema, request: &ImageGenerationRequest) -> Result<(), ProviderError> {
        let (extras, roles) = (image_extras(row, request), image_roles(row, request));
        match registry.image_provider_for(provider).await {
            Some(p) => p.preflight(row, &request.base, &extras, &roles),
            None => {
                crate::proxy::registry::build_image_provider(provider, &Default::default()).map_or(Ok(()), |p| p.preflight(row, &request.base, &extras, &roles))
            }
        }
    }

    fn refusal(&self, adapter: &dyn ImageProvider, own: Option<&Reading<ImageGenerationRequest>>) -> Result<(), ProviderError> {
        match own {
            None => adapter.preflight(self.schema, self.base, self.extras, &self.materialized.roles()),
            Some(Reading { schema, request, .. }) => adapter.preflight(schema, &request.base, &image_extras(schema, request), &image_roles(schema, request)),
        }
    }

    async fn make_ready(&self, reading: &Reading<ImageGenerationRequest>) -> Result<ReadyImage, NotReady> {
        let mut ready = self.ready.make_ready(reading).await?;
        // One record of the job a vendor took, whichever row it runs.
        ready.extras.vendor_job = self.extras.vendor_job.clone();
        Ok(ready)
    }

    async fn send(&self, adapter: &dyn ImageProvider, own: Option<&(&Reading<ImageGenerationRequest>, ReadyImage)>) -> Result<GenerationOutput, ProviderError> {
        match own {
            None => adapter.generate(self.schema, self.base, self.extras, self.materialized).await,
            Some((reading, ready)) => adapter.generate(&reading.schema, &reading.request.base, &ready.extras, &ready.materialized).await,
        }
    }

    fn vendor_job(&self) -> Option<&VendorJobSink> {
        Some(&self.extras.vendor_job)
    }

    fn waits(&self, adapter: &dyn ImageProvider, row: &ModelSchema) -> Option<std::time::Duration> {
        // The handler asked before the call ran whether the job could be
        // delivered later; this is the deployment that runs it.
        crate::providers::call_wait().filter(|_| adapter.resumable(row))
    }
}

/// A segmentation, which goes to its model's own provider: routes don't apply.
struct SegmentCall<'a> {
    schema: &'a ModelSchema,
    input: &'a crate::providers::SegmentationInput,
}

#[async_trait::async_trait]
impl VendorCall for SegmentCall<'_> {
    const MAKES: &'static str = "segmentation";
    type Adapter = dyn ImageProvider;
    type Request = ();
    type Ready = ();
    type Answer = Vec<crate::providers::VendorMask>;

    async fn adapter(registry: &ProviderRegistry, provider: &str, creds: Option<ProviderCredentials>) -> Option<Arc<dyn ImageProvider>> {
        registry.image_provider_for_request(provider, creds).await
    }

    fn settings_fault(adapter: &dyn ImageProvider) -> Option<String> {
        adapter.settings_fault()
    }

    async fn make_ready(&self, _reading: &Reading<()>) -> Result<(), NotReady> {
        Ok(())
    }

    async fn send(&self, adapter: &dyn ImageProvider, _own: Option<&(&Reading<()>, ())>) -> Result<Self::Answer, ProviderError> {
        adapter.segment(self.schema, self.input).await
    }
}

impl ProxyRouter {
    // ─── Image Generation ───────────────────────────────────────────────

    /// Whether the cache may answer a request that goes by `plan` for nothing:
    /// it is asked for the answer, and an answer of its own isn't charged.
    pub fn may_be_free(&self, plan: &Plan<ImageGenerationRequest>, policy: CachePolicy) -> bool {
        policy.lookup && !self.settings().cache.charge_hits && self.cache_for(plan.cache.as_ref()).0
    }

    /// Ask the cache for the answer to a request that goes by `plan`, `asked`,
    /// as far as `policy` (the request's `Cache-Control`) lets it act. It is on
    /// as the plan's route says, else as the gateway's settings say
    /// (`docs/gateway-settings.md`). An answer is served only when `check` lets
    /// it (the image handler's: its generation still has its row and its
    /// files); one it refuses is dropped from the cache, and a vendor answers.
    pub async fn look_in_cache(
        &self,
        plan: &Plan<ImageGenerationRequest>,
        policy: CachePolicy,
        asked: impl FnOnce() -> AnswerToCache + Send,
        check: Option<&dyn HitCheck>,
    ) -> Looked {
        let (on, _) = self.cache_for(plan.cache.as_ref());
        if !on || policy == CachePolicy::bypass() {
            return Looked::default();
        }
        let asked = asked();
        let answer = if policy.lookup { self.cache.get_answer(&asked, check).await } else { None };
        let outcome = match &answer {
            Some(_) => CacheOutcome::Hit,
            None if policy.lookup => CacheOutcome::Miss,
            None => CacheOutcome::Bypass,
        };
        Looked { outcome, answer, to_cache: policy.store.then_some(asked) }
    }

    /// Generate an image, unless the cache had it when it was `looked` in.
    #[tracing::instrument(
        // `creds` carries decrypted BYO provider secrets — see the note on
        // `generate_model3d_keeping`; an instrumented argument becomes a span attribute.
        skip(self, call, creds, looked),
        fields(model = %call.schema.id, provider = %call.schema.provider)
    )]
    pub async fn generate_image_cached(&self, call: ImageCall<'_>, creds: &OrgCredentials, looked: Looked) -> Result<ImageAnswer, ProxyError> {
        let start = Instant::now();
        let ImageCall { schema, extras, plan, .. } = call;
        let Looked { outcome, answer, to_cache } = looked;

        // 1. The cache's answer.
        if let Some(cached) = answer {
            info!(model = %schema.id, "Cache hit for image generation");
            return Ok(ImageAnswer { response: cached, cache: outcome, images: Vec::new(), to_cache: None });
        }

        // 2. A vendor.
        let served = self.dispatch(&call, schema, plan, creds).await?;
        let provider = &served.deployment.provider;
        let latency_ms = start.elapsed().as_millis() as u64;
        let (row, ran) = served.own.as_ref().map_or((schema, extras), |(reading, ready)| (&*reading.schema, &ready.extras));

        // 3D doc §4: the init pasted back outside the edit area.
        let output = match ran.edit.as_ref().and_then(|e| e.preserve.clone()) {
            Some(p) => preserve_output(served.answer, p, &schema.id, provider).await?,
            None => served.answer,
        };

        // 3. The results, billed for the images delivered, not the ones asked
        //    for. A multiview model's views, and a directions request's facings
        //    (PixelGenie L16), come from one billed vendor call.
        let (data, images) = image_results(output);
        let one_call = row.task == crate::capabilities::ModelTask::Multiview || ran.directions.is_some();
        let produced = if one_call { 1.0 } else { data.len().max(1) as f64 };
        let response = ImageGenerationResponse {
            created: chrono::Utc::now().timestamp(),
            data,
            model: schema.id.clone(),
            provider: provider.clone(),
            usage: Some(self.usage(plan.chosen_usd() * produced)),
            id: format!("litegen-img-{}", uuid::Uuid::new_v4()),
            files_kept_until: None,
            metadata: None,
        };

        info!(generation_id = %response.id, model = %schema.id, provider = %provider, latency_ms = latency_ms, "Image generation completed");
        Ok(ImageAnswer { response, cache: outcome, images, to_cache })
    }

    /// Test only: [`Self::generate_image_cached`] for a request with no
    /// multipart part, over a route whose deployments all run the row asked
    /// for.
    #[cfg(test)]
    pub(crate) async fn answer_to(
        &self,
        schema: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &ImageExtras,
        materialized: &MaterializedRequest,
        creds: &OrgCredentials,
        tenant: Option<&str>,
    ) -> Result<ImageAnswer, ProxyError> {
        let plan = self.plan(schema, unit_price(schema, base, extras), |_| None).await;
        let asked = || AnswerToCache::new(tenant, &schema.id, base, extras, materialized, &Default::default());
        let looked = self.look_in_cache(&plan, CachePolicy::default(), asked, None).await;
        self.generate_image_cached(ImageCall { schema, base, extras, materialized, plan: &plan, ready: &NoRowsOfTheirOwn }, creds, looked).await
    }

    /// Test only: [`Self::answer_to`], and its answer cached at once.
    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn generate_image(
        &self,
        schema: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &ImageExtras,
        materialized: &MaterializedRequest,
        creds: OrgCredentials,
        tenant: Option<&str>,
    ) -> Result<ImageGenerationResponse, ProxyError> {
        let answer = self.answer_to(schema, base, extras, materialized, &creds, tenant).await?;
        if let Some(fresh) = answer.to_cache {
            self.cache_answer(fresh, &answer.response).await;
        }
        Ok(answer.response)
    }

    /// Keep `response` in the cache as `answer`, if the cache is still on for
    /// its model: it may have been turned off (or the route changed) since the
    /// vendor answered, and an answer that comes back after a switch-off must
    /// not be kept, or a later switch-on would serve it. The time to live in
    /// force now applies.
    pub async fn cache_answer(&self, answer: AnswerToCache, response: &ImageGenerationResponse) {
        let (still_on, ttl) = self.cache_for(self.route_named(answer.model()).and_then(|route| route.cache).as_ref());
        if still_on {
            self.cache.put_answer(answer, response.clone(), ttl).await;
        }
    }

    /// Promptable segmentation (PixelGenie L7): the vendor's masks, each made
    /// a black-and-white PNG the image's size with its measured box, best
    /// first; billed once per call.
    #[tracing::instrument(skip(self, schema, input, creds), fields(model = %schema.id, provider = %schema.provider))]
    pub async fn segment_image(
        &self,
        schema: &ModelSchema,
        input: &crate::providers::SegmentationInput,
        creds: &OrgCredentials,
    ) -> Result<crate::types::ImageSegmentationResponse, ProxyError> {
        let plan = self.direct(schema, crate::capabilities::pricing::row_price_usd(schema));
        let served = self.dispatch(&SegmentCall { schema, input }, schema, &plan, creds).await?;
        let (vendor_masks, width, height, max) = (served.answer, input.width, input.height, input.max_masks);
        let memory = picture_memory(vendor_masks.iter().map(|mask| &mask.bytes[..])).max(memory_for(width, height));
        let masks = image_work(memory, move || crate::proxy::segmentation::masks(vendor_masks, width, height, max))
            .await
            .map_err(|e| ProxyError::Internal(format!("mask normalisation stopped: {e}")))?
            .map_err(|e| unreadable(&schema.id, &schema.provider, format!("returned a mask litegen cannot read: {e}")))?;
        Ok(crate::types::ImageSegmentationResponse {
            id: format!("litegen-seg-{}", uuid::Uuid::new_v4()),
            created: chrono::Utc::now().timestamp(),
            model: schema.id.clone(),
            provider: schema.provider.clone(),
            masks,
            usage: Some(self.usage(plan.price_usd)),
            metadata: None,
        })
    }

    /// What an image request costs ([`Self::quote`]).
    pub async fn quote_image(
        &self,
        schema: &ModelSchema,
        request: &ImageGenerationRequest,
        plan: &Plan<ImageGenerationRequest>,
        creds: &OrgCredentials,
    ) -> Result<CostEstimate, ProxyError> {
        self.quote::<ImageCall<'_>>(schema, request, plan, creds).await
    }

    /// The adapters' own refusals of an image request ([`Self::preflight`]).
    pub async fn image_preflight(
        &self,
        schema: &ModelSchema,
        request: &ImageGenerationRequest,
        plan: &Plan<ImageGenerationRequest>,
    ) -> Result<(), ProviderError> {
        self.preflight::<ImageCall<'_>>(schema, request, plan).await
    }
}

/// Test only: a plan of deployments that all run the row asked for.
#[cfg(test)]
pub(super) struct NoRowsOfTheirOwn;

#[cfg(test)]
#[async_trait::async_trait]
impl<R: Send + Sync, Ready> MakeReady<R, Ready> for NoRowsOfTheirOwn {
    async fn make_ready(&self, _reading: &Reading<R>) -> Result<Ready, NotReady> {
        Err(NotReady::Ever("this test's deployments have no rows of their own".into()))
    }
}

/// What a vendor returned that litegen can't read: its failure, and one it
/// would only repeat. It made it, and bills it.
fn unreadable(model: &str, provider: &str, message: String) -> ProxyError {
    failure(model, provider, Some(ProviderError::Lost { message, provider_error: None, unwell: false }), None, true)
}

/// What the cache said of an image request ([`ProxyRouter::look_in_cache`]). By
/// default it wasn't asked, and keeps nothing.
#[derive(Default)]
pub struct Looked {
    outcome: CacheOutcome,
    answer: Option<ImageGenerationResponse>,
    /// Where a fresh answer goes, if the cache may keep it.
    to_cache: Option<AnswerToCache>,
}

impl Looked {
    /// Whether the cache has the answer, so that no vendor is called for it.
    pub fn is_hit(&self) -> bool {
        self.answer.is_some()
    }
}

/// What an image request got ([`ProxyRouter::generate_image_cached`]).
pub struct ImageAnswer {
    /// A cached answer is whole. A fresh one says what its images are, not
    /// where: keeping them, or handing them out inline, is the caller's.
    pub response: ImageGenerationResponse,
    pub cache: CacheOutcome,
    /// A fresh answer's images, in the order of `response.data`.
    pub images: Vec<bytes::Bytes>,
    /// Of a fresh answer the cache may keep. The caller hands it to
    /// [`ProxyRouter::cache_answer`] once the generation's row exists, so a
    /// hit always has its row behind it.
    pub to_cache: Option<AnswerToCache>,
}

/// What a call's images are, its first and any more it made (a multiview
/// model's views), each a result of its own; and the images.
fn image_results(mut output: GenerationOutput) -> (Vec<ImageResult>, Vec<bytes::Bytes>) {
    let text = |image: &GenerationOutput, name: &str| image.metadata.get(name).and_then(|v| v.as_str()).map(String::from);
    let revised_prompt = text(&output, "revised_prompt");
    let more = std::mem::take(&mut output.more);
    let each = std::iter::once(output).chain(more).enumerate().map(|(index, image)| {
        // The size it came back at (3D doc §4: an expanded canvas is
        // reported as delivered).
        let (width, height) = crate::util::content::image_size(&image.data).unzip();
        let result = ImageResult {
            url: None,
            expires_at: None,
            b64_json: None,
            revised_prompt: revised_prompt.clone(),
            view: text(&image, "view"),
            yaw_deg: image.metadata.get("yaw_deg").and_then(|v| v.as_f64()),
            direction: text(&image, "direction"),
            content_type: image.image_type(),
            width,
            height,
            index: index as u32,
        };
        (result, bytes::Bytes::from(image.data))
    });
    each.unzip()
}

/// Every image of a call with the init pasted back outside the edit area (3D
/// doc §4); an image litegen cannot read fails the call as the vendor's.
async fn preserve_output(
    mut output: GenerationOutput,
    p: Arc<crate::proxy::preserve::Preserve>,
    model: &str,
    provider: &str,
) -> Result<GenerationOutput, ProxyError> {
    let content_type = if p.webp { "image/webp" } else { "image/png" };
    let made = std::iter::once(&output).chain(&output.more).map(|image| &image.data[..]);
    let memory = picture_memory(made).max(memory_for(p.width, p.height));
    let joined = image_work(memory, move || -> Result<GenerationOutput, image::ImageError> {
        output.data = crate::proxy::preserve::composite(&output.data, &p)?;
        output.content_type = content_type.into();
        for more in &mut output.more {
            more.data = crate::proxy::preserve::composite(&more.data, &p)?;
            more.content_type = content_type.into();
        }
        Ok(output)
    })
    .await
    .map_err(|e| ProxyError::Internal(format!("preservation stopped: {e}")))?;
    joined.map_err(|e| unreadable(model, provider, format!("returned an image litegen cannot read to preserve: {e}")))
}
