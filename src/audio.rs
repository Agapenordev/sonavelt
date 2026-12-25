//! Audio engine: ffmpeg decodes any input (file, radio stream, YouTube stream) to raw f32 PCM,
//! a reader thread buffers it, and a cpal callback plays it and reports per-channel levels for the meters.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, LazyLock, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// Mono samples kept of what was just played, for the spectrum view.
pub const SCOPE: usize = 2048;

static EPOCH: LazyLock<Instant> = LazyLock::new(Instant::now);

#[derive(Default)]
struct Shared {
    buf: Mutex<VecDeque<f32>>,
    levels: [AtomicU32; 2],
    paused: AtomicBool,
    volume: AtomicU32,
    frames_played: AtomicU64,
    /// When the last block was handed to the device, in microseconds since `EPOCH`, and its frames.
    block: (AtomicU64, AtomicU32),
    reader_done: AtomicBool,
    cancelled: AtomicBool,
    duration_ms: AtomicU64,
    error: Mutex<Option<String>>,
    /// The last `SCOPE` samples played, mixed to mono.
    scope: Mutex<VecDeque<f32>>,
}

#[derive(Clone)]
pub enum Input {
    FileOrUrl(String),
    YouTube(String, crate::sources::Address),
}

struct Prepared {
    id: String,
    at: f64,
    filter: Option<String>,
    shared: Arc<Shared>,
    since: std::time::Instant,
}

pub struct Engine {
    shared: Arc<Shared>,
    output: Arc<Mutex<Arc<Shared>>>,
    prepared: Option<Prepared>,
    _stream: cpal::Stream,
    rate: u32,
    channels: u16,
    input: Option<Input>,
    active: bool,
    offset: f64,
    /// ffmpeg audio filter (EQ, loudness, speed), applied from the next play or seek.
    pub filter: Option<String>,
    /// The speed `filter` plays at: one second of output is this many seconds of the song.
    pub speed: f64,
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.stop();
        self.cancel_prepared();
    }
}

impl Engine {
    pub fn new() -> Result<Self, String> {
        let device = cpal::default_host().default_output_device().ok_or("no audio output device")?;
        let supported = device.default_output_config().map_err(|e| e.to_string())?;
        let format = supported.sample_format();
        let config: cpal::StreamConfig = supported.config();
        let shared = Arc::new(Shared::default());
        shared.volume.store(0.7f32.to_bits(), Relaxed);
        // reserved up front so the audio callback never allocates
        shared.scope.lock().unwrap().reserve(SCOPE + 1);
        let output = Arc::new(Mutex::new(shared.clone()));
        let stream = match format {
            cpal::SampleFormat::I16 => build::<i16>(&device, &config, output.clone()),
            cpal::SampleFormat::U16 => build::<u16>(&device, &config, output.clone()),
            cpal::SampleFormat::I32 => build::<i32>(&device, &config, output.clone()),
            _ => build::<f32>(&device, &config, output.clone()),
        }?;
        stream.play().map_err(|e| e.to_string())?;
        Ok(Self {
            shared,
            output,
            prepared: None,
            _stream: stream,
            rate: config.sample_rate,
            channels: config.channels,
            input: None,
            active: false,
            offset: 0.0,
            filter: None,
            speed: 1.0,
        })
    }

    /// Start playing `input` (path or URL) from `seek` seconds.
    pub fn play(&mut self, input: &str, seek: f64) {
        self.start(Input::FileOrUrl(input.to_string()), seek);
    }

    /// Keep at most one decoder ahead. Its two-second buffer has no audio device attached.
    pub fn prepare(&mut self, id: &str, address: crate::sources::Address) {
        self.prepare_at(id, address, 0.0);
    }

    pub fn prepare_seek(&mut self, at: f64) {
        if let Some(Input::YouTube(id, address)) = self.input.clone()
            && !address.resolving()
            && !address.failed()
            && (at - self.position()).abs() > 1.0
        {
            self.prepare_at(&id, address, at);
        }
    }

    fn prepare_at(&mut self, id: &str, address: crate::sources::Address, at: f64) {
        if self.prepared.as_ref().is_some_and(|p| p.id == id && p.at == at && p.filter == self.filter) {
            return;
        }
        self.cancel_prepared();
        let shared = self.decode(Input::YouTube(id.to_owned(), address), at);
        self.prepared = Some(Prepared { id: id.into(), at, filter: self.filter.clone(), shared, since: std::time::Instant::now() });
    }

    /// Crossfading opens a second device stream for the incoming song.
    pub fn take_prepared(&mut self, old: &mut Self) {
        if (self.rate, self.channels) == (old.rate, old.channels) {
            self.prepared = old.prepared.take();
        }
    }

    fn cancel_prepared(&mut self) {
        if let Some(p) = self.prepared.take() {
            p.shared.cancelled.store(true, Relaxed);
        }
    }

    pub fn expire_prepared(&mut self) {
        if self.prepared.as_ref().is_some_and(|p| p.since.elapsed().as_secs() > 45) {
            self.cancel_prepared();
        }
    }

    pub fn start(&mut self, input: Input, seek: f64) {
        self.start_at(input, seek, false);
    }

    fn start_at(&mut self, input: Input, seek: f64, paused: bool) {
        let ready = self.prepared.take_if(|p| {
            seek == p.at && p.filter == self.filter && matches!(&input, Input::YouTube(id, _) if *id == p.id) && p.shared.error.lock().unwrap().is_none()
        });
        self.cancel_prepared();
        let next = ready.map_or_else(|| self.decode(input.clone(), seek), |p| p.shared);
        next.paused.store(paused, Relaxed);
        next.volume.store(self.shared.volume.load(Relaxed), Relaxed);
        self.shared.cancelled.store(true, Relaxed);
        self.shared = next;
        *self.output.lock().unwrap() = self.shared.clone();
        self.input = Some(input);
        self.active = true;
        self.offset = seek;
    }

    fn decode(&self, input: Input, seek: f64) -> Arc<Shared> {
        let shared = Arc::new(Shared::default());
        shared.scope.lock().unwrap().reserve(SCOPE + 1);
        let (sh, rate, ch) = (shared.clone(), self.rate, self.channels);
        let filter = self.filter.clone();
        thread::spawn(move || {
            let play = |path: &str, pipe| reader(&sh, path, pipe, seek, rate, ch, filter.as_deref());
            let result = match input {
                Input::FileOrUrl(path) => play(&path, None),
                Input::YouTube(id, address) => {
                    if crate::sources::play_stream(&id, &address, |url| play(url, None).is_ok(), || sh.cancelled.load(Relaxed)) {
                        Ok(())
                    } else if !sh.cancelled.load(Relaxed) {
                        crate::sources::youtube_pipe(&id).and_then(|mut child| {
                            let result = play("pipe:0", child.stdout.take());
                            let _ = child.kill();
                            let _ = child.wait();
                            result
                        })
                    } else {
                        return;
                    }
                }
            };
            if let Err(e) = result {
                *sh.error.lock().unwrap() = Some(e);
            }
            sh.reader_done.store(true, Relaxed);
        });
        shared
    }

    pub fn stop(&mut self) {
        self.shared.cancelled.store(true, Relaxed);
        self.shared.buf.lock().unwrap().clear();
        self.input = None;
        self.active = false;
    }

    pub fn seek(&mut self, t: f64) {
        // Discard already decoded samples without counting them as listening time.
        let mut buf = self.shared.buf.lock().unwrap();
        let delta = t - self.position();
        if let Some(samples) = buffered_skip(delta, self.speed, self.rate, self.channels, buf.len()) {
            buf.drain(..samples);
            self.offset += delta;
            return;
        }
        drop(buf);
        self.restart(t);
    }

    /// Sound changes must always restart the decoder, even inside the buffer.
    pub fn restart(&mut self, t: f64) {
        if let Some(input) = self.input.clone() {
            let paused = self.paused();
            let duration = self.shared.duration_ms.load(Relaxed);
            self.start_at(input, t.max(0.0), paused);
            let _ = self.shared.duration_ms.compare_exchange(0, duration, Relaxed, Relaxed);
        }
    }

    pub fn set_paused(&self, p: bool) {
        self.shared.paused.store(p, Relaxed);
    }
    pub fn paused(&self) -> bool {
        self.shared.paused.load(Relaxed)
    }
    pub fn set_volume(&self, v: f32) {
        self.shared.volume.store((v * v).to_bits(), Relaxed); // squared: closer to perceived loudness
    }
    pub fn active(&self) -> bool {
        self.active
    }
    pub fn elapsed_audio(&self) -> f64 {
        self.shared.frames_played.load(Relaxed) as f64 / self.rate as f64
    }
    pub fn position(&self) -> f64 {
        self.offset + self.elapsed_audio() * self.speed
    }
    /// `position` between two blocks too: it moves a block at a time, which a picture following it would show.
    pub fn clock(&self) -> f64 {
        let (at, frames) = (self.shared.block.0.load(Relaxed), self.shared.block.1.load(Relaxed));
        // the block being played counts as played already
        let left = frames as f64 / self.rate as f64 - (EPOCH.elapsed().as_micros() as u64).saturating_sub(at) as f64 / 1e6;
        self.position() - left.max(0.0) * self.speed
    }
    pub fn duration(&self) -> Option<f64> {
        let ms = self.shared.duration_ms.load(Relaxed);
        (ms > 0).then_some(ms as f64 / 1000.0)
    }
    /// True once the decoder finished and every buffered sample was played.
    pub fn ended(&self) -> bool {
        self.active() && self.shared.reader_done.load(Relaxed) && self.shared.buf.lock().unwrap().len() < self.channels as usize
    }
    /// Goes on with a stream that ended before its song did (ffmpeg calls a dropped connection a normal end), or with a
    /// station, which has no end. False when it was the end, or when the last try got nowhere.
    pub fn resume(&mut self, station: bool) -> bool {
        let remote = self.input.as_ref().is_some_and(|i| !matches!(i, Input::FileOrUrl(path) if !path.starts_with("http")));
        let cut = station || self.duration().is_some_and(|d| self.position() + 5.0 < d);
        let go = remote && cut && self.elapsed_audio() > 5.0;
        if go {
            self.restart(if station { 0.0 } else { self.position() });
        }
        go
    }
    pub fn take_error(&self) -> Option<String> {
        self.shared.error.lock().unwrap().take()
    }
    /// The last `SCOPE` samples played (mono), and their sample rate.
    pub fn scope(&self) -> (Vec<f32>, u32) {
        (self.shared.scope.lock().unwrap().iter().copied().collect(), self.rate)
    }
    /// RMS of the last audio block, left and right.
    pub fn levels(&self) -> [f32; 2] {
        self.shared.levels.each_ref().map(|l| f32::from_bits(l.load(Relaxed)))
    }
}

fn buffered_skip(delta: f64, speed: f64, rate: u32, channels: u16, available: usize) -> Option<usize> {
    let frames = (delta * rate as f64 / speed).round() as usize;
    let count = frames.saturating_mul(channels as usize);
    (frames > 0 && count < available).then_some(count)
}

fn build<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    output: Arc<Mutex<Arc<Shared>>>,
) -> Result<cpal::Stream, String> {
    let ch = config.channels as usize;
    device
        .build_output_stream::<T, _, _>(
            *config,
            move |out: &mut [T], _| {
                let sh = output.lock().unwrap();
                let paused = sh.paused.load(Relaxed) || sh.cancelled.load(Relaxed);
                let vol = f32::from_bits(sh.volume.load(Relaxed));
                let mut buf = sh.buf.lock().unwrap();
                let mut frames = 0;
                let mut sq = [0.0f32; 2];
                let mut scope = sh.scope.lock().unwrap();
                for frame in out.chunks_mut(ch) {
                    let have = !paused && buf.len() >= ch;
                    let mut mono = 0.0;
                    for (c, s) in frame.iter_mut().enumerate() {
                        let v = if have { buf.pop_front().unwrap_or(0.0) } else { 0.0 };
                        sq[c.min(1)] += v * v;
                        mono += v;
                        *s = T::from_sample(v * vol);
                    }
                    scope.push_back(mono / ch as f32);
                    if scope.len() > SCOPE {
                        scope.pop_front();
                    }
                    frames += have as u64;
                }
                let n = (out.len() / ch).max(1) as f32;
                let mono = ch == 1;
                for (c, l) in sh.levels.iter().enumerate() {
                    let i = if mono { 0 } else { c };
                    l.store((sq[i] / n).sqrt().to_bits(), Relaxed);
                }
                sh.block.0.store(EPOCH.elapsed().as_micros() as u64, Relaxed);
                sh.block.1.store(frames as u32, Relaxed);
                sh.frames_played.fetch_add(frames, Relaxed);
            },
            |e| eprintln!("audio stream error: {e}"),
            None,
        )
        .map_err(|e| e.to_string())
}

fn reader(sh: &Arc<Shared>, input: &str, pipe: Option<std::process::ChildStdout>, seek: f64, rate: u32, ch: u16, filter: Option<&str>) -> Result<(), String> {
    let mut cmd = crate::sources::tool("ffmpeg");
    // -nostats: no progress lines, so the last stderr line is the error
    cmd.args(["-hide_banner", "-nostats", "-loglevel", "info"]);
    if input.starts_with("http") {
        // some stations and CDNs refuse ffmpeg's default "Lavf" agent with 403
        cmd.args(["-user_agent", "Mozilla/5.0 (X11; Linux x86_64) sonavelt/0.1"]);
        if input.contains(".googlevideo.com/") {
            cmd.args(["-rw_timeout", "4000000", "-reconnect", "1", "-reconnect_delay_max", "1"]);
        } else {
            // without a timeout a server that goes silent holds the read forever
            cmd.args(["-rw_timeout", "15000000", "-reconnect", "1", "-reconnect_streamed", "1", "-reconnect_delay_max", "5"]);
        }
    }
    if pipe.is_some() || input.contains(".googlevideo.com/") {
        cmd.args(["-probesize", "32768", "-analyzeduration", "100000"]);
    }
    if seek > 0.0 && pipe.is_none() {
        cmd.args(["-ss", &format!("{seek:.2}")]);
    }
    cmd.args(["-i", input, "-vn"]);
    // A pipe can only seek by decoding up to the requested point.
    if seek > 0.0 && pipe.is_some() {
        cmd.args(["-ss", &format!("{seek:.2}")]);
    }
    if let Some(f) = filter {
        cmd.args(["-af", f]);
    }
    cmd.args(["-f", "f32le", "-ac", &ch.to_string(), "-ar", &rate.to_string(), "pipe:1"]);
    let stdin = pipe.map_or_else(Stdio::null, Stdio::from);
    let mut child = cmd.stdin(stdin).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| format!("can't start ffmpeg: {e}"))?;

    // ffmpeg's stderr carries the duration ("Duration: 00:03:21.05") and the last error line.
    let last_err = Arc::new(Mutex::new(String::new()));
    let (sh2, last_err2, stderr) = (sh.clone(), last_err.clone(), child.stderr.take().unwrap());
    let words = thread::spawn(move || {
        read_stderr(BufReader::new(stderr), |line| {
            if let Some(d) = line.trim().strip_prefix("Duration: ").and_then(|s| s.split(',').next())
                && let Some(secs) = parse_hms(d)
            {
                sh2.duration_ms.store((secs * 1000.0) as u64, Relaxed);
            }
            *last_err2.lock().unwrap() = line.to_string();
        });
    });

    // A read blocked on a silent server never looks at `cancelled`, so a watcher kills the child instead.
    let mut out = child.stdout.take().unwrap();
    let child = Arc::new(Mutex::new(child));
    let finished = Arc::new(AtomicBool::new(false));
    let (watch, flag, done) = (child.clone(), sh.clone(), finished.clone());
    thread::spawn(move || {
        while !done.load(Relaxed) {
            if flag.cancelled.load(Relaxed) {
                let _ = watch.lock().unwrap().kill();
                return;
            }
            thread::sleep(Duration::from_millis(100));
        }
    });

    let mut bytes = [0u8; 16384];
    let mut carry = Vec::new();
    let mut total = 0usize;
    let samples_per_second = rate as usize * ch as usize;
    loop {
        if sh.cancelled.load(Relaxed) {
            break;
        }
        // Keep speculative playback small. Once playing, allow a five-second skip locally.
        let ahead = if sh.frames_played.load(Relaxed) == 0 { 2 } else { 8 };
        if sh.buf.lock().unwrap().len() > samples_per_second * ahead {
            thread::sleep(Duration::from_millis(20));
            continue;
        }
        let n = match out.read(&mut bytes) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        total += n;
        carry.extend_from_slice(&bytes[..n]);
        let whole = carry.len() / 4 * 4;
        let samples = carry[..whole].as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        sh.buf.lock().unwrap().extend(samples);
        carry.drain(..whole);
    }
    finished.store(true, Relaxed);
    let cancelled = sh.cancelled.load(Relaxed);
    let mut running = child.lock().unwrap();
    if cancelled {
        let _ = running.kill();
    }
    let status = running.wait();
    if cancelled {
        return Ok(());
    }
    // it has exited, so this ends too: now what it said is known
    let _ = words.join();
    // nothing after a seek to the very end is the end, not a failure; anywhere else it is one, a dropped connection too
    let length = sh.duration_ms.load(Relaxed) as f64 / 1000.0;
    let past_the_end = length > 0.0 && seek + 0.5 >= length && status.is_ok_and(|s| s.success());
    if total == 0 && !past_the_end {
        let msg = last_err.lock().unwrap().clone();
        return Err(if msg.is_empty() { "playback failed".into() } else { msg });
    }
    Ok(())
}

/// Longest stderr line kept; the rest of a longer line is dropped, so one line can't grow without bound.
const STDERR_LINE: usize = 8192;

/// Calls `on_line` for each non-blank line of ffmpeg's stderr, until the pipe closes. `\r` ends a line too (progress
/// updates use it), and bytes that aren't UTF-8 are replaced rather than ending the read.
fn read_stderr(mut input: impl BufRead, mut on_line: impl FnMut(&str)) {
    let mut line = Vec::new();
    loop {
        let avail = match input.fill_buf() {
            Ok([]) => break,
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        let stop = avail.iter().position(|&c| c == b'\n' || c == b'\r');
        let text = &avail[..stop.unwrap_or(avail.len())];
        let room = STDERR_LINE.saturating_sub(line.len());
        line.extend_from_slice(&text[..text.len().min(room)]);
        let used = stop.map_or(avail.len(), |i| i + 1);
        input.consume(used);
        if stop.is_some() {
            emit(&mut line, &mut on_line);
        }
    }
    emit(&mut line, &mut on_line);
}

fn emit(line: &mut Vec<u8>, on_line: &mut impl FnMut(&str)) {
    let text = String::from_utf8_lossy(line).into_owned();
    if !text.trim().is_empty() {
        on_line(&text);
    }
    line.clear();
}

fn parse_hms(s: &str) -> Option<f64> {
    let mut parts = s.split(':');
    let (h, m, sec) = (parts.next()?, parts.next()?, parts.next()?);
    Some(h.parse::<f64>().ok()? * 3600.0 + m.parse::<f64>().ok()? * 60.0 + sec.parse::<f64>().ok()?)
}

#[cfg(test)]
mod tests {
    #[test]
    fn buffered_seeks_skip_only_complete_available_frames() {
        assert_eq!(super::buffered_skip(5.0, 1.0, 48000, 2, 600000), Some(480000));
        assert_eq!(super::buffered_skip(5.0, 1.25, 48000, 2, 600000), Some(384000));
        assert_eq!(super::buffered_skip(5.0, 1.0, 48000, 2, 480000), None);
        assert_eq!(super::buffered_skip(-5.0, 1.0, 48000, 2, 600000), None);
    }

    #[test]
    fn parses_ffmpeg_duration() {
        assert_eq!(super::parse_hms("00:03:21.50"), Some(201.5));
        assert_eq!(super::parse_hms("N/A"), None);
    }

    #[test]
    fn stderr_is_read_to_the_end_whatever_it_holds() {
        let mut lines = Vec::new();
        super::read_stderr(&b"  Duration: 00:03:21.50, start: 0.0\n\xff\xfe bad\rframe=  1\r\n"[..], |l| lines.push(l.to_string()));
        assert_eq!(lines, ["  Duration: 00:03:21.50, start: 0.0", "\u{fffd}\u{fffd} bad", "frame=  1"]);
    }

    #[test]
    fn stderr_lines_are_capped() {
        let mut lens = Vec::new();
        let input = [vec![b'a'; super::STDERR_LINE * 3], b"\nend\n".to_vec()].concat();
        super::read_stderr(&input[..], |l| lens.push(l.len()));
        assert_eq!(lens, [super::STDERR_LINE, 3]);
    }

    // Needs ffmpeg; run with `cargo test -- --ignored past_the_end`.
    #[test]
    #[ignore]
    fn a_seek_past_the_end_is_the_end_and_no_failure() {
        let file = std::env::temp_dir().join(format!("sonavelt-seek-{}.wav", std::process::id()));
        // a second of silence: 8 kHz, mono, 16 bits
        let mut wav = b"RIFF\xa4\x3e\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\x80\x3e\0\0".to_vec();
        wav.resize(44 + 16000, 0);
        std::fs::write(&file, wav).unwrap();
        let play = |path: &str, seek| {
            let sh = std::sync::Arc::<super::Shared>::default();
            super::reader(&sh, path, None, seek, 48000, 2, None).map(|()| sh.buf.lock().unwrap().len())
        };
        let path = file.to_str().unwrap();
        assert!(play(path, 0.5).unwrap() > 0);
        assert_eq!(play(path, 1.0), Ok(0));
        assert_eq!(play(path, 9.0), Ok(0));
        std::fs::remove_file(&file).unwrap();
        assert!(play(path, 9.0).is_err(), "a file that isn't there");
    }

    // Sound device + ffmpeg; run with `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn engine_plays_and_seeks() {
        let file = std::env::temp_dir().join(format!("sonavelt-{}.wav", std::process::id()));
        assert!(crate::sources::tool("ffmpeg").args(["-v", "error", "-f", "lavfi", "-i", "sine=duration=110", "-y"]).arg(&file).status().unwrap().success());
        let mut e = super::Engine::new().unwrap();
        e.set_volume(0.0);
        let start = std::time::Instant::now();
        e.play(file.to_str().unwrap(), 0.0);
        while e.position() < 0.05 {
            assert!(start.elapsed().as_secs() < 5);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        eprintln!("first local audio after {:?}", start.elapsed());
        std::thread::sleep(std::time::Duration::from_millis(700));
        assert!(e.position() > 0.5, "position {}", e.position());
        assert!(e.duration().is_some_and(|d| d > 60.0));
        assert!(e.levels()[0] > 0.0);
        e.set_paused(true);
        let heard = e.elapsed_audio();
        e.seek(e.position() + 5.0);
        assert!(e.paused());
        assert_eq!(e.elapsed_audio(), heard);
        e.seek(100.0);
        std::thread::sleep(std::time::Duration::from_millis(150));
        assert_eq!(e.position(), 100.0);
        e.set_paused(false);
        std::thread::sleep(std::time::Duration::from_millis(800));
        let _ = std::fs::remove_file(file);
        assert!(e.position() > 100.2 && !e.ended(), "position {}", e.position());
    }
}

#[cfg(test)]
mod resume_tests {
    use std::io::{Read, Write};

    // Sound device + ffmpeg, about 20 s; run with `cargo test -- --ignored dropped`.
    #[test]
    #[ignore]
    fn a_dropped_connection_goes_on_where_it_stopped() {
        let file = std::env::temp_dir().join(format!("sonavelt-cut-{}.mp3", std::process::id()));
        assert!(crate::sources::tool("ffmpeg").args(["-v", "error", "-f", "lavfi", "-i", "sine=duration=60", "-y"]).arg(&file).status().unwrap().success());
        let data = std::fs::read(&file).unwrap();
        let _ = std::fs::remove_file(file);
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/a.mp3", server.local_addr().unwrap());
        let back = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let up = back.clone();
        std::thread::spawn(move || {
            for (n, conn) in server.incoming().flatten().enumerate() {
                let mut conn = conn;
                let mut req = [0; 2048];
                let got = conn.read(&mut req).unwrap_or(0);
                let up = up.load(std::sync::atomic::Ordering::Relaxed);
                if n > 0 && !up {
                    continue;
                }
                let req = String::from_utf8_lossy(&req[..got]).to_lowercase();
                let from = req.split("range: bytes=").nth(1).and_then(|r| r.split('-').next()?.parse::<usize>().ok()).unwrap_or(0);
                let end = if up { data.len() } else { data.len() / 5 };
                let (total, last) = (data.len(), data.len() - 1);
                let _ = write!(
                    conn,
                    "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {from}-{last}/{total}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    total - from
                );
                let _ = conn.write_all(&data[from.min(end)..end]);
            }
        });
        let mut e = super::Engine::new().unwrap();
        e.set_volume(0.0);
        e.play(&url, 0.0);
        let start = std::time::Instant::now();
        while !e.ended() {
            assert!(e.take_error().is_none() && start.elapsed().as_secs() < 40);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let at = e.position();
        assert!((8.0..16.0).contains(&at), "what had arrived was played: {at}");
        back.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(e.resume(false));
        while e.elapsed_audio() < 0.5 {
            assert!(e.take_error().is_none() && start.elapsed().as_secs() < 50);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(e.position() > at && !e.ended());
        assert!(!e.resume(false), "nothing new was heard since the last try");
    }
}

#[cfg(test)]
mod stream_tests {
    // Network + sound device; run with `cargo test -- --ignored stream`.
    #[test]
    #[ignore]
    fn youtube_stream_starts_without_saving_audio() {
        check_stream(false);
    }

    #[test]
    #[ignore]
    fn youtube_stream_from_prepared_audio_starts_at_once() {
        check_stream(true);
    }

    fn check_stream(warm: bool) {
        let id = "kJQP7kiw5Fk";
        let address = crate::sources::Address::default();
        let mut e = super::Engine::new().unwrap();
        e.set_volume(0.0);
        e.filter = crate::library::Settings::default().audio_filter(true);
        if warm {
            let start = std::time::Instant::now();
            e.prepare(id, address.clone());
            let prepared = &e.prepared.as_ref().unwrap().shared;
            while prepared.buf.lock().unwrap().is_empty() {
                assert!(start.elapsed().as_secs() < 35 && prepared.error.lock().unwrap().is_none(), "preparation failed");
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            eprintln!("prepared after {:?}", start.elapsed());
            assert!(!e.active());
        }
        let t0 = std::time::Instant::now();
        e.start(super::Input::YouTube(id.into(), address.clone()), 0.0);
        while e.position() < 0.05 {
            assert!(e.take_error().is_none(), "stream could not start");
            assert!(t0.elapsed().as_secs() < 20, "no audio after 20s");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        eprintln!("first audio after {:?}, warm={warm}", t0.elapsed());
        if warm {
            assert!(t0.elapsed().as_secs_f64() < 0.5);
        }
        eprintln!("direct audio formats: {}", crate::sources::youtube_urls(id, &address).len());
        for target in [110.0, 32.0, 150.0] {
            if target == 150.0 {
                e.prepare_seek(target);
                std::thread::sleep(std::time::Duration::from_millis(600));
            }
            let start = std::time::Instant::now();
            e.seek(target);
            while e.elapsed_audio() < 0.05 {
                assert!(e.take_error().is_none(), "seek failed");
                assert!(start.elapsed().as_secs() < 20, "no audio after seek");
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            assert!(e.position() >= target + 0.05);
            eprintln!("audio after seek to {target}s: {:?}", start.elapsed());
        }
    }
}
