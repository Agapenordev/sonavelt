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
    /// Waiting for its picture, which isn't a pause to anyone else.
    held: AtomicBool,
    volume: AtomicU32,
    frames_played: AtomicU64,
    /// When the last block was handed to the device, in microseconds since `EPOCH`, and its frames.
    block: (AtomicU64, AtomicU32),
    reader_done: AtomicBool,
    cancelled: AtomicBool,
    duration_ms: AtomicU64,
    /// Samples decoded so far, played or not.
    queued: AtomicU64,
    /// A live stream's own clock: from the first second of sound the broadcast's time in the second, until the next entry.
    /// There's more than one when some of it was missed.
    broadcast: Mutex<Vec<(f64, f64)>>,
    error: Mutex<Option<String>>,
    /// The last `SCOPE` samples played, mixed to mono.
    scope: Mutex<VecDeque<f32>>,
}

#[derive(Clone)]
pub enum Input {
    FileOrUrl(String),
    YouTube(String, crate::sources::Address),
}

impl Input {
    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Input::FileOrUrl(a), Input::FileOrUrl(b)) | (Input::YouTube(a, _), Input::YouTube(b, _)) => a == b,
            _ => false,
        }
    }
}

/// What the device plays: a song, and the one that goes on right after its last sample.
struct Output {
    now: Arc<Shared>,
    next: Option<Arc<Shared>>,
    eq: crate::eq::Voice,
}

struct Prepared {
    input: Input,
    at: f64,
    filter: Option<String>,
    shared: Arc<Shared>,
    since: std::time::Instant,
}

pub struct Engine {
    shared: Arc<Shared>,
    output: Arc<Mutex<Output>>,
    /// A song likely to be played next, or a place likely to be jumped to
    prepared: Option<Prepared>,
    /// The song that follows this one without a gap, lined up in its last seconds
    follow: Option<Prepared>,
    _stream: cpal::Stream,
    rate: u32,
    channels: u16,
    input: Option<Input>,
    active: bool,
    offset: f64,
    /// ffmpeg audio filter (loudness, speed), applied from the next play or seek.
    pub filter: Option<String>,
    /// The speed `filter` plays at: one second of output is this many seconds of the song.
    pub speed: f64,
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.stop();
        cancel(&mut self.prepared);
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
        let output = Arc::new(Mutex::new(Output { now: shared.clone(), next: None, eq: crate::eq::Voice::new(config.sample_rate) }));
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
            follow: None,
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

    /// Keep at most one decoder ahead. Its two-second buffer has no audio device attached.
    pub fn prepare(&mut self, id: &str, address: crate::sources::Address) {
        self.prepare_at(Input::YouTube(id.to_owned(), address), 0.0);
    }

    pub fn prepare_seek(&mut self, at: f64) {
        if let Some(Input::YouTube(id, address)) = self.input.clone()
            && !address.resolving()
            && !address.failed()
            && (at - self.position()).abs() > 1.0
        {
            self.prepare_at(Input::YouTube(id, address), at);
        }
    }

    fn prepare_at(&mut self, input: Input, at: f64) {
        if self.prepared.as_ref().is_some_and(|p| p.is(&input, at, &self.filter)) {
            return;
        }
        cancel(&mut self.prepared);
        self.prepared = Some(self.ahead(input, at));
    }

    fn ahead(&self, input: Input, at: f64) -> Prepared {
        Prepared { shared: self.decode(input.clone(), at), input, at, filter: self.filter.clone(), since: std::time::Instant::now() }
    }

    /// Lines up the song to go on with once this one has played to its end, or none. Asked for all along, since what's
    /// next can change up to the last moment. `start` with the same song takes it over, whether or not it has begun.
    pub fn follow_with(&mut self, next: Option<Input>) {
        if self.follow.is_none() && next.is_none() || self.crossed() {
            return;
        }
        if self.follow.as_ref().zip(next.as_ref()).is_some_and(|(f, input)| f.is(input, 0.0, &self.filter)) {
            return;
        }
        self.cancel_follow();
        let Some(input) = next else { return };
        let ready = self.prepared.take_if(|p| p.is(&input, 0.0, &self.filter));
        let follow = ready.unwrap_or_else(|| self.ahead(input, 0.0));
        self.output.lock().unwrap().next = Some(follow.shared.clone());
        self.follow = Some(follow);
    }

    /// All that is left of the song is waiting to be heard. Not when it stops well before its end: then `resume` goes on with it.
    pub fn finishing(&self) -> bool {
        if !self.active || !self.shared.reader_done.load(Relaxed) || self.shared.error.lock().unwrap().is_some() {
            return false;
        }
        let left = self.shared.buf.lock().unwrap().len() as f64 / self.channels as f64 / self.rate as f64;
        self.duration().is_some_and(|d| self.position() + left * self.speed + 5.0 >= d)
    }

    /// Whether the song lined up has already begun.
    fn crossed(&self) -> bool {
        self.follow.as_ref().is_some_and(|f| Arc::ptr_eq(&f.shared, &self.output.lock().unwrap().now))
    }

    fn cancel_follow(&mut self) {
        self.output.lock().unwrap().next = None;
        cancel(&mut self.follow);
    }

    /// Crossfading opens a second device stream for the incoming song.
    pub fn take_prepared(&mut self, old: &mut Self) {
        if (self.rate, self.channels) == (old.rate, old.channels) {
            self.prepared = old.prepared.take();
        }
    }

    pub fn expire_prepared(&mut self) {
        if self.prepared.as_ref().is_some_and(|p| p.since.elapsed().as_secs() > 45) {
            cancel(&mut self.prepared);
        }
    }

    /// Start playing `input` from `seek` seconds.
    pub fn start(&mut self, input: Input, seek: f64) {
        self.start_at(input, seek, false);
    }

    fn start_at(&mut self, input: Input, seek: f64, paused: bool) {
        let crossed = self.crossed();
        self.output.lock().unwrap().next = None;
        let fits = |p: &mut Prepared| p.is(&input, seek, &self.filter) && p.shared.error.lock().unwrap().is_none();
        let follow = self.follow.take_if(fits);
        // paused in the moment since it began
        let paused = paused || crossed && follow.as_ref().is_some_and(|f| f.shared.paused.load(Relaxed));
        let ready = follow.or_else(|| self.prepared.take_if(fits));
        cancel(&mut self.follow);
        cancel(&mut self.prepared);
        let next = ready.map_or_else(|| self.decode(input.clone(), seek), |p| p.shared);
        next.paused.store(paused, Relaxed);
        next.held.store(self.shared.held.load(Relaxed), Relaxed);
        next.volume.store(self.shared.volume.load(Relaxed), Relaxed);
        self.shared.cancelled.store(true, Relaxed);
        self.shared = next;
        let mut output = self.output.lock().unwrap();
        // A gapless handoff has already started in the callback.
        if !Arc::ptr_eq(&output.now, &self.shared) {
            output.eq.reset();
            output.now = self.shared.clone();
        }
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
                    let stream = |address: &crate::sources::Address| {
                        crate::sources::play_stream(&id, address, |url| play(url, None).is_ok(), || sh.cancelled.load(Relaxed))
                    };
                    if stream(&address) {
                        // a live stream breaks off now and then, and its addresses run out after some hours
                        let mut before = 0;
                        while sh.goes_on(&id, before) {
                            before = sh.queued.load(Relaxed);
                            stream(&Default::default());
                        }
                        Ok(())
                    } else if !sh.cancelled.load(Relaxed) {
                        crate::sources::youtube_pipe(&id).and_then(|mut child| {
                            let result = play("pipe:0", child.stdout.take());
                            let _ = child.kill();
                            let _ = child.wait();
                            result.map_err(|e| {
                                let mut said = String::new();
                                let _ = child.stderr.take().map(|mut s| s.read_to_string(&mut said));
                                crate::sources::pipe_error(&said).unwrap_or(e)
                            })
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
        self.cancel_follow();
        self.shared.cancelled.store(true, Relaxed);
        self.shared.buf.lock().unwrap().clear();
        self.input = None;
        self.active = false;
    }

    pub fn seek(&mut self, t: f64) {
        // Discard already decoded samples without counting them as listening time.
        let mut output = self.output.lock().unwrap();
        let mut buf = self.shared.buf.lock().unwrap();
        let delta = t - self.position();
        if let Some(samples) = buffered_skip(delta, self.speed, self.rate, self.channels, buf.len()) {
            buf.drain(..samples);
            output.eq.reset();
            self.offset += delta;
            return;
        }
        drop(buf);
        drop(output);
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
        self.output.lock().unwrap().now.paused.store(p, Relaxed);
    }
    /// Silent until it's let go, with everything else as if it played.
    pub fn hold(&self, h: bool) {
        self.shared.held.store(h, Relaxed);
    }
    pub fn paused(&self) -> bool {
        self.shared.paused.load(Relaxed)
    }
    pub fn set_volume(&self, v: f32) {
        let v = (v * v).to_bits(); // squared: closer to perceived loudness
        self.shared.volume.store(v, Relaxed);
        self.output.lock().unwrap().now.volume.store(v, Relaxed);
    }
    pub fn active(&self) -> bool {
        self.active
    }
    pub fn elapsed_audio(&self) -> f64 {
        self.shared.frames_played.load(Relaxed) as f64 / self.rate as f64
    }
    /// Where it is in the song, in seconds; in a live stream the broadcast's own time, which its picture has too.
    pub fn position(&self) -> f64 {
        let played = self.elapsed_audio();
        self.shared.on_air(played).unwrap_or(self.offset + played * self.speed)
    }
    pub fn live(&self) -> bool {
        self.shared.on_air(0.0).is_some()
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
        if !self.active() || !self.shared.reader_done.load(Relaxed) || self.shared.buf.lock().unwrap().len() >= self.channels as usize {
            return false;
        }
        let output = self.output.lock().unwrap();
        !Arc::ptr_eq(&output.now, &self.shared) || !output.eq.pending()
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

impl Shared {
    fn on_air(&self, played: f64) -> Option<f64> {
        let marks = self.broadcast.lock().unwrap();
        let (from, time) = marks.iter().rev().find(|m| m.0 <= played).or(marks.first())?;
        Some(time + played - from)
    }

    /// Sound of a live stream from second `at` on is from the broadcast's `time`.
    fn aired(&self, at: f64, time: f64) {
        // times are rounded a little differently each time
        if self.on_air(at).is_none_or(|t| (t - time).abs() > 0.1) {
            self.broadcast.lock().unwrap().push((at, time));
        }
    }

    /// Whether a live stream that stopped is worth asking for again: not when it's over, or gave nothing since `before`.
    fn goes_on(&self, id: &str, before: u64) -> bool {
        self.on_air(0.0).is_some()
            && self.queued.load(Relaxed) > before + 100_000
            && (0..4)
                .find_map(|n| {
                    thread::sleep(Duration::from_secs(n));
                    if self.cancelled.load(Relaxed) { Some(false) } else { crate::sources::still_live(id) }
                })
                .unwrap_or(false)
    }
}

impl Prepared {
    fn is(&self, input: &Input, at: f64, filter: &Option<String>) -> bool {
        self.input.same(input) && self.at == at && self.filter == *filter
    }
}

fn cancel(prepared: &mut Option<Prepared>) {
    if let Some(p) = prepared.take() {
        p.shared.cancelled.store(true, Relaxed);
    }
}

fn buffered_skip(delta: f64, speed: f64, rate: u32, channels: u16, available: usize) -> Option<usize> {
    let frames = (delta * rate as f64 / speed).round() as usize;
    let count = frames.saturating_mul(channels as usize);
    (frames > 0 && count < available).then_some(count)
}

fn build<T: SizedSample + FromSample<f32>>(device: &cpal::Device, config: &cpal::StreamConfig, output: Arc<Mutex<Output>>) -> Result<cpal::Stream, String> {
    let ch = config.channels as usize;
    device
        .build_output_stream::<T, _, _>(
            *config,
            move |out: &mut [T], _| fill(out, ch, &mut output.lock().unwrap()),
            |e| eprintln!("audio stream error: {e}"),
            None,
        )
        .map_err(|e| e.to_string())
}

/// The next block for the device. When the song ends inside it, the one lined up begins at the very next sample. Never
/// allocates or frees: whoever lined it up holds on to both.
fn fill<T: SizedSample + FromSample<f32>>(out: &mut [T], ch: usize, output: &mut Output) {
    let mut at = 0;
    output.eq.listen();
    loop {
        // asked before looking at what is left: nothing is added after it
        let done = output.now.reader_done.load(Relaxed);
        at += play(&mut out[at..], ch, &output.now, &mut output.eq, done && output.next.is_some());
        if at == out.len() {
            return;
        }
        // not decoded in time, or not at all: the rest is silence, as at the end of any song
        let ready = output.next.take_if(|n| n.error.lock().unwrap().is_none() && n.buf.lock().unwrap().len() >= ch);
        let Some(next) = ready else {
            play(&mut out[at..], ch, &output.now, &mut output.eq, false);
            return;
        };
        next.volume.store(output.now.volume.load(Relaxed), Relaxed);
        output.now = next;
    }
}

/// Plays what `sh` has into `out`, then silence, or with `stop` only up to its last sample. How much of `out` was filled.
fn play<T: SizedSample + FromSample<f32>>(out: &mut [T], ch: usize, sh: &Shared, eq: &mut crate::eq::Voice, stop: bool) -> usize {
    let paused = sh.paused.load(Relaxed) || sh.held.load(Relaxed) || sh.cancelled.load(Relaxed);
    let vol = f32::from_bits(sh.volume.load(Relaxed));
    let most = 0.99 / vol.max(0.1);
    let mut buf = sh.buf.lock().unwrap();
    let frames = if paused { 0 } else { (buf.len() / ch).min(out.len() / ch) };
    let len = if stop && !paused { frames * ch } else { out.len() };
    let out = &mut out[..len];
    let done = sh.reader_done.load(Relaxed);
    if frames == 0 && (paused || !done || !eq.pending()) {
        out.fill(T::from_sample(0.0));
        sh.scope.lock().unwrap().clear();
        for l in &sh.levels {
            l.store(0, Relaxed);
        }
        sh.block.1.store(0, Relaxed);
        return len;
    }
    let mut sq = [0.0f32; 2];
    let mut scope = sh.scope.lock().unwrap();
    let mut samples = buf.drain(..frames * ch);
    for (i, frame) in out.chunks_mut(ch).enumerate() {
        let mut mono = 0.0;
        // more channels than a device has
        let mut now = [0.0f32; 32];
        if i < frames {
            for (c, v) in samples.by_ref().take(ch).enumerate() {
                now[c.min(31)] = v;
            }
            eq.frame(&mut now[..ch.min(32)], most);
        } else if done {
            eq.drain(&mut now[..ch.min(32)], most);
        }
        for (c, s) in frame.iter_mut().enumerate() {
            let v = now[c.min(31)];
            sq[c.min(1)] += v * v;
            mono += v;
            *s = T::from_sample(v * vol);
        }
        scope.push_back(mono / ch as f32);
        if scope.len() > SCOPE {
            scope.pop_front();
        }
    }
    let n = (out.len() / ch).max(1) as f32;
    let mono = ch == 1;
    for (c, l) in sh.levels.iter().enumerate() {
        let i = if mono { 0 } else { c };
        l.store((sq[i] / n).sqrt().to_bits(), Relaxed);
    }
    sh.block.0.store(EPOCH.elapsed().as_micros() as u64, Relaxed);
    sh.block.1.store(frames as u32, Relaxed);
    sh.frames_played.fetch_add(frames as u64, Relaxed);
    len
}

fn reader(sh: &Arc<Shared>, input: &str, pipe: Option<std::process::ChildStdout>, seek: f64, rate: u32, ch: u16, filter: Option<&str>) -> Result<(), String> {
    let mut cmd = crate::sources::tool("ffmpeg");
    // -nostats: no progress lines, so the last stderr line is the error
    cmd.args(["-hide_banner", "-nostats", "-loglevel", "info"]);
    let live = crate::sources::is_live(input);
    if input.starts_with("http") && !live {
        // some stations and CDNs refuse ffmpeg's default "Lavf" agent with 403
        let youtube = input.contains(".googlevideo.com/");
        cmd.args(["-user_agent", if youtube { "Mozilla/5.0 (X11; Linux x86_64) sonavelt/0.1" } else { crate::sources::RADIO_UA }]);
        if youtube {
            cmd.args(["-rw_timeout", "4000000", "-reconnect", "1", "-reconnect_delay_max", "1"]);
        } else {
            // without a timeout a server that goes silent holds the read forever
            cmd.args(["-rw_timeout", "15000000", "-reconnect", "1", "-reconnect_streamed", "1", "-reconnect_delay_max", "5"]);
        }
    }
    if pipe.is_some() || input.contains(".googlevideo.com/") {
        cmd.args(["-probesize", "32768", "-analyzeduration", "100000"]);
    }
    if seek > 0.0 && pipe.is_none() && !live {
        cmd.args(["-ss", &format!("{seek:.2}")]);
    }
    if live {
        cmd.args(["-f", "aac", "-i", "pipe:0", "-vn"]);
    } else {
        cmd.args(["-i", input, "-vn"]);
    }
    // A pipe can only seek by decoding up to the requested point.
    if seek > 0.0 && pipe.is_some() {
        cmd.args(["-ss", &format!("{seek:.2}")]);
    }
    if let Some(f) = filter.filter(|_| !live) {
        cmd.args(["-af", f]);
    }
    cmd.args(["-f", "f32le", "-ac", &ch.to_string(), "-ar", &rate.to_string(), "pipe:1"]);
    let stdin = if live { Stdio::piped() } else { pipe.map_or_else(Stdio::null, Stdio::from) };
    let mut child = cmd.stdin(stdin).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| format!("can't start ffmpeg: {e}"))?;

    // ffmpeg's stderr carries the duration ("Duration: 00:03:21.05") and the last error line.
    let last_err = Arc::new(Mutex::new(String::new()));
    let (sh2, last_err2, stderr) = (sh.clone(), last_err.clone(), child.stderr.take().unwrap());
    let words = thread::spawn(move || {
        read_stderr(BufReader::new(stderr), |line| {
            if !live
                && let Some(d) = line.trim().strip_prefix("Duration: ").and_then(|s| s.split(',').next())
                && let Some(secs) = parse_hms(d)
            {
                sh2.duration_ms.store((secs * 1000.0) as u64, Relaxed);
            }
            *last_err2.lock().unwrap() = line.to_string();
        });
    });

    let _feed = child.stdin.take().map(|to| {
        let (sh, mut at) = (sh.clone(), sh.queued.load(Relaxed) as f64 / ch as f64 / rate as f64);
        crate::live::feed(input, None, to, move |time, long| {
            sh.aired(at, time);
            at += long;
        })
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
            // woken 10 times a second rather than 50 once there's plenty, for the battery
            thread::sleep(Duration::from_millis(if ahead == 8 { 100 } else { 20 }));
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
        sh.queued.fetch_add(whole as u64 / 4, Relaxed);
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
    use super::{Output, Shared, fill};
    use std::sync::{Arc, atomic::Ordering::Relaxed};

    /// Stereo frames, both sides the same, at full volume.
    fn song(frames: std::ops::Range<i32>, done: bool) -> Arc<Shared> {
        let sh = Arc::<Shared>::default();
        sh.volume.store(1f32.to_bits(), Relaxed);
        sh.reader_done.store(done, Relaxed);
        sh.buf.lock().unwrap().extend(frames.flat_map(|n| [n as f32; 2]));
        sh
    }

    fn block(output: &mut Output, frames: usize) -> Vec<i32> {
        let mut out = vec![-1f32; frames * 2];
        fill(&mut out, 2, output);
        out.chunks(2).map(|f| f[0] as i32).collect()
    }

    #[test]
    fn the_limiter_plays_the_tail_once_without_advancing_the_song_clock() {
        let a = song(1..4, true);
        let mut o = Output { now: a.clone(), next: None, eq: crate::eq::Voice::new(48000) };
        assert_eq!(block(&mut o, 3), [0; 3]);
        a.paused.store(true, Relaxed);
        assert_eq!(block(&mut o, 120), [0; 120]);
        a.paused.store(false, Relaxed);
        assert_eq!(block(&mut o, 93), [0; 93]);
        assert_eq!(block(&mut o, 6), [1, 2, 3, 0, 0, 0]);
        assert_eq!(a.frames_played.load(Relaxed), 3);
        o.now = song(4..7, true);
        assert_eq!(block(&mut o, 96), [0; 96]);
        assert_eq!(block(&mut o, 3), [4, 5, 6]);
    }

    #[test]
    fn a_sound_that_waits_for_its_picture_keeps_its_place() {
        let a = song(1..4, true);
        let mut o = Output { now: a.clone(), next: None, eq: crate::eq::Voice::new(1000) };
        a.held.store(true, Relaxed);
        assert_eq!(block(&mut o, 50), [0; 50]);
        assert!(!a.paused.load(Relaxed) && a.frames_played.load(Relaxed) == 0);
        a.held.store(false, Relaxed);
        assert!(block(&mut o, 50).contains(&2));
    }

    #[test]
    fn a_seek_clears_the_delay_but_a_gapless_handoff_keeps_it() {
        let mut o = Output { now: song(1..4, true), next: Some(song(4..10, true)), eq: crate::eq::Voice::new(1000) };
        assert_eq!(block(&mut o, 6), [0, 0, 1, 2, 3, 4]);
        o.eq.reset();
        assert_eq!(block(&mut o, 5), [0, 0, 7, 8, 9]);
        assert!(!o.eq.pending());
    }

    #[test]
    fn the_next_song_begins_at_the_very_next_sample() {
        let (a, b) = (song(1..7, true), song(7..20, true));
        b.volume.store(0, Relaxed);
        let mut o = Output { now: a.clone(), next: Some(b.clone()), eq: crate::eq::Voice::new(1) };
        assert_eq!(block(&mut o, 4), [1, 2, 3, 4]);
        assert_eq!(block(&mut o, 4), [5, 6, 7, 8], "in the middle of a block, and as loud as the one before it");
        assert_eq!(block(&mut o, 4), [9, 10, 11, 12]);
        assert_eq!((a.frames_played.load(Relaxed), b.frames_played.load(Relaxed)), (6, 6));
        // one that ends with its block
        let mut o = Output { now: song(1..5, true), next: Some(song(5..20, false)), eq: crate::eq::Voice::new(1) };
        assert_eq!((block(&mut o, 4), block(&mut o, 2)), (vec![1, 2, 3, 4], vec![5, 6]));
    }

    #[test]
    fn a_live_stream_keeps_the_broadcast_s_time_over_what_was_missed() {
        let sh = Shared::default();
        assert_eq!(sh.on_air(3.0), None);
        for (at, time) in [(0.0, 500.0), (0.5, 500.52), (1.0, 501.0), (1.5, 511.5), (2.0, 512.0)] {
            sh.aired(at, time);
        }
        assert_eq!(sh.broadcast.lock().unwrap().len(), 2, "one for the start and one for the gap");
        assert_eq!((sh.on_air(0.0), sh.on_air(1.25), sh.on_air(1.75)), (Some(500.0), Some(501.25), Some(511.75)));
    }

    #[test]
    fn a_song_is_not_left_before_its_end() {
        // the decoder is behind, not done
        let mut o = Output { now: song(1..3, false), next: Some(song(7..20, true)), eq: crate::eq::Voice::new(1) };
        assert_eq!(block(&mut o, 4), [1, 2, 0, 0]);
        // paused on its last samples
        let a = song(1..3, true);
        a.paused.store(true, Relaxed);
        let mut o = Output { now: a.clone(), next: Some(song(7..20, true)), eq: crate::eq::Voice::new(1) };
        assert_eq!(block(&mut o, 4), [0; 4]);
        a.paused.store(false, Relaxed);
        assert_eq!(block(&mut o, 4), [1, 2, 7, 8]);
        // nothing to go on with: none lined up, none decoded yet, or it can't be played
        let broken = song(7..20, true);
        *broken.error.lock().unwrap() = Some("no".into());
        for next in [None, Some(song(0..0, false)), Some(broken)] {
            assert_eq!(block(&mut Output { now: song(1..3, true), next, eq: crate::eq::Voice::new(1) }, 4), [1, 2, 0, 0]);
        }
    }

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

    /// A file of silence: 8 kHz, mono, 16 bits.
    fn silence(name: &str, seconds: u32) -> std::path::PathBuf {
        let file = std::env::temp_dir().join(format!("sonavelt-{name}-{}.wav", std::process::id()));
        let bytes = seconds * 16000;
        let mut wav =
            [b"RIFF", &(36 + bytes).to_le_bytes()[..], b"WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data", &bytes.to_le_bytes()]
                .concat();
        wav.resize(44 + bytes as usize, 0);
        std::fs::write(&file, wav).unwrap();
        file
    }

    // Sound device + ffmpeg; run with `cargo test -- --ignored song_lined_up`.
    #[test]
    #[ignore]
    fn the_song_lined_up_can_change_until_it_begins() {
        let files = [silence("one", 2), silence("two", 2), silence("three", 2)];
        let [one, two, three] = files.each_ref().map(|f| super::Input::FileOrUrl(f.to_str().unwrap().into()));
        let wait = |what: &str, done: &dyn Fn() -> bool| {
            let start = std::time::Instant::now();
            while !done() {
                assert!(start.elapsed().as_secs() < 10, "{what}");
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        };
        let mut e = super::Engine::new().unwrap();
        e.start(one, 0.0);
        wait("one is decoded", &|| e.finishing());
        e.follow_with(Some(two.clone()));
        let dropped = e.follow.as_ref().unwrap().shared.clone();
        e.follow_with(Some(three.clone()));
        assert!(dropped.cancelled.load(Relaxed));
        let kept = e.follow.as_ref().unwrap().shared.clone();
        e.follow_with(Some(three.clone()));
        assert!(Arc::ptr_eq(&kept, &e.follow.as_ref().unwrap().shared), "asked for again, it is the same one");
        wait("three begins", &|| e.ended());
        assert!(e.crossed());
        e.start(three.clone(), 0.0);
        assert!(Arc::ptr_eq(&kept, &e.shared) && !e.ended() && e.position() < 1.0, "taken over as it plays");
        // another song after all, once it has begun
        e.follow_with(Some(two.clone()));
        wait("two begins", &|| e.crossed());
        let begun = e.follow.as_ref().unwrap().shared.clone();
        e.start(three, 0.0);
        assert!(begun.cancelled.load(Relaxed) && !Arc::ptr_eq(&begun, &e.shared));
        // stopped, nothing goes on
        wait("three is decoded", &|| e.finishing());
        e.follow_with(Some(two));
        let next = e.follow.as_ref().unwrap().shared.clone();
        e.stop();
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert!(next.cancelled.load(Relaxed) && next.frames_played.load(Relaxed) == 0);
        files.iter().for_each(|f| std::fs::remove_file(f).unwrap());
    }

    // Needs ffmpeg; run with `cargo test -- --ignored past_the_end`.
    #[test]
    #[ignore]
    fn a_seek_past_the_end_is_the_end_and_no_failure() {
        let file = silence("seek", 1);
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
        e.start(super::Input::FileOrUrl(file.to_str().unwrap().into()), 0.0);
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
        e.start(super::Input::FileOrUrl(url.clone()), 0.0);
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
