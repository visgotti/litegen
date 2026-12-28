//! One call to a vendor's API, and what its answer means.
//!
//! Every adapter sends its calls through [`send`] and reads what comes back
//! through [`Answer`], so one rule decides which failures may be sent again.
//! What a lost answer means depends on what the call does ([`Call`]): a submit
//! may have been taken, and will be billed, whatever became of its answer; a
//! poll says nothing about its job until its answer is read.

use reqwest::StatusCode;
use serde_json::Value;

use super::ProviderError;
pub(crate) use crate::util::http_clients::cause;

/// What a call does at the vendor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Call {
    /// It starts, or is, work the vendor bills. Once it may have arrived it is
    /// never sent again: that could be a second job, billed too.
    Billed,
    /// It bills nothing and may be repeated: a poll, a lookup, an upload, a
    /// cancel.
    Free,
}

/// Send one call to `vendor` (as its messages name it) and read its whole
/// answer, whatever its status.
pub(crate) async fn send(request: reqwest::RequestBuilder, vendor: &str, call: Call) -> Result<Answer, ProviderError> {
    let (client, request) = super::inject_trace_headers(request).build_split();
    let request = request.map_err(|e| unanswered(e, vendor, call))?;
    let keys = keys_on(&request);
    match client.execute(request).await {
        Ok(resp) => Ok(Answer { keys, ..Answer::of(resp, vendor, call).await? }),
        Err(e) => Err(unanswered(e, vendor, call)),
    }
}

/// The key that `request` carries, in a header marked as a secret
/// ([`apply`](super::auth::apply)), behind the name of its scheme ("Bearer ").
/// One shorter than any vendor's may be a word of the answer, and is left out.
fn keys_on(request: &reqwest::Request) -> Vec<String> {
    let secrets = request.headers().values().filter(|value| value.is_sensitive());
    secrets.filter_map(|value| value.to_str().ok()?.rsplit(' ').next().filter(|key| key.len() >= 8).map(str::to_string)).collect()
}

/// `text`, a vendor's words, without any of the `keys` it was sent: whole, or as
/// OpenAI repeats one, with its middle hidden (`sk-proj-****0000`). They go to
/// whoever asked, who may be nobody to know how the operator's key begins and
/// ends, and to the log, which is not to know it of a customer's.
pub(crate) fn without_keys(keys: &[String], text: &str) -> String {
    keys.iter().fold(text.to_string(), |text, key| without_what_is_left_of(key, &text.replace(key.as_str(), "[key]")))
}

/// `text` without `key` where only its beginning, its end or both are left of it, beside what hides the rest.
fn without_what_is_left_of(key: &str, text: &str) -> String {
    // As a word of its own: "a risk..." has nothing of a key that begins with "sk".
    let apart = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
    let (mut out, mut rest) = (String::with_capacity(text.len()), text);
    while let Some((from, hides)) = rest.char_indices().find(|(_, c)| matches!(c, '*' | '•' | '…' | '.')) {
        let to = rest[from..].find(|c| c != hides).map_or(rest.len(), |len| from + len);
        let (before, after) = (&rest[..from], &rest[to..]);
        let begins = |at: &usize| key.get(..*at).and_then(|begins| before.strip_suffix(begins)).is_some_and(|before| apart(before.chars().next_back()));
        let ends = |at: &usize| key.get(*at..).and_then(|ends| after.strip_prefix(ends)).is_some_and(|after| apart(after.chars().next()));
        // The end of a sentence hides nothing, nor do two stars about a word.
        let (begins, ends) = if hides == '…' || rest[from..to].chars().count() >= 3 {
            ((1..=key.len()).rev().find(begins).unwrap_or(0), (0..key.len()).find(ends).map_or(0, |at| key.len() - at))
        } else {
            (0, 0)
        };
        // One letter may be any word's.
        if begins + ends >= 2 {
            out.push_str(&before[..before.len() - begins]);
            out.push_str("[key]");
            rest = &after[ends..];
        } else {
            out.push_str(&rest[..to]);
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

/// `request` with `body` as its JSON: how every adapter sends one that it needn't
/// sign (those that do sign the text, and write it themselves). It may carry
/// a file, a picture, a clip or a mesh of up to 100 MB, so it is written off the
/// async workers, into no more than it takes. Then `body` goes: while its vendor
/// works, the file is held once in what that was sent, not beside it too.
pub(crate) fn with_json(request: reqwest::RequestBuilder, body: Value) -> reqwest::RequestBuilder {
    fn text_in(body: &Value) -> usize {
        match body {
            Value::String(text) => text.len(),
            Value::Array(items) => items.iter().map(text_in).sum(),
            Value::Object(fields) => fields.values().map(text_in).sum(),
            _ => 0,
        }
    }
    let texts = text_in(&body);
    crate::util::blocking::cpu_heavy(texts, || {
        // Its names and signs are a few hundred bytes more.
        let mut written = Vec::with_capacity(texts + 4096);
        match serde_json::to_writer(&mut written, &body) {
            Ok(()) => request.header(reqwest::header::CONTENT_TYPE, "application/json").body(written),
            // Which a `Value` can't fail at: reqwest says what is wrong when it is sent.
            Err(_) => request.json(&body),
        }
    })
}

fn unanswered(e: reqwest::Error, vendor: &str, call: Call) -> ProviderError {
    // One that never connected reached nobody.
    let reached = !e.is_connect();
    let message = format!("{vendor} gave no answer: {}", cause(e));
    match call {
        Call::Billed if reached => ProviderError::Lost { message, provider_error: None, unwell: true },
        _ => ProviderError::RequestFailed { message, status_code: None, provider_error: None, retryable: true },
    }
}

// ─── A file only the key can fetch ───────────────────────────────────────────

/// Ask for a file, which bills nothing: the answer's head, its body still to
/// be read ([`body_within`]).
pub(crate) async fn ask_for_file(request: reqwest::RequestBuilder, vendor: &str) -> Result<reqwest::Response, ProviderError> {
    request.send().await.map_err(|e| unanswered(e, vendor, Call::Free))
}

/// A file as its vendor sends it, up to `most` bytes: one that says it is longer
/// is refused before any of it is read, and the rest is counted as it arrives.
/// An error status that may pass, or a body that breaks off, may be asked for
/// again.
struct Arriving<'a> {
    answer: reqwest::Response,
    vendor: &'a str,
    most: u64,
    read: u64,
}

impl<'a> Arriving<'a> {
    async fn of(answer: reqwest::Response, vendor: &'a str, most: u64) -> Result<Self, ProviderError> {
        if !answer.status().is_success() {
            return Err(Answer::of(answer, vendor, Call::Free).await?.failed());
        }
        let file = Self { answer, vendor, most, read: 0 };
        if file.answer.content_length().unwrap_or(0) > most {
            return Err(file.failed(format!("is over {most} bytes"), false));
        }
        Ok(file)
    }

    async fn next(&mut self) -> Result<Option<bytes::Bytes>, ProviderError> {
        let piece = self.answer.chunk().await.map_err(|e| self.failed(format!("broke off: {}", cause(e)), true))?;
        self.read += piece.as_ref().map_or(0, |piece| piece.len() as u64);
        if self.read > self.most {
            return Err(self.failed(format!("is over {} bytes", self.most), false));
        }
        Ok(piece)
    }

    fn failed(&self, how: String, retryable: bool) -> ProviderError {
        ProviderError::RequestFailed { message: format!("{}'s file {how}", self.vendor), status_code: None, provider_error: None, retryable }
    }
}

/// The file `answer` carries, up to `most` bytes, in memory: no more of it than
/// has arrived, whatever length it says it has.
pub(crate) async fn body_within(answer: reqwest::Response, vendor: &str, most: u64) -> Result<Vec<u8>, ProviderError> {
    let mut file = Arriving::of(answer, vendor, most).await?;
    let mut bytes = Vec::new();
    while let Some(piece) = file.next().await? {
        bytes.extend_from_slice(&piece);
    }
    bytes.shrink_to_fit();
    Ok(bytes)
}

/// The clip `answer` carries, up to `most` bytes, written to a new file in
/// `spool` as it arrives. A disk that fails is no word of the vendor's: the
/// clip may be asked for again.
pub(crate) async fn clip_within(answer: reqwest::Response, vendor: &str, most: u64, spool: &std::path::Path) -> Result<super::SpooledVideo, ProviderError> {
    use sha2::Digest as _;
    use tokio::io::AsyncWriteExt as _;
    let mut clip = Arriving::of(answer, vendor, most).await?;
    // Its text may reach a caller, so the folder goes to the log alone.
    let on_disk = |e: std::io::Error| {
        tracing::warn!(dir = %spool.display(), error = %e, "a clip could not be written to disk");
        ProviderError::RequestFailed {
            message: format!("{vendor}'s file could not be written to disk ({})", e.kind()),
            status_code: None,
            provider_error: None,
            retryable: true,
        }
    };
    let (file, mut writer) = crate::store::TempFile::spool(spool).await.map_err(on_disk)?;
    let mut hasher = sha2::Sha256::new();
    while let Some(piece) = clip.next().await? {
        hasher.update(&piece);
        writer.write_all(&piece).await.map_err(on_disk)?;
    }
    writer.flush().await.map_err(on_disk)?;
    Ok(super::SpooledVideo { file, len: clip.read, sha256: hex::encode(hasher.finalize()) })
}

/// A vendor's whole answer.
pub(crate) struct Answer {
    vendor: String,
    /// The call it answers.
    pub call: Call,
    pub status: StatusCode,
    pub headers: reqwest::header::HeaderMap,
    /// The body, when it is JSON.
    pub json: Option<Value>,
    pub text: String,
    /// What the call was sent with. Some vendors repeat a key that they refuse,
    /// and what an error says goes to the log, to whoever asked and to the
    /// operator's chat.
    keys: Vec<String>,
}

/// A vendor's own word, in its answer, on a call it didn't do.
pub(crate) struct Refusal {
    /// The vendor's reason.
    pub why: String,
    pub refused: Refused,
}

/// What a vendor's error says of the call it answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refused {
    /// It was turned away, and would be again.
    ForGood,
    /// It was turned away for now (the vendor is busy, or broken): the same
    /// call may work later.
    ForNow,
    /// Something went wrong, and nobody says whether the vendor had taken the
    /// call by then. A free one may be asked again, and a billed one is lost.
    Unsaid,
    /// It was taken, and given up, or what came of it was withheld. The vendor
    /// bills that, or doesn't say that it won't. It is sent to nobody again.
    Taken,
}

impl Refused {
    /// Turned away, for now if it is `passing`.
    pub fn passing(passing: bool) -> Self {
        if passing {
            Self::ForNow
        } else {
            Self::ForGood
        }
    }

    /// Turned away, by the answer's status.
    pub fn by(status: StatusCode) -> Self {
        Self::passing(passing(status))
    }
}

/// The refusal of a vendor that bills no call it answers with an error: by the
/// answer's status, a 504 of its own included. `its_own` tells such an answer,
/// by its JSON, from the page of some gateway on the way, which says nothing of
/// the call behind it.
pub(crate) fn unbilled_refusal(answer: &Answer, its_own: impl FnOnce(&Value) -> bool) -> Option<Refusal> {
    let refused = !answer.status.is_success() && answer.json.as_ref().is_some_and(its_own);
    refused.then(|| Refusal { why: answer.words(), refused: Refused::by(answer.status) })
}

impl Answer {
    /// Read `resp` whole. A success that breaks off is a failure of its own: a
    /// billed call the vendor took is lost, and a free one may be asked again.
    /// An error status has said what it had to: it is read as one with no body.
    pub async fn of(resp: reqwest::Response, vendor: &str, call: Call) -> Result<Self, ProviderError> {
        let (status, headers) = (resp.status(), resp.headers().clone());
        let text = match resp.text().await {
            Ok(text) => text,
            Err(_) if !status.is_success() => String::new(),
            Err(e) => {
                let message = format!("{vendor}'s answer broke off (HTTP {}): {}", status.as_u16(), cause(e));
                return Err(match call {
                    Call::Billed => ProviderError::Lost { message, provider_error: None, unwell: true },
                    Call::Free => ProviderError::RequestFailed { message, status_code: Some(status.as_u16()), provider_error: None, retryable: true },
                });
            }
        };
        Ok(Self { vendor: vendor.to_string(), call, status, headers, json: serde_json::from_str(&text).ok(), text, keys: Vec::new() })
    }

    /// The JSON of a call the vendor took, or why it didn't. The status is read
    /// before the body: a 5xx (often a gateway's page), a 408 or a 429 turned
    /// the call away and may be sent again, and any other error status is the
    /// vendor's refusal. Two are neither: with a 504 ("did not receive a timely
    /// response from an upstream server") or Cloudflare's 524 a gateway gave up
    /// waiting for the vendor, which may still be at it. A success that isn't
    /// JSON is some web server's, not the vendor's. In both cases a billed call
    /// is lost, and a free one learnt nothing.
    /// @see <https://www.rfc-editor.org/rfc/rfc9110#name-504-gateway-timeout>
    pub fn json(self) -> Result<Value, ProviderError> {
        self.json_unless(|_| None)
    }

    /// [`json`](Self::json), for a vendor with refusals of its own: `refused`
    /// reads its code, in the body or a header, which then decides, whatever
    /// the status.
    pub fn json_unless(mut self, refused: impl FnOnce(&Self) -> Option<Refusal>) -> Result<Value, ProviderError> {
        let by_its_status =
            || Refusal { why: self.words(), refused: if matches!(self.status.as_u16(), 504 | 524) { Refused::Unsaid } else { Refused::by(self.status) } };
        if let Some(Refusal { why, refused }) = refused(&self).or_else(|| (!self.status.is_success()).then(by_its_status)) {
            if refused == Refused::Taken && self.call == Call::Billed {
                super::note_taken();
            }
            return Err(match (refused, self.call) {
                (Refused::Unsaid, Call::Billed) => ProviderError::Lost { message: self.said(&why), provider_error: self.kept(), unwell: true },
                (refused, _) => self.error(&why, matches!(refused, Refused::ForNow | Refused::Unsaid)),
            });
        }
        match self.json.take() {
            Some(json) => {
                if self.call == Call::Billed {
                    super::note_taken();
                }
                Ok(json)
            }
            None => Err(match self.call {
                Call::Billed => ProviderError::Lost {
                    message: format!("{} answered HTTP {}: a body that is not JSON", self.vendor, self.status.as_u16()),
                    provider_error: None,
                    unwell: true,
                },
                Call::Free => self.error("a body that is not JSON", true),
            }),
        }
    }

    /// This answer, whose status is no success, as the call's failure.
    pub fn failed(self) -> ProviderError {
        let (why, passing) = (self.words(), passing(self.status));
        self.error(&why, passing)
    }

    /// This answer as the call's failure. A 429 that names a wait
    /// (`Retry-After`) carries it to the retry policy, which waits at least
    /// that long (docs/gateway-settings.md). A refusal in a success's body has
    /// no status: `passing` alone says whether it may work later.
    pub fn error(self, why: &str, passing: bool) -> ProviderError {
        let (status, message) = (self.status.as_u16(), self.said(why));
        let (retry_after, provider_error) = (retry_after_ms(&self.headers), self.kept());
        match retry_after {
            Some(retry_after_ms) if status == 429 => ProviderError::RateLimited { provider: self.vendor, retry_after_ms, message, provider_error },
            _ => ProviderError::RequestFailed { message, status_code: (!self.status.is_success()).then_some(status), provider_error, retryable: passing },
        }
    }

    fn said(&self, why: &str) -> String {
        format!("{} answered HTTP {}: {}", self.vendor, self.status.as_u16(), self.without_keys(why))
    }

    /// The JSON as an error keeps it.
    fn kept(&self) -> Option<Value> {
        let json = self.json.as_ref()?;
        let (as_it_came, cleared) = (json.to_string(), self.without_keys(&json.to_string()));
        if as_it_came == cleared {
            Some(json.clone())
        } else {
            serde_json::from_str(&cleared).ok()
        }
    }

    fn without_keys(&self, text: &str) -> String {
        without_keys(&self.keys, text)
    }

    /// What the vendor says went wrong, else its answer as it came, cut short:
    /// the key goes first, since half of one would no longer be found.
    pub fn words(&self) -> String {
        match &self.json {
            Some(json) => vendor_words(json).map_or_else(|| cut(&self.without_keys(&json.to_string()), 300), |words| self.without_keys(words)),
            None if self.text.trim().is_empty() => "no body".to_string(),
            None => cut(&self.without_keys(&self.text), 200),
        }
    }
}

/// The id a vendor gave a job it took, at `pointer` in its answer (a string,
/// or PixVerse's number). A submit whose answer has none is lost, and says why
/// when the vendor does.
pub(crate) fn job_id(answer: &Value, pointer: &str, vendor: &str) -> Result<String, ProviderError> {
    match answer.pointer(pointer) {
        Some(Value::String(id)) if !id.is_empty() => Ok(id.clone()),
        Some(Value::Number(id)) => Ok(id.to_string()),
        _ => Err(no_job(answer, pointer.trim_start_matches('/').replace('/', ".").as_str(), vendor)),
    }
}

/// A submit's `answer` that has no job where `vendor` puts one (`at`): it may
/// run, and litegen can't ask about it.
pub(crate) fn no_job(answer: &Value, at: &str, vendor: &str) -> ProviderError {
    let why = vendor_words(answer).map(|words| format!(": {words}")).unwrap_or_default();
    ProviderError::Lost { message: format!("{vendor}'s answer names no job ({at}){why}"), provider_error: Some(answer.clone()), unwell: false }
}

/// Whether a status says the vendor turned the call away for now.
pub(crate) fn passing(status: StatusCode) -> bool {
    status.is_server_error() || matches!(status.as_u16(), 408 | 429)
}

/// A vendor's own words for what went wrong, from the error envelopes vendors
/// use.
pub(crate) fn vendor_words(body: &Value) -> Option<&str> {
    [
        &body["error"]["message"],
        &body["detail"][0]["msg"],
        &body["detail"],
        &body["detail"]["message"],
        &body["message"],
        &body["msg"],
        &body["errors"][0]["message"],
        &body["Response"]["Error"]["Message"],
        &body["base_resp"]["status_msg"],
        // PixVerse: "`ErrMsg` gives a brief error description;
        // `Error.Message` gives the specific cause and suggested change."
        &body["Error"]["Message"],
        &body["ErrMsg"],
        &body["error"],
    ]
    .into_iter()
    .find_map(|at| at.as_str().filter(|words| !words.trim().is_empty()))
}

fn cut(text: &str, most: usize) -> String {
    match text.char_indices().nth(most) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_string(),
    }
}

/// How long a vendor asked to be left alone (`Retry-After`, RFC 9110 §10.2.3):
/// seconds, or an HTTP date (a date already past is 0). `None` when absent or
/// unreadable.
pub(crate) fn retry_after_ms(headers: &reqwest::header::HeaderMap) -> Option<u64> {
    let value = headers.get(reqwest::header::RETRY_AFTER)?.to_str().ok()?.trim();
    if let Ok(seconds) = value.parse::<u64>() {
        return Some(seconds.saturating_mul(1000));
    }
    let at = chrono::DateTime::parse_from_rfc2822(value).ok()?;
    Some((at.with_timezone(&chrono::Utc) - chrono::Utc::now()).num_milliseconds().max(0) as u64)
}

/// A vendor for tests that answers what no mock server will send, such as a
/// body that breaks off: `reply` gives the raw bytes for a request by its
/// head, and the vendor hangs up after them.
#[cfg(test)]
pub(crate) async fn raw_vendor(reply: impl Fn(&str) -> Vec<u8> + Send + Sync + 'static) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = format!("http://{}", listener.local_addr().unwrap());
    let reply = std::sync::Arc::new(reply);
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let reply = reply.clone();
            tokio::spawn(async move {
                // The whole request first, so the client is never cut off
                // while it still sends.
                let (mut got, mut buf) = (Vec::new(), [0u8; 16 * 1024]);
                let head = loop {
                    match sock.read(&mut buf).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => got.extend_from_slice(&buf[..n]),
                    }
                    let Some(end) = got.windows(4).position(|w| w == b"\r\n\r\n") else { continue };
                    let head = String::from_utf8_lossy(&got[..end]).into_owned();
                    let length = head
                        .to_ascii_lowercase()
                        .split("content-length:")
                        .nth(1)
                        .and_then(|v| v.lines().next())
                        .and_then(|v| v.trim().parse().ok())
                        .unwrap_or(0);
                    if got.len() >= end + 4 + length {
                        break head;
                    }
                };
                let _ = sock.write_all(&reply(&head)).await;
                let _ = sock.shutdown().await;
            });
        }
    });
    at
}

/// A whole answer for [`raw_vendor`] to give.
#[cfg(test)]
pub(crate) fn raw_ok(content_type: &str, body: &[u8]) -> Vec<u8> {
    [format!("HTTP/1.1 200 OK\r\ncontent-type: {content_type}\r\nconnection: close\r\ncontent-length: {}\r\n\r\n", body.len()).as_bytes(), body].concat()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::auth::AuthSpec;
    use serde_json::json;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    async fn asked(answer: ResponseTemplate, call: Call) -> Result<Answer, ProviderError> {
        let server = MockServer::start().await;
        Mock::given(wiremock::matchers::any()).respond_with(answer).mount(&server).await;
        send(reqwest::Client::new().get(server.uri()), "Acme", call).await
    }

    async fn read(answer: ResponseTemplate, call: Call) -> Result<Value, ProviderError> {
        asked(answer, call).await.expect("answered").json()
    }

    /// What may be sent again, by how the call failed and what it does.
    #[tokio::test]
    async fn a_lost_answer_ends_a_billed_call_and_never_a_free_one() {
        let slow = MockServer::start().await;
        Mock::given(wiremock::matchers::any()).respond_with(ResponseTemplate::new(200).set_delay(std::time::Duration::from_secs(5))).mount(&slow).await;
        let cut = raw_vendor(|_| b"HTTP/1.1 200 OK\r\ncontent-length: 4096\r\n\r\n{\"id\": \"jo".to_vec()).await;
        let turned_away = raw_vendor(|_| b"HTTP/1.1 503 Busy\r\ncontent-length: 4096\r\n\r\n<html>".to_vec()).await;
        let hung_up = raw_vendor(|_| Vec::new()).await;
        let client = reqwest::Client::builder().timeout(std::time::Duration::from_millis(300)).build().unwrap();
        for (what, at, billed) in [
            ("nobody was reached", "http://127.0.0.1:1".to_string(), true),
            ("no answer in time", slow.uri(), false),
            ("hung up without an answer", hung_up, false),
            ("a success that broke off", cut, false),
            ("a 503 that broke off", turned_away, true),
        ] {
            for (call, again) in [(Call::Free, true), (Call::Billed, billed)] {
                let e = match send(client.post(&at), "Acme", call).await {
                    Ok(answer) => answer.json().expect_err(what),
                    Err(e) => e,
                };
                assert_eq!(e.is_retryable(), again, "{what}, {call:?}: {e}");
                assert_eq!(matches!(e, ProviderError::Lost { .. }), !again, "{what}, {call:?}: {e:?}");
                assert!(e.to_string().contains("Acme") && !e.to_string().contains("127.0.0.1"), "{what}: {e}");
            }
        }
    }

    /// Some vendors repeat the key that they refuse, and what they say goes to the log, to whoever asked and to the
    /// operator's chat. No part of the key is left either where their words are cut to a line.
    #[tokio::test]
    async fn a_vendors_words_never_hold_the_key_it_was_sent() {
        let key = format!("sk-4711-{}", "0123456789abcdef".repeat(4));
        let creds = crate::providers::ProviderCredentials { api_key: Some(key.clone()), ..Default::default() };
        let said = format!("Incorrect API key provided: {key}. Find yours on the keys page.");
        let schemes = [AuthSpec::bearer(), AuthSpec::raw_header("x-key"), AuthSpec::Header { name: "Authorization".into(), value_prefix: "Key ".into() }];
        for (scheme, auth) in schemes.iter().enumerate() {
            for (n, answer) in [
                ResponseTemplate::new(401).set_body_json(json!({ "error": { "message": said } })),
                ResponseTemplate::new(401).set_body_string(format!("{}{said}", "x".repeat(150))),
                ResponseTemplate::new(429).insert_header("retry-after", "7").set_body_json(json!({ "detail": said, "headers": { "authorization": key } })),
                ResponseTemplate::new(504).set_body_json(json!({ "message": said })),
                ResponseTemplate::new(200).set_body_json(json!({ "ErrCode": 10005, "ErrMsg": said })),
            ]
            .into_iter()
            .enumerate()
            {
                let server = MockServer::start().await;
                Mock::given(wiremock::matchers::any()).respond_with(answer).mount(&server).await;
                let request = crate::providers::auth::apply(auth, &creds, reqwest::Client::new().post(server.uri())).unwrap();
                let its_own = |answer: &Answer| answer.status.is_success().then(|| Refusal { why: answer.words(), refused: Refused::ForGood });
                let e = send(request, "Acme", Call::Billed).await.expect("answered").json_unless(its_own).unwrap_err();
                let shown = format!("{e} {e:?}");
                assert!(!shown.contains(&key[..16]), "scheme {scheme}, answer {n}: {shown}");
                assert!(n == 1 || shown.contains("Incorrect API key provided: [key]. Find"), "scheme {scheme}, answer {n}: {shown}");
            }
        }
        // What isn't refused comes as it is.
        let made = json!({ "video": format!("https://files.acme.test/1?key={key}") });
        let server = MockServer::start().await;
        Mock::given(wiremock::matchers::any()).respond_with(ResponseTemplate::new(200).set_body_json(&made)).mount(&server).await;
        let request = crate::providers::auth::apply(&AuthSpec::bearer(), &creds, reqwest::Client::new().get(server.uri())).unwrap();
        assert_eq!(send(request, "Acme", Call::Free).await.unwrap().json().unwrap(), made);
    }

    /// OpenAI hides the middle of a key it repeats, and xAI all but its beginning. What was left told whoever asked how the
    /// operator's key begins and ends, and the log of a hosted gateway the same of a customer's.
    #[tokio::test]
    async fn nor_do_they_hold_what_is_left_of_one_whose_middle_is_hidden() {
        let key = "sk-proj-0123456789abcdef7x9z";
        let creds = crate::providers::ProviderCredentials { api_key: Some(key.into()), ..Default::default() };
        let stars = "*".repeat(43);
        for (said, left) in [
            (format!("Incorrect API key provided: sk-proj-{stars}7x9z. Find yours"), "Incorrect API key provided: [key]. Find yours".to_string()),
            ("Incorrect API key provided: sk***.".into(), "Incorrect API key provided: [key].".into()),
            ("The key 'sk-p...7x9z' and the key …7x9z are one".into(), "The key '[key]' and the key [key] are one".into()),
            // Somebody else's, and no key at all.
            (format!("Not to be mistaken for sk-live-{stars}0000"), format!("Not to be mistaken for sk-live-{stars}0000")),
            ("Please wait... and send it again, *** or a **bold** word …".into(), "Please wait... and send it again, *** or a **bold** word …".into()),
        ] {
            let server = MockServer::start().await;
            Mock::given(wiremock::matchers::any())
                .respond_with(ResponseTemplate::new(401).set_body_json(json!({ "error": { "message": said } })))
                .mount(&server)
                .await;
            let request = crate::providers::auth::apply(&AuthSpec::bearer(), &creds, reqwest::Client::new().post(server.uri())).unwrap();
            let refused = send(request, "Acme", Call::Billed).await.expect("answered").json().unwrap_err();
            assert_eq!(refused.words(), format!("Acme answered HTTP 401: {left}"));
            let ProviderError::RequestFailed { provider_error, .. } = refused else { panic!("{refused:?}") };
            assert_eq!(provider_error, Some(json!({ "error": { "message": left } })), "what the caller reads as the vendor's own");
        }
    }

    #[tokio::test]
    async fn the_status_is_read_before_the_body() {
        let page = || ResponseTemplate::new(200).set_body_string("<html>back soon</html>");
        assert!(matches!(read(page(), Call::Billed).await, Err(ProviderError::Lost { .. })), "the vendor may have taken it");
        assert!(read(page(), Call::Free).await.unwrap_err().is_retryable());
        assert_eq!(read(ResponseTemplate::new(202).set_body_json(json!({ "id": 1 })), Call::Billed).await.unwrap(), json!({ "id": 1 }));
        for (status, again) in [(400, false), (401, false), (404, false), (408, true), (429, true), (500, true), (503, true)] {
            for call in [Call::Billed, Call::Free] {
                match read(ResponseTemplate::new(status).set_body_json(json!({ "error": { "message": "why" } })), call).await {
                    Err(ProviderError::RequestFailed { message, status_code, provider_error, retryable }) => {
                        assert_eq!((status_code, retryable), (Some(status), again), "{call:?}");
                        assert_eq!(message, format!("Acme answered HTTP {status}: why"));
                        assert_eq!(provider_error, Some(json!({ "error": { "message": "why" } })));
                    }
                    other => panic!("{status}: {other:?}"),
                }
            }
        }
    }

    /// A vendor that refuses in the body decides itself, whatever the status.
    #[tokio::test]
    async fn a_vendors_own_code_decides() {
        let codes = |a: &Answer| {
            let code = a.json.as_ref()?["code"].as_i64().filter(|c| *c != 0)?;
            Some(Refusal { why: format!("{} (code {code})", a.words()), refused: Refused::passing(code == 1302) })
        };
        for (status, code, again) in [(200, 1302, true), (200, 1201, false), (500, 1201, false), (400, 1302, true)] {
            let answer = asked(ResponseTemplate::new(status).set_body_json(json!({ "code": code, "message": "no" })), Call::Billed).await.unwrap();
            let e = answer.json_unless(codes).unwrap_err();
            assert_eq!(e.is_retryable(), again, "HTTP {status}, code {code}: {e}");
            assert!(e.to_string().ends_with(&format!("HTTP {status}: no (code {code})")), "{e}");
        }
        let taken = asked(ResponseTemplate::new(200).set_body_json(json!({ "code": 0, "data": 7 })), Call::Billed).await.unwrap();
        assert_eq!(taken.json_unless(codes).unwrap()["data"], 7);
    }

    /// Where nobody says whether the vendor took a call, a billed one is lost:
    /// it is sent to nobody again, and may be billed. A free one is asked again.
    /// An adapter that has read its vendor's word decides, whatever the status.
    #[tokio::test]
    async fn a_billed_call_nobody_can_speak_for_is_lost() {
        let unsaid = |a: &Answer| {
            a.json.as_ref()?["code"]
                .as_i64()
                .map(|code| Refusal { why: format!("code {code}"), refused: if code == 13 { Refused::Unsaid } else { Refused::ForNow } })
        };
        for (status, body, lost) in [
            (504, json!({ "message": "Endpoint request timed out" }), true),
            (524, json!("<html>"), true),
            (503, json!({ "message": "busy" }), false),
            (504, json!({ "code": 2 }), false),
            (200, json!({ "code": 13 }), true),
        ] {
            for call in [Call::Billed, Call::Free] {
                let e = asked(ResponseTemplate::new(status).set_body_json(&body), call).await.unwrap().json_unless(unsaid).unwrap_err();
                let is_lost = lost && call == Call::Billed;
                assert_eq!(
                    (matches!(e, ProviderError::Lost { unwell: true, .. }), e.is_retryable()),
                    (is_lost, !is_lost),
                    "HTTP {status} {body}, {call:?}: {e:?}"
                );
                assert!(e.to_string().contains(&format!("Acme answered HTTP {status}: ")), "{e}");
            }
        }
    }

    /// A refusal of work that its vendor had taken, and may bill, is the end of a
    /// billed call: it keeps the vendor's words and status, and is no word that
    /// nothing was made. A free one bills nothing, and is refused as any other.
    #[tokio::test]
    async fn a_refusal_of_work_that_was_taken_may_be_billed() {
        use crate::providers::Made;
        use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
        let withheld = |a: &Answer| Some(Refusal { why: a.words(), refused: Refused::Taken });
        for (call, made) in [(Call::Billed, Made::Maybe), (Call::Free, Made::Nothing)] {
            let answer = asked(ResponseTemplate::new(422).set_body_json(json!({ "message": "flagged" })), call).await.unwrap();
            let taken = std::sync::Arc::new(AtomicBool::new(false));
            let e = crate::providers::noting_taken_work(taken.clone(), async { answer.json_unless(withheld) }).await.unwrap_err();
            assert!(
                matches!(&e, ProviderError::RequestFailed { status_code: Some(422), retryable: false, message, .. } if message.ends_with("flagged")),
                "{call:?}: {e:?}"
            );
            assert_eq!(e.made(taken.load(SeqCst)), made, "{call:?}: {e:?}");
        }
    }

    #[tokio::test]
    async fn a_429_with_retry_after_is_rate_limited_in_seconds_or_a_date() {
        let limited = |after: Option<String>| {
            let answer = ResponseTemplate::new(429).set_body_json(json!({ "detail": "slow down" }));
            read(
                match after {
                    Some(after) => answer.insert_header("retry-after", after.as_str()),
                    None => answer,
                },
                Call::Billed,
            )
        };
        let date = |seconds| (chrono::Utc::now() + chrono::Duration::seconds(seconds)).to_rfc2822().replace("+0000", "GMT");
        for (after, waits) in [("2".to_string(), 2000..=2000), (date(3), 1000..=3000), (date(-30), 0..=0)] {
            match limited(Some(after.clone())).await {
                Err(ProviderError::RateLimited { retry_after_ms, message, provider_error, .. }) => {
                    assert!(waits.contains(&retry_after_ms), "{after}: {retry_after_ms}");
                    assert_eq!((message.as_str(), provider_error), ("Acme answered HTTP 429: slow down", Some(json!({ "detail": "slow down" }))));
                }
                other => panic!("{after}: {other:?}"),
            }
        }
        for without in [None, Some("soon".to_string())] {
            assert!(matches!(limited(without).await, Err(ProviderError::RequestFailed { status_code: Some(429), retryable: true, .. })));
        }
    }

    /// Timing, run alone: a clip or a mesh sent inside a JSON body
    /// is encoded and written off the async workers: a task queued behind a
    /// submit waited as long as both took.
    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn sending_a_large_file_in_json_leaves_the_runtime_free() {
        let mut file = vec![7u8; 24 * 1024 * 1024];
        let written = |file: &[u8]| {
            let body = json!({ "prompt": "x", "video": { "url": crate::util::content::data_uri("video/mp4", file) } });
            with_json(reqwest::Client::new().post("http://vendor.test"), body).build().unwrap().body().unwrap().as_bytes().unwrap().len()
        };
        // As large as it has to be to show a stall: how fast this is depends on the machine, and on how the libraries were built.
        let (length, alone) = loop {
            let started = std::time::Instant::now();
            let length = written(&file);
            let alone = started.elapsed();
            if alone >= std::time::Duration::from_millis(200) {
                break (length, alone);
            }
            assert!(file.len() < 256 * 1024 * 1024, "too light to show a stall: {alone:?}");
            file.resize(file.len() * 2, 7);
        };
        assert!(length > file.len() * 4 / 3, "the whole file is in the body: {length}");
        let (again, stall) = crate::util::blocking::longest_stall_while(async move { written(&file) }).await;
        assert_eq!(again, length);
        assert!(stall < alone / 4, "the runtime stalled {stall:?} while writing it (the writing alone takes {alone:?})");
    }

    /// A file only the key can fetch: whole, or why not, and whether to ask
    /// again. Whatever comes of it, nothing is left on disk.
    #[tokio::test]
    async fn a_file_is_read_whole_or_refused_at_its_cap() {
        let spool = tempfile::tempdir().unwrap();
        let fetch =
            async |from: String, into: &std::path::Path| clip_within(ask_for_file(reqwest::Client::new().get(from), "Acme").await?, "Acme", 10, into).await;
        let file = async |answer: ResponseTemplate| {
            let server = MockServer::start().await;
            Mock::given(wiremock::matchers::any()).respond_with(answer).mount(&server).await;
            fetch(server.uri(), spool.path()).await
        };
        let whole = file(ResponseTemplate::new(200).set_body_raw(vec![7; 10], "video/mp4")).await.expect("within the cap");
        assert_eq!((whole.len, std::fs::read(whole.file.path()).unwrap()), (10, vec![7; 10]));
        drop(whole);
        let e = file(ResponseTemplate::new(200).set_body_bytes(vec![7; 11])).await.unwrap_err();
        assert!(!e.is_retryable() && e.to_string().ends_with("Acme's file is over 10 bytes"), "{e}");
        let cut = raw_vendor(|_| b"HTTP/1.1 200 OK\r\ncontent-length: 9\r\n\r\nabc".to_vec()).await;
        let e = fetch(cut, spool.path()).await.unwrap_err();
        assert!(e.is_retryable() && e.to_string().contains("Acme's file broke off"), "{e}");
        assert_eq!(std::fs::read_dir(spool.path()).unwrap().count(), 0);

        // A disk that can't be written to is no word of the vendor's, and its folder is nobody's to know.
        let no_folder = spool.path().join("a file");
        std::fs::write(&no_folder, b"").unwrap();
        let there = raw_vendor(|_| raw_ok("video/mp4", b"clip")).await;
        let e = fetch(there, &no_folder).await.unwrap_err();
        assert!(e.is_retryable() && e.to_string().contains("could not be written to disk") && !e.to_string().contains("a file"), "{e}");
    }

    #[test]
    fn a_vendors_words_are_found_in_its_envelope() {
        for (body, words) in [
            (json!({ "error": { "message": "a", "code": "x" } }), Some("a")),
            (json!({ "detail": [{ "loc": ["body"], "msg": "b" }] }), Some("b")),
            (json!({ "detail": "c" }), Some("c")),
            (json!({ "error": "Bad Request", "message": "d" }), Some("d")),
            (json!({ "Response": { "Error": { "Code": "X", "Message": "e" } } }), Some("e")),
            (json!({ "base_resp": { "status_code": 1002, "status_msg": "f" } }), Some("f")),
            (json!({ "ErrCode": 500, "ErrMsg": "g", "Error": { "Message": " " } }), Some("g")),
            (json!({ "ErrCode": 500, "ErrMsg": "g", "Error": { "Message": "why g" } }), Some("why g")),
            (json!({ "error": "h" }), Some("h")),
            (json!({ "id": "i" }), None),
            (json!([1]), None),
        ] {
            assert_eq!(vendor_words(&body), words, "{body}");
        }
    }

    #[test]
    fn an_accepted_job_is_named_or_the_submit_fails() {
        assert_eq!(job_id(&json!({ "data": { "id": "t1" } }), "/data/id", "Acme").unwrap(), "t1");
        assert_eq!(job_id(&json!({ "Resp": { "video_id": 42 } }), "/Resp/video_id", "Acme").unwrap(), "42");
        for (unnamed, why) in [
            (json!({}), "Acme's answer names no job (data.id)"),
            (json!({ "data": { "id": "" } }), "Acme's answer names no job (data.id)"),
            (json!({ "data": { "id": null }, "error": { "message": "out of credits" } }), "Acme's answer names no job (data.id): out of credits"),
        ] {
            let e = job_id(&unnamed, "/data/id", "Acme").unwrap_err();
            assert!(!e.is_retryable() && e.to_string().ends_with(why), "{e}");
        }
    }
}
