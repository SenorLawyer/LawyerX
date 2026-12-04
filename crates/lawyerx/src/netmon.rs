//! ShareX's Network monitor (ShareX.Tools/Tools/NetworkMonitor/NetworkMonitorWindow.axaml): pings
//! public DNS servers every few seconds, shows the connection state, latency cards, a latency
//! chart and the connection changes, which are also written to NetworkMonitor.log. Spec:
//! docs/port/utility-tools-spec.md section 6.

use crate::mainwin::Request;
use crate::sx::Sx;
use crate::tools::Out;
use crate::toolui::{self as tu, CONTROL_H};
use egui::{pos2, vec2, Align2, Color32, CornerRadius, Id, Rect, Sense, Stroke, StrokeKind, Ui};
use lx_core::netmon::{self, Event, Monitor, Sample};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::Arc;
use std::time::Duration;

/// A target: its name and its servers.
type Target = (&'static str, &'static [(&'static str, [u8; 4])]);

/// The targets (NetworkMonitorViewModel.CreateTargets).
const TARGETS: [Target; 4] = [
    ("Automatic (recommended)", &[("Cloudflare", [1, 1, 1, 1]), ("Google DNS", [8, 8, 8, 8]), ("Quad9", [9, 9, 9, 9])]),
    ("Cloudflare (1.1.1.1)", &[("Cloudflare", [1, 1, 1, 1])]),
    ("Google DNS (8.8.8.8)", &[("Google DNS", [8, 8, 8, 8])]),
    ("Quad9 (9.9.9.9)", &[("Quad9", [9, 9, 9, 9])]),
];
const INTERVALS: [(&str, u64); 5] = [("1 s", 1), ("2 s", 2), ("5 s", 5), ("10 s", 10), ("30 s", 30)];
const RANGES: [(&str, Option<i64>); 5] = [("Last 5 minutes", Some(5 * 60_000)), ("Last 15 minutes", Some(15 * 60_000)), ("Last hour", Some(3_600_000)), ("Last 6 hours", Some(6 * 3_600_000)), ("Session", None)];

/// The chart's fixed colours (NetworkMonitorChart.Render).
const CHART_TEXT: Color32 = Color32::from_rgb(142, 148, 158);
const CHART_GRID: Color32 = Color32::from_rgba_unmultiplied_const(142, 148, 158, 55);
const CHART_OK: Color32 = Color32::from_rgb(48, 187, 108);
const CHART_FAIL: Color32 = Color32::from_rgb(235, 78, 78);

/// The log file: LawyerX's logs folder, as ShareX's Logs folder.
pub fn log_path() -> std::path::PathBuf {
    crate::settings::home().join("logs").join("NetworkMonitor.log")
}

fn local(ms: i64) -> crate::clock::Local {
    crate::clock::Local::from_millis(ms).or_else(|| crate::clock::Local::from_millis(0)).unwrap_or_else(crate::clock::Local::now)
}

/// NetworkMonitorEvent.TimestampText: the general date and time ("G", en-US).
pub fn event_time(ms: i64) -> String {
    local(ms).format("%-m/%-d/%Y %-I:%M:%S %p").to_string()
}

/// NetworkMonitorEvent.LogText: "yyyy-MM-dd HH:mm:ss - Connected."
pub fn log_line(e: &Event) -> String {
    format!("{} - {}.", local(e.at_ms).format("%Y-%m-%d %H:%M:%S"), if e.connected { "Connected" } else { "Disconnected" })
}

fn now_ms() -> i64 {
    crate::clock::Local::now().timestamp_millis()
}

enum Msg {
    /// A probe started (the status dot pulses).
    Pinging,
    Sample(Sample),
    Settled(bool, i64),
}

struct Worker {
    stop: Arc<AtomicBool>,
    rx: Receiver<Msg>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// One probe of a target: every server at once, the fastest answer wins
/// (NetworkMonitorProbe.ProbeAsync, two second timeout).
fn probe(target: usize) -> Sample {
    let at_ms = now_ms();
    let handles: Vec<_> = TARGETS[target].1.iter().map(|(_, ip)| {
        let ip = *ip;
        std::thread::spawn(move || lx_platform::os::tools::ping(ip, 2000))
    }).collect();
    let best = handles.into_iter().filter_map(|h| h.join().ok().and_then(Result::ok)).fold(None, |a: Option<f64>, b| Some(a.map_or(b, |a| a.min(b))));
    Sample { at_ms, success: best.is_some(), latency: best }
}

/// MonitorAsync: probe, confirm a loss a second later, wait the interval, again.
fn run(target: Arc<AtomicU64>, interval: Arc<AtomicU64>, stop: Arc<AtomicBool>, tx: Sender<Msg>, ctx: egui::Context, known: Option<bool>) {
    let send = |m: Msg| {
        let ok = tx.send(m).is_ok();
        ctx.request_repaint();
        ok
    };
    let mut connected: Option<bool> = known;
    let sleep = |d: Duration| {
        let end = std::time::Instant::now() + d;
        while std::time::Instant::now() < end && !stop.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(50).min(end - std::time::Instant::now()));
        }
    };
    while !stop.load(Ordering::Relaxed) {
        let t = target.load(Ordering::Relaxed) as usize;
        send(Msg::Pinging);
        let mut s = probe(t);
        if stop.load(Ordering::Relaxed) || !send(Msg::Sample(s)) {
            return;
        }
        if netmon::needs_confirmation(s.success, connected) {
            sleep(Duration::from_secs(1));
            if stop.load(Ordering::Relaxed) {
                return;
            }
            send(Msg::Pinging);
            s = probe(t);
            if !send(Msg::Sample(s)) {
                return;
            }
        }
        connected = Some(s.success);
        send(Msg::Settled(s.success, s.at_ms));
        sleep(Duration::from_secs(interval.load(Ordering::Relaxed)));
    }
}

pub struct NetMonWin {
    monitor: Monitor,
    target: usize,
    interval: usize,
    range: usize,
    worker: Option<Worker>,
    target_shared: Arc<AtomicU64>,
    interval_shared: Arc<AtomicU64>,
    started: bool,
    status: String,
    current: String,
    selected: Option<i64>,
    /// The cards' average and availability, kept until the samples, range or second change.
    summary: Option<((usize, usize, i64), String, String)>,
    ping_at: Option<f64>,
    /// Where connection changes are written (none in tests).
    log: Option<std::path::PathBuf>,
    menus: tu::Menus,
}

impl Default for NetMonWin {
    fn default() -> Self {
        Self {
            monitor: Monitor::default(),
            target: 0,
            interval: 1,
            range: 0,
            worker: None,
            target_shared: Arc::new(AtomicU64::new(0)),
            interval_shared: Arc::new(AtomicU64::new(2)),
            started: false,
            status: "Checking...".into(),
            current: "\u{2014}".into(),
            selected: None,
            summary: None,
            ping_at: None,
            log: Some(log_path()),
            menus: Default::default(),
        }
    }
}

impl NetMonWin {
    fn start(&mut self, ctx: &egui::Context) {
        if self.worker.is_some() {
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = std::sync::mpsc::channel();
        let (t, i, s, c, known) = (self.target_shared.clone(), self.interval_shared.clone(), stop.clone(), ctx.clone(), self.monitor.connected);
        if std::thread::Builder::new().name("lx-netmon".into()).spawn(move || run(t, i, s, tx, c, known)).is_ok() {
            self.worker = Some(Worker { stop, rx });
        }
    }

    /// StopMonitoring: "Paused" only before the first result.
    fn pause(&mut self) {
        self.worker = None;
        if self.monitor.connected.is_none() {
            self.status = "Paused".into();
        }
    }

    fn append_log(&self, e: &Event) {
        let Some(path) = &self.log else { return };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = write!(f, "{}\r\n", log_line(e));
        }
    }

    fn poll(&mut self, now: f64) {
        let Some(w) = &self.worker else { return };
        let msgs: Vec<Msg> = w.rx.try_iter().collect();
        for m in msgs {
            match m {
                Msg::Pinging => self.ping_at = Some(now),
                Msg::Sample(s) => {
                    self.current = match (s.success, s.latency) {
                        (true, Some(l)) => netmon::ms_text(l),
                        _ => "\u{2014}".into(),
                    };
                    self.monitor.add_sample(s);
                }
                Msg::Settled(ok, at) => {
                    if let Some(e) = self.monitor.settle(ok, at) {
                        self.append_log(&e);
                    }
                    self.status = if ok { "Connected." } else { "Disconnected." }.into();
                }
            }
        }
    }

    pub fn show(&mut self, ui: &mut Ui, dark: bool, out: &mut Out) {
        let sx = Sx::of(dark);
        let now = ui.input(|i| i.time);
        if !self.started {
            self.started = true;
            self.start(ui.ctx());
        }
        self.poll(now);
        // The chart's time axis moves; look again every second.
        ui.ctx().request_repaint_after(Duration::from_secs(1));
        let id = Id::NULL.with("network-monitor");
        let full = ui.max_rect();
        let p = ui.painter().clone();
        p.rect_filled(full, 0.0, sx.bg_main);
        let inner = full.shrink(16.0);

        // Status, target, interval, Start / Pause.
        let head = Rect::from_min_size(inner.min, vec2(inner.width(), 13.0 + 17.0 + 3.0 + CONTROL_H + 13.0));
        tu::panel(&p, head, &sx);
        let (x0, x1) = (head.min.x + tu::PANEL_PAD, head.max.x - tu::PANEL_PAD);
        let (top, bottom) = (head.min.y + tu::PANEL_PAD, head.max.y - tu::PANEL_PAD);
        let mid = (top + bottom) / 2.0;
        let dot_c = match self.monitor.connected {
            Some(true) => sx.success,
            Some(false) => sx.error,
            None => sx.text_secondary,
        };
        // The pulse: 0.6 s, down to 0.2 at 35 %, back at 70 %.
        let alpha = match self.ping_at.map(|t| (now - t) / 0.6) {
            Some(f) if f < 0.35 => 1.0 - 0.8 * (f / 0.35),
            Some(f) if f < 0.7 => 0.2 + 0.8 * ((f - 0.35) / 0.35),
            Some(f) if f < 1.0 => 1.0,
            _ => 1.0,
        } as f32;
        if self.ping_at.is_some_and(|t| now - t < 0.6) {
            ui.ctx().request_repaint();
        }
        p.circle_filled(pos2(x0 + 8.0 + 5.5, mid), 5.5, dot_c.gamma_multiply(alpha));
        p.text(pos2(x0 + 8.0 + 11.0 + 6.0 + 14.0, mid), Align2::LEFT_CENTER, &self.status, crate::theme::semibold(18.0), sx.text);
        let running = self.worker.is_some();
        let (icon, text) = if running { ("pause", "Pause") } else { ("play", "Start") };
        let bw = tu::button_w(&p, Some(icon), text) - 1.0;
        let go = Rect::from_min_max(pos2(x1 - bw, bottom - CONTROL_H), pos2(x1, bottom));
        let iv = Rect::from_min_max(pos2(go.min.x - 8.0 - 78.0, bottom - CONTROL_H), pos2(go.min.x - 8.0, bottom));
        let tg = Rect::from_min_max(pos2(iv.min.x - 8.0 - 235.0, bottom - CONTROL_H), pos2(iv.min.x - 8.0, bottom));
        p.text(pos2(tg.min.x, top), Align2::LEFT_TOP, "Target", tu::font(), sx.text_secondary);
        p.text(pos2(iv.min.x, top), Align2::LEFT_TOP, "Check every", tu::font(), sx.text_secondary);
        if tu::combo(ui, &sx, tg, id.with("target"), TARGETS[self.target].0, true).clicked() {
            let names = TARGETS.map(|t| t.0);
            self.menus.open_choices(id, tg, 0, &names, self.target);
        }
        if tu::combo(ui, &sx, iv, id.with("interval"), INTERVALS[self.interval].0, true).clicked() {
            let names = INTERVALS.map(|t| t.0);
            self.menus.open_choices(id, iv, 1, &names, self.interval);
        }
        if button7(ui, &sx, go, id.with(("go", running)), icon, text).clicked() {
            if running {
                self.pause();
            } else {
                self.start(ui.ctx());
            }
        }

        // The cards.
        let range = RANGES[self.range].1;
        let key = (self.monitor.samples.len(), self.range, now_ms() / 1000);
        if self.summary.as_ref().map(|s| s.0) != Some(key) {
            let visible = self.monitor.visible(range, now_ms());
            self.summary = Some((key, netmon::average_text(&visible), netmon::availability_text(&visible)));
        }
        let (avg, avail) = self.summary.as_ref().map(|s| (s.1.clone(), s.2.clone())).unwrap_or_default();
        let cards = Rect::from_min_size(pos2(inner.min.x, head.max.y + 12.0), vec2(inner.width(), 1.0 + 11.0 + 17.0 + 2.0 + 28.0 + 11.0 + 1.0));
        let cw = (cards.width() - 30.0) / 4.0;
        let values = [("Current latency", self.current.clone()), ("Average latency", avg), ("Availability", avail), ("Disconnects", self.monitor.disconnects().to_string())];
        for (i, (label, value)) in values.iter().enumerate() {
            let r = Rect::from_min_size(pos2(cards.min.x + i as f32 * (cw + 10.0), cards.min.y), vec2(cw, cards.height()));
            p.rect_filled(r, CornerRadius::same(6), sx.bg_panel);
            p.rect_stroke(r, CornerRadius::same(6), Stroke::new(1.0, sx.border), StrokeKind::Inside);
            p.text(pos2(r.min.x + 15.0, r.min.y + 12.0), Align2::LEFT_TOP, *label, tu::font(), sx.text_secondary);
            p.text(pos2(r.min.x + 15.0, r.min.y + 12.0 + 17.0 + 2.0), Align2::LEFT_TOP, value, crate::theme::semibold(21.0), sx.text);
        }

        // The chart and the events share the rest, 1 : 1.15.
        let rest_top = cards.max.y + 12.0;
        let rest_h = inner.max.y - rest_top - 12.0;
        let chart_h = rest_h / 2.15;
        let chart = Rect::from_min_size(pos2(inner.min.x, rest_top), vec2(inner.width(), chart_h));
        let events = Rect::from_min_max(pos2(inner.min.x, chart.max.y + 12.0), inner.max);

        tu::panel(&p, chart, &sx);
        let ch = Rect::from_min_size(pos2(chart.min.x + 12.0, chart.min.y + 10.0), vec2(chart.width() - 24.0, CONTROL_H));
        crate::icons::modern(&p, "line-chart", Rect::from_min_size(pos2(ch.min.x, ch.min.y), vec2(13.0, CONTROL_H)), 13.0, sx.accent_icon);
        tu::heading(&p, ch.min.x + 21.0, ch.center().y, "Latency history", &sx);
        let rc = Rect::from_min_max(pos2(ch.max.x - 150.0, ch.min.y), ch.max);
        p.text(pos2(rc.min.x - 8.0, rc.center().y), Align2::RIGHT_CENTER, "Range", tu::font(), sx.text_secondary);
        if tu::combo(ui, &sx, rc, id.with("range"), RANGES[self.range].0, true).clicked() {
            let names = RANGES.map(|t| t.0);
            self.menus.open_choices(id, rc, 2, &names, self.range);
        }
        let plot_area = Rect::from_min_max(pos2(chart.min.x + 1.0 + 10.0, ch.max.y + 10.0), pos2(chart.max.x - 1.0 - 10.0, chart.max.y - 1.0 - 10.0));
        draw_chart(&p.with_clip_rect(chart.shrink(1.0)), plot_area, &self.monitor, range, now_ms());

        tu::panel(&p, events, &sx);
        let eh = Rect::from_min_size(pos2(events.min.x + 12.0, events.min.y + 10.0), vec2(events.width() - 24.0, CONTROL_H));
        crate::icons::modern(&p, "list-restart", Rect::from_min_size(eh.min, vec2(13.0, CONTROL_H)), 13.0, sx.accent_icon);
        tu::heading(&p, eh.min.x + 21.0, eh.center().y, "Connection events", &sx);
        let has = !self.monitor.events.is_empty();
        let mut bx = eh.max.x;
        let mut clicks = Vec::new();
        for (key, icon, text, enabled) in [("open", "file-text", "Open log...", self.log.is_some()), ("clear", "trash", "Clear log", has), ("copy", "copy", "Copy all", has)] {
            let w = tu::button_w(&p, Some(icon), text) - 1.0;
            let r = Rect::from_min_size(pos2(bx - w, eh.min.y), vec2(w, CONTROL_H));
            bx = r.min.x - 8.0;
            let resp = if enabled { button7(ui, &sx, r, id.with(key), icon, text) } else { tu::button(ui, &sx, r, id.with(key), Some(icon), text, false) };
            clicks.push((key, resp.clicked()));
        }
        for (key, clicked) in clicks {
            if !clicked {
                continue;
            }
            match key {
                "copy" => {
                    let text: Vec<String> = self.monitor.events.iter().rev().map(log_line).collect();
                    out.push(Request::CopyText(text.join("\r\n").trim_end().to_string()));
                }
                "clear" => {
                    // ClearLogAsync: the file is emptied, then the list.
                    let ok = match &self.log {
                        Some(path) => path.parent().map(std::fs::create_dir_all).unwrap_or(Ok(())).and_then(|_| std::fs::write(path, b"")).is_ok(),
                        None => true,
                    };
                    if ok {
                        self.monitor.events.clear();
                        self.selected = None;
                    }
                }
                _ => {
                    if let Some(path) = &self.log {
                        if let Some(dir) = path.parent() {
                            let _ = std::fs::create_dir_all(dir);
                        }
                        if !path.exists() {
                            let _ = std::fs::write(path, b"");
                        }
                        out.push(Request::OpenPath(path.to_string_lossy().into_owned()));
                    }
                }
            }
        }
        let bar = Rect::from_min_size(pos2(events.min.x + 1.0, eh.max.y + 10.0), vec2(events.width() - 2.0, 7.0 + 17.0 + 7.0 + 2.0));
        p.rect_filled(bar, 0.0, sx.bg_toolbar);
        p.hline(bar.x_range(), bar.min.y + 0.5, Stroke::new(1.0, sx.border));
        p.hline(bar.x_range(), bar.max.y - 0.5, Stroke::new(1.0, sx.border));
        p.text(pos2(bar.min.x + 10.0, bar.center().y), Align2::LEFT_CENTER, "Date", tu::font(), sx.text_secondary);
        p.text(pos2(bar.min.x + 10.0 + 165.0 + 12.0, bar.center().y), Align2::LEFT_CENTER, "Status", tu::font(), sx.text_secondary);
        let list = Rect::from_min_max(pos2(events.min.x + 1.0, bar.max.y), pos2(events.max.x - 1.0, events.max.y - 1.0));
        if !has {
            let top = list.center().y - (34.0 + 7.0 + 17.0) / 2.0;
            crate::icons::modern(&p, "activity", Rect::from_center_size(pos2(list.center().x, top + 17.0), vec2(34.0, 34.0)), 34.0, sx.text_secondary);
            p.text(pos2(list.center().x, top + 41.0), Align2::CENTER_TOP, "No connection changes recorded yet.", tu::font(), sx.text_secondary);
        } else {
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(list).id_salt(id.with("events")));
            child.set_clip_rect(list.intersect(ui.clip_rect()));
            let mut clicked = None;
            egui::ScrollArea::vertical().id_salt(id.with("events-scroll")).auto_shrink([false, false]).show(&mut child, |ui| {
                for (i, e) in self.monitor.events.iter().enumerate() {
                    let (r, resp) = ui.allocate_exact_size(vec2(list.width(), 8.0 + 17.0 + 8.0 + 1.0), Sense::click());
                    let p = ui.painter();
                    let sel = self.selected == Some(e.at_ms);
                    if sel {
                        p.rect_filled(r, CornerRadius::same(4), sx.accent);
                        p.rect_stroke(r, CornerRadius::same(4), Stroke::new(1.0, sx.accent_border), StrokeKind::Inside);
                    } else if resp.hovered() {
                        p.rect_filled(r, 0.0, sx.control_hover);
                    }
                    p.hline(r.x_range(), r.max.y - 0.5, Stroke::new(1.0, sx.border));
                    let ink = if sel { sx.on_accent } else { sx.text };
                    let status_c = if sel { sx.on_accent } else if e.connected { sx.success } else { sx.error };
                    p.text(pos2(r.min.x + 10.0, r.center().y), Align2::LEFT_CENTER, event_time(e.at_ms), tu::font(), ink);
                    p.text(pos2(r.min.x + 10.0 + 165.0 + 12.0, r.center().y), Align2::LEFT_CENTER, if e.connected { "Connected." } else { "Disconnected." }, crate::theme::semibold(13.0), status_c);
                    if resp.clicked() {
                        clicked = Some(e.at_ms);
                    }
                    let _ = i;
                }
            });
            if clicked.is_some() {
                self.selected = clicked;
            }
        }

        if let Some((tag, i)) = self.menus.show(ui.ctx(), dark) {
            let i = i as usize;
            match tag {
                0 => {
                    self.target = i;
                    self.target_shared.store(i as u64, Ordering::Relaxed);
                }
                1 => {
                    self.interval = i;
                    self.interval_shared.store(INTERVALS[i].1, Ordering::Relaxed);
                }
                _ => self.range = i,
            }
        }
    }
}

/// A button whose icon and text are 7 apart (the Network monitor's own buttons).
fn button7(ui: &mut Ui, sx: &Sx, r: Rect, id: Id, icon: &str, text: &str) -> egui::Response {
    let resp = ui.interact(r, id, Sense::click());
    let p = ui.painter();
    p.rect_filled(r, CornerRadius::same(4), if resp.hovered() { sx.control_hover } else { sx.control });
    p.rect_stroke(r, CornerRadius::same(4), Stroke::new(1.0, sx.border), StrokeKind::Inside);
    let tw = tu::text_w(p, text, tu::font());
    let x = r.center().x - (13.0 + 7.0 + tw) / 2.0;
    crate::icons::modern(p, icon, Rect::from_min_size(pos2(x, r.min.y), vec2(13.0, r.height())), 13.0, sx.text);
    p.text(pos2(x + 20.0, r.center().y), Align2::LEFT_CENTER, text, tu::font(), sx.text);
    resp
}

/// NetworkMonitorChart.Render.
fn draw_chart(p: &egui::Painter, area: Rect, m: &Monitor, range: Option<i64>, now: i64) {
    if area.width() < 120.0 || area.height() < 80.0 {
        return;
    }
    let plot = Rect::from_min_size(pos2(area.min.x + 52.0, area.min.y + 12.0), vec2((area.width() - 64.0).max(1.0), (area.height() - 42.0).max(1.0)));
    let first = m.samples.first().map(|s| s.at_ms);
    let start0 = match range {
        Some(r) => now - r,
        None => first.unwrap_or(now - 60_000),
    };
    let lo = m.samples.partition_point(|s| s.at_ms < start0);
    let hi = m.samples.partition_point(|s| s.at_ms <= now);
    let visible: &[Sample] = &m.samples[lo..hi.max(lo)];
    let small = egui::FontId::proportional(11.0);
    if visible.is_empty() {
        p.text(plot.center(), Align2::CENTER_CENTER, "No latency samples yet.", egui::FontId::proportional(12.0), CHART_TEXT);
        return;
    }
    let (start, end) = netmon::chart_span(range, first, now);
    let max = netmon::chart_max(visible);
    for i in 0..=4 {
        let ratio = i as f32 / 4.0;
        let y = plot.max.y - plot.height() * ratio;
        p.hline(plot.x_range(), y, Stroke::new(1.0, CHART_GRID));
        p.text(pos2(area.min.x + 2.0, y - 7.0), Align2::LEFT_TOP, netmon::ms_text(max * ratio as f64), small.clone(), CHART_TEXT);
    }
    let t = |ms: i64| local(ms).format("%-I:%M %p").to_string();
    p.text(pos2(plot.min.x, plot.max.y + 8.0), Align2::LEFT_TOP, t(start), small.clone(), CHART_TEXT);
    p.text(pos2(plot.center().x, plot.max.y + 8.0), Align2::CENTER_TOP, t(start + (end - start) / 2), small.clone(), CHART_TEXT);
    p.text(pos2(plot.max.x, plot.max.y + 8.0), Align2::RIGHT_TOP, t(end), small, CHART_TEXT);
    let mut prev: Option<(egui::Pos2, bool)> = None;
    let last = visible.len() - 1;
    for (i, s) in visible.iter().enumerate() {
        let xr = ((s.at_ms - start) as f64 / (end - start).max(1) as f64).clamp(0.0, 1.0) as f32;
        let x = plot.min.x + plot.width() * xr;
        let ok = s.success && s.latency.is_some();
        let y = if ok { plot.max.y - plot.height() * (s.latency.unwrap_or(0.0) / max).clamp(0.0, 1.0) as f32 } else { plot.max.y };
        let pt = pos2(x, y);
        if let Some((pp, pok)) = prev {
            // Many samples to a point: skip the ones that would not show.
            if pt.x - pp.x < 1.0 && pok == ok && i != last {
                continue;
            }
            p.line_segment([pp, pt], Stroke::new(2.0, if pok && ok { CHART_OK } else { CHART_FAIL }));
        }
        prev = Some((pt, ok));
    }
}

#[cfg(test)]
impl NetMonWin {
    /// A monitor with a made-up history and no probing, for the screenshots.
    pub fn sample(samples: Vec<Sample>, events: Vec<Event>, connected: Option<bool>) -> Self {
        let monitor = Monitor { samples, events, connected };
        let status = match connected {
            Some(true) => "Connected.",
            Some(false) => "Disconnected.",
            None => "Checking...",
        };
        Self { monitor, started: true, status: status.into(), current: "14 ms".into(), log: None, ..Default::default() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_lines_read_like_sharex() {
        let at = crate::clock::Local::now().timestamp_millis();
        let l = log_line(&Event { at_ms: at, connected: false });
        assert!(l.ends_with(" - Disconnected."), "{l}");
        assert_eq!(l.len(), "yyyy-MM-dd HH:mm:ss".len() + " - Disconnected.".len());
        assert!(event_time(at).contains('/') && (event_time(at).ends_with("AM") || event_time(at).ends_with("PM")));
    }
}
