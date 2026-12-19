//! Artwork: YouTube thumbnails, cover art embedded in local files, radio station logos.
//! A worker pool fetches, decodes and keeps a small disk cache; the UI thread turns results
//! into textures and a 4x4 color grid that drives the aura background. Thumbnails are small
//! and least-recently-seen ones are dropped, so memory stays flat however much you browse.

use crate::library::{Source, Track};
use eframe::egui::{self, Color32, Rect, TextureHandle, pos2};
use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

const BLUR: u32 = 32;

pub struct Art {
    pub tex: TextureHandle,
    /// See-through background (a cut-out logo): drawn fitted on a tile.
    pub clear: bool,
    /// 32×32 blurred copy for the blurred-cover background.
    pub blur: TextureHandle,
    pub aspect: f32,
    pub grid: [Color32; 16],
    pub accent: Color32,
}

enum Slot {
    Loading,
    Ready(Art, u64),
    Failed,
}

type Job = (String, Track, u32);
/// A loaded image, with its 32×32 blurred copy and 4×4 color grid already made off the UI thread.
type Done = (String, Option<(image::RgbaImage, image::RgbaImage, [Color32; 16], bool)>);

const THUMB: u32 = 256;
const HI: u32 = 640;
const MAX_TEXTURES: usize = 160;
/// Bump to invalidate every cached image (older versions cached wrong fallback logos).
const ART_DIR: &str = "art-v8";

pub struct ArtCache {
    map: HashMap<String, Slot>,
    jobs: Sender<Job>,
    done: Receiver<Done>,
    frame: u64,
}

impl ArtCache {
    pub fn new(ctx: &egui::Context) -> Self {
        let (jobs, job_rx) = channel::<Job>();
        let (done_tx, done) = channel::<Done>();
        let job_rx = Arc::new(Mutex::new(job_rx));
        for old in ["art", "art-v2", "art-v3", "art-v4", "art-v5", "art-v6", "art-v7"] {
            let _ = std::fs::remove_dir_all(dirs::cache_dir().unwrap_or_default().join("sonavelt").join(old));
        }
        // network-bound, so more workers than cores: one slow logo server can't stall the grid
        for _ in 0..12 {
            let (rx, tx, ctx) = (job_rx.clone(), done_tx.clone(), ctx.clone());
            std::thread::Builder::new()
                .stack_size(512 * 1024)
                .spawn(move || {
                    loop {
                        let Ok((key, track, size)) = rx.lock().unwrap().recv() else { return };
                        let done = load(&key, &track, size).filter(|img| !img.is_empty()).and_then(|mut img| {
                            if track.is_radio() && !clean_logo(&mut img) {
                                return None;
                            }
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
                        let _ = tx.send((key.clone(), done));
                        ctx.request_repaint();
                    }
                })
                .expect("spawn art worker");
        }
        Self { map: HashMap::new(), jobs, done, frame: 0 }
    }

    /// Thumbnail artwork for a track, queuing a fetch the first time it's asked for.
    pub fn get(&mut self, t: &Track) -> Option<&Art> {
        self.get_sized(t, t.key(), THUMB)
    }

    /// Sharp artwork for big displays; the thumbnail stands in until it arrives.
    pub fn get_hi(&mut self, t: &Track) -> Option<&Art> {
        if matches!(self.map.get(&format!("{}#hi", t.key())), Some(Slot::Ready(..))) {
            return self.get_sized(t, format!("{}#hi", t.key()), HI);
        }
        self.get_sized(t, format!("{}#hi", t.key()), HI);
        self.get(t)
    }

    fn get_sized(&mut self, t: &Track, key: String, size: u32) -> Option<&Art> {
        let frame = self.frame;
        match self.map.entry(key) {
            std::collections::hash_map::Entry::Vacant(v) => {
                let _ = self.jobs.send((v.key().clone(), t.clone(), size));
                v.insert(Slot::Loading);
                None
            }
            std::collections::hash_map::Entry::Occupied(o) => match o.into_mut() {
                Slot::Ready(a, used) => {
                    *used = frame;
                    Some(a)
                }
                _ => None,
            },
        }
    }

    pub fn poll(&mut self, ctx: &egui::Context) {
        self.frame += 1;
        let ready = self.map.values().filter(|s| matches!(s, Slot::Ready(..))).count();
        if ready > MAX_TEXTURES {
            // forget the least recently drawn; they reload from the disk cache if seen again
            let mut used: Vec<(u64, String)> =
                self.map.iter().filter_map(|(k, s)| if let Slot::Ready(_, u) = s { Some((*u, k.clone())) } else { None }).collect();
            used.sort();
            for (_, k) in used.into_iter().take(ready - MAX_TEXTURES * 3 / 4) {
                self.map.remove(&k);
            }
        }
        // a few uploads per frame: a page full of new covers fills in over a few frames instead of freezing one
        for n in 0.. {
            let Ok((key, done)) = self.done.try_recv() else { break };
            if n == 5 {
                ctx.request_repaint(); // the rest next frame
            }
            let slot = match done {
                Some((img, tiny, grid, clear)) => {
                    let size = [img.width() as usize, img.height() as usize];
                    let tex = ctx.load_texture(&key, egui::ColorImage::from_rgba_unmultiplied(size, &img), egui::TextureOptions::LINEAR);
                    let blur = ctx.load_texture(
                        format!("{key}#blur"),
                        egui::ColorImage::from_rgba_unmultiplied([BLUR as usize; 2], &tiny),
                        egui::TextureOptions::LINEAR,
                    );
                    Slot::Ready(Art { tex, clear, blur, aspect: size[0] as f32 / size[1] as f32, accent: accent_of(&grid), grid }, self.frame)
                }
                None => Slot::Failed,
            };
            self.map.insert(key, slot);
            if n == 5 {
                break;
            }
        }
    }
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

/// Remove only a flat, edge-connected matte, keeping details inside the mark.
/// Apply after loading so existing cached logos also benefit.
fn clean_logo(img: &mut image::RgbaImage) -> bool {
    let (w, h) = img.dimensions();
    let corners = [img[(0, 0)], img[(w - 1, 0)], img[(0, h - 1)], img[(w - 1, h - 1)]];
    let sides = [img[(w / 2, 0)], img[(w / 2, h - 1)], img[(0, h / 2)], img[(w - 1, h / 2)]];
    let white = |p: &image::Rgba<u8>| p[3] >= 192 && p[0].min(p[1]).min(p[2]) >= 235;
    let paper = corners.iter().filter(|p| white(p)).count() >= 3 || sides.iter().all(white);
    let matte = if paper { image::Rgba([255; 4]) } else { corners[0] };
    let distance = |p: &image::Rgba<u8>| (0..3).map(|c| p[c].abs_diff(matte[c])).max().unwrap();
    if paper || corners.iter().all(|p| p[3] >= 192 && distance(p) <= 10) {
        let mut edge = Vec::new();
        for x in 0..w {
            edge.extend([(x, 0), (x, h - 1)]);
        }
        for y in 0..h {
            edge.extend([(0, y), (w - 1, y)]);
        }
        while let Some((x, y)) = edge.pop() {
            let Some(p) = img.get_pixel_mut_checked(x, y) else { continue };
            if p[3] == 0 {
                continue;
            }
            let delta = distance(p);
            if delta <= 22 {
                *p = image::Rgba([0; 4]);
                edge.extend([(x.wrapping_sub(1), y), (x + 1, y), (x, y.wrapping_sub(1)), (x, y + 1)]);
            } else {
                // Fade the antialiased fringe that still carries some of the matte.
                p[3] = p[3].min((delta - 22).saturating_mul(4));
            }
        }
    }
    if !img.pixels().any(|p| p[3] > 16) {
        return false;
    }
    // Fit the whole mark inside square cards, including wide wordmarks.
    if w != h {
        let side = w.max(h);
        let mut square = image::RgbaImage::new(side, side);
        image::imageops::replace(&mut square, img, ((side - w) / 2).into(), ((side - h) / 2).into());
        *img = square;
    }
    true
}

/// Disk cache first, then the network; the decoded, resized image is cached as PNG.
fn load(key: &str, t: &Track, size: u32) -> Option<image::RgbaImage> {
    let hash = key.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3));
    let dir = dirs::cache_dir().unwrap_or_default().join("sonavelt").join(ART_DIR);
    let file = dir.join(format!("{hash:016x}.png"));
    // a station logo's web address sits next to it, for Discord (see `logo_url`)
    let url_file = file.with_extension("url");
    if let Ok(img) = image::open(&file) {
        if let Ok(url) = std::fs::read_to_string(&url_file) {
            LOGO_URLS.lock().unwrap().insert(t.key(), url);
        }
        return Some(img.to_rgba8());
    }
    let (bytes, keep) = fetch(t, size)?;
    let img = crop_letterbox(image::load_from_memory(&bytes).ok()?);
    let img = if img.width().max(img.height()) > size { img.resize(size, size, image::imageops::FilterType::Triangle) } else { img }.to_rgba8();
    // a stand-in (a site icon because the real logo didn't load) is not cached: retry next launch
    if keep {
        let _ = std::fs::create_dir_all(&dir);
        let _ = img.save(&file);
        if let Some(url) = logo_url(t) {
            let _ = std::fs::write(&url_file, url);
        }
    }
    Some(img)
}

/// Image bytes, and whether they are the real artwork (worth caching) rather than a stand-in.
fn fetch(t: &Track, size: u32) -> Option<(Vec<u8>, bool)> {
    let get = |url: &str| -> Option<Vec<u8>> {
        // some logo servers are slow but fine; give them time before falling back
        let resp = ureq::get(url).set("User-Agent", "Mozilla/5.0 sonavelt/0.1").timeout(std::time::Duration::from_secs(10)).call().ok()?;
        let mut v = Vec::new();
        std::io::Read::read_to_end(&mut std::io::Read::take(resp.into_reader(), 8 << 20), &mut v).ok()?;
        // some servers answer 200 with an HTML error page
        image::guess_format(&v).is_ok().then_some(v)
    };
    let real = |b: Vec<u8>| (b, true);
    match &t.source {
        Source::YouTube(id) if size > THUMB => {
            get(&format!("https://i.ytimg.com/vi/{id}/maxresdefault.jpg")).or_else(|| get(&format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg"))).map(real)
        }
        Source::YouTube(id) => get(&format!("https://i.ytimg.com/vi/{id}/mqdefault.jpg")).map(real),
        Source::Radio(stream) => station_logo(t, stream),
        Source::Local(p) => {
            let out = crate::sources::tool("ffmpeg")
                .args(["-v", "error", "-i"])
                .arg(p)
                .args(["-an", "-frames:v", "1", "-f", "image2pipe", "-vcodec", "mjpeg", "-"])
                .output()
                .ok()?;
            (!out.stdout.is_empty()).then_some((out.stdout, true))
        }
    }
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
        ureq::get(&format!("https://api.laut.fm/station/{name}")).timeout(std::time::Duration::from_secs(6)).call().ok()?.into_json().ok()?;
    info["images"]["station_640x640"].as_str().map(str::to_string)
}

/// Bytes of a URL and whether they are an image (otherwise: a web page, or an error page).
fn fetch_raw(url: &str) -> Option<(Vec<u8>, bool)> {
    // some logo servers are slow but fine; give them time before falling back
    let resp = ureq::get(url).set("User-Agent", "Mozilla/5.0 sonavelt/0.1").timeout(std::time::Duration::from_secs(10)).call().ok()?;
    let mut v = Vec::new();
    std::io::Read::read_to_end(&mut std::io::Read::take(resp.into_reader(), 8 << 20), &mut v).ok()?;
    let image = image::guess_format(&v).is_ok();
    Some((v, image))
}

/// Big enough to show as a cover rather than a small icon on a tile.
fn big(bytes: &[u8]) -> bool {
    image::load_from_memory(bytes).is_ok_and(|i| i.width().min(i.height()) >= 96)
}

/// Where each station's logo was found, by track key: Discord shows pictures by web address.
static LOGO_URLS: std::sync::LazyLock<Mutex<HashMap<String, String>>> = std::sync::LazyLock::new(Default::default);

/// The web address of the logo Sonavelt shows for this station, once it has loaded.
pub fn logo_url(t: &Track) -> Option<String> {
    LOGO_URLS.lock().unwrap().get(&t.key()).cloned()
}

/// A station's logo, best first: the listed logo, then one found on the station's website,
/// then any small real icon, and only then Google's favicon for the site (not cached).
fn station_logo(t: &Track, stream: &str) -> Option<(Vec<u8>, bool)> {
    let found = |bytes: Vec<u8>, url: &str, keep: bool| {
        LOGO_URLS.lock().unwrap().insert(t.key(), url.to_string());
        Some((bytes, keep))
    };
    let mut small: Option<(Vec<u8>, String)> = None;
    let mut keep = |bytes: Vec<u8>, url: &str| -> Option<(Vec<u8>, bool)> {
        if big(&bytes) {
            return found(bytes, url, true);
        }
        small.get_or_insert((bytes, url.to_string()));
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
    if let Some((bytes, url)) = small {
        return found(bytes, &url, true); // the station's own, just small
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
    fetch_raw(&icon).filter(|(_, image)| *image).and_then(|(b, _)| found(b, &icon, false))
}

/// Logo URLs a web page offers, best first: apple-touch-icons (largest first), icons of 96 px
/// and up, the share image, and the conventional /apple-touch-icon.png.
fn page_icons(html: &str, base: &str) -> Vec<String> {
    let lower = html.to_ascii_lowercase(); // same byte offsets as `html`
    let origin = base.split('/').take(3).collect::<Vec<_>>().join("/");
    let resolve = |href: &str| -> String {
        let href = href.trim();
        if href.starts_with("http") {
            href.to_string()
        } else if let Some(rest) = href.strip_prefix("//") {
            format!("https://{rest}")
        } else {
            format!("{origin}/{}", href.trim_start_matches("./").trim_start_matches('/'))
        }
    };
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
    fn only_edge_connected_white_is_removed() {
        let mut img = image::RgbaImage::from_pixel(7, 7, image::Rgba([250, 251, 249, 255]));
        for (x, y) in [(2, 3), (4, 3), (3, 2), (3, 4)] {
            img.put_pixel(x, y, image::Rgba([10, 22, 30, 255]));
        }
        assert!(clean_logo(&mut img));
        assert_eq!(img[(1, 1)][3], 0);
        assert_eq!(img[(3, 3)][3], 255);
        assert_eq!(img[(2, 3)][3], 255);
        let mut blank = image::RgbaImage::from_pixel(4, 4, image::Rgba([255; 4]));
        assert!(!clean_logo(&mut blank));
    }

    #[test]
    fn rounded_white_tiles_and_translucent_corners() {
        for matte in [image::Rgba([255; 4]), image::Rgba([255, 204, 0, 220])] {
            let mut img = image::RgbaImage::from_pixel(7, 7, matte);
            if matte[0] == matte[1] {
                for (x, y) in [(0, 0), (6, 0), (0, 6), (6, 6)] {
                    img[(x, y)] = image::Rgba([0; 4]);
                }
            }
            img[(3, 3)] = image::Rgba([10, 40, 120, 255]);
            assert!(clean_logo(&mut img));
            assert_eq!(img[(3, 0)][3], 0);
            assert_eq!(img[(3, 3)][3], 255);
        }
    }

    #[test]
    fn wide_logos_keep_both_ends_and_lose_flat_mattes() {
        let mut img = image::RgbaImage::from_pixel(8, 4, image::Rgba([229, 236, 242, 255]));
        let ink = image::Rgba([20, 114, 107, 255]);
        for x in 0..8 {
            img[(x, 2)] = ink;
        }
        assert!(clean_logo(&mut img));
        assert_eq!(img.dimensions(), (8, 8));
        assert_eq!(img[(0, 4)], ink);
        assert_eq!(img[(7, 4)], ink);
        assert_eq!(img[(1, 3)][3], 0);
        assert_eq!(img[(0, 0)][3], 0);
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
    fn cover_uv_crops_wide_image_to_square() {
        let uv = cover_uv(16.0 / 9.0, Rect::from_min_size(pos2(0.0, 0.0), egui::vec2(100.0, 100.0)));
        assert!((uv.width() - 9.0 / 16.0).abs() < 1e-4 && uv.height() == 1.0);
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
