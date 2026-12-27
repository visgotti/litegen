//! A trace collector: it takes what a server sends it over OTLP, and reads as much
//! of that as a test asks about.

// Every test binary includes this module and uses part of it.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// One span, as it was sent.
#[derive(Debug, Clone, Default)]
pub struct Span {
    pub trace: String,
    pub id: String,
    /// The span it is in, "" for a trace's first.
    pub parent: String,
    pub name: String,
    pub attributes: BTreeMap<String, String>,
    /// What is said of the server that sent it.
    pub server: BTreeMap<String, String>,
    /// Its status is an error.
    pub failed: bool,
}

pub struct Collector {
    pub address: String,
    got: Arc<Mutex<Vec<Span>>>,
}

impl Collector {
    pub async fn start() -> Self {
        let got = Arc::new(Mutex::new(Vec::new()));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let keep = got.clone();
        // gRPC: a POST over HTTP/2, whose body is a message behind 5 bytes that say how long it is.
        let app = axum::Router::new().fallback(move |body: axum::body::Bytes| async move {
            keep.lock().unwrap().extend(spans(body.get(5..).unwrap_or_default()));
            ([("content-type", "application/grpc"), ("grpc-status", "0")], vec![0u8; 5])
        });
        tokio::spawn(async move { axum::serve(listener, app).await });
        Self { address, got }
    }

    /// Every span there is once `enough` of them are.
    pub async fn spans_once(&self, enough: impl Fn(&[Span]) -> bool) -> Vec<Span> {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let got = self.got.lock().unwrap().clone();
            if enough(&got) {
                return got;
            }
            assert!(Instant::now() < deadline, "not what was waited for: {got:#?}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}

/// A field of a protobuf message.
enum Field<'a> {
    Number(u64),
    Bytes(&'a [u8]),
}

impl Field<'_> {
    fn bytes(&self) -> &[u8] {
        match self {
            Field::Bytes(bytes) => bytes,
            Field::Number(_) => &[],
        }
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(self.bytes()).into_owned()
    }
}

/// The fields of the protobuf message `at`, each with its number.
fn fields(mut at: &[u8]) -> Vec<(u64, Field<'_>)> {
    fn varint(at: &mut &[u8]) -> u64 {
        let mut value = 0;
        for shift in (0..64).step_by(7) {
            let Some((byte, rest)) = at.split_first() else { return value };
            *at = rest;
            value |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                break;
            }
        }
        value
    }
    let mut found = Vec::new();
    while !at.is_empty() {
        let tag = varint(&mut at);
        let long = match tag & 7 {
            0 => {
                found.push((tag >> 3, Field::Number(varint(&mut at))));
                continue;
            }
            1 => 8,
            5 => 4,
            _ => varint(&mut at) as usize,
        };
        let (bytes, rest) = at.split_at(long.min(at.len()));
        found.push((tag >> 3, Field::Bytes(bytes)));
        at = rest;
    }
    found
}

/// The attributes that `message` has in its field `number`, each a name (1) and a value (2).
fn attributes(message: &[u8], number: u64) -> BTreeMap<String, String> {
    let pair = |field: &Field| {
        let pair = fields(field.bytes());
        let of = |n| pair.iter().find(|(number, _)| *number == n).map(|(_, field)| field);
        let value = of(2).map(|value| match fields(value.bytes()).into_iter().next() {
            Some((_, Field::Number(number))) => number.to_string(),
            Some((_, text)) => text.text(),
            None => String::new(),
        });
        (of(1).map(Field::text).unwrap_or_default(), value.unwrap_or_default())
    };
    fields(message).iter().filter(|(n, _)| *n == number).map(|(_, field)| pair(field)).collect()
}

/// The spans of an `ExportTraceServiceRequest`: its resource spans (1), their resource (1) and scope spans (2), and those' spans (2).
fn spans(message: &[u8]) -> Vec<Span> {
    let mut found = Vec::new();
    for (_, resource) in fields(message).iter().filter(|(n, _)| *n == 1) {
        let parts = fields(resource.bytes());
        let server: BTreeMap<_, _> = parts.iter().filter(|(n, _)| *n == 1).flat_map(|(_, server)| attributes(server.bytes(), 1)).collect();
        for (_, scope) in parts.iter().filter(|(n, _)| *n == 2) {
            found.extend(fields(scope.bytes()).iter().filter(|(n, _)| *n == 2).map(|(_, span)| Span { server: server.clone(), ..read(span.bytes()) }));
        }
    }
    found
}

fn read(message: &[u8]) -> Span {
    let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    let mut span = Span { attributes: attributes(message, 9), ..Span::default() };
    for (number, field) in fields(message) {
        match number {
            1 => span.trace = hex(field.bytes()),
            2 => span.id = hex(field.bytes()),
            4 => span.parent = hex(field.bytes()),
            5 => span.name = field.text(),
            15 => span.failed = fields(field.bytes()).iter().any(|(n, code)| *n == 3 && matches!(code, Field::Number(2))),
            _ => {}
        }
    }
    span
}
