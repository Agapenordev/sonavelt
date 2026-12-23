//! The comments under a video, to read: YouTube takes new ones only from an account.

use super::*;
use clips::{dotted, face};
use tube::{Do, linked};
use youtube::{Comment, Comments};

/// Which comments an answer holds.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Part {
    /// All of them from the start, in the order at this place among `Comments::orders`
    Order(usize),
    More,
    /// The replies to one, or the ones after those already there
    Replies(String),
}

#[derive(Default)]
struct Replies {
    open: bool,
    loading: bool,
    list: Vec<Comment>,
    more: Option<String>,
}

/// The comments of the open video, as far as they were read.
#[derive(Default)]
pub(crate) struct Talk {
    all: Comments,
    order: usize,
    asked: bool,
    loading: bool,
    failed: bool,
    replies: HashMap<String, Replies>,
    /// Long ones that were opened to read in full
    whole: HashSet<String>,
    /// How tall each was when last drawn, with its replies: those out of sight only take their room
    tall: HashMap<String, f32>,
}

impl Talk {
    /// What to ask for a part; None when it's on its way or there's nothing to ask for.
    fn ask(&mut self, part: &Part, first: &str) -> Option<String> {
        if let Part::Replies(id) = part {
            let start = self.all.list.iter().find(|c| c.id == *id)?.replies.as_ref()?.1.clone();
            let r = self.replies.entry(id.clone()).or_default();
            let token = if r.list.is_empty() { Some(start) } else { r.more.clone() };
            return token.filter(|_| !std::mem::replace(&mut r.loading, true));
        }
        if self.loading {
            return None;
        }
        let token = match part {
            Part::Order(n) => self.all.orders.get(*n).map_or(first.to_owned(), |o| o.1.clone()),
            _ => self.all.more.clone()?,
        };
        (self.asked, self.loading, self.failed) = (true, true, false);
        Some(token)
    }

    pub(crate) fn answer(&mut self, part: Part, r: Result<Comments, String>) {
        match part {
            Part::Replies(id) => {
                let of = self.replies.entry(id).or_default();
                of.loading = false;
                match r {
                    Ok(c) => {
                        of.list.extend(c.list);
                        of.more = c.more;
                    }
                    Err(_) => of.more = None,
                }
            }
            Part::Order(n) => {
                self.loading = false;
                match r {
                    Ok(c) => {
                        // the count and the orders come only with the first answer
                        let orders = if c.orders.is_empty() { std::mem::take(&mut self.all.orders) } else { c.orders };
                        let count = if c.count.is_empty() { std::mem::take(&mut self.all.count) } else { c.count };
                        self.all = Comments { orders, count, ..Comments { list: c.list, more: c.more, ..Default::default() } };
                        self.order = n;
                        self.replies.clear();
                    }
                    Err(_) => self.failed = true,
                }
            }
            Part::More => {
                self.loading = false;
                match r {
                    Ok(c) => {
                        let known: HashSet<String> = self.all.list.iter().map(|c| c.id.clone()).collect();
                        self.all.list.extend(c.list.into_iter().filter(|c| !known.contains(&c.id)));
                        self.all.more = c.more;
                    }
                    Err(_) => self.all.more = None,
                }
            }
        }
    }
}

/// What was clicked in the comments.
enum Pick {
    Part(Part),
    Whole(String),
    Fold(String),
}

impl App {
    fn read_comments(&mut self, part: Part) {
        let Some((id, first, talk)) = self.tube.talk() else { return };
        let Some(token) = talk.ask(&part, &first) else { return };
        self.spawn("comments", move || {
            let r = youtube::comments(&token, &id);
            Msg::Comments(id, part, r)
        });
    }

    /// The comments, read once they're nearly on screen. `first` is what to ask for them; none when they're turned off.
    pub(crate) fn comments(&mut self, ui: &mut Ui, first: Option<&str>, act: &mut Option<Do>) {
        ui.add_space(28.0);
        if first.is_none() {
            ui.label(RichText::new("Comments are turned off").size(15.0).color(TEXT2));
            return;
        }
        let near = ui.cursor().top() < ui.clip_rect().bottom() + 400.0;
        let Some((_, _, talk)) = self.tube.talk() else { return };
        let mut pick = (!talk.asked && near).then_some(Pick::Part(Part::Order(0)));
        ui.horizontal(|ui| {
            let count = if talk.all.count.is_empty() {
                "Comments".into()
            } else {
                format!("{} comment{}", talk.all.count, if talk.all.count == "1" { "" } else { "s" })
            };
            ui.label(RichText::new(count).font(FontId::new(18.0, semibold())).color(TEXT));
            ui.add_space(16.0);
            for (i, (name, _)) in talk.all.orders.iter().enumerate() {
                if text_button(ui, name, if i == talk.order { TEXT } else { MUTED }).clicked() && i != talk.order {
                    pick = Some(Pick::Part(Part::Order(i)));
                }
                ui.add_space(4.0);
            }
        });
        ui.add_space(20.0);
        if talk.failed {
            ui.label(RichText::new("Couldn't load the comments").size(14.0).color(TEXT2));
            ui.add_space(8.0);
            if pill(ui, "Try again", white(26), TEXT).clicked() {
                pick = Some(Pick::Part(Part::Order(talk.order)));
            }
        } else if talk.loading && talk.all.list.is_empty() || !talk.asked {
            ghost_rows(ui, 4);
        } else if talk.all.list.is_empty() {
            ui.label(RichText::new("No comments yet").size(14.0).color(TEXT2));
        }
        // while another order is on its way
        ui.set_opacity(if talk.loading && talk.all.more.is_none() && !talk.all.list.is_empty() { 0.5 } else { 1.0 });
        for c in &talk.all.list {
            let (top, seen) = (ui.cursor().top(), ui.clip_rect().y_range());
            let tall = talk.tall.get(&c.id).copied().unwrap_or(80.0);
            if top > seen.max + 100.0 || top + tall < seen.min - 100.0 {
                ui.add_space(tall);
                continue;
            }
            comment(ui, &mut self.art, c, 40.0, talk.whole.contains(&c.id), &mut pick, act);
            if let Some((label, _)) = &c.replies {
                let of = talk.replies.get(&c.id);
                let open = of.is_some_and(|r| r.open);
                ui.horizontal(|ui| {
                    ui.add_space(52.0);
                    let caret = if open { icon::CARET_UP } else { icon::CARET_DOWN };
                    if text_button(ui, &format!("{caret}  {label}"), LINK_BLUE).clicked() {
                        pick = Some(Pick::Fold(c.id.clone()));
                    }
                });
                ui.add_space(8.0);
                if let Some(of) = of.filter(|r| r.open) {
                    ui.horizontal_top(|ui| {
                        ui.add_space(52.0);
                        ui.vertical(|ui| {
                            for c in &of.list {
                                comment(ui, &mut self.art, c, 26.0, talk.whole.contains(&c.id), &mut pick, act);
                            }
                            if of.loading {
                                ui.spinner();
                                ui.add_space(8.0);
                            } else if of.more.is_some() && text_button(ui, "Show more replies", LINK_BLUE).clicked() {
                                pick = Some(Pick::Part(Part::Replies(c.id.clone())));
                            }
                        });
                    });
                }
            }
            ui.add_space(10.0);
            talk.tall.insert(c.id.clone(), ui.cursor().top() - top);
        }
        if talk.all.more.is_some() {
            let more = ui.vertical_centered(|ui| ui.spinner()).inner;
            if more.rect.top() < ui.clip_rect().bottom() + 600.0 && !talk.loading {
                pick = pick.or(Some(Pick::Part(Part::More)));
            }
        }
        match pick {
            Some(Pick::Part(part)) => self.read_comments(part),
            Some(Pick::Whole(id)) => {
                if !talk.whole.remove(&id) {
                    talk.whole.insert(id);
                }
            }
            Some(Pick::Fold(id)) => {
                let of = talk.replies.entry(id.clone()).or_default();
                of.open = !of.open;
                if of.open && of.list.is_empty() {
                    self.read_comments(Part::Replies(id));
                }
            }
            None => {}
        }
    }
}

/// A word to click, without a box around it.
pub(crate) fn text_button(ui: &mut Ui, label: &str, color: Color32) -> egui::Response {
    let g = ui.painter().layout_no_wrap(label.to_owned(), FontId::new(13.5, semibold()), Color32::PLACEHOLDER);
    let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + 12.0, 28.0), Sense::click());
    let h = ui.ctx().animate_bool_with_time(resp.id, resp.hovered() || resp.has_focus(), 0.15);
    ui.painter().rect_filled(r, 8, white((16.0 * h) as u8));
    ui.painter().galley(r.center() - g.size() / 2.0, g, color);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// One comment: who, when, what, and how many liked it.
fn comment(ui: &mut Ui, art: &mut ArtCache, c: &Comment, side: f32, whole: bool, pick: &mut Option<Pick>, act: &mut Option<Do>) {
    const ROWS: usize = 5;
    let (from, w) = (ui.cursor().min, ui.available_width());
    let p = ui.painter().clone();
    let pic = Rect::from_min_size(from, Vec2::splat(side));
    let x = pic.right() + 12.0;
    let w = w - side - 24.0;
    let mut y = from.y;
    if c.pinned {
        text(&p, pos2(x, y), &format!("{}  Pinned", icon::PUSH_PIN), 12.0, MUTED, w, FontFamily::Proportional);
        y += 18.0;
    }
    let name = p.layout_no_wrap(c.author.clone(), FontId::new(13.5, semibold()), TEXT);
    let line = Rect::from_min_size(pos2(x, y), vec2(name.size().x.min(w * 0.6), 18.0));
    if c.creator {
        // the video's own channel stands out
        p.rect_filled(line.expand2(vec2(6.0, 1.0)).translate(vec2(6.0, 0.0)), 8, white(34));
    }
    let shift = if c.creator { 6.0 } else { 0.0 };
    text(&p, line.min + vec2(shift, 0.0), &c.author, 13.5, TEXT, w * 0.6, semibold());
    text(&p, pos2(line.right() + 10.0 + 2.0 * shift, y + 0.5), &c.age, 12.5, MUTED, w * 0.4, FontFamily::Proportional);
    y += 21.0;
    let font = FontId::proportional(14.0);
    let lines = p.layout(c.text.clone(), font.clone(), TEXT, w);
    let long = lines.rows.len() > ROWS;
    let place = Rect::from_min_size(pos2(x, y), vec2(w, f32::INFINITY));
    let said = &mut ui.new_child(egui::UiBuilder::new().max_rect(place).id_salt((&c.id, "text")));
    linked(said, &c.text, &c.links, if whole { usize::MAX } else { ROWS }, white(220), act);
    y += said.min_rect().height() + 2.0;
    let who = |part: Rect, of: &str| ui.interact(part, ui.id().with((&c.id, of)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).clicked();
    let who = who(pic, "face") | who(line, "name");
    face(&p, art, &c.channel_id, &c.author, &c.avatar, pic);
    if who && !c.channel_id.is_empty() {
        *act = Some(Do::Channel(c.channel_id.clone()));
    }
    let row = Rect::from_min_size(pos2(x, y), vec2(w, 28.0));
    // not a scope: that would take its room on the page as well
    let bar = &mut ui.new_child(egui::UiBuilder::new().max_rect(row).layout(egui::Layout::left_to_right(Align::Center)));
    bar.spacing_mut().item_spacing.x = 10.0;
    {
        let ui = bar;
        if !c.likes.is_empty() && c.likes != "0" {
            ui.label(RichText::new(dotted(&[&format!("{}  {}", icon::THUMBS_UP, c.likes)])).size(13.0).color(TEXT2));
        }
        if c.heart {
            ui.label(RichText::new(egui_phosphor::fill::HEART).font(FontId::new(13.0, filled())).color(HEART_RED)).on_hover_text("Liked by the channel");
        }
        if long && text_button(ui, if whole { "Show less" } else { "Read more" }, TEXT2).clicked() {
            *pick = Some(Pick::Whole(c.id.clone()));
        }
    }
    let empty = (c.likes.is_empty() || c.likes == "0") && !c.heart && !long;
    y += if empty { 8.0 } else { 32.0 };
    ui.allocate_space(vec2(w, (y - from.y).max(side + 4.0)));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(id: &str) -> Comment {
        Comment { id: id.into(), replies: Some(("1 reply".into(), format!("r{id}"))), ..Default::default() }
    }

    #[test]
    fn comments_go_on_and_change_order() {
        let mut t = Talk::default();
        assert_eq!(t.ask(&Part::Order(0), "first").as_deref(), Some("first"));
        assert_eq!(t.ask(&Part::Order(0), "first"), None, "already on its way");
        let orders = vec![("Top".into(), "top".into()), ("Newest".into(), "new".into())];
        t.answer(Part::Order(0), Ok(Comments { count: "5".into(), list: vec![c("a")], more: Some("m".into()), orders }));
        assert_eq!(t.ask(&Part::More, "first").as_deref(), Some("m"));
        t.answer(Part::More, Ok(Comments { list: vec![c("a"), c("b")], ..Default::default() }));
        assert_eq!((t.all.list.len(), t.ask(&Part::More, "first")), (2, None));
        assert_eq!(t.ask(&Part::Order(1), "first").as_deref(), Some("new"));
        t.answer(Part::Order(1), Ok(Comments { list: vec![c("b")], ..Default::default() }));
        assert_eq!((t.order, t.all.count.as_str(), t.all.orders.len(), t.all.list.len()), (1, "5", 2, 1));
    }

    #[test]
    fn replies_are_asked_for_once_and_go_on() {
        let mut t = Talk { all: Comments { list: vec![c("a")], ..Default::default() }, ..Default::default() };
        let part = Part::Replies("a".into());
        assert_eq!(t.ask(&part, "").as_deref(), Some("ra"));
        assert_eq!(t.ask(&part, ""), None);
        t.answer(part.clone(), Ok(Comments { list: vec![c("x")], more: Some("more".into()), ..Default::default() }));
        assert_eq!(t.ask(&part, "").as_deref(), Some("more"));
    }
}
