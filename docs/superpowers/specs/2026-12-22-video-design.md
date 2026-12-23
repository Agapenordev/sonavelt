# YouTube side: videos beside the music, not in it

Approved 2026-12-22. Replaces the first idea of the same day, a video button in Now playing.

## Why
YouTube has YouTube and YouTube Music. Sonavelt has both in one native app, the same on PC and phone, without a
Google account.

## What
A switch, Music and YouTube, at the top of the sidebar (on the phone: at the top of the page). Each side has its own
pages, search and history. Nothing on one side changes the other's picks or history. They share the volume, Settings
and one player bar, which shows whichever was started last; starting one pauses the other.

Steps, each tested by the user before the next:
1. The switch, video search, and a video's page: player with full screen, title, channel, description, related videos
2. Channels: follow, import subscriptions from a file, a page per channel, new videos
3. Home feed (from the channels and what's related to what was watched), History with where you stopped, Watch later,
   likes
4. Comments, to read
5. Sync of all of it over Nostr; subtitles, quality choice, chapters

## Limits without an account
- Comments can be read, not written. Likes and dislikes stay in Sonavelt.
- YouTube's own Home is empty when signed out, so the feed is made here.
- Dislike counts are estimates from Return YouTube Dislike, which would see the video's id: off by default, or not at all.

Not included for now: live streams, Shorts as a feed, live chat, mobile Linux.

## How
- **PC**: `src/youtube.rs` asks the website's own address, signed out, and reads its answers. `src/tube.rs` holds the
  side's state and pages. A video has a sound engine of its own, so the music's queue and place are never touched.
  `src/video.rs` draws the picture: a second ffmpeg decodes it, and the sound is the clock.
- **Phone**: the same split. The picture and sound play in a player of their own.
- Up to 1080p on PC, 720p on the phone, never more than the size it's shown at, and only while it's on screen.

## Approaches
- ffmpeg and our own drawing (picked): nothing new to ship.
- libmpv: more complete, but a library to bundle on Windows and a second audio path.
