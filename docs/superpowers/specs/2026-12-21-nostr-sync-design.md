# Sync between devices over encrypted Nostr

Status: design, awaiting approval. Date: 2026-12-21.

## Intent

Sonavelt should keep the same library on your PC and your phone, including when they are on different
networks and when one of them is off, without an account, without Google and without a Sonavelt server.
No other player offers that combination (Koda, Grayjay and the rest need an account or don't sync), and
this is the first step of a larger plan: sync, then deeper YouTube Music, then a YouTube video mode.

The maintainer mostly listens to music, on desktop and Android. Success: like a song on the phone on mobile
data, open Sonavelt on the PC later, and the song is in Liked songs, with no setup beyond pairing once.

## Goals

- Sync **liked songs, playlists (with pinned state and custom covers) and "not interested" feedback**
  (`Feedback.unliked`, `hidden`, `hidden_artists`, `hidden_genres`) between any number of devices:
  desktop (Linux, Windows) and Android, in any mix.
- Works across networks and while the other device is off: changes wait on Nostr relays.
- Everything the relays store is end-to-end encrypted. Relays never see song titles, playlist names or
  any other library content.
- Off by default. The app works exactly as today when sync is off or every relay is down.
- Pairing a device takes one step: scan a QR code (or paste a key).
- Edits on two devices while apart merge without losing either side's changes.

## Non-goals (this version)

- Settings, shortcuts, volume, EQ: per device on purpose (a phone and a PC want different ones).
- Downloads, offline files, local music files (`Source::Local` / `l:` tracks: paths differ per device).
  A playlist entry that is a local file stays on the device it came from and is not sent.
- Play counts, history (`recent`, `plays`, `listened`), queue and resume position. "Continue on the other
  device" is a good later feature, not this one.
- Background sync on Android while the app is closed.
- Deeper YouTube Music and the video mode (later projects).

## Anti-goals (failure even if it works)

- Anything that reads as an account: no sign-up, no email, no username, no "log in".
- Any plaintext library data on a relay, including in tags. Playlist names in a `d` tag count as a leak.
- The secret key ending up in `library.json` or in backup files (people share backups).
- Sync breaking or slowing the app: no UI-thread network work, no startup delay, no error dialogs when
  relays are unreachable (a quiet status line in Settings is enough).
- A sync bug that deletes a user's library. Merges may duplicate; they must never silently drop.

## Constraints

- AGENTS.md: no blocking the UI thread (`App::spawn` + `Msg`); `tick()` runs when the window is hidden
  or closed; `Library`/`Settings` fields need `#[serde(default)]`; paths from `dirs`; new crates need a
  stated reason; platform code behind `cfg` modules.
- ROADMAP lists "Accounts, cloud sync or anything that needs a Sonavelt server" as not planned. Sync over
  public relays needs no Sonavelt server, but the line must be revised in the same change, and
  PRIVACY.md gains a row for the relays (what they receive: an opaque public key, timestamps, sizes,
  encrypted blobs, the device's IP address).
- Desktop has no async runtime and uses blocking `ureq` 2. Keep it that way: blocking websockets on a
  worker thread.
- Android (`minSdk 28`, Kotlin, kotlinx.serialization) must speak the exact same format. Desktop
  serializes `Source` as an enum (`{"YouTube":"id"}`); Android stores `src: "y:id"`. The sync format uses
  the `Track::key()` string form (`y:<id>`, `r:<url>`), so track storage in neither app's library file
  changes. (The library does gain one defaulted field, playlist ids, below.)
- Nostr relays cap event size (often 64 to 512 KB) and may delete old events.

## Approaches considered

1. **Encrypted Nostr (picked).** Encrypted events on several public relays. Works away from home and while
   the other device is off, nothing to install, no Sonavelt server. Costs: new crypto and websocket
   dependencies on both platforms; large libraries must be split into several events; relays are run by
   volunteers and can drop data, so the app re-publishes.
2. **Direct device-to-device (iroh).** Nothing stored anywhere, but both devices must be online at the same
   time, so a phone away from home with the PC off gets nothing. Rejected: fails the main use case.
3. **A folder the user already syncs (Syncthing, Dropbox).** No network code, but requires a third-party
   tool on every device and is clumsy on Android. Rejected: not "pair once and forget".

The maintainer picked encrypted Nostr after asking about privacy; the privacy answer above (metadata
only, content encrypted, the key is the single secret) is part of what was agreed.

## Design

### Identity and key

- One secp256k1 key pair is the sync identity, shared by all of the user's devices. It is created by the
  first device that turns sync on.
- Stored outside the library, in its own file: desktop `dirs::config_dir()/sonavelt/sync.json`
  (permissions 0600 on Linux), Android app-private storage (wrapping with Android Keystore is the
  builder's call). Never written to `library.json` or a backup.
- The sync file also holds the relay list and the last-synced snapshot (below).

### Pairing

- Desktop Settings > Sync: "Turn on sync" creates the key. "Add a device" shows a QR code with a
  `sonavelt-sync:` URI holding the secret key (nsec) and the relay list, plus "Copy key" for pasting.
- Android: "Join from another device" scans the QR (a scanner that works without Google Play services,
  since many privacy-minded users run de-Googled phones) or takes a pasted key. Android can also be the
  first device and show its own key as text/QR for another phone or desktop to join.
- "Turn off sync" on a device forgets the key there and keeps the local library as it is.

### Event format

- NIP-78 application data: kind `30078` (parameterized replaceable), so each relay keeps only the
  newest event per `(pubkey, kind, d)`.
- `d` tags are opaque: `hex(HMAC-SHA256(secret, "sonavelt:" + doc_name))`, truncated to 32 hex chars. A
  relay sees how many documents exist, not what they are.
- Content: NIP-44 v2 encryption to the identity's own public key, of the gzipped (flate2 on desktop)
  JSON document. NIP-44 is chosen over a home-made scheme because it has published test vectors, which
  both implementations must pass; that is how Rust and Kotlin are kept compatible.
- Documents:
  - `favorites`: liked songs.
  - `feedback`: unliked, hidden, hidden artists, hidden genres.
  - `playlists`: the index (names, pinned flag, cover URL, and which `playlist:<id>` docs exist).
  - `playlist:<id>`: one per playlist, its tracks. `id` is random, created with the playlist, so a rename
    is a change to the index, not a new document. Both apps key playlists by name today, so the id lives
    in the library as a new defaulted field, `playlist_ids: name -> id` (desktop `Library`, Android
    `Library`), filled in for existing playlists on first load. Every rename path moves the id with the
    name; delete removes it.
  - A document over ~48 KB after compression is split into numbered parts (`favorites#1`, ...). Most
    libraries never hit this.
- Every document carries a format `version` field. A device that sees a higher version than it knows
  leaves that document alone and shows "Update Sonavelt to keep syncing".

### Merging

- Each item (a track in favorites or a playlist, a feedback entry, a playlist in the index) has
  `added_at`, and removed items stay as tombstones `{key, removed_at}` for 90 days.
- Changes are found by **comparing the library with the last-synced snapshot** stored in `sync.json`,
  not by hooking every mutation site (main.rs saves the library from dozens of places). Anything new
  gets `added_at = now`; anything missing gets a tombstone.
- Merge of a remote document into local: union by item key, the newer of `added_at` / `removed_at` wins.
  Playlist order follows the side that changed most recently, with items only the other side has
  appended at the end. Ties keep the item (prefer duplicates over loss).
- Repeats in a playlist are kept: an entry's identity is `(track key, occurrence number)`, so a song
  added twice stays twice and union never collapses repeats.
- Joining with an existing library: playlists with the same name on both devices merge into one
  (union of their entries). Liked songs and feedback merge by key. The first join never removes
  anything: the joining device starts with an empty snapshot, so nothing on either side looks deleted.
- Guards against deletions nobody meant:
  - A library that failed to load (fallback to defaults) never syncs until it has loaded properly.
  - "Restore backup" and any other wholesale replacement of the library reset the snapshot, so the
    restored library merges into the synced one instead of deleting what the backup lacks.
  - If one sync would remove more than 20 items, or more than half of a list, the device asks once
    before publishing: "Remove 143 songs from all your devices?" with "Remove" and "Keep them". Keep
    re-adds them as new items.
- After merging, the device writes the merged library locally and publishes any document whose merged
  content differs from what the relays had.

### When it runs

- On launch, a few seconds after the library changes (debounced, ~5 s), and every few minutes while the
  app runs (desktop: also while the window is closed to tray, from `tick()`). On Android: when the app
  comes to the foreground and after changes.
- All network work on a worker (`App::spawn` on desktop, a coroutine on Android). Results come back as
  a `Msg` and are applied in `tick()`.
- Publish to every configured relay; read from all and take the newest per document. Re-publish all
  documents about once a week so relays that prune old events keep a copy.

### Relays

- A short default list of large public relays (the builder verifies they accept kind 30078 and events of
  the needed size, with a live `#[ignore]` test). Editable in Settings > Sync.
- Status line in Settings > Sync: "Synced 2 min ago", "Waiting for a connection", "1 of 3 relays not
  answering". No toasts or dialogs for routine failures.

### UI copy (sentence case, no exclamation marks)

- Android has no pinning today. It stores and republishes the pinned flag it receives, so pinning made
  on desktop survives, but gets no pinning UI in this version.
- Settings > Sync section: "Sync", "Keep your liked songs and playlists the same on all your devices.
  Encrypted, no account." Buttons: "Turn on sync", "Add a device", "Join from another device",
  "Turn off sync". Phosphor icons only.

## Decided

- Encrypted Nostr, NIP-78 + NIP-44, own public key as recipient.
- What syncs: liked songs, playlists (pinned, covers), not-interested feedback. Nothing else.
- Off by default; works from anywhere; pairing by QR or pasted key.
- Desktop and Android both, same format.

## Calls made while writing this (check these)

- Playlist ids stored in the library file as a new defaulted field.
- Same-name playlists merge on first join.
- Repeated songs in a playlist are kept.
- A one-time confirmation before a sync removes more than 20 items or half a list; restore resets the
  snapshot.
- Android keeps pinned state without adding pinning UI.
- What syncs: liked songs, playlists, not-interested feedback (proposed, not objected to).
- Secret key in its own file, never in the library or backups.

## Left to the builder

- Crates and Kotlin libraries (for example the `nostr` core crate vs. hand-rolled secp256k1 + NIP-44 on
  top of a blocking websocket crate; Quartz or secp256k1-kmp on Android), with the reason stated per
  AGENTS.md.
- Default relay list, exact intervals, tombstone lifetime, part size.
- The QR generator on desktop and scanner on Android.
- Whether desktop and Android ship in the same release or desktop first.
- Exact layout of the Settings section, following the existing Settings rows.
