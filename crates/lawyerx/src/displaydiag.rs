//! ShareX's Display diagnostics window (ShareX/Presentation/DisplayDiagnostics): the monitors
//! drawn to scale, and a report of what Windows and LawyerX see (DPI, monitors, arrangement,
//! taskbars, adapters, cursor, this window, capture settings) with findings at the top. Copy to
//! clipboard, Save as .txt..., Refresh. Spec: docs/port/common-dialogs-spec.md section 9.

use crate::dlgui::{self, Style};
use crate::sx::{self, Sx};
use crate::theme;
use egui::{pos2, vec2, Align2, Color32, CornerRadius, Id, Rect as ERect, Sense, Stroke, StrokeKind};
use lx_core::{Point, Rect};
use lx_platform::os::display::Info;
use lx_platform::MonitorInfo;
use std::fmt::Write;
use std::time::{Duration, Instant};

pub const SIZE: (f32, f32) = (900.0, 740.0);
pub const MIN: (f32, f32) = (640.0, 540.0);

/// What LawyerX itself sees, beside what Windows says.
#[derive(Clone, Debug, Default)]
pub struct Extra {
    pub generated: String,
    pub monitors: Vec<MonitorInfo>,
    pub capture_bounds: Rect,
    /// This window's bounds, DPI and render scaling.
    pub window: (Option<Rect>, Option<u32>, f32),
    pub capture: Vec<(&'static str, String)>,
}

/// A monitor as the layout view draws it.
#[derive(Clone, Debug, PartialEq)]
pub struct LayoutMonitor {
    pub number: i32,
    pub primary: bool,
    pub bounds: Rect,
    pub work: Rect,
    pub scale: i32,
}

#[derive(Clone, Debug, Default)]
pub struct Report {
    pub text: String,
    pub monitors: Vec<LayoutMonitor>,
    pub cursor: Option<Point>,
}

const LABEL_W: usize = 30;

fn line(r: &mut String, label: &str, value: &str) {
    let _ = writeln!(r, "  {:<w$}{value}", format!("{label}:"), w = LABEL_W);
}

fn fmt(r: &Rect) -> String {
    format!("X={} Y={} W={} H={}", r.x, r.y, r.w, r.h)
}

fn insets(b: &Rect, w: &Rect) -> String {
    format!("L={} T={} R={} B={}", w.x - b.x, w.y - b.y, b.right() - w.right(), b.bottom() - w.bottom())
}

fn fmt_dpi(d: Option<(u32, u32)>) -> String {
    match d {
        Some((x, y)) if x == y => x.to_string(),
        Some((x, y)) => format!("{x} x {y}"),
        None => "Unknown".into(),
    }
}

fn percent(dpi: u32) -> String {
    format!("{}%", (dpi as f64 * 100.0 / 96.0).round())
}

fn yes_no(v: bool) -> &'static str {
    if v { "Yes" } else { "No" }
}

fn orientation(o: u32) -> &'static str {
    match o {
        1 => "portrait (90°)",
        2 => "landscape flipped (180°)",
        3 => "portrait flipped (270°)",
        _ => "landscape",
    }
}

fn edge(e: u32) -> &'static str {
    match e {
        0 => "Left",
        1 => "Top",
        2 => "Right",
        _ => "Bottom",
    }
}

fn union(rs: impl Iterator<Item = Rect>) -> Rect {
    rs.reduce(|a, b| {
        let (x, y) = (a.x.min(b.x), a.y.min(b.y));
        Rect::new(x, y, a.right().max(b.right()) - x, a.bottom().max(b.bottom()) - y)
    })
    .unwrap_or_default()
}

fn intersect(a: &Rect, b: &Rect) -> Rect {
    let (x, y) = (a.x.max(b.x), a.y.max(b.y));
    let (r, bt) = (a.right().min(b.right()), a.bottom().min(b.bottom()));
    if r > x && bt > y { Rect::new(x, y, r - x, bt - y) } else { Rect::default() }
}

fn intersects(a: &Rect, b: &Rect) -> bool {
    intersect(a, b).w > 0
}

/// `\\.\DISPLAY2` is monitor 2.
fn display_number(device: &str) -> Option<i32> {
    device.get(..11).filter(|p| p.eq_ignore_ascii_case(r"\\.\DISPLAY")).and_then(|_| device[11..].parse().ok())
}

/// DisplayDiagnosticsCollector.Collect: the report, findings first.
pub fn build(info: &Info, extra: &Extra) -> Report {
    let mut findings: Vec<String> = Vec::new();
    // Monitors numbered as Windows numbers them.
    let mut fallback = 100;
    let mut mons: Vec<(i32, &lx_platform::os::display::Monitor)> = info
        .monitors
        .iter()
        .map(|m| {
            let n = display_number(&m.device).unwrap_or_else(|| {
                fallback += 1;
                fallback - 1
            });
            (n, m)
        })
        .collect();
    mons.sort_by_key(|(n, _)| *n);
    let scale_of = |m: &lx_platform::os::display::Monitor| m.effective_dpi.map(|(x, _)| (x as f64 * 100.0 / 96.0).round() as i32).unwrap_or(100);
    let number_at = |r: &Rect| -> String {
        mons.iter().map(|(n, m)| (*n, intersect(&m.bounds, r))).filter(|(_, i)| i.w > 0).max_by_key(|(_, i)| i.w as i64 * i.h as i64).map(|(n, _)| n.to_string()).unwrap_or_else(|| "none".into())
    };

    let mut r = String::new();
    r.push_str("LawyerX display diagnostics\n");
    r.push_str(&"=".repeat("LawyerX display diagnostics".len()));
    r.push('\n');
    line(&mut r, "Generated", &extra.generated);
    r.push('\n');
    let findings_at = r.len();

    r.push_str("LawyerX\n");
    line(&mut r, "Version", env!("CARGO_PKG_VERSION"));
    line(&mut r, "Elevated", yes_no(info.elevated));
    line(&mut r, "Process architecture", std::env::consts::ARCH);
    r.push('\n');

    r.push_str("Windows\n");
    line(&mut r, "Edition", &info.windows.0);
    line(&mut r, "Version", &info.windows.1);
    line(&mut r, "Build", &info.windows.2);
    r.push('\n');

    r.push_str("DPI awareness\n");
    line(&mut r, "Thread DPI awareness", &info.dpi_awareness);
    if !info.dpi_awareness.starts_with("Per-monitor v2") {
        findings.push(format!("LawyerX is not running per-monitor v2 DPI aware ({}). Capture coordinates can be scaled by Windows.", info.dpi_awareness));
    }
    line(&mut r, "System DPI", &info.system_dpi.map(|d| format!("{d} ({})", percent(d))).unwrap_or_else(|| "Unknown".into()));
    let none = |s: &Option<String>| s.clone().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "None".into());
    line(&mut r, "Compatibility (user)", &none(&info.compat_user));
    line(&mut r, "Compatibility (all users)", &none(&info.compat_machine));
    if format!("{} {}", info.compat_user.clone().unwrap_or_default(), info.compat_machine.clone().unwrap_or_default()).to_ascii_uppercase().contains("DPI") {
        findings.push("A Windows compatibility setting overrides high DPI scaling for lawyerx.exe (Properties > Compatibility > Change high DPI settings). Turn it off and test again.".into());
    }
    r.push('\n');

    r.push_str("Virtual screen\n");
    let native_union = union(mons.iter().map(|(_, m)| m.bounds));
    let lx_union = union(extra.monitors.iter().map(|m| m.rect));
    line(&mut r, "GDI virtual screen", &fmt(&info.gdi_virtual));
    line(&mut r, "Monitor bounds combined", &fmt(&native_union));
    line(&mut r, "LawyerX monitors combined", &fmt(&lx_union));
    line(&mut r, "LawyerX capture bounds", &fmt(&extra.capture_bounds));
    line(&mut r, "Monitor count", &format!("GDI {}, enumerated {}, LawyerX {}", info.monitor_count, mons.len(), extra.monitors.len()));
    line(&mut r, "Same display format", yes_no(info.same_format));
    if info.gdi_virtual != native_union || lx_union != native_union || extra.capture_bounds != native_union {
        findings.push(format!("The desktop bounds disagree: GDI {}, monitors {}, LawyerX {}, capture {}.", fmt(&info.gdi_virtual), fmt(&native_union), fmt(&lx_union), fmt(&extra.capture_bounds)));
    }
    if extra.monitors.len() != mons.len() {
        findings.push(format!("LawyerX sees {} screens but Windows lists {} monitors.", extra.monitors.len(), mons.len()));
    }
    if native_union.x < 0 || native_union.y < 0 {
        findings.push(format!("The desktop extends left of or above the primary monitor (origin {}, {}).", native_union.x, native_union.y));
    }
    r.push('\n');

    for (n, m) in &mons {
        let _ = writeln!(r, "Monitor {n}{}", if m.primary { " (primary)" } else { "" });
        line(&mut r, "Name", m.monitor_name.as_deref().unwrap_or("Unknown monitor"));
        line(&mut r, "Device", &m.device);
        line(&mut r, "Graphics adapter", m.adapter.as_deref().unwrap_or("Unknown"));
        line(&mut r, "Bounds", &fmt(&m.bounds));
        line(&mut r, "Working area", &format!("{}  insets {}", fmt(&m.work), insets(&m.bounds, &m.work)));
        if let Some(md) = &m.mode {
            line(&mut r, "Display mode", &format!("{} x {} at {}, {}, {} Hz, {}-bit, {}", md.width, md.height, md.position.x, md.position.y, md.frequency, md.bits, orientation(md.orientation)));
            if md.width as i32 != m.bounds.w || md.height as i32 != m.bounds.h {
                findings.push(format!("Monitor {n} reports {} x {} to LawyerX but runs at {} x {}, so LawyerX is being given scaled (virtualised) coordinates.", m.bounds.w, m.bounds.h, md.width, md.height));
            }
            if md.orientation != 0 {
                findings.push(format!("Monitor {n} is rotated ({}).", orientation(md.orientation)));
            }
        }
        let scale = scale_of(m);
        line(&mut r, "Scale", &format!("{scale}%"));
        line(&mut r, "Effective DPI", &fmt_dpi(m.effective_dpi));
        line(&mut r, "Angular DPI", &fmt_dpi(m.angular_dpi));
        line(&mut r, "Raw DPI", &fmt_dpi(m.raw_dpi));
        line(&mut r, "Windows scale factor", &m.windows_scale.map(|s| format!("{s}%")).unwrap_or_else(|| "Unknown".into()));
        line(&mut r, "Size in logical pixels", &format!("{} x {}", (m.bounds.w as f64 * 100.0 / scale as f64).round(), (m.bounds.h as f64 * 100.0 / scale as f64).round()));
        match extra.monitors.iter().find(|x| x.id.eq_ignore_ascii_case(&m.device)) {
            Some(x) => {
                line(&mut r, "LawyerX", &format!("scaling {}, bounds {}{}", trim3(x.scale), fmt(&x.rect), if x.refresh_hz > 0.0 { format!(", {} Hz", trim3(x.refresh_hz)) } else { String::new() }));
                line(&mut r, "HDR", if x.hdr { "On" } else { "Off" });
                if (x.scale * 100.0 - scale as f32).abs() >= 1.0 {
                    findings.push(format!("LawyerX scales monitor {n} by {:.0}% but Windows uses {scale}%.", x.scale * 100.0));
                }
                if x.rect != m.bounds {
                    findings.push(format!("LawyerX places monitor {n} at {} but Windows has it at {}.", fmt(&x.rect), fmt(&m.bounds)));
                }
            }
            None => line(&mut r, "LawyerX", "Not matched to a screen"),
        }
        r.push('\n');
    }
    let mut scales: Vec<i32> = mons.iter().map(|(_, m)| scale_of(m)).collect();
    scales.sort();
    scales.dedup();
    if scales.len() > 1 {
        findings.insert(0, format!("Monitors use different scaling ({}). Most region capture offset reports come from mixed scaling.", scales.iter().map(|s| format!("{s}%")).collect::<Vec<_>>().join(", ")));
    }

    r.push_str("Arrangement\n");
    if mons.len() < 2 {
        r.push_str("  Single monitor.\n");
    } else {
        for (n, m) in &mons {
            let a = m.bounds;
            let mut touches_any = false;
            for (on, o) in mons.iter().filter(|(x, _)| x > n) {
                let b = o.bounds;
                let mut relation = None;
                let (mut start, mut end) = (0, 0);
                if a.right() == b.x || b.right() == a.x {
                    if a.bottom().min(b.bottom()) > a.y.max(b.y) {
                        relation = Some(if a.right() == b.x { "left of" } else { "right of" });
                        start = b.y - a.y;
                        end = b.bottom() - a.bottom();
                    }
                } else if (a.bottom() == b.y || b.bottom() == a.y) && a.right().min(b.right()) > a.x.max(b.x) {
                    relation = Some(if a.bottom() == b.y { "above" } else { "below" });
                    start = b.x - a.x;
                    end = b.right() - a.right();
                }
                let Some(rel) = relation else {
                    if intersects(&a, &b) {
                        let _ = writeln!(r, "  Monitor {n} overlaps monitor {on}.");
                        findings.push(format!("Monitors {n} and {on} overlap ({}).", fmt(&intersect(&a, &b))));
                        touches_any = true;
                    }
                    continue;
                };
                touches_any = true;
                let vertical = matches!(rel, "left of" | "right of");
                let edges = if start == 0 && end == 0 {
                    "edges aligned".to_string()
                } else if vertical {
                    format!("top edges differ by {start} px, bottom edges by {end} px")
                } else {
                    format!("left edges differ by {start} px, right edges by {end} px")
                };
                let _ = writeln!(r, "  Monitor {n} is {rel} monitor {on}: {edges}.");
                if (start != 0 || end != 0) && scale_of(m) != scale_of(o) {
                    findings.push(format!("Monitors {n} ({}%) and {on} ({}%) have different scaling and are not aligned, so one overhangs the other. This arrangement is linked to region capture offsets.", scale_of(m), scale_of(o)));
                }
            }
            let touches = |b: &Rect| intersects(&Rect::new(a.x - 1, a.y - 1, a.w + 2, a.h + 2), b);
            if !touches_any && mons.iter().filter(|(x, _)| x != n).all(|(_, o)| !touches(&o.bounds)) {
                let _ = writeln!(r, "  Monitor {n} does not touch any other monitor.");
                findings.push(format!("Monitor {n} does not touch any other monitor, leaving a gap in the desktop."));
            }
        }
    }
    r.push('\n');

    r.push_str("Taskbars and app bars\n");
    let mut bars: Vec<Rect> = Vec::new();
    match info.taskbar {
        Some((e, b, auto)) => {
            bars.push(b);
            line(&mut r, "Main taskbar", &format!("{}, {}{}, on monitor {}", edge(e), fmt(&b), if auto { ", auto-hide" } else { "" }, number_at(&b)));
            if e != 3 {
                findings.push(format!("The taskbar is on the {} edge. Side and top taskbars have caused overlay offsets.", edge(e).to_lowercase()));
            }
        }
        None => line(&mut r, "Main taskbar", "Not found"),
    }
    for b in &info.secondary_taskbars {
        bars.push(*b);
        line(&mut r, "Secondary taskbar", &format!("{}, on monitor {}", fmt(b), number_at(b)));
    }
    for (n, m) in &mons {
        let (a, w) = (m.bounds, m.work);
        for (side, size) in [("left", w.x - a.x), ("top", w.y - a.y), ("right", a.right() - w.right()), ("bottom", a.bottom() - w.bottom())] {
            if size <= 0 {
                continue;
            }
            let strip = match side {
                "left" => Rect::new(a.x, a.y, size, a.h),
                "top" => Rect::new(a.x, a.y, a.w, size),
                "right" => Rect::new(a.right() - size, a.y, size, a.h),
                _ => Rect::new(a.x, a.bottom() - size, a.w, size),
            };
            if !bars.iter().any(|b| intersects(b, &strip)) {
                line(&mut r, "Other app bar", &format!("monitor {n}, {side} edge, {size} px"));
                findings.push(format!("Something other than the taskbar reserves {size} px at the {side} of monitor {n} (an app bar such as yasb or a docked toolbar). App bars have shifted capture overlays."));
            }
        }
    }
    r.push('\n');

    r.push_str("Graphics adapters\n");
    for a in &info.adapters {
        line(&mut r, &a.device, &if a.driver.is_empty() { a.name.clone() } else { format!("{}, driver {}", a.name, a.driver) });
    }
    r.push('\n');

    r.push_str("Cursor\n");
    let pt = |p: Option<Point>| p.map(|p| format!("{}, {}", p.x, p.y)).unwrap_or_else(|| "Unknown".into());
    line(&mut r, "Position", &pt(info.cursor));
    line(&mut r, "Physical position", &pt(info.physical_cursor));
    if let Some(c) = info.cursor {
        let on = info.cursor_monitor.and_then(|h| mons.iter().find(|(_, m)| m.handle == h)).map(|(n, _)| n.to_string()).unwrap_or_else(|| "None".into());
        line(&mut r, "On monitor", &on);
        if let Some(p) = info.physical_cursor.filter(|p| *p != c) {
            findings.push(format!("The cursor position differs between logical ({}, {}) and physical ({}, {}) coordinates.", c.x, c.y, p.x, p.y));
        }
    }
    r.push('\n');

    r.push_str("This window\n");
    let (wb, wdpi, ws) = extra.window;
    line(&mut r, "Window bounds", &wb.as_ref().map(fmt).unwrap_or_else(|| "Unknown".into()));
    line(&mut r, "Window DPI", &wdpi.map(|d| format!("{d} ({})", percent(d))).unwrap_or_else(|| "Unknown".into()));
    line(&mut r, "LawyerX render scaling", &trim3(ws));
    if let Some(b) = wb {
        line(&mut r, "On monitor", &number_at(&b));
    }
    r.push('\n');

    r.push_str("Recent capture windows\n");
    r.push_str("  Not recorded by LawyerX.\n\n");

    r.push_str("Capture settings\n");
    for (k, v) in &extra.capture {
        line(&mut r, k, v);
    }

    let mut head = String::from("Findings\n");
    if findings.is_empty() {
        head.push_str("  - Nothing unusual detected.\n");
    }
    for f in &findings {
        let _ = writeln!(head, "  - {f}");
    }
    head.push('\n');
    r.insert_str(findings_at, &head);
    let text = format!("{}\r\n", r.trim_end()).replace("\r\n", "\n").replace('\n', "\r\n");
    Report {
        text,
        monitors: mons.iter().map(|(n, m)| LayoutMonitor { number: *n, primary: m.primary, bounds: m.bounds, work: m.work, scale: scale_of(m) }).collect(),
        cursor: info.cursor,
    }
}

fn trim3(v: f32) -> String {
    let s = format!("{v:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

#[derive(Clone, Debug, PartialEq)]
pub enum DiagRequest {
    Refresh,
    Copy(String),
    Save(String),
    Close,
}

#[derive(Default)]
pub struct DisplayDiagWin {
    pub report: Option<Report>,
    status: Option<(String, Instant)>,
    pub requests: Vec<DiagRequest>,
    opened: bool,
}

impl DisplayDiagWin {
    /// A note under the report for four seconds (DDW.cs:146-152).
    pub fn status(&mut self, text: impl Into<String>) {
        self.status = Some((text.into(), Instant::now()));
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, dark: bool) {
        let sx = Sx::of(dark);
        let full = ui.max_rect();
        let p = ui.painter().clone();
        p.rect_filled(full, 0.0, sx.bg_main);
        let ctx = ui.ctx().clone();
        if !self.opened {
            self.opened = true;
            self.requests.push(DiagRequest::Refresh);
        }
        let inner = ERect::from_min_max(pos2(full.min.x + 12.0, full.min.y), pos2(full.max.x - 12.0, full.max.y - 12.0));
        let font = theme::ui(sx::FONT);

        // Toolbar, docked to the top: Copy to clipboard, Save as .txt..., then Refresh on the right.
        let bar = ERect::from_min_size(inner.min, vec2(inner.width(), 1.0 + 8.0 + 34.0 + 8.0));
        let radius = CornerRadius { nw: 0, ne: 0, sw: 4, se: 4 };
        p.rect_filled(bar, radius, sx.bg_panel);
        p.rect_stroke(bar.with_min_y(bar.min.y - 6.0), radius, Stroke::new(1.0, sx.border), StrokeKind::Inside);
        let bw = |l: &str| 10.0 + 16.0 + 7.0 + dlgui::text_w(&ctx, l, &font) + 10.0 + 2.0;
        let y = bar.min.y + 8.0;
        let mut x = bar.min.x + 9.0;
        let text = self.report.as_ref().map(|r| r.text.clone()).unwrap_or_default();
        let mut clicked = None;
        for (icon, label, id) in [("clipboard-copy", "Copy to clipboard", 0), ("save-as", "Save as .txt...", 1), ("refresh", "Refresh", 2)] {
            let w = bw(label);
            let at = if id == 2 { bar.max.x - 9.0 - w } else { x };
            let r = ERect::from_min_size(pos2(at, y), vec2(w, 34.0));
            x = r.max.x + 6.0;
            let resp = ui.interact(r, Id::NULL.with(("dd-btn", id)), Sense::click());
            dlgui::paint_button(&p, &sx, r, Style::Normal, true, resp.hovered(), false);
            crate::icons::modern(&p, icon, ERect::from_min_size(pos2(r.min.x + 11.0, r.center().y - 8.0), vec2(16.0, 16.0)), 16.0, sx.text);
            p.text(pos2(r.min.x + 11.0 + 16.0 + 7.0, r.center().y), Align2::LEFT_CENTER, label, font.clone(), sx.text);
            if resp.clicked() {
                clicked = Some(id);
            }
        }
        match clicked {
            Some(0) if !text.is_empty() => {
                self.requests.push(DiagRequest::Copy(text.clone()));
                self.status("Copied the report to the clipboard.");
            }
            Some(1) if !text.is_empty() => self.requests.push(DiagRequest::Save(text.clone())),
            Some(2) => self.requests.push(DiagRequest::Refresh),
            _ => {}
        }

        // The layout panel (padding 16,14): heading, the monitors, the legend.
        let desc = "Include this report when you report a problem with scaling, multiple monitors or captures in the wrong place.";
        let text_x = 16.0 + 20.0 + 10.0;
        let dg = p.layout(desc.to_string(), font.clone(), sx.text_secondary, inner.width() - 2.0 - 32.0 - text_x + 16.0);
        let heading = theme::semibold(15.0);
        let hh = ctx.fonts_mut(|f| f.row_height(&heading));
        let head_h = hh + 2.0 + dg.size().y;
        let legend_h = 16.0;
        let panel = ERect::from_min_size(pos2(inner.min.x, bar.max.y + 8.0), vec2(inner.width(), 1.0 + 14.0 + head_h + 10.0 + 200.0 + 10.0 + legend_h + 14.0 + 1.0));
        p.rect_filled(panel, CornerRadius::same(4), sx.bg_panel);
        p.rect_stroke(panel, CornerRadius::same(4), Stroke::new(1.0, sx.border), StrokeKind::Inside);
        let px = panel.min.x + 17.0;
        let mut py = panel.min.y + 15.0;
        crate::icons::modern(&p, "monitor", ERect::from_min_size(pos2(px, py + 1.0), vec2(20.0, 20.0)), 20.0, sx.accent_icon);
        p.text(pos2(px + 30.0, py), Align2::LEFT_TOP, "Display layout", heading, sx.text);
        p.galley(pos2(px + 30.0, py + hh + 2.0), dg, sx.text_secondary);
        py += head_h + 10.0;
        let view = ERect::from_min_size(pos2(px, py), vec2(panel.width() - 34.0, 200.0));
        if let Some(r) = &self.report {
            layout_view(&p, view, &r.monitors, r.cursor, &sx, &ctx);
        }
        py += 200.0 + 10.0;
        // Legend, centred, 18 apart.
        let small = theme::ui(12.0);
        let items = [("Primary monitor", 0), ("Taskbar or app bar", 1), ("Mouse cursor", 2)];
        let widths: Vec<f32> = items.iter().map(|(l, k)| (if *k == 2 { 8.0 } else { 16.0 }) + 7.0 + dlgui::text_w(&ctx, l, &small)).collect();
        let total = widths.iter().sum::<f32>() + 18.0 * 2.0;
        let mut lx = view.center().x - total / 2.0;
        let ly = py + legend_h / 2.0;
        for ((label, kind), w) in items.iter().zip(&widths) {
            match kind {
                0 => {
                    let s = ERect::from_min_size(pos2(lx, ly - 5.5), vec2(16.0, 11.0));
                    p.rect_filled(s, CornerRadius::same(2), sx.control_hover);
                    p.rect_stroke(s, CornerRadius::same(2), Stroke::new(2.0, sx.accent), StrokeKind::Inside);
                }
                1 => {
                    let s = ERect::from_min_size(pos2(lx, ly - 5.5), vec2(16.0, 11.0));
                    p.rect_filled(s, CornerRadius::same(2), sx.control_hover);
                    p.rect_filled(ERect::from_min_max(pos2(s.min.x, s.max.y - 3.0), s.max), CornerRadius { nw: 0, ne: 0, sw: 2, se: 2 }, sx.text.gamma_multiply(0.3));
                    p.rect_stroke(s, CornerRadius::same(2), Stroke::new(1.0, sx.text.gamma_multiply(0.28)), StrokeKind::Inside);
                }
                _ => {
                    p.circle_filled(pos2(lx + 4.0, ly), 4.0, sx.accent);
                }
            }
            let off = if *kind == 2 { 8.0 } else { 16.0 };
            p.text(pos2(lx + off + 7.0, ly), Align2::LEFT_CENTER, *label, small.clone(), sx.text_secondary);
            lx += w + 18.0;
        }

        // The report, then the status line.
        let status_h = 20.0;
        let report = ERect::from_min_max(pos2(inner.min.x, panel.max.y + 8.0), pos2(inner.max.x, inner.max.y - status_h - 8.0));
        p.rect_filled(report, CornerRadius::same(4), sx.bg_panel);
        p.rect_stroke(report, CornerRadius::same(4), Stroke::new(1.0, sx.border), StrokeKind::Inside);
        dlgui::mono_box(ui, &sx, report.shrink(1.0), Id::NULL.with("dd-report"), &text, (9, 9), false, false);
        if let Some((msg, at)) = &self.status {
            let age = at.elapsed();
            if age < Duration::from_secs(4) {
                let o = (age.as_secs_f32() / 0.15).min(1.0);
                let sy = inner.max.y - status_h / 2.0;
                crate::icons::modern(&p, "circle-check", ERect::from_min_size(pos2(inner.min.x, sy - 8.0), vec2(16.0, 16.0)), 16.0, sx.success.gamma_multiply(o));
                p.text(pos2(inner.min.x + 23.0, sy), Align2::LEFT_CENTER, crate::mainwin::truncate(&p, msg, font.clone(), inner.width() - 23.0), font.clone(), sx.text_secondary.gamma_multiply(o));
                ctx.request_repaint_after(Duration::from_millis(if o < 1.0 { 16 } else { 250 }));
            } else {
                self.status = None;
            }
        }
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.requests.push(DiagRequest::Close);
        }
    }
}

/// MonitorLayoutView: the monitors to scale (8 px padding, 3 px gaps, 6 px corners), the
/// primary one outlined in the accent, taskbars and app bars shaded, numbers and sizes inside,
/// and the cursor as a dot.
fn layout_view(p: &egui::Painter, area: ERect, monitors: &[LayoutMonitor], cursor: Option<Point>, sx: &Sx, ctx: &egui::Context) {
    if monitors.is_empty() || area.width() <= 16.0 || area.height() <= 16.0 {
        return;
    }
    let desktop = union(monitors.iter().map(|m| m.bounds));
    if desktop.w <= 0 || desktop.h <= 0 {
        return;
    }
    let k = ((area.width() - 16.0) / desktop.w as f32).min((area.height() - 16.0) / desktop.h as f32);
    let ox = area.min.x + (area.width() - desktop.w as f32 * k) / 2.0;
    let oy = area.min.y + (area.height() - desktop.h as f32 * k) / 2.0;
    let view = |r: &Rect| ERect::from_min_size(pos2(ox + (r.x - desktop.x) as f32 * k, oy + (r.y - desktop.y) as f32 * k), vec2(r.w as f32 * k, r.h as f32 * k));
    for m in monitors {
        let a = view(&m.bounds).shrink(1.5);
        if a.width() <= 0.0 || a.height() <= 0.0 {
            continue;
        }
        let radius = 6.0f32.min(a.width().min(a.height()) / 4.0);
        let cr = CornerRadius::same(radius as u8);
        p.rect_filled(a, cr, sx.control_hover);
        let w = view(&m.work);
        let clip = p.with_clip_rect(a);
        let t = |v: f32| v.max(4.0);
        if w.min.x > a.min.x {
            clip.rect_filled(ERect::from_min_size(a.min, vec2(t(w.min.x - a.min.x), a.height())), cr, sx.text.gamma_multiply(0.3));
        }
        if w.min.y > a.min.y {
            clip.rect_filled(ERect::from_min_size(a.min, vec2(a.width(), t(w.min.y - a.min.y))), cr, sx.text.gamma_multiply(0.3));
        }
        if w.max.x < a.max.x {
            let s = t(a.max.x - w.max.x);
            clip.rect_filled(ERect::from_min_max(pos2(a.max.x - s, a.min.y), a.max), cr, sx.text.gamma_multiply(0.3));
        }
        if w.max.y < a.max.y {
            let s = t(a.max.y - w.max.y);
            clip.rect_filled(ERect::from_min_max(pos2(a.min.x, a.max.y - s), a.max), cr, sx.text.gamma_multiply(0.3));
        }
        let thick = if m.primary { 2.0 } else { 1.0 };
        p.rect_stroke(a, cr, Stroke::new(thick, if m.primary { sx.accent } else { sx.text.gamma_multiply(0.28) }), StrokeKind::Inside);
        // The number, and the size and scale under it when there is room.
        let size = (a.width().min(a.height()) * 0.28).clamp(11.0, 30.0);
        let num = p.layout_no_wrap(m.number.to_string(), theme::semibold(size), sx.text);
        let cap = p.layout_no_wrap(format!("{} × {}  ·  {}%", m.bounds.w, m.bounds.h, m.scale), theme::ui(11.0), sx.text_secondary);
        let show_cap = cap.size().x + 12.0 <= a.width() && num.size().y + cap.size().y + 8.0 <= a.height();
        let total = num.size().y + if show_cap { cap.size().y + 2.0 } else { 0.0 };
        let top = a.center().y - total / 2.0;
        if num.size().x <= a.width() && num.size().y <= a.height() {
            p.galley(pos2(a.center().x - num.size().x / 2.0, top), num.clone(), sx.text);
        }
        if show_cap {
            p.galley(pos2(a.center().x - cap.size().x / 2.0, top + num.size().y + 2.0), cap, sx.text_secondary);
        }
    }
    let _ = ctx;
    if let Some(c) = cursor.filter(|c| c.x >= desktop.x && c.y >= desktop.y && c.x < desktop.right() && c.y < desktop.bottom()) {
        let at = pos2(ox + (c.x - desktop.x) as f32 * k, oy + (c.y - desktop.y) as f32 * k);
        p.circle(at, 4.0, sx.accent, Stroke::new(2.0, sx.bg_panel));
    }
    let _ = Color32::WHITE;
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use lx_platform::os::display::{Adapter, Mode, Monitor};

    fn mon(device: &str, primary: bool, bounds: Rect, work: Rect, dpi: u32) -> Monitor {
        Monitor { device: device.into(), primary, bounds, work, handle: bounds.x as isize + 7, effective_dpi: Some((dpi, dpi)), angular_dpi: Some((dpi, dpi)), raw_dpi: Some((92, 92)), windows_scale: Some(dpi * 100 / 96), mode: Some(Mode { width: bounds.w as u32, height: bounds.h as u32, position: Point::new(bounds.x, bounds.y), frequency: 144, bits: 32, orientation: 0 }), adapter: Some("NVIDIA GeForce RTX 4080".into()), monitor_name: Some("Generic PnP Monitor".into()) }
    }

    pub fn sample() -> (Info, Extra) {
        let a = mon(r"\\.\DISPLAY1", true, Rect::new(0, 0, 2560, 1440), Rect::new(0, 0, 2560, 1392), 96);
        let b = mon(r"\\.\DISPLAY2", false, Rect::new(2560, 200, 1920, 1080), Rect::new(2560, 200, 1920, 1080), 144);
        let info = Info {
            gdi_virtual: Rect::new(0, 0, 4480, 1440),
            monitor_count: 2,
            same_format: true,
            elevated: false,
            windows: ("Windows 11 Pro".into(), "25H2".into(), "26300.1000".into()),
            dpi_awareness: "Per-monitor v2 (process: per-monitor aware)".into(),
            system_dpi: Some(96),
            taskbar: Some((3, Rect::new(0, 1392, 2560, 48), false)),
            adapters: vec![Adapter { device: r"\\.\DISPLAY1".into(), name: "NVIDIA GeForce RTX 4080".into(), driver: "32.0.15.6094 (11-20-2026)".into() }],
            cursor: Some(Point::new(1200, 700)),
            physical_cursor: Some(Point::new(1200, 700)),
            cursor_monitor: Some(7),
            monitors: vec![b, a],
            ..Default::default()
        };
        let lx = |id: &str, rect: Rect, scale: f32, primary| MonitorInfo { id: id.into(), rect, scale, primary, hdr: false, refresh_hz: 144.0 };
        let extra = Extra {
            generated: "2026-12-04 10:00:00 +01:00".into(),
            monitors: vec![lx(r"\\.\DISPLAY1", Rect::new(0, 0, 2560, 1440), 1.0, true), lx(r"\\.\DISPLAY2", Rect::new(2560, 200, 1920, 1080), 1.5, false)],
            capture_bounds: Rect::new(0, 0, 4480, 1440),
            window: (Some(Rect::new(800, 300, 900, 740)), Some(96), 1.0),
            capture: vec![("Show cursor", "Yes".into())],
        };
        (info, extra)
    }

    #[test]
    fn the_report_reads_like_sharex() {
        let (info, extra) = sample();
        let r = build(&info, &extra);
        let t = r.text.replace("\r\n", "\n");
        assert!(t.starts_with("LawyerX display diagnostics\n===========================\n  Generated:                    2026-12-04"), "{t}");
        let findings = t.find("Findings\n").unwrap();
        assert!(findings < t.find("LawyerX\n  Version").unwrap(), "findings come first");
        assert!(t.contains("  - Monitors use different scaling (100%, 150%). Most region capture offset reports come from mixed scaling."));
        assert!(t.contains("  Monitor 1 is left of monitor 2: top edges differ by 200 px, bottom edges by -160 px."));
        assert!(t.contains("Monitors 1 (100%) and 2 (150%) have different scaling and are not aligned"));
        assert!(t.contains("  Working area:                 X=0 Y=0 W=2560 H=1392  insets L=0 T=0 R=0 B=48"));
        assert!(t.contains("  Main taskbar:                 Bottom, X=0 Y=1392 W=2560 H=48, on monitor 1"));
        assert!(t.contains("  Size in logical pixels:       1280 x 720"));
        assert!(t.contains("  On monitor:                   1"));
        assert!(!t.contains("desktop bounds disagree"), "{t}");
        assert_eq!(r.monitors.iter().map(|m| m.number).collect::<Vec<_>>(), vec![1, 2], "sorted by number");
        assert!(r.text.ends_with("Show cursor:                  Yes\r\n"));
    }

    #[test]
    fn findings_for_odd_setups() {
        let (mut info, extra) = sample();
        info.taskbar = Some((0, Rect::new(2560, 200, 48, 1080), true));
        info.monitors[1].work = Rect::new(0, 30, 2560, 1410);
        info.dpi_awareness = "System aware".into();
        let r = build(&info, &extra);
        assert!(r.text.contains("The taskbar is on the left edge."));
        assert!(r.text.contains("Something other than the taskbar reserves 30 px at the top of monitor 1"));
        assert!(r.text.contains("LawyerX is not running per-monitor v2"));
        let (mut info, extra) = sample();
        info.monitors.truncate(1);
        let r = build(&info, &extra);
        assert!(r.text.contains("Arrangement\r\n  Single monitor."));
        assert!(r.text.contains("sees 2 screens but Windows lists 1"));
    }

    #[test]
    fn numbers_from_device_names() {
        assert_eq!(display_number(r"\\.\DISPLAY12"), Some(12));
        assert_eq!(display_number(r"\\.\display3"), Some(3));
        assert_eq!(display_number("Monitor"), None);
    }
}
