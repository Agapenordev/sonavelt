<h1 align="center">
  <img src="docs/sonavelt-banner.webp" width="100%" alt="Sonavelt — YouTube and music. One home.">
</h1>

<p align="center">
  <strong>YouTube and your music in one free, open-source app for Windows, Linux and Android, with a beta for Mac.</strong><br>
  Watch videos without signing in. Play songs, internet radio and your own files. Keep it all in sync.<br>
  Native and fast, built in Rust. No account, ads or telemetry.
</p>

<p align="center">
  <a href="#download"><strong>Download</strong></a> ·
  <a href="https://sonavelt.org/">Website</a> ·
  <a href="#features">Features</a> ·
  <a href="#privacy-and-independence">Privacy</a> ·
  <a href="#build-from-source">Build</a>
</p>

<p align="center">
  <a href="https://rustyard.store/apps/sonavelt/"><img src="https://rustyard.store/badge.svg" alt="Listed on Rustyard"></a>
  <a href="https://www.opensourcealternatives.to"><img src="https://www.opensourcealternatives.to/badge-osa.svg" alt="As seen on Open Source Alternatives"></a>
</p>

## Download

| Latest release | Get started |
| --- | --- |
| [**Windows** · EXE](https://github.com/Agapenordev/sonavelt/releases/latest/download/sonavelt-x86_64-windows.exe) | On 64-bit Windows, save the file in a folder you own and run it. |
| [**Linux** · x86_64](https://github.com/Agapenordev/sonavelt/releases/latest/download/sonavelt-x86_64-linux) | Make the file executable, then run it. Requires glibc 2.35 or newer. |
| [**Linux** · AppImage](https://github.com/Agapenordev/sonavelt/releases/latest/download/sonavelt-x86_64.AppImage) | The same app as an AppImage, for AppImage managers. Make it executable, then run it. Requires glibc 2.35 or newer. |
| [**macOS** · Beta](https://github.com/Agapenordev/sonavelt/releases/latest/download/sonavelt-aarch64-macos.zip) | For Macs with an M1 or newer. See [the first launch](#macos-beta) below. |
| [**Android** · APK](https://github.com/Agapenordev/sonavelt/releases/latest/download/sonavelt-android.apk) | On Android 9 or newer, open the APK and allow installs from your browser if prompted. |

On desktop, Sonavelt offers to install **FFmpeg**, **yt-dlp** and **Deno** if they're missing.
Android needs no extra tools. Check for updates in **Settings** on any platform.

<details>
<summary><strong>Windows with Scoop</strong></summary>

[Scoop](https://scoop.sh) installs Sonavelt and its playback tools together.

```powershell
scoop bucket add sonavelt https://github.com/Agapenordev/sonavelt
scoop install sonavelt/sonavelt
```

To update, run `scoop update sonavelt`.

</details>

<details>
<summary><strong>Linux terminal instructions</strong></summary>

Run these commands in the folder where you saved the binary.

```sh
chmod +x sonavelt-x86_64-linux
./sonavelt-x86_64-linux
```

Sonavelt adds itself to your app launcher on first run. Keep the binary where you want it to live.

</details>

[Release notes, archives and SHA-256 checksums](https://github.com/Agapenordev/sonavelt/releases/latest)

## Features

Sonavelt has two sides, and the button beside its name switches between them. Each has its own Home, history and
playlists, so videos never end up in your music.

It's a native app, not a web page in a window: the desktop app is one program written in Rust, under 30 MB, with no browser
engine inside. The Android app is Kotlin.

> This page shows the development build. Check the [release notes](https://github.com/Agapenordev/sonavelt/releases) for what's available in your version.

### YouTube

<img src="docs/sonavelt-youtube.webp" width="100%" alt="The YouTube side of Sonavelt: a Home of videos, with history, playlists and channels in the sidebar">

- **A Home of your own.** It's made from the channels you subscribe to and what you watch and like, on your device. No Google account.
- **Everything around the video.** Likes, dislikes with an estimated count, comments to read, chapters, subtitles, playback speed and up to 1440p.
- **Search with filters.** Narrow it by date, length and features such as subtitles or 4K.
- **Playlists that play through.** Make your own, save videos to Watch later, or open any playlist by its link.
- **A history by day.** Search it, go on where you stopped, pause it or clear it.
- **Bring what you have.** [Import](#bring-what-you-have-on-youtube) your subscriptions, playlists, likes and history.

### Music

<img src="docs/sonavelt-desktop.webp" width="100%" alt="The music side of Sonavelt: playlists on the left, two rows of personalized picks and the play queue on the right">

- **Songs, radio and your own files in one queue.** Search YouTube for a song, tune in to thousands of stations or point Sonavelt at your music folder or your own Navidrome server.
- **Discover new music.** Find artists related to your favorites, browse their releases and get song picks that skip tracks you've already played or saved.
- **Find a song you heard on the radio.** Open **Heard on radio** to revisit tracks that stations identified while you listened.
- **Follow the lyrics.** They light up word by word where the words were timed, and line by line elsewhere. Select a line to jump straight to it.
- **Let it play.** When the queue ends, similar songs follow. Choose **Play similar songs** on any song to start from that one, or turn it off with **Keep playing** in Settings.
- **Listen offline.** Right-click a song, or hold it on Android, and choose **Download for offline listening**, or use the download arrow on a playlist. Clearing the playback cache keeps your downloads.
- **Make it yours.** The player takes its colors from the cover. Adjust the background, shape the sound with an equalizer that's tuned by ear and corrected for your headphones, or turn on a private session to keep plays out of your history.

On **Android**, control playback from your lock screen, notification or headphones.
On **desktop**, use your media keys, drag tracks to reorder the queue, save it as a playlist, or crossfade between songs.

### Sync

Your profile, favorites, playlists, recently played songs, channels, playlists of videos and watch history, with where you
stopped, are the same on every device. They travel as encrypted Nostr messages; there's no account and no Sonavelt server.
Home also offers what your other device was playing, to go on with where it stopped.

Click your picture at the top right, turn on sync and choose **Add a device**. On your phone, tap your picture, then **Scan code**, or paste the private link.

### Bring your music playlists

On desktop, select **+** beside **Your library**, then **Import from Spotify, YouTube or a file**.

| Source | What to provide |
| --- | --- |
| Spotify | A public playlist or album link, or a Spotify CSV export |
| YouTube | A playlist link |
| Local files | An M3U or M3U8 playlist |

Spotify links provide track names and artists for up to 100 songs. Sonavelt looks for matching
recordings on YouTube. It doesn't stream audio from Spotify or sync changes back to your account.
Some matches may be different versions or missing.

### Bring what you have on YouTube

On the YouTube side, open **Settings > YouTube** and import everything at once, or only your subscriptions, playlists, Watch later, liked videos or history.
Google makes the file for you at [Takeout](https://takeout.google.com/settings/takeout/custom/youtube); choose the zip as
it is. Sonavelt shows what it found, and you pick what to take: subscriptions, playlists, Watch later, liked videos and
history (the newest 1,000 videos). Exports from FreeTube, NewPipe (its subscriptions), LibreTube and Invidious work too.
The file is read on your device and sent nowhere.

Google's file only holds the playlists of the channel you exported. For others, paste a link in the same window: a public or
unlisted playlist, or a channel (such as `@name`) for all its public playlists. A private playlist has to be made unlisted first.

<details>
<summary><strong>Desktop keyboard shortcuts</strong></summary>

| Action | Default shortcut |
| --- | --- |
| Search | <kbd>Ctrl</kbd> + <kbd>K</kbd> or <kbd>/</kbd> |
| Play or pause | <kbd>Space</kbd> |
| Previous or next track | <kbd>P</kbd> or <kbd>N</kbd> |
| Seek back or forward five seconds | <kbd>←</kbd> or <kbd>→</kbd> |
| Change volume | <kbd>↑</kbd> or <kbd>↓</kbd> |
| Mute or restore volume | <kbd>M</kbd> |
| Favorite the current song | <kbd>F</kbd> |
| Toggle lyrics | <kbd>L</kbd> |
| Toggle the queue | <kbd>Q</kbd> |
| Navigate back or forward | <kbd>Alt</kbd> + <kbd>←</kbd> or <kbd>→</kbd> |
| Full screen while watching a video | <kbd>F11</kbd>, <kbd>Esc</kbd> to leave |
| Show all shortcuts | <kbd>?</kbd> |

</details>

<a id="macos-beta"></a>
<details>
<summary><strong>macOS beta</strong></summary>

Open the zip, move Sonavelt to **Applications** and open it. The app isn't registered with Apple, which costs
$99 a year, so macOS blocks it the first time: open **System Settings**, **Privacy & Security**, scroll down and
choose **Open Anyway**. The button stays there for about an hour after you tried to open the app.

There's no menu bar icon and no media keys yet, and closing the window quits. Shortcuts use <kbd>Cmd</kbd> instead
of <kbd>Ctrl</kbd>. If something doesn't work, please [open an issue](https://github.com/Agapenordev/sonavelt/issues).

</details>

## Privacy and independence

**Sonavelt is an independent project.** It is not affiliated with, endorsed by, sponsored by
or officially connected to YouTube, Google, Spotify, Deezer or any other service it supports.

Your library stays on your device unless you enable sync. Your settings, and how often you play each
song, always stay local. Sonavelt has no server of its own. Online features contact third parties directly. For example, a lyrics lookup
sends the song title and artist to LRCLIB. [Read the privacy notes](PRIVACY.md).

Third-party names, trademarks, logos, artwork, lyrics and recordings belong to their respective
owners. Please respect each service's terms and the rights of creators. Only download content
you have permission to save.

## Build from source

**Desktop** uses Rust, egui and cpal. Install Rust 1.89 or newer. On Linux, also install
the ALSA development headers (`libasound2-dev` on Debian or Ubuntu, `alsa-lib-devel` on Fedora).

```sh
git clone https://github.com/Agapenordev/sonavelt.git
cd sonavelt
cargo build --release
```

Run `target/release/sonavelt` on Linux or macOS, or `target\release\sonavelt.exe` on Windows.

**Android** uses Kotlin, Jetpack Compose and Media3. See the [Android build guide](android/README.md)
for SDK requirements, Gradle commands and signing.

## Contributing

[Report a bug or suggest a feature](https://github.com/Agapenordev/sonavelt/issues/new/choose) ·
[Roadmap](ROADMAP.md) · [Contributing guide](CONTRIBUTING.md) · [Codebase map](AGENTS.md#where-things-live)

<details>
<summary><strong>Credits and acknowledgments</strong></summary>

- **Desktop playback** — [FFmpeg](https://ffmpeg.org/), [yt-dlp](https://github.com/yt-dlp/yt-dlp), [Deno](https://deno.com/) and [cpal](https://github.com/RustAudio/cpal)
- **Android playback** — Media3 and [NewPipeExtractor](https://github.com/TeamNewPipe/NewPipeExtractor)
- **Music data** — [Radio Browser](https://www.radio-browser.info/) for stations, [LRCLIB](https://lrclib.net/) for lyrics, [Deezer](https://www.deezer.com/) for artist and release information, [SponsorBlock](https://sponsor.ajay.app/) for segment markers, and [Return YouTube Dislike](https://returnyoutubedislike.com/) for dislike counts
- **Type and icons** — [Bricolage Grotesque](https://github.com/ateliertriay/bricolage), [Instrument Serif](https://github.com/Instrument/instrument-serif) and [DM Mono](https://github.com/googlefonts/dm-mono) under the SIL Open Font License, with parts of [IBM Plex](https://github.com/IBM/plex) and [Noto](https://github.com/notofonts) (also OFL) and Droid Sans Fallback (Apache 2.0) for other scripts and emoji, with [Lucide](https://lucide.dev/) icons under ISC and [Phosphor](https://phosphoricons.com/) solid icons and logos under MIT

</details>

## License

The desktop app is licensed under [MIT](LICENSE). The [Android app](android/) is licensed under
[GPLv3](android/LICENSE) and uses NewPipeExtractor.
