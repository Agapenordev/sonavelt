//! Artwork: YouTube thumbnails, cover art of local files (embedded, in their folder, or Deezer's), radio station logos.
//! A worker pool fetches, decodes and keeps a small disk cache; the UI thread turns results
//! into textures and a 4x4 color grid that drives the aura background. Thumbnails are small
//! and least-recently-seen ones are dropped, so memory stays flat however much you browse.

use crate::library::{Source, Track};
use crate::outside::OUTSIDE;
use eframe::egui::{self, Color32, Rect, TextureHandle, pos2};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, sync_channel};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime};

const BLUR: u32 = 32;

pub struct Art {
    pub tex: TextureHandle,
    /// See-through background (a cut-out logo): drawn fitted on a tile.
    pub clear: bool,
    /// 32×32 blurred copy for the blurred-cover background.
    pub blur: TextureHandle,
    pub aspect: f32,
    /// When it was ready, so it can fade in instead of popping up
    pub since: f64,
    pub grid: [Color32; 16],
    pub accent: Color32,
}

enum Slot {
    Loading,
    Ready(Art, u64),
    /// When it last failed and how often: a network blip must not leave a stand-in for the whole session.
    Failed(Instant, u32),
}

impl Slot {
    fn bytes(&self) -> usize {
        match self {
            Self::Ready(a, _) => a.tex.byte_size() + a.blur.byte_size(),
            _ => 0,
        }
    }
}

type Job = (String, Track, u32);
/// A loaded image, with its 32×32 blurred copy and 4×4 color grid already made off the UI thread.
type Done = (String, Option<(image::RgbaImage, image::RgbaImage, [Color32; 16], bool)>);

const THUMB: u32 = 480;
/// The largest cover YouTube keeps of a video.
const HI: u32 = 1280;
/// The largest a station's logo is kept.
const LOGO: u32 = 640;
/// A logo whose shorter side has this many pixels is sharp on a card; for a smaller one a larger copy is looked for.
const SHARP: u32 = 300;
/// A channel's round face, drawn small; its page asks for the sharp one.
const FACE: u32 = 128;
/// Bytes of textures kept, about 120 video stills. What's on screen stays, however much that is.
const ROOM: usize = 64 << 20;
/// Bump to invalidate every cached image (older versions cached wrong fallback logos).
const ART_DIR: &str = "art-v9";
/// The disk cache is trimmed to this at startup.
const DISK: u64 = 256 << 20;

/// Whether covers your files don't have are looked up on Deezer (Settings > General).
static FIND_COVERS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn art_dir() -> PathBuf {
    dirs::cache_dir().unwrap_or_default().join("sonavelt").join(ART_DIR)
}

/// What's to be loaded: the last asked for first, since that's what you're looking at.
#[derive(Default)]
struct Jobs(Mutex<(VecDeque<Job>, bool)>, Condvar);

impl Jobs {
    /// None once the window they were for is gone.
    fn next(&self) -> Option<Job> {
        let mut jobs = self.1.wait_while(self.0.lock().unwrap(), |(jobs, over)| jobs.is_empty() && !*over).unwrap();
        if jobs.1 { None } else { jobs.0.pop_back() }
    }
}

impl Drop for ArtCache {
    fn drop(&mut self) {
        self.jobs.0.lock().unwrap().1 = true;
        self.jobs.1.notify_all();
    }
}

pub struct ArtCache {
    map: HashMap<String, Slot>,
    bytes: usize,
    jobs: Arc<Jobs>,
    done: Receiver<Done>,
    frame: u64,
}

impl ArtCache {
    pub fn new(ctx: &egui::Context) -> Self {
        let jobs = Arc::new(Jobs::default());
        // Two frames of uploads. Don't pile up decoded images while the window isn't drawing.
        let (done_tx, done) = sync_channel::<Done>(12);
        // only with a real cache folder: without one the path is relative, and pruning deletes files
        if let Some(dir) = dirs::cache_dir() {
            std::thread::spawn(move || {
                let dir = dir.join("sonavelt");
                for old in ["art", "art-v2", "art-v3", "art-v4", "art-v5", "art-v6", "art-v7", "art-v8"] {
                    let _ = std::fs::remove_dir_all(dir.join(old));
                }
                prune(&dir.join(ART_DIR), DISK);
            });
        }
        // network-bound, so more workers than cores: one slow logo server can't stall the grid
        for _ in 0..12 {
            let (jobs, tx, ctx) = (jobs.clone(), done_tx.clone(), ctx.clone());
            std::thread::Builder::new()
                .stack_size(512 * 1024)
                .spawn(move || {
                    while let Some((key, track, size)) = jobs.next() {
                        let done = load(&key, &track, size).filter(|img| !img.is_empty()).and_then(|img| {
                            let img = if track.is_radio() { fit_logo(&img)? } else { img };
                            // blurred before it is stretched: a bare 12×12 stretched across the window showed creases at every texel
                            let tiny = image::imageops::blur(&image::imageops::resize(&img, BLUR, BLUR, image::imageops::FilterType::Triangle), 3.5);
                            let small = image::imageops::resize(&img, 4, 4, image::imageops::FilterType::Triangle);
                            let grid = std::array::from_fn(|i| {
                                let p = small.get_pixel((i % 4) as u32, (i / 4) as u32);
                                Color32::from_rgb(p[0], p[1], p[2])
                            });
                            // see-through margins (a white background cut away) are trimmed; what is left fills the card,
                            // unless it is a drawn logo with see-through parts of its own, which then sits whole on a tile
                            let img = trim_clear(img);
                            let clear = see_through(&img) > 0.12;
                            Some((img, tiny, grid, clear))
                        });
                        if tx.send((key, done)).is_err() {
                            break;
                        }
                        ctx.request_repaint();
                    }
                })
                .expect("spawn art worker");
        }
        Self { map: HashMap::new(), bytes: 0, jobs, done, frame: 0 }
    }

    /// Thumbnail artwork for a track, queuing a fetch the first time it's asked for.
    pub fn get(&mut self, t: &Track) -> Option<&Art> {
        self.get_sized(t, t.key(), small(t))
    }

    /// Have the thumbnail ready for when it comes into view, after those that are.
    pub fn soon(&mut self, t: &Track) {
        if let std::collections::hash_map::Entry::Vacant(v) = self.map.entry(t.key()) {
            self.jobs.0.lock().unwrap().0.push_front((v.key().clone(), t.clone(), small(t)));
            self.jobs.1.notify_one();
            v.insert(Slot::Loading);
        }
    }

    /// Sharp artwork for big displays; the thumbnail stands in until it arrives.
    pub fn get_hi(&mut self, t: &Track) -> Option<&Art> {
        // a station's larger logo has to look like the one that was found, so that one comes first
        if t.is_radio() && self.short_side(t).is_none_or(|px| px >= SHARP as usize) {
            return self.get(t);
        }
        let (key, size) = (format!("{}#hi", t.key()), if t.is_radio() { LOGO } else { HI });
        if matches!(self.map.get(&key), Some(Slot::Ready(..))) {
            return self.get_sized(t, key, size);
        }
        self.get_sized(t, key, size);
        self.get(t)
    }

    /// Artwork sharp enough to be `px` high: the thumbnail when it is, which most are.
    pub fn sharp(&mut self, t: &Track, px: f32) -> Option<&Art> {
        if self.short_side(t).is_some_and(|have| (have as f32) < px) { self.get_hi(t) } else { self.get(t) }
    }

    /// Pixels on the thumbnail's shorter side, once it has loaded.
    fn short_side(&self, t: &Track) -> Option<usize> {
        match self.map.get(&t.key()) {
            Some(Slot::Ready(a, _)) => {
                let [w, h] = a.tex.size();
                Some(w.min(h))
            }
            _ => None,
        }
    }

    /// Whether covers your files don't have are looked up; turned on, the ones that couldn't be had are asked for again.
    pub fn find_covers(&mut self, on: bool) {
        if !FIND_COVERS.swap(on, std::sync::atomic::Ordering::Relaxed) && on {
            self.map.retain(|_, s| !matches!(s, Slot::Failed(..)));
        }
    }

    /// The artwork couldn't be had: time for a drawn stand-in. Queues a fetch the first time.
    pub fn failed(&mut self, t: &Track) -> bool {
        self.get(t);
        matches!(self.map.get(&t.key()), Some(Slot::Failed(..)))
    }

    fn get_sized(&mut self, t: &Track, key: String, size: u32) -> Option<&Art> {
        let frame = self.frame;
        match self.map.entry(key) {
            std::collections::hash_map::Entry::Vacant(v) => {
                self.jobs.0.lock().unwrap().0.push_back((v.key().clone(), t.clone(), size));
                self.jobs.1.notify_one();
                v.insert(Slot::Loading);
                None
            }
            std::collections::hash_map::Entry::Occupied(mut o) => {
                if let Slot::Failed(at, times) = o.get_mut()
                    && at.elapsed() >= retry_after(*times)
                {
                    *at = Instant::now();
                    self.jobs.0.lock().unwrap().0.push_back((o.key().clone(), t.clone(), size));
                    self.jobs.1.notify_one();
                }
                match o.into_mut() {
                    Slot::Ready(a, used) => {
                        *used = frame;
                        Some(a)
                    }
                    _ => None,
                }
            }
        }
    }

    pub fn poll(&mut self, ctx: &egui::Context) {
        self.frame += 1;
        // forget the least recently drawn; they reload from the disk cache if seen again
        if self.bytes > ROOM {
            let ready = self.map.iter().filter_map(|(k, s)| if let Slot::Ready(_, used) = s { Some((*used, s.bytes(), k)) } else { None });
            for k in excess(ready.collect(), ROOM, self.frame.saturating_sub(2)) {
                if let Some(removed) = self.map.remove(&k) {
                    self.bytes -= removed.bytes();
                }
            }
        }
        let now = ctx.input(|i| i.time);
        // a few uploads per frame: a page full of new covers fills in over a few frames instead of freezing one
        for n in 0.. {
            let Ok((key, done)) = self.done.try_recv() else { break };
            if n == 5 {
                ctx.request_repaint(); // the rest next frame
            }
            let slot = match done {
                Some((img, tiny, grid, clear)) => {
                    let size = [img.width() as usize, img.height() as usize];
                    // a sharp one takes the place of its thumbnail, already on screen: it doesn't fade in again
                    let small = key.strip_suffix("#hi");
                    let since = small.and_then(|k| self.map.get(k)).map_or(now, |s| if let Slot::Ready(a, _) = s { a.since } else { now });
                    // drawn at a third of its size it would shimmer without the steps in between
                    let options = egui::TextureOptions { mipmap_mode: small.map(|_| egui::TextureFilter::Linear), ..egui::TextureOptions::LINEAR };
                    let tex = ctx.load_texture(&key, egui::ColorImage::from_rgba_unmultiplied(size, &img), options);
                    let blur = ctx.load_texture(
                        format!("{key}#blur"),
                        egui::ColorImage::from_rgba_unmultiplied([BLUR as usize; 2], &tiny),
                        egui::TextureOptions::LINEAR,
                    );
                    Slot::Ready(Art { tex, clear, blur, aspect: size[0] as f32 / size[1] as f32, since, accent: accent_of(&grid), grid }, self.frame)
                }
                None => Slot::Failed(Instant::now(), if let Some(Slot::Failed(_, times)) = self.map.get(&key) { times + 1 } else { 0 }),
            };
            self.bytes += slot.bytes();
            if let Some(previous) = self.map.insert(key, slot) {
                self.bytes -= previous.bytes();
            }
            if n == 5 {
                break;
            }
        }
    }
}

fn small(t: &Track) -> u32 {
    if matches!(&t.source, Source::YouTube(id) if id.starts_with("channel:")) { FACE } else { THUMB }
}

/// How long after failing for the first, second... time a picture is asked for again: a minute, 4, 16, then every hour,
/// since one that is gone stays gone.
fn retry_after(times: u32) -> Duration {
    Duration::from_secs(60 * 4u64.pow(times.min(3)))
}

/// Which files to delete, last used longest ago first, so the rest fit in `max` bytes.
fn over_budget(mut files: Vec<(SystemTime, u64, PathBuf)>, max: u64) -> Vec<PathBuf> {
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    files.sort();
    let go = files.into_iter().take_while(|(_, len, _)| {
        let over = total > max;
        total = total.saturating_sub(*len);
        over
    });
    go.map(|f| f.2).collect()
}

fn prune(dir: &Path, max: u64) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let files = entries.flatten().filter_map(|e| {
        let meta = e.metadata().ok().filter(|m| m.is_file())?;
        Some((meta.modified().ok()?, meta.len(), e.path()))
    });
    for path in over_budget(files.collect(), max) {
        let _ = std::fs::remove_file(path);
    }
}

/// Marks a cached picture as used, once a week at most, so `prune` drops the ones nobody looks at.
fn used(file: &Path) {
    if let Ok(f) = std::fs::File::options().append(true).open(file)
        && f.metadata().and_then(|m| m.modified()).is_ok_and(|at| at.elapsed().is_ok_and(|age| age.as_secs() > 7 * 86_400))
    {
        let _ = f.set_modified(SystemTime::now());
    }
}

/// Which to forget once `all` (when each was drawn, its bytes, its name) outgrow `room`: the oldest, a quarter more than
/// needed so it isn't every frame's work, and none drawn since `on_screen`.
fn excess(mut all: Vec<(u64, usize, &String)>, room: usize, on_screen: u64) -> Vec<String> {
    let mut bytes: usize = all.iter().map(|a| a.1).sum();
    if bytes <= room {
        return vec![];
    }
    all.sort();
    let old = all.into_iter().take_while(|(used, size, _)| {
        let go = bytes > room * 3 / 4 && *used < on_screen;
        bytes = bytes.saturating_sub(*size);
        go
    });
    old.map(|a| a.2.clone()).collect()
}

/// Fill the disk cache with these tracks' artwork, a few at a time, without making textures:
/// pages opened later find their pictures ready.
pub fn warm_disk(tracks: Vec<Track>) {
    let next = Mutex::new(tracks.into_iter());
    std::thread::scope(|s| {
        for _ in 0..6 {
            s.spawn(|| {
                while let Some(t) = { next.lock().unwrap().next() } {
                    load(&t.key(), &t, THUMB);
                }
            });
        }
    });
}

/// A station logo made to fill its square tile: plain margins trimmed, then centered with a small even
/// margin on its own background color, or for a see-through logo on a tile that suits its colors.
/// A picture that runs to its edges stays as it is. Applied after loading, so cached logos benefit too.
/// `None` for a blank image.
fn fit_logo(img: &image::RgbaImage) -> Option<image::RgbaImage> {
    fit(img, true)
}

fn fit(img: &image::RgbaImage, knock: bool) -> Option<image::RgbaImage> {
    let (w, h) = img.dimensions();
    // a tiny icon blown up, a smudge, or a website builder's own icon: the drawn station cover looks better
    if w.max(h) < 48 || detail(img) < 0.006 || generic_icon(img) {
        return None;
    }
    let mut border = Vec::with_capacity(2 * (w + h) as usize);
    for x in 0..w {
        border.extend([img[(x, 0)], img[(x, h - 1)]]);
    }
    for y in 0..h {
        border.extend([img[(0, y)], img[(w - 1, y)]]);
    }
    let clear = |p: &image::Rgba<u8>| p[3] < 40;
    let distance = |a: &image::Rgba<u8>, b: &image::Rgba<u8>| (0..3).map(|c| a[c].abs_diff(b[c])).max().unwrap();
    let n_clear = border.iter().filter(|p| clear(p)).count();
    // the background: see-through, or the color most of the border shares
    let bg = if n_clear * 2 >= border.len() {
        None
    } else {
        let samples =
            [img[(0, 0)], img[(w - 1, 0)], img[(0, h - 1)], img[(w - 1, h - 1)], img[(w / 2, 0)], img[(w / 2, h - 1)], img[(0, h / 2)], img[(w - 1, h / 2)]];
        let share = |c: &image::Rgba<u8>| border.iter().filter(|p| !clear(p) && distance(p, c) <= 24).count();
        let best = samples.into_iter().filter(|c| !clear(c)).max_by_key(share)?;
        if share(&best) * 10 < border.len() * 6 {
            // a picture to its edges: square ones fill as they are, others sit on their average edge color
            if w * 10 <= h * 12 && h * 10 <= w * 12 {
                return Some(img.clone());
            }
            let avg = |c: usize| (border.iter().map(|p| p[c] as u32).sum::<u32>() / border.len() as u32) as u8;
            return Some(square_on(img, image::Rgba([avg(0), avg(1), avg(2), 255]), 0.0));
        }
        Some(best)
    };
    // a white square glares in a dark window: the mark comes off its white and goes on a tile of its own
    if let Some(b) = bg.filter(|b| knock && b[0].min(b[1]).min(b[2]) >= 225 && b[0].max(b[1]).max(b[2]) - b[0].min(b[1]).min(b[2]) <= 20) {
        return fit(&knock_out(img, b), false);
    }
    let content = |p: &image::Rgba<u8>| !clear(p) && bg.is_none_or(|b| distance(p, &b) > 32);
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
    for (x, y, p) in img.enumerate_pixels() {
        if content(p) {
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
        }
    }
    if x0 > x1 {
        return None;
    }
    let tile = match bg {
        Some(b) => image::Rgba([b[0], b[1], b[2], 255]),
        None => {
            // dark marks go on a light tile, light and colorful ones on a dark one
            let (mut sum, mut weight) = (0.0, 0.0);
            for p in img.pixels().filter(|p| content(p)) {
                let a = p[3] as f32 / 255.0;
                sum += a * (0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32) / 255.0;
                weight += a;
            }
            if sum / weight < 0.35 { image::Rgba([216, 216, 210, 255]) } else { image::Rgba([24, 24, 28, 255]) }
        }
    };
    let trimmed = image::imageops::crop_imm(img, x0, y0, x1 - x0 + 1, y1 - y0 + 1).to_image();
    let full = x0 == 0 && y0 == 0 && x1 + 1 == w && y1 + 1 == h;
    Some(square_on(&trimmed, tile, if full { 0.0 } else { 0.06 }))
}

/// The background around a logo made see-through, from the edges in, so the same color inside the
/// mark stays. Edge pixels, a blend of mark and background, keep the mark's part.
fn knock_out(img: &image::RgbaImage, bg: image::Rgba<u8>) -> image::RgbaImage {
    let (w, h) = img.dimensions();
    let mut out = img.clone();
    let mut seen = vec![false; (w * h) as usize];
    let mut stack: Vec<(u32, u32)> = (0..w).flat_map(|x| [(x, 0), (x, h - 1)]).chain((0..h).flat_map(|y| [(0, y), (w - 1, y)])).collect();
    while let Some((x, y)) = stack.pop() {
        let i = (y * w + x) as usize;
        if std::mem::replace(&mut seen[i], true) {
            continue;
        }
        let p = img[(x, y)];
        let d = (0..3).map(|c| p[c].abs_diff(bg[c])).max().unwrap() as f32;
        if d > 96.0 {
            continue;
        }
        let a = ((d - 24.0) / 72.0).clamp(0.0, 1.0);
        let unmix = |c: usize| if a > 0.0 { ((p[c] as f32 - bg[c] as f32 * (1.0 - a)) / a).clamp(0.0, 255.0) as u8 } else { 0 };
        out.put_pixel(x, y, image::Rgba([unmix(0), unmix(1), unmix(2), (a * p[3] as f32) as u8]));
        // only the background itself carries the fill further
        if d <= 24.0 {
            stack.extend([(x.wrapping_sub(1), y), (x + 1, y), (x, y.wrapping_sub(1)), (x, y + 1)].into_iter().filter(|&(x, y)| x < w && y < h));
        }
    }
    out
}

/// Fingerprints of icons that stand for a website builder, not a station: WordPress (grey and blue), Wix.
const GENERIC_ICONS: [([u64; 4], [u8; 3]); 3] = [
    ([12683772675050960927, 2528825670038911375, 10246610758080660248, 17879268770345364581], [169, 168, 167]),
    ([878210585991315456, 4304378824515918872, 2195575101992479668, 132124272], [96, 121, 237]),
    ([18446744073709551615, 16141956611903848447, 18446700882444935171, 18446744073709551615], [230, 230, 230]),
];

/// A 16×16 fingerprint of an image's light and dark, and its average color, the same for any size of
/// the same picture. See-through parts count as white, so a logo reads the same on any background.
fn fingerprint(img: &image::RgbaImage) -> ([u64; 4], [u8; 3]) {
    let small = image::imageops::resize(img, 16, 16, image::imageops::FilterType::Triangle);
    let flat: Vec<[u32; 3]> = small.pixels().map(|p| std::array::from_fn(|c| p[c] as u32 * p[3] as u32 / 255 + (255 - p[3] as u32))).collect();
    let lum: Vec<u32> = flat.iter().map(|c| c.iter().sum::<u32>() / 3).collect();
    let mean = lum.iter().sum::<u32>() / 256;
    let mut hash = [0u64; 4];
    for (i, &l) in lum.iter().enumerate() {
        if l > mean {
            hash[i / 64] |= 1 << (i % 64);
        }
    }
    (hash, std::array::from_fn(|c| (flat.iter().map(|p| p[c]).sum::<u32>() / 256) as u8))
}

fn generic_icon(img: &image::RgbaImage) -> bool {
    let (hash, color) = fingerprint(img);
    GENERIC_ICONS.iter().any(|(h, c)| {
        let bits: u32 = (0..4).map(|i| (hash[i] ^ h[i]).count_ones()).sum();
        bits <= 16 && (0..3).all(|i| color[i].abs_diff(c[i]) <= 12)
    })
}

/// How much fine detail an image holds: the share of its pixels that change a lot when it is shrunk
/// to a small thumbnail and blown back up. A tiny icon stretched to a big size has almost none.
fn detail(img: &image::RgbaImage) -> f32 {
    let (w, h) = img.dimensions();
    let small = image::imageops::resize(img, 28, 28, image::imageops::FilterType::Triangle);
    let back = image::imageops::resize(&small, w, h, image::imageops::FilterType::Triangle);
    let changed = img
        .pixels()
        .zip(back.pixels())
        .filter(|(a, b)| (0..4).any(|c| (a[c] as u32 * a[3] as u32 / 255).abs_diff(b[c] as u32 * b[3] as u32 / 255) > 48 || a[3].abs_diff(b[3]) > 48))
        .count();
    changed as f32 / (w * h) as f32
}

/// `img` centered on a square of `tile`, with `margin` (a fraction of its longer side) all round.
fn square_on(img: &image::RgbaImage, tile: image::Rgba<u8>, margin: f32) -> image::RgbaImage {
    let (w, h) = img.dimensions();
    let long = w.max(h);
    let side = long + 2 * (long as f32 * margin).ceil() as u32;
    let mut out = image::RgbaImage::from_pixel(side, side, tile);
    image::imageops::overlay(&mut out, img, ((side - w) / 2).into(), ((side - h) / 2).into());
    out
}

/// Pictures wider or taller than this are made smaller as soon as they are read, one at a time.
const LARGE: u32 = 2048;
/// None are read beyond this: a file of a few KB can say it is any size, and reading it takes the memory for that.
const LARGEST: u32 = 4096;

/// Reads a picture someone else made, never using more memory than one of a sensible size needs.
fn decode(bytes: &[u8]) -> Option<image::DynamicImage> {
    static ONE: Mutex<()> = Mutex::new(());
    let open = || image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok();
    let (w, h) = open()?.into_dimensions().ok()?;
    if w.max(h) > LARGEST {
        return None;
    }
    let _one = (w.max(h) > LARGE).then(|| ONE.lock().unwrap_or_else(|e| e.into_inner()));
    let mut limits = image::Limits::default();
    (limits.max_image_width, limits.max_image_height, limits.max_alloc) = (Some(LARGEST), Some(LARGEST), Some(96 << 20));
    let mut reader = open()?;
    reader.limits(limits);
    let img = reader.decode().ok()?;
    Some(if w.max(h) > LARGE { img.resize(LARGE, LARGE, image::imageops::FilterType::Triangle) } else { img })
}

/// Disk cache first, then the network; the decoded, resized image is cached.
fn load(key: &str, t: &Track, size: u32) -> Option<image::RgbaImage> {
    // kept under a new name since their larger copies are looked for
    let key = if t.is_radio() { format!("{key}#2") } else { key.to_owned() };
    let hash = key.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3));
    let dir = art_dir();
    let file = dir.join(format!("{hash:016x}.png"));
    // a station logo's web address sits next to it, for Discord (see `logo_url`)
    let url_file = file.with_extension("url");
    if let Some(img) = std::fs::read(&file).ok().and_then(|b| decode(&b)) {
        // kept larger by an earlier version
        let img = if img.width().max(img.height()) > size { img.thumbnail(size, size) } else { img }.to_rgba8();
        // a station logo cached before it had to fill its tile (a tiny icon): look again, once
        if !t.is_radio() || fit_logo(&img).is_some() {
            used(&file);
            if let Ok(url) = std::fs::read_to_string(&url_file) {
                LOGO_URLS.lock().unwrap().insert(t.key(), url);
            }
            return Some(img);
        }
        let _ = std::fs::remove_file(&file);
    }
    // a station without a usable logo is remembered for a day, instead of searching for one on every launch
    let none_file = file.with_extension("nologo");
    INTERRUPTED.with(|i| i.set(false));
    let tried = std::fs::metadata(&none_file).and_then(|m| m.modified()).is_ok_and(|at| at.elapsed().is_ok_and(|age| age.as_secs() < 86_400));
    if tried {
        return None;
    }
    let Some((img, keep)) = fetch(t, size) else {
        if t.is_radio() && !INTERRUPTED.with(|i| i.get()) {
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::fs::write(&none_file, b"");
        }
        return None;
    };
    let img = match &t.source {
        // a channel's dark banner or face has no bars
        Source::YouTube(id) if id.starts_with("channel:") => img,
        Source::YouTube(id) if id.starts_with("video:") => crop_wide(img),
        _ => crop_letterbox(img),
    };
    let img = if img.width().max(img.height()) > size { img.resize(size, size, image::imageops::FilterType::Triangle) } else { img }.to_rgba8();
    if t.is_radio() && fit_logo(&img).is_none() {
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(&none_file, b"");
        return None;
    }
    // a stand-in (a site icon because the real logo didn't load) is not cached: retry next launch
    if keep {
        let _ = std::fs::create_dir_all(&dir);
        // large covers as JPEG, a tenth of the size; whichever it is, it is read by its content
        let _ = if size > THUMB && !t.is_radio() {
            let mut jpeg = Vec::new();
            let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 92);
            image::DynamicImage::from(img.clone())
                .to_rgb8()
                .write_with_encoder(encoder)
                .map_err(std::io::Error::other)
                .and_then(|_| std::fs::write(&file, jpeg))
        } else {
            img.save(&file).map_err(std::io::Error::other)
        };
        if let Some(url) = logo_url(t) {
            let _ = std::fs::write(&url_file, url);
        }
    }
    Some(img)
}

/// The picture, and whether it is the real artwork (worth caching) rather than a stand-in.
fn fetch(t: &Track, size: u32) -> Option<(image::DynamicImage, bool)> {
    let get = |url: &str| -> Option<image::DynamicImage> {
        // some logo servers are slow but fine; give them time before falling back
        let resp = crate::sources::WEB.get(url).set("User-Agent", "Mozilla/5.0 sonavelt/0.1").timeout(std::time::Duration::from_secs(10)).call().ok()?;
        let mut v = Vec::new();
        std::io::Read::read_to_end(&mut std::io::Read::take(resp.into_reader(), 8 << 20), &mut v).ok()?;
        // some servers answer 200 with an HTML error page
        decode(&v)
    };
    let real = |img| (img, true);
    // Deezer has every size; a card doesn't need the largest
    let sized = |url: &str| if size > THUMB { url.to_owned() } else { url.replace("/1000x1000-", "/500x500-") };
    // a picture that isn't a song's own, such as an artist's photo
    if !t.is_radio()
        && let Some(url) = t.art.as_deref().filter(|a| a.starts_with("https://"))
    {
        return get(&sized(url)).map(real);
    }
    match &t.source {
        // not every video has the larger ones
        Source::YouTube(id) => {
            let id = id.strip_prefix("video:").unwrap_or(id);
            let names: &[&str] = if size > THUMB { &["maxresdefault", "sddefault", "hqdefault"] } else { &["sddefault", "hqdefault"] };
            names.iter().find_map(|n| get(&format!("https://i.ytimg.com/vi/{id}/{n}.jpg"))).map(real)
        }
        Source::Radio(_) if size > THUMB => larger_logo(t),
        Source::Radio(stream) => station_logo(t, stream),
        Source::Server(_) => get(&crate::subsonic::cover(t.art.as_deref()?, size)?).map(real),
        Source::Local(p) => {
            let out = crate::sources::tool("ffmpeg")
                .args(["-v", "error", "-i"])
                .arg(p)
                .args([
                    "-an",
                    "-frames:v",
                    "1",
                    "-vf",
                    &format!("scale='min(iw,{LARGE})':'min(ih,{LARGE})':force_original_aspect_ratio=decrease"),
                    "-f",
                    "image2pipe",
                    "-vcodec",
                    "mjpeg",
                    "-",
                ])
                .output();
            let embedded = out.ok().and_then(|out| decode(&out.stdout));
            embedded.or_else(|| folder_cover(p)).or_else(|| online_cover(t).and_then(|url| get(&sized(&url)))).map(real)
        }
    }
}

/// The picture kept beside a song that has none of its own, by the names other players look for, best first.
fn folder_cover(song: &Path) -> Option<image::DynamicImage> {
    const NAMES: [&str; 5] = ["cover", "folder", "front", "album", "albumart"];
    let files = std::fs::read_dir(song.parent()?).ok()?.flatten().map(|e| e.path());
    let rank = |p: &Path| {
        let ext = p.extension()?.to_str()?.to_lowercase();
        let name = p.file_stem()?.to_str()?.to_lowercase();
        ["jpg", "jpeg", "png", "webp"].contains(&ext.as_str()).then(|| NAMES.iter().position(|n| *n == name))?
    };
    let mut found: Vec<(usize, PathBuf)> = files.filter_map(|p| Some((rank(&p)?, p))).collect();
    found.sort();
    // reading stops at 32 MB: a name says nothing about what is in the file
    let read = |p: &Path| {
        let mut v = Vec::new();
        std::io::Read::read_to_end(&mut std::io::Read::take(std::fs::File::open(p).ok()?, 32 << 20), &mut v).ok()?;
        decode(&v)
    };
    found.iter().find_map(|(_, p)| read(p))
}

/// Deezer's cover of the album a file's tags name.
fn online_cover(t: &Track) -> Option<String> {
    let album = t.album.as_deref().filter(|_| FIND_COVERS.load(std::sync::atomic::Ordering::Relaxed))?;
    let artist = crate::discover::song_artist(t);
    if artist.is_empty() {
        return None;
    }
    crate::sources::album_cover(&artist, album).ok()?
}

const GOOGLE_ICONS: &str = "https://www.google.com/s2/favicons?domain=";

/// A social network or link page: its icon is the network's logo (Facebook's "f"), not the station's.
fn social(url: &str) -> bool {
    const SITES: &[&str] = &[
        "facebook.com",
        "instagram.com",
        "twitter.com",
        "x.com",
        "youtube.com",
        "vk.com",
        "t.me",
        "linktr.ee",
        "tiktok.com",
        "soundcloud.com",
        "mixcloud.com",
    ];
    let host = url.split("://").nth(1).unwrap_or(url).split(['/', ':', '?']).next().unwrap_or("").to_lowercase();
    SITES.iter().any(|s| host == *s || host.ends_with(&format!(".{s}")))
}

/// laut.fm hosts thousands of small stations; radio-browser rarely has their logo, laut.fm's own API does.
fn laut_fm_logo(stream: &str) -> Option<String> {
    let rest = stream.split("://").nth(1)?;
    let (host, path) = rest.split_once('/')?;
    if !host.ends_with("laut.fm") {
        return None;
    }
    let name = path.split(['?', '/']).next().filter(|n| !n.is_empty())?;
    let info: serde_json::Value =
        crate::sources::WEB.get(&format!("https://api.laut.fm/station/{name}")).timeout(std::time::Duration::from_secs(6)).call().ok()?.into_json().ok()?;
    info["images"]["station_640x640"].as_str().map(str::to_string)
}

/// Bytes of a URL and whether they are an image (otherwise: a web page, or an error page).
fn fetch_raw(url: &str) -> Option<(Vec<u8>, bool)> {
    // some logo servers are slow but fine; give them time before falling back
    let resp = match OUTSIDE.get(url).set("User-Agent", "Mozilla/5.0 sonavelt/0.1").timeout(std::time::Duration::from_secs(10)).call() {
        Ok(resp) => resp,
        Err(ureq::Error::Transport(e)) if e.kind() == ureq::ErrorKind::Io => return interrupted(),
        Err(_) => return None,
    };
    let mut v = Vec::new();
    if std::io::Read::read_to_end(&mut std::io::Read::take(resp.into_reader(), 8 << 20), &mut v).is_err() {
        return interrupted();
    }
    let image = image::guess_format(&v).is_ok();
    Some((v, image))
}

thread_local! {
    /// A logo search on this worker was cut short (a timeout, a dropped connection): finding nothing then
    /// doesn't mean the station has no logo.
    static INTERRUPTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn interrupted<T>() -> Option<T> {
    INTERRUPTED.with(|i| i.set(true));
    None
}

/// Big enough to show as a cover rather than a small icon on a tile.
fn big(img: &image::DynamicImage) -> bool {
    img.width().min(img.height()) >= 96
}

/// Where each station's logo was found, by track key: Discord shows pictures by web address.
static LOGO_URLS: std::sync::LazyLock<Mutex<HashMap<String, String>>> = std::sync::LazyLock::new(Default::default);

/// The web address of the logo Sonavelt shows for this station, once it has loaded.
pub fn logo_url(t: &Track) -> Option<String> {
    LOGO_URLS.lock().unwrap().get(&t.key()).cloned()
}

/// A station's logo, best first: the listed logo, then one found on the station's website,
/// then any small real icon, and only then Google's favicon for the site.
fn station_logo(t: &Track, stream: &str) -> Option<(image::DynamicImage, bool)> {
    let found = |img: image::DynamicImage, url: &str, keep: bool| {
        LOGO_URLS.lock().unwrap().insert(t.key(), url.to_string());
        Some((img, keep))
    };
    let mut small: Option<(image::DynamicImage, String)> = None;
    let mut keep = |bytes: Vec<u8>, url: &str| -> Option<(image::DynamicImage, bool)> {
        let img = decode(&bytes)?;
        if big(&img) {
            return found(img, url, true);
        }
        small.get_or_insert((img, url.to_string()));
        None
    };
    let candidates: Vec<String> = laut_fm_logo(stream)
        .into_iter()
        .chain(
            t.art
                .as_deref()
                .unwrap_or("")
                .split_whitespace()
                // older saves point at Google's icon: look on the station's own site instead
                .map(|c| c.strip_prefix(GOOGLE_ICONS).map_or(c.to_string(), |rest| format!("https://{}/", rest.split('&').next().unwrap_or(rest)))),
        )
        .filter(|c| !social(c))
        .collect();
    for c in &candidates {
        let Some((bytes, image)) = fetch_raw(c) else { continue };
        if image {
            if let Some(logo) = keep(bytes, c) {
                return Some(logo);
            }
            continue;
        }
        for icon in page_icons(&String::from_utf8_lossy(&bytes), c).into_iter().filter(|i| !social(i)) {
            if let Some((bytes, true)) = fetch_raw(&icon)
                && let Some(logo) = keep(bytes, &icon)
            {
                return Some(logo);
            }
        }
    }
    // the same station listed elsewhere often has the logo its own entry lacks
    for c in listed_elsewhere(&t.title) {
        if let Some((bytes, true)) = fetch_raw(&c)
            && let Some(logo) = keep(bytes, &c)
        {
            return Some(logo);
        }
    }
    if let Some((img, url)) = small {
        return found(img, &url, true); // the station's own, just small
    }
    let page = candidates.last().map_or(stream, |c| c.as_str());
    let host = page.split("://").nth(1)?.split(['/', ':', '?']).next()?;
    // a shared image host's icon (Google, Wikimedia, a CDN) isn't the station's
    const SHARED: &[&str] = &[
        "google.",
        "gstatic.",
        "wikimedia.",
        "wikipedia.",
        "tunein.",
        "brightspotcdn.",
        "cloudfront.",
        "akamai",
        "imgur.",
        "githubusercontent.",
        "duckduckgo.",
        "bing.",
    ];
    if SHARED.iter().any(|s| host.contains(s)) || social(page) {
        return None;
    }
    let icon = format!("{GOOGLE_ICONS}{host}&sz=128");
    fetch_raw(&icon).filter(|(_, image)| *image).and_then(|(b, _)| found(decode(&b)?, &icon, true))
}

/// The logo already found for a station, in a larger copy if there is one: from its website, or from another directory.
/// It has to look the same, as another station can have the same name.
fn larger_logo(t: &Track) -> Option<(image::DynamicImage, bool)> {
    let url = logo_url(t)?;
    let short = |i: &image::DynamicImage| i.width().min(i.height());
    let mut best = decode(&fetch_raw(&url)?.0)?;
    let first = fit(&best.to_rgba8(), true)?;
    let origin = url.split('/').take(3).collect::<Vec<_>>().join("/");
    let site = || {
        let Some((html, false)) = fetch_raw(&format!("{origin}/")) else { return vec![] };
        let html = String::from_utf8_lossy(&html);
        let app = app_manifest(&html, &origin).and_then(|m| fetch_raw(&m).map(|(json, _)| manifest_icons(&json, &m)));
        app.unwrap_or_default().into_iter().chain(page_icons(&html, &origin)).collect()
    };
    let mut look = |urls: Vec<String>| {
        for u in urls {
            if let Some((bytes, true)) = fetch_raw(&u)
                && let Some(img) = decode(&bytes).filter(|i| short(i) > short(&best))
                && fit(&img.to_rgba8(), true).is_some_and(|i| alike(&first, &i))
            {
                best = img;
            }
            if short(&best) >= SHARP {
                return true;
            }
        }
        false
    };
    if !look(larger_copies(&url)) && !look(site()) {
        look(listed_elsewhere(&t.title));
    }
    Some((best, true))
}

/// Where the same picture is larger, by its address: TuneIn has each logo in several sizes, and WordPress keeps the
/// original beside its small copies ("logo-180x180.png").
fn larger_copies(url: &str) -> Vec<String> {
    let Some((name, ext)) = url.rsplit_once('.') else { return vec![] };
    if url.contains("tunein.com/")
        && let Some(name) = name.strip_suffix('q')
    {
        return vec![format!("{name}g.{ext}"), format!("{name}d.{ext}")];
    }
    let size = name.rsplit_once('-').filter(|(_, s)| s.split_once('x').is_some_and(|(w, h)| w.parse::<u32>().is_ok() && h.parse::<u32>().is_ok()));
    size.map(|(name, _)| format!("{name}.{ext}")).into_iter().collect()
}

/// Whether two logos are the same picture at different sizes.
fn alike(a: &image::RgbaImage, b: &image::RgbaImage) -> bool {
    let small = |i: &image::RgbaImage| {
        // see-through parts count as the dark they are drawn on
        let i = image::imageops::resize(i, 24, 24, image::imageops::FilterType::Triangle);
        i.pixels().flat_map(|p| [0, 1, 2].map(|c| p[c] as i32 * p[3] as i32 / 255)).collect::<Vec<_>>()
    };
    let (a, b) = (small(a), small(b));
    a.iter().zip(&b).map(|(x, y)| (x - y).abs()).sum::<i32>() / (a.len() as i32) < 18
}

/// Where a website describes itself as an app, often with its logo at 512 px.
fn app_manifest(html: &str, origin: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let at = lower.find("rel=\"manifest\"").or_else(|| lower.find("rel=manifest"))?;
    let start = lower[..at].rfind('<')?;
    let tag = &html[start..start + lower[start..].find('>')?];
    let rest = &tag[tag.to_ascii_lowercase().find("href=")? + 5..];
    let href = rest.trim_start_matches(['"', '\'']).split(['"', '\'', ' ']).next()?;
    Some(beside(href, &format!("{origin}/")))
}

/// The icons in an app's description, largest first.
fn manifest_icons(json: &[u8], base: &str) -> Vec<String> {
    let v: serde_json::Value = serde_json::from_slice(json).unwrap_or_default();
    let icons = v["icons"].as_array().map_or(&[][..], |a| a);
    let size = |i: &serde_json::Value| i["sizes"].as_str().and_then(|s| s.split(['x', 'X']).next()?.parse::<u32>().ok()).unwrap_or(0);
    let mut icons: Vec<(u32, String)> = icons.iter().filter_map(|i| Some((size(i), beside(i["src"].as_str()?, base)))).collect();
    icons.sort_by_key(|(size, _)| std::cmp::Reverse(*size));
    icons.into_iter().map(|(_, url)| url).filter(|u| !u.ends_with(".svg")).take(2).collect()
}

/// `href` as a full address, from the page or file at `base` that names it.
fn beside(href: &str, base: &str) -> String {
    let href = href.trim();
    if href.starts_with("http") {
        href.to_string()
    } else if let Some(rest) = href.strip_prefix("//") {
        format!("https://{rest}")
    } else if let Some(rest) = href.strip_prefix('/') {
        format!("{}/{rest}", base.split('/').take(3).collect::<Vec<_>>().join("/"))
    } else {
        format!("{}/{}", base.rsplit_once('/').map_or(base, |(dir, _)| dir), href.trim_start_matches("./"))
    }
}

/// Logos other directories list for a station of exactly this name: radio-browser's other entries
/// for it, then TuneIn's (its large square version first).
fn listed_elsewhere(name: &str) -> Vec<String> {
    let want = same_name(name);
    if want.len() < 3 {
        return vec![];
    }
    let get = |req: ureq::Request| -> Option<serde_json::Value> { req.timeout(std::time::Duration::from_secs(6)).call().ok()?.into_json().ok() };
    let mut out: Vec<String> = vec![];
    let rb =
        crate::sources::WEB.get("https://de1.api.radio-browser.info/json/stations/search").query("name", name).query("nameExact", "true").query("limit", "20");
    if let Some(list) = get(rb.set("User-Agent", "sonavelt/0.1")).and_then(|v| v.as_array().cloned()) {
        out.extend(list.iter().filter_map(|s| s["favicon"].as_str()).filter(|f| f.starts_with("http")).map(str::to_string));
    }
    let tunein = crate::sources::WEB.get("https://opml.radiotime.com/Search.ashx").query("query", name).query("render", "json");
    if let Some(list) = get(tunein).and_then(|v| v["body"].as_array().cloned()) {
        for s in list.iter().filter(|s| s["item"] == "station" && s["text"].as_str().is_some_and(|n| same_name(n) == want)) {
            if let Some(img) = s["image"].as_str() {
                out.extend([img.replace("logoq.", "logog."), img.to_string()]);
            }
        }
    }
    out.retain(|u| !social(u));
    out.dedup();
    out
}

/// A station name with only its letters and digits, lowercased: "Radio 1 (UK)" and "RADIO 1 UK" match.
fn same_name(name: &str) -> String {
    name.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// Logo URLs a web page offers, best first: apple-touch-icons (largest first), icons of 96 px
/// and up, the share image, and the conventional /apple-touch-icon.png.
fn page_icons(html: &str, base: &str) -> Vec<String> {
    let lower = html.to_ascii_lowercase(); // same byte offsets as `html`
    let origin = base.split('/').take(3).collect::<Vec<_>>().join("/");
    let home = format!("{origin}/");
    let resolve = |href: &str| beside(href, &home);
    let mut found: Vec<(u32, String)> = vec![];
    let mut at = 0;
    while let Some(i) = lower[at..].find('<').map(|i| at + i) {
        let end = lower[i..].find('>').map_or(lower.len(), |e| i + e);
        let (tag, low) = (&html[i..end], &lower[i..end]);
        at = end.max(i + 1);
        let attr = |name: &str| -> Option<String> {
            let start = low.find(&format!(" {name}="))? + name.len() + 2;
            let rest = &tag[start..];
            match rest.chars().next()? {
                q @ ('"' | '\'') => Some(rest[1..].split(q).next()?.to_string()),
                _ => rest.split_whitespace().next().map(str::to_string),
            }
        };
        let size = || attr("sizes").and_then(|s| s.split(['x', 'X']).next()?.parse::<u32>().ok()).unwrap_or(0);
        if low.starts_with("<link") {
            let (rel, Some(href)) = (attr("rel").unwrap_or_default().to_lowercase(), attr("href")) else { continue };
            if href.ends_with(".svg") {
                continue; // can't decode vector logos
            }
            if rel.contains("apple-touch-icon") {
                found.push((10_000 + size().max(180), resolve(&href)));
            } else if rel.contains("icon") && size() >= 96 {
                found.push((5_000 + size(), resolve(&href)));
            }
        } else if low.starts_with("<meta")
            && attr("property").or_else(|| attr("name")).is_some_and(|p| p.eq_ignore_ascii_case("og:image"))
            && let Some(content) = attr("content")
        {
            found.push((1_000, resolve(&content)));
        }
    }
    found.sort_by_key(|(rank, _)| std::cmp::Reverse(*rank));
    let mut urls: Vec<String> = found.into_iter().map(|(_, u)| u).collect();
    urls.push(format!("{origin}/apple-touch-icon.png"));
    urls.dedup();
    urls
}

/// A video's still at 16:9, whole. Its own dark parts stay, unlike `crop_letterbox`: only YouTube's padding goes.
fn crop_wide(i: image::DynamicImage) -> image::DynamicImage {
    let (w, h) = (i.width(), i.height());
    let wide = w * 9 / 16;
    if h > wide { i.crop_imm(0, (h - wide) / 2, w, wide) } else { i }
}

/// Cut black bars off the top and bottom of video thumbnails: YouTube's hqdefault pads 16:9 frames
/// to 4:3, and widescreen videos carry bars inside their own 16:9 frame.
fn crop_letterbox(i: image::DynamicImage) -> image::DynamicImage {
    let (w, h) = (i.width(), i.height());
    // square art is an album cover: a dark one must keep its black edges
    if w * 10 < h * 11 || h < 32 {
        return i;
    }
    let rgb = i.to_rgb8();
    // a bar row is nearly all near-black: JPEG noise isn't pure black, and a channel's logo ("vevo") can sit in the bar
    let dark = |y: u32| (0..w).filter(|&x| rgb.get_pixel(x, y).0.iter().map(|&c| c as u32).sum::<u32>() < 90).count() as u32 * 10 >= w * 9;
    let most = h * 3 / 10;
    let top = (0..most).take_while(|&y| dark(y)).count() as u32;
    let bottom = (0..most).take_while(|&y| dark(h - 1 - y)).count() as u32;
    // bars come in pairs; a dark sky or floor alone is part of the picture
    let bar = top.min(bottom);
    if bar >= h / 20 { i.crop_imm(0, bar, w, h - 2 * bar) } else { i }
}

/// The most colorful cell of the grid, brightened so it reads on dark backgrounds.
fn accent_of(grid: &[Color32; 16]) -> Color32 {
    let best = grid.iter().map(|&c| egui::ecolor::Hsva::from(c)).max_by(|a, b| (a.s * a.v).total_cmp(&(b.s * b.v))).unwrap();
    if best.s < 0.18 {
        return crate::theme::FALLBACK_ACCENT;
    }
    egui::ecolor::Hsva::new(best.h, best.s.clamp(0.45, 0.7), 0.95, 1.0).into()
}

/// Cut away see-through rows and columns around a logo.
fn trim_clear(img: image::RgbaImage) -> image::RgbaImage {
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
    for (x, y, p) in img.enumerate_pixels() {
        if p[3] >= 24 {
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
        }
    }
    if x0 > x1 || (x0 == 0 && y0 == 0 && x1 + 1 == img.width() && y1 + 1 == img.height()) {
        return img;
    }
    image::imageops::crop_imm(&img, x0, y0, x1 - x0 + 1, y1 - y0 + 1).to_image()
}

/// The share of an image's pixels that are mostly see-through.
fn see_through(img: &image::RgbaImage) -> f32 {
    img.pixels().filter(|p| p[3] < 128).count() as f32 / img.pixels().len().max(1) as f32
}

/// UV rect that crops the texture to fill `target` (CSS object-fit: cover).
pub fn cover_uv(aspect: f32, target: Rect) -> Rect {
    let t = target.width() / target.height();
    if aspect > t {
        let w = t / aspect;
        Rect::from_min_max(pos2((1.0 - w) / 2.0, 0.0), pos2((1.0 + w) / 2.0, 1.0))
    } else {
        let h = aspect / t;
        Rect::from_min_max(pos2(0.0, (1.0 - h) / 2.0), pos2(1.0, (1.0 + h) / 2.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_of_any_size_takes_little() {
        let png = |w, h| {
            let mut out = std::io::Cursor::new(vec![]);
            image::RgbImage::new(w, h).write_to(&mut out, image::ImageFormat::Png).unwrap();
            out.into_inner()
        };
        let read = |w, h| decode(&png(w, h)).map(|i| (i.width(), i.height()));
        assert_eq!(read(640, 480), Some((640, 480)));
        assert_eq!(read(4096, 2048), Some((2048, 1024)), "made smaller");
        assert_eq!((read(4097, 1), read(1, 4097)), (None, None));
        assert!(decode(b"<html>").is_none());
    }

    #[test]
    fn the_disk_cache_drops_what_was_used_longest_ago() {
        let dir = std::env::temp_dir().join(format!("sonavelt-art-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (name, days) in [("new", 1), ("old", 30), ("mid", 20)] {
            std::fs::write(dir.join(name), [0; 100]).unwrap();
            let at = SystemTime::now() - Duration::from_secs(days * 86_400);
            std::fs::File::options().append(true).open(dir.join(name)).unwrap().set_modified(at).unwrap();
        }
        used(&dir.join("old"));
        prune(&dir, 300);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 3, "it fits");
        prune(&dir, 250);
        assert!(!dir.join("mid").exists() && dir.join("old").exists() && dir.join("new").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_logo_on_white_comes_off_it() {
        // an orange disc with a white middle, on white
        let mut img = image::RgbaImage::from_pixel(64, 64, image::Rgba([255, 255, 255, 255]));
        for (x, y, p) in img.enumerate_pixels_mut() {
            let d = ((x as f32 - 31.5).powi(2) + (y as f32 - 31.5).powi(2)).sqrt();
            if (10.0..26.0).contains(&d) {
                *p = image::Rgba([250, 140, 20, 255]);
            }
        }
        let cut = knock_out(&img, image::Rgba([255, 255, 255, 255]));
        assert_eq!(cut[(0, 0)][3], 0);
        assert_eq!(cut[(32, 32)], image::Rgba([255, 255, 255, 255]), "white inside the mark stays");
        assert_eq!(cut[(32, 12)][3], 255);
        // and it sits on a dark tile, not a white one
        let fitted = fit_logo(&img).unwrap();
        assert!(fitted[(0, 0)][0] < 60);
    }

    #[test]
    fn see_through_margins_are_trimmed() {
        let mut img = image::RgbaImage::from_pixel(10, 8, image::Rgba([0, 0, 0, 0]));
        for x in 3..7 {
            for y in 2..5 {
                img.put_pixel(x, y, image::Rgba([200, 30, 30, 255]));
            }
        }
        let t = trim_clear(img);
        assert_eq!((t.width(), t.height()), (4, 3));
        // a banner whose white surround was cut away is a solid picture once trimmed: it fills the card
        assert!(see_through(&t) < 0.12);
        let solid = image::RgbaImage::from_pixel(5, 5, image::Rgba([1, 2, 3, 255]));
        assert_eq!(trim_clear(solid).dimensions(), (5, 5));
        // a drawn mark (a ring) keeps its see-through middle: it stays whole on a tile
        let mut ring = image::RgbaImage::from_pixel(9, 9, image::Rgba([0, 0, 0, 0]));
        for i in 0..9 {
            for (x, y) in [(i, 0), (i, 8), (0, i), (8, i)] {
                ring.put_pixel(x, y, image::Rgba([255, 0, 80, 255]));
            }
        }
        assert!(see_through(&trim_clear(ring)) > 0.12);
    }

    #[test]
    fn a_larger_copy_is_found_by_its_address() {
        let one = |u: &str| larger_copies(u).first().cloned().unwrap_or_default();
        assert_eq!(one("http://cdn-radiotime-logos.tunein.com/s297919q.png"), "http://cdn-radiotime-logos.tunein.com/s297919g.png");
        assert_eq!(one("http://cdn-profiles.tunein.com/s34682/images/logoq.jpg?t=157297"), "http://cdn-profiles.tunein.com/s34682/images/logog.jpg?t=157297");
        assert_eq!(one("https://a.example/up/logo_300x300-180x180.jpg"), "https://a.example/up/logo_300x300.jpg");
        assert_eq!(one("https://a.example/apple-touch-icon.png"), "");
    }

    #[test]
    fn a_website_says_where_its_large_icon_is() {
        let html = r#"<head><LINK rel="manifest" href="/static/app.webmanifest"><link rel=icon href=/x.png></head>"#;
        let at = app_manifest(html, "https://a.example").unwrap();
        assert_eq!(at, "https://a.example/static/app.webmanifest");
        let json = br#"{"icons":[{"src":"icon-192.png","sizes":"192x192"},{"src":"/icon-512.png","sizes":"512x512"},{"src":"x.svg","sizes":"any"}]}"#;
        assert_eq!(manifest_icons(json, &at), ["https://a.example/icon-512.png", "https://a.example/static/icon-192.png"]);
        assert!(manifest_icons(b"<html>", &at).is_empty());
    }

    #[test]
    fn only_the_same_logo_is_taken_in_a_larger_size() {
        let logo = |size: u32, dot: [u8; 4]| {
            image::RgbaImage::from_fn(size, size, |x, y| {
                let (x, y) = (x as f32 / size as f32 - 0.5, y as f32 / size as f32 - 0.5);
                image::Rgba(if x * x + y * y < 0.1 { dot } else { [230, 230, 230, 255] })
            })
        };
        assert!(alike(&logo(145, [200, 0, 0, 255]), &logo(600, [200, 0, 0, 255])));
        assert!(!alike(&logo(145, [200, 0, 0, 255]), &logo(600, [0, 0, 60, 255])));
    }

    /// A contact sheet of station logos as the app shows them, to check them one by one:
    /// `SONAVELT_SHEET=/tmp/logos.png cargo test -- --ignored logo_sheet --nocapture`.
    /// Takes the top stations, a few genres and your own saved stations; prints each tile's number and name.
    #[test]
    #[ignore]
    fn logo_sheet() {
        let out = std::env::var("SONAVELT_SHEET").expect("set SONAVELT_SHEET to the PNG to write");
        let lib = crate::library::Library::load();
        let mut stations: Vec<Track> = lib.favorites.iter().chain(&lib.recent).filter(|t| t.is_radio()).cloned().collect();
        for (q, tag) in [("", false), ("pop", true), ("rock", true), ("jazz", true), ("house", true), ("news", true)] {
            stations.extend(crate::sources::radio_search(q, tag).unwrap_or_default());
        }
        let mut seen = std::collections::HashSet::new();
        stations.retain(|t| seen.insert(t.key()));
        let tiles: Vec<(String, Option<image::RgbaImage>)> = std::thread::scope(|s| {
            let jobs: Vec<_> = stations
                .chunks(stations.len().div_ceil(12).max(1))
                .map(|chunk| {
                    s.spawn(move || {
                        chunk
                            .iter()
                            .map(|t| {
                                let raw = load(&t.key(), t, THUMB);
                                let size = raw.as_ref().map_or(String::new(), |i| format!("{}×{}", i.width(), i.height()));
                                (format!("{} {size}", t.title), raw.and_then(|i| fit_logo(&i)))
                            })
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            jobs.into_iter().flat_map(|j| j.join().unwrap()).collect()
        });
        let (cell, cols) = (112u32, 12u32);
        let rows = (tiles.len() as u32).div_ceil(cols);
        let mut sheet = image::RgbaImage::from_pixel(cols * cell, rows * cell, image::Rgba([9, 9, 11, 255]));
        for (i, (name, img)) in tiles.iter().enumerate() {
            let (x, y) = ((i as u32 % cols) * cell + 8, (i as u32 / cols) * cell + 8);
            match img {
                Some(img) => {
                    let small = image::imageops::resize(img, cell - 16, cell - 16, image::imageops::FilterType::Triangle);
                    image::imageops::overlay(&mut sheet, &small, x.into(), y.into());
                    println!("{i:3} {name}");
                }
                None => println!("{i:3} {name}  (no logo)"),
            }
        }
        sheet.save(&out).unwrap();
    }

    #[test]
    fn logos_on_a_plain_background_are_trimmed_and_fill_the_tile() {
        // a colored paper is the station's own: kept (a white one comes off, see below)
        let paper = image::Rgba([250, 214, 90, 255]);
        let ink = image::Rgba([10, 22, 30, 255]);
        let mut img = image::RgbaImage::from_pixel(120, 120, paper);
        for x in 40..80 {
            for y in 40..80 {
                img.put_pixel(x, y, if (x / 4 + y / 4) % 2 == 0 { ink } else { image::Rgba([200, 30, 60, 255]) });
            }
        }
        let out = fit_logo(&img).unwrap();
        // the 40 px mark now takes all but a thin margin of the tile, on its own paper color
        assert_eq!(out.dimensions(), (46, 46));
        assert_eq!(out[(0, 0)], paper);
        assert_eq!(out[(3, 3)], ink);
        assert!(fit_logo(&image::RgbaImage::from_pixel(64, 64, paper)).is_none());
    }

    #[test]
    fn wide_logos_keep_both_ends() {
        let mut img = image::RgbaImage::from_pixel(160, 80, image::Rgba([229, 236, 242, 255]));
        let ink = image::Rgba([20, 114, 107, 255]);
        for x in 10..150 {
            for y in 30..50 {
                img[(x, y)] = if (x / 3) % 2 == 0 { ink } else { image::Rgba([240, 200, 0, 255]) };
            }
        }
        let out = fit_logo(&img).unwrap();
        assert_eq!(out.width(), out.height());
        let row = out.height() / 2;
        // 140 px of mark with a 9 px margin each side: both ends survive; the near-white paper gave way to a
        // dark tile, which suits a bright mark
        let tile = image::Rgba([24, 24, 28, 255]);
        assert_eq!(out.width(), 158);
        assert_eq!(out[(8, row)], tile);
        assert_ne!(out[(9, row)], tile);
        assert_ne!(out[(out.width() - 10, row)], tile);
        assert_eq!(out[(out.width() - 9, row)], tile);
    }

    #[test]
    fn see_through_logos_get_a_tile_that_suits_them() {
        let mark = |c: [u8; 3]| {
            let mut img = image::RgbaImage::new(80, 80);
            for x in 20..60 {
                for y in 20..60 {
                    if (x / 4 + y / 4) % 2 == 0 {
                        img.put_pixel(x, y, image::Rgba([c[0], c[1], c[2], 255]));
                    }
                }
            }
            fit_logo(&img).unwrap()[(0, 0)]
        };
        assert!(mark([0, 0, 0])[0] > 200, "a black mark sits on a light tile");
        assert!(mark([255, 255, 255])[0] < 60, "a white mark sits on a dark tile");
        assert_eq!(mark([0, 0, 0])[3], 255);
    }

    #[test]
    fn pictures_to_the_edge_stay_as_they_are() {
        let busy = |x: u32, y: u32| image::Rgba([((x * 37 + y * 91) % 256) as u8, ((x * 11) % 256) as u8, ((y * 53) % 256) as u8, 255]);
        let photo = image::RgbaImage::from_fn(64, 64, busy);
        assert_eq!(fit_logo(&photo).unwrap(), photo);
        let wide = image::RgbaImage::from_fn(128, 64, busy);
        assert_eq!(fit_logo(&wide).unwrap().dimensions(), (128, 128));
    }

    #[test]
    fn tiny_and_smudged_icons_are_left_out() {
        let tiny = image::RgbaImage::from_fn(32, 32, |x, y| image::Rgba([(x * 8) as u8, (y * 8) as u8, 0, 255]));
        assert!(fit_logo(&tiny).is_none());
        let smudge = image::RgbaImage::from_fn(128, 128, |x, y| image::Rgba([x as u8, y as u8, 120, 255]));
        assert!(fit_logo(&smudge).is_none());
    }

    #[test]
    fn finds_the_best_logo_on_a_station_page() {
        let html = r#"<html><head>
            <link rel="icon" href="/favicon.ico">
            <link rel="icon" type="image/png" sizes="192x192" href="/img/icon-192.png">
            <meta property="og:image" content="https://cdn.example.com/share.jpg">
            <LINK REL="apple-touch-icon" sizes="180x180" HREF="//static.example.com/apple.png">
            <link rel="icon" href="/logo.svg">
        </head></html>"#;
        assert_eq!(
            page_icons(html, "https://radio.example.com/listen"),
            [
                "https://static.example.com/apple.png",
                "https://radio.example.com/img/icon-192.png",
                "https://cdn.example.com/share.jpg",
                "https://radio.example.com/apple-touch-icon.png",
            ]
        );
    }

    #[test]
    fn a_video_s_dark_still_is_whole() {
        let dark = |w, h| crop_wide(image::DynamicImage::new_rgb8(w, h));
        assert_eq!((dark(640, 480).width(), dark(640, 480).height()), (640, 360));
        assert_eq!((dark(1280, 720).width(), dark(1280, 720).height()), (1280, 720));
    }

    #[test]
    fn letterbox_bars_are_cut_even_when_noisy() {
        let mut img = image::RgbImage::from_pixel(480, 360, image::Rgb([200, 120, 60]));
        for y in (0..45).chain(315..360) {
            for x in 0..480 {
                img.put_pixel(x, y, image::Rgb([(x % 3 * 9) as u8, 6, 12])); // dark, not pure black
            }
        }
        let out = crop_letterbox(image::DynamicImage::ImageRgb8(img));
        assert_eq!((out.width(), out.height()), (480, 270));

        // a widescreen video inside a 16:9 frame
        let mut img = image::RgbImage::from_pixel(1280, 720, image::Rgb([200, 120, 60]));
        for y in (0..90).chain(630..720) {
            for x in 0..1280 {
                img.put_pixel(x, y, image::Rgb([3, 3, 3]));
            }
        }
        for y in 660..690 {
            for x in 40..120 {
                img.put_pixel(x, y, image::Rgb([255, 255, 255])); // a channel logo inside the bar
            }
        }
        let out = crop_letterbox(image::DynamicImage::ImageRgb8(img));
        assert_eq!((out.width(), out.height()), (1280, 540));

        // a dark square album cover keeps its edges
        let img = image::RgbImage::from_pixel(500, 500, image::Rgb([2, 2, 2]));
        assert_eq!(crop_letterbox(image::DynamicImage::ImageRgb8(img)).height(), 500);
    }

    #[test]
    fn a_song_without_a_picture_has_its_folders() {
        let dir = std::env::temp_dir().join(format!("sonavelt-folder-cover-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let song = dir.join("a.mp3");
        let picture = |name: &str, side| image::DynamicImage::new_rgb8(side, side).save_with_format(dir.join(name), image::ImageFormat::Png).unwrap();
        picture("booklet.png", 9);
        assert!(folder_cover(&song).is_none());
        picture("Folder.PNG", 7);
        std::fs::write(dir.join("cover.jpg"), "not a picture").unwrap();
        assert_eq!(folder_cover(&song).map(|i| i.width()), Some(7));
        picture("cover.png", 5);
        assert_eq!(folder_cover(&song).map(|i| i.width()), Some(5));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_texture_budget_tracks_uploads_and_replacements() {
        let ctx = egui::Context::default();
        let (tx, done) = sync_channel(1);
        let mut cache = ArtCache { map: HashMap::new(), bytes: 0, jobs: Arc::default(), done, frame: 0 };
        for side in [24, 16] {
            let image = (image::RgbaImage::new(side, side), image::RgbaImage::new(BLUR, BLUR), [Color32::WHITE; 16], false);
            tx.send(("cover".into(), Some(image))).unwrap();
            cache.poll(&ctx);
            assert_eq!(cache.bytes, 4 * (side * side + BLUR * BLUR) as usize);
        }
        tx.send(("cover".into(), None)).unwrap();
        cache.poll(&ctx);
        assert_eq!(cache.bytes, 0);
    }

    #[test]
    fn the_oldest_pictures_go_once_there_are_too_many() {
        let names: Vec<String> = (0..6).map(|i| i.to_string()).collect();
        let all = |used: [u64; 6]| names.iter().zip(used).map(|(n, u)| (u, 10, n)).collect::<Vec<_>>();
        assert!(excess(all([1, 2, 3, 4, 5, 6]), 60, 9).is_empty());
        assert_eq!(excess(all([1, 2, 3, 4, 5, 6]), 50, 9), ["0", "1", "2"]);
        assert!(excess(all([9; 6]), 20, 9).is_empty(), "all on screen");
    }

    #[test]
    fn cover_uv_crops_wide_image_to_square() {
        let uv = cover_uv(16.0 / 9.0, Rect::from_min_size(pos2(0.0, 0.0), egui::vec2(100.0, 100.0)));
        assert!((uv.width() - 9.0 / 16.0).abs() < 1e-4 && uv.height() == 1.0);
    }

    #[test]
    fn station_names_match_without_punctuation_or_case() {
        assert_eq!(same_name("Radio 1 (UK)"), same_name("RADIO 1 UK"));
        assert_ne!(same_name(".977 80s"), same_name("UpBeat Radio 977"));
    }

    #[test]
    fn social_pages_are_not_logo_sources() {
        assert!(social("http://www.facebook.com/favicon.ico"));
        assert!(social("https://facebook.com/panorama80"));
        assert!(social("https://x.com/somefm"));
        assert!(!social("https://radiofox.com/logo.png"));
        assert!(!social("https://assets.laut.fm/93b0"));
    }
}
