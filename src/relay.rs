//! Nostr events for synced documents: gzip, base64, parts, NIP-44 to our own key, kind 30078.
#![allow(dead_code)] // wired up by the sync loop in a later task

use crate::sync::Docs;
use base64::Engine as _;
use nostr::nips::nip19::{FromBech32, ToBech32};
use nostr::nips::nip44;
use nostr::prelude::{Event, EventBuilder, FinalizeEvent, Keys, Kind, Tag, Timestamp};
use std::collections::BTreeMap;
use std::io::{Read, Write};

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

pub fn open(id: &Identity, events: &[Event]) -> BTreeMap<String, String> {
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
    for name in ["favorites", "feedback", "playlists"] {
        if let Some(json) = open_doc(id, &newest, name) {
            docs.insert(name.to_string(), json);
        }
    }
    let mut index = Docs::default();
    if docs.get("playlists").is_some_and(|j| index.put_doc("playlists", j).is_ok()) {
        let ids = index.index.items.iter().map(|e| &e.id).chain(index.index.gone.iter().map(|g| &g.id));
        for pid in ids {
            let name = format!("playlist:{pid}");
            if let Some(json) = open_doc(id, &newest, &name) {
                docs.insert(name, json);
            }
        }
    }
    docs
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
}
