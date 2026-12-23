//! Empty places: what a page shows before there is anything on it. A small scene that sets itself
//! up when the page opens, a line on what will be here, and the way to get it there.

use super::*;

/// What stands in for the missing things.
#[derive(Clone, Copy)]
pub(crate) enum Ghost {
    /// Songs: a record sliding out of its sleeve, covers fanned out behind it
    Records,
    /// Artists: round faces
    Faces,
    /// Anything else on square covers, with this icon on the front one
    Covers(&'static str),
}

/// Where the buttons under it lead.
#[derive(Clone, Copy)]
pub(crate) enum Go {
    Search,
    Radio,
    Import,
    /// A file with your YouTube subscriptions, and where YouTube makes one
    Channels,
    Takeout,
}

impl Go {
    fn label(self) -> String {
        match self {
            Go::Search => format!("{}  Search for a song", icon::MAGNIFYING_GLASS),
            Go::Radio => format!("{}  Tune in to radio", icon::RADIO),
            Go::Import => format!("{}  Import a playlist", icon::DOWNLOAD_SIMPLE),
            Go::Channels => format!("{}  Import subscriptions", icon::DOWNLOAD_SIMPLE),
            Go::Takeout => format!("{}  Get the file from Google", icon::ARROW_SQUARE_OUT),
        }
    }
}

/// How far an entrance that starts `delay` s after the page opened and lasts `dur` s has come, eased.
fn ease(t: f64, delay: f64, dur: f64) -> f32 {
    let k = ((t - delay) / dur).clamp(0.0, 1.0) as f32;
    1.0 - (1.0 - k).powi(3)
}

impl App {
    pub(crate) fn empty_state(&mut self, ui: &mut Ui, ghost: Ghost, title: &str, sub: &str, actions: &[Go]) {
        let t = ui.input(|i| i.time) - self.view_since;
        let accent = self.aura.accent;
        let front: f32 = 168.0;
        let (area, resp) = ui.allocate_exact_size(vec2(ui.available_width(), front + 48.0), Sense::hover());
        let hover = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.25);
        let spread = ease(t, 0.0, 0.7) + 0.12 * hover;
        let c = area.center();
        let p = ui.painter().with_clip_rect(area);
        let p = &p;
        let round = matches!(ghost, Ghost::Faces);
        // wider apart for a record, which comes out between them
        let apart: f32 = if matches!(ghost, Ghost::Records) { 0.92 } else { 0.62 };
        // and closer together when the page is narrow, so the outer ones stay on it
        let apart = apart.min((area.width() / 2.0 - front * 0.31) / (2.0 * front));
        // the cards behind, outermost first, fanning out from under the front one
        for (step, scale, alpha) in [(2.0, 0.62, 5u8), (1.0, 0.8, 9u8)] {
            for side in [-1.0, 1.0] {
                let size = front * scale;
                let x = c.x + side * spread * step * front * apart;
                let card = Rect::from_center_size(pos2(x, c.y), Vec2::splat(size));
                let fade = spread.min(1.0);
                if round {
                    p.circle_filled(card.center(), size / 2.0, white((alpha as f32 * fade) as u8));
                    p.circle_stroke(card.center(), size / 2.0, Stroke::new(1.0, white((18.0 * fade) as u8)));
                } else {
                    p.rect_filled(card, 12, white((alpha as f32 * fade) as u8));
                    p.rect_stroke(card, 12, Stroke::new(1.0, white((18.0 * fade) as u8)), egui::StrokeKind::Inside);
                }
            }
        }
        let rise_in = ease(t, 0.1, 0.6);
        let card = Rect::from_center_size(c + vec2(0.0, 12.0 * (1.0 - rise_in)), Vec2::splat(front));
        match ghost {
            Ghost::Records => {
                // shifted left so the record coming out stays in the middle
                let out = 0.72 * ease(t, 0.45, 0.9) + 0.14 * hover;
                viz::sleeve(p, card.translate(vec2(-front * 0.31 * out, 0.0)), out, accent, 14);
            }
            Ghost::Faces => {
                p.circle_filled(card.center(), front / 2.0, MENU);
                p.circle_filled(card.center(), front / 2.0, white(8));
                p.circle_stroke(card.center(), front / 2.0, Stroke::new(1.0, white(26)));
                p.text(card.center(), egui::Align2::CENTER_CENTER, icon::USER, FontId::proportional(48.0), white(70));
            }
            Ghost::Covers(ic) => {
                p.rect_filled(card, 14, MENU);
                p.rect_filled(card, 14, white(8));
                p.rect_stroke(card, 14, Stroke::new(1.0, white(26)), egui::StrokeKind::Inside);
                let color = if ic == icon::HEART { HEART_RED } else { accent.gamma_multiply(0.85) };
                p.text(card.center(), egui::Align2::CENTER_CENTER, ic, FontId::proportional(48.0), color);
            }
        }
        if t < 1.6 || hover > 0.0 && hover < 1.0 {
            ui.ctx().request_repaint();
        }

        // the words and the buttons rise in after the scene
        let words = ease(t, 0.35, 0.5);
        ui.add_space(8.0 + 8.0 * (1.0 - words));
        let fade = |c: Color32| c.gamma_multiply(words);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new(title).font(FontId::new(36.0, serif())).color(fade(TEXT)));
            ui.add_space(2.0);
            ui.label(RichText::new(sub).size(14.0).color(fade(MUTED)));
        });
        ui.add_space(20.0);
        self.go_buttons(ui, actions, words, true);
    }

    /// The ways out of an empty place, side by side, faded in by `k`.
    pub(crate) fn go_buttons(&mut self, ui: &mut Ui, actions: &[Go], k: f32, centered: bool) {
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
            if centered {
                ui.add_space(((ui.available_width() - widths) / 2.0).max(0.0));
            }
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
            Some(Go::Channels) => self.import_channels(),
            Some(Go::Takeout) => self.ctx.open_url(egui::OpenUrl::new_tab("https://takeout.google.com/settings/takeout/custom/youtube")),
            None => {}
        }
    }
}
