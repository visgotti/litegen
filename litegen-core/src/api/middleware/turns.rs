//! Lists are made a few at a time.
//!
//! While a list is made, its rows and what is written of them lie in memory,
//! and nothing else counts that: it runs no generation, brings no body, and is
//! an answer that waits for its reader (`api::unread`) only once it is there.
//! So [`AT_ONCE`] are made at a time, whoever asks. One more waits its turn, for
//! as long as it would for a connection to the database, and is told after that
//! that litegen has as much in hand as it takes. On a gateway that many
//! organizations share, [`OF_ONE`] of one's lists are made at a time: whoever
//! asks for hundreds waits for themselves, and keeps nobody else waiting.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};
use std::time::Instant;

use axum::extract::{Request, State};
use axum::http::Method;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use super::body::BodyError;
use super::{AppState, KeyContext};
use crate::api::unread::Whose;
use crate::config::Mode;
use crate::shared::Throttle;
use crate::util::locked;

/// Making one is work for the processor and the database, so more at once make
/// none of them quicker.
const AT_ONCE: usize = 4;

/// Half of them, so that no organization has every turn.
const OF_ONE: usize = 2;

/// The routes that make a list in memory: of rows, or of the catalog. None of
/// them waits for a vendor or sends a file. They wait for the database, and those
/// that hand out links to files two seconds at the most for the buckets that sign
/// them (`access::present`). What is short however long it takes to make isn't
/// here, such as the statistics: it would only keep the others waiting. Any other
/// list of the API that is missing fails a test below.
///
/// The log's artifact and one webhook delivery are no lists. The one has a whole
/// picture in it and the other all that was sent, and nothing else counts how many
/// of them are in memory; nobody polls for one.
pub(crate) const LISTS: [&str; 21] = [
    "/v1/account/sessions",
    "/v1/admin/models",
    "/v1/admin/orgs/limits",
    "/v1/audit",
    "/v1/end-users",
    "/v1/generations",
    "/v1/keys",
    "/v1/keys/{id}/webhook-deliveries",
    "/v1/keys/{id}/webhook-deliveries/{attempt_id}",
    "/v1/limits",
    "/v1/logs",
    "/v1/logs/{id}/artifact",
    "/v1/models",
    "/v1/oauth/grants",
    "/v1/oauth/requests/{id}",
    "/v1/orgs",
    "/v1/orgs/{id}/apps",
    "/v1/orgs/{id}/invitations",
    "/v1/orgs/{id}/members",
    "/v1/spend/logs",
    "/v1/users",
];

/// What somebody may do in each of their organizations, up to a thousand. It is
/// short, and every page of a dashboard asks for it, so it isn't among the lists;
/// but anybody may ask as often as they like.
const ABOUT_ONESELF: &str = "/v1/auth/me";

/// How many of those answers one person has made at a time.
const OF_A_PERSON: usize = 2;

/// Turns that each of many has for themselves.
struct Each<K> {
    /// How many at a time.
    has: usize,
    /// Those of everybody who has one, or waits for one.
    of: Mutex<HashMap<K, Weak<Semaphore>>>,
}

impl<K: Eq + std::hash::Hash> Each<K> {
    fn new(has: usize) -> Self {
        Self { has, of: Mutex::default() }
    }

    fn own(&self, whose: K) -> Arc<Semaphore> {
        let mut of = locked(&self.of);
        if let Some(own) = of.get(&whose).and_then(Weak::upgrade) {
            return own;
        }
        of.retain(|_, own| own.strong_count() > 0);
        let own = Arc::new(Semaphore::new(self.has));
        of.insert(whose, Arc::downgrade(&own));
        own
    }
}

/// The turns there are.
pub struct ListTurns {
    all: Arc<Semaphore>,
    /// Those of each organization that has a list made or asked for.
    of: Each<Whose>,
    /// Those of each person, by their account's id, for [`ABOUT_ONESELF`].
    people: Each<String>,
    /// Lets the log say that somebody got none.
    said: Throttle,
}

impl Default for ListTurns {
    fn default() -> Self {
        Self { all: Arc::new(Semaphore::new(AT_ONCE)), of: Each::new(OF_ONE), people: Each::new(OF_A_PERSON), said: Throttle::new() }
    }
}

/// A turn, for as long as its list is made.
pub(crate) struct Turn {
    _own: Option<OwnedSemaphorePermit>,
    _of_all: OwnedSemaphorePermit,
}

impl ListTurns {
    /// The next turn of a person who asks about themselves, or none in time.
    /// Nobody else waits for them.
    async fn about(&self, person: String) -> Option<OwnedSemaphorePermit> {
        tokio::time::timeout(crate::db::WAIT_FOR_A_CONNECTION, self.people.own(person).acquire_owned()).await.ok()?.ok()
    }

    /// The next turn for a list, or none in time. `whose` it is counts against
    /// what one organization may have.
    pub(crate) async fn turn(&self, whose: Option<Whose>) -> Option<Turn> {
        let own = whose.map(|whose| self.of.own(whose));
        let turn = async {
            let _own = match own {
                Some(own) => Some(own.acquire_owned().await.ok()?),
                None => None,
            };
            let _of_all = self.all.clone().acquire_owned().await.ok()?;
            Some(Turn { _own, _of_all })
        };
        let turn = tokio::time::timeout(crate::db::WAIT_FOR_A_CONNECTION, turn).await.ok().flatten();
        if turn.is_none() && self.said.due(Instant::now()) {
            tracing::warn!("a list had no turn in time, with {AT_ONCE} being made at once: answering 503 server_at_capacity (docs/RUNBOOK.md)");
        }
        turn
    }
}

/// The next turn for a list that `ctx` asks for, or none in time.
pub(crate) async fn for_a_list(state: &AppState, ctx: Option<&KeyContext>) -> Option<Turn> {
    // On a deployment of one organization there is nobody to keep some for.
    let whose = (state.mode == Mode::Hosted).then(|| ctx.map(Whose::of).unwrap_or_default());
    state.in_flight.lists().turn(whose).await
}

/// Carried by a request that is made in a turn already (an extension, which
/// nobody can send): MCP takes one for each list it asks the API for, since
/// what it makes of the answer takes more memory than the list did.
#[derive(Clone, Copy)]
pub(crate) struct InTurn;

/// Around the authenticated routes, inside authentication: a request for one
/// of [`LISTS`] waits for a turn, and has it until its answer is made. So does
/// one for [`ABOUT_ONESELF`], for a turn of its person's own.
pub(crate) async fn one_of_a_few(State(state): State<Arc<AppState>>, req: Request, next: Next) -> Response {
    let (reads, route) = (matches!(*req.method(), Method::GET | Method::HEAD), crate::api::requests::route_of(&req));
    if reads && route == ABOUT_ONESELF {
        let person = req.extensions().get().and_then(|ctx: &KeyContext| Some(ctx.user.as_ref()?.user_id.clone()));
        // An API key is told at once that this isn't for it.
        let Some(person) = person else { return next.run(req).await };
        return match state.in_flight.lists().about(person).await {
            Some(_turn) => next.run(req).await,
            None => BodyError::Busy.into_response(),
        };
    }
    if !reads || !LISTS.contains(&route) || req.extensions().get::<InTurn>().is_some() {
        return next.run(req).await;
    }
    match for_a_list(&state, req.extensions().get()).await {
        Some(_turn) => next.run(req).await,
        None => BodyError::Busy.into_response(),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::time::Duration;

    /// Every list that the API document has, but for those that are short: one
    /// generation's files (an image's are in its own answer too), the few
    /// limits that hold the caller, the providers, and a report's groups, of
    /// which there are a thousand at the most.
    #[test]
    fn every_list_of_the_api_takes_a_turn() {
        use utoipa::OpenApi as _;
        const SHORT: [&str; 7] = [
            "/v1/admin/providers",
            "/v1/generations/{id}/assets",
            "/v1/images/{id}",
            "/v1/limits/me",
            "/v1/orgs/{org_id}/provider-credentials",
            "/v1/providers",
            "/v1/spend/report",
        ];
        let doc = serde_json::to_value(crate::api::openapi::ApiDoc::openapi()).unwrap();
        let of = |schema: &serde_json::Value| schema["$ref"].as_str().map_or(schema.clone(), |name| doc.pointer(&name[1..]).unwrap().clone());
        let paths = doc["paths"].as_object().unwrap();
        let lists: Vec<&String> = paths
            .iter()
            .filter(|(_, methods)| {
                let answer = of(&methods["get"]["responses"]["200"]["content"]["application/json"]["schema"]);
                answer["type"] == "array" || of(&answer["properties"]["data"])["type"] == "array"
            })
            .map(|(path, _)| path)
            .collect();
        assert!(lists.len() > 20, "{lists:?}");
        let without: Vec<_> = lists.iter().filter(|path| !LISTS.contains(&path.as_str()) && !SHORT.contains(&path.as_str())).collect();
        assert!(without.is_empty(), "nothing bounds how many of these are made at once: {without:?}");
        let unknown: Vec<_> = LISTS.iter().filter(|path| !paths.contains_key(**path)).collect();
        assert!(unknown.is_empty(), "no such routes: {unknown:?}");
    }

    /// Somebody of the organization `name`.
    pub(crate) fn whose(name: &str) -> Whose {
        Whose::of(&KeyContext {
            key_id: None,
            scopes: vec![],
            rpm_limit: None,
            quota_remaining: None,
            webhook_url: None,
            user: None,
            permissions: vec![],
            session_id: None,
            org_id: Some(name.to_string()),
            app_id: None,
            oauth_grant_id: None,
            owner_user_id: None,
        })
    }

    /// Whoever asks for many waits for their own, while others have a turn. Who
    /// waits is let in as soon as somebody is done, or told after half a minute.
    #[tokio::test(start_paused = true)]
    async fn a_few_lists_are_made_at_once_and_no_more_than_half_for_one() {
        let turns = ListTurns::default();
        let soon = async |name: &str| tokio::time::timeout(Duration::from_millis(1), turns.turn(Some(whose(name)))).await.ok().flatten();
        let (first, second) = (soon("a").await.unwrap(), soon("a").await.unwrap());
        assert!(soon("a").await.is_none(), "a has two");
        let (_third, fourth) = (soon("b").await.expect("b needn't wait for a"), soon("c").await.unwrap());
        assert!(soon("d").await.is_none(), "four are made");
        drop(fourth);
        let _d = soon("d").await.expect("one is done");

        let begun = tokio::time::Instant::now();
        assert!(turns.turn(Some(whose("a"))).await.is_none());
        assert_eq!(begun.elapsed().as_secs(), crate::db::WAIT_FOR_A_CONNECTION.as_secs());
        drop((first, second));
        assert!(soon("a").await.is_some());
        assert!(soon("e").await.is_some());
        assert_eq!(locked(&turns.of.of).len(), 3, "those who have none are forgotten: b, d and the last to ask");
    }
}
