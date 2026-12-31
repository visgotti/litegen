//! Where a request may go: the deployments of its model's route, each with the
//! catalog row it runs, in the order the route's strategy tries them. A request
//! no route names goes to its model's own provider, which is a plan of one
//! deployment: a vendor is reached one way ([`dispatch`](super::dispatch)).

use super::*;
use crate::api::middleware::validator::{image_extras, validate_image, validate_video, video_extras};
use crate::capabilities::{CapabilityRegistry, MediaType, ModelTask};
use crate::config::{CacheRouteConfig, ModelRouteConfig};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

/// Which of a route's deployments is tried first (`ModelRouteConfig::strategy`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Strategy {
    /// In the order they are listed.
    Fallback,
    /// Each has its share of the requests, by weight.
    WeightedRoundRobin,
    /// The one whose row costs least for this request.
    LowestCost,
    /// The one that has answered fastest lately.
    LowestLatency,
}

impl Strategy {
    fn of(route: &ModelRouteConfig) -> Self {
        match route.strategy.as_deref() {
            Some("weighted_round_robin") => Self::WeightedRoundRobin,
            Some("lowest_cost") => Self::LowestCost,
            Some("lowest_latency") => Self::LowestLatency,
            _ => Self::Fallback,
        }
    }
}

/// A request as another row of the catalog than the one it asked for reads it.
pub struct Reading<R> {
    pub schema: Arc<ModelSchema>,
    /// The request, held to that row's rules. Its reference images are named by
    /// role and kind alone: `references` says which of the caller's each is, and
    /// their content is read from the request that was sent, once the
    /// deployment's turn has come ([`MakeReady`]).
    pub request: R,
    pub references: Vec<usize>,
    /// What one output costs on this row, before the markup.
    pub price_usd: f64,
    /// The fields the row doesn't take, left out because `strict` was false.
    pub dropped: Vec<String>,
}

/// One deployment a request may go to.
pub struct Deployment<R> {
    pub provider: String,
    /// The row it runs, when that isn't the one asked for: how that row reads
    /// the request, or why it can't run it.
    pub(super) row: Option<Result<Reading<R>, String>>,
    weight: u32,
    pub(super) max_retries: u32,
    pub(super) timeout: Duration,
    /// Requests a minute it may be sent, for all of its route's models
    /// together; 0 is no limit.
    rpm_limit: u32,
    /// The model its route names for it, if one.
    names: Option<String>,
    /// Whose vendor key the request goes out on here, as
    /// [`ProxyRouter::keys_over`] found for its caller: `None` where none can
    /// serve it, and it is sent nothing. The gateway's until somebody looked.
    pub(super) key: Option<Keys>,
}

/// The bucket that counts `deployment`'s requests. It goes by the model the
/// route names for it, not by the row that runs: one that names none runs
/// another row for each model of its route, on one key of its vendor's.
fn limit_of<R>(plan: &Plan<R>, deployment: &Deployment<R>) -> uuid::Uuid {
    let name =
        format!("deployment\n{}\n{}\n{}", plan.route.as_deref().unwrap_or_default(), deployment.provider, deployment.names.as_deref().unwrap_or_default());
    crate::util::uuid_of(&name)
}

impl<R> Deployment<R> {
    /// The row of its own it runs, if it runs one and that takes the request.
    pub fn own_row(&self) -> Option<&Reading<R>> {
        self.row.as_ref().and_then(|row| row.as_ref().ok())
    }

    /// The row it runs for a request that asked for `asked`: `None` when its
    /// own can't.
    pub fn runs<'a>(&'a self, asked: &'a ModelSchema) -> Option<&'a ModelSchema> {
        match &self.row {
            None => Some(asked),
            Some(own) => own.as_ref().ok().map(|reading| &*reading.schema),
        }
    }

    /// Whether the request may be sent here.
    pub(super) fn in_reach(&self) -> bool {
        self.key.is_some()
    }
}

/// Where a request may go, and what it costs there.
pub struct Plan<R> {
    pub deployments: Vec<Deployment<R>>,
    /// What one output costs on the row that was asked for, before the markup.
    pub price_usd: f64,
    /// The route it follows, by the pattern that names the model.
    route: Option<String>,
    strategy: Strategy,
    pub(super) cache: Option<CacheRouteConfig>,
    /// Which deployment the request last went to, or a quote is for.
    pub(super) chosen: AtomicUsize,
}

impl<R> Plan<R> {
    /// What one output costs on `deployment`, before the markup: `None` when
    /// its row can't make it.
    fn price_on(&self, deployment: &Deployment<R>) -> Option<f64> {
        match &deployment.row {
            None => Some(self.price_usd),
            Some(own) => own.as_ref().ok().map(|reading| reading.price_usd),
        }
    }

    /// The most one output may cost, on the dearest row that a deployment in
    /// this caller's reach may run, before the markup: what is held for the
    /// request before a vendor is asked, so a fallback never spends past a cap.
    pub fn dearest(&self) -> Dearest {
        let mut dearest = Dearest::default();
        for deployment in &self.deployments {
            let Some(usd) = self.price_on(deployment) else { continue };
            match deployment.key {
                Some(Keys::Own) => dearest.on_its_own = dearest.on_its_own.max(usd),
                Some(_) => dearest.on_the_gateways = dearest.on_the_gateways.max(usd),
                None => {}
            }
        }
        dearest
    }

    /// The deployment the request last went to, or a quote is for: `None`
    /// while no vendor was asked.
    pub fn chosen(&self) -> Option<&Deployment<R>> {
        self.deployments.get(self.chosen.load(Ordering::SeqCst))
    }

    /// Its provider.
    pub fn chosen_provider(&self) -> Option<&str> {
        self.chosen().map(|deployment| deployment.provider.as_str())
    }

    /// What one output costs there, before the markup.
    pub fn chosen_usd(&self) -> f64 {
        self.chosen().and_then(|d| self.price_on(d)).unwrap_or(self.price_usd)
    }

    /// The row that ran there in place of the one asked for, if one did.
    pub fn chosen_row(&self) -> Option<&ModelSchema> {
        self.chosen().and_then(Deployment::own_row).map(|own| &*own.schema)
    }

    /// The fields left out of the request: those the row asked for doesn't take
    /// (`asked`), and those the row that ran in its place doesn't.
    pub fn dropped(&self, asked: &[String]) -> Vec<String> {
        let own = self.chosen().and_then(Deployment::own_row).map_or(&[][..], |own| &own.dropped);
        let more = own.iter().filter(|name| !asked.contains(name));
        asked.iter().chain(more).cloned().collect()
    }
}

impl Plan<VideoGenerationRequest> {
    /// Price it by `extras`, which hold the clip an operation works on: known
    /// once that was read, and what some rows charge by.
    pub fn price_with(&mut self, schema: &ModelSchema, base: &BaseGenerationRequest, extras: &VideoExtras) {
        self.price_usd = unit_price(schema, base, extras);
    }
}

/// Makes a request ready for a deployment that runs a row of its own, once its
/// turn has come: its references in that row's form, and an edit's mask in that
/// vendor's convention.
#[async_trait::async_trait]
pub trait MakeReady<R, Ready>: Send + Sync {
    async fn make_ready(&self, reading: &Reading<R>) -> Result<Ready, NotReady>;
}

/// Why a request isn't ready for a deployment's own row, in words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotReady {
    /// It never will be: the row can't make what was asked for.
    Ever(String),
    /// Something it needs isn't to be had just now.
    Now(LeftAlone, String),
}

/// What one output of an image request costs on `schema`'s row, before the
/// markup (3D doc §3G): the quote, the reservation and the charge are this one
/// price.
fn image_price_usd(schema: &ModelSchema, request: &ImageGenerationRequest) -> f64 {
    let mut facts = serde_json::to_value(image_extras(schema, request)).unwrap_or_default();
    // The extras hold a region as the mask or the box it becomes once the image
    // is read. A row prices by its being asked for.
    if let Some(region) = &request.region {
        facts["region"] = serde_json::json!(region);
    }
    unit_price(schema, &request.base, &facts)
}

/// Which of `sent` each of `read` is, a row having dropped those it doesn't
/// take; and their content goes.
fn references(sent: &[ReferenceImage], read: &mut [ReferenceImage]) -> Vec<usize> {
    let mut next = 0;
    read.iter_mut()
        .map(|r| {
            let at = next + sent[next..].iter().position(|s| s.kind == r.kind && s.value == r.value).unwrap_or(0);
            next = at + 1;
            r.value = String::new();
            at
        })
        .collect()
}

/// Whether the row `other` may stand in for `asked`: it does the same with the
/// same kind of request. An operation on a clip stays on the row that was asked
/// for, since its clip is read and measured for that one.
fn stands_in(other: &ModelSchema, asked: &ModelSchema) -> bool {
    let on_a_clip = matches!(other.task, ModelTask::Extend | ModelTask::Retake | ModelTask::VideoEdit);
    other.media_type == asked.media_type && other.task == asked.task && !on_a_clip
}

/// `request`, one for `asked`, as the image row `row` reads it, or why that
/// can't run it.
fn read_image(asked: &ModelSchema, row: Arc<ModelSchema>, request: &ImageGenerationRequest) -> Result<Reading<ImageGenerationRequest>, String> {
    if !stands_in(&row, asked) {
        return Err(format!("'{}' doesn't do what '{}' does", row.id, asked.id));
    }
    let mut own = request.clone();
    own.base.model = row.id.clone();
    let mut read = validate_image(&row, own).map_err(|e| e.message)?;
    let price_usd = image_price_usd(&row, &read.request);
    let references = references(&request.base.reference_images, &mut read.request.base.reference_images);
    Ok(Reading { schema: row, request: read.request, references, price_usd, dropped: read.dropped })
}

/// `request`, one for `asked`, as the video row `row` reads it, or why that
/// can't run it.
fn read_video(asked: &ModelSchema, row: Arc<ModelSchema>, request: &VideoGenerationRequest) -> Result<Reading<VideoGenerationRequest>, String> {
    if !stands_in(&row, asked) || request.source_video.is_some() {
        return Err(format!("'{}' doesn't do what '{}' does with this request", row.id, asked.id));
    }
    let mut own = request.clone();
    own.base.model = row.id.clone();
    let mut read = validate_video(&row, own).map_err(|e| e.message)?;
    let price_usd = unit_price(&row, &read.request.base, &video_extras(&row, &read.request, None));
    let references = references(&request.base.reference_images, &mut read.request.base.reference_images);
    Ok(Reading { schema: row, request: read.request, references, price_usd, dropped: read.dropped })
}

/// What `read` makes of the row `id` for a request: `None` when litegen has no
/// such row. One that is turned off, or past its retirement, runs nothing.
fn read_row<R>(
    catalog: &CapabilityRegistry,
    id: &str,
    read: impl FnOnce(Arc<ModelSchema>) -> Result<Reading<R>, String>,
) -> Option<Result<Reading<R>, String>> {
    match catalog.resolve(id) {
        Some(row) => Some(read(row)),
        None if catalog.is_disabled(id) || catalog.retired(id).is_some() => Some(Err(format!("'{id}' is out of service"))),
        None => None,
    }
}

/// Whether model routes apply to requests for `schema`: to images and videos,
/// never to a segmentation or a 3D model.
fn routes_apply(schema: &ModelSchema) -> bool {
    match schema.media_type {
        MediaType::Image => schema.task != ModelTask::Segment,
        MediaType::Video => true,
        MediaType::Model3d => false,
    }
}

/// The id `provider` carries the model `id` under, if it carries it: a model
/// several vendors serve has one name, after each one's prefix.
fn same_model_at(provider: &str, id: &str) -> Option<String> {
    id.split_once('/').map(|(_, name)| format!("{provider}/{name}"))
}

impl ProxyRouter {
    /// The model route a request for `schema` follows, if one does: the first
    /// whose pattern names it.
    pub(super) fn route_of(&self, schema: &ModelSchema) -> Option<ModelRouteConfig> {
        routes_apply(schema).then(|| self.route_named(&schema.id)).flatten()
    }

    /// The first route whose pattern names the model `id`.
    pub(super) fn route_named(&self, id: &str) -> Option<ModelRouteConfig> {
        let overrides = self.overrides.read().unwrap_or_else(|p| p.into_inner());
        let routes = overrides.model_routes.as_ref().unwrap_or(&self.config.model_routes);
        routes.iter().find(|route| route_matches(&route.model, id) && !route.deployments.is_empty()).cloned()
    }

    /// Where an image request for `schema` may go; `catalog` holds the rows its
    /// deployments may run.
    pub async fn plan_image(&self, catalog: &CapabilityRegistry, schema: &ModelSchema, request: &ImageGenerationRequest) -> Plan<ImageGenerationRequest> {
        self.plan(schema, image_price_usd(schema, request), |id| read_row(catalog, id, |row| read_image(schema, row, request))).await
    }

    /// Where a video request for `schema` may go. The price of an operation
    /// that follows its clip is known once the clip is read
    /// ([`Plan::price_usd`]).
    pub async fn plan_video(&self, catalog: &CapabilityRegistry, schema: &ModelSchema, request: &VideoGenerationRequest) -> Plan<VideoGenerationRequest> {
        let price_usd = unit_price(schema, &request.base, &video_extras(schema, request, None));
        self.plan(schema, price_usd, |id| read_row(catalog, id, |row| read_video(schema, row, request))).await
    }

    /// The row of its own that `deployment` runs for a request for `schema`, by
    /// its id: the one it names, else its provider's of the same name, which
    /// litegen may not have. `None` when it runs the row that was asked for: that
    /// is its provider's own, or its provider's `model_mapping` says what it
    /// calls the model there.
    pub(super) async fn own_row_of(&self, deployment: &crate::config::DeploymentConfig, schema: &ModelSchema) -> Option<String> {
        match &deployment.model {
            Some(id) => (*id != schema.id).then(|| id.clone()),
            None if deployment.provider == schema.provider || self.registry.maps_model(&deployment.provider, &schema.id).await => None,
            None => same_model_at(&deployment.provider, &schema.id),
        }
    }

    /// The plan of a request for `schema`, which costs `price_usd` on that row.
    /// `read` reads the request for another row, by its id: `None` when litegen
    /// has no such row. A provider that has none of the name is sent the id that
    /// was asked for, and refuses one it doesn't know.
    pub(super) async fn plan<R>(&self, schema: &ModelSchema, price_usd: f64, read: impl Fn(&str) -> Option<Result<Reading<R>, String>>) -> Plan<R> {
        let Some(route) = self.route_of(schema) else { return self.direct(schema, price_usd) };
        let strategy = Strategy::of(&route);
        let mut deployments = Vec::with_capacity(route.deployments.len());
        for d in route.deployments {
            let row = match self.own_row_of(&d, schema).await {
                None => None,
                Some(id) => match read(&id) {
                    None if d.model.is_some() => Some(Err(format!("litegen has no model '{id}'"))),
                    None => None,
                    Some(Ok(own)) if own.schema.provider != d.provider => Some(Err(format!("'{id}' is {}'s model", own.schema.provider))),
                    Some(own) => Some(own),
                },
            };
            deployments.push(Deployment {
                provider: d.provider,
                row,
                weight: d.weight,
                max_retries: d.max_retries,
                timeout: Duration::from_secs(d.timeout_seconds),
                rpm_limit: d.rpm_limit,
                names: d.model,
                key: Some(Keys::Gateways),
            });
        }
        Plan { deployments, price_usd, route: Some(route.model), strategy, cache: route.cache, chosen: AtomicUsize::new(usize::MAX) }
    }

    /// The plan of a request that goes to its model's own provider, with the
    /// retries and the time the gateway's settings give it.
    pub(super) fn direct<R>(&self, schema: &ModelSchema, price_usd: f64) -> Plan<R> {
        let settings = self.settings();
        let own = Deployment {
            provider: schema.provider.clone(),
            row: None,
            weight: 1,
            max_retries: settings.retries.max_retries,
            timeout: settings.vendor_timeout,
            rpm_limit: 0,
            names: None,
            key: Some(Keys::Gateways),
        };
        Plan { deployments: vec![own], price_usd, route: None, strategy: Strategy::Fallback, cache: None, chosen: AtomicUsize::new(usize::MAX) }
    }

    /// `plan`'s deployments, by their places in it, in the order they are
    /// tried for a request that asked for the model `asked`. A quote only looks
    /// (`sending` false): it takes no turn from the requests.
    ///
    /// The strategy goes by those that can serve this caller. The others have no
    /// share, no price and no time, and stand last, where they are passed over
    /// when nothing else served it, for the error to say why.
    pub(super) fn in_order<R>(&self, plan: &Plan<R>, asked: &str, sending: bool) -> Vec<usize> {
        let all = &plan.deployments;
        let (mut order, out_of_reach): (Vec<usize>, Vec<usize>) = (0..all.len()).partition(|i| all[*i].in_reach());
        match plan.strategy {
            Strategy::Fallback => {}
            Strategy::WeightedRoundRobin => {
                let first = if sending {
                    let mut turns = self.weighted_turns.lock().unwrap_or_else(|p| p.into_inner());
                    let next = turns.entry(plan.route.clone().unwrap_or_default()).or_default();
                    let turn = *next;
                    *next = turn.wrapping_add(1);
                    order.get(crate::providers::weighted_turn(order.iter().map(|i| all[*i].weight), turn)).copied()
                } else {
                    // The one most requests go to: the first of the heaviest.
                    order.iter().copied().rev().max_by_key(|i| all[*i].weight)
                };
                order.sort_by_key(|i| Some(*i) != first);
            }
            Strategy::LowestCost => {
                let price = |i: &usize| plan.price_on(&all[*i]).unwrap_or(f64::INFINITY);
                order.sort_by(|a, b| price(a).total_cmp(&price(b)));
            }
            Strategy::LowestLatency => {
                let now = Instant::now();
                let key = |d: &Deployment<R>| (d.provider.clone(), d.own_row().map_or(asked, |own| &own.schema.id).to_string());
                let mut latencies = self.latencies.lock().unwrap_or_else(|p| p.into_inner());
                let ranks: Vec<u64> = all.iter().map(|d| latencies.get(&key(d)).map_or(0, |l| l.rank(now))).collect();
                order.sort_by_key(|i| ranks[*i]);
                if let Some(first) = order.first().filter(|i| sending && ranks[**i] == 0) {
                    latencies.entry(key(&all[*first])).or_default().trying = Some(now);
                }
            }
        }
        order.extend(out_of_reach);
        order
    }

    /// Take one of the requests `deployment` may be sent this minute, or say
    /// why there is none. The limit is its route's, over every replica.
    pub(super) async fn within_rate<R>(&self, plan: &Plan<R>, deployment: &Deployment<R>) -> Result<(), Skip> {
        use crate::api::middleware::rate_limit::LimitRefusal;
        if deployment.rpm_limit == 0 {
            return Ok(());
        }
        match self.deployment_limits.try_take(limit_of(plan, deployment), deployment.rpm_limit).await {
            Ok(_) => Ok(()),
            Err(LimitRefusal::Exceeded { retry_after_secs }) => Err(Skip::AtItsLimit(Duration::from_secs(retry_after_secs.max(1)))),
            Err(LimitRefusal::Unverifiable) => Err(Skip::Uncounted),
        }
    }

    /// [`within_rate`](Self::within_rate)'s refusal of a deployment that has
    /// none left, foreseen: it takes nothing.
    pub(super) async fn at_its_limit<R>(&self, plan: &Plan<R>, deployment: &Deployment<R>) -> Option<Skip> {
        if deployment.rpm_limit == 0 {
            return None;
        }
        match self.deployment_limits.foresee(limit_of(plan, deployment), deployment.rpm_limit).await {
            Ok(left) => left.next_in(deployment.rpm_limit).map(Skip::AtItsLimit),
            Err(_) => Some(Skip::Uncounted),
        }
    }

    /// Why `route` can't do what it says, if it can't: its pattern names no
    /// model, routes don't apply to those it names, or a deployment can't run
    /// one of them. A row an admin turned off for now is no fault of a route's.
    pub async fn why_route_cannot_work(&self, catalog: &CapabilityRegistry, route: &ModelRouteConfig) -> Option<String> {
        let rows = catalog.rows();
        let live: Vec<&ModelSchema> = rows.iter().map(|m| &**m).filter(|m| catalog.status_of(m) != crate::capabilities::ModelStatus::Retired).collect();
        let row = |id: &str| live.iter().copied().find(|m| m.id == id);
        let named: Vec<&ModelSchema> = live.iter().copied().filter(|m| route_matches(&route.model, &m.id)).collect();
        if named.is_empty() {
            let mut meant: Vec<&str> =
                live.iter().map(|m| m.id.as_str()).filter(|id| id.split_once('/').is_some_and(|(_, name)| name.eq_ignore_ascii_case(&route.model))).collect();
            meant.sort_unstable();
            let meant = if meant.is_empty() { String::new() } else { format!(", as in {}", meant.join(", ")) };
            return Some(format!("it names no model litegen has: an id starts with its provider{meant}"));
        }
        let routed: Vec<&ModelSchema> = named.into_iter().filter(|m| routes_apply(m)).collect();
        if routed.is_empty() {
            return Some("it names only 3D or segmentation models, which routes don't apply to".to_string());
        }
        for d in &route.deployments {
            let provider = &d.provider;
            // Whether it may run `own`, a row of its provider's, for one of them.
            let serves_one = |own: &ModelSchema| routed.iter().any(|m| m.id == own.id || stands_in(own, m));
            if let Some(id) = &d.model {
                match row(id) {
                    None => return Some(format!("deployment '{provider}': litegen has no model '{id}'")),
                    Some(own) if own.provider != *provider => return Some(format!("deployment '{provider}': '{id}' is {}'s model", own.provider)),
                    Some(own) if !serves_one(own) => return Some(format!("deployment '{provider}': '{id}' doesn't do what the route's models do")),
                    Some(_) => continue,
                }
            }
            let mut runs_one = false;
            for m in &routed {
                runs_one = m.provider == *provider
                    || same_model_at(provider, &m.id).as_deref().and_then(row).is_some_and(serves_one)
                    || self.registry.maps_model(provider, &m.id).await;
                if runs_one {
                    break;
                }
            }
            if !runs_one {
                return Some(format!("deployment '{provider}' has no model of that name: name the one it runs in `model` ('{provider}/…')"));
            }
        }
        None
    }

    /// `provider` answered a call that ran the row `row`, in `ms` milliseconds.
    pub(super) fn record_latency(&self, provider: &str, row: &str, ms: u64) {
        let mut latencies = self.latencies.lock().unwrap_or_else(|p| p.into_inner());
        latencies.entry((provider.to_string(), row.to_string())).or_default().answered(Instant::now(), ms);
    }
}

/// How long one vendor takes to answer for one row.
#[derive(Default)]
pub(super) struct Latency {
    /// Its last answers: when, and after how many milliseconds.
    answers: VecDeque<(Instant, u64)>,
    /// When a request was last sent to it with nothing known of it.
    trying: Option<Instant>,
}

/// How many answers are averaged, and how long each counts: a deployment that
/// was slow gets another chance once its answers are this old.
const LATENCY_ANSWERS: usize = 16;
const LATENCY_COUNTS_FOR: Duration = Duration::from_secs(10 * 60);
/// How long the others serve while one request tries a deployment nothing is
/// known of.
const LATENCY_TRY: Duration = Duration::from_secs(60);

impl Latency {
    fn answered(&mut self, at: Instant, ms: u64) {
        self.answers.push_back((at, ms));
        if self.answers.len() > LATENCY_ANSWERS {
            self.answers.pop_front();
        }
        self.trying = None;
    }

    /// Its place among the others: its average, in milliseconds. One nobody has
    /// timed lately comes first (0), so that it gets timed, and last while a
    /// request is out timing it.
    fn rank(&self, now: Instant) -> u64 {
        let lately = self.answers.iter().filter(|(at, _)| now.saturating_duration_since(*at) < LATENCY_COUNTS_FOR);
        let (n, sum) = lately.fold((0u64, 0u64), |(n, sum), (_, ms)| (n + 1, sum + ms));
        match (n, self.trying) {
            (0, Some(at)) if now.saturating_duration_since(at) < LATENCY_TRY => u64::MAX,
            (0, _) => 0,
            _ => (sum / n).max(1),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_deployment_nobody_has_timed_comes_first_once_and_a_slow_one_gets_another_chance() {
        let start = Instant::now();
        let at = |secs: u64| start + Duration::from_secs(secs);
        let mut l = Latency::default();
        assert_eq!(l.rank(start), 0, "nobody has timed it");
        l.trying = Some(start);
        assert_eq!((l.rank(at(1)), l.rank(at(61))), (u64::MAX, 0), "one request of a burst times it, not all");
        l.answered(at(2), 300);
        l.answered(at(3), 500);
        assert_eq!(l.rank(at(4)), 400);
        assert_eq!(l.rank(at(700)), 0, "its answers are old");
        for i in 0..40 {
            l.answered(at(700 + i), 10);
        }
        assert_eq!((l.answers.len(), l.rank(at(741))), (LATENCY_ANSWERS, 10));
    }

    /// What each deployment of a route runs: the row it names, its provider's
    /// row of the same name, or the row that was asked for; and nothing while
    /// its own is out of service.
    #[tokio::test]
    async fn a_deployment_runs_its_own_providers_row() {
        let catalog = CapabilityRegistry::shipped();
        let route: ModelRouteConfig = serde_json::from_value(serde_json::json!({
            "model": "bfl/flux-dev",
            "deployments": [{ "provider": "bfl" }, { "provider": "fal" }, { "provider": "replicate", "model": "replicate/flux-schnell" }, { "provider": "mock" }],
        }))
        .unwrap();
        let config = AppConfig { model_routes: vec![route], ..Default::default() };
        let cache = Arc::new(GenerationCache::new(&Default::default()));
        let router = ProxyRouter::new(Arc::new(ProviderRegistry::new()), cache, Arc::new(config));
        let schema = catalog.get("bfl/flux-dev").unwrap().clone();
        let request: ImageGenerationRequest = serde_json::from_value(serde_json::json!({ "model": "bfl/flux-dev", "prompt": "a lighthouse" })).unwrap();
        let runs = async || {
            let plan = router.plan_image(&catalog, &schema, &request).await;
            plan.deployments.iter().map(|d| d.runs(&schema).map(|row| row.id.clone())).collect::<Vec<_>>()
        };
        let ids = |ids: [Option<&str>; 4]| ids.map(|id| id.map(str::to_string)).to_vec();
        assert_eq!(runs().await, ids([Some("bfl/flux-dev"), Some("fal/flux-dev"), Some("replicate/flux-schnell"), Some("bfl/flux-dev")]));
        catalog.set_disabled("fal/flux-dev", true);
        assert_eq!(runs().await, ids([Some("bfl/flux-dev"), None, Some("replicate/flux-schnell"), Some("bfl/flux-dev")]), "fal has it, turned off");
    }

    /// A row that drops a reference keeps the others' places, two of one URL
    /// included.
    #[test]
    fn a_reading_knows_which_references_it_took() {
        let sent: Vec<ReferenceImage> = serde_json::from_value(serde_json::json!([
            { "type": "url", "value": "https://a.example/1.png", "role": "style" },
            { "type": "base64", "value": "QUJD", "role": "init" },
            { "type": "base64", "value": "QUJD", "role": "mask" },
            { "type": "url", "value": "https://a.example/1.png", "role": "end" },
        ]))
        .unwrap();
        let mut read = vec![sent[1].clone(), sent[2].clone(), sent[3].clone()];
        assert_eq!(references(&sent, &mut read), [1, 2, 3]);
        assert!(read.iter().all(|r| r.value.is_empty()));
    }
}
