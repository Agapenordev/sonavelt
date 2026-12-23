//! The window's edge on Windows, where the system's title bar (its own logo and name above ours) is left out:
//! the app goes up to the top, with the window's buttons in its corner, a strip to move it by, and sides to resize it.

use super::*;
use egui::viewport::{ResizeDirection, ViewportCommand};

/// The app draws the window's edge itself. Elsewhere the desktop does.
pub(crate) const OWN: bool = cfg!(windows);
/// What every page leaves free at the top for it, besides its own margin
pub(crate) const ROOM: i8 = if OWN { 16 } else { 0 };
const STRIP: f32 = 32.0;

/// The side or corner of the window that is held at `p`, to resize it.
fn grip(p: egui::Pos2, window: Rect) -> Option<ResizeDirection> {
    use ResizeDirection::*;
    if !window.contains(p) || window.shrink(6.0).contains(p) {
        return None;
    }
    // a corner is held from further along its sides
    let near = |d: f32| d < 14.0;
    Some(match (near(p.y - window.top()), near(window.bottom() - p.y), near(p.x - window.left()), near(window.right() - p.x)) {
        (true, _, true, _) => NorthWest,
        (true, _, _, true) => NorthEast,
        (_, true, true, _) => SouthWest,
        (_, true, _, true) => SouthEast,
        (true, ..) => North,
        (_, true, ..) => South,
        (_, _, true, _) => West,
        _ => East,
    })
}

/// A press on the window's side resizes it, and reaches nothing on the page.
pub(crate) fn resize(ctx: &egui::Context, raw: &mut egui::RawInput) {
    let v = raw.viewport();
    let Some(window) = raw.screen_rect.filter(|_| OWN && v.maximized != Some(true) && v.fullscreen != Some(true)) else { return };
    raw.events.retain(|e| {
        let egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: true, .. } = e else { return true };
        let held = grip(*pos, window);
        if let Some(side) = held {
            ctx.send_viewport_cmd(ViewportCommand::BeginResize(side));
        }
        held.is_none()
    });
}

/// The strip across the top and the buttons in its corner, above everything else, open windows of the app too.
pub(crate) fn show(ctx: &egui::Context) {
    let (max, full) = ctx.input(|i| (i.viewport().maximized == Some(true), i.viewport().fullscreen == Some(true)));
    if !OWN || full {
        return;
    }
    let window = ctx.content_rect();
    egui::Area::new("window-edge".into()).order(egui::Order::Tooltip).fixed_pos(window.min).constrain(false).show(ctx, |ui| {
        let (strip, resp) = ui.allocate_exact_size(vec2(window.width(), STRIP), Sense::click_and_drag());
        if resp.double_clicked() {
            ctx.send_viewport_cmd(ViewportCommand::Maximized(!max));
        } else if resp.drag_started_by(egui::PointerButton::Primary) {
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
        }
        let buttons = [
            (icon::MINUS, "Minimize", ViewportCommand::Minimized(true)),
            if max { (icon::COPY_SIMPLE, "Restore", ViewportCommand::Maximized(false)) } else { (icon::SQUARE, "Maximize", ViewportCommand::Maximized(true)) },
            (icon::X, "Close", ViewportCommand::Close),
        ];
        for (i, (ic, name, cmd)) in buttons.into_iter().enumerate() {
            let r = Rect::from_min_size(pos2(strip.right() - 46.0 * (3 - i) as f32, strip.top()), vec2(46.0, STRIP));
            let resp = ui.interact(r, egui::Id::new(("window-edge", i)), Sense::click());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, name));
            let h = ctx.animate_bool_with_time(resp.id, resp.hovered(), 0.15);
            ui.painter().rect_filled(r, 0, white((26.0 * h) as u8));
            ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, ic, FontId::proportional(16.0), if h > 0.5 { TEXT } else { TEXT2 });
            if resp.clicked() {
                ctx.send_viewport_cmd(cmd);
            }
        }
    });
    if let Some(side) = ctx.input(|i| i.pointer.hover_pos().filter(|_| !max && !i.pointer.any_down())).and_then(|p| grip(p, window)) {
        use ResizeDirection::*;
        ctx.set_cursor_icon(match side {
            North | South => egui::CursorIcon::ResizeVertical,
            East | West => egui::CursorIcon::ResizeHorizontal,
            NorthWest | SouthEast => egui::CursorIcon::ResizeNwSe,
            NorthEast | SouthWest => egui::CursorIcon::ResizeNeSw,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_is_held_by_its_sides_and_corners_only() {
        let w = Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 700.0));
        assert_eq!(grip(pos2(500.0, 300.0), w), None);
        assert_eq!(grip(pos2(500.0, 10.0), w), None, "the strip moves it");
        assert_eq!(grip(pos2(500.0, 2.0), w), Some(ResizeDirection::North));
        assert_eq!(grip(pos2(998.0, 300.0), w), Some(ResizeDirection::East));
        assert_eq!(grip(pos2(990.0, 698.0), w), Some(ResizeDirection::SouthEast));
        assert_eq!(grip(pos2(1.0, 8.0), w), Some(ResizeDirection::NorthWest));
        assert_eq!(grip(pos2(1200.0, 300.0), w), None);
    }
}
