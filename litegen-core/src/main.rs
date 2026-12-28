// As in lib.rs: shipped code says why something can't fail.
#![cfg_attr(not(test), warn(clippy::unwrap_used))]

use std::collections::HashMap;
use std::sync::Arc;
use tracing::info;

use litegen::api;
use litegen::api::middleware::AppState;
use litegen::config::{self, Mode};
use litegen::observability::init_tracing;
use litegen::proxy::materializer::Materializer;
use litegen::proxy::{GenerationCache, ProviderRegistry, ProxyRouter};

/// End a start that can't go on, saying why and what to do.
fn refuse(why: impl std::fmt::Display) -> ! {
    eprintln!("FATAL: {why}");
    std::process::exit(1)
}

/// The signals that ask litegen to stop gracefully: ctrl-c (SIGINT) everywhere,
/// and on unix SIGTERM too, which is what `docker stop` and Kubernetes send.
/// Without SIGTERM a container would be killed after its grace period with no
/// drain, no poller stop and no release of its poll claims.
///
/// [`StopSignals::listen`] installs the handlers at once, so a signal that
/// arrives before [`StopSignals::wait`] is polled is not lost.
struct StopSignals {
    #[cfg(unix)]
    terminate: Option<tokio::signal::unix::Signal>,
}

impl StopSignals {
    /// Start listening. If the SIGTERM handler can't be installed, say so and
    /// go on with ctrl-c alone.
    fn listen() -> Self {
        #[cfg(unix)]
        {
            let terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                .map_err(|e| tracing::warn!(error = %e, "could not listen for SIGTERM; only ctrl-c (SIGINT) will stop litegen gracefully"))
                .ok();
            Self { terminate }
        }
        #[cfg(not(unix))]
        {
            Self {}
        }
    }

    /// Wait for the first of the signals, and name it for the log.
    async fn wait(self) -> &'static str {
        #[cfg(unix)]
        if let Some(mut terminate) = self.terminate {
            return tokio::select! {
                _ = tokio::signal::ctrl_c() => "ctrl-c (SIGINT)",
                _ = terminate.recv() => "SIGTERM",
            };
        }
        let _ = tokio::signal::ctrl_c().await;
        "ctrl-c (SIGINT)"
    }
}

/// litegen's entry point. `.env` and the configuration are read here, before
/// the async runtime starts its worker threads: setting a variable in the
/// process environment is only sound while litegen is one thread.
fn main() -> anyhow::Result<()> {
    // The command line: `litegen [--config <file>]`. What it doesn't know is
    // refused, never ignored.
    let args = config::parse_args(std::env::args_os().skip(1)).unwrap_or_else(|e| {
        eprintln!("litegen: {e}\n\n{}", config::USAGE);
        std::process::exit(2)
    });
    if args.help {
        print!("{}", config::USAGE);
        return Ok(());
    }
    if args.version {
        println!("litegen {}", litegen::version::both());
        return Ok(());
    }

    // The `.env` file, if there is one: a variable already set beats it.
    let cwd = std::env::current_dir()?;
    let dot_env = config::dot_env(&cwd).unwrap_or_else(|e| {
        eprintln!("litegen's configuration did not load: {e}");
        std::process::exit(1)
    });
    for (name, value) in dot_env.settings {
        if std::env::var_os(&name).is_none() {
            std::env::set_var(name, value);
        }
    }
    let env: HashMap<String, String> = std::env::vars().collect();

    // The config file (docs/configuration.md), read once. One that is there
    // but can't be read is a refusal, never a silent start on the defaults.
    let file = config::config_file(&cwd, args.config.as_deref(), &env).unwrap_or_else(|e| {
        eprintln!("litegen's configuration did not load: {e}");
        std::process::exit(1)
    });
    // A config that doesn't load is a refusal too: the defaults would drop
    // everything it set, from the master key to the database.
    let mut config = config::load_config_with(&cwd, file.as_ref(), &env).unwrap_or_else(|e| refuse_to_start(file.as_ref(), &env, e));
    config.startup_warnings.extend(dot_env.warnings);

    // What `#[tokio::main]` built, now that the environment is settled.
    tokio::runtime::Builder::new_multi_thread().enable_all().build()?.block_on(serve(config, dot_env.file))
}

/// Exit on a config that did not load, naming what the file declares that a
/// start on the defaults would drop: hooks (an auth hook would go missing) or
/// `storage_access` (the default, `public`, would open files the operator set
/// out to close).
fn refuse_to_start(file: Option<&config::ConfigFile>, env: &HashMap<String, String>, e: ::config::ConfigError) -> ! {
    // With no file, only a LITEGEN__STORAGE_ACCESS__* variable can set it.
    let name = file.map_or("litegen's environment", |f| f.name.as_str());
    match file.map_or(Ok(Vec::new()), litegen::hooks::hooks_in_config_file) {
        Ok(hooks) if hooks.is_empty() => {
            if config::storage_access_in(file, env.iter().map(|(k, v)| (k.clone(), v.clone()))) {
                eprintln!("{name} sets storage_access but did not load: {e}");
            } else {
                eprintln!("litegen's configuration did not load: {e}");
            }
        }
        // The hooks' own error, when the config stopped at another one. When
        // it stopped at the hooks, `e` is that error: said once.
        Err(hooks_err) if !e.to_string().contains(&hooks_err) => {
            eprintln!("{name} defines hooks but did not load: {e} (hooks: {hooks_err})")
        }
        Ok(_) | Err(_) => eprintln!("{name} defines hooks but did not load: {e}"),
    }
    std::process::exit(1)
}

/// Run litegen with `config` until a stop signal has drained it. `dot_env` is
/// the `.env` file that was read, if there was one.
async fn serve(mut config: config::AppConfig, dot_env: Option<std::path::PathBuf>) -> anyhow::Result<()> {
    // What the operator left unset fits the machine.
    let fitted = config.fit_to(litegen::util::machine::memory());
    if let Some(bytes) = fitted.heavy_work {
        litegen::util::heavy::set_aside(bytes);
    }
    let config = Arc::new(config);

    // Initialize Prometheus metrics recorder (no built-in HTTP listener;
    // served via the axum router at `observability.metrics_path`). With
    // metrics off, nothing is recorded and no route is mounted.
    if config.observability.metrics_enabled {
        litegen::api::init_prometheus();
        litegen::measures::begin(config.observability.metrics_are_guarded());
    }

    // Install W3C TraceContext propagator so outbound HTTP calls carry
    // `traceparent` / `tracestate` headers for distributed tracing.
    opentelemetry::global::set_text_map_propagator(opentelemetry_sdk::propagation::TraceContextPropagator::new());

    // Initialize tracing (and optionally OTel OTLP export if
    // OTEL_EXPORTER_OTLP_ENDPOINT is set).
    let traces = init_tracing(&config.observability.log_level, config.observability.json_logs).unwrap_or_else(|e| refuse(format!("refusing to start. {e}.")));

    info!(host = %config.server.host, port = config.server.port, "LiteGen {} is starting", litegen::version::both());

    // Settings that lost to a higher-precedence one.
    for warning in &config.startup_warnings {
        tracing::warn!("{warning}");
    }
    if let Some(file) = &dot_env {
        info!("variables from {}", file.display());
    }
    // Which config file was read, so that choice is never silent.
    match &config.config_file {
        Some(path) => info!("config file: {}", path.display()),
        None => info!("no config file: none was named, and the working directory holds no litegen.yaml"),
    }
    info!("{fitted}");

    // Pre-bind security self-check. In single-tenant mode with no master key,
    // auth_middleware grants anonymous requests full admin scope: the whole
    // admin API is anyone's who can reach litegen. Where the public could,
    // refuse to start unless the operator explicitly opts in; and never start
    // so without a word.
    let allow_no_auth = std::env::var("LITEGEN__ALLOW_NO_AUTH").is_ok_and(|v| v.trim().eq_ignore_ascii_case("true"));
    match config.startup_security_check() {
        config::StartupSecurityCheck::Ok => {}
        config::StartupSecurityCheck::PrintedMasterKey { reach } => refuse(format!(
            "refusing to start. LITEGEN__MASTER_KEY is a key that LiteGen's own documents have printed, so anybody may \
             know it, and the public could reach this server: {reach}. Set it to the output of `openssl rand -hex 32`, and \
             give whatever used the old one the new one."
        )),
        config::StartupSecurityCheck::OpenToThisMachine => tracing::warn!(
            "SECURITY: no LITEGEN__MASTER_KEY is set, so litegen asks no one for a key and every request has full admin \
             rights. That is for use on this machine alone: set a master key before anything, a reverse proxy on this \
             host included, sends others' requests here."
        ),
        config::StartupSecurityCheck::UnauthenticatedExposure { reach } if allow_no_auth => tracing::warn!(
            "SECURITY: starting with NO authentication: no LITEGEN__MASTER_KEY is set, so every request has full admin \
             rights, and the public could reach this server: {reach}. Allowed by LITEGEN__ALLOW_NO_AUTH=true."
        ),
        config::StartupSecurityCheck::UnauthenticatedExposure { reach } => refuse(format!(
            "refusing to start. Single-tenant mode has no LITEGEN__MASTER_KEY set, so every request would \
                 have full admin rights without a key, and the public could reach this server: {reach}. \
                 Set LITEGEN__MASTER_KEY to the output of `openssl rand -hex 32`. To run with no authentication on purpose, behind a proxy \
                 that does its own, set LITEGEN__ALLOW_NO_AUTH=true."
        )),
    }

    // Review A7: the dev token flags are for local tests only (the reset one
    // hands any account's reset token to whoever asks): refused wherever the
    // public could reach them, and named whenever they are on.
    let dev_flag_refusals = config.dev_token_flag_refusals();
    if !dev_flag_refusals.is_empty() {
        for refusal in &dev_flag_refusals {
            eprintln!("FATAL: refusing to start. {refusal}.");
        }
        std::process::exit(1);
    }
    let insecure_cookies = config.insecure_cookies_warning(std::env::var("LITEGEN__COOKIE_INSECURE_DEV").as_deref() == Ok("true"));
    for warning in config.dev_token_flag_warnings().into_iter().chain(insecure_cookies) {
        tracing::warn!("{warning}");
    }

    // A provider header litegen can't send is a config error, not a surprise
    // at the first vendor call.
    let provider_errors = config.provider_config_errors();
    if !provider_errors.is_empty() {
        for e in &provider_errors {
            eprintln!("FATAL: {e}");
        }
        std::process::exit(1);
    }
    // Nor is a route that can't work: the file's are held to what
    // `PUT /v1/admin/routes` takes.
    let routes: Vec<_> = config.model_routes.iter().map(litegen::management::runtime::route_config_to_spec).collect();
    if let Err(e) = litegen::management::runtime::validate_routes("model_routes", &routes) {
        refuse(e)
    }

    // The dashboard, where there is one to serve.
    let dashboard = api::dashboard::folder().and_then(|dir| dir.map(|dir| api::dashboard::Dashboard::read(&dir).map(|it| (dir, it))).transpose());
    let dashboard = dashboard.unwrap_or_else(|e| refuse(e));

    // The models, before anything is made on the disk or in the database.
    let (cap_registry, from) = litegen::start::catalog().unwrap_or_else(|e| refuse(e));
    info!("models: {}, {from}", cap_registry.len());
    let cap_registry = Arc::new(cap_registry);

    // Nor is anything made for a server that couldn't keep what it makes.
    let store = litegen::start::store(&config).unwrap_or_else(|e| refuse(e));

    // Connect to database
    if let Err(why) = litegen::start::reach_postgres(&config.database_url, &config.database_named_by).await {
        refuse(why);
    }
    let db: Arc<dyn litegen::db::DatabaseStore> =
        Arc::from(litegen::db::connect(&config.database_url, config.postgres_settings()).await.unwrap_or_else(|e| match e {
            // Said for whoever runs litegen already.
            sqlx::Error::Configuration(why) => refuse(why),
            e => refuse(e),
        }));

    // Redis, when one is set: the state replicas share (docs/scaling.md). Only
    // settings that cannot work stop litegen. A Redis that is down does not:
    // every call falls back, and the connection is retried.
    let shared = match &config.redis {
        Some(settings) => match litegen::shared::SharedRedis::connect(settings, &settings.key_prefix).await {
            Ok(shared) => {
                let target = settings.target();
                match shared.ping().await {
                    Ok(()) => {
                        info!("Redis at {target}: reachable");
                        litegen::shared::warn_of_another_deployment(&*db, &config.database_url, &shared).await;
                    }
                    Err(e) => tracing::warn!("Redis at {target}: unreachable ({e}); litegen keeps running and retries"),
                }
                Some(shared)
            }
            Err(e) => refuse(format!("the Redis settings cannot be used: {e}")),
        },
        None => None,
    };
    for note in litegen::shared::startup_notes(&config) {
        if note.warn {
            tracing::warn!("{}", note.text);
        } else {
            info!("{}", note.text);
        }
    }

    // Initialize provider registry
    let registry = Arc::new(ProviderRegistry::new());
    registry.init_from_config(&config).await;

    let providers = registry.configured_provider_names().await;
    info!(?providers, "Providers initialized");

    // Initialize cache
    let cache = Arc::new(GenerationCache::new(&config.cache));
    if config.cache.enabled {
        info!("Generation cache enabled");
    }

    // Build proxy router
    // The signing key: LITEGEN__SECRETS_KEY when usable, else the one stored in
    // the database, so every replica signs and verifies links alike.
    let link_signer = litegen::access::signing::link_signer_for(config.secrets_key.as_deref(), &*db).await;
    if !link_signer.persistent() {
        // A key of this process's own: no other replica, and no restart,
        // would accept the links it signs.
        refuse(
            "litegen could not load its link-signing key from the database (the error is above). \
             Without it this replica would sign links that no other replica, and no restart, accepts. \
             Fix the database, or set LITEGEN__SECRETS_KEY. If the stored value is damaged, delete the \
             link_signing_key row of server_secrets (links already handed out then stop verifying).",
        )
    }
    let router = ProxyRouter::over(store, registry.clone(), cache.clone(), config.clone()).with_link_signer(Arc::new(link_signer));
    let router = Arc::new(match &shared {
        Some(shared) => router.with_shared(shared.clone()),
        None => router,
    });

    let materializer = Arc::new(Materializer::new());

    // A mapping that would do nothing is a config mistake worth seeing, and so
    // is a credential that no longer authenticates (Kling's old key pair).
    for w in litegen::proxy::registry::model_mapping_warnings(&config.providers, &cap_registry) {
        tracing::warn!("{w}");
    }
    for w in config.provider_credential_warnings() {
        tracing::warn!("{w}");
    }

    // Build OAuth config from environment
    let oauth = litegen::auth::oauth::OAuthConfig::from_env();
    if !oauth.enabled_providers().is_empty() {
        info!(providers = ?oauth.enabled_providers(), "OAuth providers enabled");
    }

    // What vendors' and buckets' keys are encrypted with before they are stored.
    let secrets_key = config.secrets_key.as_deref().and_then(litegen::access::signing::decode_key);
    if config.mode == Mode::Hosted && secrets_key.is_none() {
        tracing::error!("{}", config.no_secrets_key("Saving organizations' vendor keys, which hosted mode is for,"));
    }

    // Build app state
    let state = Arc::new(AppState {
        router: router.clone(),
        db: db.clone(),
        master_key: config.master_key.clone(),
        registry: cap_registry,
        materializer: materializer.clone(),
        // With Redis, every replica draws from the same buckets.
        rate_limiter: std::sync::Arc::new(match &shared {
            Some(shared) => litegen::api::middleware::rate_limit::RateLimiter::with_shared(shared.clone()),
            None => litegen::api::middleware::rate_limit::RateLimiter::new(),
        }),
        // Bodies are read within a budget and a deadline, before a slot is
        // taken (api/middleware/body.rs).
        in_flight: std::sync::Arc::new(litegen::api::middleware::backpressure::InFlightLimit::of(&config)),
        oauth,
        mode: config.mode,
        secrets_key,
        dev: config.dev.clone(),
        allow_password: config.auth.allow_password,
    });

    // Layer what the management API stored (runtime models, provider configs,
    // routes, settings) over the YAML/env config.
    use litegen::supervise::{from_database, BOOT_RETRY_WAITS};
    match from_database(&BOOT_RETRY_WAITS, async || litegen::management::runtime::apply_at_boot(&state).await).await {
        Ok(report) => tracing::info!(?report, "management runtime config applied"),
        Err(e) => refuse(format!(
            "refusing to start. litegen could not load the settings saved through its admin API: {e}. \
                 Without them it would run on the config file's, which may let anyone open stored files. \
                 Fix the database, or run the version that wrote what this one can't read. To give up what was saved and \
                 go back to the config file's, delete the row from gateway_settings (key 'gateway' for the settings, \
                 'model_routes' for the routes)."
        )),
    }
    // A route that can't do what it says is worth seeing now, not on the day it
    // is needed. One the API saved was checked then, but the catalog may have
    // changed since.
    for route in state.router.model_routes() {
        if let Some(why) = state.router.why_route_cannot_work(&state.registry, &route).await {
            tracing::warn!("the model route '{}' can't work: {why}", route.model);
        }
    }

    // Single-tenant: the Owner is recorded twice, and transfers before
    // 2026-11-05 moved only one record. Name a pair left apart (docs/RUNBOOK.md).
    if config.mode == Mode::SingleTenant {
        match litegen::api::handlers::users::split_owner_records(&*db).await {
            Ok(Some((by_membership, by_account))) => tracing::warn!(
                ?by_membership,
                ?by_account,
                "SECURITY: the deployment's Owner is recorded differently in the default org's membership (which holds the permissions) \
                 and in the account role; one transfer to the intended Owner repairs both: \
                 POST /v1/orgs/{}/transfer-owner (see docs/RUNBOOK.md)",
                litegen::api::middleware::DEFAULT_ORG_ID
            ),
            Ok(None) => {}
            Err(e) => tracing::warn!(error = %e, "could not check the Owner records"),
        }
        // LITEGEN__OWNER_EMAIL lets only one address claim the first account,
        // and signup takes only addresses: one that isn't an address would
        // block the first signup for good. Refused while that signup is still
        // to come; once accounts exist it changes nothing, so only named.
        if let Some(problem) = litegen::auth::email::owner_email_problem(config.owner_email.as_deref()) {
            match db.count_users().await {
                Ok(0) if config.auth.allow_password => refuse(format!("refusing to start. {problem}. Set it to the first Owner's address, or unset it.")),
                Ok(_) => tracing::warn!("{problem}; it applies only to the first signup, which can't come now (accounts exist, or password signup is off)"),
                Err(e) => tracing::warn!(error = %e, "{problem}; could not tell whether the first signup is still to come"),
            }
        }
        // Review A5: a fresh deployment the public can reach, with no owner
        // email, lets whoever signs up first become its Owner.
        if let Ok(accounts) = db.count_users().await {
            if let Some(warning) = config.open_first_signup_warning(accounts == 0) {
                tracing::warn!("{warning}");
            }
        }
    }
    // An org's own vendor key under a name no provider has is never used, and
    // the org's work runs on the gateway's key. Saving one is refused now.
    match litegen::api::handlers::orgs::keys_of_unknown_providers(&*db).await {
        Ok(kept) => {
            for (org, provider) in kept {
                tracing::warn!(
                    org_id = %org,
                    provider = %provider,
                    "an organization's own vendor key is stored under a name no provider has, so it is never used: its generations run on the \
                     gateway's key, or on none. Save it again under the provider's name (GET /v1/providers), then delete this one"
                );
            }
        }
        Err(e) => tracing::warn!(error = %e, "could not check the organizations' own vendor keys"),
    }
    match litegen::api::handlers::orgs::keys_that_cannot_be_opened(&*db, &config).await {
        Ok(said) => said.iter().for_each(|said| tracing::error!("{said}")),
        Err(e) => tracing::warn!(error = %e, "could not check whether the organizations' own vendor keys can be opened"),
    }
    // Hosted: versions before 2026-11-15 filed the master key's gateway and
    // account entries under the default org, whose Owners and Admins read
    // them. Each start moves what is left of them to no org, the master key's
    // own log (docs/RUNBOOK.md, "Operator entries in the default org's audit log").
    match litegen::api::audit::move_operator_entries_out_of_the_default_org(&*db, config.mode).await {
        Ok(0) => {}
        Ok(moved) => info!(moved, "audit log: moved the master key's gateway and account entries out of the default org's log"),
        Err(e) => {
            tracing::warn!(error = %e, "could not move the master key's gateway and account entries out of the default org's audit log; the next start tries again")
        }
    }
    // Stored keys whose webhook goes inside the deployment get no deliveries
    // since SEC-STWEBHOOK: named in the log, on a task of its own, so an
    // operator upgrading sees them (docs/management-api.md, "Key webhooks").
    litegen::proxy::webhook::spawn_refused_key_webhook_notice(db.clone(), config.mode, config.webhooks.internal_targets);

    // Shutdown coordination: one stop (SIGINT/ctrl-c, or SIGTERM on unix; see
    // `StopSignals`) fans out to the background loops and to the server loop,
    // which drain their work within the grace (`server.shutdown_grace_secs`).
    // The channel carries the moment the stop began: the grace runs from it.
    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(None::<tokio::time::Instant>);
    // The grace is read at the stop: the vendor timeout it follows can be
    // changed at runtime (gateway settings).
    let shutdown_grace = {
        let (config, router) = (config.clone(), router.clone());
        move || config.server.shutdown_grace(router.settings().vendor_timeout)
    };
    let server_shutdown = {
        let (mut stop, grace) = (shutdown_rx.clone(), shutdown_grace.clone());
        async move {
            let _ = stop.wait_for(Option::is_some).await;
            grace()
        }
    };

    // L4: a reference for a vendor that refuses `data:` URIs is published on
    // the same asset store, at litegen's public origin.
    materializer.set_publisher(Arc::new(litegen::proxy::ref_publish::RefPublisher::new(
        router.model3d_store.clone(),
        config.server.public_base_url(),
        // They are the callers' pictures: each is deleted when its hour is over.
        Arc::new(litegen::proxy::tenant_files::FileQueue(db.clone())),
    )));

    // Every kept result is written here, after its vendor billed it: a
    // directory litegen cannot write is a refusal to start, not a failure at
    // every delivery.
    if config.image_storage.backend != "s3" {
        litegen::proxy::storage::check_local_dir_writable(&config.image_storage.local_dir()).unwrap_or_else(|e| refuse(e));
    }

    // A bucket is asked once, beside the start: one that is away for the moment
    // comes back, and litegen can work meanwhile.
    let store = router.model3d_store.clone();
    tokio::spawn(async move {
        if let Err(refusal) = store.is_there().await {
            tracing::warn!(
                "results can't be kept until this is put right: {}. Look at LITEGEN_S3_BUCKET, LITEGEN_S3_REGION, LITEGEN_S3_ENDPOINT_URL and the bucket's \
                 key (docs/configuration.md). Meanwhile pictures are answered and can't be fetched again, and finished videos and 3D models wait",
                refusal.in_full()
            );
        }
    });

    // A kept video waits on disk between its download and the store (review
    // 2026-11-11, P4): under the asset directory, in S3 mode too (the Docker
    // image's volume), and in the system temp dir only when litegen cannot
    // write there. What a stop or a crash left there is swept hourly.
    let spool = config.image_storage.local_dir().join("litegen").join(".spool");
    match litegen::proxy::storage::check_local_dir_writable(&spool) {
        Ok(()) => litegen::proxy::storage::set_video_spool_dir(spool),
        Err(e) => tracing::warn!("{e}; finished videos wait in the system temp dir ({}) instead", std::env::temp_dir().display()),
    }

    // Install signal handlers: ctrl-c (SIGINT) or, on unix, SIGTERM (what
    // Docker and Kubernetes send to stop a container) starts the graceful stop.
    let stop = StopSignals::listen();
    let drain_delay = config.server.drain_delay();
    tokio::spawn(async move {
        let signal = stop.wait().await;
        // `/health/ready` says so from now on. With a drain delay all else goes
        // on meanwhile, so a load balancer has sent its requests elsewhere by
        // the time this replica refuses any.
        litegen::shutdown::announce();
        if !drain_delay.is_zero() {
            info!(
                signal,
                "received the stop signal: /health/ready answers 503, and litegen goes on serving for {} s first (server.drain_delay_secs)",
                drain_delay.as_secs()
            );
            tokio::time::sleep(drain_delay).await;
        }
        info!(signal, "received the stop signal, shutting down gracefully");
        let _ = shutdown_tx.send(Some(tokio::time::Instant::now()));
    });

    // Build CORS layer from config. LITEGEN_CORS_ORIGINS (single underscore,
    // a CSV) overrides the configured origins: the config library's
    // double-underscore nesting cannot deserialize a CSV into Vec<String>.
    let cors_layer = api::cors::layer(&config.cors, std::env::var("LITEGEN_CORS_ORIGINS").ok().as_deref());

    // Start the generation call hooks (docs/hooks.md). A hook that can't
    // start stops litegen: an auth hook must never silently go missing. Hook
    // paths start in the config file's folder, as LiteLLM's do: for a
    // litegen.yaml found in the working directory, that directory.
    let hooks_dir = match config.config_file.as_deref().and_then(std::path::Path::parent) {
        Some(dir) => dir.to_path_buf(),
        None => std::env::current_dir()?,
    };
    let hooks = match litegen::hooks::HookSet::start(&config.hooks, &hooks_dir, litegen::hooks::HookLimits::of(&config)).await {
        Ok(hooks) => hooks,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    };
    if let Some(h) = &hooks {
        info!(hooks = ?h.names(), "generation call hooks running");
        // Entries that start but set something with no effect, such as
        // `routes` on a file that defines only file_access (docs/hooks.md).
        for warning in h.warnings() {
            tracing::warn!("{warning}");
        }
    }

    // Build axum router
    let app = api::create_router_with_hooks(state.clone(), hooks);
    let (app, dashboard) = match dashboard {
        Some((dir, dashboard)) => (dashboard.beside(app), Some(dir)),
        None => (app, None),
    };
    let app = api::requests::noted(app.layer(cors_layer), &config.observability.metrics_path);

    // Start server
    let listener = litegen::start::listen(&config).await.unwrap_or_else(|e| refuse(e));
    let addr = format!("{}:{}", config.server.host, config.server.port);

    // Nothing refuses the start any more, so the loops may take work.
    let background = litegen::background::start(&state, &shutdown_rx);

    let metrics = match &config.observability {
        off if !off.metrics_enabled => "off (observability.metrics_enabled)".to_string(),
        at if at.metrics_are_guarded() => format!("{} (needs a key)", at.metrics_path),
        at => at.metrics_path.clone(),
    };
    info!(%addr, health = "/health", probes = "/health/ready", %metrics, "LiteGen proxy listening");
    if let Some(dir) = &dashboard {
        info!("the dashboard is served from {}", dir.display());
    }
    for said in litegen::start::last_words(&state, dashboard.is_some()).await {
        info!("{said}");
    }

    // Each request carries its connection's peer address (the MCP OAuth
    // endpoints limit sign-ins per address). A connection must send its
    // headers within `server.header_read_timeout_secs`, and a stop waits for
    // open requests no longer than the grace.
    let limits = litegen::serve::ServeLimits { header_read_timeout: config.server.header_read_timeout() };
    match litegen::serve::serve(listener, app, server_shutdown, limits).await? {
        litegen::serve::Stopped::Drained => info!("every connection finished; waiting for the poller's current rows"),
        litegen::serve::Stopped::GraceExpired { cut } => {
            tracing::warn!(cut, "the shutdown grace ran out: cut {cut} connections with their requests (server.shutdown_grace_secs)")
        }
    }

    let deadline = shutdown_rx.borrow().unwrap_or_else(tokio::time::Instant::now) + shutdown_grace();
    background.finish(deadline).await;
    // A SQLite database is one file again, for whoever copies it now.
    if tokio::time::timeout(std::time::Duration::from_secs(5), db.close()).await.is_err() {
        tracing::warn!("something still used the database 5 s after everything else had stopped");
    }
    // The spans that ended last, the cut requests' among them, still wait to
    // be sent.
    traces.send_the_rest(std::time::Duration::from_secs(3)).await;
    info!("LiteGen proxy stopped");

    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// A real SIGTERM, sent to this test process: the handler is installed by
    /// `listen()` first, so the signal is caught, not fatal. Without SIGTERM
    /// support the wait would never end, and the timeout says so.
    #[tokio::test]
    async fn sigterm_stops_litegen_as_ctrl_c_does() {
        let stop = StopSignals::listen();
        let sent = std::process::Command::new("kill").args(["-TERM", &std::process::id().to_string()]).status().expect("run kill");
        assert!(sent.success(), "kill -TERM sent");
        let which = tokio::time::timeout(std::time::Duration::from_secs(5), stop.wait()).await.expect("a SIGTERM stops litegen gracefully, like ctrl-c");
        assert_eq!(which, "SIGTERM");
    }
}
