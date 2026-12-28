pub mod blocking;
pub mod content;
pub mod heavy;
pub mod http_clients;
pub mod machine;
pub mod room;
pub mod shares;
pub mod ssrf;
pub mod words;

/// `text` as a header's value. What people write there, a title or a name, may
/// hold letters beyond ASCII. HTTP carries them as they are, and
/// `HeaderValue::from_str` refuses them.
pub(crate) fn header_value(text: &str) -> Result<reqwest::header::HeaderValue, reqwest::header::InvalidHeaderValue> {
    reqwest::header::HeaderValue::from_bytes(text.as_bytes())
}

/// The id that stands for `text`, the same in every process: the first half of its SHA-256. What counts requests goes by such ids,
/// in Redis too, where an older server counts beside this one, and so does the row of an alert that is told once. Under another
/// text it would be another id, and the count would begin anew.
pub(crate) fn uuid_of(text: &str) -> uuid::Uuid {
    use sha2::{Digest as _, Sha256};
    let mut id = [0; 16];
    id.copy_from_slice(&Sha256::digest(text)[..16]);
    uuid::Uuid::from_bytes(id)
}

/// `m`, locked, whether or not an earlier holder panicked: for a map or a
/// counter, each change to which leaves it whole.
pub(crate) fn locked<T>(m: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Test only: the process-wide tracing subscriber a test that reads its own
/// thread's log holds first (FU-SPANFLAKE).
#[cfg(test)]
pub(crate) mod test_logs;

/// Test only: folders that are gone when their test is over.
#[cfg(test)]
pub(crate) mod test_folders;

/// Test only: a stand-in vendor on loopback serving `app`, with its base URL
/// and the number of TCP connections it has accepted. Every fresh HTTP
/// client opens a connection of its own, so the count shows client reuse
/// (P8, code review 2026-11-11).
#[cfg(test)]
pub(crate) async fn counting_vendor(app: axum::Router) -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
    use axum::serve::ListenerExt;
    let accepted = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind a loopback port");
    let base = format!("http://{}", listener.local_addr().expect("its address"));
    let counter = accepted.clone();
    let listener = listener.tap_io(move |_| {
        counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    });
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (base, accepted)
}

/// Tell the log something, at a level that is only known by then.
macro_rules! say_at {
    ($level:expr, $($said:tt)*) => {
        match $level {
            tracing::Level::ERROR => tracing::error!($($said)*),
            tracing::Level::WARN => tracing::warn!($($said)*),
            _ => tracing::info!($($said)*),
        }
    };
}
pub(crate) use say_at;
