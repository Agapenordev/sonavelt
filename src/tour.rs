//! The first-run tour: the window dims, a light moves from place to place, and a card beside it
//! says what each one is for. Skippable at any step, and started again from Settings.

use super::*;

/// One stop: the place it lights up (as recorded in `App::marks`), its title and what it says.
const STEPS: [(Option<&str>, &str, &str); 8] = [
    (None, "Welcome to Sonavelt", "A quick look around"),
    (Some("sides"), "Music and YouTube", "This button switches between the two"),
    (Some("search"), "Find any song", "Songs, artists and albums from YouTube"),
    (Some("radio"), "Tune in to radio", "Thousands of stations from around the world"),
    (Some("discover"), "Your music, sorted", "Your artists, songs and albums, and new ones picked for you"),
    (Some("library"), "Your library", "Press + to make a playlist or import one"),
    (Some("dock"), "The player", "Click the song for the lyrics"),
    (Some("settings"), "Make it yours", "Sound, background and more. Press ? for the shortcuts"),
];

pub(crate) struct Tour {
    step: usize,
    /// Only the button that switches sides, for those who get no tour or not yet
    hint: bool,
    /// When this step began, for the card's entrance
    since: f64,
    /// The lit area as drawn, gliding toward the step's place
    shown: Option<Rect>,
}

/// Where the card sits beside the lit area: pivot and anchor.
fn card_spot(hole: Rect, screen: Rect) -> (egui::Align2, egui::Pos2) {
    if hole.width() > screen.width() * 0.5 {
        (egui::Align2::CENTER_BOTTOM, pos2(screen.center().x, hole.top() - 20.0))
    } else if hole.center().x < screen.center().x && hole.top() < 60.0 {
        // beside its middle, the card would be pushed against the top of the window
        (egui::Align2::LEFT_TOP, pos2(hole.right() + 24.0, hole.top()))
    } else if hole.center().x < screen.center().x {
        (egui::Align2::LEFT_CENTER, pos2(hole.right() + 24.0, hole.center().y))
    } else {
        (egui::Align2::RIGHT_TOP, pos2(hole.right(), hole.bottom() + 16.0))
    }
}

/// The points around a rounded rectangle, the same number for any size, so two of them can be
/// stitched together.
fn rounded(r: Rect, radius: f32) -> Vec<egui::Pos2> {
    let rad = radius.min(r.width() / 2.0).min(r.height() / 2.0);
    let centers = [(r.right() - rad, r.bottom() - rad), (r.left() + rad, r.bottom() - rad), (r.left() + rad, r.top() + rad), (r.right() - rad, r.top() + rad)];
    centers
        .iter()
        .enumerate()
        .flat_map(|(k, &(x, y))| {
            (0..=8).map(move |i| {
                let a = (k as f32 * 90.0 + i as f32 * 11.25).to_radians();
                pos2(x + rad * a.cos(), y + rad * a.sin())
            })
        })
        .collect()
}

/// A dark veil over the window with a rounded hole in it.
fn dim_around(hole: Rect, screen: Rect, color: Color32) -> egui::Shape {
    let (inner, outer) = (rounded(hole, 10.0), rounded(screen.expand(40.0), 10.0));
    let n = inner.len() as u32;
    let mut mesh = egui::Mesh::default();
    for &v in inner.iter().chain(&outer) {
        mesh.colored_vertex(v, color);
    }
    for i in 0..n {
        let j = (i + 1) % n;
        mesh.add_triangle(i, j, n + i);
        mesh.add_triangle(j, n + j, n + i);
    }
    egui::Shape::mesh(mesh)
}

/// The next step after a press: Some(step), or None when the tour is over.
fn after(step: usize, forward: bool, steps: usize) -> Option<usize> {
    if forward { (step + 1 < steps).then_some(step + 1) } else { Some(step.saturating_sub(1)) }
}

impl App {
    pub(crate) fn start_tour(&mut self) {
        self.set_view(View::Home);
        self.tour = Some(Tour { step: 0, hint: false, since: self.ctx.input(|i| i.time), shown: None });
    }

    fn end_tour(&mut self) {
        let Some(tour) = self.tour.take() else { return };
        self.lib.tour_pending &= tour.hint;
        self.lib.switch_shown |= self.lib.settings.youtube();
        self.lib.save();
    }

    /// Draws the tour over everything, if one is on, and takes all input while it is.
    pub(crate) fn tour(&mut self, ctx: &egui::Context) {
        if self.tour.is_none() && (self.tools_missing.is_empty() || self.tools_later) {
            let both = self.lib.settings.music() && self.lib.settings.youtube();
            if self.lib.tour_pending && self.tube.side == tube::Side::Music {
                self.start_tour();
            } else if both && !self.lib.switch_shown && self.view != View::NowPlaying {
                self.tour = Some(Tour { step: 0, hint: true, since: ctx.input(|i| i.time), shown: None });
            }
        }
        let accent = self.aura.accent;
        // nothing to switch between without YouTube
        let youtube = self.lib.settings.youtube();
        let Some(tour) = &mut self.tour else { return };
        let hint = tour.hint;
        let steps: Vec<_> = STEPS.into_iter().filter(|s| if s.0 == Some("sides") { youtube } else { !hint }).collect();
        let screen = ctx.content_rect();
        let (now, dt) = ctx.input(|i| (i.time, i.stable_dt.min(0.1)));
        let (place, title, words) = steps[tour.step];
        let target = place.and_then(|k| self.marks.get(k)).map(|r| r.expand(6.0)).unwrap_or(Rect::from_center_size(screen.center(), Vec2::ZERO));
        let shown = tour.shown.get_or_insert(target);
        let k = 1.0 - (-dt * 12.0).exp();
        *shown = Rect::from_min_max(shown.min.lerp(target.min, k), shown.max.lerp(target.max, k));
        let hole = *shown;
        let gliding = (hole.min - target.min).length() + (hole.max - target.max).length() > 0.5;
        let t = (now - tour.since) as f32;
        let step = tour.step;

        let mut go: Option<bool> = None;
        let mut skip = false;
        egui::Area::new("tour_dim".into()).order(egui::Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
            // takes the clicks meant for the app underneath
            ui.allocate_rect(screen, Sense::click_and_drag());
            let p = ui.painter();
            p.add(dim_around(hole, screen, black(175)));
            if hole.width() > 4.0 {
                p.rect_stroke(hole, 10, Stroke::new(2.0, accent), egui::StrokeKind::Outside);
            }
        });

        let (pivot, at) = if place.is_none() { (egui::Align2::CENTER_CENTER, screen.center()) } else { card_spot(target, screen) };
        let rise = ease((t / 0.25).clamp(0.0, 1.0));
        egui::Area::new("tour_card".into()).order(egui::Order::Tooltip).pivot(pivot).fixed_pos(at + vec2(0.0, 8.0 * (1.0 - rise))).constrain(true).show(
            ctx,
            |ui| {
                ui.set_opacity(rise);
                egui::Frame::new().fill(MENU).stroke(Stroke::new(1.0, HAIR)).corner_radius(14).inner_margin(Margin::same(20)).show(ui, |ui| {
                    ui.set_width(320.0);
                    ui.spacing_mut().item_spacing.y = 6.0;
                    if place.is_none() {
                        ui.add(egui::Image::new((self.logo.id(), Vec2::splat(40.0))));
                        ui.add_space(6.0);
                    } else if !hint {
                        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 8.0), Sense::hover());
                        for i in 1..steps.len() {
                            let c = pos2(r.left() + 3.0 + (i - 1) as f32 * 14.0, r.center().y);
                            ui.painter().circle_filled(c, 3.0, if i == step { accent } else { white(40) });
                        }
                    }
                    ui.label(RichText::new(title).font(FontId::new(30.0, serif())).color(TEXT));
                    ui.label(RichText::new(words).size(14.0).color(TEXT2));
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let last = step + 1 == steps.len();
                        if !last && ui.add(egui::Label::new(RichText::new("Skip tour").size(13.0).color(MUTED)).sense(Sense::click())).clicked() {
                            skip = true;
                        }
                        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                            let next = match step {
                                _ if hint => "Got it",
                                0 => "Show me around",
                                _ if last => "Start listening",
                                _ => "Next",
                            };
                            if pill(ui, next, accent, INK).clicked() {
                                go = Some(true);
                            }
                            if step > 0 && pill(ui, "Back", white(22), TEXT).clicked() {
                                go = Some(false);
                            }
                        });
                    });
                });
            },
        );

        ctx.input(|i| {
            if i.key_pressed(Key::Escape) {
                skip = true;
            } else if i.key_pressed(Key::ArrowRight) || i.key_pressed(Key::Enter) {
                go = Some(true);
            } else if i.key_pressed(Key::ArrowLeft) {
                go = Some(false);
            }
        });
        if gliding || t < 0.3 {
            ctx.request_repaint();
        }
        if skip {
            return self.end_tour();
        }
        if let Some(forward) = go {
            match after(step, forward, steps.len()) {
                Some(n) if n != step => {
                    if let Some(tour) = &mut self.tour {
                        tour.step = n;
                        tour.since = now;
                    }
                }
                Some(_) => {}
                None => self.end_tour(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tour_goes_both_ways_and_ends_after_the_last_step() {
        assert_eq!(after(0, true, 8), Some(1));
        assert_eq!(after(0, false, 8), Some(0));
        assert_eq!(after(3, false, 8), Some(2));
        assert_eq!(after(7, true, 8), None);
    }

    #[test]
    fn the_card_sits_where_there_is_room() {
        let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(1600.0, 1000.0));
        let side = Rect::from_min_size(pos2(12.0, 120.0), vec2(240.0, 36.0));
        let bar = Rect::from_min_size(pos2(0.0, 912.0), vec2(1600.0, 88.0));
        let gear = Rect::from_min_size(pos2(1540.0, 24.0), vec2(32.0, 32.0));
        assert_eq!(card_spot(side, screen).0, egui::Align2::LEFT_CENTER);
        let switch = Rect::from_min_size(pos2(150.0, 36.0), vec2(40.0, 32.0));
        assert_eq!(card_spot(switch, screen), (egui::Align2::LEFT_TOP, pos2(214.0, 36.0)));
        assert_eq!(card_spot(bar, screen).0, egui::Align2::CENTER_BOTTOM);
        assert_eq!(card_spot(gear, screen).0, egui::Align2::RIGHT_TOP);
    }
}
