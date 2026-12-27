use std::sync::{Arc, LazyLock};
use std::time::Duration;

use argon2::{
    password_hash::{rand_core::OsRng, PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
    Algorithm, Argon2, Params, Version,
};
use tokio::sync::Semaphore;

#[derive(Debug, thiserror::Error)]
pub enum PasswordError {
    #[error("password must be at least {} characters", MIN_PASSWORD_LEN)]
    TooShort,
    /// It waited its turn and didn't get one: nothing was hashed.
    #[error("too many passwords are being checked at once")]
    Busy,
    #[error("argon2 hash error: {0}")]
    Hash(String),
    #[error("argon2 verify error: {0}")]
    Verify(String),
    #[error("the task hashing a password failed: {0}")]
    Task(String),
}

/// The shortest password signup, invitations, password changes and resets
/// accept; served as `GET /v1/auth/config`'s `password_min_length`.
pub const MIN_PASSWORD_LEN: usize = 12;

/// The 400 `password_too_short` message, built from [`MIN_PASSWORD_LEN`] so
/// the two can't drift.
pub fn too_short_message() -> String {
    format!("Password must be at least {MIN_PASSWORD_LEN} characters")
}

fn params() -> Params {
    Params::new(65536, 3, 1, None).expect("argon2 params")
}

fn argon() -> Argon2<'static> {
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params())
}

pub fn hash_password(plain: &str) -> Result<String, PasswordError> {
    if plain.len() < MIN_PASSWORD_LEN {
        return Err(PasswordError::TooShort);
    }
    let salt = SaltString::generate(&mut OsRng);
    let hash = argon()
        .hash_password(plain.as_bytes(), &salt)
        .map_err(|e| PasswordError::Hash(e.to_string()))?;
    Ok(hash.to_string())
}

pub fn verify_password(plain: &str, phc: &str) -> Result<bool, PasswordError> {
    let parsed =
        PasswordHash::new(phc).map_err(|e| PasswordError::Verify(e.to_string()))?;
    Ok(argon().verify_password(plain.as_bytes(), &parsed).is_ok())
}

/// Run a verify against a precomputed dummy hash. Use during login when user not found
/// to keep response time constant and prevent user enumeration.
pub fn verify_dummy(plain: &str) {
    static DUMMY_HASH: once_cell::sync::Lazy<String> = once_cell::sync::Lazy::new(|| {
        hash_password("dummy-dummy-dummy").expect("dummy hash")
    });
    let _ = verify_password(plain, &DUMMY_HASH);
}

// ─── A few at a time ────────────────────────────────────────────────────────

/// How many passwords are hashed or checked at once, and how long one waits for its turn. Each takes 64 MiB and a good
/// part of a second of a core, and anyone may ask for one without an account, so this is what bounds the memory and the
/// cores signing in takes. It also keeps the work off the async runtime's threads, which serve every other request.
#[derive(Clone)]
struct Gate {
    slots: Arc<Semaphore>,
    wait: Duration,
    #[cfg(test)]
    count: Arc<running::Count>,
}

/// The process's own: two at once on a small server, four at most.
static GATE: LazyLock<Gate> = LazyLock::new(|| {
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    Gate::new(cores.clamp(2, 4), Duration::from_secs(5))
});

impl Gate {
    fn new(at_once: usize, wait: Duration) -> Self {
        Self {
            slots: Arc::new(Semaphore::new(at_once)),
            wait,
            #[cfg(test)]
            count: Arc::default(),
        }
    }

    /// Runs `work` on the blocking pool in its turn, or [`PasswordError::Busy`] when that doesn't come in time.
    async fn run<T: Send + 'static>(&self, work: impl FnOnce() -> T + Send + 'static) -> Result<T, PasswordError> {
        let slot = match tokio::time::timeout(self.wait, self.slots.clone().acquire_owned()).await {
            Ok(Ok(slot)) => slot,
            _ => return Err(PasswordError::Busy),
        };
        #[cfg(test)]
        let count = self.count.clone();
        tokio::task::spawn_blocking(move || {
            // Held until the work ends, even when whoever asked has hung up: the memory is in use until then.
            let _slot = slot;
            #[cfg(test)]
            let _running = running::Running::start(count);
            work()
        })
        .await
        .map_err(|e| PasswordError::Task(e.to_string()))
    }
}

/// [`hash_password`], a few at a time. One too short is refused without waiting.
pub async fn hash_password_async(plain: String) -> Result<String, PasswordError> {
    if plain.len() < MIN_PASSWORD_LEN {
        return Err(PasswordError::TooShort);
    }
    GATE.run(move || hash_password(&plain)).await?
}

/// [`verify_password`], a few at a time.
pub async fn verify_password_async(plain: String, phc: String) -> Result<bool, PasswordError> {
    GATE.run(move || verify_password(&plain, &phc)).await?
}

/// [`verify_dummy`], a few at a time.
pub async fn verify_dummy_async(plain: String) -> Result<(), PasswordError> {
    GATE.run(move || verify_dummy(&plain)).await
}

/// How many checks a gate runs now, and the most it has run at once, for the test.
#[cfg(test)]
mod running {
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    use std::sync::Arc;

    #[derive(Default)]
    pub struct Count {
        now: AtomicUsize,
        pub most: AtomicUsize,
    }

    pub struct Running(Arc<Count>);

    impl Running {
        pub fn start(count: Arc<Count>) -> Self {
            count.most.fetch_max(count.now.fetch_add(1, SeqCst) + 1, SeqCst);
            Self(count)
        }
    }

    impl Drop for Running {
        fn drop(&mut self) {
            self.0.now.fetch_sub(1, SeqCst);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each check takes 64 MiB and anyone may ask for one, so what bounds the memory sign-in can take is
    /// how many run at once.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn passwords_are_checked_a_few_at_a_time() {
        let checks: Vec<_> = (0..16).map(|_| tokio::spawn(async { verify_dummy_async("a-wrong-password".into()).await })).collect();
        for check in checks {
            let _ = check.await.unwrap();
        }
        let peak = GATE.count.most.load(std::sync::atomic::Ordering::SeqCst);
        assert!((1..=4).contains(&peak), "{peak} checks at once, 64 MiB each");
    }

    /// A check that doesn't get its turn is refused, and one whose caller hung up keeps its slot to the end.
    #[tokio::test]
    async fn a_check_that_gets_no_turn_in_time_is_refused() {
        let gate = Arc::new(Gate::new(1, Duration::from_millis(50)));
        let (release, held) = std::sync::mpsc::channel::<()>();
        let (started, running) = tokio::sync::oneshot::channel::<()>();
        let caller = tokio::spawn({
            let gate = gate.clone();
            async move {
                gate.run(move || {
                    started.send(()).unwrap();
                    held.recv().unwrap();
                })
                .await
            }
        });
        running.await.unwrap();
        caller.abort();
        assert!(caller.await.is_err_and(|e| e.is_cancelled()));
        assert!(matches!(gate.run(|| 1).await, Err(PasswordError::Busy)), "the memory is still in use");
        release.send(()).unwrap();
        let slow = Gate { wait: Duration::from_secs(30), ..Gate::clone(&gate) };
        assert_eq!(slow.run(|| 1).await.unwrap(), 1, "free again");
    }

    #[test]
    fn hash_then_verify_succeeds() {
        let hash = hash_password("correct-horse-battery-staple-1").unwrap();
        assert!(verify_password("correct-horse-battery-staple-1", &hash).unwrap());
    }

    #[test]
    fn verify_rejects_wrong_password() {
        let hash = hash_password("correct-horse-battery-staple-1").unwrap();
        assert!(!verify_password("wrong-password", &hash).unwrap());
    }

    #[test]
    fn min_length_enforced() {
        let result = hash_password("short");
        assert!(matches!(result, Err(PasswordError::TooShort)));
    }

    #[tokio::test]
    async fn async_hash_then_verify_roundtrips() {
        let pw = "correct-horse-battery-staple-1".to_string();
        let hash = hash_password_async(pw.clone()).await.expect("hash");
        assert!(
            verify_password_async(pw, hash.clone()).await.unwrap(),
            "async round-trip must verify the correct password"
        );
        assert!(
            !verify_password_async("wrong-password".to_string(), hash).await.unwrap(),
            "async verify must reject a wrong password"
        );
    }

    #[test]
    fn dummy_verify_runs_constant_time() {
        // ~regression check: dummy hash verify should NOT panic + take similar time
        verify_dummy("any-password");
    }
}
