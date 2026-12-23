# Privacy

Sonavelt has no accounts, no telemetry and no server of its own. Your library stays on your device by default.
If you turn on sync, your devices send encrypted copies of your profile (name and picture), favorites, playlists, recently played
songs, recommendation feedback, the YouTube channels you subscribed to, your playlists of videos, and the videos you watched (with where you stopped), saved,
liked or disliked to your chosen Nostr relays. Songs and videos played in a private session aren't recorded, so they aren't
sent. Local files, downloads, play counts and settings stay on each device. Keep the pairing code and link private. Either gives access to your synced library.
Turning sync off removes the key from that device. Relays may keep encrypted copies.

Sonavelt connects to these services:

| Service | When | What it receives |
|---|---|---|
| YouTube (directly and through yt-dlp) | You search, stream or download a song, Home finds picks, a playlist suggests songs, similar songs follow the last one in the queue (*Keep playing* in Settings), or the desktop player prepares a likely next song | Search terms and video IDs, including the title and artist of your own files when songs like them are looked up, and songs at the top of a list, next in the queue or under the pointer |
| YouTube, on the YouTube side (directly, signed out) | You open its Home, search, open a video, a channel or comments, turn on subtitles, or look at a page with videos on it; every 15 minutes while you are on that side, for new videos of your channels | Search terms, the videos and channels you open, a few videos you watched, liked or saved and new ones of your channels (to find ones like them for Home), the channels you subscribed to, one request each, playlists you open by a link, the public playlists of a channel whose link you paste to import them, and the videos of playlists you imported, to find their names |
| [radio-browser.info](https://www.radio-browser.info) | You open Radio or search stations | Genre or station names you search for |
| Radio stations | You play a station; station logos are looked up | The usual request to play the stream or load the station's website |
| [LRCLIB](https://lrclib.net) | A song starts playing | The song's title and artist, to find its lyrics |
| [SponsorBlock](https://sponsor.ajay.app) | A YouTube song starts playing, unless *Skip non-music parts* is off | The first 4 characters of a hash of the video's ID, shared by many videos, so it can't tell which one plays |
| [Return YouTube Dislike](https://returnyoutubedislike.com) | You open a video on the YouTube side, unless *Show dislikes* is off in Settings > YouTube | The video's ID |
| Nostr relays you sync through | Sync is on (it's off unless you turn it on in your profile) | A stable public key shared by your paired devices, when and how much you sync, encrypted data they can't read, your IP address |
| [GitHub](https://github.com/Agapenordev/sonavelt/releases) | At start, to check for a new version; when you install one | Only the request for the latest release |
| [GitHub (yt-dlp)](https://github.com/yt-dlp/yt-dlp/releases) | Once a day on desktop, if Sonavelt downloaded yt-dlp for you, to keep it current | Only the request for the latest release |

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
[SponsorBlock](https://wiki.sponsor.ajay.app/w/Privacy_Policy),
[GitHub](https://docs.github.com/site-policy/privacy-policies/github-general-privacy-statement).
