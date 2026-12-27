//! The equalizer: ten bands and a correction for your headphones (measured by others, collected by AutoEq), run on the
//! samples as they're played, so a change is heard at once. And its window.

use super::*;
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
}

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

impl Filter {
    /// b0, b1, b2, a1, a2, from Robert Bristow-Johnson's Audio EQ Cookbook.
    fn coefficients(&self, rate: f64) -> [f64; 5] {
        let hz = self.hz as f64;
        if hz >= rate * 0.49 || self.db == 0.0 {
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
        (10.0 * (power(b0, b1, b2) / power(1.0, a1, a2)).log10()) as f32
    }
}

/// The rate curves are drawn for.
const RATE: f64 = 48000.0;

fn total(filters: &[Filter], hz: f32) -> f32 {
    filters.iter().map(|f| f.at(hz)).sum()
}

/// Filters whose sum goes through every band's gain. Neighbours reach into each other, so left alone, bands raised
/// together would come out higher than they're set.
fn through(gains: &Gains) -> [Filter; 10] {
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

const MAX: usize = 26;
const CHANNELS: usize = 8;

/// Everything done to the sound, as the audio callback takes it over.
#[derive(Clone, Copy)]
struct Chain {
    filters: [Filter; MAX],
    n: usize,
    /// Turned down by as much as the loudest part is turned up, so nothing clips.
    volume: f32,
}

const NONE: Filter = Filter { shape: Shape::Peak, hz: 1000.0, db: 0.0, q: 1.0 };
static WANTED: Mutex<Chain> = Mutex::new(Chain { filters: [NONE; MAX], n: 0, volume: 1.0 });
static CHANGES: AtomicU64 = AtomicU64::new(0);

fn filters(s: &Settings) -> Vec<Filter> {
    if !s.eq_on() {
        return vec![];
    }
    let bands = through(&s.gains()).into_iter().filter(|f| f.db != 0.0);
    bands.chain(s.headphones.iter().flat_map(|h| h.filters.iter().copied())).take(MAX).collect()
}

/// Everything that plays sounds like this from now on. `bare`: as it was, but no louder, to compare the two fairly.
pub fn apply(s: &Settings, bare: bool) {
    let list = filters(s);
    let loudest = sweep(160).map(|hz| total(&list, hz)).fold(0.0, f32::max);
    let mut chain = Chain { filters: [NONE; MAX], n: if bare { 0 } else { list.len() }, volume: 10f32.powf(-loudest / 20.0) };
    chain.filters[..list.len()].copy_from_slice(&list);
    *WANTED.lock().unwrap() = chain;
    CHANGES.fetch_add(1, Relaxed);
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
}

impl Voice {
    pub fn new(rate: u32) -> Self {
        let run = Run { n: 0, by: [[0.0; 5]; MAX], kept: [[[0.0; 2]; CHANNELS]; MAX], volume: 1.0 };
        Self { seen: 0, now: run, before: run, fade: 0, rate }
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

    pub fn sample(&mut self, c: usize, v: f32) -> f32 {
        if c >= CHANNELS {
            return v;
        }
        let new = self.now.sample(c, v);
        if self.fade == 0 {
            return new;
        }
        let old = self.before.sample(c, v);
        new + (old - new) * self.fade as f32 / self.over() as f32
    }

    /// After each frame.
    pub fn step(&mut self) {
        self.fade = self.fade.saturating_sub(1);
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
            _ => return None,
        };
        Some(Filter { shape, hz: after("Fc")?.clamp(10.0, 24000.0), db: after("Gain")?.clamp(-24.0, 24.0), q: after("Q")?.clamp(0.1, 20.0) })
    };
    text.lines().filter_map(line).take(MAX - BANDS.len()).collect()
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
    if let Some(m) = kept().filter(|_| fresh) {
        return Ok(m);
    }
    match fetch(&format!("{AUTOEQ}README.md")) {
        Ok(text) if !models(&text).is_empty() => {
            let _ = std::fs::write(&file, &text);
            Ok(models(&text))
        }
        Ok(_) => kept().ok_or("AutoEq's list couldn't be read".into()),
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
fn find<'a>(all: &'a [Model], q: &str) -> Vec<&'a Model> {
    let plain = |s: &str| s.to_lowercase().replace(['-', '_'], "");
    let q = plain(q);
    let words: Vec<&str> = q.split_whitespace().collect();
    if words.is_empty() {
        return vec![];
    }
    let mut hits: Vec<(bool, usize, &Model)> = all
        .iter()
        .filter_map(|m| {
            let name = plain(&m.name);
            words.iter().all(|w| name.contains(w)).then(|| (!name.split_whitespace().any(|n| n.starts_with(words[0])), name.len(), m))
        })
        .collect();
    hits.sort_by_key(|h| (h.0, h.1));
    hits.into_iter().map(|h| h.2).collect()
}

/// What the equalizer's window remembers while it's open.
#[derive(Default)]
pub struct Desk {
    pub open: bool,
    query: String,
    models: Option<Result<Vec<Model>, String>>,
    /// The name being given to a new preset
    naming: Option<String>,
    /// The bars behind the curve, falling slower than they rise
    bars: Vec<f32>,
    bare: bool,
    /// Not saved yet
    changed: bool,
}

pub enum News {
    Models(Result<Vec<Model>, String>),
    Profile(Result<Headphones, String>),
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
        if self.desk.models.is_none() {
            self.spawn("headphones", || Msg::Eq(News::Models(all_models())));
        }
    }

    pub(crate) fn eq_news(&mut self, news: News) {
        self.busy.remove("headphones");
        match news {
            News::Models(m) => self.desk.models = Some(m),
            News::Profile(Err(e)) => self.toast(e),
            News::Profile(Ok(h)) => {
                self.desk.query.clear();
                let s = &mut self.lib.settings;
                s.turn_eq(true);
                s.headphones = Some(h);
                apply(s, false);
                self.lib.save();
            }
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
        let engine = self.engine.as_ref().ok().filter(|e| e.active() && !e.paused());
        let engine = self.sound().or(engine);
        let heard = engine.map(|e| spectrum(&e.scope().0, e.scope().1, BARS)).unwrap_or(vec![0.0; BARS]);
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
                        self.desk.bare = hold.is_pointer_button_down_on();
                    }
                });
            });
            ui.add_space(16.0);
            self.eq_graph(ui);
            ui.add_space(16.0);
            self.eq_presets(ui);
            ui.add_space(24.0);
            self.eq_headphones(ui);
        });
        if self.lib.settings != before || self.desk.bare != bare {
            apply(&self.lib.settings, self.desk.bare);
        }
        if self.lib.settings != before {
            self.desk.changed = true;
        }
        if out || close {
            self.desk.open = false;
            if self.desk.bare {
                self.desk.bare = false;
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
        for (i, hz) in BANDS.into_iter().enumerate() {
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

        let bands = through(&gains);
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
        for (i, hz) in BANDS.into_iter().enumerate() {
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

    fn eq_presets(&mut self, ui: &mut Ui) {
        let s = &mut self.lib.settings;
        let (on, gains) = (s.eq_on(), s.gains());
        let mut drop = None;
        let mut known = false;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            let mut pick = None;
            for (name, g) in PRESETS {
                known |= g == gains;
                if chip(ui, name, on && g == gains) {
                    pick = Some(g);
                }
            }
            for (name, g) in &s.eq_saved {
                known |= *g == gains;
                if chip(ui, name, on && *g == gains) {
                    pick = Some(*g);
                }
                if *g == gains && icon_btn(ui, icon::TRASH, None, 34.0).on_hover_text(format!("Delete {name}")).clicked() {
                    drop = Some(name.clone());
                }
            }
            if let Some(g) = pick {
                s.set_gains(g);
            }
            if let Some(name) = drop {
                s.eq_saved.remove(&name);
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
                    s.eq_saved.insert(name, gains);
                    self.desk.naming = None;
                }
            } else if icon_btn(ui, icon::PLUS, None, 34.0).on_hover_text("Save as a preset").clicked() {
                self.desk.naming = Some(String::new());
            }
        });
    }

    fn eq_headphones(&mut self, ui: &mut Ui) {
        ui.label(RichText::new("Headphones").font(FontId::new(15.0, semibold())).color(TEXT));
        ui.add_space(8.0);
        if let Some(h) = self.lib.settings.headphones.clone() {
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
        ui.add(input(&mut self.desk.query, &format!("{}  Find yours by its model", icon::HEADPHONES), ui.available_width(), 14.0));
        let q = self.desk.query.trim().to_owned();
        if q.is_empty() {
            return;
        }
        ui.add_space(8.0);
        let mut pick = None;
        match &self.desk.models {
            None => {
                ui.label(RichText::new("Getting the list").size(13.0).color(MUTED));
            }
            Some(Err(e)) => {
                ui.label(RichText::new(e).size(13.0).color(MUTED));
            }
            Some(Ok(all)) => {
                let hits = find(all, &q);
                if hits.is_empty() {
                    ui.label(RichText::new("AutoEq doesn't have these").size(13.0).color(MUTED));
                }
                egui::ScrollArea::vertical().max_height(180.0).show_rows(ui, 36.0, hits.len(), |ui, rows| {
                    for m in &hits[rows] {
                        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
                        let h = ui.ctx().animate_bool_with_time(resp.id, resp.hovered() || resp.has_focus(), 0.15);
                        let p = ui.painter();
                        p.rect_filled(r, 8, white((13.0 * h) as u8));
                        let by = p.layout_no_wrap(m.by(), FontId::proportional(12.5), MUTED);
                        text(p, r.min + vec2(12.0, 8.0), &m.name, 14.0, TEXT, r.width() - by.size().x - 44.0, FontFamily::Proportional);
                        p.galley(pos2(r.right() - 12.0 - by.size().x, r.center().y - by.size().y / 2.0), by, MUTED);
                        resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &m.name));
                        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                            pick = Some((*m).clone());
                        }
                    }
                });
            }
        }
        if let Some(m) = pick {
            self.spawn("headphones", move || Msg::Eq(News::Profile(profile(&m))));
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
            let out = v.sample(0, s);
            v.step();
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
            let out = v.sample(0, (std::f32::consts::TAU * 100.0 * i as f32 / 48000.0).sin() * 0.3);
            v.step();
            most = most.max((out - last).abs());
            last = out;
        }
        // a 100 Hz tone this loud moves 0.004 a sample by itself
        assert!(most < 0.008, "{most}");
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
        let names = |q| find(&all, q).iter().map(|m| m.name.as_str()).collect::<Vec<_>>();
        assert_eq!(names("wh1000xm4"), ["Sony WH-1000XM4", "Sony WH-1000XM4 (worn)"]);
        assert_eq!(names("aero 1more"), ["1MORE Aero (ANC On)"]);
        assert!(names("").is_empty());

        let f = parametric(
            "Preamp: -6.1 dB\nFilter 1: ON LSC Fc 105 Hz Gain -4.2 dB Q 0.70\nFilter 2: ON PK Fc 143 Hz Gain -5.2 dB Q 1.10\nFilter 3: OFF PK Fc 1 Hz Gain 1 dB Q 1\nFilter 4: ON PK Fc x Hz Gain NaN dB Q 1",
        );
        assert_eq!(f, [Filter { shape: Shape::Low, hz: 105.0, db: -4.2, q: 0.7 }, Filter { shape: Shape::Peak, hz: 143.0, db: -5.2, q: 1.1 }]);
    }

    /// cargo test -- --ignored headphones_live
    #[test]
    #[ignore]
    fn headphones_live() {
        let all = models(&fetch(&format!("{AUTOEQ}README.md")).unwrap());
        assert!(all.len() > 4000, "{}", all.len());
        for q in ["wh-1000xm4", "airpods pro 2", "1more aero anc on", "allen & heath"] {
            let h = profile(find(&all, q)[0]).unwrap();
            println!("{} by {}: {} filters", h.name, h.by, h.filters.len());
            assert!(h.filters.len() >= 5);
        }
    }
}
