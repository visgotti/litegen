//! Tests only: a way to a Postgres on which every connection can be counted, cut, turned away, and lost without a word, and on
//! which an answer can go missing.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};

use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// The way to a Postgres.
pub(crate) struct Door {
    pub(crate) url: String,
    /// How often litegen has sent something: each time is a round trip.
    pub(crate) sent: Arc<AtomicUsize>,
    behind: Arc<Behind>,
}

/// What becomes of what passes.
#[derive(Default)]
struct Behind {
    open: Mutex<Vec<tokio::task::AbortHandle>>,
    /// How often all that were open have been lost: from then on they take what is sent, and nothing comes of it.
    losses: AtomicUsize,
    /// While it is, new ones are taken too, and nobody answers on them either.
    away: AtomicBool,
    /// While it is, new ones are taken and closed at once.
    shut: AtomicBool,
    /// Whoever says this shuts it.
    shuts_at: Mutex<Option<String>>,
    /// Whoever says this gets the answer to it, and none after.
    last_words: Mutex<Option<String>>,
    /// The answer that goes missing: where the first was said, what is sent next with the second in it still gets there.
    lost_answer: Mutex<Option<(String, String)>>,
}

fn says(sent: &[u8], text: &str) -> bool {
    memchr::memmem::find(sent, text.as_bytes()).is_some()
}

impl Behind {
    fn cut(&self) {
        self.open.lock().unwrap().drain(..).for_each(|through| through.abort());
    }

    fn is_shut(&self, shut: bool) {
        self.shut.store(shut, SeqCst);
        if shut {
            self.cut();
        }
    }
}

impl Door {
    pub(crate) async fn before(url: &str) -> Door {
        let mut url = reqwest::Url::parse(url).expect("LITEGEN_PG_TEST_URL is a URL");
        let server = format!("{}:{}", url.host_str().unwrap(), url.port().unwrap_or(5432));
        let door = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        url.set_host(Some("127.0.0.1")).unwrap();
        url.set_port(Some(door.local_addr().unwrap().port())).unwrap();
        let made = Door { url: url.to_string(), sent: Default::default(), behind: Default::default() };
        let (sent, behind) = (made.sent.clone(), made.behind.clone());
        tokio::spawn(async move {
            while let Ok((litegen, _)) = door.accept().await {
                if behind.shut.load(SeqCst) {
                    continue;
                }
                let through = tokio::spawn(pass(litegen, server.clone(), sent.clone(), behind.clone()));
                behind.open.lock().unwrap().push(through.abort_handle());
            }
        });
        made
    }

    /// End every connection, as a server does that is started anew.
    pub(crate) fn cut(&self) {
        self.behind.cut();
    }

    /// Lose every connection there is without a word, as a firewall does, or a host that dies. New ones are well.
    pub(crate) fn lose(&self) {
        self.behind.losses.fetch_add(1, SeqCst);
    }

    /// Nobody is there any more, or somebody again.
    pub(crate) fn is_away(&self, away: bool) {
        self.behind.away.store(away, SeqCst);
        self.lose();
    }

    /// End every connection, and take each new one only to close it: a balancer with nobody behind it. Or be as before.
    pub(crate) fn is_shut(&self, shut: bool) {
        self.behind.is_shut(shut);
    }

    /// Be so from when `text` is said, which nobody hears any more.
    pub(crate) fn shut_at(&self, text: &str) {
        *self.behind.shuts_at.lock().unwrap() = Some(text.to_string());
    }

    /// Lose the connection on which `text` is said, once that is answered.
    pub(crate) fn lose_whoever_says(&self, text: &str) {
        *self.behind.last_words.lock().unwrap() = Some(text.to_string());
    }

    /// Have the server do what is sent after `said` on a connection, the first of it that holds `then`, and end that connection
    /// before its answer comes. Once.
    pub(crate) fn lose_the_answer(&self, said: &str, then: &str) {
        *self.behind.lost_answer.lock().unwrap() = Some((said.to_string(), then.to_string()));
    }

    /// Whether the answer that was to go missing has.
    pub(crate) fn has_lost_it(&self) -> bool {
        self.behind.lost_answer.lock().unwrap().is_none()
    }
}

/// One connection of litegen's, for as long as either end keeps it.
async fn pass(litegen: tokio::net::TcpStream, server: String, sent: Arc<AtomicUsize>, behind: Arc<Behind>) {
    let (before, nobody) = (behind.losses.load(SeqCst), behind.away.load(SeqCst));
    // This one alone.
    let (silent, mute) = (AtomicBool::new(false), AtomicBool::new(false));
    let lost = || nobody || silent.load(SeqCst) || behind.away.load(SeqCst) || behind.losses.load(SeqCst) != before;
    let postgres = tokio::net::TcpStream::connect(server).await.unwrap();
    let ((mut from, mut back), (mut answers, mut to)) = (litegen.into_split(), postgres.into_split());
    let (mut some, mut others) = (vec![0; 1 << 16], vec![0; 1 << 16]);
    let asking = async {
        let (mut said, mut was_said) = (false, false);
        while let Ok(n @ 1..) = from.read(&mut some).await {
            sent.fetch_add(1, SeqCst);
            if was_said {
                silent.store(true, SeqCst);
            }
            if lost() {
                continue;
            }
            if behind.shuts_at.lock().unwrap().take_if(|text| says(&some[..n], text)).is_some() {
                return behind.is_shut(true);
            }
            let last = said && {
                let mut one = behind.lost_answer.lock().unwrap();
                let it_is = one.as_ref().is_some_and(|(_, then)| says(&some[..n], then));
                if it_is {
                    *one = None;
                }
                it_is
            };
            mute.store(last, SeqCst);
            to.write_all(&some[..n]).await.unwrap();
            if last {
                // Until the server has surely done it.
                tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                return;
            }
            said |= behind.lost_answer.lock().unwrap().as_ref().is_some_and(|(first, _)| says(&some[..n], first));
            was_said |= behind.last_words.lock().unwrap().as_ref().is_some_and(|text| says(&some[..n], text));
        }
    };
    let answering = async {
        while let Ok(n @ 1..) = answers.read(&mut others).await {
            if !lost() && !mute.load(SeqCst) && back.write_all(&others[..n]).await.is_err() {
                break;
            }
        }
    };
    tokio::select! {
        _ = asking => {}
        _ = answering => {}
    }
}
