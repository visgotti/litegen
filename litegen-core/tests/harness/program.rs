//! The real binary, started in a folder of its own with only the environment a
//! test gives it, and its log.

// Every test binary includes this module and uses part of it.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus};
use std::time::{Duration, Instant};

pub const MASTER: &str = "e2e-master";

pub fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

/// A port that was free when asked and that no other server in this test
/// binary was given, so two servers starting at once never share one.
pub fn free_port() -> u16 {
    static GIVEN: std::sync::Mutex<Vec<u16>> = std::sync::Mutex::new(Vec::new());
    loop {
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let mut given = GIVEN.lock().unwrap();
        if !given.contains(&port) {
            given.push(port);
            return port;
        }
    }
}

/// A directory holding `files`, each a relative path and its text.
pub fn site(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (name, text) in files {
        let path = dir.path().join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    dir
}

/// litegen in `dir`, with only the environment a test gives it.
pub fn command(dir: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_litegen"));
    cmd.current_dir(dir)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", dir)
        // What it leaves there when it is killed goes with the folder.
        .env("TMPDIR", dir)
        .env("LITEGEN_MODELS_DIR", repo().join("models"))
        .env("LITEGEN__DATABASE_URL", "sqlite://:memory:")
        .env("RUST_LOG", "warn");
    cmd
}

/// `command` on 127.0.0.1:`port`, with the master key.
pub fn served(dir: &Path, port: u16) -> Command {
    let mut cmd = command(dir);
    cmd.env("LITEGEN__SERVER__HOST", "127.0.0.1").env("LITEGEN__SERVER__PORT", port.to_string()).env("LITEGEN__MASTER_KEY", MASTER);
    cmd
}

/// `command` with only the port set: the host and the key come from wherever
/// the test puts them.
pub fn on_port(dir: &Path, port: u16) -> Command {
    let mut cmd = command(dir);
    cmd.env("LITEGEN__SERVER__PORT", port.to_string());
    cmd
}

pub fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

/// A litegen that came up; killed on drop.
pub struct Server {
    pub child: Child,
    pub base: String,
    log: PathBuf,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Server {
    pub fn log(&self) -> String {
        read(&self.log)
    }

    /// Tell it to stop, as Docker and Kubernetes do.
    pub fn terminate(&self) {
        let sent = Command::new("kill").args(["-TERM", &self.child.id().to_string()]).status().expect("run kill");
        assert!(sent.success(), "kill -TERM");
    }

    /// Its status once it has exited, within `limit`.
    pub async fn exited(&mut self, limit: Duration) -> ExitStatus {
        let deadline = Instant::now() + limit;
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status;
            }
            assert!(Instant::now() < deadline, "still running after {limit:?}:\n{}", self.log());
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}

pub enum Started {
    Up(Server),
    /// It exited: its status and everything it wrote.
    Exited(ExitStatus, String),
}

impl Started {
    pub fn up(self, what: &str) -> Server {
        match self {
            Started::Up(server) => server,
            Started::Exited(status, out) => panic!("{what}: litegen must start, but it exited ({status}):\n{out}"),
        }
    }

    pub fn exited(self, what: &str) -> (ExitStatus, String) {
        match self {
            Started::Exited(status, out) => (status, out),
            Started::Up(server) => panic!("{what}: litegen must refuse to start, but it came up:\n{}", server.log()),
        }
    }
}

/// Run `make(port)`, logging to `dir/litegen.log`, until it serves
/// /health/live or exits (60 s at most). A port free when free_port() named it
/// can be taken before litegen binds it; litegen then exits on "Address
/// already in use", and `make` is called again with another port, as
/// hooks_e2e's `start_on` does.
pub async fn start(dir: &Path, mut make: impl FnMut(u16) -> Command) -> Started {
    let client = reqwest::Client::builder().timeout(Duration::from_secs(1)).build().unwrap();
    let log_path = dir.join("litegen.log");
    for _ in 0..5 {
        let port = free_port();
        let log = std::fs::File::create(&log_path).unwrap();
        let mut cmd = make(port);
        let mut child = cmd.stdout(log.try_clone().unwrap()).stderr(log).spawn().unwrap();
        let base = format!("http://127.0.0.1:{port}");
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            if let Ok(Some(status)) = child.try_wait() {
                let out = read(&log_path);
                if out.contains("Address already in use") {
                    break;
                }
                return Started::Exited(status, out);
            }
            if client.get(format!("{base}/health/live")).send().await.is_ok_and(|r| r.status().is_success()) {
                return Started::Up(Server { child, base, log: log_path });
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!("litegen neither came up nor exited within 60 s:\n{}", read(&log_path));
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
    panic!("litegen found no port it could bind in 5 tries:\n{}", read(&log_path));
}
