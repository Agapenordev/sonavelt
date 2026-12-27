# Privacy

Sonavelt has no accounts, no telemetry and no server of its own. Your library stays on your device by default.
If you turn on sync, your devices send encrypted copies of your profile (name and picture), favorites, playlists, recently played
songs, recommendation feedback, the YouTube channels you subscribed to, your playlists of videos, and the videos you watched (with where you stopped), saved,
liked or disliked, and what is playing (the queue, your place in the song and your device's name), to your chosen Nostr relays. Songs and videos played in a private session aren't recorded, so they aren't
sent. Local files, downloads, play counts and settings stay on each device. Keep the pairing code and link private. Either gives access to your synced library.
Turning sync off removes the key from that device. Relays may keep encrypted copies.

Sonavelt connects to these services:

| Service | When | What it receives |
|---|---|---|
| YouTube (directly and through yt-dlp) | You search, stream or download a song, open an artist or an album, Home finds picks, a playlist suggests songs, similar songs follow the last one in the queue (*Keep playing* in Settings), or the desktop player prepares a likely next song | Search terms and video IDs, including the title and artist of your own files when songs like them are looked up, and songs at the top of a list, next in the queue or under the pointer |
| YouTube, on the YouTube side (directly, signed out) | You open its Home, search, open a video, a channel or comments, turn on subtitles, or look at a page with videos on it; every 15 minutes while you are on that side, for new videos of your channels | Search terms, the videos and channels you open, a few videos you watched, liked or saved and new ones of your channels (to find ones like them for Home), the channels you subscribed to, one request each, playlists you open by a link, the public playlists of a channel whose link you paste to import them, and the videos of playlists you imported, to find their names |
| [radio-browser.info](https://www.radio-browser.info) | You open Radio or search stations, Home loads radio picks, or once a day at launch on desktop, when the station lists are refreshed | Genre or station names you search for, or the genres and stations Home and the daily refresh look up |
| Radio stations | You play a station; Radio, Home and the daily refresh check that listed stations are reachable and load their logos | The usual requests: the stream, and the station's website and icons when a logo is looked up |
| [TuneIn](https://tunein.com) | A station's logo is looked up, on desktop and Android | The station's name, to find a logo |
| [laut.fm](https://laut.fm) | A station streamed from laut.fm has its logo looked up | The station's name, from its stream address |
| Google (favicons; DuckDuckGo on Android) | A station has no logo, so its website's icon is looked up | The station's website domain |
| [Deezer](https://www.deezer.com) | Discover, Albums and Artists pages open, and artist photos and related artists are loaded; on desktop also when a song from your music folder shows and has no cover, unless *Find missing covers* is off in Settings > General | Artist names from your library, including artists from your local files, and the Deezer IDs of your most played artists, to load their albums and related artists; for a missing cover, the artist and album in the file's tags |
| [Spotify](https://open.spotify.com) | You import a Spotify playlist or album link | The playlist or album ID from your link; its cover images come from Spotify's image servers |
| [Discord](https://discord.com) (desktop, only with *Show on Discord* on) | While a song plays, through the Discord app on your computer | The song title, artist and album, and a link to its cover (a YouTube thumbnail or station logo) that Discord loads. Friends see it on your profile |
| [LRCLIB](https://lrclib.net) | A song starts playing | The song's title and artist, to find its lyrics |
| [ListenBrainz](https://listenbrainz.org) (only once you connect it in Settings > Music) | A song plays, and again once half of it or four minutes were heard; not in a private session, and not for stations | Your token, the song's title, artist, album and length, and when you played it. Your page there is public |
| Your own music server (only once you connect it in Settings > General) | Sonavelt starts, a song or cover of it is shown or played | Your username and a sign-in made from your password (the password itself is never kept), and the songs you play from it |
| [SponsorBlock](https://sponsor.ajay.app) | A YouTube song starts playing, unless *Skip non-music parts* is off | The first 4 characters of a hash of the video's ID, shared by many videos, so it can't tell which one plays |
| [Return YouTube Dislike](https://returnyoutubedislike.com) | You open a video on the YouTube side, unless *Show dislikes* is off in Settings > YouTube | The video's ID |
| Nostr relays you sync through | Sync is on (it's off unless you turn it on in your profile) | A stable public key shared by your paired devices, when and how much you sync, encrypted data they can't read, your IP address |
| [GitHub](https://github.com/Agapenordev/sonavelt/releases) | At start, to check for a new version; when you install one | Only the request for the latest release |
| [GitHub (AutoEq)](https://github.com/jaakkopasanen/AutoEq) | You open the equalizer or choose headphones in it | Only the requests for the list of models and for the correction of the one you pick |
| [GitHub (yt-dlp)](https://github.com/yt-dlp/yt-dlp/releases) | Once a day on desktop, if Sonavelt downloaded yt-dlp for you, to keep it current | Only the request for the latest release |

Artist and song names from your local files are sent to the services above when a feature looks them up. The files
themselves are never sent.

To know whether it is offline, the desktop player opens a connection to `www.youtube.com` every
30 seconds and closes it without sending anything.

Subscriptions, playlists, likes, dislikes, Watch later and your watch history are kept by Sonavelt. A file you import them from is read on your device. YouTube isn't told about them, though it can
see what is asked of it from your address, as listed above.

The desktop player uses a temporary guest session from YouTube to request stream addresses.
Hovering over the timeline can request audio near that time. The session and stream addresses stay in memory. Sonavelt does not read your browser cookies.

Each service handles requests under its own privacy policy:
[YouTube / Google](https://policies.google.com/privacy),
[radio-browser.info](https://www.radio-browser.info/faq),
[LRCLIB](https://lrclib.net),
[ListenBrainz](https://metabrainz.org/privacy),
[SponsorBlock](https://wiki.sponsor.ajay.app/w/Privacy_Policy),
[Deezer](https://www.deezer.com/legal/personal-datas),
[TuneIn](https://tunein.com/policies/privacy/),
[Spotify](https://www.spotify.com/legal/privacy-policy/),
[Discord](https://discord.com/privacy),
[GitHub](https://docs.github.com/site-policy/privacy-policies/github-general-privacy-statement).
