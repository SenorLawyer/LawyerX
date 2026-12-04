//! ShareX's Stats window (ShareX.HistoryLib/Views/StatsWindow.axaml, StatsCharts.cs): the
//! history counted as a total split by kind, today / past 7 days / streak / busiest day, a
//! calendar of every day, the time of day, the day of the week, top apps, destinations and file
//! types. Refresh counts again; Share takes a picture of the page and runs the after capture
//! tasks on it. Spec: docs/port/common-dialogs-spec.md section 8.

use crate::dlgui::{self, Style};
use crate::menus::{self, Entry as MenuEntry, Popup};
use crate::stats::{self, Filter, Kind, Stats, Tally};
use crate::sx::Sx;
use crate::theme;
use crate::clock::{Duration, NaiveDate};
use egui::{pos2, vec2, Align2, Color32, CornerRadius, FontId, Id, Pos2, Rect, Sense, Stroke, StrokeKind};

pub const SIZE: (f32, f32) = (1060.0, 900.0);
pub const MIN: (f32, f32) = (720.0, 480.0);

#[derive(Clone, Debug, PartialEq)]
pub enum StatsRequest {
    /// Read the whole history (and count it).
    Load,
    /// Picture the page (`StatsWin::snapshot`) and run the after capture tasks on it.
    Share,
    Close,
}

/// StatsPalette: the accent and two other hues for the series, their peaks, and the five-step
/// ramp of the calendar.
struct Palette {
    series: [Color32; 3],
    peak: [Color32; 3],
    ramp: [Color32; 5],
}

fn hue(c: Color32) -> (f32, f32, f32) {
    let (r, g, b) = (c.r() as f32 / 255.0, c.g() as f32 / 255.0, c.b() as f32 / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let h = if d == 0.0 {
        0.0
    } else if max == r {
        60.0 * (((g - b) / d) % 6.0)
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    ((h + 360.0) % 360.0, if max == 0.0 { 0.0 } else { d / max }, max)
}

fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round_ties_even() as u8;
    Color32::from_rgb(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()))
}

impl Palette {
    fn of(sx: &Sx) -> Self {
        let dark = sx.dark;
        let accent = sx.accent_border;
        let hex = |v: u32| Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8);
        let candidates: Vec<Color32> = if dark { [0xD95926, 0x199E70, 0x9085E9, 0xD55181, 0xC98500] } else { [0xEB6834, 0x1BAF7A, 0x6250D6, 0xE87BA4, 0xEDA100] }.into_iter().map(hex).collect();
        let (ah, as_, av) = hue(accent);
        let has_hue = as_ > 0.2 && av > 0.2;
        let dist = |a: f32, b: f32| {
            let d = (a - b).abs() % 360.0;
            if d > 180.0 { 360.0 - d } else { d }
        };
        let mut picked: Vec<Color32> = candidates.iter().copied().filter(|c| !has_hue || dist(hue(*c).0, ah) >= 45.0).take(2).collect();
        if picked.len() < 2 {
            picked = candidates[..2].to_vec();
        }
        let peak = |c: Color32| if dark { mix(c, Color32::WHITE, 0.45) } else { mix(c, Color32::BLACK, 0.35) };
        let series = [accent, picked[0], picked[1]];
        let empty = if dark { hex(0x313131) } else { hex(0xEBEBEF) };
        Palette {
            series,
            peak: series.map(peak),
            ramp: [empty, mix(empty, accent, if dark { 0.38 } else { 0.3 }), mix(empty, accent, if dark { 0.66 } else { 0.6 }), accent, peak(accent)],
        }
    }

    fn kind(&self, k: Kind, peak: bool) -> Color32 {
        let i = match k {
            Kind::Image => 0,
            Kind::Recording => 1,
            Kind::Other => 2,
        };
        if peak { self.peak[i] } else { self.series[i] }
    }
}

/// The calendar's layout (StatsCalendar.CreateLayoutCore): its runs (one per year, or the
/// past year), where the cells start, the cell step and the level thresholds.
struct Calendar {
    runs: Vec<(Option<String>, NaiveDate, NaiveDate, NaiveDate)>,
    left: f32,
    step: f32,
    steps: [i64; 3],
}

const CAL_GAP: f32 = 3.0;
const MONTH_ROW: f32 = 18.0;
const RUN_GAP: f32 = 14.0;

fn calendar(s: &Stats, span: i32, width: f32) -> Option<Calendar> {
    let first = s.first_day?;
    if width <= 0.0 {
        return None;
    }
    let today = s.today;
    let left = if span == stats::ALL_YEARS { 40.0 } else { 32.0 };
    let room = width - left + CAL_GAP;
    let mut runs = Vec::new();
    let step;
    if span == stats::PAST_YEAR {
        let weeks = ((room / 11.0) as i64).clamp(1, 53);
        step = (room / weeks as f32).min(20.0);
        let ws = s.week_start(today) - Duration::days(7 * (weeks - 1));
        runs.push((None, ws, ws, today));
    } else {
        step = (room / 54.0).clamp(6.0, 20.0);
        let years: Vec<i32> = if span == stats::ALL_YEARS { (first.year()..=today.year()).rev().collect() } else { vec![span] };
        for y in years {
            let from = NaiveDate::from_ymd_opt(y, 1, 1)?;
            let to = NaiveDate::from_ymd_opt(y, 12, 31)?.min(today);
            runs.push(((span == stats::ALL_YEARS).then(|| y.to_string()), s.week_start(from), from, to));
        }
    }
    let mut busy: Vec<i64> = runs.iter().flat_map(|(_, _, from, to)| s.daily.range(*from..=*to).map(|(_, t)| t.total()).filter(|c| *c > 0)).collect();
    busy.sort();
    let steps = if busy.is_empty() { [0, 0, 0] } else { [busy[(busy.len() - 1) / 4], busy[(busy.len() - 1) / 2], busy[(busy.len() - 1) * 3 / 4]] };
    Some(Calendar { runs, left, step, steps })
}

impl Calendar {
    fn height(&self) -> f32 {
        let n = self.runs.len() as f32;
        n * (MONTH_ROW + 7.0 * self.step - CAL_GAP) + (n - 1.0) * RUN_GAP
    }

    fn level(&self, count: i64) -> usize {
        match count {
            c if c <= 0 => 0,
            c if c <= self.steps[0] => 1,
            c if c <= self.steps[1] => 2,
            c if c <= self.steps[2] => 3,
            _ => 4,
        }
    }
}

/// StatsHourChart.GetScale: a round step and the top of the axis.
fn scale(max: i64) -> (f64, f64) {
    if max <= 0 {
        return (1.0, 1.0);
    }
    let rough = max as f64 / 2.0;
    let mag = 10f64.powf(rough.log10().floor());
    let n = rough / mag;
    let step = ((if n <= 1.0 { 1.0 } else if n <= 2.0 { 2.0 } else if n <= 5.0 { 5.0 } else { 10.0 }) * mag).max(1.0);
    (step, (max as f64 / step).ceil() * step)
}

pub struct StatsWin {
    pub stats: Option<Stats>,
    pub loading: bool,
    spans: Vec<i32>,
    span: usize,
    filter: Filter,
    menu: Option<Popup>,
    pub requests: Vec<StatsRequest>,
    content_h: f32,
}

impl Default for StatsWin {
    fn default() -> Self {
        Self { stats: None, loading: true, spans: vec![stats::PAST_YEAR], span: 0, filter: Filter::All, menu: None, requests: vec![StatsRequest::Load], content_h: 600.0 }
    }
}

struct Fonts {
    title: FontId,
    section: FontId,
    hint: FontId,
    value: FontId,
    total: FontId,
    text: FontId,
    semi: FontId,
}

impl StatsWin {
    /// The counted history arrived (SW.cs:162-191): the calendar's spans follow its years.
    pub fn set(&mut self, s: Stats) {
        let selected = self.spans.get(self.span).copied().unwrap_or(stats::PAST_YEAR);
        let first_year = s.first_day.map(|d| d.year()).unwrap_or(s.today.year());
        self.spans = vec![stats::PAST_YEAR];
        if first_year < s.today.year() {
            self.spans.push(stats::ALL_YEARS);
            self.spans.extend((first_year..=s.today.year()).rev());
        }
        self.span = self.spans.iter().position(|x| *x == selected).unwrap_or(0);
        self.stats = Some(s);
        self.loading = false;
    }

    fn has_items(&self) -> bool {
        self.stats.as_ref().is_some_and(|s| s.total.total() > 0 && s.first_day.is_some())
    }

    /// How tall the whole page is at this width (for the Share picture).
    pub fn page_height(&self) -> f32 {
        self.content_h
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, dark: bool) {
        let sx = Sx::of(dark);
        let full = ui.max_rect();
        ui.painter().rect_filled(full, 0.0, sx.bg_main);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(full));
        let mut h = self.content_h;
        egui::ScrollArea::vertical().id_salt("stats-scroll").auto_shrink([false, false]).show(&mut child, |ui| {
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), self.content_h), Sense::hover());
            h = self.page(ui, r.min, r.width(), &sx, false);
        });
        self.content_h = h;
        if let Some(popup) = self.menu.as_mut() {
            match menus::show(ui.ctx(), popup, dark) {
                menus::Outcome::Open => {}
                menus::Outcome::Dismissed => self.menu = None,
                menus::Outcome::Chose(a) => {
                    self.menu = None;
                    self.span = (a as usize).min(self.spans.len() - 1);
                }
            }
        } else if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.requests.push(StatsRequest::Close);
        }
    }

    /// The whole page for the Share picture: everything, also what is scrolled out of view,
    /// without the buttons in the title (SW.cs:105-124).
    pub fn snapshot(&mut self, ui: &mut egui::Ui, dark: bool) {
        let sx = Sx::of(dark);
        let full = ui.max_rect();
        ui.painter().rect_filled(full, 0.0, sx.bg_main);
        self.page(ui, full.min, full.width(), &sx, true);
    }

    /// Draws the page from `at`, `width` wide; returns its height. `snapshot` draws it for the
    /// picture: no buttons, no hover.
    fn page(&mut self, ui: &mut egui::Ui, at: Pos2, width: f32, sx: &Sx, snapshot: bool) -> f32 {
        let p = ui.painter().clone();
        let ctx = ui.ctx().clone();
        let f = Fonts { title: theme::semibold(24.0), section: theme::semibold(15.0), hint: theme::ui(12.0), value: theme::semibold(26.0), total: theme::semibold(32.0), text: theme::ui(13.0), semi: theme::semibold(13.0) };
        let rh = |font: &FontId| ctx.fonts_mut(|x| x.row_height(font));
        let tw = |t: &str, font: &FontId| dlgui::text_w(&ctx, t, font);
        let pal = Palette::of(sx);
        let muted = sx.text.gamma_multiply(0.62);
        let pad = 24.0;
        let x0 = at.x + pad;
        let w = width - 2.0 * pad;
        let mut y = at.y + pad;
        let card = |r: Rect| {
            p.rect_filled(r, CornerRadius::same(6), sx.bg_panel);
            p.rect_stroke(r, CornerRadius::same(6), Stroke::new(1.0, sx.border), StrokeKind::Inside);
        };
        let hover_at = if snapshot { None } else { ui.input(|i| i.pointer.hover_pos()) };

        // Title: icon, "Stats", the subtitle, Refresh and Share.
        let title_h = rh(&f.title).max(40.0);
        let cy = y + title_h / 2.0;
        crate::icons::modern(&p, "bar-chart", Rect::from_center_size(pos2(x0 + 11.0, cy), vec2(22.0, 22.0)), 22.0, sx.accent_icon);
        p.text(pos2(x0 + 22.0 + 9.0, cy), Align2::LEFT_CENTER, "Stats", f.title.clone(), sx.accent_text);
        let mut sub_x = x0 + 22.0 + 9.0 + tw("Stats", &f.title) + 9.0 + 6.0;
        let s = self.stats.clone();
        let subtitle = s.as_ref().and_then(|s| s.first_day.map(|d| format!("Counting since {} · {}", stats::date(d), stats::days(s.days_counted())))).unwrap_or_default();
        // The buttons (default style: 40 high, padding 10,6; icon and text 8 apart).
        let btn_w = |label: &str| 10.0 + 16.0 + 8.0 + tw(label, &f.text) + 10.0 + 2.0;
        let share_r = Rect::from_min_size(pos2(x0 + w - btn_w("Share"), cy - 20.0), vec2(btn_w("Share"), 40.0));
        let refresh_r = Rect::from_min_size(pos2(share_r.min.x - 6.0 - btn_w("Refresh"), cy - 20.0), vec2(btn_w("Refresh"), 40.0));
        if !snapshot {
            for (r, icon, label, enabled, id) in [(refresh_r, "refresh", "Refresh", !self.loading, "st-refresh"), (share_r, "share", "Share", self.has_items(), "st-share")] {
                let resp = ui.interact(r, Id::NULL.with(id), if enabled { Sense::click() } else { Sense::hover() });
                dlgui::paint_button(&p, sx, r, Style::Normal, enabled, resp.hovered(), false);
                let ink = if enabled { sx.text } else { sx.text.gamma_multiply(0.35) };
                crate::icons::modern(&p, icon, Rect::from_min_size(pos2(r.min.x + 11.0, r.center().y - 8.0), vec2(16.0, 16.0)), 16.0, ink);
                p.text(pos2(r.min.x + 11.0 + 16.0 + 8.0, r.center().y), Align2::LEFT_CENTER, label, f.text.clone(), ink);
                let resp = if label == "Share" { resp.on_hover_text("Take a picture of these stats and run your after capture tasks on it.") } else { resp };
                if resp.clicked() {
                    if label == "Refresh" {
                        self.loading = true;
                        self.requests.push(StatsRequest::Load);
                    } else {
                        self.requests.push(StatsRequest::Share);
                    }
                }
            }
        }
        let sub_w = (refresh_r.min.x - 9.0 - sub_x).max(0.0);
        p.text(pos2(sub_x, cy + 2.0), Align2::LEFT_CENTER, crate::mainwin::truncate(&p, &subtitle, f.hint.clone(), sub_w), f.hint.clone(), sx.text_secondary);
        sub_x += 0.0;
        let _ = sub_x;
        y += title_h + 14.0;

        let Some(s) = s.filter(|_| self.has_items()) else {
            // StatusPanel: calculating, or nothing yet.
            let text = if self.loading && self.stats.is_none() { "Calculating statistics..." } else { "Nothing to count yet. Captures and uploads show up here once they are saved to history." };
            let g = p.layout(text.to_string(), f.hint.clone(), sx.text_secondary, w - 50.0);
            let r = Rect::from_min_size(pos2(x0, y), vec2(w, g.size().y + 50.0));
            card(r);
            p.galley(pos2(r.center().x - g.size().x / 2.0, r.min.y + 25.0), g, sx.text_secondary);
            return r.max.y + pad - at.y;
        };

        let section_h = rh(&f.section);
        let hint_h = rh(&f.hint);

        // Total.
        {
            let left_h = section_h + 3.0 + rh(&f.total) + hint_h;
            let legend_h = rh(&f.text);
            let right_h = 10.0 + 12.0 + legend_h;
            let r = Rect::from_min_size(pos2(x0, y), vec2(w, 13.0 + left_h.max(right_h) + 13.0));
            card(r);
            let ix = r.min.x + 13.0;
            let mut ly = r.min.y + 13.0;
            p.text(pos2(ix, ly), Align2::LEFT_TOP, "Total", f.section.clone(), sx.text);
            ly += section_h + 3.0;
            let total = stats::number(s.total.total());
            p.text(pos2(ix, ly), Align2::LEFT_TOP, &total, f.total.clone(), sx.text);
            ly += rh(&f.total);
            let rate = stats::rate(s.total.total(), s.days_counted());
            p.text(pos2(ix, ly), Align2::LEFT_TOP, &rate, f.hint.clone(), sx.text_secondary);
            let left_w = tw("Total", &f.section).max(tw(&total, &f.total)).max(tw(&rate, &f.hint));
            let rx = ix + left_w + 32.0;
            let rw = r.max.x - 13.0 - rx;
            let ry = r.min.y + 13.0 + (left_h.max(right_h) - right_h) / 2.0;
            let bar = Rect::from_min_size(pos2(rx, ry), vec2(rw, 10.0));
            self.split_bar(ui, &p, bar, &s.total, &pal, hover_at);
            let mut lx = rx;
            let ly = bar.max.y + 12.0 + legend_h / 2.0;
            for (k, count) in [(Kind::Image, s.total.images), (Kind::Recording, s.total.recordings), (Kind::Other, s.total.other)] {
                p.rect_filled(Rect::from_min_size(pos2(lx, ly - 5.0), vec2(10.0, 10.0)), CornerRadius::same(2), pal.kind(k, false));
                lx += 10.0 + 7.0;
                let name = stats::series_name(k);
                p.text(pos2(lx, ly), Align2::LEFT_CENTER, name, f.text.clone(), sx.text);
                lx += tw(name, &f.text) + 7.0;
                let n = stats::number(count);
                p.text(pos2(lx, ly), Align2::LEFT_CENTER, &n, f.semi.clone(), sx.text);
                lx += tw(&n, &f.semi) + 7.0;
                let sh = stats::share(count, s.total.total());
                p.text(pos2(lx, ly), Align2::LEFT_CENTER, &sh, f.hint.clone(), sx.text_secondary);
                lx += tw(&sh, &f.hint) + 22.0;
            }
            y = r.max.y + 8.0;
        }

        // Highlights: Today, Past 7 days, Streak, Busiest day.
        {
            let cw = (w - 3.0 * 8.0) / 4.0;
            let h = 13.0 + section_h + 3.0 + rh(&f.value) + hint_h + 13.0;
            let week_change = (s.previous7 > 0).then(|| {
                let change = (s.past7 - s.previous7) as f64 * 100.0 / s.previous7 as f64;
                (change >= 0.0, format!("{} {}%", if change >= 0.0 { "▲" } else { "▼" }, change.abs().round()))
            });
            let week_note = match (&week_change, s.past7) {
                (Some(_), _) => "vs previous 7 days".to_string(),
                (None, 0) => "none the 7 days before either".to_string(),
                (None, _) => "none in the 7 days before".to_string(),
            };
            let streak_note = if s.longest <= 0 {
                String::new()
            } else if s.streak >= s.longest {
                "your longest yet".into()
            } else {
                format!("longest {} to {}", stats::number(s.longest), s.longest_end.map(stats::date).unwrap_or_default())
            };
            let (busy_value, busy_note) = match s.busiest {
                Some(d) => (stats::number(s.busiest_count), stats::date_with_day(d)),
                None => ("—".to_string(), "nothing yet".to_string()),
            };
            let cards = [
                ("Today", stats::number(s.today_tally.total()), None, stats::tally_summary(&s.today_tally)),
                ("Past 7 days", stats::number(s.past7), week_change, week_note),
                ("Streak", stats::days(s.streak), None, streak_note),
                ("Busiest day", busy_value, None, busy_note),
            ];
            for (i, (title, value, change, note)) in cards.into_iter().enumerate() {
                let r = Rect::from_min_size(pos2(x0 + i as f32 * (cw + 8.0), y), vec2(cw, h));
                card(r);
                let ix = r.min.x + 13.0;
                let mut cy = r.min.y + 13.0;
                p.text(pos2(ix, cy), Align2::LEFT_TOP, title, f.section.clone(), sx.text);
                cy += section_h + 3.0;
                p.text(pos2(ix, cy), Align2::LEFT_TOP, value, f.value.clone(), sx.text);
                cy += rh(&f.value);
                let mut nx = ix;
                if let Some((up, text)) = change {
                    let font = theme::semibold(12.0);
                    p.text(pos2(nx, cy), Align2::LEFT_TOP, &text, font.clone(), if up { sx.success } else { sx.error });
                    nx += tw(&text, &font) + 5.0;
                }
                p.text(pos2(nx, cy), Align2::LEFT_TOP, crate::mainwin::truncate(&p, &note, f.hint.clone(), r.max.x - 13.0 - nx), f.hint.clone(), sx.text_secondary);
            }
            y += h + 8.0;
        }

        // Every day: the calendar.
        {
            let span = self.spans.get(self.span).copied().unwrap_or(stats::PAST_YEAR);
            let inner_w = w - 26.0;
            let cal = calendar(&s, span, inner_w);
            let header_h = section_h.max(if self.spans.len() > 1 { 32.0 } else { 0.0 });
            let cal_h = cal.as_ref().map(Calendar::height).unwrap_or(0.0);
            let r = Rect::from_min_size(pos2(x0, y), vec2(w, 13.0 + header_h + 10.0 + cal_h + 13.0));
            card(r);
            let ix = r.min.x + 13.0;
            let hy = r.min.y + 13.0;
            p.text(pos2(ix, hy), Align2::LEFT_TOP, "Every day", f.section.clone(), sx.text);
            let note = stats::range(&s, span).map(|(from, to)| format!("{} of {} active", stats::number(s.count_days(from, to, |t| t.total() > 0)), stats::days((to - from).num_days().max(0) + 1))).unwrap_or_default();
            p.text(pos2(ix + tw("Every day", &f.section) + 10.0, hy + section_h / 2.0), Align2::LEFT_CENTER, &note, f.hint.clone(), sx.text_secondary);
            let mut rx = r.max.x - 13.0;
            if self.spans.len() > 1 {
                let names: Vec<String> = self.spans.iter().map(|x| match *x {
                    stats::PAST_YEAR => "Past year".to_string(),
                    stats::ALL_YEARS => "All years".to_string(),
                    y => y.to_string(),
                }).collect();
                let cw = names.iter().map(|n| tw(n, &f.text)).fold(0.0, f32::max).max(140.0 - 40.0) + 8.0 + 12.0 + 20.0;
                let combo = Rect::from_min_size(pos2(rx - cw, hy + header_h / 2.0 - 16.0), vec2(cw, 32.0));
                rx = combo.min.x - 12.0;
                let resp = if snapshot { None } else { Some(ui.interact(combo, Id::NULL.with("st-span"), Sense::click())) };
                dlgui::paint_button(&p, sx, combo, Style::Normal, true, resp.as_ref().is_some_and(|r| r.hovered()), false);
                p.text(pos2(combo.min.x + 9.0, combo.center().y), Align2::LEFT_CENTER, &names[self.span], f.text.clone(), sx.text);
                crate::icons::modern(&p, "chevron-down", Rect::from_center_size(pos2(combo.max.x - 16.0, combo.center().y), vec2(12.0, 12.0)), 12.0, sx.text);
                if resp.is_some_and(|r| r.clicked()) {
                    let entries = names.iter().enumerate().map(|(i, n)| MenuEntry::Item { icon: None, label: n.clone(), shortcut: String::new(), checked: Some(i == self.span), enabled: true, action: i as u32 }).collect();
                    self.menu = Some(Popup::new(Id::NULL.with("st-span-menu"), combo.left_bottom(), entries));
                }
            }
            // Less [ramp] More.
            let small = theme::ui(11.0);
            let more_w = tw("More", &small);
            let ramp_w = 5.0 * 10.0 + 4.0 * 3.0;
            let ly = hy + header_h / 2.0;
            p.text(pos2(rx, ly), Align2::RIGHT_CENTER, "More", small.clone(), sx.text_secondary);
            let ramp_x = rx - more_w - 6.0 - ramp_w;
            for (i, c) in pal.ramp.iter().enumerate() {
                p.rect_filled(Rect::from_min_size(pos2(ramp_x + i as f32 * 13.0, ly - 5.0), vec2(10.0, 10.0)), CornerRadius::same(2), *c);
            }
            p.text(pos2(ramp_x - 6.0, ly), Align2::RIGHT_CENTER, "Less", small, sx.text_secondary);
            if let Some(cal) = cal {
                let top = hy + header_h + 10.0;
                self.draw_calendar(ui, &p, &cal, &s, pos2(ix, top), inner_w, &pal, sx, hover_at);
            }
            y = r.max.y + 8.0;
        }

        // Time of day.
        {
            let header_h = section_h.max(32.0);
            let r = Rect::from_min_size(pos2(x0, y), vec2(w, 13.0 + header_h + 10.0 + 230.0 + 13.0));
            card(r);
            let ix = r.min.x + 13.0;
            let hy = r.min.y + 13.0;
            p.text(pos2(ix, hy), Align2::LEFT_TOP, "Time of day", f.section.clone(), sx.text);
            let note = s.peak_hour(self.filter).map(|h| format!("busiest {}", stats::hour_span(h))).unwrap_or_default();
            p.text(pos2(ix + tw("Time of day", &f.section) + 10.0, hy + section_h / 2.0), Align2::LEFT_CENTER, &note, f.hint.clone(), sx.text_secondary);
            let mut bx = r.max.x - 13.0;
            for (filter, label) in [(Filter::Recordings, "Recordings"), (Filter::Images, "Images"), (Filter::All, "All")] {
                let bw = tw(label, &f.text) + 24.0 + 2.0;
                let b = Rect::from_min_size(pos2(bx - bw, hy + header_h / 2.0 - 16.0), vec2(bw, 32.0));
                bx = b.min.x - 6.0;
                let active = self.filter == filter;
                let resp = if snapshot { None } else { Some(ui.interact(b, Id::NULL.with(("st-filter", label)), Sense::click())) };
                dlgui::paint_button(&p, sx, b, if active { Style::Primary } else { Style::Normal }, true, resp.as_ref().is_some_and(|r| r.hovered()), false);
                p.text(b.center(), Align2::CENTER_CENTER, label, f.text.clone(), if active { sx.on_accent } else { sx.text });
                if resp.is_some_and(|r| r.clicked()) {
                    self.filter = filter;
                }
            }
            let chart = Rect::from_min_size(pos2(ix, hy + header_h + 10.0), vec2(w - 26.0, 230.0));
            self.hour_chart(ui, &p, chart, &s, &pal, sx, muted, hover_at);
            y = r.max.y + 8.0;
        }

        // Day of the week | Top apps captured; Destinations | File types.
        let row_h = 26.0;
        let list_h = |n: usize| if n == 0 { hint_h } else { n as f32 * row_h };
        let half = (w - 8.0) / 2.0;
        let weekday_rows: Vec<(String, f64, String, String, bool)> = {
            let total: i64 = s.weekdays.iter().map(Tally::total).sum();
            let max = s.weekdays.iter().map(Tally::total).max().unwrap_or(0);
            let peak = (max > 0).then(|| s.weekdays.iter().position(|t| t.total() == max)).flatten();
            const SHORT: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
            const LONG: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
            (0..7)
                .map(|i| {
                    let d = (s.first_dow as usize + i) % 7;
                    let t = &s.weekdays[d];
                    (SHORT[d].to_string(), if max > 0 { t.total() as f64 / max as f64 } else { 0.0 }, stats::share(t.total(), total), stats::tally_tooltip(LONG[d], t), Some(d) == peak)
                })
                .collect()
        };
        let weekday_note = {
            let max = s.weekdays.iter().map(Tally::total).max().unwrap_or(0);
            const LONG: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
            (max > 0).then(|| s.weekdays.iter().position(|t| t.total() == max)).flatten().map(|d| format!("busiest on {}", LONG[d])).unwrap_or_default()
        };
        let entries = |list: &[(String, i64)]| -> Vec<(String, f64, String, String, bool)> {
            let total: i64 = list.iter().map(|e| e.1).sum();
            let max = list.iter().map(|e| e.1).max().unwrap_or(0);
            list.iter()
                .map(|(name, count)| {
                    let name = if name.is_empty() { "Other".to_string() } else { name.clone() };
                    let sh = stats::share(*count, total);
                    let tip = format!("{name}: {} ({sh})", stats::number(*count));
                    (name, if max > 0 { *count as f64 / max as f64 } else { 0.0 }, sh, tip, false)
                })
                .collect()
        };
        let pairs = [
            [("Day of the week", weekday_note, weekday_rows, 44.0), ("Top apps captured", String::new(), entries(&s.apps), 150.0)],
            [("Destinations", String::new(), entries(&s.destinations), 150.0), ("File types", String::new(), entries(&s.file_types), 150.0)],
        ];
        for (pi, pair) in pairs.iter().enumerate() {
            let h = 13.0 + section_h + 10.0 + pair.iter().map(|c| list_h(c.2.len())).fold(0.0, f32::max) + 13.0;
            for (ci, (title, note, rows, label_w)) in pair.iter().enumerate() {
                let r = Rect::from_min_size(pos2(x0 + ci as f32 * (half + 8.0), y), vec2(half, h));
                card(r);
                let ix = r.min.x + 13.0;
                let hy = r.min.y + 13.0;
                p.text(pos2(ix, hy), Align2::LEFT_TOP, *title, f.section.clone(), sx.text);
                p.text(pos2(ix + tw(title, &f.section) + 10.0, hy + section_h / 2.0), Align2::LEFT_CENTER, crate::mainwin::truncate(&p, note, f.hint.clone(), r.max.x - 13.0 - ix - tw(title, &f.section) - 10.0), f.hint.clone(), sx.text_secondary);
                let mut ry = hy + section_h + 10.0;
                if rows.is_empty() {
                    p.text(pos2(ix, ry), Align2::LEFT_TOP, "No data yet", f.hint.clone(), sx.text_secondary);
                }
                for (ri, (label, frac, value, tip, peak)) in rows.iter().enumerate() {
                    let row = Rect::from_min_size(pos2(ix, ry), vec2(r.width() - 26.0, row_h));
                    if hover_at.is_some_and(|h| row.contains(h)) {
                        p.rect_filled(row, CornerRadius::same(4), sx.control_hover);
                        let _ = ui.interact(row, Id::NULL.with(("st-row", pi, ci, ri)), Sense::hover()).on_hover_text(tip);
                    }
                    let inner = row.shrink2(vec2(4.0, 0.0));
                    let font = if *peak { f.semi.clone() } else { f.text.clone() };
                    p.text(pos2(inner.min.x, inner.center().y), Align2::LEFT_CENTER, crate::mainwin::truncate(&p, label, font.clone(), *label_w), font, sx.text);
                    let vw = tw(value, &f.hint).max(44.0);
                    p.text(pos2(inner.max.x, inner.center().y), Align2::RIGHT_CENTER, value, f.hint.clone(), sx.text_secondary);
                    let meter = Rect::from_min_max(pos2(inner.min.x + label_w + 10.0, inner.center().y - 5.0), pos2(inner.max.x - vw - 10.0, inner.center().y + 5.0));
                    if meter.width() > 0.0 {
                        p.rect_filled(meter, CornerRadius::same(3), pal.ramp[0]);
                        let fr = frac.clamp(0.0, 1.0) as f32;
                        if fr > 0.0 {
                            p.rect_filled(Rect::from_min_size(meter.min, vec2((meter.width() * fr).max(meter.height() / 2.0), meter.height())), CornerRadius::same(3), pal.kind(Kind::Image, *peak));
                        }
                    }
                    ry += row_h;
                }
            }
            y += h + if pi == 0 { 8.0 } else { 0.0 };
        }
        y + pad - at.y
    }

    /// StatsSplitBar: images, recordings and other files side by side, each at least 4 px, 2 apart.
    fn split_bar(&self, ui: &egui::Ui, p: &egui::Painter, r: Rect, t: &Tally, pal: &Palette, hover: Option<Pos2>) {
        if t.total() == 0 {
            p.rect_filled(r, CornerRadius::same(3), pal.ramp[0]);
            return;
        }
        let parts: Vec<(Kind, i64)> = [(Kind::Image, t.images), (Kind::Recording, t.recordings), (Kind::Other, t.other)].into_iter().filter(|x| x.1 > 0).collect();
        let available = r.width() - 2.0 * (parts.len() as f32 - 1.0);
        let minimum = (4.0f32).min(available / parts.len() as f32);
        let scalable = available - minimum * parts.len() as f32;
        let mut x = r.min.x;
        for (k, count) in parts {
            let w = minimum + scalable * count as f32 / t.total() as f32;
            let seg = Rect::from_min_size(pos2(x, r.min.y), vec2(w, r.height()));
            let hot = hover.is_some_and(|h| h.y >= r.min.y && h.y <= r.max.y && h.x >= seg.min.x - 2.0 && h.x <= seg.max.x + 2.0);
            p.rect_filled(seg, CornerRadius::same(3), pal.kind(k, hot));
            if hot {
                let tip = format!("{}: {} ({})", stats::series_name(k), stats::number(count), stats::share(count, t.total()));
                let _ = ui.interact(seg, Id::NULL.with(("st-split", k as u8)), Sense::hover()).on_hover_text(tip);
            }
            x += w + 2.0;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_calendar(&self, ui: &egui::Ui, p: &egui::Painter, cal: &Calendar, s: &Stats, at: Pos2, width: f32, pal: &Palette, sx: &Sx, hover: Option<Pos2>) {
        let size = cal.step - CAL_GAP;
        let muted = sx.text.gamma_multiply(0.62);
        let small = theme::ui(10.0);
        const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
        const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
        let mut top = at.y;
        let mut hit: Option<(NaiveDate, Rect)> = None;
        for (label, week_start, from, to) in &cal.runs {
            let grid_top = top + MONTH_ROW;
            if let Some(l) = label {
                p.text(pos2(at.x, top), Align2::LEFT_TOP, l, theme::semibold(11.0), sx.text);
            }
            for row in (0..7).step_by(2) {
                let name = DAYS[(s.first_dow as usize + row) % 7];
                p.text(pos2(at.x, grid_top + row as f32 * cal.step + size / 2.0), Align2::LEFT_CENTER, name, small.clone(), muted);
            }
            let mut last_month_x = f32::NEG_INFINITY;
            let mut month = NaiveDate::from_ymd_opt(from.year(), from.month(), 1).unwrap_or(*from);
            while month <= *to {
                if month >= *from {
                    let x = at.x + cal.left + ((month - *week_start).num_days() / 7) as f32 * cal.step;
                    if x - last_month_x >= 3.0 * cal.step {
                        p.text(pos2(x, top), Align2::LEFT_TOP, MONTHS[month.month0() as usize], small.clone(), muted);
                        last_month_x = x;
                    }
                }
                month = month.checked_add_months(crate::clock::Months::new(1)).unwrap_or(*to + Duration::days(1));
            }
            let mut day = *from;
            while day <= *to {
                let i = (day - *week_start).num_days();
                let cell = Rect::from_min_size(pos2(at.x + cal.left + (i / 7) as f32 * cal.step, grid_top + (i % 7) as f32 * cal.step), vec2(size, size));
                if s.first_day.is_some_and(|f| day < f) {
                    // Before the history began: an outline, not an empty day.
                    p.rect_stroke(cell.shrink(0.5), CornerRadius::same(3), Stroke::new(1.0, pal.ramp[0]), StrokeKind::Middle);
                } else {
                    p.rect_filled(cell, CornerRadius::same(3), pal.ramp[cal.level(s.day(day).total())]);
                }
                if hover.is_some_and(|h| h.x >= at.x + cal.left && Rect::from_min_size(cell.min, vec2(cal.step, cal.step)).contains(h)) {
                    hit = Some((day, cell));
                }
                day += Duration::days(1);
            }
            top = grid_top + 7.0 * cal.step - CAL_GAP + RUN_GAP;
        }
        if let Some((day, cell)) = hit {
            p.rect_stroke(cell.expand(1.0), CornerRadius::same(4), Stroke::new(1.5, sx.text), StrokeKind::Middle);
            let title = stats::long_date_with_day(day);
            let tip = if s.first_day.is_some_and(|f| day < f) { format!("{title}\nBefore your history began") } else { stats::tally_tooltip(&title, &s.day(day)) };
            let _ = ui.interact(Rect::from_min_size(at, vec2(width, cal.height())), Id::NULL.with("st-cal"), Sense::hover()).on_hover_text(tip);
        }
    }

    #[allow(clippy::too_many_arguments, clippy::needless_range_loop)]
    fn hour_chart(&self, ui: &egui::Ui, p: &egui::Painter, r: Rect, s: &Stats, pal: &Palette, sx: &Sx, muted: Color32, hover: Option<Pos2>) {
        const PLOT_TOP: f32 = 8.0;
        const AXIS_H: f32 = 20.0;
        const PARTS_H: f32 = 34.0;
        let filter = self.filter;
        let kind = if filter == Filter::Recordings { Kind::Recording } else { Kind::Image };
        let values: Vec<i64> = s.hours.iter().map(|t| t.get(filter)).collect();
        let peak = s.peak_hour(filter);
        let (step, top) = scale(values.iter().copied().max().unwrap_or(0));
        let small = theme::ui(10.0);
        let label_w = dlgui::text_w(ui.ctx(), &stats::compact(top), &small);
        let (left, right, bottom) = (r.min.x + label_w + 12.0, r.max.x, r.max.y - AXIS_H - PARTS_H);
        let plot_top = r.min.y + PLOT_TOP;
        let slot = (right - left) / 24.0;
        let mut v = 0.0;
        while v <= top + step / 2.0 {
            let y = bottom - (bottom - plot_top) * (v / top) as f32;
            p.hline(left..=right, y.round() + 0.5, Stroke::new(1.0, sx.separator));
            p.text(pos2(left - 8.0, y), Align2::RIGHT_CENTER, stats::compact(v), small.clone(), muted);
            v += step;
        }
        let hot = hover.filter(|h| h.x >= left && h.x < right && h.y >= r.min.y && h.y <= bottom + AXIS_H).map(|h| (((h.x - left) / slot) as usize).min(23));
        for hour in 0..24 {
            let column = Rect::from_min_max(pos2(left + hour as f32 * slot, plot_top), pos2(left + (hour + 1) as f32 * slot, bottom));
            if hot == Some(hour) {
                p.rect_filled(column, CornerRadius::same(3), sx.control_hover);
            }
            if values[hour] > 0 {
                let gap = (slot * 0.22).max(2.0);
                let h = ((bottom - plot_top) * (values[hour] as f64 / top) as f32).max(2.0);
                let bar = Rect::from_min_max(pos2(column.min.x + gap / 2.0, bottom - h), pos2(column.max.x - gap / 2.0, bottom));
                // Rounded at the top only.
                let rad = 4.0f32.min(bar.width() / 2.0).min(bar.height()) as u8;
                p.rect_filled(bar, CornerRadius { nw: rad, ne: rad, sw: 0, se: 0 }, pal.kind(kind, Some(hour) == peak));
            }
            if hour % 3 == 0 {
                p.text(pos2(column.center().x, bottom + 4.0), Align2::CENTER_TOP, stats::hour(hour), small.clone(), muted);
            }
        }
        let total: i64 = values.iter().sum();
        let quarter = (right - left) / 4.0;
        let parts_top = bottom + AXIS_H + 6.0;
        let f11 = theme::ui(11.0);
        let f11s = theme::semibold(11.0);
        for (i, name) in ["Night", "Morning", "Afternoon", "Evening"].iter().enumerate() {
            let (a, b) = (left + i as f32 * quarter + 2.0, left + (i + 1) as f32 * quarter - 2.0);
            p.line_segment([pos2(a, parts_top), pos2(b, parts_top)], Stroke::new(2.0, sx.separator));
            let sh = stats::share(values[i * 6..i * 6 + 6].iter().sum(), total);
            let nw = dlgui::text_w(ui.ctx(), name, &f11);
            let shw = dlgui::text_w(ui.ctx(), &sh, &f11s);
            let x = (a + b - nw - 4.0 - shw) / 2.0;
            p.text(pos2(x, parts_top + 6.0), Align2::LEFT_TOP, *name, f11.clone(), muted);
            p.text(pos2(x + nw + 4.0, parts_top + 6.0), Align2::LEFT_TOP, &sh, f11s.clone(), sx.text);
        }
        if let Some(h) = hot {
            let _ = ui.interact(r, Id::NULL.with("st-hours"), Sense::hover()).on_hover_text(stats::tally_tooltip(&stats::hour_span(h), &s.hours[h]));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hour_scale_steps() {
        assert_eq!(scale(0), (1.0, 1.0));
        assert_eq!(scale(7), (5.0, 10.0));
        assert_eq!(scale(43), (50.0, 50.0));
        assert_eq!(scale(130), (100.0, 200.0));
    }

    #[test]
    fn palette_keeps_other_hues_apart_from_the_accent() {
        let p = Palette::of(&Sx::of(true));
        assert_eq!(p.series[0], Sx::of(true).accent_border);
        // The accent is a blue: the green next to it is skipped, the orange kept.
        assert_eq!(p.series[1], Color32::from_rgb(0xD9, 0x59, 0x26));
        assert_ne!(p.series[2], Color32::from_rgb(0x19, 0x9E, 0x70));
        assert_eq!(p.ramp[0], Color32::from_rgb(0x31, 0x31, 0x31));
    }

    #[test]
    fn calendar_levels_follow_the_quartiles() {
        let e = lx_core::history::Entry { id: 0, created_ms: 0, kind: lx_core::history::MediaKind::Image, path: Some("a.png".into()), width: 1, height: 1, bytes: 1, app: String::new(), title: String::new(), text: String::new(), url: None, tags: vec![], pinned: false };
        let d = |day: u32, h: u32| NaiveDate::from_ymd_opt(2026, 11, day).unwrap().and_hms_opt(h, 0, 0).unwrap();
        let mut items = Vec::new();
        for (day, n) in [(2, 1), (3, 2), (4, 3), (5, 8)] {
            for h in 0..n {
                items.push((d(day, h), &e, None));
            }
        }
        let s = Stats::calculate(&items, d(30, 12), 1);
        let cal = calendar(&s, stats::PAST_YEAR, 700.0).unwrap();
        assert_eq!(cal.steps, [1, 2, 3]);
        assert_eq!((cal.level(0), cal.level(1), cal.level(3), cal.level(8)), (0, 1, 3, 4));
        assert_eq!(cal.runs.len(), 1);
        // 700 - 32 + 3 = 671 px: 53 weeks would need 583, so it shows a whole year.
        assert!((cal.step - 671.0 / 53.0).abs() < 1e-3);
        let all = calendar(&s, stats::ALL_YEARS, 700.0).unwrap();
        assert_eq!(all.runs[0].0.as_deref(), Some("2026"));
    }

    #[test]
    fn spans_follow_the_years() {
        let mut w = StatsWin::default();
        let mut s = Stats { today: NaiveDate::from_ymd_opt(2026, 12, 3).unwrap(), first_day: NaiveDate::from_ymd_opt(2024, 5, 1), ..Default::default() };
        s.total.images = 1;
        w.set(s);
        assert_eq!(w.spans, vec![stats::PAST_YEAR, stats::ALL_YEARS, 2026, 2025, 2024]);
        assert!(!w.loading && w.has_items());
    }
}
