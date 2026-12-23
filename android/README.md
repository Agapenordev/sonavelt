# Sonavelt for Android

The same app on your phone, with both sides. **YouTube**: a home feed, your channels, playlists, history, comments and
subtitles, and what you have on YouTube brought along from a Google Takeout file or a channel's link. **Music**: songs,
internet radio and your own files, with synced lyrics, picks that learn from what you play, Discover (your artists, new
songs and albums) and playlists imported from Spotify, YouTube or a file. Both sync with the desktop. Kotlin and Jetpack Compose; playback through Media3
(ExoPlayer), YouTube through [NewPipeExtractor](https://github.com/TeamNewPipe/NewPipeExtractor).

Download `sonavelt-android.apk` from the [latest release](https://github.com/Agapenordev/sonavelt/releases/latest).
After that, Sonavelt updates itself: Settings › App.

## Build

Needs JDK 17+ and the Android SDK (platform 37.1). From this folder:

```bash
./gradlew :app:assembleRelease      # app/build/outputs/apk/release/app-release.apk
./gradlew :app:testDebugUnitTest    # offline tests, the same cases as the desktop's
```

The version comes from `../Cargo.toml`, so the desktop and the app ship together. Releases are
signed with the key in the `SONAVELT_KEYSTORE*` environment variables (the Release workflow sets
them from secrets); without them the build uses the debug key, and Android won't install that
over a release build.

## License

This folder is [GPLv3](LICENSE), because NewPipeExtractor is. The rest of the repository (the
desktop app) stays [MIT](../LICENSE).
