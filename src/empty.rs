//! Empty places: what a page shows before there is anything on it, or when it couldn't be read. No words, only
//! a small scene that acts out what belongs there, and the buttons that get it there.

use super::*;
use egui::{Pos2, epaint::TextShape};
use std::f32::consts::{PI, TAU};

/// What the scene is about.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Ghost {
    /// Songs you played: a record out of its sleeve, turning
    Records,
    /// New songs: notes rising
    Notes,
    /// Albums: a record on its own
    Vinyl,
    /// Artists and channels: one face after another
    Faces,
    /// Videos: one after another, each playing for a moment
    Videos,
    /// Playlists: rows coming in one by one
    Rows,
    /// Favorites: the heart, tapped
    Heart,
    /// Liked videos: the thumb, up
    Like,
    /// Watch later: a clock going round
    Clock,
    /// Watched: a clock going back
    Past,
    /// Songs heard on the radio: a station on air
    Radio,
    /// Nothing matched: a lens going over the rows
    Look,
    /// Comments and posts: one being typed
    Talk,
    /// Comments turned off
    Hush,
    /// Notifications: the bell
    Bell,
    /// Couldn't be reached: a line that breaks off
    Cut,
}

/// Where the buttons under it lead.
#[derive(Clone, Copy)]
pub(crate) enum Go {
    Search,
    Radio,
    Import,
    /// What you have on YouTube, from a file
    Bring,
    NewList,
}

impl Go {
    fn label(self) -> String {
        match self {
            Go::Search => format!("{}  Search for a song", icon::MAGNIFYING_GLASS),
            Go::Radio => format!("{}  Tune in to radio", icon::RADIO),
            Go::Import => format!("{}  Import a playlist", icon::DOWNLOAD_SIMPLE),
            Go::Bring => format!("{}  Import from YouTube", icon::DOWNLOAD_SIMPLE),
            Go::NewList => format!("{}  New playlist", icon::PLUS),
        }
    }
}

/// How far an entrance that starts `delay` s in and lasts `dur` s has come, eased.
fn ease(t: f32, delay: f32, dur: f32) -> f32 {
    1.0 - (1.0 - ((t - delay) / dur).clamp(0.0, 1.0)).powi(3)
}

/// How far `x` is from `a` to `b`, slow at both ends.
fn span(x: f32, a: f32, b: f32) -> f32 {
    let k = ((x - a) / (b - a)).clamp(0.0, 1.0);
    k * k * (3.0 - 2.0 * k)
}

/// What the scenes are drawn with.
struct Stage<'a> {
    p: &'a egui::Painter,
    c: Pos2,
    /// One point at full size
    u: f32,
    /// Half the width there is
    room: f32,
    /// Seconds since the scene came up
    t: f32,
    hover: f32,
    accent: Color32,
}

/// White at `a`, faded by `k`.
fn tint(a: f32, k: f32) -> Color32 {
    white((a * k.clamp(0.0, 1.0)) as u8)
}

impl Stage<'_> {
    fn at(&self, x: f32, y: f32) -> Pos2 {
        self.c + vec2(x, y) * self.u
    }

    fn block(&self, r: Rect, radius: f32, a: f32, k: f32) {
        self.p.rect_filled(r, radius * self.u, tint(a, k));
    }

    /// An icon turned by `angle` and sized by `scale`, from one glyph however big it gets.
    fn glyph(&self, c: Pos2, (ic, font): (&str, FontFamily), size: f32, color: Color32, angle: f32, scale: f32) {
        let galley = self.p.layout_no_wrap(ic.into(), FontId::new(size * self.u, font), color);
        let mut shape = TextShape::new(c - galley.size() / 2.0, galley, color).with_angle_and_anchor(angle, egui::Align2::CENTER_CENTER);
        shape.transform(egui::emath::TSTransform::new(c.to_vec2() * (1.0 - scale), scale));
        self.p.add(shape);
    }

    fn line(&self, points: Vec<Pos2>, w: f32, color: Color32) {
        self.p.add(egui::Shape::line(points, Stroke::new(w * self.u, color)));
    }

    /// Part of a circle, from `a` over `sweep`, clockwise, 0 at the right.
    fn arc(&self, c: Pos2, r: f32, a: f32, sweep: f32, w: f32, color: Color32) {
        let n = (sweep.abs() * 12.0).ceil().max(2.0);
        self.line((0..=n as usize).map(|i| c + Vec2::angled(a + sweep * i as f32 / n) * r * self.u).collect(), w, color);
    }

    /// The card in front, covering what's behind it.
    fn card(&self, r: Rect, radius: f32, k: f32) {
        let radius = radius * self.u;
        self.p.rect_filled(r, radius, MENU.gamma_multiply(k));
        self.p.rect_filled(r, radius, tint(8.0, k));
        self.p.rect_stroke(r, radius, Stroke::new(1.0, tint(26.0, k)), egui::StrokeKind::Inside);
    }

    /// Cards fanned out behind the front one, which is given back.
    fn fan(&self, apart: f32) -> Rect {
        let front = 168.0 * self.u;
        let spread = ease(self.t, 0.0, 0.7) + 0.12 * self.hover;
        // closer together when the page is narrow, so the outer ones stay on it
        let apart = apart.min((self.room - front * 0.31) / (2.0 * front));
        for (step, scale, alpha) in [(2.0, 0.62, 5.0), (1.0, 0.8, 9.0)] {
            for side in [-1.0, 1.0] {
                let sway = (self.t * 0.9 + step * side).sin() * 2.0 * self.u;
                let at = self.c + vec2(side * spread * step * front * apart, sway);
                let card = Rect::from_center_size(at, Vec2::splat(front * scale));
                self.block(card, 12.0, alpha, spread);
                self.p.rect_stroke(card, 12.0 * self.u, Stroke::new(1.0, tint(18.0, spread)), egui::StrokeKind::Inside);
            }
        }
        Rect::from_center_size(self.c + vec2(0.0, 12.0 * self.u * (1.0 - ease(self.t, 0.1, 0.6))), Vec2::splat(front))
    }

    /// A row of things moving on by one every `every` s, the middle one biggest. `draw` gets each one's
    /// middle, its size, how far it's in front, and how far its turn has come.
    fn passing(&self, every: f32, apart: f32, draw: impl Fn(&Stage, Pos2, f32, f32, f32)) {
        let x = (self.t % every) / every;
        let shift = span(x, 0.8, 1.0);
        let spread = ease(self.t, 0.0, 0.7) + 0.08 * self.hover;
        let apart = apart.min(self.room / self.u / 2.3);
        // from the outside in, the front one last
        let mut order: Vec<f32> = (-2..=3).map(|i| i as f32 - shift).collect();
        order.sort_by(|a, b| b.abs().total_cmp(&a.abs()));
        for pos in order {
            let far = pos.abs();
            let size = 1.0 - 0.21 * far.min(2.0) - 0.4 * (far - 2.0).max(0.0);
            let mut p = self.p.clone();
            p.multiply_opacity(spread.min(1.0) * (1.0 - (far - 2.0).max(0.0)) * (1.0 - 0.3 * far.min(2.0)));
            let c = self.c + vec2(pos * (1.0 - 0.1 * far) * apart * spread, 0.0) * self.u;
            // the one coming in starts its turn once it's there
            draw(&Stage { p: &p, ..*self }, c, size * self.u, (1.0 - far).max(0.0), if pos > 0.0 { 0.0 } else { x });
        }
    }

    fn draw(&self, ghost: Ghost) {
        let (t, u, accent) = (self.t, self.u, self.accent);
        match ghost {
            Ghost::Records => {
                let front = self.fan(0.92);
                // shifted left so the record coming out stays in the middle
                let out = 0.72 * ease(t, 0.45, 0.9) + 0.14 * self.hover;
                viz::sleeve(self.p, front.translate(vec2(-front.width() * 0.31 * out, 0.0)), out, t * 0.9, accent, (14.0 * u) as u8);
            }
            Ghost::Vinyl => {
                let front = self.fan(0.62);
                self.card(front, 14.0, 1.0);
                viz::record(self.p, front.center(), front.width() * 0.4 * ease(t, 0.15, 0.6), t * 0.9, accent);
            }
            Ghost::Notes => {
                let front = self.fan(0.62);
                self.card(front, 14.0, 1.0);
                for (i, (x, ic, size)) in
                    [(-34.0, icon::MUSIC_NOTE, 34.0), (6.0, icon::MUSIC_NOTES, 46.0), (40.0, icon::MUSIC_NOTE, 28.0)].into_iter().enumerate()
                {
                    let k = (t / 3.6 + [0.34, 0.0, 0.67][i]) % 1.0;
                    let sway = (k * TAU + i as f32).sin();
                    let color = if i == 1 { accent } else { white(130) };
                    let at = front.center() + vec2(x + 5.0 * sway, 62.0 - 124.0 * k) * u;
                    let seen = span(k, 0.0, 0.25) * (1.0 - span(k, 0.72, 1.0));
                    self.glyph(at, (ic, FontFamily::Proportional), size, color.gamma_multiply(seen), 0.16 * sway, 0.8 + 0.2 * seen);
                }
            }
            Ghost::Heart | Ghost::Like => {
                let front = self.fan(0.62);
                self.card(front, 14.0, 1.0);
                let heart = ghost == Ghost::Heart;
                let x = (t % 3.6) / 3.6;
                let c = front.center();
                // the tap, then what it does
                let ring = span(x, 0.1, 0.26);
                if ring > 0.0 && ring < 1.0 {
                    self.p.circle_stroke(c, (14.0 + 34.0 * ring) * u, Stroke::new(2.0 * u, tint(110.0, 1.0 - ring)));
                }
                let on = span(x, 0.18, 0.24) * (1.0 - span(x, 0.9, 1.0));
                let press = 0.16 * span(x, 0.1, 0.17) * (1.0 - span(x, 0.17, 0.23));
                let spring = ((x - 0.18) / 0.3).clamp(0.0, 1.0);
                let pop = 0.32 * (spring * PI).sin() * (1.0 - spring);
                let (ic, full, color) =
                    if heart { (icon::HEART, egui_phosphor::fill::HEART, HEART_RED) } else { (icon::THUMBS_UP, egui_phosphor::fill::THUMBS_UP, TEXT) };
                let tilt = if heart { 0.0 } else { 0.35 * span(x, 0.08, 0.17) * (1.0 - span(x, 0.17, 0.24)) - 0.5 * pop };
                let scale = 1.0 - press + pop;
                self.glyph(c, (ic, FontFamily::Proportional), 64.0, white(110).gamma_multiply(1.0 - on), tilt, scale);
                self.glyph(c, (full, filled()), 64.0, color.gamma_multiply(on), tilt, scale);
                let fly = ease(x, 0.2, 0.2);
                if fly > 0.0 && fly < 1.0 {
                    for i in 0..8 {
                        let way = Vec2::angled(i as f32 * TAU / 8.0 + 0.39);
                        self.p.circle_filled(c + way * (34.0 + 26.0 * fly) * u, 3.0 * (1.0 - fly) * u, color.gamma_multiply(1.0 - fly * 0.5));
                    }
                }
            }
            Ghost::Clock | Ghost::Past => {
                let front = self.fan(0.62);
                self.card(front, 14.0, 1.0);
                let c = front.center();
                let way = if ghost == Ghost::Clock { 1.0 } else { -1.0 };
                // a turn, then a breath before the next
                let turns = (t / 3.2).floor() + span((t % 3.2) / 3.2, 0.0, 0.86);
                let at = -PI / 2.0 + way * turns * TAU;
                let r = 40.0;
                if ghost == Ghost::Clock {
                    self.arc(c, r, 0.0, TAU, 3.0, white(46));
                } else {
                    // open where the arrow goes back
                    self.arc(c, r, -PI * 0.86, PI * 1.72, 3.0, white(110));
                    let tip = c + Vec2::angled(-PI * 0.86) * r * u;
                    self.line(vec![tip + vec2(-3.0, -13.0) * u, tip, tip + vec2(13.0, -3.0) * u], 3.0, white(110));
                }
                let gone = turns.fract();
                if ghost == Ghost::Clock && gone > 0.0 {
                    self.arc(c, r, -PI / 2.0, gone * TAU, 3.0, TEXT);
                }
                self.line(vec![c, c + Vec2::angled(at) * 28.0 * u], 3.5, TEXT);
                self.line(vec![c, c + Vec2::angled(-PI / 2.0 + way * turns * TAU / 12.0 + 0.9) * 18.0 * u], 3.5, white(150));
                self.p.circle_filled(c, 3.5 * u, TEXT);
            }
            Ghost::Rows => {
                let front = self.fan(0.62);
                self.card(front, 14.0, 1.0);
                let x = t % 4.4;
                let p = self.p.with_clip_rect(front.shrink(1.0).intersect(self.p.clip_rect()));
                let on = Stage { p: &p, ..*self };
                for i in 0..4 {
                    let k = ease(x, 0.25 + i as f32 * 0.4, 0.55) * (1.0 - span(x, 3.8 + i as f32 * 0.08, 4.1 + i as f32 * 0.08));
                    let at = front.min + vec2(20.0 + 60.0 * (1.0 - k), 20.0 + i as f32 * 34.0) * u;
                    let tile = Rect::from_min_size(at, Vec2::splat(26.0 * u));
                    on.block(tile, 5.0, 40.0, k);
                    // lit as it lands
                    let lit = k * (1.0 - span(x, 0.7 + i as f32 * 0.4, 1.5 + i as f32 * 0.4));
                    p.rect_filled(tile, 5.0 * u, accent.gamma_multiply(lit));
                    let w = [74.0, 56.0, 84.0, 64.0][i];
                    on.block(Rect::from_min_size(at + vec2(36.0, 4.0) * u, vec2(w, 7.0) * u), 3.5, 60.0, k);
                    on.block(Rect::from_min_size(at + vec2(36.0, 16.0) * u, vec2(w * 0.6, 6.0) * u), 3.0, 30.0, k);
                }
            }
            Ghost::Radio => {
                let front = self.fan(0.62);
                self.card(front, 14.0, 1.0);
                let c = front.center();
                for i in 0..3 {
                    let k = (t / 2.7 + i as f32 / 3.0) % 1.0;
                    let seen = span(k, 0.0, 0.2) * (1.0 - span(k, 0.45, 1.0));
                    for side in [0.0, PI] {
                        self.arc(c, 14.0 + 50.0 * k, side - 0.75, 1.5, 4.0, accent.gamma_multiply(seen));
                    }
                }
                self.p.circle_filled(c, (7.0 + 0.8 * (t * TAU / 0.9).sin()) * u, accent);
            }
            Ghost::Faces => self.passing(2.6, 128.0, |s, c, k, front, x| {
                let r = 66.0 * k;
                s.p.circle_filled(c, r, MENU);
                s.p.circle_filled(c, r, tint(6.0 + 6.0 * front, 1.0));
                s.p.circle_stroke(c, r, Stroke::new(1.0, white(26)));
                let (dim, skin) = (white(24 + (70.0 * front) as u8), 0.36 * r);
                s.p.circle_filled(c - vec2(0.0, 0.22 * r), skin, dim);
                // the shoulders, cut off by the round picture
                let shoulders: Vec<Pos2> = (0..=16).map(|i| c + vec2(0.0, 0.94 * r) + Vec2::angled(PI + PI * i as f32 / 16.0) * vec2(0.6, 0.68) * r).collect();
                let last = shoulders.iter().map(|q| c + (*q - c).normalized() * (*q - c).length().min(0.92 * r)).collect();
                s.p.add(egui::Shape::convex_polygon(last, dim, Stroke::NONE));
                let ring = span(x, 0.08, 0.6) * front;
                if ring > 0.0 {
                    s.arc(c, (r + 7.0 * u) / u, -PI / 2.0, TAU * ring, 3.0, s.accent.gamma_multiply(front * front));
                }
            }),
            Ghost::Videos => self.passing(3.4, 190.0, |s, c, k, front, x| {
                let size = vec2(208.0, 117.0) * k;
                let r = Rect::from_center_size(c - vec2(0.0, 18.0 * k), size);
                s.card(r, 10.0, 1.0);
                let mark = r.center();
                s.p.circle_filled(mark, 21.0 * k, white(14 + (22.0 * front) as u8));
                s.glyph(mark, (egui_phosphor::fill::PLAY, filled()), 20.0, tint(60.0 + 180.0 * front, 1.0), 0.0, k / u);
                // the time bar along its foot
                let bar = Rect::from_min_max(pos2(r.left() + 10.0 * k, r.bottom() - 12.0 * k), pos2(r.right() - 10.0 * k, r.bottom() - 8.0 * k));
                s.p.rect_filled(bar, 2.0 * k, tint(30.0, front));
                let played = span(x, 0.05, 0.8) * front;
                s.p.rect_filled(bar.with_max_x(bar.left() + bar.width() * played), 2.0 * k, VIDEO_RED.gamma_multiply(front));
                let foot = r.left_bottom() + vec2(0.0, 12.0 * k);
                s.p.circle_filled(foot + vec2(13.0, 12.0) * k, 12.0 * k, tint(30.0, front * front));
                s.p.rect_filled(Rect::from_min_size(foot + vec2(34.0, 3.0) * k, vec2(130.0, 7.0) * k), 3.0 * k, tint(44.0, front * front));
                s.p.rect_filled(Rect::from_min_size(foot + vec2(34.0, 16.0) * k, vec2(78.0, 6.0) * k), 3.0 * k, tint(24.0, front * front));
            }),
            Ghost::Look => {
                let lens = self.at((t * 1.15 - 1.2).sin() * 104.0, (t * 1.9).sin() * 44.0);
                // brighter under the lens
                let lit = |r: Rect| 1.0 - (r.distance_to_pos(lens) / (30.0 * u)).min(1.0);
                for i in 0..4 {
                    let k = ease(t, i as f32 * 0.08, 0.5);
                    let at = self.at(-140.0, -86.0 + i as f32 * 46.0 + 10.0 * (1.0 - k));
                    let w = [150.0, 196.0, 122.0, 170.0][i];
                    for (x, y, w, h, radius, a) in [(0.0, 0.0, 34.0, 34.0, 6.0, 20.0), (48.0, 6.0, w, 9.0, 4.5, 26.0), (48.0, 22.0, w * 0.6, 7.0, 3.5, 14.0)] {
                        let r = Rect::from_min_size(at + vec2(x, y) * u, vec2(w, h) * u);
                        let near = lit(r);
                        self.p.rect_filled(r.expand(2.0 * near * u), radius * u, tint(a + 60.0 * near, k));
                    }
                }
                let k = ease(t, 0.3, 0.4);
                self.p.circle_filled(lens, 27.0 * u, tint(12.0, k));
                self.p.circle_stroke(lens, 27.0 * u, Stroke::new(4.0 * u, accent.gamma_multiply(k)));
                self.line(vec![lens + Vec2::splat(20.5) * u, lens + Vec2::splat(37.0) * u], 6.0, accent.gamma_multiply(k));
            }
            Ghost::Talk | Ghost::Hush => {
                let off = ghost == Ghost::Hush;
                let x = if off { 0.4 } else { (t % 4.2) / 4.2 };
                let (come, leave) = (if off { ease(t, 0.0, 0.4) } else { ease(x, 0.0, 0.1) }, if off { 0.0 } else { span(x, 0.9, 1.0) });
                let k = come * (1.0 - leave);
                let c = self.at(0.0, 10.0 * (1.0 - come) - 14.0 * leave);
                let bubble = Rect::from_center_size(c - vec2(0.0, 8.0) * u, vec2(172.0, 92.0) * u);
                self.p.rect_filled(bubble, 24.0 * u, tint(26.0, k));
                let foot = bubble.left_bottom() + vec2(34.0, 0.0) * u;
                self.p.add(egui::Shape::convex_polygon(vec![foot, foot + vec2(24.0, 0.0) * u, foot + vec2(2.0, 20.0) * u], tint(26.0, k), Stroke::NONE));
                // typed, then there to read
                let (typing, said) = if off { (1.0, 0.0) } else { (1.0 - span(x, 0.48, 0.54), span(x, 0.54, 0.66)) };
                for i in 0..3 {
                    let hop = if off { 0.0 } else { (t * 6.4 - i as f32 * 0.8).sin().max(0.0) };
                    let dot = bubble.center() + vec2((i as f32 - 1.0) * 24.0, -9.0 * hop) * u;
                    self.p.circle_filled(dot, 7.0 * u, tint(90.0 + 130.0 * hop, k * typing));
                }
                for (y, w, a) in [(-14.0, 116.0, 110.0), (6.0, 74.0, 60.0)] {
                    let left = bubble.center() + vec2(-60.0, y) * u;
                    self.block(Rect::from_min_size(left, vec2(w * said, 9.0) * u), 4.5, a, k * said);
                }
                if off {
                    let cut = ease(t, 0.4, 0.4);
                    let from = self.at(-66.0, 58.0);
                    self.line(vec![from, from + vec2(132.0, -132.0) * cut * u], 5.0, tint(190.0, cut));
                }
            }
            Ghost::Bell => {
                let x = t % 3.4;
                let swing = 0.42 * (-1.5 * x).exp() * (x * 9.0).sin();
                let k = ease(t, 0.0, 0.4);
                // hung from its top
                let hook = self.at(0.0, -46.0);
                let c = hook + egui::emath::Rot2::from_angle(swing) * vec2(0.0, 46.0) * u;
                self.glyph(c, (icon::BELL, FontFamily::Proportional), 92.0, tint(170.0, k), swing, 1.0);
                for (i, side) in [(0, PI), (1, 0.0)] {
                    let ring = span(x, 0.05 + 0.12 * i as f32, 0.7 + 0.12 * i as f32);
                    if ring < 1.0 {
                        self.arc(self.at(0.0, -6.0), 52.0 + 20.0 * ring, side - 0.4, 0.8, 3.0, accent.gamma_multiply(ring.min(1.0 - ring) * 2.0));
                    }
                }
            }
            Ghost::Cut => {
                let k = ease(t, 0.0, 0.5);
                let ends = [-118.0 - 14.0 * (1.0 - k), 118.0 + 14.0 * (1.0 - k)];
                self.glyph(self.at(ends[0], 0.0), (icon::MONITOR, FontFamily::Proportional), 60.0, tint(190.0, k), 0.0, 1.0);
                self.glyph(self.at(ends[1], 0.0), (icon::GLOBE, FontFamily::Proportional), 60.0, tint(70.0, k), 0.0, 1.0);
                for i in 0..13 {
                    let x = -72.0 + i as f32 * 12.0;
                    // the loose ends hang over the gap
                    let near = (1.0 - (x.abs() - 10.0).max(0.0) / 26.0).max(0.0);
                    if x.abs() > 10.0 {
                        self.p.circle_filled(self.at(x, 9.0 * near * near), 2.2 * u, tint(if x < 0.0 { 100.0 } else { 50.0 }, k));
                    }
                }
                // what's sent gets as far as the gap, and falls
                let x = (t % 2.2) / 2.2;
                let run = (x / 0.42).min(1.0);
                let fall = ((x - 0.42) / 0.4).clamp(0.0, 1.0);
                let at = self.at(-72.0 + 60.0 * run + 16.0 * fall, 8.0 * (run - 0.6).max(0.0) * 2.5 + 72.0 * fall * fall);
                self.p.circle_filled(at, 6.0 * u, accent.gamma_multiply(k * span(x, 0.0, 0.08) * (1.0 - span(fall, 0.5, 1.0))));
            }
        }
    }
}

/// The scene on its own, `height` tall, in the middle of the width there is. `name` is for screen readers.
/// Gives back how long it has been up. Without `moving` it holds one pose.
pub(crate) fn scene(ui: &mut Ui, ghost: Ghost, name: &str, height: f32, accent: Color32, moving: bool) -> f32 {
    let (area, resp) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, name));
    let now = ui.input(|i| i.time);
    let id = egui::Id::new(("scene", name));
    let (mut since, last) = ui.data(|d| d.get_temp::<(f64, f64)>(id)).unwrap_or((now, now));
    // it was away: it comes up again from the start
    if now - last > 1.0 {
        since = now;
    }
    ui.data_mut(|d| d.insert_temp(id, (since, now)));
    let mut t = (now - since) as f32;
    let set = t > 1.8;
    if !moving {
        t = t.min(1.8);
    }
    let hover = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.25);
    if ui.is_rect_visible(area) {
        let p = ui.painter().with_clip_rect(area.expand(4.0).intersect(ui.clip_rect()));
        Stage { p: &p, c: area.center(), u: height / 216.0, room: area.width() / 2.0, t, hover, accent }.draw(ghost);
        if !set {
            ui.ctx().request_repaint();
        } else if moving && ghost != Ghost::Hush && ui.input(|i| i.focused) {
            ui.ctx().request_repaint_after(Duration::from_millis(33));
        }
    }
    t
}

/// What couldn't be read, and whether to try again. The line breaking off says it wasn't reached; any other
/// reason, like YouTube refusing for a while, can't be drawn and is said.
pub(crate) fn trouble(ui: &mut Ui, why: &str, accent: Color32, moving: bool) -> bool {
    scene(ui, Ghost::Cut, why, 176.0, accent, moving);
    if !why.starts_with("Couldn't reach") && !why.starts_with("Couldn't load") {
        ui.vertical_centered(|ui| ui.label(RichText::new(why).size(14.0).color(TEXT2)));
        ui.add_space(12.0);
    }
    ui.vertical_centered(|ui| pill(ui, "Try again", white(26), TEXT).clicked()).inner
}

impl App {
    /// A page with nothing on it: the scene, and the ways to get something there.
    pub(crate) fn empty_state(&mut self, ui: &mut Ui, ghost: Ghost, name: &str, actions: &[Go]) {
        let spare = ui.available_height() - 216.0 - 80.0;
        ui.add_space((spare * 0.36).clamp(0.0, 200.0));
        let t = scene(ui, ghost, name, 216.0, self.aura.accent, self.lib.settings.motion);
        // the buttons rise in after the scene
        let k = ease(t, 0.35, 0.5);
        ui.add_space(20.0 + 8.0 * (1.0 - k));
        self.go_buttons(ui, actions, k);
    }

    /// The ways out of an empty place, side by side, faded in by `k`.
    pub(crate) fn go_buttons(&mut self, ui: &mut Ui, actions: &[Go], k: f32) {
        if actions.is_empty() {
            return;
        }
        let accent = self.aura.accent;
        let font = FontId::new(14.0, semibold());
        let widths: f32 =
            actions.iter().map(|a| ui.painter().layout_no_wrap(a.label(), font.clone(), TEXT).size().x + 28.0).sum::<f32>() + 8.0 * (actions.len() - 1) as f32;
        let mut go = None;
        ui.horizontal(|ui| {
            // the whole row fades as one: fading colors one by one left the dark label on the accent button showing
            ui.set_opacity(k);
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.add_space(((ui.available_width() - widths) / 2.0).max(0.0));
            for (i, a) in actions.iter().enumerate() {
                // the first is the likely next step
                let (fill, color) = if i == 0 { (accent, INK) } else { (white(22), TEXT) };
                if pill(ui, &a.label(), fill, color).clicked() {
                    go = Some(*a);
                }
            }
        });
        match go {
            Some(Go::Search) => {
                self.yt_query.clear();
                self.set_view(View::YouTube);
            }
            Some(Go::Radio) => self.set_view(View::Radio),
            Some(Go::Import) => self.import_modal = Some((String::new(), true)),
            Some(Go::Bring) => self.open_import(None),
            Some(Go::NewList) => self.name_list(None),
            None => {}
        }
    }
}
