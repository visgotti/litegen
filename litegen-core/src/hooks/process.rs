//! One hook file's long-lived child process: started once, called many times
//! with overlapping calls, restarted when it dies, and killed with its owner.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command};
use tokio::sync::{mpsc, oneshot};

use super::config::{ResolvedHook, Runtime};
use super::protocol::{Answer, Call, Ready};
use crate::util::locked;

const RUNNER_PY: &str = include_str!("runners/runner.py");
const RUNNER_MJS: &str = include_str!("runners/runner.mjs");

/// How long a starting runner may take to load the hook file.
const READY_TIMEOUT: Duration = Duration::from_secs(10);
/// Restart backoff: from the first value, doubling, up to the second.
const RESTART_BACKOFF: (Duration, Duration) = (Duration::from_millis(100), Duration::from_secs(5));
/// Lines of a hook's stderr kept for the log line of a crash.
const STDERR_TAIL: usize = 5;
/// The most of a line a hook prints that is logged as one, in bytes.
const MAX_LINE: u64 = 8 * 1024;
/// Timeouts in a row after which a hook counts as hung: litegen kills it,
/// and the supervisor starts it again.
const HANG_LIMIT: u32 = 3;

/// Which hook function a call runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookFn {
    PreCall,
    PostCall,
    /// Whether a stored file may be served (`docs/storage-access.md`).
    FileAccess,
}

impl HookFn {
    pub fn name(self) -> &'static str {
        match self {
            HookFn::PreCall => "pre_call",
            HookFn::PostCall => "post_call",
            HookFn::FileAccess => "file_access",
        }
    }
}

/// What a hook decided.
#[derive(Debug, Clone, PartialEq)]
pub enum HookOutcome {
    /// It returned nothing: carry on as before.
    Unchanged,
    /// It returned its argument, changed (still to be checked by the caller).
    Replaced(Value),
    /// It refused: raised an error carrying a status, or returned a string.
    Refused(Refusal),
}

/// A hook's refusal: what the caller gets back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub status: u16,
    pub message: String,
    pub headers: Vec<(String, String)>,
}

/// A hook that failed to decide: its failure policy applies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HookCallError {
    Timeout,
    Crashed(String),
    Raised(String),
    Malformed(String),
}

impl std::fmt::Display for HookCallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HookCallError::Timeout => write!(f, "did not answer in time"),
            HookCallError::Crashed(m) => write!(f, "crashed: {m}"),
            HookCallError::Raised(m) => write!(f, "raised an error: {m}"),
            HookCallError::Malformed(m) => write!(f, "answered badly: {m}"),
        }
    }
}

impl std::error::Error for HookCallError {}

impl HookCallError {
    /// What the caller is told. The rest, such as the hook's traceback or the
    /// last lines it printed, is the operator's and goes to litegen's log:
    /// `pre_call` runs before anyone has said who they are.
    pub fn outcome(&self) -> &'static str {
        match self {
            HookCallError::Timeout => "did not answer in time",
            HookCallError::Crashed(_) => "crashed",
            HookCallError::Raised(_) => "raised an error",
            HookCallError::Malformed(_) => "gave an answer litegen can't use",
        }
    }
}

/// Write the runner for `runtime` into `dir`, returning its path.
pub fn write_runner(dir: &Path, runtime: Runtime) -> std::io::Result<PathBuf> {
    let (file, source) = match runtime {
        Runtime::Python => ("runner.py", RUNNER_PY),
        Runtime::Node | Runtime::Bun => ("runner.mjs", RUNNER_MJS),
    };
    let path = dir.join(file);
    std::fs::write(&path, source)?;
    Ok(path)
}

/// The runner of one start, in a fresh directory that only this user can read. It is there for as long as the start takes. One that stayed would
/// be deleted when the system clears its temp folder, and the hook could never start again; and a litegen that was killed would leave it there.
///
/// By the time a runner says that it is ready, nothing may need it any more, nor look in its directory, which anybody could make again where
/// everybody may write to the temp folder (`forget_this_file` in `runner.py`; Node and Bun look for nothing there).
struct Runner {
    dir: PathBuf,
    file: PathBuf,
}

impl Runner {
    fn written(runtime: Runtime) -> std::io::Result<Self> {
        let dir = std::env::temp_dir().join(format!("litegen-hook-{}", uuid::Uuid::new_v4().simple()));
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&dir)?;
        // From here on whatever becomes of it, the directory goes with it.
        let mut runner = Self { dir, file: PathBuf::new() };
        runner.file = write_runner(&runner.dir, runtime)?;
        Ok(runner)
    }
}

impl Drop for Runner {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

type Pending = HashMap<u64, (u64, oneshot::Sender<Result<Answer, HookCallError>>)>;

/// The live connection: the current child's stdin, and the calls waiting on
/// an answer, each tagged with the generation (child) it was sent to.
struct Conn {
    generation: u64,
    writer: Option<mpsc::UnboundedSender<String>>,
    pending: Pending,
}

struct Shared {
    name: String,
    conn: Mutex<Conn>,
    next_id: AtomicU64,
    pid: AtomicU32,
    stderr_tail: Mutex<VecDeque<String>>,
    /// Calls timed out since the hook last answered.
    timeouts_in_a_row: AtomicU32,
    /// Asks the supervisor to kill the running child (a hung hook).
    kill: tokio::sync::Notify,
}

impl Shared {
    fn tail(&self) -> String {
        let tail = locked(&self.stderr_tail);
        if tail.is_empty() {
            String::new()
        } else {
            format!("; last output: {}", tail.iter().cloned().collect::<Vec<_>>().join(" | "))
        }
    }
}

/// A running hook file. Dropping the last handle kills the process.
pub struct HookProcess {
    shared: Arc<Shared>,
    defined: Vec<HookFn>,
    supervisor: tokio::task::JoinHandle<()>,
}

impl HookProcess {
    /// Start `hook`'s runner and wait for it to load the file. An error says
    /// what went wrong; the caller names the hook (`HookSet::start`, by its
    /// entry in `hooks:`).
    pub async fn start(hook: &ResolvedHook) -> Result<Arc<HookProcess>, String> {
        let shared = Arc::new(Shared {
            name: hook.name.clone(),
            conn: Mutex::new(Conn { generation: 0, writer: None, pending: HashMap::new() }),
            next_id: AtomicU64::new(1),
            pid: AtomicU32::new(0),
            stderr_tail: Mutex::new(VecDeque::new()),
            timeouts_in_a_row: AtomicU32::new(0),
            kill: tokio::sync::Notify::new(),
        });
        let (child, hooks) = spawn(hook, &shared).await?;
        let defined = [HookFn::PreCall, HookFn::PostCall, HookFn::FileAccess].into_iter().filter(|f| hooks.iter().any(|h| h == f.name())).collect();
        let supervisor = tokio::spawn(supervise(shared.clone(), hook.clone(), child));
        Ok(Arc::new(HookProcess { shared, defined, supervisor }))
    }

    /// The hook file's name.
    pub fn name(&self) -> &str {
        &self.shared.name
    }

    pub fn defines(&self, f: HookFn) -> bool {
        self.defined.contains(&f)
    }

    /// The current child's pid, if one is running.
    pub fn pid(&self) -> Option<u32> {
        Some(self.shared.pid.load(Ordering::SeqCst)).filter(|p| *p != 0)
    }

    /// Run `f` with `args`. Calls overlap; each waits at most `timeout`.
    pub async fn call(&self, f: HookFn, args: &[&Value], timeout: Duration) -> Result<HookOutcome, HookCallError> {
        let id = self.shared.next_id.fetch_add(1, Ordering::SeqCst);
        let line =
            serde_json::to_string(&Call { id, function: f.name(), args }).map_err(|e| HookCallError::Malformed(format!("cannot encode the call: {e}")))?;
        let rx = {
            let mut conn = locked(&self.shared.conn);
            let Some(writer) = conn.writer.clone() else {
                return Err(HookCallError::Crashed("the hook process is restarting".into()));
            };
            let (tx, rx) = oneshot::channel();
            let generation = conn.generation;
            conn.pending.insert(id, (generation, tx));
            if writer.send(line + "\n").is_err() {
                conn.pending.remove(&id);
                return Err(HookCallError::Crashed("the hook process is restarting".into()));
            }
            rx
        };
        let answer = match tokio::time::timeout(timeout, rx).await {
            Err(_) => {
                locked(&self.shared.conn).pending.remove(&id);
                // A hook stuck in a loop never exits, so the crash restart
                // can't see it: enough timeouts in a row restart it instead.
                if self.shared.timeouts_in_a_row.fetch_add(1, Ordering::SeqCst) + 1 >= HANG_LIMIT {
                    self.shared.timeouts_in_a_row.store(0, Ordering::SeqCst);
                    tracing::warn!(target: "litegen::hooks", hook = %self.shared.name, "hook did not answer {HANG_LIMIT} calls in a row; restarting it");
                    self.shared.kill.notify_waiters();
                }
                return Err(HookCallError::Timeout);
            }
            Ok(Err(_)) => return Err(HookCallError::Crashed("the hook process exited".into())),
            Ok(Ok(answer)) => answer?,
        };
        self.shared.timeouts_in_a_row.store(0, Ordering::SeqCst);
        outcome(f, answer)
    }
}

impl Drop for HookProcess {
    fn drop(&mut self) {
        // The supervisor owns the child, spawned with kill_on_drop.
        self.supervisor.abort();
        let mut conn = locked(&self.shared.conn);
        conn.writer = None;
        for (_, (_, tx)) in conn.pending.drain() {
            let _ = tx.send(Err(HookCallError::Crashed("the hook was shut down".into())));
        }
    }
}

fn outcome(f: HookFn, answer: Answer) -> Result<HookOutcome, HookCallError> {
    if let Some(error) = answer.error {
        return Err(HookCallError::Raised(error));
    }
    if let Some(r) = answer.refuse {
        if !(400..=599).contains(&r.status) {
            return Err(HookCallError::Malformed(format!("refused with status {}; a refusal must be 400-599", r.status)));
        }
        return Ok(HookOutcome::Refused(Refusal { status: r.status as u16, message: r.message, headers: r.headers.into_iter().collect() }));
    }
    match (f, answer.result) {
        (_, None | Some(Value::Null)) => Ok(HookOutcome::Unchanged),
        // `file_access` answers yes or no.
        (HookFn::FileAccess, Some(Value::Bool(true))) => Ok(HookOutcome::Unchanged),
        (HookFn::FileAccess, Some(Value::Bool(false))) => {
            Ok(HookOutcome::Refused(Refusal { status: 403, message: "the file_access hook refused this file".into(), headers: Vec::new() }))
        }
        (HookFn::FileAccess, Some(other)) => {
            Err(HookCallError::Malformed(format!("returned {other}; file_access returns nothing or true to serve the file, false or a string to refuse")))
        }
        (_, Some(v @ Value::Object(_))) => Ok(HookOutcome::Replaced(v)),
        (_, Some(other)) => Err(HookCallError::Malformed(format!("returned {other}; a hook returns its argument changed, a string to refuse, or nothing"))),
    }
}

/// Start one child and wait for its `ready` line. On success the connection
/// points at the new child, under a new generation.
async fn spawn(hook: &ResolvedHook, shared: &Arc<Shared>) -> Result<(Child, Vec<String>), String> {
    let runner = Runner::written(hook.runtime).map_err(|e| format!("cannot write its runner: {e}"))?;
    let mut command = Command::new(&hook.program);
    // From 3.11 on Python then leaves the runner's directory out of where it looks for modules, in every interpreter within it too. The runner
    // takes this out of the environment again. A `command` that is a program of the operator's may be Python as well, with modules beside it.
    let is_python = Path::new(&hook.program).file_name().is_some_and(|name| name.to_string_lossy().starts_with("python"));
    if hook.runtime == Runtime::Python && is_python && std::env::var_os("PYTHONSAFEPATH").is_none() {
        command.env("PYTHONSAFEPATH", "litegen");
    }
    let mut child = command
        .arg(&runner.file)
        .arg(&hook.path)
        .envs(&hook.env)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("cannot start {}: {e}", hook.program))?;
    let stdin = child.stdin.take().expect("piped stdin");
    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take().expect("piped stderr");
    locked(&shared.stderr_tail).clear();
    tokio::spawn(forward_stderr(shared.clone(), stderr));

    let mut lines = BufReader::new(stdout).lines();
    let first = match tokio::time::timeout(READY_TIMEOUT, lines.next_line()).await {
        Err(_) => return Err(format!("did not load within {} s", READY_TIMEOUT.as_secs())),
        Ok(Err(e)) => return Err(format!("unreadable startup: {e}")),
        Ok(Ok(None)) => {
            let status = child.wait().await.map(|s| s.to_string()).unwrap_or_default();
            // Let the stderr forwarder catch up before quoting it.
            tokio::time::sleep(Duration::from_millis(50)).await;
            return Err(format!("exited while loading ({status}){}", shared.tail()));
        }
        Ok(Ok(Some(line))) => line,
    };
    let ready: Ready = serde_json::from_str(&first).map_err(|e| format!("sent {first:?} instead of ready: {e}"))?;
    if !ready.ready {
        return Err(ready.error.unwrap_or_else(|| "failed to load".into()));
    }

    let (tx, rx) = mpsc::unbounded_channel::<String>();
    tokio::spawn(write_lines(stdin, rx));
    let generation = {
        let mut conn = locked(&shared.conn);
        conn.generation += 1;
        conn.writer = Some(tx);
        conn.generation
    };
    shared.pid.store(child.id().unwrap_or(0), Ordering::SeqCst);
    shared.timeouts_in_a_row.store(0, Ordering::SeqCst);
    tokio::spawn(read_answers(shared.clone(), lines, generation));
    Ok((child, ready.hooks))
}

/// Restart the child whenever it exits, or when a call finds it hung, with
/// backoff, until aborted.
async fn supervise(shared: Arc<Shared>, hook: ResolvedHook, mut child: Child) {
    let mut backoff = RESTART_BACKOFF.0;
    loop {
        let status = tokio::select! {
            status = child.wait() => status,
            _ = shared.kill.notified() => {
                let _ = child.start_kill();
                child.wait().await
            }
        };
        shared.pid.store(0, Ordering::SeqCst);
        tracing::warn!(target: "litegen::hooks", hook = %hook.name, status = ?status, "hook process exited; restarting");
        loop {
            tokio::time::sleep(backoff).await;
            match spawn(&hook, &shared).await {
                Ok((next, _)) => {
                    child = next;
                    backoff = RESTART_BACKOFF.0;
                    break;
                }
                Err(e) => {
                    tracing::warn!(target: "litegen::hooks", hook = %hook.name, error = %e, "hook restart failed");
                    backoff = (backoff * 2).min(RESTART_BACKOFF.1);
                }
            }
        }
    }
}

async fn write_lines(mut stdin: ChildStdin, mut rx: mpsc::UnboundedReceiver<String>) {
    while let Some(line) = rx.recv().await {
        if stdin.write_all(line.as_bytes()).await.is_err() || stdin.flush().await.is_err() {
            break;
        }
    }
}

/// Deliver answers to their calls; when the child's stdout ends, fail the
/// calls that generation still owed.
async fn read_answers(shared: Arc<Shared>, mut lines: Lines<BufReader<ChildStdout>>, generation: u64) {
    loop {
        let line = match lines.next_line().await {
            Ok(Some(line)) => line,
            Ok(None) => break,
            // Nothing more can be read from a child that may still be
            // running: killed, it is started again.
            Err(e) => {
                tracing::warn!(target: "litegen::hooks", hook = %shared.name, error = %e, "the hook's answers can no longer be read; restarting it");
                shared.kill.notify_waiters();
                break;
            }
        };
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str::<Answer>(&line) {
            Ok(answer) => {
                if let Some((_, tx)) = locked(&shared.conn).pending.remove(&answer.id) {
                    let _ = tx.send(Ok(answer));
                }
            }
            Err(e) => tracing::warn!(target: "litegen::hooks", hook = %shared.name, error = %e, "unreadable answer from hook"),
        }
    }
    let reason = format!("the hook process exited{}", shared.tail());
    let mut conn = locked(&shared.conn);
    if conn.generation == generation {
        conn.writer = None;
    }
    let owed: Vec<u64> = conn.pending.iter().filter(|(_, (g, _))| *g == generation).map(|(id, _)| *id).collect();
    for id in owed {
        if let Some((_, tx)) = conn.pending.remove(&id) {
            let _ = tx.send(Err(HookCallError::Crashed(reason.clone())));
        }
    }
}

/// Log what the hook prints, a line at a time, for as long as it runs. A
/// library or a subprocess may print anything, so bytes that aren't UTF-8
/// are replaced and a line is logged in pieces past [`MAX_LINE`]. Stopping
/// early would close the pipe, and the hook's next `print` would then fail.
async fn forward_stderr(shared: Arc<Shared>, stderr: ChildStderr) {
    let mut reader = BufReader::new(stderr);
    let mut bytes = Vec::new();
    loop {
        bytes.clear();
        match (&mut reader).take(MAX_LINE).read_until(b'\n', &mut bytes).await {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        let line = String::from_utf8_lossy(&bytes).trim_end_matches(['\r', '\n']).to_string();
        tracing::info!(target: "litegen::hooks", hook = %shared.name, "{line}");
        let mut tail = locked(&shared.stderr_tail);
        if tail.len() == STDERR_TAIL {
            tail.pop_front();
        }
        tail.push_back(line);
    }
}
