//! Controls the common dialogs share (MessageBox, InputBox, OutputBox, ErrorWindow, Print, ...),
//! drawn at exact rectangles to ShareX's ControlStyles.axaml: buttons 4 px corners with a 1 px
//! border, the accent fill for `primary` and `active`, text boxes on the control fill.
//! Spec: docs/port/common-dialogs-spec.md section 0.

use crate::sx::{self, Sx};
use crate::theme;
use egui::{pos2, vec2, Align2, Color32, CornerRadius, FontId, Id, Rect, Sense, Stroke, StrokeKind};

/// How a button is filled (CS:86-196).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Normal,
    /// `Classes="primary"` and `active`: the accent fill with dark text.
    Primary,
}

/// The width a button needs for `label` with this horizontal padding, at least `min_w`.
pub fn button_w(ctx: &egui::Context, label: &str, pad_x: f32, min_w: f32) -> f32 {
    (text_w(ctx, label, &theme::ui(sx::FONT)) + 2.0 * pad_x + 2.0).max(min_w)
}

pub fn text_w(ctx: &egui::Context, text: &str, font: &FontId) -> f32 {
    ctx.fonts_mut(|f| f.layout_no_wrap(text.to_string(), font.clone(), Color32::WHITE).size().x)
}

/// A text button at `rect`. Disabled buttons are drawn at 35 % (CS:188-196).
pub fn button(ui: &mut egui::Ui, sx: &Sx, rect: Rect, id: Id, label: &str, style: Style, enabled: bool) -> egui::Response {
    let r = ui.interact(rect, id, if enabled { Sense::click() } else { Sense::hover() });
    paint_button(ui.painter(), sx, rect, style, enabled, r.hovered(), r.is_pointer_button_down_on());
    let ink = ink(sx, style, enabled);
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, label, theme::ui(sx::FONT), ink);
    r
}

/// An icon-only button (the 38 px picker buttons, the viewer's arrows).
#[allow(clippy::too_many_arguments)]
pub fn icon_button(ui: &mut egui::Ui, sx: &Sx, rect: Rect, id: Id, icon: &str, size: f32, enabled: bool, tip: Option<&str>) -> egui::Response {
    let r = ui.interact(rect, id, if enabled { Sense::click() } else { Sense::hover() });
    paint_button(ui.painter(), sx, rect, Style::Normal, enabled, r.hovered(), r.is_pointer_button_down_on());
    crate::icons::modern(ui.painter(), icon, Rect::from_center_size(rect.center(), vec2(size, size)), size, ink(sx, Style::Normal, enabled));
    match tip {
        Some(t) => r.on_hover_text(t),
        None => r,
    }
}

fn ink(sx: &Sx, style: Style, enabled: bool) -> Color32 {
    let c = if style == Style::Primary && enabled { sx.on_accent } else { sx.text };
    if enabled {
        c
    } else {
        c.gamma_multiply(0.35)
    }
}

pub fn paint_button(p: &egui::Painter, sx: &Sx, rect: Rect, style: Style, enabled: bool, hover: bool, pressed: bool) {
    let radius = CornerRadius::same(4);
    match (style, enabled) {
        (Style::Primary, true) => {
            // SystemAccentColorLight1 on hover, Dark1 when pressed (CS:168-178).
            let fill = if pressed { darken(sx.accent, 0.85) } else if hover { lighten(sx.accent, 0.12) } else { sx.accent };
            p.rect_filled(rect, radius, fill);
            p.rect_stroke(rect, radius, Stroke::new(1.0, sx.accent_border), StrokeKind::Inside);
        }
        (_, true) => {
            p.rect_filled(rect, radius, if hover && !pressed { sx.control_hover } else { sx.control });
            p.rect_stroke(rect, radius, Stroke::new(1.0, sx.border), StrokeKind::Inside);
        }
        (_, false) => {
            p.rect_filled(rect, radius, sx.control.gamma_multiply(0.35));
            p.rect_stroke(rect, radius, Stroke::new(1.0, sx.border.gamma_multiply(0.35)), StrokeKind::Inside);
        }
    }
}

fn lighten(c: Color32, by: f32) -> Color32 {
    let f = |v: u8| (v as f32 + (255.0 - v as f32) * by).round() as u8;
    Color32::from_rgb(f(c.r()), f(c.g()), f(c.b()))
}

fn darken(c: Color32, by: f32) -> Color32 {
    let f = |v: u8| (v as f32 * by).round() as u8;
    Color32::from_rgb(f(c.r()), f(c.g()), f(c.b()))
}

/// A rounded tile with an icon in the middle (the 48 px MessageBox icon, the 40 px header icons).
pub fn icon_tile(p: &egui::Painter, rect: Rect, radius: u8, fill: Color32, icon: &str, size: f32, ink: Color32) {
    p.rect_filled(rect, CornerRadius::same(radius), fill);
    crate::icons::modern(p, icon, Rect::from_center_size(rect.center(), vec2(size, size)), size, ink);
}

/// The coloured band at the top of ErrorWindow and PrintWindow: toolbar fill, padding 18,12, a
/// 40 px icon tile (6 px corners), then a 19 px semibold accent heading over a secondary line.
/// Returns the band's rectangle (it is 64 px tall).
pub fn header(ui: &egui::Ui, sx: &Sx, top: Rect, icon: &str, heading: &str, description: &str, spacing: f32) -> Rect {
    let p = ui.painter();
    let band = Rect::from_min_size(top.min, vec2(top.width(), 12.0 + 40.0 + 12.0));
    p.rect_filled(band, 0.0, sx.bg_toolbar);
    let tile = Rect::from_min_size(pos2(band.min.x + 18.0, band.min.y + 12.0), vec2(40.0, 40.0));
    icon_tile(p, tile, 6, sx.bg_panel, icon, 20.0, sx.accent_icon);
    let x = tile.max.x + 10.0;
    let h1 = theme::semibold(19.0);
    let h2 = theme::ui(sx::FONT);
    let a = ui.ctx().fonts_mut(|f| f.row_height(&h1));
    let b = ui.ctx().fonts_mut(|f| f.row_height(&h2));
    let y = tile.center().y - (a + spacing + b) / 2.0;
    p.text(pos2(x, y), Align2::LEFT_TOP, heading, h1, sx.accent_text);
    p.text(pos2(x, y + a + spacing), Align2::LEFT_TOP, description, h2, sx.text_secondary);
    band
}

/// A single-line text box filling `rect` (CS:520-529: control fill, 1 px border, accent border
/// while focused, padding 8,6). Returns the edit's output.
pub fn text_box(ui: &mut egui::Ui, sx: &Sx, rect: Rect, id: Id, value: &mut String) -> egui::text_edit::TextEditOutput {
    let focused = ui.memory(|m| m.focused()) == Some(id);
    ui.painter().rect_filled(rect, CornerRadius::same(4), sx.control);
    ui.painter().rect_stroke(rect, CornerRadius::same(4), Stroke::new(1.0, if focused { sx.accent_border } else { sx.border }), StrokeKind::Inside);
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    egui::TextEdit::singleline(value)
        .id(id)
        .font(theme::ui(sx::FONT))
        .text_color(sx.text)
        .frame(egui::Frame::NONE.inner_margin(egui::Margin::symmetric(8, 6)))
        .align(Align2::LEFT_CENTER)
        .desired_width(rect.width())
        .min_size(rect.size())
        .show(&mut child)
}

/// A read-only, scrolling, unwrapped monospace box (OutputBox, ErrorWindow): `pad` inside a
/// 1 px border on the control fill. The caret can be put at the end on the first frame.
#[allow(clippy::too_many_arguments)]
pub fn mono_box(ui: &mut egui::Ui, sx: &Sx, rect: Rect, id: Id, text: &str, pad: (i8, i8), caret_end: bool, focus: bool) {
    let focused = ui.memory(|m| m.focused()) == Some(id);
    ui.painter().rect_filled(rect, CornerRadius::same(4), sx.control);
    ui.painter().rect_stroke(rect, CornerRadius::same(4), Stroke::new(1.0, if focused { sx.accent_border } else { sx.border }), StrokeKind::Inside);
    let body = rect.shrink(1.0);
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(body));
    child.set_clip_rect(body);
    let mut shown: &str = text;
    let ink = sx.text;
    // TextWrapping="NoWrap": long lines scroll sideways.
    let mut layouter = |ui: &egui::Ui, t: &dyn egui::TextBuffer, _w: f32| {
        let job = egui::text::LayoutJob::simple(t.as_str().to_owned(), theme::mono(12.0), ink, f32::INFINITY);
        ui.ctx().fonts_mut(|f| f.layout_job(job))
    };
    egui::ScrollArea::both().id_salt(id.with("scroll")).auto_shrink([false, false]).stick_to_bottom(caret_end).show(&mut child, |ui| {
        let out = egui::TextEdit::multiline(&mut shown)
            .id(id)
            .font(theme::mono(12.0))
            .text_color(sx.text)
            .frame(egui::Frame::NONE.inner_margin(egui::Margin::symmetric(pad.0, pad.1)))
            .min_size(body.size())
            .desired_width(f32::INFINITY)
            .layouter(&mut layouter)
            .show(ui);
        let mut st = out.state.clone();
        st.clear_undoer();
        if focus {
            let at = if caret_end { text.chars().count() } else { 0 };
            st.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(at))));
            ui.memory_mut(|m| m.request_focus(id));
        }
        st.store(ui.ctx(), out.response.id);
    });
}

/// Paints a check box with its label at `at` (left centre), as the settings windows draw them.
pub fn check_box(ui: &mut egui::Ui, sx: &Sx, at: egui::Pos2, width: f32, text: &str, value: &mut bool, enabled: bool) -> bool {
    let rect = Rect::from_min_size(pos2(at.x, at.y - 16.0), vec2(width, 32.0));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::left_to_right(egui::Align::Center)));
    let before = *value;
    crate::settingsui::check_box_response(&mut child, sx, text, value, enabled);
    before != *value
}

/// The height of `text` wrapped to `width` in `font`.
pub fn wrapped_h(ctx: &egui::Context, text: &str, font: &FontId, width: f32) -> f32 {
    ctx.fonts_mut(|f| f.layout(text.to_string(), font.clone(), Color32::WHITE, width).size().y)
}

/// One headless frame for tests, its texture changes dropped.
#[cfg(test)]
pub fn frame(ctx: &egui::Context, input: egui::RawInput, f: impl FnMut(&mut egui::Ui)) {
    let mut out = ctx.run_ui(input, f);
    out.textures_delta.clear();
}


/// ShareX's checkered brushes (ShareXTheme.axaml:81-120): `checker.0` with `checker.1` squares
/// at the tile's top-left and bottom-right; `cell` is half a tile (15 for Checkered, 4 for
/// Checkered.Small). Only the visible cells are drawn.
pub fn checker(p: &egui::Painter, rect: Rect, sx: &Sx, cell: f32) {
    let visible = rect.intersect(p.clip_rect());
    if !visible.is_positive() {
        return;
    }
    p.rect_filled(visible, 0.0, sx.checker.0);
    let mut mesh = egui::Mesh::default();
    let (x0, y0) = (((visible.min.x - rect.min.x) / cell).floor() as i32, ((visible.min.y - rect.min.y) / cell).floor() as i32);
    let (x1, y1) = (((visible.max.x - rect.min.x) / cell).ceil() as i32, ((visible.max.y - rect.min.y) / cell).ceil() as i32);
    for y in y0..y1 {
        for x in x0..x1 {
            if (x + y).rem_euclid(2) == 0 {
                let r = Rect::from_min_size(pos2(rect.min.x + x as f32 * cell, rect.min.y + y as f32 * cell), vec2(cell, cell)).intersect(visible);
                mesh.add_colored_rect(r, sx.checker.1);
            }
        }
    }
    p.add(egui::Shape::mesh(mesh));
}
