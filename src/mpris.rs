//! Media keys, lock screens and desktop widgets control Sonavelt and show what's playing: MPRIS over D-Bus on Linux,
//! System Media Transport Controls on Windows. Commands arrive on the same channel as the tray's.

/// What the desktop should show. Compared each frame; a change notifies listeners.
#[cfg_attr(not(any(target_os = "linux", windows)), allow(dead_code))]
#[derive(Clone, Default, PartialEq)]
pub struct Now {
    /// "Playing", "Paused" or "Stopped"
    pub status: &'static str,
    pub id: u64,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub art: Option<String>,
    pub length: Option<f64>,
    pub volume: f64,
}

#[cfg(target_os = "linux")]
pub use dbus::Mpris;

#[cfg(target_os = "linux")]
mod dbus {
    use super::Now;
    use crate::tray::TrayCmd;
    use eframe::egui;
    use std::collections::HashMap;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicI64, Ordering::Relaxed};
    use std::sync::mpsc::Sender;
    use zbus::zvariant::{ObjectPath, OwnedValue, Value};

    const PATH: &str = "/org/mpris/MediaPlayer2";

    pub struct Mpris {
        conn: zbus::blocking::Connection,
        last: Now,
        position_us: Arc<AtomicI64>,
    }

    struct Root {
        tx: Sender<TrayCmd>,
        ctx: egui::Context,
    }

    struct Player {
        tx: Sender<TrayCmd>,
        ctx: egui::Context,
        now: Now,
        position_us: Arc<AtomicI64>,
    }

    fn send(tx: &Sender<TrayCmd>, ctx: &egui::Context, c: TrayCmd) {
        let _ = tx.send(c);
        ctx.request_repaint();
    }

    #[zbus::interface(name = "org.mpris.MediaPlayer2")]
    impl Root {
        fn raise(&self) {
            send(&self.tx, &self.ctx, TrayCmd::Show);
        }
        fn quit(&self) {
            send(&self.tx, &self.ctx, TrayCmd::Quit);
        }
        #[zbus(property)]
        fn can_quit(&self) -> bool {
            true
        }
        #[zbus(property)]
        fn can_raise(&self) -> bool {
            true
        }
        #[zbus(property)]
        fn has_track_list(&self) -> bool {
            false
        }
        #[zbus(property)]
        fn identity(&self) -> String {
            "Sonavelt".into()
        }
        #[zbus(property)]
        fn desktop_entry(&self) -> String {
            "sonavelt".into()
        }
        #[zbus(property)]
        fn supported_uri_schemes(&self) -> Vec<String> {
            vec![]
        }
        #[zbus(property)]
        fn supported_mime_types(&self) -> Vec<String> {
            vec![]
        }
    }

    #[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
    impl Player {
        fn play_pause(&self) {
            send(&self.tx, &self.ctx, TrayCmd::Toggle);
        }
        fn play(&self) {
            if self.now.status != "Playing" {
                send(&self.tx, &self.ctx, TrayCmd::Toggle);
            }
        }
        fn pause(&self) {
            if self.now.status == "Playing" {
                send(&self.tx, &self.ctx, TrayCmd::Toggle);
            }
        }
        // shortcut: Stop pauses rather than unloading the song, which is what people expect from a key press
        fn stop(&self) {
            self.pause();
        }
        fn next(&self) {
            send(&self.tx, &self.ctx, TrayCmd::Next);
        }
        fn previous(&self) {
            send(&self.tx, &self.ctx, TrayCmd::Prev);
        }
        fn seek(&self, offset_us: i64) {
            let to = self.position_us.load(Relaxed) + offset_us;
            send(&self.tx, &self.ctx, TrayCmd::SeekTo(to.max(0) as f64 / 1e6));
        }
        fn set_position(&self, track: ObjectPath<'_>, position_us: i64) {
            if track.as_str() == track_path(self.now.id).as_str() {
                send(&self.tx, &self.ctx, TrayCmd::SeekTo(position_us.max(0) as f64 / 1e6));
            }
        }
        fn open_uri(&self, _uri: String) {}

        #[zbus(property)]
        fn playback_status(&self) -> String {
            self.now.status.into()
        }
        #[zbus(property)]
        fn rate(&self) -> f64 {
            1.0
        }
        #[zbus(property)]
        fn minimum_rate(&self) -> f64 {
            1.0
        }
        #[zbus(property)]
        fn maximum_rate(&self) -> f64 {
            1.0
        }
        #[zbus(property)]
        fn metadata(&self) -> HashMap<String, OwnedValue> {
            metadata(&self.now)
        }
        // shortcut: read-only; widgets that set the volume get an error. Add a setter if anyone asks
        #[zbus(property)]
        fn volume(&self) -> f64 {
            self.now.volume
        }
        #[zbus(property(emits_changed_signal = "false"))]
        fn position(&self) -> i64 {
            self.position_us.load(Relaxed)
        }
        #[zbus(property)]
        fn can_go_next(&self) -> bool {
            true
        }
        #[zbus(property)]
        fn can_go_previous(&self) -> bool {
            true
        }
        #[zbus(property)]
        fn can_play(&self) -> bool {
            self.now.status != "Stopped"
        }
        #[zbus(property)]
        fn can_pause(&self) -> bool {
            self.now.status != "Stopped"
        }
        #[zbus(property)]
        fn can_seek(&self) -> bool {
            self.now.length.is_some()
        }
        #[zbus(property)]
        fn can_control(&self) -> bool {
            true
        }
    }

    fn track_path(id: u64) -> ObjectPath<'static> {
        ObjectPath::try_from(format!("/org/sonavelt/track/{id}")).expect("valid object path")
    }

    fn owned<'a>(v: impl Into<Value<'a>>) -> OwnedValue {
        OwnedValue::try_from(v.into()).expect("plain values never hold file descriptors")
    }

    fn metadata(n: &Now) -> HashMap<String, OwnedValue> {
        let mut m = HashMap::new();
        if n.status == "Stopped" {
            m.insert("mpris:trackid".into(), owned(ObjectPath::from_static_str_unchecked("/org/mpris/MediaPlayer2/TrackList/NoTrack")));
            return m;
        }
        m.insert("mpris:trackid".into(), owned(track_path(n.id)));
        m.insert("xesam:title".into(), owned(n.title.as_str()));
        m.insert("xesam:artist".into(), owned(vec![n.artist.as_str()]));
        if !n.album.is_empty() {
            m.insert("xesam:album".into(), owned(n.album.as_str()));
        }
        if let Some(art) = &n.art {
            m.insert("mpris:artUrl".into(), owned(art.as_str()));
        }
        if let Some(len) = n.length {
            m.insert("mpris:length".into(), owned((len * 1e6) as i64));
        }
        m
    }

    impl Mpris {
        /// Register on the session bus; `None` if there is no bus or another Sonavelt holds the name.
        pub fn spawn(tx: Sender<TrayCmd>, ctx: egui::Context) -> Option<Self> {
            let position_us = Arc::new(AtomicI64::new(0));
            let player = Player { tx: tx.clone(), ctx: ctx.clone(), now: Now { status: "Stopped", ..Default::default() }, position_us: position_us.clone() };
            let conn = zbus::blocking::connection::Builder::session()
                .and_then(|b| b.name("org.mpris.MediaPlayer2.sonavelt"))
                .and_then(|b| b.serve_at(PATH, Root { tx, ctx }))
                .and_then(|b| b.serve_at(PATH, player))
                .and_then(|b| b.build())
                .map_err(|e| eprintln!("media controls unavailable: {e}"))
                .ok()?;
            Some(Self { conn, last: Now { status: "Stopped", ..Default::default() }, position_us })
        }

        /// A new window means a new egui context to wake when a command arrives.
        pub fn set_ctx(&self, ctx: &egui::Context) {
            let server = self.conn.object_server();
            if let Ok(root) = server.interface::<_, Root>(PATH) {
                root.get_mut().ctx = ctx.clone();
            }
            if let Ok(player) = server.interface::<_, Player>(PATH) {
                player.get_mut().ctx = ctx.clone();
            }
        }

        pub fn update(&mut self, now: Now, position: f64) {
            self.position_us.store((position * 1e6) as i64, Relaxed);
            if now == self.last {
                return;
            }
            if let Ok(player) = self.conn.object_server().interface::<_, Player>(PATH) {
                player.get_mut().now = now.clone();
            }
            let changed: HashMap<&str, OwnedValue> = HashMap::from([
                ("PlaybackStatus", owned(now.status)),
                ("Metadata", owned(Value::from(metadata(&now)))),
                ("Volume", owned(now.volume)),
                ("CanSeek", owned(now.length.is_some())),
                ("CanPlay", owned(now.status != "Stopped")),
                ("CanPause", owned(now.status != "Stopped")),
            ]);
            let _ = self.conn.emit_signal(
                None::<()>,
                PATH,
                "org.freedesktop.DBus.Properties",
                "PropertiesChanged",
                &("org.mpris.MediaPlayer2.Player", changed, Vec::<&str>::new()),
            );
            self.last = now;
        }
    }
}

#[cfg(windows)]
pub use smtc::Mpris;

#[cfg(windows)]
mod smtc {
    use super::Now;
    use crate::tray::TrayCmd;
    use eframe::egui;
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    use std::sync::mpsc::Sender;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};
    use windows::Foundation::{TimeSpan, TypedEventHandler, Uri};
    use windows::Media::Playback::MediaPlayer;
    use windows::Media::{
        MediaPlaybackStatus, MediaPlaybackType, PlaybackPositionChangeRequestedEventArgs, SystemMediaTransportControls, SystemMediaTransportControlsButton,
        SystemMediaTransportControlsButtonPressedEventArgs, SystemMediaTransportControlsTimelineProperties,
    };
    use windows::Storage::Streams::RandomAccessStreamReference;
    use windows::core::{HSTRING, Ref, Result};

    pub struct Mpris {
        controls: SystemMediaTransportControls,
        /// Plays nothing: controls that don't belong to a window outlive it, so they work while Sonavelt is in the tray.
        _player: MediaPlayer,
        ctx: Arc<Mutex<egui::Context>>,
        playing: Arc<AtomicBool>,
        last: Now,
        told: (Instant, f64),
    }

    fn span(secs: f64) -> TimeSpan {
        TimeSpan { Duration: (secs.max(0.0) * 1e7) as i64 }
    }

    impl Mpris {
        pub fn spawn(tx: Sender<TrayCmd>, ctx: egui::Context) -> Option<Self> {
            Self::register(tx, ctx).map_err(|e| eprintln!("media controls unavailable: {e}")).ok()
        }

        fn register(tx: Sender<TrayCmd>, ctx: egui::Context) -> Result<Self> {
            let player = MediaPlayer::new()?;
            // ours to run, not the player's
            player.CommandManager()?.SetIsEnabled(false)?;
            let controls = player.SystemMediaTransportControls()?;
            controls.SetIsPlayEnabled(true)?;
            controls.SetIsPauseEnabled(true)?;
            controls.SetIsStopEnabled(true)?;
            controls.SetIsNextEnabled(true)?;
            controls.SetIsPreviousEnabled(true)?;
            controls.SetIsEnabled(false)?;
            let (ctx, playing) = (Arc::new(Mutex::new(ctx)), Arc::new(AtomicBool::new(false)));
            let send = {
                let ctx = ctx.clone();
                move |cmd| {
                    let _ = tx.send(cmd);
                    ctx.lock().unwrap().request_repaint();
                }
            };
            let (on, press) = (playing.clone(), send.clone());
            controls.ButtonPressed(&TypedEventHandler::new(move |_, args: Ref<SystemMediaTransportControlsButtonPressedEventArgs>| {
                match args.ok()?.Button()? {
                    SystemMediaTransportControlsButton::Play if !on.load(Relaxed) => press(TrayCmd::Toggle),
                    // like MPRIS: Stop pauses rather than unloading the song
                    SystemMediaTransportControlsButton::Pause | SystemMediaTransportControlsButton::Stop if on.load(Relaxed) => press(TrayCmd::Toggle),
                    SystemMediaTransportControlsButton::Next => press(TrayCmd::Next),
                    SystemMediaTransportControlsButton::Previous => press(TrayCmd::Prev),
                    _ => {}
                }
                Ok(())
            }))?;
            controls.PlaybackPositionChangeRequested(&TypedEventHandler::new(move |_, args: Ref<PlaybackPositionChangeRequestedEventArgs>| {
                send(TrayCmd::SeekTo(args.ok()?.RequestedPlaybackPosition()?.Duration as f64 / 1e7));
                Ok(())
            }))?;
            Ok(Self { controls, _player: player, ctx, playing, last: Now { status: "Stopped", ..Default::default() }, told: (Instant::now(), 0.0) })
        }

        /// A new window means a new egui context to wake when a command arrives.
        pub fn set_ctx(&self, ctx: &egui::Context) {
            *self.ctx.lock().unwrap() = ctx.clone();
        }

        pub fn update(&mut self, now: Now, position: f64) {
            // Windows has no volume here, and dragging ours shouldn't send the song again
            let now = Now { volume: 0.0, ..now };
            let changed = now != self.last;
            // Windows moves the time on by itself: told again now and then, and after a seek
            let expected = self.told.1 + if now.status == "Playing" { self.told.0.elapsed().as_secs_f64() } else { 0.0 };
            if changed || self.told.0.elapsed() > Duration::from_secs(5) || (position - expected).abs() > 1.5 {
                self.told = (Instant::now(), position);
                let _ = self.show_time(&now, position);
            }
            if changed {
                self.playing.store(now.status == "Playing", Relaxed);
                let _ = self.show(&now);
                self.last = now;
            }
        }

        fn show_time(&self, now: &Now, position: f64) -> Result<()> {
            let t = SystemMediaTransportControlsTimelineProperties::new()?;
            // a station has no length: no time bar
            if let Some(length) = now.length {
                t.SetEndTime(span(length))?;
                t.SetMaxSeekTime(span(length))?;
                t.SetPosition(span(position.min(length)))?;
            }
            self.controls.UpdateTimelineProperties(&t)
        }

        fn show(&self, now: &Now) -> Result<()> {
            self.controls.SetIsEnabled(now.status != "Stopped")?;
            self.controls.SetPlaybackStatus(match now.status {
                "Playing" => MediaPlaybackStatus::Playing,
                "Paused" => MediaPlaybackStatus::Paused,
                _ => MediaPlaybackStatus::Stopped,
            })?;
            let shown = self.controls.DisplayUpdater()?;
            shown.ClearAll()?;
            if now.status != "Stopped" {
                shown.SetType(MediaPlaybackType::Music)?;
                let music = shown.MusicProperties()?;
                music.SetTitle(&HSTRING::from(&now.title))?;
                music.SetArtist(&HSTRING::from(&now.artist))?;
                music.SetAlbumTitle(&HSTRING::from(&now.album))?;
                // a picture it can't load shows none; the rest still counts
                if let Some(art) = now.art.as_deref().filter(|a| a.starts_with("http"))
                    && let Ok(picture) = Uri::CreateUri(&HSTRING::from(art)).and_then(|u| RandomAccessStreamReference::CreateFromUri(&u))
                {
                    shown.SetThumbnail(&picture)?;
                }
            }
            shown.Update()
        }
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
pub struct Mpris;

#[cfg(not(any(target_os = "linux", windows)))]
impl Mpris {
    pub fn spawn(_: std::sync::mpsc::Sender<crate::tray::TrayCmd>, _: eframe::egui::Context) -> Option<Self> {
        None
    }
    pub fn set_ctx(&self, _: &eframe::egui::Context) {}
    pub fn update(&mut self, _: Now, _: f64) {}
}
