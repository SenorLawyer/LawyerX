//! The pieces ShareX's upload windows share (docs/port/upload-windows-spec.md section 0): the
//! header band with its icon tile, cards, the base Button (40 tall, `primary` on the accent
//! gradient), the segmented section bar of the Response and Custom uploader windows, text
//! boxes, image previews on the checkerboard and the size badge.

use crate::sx::Sx;
use crate::theme;
use egui::{pos2, vec2, Align2, Color32, CornerRadius, FontId, Id, Pos2, Rect, Response, Sense, Stroke, StrokeKind};

/// The header band: padding 12 above and below a 40 tall tile.
pub const HEADER_H: f32 = 64.0;
/// The base Button height (ControlStyles.axaml:87).
pub const BUTTON_H: f32 = 40.0;
/// The size badge fill, #CC202020.
pub const BADGE: Color32 = Color32::from_rgba_premultiplied(0x1A, 0x1A, 0x1A, 0xCC);
/// `ShareX.Brush.TaskMode.Cancel.Border`.
pub const CANCEL_RED: Color32 = Color32::from_rgb(0xEF, 0x44, 0x44);

/// A disabled control is drawn at 35 % (ControlStyles.axaml:188-196).
pub fn faded(c: Color32, enabled: bool) -> Color32 {
    if enabled { c } else { c.gamma_multiply(0.35) }
}

/// `ShareX.Brush.Accent`: #09AAFF to #0899E6, top left to bottom right.
pub fn accent_fill(p: &egui::Painter, sx: &Sx, r: Rect, radius: u8, alpha: f32) {
    let a = |c: Color32| c.gamma_multiply(alpha);
    p.rect_filled(r, CornerRadius::same(radius), a(sx.accent));
    let inner = r.shrink(radius as f32 * 0.3);
    let mut mesh = egui::Mesh::default();
    for (pos, c) in [(inner.left_top(), sx.accent), (inner.right_top(), sx.accent), (inner.right_bottom(), sx.accent_end), (inner.left_bottom(), sx.accent)] {
        mesh.vertices.push(egui::epaint::Vertex { pos, uv: egui::epaint::WHITE_UV, color: a(c) });
    }
    mesh.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
    p.add(egui::Shape::mesh(mesh));
}

/// A card: `Background.Panel`, 1 px `Border`.
pub fn card(p: &egui::Painter, sx: &Sx, r: Rect, radius: u8) {
    p.rect_filled(r, CornerRadius::same(radius), sx.bg_panel);
    p.rect_stroke(r, CornerRadius::same(radius), Stroke::new(1.0, sx.border), StrokeKind::Inside);
}

/// The band at the top of most of these windows (spec 0.1): a 40x40 tile with the icon in the
/// accent colour, the heading (19 SemiBold, accent text) and an optional line under it.
pub fn header(p: &egui::Painter, sx: &Sx, full: Rect, icon: &str, title: &str, sub: Option<&str>) -> Rect {
    let band = Rect::from_min_size(full.min, vec2(full.width(), HEADER_H));
    p.rect_filled(band, 0.0, sx.bg_toolbar);
    let tile = Rect::from_min_size(pos2(band.min.x + 18.0, band.min.y + 12.0), vec2(40.0, 40.0));
    p.rect_filled(tile, CornerRadius::same(6), sx.bg_panel);
    crate::icons::modern(p, icon, tile, 20.0, sx.accent_icon);
    let x = tile.max.x + 10.0;
    let w = band.max.x - 18.0 - x;
    let tg = p.layout_no_wrap(title.to_string(), theme::semibold(19.0), sx.accent_text);
    match sub {
        Some(s) => {
            let sub = crate::mainwin::truncate(p, s, theme::semibold(13.0), w);
            let sg = p.layout_no_wrap(sub, theme::semibold(13.0), sx.text_secondary);
            let h = tg.size().y + 2.0 + sg.size().y;
            let y = tile.center().y - h / 2.0;
            p.galley(pos2(x, y), tg.clone(), sx.accent_text);
            p.galley(pos2(x, y + tg.size().y + 2.0), sg, sx.text_secondary);
        }
        None => {
            p.galley(pos2(x, tile.center().y - tg.size().y / 2.0), tg, sx.accent_text);
        }
    }
    band
}

/// Width of a button with this content: padding on both sides, an optional 15 px icon 6 from
/// the text.
pub fn button_w(p: &egui::Painter, label: &str, icon: Option<&str>, pad_x: f32, icon_size: f32, min_w: f32) -> f32 {
    let tw = if label.is_empty() { 0.0 } else { p.layout_no_wrap(label.to_string(), theme::ui(13.0), Color32::WHITE).size().x };
    let iw = match (icon, label.is_empty()) {
        (Some(_), true) => icon_size,
        (Some(_), false) => icon_size + 6.0,
        _ => 0.0,
    };
    (2.0 * pad_x + iw + tw).ceil().max(min_w)
}

/// A ShareX Button in `r`: control fill (hover lighter) with a 1 px border, or the accent
/// gradient for `primary`; text 13 Normal; icon and text centred, 6 apart.
#[allow(clippy::too_many_arguments)]
pub fn button(ui: &mut egui::Ui, sx: &Sx, r: Rect, id: Id, label: &str, icon: Option<&str>, icon_size: f32, primary: bool, enabled: bool) -> Response {
    let resp = ui.interact(r, id, if enabled { Sense::click() } else { Sense::hover() });
    let p = ui.painter();
    let hover = enabled && resp.hovered() && !resp.is_pointer_button_down_on();
    let ink = if primary && enabled { sx.on_accent } else { faded(sx.text, enabled) };
    if primary && enabled {
        accent_fill(p, sx, r, 4, 1.0);
        if hover {
            p.rect_filled(r, CornerRadius::same(4), Color32::from_white_alpha(28));
        }
        p.rect_stroke(r, CornerRadius::same(4), Stroke::new(1.0, sx.accent_border), StrokeKind::Inside);
    } else {
        p.rect_filled(r, CornerRadius::same(4), faded(if hover { sx.control_hover } else { sx.control }, enabled));
        p.rect_stroke(r, CornerRadius::same(4), Stroke::new(1.0, faded(sx.border, enabled)), StrokeKind::Inside);
    }
    let font = theme::ui(13.0);
    let tw = if label.is_empty() { 0.0 } else { p.layout_no_wrap(label.to_string(), font.clone(), ink).size().x };
    let total = tw + icon.map(|_| icon_size + if label.is_empty() { 0.0 } else { 6.0 }).unwrap_or(0.0);
    let mut x = r.center().x - total / 2.0;
    if let Some(i) = icon {
        crate::icons::modern(p, i, Rect::from_min_size(pos2(x, r.center().y - icon_size / 2.0), vec2(icon_size, icon_size)), icon_size, ink);
        x += icon_size + 6.0;
    }
    if !label.is_empty() {
        p.text(pos2(x, r.center().y), Align2::LEFT_CENTER, label, font, ink);
    }
    resp
}

/// Buttons laid right to left from `right`, `gap` apart, each `(label, primary, enabled)`.
/// Returns which was clicked, in the order given.
pub fn button_row_right(ui: &mut egui::Ui, sx: &Sx, right: Pos2, h: f32, gap: f32, min_w: f32, pad_x: f32, salt: &str, buttons: &[(&str, bool, bool)]) -> Vec<bool> {
    let p = ui.painter().clone();
    let mut x = right.x;
    let mut out = vec![false; buttons.len()];
    for (i, (label, primary, enabled)) in buttons.iter().enumerate().rev() {
        let w = button_w(&p, label, None, pad_x, 0.0, min_w);
        let r = Rect::from_min_size(pos2(x - w, right.y), vec2(w, h));
        out[i] = button(ui, sx, r, ui.scope_id().with((salt, i)), label, None, 0.0, *primary, *enabled).clicked();
        x -= w + gap;
    }
    out
}

/// The segmented bar (spec 0.4). Draws at `at`, returns its rect; `selected` follows clicks.
pub fn section_bar(ui: &mut egui::Ui, sx: &Sx, at: Pos2, id: Id, items: &[(&str, &str)], selected: &mut usize, enabled: bool) -> Rect {
    let p = ui.painter().clone();
    let font = theme::semibold(13.0);
    let widths: Vec<f32> = items.iter().map(|(_, t)| 11.0 + 15.0 + 6.0 + p.layout_no_wrap(t.to_string(), font.clone(), Color32::WHITE).size().x + 11.0).collect();
    let item_h = 6.0 + 18.0 + 6.0;
    let total = widths.iter().sum::<f32>() + 3.0 * items.len() as f32;
    let bar = Rect::from_min_size(at, vec2(total + 8.0 - 3.0, item_h + 8.0));
    p.rect_filled(bar, CornerRadius::same(6), sx.bg_toolbar);
    let mut x = bar.min.x + 4.0;
    for (i, ((icon, title), w)) in items.iter().zip(&widths).enumerate() {
        let r = Rect::from_min_size(pos2(x, bar.min.y + 4.0), vec2(*w, item_h));
        let resp = ui.interact(r, id.with(i), if enabled { Sense::click() } else { Sense::hover() });
        if resp.clicked() {
            *selected = i;
        }
        let on = *selected == i;
        if on {
            accent_fill(&p, sx, r, 4, 1.0);
        } else if resp.hovered() && enabled {
            p.rect_filled(r, CornerRadius::same(4), sx.control_hover);
        }
        let ink = if on { sx.on_accent } else { sx.text_secondary };
        crate::icons::modern(&p, icon, Rect::from_min_size(pos2(r.min.x + 11.0, r.center().y - 7.5), vec2(15.0, 15.0)), 15.0, ink);
        p.text(pos2(r.min.x + 11.0 + 15.0 + 6.0, r.center().y), Align2::LEFT_CENTER, *title, font.clone(), ink);
        x += w + 3.0;
    }
    bar
}

/// A one-line ShareX TextBox in `r` (control fill, 1 px border, radius 4), with a placeholder.
#[allow(clippy::too_many_arguments)]
pub fn line_box(ui: &mut egui::Ui, sx: &Sx, r: Rect, id: Id, value: &mut String, placeholder: &str, pad: (f32, f32), font: FontId, enabled: bool) -> Response {
    line_box_from(ui, sx, r, id, value, placeholder, (pad.0, pad.0, pad.1), font, enabled)
}

/// `line_box` with its own left padding (left, right, top and bottom).
#[allow(clippy::too_many_arguments)]
pub fn line_box_from(ui: &mut egui::Ui, sx: &Sx, r: Rect, id: Id, value: &mut String, placeholder: &str, pad: (f32, f32, f32), font: FontId, enabled: bool) -> Response {
    let hover = ui.rect_contains_pointer(r);
    ui.painter().rect_filled(r, CornerRadius::same(4), if !enabled { sx.control_disabled } else if hover { sx.control_hover } else { sx.control });
    ui.painter().rect_stroke(r, CornerRadius::same(4), Stroke::new(1.0, sx.border), StrokeKind::Inside);
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r).id_salt(id));
    child.visuals_mut().selection.bg_fill = sx.accent;
    child.visuals_mut().selection.stroke = Stroke::new(1.0, sx.on_accent);
    let edit = egui::TextEdit::singleline(value)
        .id(id)
        .font(font.clone())
        .text_color(if enabled { sx.text } else { sx.text_secondary })
        .hint_text(egui::RichText::new(placeholder).font(font).color(sx.text_secondary.gamma_multiply(0.6)))
        .frame(egui::Frame::NONE.inner_margin(egui::Margin { left: pad.0 as i8, right: pad.1 as i8, top: pad.2 as i8, bottom: pad.2 as i8 }))
        .align(Align2::LEFT_CENTER)
        .desired_width(r.width())
        .min_size(r.size());
    child.add_enabled(enabled, edit)
}

/// A multi-line box filling `r` (no frame of its own), scrolling both ways when `wrap` is off.
/// `read_only` boxes can still be selected and copied.
#[allow(clippy::too_many_arguments)]
pub fn text_area(ui: &mut egui::Ui, sx: &Sx, r: Rect, id: Id, text: &mut String, font: FontId, pad: f32, wrap: bool, read_only: bool) -> Response {
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r).id_salt(id));
    child.set_clip_rect(r.intersect(ui.clip_rect()));
    child.visuals_mut().selection.bg_fill = sx.accent;
    child.visuals_mut().selection.stroke = Stroke::new(1.0, sx.on_accent);
    let colour = sx.text;
    let f = font.clone();
    let mut layouter = move |ui: &egui::Ui, buf: &dyn egui::TextBuffer, wrap_w: f32| {
        let w = if wrap { wrap_w } else { f32::INFINITY };
        let job = egui::text::LayoutJob::simple(buf.as_str().to_owned(), f.clone(), colour, w);
        ui.ctx().fonts_mut(|fo| fo.layout_job(job))
    };
    let mut out = None;
    let area = if wrap { egui::ScrollArea::vertical() } else { egui::ScrollArea::both() };
    area.id_salt(id.with("scroll")).auto_shrink([false, false]).show(&mut child, |ui| {
        let edit = if read_only {
            let mut s: &str = text.as_str();
            egui::TextEdit::multiline(&mut s).id(id).frame(egui::Frame::NONE.inner_margin(egui::Margin::same(pad as i8))).min_size(r.size()).desired_width(if wrap { r.width() } else { f32::INFINITY }).layouter(&mut layouter).show(ui).response.response
        } else {
            egui::TextEdit::multiline(text).id(id).frame(egui::Frame::NONE.inner_margin(egui::Margin::same(pad as i8))).min_size(r.size()).desired_width(if wrap { r.width() } else { f32::INFINITY }).layouter(&mut layouter).show(ui).response.response
        };
        out = Some(edit);
    });
    out.expect("the scroll area always runs its body")
}

/// ShareX.Brush.Checkered: 30x30 tiles of 15 px squares.
pub fn checker(p: &egui::Painter, sx: &Sx, r: Rect, radius: u8) {
    p.rect_filled(r, CornerRadius::same(radius), sx.checker.0);
    let clip = p.with_clip_rect(r.shrink(radius as f32 * 0.3).intersect(p.clip_rect()));
    let cell = 15.0;
    let mut mesh = egui::Mesh::default();
    let (cols, rows) = ((r.width() / cell).ceil() as i32, (r.height() / cell).ceil() as i32);
    for y in 0..rows {
        for x in 0..cols {
            if (x + y) % 2 == 1 {
                mesh.add_colored_rect(Rect::from_min_size(r.min + vec2(x as f32 * cell, y as f32 * cell), vec2(cell, cell)).intersect(r), sx.checker.1);
            }
        }
    }
    clip.add(egui::Shape::mesh(mesh));
}

/// A texture of `bitmap`, shrunk to at most `max` pixels on its longer side.
pub fn texture(ctx: &egui::Context, name: &str, bitmap: &lx_core::Bitmap, max: u32) -> egui::TextureHandle {
    let b = if bitmap.width() > max || bitmap.height() > max { bitmap.thumbnail(max, max) } else { bitmap.clone() };
    let img = egui::ColorImage::from_rgba_unmultiplied([b.width() as usize, b.height() as usize], &b.to_rgba());
    crate::gfx::load_texture(ctx, name, img, egui::TextureOptions::LINEAR)
}

/// An image fitted inside `r` keeping its shape (Stretch="Uniform"), never larger than `full`
/// pixels (Avalonia scales up too: ShareX's previews do, so this does).
pub fn fit(r: Rect, size: egui::Vec2) -> Rect {
    if size.x <= 0.0 || size.y <= 0.0 {
        return Rect::from_center_size(r.center(), egui::Vec2::ZERO);
    }
    let s = (r.width() / size.x).min(r.height() / size.y);
    Rect::from_center_size(r.center(), size * s)
}

/// The "{w} × {h}" badge at the bottom right of a preview (margin 8, padding 7,3, radius 4).
pub fn size_badge(p: &egui::Painter, r: Rect, text: &str) {
    let g = p.layout_no_wrap(text.to_string(), theme::semibold(12.0), Color32::WHITE);
    let b = Rect::from_min_max(pos2(r.max.x - 8.0 - 14.0 - g.size().x, r.max.y - 8.0 - 6.0 - g.size().y), pos2(r.max.x - 8.0, r.max.y - 8.0));
    p.rect_filled(b, CornerRadius::same(4), BADGE);
    p.galley(pos2(b.min.x + 7.0, b.min.y + 3.0), g, Color32::WHITE);
}

/// Escape and Enter for the window's IsCancel / IsDefault buttons, unless a multi-line text
/// box takes Enter.
pub fn keys(ui: &egui::Ui) -> (bool, bool) {
    ui.input(|i| (i.key_pressed(egui::Key::Escape), i.key_pressed(egui::Key::Enter)))
}

/// "1,234": ShareX's {0:N0} in the English culture.
pub fn thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// A Fluent check box (Normal weight in these windows) at `at`.
pub fn check(ui: &mut egui::Ui, sx: &Sx, at: Pos2, text: &str, value: &mut bool) -> Response {
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_size(at, vec2(600.0, 32.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
    crate::settingsui::check_box_response(&mut child, sx, text, value, true)
}

/// A ComboBox in `r` showing `text` (padding 7, a chevron at the right). The caller opens the
/// list with `menu` when it is clicked.
pub fn combo_box(ui: &mut egui::Ui, sx: &Sx, r: Rect, id: Id, text: &str, enabled: bool) -> Response {
    let resp = ui.interact(r, id, if enabled { Sense::click() } else { Sense::hover() });
    let p = ui.painter();
    p.rect_filled(r, CornerRadius::same(4), faded(if enabled && resp.hovered() { sx.control_hover } else { sx.control }, enabled));
    p.rect_stroke(r, CornerRadius::same(4), Stroke::new(1.0, faded(sx.border, enabled)), StrokeKind::Inside);
    let ink = faded(sx.text, enabled);
    let t = crate::mainwin::truncate(p, text, theme::ui(13.0), r.width() - 7.0 - 30.0);
    p.text(pos2(r.min.x + 8.0, r.center().y), Align2::LEFT_CENTER, t, theme::ui(13.0), ink);
    crate::icons::modern(p, "chevron-down", Rect::from_min_size(pos2(r.max.x - 24.0, r.min.y), vec2(12.0, r.height())), 12.0, ink);
    resp
}

/// The list of a combo box: `options` with the selected one checked, below `r`.
pub fn combo_menu(id: Id, r: Rect, options: &[String], selected: Option<usize>) -> crate::menus::Popup {
    let entries = options.iter().enumerate().map(|(i, o)| crate::menus::Entry::Item { icon: None, label: o.clone(), shortcut: String::new(), checked: Some(Some(i) == selected), enabled: true, action: i as u32 }).collect();
    crate::menus::Popup::new(id, r.left_bottom(), entries)
}

/// Shows an open popup; returns what was chosen with its tag, and closes it when done.
pub fn popup<T: Clone>(ctx: &egui::Context, menu: &mut Option<(crate::menus::Popup, T)>, dark: bool) -> Option<(T, u32)> {
    let (p, tag) = menu.as_mut()?;
    match crate::menus::show(ctx, p, dark) {
        crate::menus::Outcome::Open => None,
        crate::menus::Outcome::Chose(a) => {
            let tag = tag.clone();
            *menu = None;
            Some((tag, a))
        }
        crate::menus::Outcome::Dismissed => {
            *menu = None;
            None
        }
    }
}

/// Inserts `token` at the caret of the text box `id` (replacing a selection), as ShareX's syntax
/// menus do (CUS.cs:262-270).
pub fn insert_at_caret(ctx: &egui::Context, id: Id, text: &mut String, token: &str) {
    let state = egui::text_edit::TextEditState::load(ctx, id).unwrap_or_default();
    let n = text.chars().count();
    let (a, b) = state.cursor.char_range().map(|r| {
        let (x, y) = (r.primary.index.0, r.secondary.index.0);
        (x.min(y).min(n), x.max(y).min(n))
    }).unwrap_or((n, n));
    let byte = |i: usize| text.char_indices().nth(i).map(|(b, _)| b).unwrap_or(text.len());
    let (sa, sb) = (byte(a), byte(b));
    text.replace_range(sa..sb, token);
    let mut state = state;
    let at = a + token.chars().count();
    state.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(at))));
    state.store(ctx, id);
    ctx.memory_mut(|m| m.request_focus(id));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_are_grouped_as_sharex_formats_n0() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(1000), "1,000");
        assert_eq!(thousands(1234567), "1,234,567");
    }

    #[test]
    fn previews_keep_their_shape() {
        let r = Rect::from_min_size(pos2(0.0, 0.0), vec2(200.0, 100.0));
        let f = fit(r, vec2(400.0, 400.0));
        assert_eq!(f.size(), vec2(100.0, 100.0));
        assert_eq!(f.center(), r.center());
    }
}
