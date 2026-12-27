//! What the sound comes out of, by name, so that each output can keep an equalizer of its own. Asked only once the
//! equalizer is used. On Linux the sound server tells (PipeWire's or PulseAudio's, through `pactl`), elsewhere the system.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

static NOW: Mutex<Option<String>> = Mutex::new(None);
static CHANGED: AtomicBool = AtomicBool::new(false);
static WATCHED: AtomicBool = AtomicBool::new(false);

/// The output's name, once after each change.
pub fn changed() -> Option<String> {
    CHANGED.swap(false, Relaxed).then(|| NOW.lock().unwrap().clone()).flatten()
}

fn is(name: Option<String>, wake: &eframe::egui::Context) {
    let name = name.map(|n| n.trim().to_owned()).filter(|n| !n.is_empty());
    let mut now = NOW.lock().unwrap();
    if name.is_some() && *now != name {
        *now = name;
        CHANGED.store(true, Relaxed);
        wake.request_repaint();
    }
}

/// Follows the output from now on.
pub fn watch(ctx: &eframe::egui::Context) {
    if !WATCHED.swap(true, Relaxed) {
        let ctx = ctx.clone();
        std::thread::spawn(move || imp::follow(&ctx));
    }
}

/// Before the app ends.
pub fn stop() {
    imp::stop();
}

#[cfg(target_os = "linux")]
mod imp {
    use std::io::{BufRead, BufReader};
    use std::process::{Child, Command, Stdio};
    use std::sync::Mutex;

    static LISTENING: Mutex<Option<Child>> = Mutex::new(None);

    fn pactl(args: &[&str]) -> Command {
        let mut c = Command::new("pactl");
        c.args(args).env("LC_ALL", "C").stdin(Stdio::null()).stderr(Stdio::null());
        c
    }

    fn said(args: &[&str]) -> Option<String> {
        let out = pactl(args).output().ok().filter(|o| o.status.success())?;
        Some(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    fn ask() -> Option<String> {
        super::named(&said(&["info"])?, &said(&["list", "sinks"])?)
    }

    pub fn follow(ctx: &eframe::egui::Context) {
        super::is(ask(), ctx);
        let Ok(mut child) = pactl(&["subscribe"]).stdout(Stdio::piped()).spawn() else { return };
        let Some(events) = child.stdout.take() else { return };
        *LISTENING.lock().unwrap() = Some(child);
        // A volume drag can send hundreds of sink events. Only the current output matters.
        let (tx, changes) = std::sync::mpsc::sync_channel(1);
        std::thread::spawn(move || {
            for line in BufReader::new(events).lines().map_while(Result::ok) {
                if line.contains(" on server") || line.contains(" on sink #") {
                    let _ = tx.try_send(());
                }
            }
        });
        while changes.recv().is_ok() {
            std::thread::sleep(std::time::Duration::from_millis(300));
            let _ = changes.try_recv();
            super::is(ask(), ctx);
        }
    }

    pub fn stop() {
        if let Some(mut c) = LISTENING.lock().unwrap().take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod imp {
    use cpal::traits::{DeviceTrait, HostTrait};

    pub fn follow(ctx: &eframe::egui::Context) {
        loop {
            let device = cpal::default_host().default_output_device();
            super::is(device.and_then(|d| d.description().ok()).map(|d| d.name().to_owned()), ctx);
            std::thread::sleep(std::time::Duration::from_secs(2));
        }
    }

    pub fn stop() {}
}

/// The default output's name, from what `pactl info` and `pactl list sinks` say. Headphones in the socket and the speakers
/// beside it are one sink with two ports, while Bluetooth and USB ones are known by their own name.
#[cfg(target_os = "linux")]
fn named(info: &str, sinks: &str) -> Option<String> {
    let default = info.lines().find_map(|l| l.strip_prefix("Default Sink: "))?.trim();
    let sink = sinks.split("Sink #").find(|s| s.lines().any(|l| l.trim().strip_prefix("Name: ") == Some(default)))?;
    let value = |key: &str| sink.lines().find_map(|l| l.trim().strip_prefix(key)).map(str::trim);
    let whole = value("Description: ")?;
    if default.starts_with("bluez") || default.contains(".usb-") {
        return Some(whole.into());
    }
    let port = value("Active Port: ").and_then(|port| value(&format!("{port}: ")));
    // "Headphones (type: Headphones, priority: 9900, available)"
    let port = port.map(|p| p.split(" (").next().unwrap_or(p));
    Some(port.unwrap_or(whole).into())
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn an_output_by_its_name() {
        let sinks = "Sink #56\n\tState: RUNNING\n\tName: alsa_output.pci-0000_00_1f.3.analog-stereo\n\tDescription: Built-in Audio Analog Stereo\n\tPorts:\n\t\tanalog-output-speaker: Speakers (type: Speaker, priority: 10000, available)\n\t\tanalog-output-headphones: Headphones (type: Headphones, priority: 9900, available)\n\tActive Port: analog-output-headphones\n\tFormats:\n\t\tpcm\n\nSink #90\n\tName: bluez_output.AA_BB.1\n\tDescription: WH-1000XM4\n\tPorts:\n\t\theadset-output: Headset (type: Headset, priority: 0)\n\tActive Port: headset-output\n\nSink #91\n\tName: null\n\tDescription: Null Output\n";
        let by = |name: &str| named(&format!("Server Name: PulseAudio\nDefault Sink: {name}\nDefault Source: x\n"), sinks);
        assert_eq!(by("alsa_output.pci-0000_00_1f.3.analog-stereo").as_deref(), Some("Headphones"));
        assert_eq!(by("bluez_output.AA_BB.1").as_deref(), Some("WH-1000XM4"));
        assert_eq!(by("null").as_deref(), Some("Null Output"));
        assert_eq!(by("gone"), None);
    }
}
