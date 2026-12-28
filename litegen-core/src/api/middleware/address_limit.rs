//! What one address may ask for in a minute, on the endpoints anyone may call without credentials: the routes that take
//! a password, or a link instead of one ([`limit_sign_in`]), and the two MCP OAuth endpoints that store or fetch
//! something (`mcp::oauth::limit`). Each address may make its minute's requests at once, and gets them back over a
//! minute.
//!
//! With Redis the allowance is shared: every replica draws from the same bucket per address. Without it, or while Redis
//! cannot be reached, each replica counts for itself; with fail-closed on, a request that cannot be counted against
//! Redis is refused with 503 instead.
//!
//! A request comes from its connection's peer, unless the peer is a proxy on this machine or a private network
//! (loopback, RFC 1918, unique or link local): then from the last address in `X-Forwarded-For`, the one that proxy saw.
//! An IPv6 address counts by its /64, which one subscriber usually holds whole.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::{ConnectInfo, FromRequestParts, Request, State};
use axum::http::{request::Parts, Extensions, HeaderMap, StatusCode};
use axum::middleware::Next;
use axum::response::Response;

use super::rate_limit::{retry_after_secs, unverifiable_response, LimitRefusal};
use super::AppState;
use crate::api::errors::retry_later;
use crate::shared::{rate_limit as shared_bucket, SharedError, SharedRedis, Throttle};

// ─── Who is asking ───────────────────────────────────────────────────────────

/// The most of a `User-Agent` that is kept.
const USER_AGENT_MAX_CHARS: usize = 512;

/// Where a request comes from, for what goes by it: these limits, the count of wrong passwords (`auth::lockout`) and a
/// person's list of sessions.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Visitor {
    /// `None` with no connection (an in-process call).
    pub ip: Option<IpAddr>,
    pub user_agent: Option<String>,
    /// The page that sent it came over plain HTTP from the browser's own computer: `http://localhost:4000`. For the
    /// cookies of a sign-in (`cookies_are_secure`). Only a browser is to be believed in this, and it says it of itself.
    pub on_their_own_computer: bool,
}

impl Visitor {
    pub fn of(extensions: &Extensions, headers: &HeaderMap) -> Self {
        let peer = extensions.get::<ConnectInfo<SocketAddr>>().map(|ConnectInfo(peer)| *peer);
        let forwarded: Vec<&str> = headers.get_all("x-forwarded-for").iter().filter_map(|v| v.to_str().ok()).collect();
        let forwarded = (!forwarded.is_empty()).then(|| forwarded.join(","));
        let user_agent = headers.get("user-agent").and_then(|v| v.to_str().ok()).map(|v| v.chars().take(USER_AGENT_MAX_CHARS).collect());
        // A browser names the page with everything but a plain `GET`, which has the page's address as its `Referer`.
        let page = headers.get("origin").or_else(|| headers.get("referer")).and_then(|v| v.to_str().ok());
        Self { ip: client_ip(peer, forwarded.as_deref()), user_agent, on_their_own_computer: page.is_some_and(crate::config::is_plain_and_local) }
    }

    /// The address its requests count against: an IPv6 one by its /64.
    pub fn counted_as(&self) -> Option<IpAddr> {
        self.ip.map(|ip| match ip {
            IpAddr::V6(v6) => IpAddr::V6(Ipv6Addr::from(u128::from(v6) & !((1u128 << 64) - 1))),
            v4 => v4,
        })
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Visitor {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        Ok(Self::of(&parts.extensions, &parts.headers))
    }
}

/// The address a request comes from, by its connection's `peer` and its `X-Forwarded-For`.
fn client_ip(peer: Option<SocketAddr>, forwarded_for: Option<&str>) -> Option<IpAddr> {
    let peer = canonical(peer?.ip());
    Some(match forwarded_for {
        Some(header) if is_local(peer) => header.rsplit(',').next().and_then(|last| parse_forwarded(last.trim())).map(canonical).unwrap_or(peer),
        _ => peer,
    })
}

/// An `X-Forwarded-For` entry: an address, perhaps with a port.
fn parse_forwarded(entry: &str) -> Option<IpAddr> {
    entry.parse::<IpAddr>().ok().or_else(|| entry.parse::<SocketAddr>().ok().map(|s| s.ip()))
}

/// IPv4-mapped IPv6 as the IPv4 address it is.
fn canonical(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(IpAddr::V6(v6)),
        v4 => v4,
    }
}

/// Whether `ip` is on this machine or a private network: a proxy LiteGen sits behind.
fn is_local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local(),
        IpAddr::V6(v6) => v6.is_loopback() || (v6.segments()[0] & 0xfe00) == 0xfc00 || (v6.segments()[0] & 0xffc0) == 0xfe80,
    }
}

// ─── The limiter ─────────────────────────────────────────────────────────────

/// When this many addresses are tracked, those whose allowance is whole again are forgotten.
const MAX_TRACKED: usize = 10_000;

struct Bucket {
    left: f64,
    at: Instant,
}

/// What each address has left of its allowance.
///
/// With Redis (`shared`) the allowances live there and every replica draws from the same ones. Without it, or while
/// Redis cannot be reached and fail-closed is off, they are this process's own, in a map here. The map is never cleared
/// when Redis answers again: a Redis that flaps must not hand every address a full allowance at each failure.
pub struct AddressLimiter {
    /// Names this limiter's buckets in Redis, apart from another's for the same address.
    scope: &'static str,
    local: Mutex<HashMap<IpAddr, Bucket>>,
    shared: Option<Arc<SharedRedis>>,
    /// Lets the log say that Redis is out once a minute, not once a request.
    outage_warning: Throttle,
}

impl AddressLimiter {
    /// Allowances of this process's own, or shared through `shared`, falling back to this process's own while Redis
    /// cannot be reached (or refusing, if `shared.fail_closed()`).
    pub fn new(scope: &'static str, shared: Option<Arc<SharedRedis>>) -> Self {
        Self { scope, local: Mutex::default(), shared, outage_warning: Throttle::default() }
    }

    /// Spend one of `address`'s `per_minute` requests, or say why not: [`LimitRefusal::Exceeded`] with the seconds until
    /// one is back, or [`LimitRefusal::Unverifiable`] when Redis is out and fail-closed is on. `address` is already the
    /// one a request counts against ([`Visitor::counted_as`]). `now` serves this process's own map only.
    pub async fn try_take(&self, address: IpAddr, per_minute: u32, now: Instant) -> Result<(), LimitRefusal> {
        if let Some(shared) = &self.shared {
            // Every replica names the address's bucket alike, so they share it.
            match shared_bucket::take(shared, &format!("{}:{address}", self.scope), per_minute).await {
                Ok((true, _)) => return Ok(()),
                Ok((false, tokens)) => return Err(LimitRefusal::Exceeded { retry_after_secs: retry_after_secs(tokens, per_minute) }),
                Err(e) if shared.fail_closed() => {
                    self.warn_outage(&e, "sign-in requests are refused with 503 until it works again");
                    return Err(LimitRefusal::Unverifiable);
                }
                Err(e) => self.warn_outage(&e, "limits are per replica until it works again"),
            }
        }
        self.take_local(address, per_minute, now)
    }

    /// Spend one of `address`'s requests from this process's own map.
    fn take_local(&self, address: IpAddr, per_minute: u32, now: Instant) -> Result<(), LimitRefusal> {
        let whole = f64::from(per_minute);
        let per_second = whole / 60.0;
        let mut buckets = self.local.lock().unwrap_or_else(|e| e.into_inner());
        if buckets.len() >= MAX_TRACKED {
            buckets.retain(|_, b| now.saturating_duration_since(b.at) < Duration::from_secs(60));
        }
        let bucket = buckets.entry(address).or_insert(Bucket { left: whole, at: now });
        bucket.left = (bucket.left + now.saturating_duration_since(bucket.at).as_secs_f64() * per_second).min(whole);
        bucket.at = bucket.at.max(now);
        if bucket.left >= 1.0 {
            bucket.left -= 1.0;
            Ok(())
        } else {
            // Here `left < 1`, so the wait is `ceil((1 - left) / refill_rate)`: positive, and a whole number of seconds,
            // so at least 1. That is why there is no `.max(1)`: it goes out as `Retry-After`, and a 0 there would ask
            // the client to retry at once. The shared path refuses only with `tokens < 1` as well.
            Err(LimitRefusal::Exceeded { retry_after_secs: retry_after_secs(bucket.left, per_minute) })
        }
    }

    /// Say that Redis sign-in limiting failed, at most once a minute. The cause may be an unreachable Redis or an error
    /// reply from one that answers. `consequence` is what the operator should expect meanwhile. `error` is Redis's or
    /// the network's own text, never the URL.
    fn warn_outage(&self, error: &SharedError, consequence: &str) {
        if self.outage_warning.due(Instant::now()) {
            tracing::warn!(%error, "Redis sign-in limiting failed; {consequence}");
        }
    }

    /// How many addresses this process's own map tracks.
    #[cfg(test)]
    fn tracked_addresses(&self) -> usize {
        self.local.lock().unwrap_or_else(|e| e.into_inner()).len()
    }
}

// ─── The password routes ─────────────────────────────────────────────────────

/// The most any of these routes' bodies may hold: an email and a password, or a link's token and a password.
pub const SIGN_IN_MAX_BYTES: usize = 16 * 1024;

/// What [`limit_sign_in`] shares: `auth.rate_limit_per_minute` requests an address, over all of its routes together.
pub struct SignInLimit {
    limiter: AddressLimiter,
    per_minute: u32,
}

impl SignInLimit {
    pub fn of(state: &AppState) -> Arc<Self> {
        Arc::new(Self { limiter: AddressLimiter::new("password", state.router.shared().cloned()), per_minute: state.router.config.auth.rate_limit_per_minute })
    }
}

/// Refuse a request from an address that spent its allowance: 429 `rate_limited` with `Retry-After`. Layered on the
/// routes that check or set a password for someone not signed in (login, signup, accepting an invitation, a reset's
/// request and its confirmation), since checking one costs much more than sending one.
pub async fn limit_sign_in(State(limit): State<Arc<SignInLimit>>, request: Request, next: Next) -> Response {
    let address = Visitor::of(request.extensions(), request.headers()).counted_as();
    let Some(address) = address.filter(|_| limit.per_minute > 0) else { return next.run(request).await };
    match limit.limiter.try_take(address, limit.per_minute, Instant::now()).await {
        Ok(()) => next.run(request).await,
        Err(LimitRefusal::Unverifiable) => unverifiable_response(),
        Err(LimitRefusal::Exceeded { retry_after_secs: wait }) => {
            // Not the path: an invitation's holds its token.
            tracing::info!(%address, "a sign-in request over the per-address limit");
            let message = format!("Too many sign-in requests from your network. Try again in {wait} seconds.");
            retry_later(StatusCode::TOO_MANY_REQUESTS, "rate_limited", &message, wait)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shared::testing::{dead_redis, two_shared};

    #[test]
    fn the_address_a_request_counts_against() {
        let peer = |ip: &str| Some(SocketAddr::new(ip.parse().unwrap(), 4000));
        let ip = |s: &str| s.parse::<IpAddr>().ok();
        let counted = |peer: Option<SocketAddr>, forwarded: Option<&str>| Visitor { ip: client_ip(peer, forwarded), ..Default::default() }.counted_as();
        // A visitor counts as itself, whatever its X-Forwarded-For says.
        assert_eq!(counted(peer("203.0.113.5"), Some("198.51.100.7")), ip("203.0.113.5"));
        // Behind a proxy on this machine or a private network: the address the
        // proxy saw, which it put last.
        for proxy in ["127.0.0.1", "10.1.2.3", "172.18.0.4", "192.168.1.10", "::1", "fd00::5", "::ffff:172.18.0.4"] {
            assert_eq!(counted(peer(proxy), Some("198.51.100.1, 203.0.113.5")), ip("203.0.113.5"), "{proxy}");
            assert_eq!(counted(peer(proxy), Some("203.0.113.5:4711")), ip("203.0.113.5"), "{proxy}: with a port");
            assert!(counted(peer(proxy), None).is_some(), "{proxy}: no header, the proxy itself");
            assert_eq!(counted(peer(proxy), Some("unknown")), counted(peer(proxy), None), "{proxy}: nothing usable");
        }
        // IPv6 counts by /64, which one subscriber holds whole; IPv4-mapped as IPv4.
        assert_eq!(counted(peer("2001:db8:1:2:aaaa::1"), None), ip("2001:db8:1:2::"));
        assert_eq!(counted(peer("2001:db8:1:2:bbbb::9"), None), ip("2001:db8:1:2::"));
        assert_eq!(counted(peer("::ffff:203.0.113.5"), None), ip("203.0.113.5"));
        assert_eq!(counted(None, Some("203.0.113.5")), None, "no connection, nothing to count");
        assert_eq!(client_ip(peer("2001:db8:1:2:aaaa::1"), None), ip("2001:db8:1:2:aaaa::1"), "a session shows the whole address");
    }

    #[test]
    fn a_user_agent_is_kept_up_to_a_length() {
        let mut headers = HeaderMap::new();
        assert_eq!(Visitor::of(&Extensions::new(), &headers), Visitor::default());
        headers.insert("user-agent", "x".repeat(5000).parse().unwrap());
        assert_eq!(Visitor::of(&Extensions::new(), &headers).user_agent.unwrap().len(), USER_AGENT_MAX_CHARS);
    }

    #[tokio::test]
    async fn an_address_gets_its_allowance_back_over_a_minute() {
        let limiter = AddressLimiter::new("test", None);
        let (a, b) = ("203.0.113.5".parse().unwrap(), "203.0.113.6".parse().unwrap());
        let start = Instant::now();
        assert!(limiter.try_take(a, 2, start).await.is_ok());
        assert!(limiter.try_take(a, 2, start).await.is_ok());
        let Err(LimitRefusal::Exceeded { retry_after_secs: wait }) = limiter.try_take(a, 2, start).await else {
            panic!("a third request in the same instant is refused");
        };
        assert!((1..=30).contains(&wait), "two a minute: one back within 30 s, said {wait}");
        assert!(limiter.try_take(b, 2, start).await.is_ok(), "each address has its own");
        assert!(limiter.try_take(a, 2, start + Duration::from_secs(30)).await.is_ok(), "one back after half a minute");
        assert!(limiter.try_take(a, 2, start + Duration::from_secs(30)).await.is_err());
    }

    // The ones on `two_shared` need `LITEGEN_REDIS_TEST_URL` and skip themselves without it; the ones on `dead_redis`
    // need no container.

    #[tokio::test]
    async fn two_limiters_share_an_address() {
        let Some((sa, sb)) = two_shared().await else { return };
        let (a, b, other_scope) =
            (AddressLimiter::new("test", Some(sa)), AddressLimiter::new("test", Some(sb.clone())), AddressLimiter::new("another", Some(sb)));
        let ip: IpAddr = "203.0.113.9".parse().unwrap();
        assert!(a.try_take(ip, 2, Instant::now()).await.is_ok());
        assert!(b.try_take(ip, 2, Instant::now()).await.is_ok());
        let Err(LimitRefusal::Exceeded { retry_after_secs: wait }) = a.try_take(ip, 2, Instant::now()).await else {
            panic!("the two replicas spent the address's two requests between them");
        };
        assert!((1..=30).contains(&wait), "two a minute: one back within 30 s, said {wait}");
        assert!(matches!(b.try_take(ip, 2, Instant::now()).await, Err(LimitRefusal::Exceeded { .. })), "from either replica");
        assert_eq!(a.tracked_addresses() + b.tracked_addresses(), 0, "Redis counted them, not the local maps");
        let other: IpAddr = "203.0.113.10".parse().unwrap();
        assert!(a.try_take(other, 2, Instant::now()).await.is_ok(), "each address has its own bucket");
        assert!(other_scope.try_take(ip, 2, Instant::now()).await.is_ok(), "and each limiter its own for an address");
    }

    #[tokio::test]
    async fn a_dead_redis_falls_back_to_this_replicas_count() {
        let l = AddressLimiter::new("test", Some(dead_redis(false).await));
        let ip: IpAddr = "203.0.113.10".parse().unwrap();
        assert!(l.try_take(ip, 1, Instant::now()).await.is_ok());
        assert!(matches!(l.try_take(ip, 1, Instant::now()).await, Err(LimitRefusal::Exceeded { .. })));
        assert_eq!(l.tracked_addresses(), 1, "this replica's own map counted it");
    }

    #[tokio::test]
    async fn a_dead_redis_under_fail_closed_refuses_and_counts_nothing_here() {
        let l = AddressLimiter::new("test", Some(dead_redis(true).await));
        let ip: IpAddr = "203.0.113.11".parse().unwrap();
        for _ in 0..3 {
            assert_eq!(l.try_take(ip, 1, Instant::now()).await, Err(LimitRefusal::Unverifiable));
        }
        assert_eq!(l.tracked_addresses(), 0, "nothing was spent from this replica's own map");
    }
}
