# Privacy

Sonavelt has no accounts, no telemetry and no server of its own. Your library, playlists, history
and settings stay in a file on your computer. To do its job it connects to these services:

| Service | When | What it receives |
|---|---|---|
| YouTube (through yt-dlp) | You search or play a YouTube song; the Home page finds picks | Your searches, and the videos to play or find similar songs for |
| [radio-browser.info](https://www.radio-browser.info) | You open Radio or search stations | Genre or station names you search for |
| Radio stations | You play a station; station logos are looked up | The usual request to play the stream or load the station's website |
| [LRCLIB](https://lrclib.net) | A song starts playing | The song's title and artist, to find its lyrics |
| [SponsorBlock](https://sponsor.ajay.app) | A YouTube song starts playing, unless *Skip non-music parts* is off | The first 4 characters of a hash of the video's ID, shared by many videos, so it can't tell which one plays |
| [GitHub](https://github.com/Agapenordev/sonavelt/releases) | At start, to check for a new version; when you install one | Only the request for the latest release |

Each service handles requests under its own privacy policy:
[YouTube / Google](https://policies.google.com/privacy),
[radio-browser.info](https://www.radio-browser.info/faq),
[LRCLIB](https://lrclib.net),
[SponsorBlock](https://wiki.sponsor.ajay.app/w/Privacy_Policy),
[GitHub](https://docs.github.com/site-policy/privacy-policies/github-general-privacy-statement).
