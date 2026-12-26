//! Keeps the screen on while a video plays, as long as the value lives.

use std::sync::mpsc::{Receiver, Sender, channel};

pub struct Awake {
    _until_dropped: Sender<()>,
}

impl Awake {
    pub fn hold() -> Self {
        let (tx, rx) = channel();
        std::thread::spawn(move || hold(&rx));
        Self { _until_dropped: tx }
    }
}

/// The desktop lets go when the connection that asked closes.
#[cfg(target_os = "linux")]
fn hold(until: &Receiver<()>) {
    const NAME: &str = "org.freedesktop.ScreenSaver";
    let Ok(conn) = zbus::blocking::Connection::session() else { return };
    if conn.call_method(Some(NAME), "/org/freedesktop/ScreenSaver", Some(NAME), "Inhibit", &("Sonavelt", "Playing a video")).is_ok() {
        let _ = until.recv();
    }
}

/// Windows keeps this per thread, until the thread ends.
#[cfg(windows)]
fn hold(until: &Receiver<()>) {
    use windows_sys::Win32::System::Power::{ES_CONTINUOUS, ES_DISPLAY_REQUIRED, SetThreadExecutionState};
    // SAFETY: takes flags only
    unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_DISPLAY_REQUIRED) };
    let _ = until.recv();
}

/// macOS has a program for it, which also ends if Sonavelt does.
#[cfg(target_os = "macos")]
fn hold(until: &Receiver<()>) {
    let Ok(mut held) = std::process::Command::new("/usr/bin/caffeinate").args(["-d", "-w", &std::process::id().to_string()]).spawn() else { return };
    let _ = until.recv();
    let _ = held.kill();
    let _ = held.wait();
}
