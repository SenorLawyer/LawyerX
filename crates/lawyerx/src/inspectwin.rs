//! ShareX's Inspect window (ShareX.Tools/Tools/InspectWindow/InspectWindowWindow.axaml) and its
//! picker overlay (InspectWindowPickerOverlay.axaml): pick a window or a control on screen, or
//! choose a window from the list, and read its handle, title, class, process, rectangles and
//! styles; a top-level window can be kept on top and made see-through. Spec:
//! docs/port/utility-tools-spec.md section 7.

use crate::commands::Dialog;
use crate::mainwin::Request;
use crate::sx::Sx;
use crate::tools::{Out, Tool};
use crate::toolui::{self as tu, CONTROL_H};
use egui::{pos2, vec2, Align2, Color32, CornerRadius, Id, Rect, Sense, Stroke, StrokeKind, TextureHandle, Ui};
use lx_platform::os::inspect::{self, Inspected, Listed, PickOverlay, Picked};

/// InspectWindowProperty: a name, its value, and whether it spans lines.
#[derive(Clone, Debug, PartialEq)]
pub struct Detail {
    pub name: &'static str,
    pub value: String,
    pub multiline: bool,
}

/// "X: 10  Y: 20  |  Width: 300  Height: 200", or nothing for an empty rectangle.
pub fn rect_text(r: lx_core::Rect) -> String {
    if r.w == 0 && r.h == 0 && r.x == 0 && r.y == 0 {
        return String::new();
    }
    format!("X: {}  Y: {}  |  Width: {}  Height: {}", r.x, r.y, r.w, r.h)
}

/// InspectWindowViewModel.UpdateWindowInfo's details.
pub fn details(i: &Inspected) -> Vec<Detail> {
    let d = |name, value: String, multiline| Detail { name, value, multiline };
    vec![
        d("Window handle", format!("0x{:08X}", i.hwnd as i64), false),
        d("Window title", i.title.clone(), false),
        d("Class name", i.class.clone(), false),
        d("Process name", i.process_name.clone(), false),
        d("Process file name", i.process_file.clone(), false),
        d("Process identifier", if i.process_name.is_empty() && i.pid == 0 { String::new() } else { i.pid.to_string() }, false),
        d("Window rectangle", rect_text(i.rect), false),
        d("Client rectangle", rect_text(i.client), false),
        d("Window styles", lx_core::winstyle::lines(i.style), true),
        d("Extended window styles", lx_core::winstyle::lines(i.ex_style), true),
    ]
}

/// ClipboardText: each detail's name and value, a blank line between them.
pub fn copy_text(ds: &[Detail]) -> String {
    ds.iter().map(|d| format!("{}\r\n{}", d.name, d.value)).collect::<Vec<_>>().join("\r\n\r\n")
}

/// The subtitle: "process  |  class", or whichever there is.
pub fn subtitle(i: &Inspected) -> String {
    match (i.process_name.trim().is_empty(), i.class.trim().is_empty()) {
        (true, _) => i.class.clone(),
        (false, true) => i.process_name.clone(),
        (false, false) => format!("{}  |  {}", i.process_name, i.class),
    }
}

/// A list entry's text: "title  —  process".
pub fn list_name(l: &Listed) -> String {
    if l.process_name.trim().is_empty() { l.title.clone() } else { format!("{}  \u{2014}  {}", l.title, l.process_name) }
}

fn texture(ctx: &egui::Context, name: &str, b: &lx_core::Bitmap) -> TextureHandle {
    let img = egui::ColorImage::from_rgba_unmultiplied([b.width() as usize, b.height() as usize], &b.to_rgba());
    crate::gfx::load_texture(ctx, name, img, egui::TextureOptions::LINEAR)
}

/// The window list combo of the Inspect and Borderless windows (InspectWindowListItem): each
/// window's icon and "title  —  process"; the list is read again whenever it opens.
#[derive(Default)]
pub struct WindowList {
    items: Vec<(Listed, Option<TextureHandle>)>,
    open: bool,
    /// The entry chosen (shown in the combo until something else is chosen).
    pub choice: Option<usize>,
}

impl WindowList {
    fn reload(&mut self, ctx: &egui::Context, own: isize) {
        let mut l = inspect::windows_to_inspect(own, 32);
        // OrderBy(Title, CurrentCultureIgnoreCase).
        l.sort_by(|a, b| lx_platform::os::tools::culture_order(&a.title.to_lowercase(), &b.title.to_lowercase()));
        self.items = l.into_iter().enumerate().map(|(i, w)| {
            let t = w.icon.as_ref().map(|b| texture(ctx, &format!("window-list-{i}"), b));
            (w, t)
        }).collect();
        self.choice = None;
    }

    /// The chosen entry's window.
    pub fn chosen(&self) -> Option<&Listed> {
        self.choice.and_then(|i| self.items.get(i)).map(|(l, _)| l)
    }

    /// The combo at `r` (icons `icon` points square), and its drop-down when open. Returns the
    /// window just chosen.
    pub fn show(&mut self, ui: &mut Ui, sx: &Sx, r: Rect, id: Id, icon: f32, own: isize) -> Option<isize> {
        let resp = ui.interact(r, id, Sense::click());
        let p = ui.painter().clone();
        p.rect_filled(r, CornerRadius::same(4), if resp.hovered() { sx.control_hover } else { sx.control });
        p.rect_stroke(r, CornerRadius::same(4), Stroke::new(1.0, sx.border), StrokeKind::Inside);
        match self.choice.and_then(|i| self.items.get(i)) {
            Some((l, t)) => Self::row(&p, sx, Rect::from_min_max(pos2(r.min.x + 8.0, r.min.y), pos2(r.max.x - 28.0, r.max.y)), l, t.as_ref(), icon),
            None => {
                p.text(pos2(r.min.x + 12.0, r.center().y), Align2::LEFT_CENTER, "Select window", tu::font(), sx.text_secondary.gamma_multiply(0.6));
            }
        }
        crate::icons::modern(&p, "chevron-down", Rect::from_min_size(pos2(r.max.x - 24.0, r.min.y), vec2(12.0, r.height())), 12.0, sx.text);
        if resp.clicked() {
            // DropDownOpened: the list is read again.
            self.open = !self.open;
            if self.open {
                self.reload(ui.ctx(), own);
            }
        }
        if self.open { self.popup(ui, sx, r, id, icon) } else { None }
    }

    fn row(p: &egui::Painter, sx: &Sx, r: Rect, l: &Listed, t: Option<&TextureHandle>, size: f32) {
        let icon = Rect::from_min_size(pos2(r.min.x, r.center().y - size / 2.0), vec2(size, size));
        match t {
            Some(t) => {
                p.image(t.id(), icon, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
            }
            None => crate::icons::modern(p, "window", icon, 13.0, sx.text_secondary),
        }
        let tx = icon.max.x + 8.0;
        p.text(pos2(tx, r.center().y), Align2::LEFT_CENTER, crate::mainwin::truncate(p, &list_name(l), tu::font(), r.max.x - tx), tu::font(), sx.text);
    }

    fn popup(&mut self, ui: &mut Ui, sx: &Sx, anchor: Rect, id: Id, size: f32) -> Option<isize> {
        let ctx = ui.ctx().clone();
        let rows = self.items.len().max(1);
        let screen = ctx.content_rect();
        let below = screen.max.y - anchor.max.y - 8.0;
        let above = anchor.min.y - screen.min.y - 8.0;
        let want = (rows as f32 * 36.0 + 8.0).min(420.0);
        // Below the combo, or above it when there is more room there.
        let (h, at) = if want <= below || below >= above { (want.min(below).max(44.0), pos2(anchor.min.x, anchor.max.y + 4.0)) } else { (want.min(above), pos2(anchor.min.x, anchor.min.y - 4.0 - want.min(above))) };
        let mut chosen = None;
        let area = egui::Area::new(id.with("popup")).order(egui::Order::Foreground).fixed_pos(at).fade_in(false).constrain(false).show(&ctx, |ui| {
            let r = Rect::from_min_size(at, vec2(anchor.width(), h));
            ui.allocate_rect(r, Sense::hover());
            let p = ui.painter().clone();
            p.rect_filled(r, CornerRadius::same(4), sx.bg_menu);
            p.rect_stroke(r, CornerRadius::same(4), Stroke::new(1.0, sx.border), StrokeKind::Inside);
            let inner = r.shrink(4.0);
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner));
            child.set_clip_rect(inner);
            egui::ScrollArea::vertical().id_salt(id.with("scroll")).auto_shrink([false, false]).show(&mut child, |ui| {
                for (i, (l, t)) in self.items.iter().enumerate() {
                    let (row, resp) = ui.allocate_exact_size(vec2(inner.width(), 36.0), Sense::click());
                    if resp.hovered() {
                        ui.painter().rect_filled(row, CornerRadius::same(4), sx.control_hover);
                    }
                    Self::row(ui.painter(), sx, row.shrink2(vec2(10.0, 0.0)), l, t.as_ref(), size);
                    if resp.clicked() {
                        chosen = Some(i);
                    }
                }
            });
        });
        if let Some(i) = chosen {
            self.open = false;
            self.choice = Some(i);
            return self.items.get(i).map(|(l, _)| l.hwnd);
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape) || (i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !area.response.rect.contains(p) && !anchor.contains(p)))) {
            self.open = false;
        }
        None
    }
}

#[derive(Default)]
pub struct InspectWin {
    selected: Option<Inspected>,
    top_level: bool,
    details: Vec<Detail>,
    topmost: bool,
    opacity: f64,
    icon: Option<TextureHandle>,
    list: WindowList,
    /// This window's own handle, left out of the list and of picks.
    own: isize,
    pick: Option<(PickOverlay, bool)>,
}

impl InspectWin {
    /// The app made the picker overlay: hold it until it ends.
    pub fn start_pick(&mut self, overlay: PickOverlay, top_level: bool) {
        self.pick = Some((overlay, top_level));
    }

    /// Called when the picker wakes the app: the window under the picked point (the overlay
    /// hidden first), shown again either way.
    pub fn finish_pick(&mut self, ctx: Option<&egui::Context>) -> Vec<Request> {
        let Some((overlay, top_level)) = &self.pick else { return Vec::new() };
        let Some(result) = overlay.result() else { return Vec::new() };
        let top_level = *top_level;
        overlay.hide();
        let picked = match result {
            Picked::At(x, y) => Some(inspect::window_at(x, y, top_level)),
            Picked::Cancelled => None,
        };
        self.pick = None;
        if let Some(h) = picked {
            self.select(h, top_level, ctx);
        }
        vec![Request::ShowDialog(Dialog::Utility(Tool::InspectWindow), true)]
    }

    pub fn set_own(&mut self, own: isize) {
        self.own = own;
    }

    /// SelectWindow.
    fn select(&mut self, h: isize, top_level: bool, ctx: Option<&egui::Context>) {
        if h == 0 || h == self.own {
            return;
        }
        self.top_level = top_level;
        self.list.choice = None;
        self.refresh(h, ctx);
    }

    /// UpdateWindowInfo (Refresh reads the same window again).
    fn refresh(&mut self, h: isize, ctx: Option<&egui::Context>) {
        match inspect::inspect(h, 16) {
            Some(i) => {
                self.details = details(&i);
                if self.top_level {
                    self.topmost = i.ex_style & 0x8 != 0;
                    self.opacity = (i.opacity as f64 / 255.0 * 100.0).round();
                }
                self.icon = match (ctx, &i.icon) {
                    (Some(c), Some(b)) => Some(texture(c, "inspect-icon", b)),
                    _ => None,
                };
                self.selected = Some(i);
            }
            None => self.clear(),
        }
    }

    fn clear(&mut self) {
        self.selected = None;
        self.top_level = false;
        self.details.clear();
        self.topmost = false;
        self.opacity = 100.0;
        self.icon = None;
    }

    pub fn show(&mut self, ui: &mut Ui, dark: bool, out: &mut Out) {
        let sx = Sx::of(dark);
        let id = Id::NULL.with("inspect-window");
        let full = ui.max_rect();
        let p = ui.painter().clone();
        p.rect_filled(full, 0.0, sx.bg_main);
        let inner = full.shrink(16.0);
        let has = self.selected.is_some();

        // Pick window, Pick control, the window list.
        let bar = Rect::from_min_size(inner.min, vec2(inner.width(), 66.0));
        tu::panel(&p, bar, &sx);
        let y = bar.min.y + tu::PANEL_PAD;
        let mut x = bar.min.x + tu::PANEL_PAD;
        for (top, icon, text) in [(true, "region", "Pick window"), (false, "pointer", "Pick control")] {
            let w = tu::button_w(&p, Some(icon), text);
            let r = Rect::from_min_size(pos2(x, y), vec2(w, CONTROL_H));
            if tu::button(ui, &sx, r, id.with(("pick", top)), Some(icon), text, true).clicked() {
                out.push(Request::InspectPick(top));
            }
            x = r.max.x + 8.0;
        }
        let combo = Rect::from_min_max(pos2(x, y), pos2(bar.max.x - tu::PANEL_PAD, y + CONTROL_H));
        if let Some(h) = self.list.show(ui, &sx, combo, id.with("windows"), 20.0, self.own) {
            let choice = self.list.choice;
            self.select(h, true, Some(ui.ctx()));
            self.list.choice = choice;
        }

        // Left: the target and its settings; right: the details.
        let body = Rect::from_min_max(pos2(inner.min.x, bar.max.y + 12.0), inner.max);
        let left = Rect::from_min_size(body.min, vec2(300.0, body.height()));
        let right = Rect::from_min_max(pos2(left.max.x + 12.0, body.min.y), body.max);
        let card_h = self.target_card(ui, &sx, left, id);
        if has && self.top_level {
            let r = Rect::from_min_size(pos2(left.min.x, left.min.y + card_h + 12.0), vec2(300.0, 1.0 + 16.0 + tu::HEADING_H + 12.0 + 32.0 + 12.0 + 20.0 + 32.0 + 16.0 + 1.0));
            self.settings_card(ui, &sx, r, id);
        }

        tu::panel(&p, right, &sx);
        let head = Rect::from_min_size(pos2(right.min.x + 12.0, right.min.y + 12.0), vec2(right.width() - 24.0, CONTROL_H));
        tu::heading(&p, head.min.x, head.center().y, "Window information", &sx);
        let rw = tu::button_w(&p, Some("refresh"), "Refresh");
        let refresh = Rect::from_min_size(pos2(head.max.x - rw, head.min.y), vec2(rw, CONTROL_H));
        let cw = tu::button_w(&p, Some("copy"), "Copy all");
        let copy = Rect::from_min_size(pos2(refresh.min.x - 8.0 - cw, head.min.y), vec2(cw, CONTROL_H));
        if tu::button(ui, &sx, copy, id.with("copy"), Some("copy"), "Copy all", has).clicked() {
            out.push(Request::CopyText(copy_text(&self.details)));
        }
        if tu::button(ui, &sx, refresh, id.with("refresh"), Some("refresh"), "Refresh", has).clicked() {
            if let Some(h) = self.selected.as_ref().map(|i| i.hwnd) {
                self.refresh(h, Some(ui.ctx()));
            }
        }
        let area = Rect::from_min_max(pos2(right.min.x + 12.0, head.max.y + 12.0), pos2(right.max.x - 12.0, right.max.y - 12.0));
        if !has {
            let msg = "Pick a target to inspect its window properties";
            let top = area.center().y - (48.0 + 10.0 + 17.0) / 2.0;
            crate::icons::modern(&p, "inspect-window", Rect::from_center_size(pos2(area.center().x, top + 24.0), vec2(48.0, 48.0)), 48.0, sx.text_secondary);
            p.text(pos2(area.center().x, top + 58.0), Align2::CENTER_TOP, msg, tu::font(), sx.text_secondary);
        } else {
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(area).id_salt(id.with("details")));
            child.set_clip_rect(area.intersect(ui.clip_rect()));
            let details = self.details.clone();
            egui::ScrollArea::vertical().id_salt(id.with("details-scroll")).auto_shrink([false, false]).show(&mut child, |ui| {
                let w = area.width();
                for (i, d) in details.iter().enumerate() {
                    let lines = d.value.lines().count().max(1) as f32;
                    // A text box grows with its lines (padding 10,8, at least 40 high).
                    let box_h = if d.multiline { (8.0 + lines * 17.0 + 8.0).max(40.0) } else { 40.0 };
                    let (r, _) = ui.allocate_exact_size(vec2(w, 17.0 + 5.0 + box_h + 10.0), Sense::hover());
                    tu::row_label(ui.painter(), r.min.x, r.min.y + 8.5, d.name, &sx);
                    let b = Rect::from_min_size(pos2(r.min.x, r.min.y + 22.0), vec2(w, box_h));
                    tu::text_area(ui, &sx, b, id.with(("detail", i)), &d.value.replace("\r\n", "\n"), true, "");
                }
            });
        }
    }

    /// The target card (padding 16): icon and title, subtitle, and the Window / Control badge.
    fn target_card(&mut self, ui: &mut Ui, sx: &Sx, left: Rect, _id: Id) -> f32 {
        let p = ui.painter().clone();
        let x0 = left.min.x + 17.0;
        let w = left.width() - 34.0;
        let (title, sub, kind) = match &self.selected {
            Some(i) => (if i.title.trim().is_empty() { "Untitled window".to_string() } else { i.title.clone() }, subtitle(i), Some(if self.top_level { "Window" } else { "Control" })),
            None => ("No target selected".into(), "Pick a window or control to inspect its properties".into(), None),
        };
        let mut tjob = egui::text::LayoutJob::simple(title, crate::theme::semibold(15.0), sx.text, w - 24.0);
        tjob.wrap.max_rows = 3;
        let tg = p.layout_job(tjob);
        let sg = p.layout(sub, tu::font(), sx.text_secondary, w);
        let head_h = tg.size().y.max(16.0);
        let badge_h = if kind.is_some() { 5.0 + 3.0 + 17.0 + 3.0 + 2.0 } else { 0.0 };
        let h = 1.0 + 16.0 + head_h + 8.0 + sg.size().y + badge_h + 16.0 + 1.0;
        let card = Rect::from_min_size(left.min, vec2(left.width(), h));
        tu::panel(&p, card, sx);
        let y0 = card.min.y + 17.0;
        let icon = Rect::from_min_size(pos2(x0, y0 + head_h / 2.0 - 8.0), vec2(16.0, 16.0));
        match &self.icon {
            Some(t) => {
                p.image(t.id(), icon, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
            }
            None => crate::icons::modern(&p, "window", icon, 16.0, sx.text_secondary),
        }
        p.galley(pos2(x0 + 24.0, y0 + (head_h - tg.size().y) / 2.0), tg, sx.text);
        let mut y = y0 + head_h + 8.0;
        let sgh = sg.size().y;
        p.galley(pos2(x0, y), sg, sx.text_secondary);
        y += sgh + 5.0;
        if let Some(k) = kind {
            let tw = tu::text_w(&p, k, tu::font());
            let b = Rect::from_min_size(pos2(x0, y), vec2(7.0 + tw + 7.0 + 2.0, 3.0 + 17.0 + 3.0 + 2.0));
            p.rect_filled(b, CornerRadius::same(4), sx.control);
            p.rect_stroke(b, CornerRadius::same(4), Stroke::new(1.0, sx.border), StrokeKind::Inside);
            p.text(b.center(), Align2::CENTER_CENTER, k, tu::font(), sx.text);
        }
        h
    }

    /// Window settings (top-level windows only): Always on top and Opacity, applied at once.
    fn settings_card(&mut self, ui: &mut Ui, sx: &Sx, r: Rect, id: Id) {
        let p = ui.painter().clone();
        tu::panel(&p, r, sx);
        let x0 = r.min.x + 17.0;
        let x1 = r.max.x - 17.0;
        let mut y = r.min.y + 17.0;
        tu::heading(&p, x0, y + tu::HEADING_H / 2.0, "Window settings", sx);
        y += tu::HEADING_H + 12.0;
        let row = Rect::from_min_max(pos2(x0, y), pos2(x0 + 40.0, y + 32.0));
        let before = self.topmost;
        tu::toggle(ui, sx, row, id.with("topmost"), &mut self.topmost, true);
        p.text(pos2(x0 + 40.0 + 12.0, row.center().y), Align2::LEFT_CENTER, "Always on top", tu::font(), sx.text);
        if self.topmost != before {
            if let Some(h) = self.selected.as_ref().map(|i| i.hwnd) {
                inspect::set_topmost(h, self.topmost);
                self.refresh(h, Some(ui.ctx()));
            }
        }
        y += 32.0 + 12.0;
        tu::row_label(&p, x0, y + 10.0, "Opacity", sx);
        p.text(pos2(x1, y + 10.0), Align2::RIGHT_CENTER, format!("{:.0}%", self.opacity), tu::font(), sx.text);
        y += 20.0;
        let mut v = self.opacity;
        if tu::slider(ui, sx, Rect::from_min_max(pos2(x0, y), pos2(x1, y + 32.0)), id.with("opacity"), &mut v, 10.0, 100.0) {
            // TickFrequency 10 with snapping.
            let snapped = (v / 10.0).round() * 10.0;
            if snapped != self.opacity {
                self.opacity = snapped;
                if let Some(h) = self.selected.as_ref().map(|i| i.hwnd) {
                    inspect::set_opacity(h, (self.opacity.clamp(10.0, 100.0) / 100.0 * 255.0).round() as u8);
                }
            }
        }
    }
}

/// The picker's instruction panel (InspectWindowPickerOverlay.axaml), drawn by egui into a
/// bitmap at `scale` for the overlay layer.
pub fn picker_panel(painter: &mut crate::gfx::Painter, fonts: &crate::theme::Fonts, dark: bool, top_level: bool, scale: f32) -> Option<lx_core::Bitmap> {
    let sx = Sx::of(dark);
    let text = if top_level { "Click a window to inspect  |  Esc to cancel" } else { "Click a control to inspect  |  Esc to cancel" };
    let ctx = egui::Context::default();
    crate::theme::install(&ctx, fonts, dark);
    ctx.set_pixels_per_point(scale);
    let (w_pt, h_pt) = (900.0f32, 1.0 + 12.0 + 20.0 + 12.0 + 1.0);
    let mut panel_w = 0.0;
    let mut run = |w: f32| {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(w, h_pt))), ..Default::default() };
        ctx.run_ui(input, |ui| {
            let p = ui.painter();
            let tw = tu::text_w(p, text, tu::font());
            panel_w = 1.0 + 18.0 + 20.0 + 10.0 + tw + 18.0 + 1.0;
            let r = Rect::from_min_size(pos2(0.0, 0.0), vec2(panel_w, h_pt));
            tu::panel(p, r, &sx);
            crate::icons::modern(p, "crosshair", Rect::from_min_size(pos2(19.0, 13.0), vec2(20.0, 20.0)), 20.0, sx.text);
            p.text(pos2(19.0 + 20.0 + 10.0, r.center().y), Align2::LEFT_CENTER, text, tu::font(), sx.text);
        })
    };
    // Once to measure (and load the fonts and icon), once to draw.
    let mut first = run(w_pt);
    let mut out = run(w_pt);
    // The first frame's texture uploads (the font atlas) go with the second.
    first.textures_delta.append(std::mem::take(&mut out.textures_delta));
    out.textures_delta = std::mem::take(&mut first.textures_delta);
    let wpx = (panel_w * scale).ceil() as u32;
    let hpx = (h_pt * scale).ceil() as u32;
    let mut surface = painter.create_offscreen((w_pt * scale) as u32, hpx).ok()?;
    let prims = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
    painter.paint(&mut surface, [0.0, 0.0, 0.0, 0.0], out.pixels_per_point, &prims, &mut out.textures_delta).ok()?;
    let full = painter.read_offscreen(&surface).ok()?;
    // The panel, its corners (radius 4) cut round.
    let mut b = lx_core::Bitmap::filled(wpx, hpx, [0, 0, 0, 0]);
    let r = 4.0 * scale;
    for y in 0..hpx {
        for x in 0..wpx {
            let mut px = full.pixel(x, y);
            let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
            let dx = if cx < r { r - cx } else if cx > wpx as f32 - r { cx - (wpx as f32 - r) } else { 0.0 };
            let dy = if cy < r { r - cy } else if cy > hpx as f32 - r { cy - (hpx as f32 - r) } else { 0.0 };
            let inside = (r - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0.0, 1.0);
            px[3] = (inside * 255.0) as u8;
            b.set_pixel(x, y, px);
        }
    }
    Some(b)
}

#[cfg(test)]
impl InspectWin {
    /// A window inspecting a made-up window, for the screenshots.
    pub fn sample(top_level: bool) -> Self {
        let i = Inspected {
            hwnd: 0x0003_04A2,
            title: "Untitled - Notepad".into(),
            class: "Notepad".into(),
            process_name: "Notepad".into(),
            process_file: "Notepad.exe".into(),
            pid: 14_208,
            rect: lx_core::Rect::new(312, 180, 1280, 800),
            client: lx_core::Rect::new(320, 260, 1264, 712),
            style: 0x14CF_0000,
            ex_style: 0x0000_0100,
            opacity: 255,
            icon: None,
        };
        Self { details: details(&i), selected: Some(i), top_level, opacity: 100.0, ..Default::default() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn details_read_like_sharex() {
        let w = InspectWin::sample(true);
        let d = &w.details;
        assert_eq!(d[0].value, "0x000304A2");
        assert_eq!(d[6].value, "X: 312  Y: 180  |  Width: 1280  Height: 800");
        assert_eq!(d[8].value, "WS_TILEDWINDOW\r\nWS_CLIPSIBLINGS\r\nWS_VISIBLE");
        assert!(d[8].multiline && !d[7].multiline);
        assert_eq!(subtitle(w.selected.as_ref().unwrap()), "Notepad  |  Notepad");
        assert!(copy_text(d).starts_with("Window handle\r\n0x000304A2\r\n\r\nWindow title\r\nUntitled - Notepad"));
        assert_eq!(rect_text(lx_core::Rect::new(0, 0, 0, 0)), "");
        let l = Listed { hwnd: 1, title: "Inbox".into(), process_name: "outlook".into(), icon: None };
        assert_eq!(list_name(&l), "Inbox  \u{2014}  outlook");
    }
}
