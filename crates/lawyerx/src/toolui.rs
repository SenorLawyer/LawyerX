//! The controls of ShareX's tool windows (ShareX.Tools), drawn at ShareX's base sizes
//! (ShareX.Avalonia/Theming/ControlStyles.axaml): 40 px buttons padded 10,6, 40 px text boxes and
//! combo boxes padded 8,6, check boxes, `tool-panel` borders, section headings and row labels
//! (ToolStyles.axaml). Placed at absolute rectangles, as the windows lay their grids out by hand.
//! Spec: docs/port/utility-tools-spec.md.

use crate::icons;
use crate::menus::{self, Entry, Popup};
use crate::mainwin::truncate;
use crate::sx::Sx;
use crate::theme;
use egui::{pos2, vec2, Align2, Color32, CornerRadius, FontId, Id, Painter, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui};

/// Button, TextBox and ComboBox height.
pub const CONTROL_H: f32 = 40.0;
/// Fluent CheckBox height.
pub const CHECK_H: f32 = 32.0;
/// `tool-panel` padding plus its 1 px border.
pub const PANEL_PAD: f32 = 13.0;
/// A 15 px SemiBold heading line.
pub const HEADING_H: f32 = 20.0;

/// Disabled controls (Button: opacity 0.35).
pub fn dim(c: Color32) -> Color32 {
    c.gamma_multiply(0.35)
}

pub fn font() -> FontId {
    theme::ui(13.0)
}

pub fn text_w(p: &Painter, text: &str, font: FontId) -> f32 {
    p.layout_no_wrap(text.to_string(), font, Color32::WHITE).size().x
}

/// `Border.tool-panel`: panel fill, 1 px border, 4 px corners.
pub fn panel(p: &Painter, r: Rect, sx: &Sx) {
    p.rect_filled(r, CornerRadius::same(4), sx.bg_panel);
    p.rect_stroke(r, CornerRadius::same(4), Stroke::new(1.0, sx.border), StrokeKind::Inside);
}

/// `TextBlock.section-heading`, left aligned and centred on `y`.
pub fn heading(p: &Painter, x: f32, y: f32, text: &str, sx: &Sx) {
    p.text(pos2(x, y), Align2::LEFT_CENTER, text, theme::semibold(15.0), sx.text);
}

/// `TextBlock.row-label`, left aligned and centred on `y`.
pub fn row_label(p: &Painter, x: f32, y: f32, text: &str, sx: &Sx) {
    p.text(pos2(x, y), Align2::LEFT_CENTER, text, font(), sx.text_secondary);
}

/// The width a button with this icon and text takes (padding 10, icon 13, gap 8).
pub fn button_w(p: &Painter, icon: Option<&str>, text: &str) -> f32 {
    let tw = if text.is_empty() { 0.0 } else { text_w(p, text, font()) };
    let iw = match (icon, text.is_empty()) {
        (Some(_), true) => 13.0,
        (Some(_), false) => 13.0 + 8.0,
        (None, _) => 0.0,
    };
    10.0 + iw + tw + 10.0
}

/// A Button: control fill, hover fill, 1 px border, 4 px corners; an icon and its text centred.
pub fn button(ui: &mut Ui, sx: &Sx, r: Rect, id: Id, icon: Option<&str>, text: &str, enabled: bool) -> Response {
    let resp = ui.interact(r, id, if enabled { Sense::click() } else { Sense::hover() });
    let p = ui.painter();
    p.rect_filled(r, CornerRadius::same(4), if enabled && resp.hovered() { sx.control_hover } else { sx.control });
    p.rect_stroke(r, CornerRadius::same(4), Stroke::new(1.0, sx.border), StrokeKind::Inside);
    let ink = if enabled { sx.text } else { dim(sx.text) };
    let tw = if text.is_empty() { 0.0 } else { text_w(p, text, font()) };
    let iw = if icon.is_some() { if text.is_empty() { 13.0 } else { 21.0 } } else { 0.0 };
    let x0 = r.center().x - (iw + tw) / 2.0;
    if let Some(i) = icon {
        icons::modern(p, i, Rect::from_min_size(pos2(x0, r.min.y), vec2(13.0, r.height())), 13.0, ink);
    }
    if !text.is_empty() {
        p.text(pos2(x0 + iw, r.center().y), Align2::LEFT_CENTER, text, font(), ink);
    }
    if !enabled {
        return resp.on_hover_cursor(egui::CursorIcon::Default);
    }
    resp
}

/// Options of a text box.
#[derive(Clone, Copy, Default)]
pub struct BoxOpts<'a> {
    pub hint: &'a str,
    pub read_only: bool,
    pub mono: bool,
    pub disabled: bool,
    /// PasswordChar: the text shows as dots.
    pub password: bool,
}

/// A TextBox (40 high, padding 8,6, control fill, 4 px corners) holding one line.
pub fn text_box(ui: &mut Ui, sx: &Sx, r: Rect, id: Id, value: &mut String, o: BoxOpts) -> Response {
    let hover = !o.disabled && ui.rect_contains_pointer(r);
    let p = ui.painter().clone();
    p.rect_filled(r, CornerRadius::same(4), if hover { sx.control_hover } else { sx.control });
    p.rect_stroke(r, CornerRadius::same(4), Stroke::new(1.0, sx.border), StrokeKind::Inside);
    let font = if o.mono { theme::mono(13.0) } else { font() };
    let ink = if o.disabled { dim(sx.text) } else { sx.text };
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r).id_salt(id));
    child.set_clip_rect(r.intersect(ui.clip_rect()));
    child.visuals_mut().extreme_bg_color = Color32::TRANSPARENT;
    child.visuals_mut().selection.bg_fill = sx.accent;
    child.visuals_mut().selection.stroke = Stroke::new(1.0, sx.on_accent);
    let hint = egui::RichText::new(o.hint).font(font.clone()).color(sx.text_secondary.gamma_multiply(0.6));
    #[allow(clippy::too_many_arguments)]
    fn edit<'t>(v: &'t mut dyn egui::TextBuffer, id: Id, font: FontId, ink: Color32, hint: egui::RichText, r: Rect, password: bool) -> egui::TextEdit<'t> {
        egui::TextEdit::singleline(v)
            .id(id)
            .password(password)
            .font(font)
            .text_color(ink)
            .hint_text(hint)
            .frame(egui::Frame::NONE.inner_margin(egui::Margin::symmetric(8, 6)))
            .align(Align2::LEFT_CENTER)
            .desired_width(r.width())
            .min_size(r.size())
    }
    if o.read_only || o.disabled {
        let mut shown: &str = value.as_str();
        child.add_enabled(!o.disabled, edit(&mut shown, id, font, ink, hint, r, o.password))
    } else {
        child.add(edit(value, id, font, ink, hint, r, o.password))
    }
}

/// A multi-line read-only text area filling `r`, scrolled as needed.
pub fn text_area(ui: &mut Ui, sx: &Sx, r: Rect, id: Id, value: &str, mono: bool, hint: &str) {
    let p = ui.painter().clone();
    p.rect_filled(r, CornerRadius::same(4), sx.control);
    p.rect_stroke(r, CornerRadius::same(4), Stroke::new(1.0, sx.border), StrokeKind::Inside);
    let inner = r.shrink(1.0);
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner).id_salt(id));
    child.set_clip_rect(inner.intersect(ui.clip_rect()));
    child.visuals_mut().selection.bg_fill = sx.accent;
    child.visuals_mut().selection.stroke = Stroke::new(1.0, sx.on_accent);
    let font = if mono { theme::mono(13.0) } else { font() };
    let hint = egui::RichText::new(hint).font(font.clone()).color(sx.text_secondary.gamma_multiply(0.6));
    egui::ScrollArea::both().id_salt(id.with("scroll")).auto_shrink([false, false]).show(&mut child, |ui| {
        let mut shown: &str = value;
        ui.add(egui::TextEdit::multiline(&mut shown).font(font).text_color(sx.text).hint_text(hint).frame(egui::Frame::NONE.inner_margin(egui::Margin::symmetric(8, 6))).desired_width(f32::INFINITY).min_size(inner.size()));
    });
}

/// A CheckBox (Fluent: a 20 px box, 8 px to its text) whose text is SemiBold unless `normal`.
pub fn check(ui: &mut Ui, sx: &Sx, at: Pos2, id: Id, text: &str, value: &mut bool, enabled: bool, normal: bool) -> Response {
    let f = if normal { font() } else { theme::semibold(13.0) };
    let w = 20.0 + if text.is_empty() { 0.0 } else { 8.0 + text_w(ui.painter(), text, f.clone()) };
    let r = Rect::from_min_size(at, vec2(w, CHECK_H));
    let resp = ui.interact(r, id, if enabled { Sense::click() } else { Sense::hover() });
    if resp.clicked() {
        *value = !*value;
    }
    let p = ui.painter();
    let b = Rect::from_center_size(pos2(r.min.x + 10.0, r.center().y), vec2(20.0, 20.0));
    let hover = enabled && resp.hovered();
    if *value {
        let fill = if !enabled { dim(sx.accent) } else if hover { sx.accent_end } else { sx.accent };
        p.rect_filled(b, CornerRadius::same(4), fill);
        icons::modern(p, "check", b, 14.0, sx.on_accent);
    } else {
        p.rect_filled(b, CornerRadius::same(4), if hover { sx.control_hover } else { sx.control });
        p.rect_stroke(b, CornerRadius::same(4), Stroke::new(1.0, if enabled { sx.text_secondary.gamma_multiply(0.8) } else { dim(sx.text_secondary) }), StrokeKind::Inside);
    }
    if !text.is_empty() {
        p.text(pos2(b.max.x + 8.0, r.center().y), Align2::LEFT_CENTER, text, f, if enabled { sx.text } else { dim(sx.text) });
    }
    resp
}

/// The width of a check box with this text.
pub fn check_w(p: &Painter, text: &str, normal: bool) -> f32 {
    20.0 + 8.0 + text_w(p, text, if normal { font() } else { theme::semibold(13.0) })
}

/// A ComboBox face showing `shown`; open its choices with `Menus::open` when it is clicked.
pub fn combo(ui: &mut Ui, sx: &Sx, r: Rect, id: Id, shown: &str, enabled: bool) -> Response {
    let resp = ui.interact(r, id, if enabled { Sense::click() } else { Sense::hover() });
    let p = ui.painter();
    p.rect_filled(r, CornerRadius::same(4), if enabled && resp.hovered() { sx.control_hover } else { sx.control });
    p.rect_stroke(r, CornerRadius::same(4), Stroke::new(1.0, sx.border), StrokeKind::Inside);
    let ink = if enabled { sx.text } else { dim(sx.text) };
    p.text(pos2(r.min.x + 8.0 + 4.0, r.center().y), Align2::LEFT_CENTER, truncate(p, shown, font(), r.width() - 44.0), font(), ink);
    icons::modern(p, "chevron-down", Rect::from_min_size(pos2(r.max.x - 12.0 - 12.0, r.min.y), vec2(12.0, r.height())), 12.0, ink);
    resp
}

/// An editable ComboBox: a text box with the drop-down arrow at its right. Returns the text
/// box's response and whether the arrow was clicked (open the choices with `Menus`).
pub fn combo_edit(ui: &mut Ui, sx: &Sx, r: Rect, id: Id, value: &mut String, enabled: bool) -> (Response, bool) {
    let arrow = Rect::from_min_max(pos2(r.max.x - 36.0, r.min.y), r.max);
    let resp = text_box(ui, sx, Rect::from_min_max(r.min, pos2(arrow.min.x + 4.0, r.max.y)), id, value, BoxOpts { disabled: !enabled, ..Default::default() });
    let a = ui.interact(arrow, id.with("arrow"), if enabled { Sense::click() } else { Sense::hover() });
    let p = ui.painter();
    p.rect_filled(arrow, CornerRadius { nw: 0, sw: 0, ne: 4, se: 4 }, if enabled && a.hovered() { sx.control_hover } else { sx.control });
    p.rect_stroke(arrow, CornerRadius { nw: 0, sw: 0, ne: 4, se: 4 }, Stroke::new(1.0, sx.border), StrokeKind::Inside);
    icons::modern(p, "chevron-down", arrow, 12.0, if enabled { sx.text } else { dim(sx.text) });
    (resp, a.clicked())
}

/// A Fluent ProgressBar: a rounded track with the done part in the accent.
pub fn progress(p: &Painter, r: Rect, percent: f64, sx: &Sx) {
    let radius = CornerRadius::same((r.height() / 2.0).min(3.0) as u8);
    p.rect_filled(r, radius, sx.control_hover);
    let w = r.width() * (percent.clamp(0.0, 100.0) / 100.0) as f32;
    if w > 0.5 {
        p.rect_filled(Rect::from_min_size(r.min, vec2(w, r.height())), radius, sx.accent);
    }
}

/// The open drop-down of a window (one at a time), and which control it belongs to.
#[derive(Default)]
pub struct Menus {
    open: Option<(Popup, u32)>,
}

impl Menus {
    /// Opens `options` under `r` for control `tag`, the `selected` one ticked.
    pub fn open_choices(&mut self, id: Id, r: Rect, tag: u32, options: &[&str], selected: usize) {
        let entries = options.iter().enumerate().map(|(i, o)| Entry::Item { icon: None, label: o.to_string(), shortcut: String::new(), checked: Some(i == selected), enabled: true, action: i as u32 }).collect();
        self.open = Some((Popup::new(id.with(("choices", tag)), r.left_bottom(), entries), tag));
    }

    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// Shows the open menu; returns (control, chosen entry) once something is picked.
    pub fn show(&mut self, ctx: &egui::Context, dark: bool) -> Option<(u32, u32)> {
        let (popup, tag) = self.open.as_mut()?;
        match menus::show(ctx, popup, dark) {
            menus::Outcome::Open => None,
            menus::Outcome::Chose(a) => {
                let tag = *tag;
                self.open = None;
                Some((tag, a))
            }
            menus::Outcome::Dismissed => {
                self.open = None;
                None
            }
        }
    }
}

/// A bitmap as a texture image, shrunk to the largest side the GPU takes (a long scrolling
/// capture can be taller than that).
pub fn texture_image(b: &lx_core::Bitmap) -> egui::ColorImage {
    let max = crate::gfx::MAX_TEXTURE_SIDE as u32;
    let fitted;
    let b = if b.width() > max || b.height() > max {
        fitted = b.thumbnail(max, max);
        &fitted
    } else {
        b
    };
    egui::ColorImage::from_rgba_unmultiplied([b.width() as usize, b.height() as usize], &b.to_rgba())
}

/// Everything dropped on the window this frame.
pub fn dropped_paths(ui: &Ui) -> Vec<std::path::PathBuf> {
    ui.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect())
}

/// The first dropped path that `want` takes (a file, a folder), with where the pointer was.
pub fn dropped_file_where(ui: &Ui, want: impl Fn(&std::path::Path) -> bool) -> Option<(std::path::PathBuf, Option<Pos2>)> {
    ui.input(|i| {
        let path = i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).find(|p| want(p))?;
        let ppp = i.pixels_per_point;
        let at = lx_platform::os::tools::cursor_in_window_under().map(|(x, y)| pos2(x as f32 / ppp, y as f32 / ppp));
        Some((path, at))
    })
}

/// A Fluent ToggleSwitch with no On/Off text: a 40x20 pill, its knob at the right and the pill
/// in the accent when on. `r` is the row; the switch sits at its right end, centred.
pub fn toggle(ui: &mut Ui, sx: &Sx, row: Rect, id: Id, value: &mut bool, enabled: bool) -> Response {
    let r = Rect::from_min_size(pos2(row.max.x - 40.0, row.center().y - 10.0), vec2(40.0, 20.0));
    let resp = ui.interact(r, id, if enabled { Sense::click() } else { Sense::hover() });
    if resp.clicked() {
        *value = !*value;
    }
    let p = ui.painter();
    let hover = enabled && resp.hovered();
    let knob_r = if hover { 7.0 } else { 6.0 };
    if *value {
        let fill = if !enabled { dim(sx.accent) } else if hover { sx.accent_end } else { sx.accent };
        p.rect_filled(r, CornerRadius::same(10), fill);
        p.circle_filled(pos2(r.max.x - 10.0, r.center().y), knob_r, if enabled { sx.on_accent } else { dim(sx.on_accent) });
    } else {
        let ink = if enabled { sx.text_secondary.gamma_multiply(0.8) } else { dim(sx.text_secondary) };
        p.rect_filled(r, CornerRadius::same(10), if hover { sx.control_hover } else { sx.control });
        p.rect_stroke(r, CornerRadius::same(10), Stroke::new(1.0, ink), StrokeKind::Inside);
        p.circle_filled(pos2(r.min.x + 10.0, r.center().y), knob_r, if enabled { sx.text } else { dim(sx.text) });
    }
    resp
}

/// A row of a settings panel: its text (Normal weight) at the left, a toggle switch at the right.
pub fn toggle_row(ui: &mut Ui, sx: &Sx, row: Rect, id: Id, text: &str, value: &mut bool, enabled: bool) -> bool {
    let ink = if enabled { sx.text_secondary } else { dim(sx.text_secondary) };
    ui.painter().text(pos2(row.min.x, row.center().y), Align2::LEFT_CENTER, text, font(), ink);
    toggle(ui, sx, row, id, value, enabled).clicked()
}

/// A NumericUpDown (40 high, the value centred, spinner buttons 18 wide at the right).
#[allow(clippy::too_many_arguments)]
pub fn number(ui: &mut Ui, sx: &Sx, r: Rect, id: Id, value: &mut f64, min: f64, max: f64, step: f64, enabled: bool) -> bool {
    let p = ui.painter().clone();
    p.rect_filled(r, CornerRadius::same(4), sx.control);
    p.rect_stroke(r, CornerRadius::same(4), Stroke::new(1.0, sx.border), StrokeKind::Inside);
    let before = *value;
    let spin = Rect::from_min_max(pos2(r.max.x - 19.0, r.min.y + 1.0), pos2(r.max.x - 1.0, r.max.y - 1.0));
    let field = Rect::from_min_max(pos2(r.min.x + 8.0, r.min.y), pos2(spin.min.x, r.max.y));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(field).id_salt(id).layout(egui::Layout::centered_and_justified(egui::Direction::LeftToRight)));
    let wv = &mut child.visuals_mut().widgets;
    for w in [&mut wv.inactive, &mut wv.hovered, &mut wv.active, &mut wv.noninteractive] {
        w.bg_stroke = Stroke::NONE;
        w.bg_fill = Color32::TRANSPARENT;
        w.weak_bg_fill = Color32::TRANSPARENT;
        w.fg_stroke = Stroke::new(1.0, if enabled { sx.text } else { dim(sx.text) });
    }
    child.add_enabled(enabled, egui::DragValue::new(value).range(min..=max).speed(0.2).max_decimals(0));
    p.rect_filled(spin, CornerRadius { nw: 0, ne: 3, sw: 0, se: 3 }, sx.control_disabled);
    let half = spin.height() / 2.0;
    for (i, (icon, dir)) in [("chevron-up", 1.0), ("chevron-down", -1.0)].into_iter().enumerate() {
        let b = Rect::from_min_size(pos2(spin.min.x, spin.min.y + i as f32 * half), vec2(spin.width(), half));
        let resp = ui.interact(b, id.with(icon), if enabled { Sense::click() } else { Sense::hover() });
        if enabled && resp.hovered() {
            p.rect_filled(b, 0.0, sx.control_hover);
        }
        icons::modern(&p, icon, b, 10.0, if enabled { sx.text } else { dim(sx.text) });
        if resp.clicked() {
            *value = (*value + dir * step).clamp(min, max);
        }
    }
    (*value - before).abs() > f64::EPSILON
}

/// An indeterminate Fluent ProgressBar: a segment sweeping across the track.
pub fn progress_busy(ui: &Ui, r: Rect, sx: &Sx) {
    let p = ui.painter();
    p.rect_filled(r, 0.0, sx.control_hover);
    let t = (ui.input(|i| i.time) % 2.0) as f32 / 2.0;
    let w = r.width() * 0.3;
    let x = r.min.x - w + (r.width() + w) * t;
    let seg = Rect::from_min_max(pos2(x.max(r.min.x), r.min.y), pos2((x + w).min(r.max.x), r.max.y));
    if seg.width() > 0.0 {
        p.rect_filled(seg, 0.0, sx.accent);
    }
    ui.ctx().request_repaint();
}

/// Text wrapped to `max_w` and centred under `top`.
pub fn wrapped_centred(p: &Painter, top: Pos2, max_w: f32, text: &str, color: Color32) -> f32 {
    let mut job = egui::text::LayoutJob::simple(text.to_string(), font(), color, max_w);
    job.halign = egui::Align::Center;
    let g = p.layout_job(job);
    let h = g.size().y;
    p.galley(pos2(top.x, top.y), g, color);
    h
}

/// A Fluent Slider (ControlStyles.axaml:827-839): a 4 px track filled in `Accent.Border` up to the
/// thumb, a 20 px thumb in `Accent.Border` ringed 4 px (3 on hover) in `Control.Background`.
pub fn slider(ui: &mut Ui, sx: &Sx, r: Rect, id: Id, value: &mut f64, min: f64, max: f64) -> bool {
    let resp = ui.interact(r, id, Sense::click_and_drag());
    let before = *value;
    let (x0, x1) = (r.min.x + 10.0, r.max.x - 10.0);
    if let Some(p) = resp.interact_pointer_pos().filter(|_| resp.dragged() || resp.clicked() || resp.is_pointer_button_down_on()) {
        let t = ((p.x - x0) / (x1 - x0).max(1.0)).clamp(0.0, 1.0) as f64;
        *value = (min + t * (max - min)).round().clamp(min, max);
    }
    let t = if max > min { ((*value - min) / (max - min)).clamp(0.0, 1.0) as f32 } else { 0.0 };
    let cx = x0 + (x1 - x0) * t;
    let cy = r.center().y;
    let p = ui.painter();
    p.rect_filled(Rect::from_min_max(pos2(x0, cy - 2.0), pos2(x1, cy + 2.0)), CornerRadius::same(2), sx.control_hover);
    p.rect_filled(Rect::from_min_max(pos2(x0, cy - 2.0), pos2(cx, cy + 2.0)), CornerRadius::same(2), sx.accent_border);
    let ring = if resp.hovered() || resp.dragged() { 3.0 } else { 4.0 };
    p.circle_filled(pos2(cx, cy), 10.0, sx.control);
    p.circle_filled(pos2(cx, cy), 10.0 - ring, sx.accent_border);
    (*value - before).abs() > f64::EPSILON
}

/// HSV (0..360, 0..1, 0..1) of an RGB colour.
pub fn to_hsv(c: [u8; 3]) -> (f32, f32, f32) {
    let (r, g, b) = (c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let h = if d == 0.0 {
        0.0
    } else if max == r {
        60.0 * (((g - b) / d).rem_euclid(6.0))
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    (h, if max == 0.0 { 0.0 } else { d / max }, max)
}

pub fn from_hsv(h: f32, s: f32, v: f32) -> [u8; 3] {
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0).rem_euclid(2.0) - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match (h.rem_euclid(360.0) / 60.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    [((r + m) * 255.0).round() as u8, ((g + m) * 255.0).round() as u8, ((b + m) * 255.0).round() as u8]
}

/// "#RRGGBB" of a colour, or the colour of such text.
pub fn hex(c: [u8; 3]) -> String {
    format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}

pub fn parse_hex(t: &str) -> Option<[u8; 3]> {
    let t = t.trim().trim_start_matches('#');
    if t.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(t, 16).ok()?;
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}

/// A colour button (`Button.color-button`): a 24 px swatch with its hex text, 10 apart.
pub fn color_button(ui: &mut Ui, sx: &Sx, r: Rect, id: Id, c: [u8; 3]) -> Response {
    let resp = ui.interact(r, id, Sense::click());
    let p = ui.painter();
    p.rect_filled(r, CornerRadius::same(4), if resp.hovered() { sx.control_hover } else { sx.control });
    p.rect_stroke(r, CornerRadius::same(4), Stroke::new(1.0, sx.border), StrokeKind::Inside);
    let sw = Rect::from_min_size(pos2(r.min.x + 10.0, r.center().y - 12.0), vec2(24.0, 24.0));
    p.rect_filled(sw, CornerRadius::same(4), Color32::from_rgb(c[0], c[1], c[2]));
    p.rect_stroke(sw, CornerRadius::same(4), Stroke::new(1.0, sx.border), StrokeKind::Inside);
    p.text(pos2(sw.max.x + 10.0, r.center().y), Align2::LEFT_CENTER, hex(c), font(), sx.text);
    resp
}

/// What an open colour flyout keeps: the hex being typed, and hue, saturation and value (so a
/// grey or black keeps the hue and saturation it was given).
#[derive(Clone, Debug)]
pub struct ColorEdit {
    pub hex: String,
    pub hsv: (f32, f32, f32),
}

impl ColorEdit {
    pub fn new(c: [u8; 3]) -> Self {
        Self { hex: hex(c), hsv: to_hsv(c) }
    }
}

/// The colour flyout of a colour button (Avalonia's ColorView, 320 x 320): a saturation and
/// value square, a hue strip and the hex value. Shown below `anchor`; returns false once it is
/// dismissed (a click outside or Escape).
pub fn color_flyout(ctx: &egui::Context, sx: &Sx, id: Id, anchor: Rect, c: &mut [u8; 3], edit: &mut ColorEdit) -> bool {
    let size = vec2(320.0, 320.0) + vec2(16.0, 16.0);
    let screen = ctx.content_rect();
    let x = (anchor.center().x - size.x / 2.0).clamp(screen.min.x, (screen.max.x - size.x).max(screen.min.x));
    let mut at = pos2(x, anchor.max.y + 4.0);
    if at.y + size.y > screen.max.y {
        at.y = (anchor.min.y - 4.0 - size.y).max(screen.min.y);
    }
    let mut keep = true;
    let area = egui::Area::new(id).order(egui::Order::Foreground).fixed_pos(at).fade_in(false).constrain(false).show(ctx, |ui| {
        let r = Rect::from_min_size(at, size);
        ui.allocate_rect(r, Sense::click());
        let p = ui.painter().clone();
        p.rect_filled(r, CornerRadius::same(8), sx.bg_popup);
        p.rect_stroke(r, CornerRadius::same(8), Stroke::new(1.0, sx.border), StrokeKind::Inside);
        let inner = r.shrink(16.0);
        // Hue and saturation stay as set even where the colour cannot show them (grey, black).
        if from_hsv(edit.hsv.0, edit.hsv.1, edit.hsv.2) != *c {
            edit.hsv = to_hsv(*c);
        }
        let (mut h, mut s, mut v) = edit.hsv;
        let sq = Rect::from_min_size(inner.min, vec2(inner.width(), 222.0));
        // The square: white to the hue across, to black down.
        let hue = from_hsv(h, 1.0, 1.0);
        let hue_c = Color32::from_rgb(hue[0], hue[1], hue[2]);
        // Two layers, each linear along one axis: white to the hue, then clear to black.
        for corners in [[Color32::WHITE, hue_c, hue_c, Color32::WHITE], [Color32::TRANSPARENT, Color32::TRANSPARENT, Color32::BLACK, Color32::BLACK]] {
            let mut mesh = egui::Mesh::default();
            for (pt, col) in [sq.left_top(), sq.right_top(), sq.right_bottom(), sq.left_bottom()].into_iter().zip(corners) {
                mesh.colored_vertex(pt, col);
            }
            mesh.add_triangle(0, 1, 2);
            mesh.add_triangle(0, 2, 3);
            p.add(egui::Shape::mesh(mesh));
        }
        let sr = ui.interact(sq, id.with("sv"), Sense::click_and_drag());
        if let Some(pt) = sr.interact_pointer_pos().filter(|_| sr.is_pointer_button_down_on() || sr.clicked()) {
            s = ((pt.x - sq.min.x) / sq.width()).clamp(0.0, 1.0);
            v = 1.0 - ((pt.y - sq.min.y) / sq.height()).clamp(0.0, 1.0);
            *c = from_hsv(h, s, v);
            edit.hex = hex(*c);
            edit.hsv = (h, s, v);
        }
        let knob = pos2(sq.min.x + s * sq.width(), sq.min.y + (1.0 - v) * sq.height());
        p.circle_stroke(knob, 6.0, Stroke::new(2.0, Color32::WHITE));
        p.circle_stroke(knob, 7.0, Stroke::new(1.0, Color32::BLACK));
        let strip = Rect::from_min_size(pos2(inner.min.x, sq.max.y + 12.0), vec2(inner.width(), 16.0));
        let mut mesh = egui::Mesh::default();
        for i in 0..=6 {
            let t = i as f32 / 6.0;
            let col = from_hsv(t * 360.0, 1.0, 1.0);
            let x = strip.min.x + t * strip.width();
            mesh.colored_vertex(pos2(x, strip.min.y), Color32::from_rgb(col[0], col[1], col[2]));
            mesh.colored_vertex(pos2(x, strip.max.y), Color32::from_rgb(col[0], col[1], col[2]));
            if i > 0 {
                let b = (i as u32 - 1) * 2;
                mesh.add_triangle(b, b + 1, b + 2);
                mesh.add_triangle(b + 1, b + 3, b + 2);
            }
        }
        p.add(egui::Shape::mesh(mesh));
        let hr = ui.interact(strip, id.with("hue"), Sense::click_and_drag());
        if let Some(pt) = hr.interact_pointer_pos().filter(|_| hr.is_pointer_button_down_on() || hr.clicked()) {
            h = ((pt.x - strip.min.x) / strip.width()).clamp(0.0, 0.9999) * 360.0;
            *c = from_hsv(h, s, v);
            edit.hex = hex(*c);
            edit.hsv = (h, s, v);
        }
        let hx = strip.min.x + h / 360.0 * strip.width();
        p.rect_stroke(Rect::from_center_size(pos2(hx, strip.center().y), vec2(6.0, 20.0)), CornerRadius::same(2), Stroke::new(2.0, Color32::WHITE), StrokeKind::Middle);
        let row = Rect::from_min_size(pos2(inner.min.x, strip.max.y + 12.0), vec2(inner.width(), CONTROL_H));
        let sw = Rect::from_min_size(row.min, vec2(CONTROL_H, CONTROL_H));
        p.rect_filled(sw, CornerRadius::same(4), Color32::from_rgb(c[0], c[1], c[2]));
        p.rect_stroke(sw, CornerRadius::same(4), Stroke::new(1.0, sx.border), StrokeKind::Inside);
        let tb = Rect::from_min_max(pos2(sw.max.x + 8.0, row.min.y), row.max);
        if text_box(ui, sx, tb, id.with("hex"), &mut edit.hex, BoxOpts { mono: true, ..Default::default() }).changed() {
            if let Some(n) = parse_hex(&edit.hex) {
                *c = n;
                edit.hsv = to_hsv(n);
            }
        }
    });
    let (escape, outside) = ctx.input(|i| (i.key_pressed(egui::Key::Escape), i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !area.response.rect.contains(p) && !anchor.contains(p))));
    if escape || outside {
        keep = false;
    }
    keep
}
