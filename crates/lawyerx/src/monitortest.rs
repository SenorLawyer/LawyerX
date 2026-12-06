//! ShareX's Monitor test (ShareX.Tools/Tools/MonitorTest/MonitorTestWindow.axaml): a borderless,
//! topmost window over the monitor under the pointer, filled with a test pattern (grey, a colour,
//! a gradient, lines or a checkerboard, moving bars), and a panel to choose and adjust it. A left
//! click hides or shows the panel, a right click or Escape closes. Spec:
//! docs/port/utility-tools-spec.md section 5.

use crate::commands::Dialog;
use crate::mainwin::Request;
use crate::sx::Sx;
use crate::tools::{Out, Tool};
use crate::toolui::{self as tu, CONTROL_H};
use egui::{pos2, vec2, Align2, Color32, CornerRadius, Id, Key, Rect, Sense, Stroke, StrokeKind, TextureHandle, Ui};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Grayscale,
    Rgb,
    Gradient,
    Pattern,
    Motion,
}

const MODES: [(Mode, &str, &str); 5] = [(Mode::Grayscale, "contrast", "Grayscale"), (Mode::Rgb, "palette", "RGB"), (Mode::Gradient, "blend", "Gradient"), (Mode::Pattern, "grid", "Pattern"), (Mode::Motion, "move-horizontal", "Motion")];
/// MonitorGradientDirection, MonitorPattern, MonitorMotionDirection with their display names.
const DIRECTIONS: [&str; 4] = ["Horizontal", "Vertical", "Forward diagonal", "Backward diagonal"];
const PATTERNS: [&str; 3] = ["Horizontal lines", "Vertical lines", "Checkerboard"];
const MOTIONS: [&str; 2] = ["Vertical bars", "Horizontal bars"];

/// The gradient's start and end, relative to the area (MonitorTestPatternControl.CreateGradientBrush).
pub fn gradient_ends(direction: usize) -> ((f32, f32), (f32, f32)) {
    match direction {
        0 => ((0.0, 0.5), (1.0, 0.5)),
        2 => ((0.0, 0.0), (1.0, 1.0)),
        3 => ((1.0, 0.0), (0.0, 1.0)),
        _ => ((0.5, 0.0), (0.5, 1.0)),
    }
}

/// Where along the gradient a point is (0 at the start, 1 at the end).
pub fn gradient_t(r: Rect, direction: usize, p: egui::Pos2) -> f32 {
    let ((sx, sy), (ex, ey)) = gradient_ends(direction);
    let s = pos2(r.min.x + sx * r.width(), r.min.y + sy * r.height());
    let e = pos2(r.min.x + ex * r.width(), r.min.y + ey * r.height());
    let d = e - s;
    let len = d.length_sq();
    if len == 0.0 {
        return 0.0;
    }
    ((p - s).dot(d) / len).clamp(0.0, 1.0)
}

/// Whether a point (in points from the area's corner) is black in the pattern
/// (MonitorTestPatternControl.DrawPattern: a white area tiled with `size` black cells).
pub fn pattern_black(pattern: usize, size: f64, x: f64, y: f64) -> bool {
    let size = size.round().max(1.0);
    let period = size * 2.0;
    let (mx, my) = (x.rem_euclid(period), y.rem_euclid(period));
    match pattern {
        0 => my < size,
        1 => mx < size,
        _ => (mx < size && my < size) || (mx >= size && my >= size),
    }
}

/// The bars' first edge for an offset (DrawMotion: 50 px bars, 100 px apart).
pub fn motion_start(offset: f64) -> f64 {
    offset % 100.0 - 50.0
}

pub struct MonitorTestWin {
    mode: Mode,
    controls: bool,
    gray: f64,
    rgb: [f64; 3],
    start: [u8; 3],
    end: [u8; 3],
    direction: usize,
    pattern: usize,
    pattern_size: f64,
    motion: usize,
    speed: f64,
    offset: f64,
    last_time: Option<f64>,
    texture: Option<((usize, u32, u32, u32), TextureHandle)>,
    menus: tu::Menus,
    /// The open colour flyout: which colour (0 RGB, 1 start, 2 end), its button and hex text.
    flyout: Option<(u32, Rect, tu::ColorEdit)>,
    /// A press closed a popup: its release is not a click on the surface.
    swallow: bool,
}

impl Default for MonitorTestWin {
    fn default() -> Self {
        Self {
            mode: Mode::Grayscale,
            controls: true,
            gray: 255.0,
            rgb: [255.0, 0.0, 0.0],
            start: [255, 255, 255],
            end: [0, 0, 0],
            direction: 1,
            pattern: 0,
            pattern_size: 5.0,
            motion: 0,
            speed: 500.0,
            offset: 0.0,
            last_time: None,
            texture: None,
            menus: Default::default(),
            flyout: None,
            swallow: false,
        }
    }
}

fn byte(v: f64) -> u8 {
    v.clamp(0.0, 255.0).round() as u8
}

impl MonitorTestWin {
    fn select(&mut self, m: Mode) {
        if m != self.mode {
            self.mode = m;
            // The motion restarts from zero each time it is chosen.
            self.offset = 0.0;
            self.last_time = None;
        }
    }

    fn rgb(&self) -> [u8; 3] {
        [byte(self.rgb[0]), byte(self.rgb[1]), byte(self.rgb[2])]
    }

    fn draw_surface(&mut self, ui: &Ui, r: Rect) {
        let p = ui.painter();
        match self.mode {
            Mode::Grayscale => {
                let g = byte(self.gray);
                p.rect_filled(r, 0.0, Color32::from_rgb(g, g, g));
            }
            Mode::Rgb => {
                let c = self.rgb();
                p.rect_filled(r, 0.0, Color32::from_rgb(c[0], c[1], c[2]));
            }
            Mode::Gradient => {
                let mut mesh = egui::Mesh::default();
                for pt in [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()] {
                    let t = gradient_t(r, self.direction, pt);
                    let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
                    mesh.colored_vertex(pt, Color32::from_rgb(mix(self.start[0], self.end[0]), mix(self.start[1], self.end[1]), mix(self.start[2], self.end[2])));
                }
                mesh.add_triangle(0, 1, 2);
                mesh.add_triangle(0, 2, 3);
                p.add(egui::Shape::mesh(mesh));
            }
            Mode::Pattern => {
                // A texture at the screen's own pixels, so one-pixel lines stay sharp.
                let ppp = ui.ctx().pixels_per_point();
                let (w, h) = ((r.width() * ppp).round() as u32, (r.height() * ppp).round() as u32);
                let key = (self.pattern, self.pattern_size.round() as u32, w, h);
                if self.texture.as_ref().map(|(k, _)| *k) != Some(key) && w > 0 && h > 0 {
                    let (pattern, size) = (self.pattern, self.pattern_size);
                    // Black where the first half of the period is, along each axis.
                    let half = |i: u32| pattern_black(1, size, (i as f64 + 0.5) / ppp as f64, 0.0);
                    let cols: Vec<bool> = (0..w).map(half).collect();
                    let rows: Vec<bool> = (0..h).map(half).collect();
                    let mut px = Vec::with_capacity((w * h) as usize);
                    for &row in &rows {
                        px.extend(cols.iter().map(|&col| {
                            let black = match pattern {
                                0 => row,
                                1 => col,
                                _ => row == col,
                            };
                            if black { Color32::BLACK } else { Color32::WHITE }
                        }));
                    }
                    let img = egui::ColorImage::new([w as usize, h as usize], px);
                    self.texture = Some((key, crate::gfx::load_texture(ui.ctx(), "monitor-test-pattern", img, egui::TextureOptions::NEAREST)));
                }
                if let Some((_, t)) = &self.texture {
                    p.image(t.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                }
            }
            Mode::Motion => {
                let now = ui.input(|i| i.time);
                if let Some(last) = self.last_time {
                    self.offset += (now - last) * self.speed.clamp(100.0, 2000.0);
                }
                self.last_time = Some(now);
                p.rect_filled(r, 0.0, Color32::WHITE);
                let mut at = motion_start(self.offset);
                let limit = if self.motion == 0 { r.width() } else { r.height() } as f64;
                while at < limit {
                    let bar = if self.motion == 0 {
                        Rect::from_min_size(pos2(r.min.x + at as f32, r.min.y), vec2(50.0, r.height()))
                    } else {
                        Rect::from_min_size(pos2(r.min.x, r.min.y + at as f32), vec2(r.width(), 50.0))
                    };
                    p.rect_filled(bar, 0.0, Color32::BLACK);
                    at += 100.0;
                }
                ui.ctx().request_repaint();
            }
        }
    }

    /// The panel's content height for the chosen mode.
    fn options_h(&self) -> f32 {
        match self.mode {
            Mode::Grayscale => 32.0,
            Mode::Rgb => CONTROL_H + 3.0 * (8.0 + 32.0),
            Mode::Gradient => CONTROL_H + 8.0 + CONTROL_H,
            Mode::Pattern | Mode::Motion => CONTROL_H + 8.0 + 32.0,
        }
    }

    pub fn show(&mut self, ui: &mut Ui, dark: bool, out: &mut Out) {
        let sx = Sx::of(dark);
        let id = Id::NULL.with("monitor-test");
        let full = ui.max_rect();
        ui.painter().rect_filled(full, 0.0, Color32::BLACK);
        self.draw_surface(ui, full);
        // Registered first, so the panel's controls sit above it.
        let surface = ui.interact(full, id.with("surface"), Sense::click());

        let mut panel = None;
        if self.controls {
            let h = 16.0 + CONTROL_H + 12.0 + CONTROL_H + 12.0 + 1.0 + 12.0 + self.options_h() + 16.0 + 2.0;
            let w = 720.0f32.min(full.width() - 32.0);
            let r = Rect::from_min_size(pos2(full.center().x - w / 2.0, full.min.y + 16.0), vec2(w, h));
            panel = Some(r);
            self.panel(ui, &sx, r, id, out);
        }

        // The surface: a left click shows or hides the panel, a right click closes, the wheel
        // sets the motion speed.
        let on_panel = |p: Option<egui::Pos2>| p.is_some_and(|p| panel.is_some_and(|r| r.contains(p)));
        let pointer = ui.input(|i| i.pointer.interact_pos());
        let popup_open = self.flyout.is_some() || self.menus.is_open();
        if popup_open && ui.input(|i| i.pointer.any_pressed()) {
            self.swallow = true;
        }
        if self.swallow {
            if ui.input(|i| i.pointer.any_released()) {
                self.swallow = false;
            }
        } else if !popup_open && !on_panel(pointer) {
            if surface.clicked() {
                self.controls = !self.controls;
            } else if surface.secondary_clicked() {
                out.push(Request::CloseDialog(Dialog::Utility(Tool::MonitorTest)));
            }
            // One step per wheel event (Math.Sign of the delta).
            let wheel: f32 = ui.input(|i| i.events.iter().map(|e| if let egui::Event::MouseWheel { delta, .. } = e { delta.y.signum() } else { 0.0 }).sum());
            if self.mode == Mode::Motion && wheel != 0.0 && !on_panel(ui.input(|i| i.pointer.hover_pos())) {
                self.speed = (self.speed + wheel as f64 * 50.0).clamp(100.0, 2000.0);
            }
        }

        // Keys (OnKeyDown), unless a colour's hex is being typed.
        if !ui.ctx().text_edit_focused() && !popup_open {
            let (esc, space, left, right) = ui.input(|i| (i.key_pressed(Key::Escape), i.key_pressed(Key::Space), i.key_pressed(Key::ArrowLeft), i.key_pressed(Key::ArrowRight)));
            if esc {
                out.push(Request::CloseDialog(Dialog::Utility(Tool::MonitorTest)));
            }
            if space {
                self.controls = !self.controls;
            }
            if left || right {
                let i = MODES.iter().position(|(m, _, _)| *m == self.mode).unwrap_or(0) as i32;
                let n = (i + if left { -1 } else { 1 }).rem_euclid(MODES.len() as i32);
                self.select(MODES[n as usize].0);
            }
        }

        if let Some((tag, i)) = self.menus.show(ui.ctx(), dark) {
            match tag {
                0 => self.direction = i as usize,
                1 => self.pattern = i as usize,
                _ => self.motion = i as usize,
            }
        }
        if let Some((which, anchor, mut edit)) = self.flyout.take() {
            let mut c = match which {
                0 => self.rgb(),
                1 => self.start,
                _ => self.end,
            };
            let keep = tu::color_flyout(ui.ctx(), &sx, id.with(("flyout", which)), anchor, &mut c, &mut edit);
            match which {
                0 => self.rgb = [c[0] as f64, c[1] as f64, c[2] as f64],
                1 => self.start = c,
                _ => self.end = c,
            }
            if keep {
                self.flyout = Some((which, anchor, edit));
            }
        }
    }

    fn panel(&mut self, ui: &mut Ui, sx: &Sx, r: Rect, id: Id, out: &mut Out) {
        let p = ui.painter().clone();
        tu::panel(&p, r, sx);
        // The panel takes its own clicks.
        ui.interact(r, id.with("panel"), Sense::click());
        let (x0, x1) = (r.min.x + 17.0, r.max.x - 17.0);
        let mut y = r.min.y + 17.0;
        p.text(pos2(x0, y + CONTROL_H / 2.0 - 1.0), Align2::LEFT_BOTTOM, "Monitor test", crate::theme::semibold(15.0), sx.text);
        p.text(pos2(x0, y + CONTROL_H / 2.0 + 1.0), Align2::LEFT_TOP, "Choose a test pattern and adjust its properties", tu::font(), sx.text_secondary);
        let close = Rect::from_min_size(pos2(x1 - 33.0, y), vec2(33.0, CONTROL_H));
        let popup_open = self.flyout.is_some() || self.menus.is_open();
        if tu::button(ui, sx, close, id.with("close"), Some("close"), "", true).on_hover_text("Close").clicked() && !popup_open {
            out.push(Request::CloseDialog(Dialog::Utility(Tool::MonitorTest)));
        }
        y += CONTROL_H + 12.0;
        let bw = (x1 - x0 - 4.0 * 8.0) / 5.0;
        for (i, (m, icon, text)) in MODES.iter().enumerate() {
            let b = Rect::from_min_size(pos2(x0 + i as f32 * (bw + 8.0), y), vec2(bw, CONTROL_H));
            let active = self.mode == *m;
            let resp = ui.interact(b, id.with(("mode", i)), Sense::click());
            let fill = if active { sx.accent } else if resp.hovered() { sx.control_hover } else { sx.control };
            p.rect_filled(b, CornerRadius::same(4), fill);
            p.rect_stroke(b, CornerRadius::same(4), Stroke::new(1.0, sx.border), StrokeKind::Inside);
            let ink = if active { sx.on_accent } else { sx.text };
            let tw = tu::text_w(&p, text, tu::font());
            let x = b.center().x - (13.0 + 7.0 + tw) / 2.0;
            crate::icons::modern(&p, icon, Rect::from_min_size(pos2(x, b.min.y), vec2(13.0, CONTROL_H)), 13.0, ink);
            p.text(pos2(x + 20.0, b.center().y), Align2::LEFT_CENTER, *text, tu::font(), ink);
            if resp.clicked() && !popup_open {
                self.select(*m);
            }
        }
        y += CONTROL_H + 12.0;
        p.hline(r.min.x + 17.0..=r.max.x - 17.0, y + 0.5, Stroke::new(1.0, sx.border));
        y += 1.0 + 12.0;
        let label_w = 96.0;
        let vx = x0 + label_w + 12.0;
        let slider_row = |ui: &mut Ui, y: f32, label: &str, value: &mut f64, min: f64, max: f64, value_w: f32, suffix: &str, key: &str| {
            tu::row_label(&p, x0, y + 16.0, label, sx);
            let s = Rect::from_min_max(pos2(vx, y), pos2(x1 - value_w - 12.0, y + 32.0));
            tu::slider(ui, sx, s, id.with(("slider", key)), value, min, max);
            p.text(pos2(x1, y + 16.0), Align2::RIGHT_CENTER, format!("{:.0}{suffix}", value), tu::font(), sx.text_secondary);
        };
        match self.mode {
            Mode::Grayscale => slider_row(ui, y, "Brightness", &mut self.gray, 0.0, 255.0, 52.0, "", "gray"),
            Mode::Rgb => {
                tu::row_label(&p, x0, y + CONTROL_H / 2.0, "Color", sx);
                let b = Rect::from_min_max(pos2(vx, y), pos2(x1, y + CONTROL_H));
                if tu::color_button(ui, sx, b, id.with("rgb"), self.rgb()).clicked() && !popup_open {
                    self.flyout = Some((0, b, tu::ColorEdit::new(self.rgb())));
                }
                y += CONTROL_H + 8.0;
                for (i, label) in ["Red", "Green", "Blue"].into_iter().enumerate() {
                    let mut v = self.rgb[i];
                    slider_row(ui, y, label, &mut v, 0.0, 255.0, 52.0, "", label);
                    self.rgb[i] = v;
                    y += 32.0 + 8.0;
                }
            }
            Mode::Gradient => {
                tu::row_label(&p, x0, y + CONTROL_H / 2.0, "Direction", sx);
                let c = Rect::from_min_max(pos2(vx, y), pos2(x1, y + CONTROL_H));
                if tu::combo(ui, sx, c, id.with("direction"), DIRECTIONS[self.direction], true).clicked() && !popup_open {
                    self.menus.open_choices(id, c, 0, &DIRECTIONS, self.direction);
                }
                y += CONTROL_H + 8.0;
                tu::row_label(&p, x0, y + CONTROL_H / 2.0, "Colors", sx);
                let half = (x1 - vx - 8.0) / 2.0;
                let a = Rect::from_min_size(pos2(vx, y), vec2(half, CONTROL_H));
                let b = Rect::from_min_size(pos2(vx + half + 8.0, y), vec2(half, CONTROL_H));
                if tu::color_button(ui, sx, a, id.with("start"), self.start).clicked() && !popup_open {
                    self.flyout = Some((1, a, tu::ColorEdit::new(self.start)));
                }
                if tu::color_button(ui, sx, b, id.with("end"), self.end).clicked() && !popup_open {
                    self.flyout = Some((2, b, tu::ColorEdit::new(self.end)));
                }
            }
            Mode::Pattern => {
                tu::row_label(&p, x0, y + CONTROL_H / 2.0, "Pattern", sx);
                let c = Rect::from_min_max(pos2(vx, y), pos2(x1, y + CONTROL_H));
                if tu::combo(ui, sx, c, id.with("pattern"), PATTERNS[self.pattern], true).clicked() && !popup_open {
                    self.menus.open_choices(id, c, 1, &PATTERNS, self.pattern);
                }
                y += CONTROL_H + 8.0;
                slider_row(ui, y, "Cell size", &mut self.pattern_size, 1.0, 100.0, 52.0, "", "cell");
            }
            Mode::Motion => {
                tu::row_label(&p, x0, y + CONTROL_H / 2.0, "Direction", sx);
                let c = Rect::from_min_max(pos2(vx, y), pos2(x1, y + CONTROL_H));
                if tu::combo(ui, sx, c, id.with("motion"), MOTIONS[self.motion], true).clicked() && !popup_open {
                    self.menus.open_choices(id, c, 2, &MOTIONS, self.motion);
                }
                y += CONTROL_H + 8.0;
                slider_row(ui, y, "Speed", &mut self.speed, 100.0, 2000.0, 76.0, " px/s", "speed");
            }
        }
    }
}

#[cfg(test)]
impl MonitorTestWin {
    pub fn sample(mode: Mode) -> Self {
        Self { mode, ..Default::default() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_tile_as_sharex_draws_them() {
        // Horizontal lines of 5: rows 0-4 black, 5-9 white.
        assert!(pattern_black(0, 5.0, 3.0, 4.9));
        assert!(!pattern_black(0, 5.0, 3.0, 5.0));
        assert!(pattern_black(0, 5.0, 3.0, 10.0));
        assert!(pattern_black(1, 5.0, 2.0, 99.0) && !pattern_black(1, 5.0, 7.0, 0.0));
        // Checkerboard: the top left and the cell diagonal from it are black.
        assert!(pattern_black(2, 5.0, 0.0, 0.0) && pattern_black(2, 5.0, 6.0, 6.0));
        assert!(!pattern_black(2, 5.0, 6.0, 0.0) && !pattern_black(2, 5.0, 0.0, 6.0));
        // The size rounds and is at least 1.
        assert!(pattern_black(0, 0.2, 0.0, 0.5) && !pattern_black(0, 0.2, 0.0, 1.5));
    }

    #[test]
    fn gradients_and_motion() {
        let r = Rect::from_min_size(pos2(0.0, 0.0), vec2(200.0, 100.0));
        assert_eq!(gradient_t(r, 1, pos2(50.0, 0.0)), 0.0);
        assert_eq!(gradient_t(r, 1, pos2(50.0, 100.0)), 1.0);
        assert_eq!(gradient_t(r, 0, pos2(100.0, 7.0)), 0.5);
        assert_eq!(gradient_t(r, 2, pos2(200.0, 100.0)), 1.0);
        assert_eq!(gradient_t(r, 3, pos2(200.0, 0.0)), 0.0);
        assert_eq!(motion_start(0.0), -50.0);
        assert_eq!(motion_start(130.0), -20.0);
    }

    #[test]
    fn the_masks_give_the_same_pattern() {
        for pattern in 0..3 {
            for (x, y) in [(0.5, 0.5), (6.5, 0.5), (0.5, 6.5), (6.5, 6.5), (12.5, 3.5)] {
                let (c, r) = (pattern_black(1, 5.0, x, 0.0), pattern_black(1, 5.0, y, 0.0));
                let masked = match pattern {
                    0 => r,
                    1 => c,
                    _ => r == c,
                };
                assert_eq!(masked, pattern_black(pattern, 5.0, x, y), "pattern {pattern} at {x},{y}");
            }
        }
    }

    #[test]
    fn modes_wrap_with_the_arrow_keys() {
        let mut w = MonitorTestWin::default();
        w.select(Mode::Motion);
        assert_eq!(w.mode, Mode::Motion);
        assert_eq!(MODES.len(), 5);
        assert_eq!((w.gray, w.rgb(), w.direction, w.pattern_size, w.speed), (255.0, [255, 0, 0], 1, 5.0, 500.0));
    }
}
