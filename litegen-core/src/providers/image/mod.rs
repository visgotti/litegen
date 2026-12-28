//! Image generation: an adapter for each vendor, and what they share.
//!
//! A vendor makes an image while the call is open, or takes it on as a job.
//! Either way the call may take [`LONGEST_CALL`] and goes out through
//! `vendor_call::send`, which says what a failure means. A job is waited for by
//! [`wait_for`] and asked about later by [`look_again`]. What was made is
//! downloaded by [`fetch_result`], or decoded by [`inline_image`]
//! ([`image_at`] does whichever an answer asks for), and [`output`] types it.

pub mod alibaba;
pub mod bedrock;
pub mod bfl;
pub mod bytedance;
pub mod fal;
pub mod google;
pub mod ideogram;
pub mod kling;
pub mod leonardo;
pub mod luma;
pub mod minimax;
pub mod mock;
pub mod openai;
pub mod pixellab;
pub mod recraft;
pub mod replicate;
pub mod runway;
pub mod tokenhub;
pub mod tripo;
pub mod vidu;
pub mod visual_mock;
pub mod xai;

use std::collections::HashMap;
use std::future::Future;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::providers::vendor_call::{self, Answer, Call};
use crate::providers::{Failure, GenerationOutput, ImageExtras, ImageJobPoll, Made, PollBudget, ProviderError};

// ─── The clients ────────────────────────────────────────────────────────────

/// How long an image vendor may take to answer a call: the longest an operator
/// can let one run (`vendor_timeout_seconds`). So the operator's own limit is
/// the one that ends a slow image, and raising it gives the image the time. A
/// client that gave up first would lose an image its vendor goes on making,
/// and bills.
pub(crate) const LONGEST_CALL: Duration = Duration::from_secs(3600);

/// The client results are downloaded with ([`fetch_result`]): no key, none of
/// the operator's headers, only public addresses, and no redirects, so a URL
/// that passed the public-address check can't bounce into a private one.
pub(crate) fn download_client() -> reqwest::Client {
    crate::util::ssrf::public_only_download_client(Duration::from_secs(120), Duration::from_secs(30))
}

// ─── What a request asks for ────────────────────────────────────────────────

/// The exact size a request asks for, as width and height. The validator writes
/// it as `1024x768`, however the caller spelled it.
pub(crate) fn asked_size(extras: &ImageExtras) -> Option<(u32, u32)> {
    let (w, h) = extras.size.as_deref()?.split_once('x')?;
    Some((w.parse().ok()?, h.parse().ok()?))
}

/// The pixels of a size.
pub(crate) fn pixels((w, h): (u32, u32)) -> u64 {
    u64::from(w) * u64::from(h)
}

// ─── A job, from its submit to its image ────────────────────────────────────

/// How often a job is asked about, unless its vendor says otherwise. The
/// adapters' own tests ask a server beside them, which needs no such rest.
pub(crate) const ASK_EVERY: Duration = Duration::from_millis(if cfg!(test) { 20 } else { 2_000 });

/// How long a vendor has to answer a question about a job. It is asked again
/// after that.
pub(crate) const ANSWER_WITHIN: Duration = Duration::from_secs(30);

/// Ask `vendor` about a job it took: a call that bills nothing.
pub(crate) async fn ask(question: reqwest::RequestBuilder, vendor: &str) -> Result<Answer, ProviderError> {
    vendor_call::send(question.timeout(ANSWER_WITHIN), vendor, Call::Free).await
}

/// Wait for a job its vendor took: its finished answer.
///
/// `look` asks about it once. `Some` is the answer that says it is done, `None`
/// says it is still being made, and a final error ends the wait: the vendor's
/// word on the job ([`failed`]), or that nobody can learn what became of it. An
/// error that may pass (no answer, one that broke off, a gateway's page) says
/// nothing about the job, which is the vendor's by now: it is asked about again
/// every `every`, or once the wait a 429 named is over, for as long as litegen
/// waits for the call. Then it ends as a timeout.
pub(crate) async fn wait_until_done<T, Look>(every: Duration, mut look: impl FnMut() -> Look) -> Result<T, ProviderError>
where
    Look: Future<Output = Result<Option<T>, ProviderError>>,
{
    let started = Instant::now();
    // As long as litegen waits for this call (the vendor timeout,
    // docs/gateway-settings.md); 4 minutes when an adapter is called directly.
    let mut budget = PollBudget::new(Duration::from_secs(240), every);
    let mut not_before = started;
    while budget.next().await {
        if Instant::now() < not_before {
            continue;
        }
        match look().await {
            Ok(Some(answer)) => return Ok(answer),
            Ok(None) => {}
            Err(ProviderError::RateLimited { retry_after_ms, .. }) => {
                not_before = Instant::now().checked_add(Duration::from_millis(retry_after_ms)).unwrap_or(not_before);
            }
            Err(e) if e.is_retryable() => {}
            Err(e) => return Err(e),
        }
    }
    Err(ProviderError::Timeout { timeout_ms: budget.total_ms(started) })
}

/// [`wait_until_done`], then the image `finish` makes of the answer. The job is
/// on record (`VendorJobSink`), so one that outlasts the call is never sent
/// again but delivered later ([`look_again`]).
pub(crate) async fn wait_for<T, Look, Finish>(
    every: Duration,
    look: impl FnMut() -> Look,
    finish: impl FnOnce(T) -> Finish,
) -> Result<GenerationOutput, ProviderError>
where
    Look: Future<Output = Result<Option<T>, ProviderError>>,
    Finish: Future<Output = Result<GenerationOutput, NoImage>>,
{
    let answer = wait_until_done(every, look).await?;
    delivered(finish(answer).await)
}

/// The image of a job on record. One whose host is down for now is delivered
/// later, as one still being made at the deadline is: the call ends the same
/// way.
pub(crate) fn delivered(image: Result<GenerationOutput, NoImage>) -> Result<GenerationOutput, ProviderError> {
    image.map_err(|none| match none {
        NoImage::OutOfReach(why) if why.is_retryable() => ProviderError::Timeout { timeout_ms: 0 },
        none => none.into(),
    })
}

/// One look at a job a call left running
/// ([`ImageProvider::poll_job`](crate::providers::ImageProvider::poll_job)),
/// with the `look` and the `finish` that call waited with. What failed in
/// passing, the download included, is tried once: the next look is the next try.
pub(crate) async fn look_again<T, Finish>(
    look: impl Future<Output = Result<Option<T>, ProviderError>>,
    finish: impl FnOnce(T) -> Finish,
) -> Result<ImageJobPoll, ProviderError>
where
    Finish: Future<Output = Result<GenerationOutput, NoImage>>,
{
    let image = match look.await {
        Ok(None) => return Ok(ImageJobPoll::Running),
        Ok(Some(answer)) => crate::providers::with_deadline(Instant::now(), finish(answer)).await.map_err(NoImage::why),
        Err(e) => Err(e),
    };
    match image {
        Ok(image) => Ok(ImageJobPoll::Done(image)),
        // It may come next time, or another replica may be able to ask.
        Err(e) if e.is_retryable() || e.before_any_call() => Err(e),
        // The vendor's word on the job, or what litegen can never learn.
        Err(e) => Ok(ImageJobPoll::Failed(e.of_a_job())),
    }
}

/// Work a vendor took that has no image to show, by its `answer`: the vendor's
/// own word that it made none ([`Failure::by_vendor`]), or a success that names
/// none, which is no such word (`"…"`). The same call isn't sent again. A
/// route's next deployment may be asked only when this one's vendor made
/// nothing: both could be paid for one image otherwise.
pub(crate) fn failed(failure: impl Into<Failure>, answer: &Value) -> ProviderError {
    let failure = failure.into();
    let (made, message, provider_error) = (failure.made(), failure.into(), Some(answer.clone()));
    match made {
        Made::Nothing => ProviderError::Verdict { message, status_code: None, provider_error },
        Made::Maybe => ProviderError::Lost { message, provider_error, unwell: false },
    }
}

/// `why` an answer has no image, given the list it names its images in
/// (`listed`): the vendor's word that it made none when the list is there, and
/// empty.
pub(crate) fn by_its_list(listed: &Value, why: impl Into<String>) -> Failure {
    let none = listed.as_array().is_some_and(Vec::is_empty);
    Failure::new(why, if none { Made::Nothing } else { Made::Maybe })
}

/// An answer about a job that names a state its vendor doesn't document, or
/// none: the call fails now, naming it, rather than asking to the end. What
/// became of the job is anybody's guess.
pub(crate) fn unknown_state(vendor: &str, state: Option<&str>) -> ProviderError {
    ProviderError::Lost { message: crate::providers::video::unknown_state_message(vendor, state), provider_error: None, unwell: false }
}

// ─── The image ──────────────────────────────────────────────────────────────

/// Why there is no image of work its vendor finished.
#[derive(Debug)]
pub(crate) enum NoImage {
    /// The vendor made none, by its own word ([`ProviderError::Verdict`]): a
    /// refusal, as any other.
    Refused(ProviderError),
    /// The vendor made it, or may have, and bills it, but its answer names none,
    /// what came can't be read, or its host doesn't hand it out. Whether it may
    /// still come is the error's `is_retryable`. It is never a reason to have
    /// the image made again, here or by another vendor, so taken as the call's
    /// own error (`?`) it is [`ProviderError::Lost`].
    OutOfReach(ProviderError),
}

impl NoImage {
    fn why(self) -> ProviderError {
        match self {
            Self::Refused(why) | Self::OutOfReach(why) => why,
        }
    }
}

impl From<ProviderError> for NoImage {
    fn from(why: ProviderError) -> Self {
        match why {
            ProviderError::Verdict { .. } => Self::Refused(why),
            why => Self::OutOfReach(why),
        }
    }
}

impl From<NoImage> for ProviderError {
    fn from(none: NoImage) -> Self {
        match none {
            NoImage::OutOfReach(why) => {
                let unwell = why.is_retryable();
                match why {
                    ProviderError::RequestFailed { message, provider_error, .. } | ProviderError::RateLimited { message, provider_error, .. } => {
                        ProviderError::Lost { message, provider_error, unwell }
                    }
                    why => why,
                }
            }
            NoImage::Refused(why) => why,
        }
    }
}

/// How many times a call asks for a finished image whose host fails in
/// passing, and how long it waits between two.
const TRIES: usize = 3;
const TRY_AGAIN_AFTER: Duration = Duration::from_millis(if cfg!(test) { 20 } else { 1000 });

/// Download the image a vendor's answer names: without credentials, only from
/// a public address (`public_only`; the tests' mock vendors run on loopback),
/// and at most 64 MiB. A failure that may pass is tried again while the call
/// lasts.
///
/// Every adapter downloads its results here. The download is noted
/// ([`noting_result_download`](crate::providers::noting_result_download)), so
/// the poller's budget for the vendor's answer never cuts it.
pub(crate) async fn fetch_result(client: &reqwest::Client, url: &str, public_only: bool, vendor: &str) -> Result<Vec<u8>, NoImage> {
    use crate::providers::model3d::download::{fetch_asset, AssetError};
    crate::providers::note_result_download();
    let mut budget = PollBudget::new(Duration::from_secs(60), TRY_AGAIN_AFTER);
    let mut tries = 1;
    loop {
        let passing = match fetch_asset(client, url, 64 * 1024 * 1024, public_only, vendor).await {
            Ok((bytes, _)) => return Ok(bytes),
            Err(AssetError::Gone(why)) => {
                return Err(NoImage::OutOfReach(ProviderError::RequestFailed {
                    message: format!("{vendor} result could not be fetched: {why}"),
                    status_code: None,
                    provider_error: None,
                    retryable: false,
                }))
            }
            Err(AssetError::Transient(why)) => why,
        };
        if tries == TRIES || !budget.next().await {
            return Err(NoImage::OutOfReach(passing));
        }
        tries += 1;
    }
}

/// The bytes of an image `vendor` sent in its answer as base64, with or
/// without a `data:` head.
pub(crate) fn inline_image(b64: &str, vendor: &str) -> Result<Vec<u8>, NoImage> {
    let why = match crate::util::content::decode_base64(b64) {
        Ok(bytes) if !bytes.is_empty() => return Ok(bytes),
        Ok(_) => "empty".to_string(),
        Err(e) => format!("not base64: {e}"),
    };
    Err(NoImage::OutOfReach(ProviderError::RequestFailed {
        message: format!("{vendor}'s image is {why}"),
        status_code: None,
        provider_error: None,
        retryable: false,
    }))
}

/// The bytes of the image `at` a place in `vendor`'s answer, held as OpenAI's
/// Images API holds one, which other vendors copy: inline in `b64_json`, else
/// behind a link in `url` ([`fetch_result`]).
pub(crate) async fn image_at(answer: &Value, at: &str, client: &reqwest::Client, public_only: bool, vendor: &str) -> Result<Vec<u8>, NoImage> {
    let named = |field: &str| answer.pointer(at)?[field].as_str().filter(|text| !text.is_empty());
    match (named("b64_json"), named("url")) {
        (Some(b64), _) => inline_image(b64, vendor),
        (None, Some(url)) => fetch_result(client, url, public_only, vendor).await,
        (None, None) => {
            // An `error`, beside the images or in the place of one, says that it
            // made none. A bare `message` may as well be "success".
            let none = answer.pointer(at).unwrap_or(&Value::Null);
            let erred = [answer, none].into_iter().find(|said| !said["error"].is_null() && vendor_call::vendor_words(said).is_some());
            let words = vendor_call::vendor_words(erred.unwrap_or(answer)).map(|words| format!(": {words}")).unwrap_or_default();
            let why = format!("{vendor}'s answer has no image{words}");
            let listed = at.rsplit_once('/').and_then(|(list, _)| answer.pointer(list)).unwrap_or(&Value::Null);
            Err(failed(if erred.is_some() { Failure::by_vendor(why) } else { by_its_list(listed, why) }, answer).into())
        }
    }
}

/// The one image of a call, typed by its own bytes, or as `otherwise` when they
/// don't say.
pub(crate) fn output(data: Vec<u8>, otherwise: &str, metadata: HashMap<String, Value>) -> GenerationOutput {
    let svg = || is_svg(&data).then_some("image/svg+xml");
    let content_type = crate::util::content::image_content_type(&data).or_else(svg).unwrap_or(otherwise).to_string();
    GenerationOutput { data, content_type, metadata, more: Vec::new() }
}

/// Whether bytes are an SVG document. The sniffer a caller's image goes through
/// doesn't know one: no vendor takes it.
fn is_svg(bytes: &[u8]) -> bool {
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(512)]);
    let head = head.trim_start_matches('\u{feff}').trim_start();
    (head.starts_with("<?xml") || head.starts_with("<svg")) && head.contains("<svg")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::{ImageProvider, ProviderCredentials, ProviderInstanceConfig};
    use serde_json::json;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n....";

    /// The one reader of an image in an answer: inline or behind a link, never
    /// an empty success, and typed by its bytes, an SVG's included.
    #[tokio::test]
    async fn an_image_is_read_from_an_answer_in_either_form() {
        use base64::Engine;
        let b64 = |bytes: &[u8]| base64::engine::general_purpose::STANDARD.encode(bytes);
        let server = MockServer::start().await;
        the_image_answers(&server, ResponseTemplate::new(200).set_body_bytes(PNG), None).await;
        let link = format!("{}/result.png", server.uri());
        let client = download_client();
        let read = |answer: Value| {
            let client = client.clone();
            async move { image_at(&answer, "/data/0", &client, false, "Acme").await.map_err(ProviderError::from) }
        };
        for answer in
            [json!({ "b64_json": b64(PNG) }), json!({ "url": link }), json!({ "b64_json": format!("data:image/png;base64,{}", b64(PNG)), "url": link })]
        {
            assert_eq!(read(json!({ "data": [answer] })).await.expect("an image"), PNG, "{answer}");
        }
        for (answer, why) in [
            (json!({ "data": [] }), "Acme's answer has no image"),
            (json!({ "data": [{ "b64_json": "", "url": "" }] }), "Acme's answer has no image"),
            (json!({ "data": [], "error": { "message": "withheld" } }), "Acme's answer has no image: withheld"),
            (json!({ "data": [{ "b64_json": "%%" }] }), "Acme's image is not base64"),
            (json!({ "data": [{ "b64_json": "data:image/png;base64," }] }), "Acme's image is empty"),
        ] {
            let e = read(answer.clone()).await.expect_err("no image");
            assert!(!e.is_retryable() && e.to_string().contains(why), "{answer}: {e}");
        }
        for (bytes, kind) in [
            (PNG, "image/png"),
            ("<svg/>".as_bytes(), "image/svg+xml"),
            ("\u{feff}<?xml version=\"1.0\"?>\n<svg/>".as_bytes(), "image/svg+xml"),
            ("<?xml version=\"1.0\"?><html/>".as_bytes(), "image/jpeg"),
            ("?".as_bytes(), "image/jpeg"),
        ] {
            assert_eq!(output(bytes.to_vec(), "image/jpeg", HashMap::new()).content_type, kind);
        }
    }

    /// An answer that says why it has no image is the vendor's refusal, as one
    /// with a status is. One that doesn't, or whose image litegen can't have, may
    /// hide an image that was made, and is billed: it is lost, and nobody makes it
    /// again. Only a host that is down says that a vendor is unwell.
    #[tokio::test]
    async fn an_answer_without_an_image_is_a_refusal_and_an_image_out_of_reach_is_lost() {
        let server = MockServer::start().await;
        for (at, status) in [("/gone.png", 404), ("/down.png", 503)] {
            Mock::given(path(at)).respond_with(ResponseTemplate::new(status)).mount(&server).await;
        }
        let client = download_client();
        for (answer, lost, unwell) in [
            (json!({ "error": { "message": "withheld" } }), false, false),
            (json!({ "created": 1 }), true, false),
            (json!({ "b64_json": "%%" }), true, false),
            (json!({ "url": format!("{}/gone.png", server.uri()) }), true, false),
            (json!({ "url": format!("{}/down.png", server.uri()) }), true, true),
        ] {
            let e = ProviderError::from(image_at(&answer, "", &client, false, "Acme").await.expect_err("no image"));
            assert!(!e.is_retryable(), "{answer}: {e:?}");
            assert_eq!((matches!(e, ProviderError::Lost { .. }), e.says_the_deployment_is_unhealthy()), (lost, unwell), "{answer}: {e:?}");
        }
    }

    /// BFL with a finished job `t1`, whose image is at `/result.png` on the
    /// same server.
    async fn bfl_with_a_finished_job(server: &MockServer) -> bfl::BflProvider {
        let at = server.uri();
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "t1", "polling_url": format!("{at}/v1/get_result?id=t1") })))
            .mount(server)
            .await;
        Mock::given(method("GET"))
            .and(path("/v1/get_result"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "status": "Ready", "result": { "sample": format!("{at}/result.png") } })))
            .mount(server)
            .await;
        let mut p = bfl::BflProvider::new();
        p.public_assets_only = false;
        p.configure(ProviderInstanceConfig {
            api_base: Some(at),
            credentials: ProviderCredentials { api_key: Some("k".into()), ..Default::default() },
            ..Default::default()
        });
        p
    }

    /// `/result.png` answers with `answer`, its first `times` times or always.
    async fn the_image_answers(server: &MockServer, answer: ResponseTemplate, times: Option<u64>) {
        let mock = Mock::given(method("GET")).and(path("/result.png")).respond_with(answer);
        match times {
            Some(n) => mock.up_to_n_times(n).with_priority(1).mount(server).await,
            None => mock.mount(server).await,
        }
    }

    async fn downloads(server: &MockServer) -> usize {
        server.received_requests().await.unwrap().iter().filter(|r| r.url.path() == "/result.png").count()
    }

    fn row(id: &str) -> crate::capabilities::ModelSchema {
        crate::capabilities::CapabilityRegistry::shipped().get(id).expect("the row").clone()
    }

    fn extras() -> ImageExtras {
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
            response_format: "url".into(),
            edit: None,
            views: Vec::new(),
            extra: None,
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

    async fn generate(p: &bfl::BflProvider, extras: &ImageExtras) -> Result<crate::providers::GenerationOutput, ProviderError> {
        let base = serde_json::from_value(json!({ "prompt": "a lighthouse", "model": "bfl/flux-2-pro" })).unwrap();
        p.generate(&row("bfl/flux-2-pro"), &base, extras, &Default::default()).await
    }

    /// The vendor has finished the image and billed it, so a CDN's
    /// 503 or a dropped connection is asked again before anything is given up.
    #[tokio::test]
    async fn a_finished_image_is_asked_for_again_when_its_download_fails_in_passing() {
        let server = MockServer::start().await;
        let p = bfl_with_a_finished_job(&server).await;
        the_image_answers(&server, ResponseTemplate::new(503), Some(2)).await;
        the_image_answers(&server, ResponseTemplate::new(200).insert_header("content-type", "image/png").set_body_bytes(PNG), None).await;
        let got = generate(&p, &extras()).await;
        assert_eq!(got.expect("the third try has it").data, PNG);
        assert_eq!(downloads(&server).await, 3);
    }

    /// A link that is gone is the vendor's last word: asked once, and the
    /// call ends.
    #[tokio::test]
    async fn a_link_that_is_gone_is_not_asked_again() {
        let server = MockServer::start().await;
        let p = bfl_with_a_finished_job(&server).await;
        the_image_answers(&server, ResponseTemplate::new(403), None).await;
        let e = generate(&p, &extras()).await.expect_err("no image");
        assert!(matches!(&e, ProviderError::Lost { message, unwell: false, .. } if message.contains("403")), "{e:?}");
        assert_eq!(downloads(&server).await, 1);
    }

    /// The list an answer names its images in says that the vendor made none
    /// when it is empty, and nothing when it is missing.
    #[test]
    fn an_empty_list_of_images_is_the_vendors_word() {
        for (answer, made) in [
            (json!({ "images": [] }), Made::Nothing),
            (json!({ "images": [{}] }), Made::Maybe),
            (json!({}), Made::Maybe),
            (json!({ "images": null }), Made::Maybe),
        ] {
            assert_eq!(by_its_list(&answer["images"], "none").made(), made, "{answer}");
            assert_eq!(matches!(failed(by_its_list(&answer["images"], "none"), &answer), ProviderError::Verdict { .. }), made == Made::Nothing, "{answer}");
        }
    }

    /// A late look that ends its job says what the vendor made of it. One that
    /// could ask nobody ends nothing.
    #[tokio::test]
    async fn a_late_look_says_what_its_vendor_made() {
        let server = MockServer::start().await;
        let answer = |status: u16, body: Value| ResponseTemplate::new(status).set_body_json(body);
        for (what, says, made) in [
            ("it failed", answer(200, json!({ "status": "Error" })), Made::Nothing),
            ("it turned the request away", answer(200, json!({ "status": "Request Moderated" })), Made::Nothing),
            // "You are not charged for requests that return a moderated status."
            ("it withheld what it made, and doesn't bill it", answer(200, json!({ "status": "Content Moderated" })), Made::Nothing),
            ("it no longer knows the job", answer(200, json!({ "status": "Task not found" })), Made::Maybe),
            ("the question was refused", answer(404, json!({ "detail": "Not found" })), Made::Maybe),
            ("nobody knows its state", answer(200, json!({ "status": "Melted" })), Made::Maybe),
            ("its image is gone", answer(200, json!({ "status": "Ready", "result": { "sample": format!("{}/gone.png", server.uri()) } })), Made::Maybe),
            ("it names no image", answer(200, json!({ "status": "Ready" })), Made::Maybe),
        ] {
            server.reset().await;
            Mock::given(path("/v1/get_result")).respond_with(says).mount(&server).await;
            let mut p = bfl::BflProvider::new();
            p.public_assets_only = false;
            p.configure(ProviderInstanceConfig {
                api_base: Some(server.uri()),
                credentials: ProviderCredentials { api_key: Some("k".into()), ..Default::default() },
                ..Default::default()
            });
            match p.poll_job("bfl/flux-2-pro", "t1", None).await {
                Ok(ImageJobPoll::Failed(failure)) => assert_eq!(failure.made(), made, "{what}: {failure}"),
                other => panic!("{what}: {other:?}"),
            }
        }
        let without_a_key = bfl::BflProvider::new().poll_job("bfl/flux-2-pro", "t1", None).await;
        assert!(matches!(&without_a_key, Err(e) if e.before_any_call()), "{without_a_key:?}");
    }

    /// An image whose host stays down is delivered later, as one
    /// still being made at the deadline is: the call ends as a timeout with
    /// the job recorded, and the poller's look, which asks once, says to come
    /// back. Both ended the job as failed, refunded, though BFL had billed it.
    #[tokio::test]
    async fn a_finished_image_whose_host_is_down_is_delivered_later() {
        let server = MockServer::start().await;
        let p = bfl_with_a_finished_job(&server).await;
        the_image_answers(&server, ResponseTemplate::new(503), None).await;
        let extras = extras();
        let e = generate(&p, &extras).await.expect_err("no image yet");
        assert!(matches!(e, ProviderError::Timeout { .. }), "{e:?}");
        assert_eq!(extras.vendor_job.get().as_deref(), Some("t1"));

        let before = downloads(&server).await;
        let look = p.poll_job("bfl/flux-2-pro", "t1", extras.vendor_job.resume().as_ref()).await;
        assert!(matches!(&look, Err(e) if e.is_retryable()), "{look:?}");
        assert_eq!(downloads(&server).await - before, 1, "the next look is the next try");

        // Its host is back.
        server.reset().await;
        let p = bfl_with_a_finished_job(&server).await;
        the_image_answers(&server, ResponseTemplate::new(200).set_body_bytes(PNG), None).await;
        let look = p.poll_job("bfl/flux-2-pro", "t1", None).await;
        assert!(matches!(&look, Ok(ImageJobPoll::Done(image)) if image.data == PNG), "{look:?}");
    }
}
