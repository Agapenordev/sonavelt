<div align="center">

<img src="docs/logo.png" width="112" alt="Sonavelt logo">

# Sonavelt

**Everything you listen to, in one player.**<br>
YouTube, internet radio and your own files, with lyrics that scroll along.<br>
On Windows, Linux and Android. Free, no account, no ads.

[**Website**](https://agapenordev.github.io/sonavelt/) ·
[**Download**](https://github.com/Agapenordev/sonavelt/releases/latest) ·
[Install](#install) ·
[Roadmap](ROADMAP.md) ·
[Privacy](PRIVACY.md)

[![CI](https://github.com/Agapenordev/sonavelt/actions/workflows/ci.yml/badge.svg)](https://github.com/Agapenordev/sonavelt/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-f8ead6)](LICENSE)
![Platform](https://img.shields.io/badge/platform-Windows%20%7C%20Linux%20%7C%20Android-5c0f2a)

<img src="docs/home.png" alt="Sonavelt on a computer: the sidebar with your library, and Home with a turning row of covers picked for you">

</div>

## What it does

| | |
|---|---|
| **Play anything** | Search YouTube, tune into thousands of radio stations, or open a folder of your own music. One queue, one library, one heart button for all of it. |
| **Synced lyrics** | Lyrics scroll with the song and light up the line you're on. Tap a line to jump there. |
| **Picks for you** | A Home page that learns from real listening, says why it picked each song, and never plays genres you blocked. |
| **Heard on radio** | Every song your stations played while you listened, kept in one list to play or heart. |
| **Just the music** | On the computer, the talking intros and skits in music videos are skipped, and long mixes pick up where you stopped. |
| **Looks like the music** | The whole app takes its colors from the cover of what's playing. |
| **On your phone too** | The Android app has the same sources, lyrics and picks, with lock screen and headphone controls. |
| **Light** | About 130 MB of RAM on the computer, a 6 MB app on the phone. Likely next songs start in about half a second. |
| **Yours** | Favorites, playlists and history stay in one file on your device. No account, no telemetry, no Sonavelt server. |

<table>
<tr>
<td width="50%"><img src="docs/lyrics.png" alt="Now playing with time-synced lyrics next to the cover, the current line lit"><br><b>Lyrics that follow along</b><br>The line you're on lights up. Tap any line to jump there.</td>
<td width="50%"><img src="docs/queue.png" alt="Now playing with lyrics in the middle and the queue panel on the right"><br><b>Your queue beside it</b><br>See what's next, reorder it, save it as a playlist.</td>
</tr>
<tr>
<td><img src="docs/results.png" alt="Search results for an artist: a grid of video covers with lengths, tabs for songs, stations and your library"><br><b>Search all of YouTube</b><br>Songs, stations and your own library in one search.</td>
<td><img src="docs/artist.png" alt="An artist page: a round cover, the name in large type and a list of their songs"><br><b>Every artist one click away</b><br>Their songs in one list, ready to play.</td>
</tr>
<tr>
<td><img src="docs/shelves.png" alt="Home: songs like the ones you play, and playlists made for you"><br><b>Home that learns from you</b><br>Picks based on what you play, with the reason shown.</td>
<td><img src="docs/mix.png" alt="A made-for-you mix: a collage of four covers, a round play button and the songs below"><br><b>Playlists made for you</b><br>Fresh mixes from your listening. Save the ones you like.</td>
</tr>
<tr>
<td><img src="docs/playlist.png" alt="A playlist in its cover's colors: a collage of four covers, the name in large type, round Play, Shuffle, Download and Add buttons above the songs"><br><b>Your playlists, in their colors</b><br>Each page takes its colors from its covers.</td>
<td><img src="docs/now-playing.png" alt="A radio station playing, the window in the station's green, with the song on air and a live spectrum"><br><b>Radio with what's on air</b><br>The song a station is playing right now, with a live spectrum.</td>
</tr>
<tr>
<td><img src="docs/radio.png" alt="Radio's Our picks: station logos, the ones like the stations you play tagged For you"><br><b>Thousands of stations</b><br>Hand-picked ones first, the ones like yours tagged For you.</td>
<td><img src="docs/genres.png" alt="Radio's genres menu: fourteen genres in two columns split by a line"><br><b>Browse by genre</b><br>Fourteen genres, one click each.</td>
</tr>
<tr>
<td><img src="docs/search.png" alt="Search: recent searches beside the songs you played last"><br><b>Pick up where you left off</b><br>Recent searches beside the songs you played last.</td>
<td><img src="docs/settings.png" alt="Settings: background style, color moods, brightness and interface size"><br><b>Make it yours</b><br>Backgrounds, color moods, interface size and more.</td>
</tr>
</table>

## Install

### Android

Download [`sonavelt-android.apk`](https://github.com/Agapenordev/sonavelt/releases/latest/download/sonavelt-android.apk)
on your phone, open it, and allow installs from your browser when Android asks. Android 9 or
newer. Nothing else to install. New versions install from Settings › Updates.

### Windows

Sonavelt for the desktop plays music through two free tools: **ffmpeg** and **yt-dlp** (plus
**deno**, which yt-dlp needs for YouTube). If they're missing, Sonavelt offers to download them
from their official releases (about 200 MB, checked against their published checksums).

The easiest way is [Scoop](https://scoop.sh). It installs the tools too, adds Sonavelt to the
Start menu, and Windows doesn't show its download warning:

```powershell
scoop bucket add sonavelt https://github.com/Agapenordev/sonavelt
scoop install sonavelt/sonavelt
```

Or by hand: install the tools with `winget install Gyan.FFmpeg yt-dlp.yt-dlp DenoLand.Deno`, then
download `sonavelt-…-x86_64-windows.zip`, unzip it into a folder you own (for example
`Documents\Sonavelt`) and run `sonavelt.exe`. It isn't code-signed, so on *Windows protected your
PC* choose **More info**, then **Run anyway**. *Smart App Control*, on some new Windows 11 PCs,
blocks unsigned apps until it's turned off.

### Linux

```bash
# the tools
sudo pacman -S ffmpeg yt-dlp deno   # Arch
sudo dnf install ffmpeg yt-dlp      # Fedora
sudo zypper install ffmpeg yt-dlp   # openSUSE
sudo apt install ffmpeg             # Debian / Ubuntu: get a recent yt-dlp from its releases page or pipx

# Sonavelt
tar xzf sonavelt-*-x86_64-linux.tar.gz
./sonavelt-*-x86_64-linux/sonavelt
```

Runs on any x86_64 distro with glibc 2.35 or newer (Ubuntu 22.04, Debian 12, Fedora 36 and later).
On first launch it adds itself to your app launcher.

Every version updates itself: when a new one is out, update from Settings in one click.

## More

<details>
<summary><b>All features</b></summary>

On both the computer and the phone:

- **Home:** quick tiles, *Made for you*, a shelf per interest, *Jump back in* and stations for
  you, each saying why it's there.
- **It learns from real listening only.** A play counts after 30 seconds. Skips, *Not
  interested* and *Don't recommend this artist* push things down. Block whole genres.
- **Private session:** listen without anything being remembered.
- **YouTube:** search, or paste a video or playlist link and keep it as a playlist.
- **Radio:** hand-picked stations, the most loved worldwide, genres and search, from
  [radio-browser.info](https://www.radio-browser.info). Shows the song on air. Dead streams are
  hidden; stations show their real logos.
- **Your files:** MP3, FLAC, OGG, Opus, M4A and WAV, with their tags and cover art.
- Favorites, playlists, queue, history and M3U export.
- Even out loudness, and Bass, Vocal and Bright equalizer presets.
- In-app updates from GitHub releases.

On the computer:

- YouTube streams without saving a copy of every song. Right-click a song and choose
  *Download for offline listening*, or use the download arrow on a playlist, mix or Favorites.
  Without internet, downloaded songs and your files still play and the rest is greyed out.
  Right-click a downloaded song to remove its download.
  Clearing the old playback cache in Settings keeps offline downloads.
- Search YouTube, radio stations and your own songs together. Searches stay on this device until
  you remove them. Private sessions and pasted links stay out of search history. Open Search
  with Ctrl+K or / and change search animations in Settings under Appearance.
- Home opens with a turning row of covers picked for you, then Jump back in, more picks and
  playlists made for you. It keeps personalized picks for three hours. Starter picks refresh after 30 minutes.
  Use the refresh arrow to get new picks sooner.
- Playlists open in their cover's colors with Play, Shuffle and Download. Under a short playlist,
  *Recommended* suggests songs like the ones in it and changes every 15 minutes (Settings ›
  Recommendations, or off).
- Search starts with genres. After your first search it shows your recent searches next to the
  songs you played last.
- Radio's *Our picks* are shuffled for you each day, with stations like the ones you play first.
- Drag songs to reorder the queue or save the entire queue as a playlist. Pin playlists
  to the top of your playlists with the pin button.
- Hover over the timeline to preview a time and prepare a jump. Click the speaker to mute or
  restore the previous volume.
- Select songs with Ctrl or Shift and add them to a playlist at once.
- Skips the parts of music videos that aren't music (intros, skits, outros), as marked on
  [SponsorBlock](https://sponsor.ajay.app).
- Crossfade and playback speed (pitch kept).
- First launch lets you preview Aura, Blurred cover (the default) and Solid, and choose sound and
  motion preferences. Settings also has color moods and interface scaling.
- Picks up long mixes and sets where you left off. Synced lyrics account for timing tags and
  duration changes in slowed or sped-up versions.
- Keyboard shortcuts, system tray, close to tray and Discord status. Linux also supports
  media keys, lock screen controls and desktop widgets (MPRIS).

On the phone: notification, lock screen and headphone controls; lyrics take the cover's place
on their own.

</details>

<details>
<summary><b>Keyboard shortcuts</b> (computer)</summary>

| Key | Action |
|---|---|
| <kbd>Space</kbd> | Play or pause |
| <kbd>←</kbd> <kbd>→</kbd> | Back or forward 5 seconds |
| <kbd>↑</kbd> <kbd>↓</kbd> | Volume |
| <kbd>M</kbd> | Mute or restore volume |
| <kbd>N</kbd> / <kbd>P</kbd> | Next / previous |
| <kbd>F</kbd> | Favorite the current song |
| <kbd>L</kbd> | Lyrics |
| <kbd>Q</kbd> | Queue |
| <kbd>Ctrl</kbd> <kbd>K</kbd> or <kbd>/</kbd> | Search |
| <kbd>Alt</kbd> <kbd>←</kbd> <kbd>→</kbd> | Back or forward a page (mouse side buttons too) |
| <kbd>?</kbd> | All shortcuts |

</details>

<details>
<summary><b>Build from source</b></summary>

The desktop app, with a recent stable Rust toolchain (on Linux, also the ALSA development headers:
`alsa-lib-devel`, `libasound2-dev` or `alsa-lib`):

```bash
git clone https://github.com/Agapenordev/sonavelt
cd sonavelt
cargo build --release
```

The Android app, with JDK 17+ and the Android SDK: see [android/README.md](android/README.md).

</details>

<details>
<summary><b>How it works</b></summary>

- **Desktop UI:** [egui](https://github.com/emilk/egui) on OpenGL, painted by hand. The default background
  is a blurred copy of the cover art.
- **Desktop audio:** `ffmpeg` decodes every source to raw PCM, played through
  [cpal](https://github.com/RustAudio/cpal). The player looks up seekable audio directly from
  YouTube and reuses the stream address when you jump through a song. It falls back to
  `yt-dlp` when needed and buffers the start of one likely next song in memory.
- **Android:** Kotlin and Jetpack Compose, playback through Media3 (ExoPlayer), YouTube through
  [NewPipeExtractor](https://github.com/TeamNewPipe/NewPipeExtractor). It ports the desktop's
  recommendation, radio and lyrics logic, with the same tests.
- **Your data:** one `library.json`: `~/.config/sonavelt` on Linux, `%APPDATA%\sonavelt` on
  Windows, the app's private storage on Android. Desktop offline audio lives in the local
  application data folder under `sonavelt/downloads`. Artwork stays in the cache.

</details>

## Contributing

Bug reports, ideas and pull requests are welcome: see [CONTRIBUTING.md](CONTRIBUTING.md). Using an
AI coding agent? Point it at [AGENTS.md](AGENTS.md).

## Credits

Lyrics from [LRCLIB](https://lrclib.net), radio directory from
[radio-browser.info](https://www.radio-browser.info), YouTube on Android through
[NewPipeExtractor](https://github.com/TeamNewPipe/NewPipeExtractor). Fonts:
[Instrument Serif](https://github.com/Instrument/instrument-serif),
[Bricolage Grotesque](https://github.com/ateliertriay/bricolage) and
[DM Mono](https://github.com/googlefonts/dm-mono) (SIL OFL). Icons:
[Phosphor](https://phosphoricons.com) (MIT). Station logos and artwork belong to their owners.

Please respect YouTube's terms and the artists whose music you enjoy.

## License

[MIT](LICENSE) © 2026 Agapenordev. The Android app in [`android/`](android/) is
[GPLv3](android/LICENSE), because NewPipeExtractor is.
