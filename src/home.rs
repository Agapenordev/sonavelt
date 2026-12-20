//! Home: a turning stage of picks for you, then your own songs, playlists and stations.

use super::*;
use egui::epaint::{Mesh, Vertex};

fn faded(ui: &Ui, a: f32) -> egui::Painter {
    let mut p = ui.painter().clone();
    p.multiply_opacity(a);
    p
}

pub(crate) fn section(ui: &mut Ui, title: &str, sub: &str, a: f32) {
    ui.add_space(28.0);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), if sub.is_empty() { 36.0 } else { 56.0 }), Sense::hover());
    let p = faded(ui, a);
    let o = vec2(0.0, 10.0 * (1.0 - a));
    text(&p, r.min + o, title, 32.0, TEXT, r.width(), serif());
    if !sub.is_empty() {
        text(&p, r.min + o + vec2(0.0, 38.0), sub, 13.0, MUTED, r.width(), FontFamily::Proportional);
    }
    ui.add_space(14.0);
}

/// A dark fade up from the bottom of a tile, under its caption.
fn play_badge(p: &egui::Painter, c: egui::Pos2, r: f32, a: f32, pause: bool) {
    p.circle_filled(c, r, black((150.0 * a) as u8));
    p.circle_stroke(c, r, Stroke::new(1.0, white((40.0 * a) as u8)));
    play_glyph(p, c, r, TEXT.gamma_multiply(a), pause);
}

impl App {
    /// Right-click menu for one song of `list`.
    fn song_menu(&mut self, resp: &egui::Response, i: usize, list: &[Track]) -> Option<RowAct> {
        let names = self.lib.playlist_names();
        let none = HashSet::new();
        let c = RowCtx {
            lib: &self.lib,
            current: self.current.as_ref(),
            playing_idx: None,
            names: &names,
            removable: false,
            suggested: true,
            why: Some(&self.home.why),
            playing: self.playing(),
            level: self.level,
            accent: self.aura.accent,
            selected: &none,
            reorderable: false,
            offline: self.offline,
        };
        let mut act = None;
        context_menu(resp, i, &list[i], c.lib.is_fav(&list[i]), &c, &mut act);
        act
    }

    // ---------- Stage ----------

    /// Overview: the songs you played lately, on the turning stage.
    pub(crate) fn stage_page(&mut self, ui: &mut Ui) {
        let since = self.view_since;
        let mut seen = HashSet::new();
        let recent: Vec<Track> = self.lib.recent.iter().filter(|t| seen.insert(t.key())).take(12).cloned().collect();
        section(ui, "Jump back in", "What you played lately", rise(ui, since, 0));
        if recent.is_empty() {
            let sub = "Every song you play lands here, ready to pick up where you left off";
            self.empty_state(
                ui,
                crate::empty::Ghost::Records,
                "Nothing played yet",
                sub,
                &[crate::empty::Go::Search, crate::empty::Go::Radio, crate::empty::Go::Import],
            );
            return;
        }
        self.stage(ui, &recent, rise(ui, since, 1));
    }

    /// Made for you: the playlists made for you, then every row of picks.
    pub(crate) fn made_for_you(&mut self, ui: &mut Ui) {
        let since = self.view_since;
        let mut k = 0;
        if !self.home.mixes.is_empty() {
            section(ui, "Playlists for you", "Made from what you play", rise(ui, since, 0));
            self.mix_shelf(ui, rise(ui, since, 1));
            k = 2;
        }
        let shelves: Vec<recommend::Shelf> = self.home.shelves.clone();
        for (n, mut shelf) in shelves.into_iter().enumerate() {
            shelf.tracks.retain(|t| !self.lib.dismissed(t));
            if shelf.tracks.is_empty() {
                continue;
            }
            section(ui, &shelf.title, &shelf.subtitle, rise(ui, since, k));
            self.shelf(ui, n, &shelf, rise(ui, since, k + 1));
            k += 2;
        }
    }

    /// One row of picks, as many as fit the width; the ones in view count as seen for the recommender.
    fn shelf(&mut self, ui: &mut Ui, n: usize, shelf: &recommend::Shelf, a: f32) {
        let gap = 20.0;
        let width = ui.available_width() - 12.0;
        let (cols, cw) = card_columns(width, 176.0, gap);
        let (band, _) = ui.allocate_exact_size(vec2(width, cw + 64.0), Sense::hover());
        if !self.private && ui.clip_rect().contains(band.center()) {
            for t in shelf.tracks.iter().take(cols).filter(|t| self.home.why.contains_key(&t.key())) {
                if self.shown.insert(t.key()) {
                    *self.lib.feedback.impressions.entry(t.key()).or_default() += 1;
                }
            }
        }
        let band = band.translate(vec2(0.0, 14.0 * (1.0 - a)));
        let names = self.lib.playlist_names();
        let none = HashSet::new();
        let row = RowCtx {
            lib: &self.lib,
            current: self.current.as_ref(),
            playing_idx: None,
            names: &names,
            removable: false,
            suggested: true,
            why: Some(&self.home.why),
            playing: self.playing(),
            level: self.level,
            accent: self.aura.accent,
            selected: &none,
            reorderable: false,
            offline: self.offline,
        };
        let mut act = None;
        let o = ui.opacity();
        ui.multiply_opacity(a);
        for (i, t) in shelf.tracks.iter().take(cols).enumerate() {
            let rect = Rect::from_min_size(band.min + vec2(i as f32 * (cw + gap), 0.0), vec2(cw, cw + 64.0));
            if let Some(x) = card(ui, rect, cw, i, t, &row, &mut self.art, &format!("shelf{n}")) {
                act = Some(x);
            }
        }
        ui.set_opacity(o);
        if let Some(x) = act {
            self.apply(x, &shelf.tracks);
        }
    }

    /// Playlists made for you, as cards with a cover of their first four songs; a click opens one.
    fn mix_shelf(&mut self, ui: &mut Ui, a: f32) {
        let gap = 20.0;
        let width = ui.available_width() - 12.0;
        let (cols, cw) = card_columns(width, 176.0, gap);
        let (band, _) = ui.allocate_exact_size(vec2(width, cw + 64.0), Sense::hover());
        let band = band.translate(vec2(0.0, 14.0 * (1.0 - a)));
        let p = faded(ui, a);
        let (mut open, mut play) = (None, None);
        for (i, mix) in self.home.mixes.iter().take(cols).enumerate() {
            let rect = Rect::from_min_size(band.min + vec2(i as f32 * (cw + gap), 0.0), vec2(cw, cw + 64.0));
            let resp = ui.interact(rect, ui.id().with(("mix", i)), Sense::click());
            let hover = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.15);
            let img = Rect::from_min_size(rect.min, vec2(cw, cw)).translate(vec2(0.0, -4.0 * hover));
            collage_art(&p, &mut self.art, &mix.tracks, img, 10);
            let btn = img.right_bottom() - vec2(30.0, 30.0);
            if hover > 0.0 {
                p.rect_filled(img, 10, black((50.0 * hover) as u8));
                play_badge(&p, btn + vec2(0.0, 6.0 * (1.0 - hover)), 20.0, hover, false);
            }
            text(&p, rect.min + vec2(2.0, cw + 12.0), &mix.title, 15.0, TEXT, cw - 4.0, semibold());
            text(&p, rect.min + vec2(2.0, cw + 33.0), &count(mix.tracks.len(), "song"), 13.0, TEXT2, cw - 4.0, FontFamily::Proportional);
            if resp.on_hover_text(&mix.subtitle).clicked() {
                let on_btn = ui.input(|i| i.pointer.interact_pos()).is_some_and(|q| q.distance(btn) < 24.0);
                if on_btn { play = Some(i) } else { open = Some(i) }
            }
        }
        if let Some(i) = play {
            self.play_list(self.home.mixes[i].tracks.clone(), 0);
        }
        if let Some(i) = open {
            self.set_view(View::Mix(i));
        }
    }

    fn stage(&mut self, ui: &mut Ui, picks: &[Track], a: f32) {
        let n = picks.len();
        let width = ui.available_width() - 12.0;
        let s = (width * 0.3).clamp(190.0, 300.0);
        let (band, resp) = ui.allocate_exact_size(vec2(width, s + 128.0), Sense::click());
        let p = faded(ui, a);
        let (mut idx, mut pos) = self.stage;
        idx = idx.min(n - 1);
        // the sweep starts three covers in, past the end when fewer have been played
        pos = pos.min((n - 1) as f32);
        // sideways scrolling (touchpad, Shift+wheel) turns the stage
        if resp.hovered() {
            let dx = ui.input(|i| i.smooth_scroll_delta.x);
            let acc_id = ui.id().with("stage-acc");
            let mut acc = ui.ctx().data(|d| d.get_temp::<f32>(acc_id)).unwrap_or(0.0) + dx;
            if acc.abs() > 50.0 {
                idx = if acc > 0.0 { idx.saturating_sub(1) } else { (idx + 1).min(n - 1) };
                acc = 0.0;
            }
            ui.ctx().data_mut(|d| d.insert_temp(acc_id, acc));
        }
        let dt = ui.input(|i| i.stable_dt).min(0.05);
        pos += (idx as f32 - pos) * (1.0 - (-dt * 9.0).exp());
        if (idx as f32 - pos).abs() < 0.002 {
            pos = idx as f32;
        } else {
            ui.ctx().request_repaint();
        }
        let cy = band.top() + s / 2.0 + 10.0;
        let cx = band.center().x;
        // place every cover, then draw from the back
        let pointer = ui.input(|i| i.pointer.hover_pos());
        let mut placed: Vec<(usize, f32, Rect)> = (0..n)
            .filter_map(|i| {
                let o = i as f32 - pos;
                let d = o.abs();
                (d < 3.6).then(|| {
                    let f = if d < 1.0 { d * s * 0.66 } else { s * 0.66 + (d - 1.0) * s * 0.3 };
                    let sc = 1.0 - 0.24 * d.min(1.0) - 0.07 * (d - 1.0).max(0.0);
                    let w = s * sc * (1.0 - 0.42 * d.min(1.0));
                    (i, o, Rect::from_center_size(pos2(cx + o.signum() * f, cy), vec2(w, s * sc)))
                })
            })
            .collect();
        placed.sort_by(|x, y| y.1.abs().total_cmp(&x.1.abs()));
        let hovered = pointer.and_then(|q| placed.iter().rev().find(|(_, _, r)| r.contains(q)).map(|(i, ..)| *i));
        let playing = self.playing();
        let accent = self.aura.accent;
        let is_cur = |t: &Track| self.current.as_ref().is_some_and(|c| c.source == t.source);
        let cur_idx = picks.iter().position(is_cur);
        for (i, o, r) in &placed {
            let d = o.abs();
            let tint = Color32::from_gray((255.0 * (1.0 - 0.22 * d.min(2.5))) as u8).gamma_multiply((3.6 - d).clamp(0.0, 1.0));
            let t = &picks[*i];
            // the edge facing the middle stays full height, the far edge shrinks: a cover turned toward you
            let far = 1.0 - 0.14 * d.min(1.0);
            let (hl, hr) = if *o > 0.0 { (1.0, far) } else { (far, 1.0) };
            // the cover in front glows softly in the color of what's playing and stands flat, with round corners
            let front = (1.0 - d * 2.0).clamp(0.0, 1.0);
            if front > 0.0 {
                let glow = egui::Shadow { offset: [0, 14], blur: 60, spread: 0, color: accent.gamma_multiply(0.3 * front) };
                p.add(glow.as_shape(*r, 14));
            }
            match self.art.get(t) {
                _ if d < 0.02 => art_img(&p, &mut self.art, t, *r, 14),
                Some(art) => {
                    let uv = art::cover_uv(art.aspect, Rect::from_center_size(r.center(), Vec2::splat(r.height())));
                    let mut mesh = Mesh::with_texture(art.tex.id());
                    let cols = 8;
                    for c in 0..=cols {
                        let u = c as f32 / cols as f32;
                        let h = r.height() * (hl + (hr - hl) * u);
                        let x = r.left() + r.width() * u;
                        let ux = uv.left() + uv.width() * u;
                        mesh.vertices.push(Vertex { pos: pos2(x, r.center().y - h / 2.0), uv: pos2(ux, uv.top()), color: tint });
                        mesh.vertices.push(Vertex { pos: pos2(x, r.center().y + h / 2.0), uv: pos2(ux, uv.bottom()), color: tint });
                    }
                    for c in 0..cols as u32 {
                        let k = c * 2;
                        mesh.add_triangle(k, k + 1, k + 2);
                        mesh.add_triangle(k + 1, k + 3, k + 2);
                    }
                    p.add(mesh);
                }
                None => art_img(&p, &mut self.art, t, *r, 10),
            }
            if cur_idx == Some(*i) {
                let (y, k) = (r.center().y, (3.6 - d).clamp(0.0, 1.0));
                let corners = vec![
                    pos2(r.left(), y - r.height() * hl / 2.0),
                    pos2(r.right(), y - r.height() * hr / 2.0),
                    pos2(r.right(), y + r.height() * hr / 2.0),
                    pos2(r.left(), y + r.height() * hl / 2.0),
                ];
                if d < 0.02 {
                    p.rect_stroke(*r, 14, Stroke::new(2.5, accent), egui::StrokeKind::Inside);
                } else {
                    p.add(egui::Shape::closed_line(corners, Stroke::new(2.5, accent.gamma_multiply(k))));
                }
                let tag = Rect::from_min_size(pos2(r.left() + 10.0, y - r.height() * hl / 2.0 + 10.0), vec2(28.0, 24.0));
                p.rect_filled(tag, 8, black((170.0 * k) as u8));
                viz::eq(&p, tag.center() + vec2(1.0, 0.0), ui.input(|i| i.time) as f32, self.level, playing, accent.gamma_multiply(k));
            }
            if d < 0.02 && cur_idx != Some(*i) {
                p.rect_stroke(*r, 14, Stroke::new(1.0, white(40)), egui::StrokeKind::Inside);
            }
            if front > 0.0 {
                let h = ui.ctx().animate_bool_with_time(ui.id().with("stage-play"), hovered == Some(*i), 0.15);
                play_badge(&p, r.center(), 26.0 + 2.0 * h, front * (0.8 + 0.2 * h), cur_idx == Some(*i) && playing);
            }
        }
        // arrows
        let mut step = 0i32;
        for (dir, ic, x) in [(-1, icon::CARET_LEFT, band.left() + 24.0), (1, icon::CARET_RIGHT, band.right() - 24.0)] {
            let c = pos2(x, cy);
            let id = ui.id().with(("stage-arrow", dir));
            let r = ui.interact(Rect::from_center_size(c, Vec2::splat(40.0)), id, Sense::click());
            let h = ui.ctx().animate_bool_with_time(id, r.hovered(), 0.15);
            p.circle_filled(c, 18.0, black((90.0 + 40.0 * h) as u8));
            p.circle_stroke(c, 18.0, Stroke::new(1.0, white((22.0 + 20.0 * h) as u8)));
            p.text(c, egui::Align2::CENTER_CENTER, ic, FontId::proportional(18.0), TEXT);
            if r.clicked() {
                step = dir;
            }
        }
        if step != 0 {
            idx = (idx as i32 + step).clamp(0, n as i32 - 1) as usize;
        } else if resp.clicked()
            && let Some(i) = hovered
        {
            if i == idx && cur_idx == Some(i) {
                self.toggle_play();
            } else if i == idx {
                self.play_list(picks.to_vec(), i);
            } else {
                idx = i;
            }
        }
        if let Some(i) = hovered
            && let Some(x) = self.song_menu(&resp, i, picks)
        {
            self.apply(x, picks);
        }
        // caption of the cover in front, fading across the turn
        let near = pos.round() as usize;
        if !self.private && a >= 1.0 && self.home.why.contains_key(&picks[near].key()) && self.shown.insert(picks[near].key()) {
            *self.lib.feedback.impressions.entry(picks[near].key()).or_default() += 1;
        }
        let vis = (1.0 - 2.0 * (pos - near as f32).abs()).clamp(0.0, 1.0);
        let t = &picks[near];
        let (title, artist) = shown(t);
        let ty = cy + s / 2.0 + 18.0;
        for (line, y, font, color) in [
            (&title, ty, FontId::new(22.0, semibold()), if cur_idx == Some(near) { accent } else { TEXT }),
            (&artist, ty + 30.0, FontId::proportional(14.0), TEXT2),
        ] {
            let mut job = egui::text::LayoutJob::single_section(line.clone(), egui::TextFormat::simple(font, color.gamma_multiply(vis)));
            job.wrap = egui::text::TextWrapping::truncate_at_width(s * 1.8);
            let g = p.layout_job(job);
            p.galley(pos2(cx - g.size().x / 2.0, y), g, color);
        }
        if let Some(why) = self.home.why.get(&t.key()) {
            let g = p.layout_no_wrap(why.clone(), FontId::proportional(12.5), TEXT2.gamma_multiply(vis));
            let pill = Rect::from_center_size(pos2(cx, ty + 66.0), g.size() + vec2(20.0, 8.0));
            p.rect_filled(pill, 12, white((18.0 * vis) as u8));
            p.galley(pill.center() - g.size() / 2.0, g, TEXT2);
        }
        self.stage = (idx, pos);
    }
}
