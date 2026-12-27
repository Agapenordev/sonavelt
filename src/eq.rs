//! The equalizer: ten bands, or points put anywhere, and a correction for your headphones (measured by others, collected
//! by AutoEq), run on the samples as they're played, so a change is heard at once. And its window.

use super::*;
use ear::Ear;
use library::Settings;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

pub const BANDS: [f32; 10] = [31.0, 62.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0];
/// The bands of 0.10 and before.
const OLD_BANDS: [f32; 5] = [60.0, 230.0, 910.0, 3600.0, 14000.0];
pub type Gains = [f32; 10];
/// How far a band goes, in dB.
pub const MOST: f32 = 12.0;

pub const PRESETS: [(&str, Gains); 8] = [
    ("Flat", [0.0; 10]),
    ("Bass", [5.0, 6.0, 4.5, 2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
    ("Deep bass", [8.0, 6.0, 2.0, -1.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
    ("Vocal", [-2.0, -2.0, -2.0, -2.5, 0.0, 2.0, 4.0, 3.0, 0.5, 0.0]),
    ("Bright", [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 2.5, 4.5, 5.0]),
    ("Warm", [2.0, 2.5, 2.5, 1.5, 0.5, 0.0, -1.0, -2.0, -2.5, -3.0]),
    ("Lively", [4.5, 4.0, 2.0, -0.5, -2.0, -1.5, 0.5, 2.5, 4.0, 4.5]),
    ("Late night", [-6.0, -5.0, -3.0, -1.0, 0.0, 1.0, 1.5, 0.5, -1.0, -2.0]),
];

/// A preset's gains, by its name.
pub fn preset(name: &str) -> Gains {
    PRESETS.iter().find(|(n, _)| *n == name).map_or([0.0; 10], |(_, g)| *g)
}

/// The ten bands that come closest to the five of before.
pub fn from_five(old: [f32; 5]) -> Gains {
    BANDS.map(|hz| {
        let i = OLD_BANDS.iter().position(|o| *o >= hz).unwrap_or(5);
        if i == 0 || i == 5 {
            return old[i.min(4)];
        }
        let t = (hz / OLD_BANDS[i - 1]).ln() / (OLD_BANDS[i] / OLD_BANDS[i - 1]).ln();
        ((old[i - 1] + (old[i] - old[i - 1]) * t) * 2.0).round() / 2.0
    })
}

#[derive(Clone, Copy, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Shape {
    Peak,
    Low,
    High,
    LowCut,
    HighCut,
}

pub const SHAPES: [(Shape, &str); 5] =
    [(Shape::Low, "Low shelf"), (Shape::Peak, "Bell"), (Shape::High, "High shelf"), (Shape::LowCut, "Low cut"), (Shape::HighCut, "High cut")];

#[derive(Clone, Copy, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Filter {
    shape: Shape,
    hz: f32,
    db: f32,
    q: f32,
}

/// What evens out a pair of headphones.
#[derive(Clone, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Headphones {
    pub name: String,
    pub by: String,
    filters: Vec<Filter>,
}

/// The equalizer of an output that isn't used now.
#[derive(Clone, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Setup {
    pub on: bool,
    pub gains: Gains,
    pub free: bool,
    pub points: Vec<Filter>,
    pub headphones: Option<Headphones>,
}

impl Filter {
    /// Cuts take everything beyond them away, so they have no gain of their own.
    fn cuts(&self) -> bool {
        matches!(self.shape, Shape::LowCut | Shape::HighCut)
    }

    /// b0, b1, b2, a1, a2, from Robert Bristow-Johnson's Audio EQ Cookbook.
    fn coefficients(&self, rate: f64) -> [f64; 5] {
        let hz = self.hz as f64;
        if hz >= rate * 0.49 || self.db == 0.0 && !self.cuts() {
            return [1.0, 0.0, 0.0, 0.0, 0.0];
        }
        let a = 10f64.powf(self.db as f64 / 40.0);
        let (sin, cos) = (std::f64::consts::TAU * hz / rate).sin_cos();
        let alpha = sin / (2.0 * self.q as f64);
        let slope = 2.0 * a.sqrt() * alpha;
        // a high shelf is a low one with the cosine turned around
        let (b, a) = match self.shape {
            Shape::Peak => ([1.0 + alpha * a, -2.0 * cos, 1.0 - alpha * a], [1.0 + alpha / a, -2.0 * cos, 1.0 - alpha / a]),
            Shape::Low | Shape::High => {
                let s = if self.shape == Shape::Low { 1.0 } else { -1.0 };
                let (up, down) = (a + 1.0, (a - 1.0) * s);
                (
                    [a * (up - down * cos + slope), 2.0 * a * s * (a - 1.0 - up * cos * s), a * (up - down * cos - slope)],
                    [up + down * cos + slope, -2.0 * s * (a - 1.0 + up * cos * s), up + down * cos - slope],
                )
            }
            Shape::LowCut => ([(1.0 + cos) / 2.0, -1.0 - cos, (1.0 + cos) / 2.0], [1.0 + alpha, -2.0 * cos, 1.0 - alpha]),
            Shape::HighCut => ([(1.0 - cos) / 2.0, 1.0 - cos, (1.0 - cos) / 2.0], [1.0 + alpha, -2.0 * cos, 1.0 - alpha]),
        };
        [b[0] / a[0], b[1] / a[0], b[2] / a[0], a[1] / a[0], a[2] / a[0]]
    }

    /// How much louder `hz` gets, in dB.
    fn at(&self, hz: f32) -> f32 {
        let [b0, b1, b2, a1, a2] = self.coefficients(RATE);
        let w = std::f64::consts::TAU * hz as f64 / RATE;
        let power = |c0: f64, c1: f64, c2: f64| {
            let (re, im) = (c0 + c1 * w.cos() + c2 * (2.0 * w).cos(), c1 * w.sin() + c2 * (2.0 * w).sin());
            re * re + im * im
        };
        (10.0 * (power(b0, b1, b2) / power(1.0, a1, a2)).max(1e-9).log10()) as f32
    }
}

/// The rate curves are drawn for.
const RATE: f64 = 48000.0;

fn total(filters: &[Filter], hz: f32) -> f32 {
    filters.iter().map(|f| f.at(hz)).sum()
}

/// Filters whose sum goes through every band's gain. Neighbours reach into each other, so left alone, bands raised
/// together would come out higher than they're set.
pub fn through(gains: &Gains) -> [Filter; 10] {
    let mut filters = std::array::from_fn(|i| Filter { shape: Shape::Peak, hz: BANDS[i], db: gains[i], q: 1.2 });
    for _ in 0..12 {
        let off: Gains = std::array::from_fn(|i| gains[i] - total(&filters, BANDS[i]));
        for (f, off) in filters.iter_mut().zip(off) {
            f.db = (f.db + off * 0.8).clamp(-24.0, 24.0);
        }
    }
    filters
}

/// Frequencies from `LOW` to `HIGH`, evenly apart to the ear.
fn sweep(n: usize) -> impl Iterator<Item = f32> {
    (0..n).map(move |i| LOW * (HIGH / LOW).powf(i as f32 / (n - 1) as f32))
}
const LOW: f32 = 20.0;
const HIGH: f32 = 20000.0;

/// The ten bands that come closest to these filters.
pub fn to_bands(filters: &[Filter]) -> Gains {
    BANDS.map(|hz| (total(filters, hz) * 2.0).round().clamp(-MOST * 2.0, MOST * 2.0) / 2.0)
}

/// How much louder music sounds with these, in dB. Most of it is below 1 kHz, and the ear hears little of the deepest.
fn louder(filters: &[Filter]) -> f32 {
    let (mut with, mut without) = (0.0f32, 0.0f32);
    for hz in sweep(96) {
        let much = 10f32.powf(if hz < 80.0 { 1.2 * (hz / 80.0).log2() } else { -0.25 * (hz / 1000.0).log2().max(0.0) });
        without += much;
        with += much * 10f32.powf(total(filters, hz) / 10.0);
    }
    10.0 * (with / without).log10()
}

/// The most points of your own, and filters of a correction.
pub const POINTS: usize = 20;
const CORRECTIONS: usize = 16;
const MAX: usize = POINTS + CORRECTIONS;
const CHANNELS: usize = 8;

/// Everything done to the sound, as the audio callback takes it over.
#[derive(Clone, Copy)]
struct Chain {
    filters: [Filter; MAX],
    n: usize,
    /// What keeps the music as loud as it was: a curve is chosen for how it sounds, not for being louder or quieter.
    volume: f32,
}

const NONE: Filter = Filter { shape: Shape::Peak, hz: 1000.0, db: 0.0, q: 1.0 };
static WANTED: Mutex<Chain> = Mutex::new(Chain { filters: [NONE; MAX], n: 0, volume: 1.0 });
static CHANGES: AtomicU64 = AtomicU64::new(0);

fn filters(s: &Settings) -> Vec<Filter> {
    if !s.eq_on() {
        return vec![];
    }
    own(s).into_iter().chain(s.headphones.iter().flat_map(|h| h.filters.iter().copied().take(CORRECTIONS))).collect()
}

/// Your own curve.
fn own(s: &Settings) -> Vec<Filter> {
    if s.eq_free { s.eq_points.iter().copied().take(POINTS).collect() } else { through(&s.gains()).into_iter().filter(|f| f.db != 0.0).collect() }
}

/// Everything that plays sounds like this from now on. `bare`: as it was, to compare the two.
pub fn apply(s: &Settings, bare: bool) {
    play(&if bare { vec![] } else { filters(s) });
}

fn play(list: &[Filter]) {
    let mut chain = Chain { filters: [NONE; MAX], n: list.len(), volume: 10f32.powf(-louder(list) / 20.0) };
    chain.filters[..list.len()].copy_from_slice(list);
    *WANTED.lock().unwrap() = chain;
    CHANGES.fetch_add(1, Relaxed);
}

/// Turns the loudest peaks down for a moment where the curve takes them past what can be played. The sound waits two
/// milliseconds in it, so it's already turned down when a peak comes out.
struct Limiter {
    waiting: [[f32; CHANNELS]; AHEAD],
    /// How far each waiting frame has to be turned down, kept as low until it has left
    needs: [f32; AHEAD],
    sum: f64,
    need: f32,
    hold: usize,
    at: usize,
    len: usize,
    release: f32,
}
const AHEAD: usize = 400;

impl Limiter {
    fn new(rate: u32) -> Self {
        let len = (rate as usize / 500).min(AHEAD);
        let release = 1.0 - (-1.0 / (0.12 * rate as f32)).exp();
        Self { waiting: [[0.0; CHANNELS]; AHEAD], needs: [1.0; AHEAD], sum: len as f64, need: 1.0, hold: 0, at: 0, len, release }
    }

    /// The frame that went in two milliseconds ago comes out in place of this one, no louder than `most`.
    fn frame(&mut self, frame: &mut [f32], most: f32) {
        if self.len == 0 {
            return;
        }
        let peak = frame.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        let need = if peak > most { most / peak } else { 1.0 };
        if need <= self.need {
            (self.need, self.hold) = (need, self.len);
        } else if self.hold > 0 {
            self.hold -= 1;
        } else {
            self.need = (self.need + (1.0 - self.need) * self.release).min(need);
            if self.need > 0.9999 {
                self.need = 1.0;
            }
        }
        self.sum += (self.need - self.needs[self.at]) as f64;
        self.needs[self.at] = self.need;
        for (v, w) in frame.iter_mut().zip(&mut self.waiting[self.at]) {
            std::mem::swap(v, w);
        }
        self.at = (self.at + 1) % self.len;
        if self.at == 0 {
            // what adding and taking away leaves behind
            self.sum = self.needs[..self.len].iter().map(|n| *n as f64).sum();
        }
        let gain = (self.sum / self.len as f64) as f32;
        if gain < 1.0 {
            // rounding may leave a peak a hair too high
            frame.iter_mut().for_each(|v| *v = (*v * gain).clamp(-most, most));
        }
    }
}

#[derive(Clone, Copy)]
struct Run {
    n: usize,
    by: [[f64; 5]; MAX],
    kept: [[[f64; 2]; CHANNELS]; MAX],
    volume: f64,
}

impl Run {
    fn sample(&mut self, c: usize, v: f32) -> f32 {
        let mut v = v as f64 * self.volume;
        for (b, kept) in self.by[..self.n].iter().zip(&mut self.kept) {
            let k = &mut kept[c];
            let out = b[0] * v + k[0];
            k[0] = b[1] * v - b[3] * out + k[1];
            k[1] = b[2] * v - b[4] * out;
            v = out;
        }
        v as f32
    }
}

/// The equalizer of one device stream. Lives in the audio callback: never allocates.
pub struct Voice {
    seen: u64,
    now: Run,
    /// What it was a moment ago, and the frames left of going over to the new one: a sudden change would click.
    before: Run,
    fade: u32,
    rate: u32,
    limiter: Limiter,
    pending: usize,
}

impl Voice {
    pub fn new(rate: u32) -> Self {
        let run = Run { n: 0, by: [[0.0; 5]; MAX], kept: [[[0.0; 2]; CHANNELS]; MAX], volume: 1.0 };
        Self { seen: 0, now: run, before: run, fade: 0, rate, limiter: Limiter::new(rate), pending: 0 }
    }

    /// A seek or a different recording mustn't play samples from the old position.
    pub fn reset(&mut self) {
        self.now.kept = [[[0.0; 2]; CHANNELS]; MAX];
        self.fade = 0;
        self.limiter = Limiter::new(self.rate);
        self.pending = 0;
    }

    pub fn pending(&self) -> bool {
        self.pending > 0
    }

    /// Feed silence through the delay after the last decoded frame.
    pub fn drain(&mut self, frame: &mut [f32], most: f32) {
        if self.pending() {
            self.limiter.frame(frame, most);
            self.pending -= 1;
        }
    }

    fn over(&self) -> u32 {
        self.rate / 40
    }

    /// Before each block: takes over a change, once the last one is through.
    pub fn listen(&mut self) {
        for kept in self.now.kept[..self.now.n].iter_mut().flatten().flatten() {
            // what's left after the sound stopped shrinks to numbers processors are slow with
            if kept.abs() < 1e-20 {
                *kept = 0.0;
            }
        }
        let changes = CHANGES.load(Relaxed);
        if self.fade > 0 || changes == self.seen {
            return;
        }
        let Ok(chain) = WANTED.try_lock().map(|c| *c) else { return };
        self.take(&chain);
        self.seen = changes;
    }

    fn take(&mut self, chain: &Chain) {
        self.before = self.now;
        if self.now.n != chain.n {
            self.now.kept = [[[0.0; 2]; CHANNELS]; MAX];
        }
        self.now.n = chain.n;
        self.now.volume = chain.volume as f64;
        for (by, f) in self.now.by.iter_mut().zip(&chain.filters[..chain.n]) {
            *by = f.coefficients(self.rate as f64);
        }
        self.fade = self.over();
    }

    fn sample(&mut self, c: usize, v: f32) -> f32 {
        let new = self.now.sample(c, v);
        if self.fade == 0 {
            return new;
        }
        let old = self.before.sample(c, v);
        new + (old - new) * self.fade as f32 / self.over() as f32
    }

    /// One sample of every channel. `most` is as loud as it can get before the volume.
    pub fn frame(&mut self, frame: &mut [f32], most: f32) {
        let n = frame.len().min(CHANNELS);
        let frame = &mut frame[..n];
        let untouched = self.fade == 0 && self.now.n == 0;
        if !untouched {
            for (c, v) in frame.iter_mut().enumerate() {
                *v = self.sample(c, *v);
            }
            self.fade = self.fade.saturating_sub(1);
        }
        self.limiter.frame(frame, if untouched { f32::INFINITY } else { most });
        self.pending = self.limiter.len;
    }
}

const AUTOEQ: &str = "https://raw.githubusercontent.com/jaakkopasanen/AutoEq/master/results/";

/// Headphones AutoEq knows, with the folder their measurement is in.
#[derive(Clone, PartialEq, Debug)]
pub struct Model {
    name: String,
    path: String,
}

impl Model {
    /// Who measured them.
    fn by(&self) -> String {
        self.path.split('/').next().unwrap_or_default().replace("%20", " ")
    }
}

/// The lines "- [Sony WH-1000XM4](./oratory1990/over-ear/Sony%20WH-1000XM4)", names and folders with brackets of their own among them.
fn models(list: &str) -> Vec<Model> {
    let line = |l: &str| {
        let (name, path) = l.trim().strip_prefix("- [")?.split_once("](./")?;
        Some(Model { name: name.into(), path: path.strip_suffix(')')?.into() })
    };
    list.lines().filter_map(line).collect()
}

/// "Filter 1: ON LSC Fc 105 Hz Gain -4.2 dB Q 0.70", as Equalizer APO and AutoEq write them.
fn parametric(text: &str) -> Vec<Filter> {
    let line = |l: &str| {
        let words: Vec<&str> = l.split_whitespace().collect();
        let after = |key: &str| words.iter().position(|w| *w == key).and_then(|i| words.get(i + 1)?.parse::<f32>().ok()).filter(|v| v.is_finite());
        let on = words.iter().position(|w| *w == "ON")?;
        let shape = match *words.get(on + 1)? {
            "PK" => Shape::Peak,
            "LSC" | "LS" => Shape::Low,
            "HSC" | "HS" => Shape::High,
            "HP" | "HPQ" => Shape::LowCut,
            "LP" | "LPQ" => Shape::HighCut,
            _ => return None,
        };
        let cut = matches!(shape, Shape::LowCut | Shape::HighCut);
        let db = if cut { 0.0 } else { after("Gain")?.clamp(-24.0, 24.0) };
        Some(Filter { shape, hz: after("Fc")?.clamp(10.0, 24000.0), db, q: after("Q").unwrap_or(0.71).clamp(0.1, 20.0) })
    };
    text.lines().filter_map(line).collect()
}

fn fetch(url: &str) -> Result<String, String> {
    let said = sources::WEB.get(url).timeout(std::time::Duration::from_secs(15)).call().map_err(|_| "Couldn't reach GitHub".to_string())?;
    said.into_string().map_err(|e| e.to_string())
}

/// Every pair of headphones, from last month's copy of the list when there is one.
fn all_models() -> Result<Vec<Model>, String> {
    let file = dirs::cache_dir().unwrap_or_default().join("sonavelt").join("headphones.md");
    let fresh = std::fs::metadata(&file).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|e| e.as_secs() < 30 * 86400));
    let kept = || std::fs::read_to_string(&file).map(|t| models(&t)).ok().filter(|m| !m.is_empty());
    if fresh && let Some(m) = kept() {
        return Ok(m);
    }
    match fetch(&format!("{AUTOEQ}README.md")) {
        Ok(text) => {
            let all = models(&text);
            if all.is_empty() {
                return kept().ok_or("AutoEq's list couldn't be read".into());
            }
            let _ = std::fs::write(&file, &text);
            Ok(all)
        }
        Err(e) => kept().ok_or(e),
    }
}

fn profile(m: &Model) -> Result<Headphones, String> {
    let folder = m.path.rsplit('/').next().unwrap_or_default();
    let filters = parametric(&fetch(&format!("{AUTOEQ}{}/{folder}%20ParametricEQ.txt", m.path))?);
    if filters.is_empty() {
        return Err("Couldn't read this profile".into());
    }
    Ok(Headphones { name: m.name.clone(), by: m.by(), filters })
}

/// The ones with every word of `q`, those that begin with it first.
fn find(all: &[Model], q: &str) -> Vec<usize> {
    let plain = |s: &str| s.to_lowercase().replace(['-', '_'], "");
    let q = plain(q);
    let words: Vec<&str> = q.split_whitespace().collect();
    if words.is_empty() {
        return vec![];
    }
    let mut hits: Vec<_> = all
        .iter()
        .enumerate()
        .filter_map(|(i, m)| {
            let name = plain(&m.name);
            words.iter().all(|w| name.contains(w)).then(|| (!name.split_whitespace().any(|n| n.starts_with(words[0])), name.len(), i))
        })
        .collect();
    hits.sort_unstable();
    hits.into_iter().map(|h| h.2).collect()
}

/// What a pair may be by the name it connects with: "WH-1000XM4", or "Sam's AirPods Pro" without whose they are.
fn guess(all: &[Model], output: &str) -> Vec<usize> {
    // names that say nothing about the pair
    if ["Speakers", "Headphones", "Headset", "Line Out", "Built-in Audio Analog Stereo"].contains(&output) {
        return vec![];
    }
    // Windows has the kind around it: "Headphones (WH-1000XM4)"
    let name = output.split_once('(').map_or(output, |(_, n)| n.trim_end_matches(')'));
    let words: Vec<&str> = name.split_whitespace().collect();
    let tries = (0..words.len()).map(|i| words[i..].join(" ")).filter(|w| w.len() >= 4);
    tries.map(|w| find(all, &w)).find(|hits| !hits.is_empty()).unwrap_or_default().into_iter().take(3).collect()
}

/// What the equalizer's window remembers while it's open.
#[derive(Default)]
pub struct Desk {
    pub open: bool,
    query: String,
    models: Option<Result<Vec<Model>, String>>,
    hits: Option<Vec<usize>>,
    /// The name being given to a new preset
    naming: Option<String>,
    /// The bars behind the curve, falling slower than they rise
    bars: Vec<f32>,
    bare: bool,
    /// Not saved yet
    changed: bool,
    /// The point last touched
    held: Option<usize>,
    /// Being tuned by ear
    ear: Option<Ear>,
}

pub enum News {
    Models(Result<Vec<Model>, String>),
    Profile(Option<String>, Result<Headphones, String>),
    File(Option<Result<Vec<Filter>, String>>),
}

/// How loud each of `n` frequencies is in what was just played, 0 to 1.
fn spectrum(samples: &[f32], rate: u32, n: usize) -> Vec<f32> {
    let len = samples.len();
    if len < 256 {
        return vec![0.0; n];
    }
    let window: Vec<f32> = samples.iter().enumerate().map(|(i, s)| s * (0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / len as f32).cos())).collect();
    sweep(n)
        .map(|hz| {
            // Goertzel: one frequency at a time, which is all a few dozen bars need
            let c = 2.0 * (std::f32::consts::TAU * hz / rate as f32).cos();
            let (a, b) = window.iter().fold((0.0f32, 0.0f32), |(a, b), s| (s + c * a - b, a));
            let power = (a * a + b * b - c * a * b).max(0.0).sqrt() * 4.0 / len as f32;
            // music gets quieter towards the top; tilted, it fills the picture evenly
            ((20.0 * power.max(1e-6).log10() + 3.0 * (hz / 1000.0).log2() + 60.0) / 60.0).clamp(0.0, 1.0)
        })
        .collect()
}

fn short_hz(hz: f32) -> String {
    if hz >= 1000.0 { format!("{}k", hz / 1000.0) } else { format!("{hz}") }
}

impl App {
    pub(crate) fn open_equalizer(&mut self) {
        self.desk = Desk { open: true, models: self.desk.models.take().filter(|m| m.is_ok()), ..Default::default() };
        if self.desk.models.is_none() && !self.busy.contains("headphones") {
            self.spawn("headphones", || Msg::Eq(News::Models(all_models())));
        }
    }

    pub(crate) fn eq_news(&mut self, news: News) {
        self.busy.remove(if matches!(news, News::File(_)) { "eq-file" } else { "headphones" });
        match news {
            News::Models(m) => {
                self.desk.models = Some(m);
                self.desk.hits = None;
            }
            News::Profile(output, _) if output != self.lib.settings.eq_output => self.toast("Audio output changed. Choose your headphones again"),
            News::Profile(_, Err(e)) => self.toast(e),
            News::Profile(_, Ok(h)) => {
                self.desk.query.clear();
                self.desk.hits = None;
                let s = &mut self.lib.settings;
                s.turn_eq(true);
                s.headphones = Some(h);
                apply(s, false);
                self.lib.save();
            }
            News::File(None) => {}
            News::File(Some(Err(e))) => self.toast(e),
            News::File(Some(Ok(points))) => {
                self.desk.held = None;
                self.lib.settings.set_points(points);
                apply(&self.lib.settings, false);
                self.lib.save();
            }
        }
    }

    /// Follows what the sound comes out of, once there's an equalizer to keep for it.
    pub(crate) fn eq_tick(&mut self, ctx: &egui::Context) {
        if self.lib.settings.eq_on() || self.lib.settings.eq_output.is_some() || self.desk.open {
            output::watch(ctx);
        }
        if let Some(name) = output::changed()
            && self.lib.settings.eq_output.as_ref() != Some(&name)
        {
            (self.desk.ear, self.desk.held) = (None, None);
            self.desk.hits = None;
            self.lib.settings.eq_goes_to(&name);
            apply(&self.lib.settings, false);
            self.lib.save();
        }
    }

    /// The button in the bar: lit while it changes what you hear.
    pub(crate) fn eq_button(&mut self, ui: &mut Ui) {
        let on = self.lib.settings.eq_heard();
        if icon_btn(ui, icon::EQUALIZER, on.then_some(self.aura.accent), 32.0).on_hover_text("Equalizer").clicked() {
            self.open_equalizer();
        }
    }

    pub(crate) fn equalizer(&mut self, ctx: &egui::Context) {
        if !self.desk.open {
            return;
        }
        let before = self.lib.settings.clone();
        let bare = self.desk.bare;
        let tuning = self.desk.ear.is_some();
        let engine = self.engine.as_ref().ok().filter(|e| e.active() && !e.paused());
        let engine = self.sound().or(engine);
        let heard = engine.map_or_else(
            || vec![0.0; BARS],
            |e| {
                let (samples, rate) = e.scope();
                spectrum(&samples, rate, BARS)
            },
        );
        self.desk.bars.resize(BARS, 0.0);
        let dt = ctx.input(|i| i.stable_dt).min(0.1);
        for (b, h) in self.desk.bars.iter_mut().zip(heard) {
            *b += (h - *b) * (dt * if h > *b { 24.0 } else { 7.0 }).min(1.0);
        }
        if self.desk.bars.iter().any(|b| *b > 0.01) {
            ctx.request_repaint_after(std::time::Duration::from_millis(33));
        }
        let mut close = false;
        let width = (ctx.content_rect().width() - 96.0).min(680.0);
        let out = lists::window(ctx, "equalizer", width, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            if self.desk.ear.is_some() {
                close = self.eq_ear(ui);
                return;
            }
            ui.horizontal(|ui| {
                ui.label(RichText::new("Equalizer").font(FontId::new(20.0, semibold())).color(TEXT));
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    close = icon_btn(ui, icon::X, None, 32.0).on_hover_text("Close").clicked();
                    let mut on = self.lib.settings.eq_on();
                    toggle(ui, &mut on);
                    if on != self.lib.settings.eq_on() {
                        self.lib.settings.turn_eq(on);
                    }
                    if self.lib.settings.eq_heard() {
                        let hold = icon_btn(ui, icon::EAR, self.desk.bare.then_some(TEXT), 32.0).on_hover_text("Hold to hear it without");
                        // as a drag too: egui lets go of a click that is held for long
                        self.desk.bare = hold.interact(Sense::drag()).is_pointer_button_down_on();
                    }
                    let mut free = self.lib.settings.eq_free;
                    segmented(ui, &mut free, &[(false, "Bands"), (true, "Points")]);
                    if free != self.lib.settings.eq_free {
                        // the same curve, the other way
                        let mut own = own(&self.lib.settings);
                        // bands that only hold their neighbours in place
                        own.retain(|f| f.db.abs() >= 0.4 || f.cuts());
                        self.desk.held = None;
                        if free { self.lib.settings.set_points(own) } else { self.lib.settings.set_gains(to_bands(&own)) }
                    }
                    if let Some(output) = &self.lib.settings.eq_output {
                        ui.add_space(4.0);
                        ui.with_layout(egui::Layout::left_to_right(Align::Center), |ui| {
                            ui.add(egui::Label::new(RichText::new(output).size(13.0).color(MUTED)).truncate());
                        });
                    }
                });
            });
            ui.add_space(16.0);
            self.eq_graph(ui);
            if self.lib.settings.eq_free {
                self.eq_point(ui);
            }
            ui.add_space(16.0);
            self.eq_presets(ui);
            ui.add_space(24.0);
            self.eq_headphones(ui);
        });
        let changed = self.lib.settings != before;
        if self.desk.ear.is_none() && (tuning || changed || self.desk.bare != bare) {
            apply(&self.lib.settings, self.desk.bare);
        }
        if changed {
            self.desk.changed = true;
        }
        if out || close {
            self.desk.open = false;
            if self.desk.bare || self.desk.ear.is_some() {
                (self.desk.bare, self.desk.ear) = (false, None);
                apply(&self.lib.settings, false);
            }
        }
        // saved once a drag ends, not on every frame of it
        if self.desk.changed && !ctx.input(|i| i.pointer.any_down()) {
            self.desk.changed = false;
            self.lib.save();
        }
    }

    fn eq_graph(&mut self, ui: &mut Ui) {
        let accent = self.aura.accent;
        let s = &mut self.lib.settings;
        let on = ui.ctx().animate_bool_with_time(egui::Id::new("eq-on"), s.eq_on() && !self.desk.bare, 0.2);
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 248.0), Sense::hover());
        let p = ui.painter_at(r);
        p.rect_filled(r, 12, white(8));
        let plot = Rect::from_min_max(r.min + vec2(0.0, 12.0), r.max - vec2(0.0, 32.0));
        let x = |hz: f32| plot.left() + plot.width() * (hz / LOW).ln() / (HIGH / LOW).ln();
        let y = |db: f32| plot.center().y - db / (MOST + 2.0) * plot.height() / 2.0;
        let small = FontId::monospace(10.5);

        let step = plot.width() / BARS as f32;
        for (i, b) in self.desk.bars.iter().enumerate() {
            let top = plot.bottom() - b * plot.height() * 0.8;
            let bar = Rect::from_min_max(pos2(plot.left() + i as f32 * step + 1.0, top), pos2(plot.left() + (i + 1) as f32 * step - 1.0, plot.bottom()));
            p.rect_filled(bar, 1, white(13));
        }
        for db in [-12.0, -6.0, 0.0, 6.0, 12.0] {
            p.hline(plot.x_range(), y(db), Stroke::new(1.0, white(if db == 0.0 { 34 } else { 12 })));
            if db != 0.0 {
                p.text(pos2(plot.left() + 8.0, y(db) - 1.0), egui::Align2::LEFT_BOTTOM, format!("{db:+}"), small.clone(), MUTED);
            }
        }

        let mut gains = s.gains();
        let mut nears = [0.0; 10];
        let id = ui.id().with("eq-band");
        let free = s.eq_free;
        for (i, hz) in BANDS.into_iter().enumerate() {
            if free {
                p.text(pos2(x(hz), r.bottom() - 16.0), egui::Align2::CENTER_CENTER, short_hz(hz), small.clone(), MUTED);
                continue;
            }
            let at = x(hz);
            let half = (x(BANDS[1]) - x(BANDS[0])) / 2.0;
            let lane = Rect::from_x_y_ranges(at - half..=at + half, plot.y_range()).intersect(plot);
            let resp = ui.interact(lane, id.with(i), Sense::click_and_drag()).on_hover_cursor(egui::CursorIcon::ResizeVertical);
            let mut to = None;
            if resp.double_clicked() {
                to = Some(0.0);
            } else if resp.dragged()
                && let Some(pos) = resp.interact_pointer_pos()
            {
                to = Some((plot.center().y - pos.y) / plot.height() * 2.0 * (MOST + 2.0));
            }
            if let Some(db) = to {
                // halves of a decibel, and an easy way back to none
                let db = (db * 2.0).round() / 2.0;
                gains[i] = if db.abs() < 0.75 { 0.0 } else { db.clamp(-MOST, MOST) };
                s.set_gains(gains);
            }
            let near = ui.ctx().animate_bool_with_time(resp.id.with("near"), resp.hovered() || resp.dragged(), 0.15);
            nears[i] = near;
            p.text(pos2(at, r.bottom() - 16.0), egui::Align2::CENTER_CENTER, short_hz(hz), small.clone(), lerp(MUTED, TEXT, near));
            resp.widget_info(|| egui::WidgetInfo::slider(true, gains[i] as f64, format!("{} Hz", short_hz(hz))));
            if near > 0.0 {
                p.vline(at, plot.y_range(), Stroke::new(1.0, white((22.0 * near) as u8)));
            }
        }

        let mut near_points = vec![];
        if free {
            let hz_at = |px: f32| {
                let hz = LOW * (HIGH / LOW).powf(((px - plot.left()) / plot.width()).clamp(0.0, 1.0));
                let step = 10f32.powf(hz.log10().floor() - 1.0);
                (hz / step).round() * step
            };
            let db_at = |py: f32| (((plot.center().y - py) / plot.height() * 2.0 * (MOST + 2.0)).clamp(-MOST, MOST) * 2.0).round() / 2.0;
            let mut points = s.eq_points.clone();
            let back = ui.interact(plot, id.with("plot"), Sense::click_and_drag());
            let at = back.interact_pointer_pos();
            if let Some(at) = at.filter(|_| (back.clicked() || back.drag_started()) && points.len() < POINTS) {
                self.desk.held = Some(points.len());
                points.push(Filter { shape: Shape::Peak, hz: hz_at(at.x), db: db_at(at.y), q: 1.0 });
            }
            let mut drop = None;
            for (i, f) in points.iter_mut().enumerate() {
                let spot = Rect::from_center_size(pos2(x(f.hz), y(f.db)), Vec2::splat(28.0));
                let resp = ui.interact(spot, id.with(("point", i)), Sense::click_and_drag()).on_hover_cursor(egui::CursorIcon::Grab);
                // one just put there goes on with the drag that made it
                let moved = resp.dragged() || back.dragged() && self.desk.held == Some(i);
                if let Some(to) = resp.interact_pointer_pos().or(at).filter(|_| moved) {
                    f.hz = hz_at(to.x);
                    if !f.cuts() {
                        f.db = db_at(to.y);
                    }
                }
                if resp.clicked() || resp.drag_started() {
                    self.desk.held = Some(i);
                }
                if resp.double_clicked() {
                    drop = Some(i);
                }
                if resp.hovered() {
                    let turned = ui.input(|i| i.smooth_scroll_delta.y);
                    f.q = (f.q * (turned * 0.0025).exp()).clamp(0.1, 10.0);
                }
                let near = ui.ctx().animate_bool_with_time(resp.id.with("near"), resp.hovered() || moved || self.desk.held == Some(i), 0.15);
                near_points.push((*f, near));
                let said = format!("{} Hz", short_hz(f.hz));
                resp.widget_info(|| egui::WidgetInfo::slider(true, f.db as f64, &said));
            }
            let typing = ui.memory(|m| m.focused().is_some());
            if !typing && ui.input(|i| i.key_pressed(Key::Delete) || i.key_pressed(Key::Backspace)) {
                drop = drop.or(self.desk.held);
            }
            if let Some(i) = drop.filter(|i| *i < points.len()) {
                points.remove(i);
                near_points.remove(i);
                self.desk.held = None;
            }
            if points != s.eq_points {
                s.set_points(points);
            }
        }

        let bands = own(s);
        let extra: &[Filter] = s.headphones.as_ref().map_or(&[], |h| &h.filters);
        let line = |filters: &[&[Filter]]| -> Vec<egui::Pos2> {
            sweep(160).map(|hz| pos2(x(hz), y(filters.iter().map(|f| total(f, hz)).sum::<f32>().clamp(-MOST - 2.0, MOST + 2.0)))).collect()
        };
        let color = lerp(MUTED, accent, on);
        let curve = line(&[&bands]);
        let mut fill = egui::Mesh::default();
        for at in &curve {
            let n = fill.vertices.len() as u32;
            fill.colored_vertex(*at, color.gamma_multiply(0.16));
            fill.colored_vertex(pos2(at.x, y(0.0)), color.gamma_multiply(0.16));
            if n > 0 {
                fill.add_triangle(n - 2, n - 1, n);
                fill.add_triangle(n - 1, n, n + 1);
            }
        }
        p.add(fill);
        if !extra.is_empty() {
            p.add(egui::Shape::dashed_line(&line(&[extra]), Stroke::new(1.5, lerp(white(60), TEXT2, on)), 4.0, 4.0));
        }
        p.add(egui::Shape::line(curve, Stroke::new(2.5, color)));
        for (f, near) in near_points {
            let at = pos2(x(f.hz), y(f.db));
            if near > 0.0 {
                p.vline(at.x, plot.y_range(), Stroke::new(1.0, white((22.0 * near) as u8)));
            }
            p.circle_filled(at, 7.0 + 2.0 * near, MENU);
            p.circle_filled(at, 6.0 + 2.0 * near, lerp(TEXT2, TEXT, on));
        }
        for (i, hz) in BANDS.into_iter().enumerate().filter(|_| !free) {
            let near = nears[i];
            let at = pos2(x(hz), y(gains[i]));
            p.circle_filled(at, 5.0 + 2.0 * near, MENU);
            p.circle_filled(at, 4.0 + 2.0 * near, lerp(TEXT2, TEXT, on));
            if near > 0.0 {
                let above = gains[i] < 9.0;
                let to = at + vec2(0.0, if above { -20.0 } else { 20.0 });
                p.text(to, egui::Align2::CENTER_CENTER, format!("{:+.1} dB", gains[i]), FontId::new(12.0, semibold()), TEXT.gamma_multiply(near));
            }
        }
    }

    /// The point last touched: its shape and its numbers.
    fn eq_point(&mut self, ui: &mut Ui) {
        let mut points = self.lib.settings.eq_points.clone();
        let Some(f) = self.desk.held.and_then(|i| points.get_mut(i)) else { return };
        ui.add_space(12.0);
        let mut drop = false;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for (shape, name) in SHAPES {
                let (r, resp) = ui.allocate_exact_size(vec2(44.0, 36.0), Sense::click());
                let near = ui.ctx().animate_bool_with_time(resp.id, resp.hovered() || resp.has_focus(), 0.15);
                let on = f.shape == shape;
                let p = ui.painter();
                p.rect_filled(r, 8, if on { TEXT } else { white((12.0 + 14.0 * near) as u8) });
                let look = Filter { shape, hz: 640.0, db: 9.0, q: if shape == Shape::Peak { 1.4 } else { 0.71 } };
                let low = if look.cuts() { -3.0 } else { 4.5 };
                let line = sweep(40).enumerate().map(|(i, hz)| {
                    let up = (look.at(hz) - low).clamp(-7.0, 7.0);
                    pos2(r.left() + 8.0 + 28.0 * i as f32 / 39.0, r.center().y - up)
                });
                p.add(egui::Shape::line(line.collect(), Stroke::new(1.5, if on { INK } else { TEXT2 })));
                resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, on, name));
                if resp.on_hover_text(name).clicked() {
                    f.shape = shape;
                    f.q = if shape == Shape::Peak { 1.0 } else { 0.71 };
                }
            }
            ui.add_space(12.0);
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.spacing_mut().interact_size = vec2(88.0, 36.0);
            ui.spacing_mut().button_padding.y = 4.0;
            let number = |ui: &mut Ui, v: egui::DragValue| ui.add(v);
            let speed = f.hz * 0.006;
            number(ui, egui::DragValue::new(&mut f.hz).range(LOW..=HIGH).speed(speed).max_decimals(0).suffix(" Hz"));
            if !f.cuts() {
                number(ui, egui::DragValue::new(&mut f.db).range(-MOST..=MOST).speed(0.05).fixed_decimals(1).suffix(" dB"));
            }
            number(ui, egui::DragValue::new(&mut f.q).range(0.1..=10.0).speed(0.01).fixed_decimals(2).prefix("Q "))
                .on_hover_text("How narrow it is. Or scroll over the point");
            drop = icon_btn(ui, icon::TRASH, None, 36.0).on_hover_text("Remove this point").clicked();
        });
        if drop {
            points.remove(self.desk.held.take().unwrap());
        }
        if points != self.lib.settings.eq_points {
            self.lib.settings.set_points(points);
        }
    }

    fn eq_presets(&mut self, ui: &mut Ui) {
        let s = &mut self.lib.settings;
        let (on, free, gains) = (s.eq_on(), s.eq_free, s.gains());
        let mut drop = None;
        let mut known = free && s.eq_points.is_empty();
        let (mut import, mut tune) = (false, false);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            let mut pick = None;
            for (name, g) in PRESETS {
                let is = !free && g == gains;
                known |= is;
                if chip(ui, name, on && is) {
                    pick = Some(g);
                }
            }
            for (name, g) in &s.eq_saved {
                let is = !free && *g == gains;
                known |= is;
                if chip(ui, name, on && is) {
                    pick = Some(*g);
                }
                if is && icon_btn(ui, icon::TRASH, None, 34.0).on_hover_text(format!("Delete {name}")).clicked() {
                    drop = Some(name.clone());
                }
            }
            let mut points = None;
            for (name, of) in &s.eq_saved_points {
                let is = free && *of == s.eq_points;
                known |= is;
                if chip(ui, name, on && is) {
                    points = Some(of.clone());
                }
                if is && icon_btn(ui, icon::TRASH, None, 34.0).on_hover_text(format!("Delete {name}")).clicked() {
                    drop = Some(name.clone());
                }
            }
            if let Some(g) = pick {
                self.desk.held = None;
                s.set_gains(g);
            }
            if let Some(p) = points {
                self.desk.held = None;
                s.set_points(p);
            }
            if let Some(name) = drop {
                if free {
                    s.eq_saved_points.remove(&name).is_some()
                } else {
                    s.eq_saved.remove(&name).is_some()
                };
            }
            if known {
                self.desk.naming = None;
            } else if let Some(name) = &mut self.desk.naming {
                let field = ui.add(input(name, "Name", 132.0, 14.0));
                if !field.has_focus() && !field.lost_focus() {
                    field.request_focus();
                }
                let done =
                    field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) || icon_btn(ui, icon::CHECK, None, 34.0).on_hover_text("Save").clicked();
                let name = name.trim().to_owned();
                if done && !name.is_empty() {
                    if free {
                        s.eq_saved_points.insert(name, s.eq_points.clone());
                    } else {
                        s.eq_saved.insert(name, gains);
                    }
                    self.desk.naming = None;
                }
            } else if icon_btn(ui, icon::PLUS, None, 34.0).on_hover_text("Save as a preset").clicked() {
                self.desk.naming = Some(String::new());
            }
            tune = chip(ui, &format!("{}  Tune by ear", icon::EAR), false);
            import = icon_btn(ui, icon::FOLDER_OPEN, None, 34.0).on_hover_text("Open an Equalizer APO or AutoEq file").clicked();
        });
        if tune {
            if self.playing() {
                let turned = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |t| t.subsec_micros() / 7);
                self.desk.ear = Some(Ear::new(turned));
                self.eq_hear();
            } else {
                self.toast("Play a song first");
            }
        }
        if import && !self.busy.contains("eq-file") {
            self.spawn("eq-file", || {
                let read = |p: std::path::PathBuf| -> Result<Vec<Filter>, String> {
                    let mut points = parametric(&std::fs::read_to_string(p).map_err(|e| e.to_string())?);
                    points.truncate(POINTS);
                    if points.is_empty() { Err("No equalizer in this file".into()) } else { Ok(points) }
                };
                Msg::Eq(News::File(picker::file("Choose an equalizer file", "Equalizer", &["txt"]).map(read)))
            });
        }
    }

    /// The one of the two that's asked about, with the correction for the headphones as always.
    fn eq_hear(&self) {
        let Some(ear) = &self.desk.ear else { return };
        let fix = self.lib.settings.headphones.iter().flat_map(|h| h.filters.iter().copied().take(CORRECTIONS));
        play(&through(&ear.heard()).into_iter().chain(fix).collect::<Vec<_>>());
    }

    /// The questions of tuning by ear; true to close the window.
    fn eq_ear(&mut self, ui: &mut Ui) -> bool {
        let accent = self.aura.accent;
        let Some(ear) = &mut self.desk.ear else { return false };
        let (mut close, mut back) = (false, false);
        let mut chosen = None;
        let mut turn = None;
        ui.horizontal(|ui| {
            ui.label(RichText::new("Which one sounds better?").font(FontId::new(20.0, semibold())).color(TEXT));
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                close = icon_btn(ui, icon::X, None, 32.0).on_hover_text("Close").clicked();
                back = ui.button("Cancel").clicked();
            });
        });
        ui.add_space(16.0);
        let gap = 12.0;
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 180.0), Sense::hover());
        for (i, label) in ["A", "B"].into_iter().enumerate() {
            let second = i == 1;
            let w = (r.width() - gap) / 2.0;
            let card = Rect::from_min_size(r.min + vec2(i as f32 * (w + gap), 0.0), vec2(w, r.height()));
            let resp = ui.interact(card, ui.id().with(("ear", label)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            let near = ui.ctx().animate_bool_with_time(resp.id, resp.hovered() || resp.has_focus(), 0.15);
            let on = ui.ctx().animate_bool_with_time(resp.id.with("on"), ear.second == second, 0.18);
            let p = ui.painter();
            p.rect_filled(card, 12, white((8.0 + 8.0 * near + 12.0 * on) as u8));
            if on > 0.0 {
                p.rect_stroke(card, 12, Stroke::new(2.0, accent.gamma_multiply(on)), egui::StrokeKind::Inside);
            }
            let middle = card.center() - vec2(0.0, 14.0);
            p.text(middle, egui::Align2::CENTER_CENTER, label, FontId::new(48.0, semibold()), lerp(TEXT2, TEXT, on));
            // what's heard now moves with the music
            for (n, bar) in self.desk.bars.iter().step_by(6).enumerate() {
                let x = card.center().x + (n as f32 - 5.5) * 8.0;
                let tall = 2.0 + 24.0 * bar * on;
                p.rect_filled(
                    Rect::from_min_max(pos2(x - 1.5, card.bottom() - 24.0 - tall), pos2(x + 1.5, card.bottom() - 24.0)),
                    1,
                    lerp(white(40), accent, on),
                );
            }
            resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, ear.second == second, label));
            if resp.clicked() {
                turn = Some(second);
            }
        }
        if ui.input(|i| i.key_pressed(Key::ArrowLeft)) {
            turn = Some(false);
        } else if ui.input(|i| i.key_pressed(Key::ArrowRight)) {
            turn = Some(true);
        }
        ui.add_space(16.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if pill(ui, if ear.second { "B is better" } else { "A is better" }, TEXT, INK).clicked() {
                chosen = Some(Some(ear.second));
            }
            if ui.button("No difference").clicked() {
                chosen = Some(None);
            }
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                let (r, _) = ui.allocate_exact_size(vec2(ear::MANY as f32 * 14.0, 32.0), Sense::hover());
                for n in 0..ear::MANY {
                    let at = pos2(r.left() + 7.0 + n as f32 * 14.0, r.center().y);
                    ui.painter().circle_filled(at, 3.0, if n <= ear.round { TEXT } else { white(50) });
                }
            });
        });
        if let Some(second) = turn.filter(|s| *s != ear.second) {
            ear.second = second;
            self.eq_hear();
        }
        if let Some(better) = chosen {
            if let Some(gains) = self.desk.ear.as_mut().and_then(|e| e.choose(better)) {
                self.desk.ear = None;
                self.lib.settings.set_gains(gains);
            } else {
                self.eq_hear();
            }
        }
        if back {
            self.desk.ear = None;
        }
        close
    }

    fn eq_headphones(&mut self, ui: &mut Ui) {
        ui.label(RichText::new("Headphones").font(FontId::new(15.0, semibold())).color(TEXT));
        ui.add_space(8.0);
        if let Some(h) = &self.lib.settings.headphones {
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::hover());
            let p = ui.painter();
            p.rect_filled(r, 10, white(10));
            p.text(r.left_center() + vec2(28.0, 0.0), egui::Align2::CENTER_CENTER, icon::HEADPHONES, FontId::proportional(20.0), self.aura.accent);
            text(p, r.min + vec2(56.0, 9.0), &h.name, 15.0, TEXT, r.width() - 112.0, FontFamily::Proportional);
            text(p, r.min + vec2(56.0, 30.0), &format!("Measured by {}, from AutoEq", h.by), 12.5, MUTED, r.width() - 112.0, FontFamily::Proportional);
            let at = Rect::from_center_size(r.right_center() - vec2(28.0, 0.0), Vec2::splat(32.0));
            if icon_btn(&mut ui.new_child(egui::UiBuilder::new().max_rect(at)), icon::X, None, 32.0).on_hover_text("Remove").clicked() {
                self.lib.settings.headphones = None;
            }
            return;
        }
        if ui.add(input(&mut self.desk.query, &format!("{}  Find yours by its model", icon::HEADPHONES), ui.available_width(), 14.0)).changed() {
            self.desk.hits = None;
        }
        let q = self.desk.query.trim();
        if q.is_empty() && !matches!(self.desk.models, Some(Ok(_))) {
            return;
        }
        let mut pick = None;
        match &self.desk.models {
            None => {
                ui.label(RichText::new("Getting the list").size(13.0).color(MUTED));
            }
            Some(Err(e)) => {
                ui.label(RichText::new(e).size(13.0).color(MUTED));
            }
            Some(Ok(all)) => {
                let hits = self.desk.hits.get_or_insert_with(|| {
                    if q.is_empty() { self.lib.settings.eq_output.as_deref().map_or_else(Vec::new, |o| guess(all, o)) } else { find(all, q) }
                });
                if q.is_empty() && hits.is_empty() {
                    return;
                }
                ui.add_space(8.0);
                if hits.is_empty() {
                    ui.label(RichText::new("AutoEq doesn't have these").size(13.0).color(MUTED));
                }
                egui::ScrollArea::vertical().max_height(180.0).show_rows(ui, 36.0, hits.len(), |ui, rows| {
                    for &i in &hits[rows] {
                        let m = &all[i];
                        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
                        let h = ui.ctx().animate_bool_with_time(resp.id, resp.hovered() || resp.has_focus(), 0.15);
                        let p = ui.painter();
                        p.rect_filled(r, 8, white((13.0 * h) as u8));
                        let by = p.layout_no_wrap(m.by(), FontId::proportional(12.5), MUTED);
                        text(p, r.min + vec2(12.0, 8.0), &m.name, 14.0, TEXT, r.width() - by.size().x - 44.0, FontFamily::Proportional);
                        p.galley(pos2(r.right() - 12.0 - by.size().x, r.center().y - by.size().y / 2.0), by, MUTED);
                        resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &m.name));
                        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                            pick = Some(m.clone());
                        }
                    }
                });
            }
        }
        if let Some(m) = pick
            && !self.busy.contains("headphones")
        {
            let output = self.lib.settings.eq_output.clone();
            self.spawn("headphones", move || Msg::Eq(News::Profile(output, profile(&m))));
        }
    }
}

const BARS: usize = 72;

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: f32, b: f32, by: f32) {
        assert!((a - b).abs() <= by, "{a} is not {b}");
    }

    #[test]
    fn the_curve_goes_through_every_band() {
        for (name, gains) in PRESETS {
            let f = through(&gains);
            for (hz, g) in BANDS.into_iter().zip(gains) {
                assert!((total(&f, hz) - g).abs() < 0.3, "{name} at {hz}: {} instead of {g}", total(&f, hz));
            }
        }
        // all the way up together stays there, instead of adding up
        near(total(&through(&[12.0; 10]), 1000.0), 12.0, 0.5);
    }

    #[test]
    fn shelves_lift_one_end_and_leave_the_other() {
        let shelf = |shape| Filter { shape, hz: 1000.0, db: 6.0, q: 0.7 };
        for (shape, up, flat) in [(Shape::Low, 30.0, 18000.0), (Shape::High, 18000.0, 30.0)] {
            near(shelf(shape).at(up), 6.0, 0.1);
            near(shelf(shape).at(flat), 0.0, 0.1);
            near(shelf(shape).at(1000.0), 3.0, 0.1);
        }
    }

    /// How much louder a tone comes out of a voice, in dB.
    fn heard(v: &mut Voice, hz: f32) -> f32 {
        let mut sums = [0.0f64; 2];
        for i in 0..48000 {
            let s = (std::f32::consts::TAU * hz * i as f32 / 48000.0).sin() * 0.1;
            let mut frame = [s];
            v.frame(&mut frame, 9.0);
            let out = frame[0];
            if i > 24000 {
                sums[0] += (s * s) as f64;
                sums[1] += (out * out) as f64;
            }
        }
        (10.0 * (sums[1] / sums[0]).log10()) as f32
    }

    #[test]
    fn what_is_heard_is_what_is_drawn() {
        let list = through(&preset("Lively"));
        let mut chain = Chain { filters: [NONE; MAX], n: 10, volume: 1.0 };
        chain.filters[..10].copy_from_slice(&list);
        let mut v = Voice::new(48000);
        near(heard(&mut v, 1000.0), 0.0, 0.01);
        v.take(&chain);
        for hz in [62.0, 500.0, 3000.0, 8000.0] {
            near(heard(&mut v, hz), total(&list, hz), 0.1);
        }
    }

    #[test]
    fn a_change_does_not_click() {
        let mut chain = Chain { filters: [NONE; MAX], n: 10, volume: 0.5 };
        chain.filters[..10].copy_from_slice(&through(&preset("Deep bass")));
        let mut v = Voice::new(48000);
        let mut last = 0.0f32;
        let mut most = 0.0f32;
        for i in 0..9600 {
            if i == 4812 {
                v.take(&chain);
            }
            let mut frame = [(std::f32::consts::TAU * 100.0 * i as f32 / 48000.0).sin() * 0.3];
            v.frame(&mut frame, 9.0);
            let out = frame[0];
            most = most.max((out - last).abs());
            last = out;
        }
        // a 100 Hz tone this loud moves 0.004 a sample by itself
        assert!(most < 0.008, "{most}");
    }

    #[test]
    fn cuts_take_away_what_is_beyond_them() {
        let cut = |shape| Filter { shape, hz: 1000.0, db: 0.0, q: 0.71 };
        for (shape, kept, gone) in [(Shape::LowCut, 10000.0, 100.0), (Shape::HighCut, 100.0, 10000.0)] {
            near(cut(shape).at(kept), 0.0, 0.1);
            near(cut(shape).at(1000.0), -3.0, 0.1);
            assert!(cut(shape).at(gone) < -35.0);
        }
    }

    #[test]
    fn a_curve_is_neither_louder_nor_quieter() {
        near(louder(&[]), 0.0, 1e-4);
        near(louder(&through(&[6.0; 10])), 6.0, 0.6);
        // bass alone adds far less to what's heard than its own six decibels, which used to be taken off everything
        let bass = louder(&through(&preset("Bass")));
        assert!(bass > 1.0 && bass < 4.0, "{bass}");
        assert!(louder(&through(&preset("Late night"))) < 0.0);
    }

    #[test]
    fn peaks_stay_within_what_can_be_played() {
        let mut l = Limiter::new(48000);
        let mut first = 0.0f32;
        for i in 0..48000 {
            // quiet, then three times too loud, then quiet again
            let much = if (16000..32000).contains(&i) { 3.0 } else { 0.5 };
            let v = (std::f32::consts::TAU * 80.0 * i as f32 / 48000.0).sin() * much;
            let mut f = [v, -v];
            l.frame(&mut f, 0.99);
            assert!(f[0].abs() <= 0.99 && f[0] == -f[1], "{i}: {}", f[0]);
            if i < 15000 {
                first = first.max(f[0].abs());
            }
        }
        near(first, 0.5, 1e-3);
        // left alone, the sound only comes two milliseconds later
        let mut l = Limiter::new(48000);
        let out: Vec<f32> = (0..500)
            .map(|i| {
                let mut f = [i as f32 / 600.0];
                l.frame(&mut f, 0.99);
                f[0]
            })
            .collect();
        assert!(out[..96].iter().all(|v| *v == 0.0) && (96..500).all(|i| out[i] == (i - 96) as f32 / 600.0));
    }

    #[test]
    fn points_and_bands_are_the_same_curve() {
        for (_, g) in PRESETS {
            let points: Vec<Filter> = through(&g).into_iter().filter(|f| f.db != 0.0).collect();
            for (a, b) in to_bands(&points).into_iter().zip(g) {
                near(a, b, 0.51);
            }
        }
    }

    #[test]
    fn old_bands_become_ten() {
        assert_eq!(from_five([0.0; 5]), [0.0; 10]);
        let g = from_five([6.0, 0.0, 0.0, 0.0, -4.0]);
        assert_eq!((g[0], g[4], g[9]), (6.0, 0.0, -4.0));
        assert!(g[2] > 1.0 && g[2] < 5.0, "{g:?}");
    }

    #[test]
    fn reads_autoeq_s_list_and_profiles() {
        let list = "# Recommended Results\nThis list has [more](./INDEX.md).\n\n- [Sony WH-1000XM4](./oratory1990/over-ear/Sony%20WH-1000XM4)\n- [1MORE Aero (ANC On)](./HypetheSonics/GRAS%20RA0045%20in-ear/1MORE%20Aero%20(ANC%20On))\n- [Sony WH-1000XM4 (worn)](./Regan%20Cipher/over-ear/Sony%20WH-1000XM4%20(worn))\n";
        let all = models(list);
        assert_eq!(all.len(), 3);
        assert_eq!(all[1].path, "HypetheSonics/GRAS%20RA0045%20in-ear/1MORE%20Aero%20(ANC%20On)");
        assert_eq!(all[2].by(), "Regan Cipher");
        let names = |q| find(&all, q).into_iter().map(|i| all[i].name.as_str()).collect::<Vec<_>>();
        assert_eq!(names("wh1000xm4"), ["Sony WH-1000XM4", "Sony WH-1000XM4 (worn)"]);
        assert_eq!(names("aero 1more"), ["1MORE Aero (ANC On)"]);
        assert!(names("").is_empty());
        let by = |o| guess(&all, o).into_iter().map(|i| all[i].name.as_str()).collect::<Vec<_>>();
        assert_eq!(by("Headphones (WH-1000XM4)")[0], "Sony WH-1000XM4");
        assert_eq!(by("Sam's WH-1000XM4")[0], "Sony WH-1000XM4");
        assert!(by("Speakers").is_empty() && by("HDMI / DisplayPort").is_empty());

        let f = parametric(
            "Preamp: -6.1 dB\nFilter 1: ON LSC Fc 105 Hz Gain -4.2 dB Q 0.70\nFilter 2: ON PK Fc 143 Hz Gain -5.2 dB Q 1.10\nFilter 3: OFF PK Fc 1 Hz Gain 1 dB Q 1\nFilter 4: ON PK Fc x Hz Gain NaN dB Q 1\nFilter 5: ON HP Fc 30 Hz",
        );
        let is = |shape, hz, db, q| Filter { shape, hz, db, q };
        assert_eq!(f, [is(Shape::Low, 105.0, -4.2, 0.7), is(Shape::Peak, 143.0, -5.2, 1.1), is(Shape::LowCut, 30.0, 0.0, 0.71)]);
    }

    /// cargo test -- --ignored headphones_live
    #[test]
    #[ignore]
    fn headphones_live() {
        let all = models(&fetch(&format!("{AUTOEQ}README.md")).unwrap());
        assert!(all.len() > 4000, "{}", all.len());
        for q in ["wh-1000xm4", "airpods pro 2", "1more aero anc on", "allen & heath"] {
            let h = profile(&all[find(&all, q)[0]]).unwrap();
            println!("{} by {}: {} filters", h.name, h.by, h.filters.len());
            assert!(h.filters.len() >= 5);
        }
    }
}
