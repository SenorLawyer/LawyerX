//! ShareX's classic ruler (ShareX.Tools/Tools/ClassicRuler/ClassicRulerWindow.axaml and
//! ShareX.Tools/Controls/ClassicRulerOverlayControl.cs): the ShareX 21 ruler over a frozen
//! screenshot of every monitor, drawn with ShareX 22's region capture look. Draw a rectangle (or
//! click a window), move and resize it, read its position, size, area, perimeter, diagonal and
//! angle; Ctrl+C copies the measurement. Spec: docs/port/utility-tools-spec.md section 9.

use crate::commands::Dialog;
use crate::mainwin::Request;
use crate::overlay::RegionOpts;
use crate::sx::Sx;
use crate::tools::{Out, Tool};
use egui::{pos2, vec2, Align2, Color32, CornerRadius, Event, Id, Key, Pos2, Rect as ERect, Sense, Shape, Stroke, StrokeKind, TextureHandle, Ui};
use lx_core::ruler::{self, Area};
use lx_core::{Bitmap, Point, Rect};
use std::sync::mpsc::Receiver;
use std::sync::Arc;

const HANDLE: f32 = 15.0;
const CARD_PAD: (f32, f32) = (7.0, 4.0);
const CARD_FONT: f32 = 12.0;
const CARD_GAP: f32 = 8.0;
const POINTER_OFFSET: f32 = 18.0;
const POINTER_SPACING: f32 = 10.0;
/// Keys are ignored this long after opening, so the hotkey's release is not taken.
const INPUT_DELAY: f64 = 0.5;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
enum Interaction {
    #[default]
    None,
    Pending,
    Creating,
    Moving,
    Resizing,
}

#[derive(Default)]
pub struct ClassicRulerWin {
    shot: Option<Arc<Bitmap>>,
    /// The screenshot's top left on the desktop.
    origin: Point,
    /// Monitors, relative to the screenshot.
    monitors: Vec<Rect>,
    /// Windows and controls (topmost first), relative to the screenshot.
    windows: Vec<Rect>,
    windows_rx: Option<Receiver<Vec<Rect>>>,
    opts: RegionOpts,
    area: Option<Area>,
    texture: Option<TextureHandle>,
    magnifier: Option<(Point, TextureHandle)>,
    selection: Option<Rect>,
    hover: Option<Rect>,
    interaction: Interaction,
    edges: u8,
    press: Point,
    last_creation: Point,
    start: Rect,
    pointer: Option<Point>,
    moving_in_creation: bool,
    ctrl_in_creation: bool,
    suppress_right: bool,
    opened_at: Option<f64>,
}

impl ClassicRulerWin {
    /// ClassicRulerWindow.CaptureScreen: the desktop as it is now, before the window shows.
    pub fn prepare(&mut self, monitors: &[lx_platform::MonitorInfo], opts: RegionOpts, own: Option<isize>) {
        let Some(desk) = monitors.iter().map(|m| m.rect).reduce(|a, b| a.union(&b)) else { return };
        let Some(shot) = lx_platform::os::gdi_compose(monitors, desk) else { return };
        self.set_screen(Arc::new(shot), Point::new(desk.x, desk.y), monitors.iter().map(|m| Rect::new(m.rect.x - desk.x, m.rect.y - desk.y, m.rect.w, m.rect.h)).collect(), opts);
        // SetPointer on open: the magnifier and card show before the mouse moves.
        if let Some(a) = self.area {
            let c = lx_platform::os::wins::cursor_pos();
            self.pointer = Some(Point::new((c.x - desk.x).clamp(0, a.w - 1), (c.y - desk.y).clamp(0, a.h - 1)));
            self.update_hover();
        }
        // LoadWindowRectanglesAsync: windows (and controls) to outline, found on a worker.
        if self.opts.detect_windows {
            let (tx, rx) = std::sync::mpsc::channel();
            let (children, origin) = (self.opts.detect_controls, self.origin);
            let ignore: Vec<isize> = own.into_iter().collect();
            let _ = std::thread::Builder::new().name("lx-ruler-windows".into()).spawn(move || {
                let rects = lx_platform::os::wins::snap_rects(children, &ignore, std::time::Duration::from_secs(5));
                let _ = tx.send(rects.into_iter().map(|s| Rect::new(s.rect.x - origin.x, s.rect.y - origin.y, s.rect.w, s.rect.h)).filter(|r| r.w > 0 && r.h > 0).collect());
            });
            self.windows_rx = Some(rx);
        }
    }

    pub fn set_screen(&mut self, shot: Arc<Bitmap>, origin: Point, monitors: Vec<Rect>, opts: RegionOpts) {
        self.area = Some(Area { w: shot.width().max(1) as i32, h: shot.height().max(1) as i32 });
        self.shot = Some(shot);
        self.origin = origin;
        self.monitors = monitors;
        self.opts = opts;
        self.texture = None;
    }

    fn update_hover(&mut self) {
        self.hover = None;
        if self.selection.is_some() || !matches!(self.interaction, Interaction::None | Interaction::Pending) {
            return;
        }
        let (Some(p), Some(a)) = (self.pointer, self.area) else { return };
        if let Some(w) = self.windows.iter().find(|w| w.contains(p)) {
            self.hover = w.intersect(&Rect::new(0, 0, a.w, a.h)).filter(|r| r.w > 0 && r.h > 0);
        }
    }

    /// GetMeasurementText: the rectangle's, else the pointer's.
    pub fn measurement(&self) -> String {
        match self.selection.or(self.hover) {
            Some(r) => ruler::selection_text(r, self.origin),
            None => self.pointer.map(|p| self.pointer_text(p)).unwrap_or_default(),
        }
    }

    fn pixel(&self, p: Point) -> Option<[u8; 4]> {
        let s = self.shot.as_ref()?;
        (p.x >= 0 && p.y >= 0 && (p.x as u32) < s.width() && (p.y as u32) < s.height()).then(|| s.pixel(p.x as u32, p.y as u32))
    }

    fn pointer_text(&self, p: Point) -> String {
        match (&self.opts.custom_info, self.pixel(p)) {
            (Some(f), Some(c)) if !f.is_empty() => crate::overlay::pixel_info(f, c, self.origin.x + p.x, self.origin.y + p.y),
            (Some(_), Some(c)) => ruler::pointer_color_text([c[2], c[1], c[0]], p, self.origin),
            _ => ruler::pointer_text(p, self.origin),
        }
    }

    pub fn show(&mut self, ui: &mut Ui, dark: bool, out: &mut Out) {
        let sx = Sx::of(dark);
        let Some(area) = self.area else {
            out.push(Request::CloseDialog(Dialog::Utility(Tool::ClassicRuler)));
            return;
        };
        if let Some(rx) = &self.windows_rx {
            if let Ok(w) = rx.try_recv() {
                self.windows = w;
                self.windows_rx = None;
                self.update_hover();
            } else {
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
            }
        }
        let now = ui.input(|i| i.time);
        let opened = *self.opened_at.get_or_insert(now);
        let ppp = ui.ctx().pixels_per_point();
        let full = ui.max_rect();
        let id = Id::NULL.with("classic-ruler");
        // Pixels of the screenshot to points of this window, and back.
        let pt = |x: f32, y: f32| pos2(full.min.x + x / ppp, full.min.y + y / ppp);
        let px = |p: Pos2| Point::new(((p.x - full.min.x) * ppp).round() as i32, ((p.y - full.min.y) * ppp).round() as i32);

        // Input first (the whole window takes it).
        let resp = ui.interact(full, id.with("surface"), Sense::click_and_drag());
        let (mods, events) = ui.input(|i| (i.modifiers, i.events.clone()));
        for e in &events {
            match e {
                Event::PointerMoved(p) => self.pointer_moved(area, area.clamp_point(px(*p)), mods),
                Event::PointerButton { pos, button, pressed, modifiers } => {
                    let p = area.clamp_point(px(*pos));
                    self.pointer = Some(p);
                    match (button, pressed) {
                        (egui::PointerButton::Primary, true) => self.press(area, p, modifiers.ctrl, ppp),
                        (egui::PointerButton::Primary, false) => self.release(),
                        (egui::PointerButton::Secondary, true) => {
                            // A right press while drawing cancels the new rectangle.
                            if matches!(self.interaction, Interaction::Pending | Interaction::Creating) {
                                self.selection = None;
                                self.interaction = Interaction::None;
                                self.suppress_right = true;
                            }
                        }
                        (egui::PointerButton::Secondary, false) => {
                            if std::mem::take(&mut self.suppress_right) {
                            } else if self.selection.is_some_and(|s| s.contains(p)) {
                                self.selection = None;
                                self.update_hover();
                            } else {
                                out.push(Request::CloseDialog(Dialog::Utility(Tool::ClassicRuler)));
                            }
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        if now - opened >= INPUT_DELAY {
            for e in &events {
                match e {
                    // Ctrl+C arrives as a copy event.
                    Event::Copy => {
                        let t = self.measurement();
                        if !t.is_empty() {
                            out.push(Request::CopyText(t));
                        }
                    }
                    Event::Key { key, pressed: true, modifiers, .. } => self.key(area, *key, *modifiers),
                    // Escape closes on its release, as region capture.
                    Event::Key { key: Key::Escape, pressed: false, modifiers, .. } if modifiers.is_none() => out.push(Request::CloseDialog(Dialog::Utility(Tool::ClassicRuler))),
                    _ => {}
                }
            }
        } else {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
        }
        let cursor = match self.interaction {
            Interaction::Moving | Interaction::Resizing => egui::CursorIcon::Grabbing,
            _ if self.selection.zip(self.pointer).is_some_and(|(s, p)| ruler::handle_at(s, p, (HANDLE * ppp) as f64).is_some()) && !matches!(self.interaction, Interaction::Creating | Interaction::Pending) => egui::CursorIcon::Grab,
            _ => egui::CursorIcon::Crosshair,
        };
        resp.on_hover_cursor(cursor);

        // Drawing.
        let p = ui.painter().clone();
        let shot = self.shot.clone();
        if self.texture.is_none() {
            if let Some(s) = &shot {
                let img = crate::toolui::texture_image(s);
                self.texture = Some(crate::gfx::load_texture(ui.ctx(), "classic-ruler-screen", img, egui::TextureOptions::NEAREST));
            }
        }
        if let Some(t) = &self.texture {
            p.image(t.id(), ERect::from_min_max(pt(0.0, 0.0), pt(area.w as f32, area.h as f32)), ERect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        }
        let accent = sx.accent;
        let halo = halo_of(accent);
        let selection = self.selection.filter(|r| r.w > 0 && r.h > 0);
        let active = selection.or(self.hover);
        let one = 1.0 / ppp;
        // Dim, clear over the rectangle (or the hovered window unless only the selection clears).
        let dim = (self.opts.dim_strength.clamp(0.0, 100.0) / 100.0 * 255.0).round() as u8;
        if dim > 0 {
            let c = Color32::from_black_alpha(dim);
            let clear = selection.or(if self.opts.dim_all_except_selection { None } else { self.hover });
            match clear {
                None => {
                    p.rect_filled(ERect::from_min_max(pt(0.0, 0.0), pt(area.w as f32, area.h as f32)), 0.0, c);
                }
                Some(s) => {
                    let (l, t, r, b) = (s.x as f32, s.y as f32, (s.x + s.w) as f32, (s.y + s.h) as f32);
                    let (w, h) = (area.w as f32, area.h as f32);
                    for (x0, y0, x1, y1) in [(0.0, 0.0, w, t), (0.0, b, w, h), (0.0, t, l, b), (r, t, w, b)] {
                        if x1 > x0 && y1 > y0 {
                            p.rect_filled(ERect::from_min_max(pt(x0, y0), pt(x1, y1)), 0.0, c);
                        }
                    }
                }
            }
        }
        if let Some(r) = active {
            // The ant outline through the outer pixels: accent, then the halo's 5 px dashes.
            let (l, t) = (r.x as f32 + 0.5, r.y as f32 + 0.5);
            let (rr, b) = ((r.x + r.w) as f32 - 0.5, (r.y + r.h) as f32 - 0.5);
            let corners = [pt(l, t), pt(rr, t), pt(rr, b), pt(l, b), pt(l, t)];
            p.add(Shape::line(corners.to_vec(), Stroke::new(one, accent)));
            let dash = halo.gamma_multiply(230.0 / 255.0);
            for w in corners.windows(2) {
                p.extend(Shape::dashed_line(&[w[0], w[1]], Stroke::new(one, dash), 5.0 * one, 5.0 * one));
            }
            if selection.is_some() {
                for (size, step) in [(5, 10), (15, 100)] {
                    ticks(&p, &pt, r, size, step, accent);
                }
                if self.opts.center_crosshair {
                    let (cx, cy) = (r.x + r.w / 2, r.y + r.h / 2);
                    cross(&p, &pt, cx - 1, cy - 1, halo);
                    cross(&p, &pt, cx, cy, accent);
                }
                if !matches!(self.interaction, Interaction::Creating | Interaction::Pending) {
                    for e in ruler::HANDLES {
                        let (x, y) = ruler::handle_center(r, e);
                        let c = pt(x as f32, y as f32);
                        // A white dot with a soft shadow (blur 8).
                        for i in (1..=4).rev() {
                            p.circle_filled(c, HANDLE / 2.0 + i as f32 * 1.5, Color32::from_black_alpha(100 / (i * 2) as u8));
                        }
                        p.circle_filled(c, HANDLE / 2.0, Color32::WHITE);
                    }
                }
            }
            if self.opts.show_info {
                self.selection_card(&p, &sx, &pt, ppp, r);
            }
        }
        if let Some(ptr) = self.pointer {
            if self.opts.screen_crosshair {
                let (x, y) = (ptr.x as f32 + 0.5, ptr.y as f32 + 0.5);
                let gap = 5.0;
                for (a, b) in [((0.0, y), (x - gap, y)), ((x + gap, y), (area.w as f32, y)), ((x, 0.0), (x, y - gap)), ((x, y + gap), (x, area.h as f32))] {
                    if b.0 > a.0 || b.1 > a.1 {
                        p.line_segment([pt(a.0, a.1), pt(b.0, b.1)], Stroke::new(one, accent));
                        p.extend(Shape::dashed_line(&[pt(a.0, a.1), pt(b.0, b.1)], Stroke::new(one, halo.gamma_multiply(230.0 / 255.0)), 5.0 * one, 5.0 * one));
                    }
                }
            }
            if self.opts.show_magnifier || self.opts.show_info {
                self.pointer_panel(ui, &p, &sx, &pt, ppp, ptr, accent);
            }
        }
    }

    fn pointer_moved(&mut self, area: Area, p: Point, mods: egui::Modifiers) {
        if self.pointer == Some(p) && self.interaction == Interaction::None {
            return;
        }
        self.pointer = Some(p);
        match self.interaction {
            Interaction::Pending => {
                if (p.x - self.press.x).abs() >= ruler::DRAG_THRESHOLD || (p.y - self.press.y).abs() >= ruler::DRAG_THRESHOLD {
                    self.interaction = Interaction::Creating;
                    self.hover = None;
                    self.creating(area, p, mods);
                }
            }
            Interaction::Creating => self.creating(area, p, mods),
            Interaction::Moving => self.selection = Some(area.moved(self.start, p.x - self.press.x, p.y - self.press.y)),
            Interaction::Resizing => self.selection = Some(area.resized(self.start, self.edges, p)),
            Interaction::None => self.update_hover(),
        }
    }

    /// UpdateSelectionDuringCreation: Shift keeps it square; Ctrl moves it instead.
    fn creating(&mut self, area: Area, p: Point, mods: egui::Modifiers) {
        if !mods.ctrl {
            self.moving_in_creation = false;
        } else if let Some(sel) = self.selection.filter(|_| self.moving_in_creation || !self.ctrl_in_creation) {
            let moved = area.moved(sel, p.x - self.last_creation.x, p.y - self.last_creation.y);
            self.press = area.clamp_point(Point::new(self.press.x + moved.x - sel.x, self.press.y + moved.y - sel.y));
            self.selection = Some(moved);
            self.moving_in_creation = true;
            self.ctrl_in_creation = true;
            self.last_creation = p;
            return;
        }
        self.selection = Some(area.rect_between(self.press, p, mods.shift));
        self.last_creation = p;
        self.ctrl_in_creation = mods.ctrl;
    }

    fn press(&mut self, _area: Area, p: Point, ctrl: bool, ppp: f32) {
        let handle = self.selection.filter(|_| !matches!(self.interaction, Interaction::Creating | Interaction::Pending)).and_then(|s| ruler::handle_at(s, p, (HANDLE * ppp) as f64));
        match (self.selection, handle) {
            (Some(s), Some(e)) => {
                self.interaction = Interaction::Resizing;
                self.edges = e;
                self.start = s;
            }
            (Some(s), None) if s.contains(p) => {
                self.interaction = Interaction::Moving;
                self.press = p;
                self.start = s;
            }
            _ => {
                // A click picks the hovered window, a drag draws a new rectangle.
                self.interaction = Interaction::Pending;
                self.selection = None;
                self.press = p;
                self.last_creation = p;
                self.moving_in_creation = false;
                self.ctrl_in_creation = ctrl;
            }
        }
    }

    fn release(&mut self) {
        if self.interaction == Interaction::None {
            return;
        }
        if self.interaction == Interaction::Pending {
            self.selection = self.hover;
        }
        self.interaction = Interaction::None;
        self.moving_in_creation = false;
        self.update_hover();
    }

    /// HandleKeyDown: arrows move the pointer without a rectangle, else the rectangle (Ctrl
    /// resizes from the bottom right, Alt from the top left, Shift goes 10 at a time); Delete
    /// removes it.
    fn key(&mut self, area: Area, key: Key, mods: egui::Modifiers) {
        let speed = if mods.shift { 10 } else { 1 };
        let (dx, dy) = match key {
            Key::ArrowLeft => (-speed, 0),
            Key::ArrowRight => (speed, 0),
            Key::ArrowUp => (0, -speed),
            Key::ArrowDown => (0, speed),
            Key::Delete if self.interaction == Interaction::None && self.selection.is_some() => {
                self.selection = None;
                self.update_hover();
                return;
            }
            _ => return,
        };
        match self.selection.filter(|_| self.interaction == Interaction::None) {
            None => {
                let c = lx_platform::os::wins::cursor_pos();
                lx_platform::os::wins::set_cursor_pos(lx_core::Point::new(c.x + dx, c.y + dy));
            }
            Some(s) if mods.ctrl => self.selection = Some(area.clamped(Rect::new(s.x, s.y, (s.w + dx).max(1), (s.h + dy).max(1)))),
            Some(s) if mods.alt => {
                let l = (s.x + dx).min(s.x + s.w - 1);
                let t = (s.y + dy).min(s.y + s.h - 1);
                self.selection = Some(area.clamped(Rect::from_ltrb(l, t, s.x + s.w, s.y + s.h)));
            }
            Some(s) => self.selection = Some(area.moved(s, dx, dy)),
        }
    }

    fn monitor_of(&self, p: Point) -> Rect {
        let a = self.area.unwrap_or(Area { w: 1, h: 1 });
        self.monitors.iter().copied().find(|m| m.contains(p)).unwrap_or(Rect::new(0, 0, a.w, a.h))
    }

    /// The size card: below the rectangle, or above it when there is no room.
    fn selection_card(&self, p: &egui::Painter, sx: &Sx, pt: &impl Fn(f32, f32) -> Pos2, ppp: f32, r: Rect) {
        let g = p.layout_no_wrap(ruler::selection_text(r, self.origin).replace("\r\n", "\n"), crate::theme::semibold(CARD_FONT), sx.text);
        let (cw, ch) = card_size(g.size(), ppp);
        let mut mon = self.monitor_of(Point::new(r.x, r.y.max(r.y + r.h - 1)));
        let mut y = (r.y + r.h) as f32 + CARD_GAP * ppp;
        if y + ch > (mon.y + mon.h) as f32 {
            mon = self.monitor_of(Point::new(r.x, r.y));
            y = r.y as f32 - ch;
        }
        let x = (r.x as f32).clamp(mon.x as f32, (mon.x + mon.w) as f32 - cw).max(mon.x as f32);
        let y = y.clamp(mon.y as f32, ((mon.y + mon.h) as f32 - ch).max(mon.y as f32));
        card(p, sx, pt, ppp, g, x.round(), y.round());
    }

    /// The magnifier with the pointer card under it, beside the pointer.
    #[allow(clippy::too_many_arguments)]
    fn pointer_panel(&mut self, ui: &Ui, p: &egui::Painter, sx: &Sx, pt: &impl Fn(f32, f32) -> Pos2, ppp: f32, ptr: Point, accent: Color32) {
        let count = ruler::magnifier_count(self.opts.magnifier_count);
        let cell = (((self.opts.magnifier_size.clamp(50, 500) as f32 * ppp).round() as i32) / count).max(1);
        let size = cell * count;
        let ring = ppp.round().max(1.0) as i32;
        let outer = if self.opts.show_magnifier { (size + 2 * ring) as f32 } else { 0.0 };
        let info = self.opts.show_info.then(|| p.layout_no_wrap(self.pointer_text(ptr).replace("\r\n", "\n"), crate::theme::semibold(CARD_FONT), sx.text));
        let (iw, ih) = info.as_ref().map_or((0.0, 0.0), |g| card_size(g.size(), ppp));
        let gap = if outer > 0.0 && info.is_some() { POINTER_SPACING * ppp } else { 0.0 };
        let (w, h) = (outer.max(iw), outer + gap + ih);
        let mon = self.monitor_of(ptr);
        let off = POINTER_OFFSET * ppp;
        let mut x = ptr.x as f32 + off;
        let mut y = ptr.y as f32 + off;
        if x + w > (mon.x + mon.w) as f32 {
            x = ptr.x as f32 - w - off;
        }
        if y + h > (mon.y + mon.h) as f32 {
            y = ptr.y as f32 - h - off;
        }
        let x = x.clamp(mon.x as f32, ((mon.x + mon.w) as f32 - w).max(mon.x as f32)).round();
        let y = y.clamp(mon.y as f32, ((mon.y + mon.h) as f32 - h).max(mon.y as f32)).round();
        if outer > 0.0 {
            let key = Point::new(ptr.x * 4096 + size, ptr.y * 4096 + if self.opts.square_magnifier { 1 } else { 0 });
            if self.magnifier.as_ref().map(|m| m.0) != Some(key) {
                if let Some(img) = self.magnifier_image(ptr, count, cell, ring, accent) {
                    self.magnifier = Some((key, crate::gfx::load_texture(ui.ctx(), "classic-ruler-magnifier", img, egui::TextureOptions::NEAREST)));
                }
            }
            if let Some((_, t)) = &self.magnifier {
                let mx = x + ((w - outer) / 2.0).round();
                p.image(t.id(), ERect::from_min_max(pt(mx, y), pt(mx + outer, y + outer)), ERect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
            }
        }
        if let Some(g) = info {
            card(p, sx, pt, ppp, g, (x + (w - iw) / 2.0).round(), (y + outer + gap).round());
        }
    }

    /// DrawMagnifier, pixel for pixel: a white ring, the magnified pixels with the accent bands
    /// through the centre row and column, the grid, the centre pixel outlined black and white,
    /// and a black inner ring; round unless square.
    fn magnifier_image(&self, ptr: Point, count: i32, cell: i32, ring: i32, accent: Color32) -> Option<egui::ColorImage> {
        let size = count * cell;
        let outer = size + 2 * ring;
        let mut img = egui::ColorImage::new([outer as usize, outer as usize], vec![Color32::TRANSPARENT; (outer * outer) as usize]);
        let radius = count / 2;
        let center = radius * cell;
        let far = center + cell;
        let square = self.opts.square_magnifier;
        let inner = ring.max(1);
        let blend = |base: Color32, top: Color32, a: f32| -> Color32 {
            let m = |b: u8, t: u8| (b as f32 + (t as f32 - b as f32) * a).round() as u8;
            Color32::from_rgb(m(base.r(), top.r()), m(base.g(), top.g()), m(base.b(), top.b()))
        };
        for oy in 0..outer {
            for ox in 0..outer {
                // Coverage of the outer shape (anti-aliased edge for the round one).
                let (fx, fy) = (ox as f32 + 0.5 - outer as f32 / 2.0, oy as f32 + 0.5 - outer as f32 / 2.0);
                let d = (fx * fx + fy * fy).sqrt();
                let cover = if square { 1.0 } else { (outer as f32 / 2.0 - d + 0.5).clamp(0.0, 1.0) };
                if cover <= 0.0 {
                    continue;
                }
                let (bx, by) = (ox - ring, oy - ring);
                let inside = bx >= 0 && by >= 0 && bx < size && by < size && (square || d <= size as f32 / 2.0);
                let mut c = Color32::WHITE;
                if inside {
                    let (sx, sy) = (ptr.x - radius + bx / cell, ptr.y - radius + by / cell);
                    c = match self.pixel(Point::new(sx, sy)) {
                        Some(px) => Color32::from_rgb(px[2], px[1], px[0]),
                        None => Color32::BLACK,
                    };
                    // The accent bands (75 / 255) along the centre row and column.
                    let in_row = by >= center && by < center + cell - 1;
                    let in_col = bx >= center && bx < center + cell - 1;
                    if (in_row && (bx < center || bx >= far)) || (in_col && (by < center || by >= far)) {
                        c = blend(c, accent, 75.0 / 255.0);
                    }
                    // The grid: the pixel before each cell.
                    if (bx + 1) % cell == 0 && bx + 1 < size || (by + 1) % cell == 0 && by + 1 < size {
                        c = blend(c, Color32::BLACK, 75.0 / 255.0);
                    }
                    // The centre cell's outlines, black then white inside it.
                    let (cx0, cy0, cx1, cy1) = (center - 1, center - 1, center + cell - 1, center + cell - 1);
                    let on = |x0: i32, y0: i32, x1: i32, y1: i32| (bx >= x0 && bx <= x1 && by >= y0 && by <= y1) && (bx == x0 || bx == x1 || by == y0 || by == y1);
                    if on(cx0, cy0, cx1, cy1) {
                        c = Color32::BLACK;
                    } else if on(cx0 + 1, cy0 + 1, cx1 - 1, cy1 - 1) {
                        c = Color32::WHITE;
                    }
                    // The black inner ring.
                    let edge = if square { bx < inner || by < inner || bx >= size - inner || by >= size - inner } else { d > size as f32 / 2.0 - inner as f32 };
                    if edge {
                        c = Color32::BLACK;
                    }
                }
                img.pixels_mut()[(oy * outer + ox) as usize] = if cover < 1.0 { Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (cover * 255.0) as u8) } else { c };
            }
        }
        Some(img)
    }
}

/// AccentPalette.GetHaloColor: black or white, whichever contrasts more with the accent.
fn halo_of(accent: Color32) -> Color32 {
    let lin = |c: u8| {
        let c = c as f64 / 255.0;
        if c <= 0.03928 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    let l = 0.2126 * lin(accent.r()) + 0.7152 * lin(accent.g()) + 0.0722 * lin(accent.b());
    if (l + 0.05) / 0.05 >= 1.05 / (l + 0.05) { Color32::BLACK } else { Color32::WHITE }
}

/// DrawTicks: 1 px marks of `size` along every edge, every `step` px.
fn ticks(p: &egui::Painter, pt: &impl Fn(f32, f32) -> Pos2, r: Rect, size: i32, step: i32, c: Color32) {
    if r.w < size || r.h < size {
        return;
    }
    let fill = |x: i32, y: i32, w: i32, h: i32| p.rect_filled(ERect::from_min_max(pt(x as f32, y as f32), pt((x + w) as f32, (y + h) as f32)), 0.0, c);
    let mut i = 1;
    while i * step < r.w {
        let x = r.x + i * step;
        fill(x, r.y, 1, size);
        fill(x, r.y + r.h - size, 1, size);
        i += 1;
    }
    let mut i = 1;
    while i * step < r.h {
        let y = r.y + i * step;
        fill(r.x, y, size, 1);
        fill(r.x + r.w - size, y, size, 1);
        i += 1;
    }
}

/// DrawPixelCross: 21 px lines through a pixel.
fn cross(p: &egui::Painter, pt: &impl Fn(f32, f32) -> Pos2, cx: i32, cy: i32, c: Color32) {
    p.rect_filled(ERect::from_min_max(pt((cx - 10) as f32, cy as f32), pt((cx + 11) as f32, (cy + 1) as f32)), 0.0, c);
    p.rect_filled(ERect::from_min_max(pt(cx as f32, (cy - 10) as f32), pt((cx + 1) as f32, (cy + 11) as f32)), 0.0, c);
}

/// A card's size in pixels: the text, 7 x 4 padding and a 1 px border (in points).
fn card_size(text: egui::Vec2, ppp: f32) -> (f32, f32) {
    ((text.x * ppp + 2.0 * (CARD_PAD.0 + 1.0) * ppp).ceil(), (text.y * ppp + 2.0 * (CARD_PAD.1 + 1.0) * ppp).ceil())
}

/// DrawCard: the main background, a 1 px border, radius 5, the text inside.
fn card(p: &egui::Painter, sx: &Sx, pt: &impl Fn(f32, f32) -> Pos2, ppp: f32, g: std::sync::Arc<egui::Galley>, x: f32, y: f32) {
    let (w, h) = card_size(g.size(), ppp);
    let r = ERect::from_min_max(pt(x, y), pt(x + w, y + h));
    p.rect_filled(r, CornerRadius::same(5), sx.bg_main);
    p.rect_stroke(r, CornerRadius::same(5), Stroke::new(1.0, sx.border), StrokeKind::Inside);
    p.galley(r.min + vec2(CARD_PAD.0 + 1.0, CARD_PAD.1 + 1.0), g, sx.text);
    let _ = Align2::LEFT_TOP;
}

#[cfg(test)]
impl ClassicRulerWin {
    /// A ruler over a made-up screen with a rectangle drawn, for the screenshots and tests.
    pub fn sample(shot: Bitmap, selection: Option<Rect>, pointer: Point) -> Self {
        let (w, h) = (shot.width() as i32, shot.height() as i32);
        let mut s = Self::default();
        s.set_screen(Arc::new(shot), Point::new(0, 0), vec![Rect::new(0, 0, w, h)], RegionOpts::default());
        s.selection = selection;
        s.pointer = Some(pointer);
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drawing_moving_and_cancelling() {
        let mut r = ClassicRulerWin::sample(Bitmap::filled(400, 300, [10, 20, 30, 255]), None, Point::new(0, 0));
        let a = r.area.unwrap();
        let m = egui::Modifiers::NONE;
        r.press(a, Point::new(10, 10), false, 1.0);
        r.pointer_moved(a, Point::new(12, 12), m);
        assert_eq!(r.interaction, Interaction::Pending, "under the drag threshold");
        r.pointer_moved(a, Point::new(60, 40), m);
        assert_eq!(r.selection, Some(Rect::new(10, 10, 51, 31)));
        r.release();
        // Drag the middle: it moves.
        r.press(a, Point::new(30, 20), false, 1.0);
        r.pointer_moved(a, Point::new(40, 25), m);
        r.release();
        assert_eq!(r.selection, Some(Rect::new(20, 15, 51, 31)));
        // Arrows move it, Ctrl+arrow resizes, Delete removes it.
        r.key(a, Key::ArrowRight, egui::Modifiers::NONE);
        r.key(a, Key::ArrowDown, egui::Modifiers::CTRL);
        assert_eq!(r.selection, Some(Rect::new(21, 15, 51, 32)));
        assert!(r.measurement().starts_with("X: 21 | Y: 15 | Right: 71 | Bottom: 46"));
        r.key(a, Key::Delete, egui::Modifiers::NONE);
        assert_eq!(r.selection, None);
        // A click on a detected window takes it.
        r.windows = vec![Rect::new(100, 100, 50, 50)];
        r.pointer_moved(a, Point::new(120, 120), m);
        r.press(a, Point::new(120, 120), false, 1.0);
        r.release();
        assert_eq!(r.selection, Some(Rect::new(100, 100, 50, 50)));
    }

    #[test]
    fn the_magnifier_is_an_odd_grid_with_rings() {
        let r = ClassicRulerWin::sample(Bitmap::filled(100, 100, [0, 0, 255, 255]), None, Point::new(50, 50));
        let img = r.magnifier_image(Point::new(50, 50), 15, 10, 1, Color32::from_rgb(9, 170, 255)).unwrap();
        assert_eq!(img.resolution(), [152, 152]);
        // Round: the corner is clear; just inside the middle of the top edge is the white ring.
        assert_eq!(img.pixels()[0], Color32::TRANSPARENT);
        let top = img.pixels()[76];
        assert!(top.a() > 250 && top.r() > 250, "{top:?}");
        assert_eq!(img.pixels()[152 + 76], Color32::BLACK, "then the black inner ring");
    }
}
