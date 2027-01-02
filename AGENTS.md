# Instructions for AI coding agents

Read this before changing anything. It is the short version of how this codebase works and what
a good change looks like here. Humans: [CONTRIBUTING.md](CONTRIBUTING.md) has the same rules
with more context.

## The project

Sonavelt is a native app for YouTube and music on Linux, Windows and macOS (a beta, for Apple's own chips), in Rust, with two sides that never mix. The music side
plays songs from YouTube (through `yt-dlp`), internet radio (radio-browser.info) and local files, with synced lyrics (LRCLIB).
The YouTube side is for watching videos, with pages, history and a player of its own. Both sync between devices, encrypted, without an account. The UI is immediate-mode
[egui](https://github.com/emilk/egui) 0.36 on eframe with the OpenGL (`glow`) backend. Audio is
decoded by an `ffmpeg` child process and played through `cpal`.

## Commands

```bash
cargo build --release                        # build; the binary is target/release/sonavelt
cargo run --release                          # run it
cargo fmt --check                            # formatting (max_width 160, see rustfmt.toml)
cargo clippy --all-targets -- -D warnings    # lints, must be clean
cargo test                                   # fast offline tests
cargo test -- --ignored                      # live tests: network, sound device, yt-dlp, GitHub
```

CI runs fmt, clippy, `cargo test` and a release build on every pull request. Run all four
before you say a change is done. The ignored tests need `ffmpeg`, `yt-dlp` and a sound device;
run them when you touch `audio.rs`, `sources.rs` or `updater.rs`.

## Where things live

| File | What it owns |
|---|---|
| `src/main.rs` | `App` state, every view, the dock, widgets, styling, and the window loop in `main()` |
| `src/audio.rs` | `Engine`: ffmpeg reader thread, buffer, cpal callback, position, levels |
| `src/sources.rs` | Local scan and tags, YouTube search/stream/download, radio directory and on-air song, lyrics, albums for you and artist photos (Deezer; an album's songs from YouTube Music when opened) |
| `src/align.rs` | Lyrics lined up with the upload by sound: the recording and the upload compared by when they get louder, for slowed edits and videos with intros (kept in `~/.cache/sonavelt/lyric-fit.json`) |
| `src/artist.rs` | An artist's page: their photo in the page's color, their albums on a shelf (yours, then the others from Deezer), and the open one's songs in its cover's color |
| `src/discover.rs` | Discover pages: your artists (also from before your history begins, by the play counts) and ones like them, a search for any artist, new songs picked for you, and albums by the artists you play |
| `src/tour.rs` | The first-run tour: a dimmed window with a light on one place at a time (`App::marks`) and a card beside it; started again from Settings > General. Those who don't get it see its light once on the button that switches sides |
| `src/edge.rs` | The window's edge on Windows: the buttons in the corner, the strip to move it by, and resizing |
| `src/eq.rs` | The equalizer: ten bands or free points, and a correction for your headphones (AutoEq), run on the samples in the audio callback so changes are heard at once, kept as loud as without it, with a limiter for the peaks; and its window |
| `src/ear.rs` | Tune by ear: the questions, and the curve the answers make |
| `src/output.rs` | What the sound comes out of (`pactl` on Linux), so each output keeps its own equalizer |
| `src/words.rs` | Lyrics word by word: LRCLIB's word timings, checked against the lines timed by hand before they're used, and drawing a line partly sung |
| `src/empty.rs` | Empty places: the small moving scenes, without words, and the next-step buttons a page shows when there is nothing on it or it couldn't be read |
| `src/recommend.rs` | Home page picks: seed scoring, YouTube Mix fetch, ranking, cache (`~/.cache/sonavelt/home.json`); the similar songs that follow the queue |
| `src/library.rs` | `Track`, `Library` (saved to `~/.config/sonavelt/library.json`), `Settings` |
| `src/single.rs` | One running copy at a time: a second launch shows the first one's window and quits |
| `src/sync.rs` | Sync between devices: the library as timestamped sets, diff and merge, the sync cycle, the key and relays (saved to `~/.config/sonavelt/sync.json`, never in the library or backups) and the pairing link |
| `src/elsewhere.rs` | Continue on another device: the queue and place of the device heard last, a sync document of its own, and its line on Home |
| `src/relay.rs` | Nostr for sync: the key, sealing docs (gzip, NIP-44 to our own key, hashed `d` tags, kind 30078), and fetching and publishing on the relays over websockets |
| `src/art.rs` | Artwork workers, disk cache, textures, 4×4 color grid, eviction |
| `src/viz.rs` | Aura and blurred-cover backgrounds, palettes, the playing equalizer, fallback covers |
| `src/tube.rs` | The YouTube side: which side is showing (`Side`), a video's page and player, its place and its sound (an `Engine` of its own, so the queue is never touched) |
| `src/youtube.rs` | YouTube's own website, asked signed out: search, a video's page, channels, comments, the Home topics |
| `src/clips.rs` | The YouTube side's lists: cards, Home, search and Subscriptions |
| `src/channel.rs` | A channel's page: who it is, its Home, videos, playlists and posts, a search in it, and its About window |
| `src/history.rs` | The YouTube side's history: by day, with Shorts on a line of their own, a search, clearing and pausing |
| `src/when.rs` | Days by the clock of this place, and reading times as YouTube and Google write them |
| `src/listens.rs` | ListenBrainz, off until its token is pasted: what counts as a listen, sending it, and what waits for a connection (`~/.config/sonavelt/listenbrainz.json`) |
| `src/subsonic.rs` | Your own music server (Navidrome, or another with the Subsonic API): signing in, its songs beside the ones in your music folder (`~/.cache/sonavelt/server-songs.json`), and its streams and covers; the sign-in is in `~/.config/sonavelt/subsonic.json`, never in the library or backups |
| `src/lists.rs` | Playlists of videos: their pages (also Watch later and Liked videos), saving to them, playing them through, and the import window |
| `src/side.rs` | The YouTube side's sidebar: places, yours, playlists and channels; full, folded to icons, or sliding out over a video |
| `src/takeout.rs` | Reading what you kept elsewhere: Google Takeout, FreeTube, NewPipe, LibreTube, Invidious and OPML files |
| `src/channels.rs` | New videos of the channels you subscribed to (`~/.cache/sonavelt/new-videos.json`) |
| `src/comments.rs` | The comments under a video, to read |
| `src/live.rs` | A live stream fetched piece by piece for ffmpeg, which would ask for its whole list, up to an hour of it, again every second |
| `src/subtitles.rs` | A video's subtitles: reading them, and which belong to a moment |
| `src/video.rs` | The picture of a video: a second ffmpeg decodes it, and the sound is the clock |
| `src/outside.rs` | Addresses others chose (a station's stream, logo and website): web addresses only, and never into the user's own network |
| `src/pieces.rs` | A video's address fetched in pieces, which YouTube sends much faster than a whole one, and some seconds ahead of ffmpeg, so the picture outlasts a short dropout as the sound does |
| `src/awake.rs` | Keeps the screen on while a video plays |
| `src/rtl.rs` | Arabic and Hebrew in reading order, which egui doesn't do |
| `src/icon.rs` | The icons' names, written with `assets/fonts/Icons.ttf` by `packaging/icons.py` |
| `src/theme.rs` | Colors and font families. All UI colors come from here |
| `src/logo.rs` | The logo, drawn from distance fields at any size |
| `src/picker.rs` | The desktop's open-file dialog (XDG portal on Linux, the common dialog on Windows), for the profile picture |
| `src/tray.rs` | Tray: StatusNotifierItem (ksni) on Linux, tray-icon on its own message thread on Windows; `TrayCmd` is also the command channel for the media controls |
| `src/mpris.rs` | Media controls for media keys, lock screen and desktop widgets: MPRIS over D-Bus on Linux (zbus), System Media Transport Controls on Windows |
| `src/discord.rs` | Discord Rich Presence over Discord's local IPC socket (any client: Discord, Vesktop, Flatpak/Snap), off unless enabled in Settings |
| `src/tools.rs` | Finding ffmpeg, yt-dlp and deno (also when installed after launch), and downloading them, SHA-256 checked (yt-dlp's list by its signature too), on request; the downloaded yt-dlp is kept current once a day |
| `src/updater.rs` | GitHub release check, download, validation and swap; release notes and this build's `CHANGELOG.md` lines for Notifications |
| `packaging/appimage.sh` | Packs the release build into the AppImage; the Release workflow runs it |
| `packaging/macos.sh` | Packs the release build into `Sonavelt.app`, on a Mac; the Release workflow runs it |
| `build.rs` | Writes the Windows .exe icon from `logo.rs` and embeds it (winresource) |
| `bucket/sonavelt.json` | The Scoop manifest (Windows installs). The Release workflow updates its version, URL and hash |
| `winget/` | The first winget manifests, for the one-time submission to `microsoft/winget-pkgs`; later versions are submitted by the Release workflow's `winget` job |
| `android/` | The Android app (Kotlin, Compose, Media3), GPLv3. Its own README; ports the logic above and shares the version in `Cargo.toml` |
| `site/` | The website (one static page). `site/build.sh` adds the app's fonts; `.github/workflows/pages.yml` publishes it to GitHub Pages |

## Rules that keep this codebase working

**Threads**
- Never block the UI thread. Network, process and disk work goes through `App::spawn`, which
  runs a closure on a thread and sends a `Msg` back; `tick()` applies it.
- `tick()` runs from `eframe::App::logic`, which also runs while the window is hidden and in
  `App::background()` after the window is closed. Keep playback logic there, not in `ui()`.

**Window lifetime**
- Closing the window doesn't end the app when a tray is present: `main()` loops, `App` outlives
  each window, and `attach()` rebinds everything tied to an egui context. Textures belong to
  one context: anything holding a `TextureHandle` must be recreated in `attach()`.
- Wayland can't hide windows (`ViewportCommand::Visible(false)` does nothing there). Don't build
  features on hiding.

**YouTube**
- Streaming uses the `visionos` client (`FAST_CLIENT`), which skips a 5-second ad wait. If you
  change yt-dlp arguments, re-run `cargo test -- --ignored stream` and check the time it prints.
- Asked too often, YouTube refuses for a while ("confirm you're not a bot"). Ask less, share answers (`player_answer`),
  fall back to yt-dlp, and say it plainly. Don't disguise the app or change its session to get around it.
- A live stream comes in pieces (HLS), its sound and picture apart. Both carry the broadcast's clock: `Engine::position` is that time while it's
  live, and the picture is decoded from there. No seeking, speed or kept place, but it can be paused and go back to live; `Watch::live` tells.
- Videos are never mixed into the music: no video in Home, the queue or the picks, and no song in the feed.
- yt-dlp always runs with its working directory set to the cache folder; interrupted downloads
  leave fragment files behind otherwise.
- Only complete downloads become cache files (`*.part` is renamed on success).

**Windows**
- CI builds and tests on Windows too. Platform code sits behind `#[cfg(...)]` in its own module, with
  a do-nothing stub elsewhere, so `main.rs` stays almost free of cfgs. The desktop entry is
  Linux-only; the tray and media controls exist on both.
- On Windows the system's title bar is left out and the app draws the window's edge itself (`edge.rs`): keep the top 32 px free of anything
  to click there (`edge::ROOM`). On Windows 11 the line around the window takes the color of the background (`color_title_bar`).
- Start ffmpeg and yt-dlp with `sources::tool()`, never `Command::new`: it keeps a console window
  from flashing up on Windows.
- Paths come from `dirs`; never hard-code `~/.config` or `/`.

**macOS**
- A beta, built and tested only on GitHub's Macs. No tray or media keys, so closing the window quits. Cmd-Q ends the program without going back
  to `main()`: what has to happen before it ends goes in `App::leave()`.
- The app is a folder signed as a whole (`packaging/macos.sh`), without an Apple account, so an update swaps all of it (`updater::swap_app`).

**Data and compatibility**
- `Library` and `Settings` use `#[serde(default)]`. New fields need a default so existing
  libraries keep loading. Never rename or remove a saved field without a migration.
- `updater::REPO` and `updater::ASSET` (one per platform) are what every installed copy looks for. Changing them
  breaks updates for everyone already installed.

**Dependencies**
- Prefer what's already here (egui, ureq 2, image, serde, dirs). A new crate needs a reason the
  existing ones can't cover, stated in the PR.

## Style

- Match the surrounding code: naming, idioms, density.
- Comments explain *why*, in one line, only where the code can't. No comments that restate code.
- Keep diffs small and on-topic. No drive-by refactors, renames or reformatting in a feature PR.
- Put a test next to new non-trivial logic (parsing, ordering, state rules), in the same file's
  `#[cfg(test)] mod tests`. Live tests go behind `#[ignore]` with a comment saying how to run them.

## UI and copy

The look is deliberate. Keep it.

- Colors only from `theme.rs`. The accent is dynamic (`self.aura.accent`, from the cover art). Don't
  hard-code a second accent. Playback modes that are on (shuffle, repeat) use `ON`.
- Icons are Lucide (`icon.rs`, written by `packaging/icons.py`: add one there), 16 to 19 px, colored with a text color; solid marks and logos are Phosphor's. No emoji
  anywhere in the interface.
- Fonts: Bricolage Grotesque for the interface, with `semibold()` for page and section titles;
  Instrument Serif (`serif()`) only for the Now playing title, lyrics (on Android both are SemiBold instead, for reading at phone sizes), section headings (`home::section`), tour card titles; the wordmark beside the logo is `semibold()`; DM Mono
  (`FontId::monospace`) for key labels and small technical figures. Times use the interface font.
- Layout: sidebar (places, Discover, then Your library), the page with its top bar (profile, notices,
  Settings), and the queue panel, in one flat window; Now playing takes the whole window: the sidebar and queue are a darker tint
  with a hairline edge, the player is a full-width strip. No floating boxes around regions.
  Collection pages open with `cover_header`, an artist's with their photo (`artist.rs`); song lists have no column header.
- The YouTube side has a plain background, without the cover's colors; red (`VIDEO_RED`) only for the time bar and the mark on
  the switch, `LINK_BLUE` for links and new videos. The button beside the wordmark shows the side you're on.
- People choose what they use: both sides, only music or only YouTube (`Settings::sides`, asked once, and which one opens first). A side that isn't used is out of
  sight and does nothing: ask `music()` or `youtube()` before showing, loading or playing anything of it.
- A heart keeps an album, a mix or a playlist; a plus adds songs or makes something new. Both are icons without words.
- Other scripts and newer emoji have fonts of their own in `assets/fonts`, only the characters the main ones lack: Arabic, European
  (Greek, Cyrillic), Hebrew, Thai, Devanagari, Emoji and Symbols, and on Linux, where the system may have none, also EastAsian and one each for
  Bengali, Gujarati, Gurmukhi, Tamil, Telugu, Kannada, Malayalam, Sinhala, Khmer, Lao, Myanmar, Georgian, Armenian and Ethiopic.
- Spacing on a 4 px grid. Hover and press feedback through `animate_bool_with_time`, about 0.15 s.
- No line of explanation under a setting or a title that says it all; longer help belongs in the wiki.
- An empty place never says so in text ("No videos yet"): it shows a scene from `empty.rs` (`Empty.kt` on Android) that acts out what belongs
  there, with a button where there is a next step. Its name is for screen readers. Words only for a reason that can't be drawn.
- Copy is plain and short: sentence case, no exclamation marks, no trailing period on labels,
  buttons and headings. Say what happens ("Pausing in 30 min"), not how great it is.
- No glows, gradients between hues, or looping animation that doesn't mean something (the playing
  equalizer and beat pulse, which show the music, and the scenes in empty places are the exceptions).

For any visible change, run the app and look at it. Include a screenshot in the PR.

## Releasing (maintainers)

Releases are automatic. Bump `version` in `Cargo.toml` (and `Cargo.lock`, which `cargo build`
updates), add a `## X.Y.Z` section to `CHANGELOG.md` (plain lines starting `- `, the words users see
under Notifications; a test fails without it), commit, push to `main`. The *Release* workflow (`.github/workflows/release.yml`) then
tests, builds on Ubuntu 22.04 (glibc 2.35, so the binary runs on older distros too) and publishes
`vX.Y.Z` once every platform has built, so a failed build never leaves a partial release. The release has:

- `sonavelt-X.Y.Z-x86_64-linux.tar.gz` (binary, README, LICENSE, icon), `sonavelt-x86_64-linux` (the bare
  binary: the in-app updater downloads exactly this name), `sonavelt-x86_64.AppImage` and `SHA256SUMS`
- the version's `CHANGELOG.md` section as the release text, which installed copies show before updating
- `sonavelt-X.Y.Z-x86_64-windows.zip`, `sonavelt-x86_64-windows.exe` and `SHA256SUMS-windows`, from the
  Windows job
- `sonavelt-aarch64-macos.zip` and `SHA256SUMS-macos`, from the macOS job; a release goes out without them when GitHub has no Mac free
- `sonavelt-android.apk` and `SHA256SUMS-android`: built by the Android job, which gets no secrets, and signed with the release
  keystore by `sign-android`, on a computer that never ran Gradle (a dry run signs with a throwaway key)
- `SIGNED-SUMS` and its `.sig`, once `RELEASE_KEY` in `src/updater.rs` is set: the version and the hash of each file the in-app
  updater takes, signed by `packaging/sign-update.sh`. `packaging/release-key.sh` makes that key, once
- the publish job also commits the new version and hash to `bucket/sonavelt.json` so `scoop update` finds it
- a pull request to winget with the new version (the `winget` job, once the package is in
  winget-pkgs and the `WINGET_TOKEN` secret is set; it skips itself otherwise)

Installed copies offer the update on their next launch. A push that doesn't change the version
does nothing. To check a build without publishing, run the workflow by hand from the Actions tab
with *dry run* on; the packaged files come back as a downloadable artifact.

Don't create releases by hand: the workflow is the one place asset names and build settings live.

## Don't

- Commit `target/`, caches, or anything from `~/.config/sonavelt` / `~/.cache/sonavelt`.
- Put personal listening data in screenshots, tests or fixtures.
- Add telemetry, accounts or any server Sonavelt depends on (see ROADMAP "Not planned").
- Weaken the updater's checks: it must stay HTTPS-only, header-validated (ELF or `MZ`), signed with `RELEASE_KEY` once there is one,
  and swapped by rename. Changing or losing that key leaves installed copies unable to update.
