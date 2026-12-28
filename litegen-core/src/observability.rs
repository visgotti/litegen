//! The log, and the export of traces over OTLP (docs/monitoring.md).

use std::borrow::Cow;
use std::io::IsTerminal as _;

use opentelemetry::KeyValue;
use opentelemetry_otlp::WithExportConfig;
use opentelemetry_sdk::{
    resource::{EnvResourceDetector, ResourceDetector as _},
    runtime::Tokio,
    trace::{RandomIdGenerator, Sampler, TracerProvider},
    Resource,
};
use tracing_subscriber::filter::{LevelFilter, Targets};
use tracing_subscriber::{fmt, layer::SubscriberExt, util::SubscriberInitExt, EnvFilter, Layer as _};

/// Where the plain log goes: an event a line, and nothing else on one. An event holds what callers and vendors said, as they said
/// it, and a line break in that began a line which looked like litegen's own.
struct ALineAnEvent;

impl std::io::Write for ALineAnEvent {
    /// `event` is all of one: that is how they are handed over.
    fn write(&mut self, event: &[u8]) -> std::io::Result<usize> {
        std::io::stdout().write_all(on_one_line(&String::from_utf8_lossy(event)).as_bytes())?;
        Ok(event.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        std::io::stdout().flush()
    }
}

/// `event` with whatever would break its line written out: `\n`, `\r`, `\u{85}`.
fn on_one_line(event: &str) -> Cow<'_, str> {
    let breaks = |c: char| (c.is_control() && c != '\t') || matches!(c, '\u{2028}' | '\u{2029}');
    let (text, end) = event.strip_suffix('\n').map_or((event, ""), |text| (text, "\n"));
    if !text.contains(breaks) {
        return event.into();
    }
    let mut line = String::with_capacity(event.len() + 16);
    for c in text.chars() {
        if breaks(c) {
            line.extend(c.escape_default())
        } else {
            line.push(c)
        }
    }
    line.push_str(end);
    line.into()
}

/// What each trace says of the litegen it is from. The standard variables have the last word: with `OTEL_SERVICE_NAME` or
/// `OTEL_RESOURCE_ATTRIBUTES`, two deployments that send to one collector are told apart.
fn this_litegen() -> Resource {
    let named = std::env::var("OTEL_SERVICE_NAME").ok().filter(|name| !name.trim().is_empty()).map(|name| KeyValue::new("service.name", name));
    Resource::new([KeyValue::new("service.name", "litegen"), KeyValue::new("service.version", crate::version::both())])
        .merge(&EnvResourceDetector::new().detect(std::time::Duration::ZERO))
        .merge(&Resource::new(named))
}

/// What sends traces to the OTLP gRPC collector at `endpoint`, installed as the
/// global tracer provider too. `None` without an endpoint, or with a blank one.
/// An `Err` says why nothing can be sent there.
pub fn trace_provider(endpoint: Option<&str>) -> Result<Option<TracerProvider>, String> {
    let Some(endpoint) = endpoint.map(str::trim).filter(|endpoint| !endpoint.is_empty()) else { return Ok(None) };

    let exporter = opentelemetry_otlp::SpanExporter::builder()
        .with_tonic()
        .with_endpoint(endpoint)
        .build()
        .map_err(|e| format!("OTEL_EXPORTER_OTLP_ENDPOINT can't be used: {e}"))?;

    let provider = TracerProvider::builder()
        .with_batch_exporter(exporter, Tokio)
        .with_sampler(Sampler::AlwaysOn)
        .with_id_generator(RandomIdGenerator::default())
        .with_resource(this_litegen())
        .build();

    opentelemetry::global::set_tracer_provider(provider.clone());
    Ok(Some(provider))
}

/// The trace export, when there is one: [`send_the_rest`](Traces::send_the_rest)
/// is a stop's last step.
#[must_use = "the last spans are lost unless a stop sends them"]
pub struct Traces(Option<TracerProvider>);

impl Traces {
    /// Send the spans that still wait: a batch goes out every 5 s, and the
    /// process would take the rest with it. A collector that takes longer than
    /// `limit` is not waited for.
    pub async fn send_the_rest(self, limit: std::time::Duration) {
        let Some(provider) = self.0 else { return };
        let (tell, told) = tokio::sync::oneshot::channel();
        // The provider's shutdown blocks until its last batch is sent, so it
        // gets a thread of its own. (A blocking task's thread would hold up the
        // process's exit for as long as the collector takes.) The global
        // provider's own shutdown sends nothing: the tracing layer holds it too.
        std::thread::spawn(move || tell.send(provider.shutdown()));
        match tokio::time::timeout(limit, told).await {
            Ok(Ok(Ok(()))) => {}
            Ok(Ok(Err(e))) => tracing::warn!(error = %e, "the last traces could not be sent"),
            Ok(Err(_)) | Err(_) => tracing::warn!("the trace collector did not take the last traces within {} s", limit.as_secs()),
        }
    }
}

/// What goes into the traces, however little the log is to say: every step of a
/// request, and what anything it uses warns of. Not the probes'.
fn traced() -> Targets {
    Targets::new().with_default(LevelFilter::WARN).with_target("litegen", LevelFilter::INFO).with_target(crate::api::requests::PROBES, LevelFilter::OFF)
}

/// What the log says: `text`, which is `observability.log_level`. (`RUST_LOG` is
/// a source of that setting, and held to what it takes: `config::load`.)
fn log_filter(text: &str) -> EnvFilter {
    // Postgres tells every start which triggers weren't there to be dropped, in words that read like errors, and the MCP
    // library three times of every call that it began and ended.
    let quiet = |text: &str| EnvFilter::new(format!("sqlx::postgres::notice=warn,rmcp=warn,{text}"));
    let filter = EnvFilter::new(text);
    if filter.max_level_hint().is_none_or(|most| most >= LevelFilter::INFO) {
        quiet(text)
    } else {
        filter
    }
}

/// Set up the log and, when `OTEL_EXPORTER_OTLP_ENDPOINT` names a collector, the
/// traces, each with a filter of its own.
///
/// The log is JSON where the settings ask for that (`json`). On a terminal it is
/// for whoever sits there: several lines an event, in colours. Anywhere else,
/// in a file or with Docker, it is one plain line an event, which can be searched.
pub fn init_tracing(level: &str, json: bool) -> Result<Traces, String> {
    let provider = trace_provider(std::env::var("OTEL_EXPORTER_OTLP_ENDPOINT").ok().as_deref())?;
    let traces = provider
        .as_ref()
        .map(|provider| tracing_opentelemetry::layer().with_tracer(opentelemetry::trace::TracerProvider::tracer(provider, "litegen")).with_filter(traced()));
    let log = fmt::layer();
    let log = if json {
        // An event's spans are all in its list: the last of them needn't stand beside it once more.
        log.json().with_current_span(false).boxed()
    } else if std::io::stdout().is_terminal() {
        log.pretty().boxed()
    } else {
        log.with_ansi(false).with_writer(|| ALineAnEvent).boxed()
    };
    tracing_subscriber::registry().with(traces).with(log.with_filter(log_filter(level))).init();
    Ok(Traces(provider))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_event_is_a_line_whatever_was_said_in_it() {
        assert_eq!(on_one_line("said a\n2026 ERROR b\r\n\u{1b}[31m\u{85}\u{2028}c\n"), "said a\\n2026 ERROR b\\r\\n\\u{1b}[31m\\u{85}\\u{2028}c\n");
        for whole in ["model=a/b error=Zoë said \"no\"\n", "a\tb\n", "no end", ""] {
            assert!(matches!(on_one_line(whole), Cow::Borrowed(same) if same == whole), "{whole:?}");
        }
    }

    /// A collector's address that can't be used stops the start with its
    /// variable named; it was a panic.
    #[tokio::test]
    async fn traces_go_out_only_to_an_address_that_can_be_used() {
        for unset in [None, Some(""), Some("  ")] {
            assert!(trace_provider(unset).unwrap().is_none(), "{unset:?}");
        }
        assert!(trace_provider(Some("http://localhost:4317")).unwrap().is_some());
        let refused = trace_provider(Some("not an address")).map(|_| ()).unwrap_err();
        assert!(refused.starts_with("OTEL_EXPORTER_OTLP_ENDPOINT can't be used: "), "{refused}");
    }
}
