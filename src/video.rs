//! The picture of a YouTube video: a second ffmpeg decodes it to frames, shown when the sound gets to them.
//! The sound is the clock. A picture that's late skips frames, and one that fails leaves the still.

use crate::pieces::Pieces;
use crate::sources::{self, Looks, VideoFormat};
use crate::subtitles::Caption;
use eframe::egui::{Color32, ColorImage, Context, TextureHandle, TextureOptions};
use std::collections::VecDeque;
use std::io::Read;
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

/// Frames kept ready. They're big (8 MB at 1080p), and ffmpeg holds a few more itself.
const AHEAD: usize = 3;
/// Seconds the sound may get ahead before it's a jump, not a slow start to catch up from.
const JUMP: f64 = 10.0;
/// Decoders started for one video before giving up on its picture.
const TRIES: u32 = 4;
/// A picture that was there and broke off is tried again after this long, then twice as long, and so on: the tries are over in a second when the
/// connection is gone for a moment, while the sound plays on from what it has.
const AGAIN: Duration = Duration::from_secs(8);

#[derive(Default)]
struct Shared {
    frames: Mutex<VecDeque<(f64, ColorImage)>>,
    /// Where the sound is, and how far the decoder got, in seconds (f64 bits).
    clock: AtomicU64,
    decoded: AtomicU64,
    /// Its first frame is there.
    came: AtomicBool,
    cancelled: AtomicBool,
    ended: AtomicBool,
    broken: AtomicBool,
    ffmpeg: Mutex<Option<Child>>,
}

struct Decoder {
    shared: Arc<Shared>,
    from: f64,
    height: u32,
}

impl Drop for Decoder {
    fn drop(&mut self) {
        self.shared.cancelled.store(true, Relaxed);
        // its thread may be waiting for a first frame, and those left behind took the time the next one needs
        if let Some(c) = self.shared.ffmpeg.lock().unwrap().as_mut() {
            let _ = c.kill();
        }
    }
}

type Found = Arc<OnceLock<Looks>>;

/// What there is to show of a video: looked up quickly, and as yt-dlp finds it once those addresses are refused.
#[derive(Clone, Default)]
struct Sources {
    quick: Found,
    slow: Option<Found>,
}

impl Sources {
    fn formats(&self) -> &[VideoFormat] {
        self.slow.as_ref().unwrap_or(&self.quick).get().map_or(&[], |l| &l.formats)
    }
}

impl Decoder {
    fn start(id: &str, looks: &Sources, height: u32, from: f64) -> Self {
        let shared = Arc::new(Shared::default());
        shared.clock.store(from.to_bits(), Relaxed);
        shared.decoded.store(from.to_bits(), Relaxed);
        let (sh, id, looks) = (shared.clone(), id.to_owned(), looks.clone());
        thread::spawn(move || {
            match &looks.slow {
                Some(s) => s.get_or_init(|| sources::slow_looks(&id)),
                None => looks.quick.get_or_init(|| sources::video_looks(&id)),
            };
            // when an address is refused the next best may not be
            let ok = sources::video_choices(looks.formats(), height).into_iter().take(3).any(|f| sh.cancelled.load(Relaxed) || decode(&sh, f, from));
            sh.broken.store(!ok, Relaxed);
            sh.ended.store(true, Relaxed);
        });
        Self { shared, from, height }
    }

    /// The frame to show at `at`, when there's a new one.
    fn frame(&self, at: f64) -> Option<ColorImage> {
        self.shared.clock.store(at.to_bits(), Relaxed);
        let mut frames = self.shared.frames.lock().unwrap();
        let due = frames.iter().take_while(|(t, _)| *t <= at).count();
        frames.drain(..due).next_back().map(|(_, f)| f)
    }

    /// When the next frame is due.
    fn next(&self) -> Option<f64> {
        self.shared.frames.lock().unwrap().front().map(|f| f.0)
    }

    /// The sound isn't where it would be by playing on.
    fn sought(&self, at: f64) -> bool {
        !(-0.5..1.0).contains(&(at - f64::from_bits(self.shared.clock.load(Relaxed))))
    }

    /// It ended without a single frame.
    fn refused(&self) -> bool {
        self.shared.broken.load(Relaxed) && f64::from_bits(self.shared.decoded.load(Relaxed)) <= self.from
    }

    /// It stopped before the end: a connection that breaks off is a normal end to ffmpeg.
    fn cut_short(&self, at: f64, length: f64) -> bool {
        let decoded = f64::from_bits(self.shared.decoded.load(Relaxed));
        self.shared.ended.load(Relaxed) && at > decoded + 1.0 && length > decoded + 5.0
    }

    /// There's nothing of it to go with the sound at `at`, and it's still at work on that.
    fn lost(&self, at: f64) -> bool {
        let decoded = f64::from_bits(self.shared.decoded.load(Relaxed));
        !self.shared.ended.load(Relaxed) && (!self.shared.came.load(Relaxed) || decoded + 1.0 < at && self.next().is_none())
    }

    /// The sound left it behind: the connection or the computer is too slow for a picture this large.
    fn slow(&self, at: f64) -> bool {
        let last = f64::from_bits(self.shared.clock.load(Relaxed));
        // not when the sound itself went further
        self.jumped(at) && (0.0..1.0).contains(&(at - last))
    }

    fn jumped(&self, at: f64) -> bool {
        let decoded = f64::from_bits(self.shared.decoded.load(Relaxed));
        let last = f64::from_bits(self.shared.clock.load(Relaxed));
        at < self.from - 0.5 || at < last - 0.5 || (at > decoded + JUMP && !self.shared.ended.load(Relaxed))
    }
}

/// Decode one address from `from` seconds until it ends or is cancelled. False when it gave no picture or broke off.
fn decode(sh: &Shared, f: &VideoFormat, from: f64) -> bool {
    let live = sources::is_live(&f.url);
    if live && from <= 0.0 {
        // the sound tells what time it is in the broadcast; then `jumped` starts a decoder that knows it
        while !sh.cancelled.load(Relaxed) {
            thread::sleep(Duration::from_millis(20));
        }
        return true;
    }
    let mut cmd = sources::tool("ffmpeg");
    cmd.args(["-hide_banner", "-loglevel", "error"]);
    if !live {
        cmd.args(["-user_agent", sources::PLAYER_UA, "-rw_timeout", "8000000", "-reconnect", "1", "-reconnect_delay_max", "1"]);
    }
    let mut local = None;
    if live {
        // it begins with the piece `from` is in, and what comes before that is dropped
        cmd.args(["-copyts", "-f", "mpegts", "-probesize", "1000000", "-analyzeduration", "200000"]);
    } else if !f.pieces {
        local = Pieces::of(&f.url);
        // a proxy set for the web can't reach this computer
        cmd.env("no_proxy", "127.0.0.1");
    }
    let url = if live { "pipe:0".into() } else { local.as_ref().map_or_else(|| f.url.clone(), Pieces::url) };
    // left to itself it takes every core, and a third more memory and work for speed that isn't needed: this decodes
    // 1440p at 60 frames a second four times over
    cmd.args(["-threads", "3", "-filter_threads", "1"]);
    // raw frames carry no times: a steady rate makes frame n belong to second n / fps
    let start = if live { crate::live::on_clock(from) } else { 0.0 };
    let filter = format!("fps={}:start_time={start:.3},scale={}:{}:out_color_matrix=bt709:out_range=tv", f.fps, f.width, f.height);
    if !live {
        cmd.args(["-ss", &format!("{from:.3}")]);
    }
    cmd.args(["-i", &url, "-an", "-sn", "-vf", &filter, "-f", "rawvideo", "-pix_fmt", "yuv420p", "pipe:1"]);
    let stdin = if live { Stdio::piped() } else { Stdio::null() };
    let Ok(mut child) = cmd.stdin(stdin).stdout(Stdio::piped()).stderr(Stdio::null()).spawn() else { return false };
    let _feed = child.stdin.take().map(|to| crate::live::feed(&f.url, Some(from), to, |_, _| {}));
    let mut out = child.stdout.take().unwrap();
    let mut bytes = vec![0u8; f.width * f.height + 2 * f.width.div_ceil(2) * f.height.div_ceil(2)];
    *sh.ffmpeg.lock().unwrap() = Some(child);
    let (mut n, mut kept) = (0u64, Instant::now());
    while !sh.cancelled.load(Relaxed) {
        if sh.frames.lock().unwrap().len() >= AHEAD {
            thread::sleep(Duration::from_millis(8));
            continue;
        }
        if out.read_exact(&mut bytes).is_err() {
            break;
        }
        let at = from + n as f64 / f.fps as f64;
        n += 1;
        sh.decoded.store(at.to_bits(), Relaxed);
        // behind the sound: straight on to the next one, but for a few a second, or a slow computer shows none at all
        if at + 1.0 / (f.fps as f64) < f64::from_bits(sh.clock.load(Relaxed)) && kept.elapsed() < Duration::from_millis(250) {
            continue;
        }
        kept = Instant::now();
        let frame = rgb(&bytes, f.width, f.height);
        sh.frames.lock().unwrap().push_back((at, frame));
        sh.came.store(true, Relaxed);
    }
    let Some(mut child) = sh.ffmpeg.lock().unwrap().take() else { return false };
    let cancelled = sh.cancelled.load(Relaxed);
    if cancelled {
        let _ = child.kill();
    }
    let done = child.wait().is_ok_and(|s| s.success());
    cancelled || (n > 0 && done)
}

/// YUV 4:2:0 (BT.709, video range) to screen colors. ffmpeg can do this too, but takes several times the CPU.
fn rgb(yuv: &[u8], w: usize, h: usize) -> ColorImage {
    // the same code, built for wider registers: a third less time on every picture
    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2")]
    fn wide(yuv: &[u8], w: usize, h: usize) -> Vec<Color32> {
        colors(yuv, w, h)
    }
    #[cfg(target_arch = "x86_64")]
    if is_x86_feature_detected!("avx2") {
        // SAFETY: this processor has AVX2, checked right above
        return ColorImage::new([w, h], unsafe { wide(yuv, w, h) });
    }
    ColorImage::new([w, h], colors(yuv, w, h))
}

#[inline(always)]
fn colors(yuv: &[u8], w: usize, h: usize) -> Vec<Color32> {
    let half = w.div_ceil(2);
    let (luma, chroma) = yuv.split_at(w * h);
    let (us, vs) = chroma.split_at(half * h.div_ceil(2));
    let mut pixels = vec![Color32::BLACK; w * h];
    // what the color adds to red, green and blue, shared by two rows
    let (mut r, mut g, mut b) = (vec![0; w], vec![0; w], vec![0; w]);
    for (row, (out, ys)) in pixels.chunks_exact_mut(w).zip(luma.chunks_exact(w)).enumerate() {
        if row % 2 == 0 {
            let (us, vs) = (&us[row / 2 * half..], &vs[row / 2 * half..]);
            for i in 0..w {
                let (u, v) = (us[i / 2] as i32 - 128, vs[i / 2] as i32 - 128);
                (r[i], g[i], b[i]) = (459 * v + 128, 128 - 55 * u - 136 * v, 541 * u + 128);
            }
        }
        for ((((out, &y), &r), &g), &b) in out.iter_mut().zip(ys).zip(&r).zip(&g).zip(&b) {
            let y = 298 * (y as i32 - 16);
            let c = |x: i32| ((y + x) >> 8).clamp(0, 255) as u8;
            *out = Color32::from_rgb(c(r), c(g), c(b));
        }
    }
    pixels
}

/// The picture of one video, at the size it's shown.
pub struct Video {
    pub id: String,
    looks: Sources,
    now: Decoder,
    /// The same picture at another size, taking over once it has caught up.
    next: Option<Decoder>,
    tries: u32,
    started: Instant,
    /// The height it can keep up with, once a live one couldn't, and the height that was asked for then
    most: Option<(u32, u32)>,
    pub tex: Option<TextureHandle>,
}

impl Video {
    pub fn new(id: &str, height: u32, at: f64) -> Self {
        let looks = Sources::default();
        Self { id: id.to_owned(), now: Decoder::start(id, &looks, height, at), looks, next: None, tries: 1, started: Instant::now(), most: None, tex: None }
    }

    /// The languages it has subtitles in, once that's known.
    pub fn captions(&self) -> &[Caption] {
        [Some(&self.looks.quick), self.looks.slow.as_ref()]
            .into_iter()
            .flatten()
            .filter_map(|l| l.get())
            .map(|l| &l.captions[..])
            .find(|c| !c.is_empty())
            .unwrap_or_default()
    }

    /// The qualities there are up to 1440p (a larger picture takes too long to decode here), best first.
    pub fn qualities(&self) -> Vec<u32> {
        let mut all: Vec<u32> = self.looks.formats().iter().map(|f| f.quality() as u32).filter(|q| *q <= 1440).collect();
        all.sort_by_key(|q| std::cmp::Reverse(*q));
        all.dedup();
        all
    }

    /// The quality on screen.
    pub fn quality(&self) -> Option<usize> {
        self.tex.as_ref().map(|t| t.size()[0].min(t.size()[1]))
    }

    pub fn loading(&self) -> bool {
        self.tex.is_none() && self.tries <= TRIES
    }

    /// True once, when there's no picture to be had and the still stays.
    pub fn gave_up(&mut self) -> bool {
        self.tex.is_none() && self.tries == TRIES && self.now.shared.broken.load(Relaxed) && {
            self.tries += 1;
            true
        }
    }

    /// The sound should wait: there's no picture for `at` yet.
    pub fn lost(&self, at: f64) -> bool {
        self.tries <= TRIES && self.now.lost(at)
    }

    /// The sound can go on from `at`: the picture does, or won't.
    pub fn ready(&self, at: f64) -> bool {
        self.now.next().is_some_and(|t| t > at) || !self.loading() && self.now.shared.ended.load(Relaxed)
    }

    /// Seconds from `at` until there's something new to show.
    pub fn wait(&self, at: f64) -> f64 {
        match self.now.next() {
            Some(next) if self.next.is_none() => next - at,
            _ => 0.0,
        }
    }

    /// It broke off and is worth another decoder.
    fn again(&self, at: f64, length: f64) -> bool {
        let wait = AGAIN * (1 << self.tries.saturating_sub(TRIES).min(5));
        // each try may ask YouTube again, and it refuses for longer when it's asked more
        let quick = self.tries < TRIES && (self.tex.is_none() || self.tries < 2 || !sources::refused_lately());
        let more = quick || self.tex.is_some() && at + 5.0 < length && self.started.elapsed() > wait;
        more && (self.now.shared.broken.load(Relaxed) || self.now.cut_short(at, length))
    }

    /// Bring the picture to where the sound is, in a video of this `length`.
    pub fn show(&mut self, ctx: &Context, at: f64, length: f64, height: u32) {
        // starting over at the same size would never catch up with a live stream
        if length.is_infinite() && self.now.slow(at) {
            let lower = self.looks.formats().iter().map(|f| f.quality() as u32).filter(|q| *q < self.now.height).max();
            self.most = lower.map(|q| (q, height));
        }
        let height = self.most.filter(|m| m.1 == height).map_or(height, |m| m.0);
        // another place is another chance, also for a picture that was given up
        if self.now.sought(at) {
            self.tries = 1;
        }
        if self.now.jumped(at) {
            self.now = Decoder::start(&self.id, &self.looks, height, at);
            (self.next, self.tries, self.started) = (None, 1, Instant::now());
        } else if self.again(at, length) {
            // one that went well for a while doesn't count against the next
            let far = f64::from_bits(self.now.shared.decoded.load(Relaxed)) > self.now.from + 5.0;
            self.tries = if far { 2 } else { self.tries + 1 };
            self.started = Instant::now();
            if self.now.refused() {
                self.looks.slow = Some(Default::default());
            }
            self.now = Decoder::start(&self.id, &self.looks, height, at);
            self.next = None;
        } else if height != self.next.as_ref().unwrap_or(&self.now).height && self.tex.is_some() {
            // half a second on, so its first frame is one the sound hasn't passed
            self.next = Some(Decoder::start(&self.id, &self.looks, height, at + 0.5));
        }
        let mut frame = self.now.frame(at);
        if let Some(next) = &self.next
            && let Some(f) = next.frame(at)
            && let Some(next) = self.next.take()
        {
            (self.now, frame) = (next, Some(f));
        }
        if let Some(f) = frame {
            match &mut self.tex {
                // into the texture there is, rather than a new one for every frame
                Some(t) if t.size() == f.size => t.set_partial([0, 0], f, TextureOptions::LINEAR),
                Some(t) => t.set(f, TextureOptions::LINEAR),
                None => self.tex = Some(ctx.load_texture("video", f, TextureOptions::LINEAR)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decoder(from: f64, frames: &[f64]) -> Decoder {
        let shared = Arc::new(Shared::default());
        shared.clock.store(from.to_bits(), Relaxed);
        shared.decoded.store(frames.last().copied().unwrap_or(from).to_bits(), Relaxed);
        // the red channel tells which frame it is
        let frame = |(i, t): (usize, &f64)| (*t, ColorImage::filled([1, 1], Color32::from_rgb(i as u8, 0, 0)));
        shared.frames.lock().unwrap().extend(frames.iter().enumerate().map(frame));
        Decoder { shared, from, height: 720 }
    }

    #[test]
    fn frames_wait_for_the_sound_and_late_ones_are_skipped() {
        let d = decoder(10.0, &[10.0, 10.1, 10.2, 10.3]);
        let red = |f: Option<ColorImage>| f.map(|f| f.pixels[0].r());
        assert_eq!(red(d.frame(10.05)), Some(0));
        assert_eq!(red(d.frame(10.06)), None, "nothing new yet");
        assert_eq!(red(d.frame(10.25)), Some(2), "10.1 was missed");
        assert_eq!(red(d.frame(10.3)), Some(3));
    }

    #[test]
    fn only_a_jump_starts_the_picture_over() {
        let d = decoder(10.0, &[10.0, 10.1]);
        assert!(!d.jumped(10.0));
        assert!(!d.jumped(16.0), "a slow start or a short skip is caught up");
        assert!(d.jumped(25.0));
        assert!(d.jumped(3.0));
        assert!(!d.slow(25.0), "the sound went there");
        d.frame(20.0);
        assert!(d.slow(20.2) && !d.slow(14.0));
        d.frame(15.0);
        assert!(d.jumped(12.0), "back, though after where it began");
        d.shared.ended.store(true, Relaxed);
        assert!(!d.jumped(40.0), "a picture shorter than the sound stays on its last frame");
    }

    #[test]
    fn the_sound_waits_for_a_picture_that_is_still_coming() {
        let now = decoder(10.0, &[]);
        let mut v = Video { id: String::new(), looks: Sources::default(), now, next: None, tries: 1, started: Instant::now(), most: None, tex: None };
        assert!(v.lost(10.0) && !v.ready(10.0), "no first frame yet");
        v.now.shared.came.store(true, Relaxed);
        assert!(!v.lost(10.5), "a little late is caught up");
        assert!(v.lost(12.0) && !v.ready(12.0), "far behind");
        v.now.shared.frames.lock().unwrap().push_back((12.1, ColorImage::filled([1, 1], Color32::RED)));
        assert!(!v.lost(12.0) && v.ready(12.0));
        v.now = decoder(10.0, &[]);
        v.tries = TRIES + 1;
        assert!(!v.lost(10.0), "given up");
        v.now.shared.ended.store(true, Relaxed);
        assert!(v.ready(10.0));
    }

    #[test]
    fn a_picture_that_broke_off_is_told_from_one_that_is_over() {
        let d = decoder(10.0, &[10.0, 20.0]);
        assert!(!d.cut_short(30.0, 600.0), "still at it");
        d.shared.ended.store(true, Relaxed);
        assert!(!d.cut_short(20.5, 600.0), "its last frames are still being shown");
        assert!(d.cut_short(21.5, 600.0));
        assert!(!d.cut_short(23.0, 23.0), "the end of the video");
        assert!(!d.cut_short(30.0, 0.0), "no telling");
    }

    #[test]
    fn a_picture_that_was_given_up_gets_another_chance() {
        let now = decoder(10.0, &[10.0, 10.1]);
        now.shared.ended.store(true, Relaxed);
        now.shared.broken.store(true, Relaxed);
        let tex = Context::default().load_texture("video", ColorImage::filled([1, 1], Color32::RED), TextureOptions::LINEAR);
        let mut v = Video { id: String::new(), looks: Sources::default(), now, next: None, tries: TRIES, started: Instant::now(), most: None, tex: Some(tex) };
        assert!(!v.again(12.0, 600.0), "not one right after another");
        v.started -= AGAIN + Duration::from_secs(1);
        assert!(v.again(12.0, 600.0), "the sound plays on without it");
        assert!(!v.again(598.0, 600.0), "not for the last moments");
        v.tries += 1;
        assert!(!v.again(12.0, 600.0), "each time less often");
        v.tries = TRIES;
        v.tex = None;
        assert!(!v.again(12.0, 600.0), "one that never came leaves the still");
        v.now.frame(12.0);
        assert!(!v.now.sought(12.3) && v.now.sought(300.0) && v.now.sought(3.0));
    }

    // ffmpeg: cargo test -- --ignored dropped_picture
    #[test]
    #[ignore]
    fn a_dropped_picture_takes_its_ffmpeg_along() {
        // an address that never answers: ffmpeg would wait on it for seconds
        let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", silent.local_addr().unwrap());
        let d = decoder(0.0, &[]);
        let sh = d.shared.clone();
        let f = VideoFormat { url, width: 2, height: 2, fps: 24, vp9: false, pieces: false };
        let t = thread::spawn(move || decode(&sh, &f, 0.0));
        while d.shared.ffmpeg.lock().unwrap().is_none() {
            assert!(!t.is_finished(), "ffmpeg didn't start");
            thread::sleep(Duration::from_millis(5));
        }
        let start = Instant::now();
        drop(d);
        t.join().unwrap();
        assert!(start.elapsed() < Duration::from_secs(2), "{:?}", start.elapsed());
    }

    #[test]
    fn colors_come_out_right_at_odd_sizes_too() {
        // 3x3: white, then black, then BT.709 red, a row each
        let yuv = [[235u8; 3], [16; 3], [63; 3]].concat();
        let yuv = [yuv, vec![128, 128, 102, 102], vec![128, 128, 240, 240]].concat();
        let f = rgb(&yuv, 3, 3);
        assert_eq!((f.pixels[0], f.pixels[5]), (Color32::WHITE, Color32::BLACK));
        let red = f.pixels[8];
        assert!(red.r() > 250 && red.g() < 4 && red.b() < 4, "{red:?}");
    }

    // Network and ffmpeg: cargo test --release -- --ignored video_live --nocapture
    #[test]
    #[ignore]
    fn video_live() {
        // the first lookup also finds the host, which can take longer than a request may
        let found = (0..5).find_map(|_| Some(sources::video_looks("djV11Xbc914").formats).filter(|f| !f.is_empty()));
        println!("{:?}", found.expect("no addresses").iter().map(|f| (f.width, f.height, f.fps)).collect::<Vec<_>>());
        let (yuv, start) = (vec![90; 1920 * 1080 * 3 / 2], std::time::Instant::now());
        (0..20).for_each(|_| drop(std::hint::black_box(rgb(&yuv, 1920, 1080))));
        println!("1080p to screen colors: {:.1} ms", start.elapsed().as_secs_f64() * 50.0);
        for (height, at, slow) in [(720, 0.0, false), (1080, 0.0, false), (720, 100.0, false), (720, 100.0, true)] {
            let looks = Sources { slow: slow.then(Default::default), ..Default::default() };
            let start = std::time::Instant::now();
            let d = Decoder::start("djV11Xbc914", &looks, height, at);
            let mut first = None;
            let mut shown = 0;
            while start.elapsed().as_secs_f64() < first.unwrap_or(12.0) + 4.0 {
                // the sound starts with the first picture here
                let clock = at + first.map_or(0.0, |f| start.elapsed().as_secs_f64() - f);
                if let Some(f) = d.frame(clock) {
                    first.get_or_insert(start.elapsed().as_secs_f64());
                    shown += 1;
                    assert_eq!(f.size[1], height as usize);
                }
                thread::sleep(Duration::from_millis(8));
            }
            println!("{height}p from {at} s, by yt-dlp {slow}: first picture after {:.2} s, {shown} in 4 s", first.unwrap_or(f64::NAN));
            assert!(shown > 80);
            assert!(!slow || looks.slow.as_ref().and_then(|l| l.get()).is_some_and(|l| !l.captions.is_empty()));
        }
    }

    // Network + sound device; run with `cargo test -- --ignored live_picture --nocapture`.
    #[test]
    #[ignore]
    fn a_live_picture_joins_its_sound() {
        let found = || crate::youtube::search("news live", crate::youtube::Filter { features: 1, ..Default::default() }).unwrap().clips;
        // one to look into, when it's named
        let id = std::env::var("LIVE").unwrap_or_else(|_| found().iter().find(|c| c.live).expect("somebody is always live").id.clone());
        let height = std::env::var("HEIGHT").map_or(480, |h| h.parse().unwrap());
        let mut e = crate::audio::Engine::new().unwrap();
        e.set_volume(0.0);
        let t0 = Instant::now();
        e.start(crate::audio::Input::YouTube(id.clone(), Default::default()), 0.0);
        while e.elapsed_audio() < 0.2 {
            assert!(e.take_error().is_none() && t0.elapsed().as_secs() < 20, "no sound");
            thread::sleep(Duration::from_millis(10));
        }
        assert!(e.live());
        let began = (t0.elapsed(), e.position());
        let looks = Sources::default();
        let d = Decoder::start(&id, &looks, height, e.clock());
        let (mut first, mut shown, mut late) = (None, 0, 0);
        while t0.elapsed().as_secs() < 35 {
            shown += d.frame(e.clock()).is_some() as u32;
            let decoded = f64::from_bits(d.shared.decoded.load(Relaxed));
            if first.is_none() && decoded > e.clock() {
                first = Some(t0.elapsed());
            }
            late += (first.is_some() && decoded + 0.1 < e.clock()) as u32;
            thread::sleep(Duration::from_millis(8));
        }
        let waited = t0.elapsed().as_secs_f64() - began.0.as_secs_f64() - (e.position() - began.1);
        eprintln!("{id}: sound after {:.1?}, picture along after {first:.1?}, then late {late} times, {shown} frames; the sound waited {waited:.1} s", began.0);
        assert!(first.is_some() && waited < 0.5 && late < 20 && !e.ended());
    }
}
