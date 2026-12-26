//! Nostr events for synced documents: gzip, base64, parts, NIP-44 to our own key, kind 30078.

use crate::sync::Docs;
use base64::Engine as _;
use nostr::nips::nip19::{FromBech32, ToBech32};
use nostr::nips::nip44;
use nostr::prelude::{Event, EventBuilder, FinalizeEvent, Keys, Kind, Tag, Timestamp};
use std::collections::BTreeMap;
use std::collections::HashSet;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tungstenite::{Message, WebSocket, stream::MaybeTlsStream};

const KIND: u16 = 30078;
const PART: usize = 30_000;
const DOC_LIMIT: u64 = 64 << 20;

pub struct Identity {
    keys: Keys,
}

impl Identity {
    pub fn generate() -> Self {
        Self { keys: Keys::generate() }
    }

    pub fn from_nsec(nsec: &str) -> Result<Self, String> {
        let key = nostr::key::SecretKey::from_bech32(nsec.trim()).map_err(|e| e.to_string())?;
        Ok(Self { keys: Keys::new(key) })
    }

    pub fn nsec(&self) -> String {
        self.keys.secret_key().to_bech32().unwrap_or_default()
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    ring::digest::digest(&ring::digest::SHA256, bytes).as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

/// Names on the relay are hashed, so nothing readable about the library is in a tag.
pub fn d_tag(id: &Identity, name: &str) -> String {
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, &id.keys.secret_key().to_secret_bytes());
    let mac = ring::hmac::sign(&key, format!("sonavelt:{name}").as_bytes());
    mac.as_ref().iter().take(16).map(|b| format!("{b:02x}")).collect()
}

fn part_name(name: &str, i: usize) -> String {
    if i == 0 { name.to_string() } else { format!("{name}#{i}") }
}

pub fn seal(id: &Identity, name: &str, json: &str, now: u64) -> Vec<Event> {
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    let _ = gz.write_all(json.as_bytes());
    let b64 = base64::engine::general_purpose::STANDARD.encode(gz.finish().unwrap_or_default());
    let stamp = &sha256_hex(b64.as_bytes())[..16];
    let slices: Vec<&str> = b64.as_bytes().chunks(PART).map(|c| std::str::from_utf8(c).unwrap_or_default()).collect();
    let n = slices.len();
    let pk = id.keys.public_key();
    slices
        .iter()
        .enumerate()
        .map(|(i, slice)| {
            let content = nip44::encrypt(id.keys.secret_key(), &pk, format!("S1|{stamp}|{i}|{n}|{slice}"), nip44::Version::V2).ok()?;
            EventBuilder::new(Kind::from(KIND), content)
                .tag(Tag::identifier(d_tag(id, &part_name(name, i))))
                .custom_created_at(Timestamp::from_secs(now))
                .finalize(&id.keys)
                .ok()
        })
        .collect::<Option<Vec<_>>>()
        .unwrap_or_default()
}

/// `(stamp, i, n, slice)` of one decrypted part.
fn parse_part(plain: &str) -> Option<(&str, usize, usize, &str)> {
    let mut f = plain.splitn(5, '|');
    (f.next()? == "S1").then_some(())?;
    let stamp = f.next()?;
    let i = f.next()?.parse().ok()?;
    let n = f.next()?.parse().ok()?;
    Some((stamp, i, n, f.next()?))
}

fn open_doc(id: &Identity, newest: &BTreeMap<String, &Event>, name: &str) -> Option<String> {
    let read = |i: usize| {
        let event = newest.get(&d_tag(id, &part_name(name, i)))?;
        nip44::decrypt(id.keys.secret_key(), &id.keys.public_key(), &event.content).ok()
    };
    let first = read(0)?;
    let (stamp, _, n, slice) = parse_part(&first).filter(|p| p.1 == 0 && p.2 >= 1)?;
    let mut b64 = slice.to_string();
    for i in 1..n {
        let plain = read(i)?;
        let (g, pi, pn, slice) = parse_part(&plain)?;
        (g == stamp && pi == i && pn == n).then_some(())?;
        b64.push_str(slice);
    }
    (sha256_hex(b64.as_bytes())[..16] == *stamp).then_some(())?;
    let gz = base64::engine::general_purpose::STANDARD.decode(b64).ok()?;
    gunzip(&gz, DOC_LIMIT)
}

/// None when the output is over `limit`, never a truncated document.
fn gunzip(gz: &[u8], limit: u64) -> Option<String> {
    let mut json = String::new();
    flate2::read::GzDecoder::new(gz).take(limit + 1).read_to_string(&mut json).ok()?;
    (json.len() as u64 <= limit).then_some(json)
}

fn open(id: &Identity, events: &[Event]) -> BTreeMap<String, String> {
    let mut newest: BTreeMap<String, &Event> = BTreeMap::new();
    for e in events {
        if e.kind != Kind::from(KIND) || e.pubkey != id.keys.public_key() || e.verify().is_err() {
            continue;
        }
        let Some(d) = e.tags.identifier() else { continue };
        let slot = newest.entry(d.to_string()).or_insert(e);
        if (e.created_at, std::cmp::Reverse(e.id)) > (slot.created_at, std::cmp::Reverse(slot.id)) {
            *slot = e;
        }
    }
    let mut docs = BTreeMap::new();
    for name in ["favorites", "feedback", "playlists", "profile", "recent", "channels", "videos", "watched", "video-playlists", crate::elsewhere::DOC] {
        if let Some(json) = open_doc(id, &newest, name) {
            docs.insert(name.to_string(), json);
        }
    }
    // each playlist is a document of its own, named in the list of them
    for (list, one) in [("playlists", "playlist"), ("video-playlists", "video-playlist")] {
        let mut read = Docs::default();
        if !docs.get(list).is_some_and(|json| read.put_doc(list, json).is_ok()) {
            continue;
        }
        let index = if list == "playlists" { read.index } else { read.video_index };
        for pid in index.items.into_iter().map(|e| e.id).chain(index.gone.into_iter().map(|g| g.id)) {
            let name = format!("{one}:{pid}");
            if let Some(json) = open_doc(id, &newest, &name) {
                docs.insert(name, json);
            }
        }
    }
    docs
}

/// What the relays hold for this key.
pub struct Fetched {
    /// Json by doc name
    pub docs: BTreeMap<String, String>,
    /// The relays that sent all they have
    pub answered: Vec<String>,
    pub newest: u64,
}

impl Fetched {
    /// The time for events sent now. A relay keeps only the newest event of a tag, so one stamped by a clock that is
    /// behind the device that wrote last would be refused.
    pub fn stamp(&self, now: u64) -> u64 {
        now.max(self.newest.saturating_add(1))
    }
}

/// When the last event we signed was made; one a relay made up doesn't count.
fn newest(id: &Identity, events: &[Event]) -> u64 {
    let mut ours: Vec<&Event> = events.iter().filter(|e| e.pubkey == id.keys.public_key()).collect();
    ours.sort_by_key(|e| std::cmp::Reverse(e.created_at));
    ours.into_iter().find(|e| e.verify().is_ok()).map_or(0, |e| e.created_at.as_secs())
}

pub fn read(relays: &[String], id: &Identity) -> Fetched {
    let (events, answered) = fetch(relays, id);
    Fetched { docs: open(id, &events), answered, newest: newest(id, &events) }
}

/// One small doc alone, which is a lot less to ask for than all of them.
pub fn read_one(relays: &[String], id: &Identity, name: &str) -> Option<String> {
    open(id, &fetch_within(relays, id, Some(name), RELAY_TIMEOUT).0).remove(name)
}

pub const DEFAULT_RELAYS: [&str; 3] = ["wss://nostr.mom", "wss://nos.lol", "wss://relay.primal.net"];

const RELAY_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_EVENTS: usize = 5_000;
const MAX_BYTES: usize = 16 << 20;

pub enum RelayMsg {
    Event(Event),
    Eose,
    Ok {
        id: String,
        accepted: bool,
        #[allow(dead_code)] // the relay's reason ("rate-limited: ..."), for reading in a debugger and tests
        message: String,
    },
    Other,
}

/// Asks for everything of ours, or for one doc.
fn req_msg(sub: &str, id: &Identity, only: Option<&str>) -> String {
    let mut filter = serde_json::json!({ "kinds": [KIND], "authors": [id.keys.public_key().to_hex()] });
    if let Some(name) = only {
        filter["#d"] = serde_json::json!([d_tag(id, name)]);
    }
    serde_json::json!(["REQ", sub, filter]).to_string()
}

fn event_msg(e: &Event) -> String {
    serde_json::json!(["EVENT", e]).to_string()
}

fn close_msg(sub: &str) -> String {
    serde_json::json!(["CLOSE", sub]).to_string()
}

fn parse_relay_msg(text: &str) -> RelayMsg {
    let Ok(serde_json::Value::Array(v)) = serde_json::from_str::<serde_json::Value>(text) else {
        return RelayMsg::Other;
    };
    match v.first().and_then(|k| k.as_str()) {
        Some("EVENT") => v.get(2).and_then(|e| serde_json::from_value(e.clone()).ok()).map_or(RelayMsg::Other, RelayMsg::Event),
        Some("EOSE") => RelayMsg::Eose,
        Some("OK") => match (v.get(1).and_then(|i| i.as_str()), v.get(2).and_then(|a| a.as_bool())) {
            (Some(id), Some(accepted)) => {
                RelayMsg::Ok { id: id.to_string(), accepted, message: v.get(3).and_then(|m| m.as_str()).unwrap_or_default().to_string() }
            }
            _ => RelayMsg::Other,
        },
        _ => RelayMsg::Other,
    }
}

/// Relay URLs come from settings: only `wss://host[:port][/path]` is dialled (plain `ws://` only in tests).
fn parse_url(url: &str) -> Option<(String, u16)> {
    let (rest, port) = match url.strip_prefix("wss://") {
        Some(r) => (r, 443),
        #[cfg(test)]
        None if url.starts_with("ws://") => (&url[5..], 80),
        None => return None,
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) => (h, p.parse().ok()?),
        None => (authority, port),
    };
    if host.is_empty() || host.contains(['@', '[', ']', ' ']) {
        return None;
    }
    Some((host.to_string(), port))
}

fn tls_config() -> Arc<rustls::ClientConfig> {
    static CONFIG: OnceLock<Arc<rustls::ClientConfig>> = OnceLock::new();
    CONFIG
        .get_or_init(|| {
            let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
            let config = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
                .with_safe_default_protocol_versions()
                .map(|b| b.with_root_certificates(roots).with_no_client_auth());
            Arc::new(config.expect("ring supports the default protocol versions"))
        })
        .clone()
}

type Socket = WebSocket<MaybeTlsStream<TcpStream>>;

/// Dropping it tells the watchdog the relay is done.
struct Watchdog(#[allow(dead_code)] std::sync::mpsc::Sender<()>);

fn left(deadline: Instant) -> Option<Duration> {
    deadline.checked_duration_since(Instant::now()).filter(|l| !l.is_zero())
}

type Addrs = Vec<std::net::SocketAddr>;

/// Where each relay was last found, so a slow resolver costs one wait and not one for every fetch and publish.
static FOUND: Mutex<BTreeMap<(String, u16), Addrs>> = Mutex::new(BTreeMap::new());

fn found() -> std::sync::MutexGuard<'static, BTreeMap<(String, u16), Addrs>> {
    FOUND.lock().unwrap_or_else(|e| e.into_inner())
}

/// The first addresses of a host, looked up on a thread we may abandon: the resolver has no timeout of its own.
fn resolve(at: &(String, u16), timeout: Duration) -> Option<Addrs> {
    if let Some(addrs) = found().get(at) {
        return Some(addrs.clone());
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let to = at.clone();
    std::thread::spawn(move || {
        let _ = tx.send((to.0.as_str(), to.1).to_socket_addrs().map(|a| a.take(4).collect::<Addrs>()));
    });
    let addrs = rx.recv_timeout(timeout).ok()?.ok()?;
    found().insert(at.clone(), addrs.clone());
    Some(addrs)
}

/// Connects and handshakes; the time for the relay itself, which ends at the returned deadline, starts once its address
/// is known. A watchdog closes the socket then, so no read or write, however slow the relay trickles bytes, outlives it.
fn dial(url: &str, timeout: Duration) -> Option<(Socket, Watchdog, Instant)> {
    let at = parse_url(url)?;
    // twice as long: a system with a DNS server that is down takes many seconds to ask the next one
    let addrs = resolve(&at, 2 * timeout)?;
    let deadline = Instant::now() + timeout;
    let Some(tcp) = addrs.into_iter().find_map(|addr| TcpStream::connect_timeout(&addr, left(deadline)?).ok()) else {
        // it may have moved: look again next time
        found().remove(&at);
        return None;
    };
    let handle = tcp.try_clone().ok()?;
    let (stop, rx) = std::sync::mpsc::channel::<()>();
    let dog = Watchdog(stop);
    let wait = left(deadline)?;
    let killed = handle.try_clone().ok()?;
    std::thread::spawn(move || {
        if rx.recv_timeout(wait) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
            let _ = killed.shutdown(std::net::Shutdown::Both);
        }
    });
    tcp.set_read_timeout(left(deadline)).ok()?;
    tcp.set_write_timeout(left(deadline)).ok()?;
    let config = tungstenite::protocol::WebSocketConfig::default().max_message_size(Some(1 << 20)).max_frame_size(Some(1 << 20));
    let connector = url.starts_with("wss://").then(|| tungstenite::Connector::Rustls(tls_config()));
    let Ok((ws, _)) = tungstenite::client_tls_with_config(url, tcp, Some(config), connector) else {
        found().remove(&at);
        return None;
    };
    // short reads from here on, so the loops below notice the deadline between frames
    handle.set_read_timeout(Some(Duration::from_millis(500))).ok()?;
    Some((ws, dog, deadline))
}

/// The next text frame, or None at the deadline or when the relay hangs up.
fn next_text(ws: &mut Socket, deadline: Instant) -> Option<String> {
    while Instant::now() < deadline {
        match ws.read() {
            Ok(Message::Text(t)) => return Some(t.as_str().to_string()),
            Ok(Message::Close(_)) => return None,
            Ok(_) => {}
            Err(tungstenite::Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(_) => return None,
        }
    }
    None
}

fn send(ws: &mut Socket, text: String) -> Option<()> {
    ws.send(Message::text(text)).ok()
}

fn fetch_one(url: &str, id: &Identity, only: Option<&str>, timeout: Duration) -> (Vec<Event>, bool) {
    let mut events = Vec::new();
    let Some((mut ws, _dog, deadline)) = dial(url, timeout) else { return (events, false) };
    let sub = "sonavelt";
    if send(&mut ws, req_msg(sub, id, only)).is_none() {
        return (events, false);
    }
    let (mut bytes, mut eose) = (0, false);
    while let Some(text) = next_text(&mut ws, deadline) {
        bytes += text.len();
        match parse_relay_msg(&text) {
            // only ours are kept, so a relay that ignores the filter can't fill memory with others'
            RelayMsg::Event(e) if e.kind == Kind::from(KIND) && e.pubkey == id.keys.public_key() => events.push(e),
            RelayMsg::Eose => {
                eose = true;
                break;
            }
            _ => {}
        }
        if events.len() >= MAX_EVENTS || bytes >= MAX_BYTES {
            break;
        }
    }
    let _ = send(&mut ws, close_msg(sub));
    let _ = ws.close(None);
    (events, eose)
}

/// Every relay in parallel; the events of all of them, and the relays that reached the end of their list.
fn fetch(relays: &[String], id: &Identity) -> (Vec<Event>, Vec<String>) {
    fetch_within(relays, id, None, RELAY_TIMEOUT)
}

fn fetch_within(relays: &[String], id: &Identity, only: Option<&str>, timeout: Duration) -> (Vec<Event>, Vec<String>) {
    let results: Vec<(Vec<Event>, bool)> = std::thread::scope(|s| {
        let handles: Vec<_> = relays.iter().map(|url| s.spawn(move || fetch_one(url, id, only, timeout))).collect();
        handles.into_iter().map(|h| h.join().unwrap_or_default()).collect()
    });
    let answered = relays.iter().zip(&results).filter(|(_, r)| r.1).map(|(url, _)| url.clone()).collect();
    (results.into_iter().flat_map(|r| r.0).collect(), answered)
}

fn publish_one(url: &str, events: &[Event], timeout: Duration) -> bool {
    let Some((mut ws, _dog, deadline)) = dial(url, timeout) else { return false };
    let mut pending: HashSet<String> = events.iter().map(|e| e.id.to_hex()).collect();
    for e in events {
        if send(&mut ws, event_msg(e)).is_none() {
            return false;
        }
    }
    let mut all = true;
    while !pending.is_empty() {
        let Some(text) = next_text(&mut ws, deadline) else { return false };
        if let RelayMsg::Ok { id, accepted, .. } = parse_relay_msg(&text)
            && pending.remove(&id)
        {
            all &= accepted;
        }
    }
    let _ = ws.close(None);
    all
}

/// The relays that took every event.
pub fn publish(relays: &[String], events: &[Event]) -> Vec<String> {
    publish_within(relays, events, RELAY_TIMEOUT)
}

pub fn publish_within(relays: &[String], events: &[Event], timeout: Duration) -> Vec<String> {
    if events.is_empty() {
        return Vec::new();
    }
    std::thread::scope(|s| {
        let handles: Vec<_> = relays.iter().map(|url| s.spawn(move || publish_one(url, events, timeout))).collect();
        relays.iter().zip(handles).filter_map(|(url, h)| h.join().unwrap_or(false).then(|| url.clone())).collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> serde_json::Value {
        serde_json::from_str(include_str!("sync_fixture.json")).unwrap()
    }

    fn fixture_id() -> Identity {
        Identity { keys: Keys::parse(fixture()["secret_key"].as_str().unwrap()).unwrap() }
    }

    fn favorites(n: usize) -> String {
        let items: Vec<String> = (0..n)
            .map(|i| {
                format!(r#"{{"id":"y:{i:06}","at":1766300000,"title":"Song number {i}","artist":"Band {}","duration":201.5,"album":null,"art":null}}"#, i % 97)
            })
            .collect();
        format!(r#"{{"v":1,"set":{{"items":[{}],"gone":[]}}}}"#, items.join(","))
    }

    #[test]
    fn seal_open_roundtrip() {
        let id = Identity::generate();
        let json = favorites(3);
        let events = seal(&id, "favorites", &json, 1766400000);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].kind.as_u16(), 30078);
        assert!(events[0].verify().is_ok());
        assert_eq!(open(&id, &events), BTreeMap::from([("favorites".to_string(), json)]));
        let again = Identity::from_nsec(&id.nsec()).unwrap();
        assert_eq!(d_tag(&again, "favorites"), d_tag(&id, "favorites"));
        assert!(Identity::from_nsec("nsec1nope").is_err());
    }

    #[test]
    fn every_document_comes_back() {
        let id = Identity::generate();
        let index = |pid: &str| format!(r#"{{"v":1,"set":{{"items":[{{"id":"{pid}","at":5,"name":"Mix","pinned":false,"cover":null}}],"gone":[]}}}}"#);
        let mut sent: BTreeMap<String, String> =
            ["favorites", "feedback", "profile", "recent", "channels", "videos", "watched"].map(|n| (n.into(), r#"{"v":1}"#.into())).into();
        sent.extend([("playlists".into(), index("a")), ("video-playlists".into(), index("b"))]);
        sent.extend(["playlist:a", "video-playlist:b"].map(|n| (n.into(), r#"{"v":1}"#.into())));
        let events: Vec<Event> = sent.iter().flat_map(|(name, json)| seal(&id, name, json, 1766400000)).collect();
        assert_eq!(open(&id, &events), sent);
    }

    #[test]
    fn big_doc_splits_and_rejoins() {
        let id = Identity::generate();
        let json = favorites(5000);
        let events = seal(&id, "favorites", &json, 1766400000);
        assert!(events.len() > 1);
        let tags: std::collections::BTreeSet<_> = events.iter().map(|e| e.tags.identifier().unwrap().to_string()).collect();
        assert_eq!(tags.len(), events.len());
        assert_eq!(open(&id, &events).get("favorites"), Some(&json));
    }

    #[test]
    fn missing_part_means_absent() {
        let id = Identity::generate();
        let events = seal(&id, "favorites", &favorites(5000), 1766400000);
        let mut cut = events.clone();
        cut.remove(1);
        assert!(open(&id, &cut).is_empty());
        let mut cut = events;
        cut.remove(0);
        assert!(open(&id, &cut).is_empty());
    }

    #[test]
    fn parts_of_two_generations_are_absent() {
        let id = Identity::generate();
        let old = seal(&id, "favorites", &favorites(5000), 1766400000);
        let new = seal(&id, "favorites", &favorites(4000), 1766400100);
        let mixed = vec![new[0].clone(), old[1].clone()];
        assert!(open(&id, &mixed).is_empty());
    }

    #[test]
    fn newest_event_wins_and_playlists_resolve() {
        let id = Identity::generate();
        let (a, b) = (seal(&id, "favorites", &favorites(2), 100), seal(&id, "favorites", &favorites(3), 200));
        let list = r#"{"v":1,"order_at":5,"order":[],"set":{"items":[],"gone":[]}}"#;
        let index =
            r#"{"v":1,"set":{"items":[{"id":"0123456789abcdef","at":5,"name":"Gym","pinned":false,"cover":null}],"gone":[{"id":"fedcba9876543210","at":6}]}}"#;
        let mut events = [a, b].concat();
        events.extend(seal(&id, "playlists", index, 300));
        events.extend(seal(&id, "playlist:0123456789abcdef", list, 300));
        events.extend(seal(&id, "playlist:fedcba9876543210", list, 300));
        events.extend(seal(&id, "playlist:1111111111111111", list, 300));
        let docs = open(&id, &events);
        assert_eq!(docs["favorites"], favorites(3));
        assert_eq!(docs["playlist:0123456789abcdef"], list);
        assert!(docs.contains_key("playlist:fedcba9876543210"));
        assert!(!docs.contains_key("playlist:1111111111111111"));
    }

    #[test]
    fn foreign_and_forged_events_ignored() {
        let id = Identity::generate();
        let json = favorites(3);
        let good = seal(&id, "favorites", &json, 100);
        let other = Identity::generate();
        // an attacker who knows the d tag still can't sign as us
        let mut foreign = seal(&other, "favorites", &json, 200);
        foreign[0] = EventBuilder::new(Kind::from(30078), good[0].content.clone())
            .tag(Tag::identifier(d_tag(&id, "favorites")))
            .custom_created_at(Timestamp::from_secs(300))
            .finalize(&other.keys)
            .unwrap();
        let mut forged = good[0].clone();
        forged.content.insert(0, 'A');
        let mut bad_sig = good[0].clone();
        bad_sig.sig = foreign[0].sig;
        // right author and d tag, wrong kind: only the kind check can drop it
        let note = EventBuilder::new(Kind::from(30079), good[0].content.clone())
            .tag(Tag::identifier(d_tag(&id, "favorites")))
            .custom_created_at(Timestamp::from_secs(500))
            .finalize(&id.keys)
            .unwrap();
        let events = [foreign, vec![forged, bad_sig, note]].concat();
        assert!(open(&id, &events).is_empty());
        let events = [events, good].concat();
        assert_eq!(open(&id, &events)["favorites"], json);
    }

    #[test]
    fn lowest_id_wins_a_tie() {
        let id = Identity::generate();
        let (a, b) = (seal(&id, "favorites", &favorites(2), 100), seal(&id, "favorites", &favorites(3), 100));
        let want = if a[0].id < b[0].id { favorites(2) } else { favorites(3) };
        assert_eq!(open(&id, &[a[0].clone(), b[0].clone()])["favorites"], want);
        assert_eq!(open(&id, &[b[0].clone(), a[0].clone()])["favorites"], want);
    }

    #[test]
    fn unreadable_plaintext_means_absent() {
        let id = Identity::generate();
        let b64 = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(b);
        let signed = |plain: &str| {
            let content = nip44::encrypt(id.keys.secret_key(), &id.keys.public_key(), plain, nip44::Version::V2).unwrap();
            EventBuilder::new(Kind::from(KIND), content).tag(Tag::identifier(d_tag(&id, "favorites"))).finalize(&id.keys).unwrap()
        };
        let not_gzip = b64(b"plain text");
        let stamp = &sha256_hex(not_gzip.as_bytes())[..16];
        for plain in
            ["nonsense".to_string(), format!("S1|{stamp}|0|1|!!!not base64"), format!("S1|{stamp}|0|1|{not_gzip}"), "S1|0000000000000000|0|1|AAAA".to_string()]
        {
            assert!(open(&id, &[signed(&plain)]).is_empty(), "{plain}");
        }
    }

    #[test]
    fn oversized_docs_are_absent_not_cut() {
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(b"0123456789").unwrap();
        let gz = gz.finish().unwrap();
        assert_eq!(gunzip(&gz, 10).as_deref(), Some("0123456789"));
        assert_eq!(gunzip(&gz, 9), None);
    }

    #[test]
    fn d_tag_hides_names() {
        let id = fixture_id();
        let relay = &fixture()["relay"];
        for (name, want) in relay["d"].as_object().unwrap() {
            let tag = d_tag(&id, name);
            assert_eq!(&tag, want.as_str().unwrap(), "{name}");
            assert_eq!(tag.len(), 32);
            assert!(!tag.contains("favorites") && !tag.contains("playlist"));
        }
        assert_ne!(d_tag(&id, "favorites"), d_tag(&id, "feedback"));
        assert_ne!(d_tag(&id, "favorites"), d_tag(&Identity::generate(), "favorites"));
    }

    #[test]
    fn fixture_decrypts() {
        let id = fixture_id();
        let sealed = &fixture()["relay"]["sealed"];
        let event: Event = serde_json::from_value(sealed["event"].clone()).unwrap();
        assert!(event.verify().is_ok());
        let docs = open(&id, &[event]);
        assert_eq!(docs[sealed["name"].as_str().unwrap()], sealed["doc"].as_str().unwrap());
    }

    #[test]
    fn relay_messages() {
        let id = fixture_id();
        let req = req_msg("s1", &id, None);
        let v: serde_json::Value = serde_json::from_str(&req).unwrap();
        assert_eq!(v[0], "REQ");
        assert_eq!(v[1], "s1");
        assert_eq!(v[2]["kinds"][0], 30078);
        assert_eq!(v[2]["authors"][0], id.keys.public_key().to_hex());
        assert!(v[2].get("#d").is_none());
        let one: serde_json::Value = serde_json::from_str(&req_msg("s1", &id, Some("playing"))).unwrap();
        assert_eq!(one[2]["#d"], serde_json::json!([d_tag(&id, "playing")]));

        let sealed = &fixture()["relay"]["sealed"]["event"];
        let line = serde_json::json!(["EVENT", "s1", sealed]).to_string();
        assert!(matches!(parse_relay_msg(&line), RelayMsg::Event(_)));
        assert!(matches!(parse_relay_msg(r#"["EOSE","s1"]"#), RelayMsg::Eose));
        let ok = parse_relay_msg(r#"["OK","ab",false,"blocked: no"]"#);
        assert!(matches!(ok, RelayMsg::Ok { ref id, accepted: false, ref message } if id == "ab" && message == "blocked: no"));
        assert!(matches!(parse_relay_msg(r#"["OK","ab",true,""]"#), RelayMsg::Ok { accepted: true, .. }));
        assert!(matches!(parse_relay_msg(r#"["NOTICE","slow down"]"#), RelayMsg::Other));
        for junk in ["", "nope", "[]", "{}", r#"["EVENT"]"#, r#"["EVENT","s",{"id":1}]"#, r#"["OK",1,2]"#, r#"[1,2,3]"#] {
            assert!(matches!(parse_relay_msg(junk), RelayMsg::Other), "{junk}");
        }
        let ev: Event = serde_json::from_value(sealed.clone()).unwrap();
        let m: serde_json::Value = serde_json::from_str(&event_msg(&ev)).unwrap();
        assert_eq!(m[0], "EVENT");
        assert_eq!(m[1]["id"], ev.id.to_hex());
        assert_eq!(close_msg("s1"), r#"["CLOSE","s1"]"#);
    }

    #[test]
    fn relay_urls() {
        assert_eq!(parse_url("wss://relay.example.com"), Some(("relay.example.com".to_string(), 443)));
        assert_eq!(parse_url("wss://relay.example.com:7777/path"), Some(("relay.example.com".to_string(), 7777)));
        for bad in ["", "https://x.com", "wss://", "wss://:1", "wss://x.com:notaport", "wss://u@x.com", "relay.damus.io"] {
            assert_eq!(parse_url(bad), None, "{bad}");
        }
    }

    /// A relay that misbehaves for `secs`: "silent" takes the connection and says nothing, "trickle" sends a byte every 300 ms,
    /// "mute" finishes the websocket handshake and then says nothing. "empty" is a working relay with nothing stored.
    fn bad_relay(kind: &'static str) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let Ok((mut stream, _)) = listener.accept() else { return };
            let end = Instant::now() + Duration::from_secs(4);
            match kind {
                "silent" => std::thread::sleep(Duration::from_secs(4)),
                "trickle" => {
                    while Instant::now() < end && stream.write_all(b"x").is_ok() {
                        std::thread::sleep(Duration::from_millis(300));
                    }
                }
                "empty" => {
                    let Ok(mut ws) = tungstenite::accept(stream) else { return };
                    let _ = ws.read();
                    let _ = ws.send(Message::text(r#"["EOSE","s"]"#));
                    std::thread::sleep(Duration::from_secs(1));
                }
                _ => {
                    let _ws = tungstenite::accept(stream);
                    std::thread::sleep(Duration::from_secs(4));
                }
            }
        });
        url
    }

    #[test]
    fn stalling_relays_hit_the_deadline() {
        let id = fixture_id();
        let events = seal(&id, "favorites", &favorites(3), 1766400000);
        for kind in ["silent", "trickle", "mute"] {
            let relays = vec![bad_relay(kind)];
            let t = Instant::now();
            let (got, answered) = fetch_within(&relays, &id, None, Duration::from_secs(1));
            assert_eq!((got.len(), answered.len()), (0, 0), "{kind}");
            assert!(t.elapsed() < Duration::from_millis(2000), "fetch {kind}: {:?}", t.elapsed());

            let relays = vec![bad_relay(kind)];
            let t = Instant::now();
            assert!(publish_within(&relays, &events, Duration::from_secs(1)).is_empty(), "{kind}");
            assert!(t.elapsed() < Duration::from_millis(2000), "publish {kind}: {:?}", t.elapsed());
        }
    }

    #[test]
    fn unresolvable_or_refused_relays_return_quickly() {
        let id = fixture_id();
        let relays = vec!["wss://nonexistent.invalid".to_string(), "ws://127.0.0.1:1".to_string(), "wss://".to_string()];
        let t = Instant::now();
        assert!(fetch_within(&relays, &id, None, Duration::from_secs(1)).1.is_empty());
        assert!(t.elapsed() < Duration::from_millis(3000), "{:?}", t.elapsed());
    }

    #[test]
    fn fetch_keeps_only_our_events() {
        let id = fixture_id();
        let ours = seal(&id, "favorites", &favorites(3), 1766400000);
        let foreign = seal(&Identity::generate(), "favorites", &favorites(1), 1766400000);
        let other_kind = EventBuilder::new(Kind::from(1), "hi").finalize(&id.keys).unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let sent: Vec<String> = [foreign, ours.clone(), vec![other_kind]].concat().iter().map(|e| serde_json::json!(["EVENT", "s", e]).to_string()).collect();
        std::thread::spawn(move || {
            let Ok(mut ws) = tungstenite::accept(listener.accept().unwrap().0) else { return };
            let _ = ws.read();
            for text in sent.into_iter().chain([r#"["EOSE","s"]"#.to_string()]) {
                let _ = ws.send(Message::text(text));
            }
            std::thread::sleep(Duration::from_secs(1));
        });
        let (got, answered) = fetch_within(std::slice::from_ref(&url), &id, None, Duration::from_secs(2));
        assert_eq!(answered, [url]);
        assert_eq!(got, ours);
    }

    #[test]
    fn publish_names_the_relays_that_took_it() {
        let id = fixture_id();
        let events = seal(&id, "favorites", &favorites(3), 1766400000);
        let relay = |accept: bool| {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("ws://{}", listener.local_addr().unwrap());
            std::thread::spawn(move || {
                let Ok(mut ws) = tungstenite::accept(listener.accept().unwrap().0) else { return };
                while let Ok(Message::Text(t)) = ws.read() {
                    let v: serde_json::Value = serde_json::from_str(t.as_str()).unwrap();
                    let _ = ws.send(Message::text(serde_json::json!(["OK", v[1]["id"], accept, ""]).to_string()));
                }
            });
            url
        };
        let good = relay(true);
        let relays = vec![relay(false), good.clone(), bad_relay("mute")];
        assert_eq!(publish_within(&relays, &events, Duration::from_secs(1)), [good]);
    }

    #[test]
    fn fetch_names_the_relays_that_answered() {
        let id = fixture_id();
        let good = bad_relay("empty");
        let relays = vec![bad_relay("mute"), good.clone(), "ws://127.0.0.1:1".to_string()];
        let (got, answered) = fetch_within(&relays, &id, None, Duration::from_secs(1));
        assert!(got.is_empty());
        assert_eq!(answered, [good]);
    }

    // Network: cargo test -- --ignored live_relay
    #[test]
    #[ignore]
    fn live_relay_roundtrip() {
        let id = Identity::generate();
        let relays: Vec<String> = DEFAULT_RELAYS.iter().map(|r| r.to_string()).collect();
        // random titles don't compress, so the sealed doc is over one 30 000 character part
        let mut rng = 12345u64;
        let mut next = || {
            rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            format!("{:016x}", rng)
        };
        let items: Vec<String> = (0..900)
            .map(|i| {
                format!(
                    r#"{{"id":"y:{i:06}","at":1766300000,"title":"{}{}{}","artist":"{}","duration":201.5,"album":null,"art":null}}"#,
                    next(),
                    next(),
                    next(),
                    next()
                )
            })
            .collect();
        let doc = format!(r#"{{"v":1,"set":{{"items":[{}],"gone":[]}}}}"#, items.join(","));
        let events = seal(&id, "favorites", &doc, std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs());
        assert!(events.len() >= 2, "{} parts", events.len());
        // as a sync runs it: fetch, then publish right after, then the next device fetches
        let t = Instant::now();
        let (_, answered) = fetch(&relays, &id);
        println!("first fetch: {answered:?} reached EOSE in {:?}", t.elapsed());
        let t = Instant::now();
        let accepted = publish(&relays, &events);
        println!("published to {accepted:?} in {:?}", t.elapsed());
        let t = Instant::now();
        let (got, again) = fetch(&relays, &id);
        println!("fetched {} events, {again:?} reached EOSE in {:?}", got.len(), t.elapsed());
        assert_eq!((answered, accepted, &again), (relays.clone(), relays.clone(), &relays));
        assert_eq!(open(&id, &got)["favorites"], doc);
    }

    #[test]
    fn a_clock_that_is_behind_still_gets_its_changes_kept() {
        let id = Identity::generate();
        let mut events = seal(&id, "favorites", &favorites(2), 2000);
        events.extend(seal(&id, "feedback", "{}", 1500));
        let mut forged = events[0].clone();
        forged.created_at = Timestamp::from_secs(9_999_999);
        events.push(forged);
        events.extend(seal(&Identity::generate(), "favorites", "{}", 5000));
        let got = Fetched { docs: BTreeMap::new(), answered: vec![], newest: newest(&id, &events) };
        assert_eq!((got.stamp(1700), got.stamp(2000), got.stamp(3000)), (2001, 2001, 3000));
    }

    #[test]
    fn an_address_that_stopped_answering_is_looked_up_again() {
        let at = ("localhost".to_string(), 9);
        found().insert(at.clone(), vec!["127.0.0.1:9".parse().unwrap()]);
        assert!(dial("ws://localhost:9", Duration::from_secs(1)).is_none());
        assert!(!found().contains_key(&at));
    }
}
