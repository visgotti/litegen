//! A free check of a provider key against its vendor.
//!
//! Each vendor has one [`Question`]: a request that costs nothing and needs
//! the key (its balance, its account, its model list), and how to read the
//! answer. Its image, video and 3D adapters share it, and each asks it with
//! its own client, base, auth and credential, so `api_base`, `region`,
//! `extra_headers`, key pools and signing apply as they do to a generation.
//! A vendor whose requests are signed builds the request itself and calls
//! [`ask`].
//!
//! `check_key` on the provider traits is the way in: `GET /health` reports it
//! for every provider, and an import of keys asks it about each one.
//!
//! Never ask with a request that could start, reserve or bill a job, even one
//! that looks sure to be refused. A vendor that offers nothing free answers
//! [`KeyVerdict::Unknown`], and says why.

use crate::providers::auth::{AuthSpec, ProviderCredentials};
use crate::providers::vendor_call::{cause, vendor_words, without_keys};
use crate::providers::ProviderError;
use serde_json::Value;
use std::time::Duration;

/// How long a check waits for the vendor, its answer's body included.
pub const LIMIT: Duration = Duration::from_secs(10);

/// What a vendor said about a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum KeyVerdict {
    /// The vendor recognised the key. An account with no credit left has a
    /// good key: the message says so.
    Accepted,
    /// The vendor said the key is wrong, revoked or not allowed.
    Refused,
    /// Nothing was learned about the key: no connection, a timeout, a 5xx, a
    /// 429, an answer the vendor's docs don't explain, or no free way to ask.
    Unknown,
}

/// The answer to "does the vendor take this key?".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyCheck {
    pub verdict: KeyVerdict,
    /// The vendor takes the key, and its account can't pay: nothing is made on
    /// it until somebody tops it up.
    pub no_credit: bool,
    /// One sentence for the operator, with the vendor's own words where it
    /// gave any. It never holds the key.
    pub message: String,
    /// How long the vendor took. `None` when nothing was sent.
    pub latency_ms: Option<u64>,
}

impl KeyCheck {
    pub fn accepted(message: impl Into<String>) -> Self {
        Self { verdict: KeyVerdict::Accepted, no_credit: false, message: message.into(), latency_ms: None }
    }

    pub fn refused(message: impl Into<String>) -> Self {
        Self { verdict: KeyVerdict::Refused, no_credit: false, message: message.into(), latency_ms: None }
    }

    pub fn unknown(message: impl Into<String>) -> Self {
        Self { verdict: KeyVerdict::Unknown, no_credit: false, message: message.into(), latency_ms: None }
    }

    /// Whether a generation can be had on the key, as far as the vendor says.
    pub fn is_good(&self) -> bool {
        self.verdict == KeyVerdict::Accepted && !self.no_credit
    }
}

/// The most of an answer's body that is read. A real one is small, and an
/// `api_base` can point anywhere.
const MAX_BODY: usize = 1024 * 1024;

/// What a vendor answered, for a [`Question`]'s `read`.
pub(crate) struct Answer {
    vendor: &'static str,
    pub status: u16,
    pub headers: reqwest::header::HeaderMap,
    /// Null when the answer isn't JSON.
    pub body: Value,
    text: String,
    /// What it was asked with, which some vendors echo.
    secrets: Vec<String>,
}

impl Answer {
    /// The vendor took the key.
    pub fn accepted(&self) -> KeyCheck {
        KeyCheck::accepted(format!("{} accepted the key", self.vendor))
    }

    /// The vendor took the key, and the account can't pay for anything.
    pub fn no_credit(&self) -> KeyCheck {
        let check = KeyCheck::accepted(format!("{} accepted the key, but the account has no credit{}", self.vendor, self.said()));
        KeyCheck { no_credit: true, ..check }
    }

    /// The vendor knows the key, which may not do `what` ("list models"), the
    /// thing this check asks for. That isn't a bad key: a generation needs
    /// other permissions.
    pub fn not_permitted(&self, what: &str) -> KeyCheck {
        KeyCheck::accepted(format!("{} accepted the key, though it may not {what}, which is all this check asks", self.vendor))
    }

    /// The vendor turned the key down.
    pub fn refused(&self) -> KeyCheck {
        let status = if (200..300).contains(&self.status) { String::new() } else { format!(" (HTTP {})", self.status) };
        KeyCheck::refused(format!("{} refused the key{status}{}", self.vendor, self.said()))
    }

    /// The vendor turned a signed request down for its date, before it judged
    /// the key: this server's clock is off.
    pub fn wrong_time(&self) -> KeyCheck {
        KeyCheck::unknown(format!("{} turned the request's date down, so the key wasn't checked (is this server's clock right?){}", self.vendor, self.said()))
    }

    /// The answer doesn't say whether the key is good.
    pub fn unclear(&self) -> KeyCheck {
        KeyCheck::unknown(format!("{} answered HTTP {}, which doesn't say whether the key is good{}", self.vendor, self.status, self.said()))
    }

    /// The vendor's own words about what went wrong, from the error envelopes
    /// vendors use, or the answer itself when it is plain text; cut to a
    /// line's length, without the key.
    pub fn words(&self) -> Option<String> {
        let plain = || (self.body.is_null() && !self.text.trim_start().starts_with('<')).then_some(self.text.as_str());
        // The key goes first: one cut in two would no longer be found.
        let words = without_keys(&self.secrets, vendor_words(&self.body).or_else(plain)?);
        let line = words.split_whitespace().collect::<Vec<_>>().join(" ");
        match line.char_indices().nth(200) {
            // Vendors that answer every call in one envelope say this when all went well.
            _ if ["", "ok", "success", "succeed"].contains(&line.to_ascii_lowercase().as_str()) => None,
            Some((cut, _)) => Some(format!("{}…", &line[..cut])),
            None => Some(line),
        }
    }

    /// `": <the vendor's words>"`, to end a message with, or nothing.
    fn said(&self) -> String {
        self.words().map(|w| format!(": {w}")).unwrap_or_default()
    }

    /// Whether something other than the vendor's API answered: a web page, the
    /// Cloudflare that many vendors sit behind, or a success that isn't JSON.
    /// @see <https://gitlab.com/gitlab-org/gitlab/-/issues/223293> (2026-12-23) — Cloudflare's 403 to
    ///   a client that isn't a browser, whose whole body is "error code: 1010"
    fn not_the_api(&self) -> bool {
        let text = self.text.trim_start();
        text.starts_with('<') || text.starts_with("error code: 1") || (self.body.is_null() && self.status < 300)
    }

    /// What the status says where the vendor's own reading says nothing.
    fn common_reading(&self) -> KeyCheck {
        let unchecked = |why: &str| KeyCheck::unknown(format!("{} {why} (HTTP {}), so the key wasn't checked{}", self.vendor, self.status, self.said()));
        match self.status {
            429 => unchecked("is limiting requests"),
            500..=599 => unchecked("has a problem of its own"),
            _ if self.not_the_api() => KeyCheck::unknown(format!(
                "{} answered HTTP {} with something that isn't its API's{}, so the key wasn't checked: is api_base right, and no firewall in the way?",
                self.vendor,
                self.status,
                self.words().map(|w| format!(" ({w})")).unwrap_or_default()
            )),
            200..=299 => self.accepted(),
            401 | 403 => self.refused(),
            402 => self.no_credit(),
            _ => self.unclear(),
        }
    }
}

/// How a vendor's answer reads where its status isn't enough: `None` leaves
/// it to the common reading (2xx with JSON: accepted; 401 and 403: refused;
/// 402: accepted, no credit; anything else: unknown). It never sees a web page
/// or a firewall's block, which is no vendor's word on a key.
pub(crate) type Read = fn(&Answer) -> Option<KeyCheck>;

/// One vendor's free question about a key: a `GET` its adapters share.
pub(crate) struct Question {
    vendor: &'static str,
    path: &'static str,
    read: Read,
    finish: fn(reqwest::RequestBuilder) -> reqwest::RequestBuilder,
}

impl Question {
    /// `GET <api_base><path>`, answered by `vendor` (as messages name it).
    pub const fn get(vendor: &'static str, path: &'static str, read: Read) -> Self {
        Self { vendor, path, read, finish: |request| request }
    }

    /// What the request needs besides the key: a version header, a date range.
    pub const fn with(mut self, finish: fn(reqwest::RequestBuilder) -> reqwest::RequestBuilder) -> Self {
        self.finish = finish;
        self
    }

    /// Ask it as an adapter's generation would be sent: its client (the
    /// operator's `extra_headers`), base, auth scheme and credential.
    pub async fn ask(
        &self,
        client: &reqwest::Client,
        api_base: &str,
        auth: &AuthSpec,
        creds: Result<impl Into<ProviderCredentials>, ProviderError>,
    ) -> KeyCheck {
        let request = creds.map(Into::into).and_then(|creds| {
            let request = (self.finish)(client.get(format!("{api_base}{}", self.path)));
            Ok((crate::providers::auth::apply(auth, &creds, request)?, creds))
        });
        ask(self.vendor, request, self.read).await
    }
}

/// Send `request` once, within [`LIMIT`], and read what comes back. `request`
/// comes with the credential it is authenticated with, which is kept out of
/// the message, or is the reason there is none to ask with.
pub(crate) async fn ask(vendor: &'static str, request: Result<(reqwest::RequestBuilder, ProviderCredentials), ProviderError>, read: Read) -> KeyCheck {
    ask_within(LIMIT, vendor, request, read).await
}

async fn ask_within(
    limit: Duration,
    vendor: &'static str,
    request: Result<(reqwest::RequestBuilder, ProviderCredentials), ProviderError>,
    read: Read,
) -> KeyCheck {
    let (request, creds) = match request {
        Ok(request) => request,
        Err(ProviderError::NotConfigured(_)) => return KeyCheck::unknown(format!("{vendor} has no key configured")),
        Err(e) => return KeyCheck::unknown(format!("{vendor} can't be asked about the key: {e}")),
    };
    let started = std::time::Instant::now();
    let secrets: Vec<String> = [creds.api_key, creds.key_secret].into_iter().flatten().filter(|s| s.len() >= 8).collect();
    let mut check = match answer(vendor, request.timeout(limit), secrets.clone()).await {
        Ok(answer) if answer.not_the_api() => answer.common_reading(),
        Ok(answer) => read(&answer).unwrap_or_else(|| answer.common_reading()),
        // Nothing was sent.
        Err(e) if e.is_builder() => {
            let why = match cause(e) {
                why if why.contains("header value") => "it holds a character that can't be sent, such as a line break".to_string(),
                why => why,
            };
            return KeyCheck::unknown(format!("{vendor} can't be asked about the key: {why}"));
        }
        Err(e) if e.is_timeout() => KeyCheck::unknown(format!("{vendor} didn't answer within {limit:?}, so the key wasn't checked")),
        Err(e) => KeyCheck::unknown(format!("{vendor} couldn't be reached, so the key wasn't checked: {}", cause(e))),
    };
    check.latency_ms = Some(started.elapsed().as_millis() as u64);
    check.message = without_keys(&secrets, &check.message);
    check
}

async fn answer(vendor: &'static str, request: reqwest::RequestBuilder, secrets: Vec<String>) -> Result<Answer, reqwest::Error> {
    let mut resp = crate::providers::inject_trace_headers(request).send().await?;
    let (status, headers) = (resp.status(), resp.headers().clone());
    let mut bytes = Vec::new();
    loop {
        match resp.chunk().await {
            Ok(Some(chunk)) if bytes.len() < MAX_BODY => bytes.extend_from_slice(&chunk),
            Ok(_) => break,
            // An error status says enough without its body; a success doesn't.
            Err(e) if status.is_success() => return Err(e),
            Err(_) => break,
        }
    }
    let text = String::from_utf8_lossy(&bytes).into_owned();
    Ok(Answer { vendor, status: status.as_u16(), headers, body: serde_json::from_str(&text).unwrap_or(Value::Null), text, secrets })
}

/// What a vendor's own test needs: its adapters asked, one after another,
/// against a mock of the vendor.
#[cfg(test)]
pub(crate) mod testing {
    use super::{KeyCheck, KeyVerdict};
    use crate::providers::{ImageProvider, Model3dProvider, ProviderCredentials, ProviderInstanceConfig, VideoProvider};
    use serde_json::Value;
    use wiremock::{Mock, MockServer, Request, ResponseTemplate};

    /// The credential every adapter is given: `KEY` for a vendor that takes
    /// one, the pair for a signing vendor.
    pub(crate) const KEY: &str = "the-key";
    pub(crate) const KEY_ID: &str = "AKIDTHEKEY";

    type Asked = std::pin::Pin<Box<dyn std::future::Future<Output = KeyCheck> + Send>>;

    /// One of a vendor's adapters, by its family.
    pub(crate) struct Adapter(&'static str, fn(ProviderInstanceConfig) -> Asked);

    pub(crate) fn image<P: ImageProvider + Default + 'static>() -> Adapter {
        Adapter("image", |config| {
            Box::pin(async move {
                let mut p = P::default();
                p.configure(config);
                p.check_key().await
            })
        })
    }

    pub(crate) fn video<P: VideoProvider + Default + 'static>() -> Adapter {
        Adapter("video", |config| {
            Box::pin(async move {
                let mut p = P::default();
                p.configure(config);
                p.check_key().await
            })
        })
    }

    pub(crate) fn mesh<P: Model3dProvider + Default + 'static>() -> Adapter {
        Adapter("3D", |config| {
            Box::pin(async move {
                let mut p = P::default();
                p.configure(config);
                p.check_key().await
            })
        })
    }

    /// An adapter's config with the vendor at `api_base` (and fal's Platform
    /// API, which only fal's adapters read).
    pub(crate) fn config(api_base: &str) -> ProviderInstanceConfig {
        ProviderInstanceConfig {
            api_base: Some(api_base.to_string()),
            options: Some(serde_json::json!({ "platform_api_base": api_base })),
            ..ProviderInstanceConfig::default().with_credentials(ProviderCredentials {
                api_key: Some(KEY.into()),
                key_id: Some(KEY_ID.into()),
                key_secret: Some("the-secret".into()),
                region: Some("eu-west-1".into()),
                ..Default::default()
            })
        }
    }

    /// A vendor's JSON answer.
    pub(crate) fn answer(status: u16, body: Value) -> ResponseTemplate {
        ResponseTemplate::new(status).set_body_json(body)
    }

    /// A vendor's plain text answer.
    pub(crate) fn plain(status: u16, body: &str) -> ResponseTemplate {
        ResponseTemplate::new(status).set_body_string(body)
    }

    /// Whether `got` is `want`, or starts with it where it ends in "…" (a
    /// date, a signature).
    fn fits(want: &str, got: &str) -> bool {
        want.strip_suffix('…').map_or(got == want, |start| got.starts_with(start))
    }

    /// Give each adapter each of the vendor's answers, and expect its verdict
    /// and words in the message ("": it accepted the key, and nothing more).
    /// Every check must be one request and no other: `line`
    /// ("GET /v1/credits?x=1"), with the header `auth`. A vendor that can't be
    /// reached must leave the key unknown. Returns the requests, for a test to
    /// check what else its vendor needs.
    pub(crate) async fn reads(adapters: &[Adapter], line: &str, auth: (&str, &str), answers: &[(ResponseTemplate, KeyVerdict, &str)]) -> Vec<Request> {
        let mut sent = Vec::new();
        for Adapter(family, check) in adapters {
            for (n, (answer, verdict, says)) in answers.iter().enumerate() {
                let server = MockServer::start().await;
                Mock::given(wiremock::matchers::any()).respond_with(answer.clone()).mount(&server).await;
                let got = check(config(&server.uri())).await;
                assert_eq!(got.verdict, *verdict, "{family}, answer {n}: {}", got.message);
                let said = if says.is_empty() { got.message.ends_with(" accepted the key") } else { got.message.contains(says) };
                assert!(said, "{family}, answer {n}: {:?} doesn't say {says:?}", got.message);
                assert!(got.latency_ms.is_some(), "{family}, answer {n}");
                assert_eq!(got.no_credit, got.message.contains("no credit"), "{family}, answer {n}: {}", got.message);
                let requests = server.received_requests().await.unwrap();
                assert_eq!(requests.len(), 1, "{family}: one request, not {requests:?}");
                let r = &requests[0];
                let got = format!("{} {}{}", r.method, r.url.path(), r.url.query().map(|q| format!("?{q}")).unwrap_or_default());
                assert!(fits(line, &got), "{family} asked {got}, not {line}");
                let sent_auth: Vec<&str> = r.headers.get_all(auth.0).iter().map(|v| v.to_str().unwrap()).collect();
                assert!(sent_auth.len() == 1 && fits(auth.1, sent_auth[0]), "{family} sent {}: {sent_auth:?}, not {}", auth.0, auth.1);
                sent.extend(requests);
            }
            let got = check(config("http://127.0.0.1:1")).await;
            assert_eq!(got.verdict, KeyVerdict::Unknown, "{family}, unreachable: {}", got.message);
            assert!(got.message.contains("couldn't be reached"), "{family}: {}", got.message);
        }
        sent
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use wiremock::matchers::{header, method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const KEY: &str = "sk-very-secret-key";

    /// A vendor whose status is all there is to read.
    const ACME: Question = Question::get("Acme", "/v1/me", |_| None);

    fn creds() -> Result<ProviderCredentials, ProviderError> {
        Ok(ProviderCredentials { api_key: Some(KEY.into()), ..Default::default() })
    }

    async fn answering(answer: ResponseTemplate) -> MockServer {
        let server = MockServer::start().await;
        Mock::given(wiremock::matchers::any()).respond_with(answer).mount(&server).await;
        server
    }

    async fn asked(question: &Question, answer: ResponseTemplate) -> KeyCheck {
        let server = answering(answer).await;
        question.ask(&reqwest::Client::new(), &server.uri(), &AuthSpec::bearer(), creds()).await
    }

    /// The request is the adapter's own: its base, its auth scheme, its
    /// client's headers, and one call.
    #[tokio::test]
    async fn a_question_is_one_get_under_the_adapters_base_with_its_auth() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/proxy/v1/me"))
            .and(query_param("limit", "1"))
            .and(header("x-key", KEY))
            .and(header("x-gateway", "on"))
            .and(header("x-version", "2026-12-23"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": 1 })))
            .mount(&server)
            .await;
        let client = crate::providers::api_client(Duration::from_secs(30), &[("x-gateway".to_string(), "on".to_string())].into_iter().collect());
        let question = Question::get("Acme", "/v1/me?limit=1", |_| None).with(|r| r.header("x-version", "2026-12-23"));
        let check = question.ask(&client, &format!("{}/proxy", server.uri()), &AuthSpec::raw_header("x-key"), creds()).await;
        assert_eq!((check.verdict, check.message.as_str()), (KeyVerdict::Accepted, "Acme accepted the key"));
        assert!(check.latency_ms.is_some());
        assert_eq!(server.received_requests().await.unwrap().len(), 1);
    }

    /// A vendor that echoes the key back, however long: the key is
    /// taken out of the vendor's words before they are cut to a line, so no
    /// part of one that crosses the cut is left.
    #[tokio::test]
    async fn a_key_the_vendor_echoes_is_never_shown_in_part() {
        let key = format!("sk-proj-{}", "0123456789abcdef".repeat(12));
        for before in [0, 40, 120, 190] {
            let said = format!("{} Incorrect API key provided: {key}. Find yours on the keys page.", "x".repeat(before));
            for body in
                [ResponseTemplate::new(401).set_body_json(json!({ "error": { "message": said } })), ResponseTemplate::new(401).set_body_string(said.clone())]
            {
                let server = answering(body).await;
                let creds = Ok::<_, ProviderError>(ProviderCredentials { api_key: Some(key.clone()), ..Default::default() });
                let check = ACME.ask(&reqwest::Client::new(), &server.uri(), &AuthSpec::bearer(), creds).await;
                assert_eq!(check.verdict, KeyVerdict::Refused, "{}", check.message);
                assert!(!check.message.contains(&key[..12]), "after {before} characters: {}", check.message);
            }
        }
    }

    /// Nor is what a vendor leaves of it whose middle it hides, as OpenAI does.
    #[tokio::test]
    async fn a_key_the_vendor_echoes_with_its_middle_hidden_is_not_shown_either() {
        let creds = Ok::<_, ProviderError>(ProviderCredentials { api_key: Some("sk-proj-0123456789abcdef7x9z".into()), ..Default::default() });
        let said = format!("Incorrect API key provided: sk-proj-{}7x9z. Find yours", "*".repeat(43));
        let server = answering(ResponseTemplate::new(401).set_body_json(json!({ "error": { "message": said } }))).await;
        let check = ACME.ask(&reqwest::Client::new(), &server.uri(), &AuthSpec::bearer(), creds).await;
        assert_eq!(check.message, "Acme refused the key (HTTP 401): Incorrect API key provided: [key]. Find yours");
    }

    /// What a status says where the vendor's docs say no more than HTTP does.
    #[tokio::test]
    async fn the_common_reading_of_an_answer() {
        use KeyVerdict::*;
        for (status, verdict, says) in [
            (200, Accepted, "accepted the key"),
            (401, Refused, "refused the key (HTTP 401): no such key"),
            (403, Refused, "refused the key (HTTP 403): no such key"),
            (402, Accepted, "no credit"),
            (429, Unknown, "HTTP 429"),
            (500, Unknown, "HTTP 500"),
            (503, Unknown, "HTTP 503"),
            (400, Unknown, "HTTP 400"),
            (404, Unknown, "HTTP 404"),
        ] {
            let check = asked(&ACME, ResponseTemplate::new(status).set_body_json(json!({ "error": { "message": "no such key" } }))).await;
            assert_eq!(check.verdict, verdict, "{status}: {}", check.message);
            assert!(check.message.starts_with("Acme ") && check.message.contains(says), "{status}: {}", check.message);
            assert!(check.latency_ms.is_some(), "{status}");
        }
    }

    /// Any web server answers 200 to anything, and a firewall in front of the
    /// vendor can answer 403 with a page of its own, or with Cloudflare's few
    /// words: none is the vendor's word on a key, so no vendor's own reading
    /// gets to see one.
    #[tokio::test]
    async fn a_page_is_no_word_on_the_key() {
        const TRUSTING: Question = Question::get("Acme", "/v1/me", |a| Some(a.accepted()));
        for (status, page) in [
            (200, "<html>Welcome</html>"),
            (200, "OK"),
            (401, " <!DOCTYPE html><title>Sign in</title>"),
            (403, "<html>Attention required</html>"),
            (403, "error code: 1010"),
            (404, "<html>Not found</html>"),
        ] {
            for question in [&ACME, &TRUSTING] {
                let check = asked(question, ResponseTemplate::new(status).set_body_string(page)).await;
                assert_eq!(check.verdict, KeyVerdict::Unknown, "{status} {page}: {}", check.message);
                assert!(check.message.contains("api_base") && check.message.contains(&format!("HTTP {status}")), "{status}: {}", check.message);
            }
        }
        // Words in plain text are the vendor's (Recraft's 401), and so is a bare status.
        for body in ["request unauthorized", ""] {
            assert_eq!(asked(&ACME, ResponseTemplate::new(401).set_body_string(body)).await.verdict, KeyVerdict::Refused, "{body:?}");
        }
    }

    /// A vendor's own reading comes before the common one, both ways.
    #[tokio::test]
    async fn a_vendors_own_reading_comes_first() {
        const CODED: Question = Question::get("Acme", "/v1/me", |a| match a.body["code"].as_i64() {
            Some(0) => Some(a.accepted()),
            Some(7) => Some(a.refused()),
            Some(8) => Some(a.no_credit()),
            Some(9) => Some(a.not_permitted("list models")),
            _ => None,
        });
        for (status, code, verdict) in [
            (200, 7, KeyVerdict::Refused),
            (403, 8, KeyVerdict::Accepted),
            (400, 0, KeyVerdict::Accepted),
            (403, 9, KeyVerdict::Accepted),
            (403, 10, KeyVerdict::Refused),
        ] {
            let check = asked(&CODED, ResponseTemplate::new(status).set_body_json(json!({ "code": code, "message": "why" }))).await;
            assert_eq!(check.verdict, verdict, "HTTP {status}, code {code}: {}", check.message);
        }
    }

    /// No connection says nothing about the key, and the message names
    /// neither the URL nor the user info an `api_base` can carry.
    #[tokio::test]
    async fn a_vendor_that_cant_be_reached_leaves_the_key_unknown() {
        let check = ACME.ask(&reqwest::Client::new(), "http://user:pass@127.0.0.1:1", &AuthSpec::bearer(), creds()).await;
        assert_eq!(check.verdict, KeyVerdict::Unknown, "{}", check.message);
        assert!(check.message.starts_with("Acme couldn't be reached") && check.message.contains("refused"), "{}", check.message);
        assert!(!check.message.contains("pass") && !check.message.contains("127.0.0.1"), "{}", check.message);
    }

    /// A key pasted with a line break, or an `api_base` that is no URL: nothing
    /// was sent, and the message doesn't blame the network.
    #[tokio::test]
    async fn a_request_that_cannot_be_sent_says_so() {
        let server = answering(ResponseTemplate::new(200).set_body_json(json!({}))).await;
        let broken = || Ok(ProviderCredentials { api_key: Some("sk-very\nsecret-key".into()), ..Default::default() });
        for (base, creds, why) in [(server.uri(), broken(), "a line break"), ("not a url".to_string(), creds(), "URL")] {
            let check = ACME.ask(&reqwest::Client::new(), &base, &AuthSpec::bearer(), creds).await;
            assert_eq!((check.verdict, check.latency_ms), (KeyVerdict::Unknown, None), "{}", check.message);
            assert!(check.message.starts_with("Acme can't be asked about the key: ") && check.message.contains(why), "{}", check.message);
            assert!(!check.message.contains("secret"), "{}", check.message);
        }
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_vendor_slower_than_the_limit_leaves_the_key_unknown() {
        let server = answering(ResponseTemplate::new(200).set_body_json(json!({})).set_delay(Duration::from_secs(5))).await;
        let started = std::time::Instant::now();
        let request = Ok((reqwest::Client::new().get(server.uri()), ProviderCredentials::default()));
        let check = ask_within(Duration::from_millis(100), "Acme", request, |_| None).await;
        assert_eq!(check.verdict, KeyVerdict::Unknown);
        assert!(check.message.contains("didn't answer within"), "{}", check.message);
        assert!(started.elapsed() < Duration::from_secs(3));
    }

    /// Some vendors echo the key back; the message goes to `/health`, the
    /// dashboard and the logs of whoever asked.
    #[tokio::test]
    async fn the_message_never_holds_the_key() {
        let body = json!({ "error": { "message": format!("Incorrect API key provided: {KEY}.") } });
        let check = asked(&ACME, ResponseTemplate::new(401).set_body_json(body)).await;
        assert_eq!(check.verdict, KeyVerdict::Refused);
        assert!(!check.message.contains(KEY), "{}", check.message);
        assert!(check.message.contains("Incorrect API key provided"), "{}", check.message);
    }

    /// With no key there is nothing to ask, and nothing is sent.
    #[tokio::test]
    async fn without_a_key_nothing_is_sent() {
        let server = answering(ResponseTemplate::new(200).set_body_json(json!({}))).await;
        for none in [Err(ProviderError::NotConfigured("acme".into())), Ok(ProviderCredentials::default())] {
            let check = ACME.ask(&reqwest::Client::new(), &server.uri(), &AuthSpec::bearer(), none).await;
            assert_eq!((check.verdict, check.message.as_str(), check.latency_ms), (KeyVerdict::Unknown, "Acme has no key configured", None));
        }
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    /// The vendors' error envelopes, one line each.
    #[test]
    fn the_vendors_own_words_are_read_from_each_envelope() {
        let words = |body: Value| Answer { vendor: "Acme", status: 401, headers: Default::default(), body, text: String::new(), secrets: Vec::new() }.words();
        for body in [
            json!({ "error": { "message": "why" } }),
            json!({ "error": "why" }),
            json!({ "message": "why" }),
            json!({ "detail": "why" }),
            json!({ "detail": { "message": "why" } }),
            json!({ "detail": [{ "msg": "why" }] }),
            json!({ "errors": [{ "message": "why" }] }),
            json!({ "Response": { "Error": { "Code": "AuthFailure", "Message": "why" } } }),
            json!({ "base_resp": { "status_code": 1004, "status_msg": "why" } }),
            json!({ "ErrCode": 400013, "ErrMsg": "why" }),
        ] {
            assert_eq!(words(body.clone()).as_deref(), Some("why"), "{body}");
        }
        assert_eq!(words(json!({ "error": { "code": 5 } })), None);
        assert_eq!(words(Value::Null), None);
        for fine in ["success", "SUCCEED", "Ok"] {
            assert_eq!(words(json!({ "message": fine })), None, "{fine} is no complaint");
        }
        let text =
            |text: &str| Answer { vendor: "Acme", status: 401, headers: Default::default(), body: Value::Null, text: text.into(), secrets: Vec::new() }.words();
        assert_eq!(text("request unauthorized\n").as_deref(), Some("request unauthorized"));
        assert_eq!(text("<html><body>401</body></html>"), None);
        let long = words(json!({ "error": "é".repeat(5000) })).unwrap();
        assert!(long.chars().count() <= 201, "{} characters", long.chars().count());
    }
}
