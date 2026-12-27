//! Generation call hooks: operator code, in Python, Node or Bun, run around
//! litegen's generation routes. `pre_call` sees the raw request before
//! authentication and may change or refuse it; `post_call` sees the finished
//! response and may change it. Each hook file runs in its own long-lived
//! child process (see `docs/hooks.md`).

pub mod config;
pub mod layer;
pub mod process;
mod protocol;
mod request;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

pub use config::{hooks_in_config_file, HookConfig, OnError, ResolvedHook, RouteGroup, Runtime};
pub use layer::{file_access, post_call_layer, pre_call_layer};
pub(crate) use request::MAX_BODY_BYTES;

use process::{HookFn, HookProcess};

/// The configured hooks, running, in the order `litegen.yaml` lists them.
pub struct HookSet {
    hooks: Vec<Hook>,
    /// Requests with a body that are in the `pre_call` hooks at once, counted once
    /// the body has arrived; past that the layer answers 503
    /// `server_at_capacity`, as litegen's own backpressure does. Behind the
    /// hooks litegen's own places count them. A request with no body the layer
    /// reads (a GET: a status read, a file) never takes one.
    pub(crate) buffering: Arc<tokio::sync::Semaphore>,
    /// Answers to such requests that the `post_call` hooks are shown at once.
    /// One more waits: a vendor may have been paid for it.
    pub(crate) shown: Arc<tokio::sync::Semaphore>,
    /// The bytes the hook layers may hold of bodies they read, and how long
    /// a body may take to arrive (`api::middleware::body`). A body read here
    /// is not charged again by the routes behind, and what its request names
    /// is charged here too.
    pub(crate) body: crate::api::middleware::body::BodyBudget,
    /// What litegen says at startup about hook entries it runs anyway.
    warnings: Vec<String>,
}

pub(crate) struct Hook {
    pub name: String,
    pub process: Arc<HookProcess>,
    pub timeout: Duration,
    pub pre_policy: OnError,
    pub post_policy: OnError,
    pub file_policy: OnError,
    /// The route groups whose requests reach its `pre_call` and `post_call`.
    pub routes: std::collections::BTreeSet<RouteGroup>,
}

/// What the hook layers may hold at once.
#[derive(Debug, Clone, Copy)]
pub struct HookLimits {
    /// Requests in the `pre_call` hooks at once, and answers in the `post_call`
    /// hooks: `backpressure.max_in_flight`.
    pub requests: usize,
    /// The bytes of those bodies and of the files their requests name.
    pub bytes: u64,
    /// How long a body may take to arrive: `server.request_body_timeout_secs`.
    pub body_timeout: Duration,
}

impl HookLimits {
    /// As `config` says.
    pub fn of(config: &crate::config::AppConfig) -> Self {
        Self {
            requests: config.backpressure.max_in_flight,
            bytes: crate::config::RequestMemory::of(config).hooks,
            body_timeout: config.server.request_body_timeout(),
        }
    }
}

impl HookSet {
    /// Start every hook, or fail naming the first that can't start by its
    /// entry (`hooks[1] (hooks/auth.py): ...`). No hooks configured is `None`.
    pub async fn start(configs: &[HookConfig], base_dir: &Path, limits: HookLimits) -> Result<Option<Arc<HookSet>>, String> {
        if configs.is_empty() {
            return Ok(None);
        }
        let mut hooks = Vec::with_capacity(configs.len());
        let mut warnings = Vec::new();
        for (index, config) in configs.iter().enumerate() {
            let entry = config::entry_name(index, Some(&config.path));
            let resolved = config.resolve(base_dir).map_err(|e| format!("{entry}: {e}"))?;
            let process = HookProcess::start(&resolved).await.map_err(|e| format!("{entry}: {e}"))?;
            // `routes` limits pre_call and post_call only (file_access runs
            // wherever a stored file is read): on a file with neither, it
            // does nothing, and the operator should know.
            if config.routes.is_some() && !process.defines(HookFn::PreCall) && !process.defines(HookFn::PostCall) {
                warnings.push(format!(
                    "{entry}: routes has no effect: the file defines only file_access, and routes limits only pre_call and post_call"
                ));
            }
            hooks.push(Hook {
                name: resolved.name.clone(),
                process,
                timeout: resolved.timeout,
                pre_policy: resolved.pre_policy,
                post_policy: resolved.post_policy,
                file_policy: resolved.file_policy,
                routes: resolved.routes,
            });
        }
        let permits = limits.requests.max(1);
        Ok(Some(Arc::new(HookSet {
            hooks,
            buffering: Arc::new(tokio::sync::Semaphore::new(permits)),
            shown: Arc::new(tokio::sync::Semaphore::new(permits)),
            body: crate::api::middleware::body::BodyBudget::of_bytes("request bodies for hooks", limits.bytes, limits.body_timeout),
            warnings,
        })))
    }

    /// The running hooks' file names, in order.
    pub fn names(&self) -> Vec<&str> {
        self.hooks.iter().map(|h| h.name.as_str()).collect()
    }

    /// The startup warnings about the hook entries, for litegen's log.
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    pub(crate) fn defines(&self, f: HookFn) -> bool {
        self.hooks.iter().any(|h| h.process.defines(f))
    }

    pub(crate) fn with(&self, f: HookFn) -> impl Iterator<Item = &Hook> {
        self.hooks.iter().filter(move |h| h.process.defines(f))
    }

    /// Whether a hook that runs on `group` (its `routes:`) defines `f`.
    pub(crate) fn defines_on(&self, f: HookFn, group: RouteGroup) -> bool {
        self.on(f, group).next().is_some()
    }

    /// The hooks that define `f` and run on `group`, in order.
    pub(crate) fn on(&self, f: HookFn, group: RouteGroup) -> impl Iterator<Item = &Hook> {
        self.with(f).filter(move |h| h.routes.contains(&group))
    }
}
