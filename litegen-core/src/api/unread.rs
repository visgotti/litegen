//! The answers their callers have yet to read.
//!
//! An answer that is made whole in memory, such as a list or an image inline,
//! lies there until the connection has taken it. The request it answers is
//! over by then, so neither its slot nor its room in memory counts it, and
//! whoever asks for many and reads none would fill the memory. So a large one
//! is handed on a [`CHUNK`] at a time, and all of them together have so much
//! room. Nobody keeps one for more than [`PATIENCE`] without taking some of it.
//!
//! There are two kinds, with a room each, so that neither waits for the other:
//! - **what can be asked for again** (what a `GET` reads, or an answer that is
//!   sent again itself). Where there is no room for one more, those of whoever
//!   has more than the newcomer will have make way, and those whose reader is
//!   more than [`BEHIND`] behind a piece a second, of whoever has no less than
//!   the newcomer has now. When too few do, all of them stay, and the newcomer is
//!   turned away for now. So a flood of lists keeps out its own, and nobody
//!   else's;
//! - **what there is only once**: a vendor may have been paid for it, and it
//!   lies in memory already, so it is held whatever there is. They have
//!   [`TIMES_THE_LISTS`] as much room. Past that, whoever has the most there
//!   loses the one that is the furthest behind.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::HttpBody as _;
use axum::http::{header, HeaderValue};
use axum::response::{IntoResponse, Response};
use futures::StreamExt as _;
use tokio::sync::{mpsc, oneshot};
use tokio::time::Instant;

use super::middleware::{body::BodyError, idempotency::REPLAYED, KeyContext};
use super::paced::{self, CHUNK};
use crate::shared::Throttle;
use crate::util::locked;

/// How long a reader may take nothing.
const PATIENCE: Duration = Duration::from_secs(120);

/// How far one may be behind a piece a second (half a megabit) and keep an
/// answer whose room another needs.
const BEHIND: Duration = Duration::from_secs(10);

/// How many times the room of what can be asked for again the others have.
const TIMES_THE_LISTS: u64 = 3;

/// Whose an answer is, for the room it takes: the organization it was made
/// for, else the person or the key that asked, else whoever has the master key.
/// Authentication puts it on the answer; one without it is nobody's.
#[derive(Clone, Default, PartialEq, Eq, Hash)]
pub(crate) struct Whose(Arc<str>);

impl Whose {
    pub(crate) fn of(ctx: &KeyContext) -> Self {
        let person = || ctx.user.as_ref().map(|user| user.user_id.clone());
        let key = || ctx.key_id.map(|id| id.to_string());
        Self(ctx.org_id.clone().or_else(person).or_else(key).unwrap_or_else(|| "the operator".into()).into())
    }
}

/// The rooms there are for them.
pub struct Unread {
    /// For what can be asked for again.
    again: Arc<Room>,
    /// For what there is only once.
    once: Arc<Room>,
    /// Lets the log say that somebody went without.
    said: Throttle,
}

/// The room of one kind.
struct Room {
    /// How many bytes they may hold together, but for one that is there alone.
    most: u64,
    /// Whether its callers can have them again for the asking.
    again: bool,
    held: Mutex<Held>,
}

#[derive(Default)]
struct Held {
    bytes: u64,
    /// By their numbers, which go up.
    answers: HashMap<u64, One>,
    last: u64,
}

struct One {
    whose: Whose,
    bytes: u64,
    since: Instant,
    /// How many pieces its reader has taken.
    taken: u32,
    /// The task that hands it on ends when this goes.
    _wanted: oneshot::Sender<()>,
}

impl One {
    /// How far its reader is behind a piece a second.
    fn behind(&self) -> Duration {
        self.since.elapsed().saturating_sub(Duration::from_secs(self.taken.into()))
    }

    /// How many bytes its reader has yet to take.
    fn to_come(&self) -> u64 {
        self.bytes.saturating_sub(u64::from(self.taken) * CHUNK as u64)
    }
}

impl Unread {
    /// So many bytes for what can be asked for again, and the others' room beside
    /// it.
    pub fn of_bytes(most: u64) -> Arc<Self> {
        let room = |most, again| Arc::new(Room { most, again, held: Mutex::default() });
        Arc::new(Self { again: room(most, true), once: room(most.saturating_mul(TIMES_THE_LISTS), false), said: Throttle::new() })
    }

    /// `answer` as its caller gets it, who asked for something to be done or
    /// only `reads`. A small one stays as it is, and so does one that isn't all in
    /// memory: a file from the store, or one that holds something else until it
    /// is read ([`paced`]).
    pub fn hand_on(self: &Arc<Self>, answer: Response, reads: bool) -> Response {
        let (mut parts, body) = answer.into_parts();
        let len = match body.size_hint().exact() {
            Some(len) if len > CHUNK as u64 => len,
            _ => return Response::from_parts(parts, body),
        };
        let room = if reads || parts.headers.contains_key(REPLAYED) { &self.again } else { &self.once };
        let Some(mut held) = room.hold(parts.extensions.remove().unwrap_or_default(), len) else {
            self.say(room, "there is no room for it, and it can be asked for again");
            return BodyError::Busy.into_response();
        };
        parts.headers.insert(header::CONTENT_LENGTH, HeaderValue::from(len));
        let (tx, rx) = mpsc::channel(1);
        let unread = self.clone();
        tokio::spawn(async move {
            let mut pieces = body.into_data_stream();
            while let Some(Ok(piece)) = pieces.next().await {
                for chunk in piece.chunks(CHUNK) {
                    let taken = tokio::select! {
                        biased;
                        _ = &mut held.unwanted => return unread.say(&held.room, "it made way for another"),
                        taken = tokio::time::timeout(PATIENCE, tx.send(bytes::Bytes::copy_from_slice(chunk))) => taken,
                    };
                    match taken {
                        Ok(Ok(())) => held.taken(),
                        Ok(Err(_)) => return, // the client went away
                        Err(_) => return unread.say(&held.room, "its reader took nothing for two minutes"),
                    }
                }
            }
        });
        Response::from_parts(parts, paced::whole(rx, len as usize))
    }

    /// How many bytes are held.
    #[cfg(test)]
    pub(crate) fn in_all(&self) -> u64 {
        [&self.again, &self.once].map(|room| locked(&room.held).bytes).iter().sum()
    }

    /// Say, once a minute, that somebody didn't get all of an answer, and why.
    fn say(&self, room: &Room, why: &str) {
        if self.said.due(std::time::Instant::now()) {
            let held_mib = locked(&room.held).bytes >> 20;
            tracing::warn!(held_mib, of_mib = room.most >> 20, "a large answer wasn't sent, or not to its end: {why}");
        }
    }
}

impl Room {
    /// Room for one more, of `bytes`, whoever makes way for it: `None` when
    /// too few do, and it can be asked for again. Then all of them stay.
    fn hold(self: &Arc<Self>, whose: Whose, bytes: u64) -> Option<Holding> {
        let (wanted, unwanted) = oneshot::channel();
        let mut held = locked(&self.held);
        let (mut left, mut going) = (held.bytes, HashSet::new());
        while left.saturating_add(bytes) > self.most && going.len() < held.answers.len() {
            let first = self.next_to_go(&held, &going, &whose, bytes)?;
            left -= held.answers[&first].bytes;
            going.insert(first);
        }
        for id in going {
            held.let_go(id);
        }
        held.last += 1;
        let id = held.last;
        held.bytes += bytes;
        held.answers.insert(id, One { whose, bytes, since: Instant::now(), taken: 0, _wanted: wanted });
        Some(Holding { room: self.clone(), id, unwanted })
    }

    /// Which makes way, after those `going`, for one more of `whose`, of `bytes`,
    /// if any does: of whoever has the most, the one whose reader is the furthest
    /// behind, or else has the most of it to come.
    fn next_to_go(&self, held: &Held, going: &HashSet<u64>, whose: &Whose, bytes: u64) -> Option<u64> {
        let staying = || held.answers.iter().filter(|(id, _)| !going.contains(id));
        let mut of: HashMap<&Whose, u64> = HashMap::new();
        for (_, one) in staying() {
            *of.entry(&one.whose).or_default() += one.bytes;
        }
        let has = of.get(whose).copied().unwrap_or_default();
        let goes = |one: &One| {
            let theirs = of[&one.whose];
            !self.again || theirs > has.saturating_add(bytes) || (one.behind() >= BEHIND && theirs >= has)
        };
        let first = |(id, one): &(&u64, &One)| (of[&one.whose], one.behind(), one.to_come(), **id);
        staying().filter(|(_, one)| goes(one)).max_by_key(first).map(|(id, _)| *id)
    }
}

impl Held {
    fn let_go(&mut self, id: u64) {
        if let Some(one) = self.answers.remove(&id) {
            self.bytes -= one.bytes;
        }
    }
}

/// One answer's place among them, for as long as it is handed on.
struct Holding {
    room: Arc<Room>,
    id: u64,
    /// Resolves when it has to make way.
    unwanted: oneshot::Receiver<()>,
}

impl Holding {
    fn taken(&self) {
        if let Some(one) = locked(&self.room.held).answers.get_mut(&self.id) {
            one.taken += 1;
        }
    }
}

impl Drop for Holding {
    fn drop(&mut self) {
        locked(&self.room.held).let_go(self.id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::{to_bytes, Body};

    fn answer(len: usize) -> Response {
        Response::new(Body::from((0..len).map(|i| (i % 251) as u8).collect::<Vec<u8>>()))
    }

    /// The tasks that hand answers on have had their turn.
    async fn settled(unread: &Unread, held: u64) {
        let there = async {
            while unread.in_all() != held {
                tokio::task::yield_now().await
            }
        };
        tokio::time::timeout(Duration::from_secs(5), there).await.unwrap_or_else(|_| panic!("{} bytes are held, not {held}", unread.in_all()));
    }

    /// Every byte of it arrives, with its length ahead, and its room is free
    /// again: when it is read, and when its caller hangs up.
    #[tokio::test]
    async fn an_answer_holds_its_room_until_it_is_read_or_nobody_wants_it() {
        let unread = Unread::of_bytes(1 << 20);
        for len in [CHUNK + 1, 3 * CHUNK, 5 * CHUNK + 7] {
            let handed = unread.hand_on(answer(len), true);
            assert_eq!(handed.headers()[header::CONTENT_LENGTH], len.to_string());
            assert_eq!(unread.in_all(), len as u64);
            assert_eq!(to_bytes(handed.into_body(), usize::MAX).await.unwrap(), to_bytes(answer(len).into_body(), usize::MAX).await.unwrap());
            settled(&unread, 0).await;
            drop(unread.hand_on(answer(len), true));
            settled(&unread, 0).await;
        }
    }

    /// A small answer stays whole, and one that isn't all in memory is none of
    /// these: what sends it says how long it may take.
    #[tokio::test]
    async fn what_does_not_lie_in_memory_is_left_alone() {
        let unread = Unread::of_bytes(1 << 20);
        let small = unread.hand_on(answer(CHUNK), true);
        assert_eq!(small.body().size_hint().exact(), Some(CHUNK as u64));
        let file = futures::stream::iter([Ok::<_, std::io::Error>(bytes::Bytes::from(vec![7; 3 * CHUNK]))]);
        let streamed = unread.hand_on(Response::new(Body::from_stream(file)), true);
        assert_eq!((unread.in_all(), streamed.headers().get(header::CONTENT_LENGTH)), (0, None));
        assert_eq!(to_bytes(streamed.into_body(), usize::MAX).await.unwrap().len(), 3 * CHUNK);
    }

    /// `whose` answer of so many pieces.
    fn of(whose: &str, pieces: usize) -> Response {
        let mut answer = answer(pieces * CHUNK);
        answer.extensions_mut().insert(Whose(whose.into()));
        answer
    }

    /// Which of `answers` come whole.
    async fn whole(answers: Vec<Response>) -> Vec<bool> {
        let mut whole = Vec::new();
        for answer in answers {
            whole.push(answer.status().is_success() && to_bytes(answer.into_body(), usize::MAX).await.is_ok());
        }
        whole
    }

    /// Whether `answer` is the 503 of a gateway that is full.
    fn turned_away(answer: &Response) -> bool {
        answer.status() == axum::http::StatusCode::SERVICE_UNAVAILABLE && answer.headers()[header::RETRY_AFTER] == "1"
    }

    /// A list makes way for whoever has less there, and is turned away where
    /// nobody has more. So a flood keeps out its own, and nobody else's.
    #[tokio::test(start_paused = true)]
    async fn whoever_has_more_makes_way_for_whoever_has_less() {
        let unread = Unread::of_bytes(20 * CHUNK as u64);
        let mut handed = Vec::from([("a", 2), ("b", 4), ("c", 4), ("b", 4), ("c", 4)].map(|(whose, pieces)| unread.hand_on(of(whose, pieces), true)));
        assert!(turned_away(&unread.hand_on(of("b", 4), true)), "nobody has as much as b would");
        handed.push(unread.hand_on(of("d", 4), true));
        assert_eq!(whole(handed).await, [true, true, true, true, false, true], "b and c have the most, and the last of theirs goes");
        settled(&unread, 0).await;
        // Four accounts, each just under a quarter, and a fifth's list.
        let mut handed = Vec::from(["a", "a", "b", "b", "c", "c", "d", "d", "e", "e"].map(|whose| unread.hand_on(of(whose, 2), true)));
        assert!(turned_away(&unread.hand_on(of("f", 5), true)));
        handed.push(unread.hand_on(of("f", 2), true));
        assert_eq!(whole(handed).await, [[true; 9].as_slice(), &[false, true]].concat());
        // An answer that is sent again is no more than a list, whatever asked for it.
        let repeated = || {
            let mut answer = of("g", 18);
            answer.headers_mut().insert(REPLAYED, HeaderValue::from_static("true"));
            unread.hand_on(answer, false)
        };
        settled(&unread, 0).await;
        let first = repeated();
        assert!(turned_away(&repeated()));
        assert_eq!(whole(vec![first, unread.hand_on(of("h", 4), true)]).await, [false, true]);
    }

    /// Lists and what there is only once have a room each. So no list waits until
    /// somebody's images are read, or a refusal as large as whoever asked for it
    /// wanted it, and no image makes way for a list, however slow its reader is.
    #[tokio::test(start_paused = true)]
    async fn no_list_waits_for_an_image_and_no_image_makes_way_for_a_list() {
        let unread = Unread::of_bytes(20 * CHUNK as u64);
        let mut image = unread.hand_on(of("a", 20), false).into_body().into_data_stream().fuse();
        for piece in 0..15 {
            assert!(matches!(image.next().await, Some(Ok(_))), "piece {piece} of the image");
            // Somebody asks for lists without end, and reads each as it comes.
            let lists: Vec<_> = (0..6).map(|_| unread.hand_on(of("b", 4), true)).collect();
            tokio::time::sleep(Duration::from_secs(3)).await;
            assert_eq!(whole(lists).await, [true, true, true, true, true, false], "beside piece {piece}");
        }
        assert_eq!(image.map(|piece| piece.is_ok()).collect::<Vec<_>>().await, [true; 5]);
    }

    /// Whoever reads a list slowly keeps it until somebody asks who has no more
    /// than they do: a flood that reads its own as they come keeps them out.
    #[tokio::test(start_paused = true)]
    async fn a_flood_of_lists_takes_none_from_whoever_has_less() {
        let unread = Unread::of_bytes(20 * CHUNK as u64);
        let slow = unread.hand_on(of("a", 6), true);
        let mut flood = unread.hand_on(of("b", 14), true).into_body().into_data_stream().fuse();
        for _ in 0..11 {
            assert!(matches!(flood.next().await, Some(Ok(_))));
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        assert!(turned_away(&unread.hand_on(of("b", 4), true)), "b has more there than a, who is ten seconds behind");
        assert_eq!(whole(vec![unread.hand_on(of("c", 4), true), slow]).await, [true, true], "c has nothing there, and b the most");
        assert!(flood.any(|piece| std::future::ready(piece.is_err())).await);
    }

    /// What anybody may read without an account is nobody's. Whoever runs a hosted
    /// gateway is somebody, though the master key acts in no organization and as
    /// no person: a flood of visitors keeps none of their lists out.
    #[tokio::test(start_paused = true)]
    async fn visitors_take_no_list_from_the_operator() {
        let unread = Unread::of_bytes(20 * CHUNK as u64);
        let mut handed: Vec<_> = (0..5).map(|_| unread.hand_on(answer(4 * CHUNK), true)).collect();
        assert!(turned_away(&unread.hand_on(answer(4 * CHUNK), true)), "visitors have all the room");
        let mut models = answer(4 * CHUNK);
        models.extensions_mut().insert(Whose::of(&KeyContext {
            key_id: None,
            scopes: Vec::new(),
            rpm_limit: None,
            quota_remaining: None,
            webhook_url: None,
            user: None,
            permissions: Vec::new(),
            session_id: None,
            org_id: None,
            app_id: None,
            oauth_grant_id: None,
            owner: None,
        }));
        handed.push(unread.hand_on(models, true));
        assert_eq!(whole(handed).await, [true, true, true, true, false, true]);
    }

    /// One that finds no room, whoever would make way for it, has cut nobody off.
    #[tokio::test(start_paused = true)]
    async fn whoever_is_turned_away_has_taken_nothing_from_anybody() {
        let unread = Unread::of_bytes(20 * CHUNK as u64);
        let mut handed = vec![unread.hand_on(of("a", 2), true)];
        tokio::time::sleep(BEHIND + Duration::from_secs(1)).await;
        handed.extend(["b", "c", "d", "e", "f", "g", "h", "i", "j"].map(|whose| unread.hand_on(of(whose, 2), true)));
        assert!(turned_away(&unread.hand_on(of("k", 4), true)), "a's two are not enough, and the others read well");
        assert_eq!(whole(handed).await, [true; 10]);
    }

    /// However many answers there are that exist only once, three times the room
    /// is the end of it. Whoever has the most there loses the one that is the
    /// furthest behind, not the one that is nearly there.
    #[tokio::test(start_paused = true)]
    async fn there_is_an_end_to_the_only_answers_too() {
        let unread = Unread::of_bytes(4 * CHUNK as u64);
        let slow = unread.hand_on(of("a", 4), false);
        let mut handed = [4, 4].map(|pieces| unread.hand_on(of("b", pieces), false).into_body().into_data_stream());
        for _ in 0..2 {
            assert!(matches!(handed[0].next().await, Some(Ok(_))));
            tokio::time::sleep(Duration::from_secs(9)).await;
        }
        assert_eq!(unread.in_all(), 12 * CHUNK as u64);
        let more = unread.hand_on(of("c", 4), false);
        assert_eq!(unread.in_all(), 12 * CHUNK as u64);
        assert_eq!(whole(vec![more, slow]).await, [true, true], "a has less than b, however slow");
        let mut left = Vec::new();
        for one in handed {
            left.push(one.map(|piece| piece.map_or(0, |piece| piece.len() / CHUNK)).collect::<Vec<_>>().await);
        }
        assert_eq!(left, [vec![1, 1], vec![1, 0]], "the second had one piece on its way");
    }

    /// One that is larger than all the room is held once there is no other.
    #[tokio::test]
    async fn one_larger_than_the_room_is_held_alone() {
        let unread = Unread::of_bytes(4 * CHUNK as u64);
        assert_eq!(whole(vec![unread.hand_on(of("a", 9), true)]).await, [true]);
        settled(&unread, 0).await;
        let first = unread.hand_on(of("a", 2), true);
        assert!(turned_away(&unread.hand_on(of("b", 9), true)));
        assert_eq!(whole(vec![first]).await, [true]);
        let first = unread.hand_on(of("a", 2), false);
        assert_eq!(whole(vec![first, unread.hand_on(of("b", 30), false)]).await, [false, true], "but not beside another");
    }
}
