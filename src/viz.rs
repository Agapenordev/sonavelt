//! Backgrounds (aura color field, blurred cover), theme palettes,
//! the small "playing" equalizer and fallback covers.

use crate::library::Palette;
use crate::theme::*;
use eframe::egui::{self, Color32, FontId, Painter, Pos2, Rect, Rgba, pos2, vec2};

const N: usize = 18; // mesh resolution

/// 16-cell color grid and accent for a palette preset.
pub fn palette(p: Palette) -> ([Color32; 16], Color32) {
    let (h1, h2, s, accent) = match p {
        Palette::Artwork | Palette::Midnight => (0.64, 0.75, 0.55, Color32::from_rgb(150, 180, 255)),
        Palette::Ember => (0.03, 0.08, 0.6, Color32::from_rgb(255, 178, 122)),
        Palette::Forest => (0.38, 0.47, 0.5, Color32::from_rgb(155, 227, 176)),
        Palette::Rose => (0.92, 0.83, 0.5, Color32::from_rgb(255, 158, 196)),
        Palette::Mono => (0.0, 0.0, 0.0, Color32::from_rgb(232, 232, 232)),
    };
    let grid = std::array::from_fn(|i| {
        let k = ((i * 7 + 3) % 16) as f32 / 16.0; // scrambled, so the field isn't a plain gradient
        let h = if i % 3 == 0 { h2 } else { h1 };
        egui::ecolor::Hsva::new(h, s * (0.6 + 0.4 * k), 0.14 + 0.12 * k, 1.0).into()
    });
    (grid, accent)
}

pub struct Aura {
    cur: [Rgba; 16],
    pub accent: Color32,
}

impl Aura {
    pub fn new() -> Self {
        let (grid, accent) = palette(Palette::Midnight);
        Self { cur: grid.map(Rgba::from), accent }
    }

    /// Ease toward new colors so track and theme changes cross-fade. True while they're still on their way.
    pub fn update(&mut self, grid: &[Color32; 16], accent: Color32, dt: f32) -> bool {
        let k = 1.0 - (-dt * 1.8).exp();
        let mut far = 0.0f32;
        for (c, g) in self.cur.iter_mut().zip(grid) {
            let to = Rgba::from(*g);
            far = far.max((to.r() - c.r()).abs()).max((to.g() - c.g()).abs()).max((to.b() - c.b()).abs());
            *c = *c * (1.0 - k) + to * k;
        }
        self.accent = (Rgba::from(self.accent) * (1.0 - k) + Rgba::from(accent) * k).into();
        far > 0.004
    }

    /// About the color along the top edge, where the window's title bar sits.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn top(&self, gain: f32) -> Color32 {
        let c = (self.cur[0] + self.cur[1] + self.cur[2] + self.cur[3]) * (gain / 4.0);
        Rgba::from_rgb(c.r(), c.g(), c.b()).into()
    }

    /// `t` drives the drift (pass a constant to freeze it), `gain` is the overall brightness.
    pub fn paint(&self, p: &Painter, r: Rect, t: f32, gain: f32) {
        let sample = |u: f32, v: f32| -> Rgba {
            let (x, y) = ((u * 3.0).clamp(0.0, 3.0), (v * 3.0).clamp(0.0, 3.0));
            let (x0, y0) = ((x.floor() as usize).min(2), (y.floor() as usize).min(2));
            let s = |f: f32| f * f * (3.0 - 2.0 * f);
            let (fx, fy) = (s(x - x0 as f32), s(y - y0 as f32));
            let g = |xx: usize, yy: usize| self.cur[yy * 4 + xx];
            let top = g(x0, y0) * (1.0 - fx) + g(x0 + 1, y0) * fx;
            let bot = g(x0, y0 + 1) * (1.0 - fx) + g(x0 + 1, y0 + 1) * fx;
            top * (1.0 - fy) + bot * fy
        };
        let mut mesh = egui::Mesh::default();
        for j in 0..=N {
            for i in 0..=N {
                let (u, v) = (i as f32 / N as f32, j as f32 / N as f32);
                let su = u + 0.08 * (t * 0.07 + v * 3.1).sin() + 0.04 * (t * 0.11 + u * 5.0).cos();
                let sv = v + 0.08 * (t * 0.05 + u * 2.7).cos();
                let shade = 1.0 - 0.55 * v.powf(1.6); // darker toward the dock
                let c = sample(su, sv) * (gain * shade);
                mesh.colored_vertex(pos2(r.left() + u * r.width(), r.top() + v * r.height()), Rgba::from_rgb(c.r(), c.g(), c.b()).into());
            }
        }
        grid_triangles(&mut mesh, N as u32);
        p.rect_filled(r, 0, INK);
        p.add(mesh);
    }
}

fn grid_triangles(mesh: &mut egui::Mesh, n: u32) {
    for j in 0..n {
        for i in 0..n {
            let a = j * (n + 1) + i;
            mesh.add_triangle(a, a + 1, a + n + 2);
            mesh.add_triangle(a, a + n + 2, a + n + 1);
        }
    }
}

/// The artwork's blurred copy stretched across the window.
pub fn blurred_cover(p: &Painter, r: Rect, tex: &egui::TextureHandle, t: f32, gain: f32) {
    let drift = vec2((t * 0.05).sin(), (t * 0.04).cos()) * r.width() * 0.03;
    let side = r.width().max(r.height()) * 1.25;
    let img = Rect::from_center_size(r.center() + drift, vec2(side, side));
    p.rect_filled(r, 0, INK);
    p.image(tex.id(), img, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
    let dim = ((1.0 - gain * 0.75).clamp(0.0, 1.0) * 255.0) as u8;
    p.rect_filled(r, 0, black(dim));
    // same bottom shade as the aura, so the dock always sits on dark
    let mut mesh = egui::Mesh::default();
    for (pos, a) in [(r.left_top(), 0), (r.right_top(), 0), (r.right_bottom(), 170), (r.left_bottom(), 170)] {
        mesh.colored_vertex(pos, black(a));
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    p.add(mesh);
}

/// Three bouncing bars marking the playing row.
pub fn eq(p: &Painter, center: Pos2, t: f32, level: f32, playing: bool, color: Color32) {
    for i in 0..3 {
        let f = i as f32;
        let h = if playing { 4.0 + 10.0 * (0.35 + 0.65 * level) * ((t * (6.0 + f * 1.9) + f * 2.0).sin().abs()) } else { 4.0 };
        let x = center.x - 5.0 + f * 5.0;
        p.rect_filled(Rect::from_min_max(pos2(x - 1.5, center.y + 7.0 - h), pos2(x + 1.5, center.y + 7.0)), 1, color);
    }
}

/// A short waveform around the playhead of the seek bar, moving with the music.
pub fn wave(p: &Painter, at: Pos2, t: f32, level: f32, playing: bool, color: Color32) {
    for k in -10i32..=10 {
        let f = k as f32;
        let fade = 1.0 - f.abs() / 11.0;
        let motion = if playing { (0.3 + 0.7 * level) * ((t * 7.0 + f * 1.3).sin() * (t * 3.1 - f * 0.7).cos()).abs() } else { 0.15 };
        let h = 3.0 + 9.0 * motion * fade;
        let x = at.x + f * 3.0;
        p.rect_filled(Rect::from_center_size(pos2(x, at.y), vec2(1.5, h)), 1, color.gamma_multiply(0.35 + 0.65 * fade));
    }
}

/// A station's on-air mark: a dot sending out two arcs each way, which reach further the louder the music.
pub fn on_air(p: &Painter, at: Pos2, level: f32, playing: bool, color: Color32) {
    let l = if playing { level.clamp(0.0, 1.0) } else { 0.0 };
    p.circle_filled(at, 2.5, if playing { color } else { color.gamma_multiply(0.6) });
    for (r, a) in [(5.5, 0.45 + 0.55 * l), (9.0, 0.12 + 0.88 * l * l)] {
        let alpha = if playing { a } else { 0.25 * a };
        for side in [0.0, std::f32::consts::PI] {
            let pts = (0..=8).map(|i| {
                let t = side + (i as f32 / 8.0 - 0.5) * 1.6;
                at + vec2(t.cos(), t.sin()) * r
            });
            p.add(egui::Shape::line(pts.collect(), egui::Stroke::new(1.5, color.gamma_multiply(alpha))));
        }
    }
}

/// Loudness per frequency band, 0 to 1, of the last samples played: `n` bands evenly spaced in
/// pitch from 40 Hz to 16 kHz, as on a hi-fi spectrum analyzer.
pub fn bands(samples: &[f32], rate: u32, n: usize) -> Vec<f32> {
    if samples.len() < 64 || rate == 0 {
        return vec![0.0; n];
    }
    // the FFT wants a power of two: the newest samples that fit one
    let len = 1usize << (usize::BITS - 1 - samples.len().leading_zeros());
    let tail = &samples[samples.len() - len..];
    let mut re: Vec<f32> = tail.iter().enumerate().map(|(i, s)| s * (0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / len as f32).cos())).collect();
    let mut im = vec![0.0f32; len];
    fft(&mut re, &mut im);
    // 4 / len: back to the amplitude of a sine, after the Hann window halved it
    let mag = |k: usize| (re[k] * re[k] + im[k] * im[k]).sqrt() * 4.0 / len as f32;
    let bin = |hz: f32| ((hz * len as f32 / rate as f32) as usize).min(len / 2 - 1);
    (0..n)
        .map(|b| {
            let hz = |b: usize| 40.0 * (16000.0f32 / 40.0).powf(b as f32 / n as f32);
            let (lo, hi) = (bin(hz(b)), bin(hz(b + 1)).max(bin(hz(b)) + 1));
            let peak = (lo..hi).map(mag).fold(0.0f32, f32::max);
            // music has far more energy low than high: tilt 3 dB per octave around 1 kHz so all bands move
            let tilt = 3.0 * (hz(b) / 1000.0).log2();
            // -60 dB is silence on the meter, -6 dB a full bar
            ((20.0 * peak.max(1e-9).log10() + tilt + 60.0) / 54.0).clamp(0.0, 1.0)
        })
        .collect()
}

/// In-place radix-2 FFT; `re.len()` must be a power of two.
fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut size = 2;
    while size <= n {
        let step = -std::f32::consts::TAU / size as f32;
        for start in (0..n).step_by(size) {
            for k in 0..size / 2 {
                let (wr, wi) = ((step * k as f32).cos(), (step * k as f32).sin());
                let (a, b) = (start + k, start + k + size / 2);
                let (tr, ti) = (re[b] * wr - im[b] * wi, re[b] * wi + im[b] * wr);
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
            }
        }
        size *= 2;
    }
}

/// A station with no logo to find (its site is down, or has none): its name on a tile of its own color.
pub fn station_cover(p: &Painter, r: Rect, key: &str, name: &str, radius: u8) {
    let _ = key;
    // a station without a logo gets a monogram on a deep color of its own, steady for its name
    let h = name.bytes().fold(2166136261u32, |h, b| (h ^ b as u32).wrapping_mul(16777619));
    let tone = |s: f32, v: f32| -> Color32 { egui::ecolor::Hsva::new((h % 360) as f32 / 360.0, s, v, 1.0).into() };
    p.rect_filled(r, radius, tone(0.55, 0.32));
    p.circle_stroke(r.center(), r.width() * 0.34, egui::Stroke::new((r.width() * 0.012).max(1.0), tone(0.45, 0.5)));
    let letters: String = name.split_whitespace().filter_map(|w| w.chars().find(|c| c.is_alphanumeric())).take(2).flat_map(char::to_uppercase).collect();
    let letters = if letters.is_empty() { "FM".to_string() } else { letters };
    p.text(r.center(), egui::Align2::CENTER_CENTER, letters, FontId::new(r.height() * 0.3, semibold()), white(235));
    let icon = (r.height() * 0.09).clamp(10.0, 22.0);
    p.text(
        pos2(r.center().x, r.center().y + r.height() * 0.24),
        egui::Align2::CENTER_CENTER,
        egui_phosphor::regular::BROADCAST,
        FontId::proportional(icon),
        white(150),
    );
}

/// Cover used before artwork arrives or when there is none.
/// Bar `i` of `n` in the still shape Now playing shows before any music: a low hill, uneven like a spectrum.
pub fn resting_bar(i: usize, n: usize) -> f32 {
    let x = (i as f32 + 0.5) / n.max(1) as f32;
    let hill = (x * std::f32::consts::PI).sin().powf(1.5);
    let grain = 0.7 + 0.3 * ((i as f32 * 2.3).sin() * 0.5 + (i as f32 * 0.9).cos() * 0.5);
    0.04 + 0.16 * hill * grain
}

pub fn fallback_cover(p: &Painter, r: Rect, key: &str, title: &str, radius: u8) {
    let h = key.bytes().fold(2166136261u32, |h, b| (h ^ b as u32).wrapping_mul(16777619));
    let hue = (h % 360) as f32 / 360.0;
    let c = |s: f32, v: f32| -> Color32 { egui::ecolor::Hsva::new(hue, s, v, 1.0).into() };
    p.rect_filled(r, radius, c(0.35, 0.22));
    p.rect_filled(r.shrink(r.width() * 0.18), r.width() * 0.4, c(0.4, 0.32));
    let initial = title.chars().find(|c| c.is_alphanumeric()).unwrap_or('#').to_uppercase().to_string();
    p.text(r.center() + vec2(0.0, r.height() * 0.02), egui::Align2::CENTER_CENTER, initial, FontId::new(r.height() * 0.46, serif()), white(200));
}

/// A record of radius `rad`, turned by `turn`.
pub fn record(p: &Painter, c: Pos2, rad: f32, turn: f32, accent: Color32) {
    p.circle_filled(c, rad, INK);
    p.circle_stroke(c, rad - 0.5, egui::Stroke::new(1.0, white(34)));
    for k in 0..7 {
        p.circle_stroke(c, rad * (0.4 + k as f32 * 0.085), egui::Stroke::new(1.0, white(16)));
    }
    // light caught on the grooves, on both sides
    for half in [0.0, std::f32::consts::PI] {
        let arc: Vec<Pos2> = (0..=14).map(|i| turn + half + i as f32 * 0.05).map(|a| c + vec2(a.cos(), a.sin()) * rad * 0.74).collect();
        p.add(egui::Shape::line(arc, egui::Stroke::new(3.0, white(48))));
    }
    p.circle_filled(c, rad * 0.32, accent);
    p.circle_stroke(c, rad * 0.32, egui::Stroke::new(1.0, black(60)));
    p.circle_filled(c, rad * 0.035, INK);
}

/// A record in its sleeve, slid `out` (0 to 1) of the way out to the right: what an empty place
/// for songs shows. It turns as it slides, the way a real one rolls, and by `turn`.
pub fn sleeve(p: &Painter, r: Rect, out: f32, turn: f32, accent: Color32, radius: u8) {
    record(p, pos2(r.center().x + out * r.width() * 0.62, r.center().y), r.height() * 0.47, 0.6 + out * 5.0 + turn, accent);
    // the sleeve, worn in a ring where the record pressed on it
    p.rect_filled(r, radius, MENU);
    p.rect_filled(r, radius, white(6));
    p.circle_stroke(r.center(), r.height() * 0.38, egui::Stroke::new(1.5, white(10)));
    p.rect_stroke(r, radius, egui::Stroke::new(1.0, white(28)), egui::StrokeKind::Inside);
    p.text(r.center(), egui::Align2::CENTER_CENTER, egui_phosphor::regular::MUSIC_NOTES, FontId::proportional(r.height() * 0.17), white(80));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tone_lights_up_its_own_band() {
        let rate = 48000;
        let tone: Vec<f32> = (0..2048).map(|i| 0.5 * (std::f32::consts::TAU * 1000.0 * i as f32 / rate as f32).sin()).collect();
        let b = bands(&tone, rate, 32);
        let loudest = (0..32).max_by(|&x, &y| b[x].total_cmp(&b[y])).unwrap();
        // band k covers 40 Hz * 400^(k/32) and up: 1 kHz falls in band 17
        assert_eq!(loudest, 17, "{b:?}");
        assert!(b[17] > 0.8 && b[3] < 0.2, "{b:?}");
        assert!(bands(&[0.0; 2048], rate, 32).iter().all(|&v| v == 0.0));
    }
}
