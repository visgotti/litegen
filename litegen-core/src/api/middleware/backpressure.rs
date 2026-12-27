use std::sync::Arc;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, SemaphorePermit, TryAcquireError};

/// Global in-flight request limiter backed by a Tokio semaphore, and the
/// budget request bodies are read within.
///
/// The request extractor reads the (up to 25 MiB) body first, charging each
/// byte to [`InFlightLimit::body`] as it arrives, and takes the slot only once
/// the body is all there: a client that sends slowly holds the bytes it sent,
/// never a slot. How much the budget is has its own setting
/// (`config::RequestMemory`): a request that waits for its vendor holds a
/// slot, and little memory. With every slot taken, or the budget spent, the
/// caller gets `503 Service Unavailable` + `Retry-After: 1`; a body slower than
/// the deadline gets 408 `body_timeout`.
///
/// The permit is dropped automatically when the request completes, freeing a
/// slot for the next waiting caller.
pub struct InFlightLimit {
    sem: Arc<Semaphore>,
    cap: usize,
    body: super::body::BodyBudget,
    answers: Arc<crate::api::unread::Unread>,
    lists: super::turns::ListTurns,
}

impl InFlightLimit {
    /// As `config` says.
    pub fn of(config: &crate::config::AppConfig) -> Self {
        use super::body::BodyBudget;
        let (cap, body_timeout) = (config.backpressure.max_in_flight, config.server.request_body_timeout());
        let memory = crate::config::RequestMemory::of(config);
        Self {
            sem: Arc::new(Semaphore::new(cap)),
            cap,
            body: BodyBudget::of_bytes("request bodies", memory.api, body_timeout),
            answers: crate::api::unread::Unread::of_bytes(memory.answers),
            lists: Default::default(),
        }
    }

    /// `cap` requests at once, and the rest as a config that says nothing has it.
    pub fn new(cap: usize) -> Self {
        let mut config = crate::config::AppConfig::default();
        config.backpressure.max_in_flight = cap;
        Self::of(&config)
    }

    /// The room for the answers their callers have yet to read, which take no
    /// slot, and none of the bodies' room.
    pub fn answers(&self) -> &Arc<crate::api::unread::Unread> {
        &self.answers
    }

    /// The turns that lists are made in, which take no slot either.
    pub(crate) fn lists(&self) -> &super::turns::ListTurns {
        &self.lists
    }

    /// The budget request bodies are read within.
    pub fn body(&self) -> &super::body::BodyBudget {
        &self.body
    }

    /// Whether every slot is taken.
    pub fn is_full(&self) -> bool {
        self.sem.available_permits() == 0
    }

    /// Try to acquire one slot (borrowed permit, tied to `&self`).
    pub fn try_acquire(&self) -> Option<SemaphorePermit<'_>> {
        match self.sem.try_acquire() {
            Ok(permit) => Some(permit),
            Err(TryAcquireError::NoPermits) => None,
            Err(TryAcquireError::Closed) => None,
        }
    }

    /// A place for a request, or none when all are taken.
    pub fn place(&self) -> Option<Place> {
        let held = self.sem.clone().try_acquire_owned().ok()?;
        Some(Place { of: self.sem.clone(), held: std::sync::Mutex::new(Some(held)) })
    }

    /// How many requests run at once at the most.
    pub fn capacity(&self) -> usize {
        self.cap
    }

    /// How many run now.
    pub fn taken(&self) -> usize {
        self.cap.saturating_sub(self.sem.available_permits())
    }
}

/// How long a request whose files are there waits for a place again.
const PLACE_AGAIN: std::time::Duration = std::time::Duration::from_secs(10);

/// A request's place among those that run at once, for as long as it runs. It
/// has none while it only waits for a file it names ([`Place::free_while`]):
/// the server that has that may be anybody's, and as slow as they like.
pub struct Place {
    of: Arc<Semaphore>,
    held: std::sync::Mutex<Option<OwnedSemaphorePermit>>,
}

impl Place {
    /// What `fetching` comes to. While it waits for something, the place is
    /// another's: whoever goes on has to have one [`again`](Self::again).
    pub async fn free_while<T>(&self, fetching: impl std::future::Future<Output = T>) -> T {
        let mut fetching = std::pin::pin!(fetching);
        if let std::task::Poll::Ready(done) = futures::poll!(fetching.as_mut()) {
            return done;
        }
        drop(crate::util::locked(&self.held).take());
        fetching.await
    }

    /// Whether the request has a place to go on with: its own, or the next one
    /// that comes free in time.
    pub async fn again(&self) -> bool {
        tokio::time::timeout(PLACE_AGAIN, self.taken()).await.is_ok()
    }

    /// Once the request has a place, however long that takes.
    pub async fn taken(&self) {
        if crate::util::locked(&self.held).is_some() {
            return;
        }
        if let Ok(next) = self.of.clone().acquire_owned().await {
            *crate::util::locked(&self.held) = Some(next);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;
    use crate::db::sqlite::SqliteDatabase;
    use crate::capabilities::CapabilityRegistry;
    use crate::config::{AppConfig, CacheGlobalConfig};
    use crate::proxy::cache::GenerationCache;
    use crate::proxy::registry::ProviderRegistry;
    use crate::proxy::router::ProxyRouter;
    use crate::proxy::materializer::Materializer;
    use crate::api::middleware::{AppState, rate_limit::RateLimiter};
    use bytes::Bytes;

    #[test]
    fn semaphore_limits_to_cap() {
        let limiter = InFlightLimit::new(2);
        let p1 = limiter.try_acquire();
        let p2 = limiter.try_acquire();
        let p3 = limiter.try_acquire();

        assert!(p1.is_some(), "first permit should succeed");
        assert!(p2.is_some(), "second permit should succeed");
        assert!(p3.is_none(), "third permit should fail (cap=2)");

        drop(p1);
        // After releasing one, should be able to acquire again
        let p4 = limiter.try_acquire();
        assert!(p4.is_some(), "permit after release should succeed");
    }

    /// What has nothing to wait for keeps its place. What waits leaves it to
    /// another, and has the next one that comes free, or none in ten seconds.
    #[tokio::test(start_paused = true)]
    async fn a_place_is_free_while_its_request_waits() {
        let limiter = InFlightLimit::new(1);
        let place = limiter.place().expect("the only one");
        assert!(place.free_while(async { limiter.place().is_none() }).await, "nothing was waited for");
        assert!(place.again().await && limiter.place().is_none());

        let another = place
            .free_while(async {
                tokio::time::sleep(std::time::Duration::from_secs(60)).await;
                limiter.place()
            })
            .await;
        let another = another.expect("its place was free meanwhile");
        assert!(!place.again().await, "somebody else runs, and goes on");
        let leaves = async {
            tokio::time::sleep(std::time::Duration::from_secs(9)).await;
            drop(another);
        };
        assert!(tokio::join!(place.again(), leaves).0);
        assert!(limiter.place().is_none(), "it has the place again");
        drop(place);
        assert!(limiter.place().is_some());
    }

    /// The log says which memory is full, and a runbook begins with it.
    #[tokio::test]
    async fn the_log_says_which_memory_is_full() {
        let limit = InFlightLimit::new(1);
        let Ok(_all) = limit.body().hold(1 << 40) else { panic!("nothing is held yet") };
        let lines = crate::util::test_logs::log_lines_of(async { assert!(limit.body().hold(1).is_err()) }).await;
        assert!(lines.iter().any(|line| line.contains("no room for more request bodies: ")), "{lines:?}");
    }

    async fn build_test_state_with_backpressure(cap: usize) -> Arc<AppState> {
        build_test_state_with_limit(InFlightLimit::new(cap)).await
    }

    /// With the least memory there can be: room for one whole body, 25 MiB.
    async fn build_test_state_with_one_bodys_memory() -> Arc<AppState> {
        let mut config = AppConfig::default();
        config.backpressure.memory_mb = Some(1);
        build_test_state_with_limit(InFlightLimit::of(&config)).await
    }

    async fn build_test_state_with_limit(in_flight: InFlightLimit) -> Arc<AppState> {
        use crate::providers::image::mock::MockProvider;
        use crate::providers::{ImageProvider, ProviderInstanceConfig};

        let db = Arc::new(SqliteDatabase::connect("sqlite::memory:").await.expect("in-memory db"));
        let provider_registry = Arc::new(ProviderRegistry::new());

        // Register the mock image provider so `mock/image-gen` requests succeed.
        {
            let mut ip = MockProvider::new();
            ip.configure(ProviderInstanceConfig {
            credentials: Default::default(),
                api_key: String::new(),
                api_keys: vec![],
                api_base: None,
                model_mapping: Default::default(),
                extra_headers: Default::default(),
                options: None,
            });
            provider_registry.register_mock_image(Arc::new(ip)).await;
        }

        let config = Arc::new(AppConfig::default());
        let cache = Arc::new(GenerationCache::new(&CacheGlobalConfig::default()));
        let router = Arc::new(ProxyRouter::new(provider_registry, cache, config));
        let materializer = Arc::new(Materializer::new());
        let cap_registry = Arc::new(
            CapabilityRegistry::shipped()
        );
        Arc::new(AppState {
            router,
            db,
            master_key: None,
            registry: cap_registry,
            materializer,
            rate_limiter: Arc::new(RateLimiter::new()),
            in_flight: Arc::new(in_flight),

            oauth: crate::auth::oauth::OAuthConfig::default(),
            mode: crate::config::Mode::SingleTenant,
            secrets_key: None,
            dev: crate::config::DevFlags::default(),
            allow_password: true,
        })
    }

    /// With cap=1 and 5 concurrent image-generation requests, exactly 1 should
    /// succeed (200) and the remaining 4 should get 503 with Retry-After: 1.
    ///
    /// We hold the first permit manually to guarantee the other four see a full
    /// semaphore, then fire all five requests sequentially (the held permit
    /// simulates a slow in-flight request occupying the single slot).
    #[tokio::test]
    async fn backpressure_returns_503_when_at_capacity() {
        use crate::api::handlers::create_router;
        use axum::body::to_bytes;

        let state = build_test_state_with_backpressure(1).await;

        // Keep a separate Arc reference to the limiter so we can hold a permit
        // independently of the state's ownership move into create_router.
        let limiter = Arc::clone(&state.in_flight);
        let app = create_router(state);

        // Manually hold the one slot so all HTTP requests see the semaphore full.
        let held_permit = limiter.try_acquire().expect("should get initial permit");

        let make_request = || {
            Request::builder()
                .method("POST")
                .uri("/v1/images/generations")
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(&serde_json::json!({
                    "model": "mock/image-gen",
                    "prompt": "test"
                })).unwrap()))
                .unwrap()
        };

        // With the permit held, send 4 requests — all should get 503.
        let mut statuses = Vec::new();
        let mut retry_afters = Vec::new();
        for _ in 0..4 {
            let resp = app.clone().oneshot(make_request()).await.unwrap();
            let status = resp.status();
            let ra = resp.headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok())
                .map(|s| s.to_string());
            let _body = to_bytes(resp.into_body(), usize::MAX).await.unwrap();
            statuses.push(status);
            retry_afters.push(ra);
        }

        // Release the held permit — the next request should succeed.
        drop(held_permit);
        let resp = app.clone().oneshot(make_request()).await.unwrap();
        let ok_status = resp.status();
        let _body = to_bytes(resp.into_body(), usize::MAX).await.unwrap();

        // All 4 pre-release requests must be 503.
        for (i, s) in statuses.iter().enumerate() {
            assert_eq!(
                *s, StatusCode::SERVICE_UNAVAILABLE,
                "request {i} should be 503 while at capacity"
            );
            assert_eq!(
                retry_afters[i].as_deref(),
                Some("1"),
                "503 response {i} should carry Retry-After: 1"
            );
        }

        // Post-release request must succeed.
        assert_eq!(
            ok_status, StatusCode::OK,
            "request after permit release should succeed"
        );
    }

    /// With every turn taken a list is told to come back, and what isn't one is
    /// answered as ever.
    #[tokio::test]
    async fn only_a_list_waits_for_a_turn() {
        let state = build_test_state_with_backpressure(8).await;
        let app = crate::api::handlers::create_router(state.clone());
        let get = async |path: &str| {
            let answer = app.clone().oneshot(Request::get(path).body(Body::empty()).unwrap()).await.unwrap();
            (answer.status(), answer.headers().get("retry-after").is_some())
        };
        let mut taken = Vec::new();
        for _ in 0..4 {
            taken.push(state.in_flight.lists().turn(None).await);
        }
        assert!(taken.iter().all(Option::is_some));
        // One row; and what is short however many rows it is made of.
        for path in ["/v1/models/openai/gpt-image-2", "/v1/limits/me", "/v1/stats", "/v1/spend/report?group_by=day", "/v1/providers"] {
            assert_eq!(get(path).await, (StatusCode::OK, false), "{path}");
        }
        tokio::time::pause();
        // One row, which may hold a whole picture, and nothing else counts how many are read.
        assert_eq!(get("/v1/logs/x/artifact").await, (StatusCode::SERVICE_UNAVAILABLE, true));
        let exports = ["/v1/audit?format=csv", "/v1/logs?format=csv"].map(str::to_string);
        let lists = crate::api::middleware::turns::LISTS.map(|route| route.split('/').map(|part| if part.starts_with('{') { "x" } else { part }).collect::<Vec<_>>().join("/"));
        for list in lists.iter().chain(&exports) {
            assert_eq!(get(list).await, (StatusCode::SERVICE_UNAVAILABLE, true), "{list}");
        }
        tokio::time::resume();
        drop(taken);
        assert_eq!(get("/v1/models").await, (StatusCode::OK, false));
    }

    /// Somebody who asks many times at once who they are waits for themselves: two
    /// are answered at a time. Nobody else waits for them, whoever they work with,
    /// and no list does.
    #[tokio::test]
    async fn one_person_is_told_who_they_are_twice_at_a_time() {
        use crate::api::middleware::{turns::one_of_a_few, KeyContext, UserContext};
        let state = build_test_state_with_backpressure(8).await;
        let begun = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let done = Arc::new(tokio::sync::Semaphore::new(0));
        let answer = {
            let (begun, done) = (begun.clone(), done.clone());
            async move |axum::Extension(ctx): axum::Extension<KeyContext>| {
                begun.lock().unwrap().push(ctx.user.unwrap().user_id);
                done.acquire().await.unwrap().forget();
            }
        };
        let app = axum::Router::new()
            .route("/v1/auth/me", axum::routing::get(answer))
            .layer(axum::middleware::from_fn_with_state(state.clone(), one_of_a_few));
        let ask = |person: &str| {
            let mut req = Request::get("/v1/auth/me").body(Body::empty()).unwrap();
            req.extensions_mut().insert(KeyContext {
                key_id: None,
                scopes: vec![],
                rpm_limit: None,
                quota_remaining: None,
                webhook_url: None,
                user: Some(UserContext { user_id: person.into(), email: format!("{person}@example.com"), role: crate::types::Role::Member }),
                permissions: vec![],
                session_id: Some("s".into()),
                org_id: Some("o".into()),
                app_id: None,
                oauth_grant_id: None,
                owner_user_id: None,
            });
            tokio::spawn(app.clone().oneshot(req))
        };
        let mut asked: Vec<_> = (0..5).map(|_| ask("ann")).collect();
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        asked.push(ask("bob"));
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        assert_eq!(*begun.lock().unwrap(), ["ann", "ann", "bob"]);
        let lists: Vec<_> = futures::future::join_all((0..4).map(|_| state.in_flight.lists().turn(None))).await;
        assert!(lists.iter().all(Option::is_some));
        done.add_permits(6);
        for answer in asked {
            assert_eq!(answer.await.unwrap().unwrap().status(), StatusCode::OK);
        }
        assert_eq!(begun.lock().unwrap().len(), 6);
    }

    /// Half of the turns are for others than the one organization that asks,
    /// but for a deployment of one, which has nobody to keep them for.
    #[tokio::test]
    async fn a_deployment_of_one_organization_has_every_turn() {
        use crate::api::middleware::turns::for_a_list;
        for (mode, has) in [(crate::config::Mode::SingleTenant, 4), (crate::config::Mode::Hosted, 2)] {
            let mut state = build_test_state_with_backpressure(8).await;
            Arc::get_mut(&mut state).expect("nobody else has it yet").mode = mode;
            tokio::time::pause();
            let mut turns = Vec::new();
            while let Some(turn) = for_a_list(&state, None).await {
                turns.push(turn);
            }
            assert_eq!(turns.len(), has, "{mode:?}");
            tokio::time::resume();
        }
    }

    // ─── P9: bodies are read before a slot is taken, within a deadline ────────

    use futures::StreamExt;

    const MIB: usize = 1024 * 1024;

    fn image_request(body: Body) -> Request<Body> {
        Request::builder()
            .method("POST")
            .uri("/v1/images/generations")
            .header("content-type", "application/json")
            .body(body)
            .unwrap()
    }

    fn complete_image() -> Body {
        Body::from(serde_json::to_vec(&serde_json::json!({ "model": "mock/image-gen", "prompt": "test" })).unwrap())
    }

    /// The first bytes of a body, then nothing more; `polled` fires when the
    /// server first reads it.
    fn stalled_body(polled: tokio::sync::oneshot::Sender<()>) -> Body {
        let first = futures::stream::once(async move {
            let _ = polled.send(());
            Ok::<_, std::io::Error>(Bytes::from_static(b"{\"model\":"))
        });
        Body::from_stream(first.chain(futures::stream::pending()))
    }

    /// `mib` MiB, then nothing more; `taken_in` fires when the server asks for
    /// more after the last chunk, so it has taken in (and charged) all of it.
    fn mib_then_stall(mib: usize, taken_in: tokio::sync::oneshot::Sender<()>) -> Body {
        let chunks = futures::stream::iter((0..mib).map(|_| Ok::<_, std::io::Error>(Bytes::from(vec![b'x'; MIB]))));
        let stall = futures::stream::once(async move {
            let _ = taken_in.send(());
            futures::future::pending::<Result<Bytes, std::io::Error>>().await
        });
        Body::from_stream(chunks.chain(stall))
    }

    async fn status_and_code(resp: axum::response::Response) -> (StatusCode, serde_json::Value) {
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null))
    }

    #[tokio::test]
    async fn a_stalled_body_holds_no_generation_slot() {
        use crate::api::handlers::create_router;
        let app = create_router(build_test_state_with_backpressure(1).await);
        let (polled_tx, polled_rx) = tokio::sync::oneshot::channel();
        let stalled = tokio::spawn(app.clone().oneshot(image_request(stalled_body(polled_tx))));
        polled_rx.await.unwrap();
        let (status, body) = status_and_code(app.clone().oneshot(image_request(complete_image())).await.unwrap()).await;
        stalled.abort();
        assert_eq!(status, StatusCode::OK, "a stalled body held the only generation slot: {body}");
    }

    #[tokio::test]
    async fn a_body_that_stalls_past_the_deadline_is_answered_408() {
        use crate::api::handlers::create_router;
        let mut config = AppConfig::default();
        config.server.request_body_timeout_secs = Some(1);
        let app = create_router(build_test_state_with_limit(InFlightLimit::of(&config)).await);
        let (polled_tx, _polled_rx) = tokio::sync::oneshot::channel();
        let stalled = tokio::spawn(app.clone().oneshot(image_request(stalled_body(polled_tx))));
        let Ok(answered) = tokio::time::timeout(std::time::Duration::from_secs(5), stalled).await else {
            panic!("the stalled request was never answered");
        };
        let (status, body) = status_and_code(answered.unwrap().unwrap()).await;
        assert_eq!(status, StatusCode::REQUEST_TIMEOUT, "{body}");
        assert_eq!(body["error"]["code"], "body_timeout", "{body}");
        assert_eq!(body["error"]["type"], "invalid_request_error", "{body}");
        let (status, body) = status_and_code(app.clone().oneshot(image_request(complete_image())).await.unwrap()).await;
        assert_eq!(status, StatusCode::OK, "the budget came back: {body}");
    }

    /// Bodies take no more memory together than there is for them.
    #[tokio::test]
    async fn bodies_in_memory_stay_within_the_budget() {
        use crate::api::handlers::create_router;
        let app = create_router(build_test_state_with_one_bodys_memory().await);
        let (taken_in_tx, taken_in_rx) = tokio::sync::oneshot::channel();
        let held = tokio::spawn(app.clone().oneshot(image_request(mib_then_stall(24, taken_in_tx))));
        taken_in_rx.await.unwrap();
        let padded = serde_json::json!({ "model": "mock/image-gen", "prompt": "x", "pad": "x".repeat(2 * MIB) });
        let (status, body) = status_and_code(app.clone().oneshot(image_request(Body::from(padded.to_string()))).await.unwrap()).await;
        held.abort();
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
        assert_eq!(body["error"]["code"], "server_at_capacity", "{body}");
        // Nothing is wrong with the request, so a client that gives up
        // on a `validation_error` must not take it for one.
        assert_eq!((&body["error"]["type"], body["error"].get("model")), (&"service_unavailable".into(), None), "{body}");
    }

    /// What a route is told in JSON is with it until it has answered, and so is
    /// the room for that.
    #[tokio::test]
    async fn a_json_body_has_its_room_until_it_is_answered() {
        use crate::api::extract::ApiJson;
        let state = build_test_state_with_one_bodys_memory().await;
        let limit = state.in_flight.clone();
        let (goes_on, may_go_on) = tokio::sync::watch::channel(false);
        let (runs, mut it_runs) = tokio::sync::mpsc::channel(1);
        let handler = move |ApiJson(told): ApiJson<serde_json::Value>| async move {
            let _ = runs.send(told).await;
            let _ = may_go_on.clone().wait_for(|on| *on).await;
            "done"
        };
        let app = axum::Router::new().route("/", axum::routing::post(handler)).with_state(state).layer(axum::middleware::from_fn(crate::api::middleware::body::until_answered));
        let app = app.layer(axum::Extension(crate::api::extract::MostBytes::OF_A_DOCUMENT));
        let body = serde_json::json!({ "name": "x".repeat(MIB) }).to_string();
        let request = Request::post("/").header("content-type", "application/json").body(Body::from(body)).unwrap();
        let answer = tokio::spawn(app.oneshot(request));
        assert_eq!(it_runs.recv().await.unwrap()["name"].as_str().unwrap().len(), MIB);
        assert!(limit.body().hold(24 * MIB).is_err(), "over 1 MiB of the 25 is the request's");
        goes_on.send(true).unwrap();
        assert_eq!(answer.await.unwrap().unwrap().status(), StatusCode::OK);
        assert!(limit.body().hold(25 * MIB).is_ok());
    }

    /// Nor does it end with a caller who hangs up, when the change goes on
    /// without them: what they sent is still in hand.
    #[tokio::test]
    async fn a_change_that_goes_on_without_its_caller_keeps_the_room_of_its_body() {
        use crate::api::extract::ApiJson;
        let state = build_test_state_with_one_bodys_memory().await;
        let limit = state.in_flight.clone();
        let (goes_on, may_go_on) = tokio::sync::watch::channel(false);
        let (runs, mut it_runs) = tokio::sync::mpsc::channel(1);
        let handler = move |ApiJson(told): ApiJson<serde_json::Value>| async move {
            let _ = runs.send(told["name"].as_str().map(str::len)).await;
            let _ = may_go_on.clone().wait_for(|on| *on).await;
            "done"
        };
        let app = axum::Router::new().route("/", axum::routing::post(handler)).with_state(state);
        let app = app.layer(axum::middleware::from_fn(crate::api::middleware::finish_changes)).layer(axum::middleware::from_fn(crate::api::middleware::body::until_answered));
        let app = app.layer(axum::Extension(crate::api::extract::MostBytes::OF_A_DOCUMENT));
        let body = serde_json::json!({ "name": "x".repeat(MIB) }).to_string();
        let caller = tokio::spawn(app.oneshot(Request::post("/").header("content-type", "application/json").body(Body::from(body)).unwrap()));
        assert_eq!(it_runs.recv().await.unwrap(), Some(MIB));
        caller.abort();
        assert!(caller.await.unwrap_err().is_cancelled(), "they hung up");
        assert!(limit.body().hold(24 * MIB).is_err(), "over 1 MiB of the 25 is still the change's");
        goes_on.send(true).unwrap();
        for _ in 0..200 {
            if limit.body().hold(25 * MIB).is_ok() {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("the change is over, and its room isn't back");
    }

    /// With all the room there is for files taken, a prompt that names none
    /// still runs: what it is parsed into is its body's, and no file's.
    #[tokio::test]
    async fn a_prompt_runs_though_the_room_for_files_is_full() {
        use crate::api::handlers::create_router;
        let state = build_test_state_with_one_bodys_memory().await;
        let limit = state.in_flight.clone();
        let app = create_router(state);
        let (a, b) = (limit.body().read(Body::empty(), 0).await.unwrap(), limit.body().read(Body::empty(), 0).await.unwrap());
        // Half of the 25 MiB, the most one request may name, and a quarter.
        a.room().grow(0, 1 << 30).unwrap();
        b.room().grow(0, 25 * MIB as u64 / 4).unwrap();
        assert!(b.room().grow(0, 1).is_err(), "no room for another file");
        let (status, body) = status_and_code(app.oneshot(image_request(complete_image())).await.unwrap()).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }

    /// N2: a body that breaks off is not "too large".
    #[tokio::test]
    async fn a_body_that_breaks_off_is_answered_400_body_unreadable() {
        use crate::api::handlers::create_router;
        let app = create_router(build_test_state_with_backpressure(4).await);
        let chunks = vec![
            Ok(Bytes::from_static(b"{\"model\":")),
            Err(std::io::Error::new(std::io::ErrorKind::ConnectionReset, "the client went away")),
        ];
        let (status, body) = status_and_code(app.oneshot(image_request(Body::from_stream(futures::stream::iter(chunks)))).await.unwrap()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["error"]["code"], "body_unreadable", "{body}");
    }
}
