# Sync Between Devices over Encrypted Nostr: Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Keep liked songs, playlists and "not interested" feedback the same on every desktop and Android
device a person pairs, through encrypted Nostr relays, with no account and no Sonavelt server.

**Architecture:** A pure, tested merge core (`sync.rs` / `Sync.kt`) turns the library into documents of
last-writer-wins sets, diffs them against the last-synced snapshot, and merges remote documents in.
A thin Nostr layer (`relay.rs` / `Nostr.kt`) gzips, chunks, NIP-44-encrypts and signs documents as
kind 30078 events with opaque `d` tags, and talks to relays over blocking websockets on worker threads.
Desktop fetches on a worker, merges in `tick()`, then publishes on a worker; Android mirrors it in
coroutines.

**Tech Stack:** Rust: `nostr` 0.45 (features `std`, `nip44`, `os-rng`), `tungstenite` 0.30
(`rustls-tls-webpki-roots`), `qrcode` 0.15 (no default features), existing `flate2`, `serde_json`, `dirs`.
Android: secp256k1-kmp (ACINQ, JNI Android), OkHttp for websockets, zxing-android-embedded for scanning,
zxing core for drawing a QR, existing kotlinx.serialization.

**Spec:** `docs/superpowers/specs/2026-12-21-nostr-sync-design.md`

## Global Constraints

- Sync is off by default; with it off or every relay down the app behaves exactly as today.
- Never block the UI thread: network, crypto and disk via `App::spawn` + `Msg`, applied in `tick()`.
- Sync runs from `tick()`, so it also runs with the window closed to tray.
- No plaintext library data on relays, including tags: `d = hex(HMAC-SHA256(secret_key_bytes, "sonavelt:" + doc_name))[..32]`.
- The secret key lives only in `dirs::config_dir()/sonavelt/sync.json` (mode 0600 on unix) / Android `filesDir/sync.json`; never in `library.json` or backups.
- Event kind `30078`. Content = NIP-44 v2 encryption to the identity's own public key.
- Format `v: 1`. A doc with a higher `v` is left untouched; Settings shows "Update Sonavelt to keep syncing".
- Timestamps are unix seconds. On a tie between an add and a removal, the item stays.
- Local files (`l:` keys) are never sent; they stay where they are in the device's lists.
- New `Library` fields use `#[serde(default)]`; Android fields get defaults.
- New crates: state the reason in the commit body (AGENTS.md). Desktop TLS must stay on the `ring` provider already in the tree: `cargo tree -i aws-lc-rs` prints nothing.
- Copy: sentence case, no exclamation marks, no trailing period on labels and buttons; Phosphor icons only; colors from `theme.rs`.
- Before calling a task done: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` (Android tasks: `./gradlew testDebugUnitTest assembleDebug` in `android/`).

## Shared document format (the contract both platforms implement)

JSON, then gzip, then base64 (standard, padded), then split into parts of at most 30 000 base64 chars.
Each part's NIP-44 plaintext is `S1|<gen>|<i>|<n>|<slice>`, where `gen` is the first 16 hex chars of
SHA-256 of the full base64 text, `i` counts from 0, and `n` is the number of parts. Part `i` of a doc named `X`
has `d` tag of the name `X` when `i == 0`, else `X#i`. A doc is usable only when parts `0..n` are all
present with the same `gen`. Otherwise it counts as **absent**, never as empty. Per `d` tag a reader keeps the
event with the newest `created_at`; on a tie, the lowest event id (as NIP-01 relays do). A writer stamps its events
`max(now, newest of ours it fetched + 1)`, or relays refuse a device whose clock is behind the last writer's.

Doc names: `favorites`, `feedback`, `playlists`, `profile`, `recent`, `playlist:<id>`.

Adding a track source prefix requires a higher `v` so older clients cannot drop unfamiliar tracks.
When the playlist index cannot be read, hold all `playlist:<id>` documents too.

```
Track entry : {"id":"y:abc","at":1766300000,"title":"..","artist":"..","duration":201.5,"album":null,"art":null}
Plain entry : {"id":"phonk","at":1766300000}
Gone        : {"id":"y:abc","at":1766300100}
Set<E>      : {"items":[E...],"gone":[Gone...]}
favorites   : {"v":1,"set":Set<Track entry>}
feedback    : {"v":1,"unliked":Set<Track entry>,"hidden":Set<Plain>,"artists":Set<Plain>,"genres":Set<Plain>}
playlists   : {"v":1,"set":Set<{"id":"<pid>","at":t,"name":"Gym","pinned":false,"cover":null}>}
profile     : {"v":1,"name":{"value":"Sam","at":t},"picture":{"value":"<base64 of a 256 px square JPEG>","at":t}}
recent      : {"v":1,"set":Set<Track entry>}
playlist:<p>: {"v":1,"order_at":t,"order":["y:abc","y:def","y:abc #2"],"set":Set<Track entry>}
```

A playlist entry's id is the track key, plus ` #n` (a space, then `#n`) for its n-th repeat (n ≥ 2); the space keeps a radio URL ending in `#2` from reading as a repeat. Playlist ids are 16 random
hex chars.

**Set merge:** per id, take the latest add and the latest gone; the id is present when `add.at >= gone.at`.
For index entries, the add with the higher `at` supplies `name`/`pinned`/`cover`. Tombstones older than 90
days are dropped when a doc is written.

**Playlist order merge:** take `order` from the side with the higher `order_at` and keep the present ids,
then append the other side's present ids that are missing, in that side's order.

**Profile merge:** each field on its own, higher `at` wins, on a tie the greater value. A field that has
never synced on this device (`at` 0 in the snapshot) gives way to a non-empty one on the relays, so a device
that joins takes the profile already there. A profile with nothing in it is not published. When the profile
can't be read, the snapshot's is kept, so local edits still count as changes later.

**Fields an older Sonavelt drops:** an older build saves `library.json` without the fields it doesn't know. A synced
field missing from the file (not merely empty) is taken back from the snapshot at launch, or the gap would sync as a
removal. Any new synced library field needs the same (`restore_dropped`, `restoreDropped`).

**Recently played (`recent`):** `at` is when the song last started. The library only keeps an order (newest
first), so `diff` walks it from the oldest: a song whose synced `at` is below one under it was played again and
gets `max(now - rank, last + 1, gone.at)`. History from before it ever synced is stamped by rank (50, 49, …, at
least 1), so two old histories interleave under every real play. A removal is stamped `at + 1` of the play it
removes, so a later play elsewhere survives. After a merge the 50 newest items and 50 newest tombstones stay, by
`at` descending then id; age doesn't drop these tombstones. Not published while empty.

**Index rules applied after merging `playlists`:** (1) an id's effective add time is the higher of its
entry's `at` and the newest `at` in its `playlist:<id>` set, so songs added after a delete bring the playlist
back; (2) live entries with the same name fold into the one with the smallest id: the loser's set and order
merge into the winner's, and the loser gets `gone.at = loser's effective add time + 1` (rule 1's
time, so the loser's later songs can't bring it back).

**Tie-breaks (both platforms must match, or devices republish over each other):** two adds of one id
with the same `at`: the entry whose fields compare greater wins (track: title, artist, album, art,
duration in that order, null lowest; list entry: name, pinned, cover, false < true). Same `order_at`:
the side whose `order` list is greater element by element goes first. `diff` stamps a change to
something seen at `t` with `max(now, t + 1)`, and a re-add after a tombstone at `g` with `max(now, g)`,
so a device with a slow clock still overrides its own earlier state. An index tombstone is
stamped `max(now, effective + 1)`, where effective is rule 1's time (entry `at` or newest song). All string
comparisons and sorts use Unicode code point order (Rust `str` order; Kotlin must compare code points,
not UTF-16 units). Durations compare numerically, with `-0.0 == 0.0`. `doc_json` sorts `items` and `gone`
by id. A playlist the index tombstones keeps its list doc unchanged; the index decides it is gone.

## Review Focus

1. A relay returns events signed by another key, with a bad signature, or with an unexpected kind. They are ignored. (Task 3 test)
2. Only some parts of a chunked doc can be found. The doc counts as absent, and the merge removes nothing. (Task 3 test)
3. The library changes while a fetch is in flight. The merge runs in `tick()` against the current library, so the new change survives. (Task 6 test)
4. An add and a removal happen in the same second, or one device's clock is behind. On a tie, the item stays. (Task 2 test)
5. Data a device doesn't show (local files, pinned on Android, unknown future doc fields) is never tombstoned. (Task 2 and Task 8 tests)

---

### Task 1: Library: playlist ids and a failed-load flag

**Files:**
- Modify: `src/library.rs` (`Library` struct ~448, `load` ~564, `rename_playlist` ~625, tests module)

**Interfaces:**
- Produces: `Library.playlist_ids: BTreeMap<String, String>` (name → id, `#[serde(default)]`);
  `Library.load_failed: bool` (`#[serde(skip)]`, true when `library.json` existed but didn't parse);
  `pub fn new_playlist_id() -> String` (16 lowercase hex chars, from `nostr`'s `os-rng`, or
  `RandomState` + time if this task lands before the crate).

- [ ] **Step 1: Failing tests** `playlist_id_follows_rename` (insert "A" with id "x", `rename_playlist("A","B")` → `playlist_ids == {"B":"x"}`), `bad_library_sets_load_failed` (a `load_from(path)` helper on a garbage file returns default with `load_failed == true`; on a missing file `false`), `new_playlist_id_is_16_hex` (len 16, all hex, two calls differ).
- [ ] **Step 2: Run** `cargo test library::` and check that it fails to compile or the tests fail.
- [ ] **Step 3: Implement.** Factor `load()` into `load_from(&Path)` so it can be tested. `rename_playlist` moves the id the same way it moves `pinned` and `covers`.
- [ ] **Step 4: Run** `cargo test library::` and check that it passes.
- [ ] **Step 5: Commit** `Library: playlist ids that survive renames, and remember a failed load`.

### Task 2: Merge core (`src/sync.rs`)

**Files:**
- Create: `src/sync.rs` (declare `mod sync;` in `main.rs`)

**Interfaces:**
- Consumes: Task 1 fields.
- Produces:
  - Serde types matching the shared format: `Docs { favorites: Set<TrackEntry>, feedback: Feedback, index: Set<ListEntry>, lists: BTreeMap<String /*pid*/, ListDoc> }` plus `Set<E>`, `TrackEntry`, `PlainEntry`, `Gone`, `ListEntry`, `ListDoc { order_at, order, set }`. Each doc serializes to the exact JSON above; `Docs::doc_json(name) -> Option<String>` and `Docs::put_doc(name, &str) -> Result<(), Unsupported>` (an error when `v > 1`).
  - `pub fn view(lib: &mut Library, snapshot: &Docs) -> Docs`: the library as documents with no timestamps decided yet. It assigns missing playlist ids (`new_playlist_id`), drops ids for names that no longer exist, skips `l:` tracks, and copies from `snapshot` any field this platform doesn't model.
  - `pub fn diff(view: &Docs, snapshot: &Docs, now: u64) -> Docs`: keeps the snapshot's timestamps for unchanged ids, gives new ids `at = now`, tombstones ids that disappeared at `now`, sets `order_at = now` when the order changed, and bumps an index entry's `at` when its name, pinned flag or cover changed.
  - `pub fn merge(a: &Docs, b: &Docs) -> Docs`: the set merge, the order merge and the index rules above. Commutative.
  - `pub fn apply(merged: &Docs, lib: &mut Library)`: rewrites favorites, feedback lists, playlists, `pinned`, `covers` and `playlist_ids`, putting `l:` entries back at their old index (clamped to the length).
  - `pub fn removals(snapshot: &Docs, local: &Docs) -> usize`: track entries that `local` newly tombstones in favorites and playlists, plus every entry of a playlist whose index entry it newly tombstones. `pub fn needs_confirm(snapshot, local) -> bool`: true when that count is over 20, or when any list with at least 10 present entries in the snapshot loses more than half.
  - `pub fn fingerprint(lib: &Library) -> u64`: a `DefaultHasher` over favorites, playlists, pinned, covers and the four feedback lists.

- [ ] **Step 1: Failing tests**, each a few lines on hand-built `Docs`:
  - `set_merge_newer_wins` (add@5 vs gone@7 → absent; add@8 vs gone@7 → present)
  - `set_merge_tie_keeps_item` (add@7 vs gone@7 → present)
  - `merge_is_commutative` (`merge(a,b) == merge(b,a)` on a mixed case)
  - `diff_new_and_removed` (snapshot {a@1}, view {b} → a gone@100, b@100)
  - `diff_keeps_old_timestamps` (unchanged a keeps @1)
  - `repeats_are_kept` (playlist [x, x] → ids `y:x`, `y:x#2`; merge with itself keeps both; apply gives two entries)
  - `order_follows_newer_side` (A order [1,2,3]@5, B [3,1]@9 + B lacks 2 → [3,1,2])
  - `same_name_lists_fold` (index has "Gym" ids "b1" and "a1" → one live "Gym" with id "a1" holding both songs; "b1" gone at its at+1)
  - `songs_after_delete_bring_list_back` (index gone@10, playlist set has entry @12 → present)
  - `local_files_never_sent_and_stay_put` (playlist [l:/a, y:b] → view has only `y:b`; apply of merged [y:b, y:c] gives [l:/a, y:b, y:c])
  - `unmodelled_fields_copy_from_snapshot` (a snapshot index entry with `pinned: true` and a platform view that has no pins → diff doesn't bump `at`)
  - `mass_removal_needs_confirm` (21 favorites removed → true; 5 of 12 from one list → false; 7 of 12 → true)
  - `higher_version_is_unsupported` (`put_doc("favorites", r#"{"v":2,...}"#)` → `Err`)
  - `doc_json_matches_contract` (a favorites doc serializes to exactly the documented field names)
- [ ] **Step 2: Run** `cargo test sync::` and check that the tests fail.
- [ ] **Step 3: Implement** the interfaces above. Keep `sync.rs` free of IO.
- [ ] **Step 4: Run** `cargo test sync::` and check that it passes.
- [ ] **Step 5: Write** `src/sync_fixture.json`: a fixed secret key (hex), the `d` tags for `favorites`, `playlists` and `playlist:0123456789abcdef`, and three merge cases (`local`, `remote`, `expected`: `same_name_lists_fold`, `order_follows_newer_side`, `set_merge_tie_keeps_item`). Add the test `fixture_merge_cases` that runs them. Task 3 adds the encrypted part to the fixture.
- [ ] **Step 6: Commit** `Sync: documents, diff and merge for liked songs, playlists and feedback`.

### Task 3: Nostr events (`src/relay.rs`, codec half)

**Files:**
- Create: `src/relay.rs`
- Modify: `Cargo.toml` (`nostr = { version = "0.45", default-features = false, features = ["std", "nip44", "os-rng"] }`), `src/sync_fixture.json`

**Interfaces:**
- Consumes: `Docs::doc_json` / `put_doc` (Task 2).
- Produces:
  - `pub struct Identity { keys: nostr::Keys }` with `generate()`, `from_nsec(&str) -> Result<Self, String>`, `nsec() -> String`.
  - `pub fn d_tag(id: &Identity, name: &str) -> String` (the HMAC formula in Global Constraints).
  - `pub fn seal(id: &Identity, name: &str, json: &str, now: u64) -> Vec<nostr::Event>` (gzip → base64 → parts → NIP-44 → signed kind 30078 with the `d` tag).
  - `pub fn open(id: &Identity, events: &[nostr::Event]) -> BTreeMap<String /*doc name*/, String /*json*/>`. Keeps the newest event per `d`. Ignores events with a bad signature, another author or another kind. Resolves names by trying `favorites`, `feedback` and `playlists`, then `playlist:<id>` for each id in the decoded index. Returns only complete docs.

- [ ] **Step 1: Failing tests** `seal_open_roundtrip` (a favorites doc with 3 songs), `big_doc_splits_and_rejoins` (5 000 songs → more than one event → `open` gives the same json), `missing_part_means_absent` (drop one part → the doc is not in the map), `foreign_and_forged_events_ignored` (an event signed by another key, one with its content altered after signing, one of kind 1: all dropped), `d_tag_hides_names` (no tag contains "favorites", tags are deterministic, they match the fixture), `fixture_decrypts` (an event stored in the fixture opens to its json).
- [ ] **Step 2: Run** `cargo test relay::` and check that it fails.
- [ ] **Step 3: Implement.** Add one `sealed` event (kind 30078, from the fixture key, a small favorites doc) and its plaintext json to `src/sync_fixture.json`, so Android can prove it decrypts Rust output.
- [ ] **Step 4: Run** `cargo test relay::` and check that it passes. `cargo tree -i aws-lc-rs` prints nothing.
- [ ] **Step 5: Commit** with the body: "nostr: Schnorr signing, NIP-44 and event ids; no existing crate covers secp256k1 or ChaCha20".

### Task 4: Relay client (`src/relay.rs`, network half)

**Files:**
- Modify: `src/relay.rs`, `Cargo.toml` (`tungstenite = { version = "0.30", default-features = false, features = ["handshake", "rustls-tls-webpki-roots"] }`)

**Interfaces:**
- Produces:
  - `pub const DEFAULT_RELAYS: [&str; 3] = ["wss://nostr.mom", "wss://nos.lol", "wss://relay.primal.net"];` (swap any relay the live test shows rejecting kind 30078 or 40 KB events; relay.damus.io was swapped out for refusing a publish right after a fetch)
  - `pub fn fetch(relays: &[String], id: &Identity) -> (Vec<nostr::Event>, usize /*relays answered*/)`: per relay, in parallel (`std::thread::scope`), send `REQ` with `{"kinds":[30078],"authors":[pk]}` and read until `EOSE`, 10 s timeout, then `CLOSE`.
  - `pub fn publish(relays: &[String], events: &[nostr::Event]) -> usize /*relays that accepted all*/`: send `EVENT`s and wait for `OK true` per event, 10 s timeout.

- [ ] **Step 1: Failing test** `relay_messages` for the JSON framing helpers (`req_msg`, `parse_relay_msg` handling `EVENT`, `EOSE`, `OK`, `NOTICE` and garbage) with no network.
- [ ] **Step 2: Run** and check that it fails. **Step 3: Implement.** **Step 4: Run** and check that it passes.
- [ ] **Step 5: Live test** `#[ignore] live_relay_roundtrip`: a fresh identity seals a 40 KB doc, publishes it to `DEFAULT_RELAYS`, fetches it, and `open` returns it. Leave a comment: `cargo test -- --ignored live_relay`. Run it and expect each relay to answer.
- [ ] **Step 6: Commit**, body: "tungstenite: blocking websockets, matching the app's blocking ureq; no existing crate speaks websockets".

### Task 5: Sync state file and pairing link

**Files:**
- Modify: `src/sync.rs`

**Interfaces:**
- Produces: `pub struct SyncState { pub nsec: String, pub relays: Vec<String>, pub snapshot: Docs, pub last_sync: u64, pub last_full: u64, pub unsupported: bool }` (serde, default), `SyncState::load() -> Option<Self>` (None when the file is absent, meaning sync is off), `save(&self)` (write then rename, 0600 on unix behind `#[cfg(unix)]`), `SyncState::forget()` (deletes the file), `pub fn pair_uri(&self) -> String` = `sonavelt-sync:<nsec>?relay=<urlencoded>&relay=...`, `pub fn parse_pair(s: &str) -> Result<(String, Vec<String>), String>` (also takes a bare `nsec1...`, which gets the default relays).

- [ ] **Step 1: Failing tests** `pair_uri_roundtrip`, `bare_nsec_gets_default_relays`, `bad_pair_text_errors` (`"hello"` → Err), `library_json_has_no_key` (with a `SyncState` saved, serialize the `Library` and `backup_to` a temp file: neither contains `nsec`).
- [ ] **Step 2–4:** run and check that they fail, implement, run and check that they pass.
- [ ] **Step 5: Commit** `Sync: state file and pairing link`.

### Task 6: Desktop wiring (`src/main.rs`)

**Files:**
- Modify: `src/main.rs` (`enum Msg` ~127, `App` fields, `tick` ~1217, restore-backup handler ~2179), `src/sync.rs`

**Interfaces:**
- Consumes: Tasks 2–5.
- Produces: `Msg::SyncFetched(Result<(BTreeMap<String, String>, usize), String>)` and `Msg::SyncPublished(usize)`. `pub fn cycle(lib: &mut Library, st: &mut SyncState, remote: &Docs, now: u64, confirmed: bool) -> Cycle`, where `enum Cycle { Done { publish: Vec<String> /*doc names*/ }, Confirm(usize) }`. On `Done` it has applied the merge to `lib` and set `st.snapshot`. On `Confirm` it changes nothing.

- [ ] **Step 1: Failing tests in `sync.rs`** `cycle_keeps_change_made_during_fetch` (the library gains a song after the remote was fetched; `cycle` keeps it and lists `favorites` to publish), `cycle_asks_before_mass_removal` (snapshot has 30 favorites, the library has none → `Confirm(30)`, library untouched), `cycle_never_runs_on_failed_load` (`lib.load_failed` → `Done { publish: [] }` with nothing changed), `restore_resets_snapshot` (an empty snapshot plus a smaller restored library → union, nothing removed).
- [ ] **Step 2: Run** and check that they fail. **Step 3: Implement `cycle`:** `local = diff(view(lib, snapshot), snapshot, now)`. Unless `confirmed`, `needs_confirm` → `Confirm`. `merged = merge(local, remote)`. `apply`. Publish every doc whose merged json differs from the remote's (all docs when `now - last_full > 7 days`).
- [ ] **Step 4: Wire `tick`:** while `SyncState` is loaded, schedule a sync 3 s after launch, 5 s after `fingerprint` changes (check every 2 s), and every 5 min. Run `relay::fetch` + `open` on `spawn("sync", ...)`. On `SyncFetched`, run `cycle` on the UI thread, save the library and `SyncState`, then spawn `seal` + `publish`. When `put_doc` returns `Unsupported`, set `st.unsupported` and stop syncing that doc. "Restore backup" sets `st.snapshot = Docs::default()` before the next cycle. "Keep them" in the confirmation puts the snapshot's tombstoned entries back into the library and runs the cycle again; "Remove" runs it with `confirmed = true`.
- [ ] **Step 5: Confirmation window**, drawn like the existing "Restore backup" window: title "Remove {n} songs from all your devices?", buttons "Remove" and "Keep them".
- [ ] **Step 6: Run the full checks, commit** `Sync: run in the background and merge into the library`.

### Task 7: Settings > Sync, QR and docs

**Files:**
- Modify: `src/main.rs` (Settings, using the existing `row` helper at ~6217), `Cargo.toml` (`qrcode = { version = "0.15", default-features = false }`), `ROADMAP.md`, `PRIVACY.md`, `AGENTS.md`

- [ ] **Step 1: Settings section "Sync"**, description "Keep your liked songs and playlists the same on all your devices. Encrypted, no account".
  - When off: "Turn on sync" (creates an `Identity` and a `SyncState` with `DEFAULT_RELAYS`) and "Join from another device" (a text field for the link or key, then `parse_pair`).
  - When on: the status line ("Synced 2 min ago", "Waiting for a connection", "1 of 3 relays not answering", or "Update Sonavelt to keep syncing"), "Add a device" (the QR of `pair_uri` drawn with painter rects in `theme::TEXT` on the page background, plus "Copy key"), the relay list (editable, one per line), and "Turn off sync" (`SyncState::forget`).
- [ ] **Step 2: Docs.**
  - ROADMAP *Not planned*: "Accounts, or anything that needs a Sonavelt server. Sync between your devices is optional, encrypted, and goes through public Nostr relays".
  - ROADMAP: add a *Next* entry.
  - PRIVACY: add a table row: Nostr relays you sync through | sync is on | an anonymous public key, when and how much you sync, encrypted data they can't read, your IP address.
  - AGENTS table: add `src/sync.rs` and `src/relay.rs`.
- [ ] **Step 3: Run the app.** Turn sync on, pair a second profile (`XDG_CONFIG_HOME=/tmp/s2 cargo run --release`), like a song in one and see it arrive in the other within about 5 min. Take a screenshot of Settings > Sync.
- [ ] **Step 4: Run the full checks, commit** `Settings: Sync section, pairing QR; roadmap and privacy notes`, with the body: "qrcode: draws the pairing code; nothing in the tree encodes QR".

### Task 8: Android merge core and format (`Sync.kt`)

**Files:**
- Create: `android/app/src/main/java/app/sonavelt/Sync.kt`, `android/app/src/test/java/app/sonavelt/SyncTest.kt`
- Modify: `Model.kt` (`Library.playlistIds: MutableMap<String, String> = TreeMap()`, `Library.pinned: MutableSet<String> = mutableSetOf()`, kept only to republish what desktop sends, with no UI)

**Interfaces:**
- Produces: a Kotlin port of Task 2 with the same names in camelCase (`view`, `diff`, `merge`, `apply`, `removals`, `needsConfirm`, `fingerprint`, `cycle`), and kotlinx-serializable classes that emit the shared JSON exactly (`@SerialName` where the Kotlin names differ).

- [ ] **Step 1: Failing tests:**
  - port the Task 2 and Task 6 test names
  - `fixtureMergeCases`: reads `File("../../src/sync_fixture.json")` and expects the same results as Rust
  - `pinnedSurvivesAndroidRoundTrip`: a desktop index with `pinned: true` goes through view → diff → merge → apply → view and stays `true`
- [ ] **Step 2–4:** run `./gradlew testDebugUnitTest` and check that it fails, implement, then check that it passes.
- [ ] **Step 5: Commit** `Android: sync documents and merge, matching desktop`.

### Task 9: Android Nostr codec and relay client (`Nostr.kt`)

**Files:**
- Create: `android/app/src/main/java/app/sonavelt/Nostr.kt`, `android/app/src/test/java/app/sonavelt/NostrTest.kt`
- Modify: `android/app/build.gradle.kts` (secp256k1-kmp JNI Android, plus its JVM variant for unit tests; OkHttp)

**Interfaces:**
- Produces: `Identity` (`generate`, `fromNsec`, `nsec`), `dTag`, `seal`, `open`, `fetch`, `publish`, `DEFAULT_RELAYS`, each the same as Tasks 3–4. NIP-44 v2 written by hand: secp256k1 ECDH (x only) → HKDF-SHA256 (`javax.crypto.Mac`) → ChaCha20 in pure Kotlin (RFC 8439 block function) → HMAC-SHA256, plus padding as in the NIP.

- [ ] **Step 1: Failing tests:**
  - `nip44OfficialVectors`: the first five `valid.encrypt_decrypt` cases and the `valid.calc_padded_len` cases from the official nip44.vectors.json (paulmillr/nip44), copied into `src/test/resources/nip44.json`
  - `decryptsRustFixture`: opens the `sealed` event from `sync_fixture.json`
  - `dTagMatchesRust`
  - `sealOpenRoundtrip`, `missingPartMeansAbsent`, `forgedEventIgnored`
- [ ] **Step 2–4:** run and check that they fail, implement, then check that they pass.
- [ ] **Step 5: Commit**, with the body stating why each library is needed: secp256k1 for Schnorr signatures and ECDH, OkHttp for websockets, since Android has neither built in.

### Task 10: Android wiring and Settings

**Files:**
- Modify: `AppState.kt` (`changed()` / `saveNow()` ~228, startup, the restore path if one exists), `Screens.kt` (Settings), `build.gradle.kts` (zxing-android-embedded, which needs no Google Play services)

- [ ] **Step 1: Triggers:** sync when the app comes to the foreground and 5 s after `changed()`, on `Dispatchers.IO`, with the merge applied on the main thread. This uses the same `cycle`, confirmation window and copy as desktop.
- [ ] **Step 2: Settings > Sync** with the same rows and copy as Task 7. "Join from another device" opens the zxing scanner (with the camera permission requested at that moment) or takes pasted text. "Add a device" shows the QR (zxing core `QRCodeWriter`) plus "Copy key".
- [ ] **Step 3: End-to-end on a device:** pair the phone to the desktop by QR. Like a song on the phone using mobile data, then open the desktop and see it in Liked songs. Rename a playlist on desktop and see the rename on the phone. Take a screenshot of each Settings screen.
- [ ] **Step 4: Run the full checks on both platforms, commit** `Android: Sync settings, pairing by QR, background merge`.
