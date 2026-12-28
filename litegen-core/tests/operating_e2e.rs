//! What litegen tells whoever runs it, on the real binary (docs/monitoring.md):
//! the id every request goes by, the ones it refused, why a generation failed,
//! one trace a request, a log that can be searched, and which version it is.

#[path = "harness/collector.rs"]
mod collector;
#[path = "harness/program.rs"]
mod program;

use std::path::Path;
use std::process::Command;

use collector::{Collector, Span};
use program::*;
use serde_json::{json, Value};
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

/// `served`, with the log an operator has.
fn logged(dir: &Path, port: u16) -> Command {
    let mut cmd = served(dir, port);
    cmd.env("RUST_LOG", "info");
    cmd
}

/// A vendor that answers every picture asked of it with `status` and `body`.
async fn vendor(status: u16, body: Value) -> MockServer {
    let vendor = MockServer::start().await;
    Mock::given(method("POST")).respond_with(ResponseTemplate::new(status).set_body_json(body)).mount(&vendor).await;
    vendor
}

/// litegen with `vendor` in OpenAI's place.
async fn with_openai_at(dir: &Path, vendor: &MockServer, more: &[(&str, &str)]) -> Server {
    start(dir, |port| {
        let mut cmd = logged(dir, port);
        cmd.env("LITEGEN__PROVIDERS__OPENAI__API_BASE", format!("{}/v1", vendor.uri()))
            .env("OPENAI_API_KEY", "sk-stub")
            .env("LITEGEN__RETRIES__MAX_RETRIES", "0")
            .envs(more.iter().copied());
        cmd
    })
    .await
    .up("a stub in OpenAI's place")
}

async fn ask(server: &Server, method: &str, path: &str, headers: &[(&str, &str)], body: Option<Value>) -> reqwest::Response {
    let mut request = reqwest::Client::new().request(method.parse().unwrap(), format!("{}{path}", server.base));
    for (name, value) in headers {
        request = request.header(*name, reqwest::header::HeaderValue::from_bytes(value.as_bytes()).unwrap());
    }
    if let Some(body) = body {
        request = request.json(&body);
    }
    request.send().await.unwrap()
}

fn id_of(answer: &reqwest::Response) -> String {
    answer.headers().get("x-request-id").and_then(|id| id.to_str().ok()).unwrap_or("(none)").to_string()
}

/// The lines of the log that name `what`.
fn lines_about(server: &Server, what: &str) -> Vec<String> {
    server.log().lines().filter(|line| line.contains(what)).map(str::to_string).collect()
}

const MASTERS: (&str, &str) = ("authorization", "Bearer e2e-master");
const PICTURE: &str = "/v1/images/generations";

fn a_picture() -> Option<Value> {
    Some(json!({ "model": "openai/gpt-image-2.6-flare", "prompt": "a red cube" }))
}

/// Whatever the answer is, it names its request: by the caller's own id where that is one, else by a new one.
#[tokio::test]
async fn every_answer_names_its_request() {
    let dir = site(&[]);
    let server = start(dir.path(), |port| logged(dir.path(), port)).await.up("a server");
    for path in ["/health/live", "/v1/keys", "/openapi.json", "/wp-login.php"] {
        let (one, other) = (id_of(&ask(&server, "GET", path, &[], None).await), id_of(&ask(&server, "GET", path, &[], None).await));
        assert!(one.starts_with("req-") && one.len() == 40 && one != other, "{path}: {one}, then {other}");
        assert_eq!(id_of(&ask(&server, "GET", path, &[("x-request-id", "their-own.1")], None).await), "their-own.1", "{path}");
    }
    for no_id in ["", "two words", &"a".repeat(129), "caf\u{e9}"] {
        assert!(id_of(&ask(&server, "GET", "/health/live", &[("x-request-id", no_id)], None).await).starts_with("req-"), "{no_id:?}");
    }
}

/// Somebody whose every call gets a 401 is in the log. Whoever looks for holes at addresses litegen doesn't have isn't.
#[tokio::test]
async fn the_log_has_one_line_for_a_request_that_was_refused() {
    let dir = site(&[]);
    let server = start(dir.path(), |port| logged(dir.path(), port)).await.up("a server");
    ask(&server, "GET", "/v1/keys", &[("x-request-id", "a-wrong-key"), ("authorization", "Bearer sk_nobody")], None).await;
    ask(&server, "GET", "/wp-login.php", &[("x-request-id", "a-scanner")], None).await;
    ask(&server, "GET", "/v1/keys", &[("x-request-id", "a-good-one"), MASTERS], None).await;
    ask(&server, "DELETE", "/v1/keys/00000000-0000-4000-8000-000000000000", &[("x-request-id", "no-such-key"), MASTERS], None).await;
    let refused = lines_about(&server, "a-wrong-key");
    let [line] = &refused[..] else { panic!("{refused:?} of\n{}", server.log()) };
    assert!(line.contains("INFO") && ["GET", "/v1/keys", "401", "authentication_error"].iter().all(|part| line.contains(part)), "{line}");
    assert!(!line.contains("sk_nobody"), "{line}");
    let missing = lines_about(&server, "no-such-key");
    assert!(matches!(&missing[..], [line] if line.contains("/v1/keys/{id}") && line.contains("404") && line.contains("key_not_found")), "{missing:?}");
    assert_eq!(lines_about(&server, "a-scanner"), Vec::<String>::new());
    assert_eq!(lines_about(&server, "a-good-one"), Vec::<String>::new());
}

/// The answer of a generation that failed names its row in the request log, and so do the server's own lines, with whose
/// it was. The vendor's failure is a warning.
#[tokio::test]
async fn a_failed_generation_can_be_found_by_its_id() {
    let vendor = vendor(500, json!({ "error": { "message": "The server had an error", "type": "server_error" } })).await;
    let dir = site(&[]);
    let server = with_openai_at(dir.path(), &vendor, &[]).await;
    let key: Value = ask(&server, "POST", "/v1/keys", &[MASTERS], Some(json!({ "name": "theirs" }))).await.json().await.unwrap();
    let (key_id, bearer) = (key["id"].as_str().unwrap(), format!("Bearer {}", key["key"].as_str().unwrap()));
    let answer = ask(&server, "POST", PICTURE, &[("authorization", &bearer), ("x-request-id", "their-picture")], a_picture()).await;
    let status = answer.status().as_u16();
    let body: Value = answer.json().await.unwrap();
    let logs: Value = ask(&server, "GET", "/v1/logs", &[MASTERS], None).await.json().await.unwrap();
    assert_eq!((status, logs["data"][0]["status"].as_str()), (502, Some("failed")), "{body}\n{logs}");
    let id = body["error"]["generation_id"].as_str().unwrap_or_else(|| panic!("no id in {body}"));
    assert_eq!(logs["data"][0]["id"], id, "{body}");

    let about = lines_about(&server, id);
    let failed: Vec<_> = about.iter().filter(|line| line.contains("Image generation failed")).collect();
    let [line] = &failed[..] else { panic!("{about:#?} of\n{}", server.log()) };
    for part in
        ["WARN", "request_id=their-picture", &format!("key_id={key_id}"), "model=openai/gpt-image-2.6-flare", "code=vendor_error", &format!("route={PICTURE}")]
    {
        assert!(line.contains(part), "{part} isn't in {line}");
    }
    assert_eq!(lines_about(&server, "ERROR"), Vec::<String>::new(), "nothing of litegen's own failed");
    let theirs = lines_about(&server, "their-picture");
    assert!(
        theirs.iter().any(|line| line.contains("a vendor call failed")) && theirs.iter().any(|line| line.contains("502") && line.contains("vendor_error")),
        "{theirs:#?}"
    );
}

/// The log says of a call that failed which key it went out on. That is for the operator's own: on a hosted gateway a customer's is
/// called theirs, and nothing of it is there, neither its last characters nor the name somebody gave it.
#[tokio::test]
async fn the_log_names_the_operators_vendor_keys_and_no_customers() {
    let vendor = vendor(401, json!({ "error": { "message": "Incorrect API key provided", "code": "invalid_api_key" } })).await;
    for (mode, named) in [("single_tenant", true), ("hosted", false)] {
        let dir = site(&[]);
        let more = [("LITEGEN__MODE", mode), ("LITEGEN__SECRETS_KEY", "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc=")];
        let server = with_openai_at(dir.path(), &vendor, &more).await;
        let signed_up = ask(&server, "POST", "/v1/auth/signup", &[], Some(json!({ "email": "ann@example.com", "password": "a-long-test-password-1" }))).await;
        let cookies: Vec<String> =
            signed_up.headers().get_all("set-cookie").iter().map(|v| v.to_str().unwrap().split(';').next().unwrap().to_string()).collect();
        let csrf = cookies.iter().find_map(|cookie| cookie.strip_prefix("litegen_csrf=")).unwrap_or_else(|| panic!("{cookies:?}")).to_string();
        let org = signed_up.json::<Value>().await.unwrap()["org"]["id"].as_str().unwrap().to_string();
        let cookies = cookies.join("; ");
        let ann = [("cookie", cookies.as_str()), ("x-csrf-token", csrf.as_str()), ("x-litegen-org-id", org.as_str()), ("x-request-id", "anns-picture")];

        for (key, name) in [
            (json!({ "key": "sk-saved-on-the-page-dkey" }), "…dkey"),
            (json!({ "key": "sk-saved-on-the-page-dkey", "label": "anns private card" }), "anns private card"),
        ] {
            let saved = json!({ "provider": "openai", "credentials": { "api_keys": [key] } });
            assert_eq!(ask(&server, "POST", &format!("/v1/orgs/{org}/provider-credentials"), &ann, Some(saved)).await.status(), 200, "{mode}");
            assert_eq!(ask(&server, "POST", PICTURE, &ann, a_picture()).await.status(), 424, "{mode}");
            let failed: Vec<String> = lines_about(&server, "anns-picture").into_iter().filter(|line| line.contains("a vendor call failed")).collect();
            assert!(!failed.is_empty(), "{mode}: {}", server.log());
            assert_eq!(server.log().contains(name), named, "{mode}, {name}: {failed:#?}");
        }
    }
}

/// A picture its vendor won't make is its caller's matter: nobody is to be woken for it.
#[tokio::test]
async fn a_vendors_refusal_of_a_prompt_is_no_warning() {
    let vendor = vendor(400, json!({ "error": { "message": "Your request was rejected by the safety system", "code": "moderation_blocked" } })).await;
    let dir = site(&[]);
    let server = with_openai_at(dir.path(), &vendor, &[]).await;
    let answer: Value = ask(&server, "POST", PICTURE, &[MASTERS, ("x-request-id", "a-refused-prompt")], a_picture()).await.json().await.unwrap();
    assert_eq!(answer["error"]["code"], "vendor_rejected", "{answer}");
    let lines = lines_about(&server, "a-refused-prompt");
    assert!(lines.iter().any(|line| line.contains("Image generation failed")), "{}", server.log());
    assert!(lines.iter().all(|line| line.contains(" INFO ")), "{lines:#?}");
}

/// A log that is kept in a file is searched there: a line an event, with no colours in it.
#[tokio::test]
async fn the_log_is_one_plain_line_an_event() {
    let dir = site(&[]);
    let server = start(dir.path(), |port| {
        let mut cmd = logged(dir.path(), port);
        cmd.env("LITEGEN__PROVIDERS__MOCK__API_KEY", "");
        cmd
    })
    .await
    .up("the mock vendor");
    let made = ask(&server, "POST", PICTURE, &[MASTERS], Some(json!({ "model": "mock/visual-image-gen", "prompt": "a red cube" }))).await;
    assert_eq!(made.status(), 200, "{}", server.log());
    let log = server.log();
    let strange: Vec<_> = log.lines().filter(|line| !line.starts_with("20") || line.contains('\u{1b}')).collect();
    assert_eq!(strange, Vec::<&str>::new(), "lines that begin with no date, or have colours");
    assert!(log.lines().any(|line| line.contains("Image generation completed") && line.contains("provider=mock")), "{log}");
}

/// A line of the log is litegen's. Somebody whose prompt had a line break in it wrote one of their own, once a vendor repeated it.
#[tokio::test]
async fn nobody_else_writes_a_line_of_the_log() {
    const FORGED: &str = "2026-12-27T00:00:00.000000Z ERROR litegen: FORGED by nobody";
    let words = format!("Rejected by the safety system: 'a cube\n{FORGED}\r\n\u{1b}[31mred\u{85}\u{2028}next'");
    let vendor = vendor(400, json!({ "error": { "message": words, "code": "moderation_blocked" } })).await;
    let dir = site(&[]);
    let server = with_openai_at(dir.path(), &vendor, &[]).await;
    assert_eq!(ask(&server, "POST", PICTURE, &[MASTERS, ("x-request-id", "a-forger")], a_picture()).await.status(), 400);
    let log = server.log();
    let mut theirs = log.split(['\n', '\r', '\u{85}', '\u{2028}']).filter(|line| line.contains("FORGED"));
    let line = theirs.next().unwrap_or_else(|| panic!("what the vendor said is there to be read:\n{log}"));
    assert!(line.contains("request_id=a-forger") && line.contains(&format!("cube\\n{FORGED}\\r\\n")), "{line}");
    assert!(std::iter::once(line).chain(theirs).all(|line| !line.starts_with(FORGED) && line.contains("a-forger")), "{log}");
    assert!(log.lines().all(|line| line.starts_with("20") && !line.contains('\u{1b}')), "{log}");
}

/// Where the log is JSON, all of it is, from the first line to the last, and no line says a thing twice.
#[tokio::test]
async fn a_json_log_is_json_from_end_to_end() {
    let dir = site(&[]);
    let server = start(dir.path(), |port| {
        let mut cmd = logged(dir.path(), port);
        cmd.env("LITEGEN__OBSERVABILITY__JSON_LOGS", "true");
        cmd
    })
    .await
    .up("a JSON log");
    ask(&server, "GET", "/v1/keys", &[("x-request-id", "in-json")], None).await;
    let log = server.log();
    let events: Vec<Value> = log.lines().map(|line| serde_json::from_str(line).unwrap_or_else(|_| panic!("no JSON: {line:?}"))).collect();
    let refused = events.iter().find(|event| event.to_string().contains("in-json")).unwrap_or_else(|| panic!("{log}"));
    assert_eq!(refused["spans"][0]["request_id"], "in-json", "{refused}");
    assert!(refused["fields"]["status"] == 401 && refused["span"].is_null(), "{refused}");
}

/// Everything a request did is one trace, which goes on from the caller's own, says how it ended, and doesn't hang on
/// how much the log says. Nobody looks for a health probe's.
#[tokio::test]
async fn a_request_is_one_trace_that_its_caller_can_follow() {
    let collector = Collector::start().await;
    let vendor = vendor(500, json!({ "error": { "message": "The server had an error" } })).await;
    let dir = site(&[]);
    let sent_at_once = [("OTEL_EXPORTER_OTLP_ENDPOINT", collector.address.as_str()), ("OTEL_BSP_SCHEDULE_DELAY", "50"), ("RUST_LOG", "warn")];
    let named = [("OTEL_SERVICE_NAME", "litegen-eu"), ("OTEL_RESOURCE_ATTRIBUTES", "deployment.environment=staging,service.name=another")];
    let server = with_openai_at(dir.path(), &vendor, &[&sent_at_once[..], &named[..]].concat()).await;
    for probe in ["/health/live", "/health/ready", "/metrics"] {
        assert_eq!(ask(&server, "GET", probe, &[], None).await.status(), 200);
    }
    let theirs = ("traceparent", "00-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-01");
    let answer: Value = ask(&server, "POST", PICTURE, &[MASTERS, theirs, ("x-request-id", "traced")], a_picture()).await.json().await.unwrap();

    let the_request = |span: &Span| span.name == "request" && span.attributes.get("route").is_some_and(|route| route == PICTURE);
    let spans = collector.spans_once(|spans| spans.iter().any(the_request)).await;
    let root = spans.iter().find(|span| the_request(span)).unwrap();
    assert_eq!((&root.trace[..], &root.parent[..]), ("0af7651916cd43dd8448eb211c80319c", "b7ad6b7169203331"), "{root:?}");
    let made = answer["error"]["generation_id"].as_str().unwrap_or("(no id)").to_string();
    for (name, value) in [("method", "POST"), ("status", "502"), ("request_id", "traced"), ("generation_id", &made[..])] {
        assert_eq!(root.attributes.get(name).map(String::as_str), Some(value), "{name} of {root:?}");
    }
    assert!(root.failed, "{root:?}");
    let said = |name: &str| root.server.get(name).map_or("(none)", String::as_str);
    assert_eq!((said("service.name"), said("deployment.environment")), ("litegen-eu", "staging"), "{root:?}");
    let version = said("service.version");
    assert!(version.starts_with(concat!(env!("CARGO_PKG_VERSION"), " (")), "during an upgrade two versions serve side by side: {version}");
    let steps: Vec<_> = spans.iter().filter(|span| span.id != root.id).collect();
    assert!(steps.iter().any(|span| span.name == "generate_image_cached"), "{spans:#?}");
    assert!(steps.iter().all(|span| span.trace == root.trace && !span.parent.is_empty()), "a trace of their own: {steps:#?}");
    let to_the_vendor = vendor.received_requests().await.unwrap();
    let followed = to_the_vendor.iter().filter_map(|request| request.headers.get("traceparent")).any(|v| v.to_str().unwrap().contains(&root.trace));
    assert!(followed, "the vendor's call is in the trace too");
}

/// `litegen --version`, and the first and last word of a start, say which one it is.
#[tokio::test]
async fn a_server_says_which_version_it_is() {
    let dir = site(&[]);
    let (status, said) = start(dir.path(), |port| {
        let mut cmd = on_port(dir.path(), port);
        cmd.arg("--version");
        cmd
    })
    .await
    .exited("--version");
    let said = said.trim();
    // `litegen 0.1.0 (b18f578)`: a commit, or that nobody knows which.
    let commit = said.strip_prefix(&format!("litegen {} (", env!("CARGO_PKG_VERSION"))).and_then(|rest| rest.strip_suffix(')'));
    let commit = commit.unwrap_or_else(|| panic!("{status}: {said:?}"));
    assert!(status.success() && (commit == "unknown" || (commit.len() >= 7 && commit.chars().all(|c| c.is_ascii_hexdigit()))), "{status}: {said:?}");
    let server = start(dir.path(), |port| logged(dir.path(), port)).await.up("a server");
    let named = format!("LiteGen {} ({commit})", env!("CARGO_PKG_VERSION"));
    let lines = lines_about(&server, &named);
    assert!(lines.len() == 2 && lines[0].contains("starting") && lines[1].contains("ready"), "{lines:#?} of\n{}", server.log());
}

/// The end of a first start says where to go, and what is still missing, each with how it is set. Once it isn't missing
/// nothing is said of it.
#[tokio::test]
async fn a_first_start_says_what_is_still_missing() {
    let dir = site(&[]);
    let missing = ["No account yet", "OPENAI_API_KEY", "LITEGEN__SECRETS_KEY"];
    let first = start(dir.path(), |port| {
        let mut cmd = logged(dir.path(), port);
        cmd.env("LITEGEN__SERVER__PUBLIC_BASE_URL", "http://127.0.0.1:9");
        cmd
    })
    .await
    .up("a first start");
    let log = first.log();
    let ready = log.lines().position(|line| line.contains("is ready")).unwrap_or_else(|| panic!("{log}"));
    let (line, after): (&str, Vec<&str>) = (log.lines().nth(ready).unwrap(), log.lines().skip(ready + 1).collect());
    assert!(line.contains("http://127.0.0.1:9"), "{line}");
    for what in missing {
        assert_eq!(after.iter().filter(|line| line.contains(what)).count(), 1, "{what} in\n{log}");
    }
    let vendor = vendor(500, json!({})).await;
    let whole = [("LITEGEN__SECRETS_KEY", "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc="), ("LITEGEN__AUTH__ALLOW_PASSWORD", "false")];
    let second = with_openai_at(dir.path(), &vendor, &whole).await;
    let log = second.log();
    let after: Vec<&str> = log.lines().skip_while(|line| !line.contains("is ready")).skip(1).collect();
    assert_eq!(after, Vec::<&str>::new());
}

/// The example config names every vendor with an empty key: that is one thing to say, not one for each of them.
#[tokio::test]
async fn a_start_says_once_which_vendors_have_no_key() {
    let dir = site(&[("litegen.yaml", "providers:\n  openai: { api_key: \"\" }\n  fal: { api_key: \"\" }\n  replicate: { api_key: \"\" }\n")]);
    let server = start(dir.path(), |port| logged(dir.path(), port)).await.up("three vendors with no key");
    let lines: Vec<_> = lines_about(&server, "replicate").into_iter().filter(|line| line.contains("only an org's own key")).collect();
    assert!(matches!(&lines[..], [line] if line.contains("fal") && line.contains("openai")), "{lines:#?} of\n{}", server.log());
}

/// The metrics of a server, as Prometheus reads them.
struct Metrics(String);

impl Metrics {
    async fn of(server: &Server, headers: &[(&str, &str)]) -> Self {
        let answer = ask(server, "GET", "/metrics", headers, None).await;
        assert_eq!(answer.status(), 200, "{}", server.log());
        Self(answer.text().await.unwrap())
    }

    /// The value of the series `name` whose labels include `labels`, summed over the others.
    fn value(&self, name: &str, labels: &[(&str, &str)]) -> Option<f64> {
        let has = |line: &str| labels.iter().all(|(label, value)| line.contains(&format!("{label}=\"{value}\"")));
        let of_it = |line: &&str| line.strip_prefix(name).is_some_and(|rest| rest.starts_with(['{', ' ']));
        let values: Vec<f64> = self.0.lines().filter(of_it).filter(|line| has(line)).map(|line| line.rsplit_once(' ').unwrap().1.parse().unwrap()).collect();
        (!values.is_empty()).then(|| values.iter().sum())
    }
}

/// Whoever is on call sees by the numbers that a vendor fails, what of, and how long customers wait.
#[tokio::test]
async fn the_metrics_say_how_generations_and_vendors_fare() {
    let vendor = vendor(500, json!({ "error": { "message": "The server had an error" } })).await;
    let dir = site(&[]);
    let on_disk = format!("sqlite://{}/litegen.db?mode=rwc", dir.path().display());
    let server = with_openai_at(
        dir.path(),
        &vendor,
        &[
            ("LITEGEN__PROVIDERS__MOCK__API_KEY", ""),
            ("LITEGEN__DATABASE_URL", &on_disk),
            ("LITEGEN__CIRCUIT_BREAKER__THRESHOLD", "2"),
            ("LITEGEN__CIRCUIT_BREAKER__OPEN_FOR_SECONDS", "120"),
        ],
    )
    .await;
    for _ in 0..2 {
        assert_eq!(ask(&server, "POST", PICTURE, &[MASTERS], a_picture()).await.status(), 502);
    }
    let made = ask(&server, "POST", PICTURE, &[MASTERS], Some(json!({ "model": "mock/visual-image-gen", "prompt": "a red cube" }))).await;
    assert_eq!(made.status(), 200);
    // It runs until it is cancelled.
    let job = ask(&server, "POST", "/v1/videos/generations", &[MASTERS], Some(json!({ "model": "mock/held-video", "prompt": "a fox" }))).await;
    assert_eq!(job.status(), 200);
    ask(&server, "GET", "/v1/keys", &[], None).await;
    ask(&server, "GET", "/wp-login.php", &[], None).await;

    let now = Metrics::of(&server, &[]).await;
    for (name, labels, value) in [
        ("litegen_generations_total", vec![("media", "image"), ("provider", "openai"), ("model", "openai/gpt-image-2.6-flare"), ("status", "failed")], 2.0),
        ("litegen_generations_total", vec![("media", "image"), ("provider", "mock"), ("status", "completed")], 1.0),
        ("litegen_generation_seconds_count", vec![("media", "image"), ("provider", "mock")], 1.0),
        ("litegen_vendor_calls_total", vec![("provider", "openai"), ("media", "image"), ("outcome", "5xx"), ("key", "gateway")], 2.0),
        ("litegen_vendor_calls_total", vec![("provider", "mock"), ("media", "video"), ("outcome", "ok")], 1.0),
        ("litegen_vendor_call_seconds_count", vec![("provider", "openai"), ("media", "image")], 2.0),
        ("litegen_http_requests_total", vec![("route", PICTURE), ("method", "POST"), ("status", "502")], 2.0),
        ("litegen_http_requests_total", vec![("route", "/v1/keys"), ("method", "GET"), ("status", "401")], 1.0),
        ("litegen_http_requests_total", vec![("route", "none"), ("method", "GET"), ("status", "404")], 1.0),
        ("litegen_http_request_seconds_count", vec![("route", PICTURE), ("method", "POST")], 3.0),
        ("litegen_requests_in_flight_limit", vec![], 64.0),
        ("litegen_build_info", vec![("version", env!("CARGO_PKG_VERSION"))], 1.0),
    ] {
        assert_eq!(now.value(name, &labels), Some(value), "{name} {labels:?} of\n{}", now.0);
    }
    assert!(
        now.value("litegen_generation_seconds_bucket", &[("media", "image"), ("le", "+Inf")]).is_some(),
        "a histogram, whose quantiles add up over replicas"
    );
    assert_eq!(now.value("litegen_spend_usd_total", &[]), None, "anybody can read these");

    // What waits is counted every 15 seconds.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(40);
    loop {
        let now = Metrics::of(&server, &[]).await;
        if now.value("litegen_jobs_active", &[("media", "video")]) == Some(1.0) {
            assert!(now.value("litegen_jobs_oldest_seconds", &[("media", "video")]).is_some_and(|age| (0.0..60.0).contains(&age)), "{}", now.0);
            assert_eq!(now.value("litegen_webhooks_waiting", &[]), Some(0.0), "{}", now.0);
            // It failed twice, so it is asked nothing for a while.
            assert_eq!(now.value("litegen_circuit_open", &[("provider", "openai"), ("model", "openai/gpt-image-2.6-flare")]), Some(1.0), "{}", now.0);
            // Which of them are idle is a matter of the moment: the server's other loops ask when these are counted.
            let open: f64 = ["used", "idle"].into_iter().filter_map(|state| now.value("litegen_database_connections", &[("state", state)])).sum();
            assert!(open >= 1.0, "{}", now.0);
            break;
        }
        assert!(std::time::Instant::now() < deadline, "{}", now.0);
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
}

/// Prometheus has a token of its own, so its configuration doesn't hold the key that can do everything. What was spent is
/// among the numbers then.
#[tokio::test]
async fn a_metrics_token_opens_the_metrics_and_nothing_else() {
    let dir = site(&[]);
    let server = start(dir.path(), |port| {
        let mut cmd = logged(dir.path(), port);
        cmd.env("LITEGEN__OBSERVABILITY__METRICS_TOKEN", "prometheus-reads-with-this").env("LITEGEN__PROVIDERS__MOCK__API_KEY", "");
        cmd
    })
    .await
    .up("a metrics token");
    let picture = Some(json!({ "model": "mock/priced-image", "prompt": "a red cube" }));
    let made: Value = ask(&server, "POST", PICTURE, &[MASTERS], picture).await.json().await.unwrap();
    let cost = made["usage"]["cost_usd"].as_f64().filter(|cost| *cost > 0.0).unwrap_or_else(|| panic!("{made}"));
    let token = ("authorization", "Bearer prometheus-reads-with-this");
    let status = async |path: &str, headers: &[(&str, &str)]| ask(&server, "GET", path, headers, None).await.status().as_u16();
    assert_eq!(status("/metrics", &[]).await, 401, "setting one closes them");
    assert_eq!(status("/metrics", &[("authorization", "Bearer another")]).await, 401);
    assert_eq!(status("/metrics", &[MASTERS]).await, 200, "the master key still opens them");
    for elsewhere in ["/v1/keys", "/v1/logs", "/health", "/v1/models"] {
        assert_eq!(status(elsewhere, &[token]).await, 401, "{elsewhere}");
    }
    let now = Metrics::of(&server, &[token]).await;
    let spent = now.value("litegen_spend_usd_total", &[("provider", "mock")]);
    assert!(spent.is_some_and(|spent| (spent - cost).abs() < 1e-9), "{spent:?}, not {cost}, in\n{}", now.0);
    assert!(!server.log().contains("prometheus-reads-with-this"), "{}", server.log());
}

/// What `cmd` wrote until it exited, which it has to within some seconds.
async fn refused(mut cmd: Command, dir: &Path) -> String {
    let log = dir.join("refused.log");
    let file = std::fs::File::create(&log).unwrap();
    let mut child = cmd.stdout(file.try_clone().unwrap()).stderr(file).spawn().unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            assert!(!status.success(), "{}", read(&log));
            return read(&log);
        }
        if std::time::Instant::now() > deadline {
            let _ = child.kill();
            panic!("it goes on running:\n{}", read(&log));
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}

/// A second litegen on the same port, most likely.
#[tokio::test]
async fn a_port_that_is_taken_is_named_with_its_setting() {
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let (dir, port) = (site(&[]), taken.local_addr().unwrap().port());
    let said = refused(served(dir.path(), port), dir.path()).await;
    let fatal: Vec<_> = said.lines().filter(|line| line.contains("FATAL")).collect();
    assert!(matches!(&fatal[..], [line] if line.contains(&format!("127.0.0.1:{port}")) && line.contains("LITEGEN__SERVER__PORT")), "{said}");
}

/// Started in another folder, or with the variable misspelt. The database isn't made on the way.
#[tokio::test]
async fn a_folder_with_no_models_is_named_before_anything_is_made() {
    for (named, says) in [(Some("nowhere/models"), "LITEGEN_MODELS_DIR names nowhere/models"), (None, "LITEGEN_MODELS_DIR")] {
        let dir = site(&[]);
        let mut cmd = served(dir.path(), free_port());
        cmd.env_remove("LITEGEN_MODELS_DIR").env_remove("LITEGEN__DATABASE_URL").envs(named.map(|named| ("LITEGEN_MODELS_DIR", named)));
        let said = refused(cmd, dir.path()).await;
        let here = dir.path().canonicalize().unwrap().join(named.unwrap_or("models"));
        assert!(said.contains("FATAL") && said.contains(says) && said.contains(&here.display().to_string()), "{said}");
        assert!(!dir.path().join("data").exists(), "{said}");
    }
}

/// However little the log is to say, a start that ends without a word leaves nobody anything to go by.
#[tokio::test]
async fn a_folder_that_cannot_be_written_is_named_with_the_log_off() {
    let dir = site(&[("taken", "a file, where the folder would have to be")]);
    let mut cmd = served(dir.path(), free_port());
    cmd.env("RUST_LOG", "off").env("LITEGEN_ASSET_DIR", "taken/files");
    let said = refused(cmd, dir.path()).await;
    assert!(["FATAL", "taken/files", "LITEGEN_ASSET_DIR"].iter().all(|part| said.contains(part)), "{said:?}");
}

/// While Postgres comes up a start waits for it, and says at once for what: where, by which setting, and why that doesn't
/// work. Never the password.
#[tokio::test]
async fn a_start_says_which_database_it_waits_for() {
    let dir = site(&[]);
    let log = dir.path().join("waiting.log");
    let file = std::fs::File::create(&log).unwrap();
    let mut cmd = served(dir.path(), free_port());
    cmd.env_remove("LITEGEN__DATABASE_URL")
        .env("RUST_LOG", "info")
        .env("LITEGEN_DATABASE_URL", "postgres://litegen:hunter2@127.0.0.1:1/things?application_name=secret-too");
    let mut child = cmd.stdout(file.try_clone().unwrap()).stderr(file).spawn().unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let line = loop {
        if let Some(line) = read(&log).lines().find(|line| line.contains("127.0.0.1:1/things")) {
            break line.to_string();
        }
        if std::time::Instant::now() > deadline || child.try_wait().unwrap().is_some() {
            let _ = child.kill();
            panic!("not a word of it:\n{}", read(&log));
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    };
    assert!(child.try_wait().unwrap().is_none(), "it goes on trying");
    let _ = child.kill();
    let _ = child.wait();
    assert!(line.contains("LITEGEN_DATABASE_URL") && line.to_lowercase().contains("refused"), "{line}");
    assert!(!read(&log).contains("hunter2") && !read(&log).contains("secret-too"), "{}", read(&log));
}

/// Somebody went back to the version before, whose migrations end sooner.
#[tokio::test]
async fn a_database_that_a_newer_version_has_used_is_refused_in_words() {
    let dir = site(&[]);
    let url = format!("sqlite://{}/litegen.db?mode=rwc", dir.path().display());
    drop(
        start(dir.path(), |port| {
            let mut cmd = served(dir.path(), port);
            cmd.env("LITEGEN__DATABASE_URL", &url);
            cmd
        })
        .await
        .up("a new database"),
    );
    let pool = sqlx::SqlitePool::connect(&url).await.unwrap();
    sqlx::query("INSERT INTO _sqlx_migrations (version, description, success, checksum, execution_time) VALUES (20991231000001, 'of tomorrow', 1, x'00', 1)")
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;
    let mut cmd = served(dir.path(), free_port());
    cmd.env("LITEGEN__DATABASE_URL", &url);
    let said = refused(cmd, dir.path()).await;
    assert!(said.contains("newer litegen") && said.contains("20991231000001") && said.contains("docs/upgrading.md"), "{said}");
}

/// Two refusals of the first hour, each with what to do.
#[tokio::test]
async fn what_is_missing_is_said_with_how_to_make_it() {
    let dir = site(&[]);
    let server = start(dir.path(), |port| {
        let mut cmd = logged(dir.path(), port);
        // The name docker-compose.yml has for it, given to a container.
        cmd.env("LITEGEN_PUBLIC_BASE_URL", "http://litegen.lan:4000");
        cmd
    })
    .await
    .up("no secrets key");
    let credentials = "/v1/orgs/00000000-0000-0000-0000-000000000001/provider-credentials";
    let refused: Value =
        ask(&server, "POST", credentials, &[MASTERS], Some(json!({ "provider": "openai", "credentials": { "api_key": "sk-x" } }))).await.json().await.unwrap();
    assert_eq!(refused["error"]["code"], "secrets_key_missing", "{refused}");
    let message = refused["error"]["message"].as_str().unwrap();
    assert!(message.contains("LITEGEN__SECRETS_KEY") && message.contains("openssl rand -base64 32"), "{message}");
    let named = lines_about(&server, "LITEGEN_PUBLIC_BASE_URL");
    assert!(matches!(&named[..], [line] if line.contains("LITEGEN__SERVER__PUBLIC_BASE_URL")), "{named:?}");
}

/// People open litegen at the server's name, and every link it gives them leads to their own computer. That is said once,
/// with the setting; not for a stranger's request, which may name any host.
#[tokio::test]
async fn links_that_lead_nowhere_are_said_once() {
    let dir = site(&[]);
    let server = start(dir.path(), |port| logged(dir.path(), port)).await.up("no public address");
    let said = || lines_about(&server, "LITEGEN__SERVER__PUBLIC_BASE_URL=");
    let port = server.base.rsplit(':').next().unwrap();
    let (theirs, own) = (format!("litegen.lan:{port}"), format!("localhost:{port}"));
    ask(&server, "GET", "/v1/keys", &[("host", "evil.example")], None).await;
    ask(&server, "GET", "/health/ready", &[("host", &theirs)], None).await;
    ask(&server, "GET", "/v1/keys", &[MASTERS, ("host", &own)], None).await;
    assert_eq!(said(), Vec::<String>::new());
    for _ in 0..3 {
        assert_eq!(ask(&server, "GET", "/v1/keys", &[MASTERS, ("host", &theirs)], None).await.status(), 200);
    }
    let lines = said();
    let [line] = &lines[..] else { panic!("{lines:?} of\n{}", server.log()) };
    assert!(
        line.contains("WARN")
            && line.contains(&format!("LITEGEN__SERVER__PUBLIC_BASE_URL=http://{theirs}"))
            && line.contains(&format!("http://127.0.0.1:{port}")),
        "{line}"
    );
}

/// Only whoever may read the deployment is told which version it is, so that a stranger can't look up its faults.
#[tokio::test]
async fn the_health_of_a_deployment_names_its_version() {
    let dir = site(&[]);
    let server = start(dir.path(), |port| logged(dir.path(), port)).await.up("a server");
    let health: Value = ask(&server, "GET", "/health", &[MASTERS], None).await.json().await.unwrap();
    assert_eq!(health["version"]["version"], env!("CARGO_PKG_VERSION"), "{health}");
    assert!(health["version"]["commit"].as_str().is_some_and(|commit| !commit.is_empty()), "{health}");
    let open = ask(&server, "GET", "/health/ready", &[], None).await.text().await.unwrap();
    assert!(!open.contains("commit"), "{open}");
}

/// An agent's call that fails is a 200 to HTTP, with the error in its answer.
#[tokio::test]
async fn a_tool_call_that_fails_is_in_the_log() {
    let dir = site(&[]);
    let server = start(dir.path(), |port| logged(dir.path(), port)).await.up("a server");
    let call = |tool: &str, arguments: Value| json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": tool, "arguments": arguments } });
    let headers = [MASTERS, ("accept", "application/json, text/event-stream"), ("mcp-protocol-version", "2025-06-18"), ("x-request-id", "an-agents")];
    for (tool, arguments) in [("generate_image", json!({ "model": "mock/no-such-model", "prompt": "a fox" })), ("list_providers", json!({}))] {
        let answer = ask(&server, "POST", "/mcp", &headers, Some(call(tool, arguments))).await;
        assert_eq!(answer.status(), 200, "{tool}: {}", answer.text().await.unwrap());
    }
    let lines = lines_about(&server, "an-agents");
    let [line] = &lines[..] else { panic!("{lines:#?} of\n{}", server.log()) };
    assert!(line.contains("tool=generate_image") && line.contains("code=model_not_found") && !line.contains("a fox"), "{line}");
}
