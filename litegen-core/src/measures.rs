//! What litegen counts of itself, for Prometheus: each series in one function
//! here, so that its name and its labels stand in one place. `GET /metrics`
//! shows them (`api::metrics`), and `docs/monitoring.md` says what each is for.
//!
//! A label never holds what a caller wrote, or anybody could make series without
//! end: a model is one of the catalog's, a route is as it is declared. None names
//! a customer.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use axum::http::{Method, StatusCode};
use metrics::{counter, gauge, histogram};

use crate::api::middleware::AppState;
use crate::capabilities::MediaType;
use crate::providers::{KeyTrouble, ProviderError};
use crate::supervise::{Loop, LAST_ROUND};
use crate::types::OpenCircuit;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Counter,
    Gauge,
    Histogram,
}

const GENERATIONS: &str = "litegen_generations_total";
const GENERATION_SECONDS: &str = "litegen_generation_seconds";
const SPEND: &str = "litegen_spend_usd_total";
const VENDOR_CALLS: &str = "litegen_vendor_calls_total";
const VENDOR_SECONDS: &str = "litegen_vendor_call_seconds";
const HTTP_REQUESTS: &str = "litegen_http_requests_total";
const HTTP_SECONDS: &str = "litegen_http_request_seconds";
const JOBS: &str = "litegen_jobs_active";
const OLDEST_JOB: &str = "litegen_jobs_oldest_seconds";
const WEBHOOKS: &str = "litegen_webhooks_waiting";
const WEBHOOKS_LATE: &str = "litegen_webhooks_overdue_seconds";
const IN_FLIGHT: &str = "litegen_requests_in_flight";
const IN_FLIGHT_LIMIT: &str = "litegen_requests_in_flight_limit";
const CONNECTIONS: &str = "litegen_database_connections";
const CONNECTIONS_LIMIT: &str = "litegen_database_connections_limit";
const REDIS_UP: &str = "litegen_redis_up";
const BUILD: &str = "litegen_build_info";
const CIRCUIT_OPEN: &str = "litegen_circuit_open";

/// Every series there is: its name, its kind and what it says.
pub const SERIES: [(&str, Kind, &str); 22] = [
    (GENERATIONS, Kind::Counter, "Generations that ended, by media, provider, model and status: completed, failed, cancelled, or cached for one the cache answered"),
    (GENERATION_SECONDS, Kind::Histogram, "How long the generations that completed took, from the request to the result, by media and provider"),
    (SPEND, Kind::Counter, "What generations were charged, in USD, by provider; only where the metrics need a credential"),
    (VENDOR_CALLS, Kind::Counter, "Calls that ask a vendor for a generation, by provider, media, key (gateway, or own for an organization's) and outcome"),
    (VENDOR_SECONDS, Kind::Histogram, "How long vendors took to answer those calls, by provider and media"),
    (HTTP_REQUESTS, Kind::Counter, "Requests, by route, method and the status of the answer, or hung_up for a caller who didn't wait for one"),
    (HTTP_SECONDS, Kind::Histogram, "How long requests took to be answered, by route and method"),
    (CIRCUIT_OPEN, Kind::Gauge, "1 while litegen leaves a model at a provider alone, since it kept failing, by provider and model (* is every one, on the gateway's own key); 0 once it asks there again"),
    (JOBS, Kind::Gauge, "Jobs under way in the whole deployment, by media"),
    (OLDEST_JOB, Kind::Gauge, "How old the oldest of them is, in seconds, by media"),
    (WEBHOOKS, Kind::Gauge, "Webhook deliveries of the whole deployment that have yet to arrive"),
    (WEBHOOKS_LATE, Kind::Gauge, "How long the next attempt at one of them has been overdue, in seconds"),
    (IN_FLIGHT, Kind::Gauge, "Generations, quotes and conversions this replica is working on"),
    (IN_FLIGHT_LIMIT, Kind::Gauge, "How many it takes at once (backpressure.max_in_flight)"),
    (CONNECTIONS, Kind::Gauge, "This replica's connections to the database, by state: used or idle"),
    (CONNECTIONS_LIMIT, Kind::Gauge, "How many it opens at the most"),
    (REDIS_UP, Kind::Gauge, "Whether Redis answers this replica, 1 or 0; only where one is set"),
    (BUILD, Kind::Gauge, "1, with the version and the commit this replica was built from"),
    (LAST_ROUND, Kind::Gauge, "When each of this replica's loops last finished a round, in Unix seconds, by loop"),
    ("litegen_cache_requests_total", Kind::Counter, "Lookups in the generation cache, by result: hit or miss"),
    ("litegen_mcp_requests_total", Kind::Counter, "MCP requests, by surface (ai or admin) and JSON-RPC method"),
    ("litegen_mcp_tool_calls_total", Kind::Counter, "MCP tool calls, by tool, surface and outcome (ok or error)"),
];

/// Up to how many seconds each bucket of a histogram counts, by its name. A
/// clip takes minutes, a list some milliseconds.
pub const BUCKETS: [(&str, &[f64]); 3] = [
    (HTTP_SECONDS, &[0.01, 0.05, 0.1, 0.5, 1.0, 2.5, 5.0, 10.0, 30.0, 60.0, 120.0]),
    (VENDOR_SECONDS, &[0.5, 1.0, 2.5, 5.0, 10.0, 20.0, 30.0, 60.0, 120.0, 300.0]),
    (GENERATION_SECONDS, &[1.0, 2.5, 5.0, 10.0, 20.0, 30.0, 60.0, 120.0, 300.0, 600.0, 1800.0, 3600.0]),
];

/// Whether what was spent is among the numbers: not where anybody can read them.
static SPEND_SHOWN: AtomicBool = AtomicBool::new(false);

/// Say which litegen this is, and count what it spends if `spend`. Once, at the start.
pub fn begin(spend: bool) {
    SPEND_SHOWN.store(spend, Ordering::Relaxed);
    gauge!(BUILD, "version" => crate::version::VERSION, "commit" => crate::version::COMMIT).set(1.0);
}

/// A generation that ended.
pub(crate) struct Ended<'a> {
    pub media: &'a str,
    /// Who made it: on a model route, the deployment's.
    pub provider: &'a str,
    pub model: &'a str,
    /// `completed`, `failed`, `cancelled`, or `cached`.
    pub status: &'a str,
    /// Since its request came in.
    pub took: Duration,
    pub charged_usd: f64,
}

pub(crate) fn generation(ended: Ended<'_>) {
    let (media, provider) = (ended.media.to_string(), ended.provider.to_string());
    counter!(GENERATIONS, "media" => media.clone(), "provider" => provider.clone(), "model" => ended.model.to_string(), "status" => ended.status.to_string())
        .increment(1);
    if ended.status == "completed" {
        histogram!(GENERATION_SECONDS, "media" => media, "provider" => provider.clone()).record(ended.took);
    }
    if ended.charged_usd > 0.0 && SPEND_SHOWN.load(Ordering::Relaxed) {
        // The library's counters take whole numbers alone. This one only ever goes up too.
        gauge!(SPEND, "provider" => provider).increment(ended.charged_usd);
    }
}

/// What came of asking a vendor for a generation.
pub(crate) enum Outcome<'a> {
    /// It made it, or took the job.
    Ok,
    TimedOut,
    Failed(&'a ProviderError),
}

impl Outcome<'_> {
    /// What it is counted as, of a call to `provider`.
    fn label(&self, provider: &str) -> &'static str {
        let error = match self {
            Self::Ok => return "ok",
            Self::TimedOut => return "timeout",
            Self::Failed(error) => error,
        };
        // By the vendor's own code first: several give an account that can't pay a 429, or a 400.
        match KeyTrouble::of(provider, error) {
            Some(KeyTrouble::Refused | KeyTrouble::NotAllowed) => return "refused_key",
            Some(KeyTrouble::NoCredit) => return "no_credit",
            Some(KeyTrouble::Busy) => return "429",
            None => {}
        }
        match error {
            ProviderError::RateLimited { .. } => "429",
            ProviderError::Timeout { .. } => "timeout",
            ProviderError::RequestFailed { status_code: Some(status), .. } | ProviderError::Verdict { status_code: Some(status), .. } => match status {
                401 | 403 => "refused_key",
                402 => "no_credit",
                408 => "timeout",
                429 => "429",
                400..=499 => "4xx",
                _ => "5xx",
            },
            // Its word on work it took: that came to nothing.
            ProviderError::Verdict { status_code: None, .. } => "failed",
            _ => "no_answer",
        }
    }
}

/// A call that asked `provider` for a generation, on the gateway's key or an organization's own.
pub(crate) fn vendor_call(provider: &str, media: MediaType, gateways_key: bool, outcome: Outcome<'_>, took: Duration) {
    // What an adapter refuses itself never went out.
    if matches!(outcome, Outcome::Failed(error) if error.before_any_call()) {
        return;
    }
    let (provider, key) = (provider.to_string(), if gateways_key { "gateway" } else { "own" });
    counter!(VENDOR_CALLS, "provider" => provider.clone(), "media" => media.as_str(), "key" => key, "outcome" => outcome.label(&provider)).increment(1);
    histogram!(VENDOR_SECONDS, "provider" => provider, "media" => media.as_str()).record(took);
}

/// A request for `route`, and what it was answered with: `None` for a caller who hung up first.
pub(crate) fn request(route: &str, method: &Method, status: Option<StatusCode>, took: Duration) {
    let method = match method.as_str() {
        known @ ("GET" | "HEAD" | "POST" | "PUT" | "PATCH" | "DELETE" | "OPTIONS") => known,
        _ => "other",
    };
    let status = status.map_or_else(|| "hung_up".to_string(), |status| status.as_u16().to_string());
    counter!(HTTP_REQUESTS, "route" => route.to_string(), "method" => method.to_string(), "status" => status).increment(1);
    histogram!(HTTP_SECONDS, "route" => route.to_string(), "method" => method.to_string()).record(took);
}

/// How often what waits is counted.
const COUNTED_EVERY: Duration = Duration::from_secs(15);

/// Count what waits, now and every [`COUNTED_EVERY`], for as long as the process lives.
pub fn spawn_counting(state: Arc<AppState>) {
    tokio::spawn(async move {
        let mut rounds = tokio::time::interval(COUNTED_EVERY);
        rounds.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut known = BTreeSet::new();
        loop {
            rounds.tick().await;
            Loop::METRICS.round(count(&state, &mut known)).await;
        }
    });
}

/// What is left alone now, as numbers. `known` has all that ever was: a gauge stays as it was set, so that of a circuit which
/// has closed is set back.
fn left_alone(open: Vec<OpenCircuit>, known: &mut BTreeSet<(String, String)>) {
    let open: BTreeSet<_> = open.into_iter().map(|circuit| (circuit.provider, circuit.model.unwrap_or_else(|| "*".to_string()))).collect();
    known.extend(open.iter().cloned());
    for circuit in known.iter() {
        let (provider, model) = circuit.clone();
        gauge!(CIRCUIT_OPEN, "provider" => provider, "model" => model).set(if open.contains(circuit) { 1.0 } else { 0.0 });
    }
}

async fn count(state: &AppState, known: &mut BTreeSet<(String, String)>) {
    // The histograms keep every number they are given until somebody adds them up: a scrape, or this.
    crate::api::metrics::init_prometheus().run_upkeep();
    gauge!(IN_FLIGHT).set(state.in_flight.taken() as f64);
    gauge!(IN_FLIGHT_LIMIT).set(state.in_flight.capacity() as f64);
    let pool = state.db.connections();
    gauge!(CONNECTIONS, "state" => "idle").set(pool.idle);
    gauge!(CONNECTIONS, "state" => "used").set(pool.open.saturating_sub(pool.idle));
    gauge!(CONNECTIONS_LIMIT).set(pool.most);
    if let Some(redis) = state.router.shared() {
        gauge!(REDIS_UP).set(if redis.ping().await.is_ok() { 1.0 } else { 0.0 });
    }
    left_alone(state.router.open_circuits().await, known);
    // A database that doesn't answer leaves the last numbers standing; the loop's own time then says how old they are.
    match state.db.backlog().await {
        Ok(backlog) => {
            for media in [MediaType::Image, MediaType::Video, MediaType::Model3d] {
                let jobs = backlog.jobs.iter().find(|jobs| jobs.media == media.as_str());
                gauge!(JOBS, "media" => media.as_str()).set(jobs.map_or(0.0, |jobs| jobs.count as f64));
                gauge!(OLDEST_JOB, "media" => media.as_str()).set(jobs.map_or(0.0, |jobs| jobs.oldest_secs));
            }
            gauge!(WEBHOOKS).set(backlog.webhooks as f64);
            gauge!(WEBHOOKS_LATE).set(backlog.webhooks_overdue_secs);
        }
        Err(e) => tracing::warn!(error = %e, "the jobs and webhooks that wait could not be counted for the metrics"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The number of the series that starts `line` now.
    fn value(line: &str) -> Option<f64> {
        let shown = crate::api::metrics::init_prometheus().render();
        shown.lines().find_map(|l| l.strip_prefix(line)).and_then(|rest| rest.trim().parse().ok())
    }

    /// A vendor that turns one prompt down isn't unwell, and an organization's own bad key is not the operator's to see to.
    #[test]
    fn a_vendor_call_is_counted_by_whose_key_and_what_came_of_it() {
        crate::api::metrics::init_prometheus();
        let failed = |status_code| ProviderError::RequestFailed { message: "no".into(), status_code, provider_error: None, retryable: false };
        for (outcome, gateways, label, key) in [
            (Outcome::Ok, true, "ok", "gateway"),
            (Outcome::TimedOut, true, "timeout", "gateway"),
            (Outcome::Failed(&failed(Some(401))), false, "refused_key", "own"),
            (Outcome::Failed(&failed(Some(402))), true, "no_credit", "gateway"),
            (Outcome::Failed(&failed(Some(422))), true, "4xx", "gateway"),
            (Outcome::Failed(&failed(Some(429))), true, "429", "gateway"),
            (Outcome::Failed(&failed(Some(503))), true, "5xx", "gateway"),
            (Outcome::Failed(&failed(None)), true, "no_answer", "gateway"),
        ] {
            vendor_call("counted-vendor", MediaType::Video, gateways, outcome, Duration::from_secs(1));
            let line = format!("{VENDOR_CALLS}{{provider=\"counted-vendor\",media=\"video\",key=\"{key}\",outcome=\"{label}\"}}");
            assert_eq!(value(&line), Some(1.0), "{line}");
        }
        // OpenAI tells an account without credit to slow down.
        let broke = serde_json::json!({ "error": { "code": "insufficient_quota", "type": "insufficient_quota", "message": "m" } });
        let broke = ProviderError::RequestFailed { message: "no".into(), status_code: Some(429), provider_error: Some(broke), retryable: true };
        assert_eq!(Outcome::Failed(&broke).label("openai"), "no_credit");
        vendor_call("asked-nothing", MediaType::Video, true, Outcome::Failed(&ProviderError::InvalidRequest("no".into())), Duration::ZERO);
        assert!(!crate::api::metrics::init_prometheus().render().contains("asked-nothing"), "what never went out is no call");
    }

    /// Whoever is paged for a circuit has to see it close, too.
    #[test]
    fn what_is_left_alone_is_a_number_until_it_is_asked_again() {
        crate::api::metrics::init_prometheus();
        let open = |model: Option<&str>| OpenCircuit { provider: "failing-vendor".into(), model: model.map(String::from), for_seconds: 9 };
        let number = |model: &str| value(&format!("{CIRCUIT_OPEN}{{provider=\"failing-vendor\",model=\"{model}\"}}"));
        let mut known = BTreeSet::new();
        left_alone(vec![open(None), open(Some("a-model"))], &mut known);
        assert_eq!((number("*"), number("a-model")), (Some(1.0), Some(1.0)));
        left_alone(vec![open(None)], &mut known);
        assert_eq!((number("*"), number("a-model")), (Some(1.0), Some(0.0)));
    }

    /// Anybody may send a method nobody has heard of, and each would be a series.
    #[test]
    fn a_method_somebody_made_up_is_no_series_of_its_own() {
        crate::api::metrics::init_prometheus();
        for made_up in ["BREW", "WHEN"] {
            request("/made-up", &Method::from_bytes(made_up.as_bytes()).unwrap(), Some(StatusCode::METHOD_NOT_ALLOWED), Duration::ZERO);
        }
        request("/made-up", &Method::GET, None, Duration::ZERO);
        assert_eq!(value(&format!("{HTTP_REQUESTS}{{route=\"/made-up\",method=\"other\",status=\"405\"}}")), Some(2.0));
        assert_eq!(value(&format!("{HTTP_REQUESTS}{{route=\"/made-up\",method=\"GET\",status=\"hung_up\"}}")), Some(1.0));
    }

    /// The page, the rules and the Grafana dashboard name the series there are, all of them on the page and no other anywhere.
    #[test]
    fn the_page_and_the_rules_name_the_series_there_are() {
        let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let name = regex::Regex::new(r"\blitegen_[a-z0-9_]+").unwrap();
        for file in ["docs/monitoring.md", "docs/scaling.md", "docs/mcp/self-hosting.md", "deploy/monitoring/alerts.yml", "deploy/monitoring/grafana.json"] {
            let text = std::fs::read_to_string(repo.join(file)).unwrap_or_else(|e| panic!("{file}: {e}"));
            let named: std::collections::BTreeSet<&str> = name.find_iter(&text).map(|found| found.as_str()).collect();
            for named in &named {
                let whole =
                    ["_bucket", "_sum", "_count"].iter().find_map(|end| named.strip_suffix(end)).filter(|whole| BUCKETS.iter().any(|(name, _)| name == whole));
                assert!(SERIES.iter().any(|(series, ..)| *series == whole.unwrap_or(named)), "{file} names {named}, which there isn't");
            }
            for (series, ..) in SERIES.iter().filter(|_| file == "docs/monitoring.md") {
                assert!(named.contains(series), "{file} says nothing of {series}");
            }
        }
    }

    /// Whoever a rule wakes finds what to do behind its link.
    #[test]
    fn every_rule_leads_to_a_section_there_is() {
        let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let read = |file: &str| std::fs::read_to_string(repo.join(file)).unwrap_or_else(|e| panic!("{file}: {e}"));
        let rules = read("deploy/monitoring/alerts.yml");
        let link = regex::Regex::new(r"runbook_url: https://github\.com/visgotti/litegen/blob/main/(docs/[\w-]+\.md)#(\S+)").unwrap();
        let links: Vec<_> = link.captures_iter(&rules).map(|found| (found[1].to_string(), found[2].to_string())).collect();
        assert_eq!(links.len(), rules.matches("- alert: ").count(), "one for each rule: {links:?}");
        // As GitHub names a section: its title in small letters, a - for each space, and no marks but - and _.
        let named = |title: &str| {
            title.to_lowercase().chars().filter(|c| c.is_alphanumeric() || " -_".contains(*c)).map(|c| if c == ' ' { '-' } else { c }).collect::<String>()
        };
        for (page, section) in links {
            let there = read(&page).lines().filter(|line| line.starts_with('#')).any(|title| named(title.trim_start_matches('#').trim()) == section);
            assert!(there, "{page} has no section #{section}");
        }
    }
}
