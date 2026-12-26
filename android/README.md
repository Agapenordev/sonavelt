# Sonavelt for Android

The same app on your phone, with both sides. **YouTube**: a home feed, your channels, playlists, history, comments and
subtitles, and what you have on YouTube brought along from a Google Takeout file or a channel's link. **Music**: songs,
internet radio and your own files, with synced lyrics, picks that learn from what you play, Discover (your artists, new
songs and albums) and playlists imported from Spotify, YouTube or a file. Both sync with the desktop. In the car, Android Auto shows your picks, library and stations. Kotlin and Jetpack Compose; playback through Media3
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
signed by the Release workflow in a job of its own, after the build. A build of your own uses the debug
key, or the one in the `SONAVELT_KEYSTORE*` environment variables, and Android won't install a debug
build over a release one.

Gradle takes only libraries whose SHA-256 is in `gradle/verification-metadata.xml`. After changing one,
write the list again from an empty cache (a full one hides files from it), and look at what changed:

```bash
GRADLE_USER_HOME=$(mktemp -d) ./gradlew --write-verification-metadata sha256 --rerun-tasks :app:testDebugUnitTest :app:assembleRelease
```

## In a car

Android Auto lists only apps from Google Play until you allow others: in its settings, tap the version ten times,
then turn on *Unknown sources* in the developer settings, and choose Sonavelt under *Customize launcher*.

## License

This folder is [GPLv3](LICENSE), because NewPipeExtractor is. The rest of the repository (the
desktop app) stays [MIT](../LICENSE).
