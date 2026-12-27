//! Accepts connections and decides who may stay when there are too many. Nobody can hold the server
//! by opening connections and saying nothing: those that wait longest go first, from the address
//! that has most. Films that are being sent, also to a player on pause, and the live connections of
//! apps are never the ones to go.
use crate::{joining::place, platform, util::*, App};
use axum::{
    body::{Body, HttpBody},
    extract::{ConnectInfo, State},
};
use hyper_util::rt::{TokioIo, TokioTimer};
use std::{
    collections::HashMap,
    io,
    net::{IpAddr, SocketAddr},
    pin::Pin,
    sync::{Arc, Mutex, OnceLock},
    task::{Context, Poll},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::{TcpListener, TcpStream},
    sync::{Notify, OwnedSemaphorePermit, Semaphore},
};

/// A new connection has this long for its first request
const FIRST: Duration = Duration::from_secs(20);
/// And an open one for the next. Longer than the 60 seconds after which proxies usually hang up, so
/// that they are the ones to do it.
const NEXT: Duration = Duration::from_secs(75);
const HEAD: usize = 64 << 10;
/// Requests one person can have under way, on all devices together, and live connections. A browser
/// has 6 at a time, the Android app some 10, but a proxy that speaks HTTP/2 passes on a hundred
/// pictures at once. So those that are too many wait for their turn, and only one that has waited
/// this long is refused.
const AT_ONCE: usize = 64;
const TURN: Duration = Duration::from_secs(15);
const SOCKETS: usize = 40;

/// What a connection is doing. The earlier ones go first when there is no room.
#[derive(Clone, PartialEq, PartialOrd, Debug)]
enum Doing {
    Nothing,
    ForStranger,
    ForUser(String),
    Socket(String),
}
struct Row {
    place: IpAddr,
    doing: Doing,
    since: Instant,
    end: Arc<Notify>,
}
/// `most`: from the network together. The device itself (its own app, a proxy on it) has as much
/// room again, which nobody else can take.
pub struct Table {
    rows: Mutex<(u64, HashMap<u64, Row>)>,
    most: usize,
    people: Mutex<HashMap<String, Arc<Semaphore>>>,
}
impl Table {
    fn new(most: usize) -> Arc<Self> {
        Arc::new(Self {
            rows: Default::default(),
            most,
            people: Default::default(),
        })
    }
    /// `alone`: whether one address must leave room for others, which a proxy need not. None:
    /// everybody here is busy with a film.
    fn enter(self: &Arc<Self>, from: IpAddr, alone: bool) -> Option<(Guest, Arc<Notify>)> {
        let (from, mut all) = (place(from), self.rows.lock().unwrap());
        let (own, mut many) = (from.is_loopback(), HashMap::<IpAddr, usize>::new());
        for r in all.1.values().filter(|r| r.place.is_loopback() == own) {
            *many.entry(r.place).or_default() += 1
        }
        let mine = many.get(&from).copied().unwrap_or(0);
        let share = !own && alone && mine >= (self.most * 3 / 4).max(1);
        if share || many.values().sum::<usize>() >= self.most {
            let goes = all
                .1
                .iter()
                .filter(|(_, r)| {
                    r.doing <= Doing::ForStranger
                        && r.place.is_loopback() == own
                        && (!share || r.place == from)
                })
                .max_by_key(|(_, r)| {
                    (
                        many[&r.place],
                        r.doing == Doing::Nothing,
                        std::cmp::Reverse(r.since),
                    )
                })
                .map(|x| *x.0)?;
            if let Some(r) = all.1.remove(&goes) {
                r.end.notify_one()
            }
        }
        all.0 += 1;
        let (n, end) = (all.0, Arc::new(Notify::new()));
        all.1.insert(
            n,
            Row {
                place: from,
                doing: Doing::Nothing,
                since: Instant::now(),
                end: end.clone(),
            },
        );
        Some((
            Guest {
                n,
                table: self.clone(),
                head: Default::default(),
                turn: Default::default(),
            },
            end,
        ))
    }
    fn set(&self, n: u64, doing: Doing) {
        if let Some(r) = self.rows.lock().unwrap().1.get_mut(&n) {
            if !matches!(r.doing, Doing::Socket(_)) {
                (r.doing, r.since) = (doing, Instant::now())
            }
        }
    }
}
/// What has come of the headers of the next request. `line`: 0 before its first letter, 1 within a
/// line, 2 at the beginning of one.
#[derive(Default)]
struct Head {
    bytes: usize,
    line: u8,
    whole: bool,
}
impl Head {
    /// False: these headers are too long. An empty line ends them, and what comes after it is not
    /// counted.
    fn takes(&mut self, b: &[u8]) -> bool {
        for x in b {
            if self.whole {
                break;
            }
            self.bytes += 1;
            match (x, self.line) {
                (b'\n', 2) => self.whole = true,
                (b'\n', 1) => self.line = 2,
                (b'\r' | b'\n', _) => {}
                _ => self.line = 1,
            }
        }
        self.bytes <= HEAD
    }
}
/// A connection's place in the table, until it is closed
pub struct Guest {
    n: u64,
    table: Arc<Table>,
    head: Mutex<Head>,
    /** One of its person's places */
    turn: Mutex<Option<OwnedSemaphorePermit>>,
}
impl Guest {
    fn now(&self, d: Doing) {
        *self.head.lock().unwrap() = Head {
            whole: d != Doing::Nothing,
            ..Default::default()
        };
        *self.turn.lock().unwrap() = None;
        self.table.set(self.n, d)
    }
    /// The headers of a request fit in 64 KB. The library would take seven times as much, and a
    /// smaller buffer there would make films slower.
    fn hears(&self, b: &[u8]) -> bool {
        if self.head.lock().unwrap().takes(b) {
            return true;
        }
        // A live connection has no more requests
        *self.head.lock().unwrap() = Head {
            whole: true,
            ..Default::default()
        };
        self.table
            .rows
            .lock()
            .unwrap()
            .1
            .get(&self.n)
            .is_some_and(|r| r.doing != Doing::Nothing)
    }
}
impl Drop for Guest {
    fn drop(&mut self) {
        self.table.rows.lock().unwrap().1.remove(&self.n);
    }
}
/// Travels with a request
#[derive(Clone)]
pub struct Visit(Arc<Guest>);
impl Visit {
    /// The request is from this person. Waits while they have too many under way already. False:
    /// for too long.
    pub async fn known(&self, user: &str) -> bool {
        self.known_in(user, TURN).await
    }
    async fn known_in(&self, user: &str, most: Duration) -> bool {
        let places = {
            let mut all = self.0.table.people.lock().unwrap();
            all.retain(|_, s| Arc::strong_count(s) > 1);
            all.entry(user.into())
                .or_insert_with(|| Arc::new(Semaphore::new(AT_ONCE)))
                .clone()
        };
        let Ok(Ok(place)) = tokio::time::timeout(most, places.acquire_owned()).await else {
            return false;
        };
        *self.0.turn.lock().unwrap() = Some(place);
        self.0.table.set(self.0.n, Doing::ForUser(user.into()));
        true
    }
    pub fn socket(&self, user: &str) -> bool {
        let (new, mut all) = (
            Doing::Socket(user.into()),
            self.0.table.rows.lock().unwrap(),
        );
        if all
            .1
            .iter()
            .filter(|(n, r)| **n != self.0.n && r.doing == new)
            .count()
            >= SOCKETS
        {
            return false;
        }
        if let Some(r) = all.1.get_mut(&self.0.n) {
            r.doing = new
        }
        true
    }
}
/// An answer on its way. When all of it is sent, or nobody wants it any more, the connection does
/// nothing again.
struct Answer {
    body: Body,
    visit: Visit,
}
impl Drop for Answer {
    fn drop(&mut self) {
        self.visit.0.now(Doing::Nothing)
    }
}
impl HttpBody for Answer {
    type Data = bytes::Bytes;
    type Error = axum::Error;
    fn poll_frame(
        mut self: Pin<&mut Self>,
        c: &mut Context<'_>,
    ) -> Poll<Option<Result<hyper::body::Frame<bytes::Bytes>, axum::Error>>> {
        Pin::new(&mut self.body).poll_frame(c)
    }
    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream()
    }
    fn size_hint(&self) -> hyper::body::SizeHint {
        self.body.size_hint()
    }
}
/// The connection itself. It keeps its place in the table also after it has become a live
/// connection.
struct Wire {
    tcp: TcpStream,
    guest: Arc<Guest>,
}
impl AsyncRead for Wire {
    fn poll_read(
        mut self: Pin<&mut Self>,
        c: &mut Context<'_>,
        b: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let had = b.filled().len();
        let r = Pin::new(&mut self.tcp).poll_read(c, b);
        if !self.guest.hears(&b.filled()[had..]) {
            return Poll::Ready(Err(io::ErrorKind::InvalidData.into()));
        }
        r
    }
}
impl AsyncWrite for Wire {
    fn poll_write(
        mut self: Pin<&mut Self>,
        c: &mut Context<'_>,
        b: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.tcp).poll_write(c, b)
    }
    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        c: &mut Context<'_>,
        b: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.tcp).poll_write_vectored(c, b)
    }
    fn is_write_vectored(&self) -> bool {
        self.tcp.is_write_vectored()
    }
    fn poll_flush(mut self: Pin<&mut Self>, c: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.tcp).poll_flush(c)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, c: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.tcp).poll_shutdown(c)
    }
}

/// Each connection may need a file besides itself, and the device's own have as much room as the
/// network's: four for each, and some for the rest
fn room(files: u64) -> usize {
    (files.saturating_sub(64) / 4).clamp(8, 1024) as usize
}
/// One table for all addresses this server listens on
fn table() -> &'static Arc<Table> {
    static ONE: OnceLock<Arc<Table>> = OnceLock::new();
    ONE.get_or_init(|| Table::new(room(platform::files())))
}

pub async fn serve(l: TcpListener, app: Arc<App>) {
    let mut told = false;
    loop {
        let (tcp, from) = match l.accept().await {
            Ok(x) => x,
            // A visitor who left again. Anything else is most likely a lack of files or memory,
            // which passes.
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::ConnectionAborted
                        | io::ErrorKind::ConnectionReset
                        | io::ErrorKind::ConnectionRefused
                ) =>
            {
                continue
            }
            Err(e) => {
                if !told {
                    log(format!("cannot accept connections for a moment: {e}"));
                    told = true
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
        };
        let Some((guest, end)) = table().enter(from.ip(), !app.trusts(from.ip())) else {
            continue;
        };
        tokio::spawn(connection(tcp, from, guest, end, app.clone()));
    }
}
async fn connection(
    tcp: TcpStream,
    from: SocketAddr,
    guest: Guest,
    end: Arc<Notify>,
    app: Arc<App>,
) {
    let guest = Arc::new(guest);
    let asked = Arc::new(Notify::new());
    let (g, a) = (Arc::downgrade(&guest), asked.clone());
    let service = hyper::service::service_fn(move |r: hyper::Request<hyper::body::Incoming>| {
        a.notify_one();
        let (app, guest) = (app.clone(), g.upgrade());
        async move {
            let Some(visit) = guest.map(Visit) else {
                return Err(io::Error::from(io::ErrorKind::NotConnected));
            };
            visit.0.now(Doing::ForStranger);
            let mut r = r.map(Body::new);
            r.extensions_mut().insert(visit.clone());
            // Made first, so that the connection counts as quiet again also when the visitor leaves
            // before there is an answer
            let mut answer = Answer {
                body: Body::empty(),
                visit,
            };
            let (head, body) = crate::api::handle(State(app), ConnectInfo(from), r)
                .await
                .into_parts();
            answer.body = body;
            Ok(axum::http::Response::from_parts(head, answer))
        }
    });
    let mut http = hyper::server::conn::http1::Builder::new();
    http.timer(TokioTimer::new()).header_read_timeout(NEXT);
    let work = http
        .serve_connection(TokioIo::new(Wire { tcp, guest }), service)
        .with_upgrades();
    let silent = async {
        if tokio::time::timeout(FIRST, asked.notified()).await.is_ok() {
            std::future::pending::<()>().await
        }
    };
    tokio::select! { _ = work => {} _ = end.notified() => {} _ = silent => {} }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ip(n: u8) -> IpAddr {
        [192, 168, 1, n].into()
    }
    fn full(t: &Arc<Table>, n: u8, times: usize) -> Vec<(Guest, Arc<Notify>)> {
        (0..times).map(|_| t.enter(ip(n), true).unwrap()).collect()
    }
    fn ended(x: &Arc<Notify>) -> bool {
        futures_util::FutureExt::now_or_never(x.notified()).is_some()
    }
    #[test]
    fn who_goes_when_it_is_full() {
        let t = Table::new(8);
        // One address leaves a quarter for others: the connection that has waited longest makes
        // room for the seventh
        let a = full(&t, 1, 7);
        assert!(ended(&a[0].1) && a[1..].iter().all(|x| !ended(&x.1)));
        // Others get in until it is full, and then the address with the most gives way
        let b = full(&t, 2, 3);
        assert!(ended(&a[1].1) && b.iter().all(|x| !ended(&x.1)));
        // The device itself is not in this
        let own = t.enter([127, 0, 0, 1].into(), true).unwrap();
        assert!(!ended(&own.1) && !ended(&a[2].1));
        // Somebody who watches is never sent away
        for x in a.iter().chain(&b) {
            t.set(x.0.n, Doing::ForUser("ana".into()))
        }
        assert!(t.enter(ip(3), true).is_none());
        t.set(b[0].0.n, Doing::ForStranger);
        assert!(t.enter(ip(3), true).is_some() && ended(&b[0].1));
        drop((a, b, own));
        assert!(t.rows.lock().unwrap().1.is_empty());
    }
    #[test]
    fn only_headers_are_counted() {
        let (t, long) = (Table::new(8), vec![b'x'; 200 << 10]);
        let g = t.enter(ip(1), true).unwrap().0;
        // Headers and a long body, in one piece or cut anywhere, again and again on one connection
        let one = [b"\r\nPOST / HTTP/1.1\r\nA: b\r\n\r\n", &long[..]].concat();
        for n in [1 << 20, 64 << 10, 30, 1] {
            assert!(one.chunks(n).all(|b| g.hears(b)), "{n}");
            g.now(Doing::ForStranger);
            assert!(g.hears(&long));
            g.now(Doing::Nothing)
        }
        // Too long is too long, also when the end comes in the same piece
        assert!(!t
            .enter(ip(3), true)
            .unwrap()
            .0
            .hears(&[&long[..], b"\r\n\r\n"].concat()));
        // Headers without an end, also as a later request, after empty lines, and with many lines
        for (n, start) in [&b""[..], b"\r\n\r\n\r\n", b"GET / HTTP/1.1\r\nA: b\r\n"]
            .into_iter()
            .enumerate()
        {
            let g = t.enter(ip(2), true).unwrap().0;
            if n > 0 {
                assert!(g.hears(&one));
                g.now(Doing::ForStranger);
                g.now(Doing::Nothing)
            }
            assert!(g.hears(start) && g.hears(&long[..60 << 10]) && !g.hears(&long[..5 << 10]));
        }
        assert!(!t
            .enter(ip(3), true)
            .unwrap()
            .0
            .hears(&b"A: b\r\n".repeat(20_000)));
        // What was a web socket at the beginning is not cut off
        let g = Arc::new(t.enter(ip(1), true).unwrap().0);
        assert!(Visit(g.clone()).socket("ana"));
        g.now(Doing::Nothing);
        assert!(g.hears(&long) && g.hears(&long));
    }
    #[tokio::test]
    async fn requests_of_one_person() {
        let t = Table::new(1000);
        let all: Vec<_> = (0..AT_ONCE + 1)
            .map(|_| Visit(Arc::new(t.enter(ip(1), true).unwrap().0)))
            .collect();
        let short = Duration::from_millis(20);
        for v in &all[..AT_ONCE] {
            assert!(v.known_in("ana", short).await)
        }
        assert!(
            !all[AT_ONCE].known_in("ana", short).await && all[AT_ONCE].known_in("bo", short).await
        );
        // The next one gets its turn as soon as one of the others is done
        all[AT_ONCE].0.now(Doing::Nothing);
        let (next, _) = tokio::join!(all[AT_ONCE].known_in("ana", TURN), async {
            tokio::time::sleep(short).await;
            all[0].0.now(Doing::Nothing)
        });
        assert!(next && all[0].socket("ana"));
        // A live connection stays one, whatever becomes of the answer that began it
        t.set(all[0].0.n, Doing::Nothing);
        assert_eq!(
            t.rows.lock().unwrap().1[&all[0].0.n].doing,
            Doing::Socket("ana".into())
        );
        assert_eq!((room(1024), room(64), room(1 << 20)), (240, 8, 1024));
    }
}
