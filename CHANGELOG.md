# Changelog

What's new in each version, in the words the app shows under Notifications after an update. The
Release workflow publishes a version's section as its release notes. One line per change, starting
with `- `.

## 0.12.0

- On Linux with Wayland, videos on the desktop keep playing when you switch to another app
- A short connection drop no longer freezes a video on the desktop
- A video's sound and picture start together on the desktop
- On Android, swipe a video down to keep watching it in a small floating window
- On Android, choose a video's audio track when it has several
- On Android, songs play in their original language when YouTube has dubbed versions

## 0.11.0

- Lyrics light up word by word as they're sung, for songs whose words were timed. The others still go line by line
- A new equalizer: draw the sound you like on a curve, with the music's own spectrum behind it. You hear every change while you drag, on songs, radio and videos
- Tune by ear: your song plays two ways, you pick the better one a few times, and the curve is made for you
- For full control, put points anywhere on the curve, choose their shape and width, or open an Equalizer APO file
- Speakers and headphones each keep an equalizer of their own, and it changes with them
- More bass doesn't turn the rest of the music down
- More equalizer presets, and you can save your own
- Tuned for your headphones: pick yours from about 6,000 models, measured by the AutoEq project
- Songs and Albums on Discover have a filter and can be sorted, and Songs brings more as you scroll
- Every song you keep shows how long it is, also the ones that came without a length
- New icons throughout the app, and a playlist's buttons sit right under its name
- The play button on a playlist or an artist's page shows pause while its songs play shuffled
- On Android, the same equalizer with its ten bands, Tune by ear, and a correction for each pair of headphones you connect
- On Android, download songs, albums and playlists and play them without a connection. They're in Library > Downloads
- On Android, live streams on the YouTube side, with Back to live after a pause
- On Android, your artists on Discover can be listed A to Z
- A video's picture that broke off, after a jump for one, comes back by itself instead of staying still while the sound goes on

## 0.10.1

- Sonavelt for Mac, as a beta: for Macs with an M1 or newer, from the releases page or sonavelt.org. There's no menu bar icon and no media keys yet
- When YouTube refuses to send a song or a video, the app says so instead of an unclear error
- The Artists page can list your artists A to Z
- Live streams on the YouTube side: they're in search, with a filter of their own, and play with sound and picture together. Pause one, and Back to live takes you to what's happening now
- Sharper pictures: the covers on Home, and the logos of many radio stations
- Now playing opens with the sharp cover right away, instead of swapping it in while you look
- A video its channel blocks in your country says so
- Videos and posts no longer have an Open on YouTube button. Copy link is still there

## 0.10.0

- Songs start right away again. YouTube had changed something, and each one took a few seconds
- An artist's page has all their albums on a shelf with their songs, and the Artists page finds any artist
- The Albums page shows everything by the artists you play, not only their best known
- Gapless playback: with crossfade off, the next song begins where the last one ends
- Continue on another device: with sync on, Home offers what your other device was playing, at the same place in the song
- Your own music server: connect Navidrome, or another with the Subsonic API, in Settings, and its songs join your library
- ListenBrainz: keep your listening history there, if you connect it in Settings
- Android Auto: your picks, library and stations on the car's screen, with search
- Playlists, mixes and history have a filter
- Channels, liked videos, history and playlists of videos from your other devices arrive again. The first sync brings them together
- Android: songs YouTube refused with a 403 play far more often
- Android: a radio station whose connection drops is asked again before it's called offline, and goes on when your internet is back
- Android: when the phone won't take an update because the app was signed with another key, Sonavelt says so
- More radio stations play
- Titles in Bengali, Tamil, Telugu, Georgian and ten more scripts have letters instead of boxes
- Less work for your computer while paused, and less memory with a large library
- Saved songs from a music server can't be read by an older Sonavelt, so update your other copies too

## 0.9.1

- Videos play smoothly with an older ffmpeg, such as the one in Ubuntu 26.04
- The albums in your music folder have a place of their own on the Albums page, also when the files have no album tag
- Reset your music library in Settings > General. Your files, your settings and your YouTube side stay
- Updates are signed: from this version on, Sonavelt installs only what carries its own signature
- yt-dlp is installed only when its checksums carry yt-dlp's signature
- Radio is safer on PC and phone: stations and their logos are opened only from addresses on the web

## 0.9.0

- YouTube beside your music, on PC and phone: a home feed, search, channels, subscriptions, comments, likes and dislikes, Watch later, playlists, history, subtitles, quality and chapters, without an account. Your music and your videos never mix
- Choose what you use: music and YouTube, only music or only YouTube, and which one opens first. Change it in Settings > General
- The button beside the name switches between music and YouTube
- Bring what you have on YouTube: subscriptions, playlists, liked videos and history from Google Takeout, FreeTube, NewPipe, LibreTube or Invidious, in Settings > YouTube
- Your channels, playlists of videos, Watch later, likes and where you stopped watching sync between your devices, encrypted like the rest
- Windows: a window without the system's title bar, media keys and the media controls of Windows
- Albums open in under a second, show all their songs, and a heart keeps one in your library
- Similar songs follow when the queue ends
- A song or station whose connection drops goes on from there, and stuck downloads end by themselves
- Your library is safer: a power cut, a second copy of the app or a file that can't be read no longer costs you what you saved
- A private session is private on Discord too
- Android: radio stations on older addresses play
- Empty pages show what belongs there with small moving scenes

## 0.8.0

- Sync between your PC and phone without an account: your name and picture, favorites, playlists, recently played and what you've hidden. Everything is encrypted before it leaves your device. Click your picture, turn on sync and scan the code
- Lyrics keep time on slowed and sped up songs: Sonavelt compares the upload with the original by its sound. The right lyrics are found for more titles
- Settings redesigned: fewer, fuller pages, with your profile and sync first
- Sharper covers everywhere, up to the largest YouTube has
- Home finds new picks when a sync brings songs from your other device
- Android: songs start much sooner, and YouTube refuses them far less often
- Android: Library shows your playlists as covers with Favorites first. Hold a playlist or a song for its options, and rename playlists there
- Android: the search bar and animation of the desktop, smoother pages and sheets, and cleaner song lists
- Android: Home brings new picks by itself
- Linux: also as an AppImage, one file that runs without installing and updates itself

## 0.7.0

- Discover in the sidebar: your artists with their photos and artists like them, new songs picked from what you play, and albums, EPs and singles by the artists you play
- Albums open in a second, with their real covers
- Import a playlist from Spotify, YouTube or a file, with its cover, and watch it fill in the sidebar
- Now playing, Search and Settings redesigned, with a profile picture in Settings > Appearance
- Radio: more stations to start with, each logo once and none on a glaring white square, and a clearer mark for live stations
- Covers and photos fade in when they load, instead of a letter standing in first
- Smoother page changes: the page glides in from the side it lies on, and each page plays its opening once a session, then shows at once
- Lyrics keep time on slowed and reverb uploads, also when the title is written in styled letters
- Shuffle and repeat turn green when they're on
- Empty pages show what will be there and how to fill them
- A short tour on the first day, which you can watch again from Settings > App
- Notifications: new versions and what changed in them

## 0.6.0

- Home: a turning stage of covers picked for you, then Jump back in, more picks and playlists made for you
- Playlists: a header in the cover's colors, round Play, Shuffle and Download, and recommended songs that change every 15 minutes
- Offline mode: downloaded songs and your files keep playing, the rest is greyed out
- Search: genre tiles, then your recent searches next to what you played last
- Radio: picks that differ per person and day, stations like yours first, and logos that fill their cards
- Quieter sidebar and player, and each page keeps its own scroll position
