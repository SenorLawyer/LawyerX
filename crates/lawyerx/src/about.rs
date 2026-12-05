//! ShareX's About window (ShareX/Presentation/About/AboutWindow.axaml): the logo pane on the
//! left, link sections on the right, and the hidden clicker game behind the logo
//! (ShareX/EasterEggs/ShareXClicker). Spec: docs/port/small-windows-spec.md section 4.
//! LawyerX's names stand in for ShareX's; the game is never saved, as in ShareX.

use crate::sx::Sx;
use crate::theme;
use egui::{pos2, vec2, Align2, Color32, CornerRadius, Key, Pos2, Rect as ERect, Sense, Stroke, StrokeKind, TextureHandle};
use std::time::Instant;

#[derive(Clone, Debug, PartialEq)]
pub enum AboutRequest {
    OpenUrl(String),
    Close,
}

struct Building {
    name: &'static str,
    icon: &'static str,
    cost: f64,
    output: f64,
    unlock: f64,
}

struct Upgrade {
    name: &'static str,
    icon: &'static str,
    cost: f64,
    unlock: f64,
    effect: &'static str,
    click_bonus: f64,
    click_x: f64,
    output_x: f64,
}

/// SCG:37-283.
const BUILDINGS: [Building; 8] = [
    Building { name: "Auto Clicker", icon: "pointer-click", cost: 15.0, output: 1.0, unlock: 10.0 },
    Building { name: "LawyerX Bot", icon: "robot", cost: 100.0, output: 6.0, unlock: 100.0 },
    Building { name: "Screenshot Station", icon: "monitor", cost: 600.0, output: 30.0, unlock: 500.0 },
    Building { name: "Upload Server", icon: "server", cost: 3_500.0, output: 150.0, unlock: 2_500.0 },
    Building { name: "Screenshot Factory", icon: "factory", cost: 20_000.0, output: 800.0, unlock: 10_000.0 },
    Building { name: "LawyerX Datacenter", icon: "database", cost: 120_000.0, output: 4_000.0, unlock: 50_000.0 },
    Building { name: "Capture Cloud", icon: "cloud", cost: 700_000.0, output: 20_000.0, unlock: 250_000.0 },
    Building { name: "LawyerX Satellite", icon: "satellite", cost: 4_000_000.0, output: 100_000.0, unlock: 1_000_000.0 },
];

const UPGRADES: [Upgrade; 6] = [
    Upgrade { name: "Better Click", icon: "pointer-click", cost: 50.0, unlock: 25.0, effect: "+1 base logo per click", click_bonus: 1.0, click_x: 1.0, output_x: 1.0 },
    Upgrade { name: "Double Click", icon: "mouse", cost: 500.0, unlock: 250.0, effect: "2x manual click value", click_bonus: 0.0, click_x: 2.0, output_x: 1.0 },
    Upgrade { name: "Workflow Automation", icon: "zap", cost: 2_500.0, unlock: 1_000.0, effect: "2x generator output", click_bonus: 0.0, click_x: 1.0, output_x: 2.0 },
    Upgrade { name: "Pixel Perfect", icon: "target", cost: 15_000.0, unlock: 7_500.0, effect: "+4 base logos per click", click_bonus: 4.0, click_x: 1.0, output_x: 1.0 },
    Upgrade { name: "Parallel Uploads", icon: "cloud-upload", cost: 75_000.0, unlock: 35_000.0, effect: "3x generator output", click_bonus: 0.0, click_x: 1.0, output_x: 3.0 },
    Upgrade { name: "Quantum Compression", icon: "sparkles", cost: 1_000_000.0, unlock: 500_000.0, effect: "2x all logo production", click_bonus: 0.0, click_x: 2.0, output_x: 2.0 },
];

const MILESTONES: [u32; 4] = [10, 25, 50, 100];
const STORE_AT: f64 = 10.0;
const EMPIRE: f64 = 10_000_000.0;

/// SCG:265-283.
pub fn fmt(n: f64) -> String {
    if !n.is_finite() {
        return "0".into();
    }
    if n < 1000.0 {
        return format!("{}", n.floor() as i64);
    }
    const SUFFIX: [&str; 11] = ["K", "M", "B", "T", "Qa", "Qi", "Sx", "Sp", "Oc", "No", "Dc"];
    let mut v = n;
    let mut i = 0;
    while v >= 1000.0 && i < SUFFIX.len() {
        v /= 1000.0;
        i += 1;
    }
    // .NET's "0.0" and "0" round (1,999 is 2.0K).
    if v < 100.0 {
        format!("{v:.1}{}", SUFFIX[i - 1])
    } else {
        format!("{v:.0}{}", SUFFIX[i - 1])
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Amount {
    #[default]
    One,
    Ten,
    Max,
}

struct Float {
    text: String,
    at: Pos2,
    size: f32,
    born: Instant,
    life: f32,
}

struct Particle {
    at: Pos2,
    vel: egui::Vec2,
    angle: f32,
    spin: f32,
    born: Instant,
    life: f32,
}

/// The clicker (SCC, SCG): never saved.
pub struct Game {
    logos: f64,
    lifetime: f64,
    clicks: u64,
    owned: [u32; 8],
    bought: [bool; 6],
    amount: Amount,
    last: Instant,
    pressed_until: Option<Instant>,
    store: bool,
    carry: f64,
    passive: f64,
    passive_at: Instant,
    complete_shown: bool,
    floats: Vec<Float>,
    particles: Vec<Particle>,
    rng: u64,
}

impl Game {
    fn new() -> Self {
        let now = Instant::now();
        let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1) | 1;
        Self { logos: 0.0, lifetime: 0.0, clicks: 0, owned: [0; 8], bought: [false; 6], amount: Amount::One, last: now, pressed_until: None, store: false, carry: 0.0, passive: 0.0, passive_at: now, complete_shown: false, floats: Vec::new(), particles: Vec::new(), rng: seed }
    }

    fn rand(&mut self, lo: f32, hi: f32) -> f32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        lo + (self.rng >> 11) as f32 / (1u64 << 53) as f32 * (hi - lo)
    }

    fn click_value(&self) -> f64 {
        let bonus: f64 = UPGRADES.iter().zip(self.bought).filter(|(_, b)| *b).map(|(u, _)| u.click_bonus).sum();
        let mult: f64 = UPGRADES.iter().zip(self.bought).filter(|(_, b)| *b).map(|(u, _)| u.click_x).product();
        (1.0 + bonus) * mult
    }

    fn each(&self, i: usize) -> f64 {
        let reached = MILESTONES.iter().filter(|&&m| self.owned[i] >= m).count();
        let mult: f64 = UPGRADES.iter().zip(self.bought).filter(|(_, b)| *b).map(|(u, _)| u.output_x).product();
        BUILDINGS[i].output * 2f64.powi(reached as i32) * mult
    }

    fn per_second(&self) -> f64 {
        (0..BUILDINGS.len()).map(|i| self.owned[i] as f64 * self.each(i)).sum()
    }

    fn cost(&self, i: usize, q: u32) -> f64 {
        (0..q).map(|k| (BUILDINGS[i].cost * 1.15f64.powi((self.owned[i] + k) as i32)).ceil()).sum()
    }

    /// x1, x10, or the most affordable now (priced as one when none is).
    fn quantity(&self, i: usize) -> u32 {
        match self.amount {
            Amount::One => 1,
            Amount::Ten => 10,
            Amount::Max => {
                let mut q = 0;
                let mut spent = 0.0;
                loop {
                    let next = (BUILDINGS[i].cost * 1.15f64.powi((self.owned[i] + q) as i32)).ceil();
                    if spent + next > self.logos || q >= 100_000 {
                        break;
                    }
                    spent += next;
                    q += 1;
                }
                q.max(1)
            }
        }
    }

    /// SCC:545-593: the next thing to unlock and how far along it is.
    fn goal(&self) -> (String, f64, f64) {
        if self.lifetime < STORE_AT {
            return ("Store".into(), STORE_AT - self.lifetime, self.lifetime / STORE_AT);
        }
        let thresholds: Vec<(&str, f64)> = BUILDINGS.iter().map(|b| (b.name, b.unlock)).chain(UPGRADES.iter().map(|u| (u.name, u.unlock))).collect();
        let next = thresholds.iter().filter(|t| t.1 > self.lifetime).min_by(|a, b| a.1.total_cmp(&b.1));
        let from = thresholds.iter().filter(|t| t.1 <= self.lifetime).map(|t| t.1).fold(STORE_AT, f64::max);
        if let Some((name, at)) = next {
            return (name.to_string(), at - self.lifetime, ((self.lifetime - from) / (at - from)).clamp(0.0, 1.0));
        }
        if self.lifetime < EMPIRE {
            return ("Complete the empire".into(), EMPIRE - self.lifetime, ((self.lifetime - 1_000_000.0) / (EMPIRE - 1_000_000.0)).clamp(0.0, 1.0));
        }
        (String::new(), 0.0, 1.0)
    }

    fn float(&mut self, text: String, at: Pos2, size: f32, life: f32, area: ERect) {
        let w = (text.chars().count() as f32 * size * 0.55).max(40.0);
        let x = (at.x - w / 2.0 + self.rand(-8.0, 8.0)).clamp(area.min.x, (area.max.x - w).max(area.min.x)) + w / 2.0;
        let y = (at.y - 16.0).clamp(area.min.y + 8.0, (area.max.y - 40.0).max(area.min.y + 8.0));
        self.floats.push(Float { text, at: pos2(x, y), size, born: Instant::now(), life });
    }

    fn burst(&mut self, at: Pos2, n: usize) {
        for _ in 0..n {
            if self.particles.len() >= 200 {
                self.particles.remove(0);
            }
            let vel = vec2(self.rand(-70.0, 70.0), self.rand(-115.0, -40.0));
            let spin = self.rand(-100.0, 100.0);
            let life = self.rand(2.6, 3.2);
            self.particles.push(Particle { at, vel, angle: 0.0, spin, born: Instant::now(), life });
        }
    }
}

#[derive(Default)]
pub struct AboutWin {
    pub requests: Vec<AboutRequest>,
    game: Option<Game>,
}

/// The LawyerX mark as a texture, cached per pixel size.
fn logo(ctx: &egui::Context, size_pt: f32) -> TextureHandle {
    let px = (size_pt * ctx.pixels_per_point()).round().max(1.0) as u32;
    let id = egui::Id::NULL.with(("about-logo", px));
    if let Some(t) = ctx.data(|d| d.get_temp::<TextureHandle>(id)) {
        return t;
    }
    let img = egui::ColorImage::from_rgba_unmultiplied([px as usize, px as usize], &crate::logo::rgba(px));
    let t = crate::gfx::load_texture(ctx, "about-logo", img, egui::TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(id, t.clone()));
    t
}

fn faded(c: Color32, a: f32) -> Color32 {
    c.gamma_multiply(a)
}

impl AboutWin {
    pub fn show(&mut self, ui: &mut egui::Ui, dark: bool) {
        let sx = Sx::of(dark);
        let full = ui.max_rect();
        let p = ui.painter().clone();
        p.rect_filled(full, 0.0, sx.bg_main);
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            self.requests.push(AboutRequest::Close);
        }
        let left = ERect::from_min_size(full.min, vec2(300.0, full.height()));
        let right = ERect::from_min_max(pos2(left.max.x, full.min.y), full.max);
        p.rect_filled(left, 0.0, sx.bg_panel);
        let pane = left.shrink(24.0);
        let box_r = ERect::from_min_size(pos2(pane.center().x - 120.0, pane.min.y), vec2(240.0, 330.0));
        let logo_r = ERect::from_min_size(pos2(box_r.center().x - 80.0, box_r.min.y + 50.0), vec2(160.0, 160.0));
        let now = Instant::now();
        if let Some(g) = self.game.as_mut() {
            tick(g, now, logo_r, full);
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
        }
        // The logo (a click is a press on it).
        let lr = ui.interact(logo_r, ui.scope_id().with("about-logo"), Sense::click());
        if lr.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let pressed = lr.hovered() && ui.input(|i| i.pointer.primary_pressed());
        let scale = if self.game.as_ref().and_then(|g| g.pressed_until).is_some_and(|t| t > now) { 0.93 } else { 1.0 };
        let tex = logo(ui.ctx(), 160.0);
        p.image(tex.id(), ERect::from_center_size(logo_r.center(), logo_r.size() * scale), ERect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        if pressed {
            let at = ui.input(|i| i.pointer.interact_pos()).unwrap_or(logo_r.center());
            let g = self.game.get_or_insert_with(Game::new);
            let gain = g.click_value();
            g.logos += gain;
            g.lifetime += gain;
            g.clicks += 1;
            g.pressed_until = Some(now + std::time::Duration::from_millis(120));
            g.float(format!("+{}", fmt(gain)), at, 24.0, 0.65, full);
            g.burst(at, gain.ceil() as usize);
            if g.lifetime >= STORE_AT {
                g.store = true;
            }
            ui.ctx().request_repaint();
        }
        let bottom = pos2(pane.center().x, pane.max.y);
        match &self.game {
            None => {
                p.text(pos2(box_r.center().x, box_r.min.y + 225.0 + 30.0), Align2::CENTER_CENTER, "LawyerX", theme::semibold(50.0), sx.text);
                let title = format!("LawyerX {}", env!("CARGO_PKG_VERSION"));
                p.text(pos2(pane.center().x, box_r.max.y + 14.0 + 14.0), Align2::CENTER_CENTER, title, theme::semibold(21.0), sx.text);
                let galley = p.layout("Copyright © 2026 LawyerX contributors. GPL-3.0-or-later; a port of ShareX.".into(), theme::ui(12.0), sx.text_secondary, pane.width());
                p.galley(pos2(pane.center().x - galley.size().x / 2.0, bottom.y - galley.size().y), galley, sx.text_secondary);
            }
            Some(g) => stats(ui, &sx, g, box_r),
        }
        if self.game.as_ref().is_some_and(|g| g.store) {
            self.store(ui, &sx, right);
        } else {
            self.links(ui, &sx, right);
        }
        if let Some(g) = &self.game {
            effects(&p, &sx, g, &tex, full);
        }
    }

    fn links(&mut self, ui: &mut egui::Ui, sx: &Sx, right: ERect) {
        let logs = crate::settings::home().join("logs").to_string_lossy().into_owned();
        let sections: [(&str, Vec<(&str, String)>); 2] = [
            (
                "Credits",
                vec![
                    ("Interface modelled on ShareX", "https://github.com/ShareX/ShareX".into()),
                    ("Icons: ShareX icon set (CC BY 3.0), in the style of Fugue Icons by Yusuke Kamiyamane", "https://p.yusukekamiyamane.com".into()),
                    ("Built with Rust, egui, windows-rs, resvg and SQLite", "https://www.rust-lang.org".into()),
                ],
            ),
            ("Links", vec![("Log folder", logs), ("Settings folder", crate::settings::home().to_string_lossy().into_owned())]),
        ];
        let area = ERect::from_min_max(right.min + vec2(22.0, 14.0), right.max - vec2(14.0, 14.0));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(area));
        egui::ScrollArea::vertical().id_salt("about-links").auto_shrink([false, false]).show(&mut child, |ui| {
            let w = ui.available_width();
            let row_w = (w - 8.0).min(560.0);
            let mut total = 0.0;
            for (_, rows) in &sections {
                total += 8.0 + 22.0 + 4.0 + rows.len() as f32 * 40.0 + 14.0;
            }
            total += 30.0;
            ui.add_space(((area.height() - total) / 2.0).max(0.0));
            for (heading, rows) in &sections {
                ui.add_space(8.0);
                let (h, _) = ui.allocate_exact_size(vec2(w, 22.0), Sense::hover());
                ui.painter().text(pos2(h.center().x - row_w / 2.0, h.center().y), Align2::LEFT_CENTER, *heading, theme::semibold(17.0), sx.text);
                ui.add_space(4.0);
                for (label, url) in rows {
                    let (r, _) = ui.allocate_exact_size(vec2(w, 40.0), Sense::hover());
                    let x0 = r.center().x - row_w / 2.0;
                    let lg = ui.painter().layout(label.to_string(), theme::ui(13.0), sx.text_secondary, 172.0);
                    ui.painter().galley(pos2(x0, r.center().y - lg.size().y / 2.0), lg, sx.text_secondary);
                    let link_w = row_w - 180.0;
                    let shown = crate::mainwin::truncate(ui.painter(), url, theme::ui(13.0), link_w);
                    let tw = ui.painter().layout_no_wrap(shown.clone(), theme::ui(13.0), Color32::WHITE).size().x;
                    let link = ERect::from_min_size(pos2(x0 + 180.0, r.center().y - 9.0), vec2(tw, 18.0));
                    let resp = ui.interact(link, ui.scope_id().with(("about-link", label)), Sense::click());
                    if resp.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        ui.painter().hline(link.x_range(), link.max.y, Stroke::new(1.0, sx.accent_text));
                    }
                    ui.painter().text(pos2(link.min.x, link.center().y), Align2::LEFT_CENTER, shown, theme::ui(13.0), sx.accent_text);
                    if resp.clicked() {
                        self.requests.push(AboutRequest::OpenUrl(url.clone()));
                    }
                }
                ui.add_space(14.0);
            }
            let (r, _) = ui.allocate_exact_size(vec2(w, 30.0), Sense::hover());
            ui.painter().text(pos2(r.center().x - row_w / 2.0, r.center().y), Align2::LEFT_CENTER, "Not affiliated with or endorsed by the ShareX project.", theme::ui(12.0), sx.text_secondary);
        });
    }

    /// SCC:239-310.
    fn store(&mut self, ui: &mut egui::Ui, sx: &Sx, right: ERect) {
        let Some(g) = self.game.as_mut() else { return };
        let area = ERect::from_min_max(right.min + vec2(18.0, 12.0), right.max - vec2(8.0, 12.0));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(area));
        let tex = logo(ui.ctx(), 12.0);
        let mut buy_building: Option<(usize, u32, f64, Pos2)> = None;
        let mut buy_upgrade: Option<(usize, Pos2)> = None;
        egui::ScrollArea::vertical().id_salt("about-store").auto_shrink([false, false]).show(&mut child, |ui| {
            let w = ui.available_width() - 8.0;
            ui.spacing_mut().item_spacing.y = 10.0;
            // Header.
            let (h, _) = ui.allocate_exact_size(vec2(w, 52.0), Sense::hover());
            let p = ui.painter().clone();
            crate::icons::modern(&p, "landmark", ERect::from_min_size(pos2(h.min.x + 4.0, h.min.y + 4.0), vec2(18.0, 18.0)), 18.0, sx.accent_icon);
            p.text(pos2(h.min.x + 4.0 + 18.0 + 7.0, h.min.y + 13.0), Align2::LEFT_CENTER, "LawyerX Clicker", theme::ui(18.0), sx.accent_text);
            p.text(pos2(h.min.x + 4.0, h.min.y + 36.0), Align2::LEFT_CENTER, "Build a tiny screenshot empire.", theme::ui(12.0), faded(sx.text, 0.7));
            p.text(pos2(h.max.x, h.min.y + 6.0), Align2::RIGHT_CENTER, "Generator amount", theme::ui(11.0), faded(sx.text, 0.7));
            let mut x = h.max.x;
            for (mode, label, bw, tip) in [(Amount::Max, "Max", 48.0, "Buy Max"), (Amount::Ten, "x10", 40.0, "Buy x10"), (Amount::One, "x1", 40.0, "Buy x1")] {
                let r = ERect::from_min_size(pos2(x - bw, h.min.y + 16.0), vec2(bw, 30.0));
                x = r.min.x - 4.0;
                let resp = ui.interact(r, ui.scope_id().with(("amount", label)), Sense::click()).on_hover_text(tip);
                let active = g.amount == mode;
                p.rect_filled(r, CornerRadius::same(4), if active { sx.accent } else if resp.hovered() { sx.control_hover } else { sx.control });
                if !active {
                    p.rect_stroke(r, CornerRadius::same(4), Stroke::new(1.0, sx.border), StrokeKind::Inside);
                }
                p.text(r.center(), Align2::CENTER_CENTER, label, theme::semibold(13.0), if active { sx.on_accent } else { sx.text });
                if resp.clicked() {
                    g.amount = mode;
                }
            }
            heading(ui, sx, "sparkles", "Upgrades", w);
            let first_locked_u = UPGRADES.iter().position(|u| u.unlock > g.lifetime);
            for (i, u) in UPGRADES.iter().enumerate() {
                let unlocked = u.unlock <= g.lifetime;
                if !unlocked && Some(i) != first_locked_u {
                    continue;
                }
                let details = if unlocked { u.effect.to_string() } else { format!("Unlock at {} logos", fmt(u.unlock)) };
                let (button, enabled) = if !unlocked {
                    (Btn::Text("Locked"), false)
                } else if g.bought[i] {
                    (Btn::Text("Owned"), false)
                } else {
                    (Btn::Price(fmt(u.cost)), g.logos >= u.cost)
                };
                if let Some(at) = row(ui, sx, &tex, w, if unlocked { u.icon } else { "lock" }, u.name, &details, button, enabled, unlocked, ("u", i)) {
                    buy_upgrade = Some((i, at));
                }
            }
            heading(ui, sx, "factory", "Generators", w);
            let mut locked_shown = 0;
            for (i, b) in BUILDINGS.iter().enumerate() {
                let unlocked = b.unlock <= g.lifetime;
                if !unlocked {
                    if locked_shown == 2 {
                        continue;
                    }
                    locked_shown += 1;
                }
                let title = format!("{} ({})", b.name, g.owned[i]);
                let details = if unlocked {
                    match MILESTONES.iter().find(|&&m| g.owned[i] < m) {
                        Some(m) => format!("+{}/sec each • 2x at {m}", fmt(g.each(i))),
                        None => format!("+{}/sec each • max boost", fmt(g.each(i))),
                    }
                } else {
                    format!("Unlock at {} logos", fmt(b.unlock))
                };
                let q = g.quantity(i);
                let cost = g.cost(i, q);
                let button = if !unlocked { Btn::Text("Locked") } else if q > 1 { Btn::Price(format!("x{q}  {}", fmt(cost))) } else { Btn::Price(fmt(cost)) };
                if let Some(at) = row(ui, sx, &tex, w, if unlocked { b.icon } else { "lock" }, &title, &details, button, unlocked && q > 0 && g.logos >= cost, unlocked, ("b", i)) {
                    buy_building = Some((i, q, cost, at));
                }
            }
        });
        let full = ui.max_rect();
        if let Some((i, q, cost, at)) = buy_building {
            if g.logos >= cost {
                let before = MILESTONES.iter().filter(|&&m| g.owned[i] >= m).count();
                g.logos -= cost;
                g.owned[i] += q;
                let after = MILESTONES.iter().filter(|&&m| g.owned[i] >= m).count();
                if after > before {
                    g.burst(at, 24);
                    g.float(format!("{} {}x boost!", BUILDINGS[i].name, 1u32 << after), at, 17.0, 1.1, full);
                } else {
                    g.burst(at, 8);
                    g.float(format!("Bought {q} {}", BUILDINGS[i].name), at, 17.0, 1.1, full);
                }
            }
        }
        if let Some((i, at)) = buy_upgrade {
            if !g.bought[i] && g.logos >= UPGRADES[i].cost {
                g.logos -= UPGRADES[i].cost;
                g.bought[i] = true;
                g.burst(at, 20);
                g.float(format!("{} unlocked!", UPGRADES[i].name), at, 17.0, 1.1, full);
            }
        }
    }

    #[cfg(test)]
    pub fn click_for_test(&mut self, times: usize) {
        let g = self.game.get_or_insert_with(Game::new);
        for _ in 0..times {
            let gain = g.click_value();
            g.logos += gain;
            g.lifetime += gain;
            g.clicks += 1;
        }
        g.store = g.lifetime >= STORE_AT;
    }
}

enum Btn {
    Text(&'static str),
    Price(String),
}

fn heading(ui: &mut egui::Ui, sx: &Sx, icon: &str, text: &str, w: f32) {
    let (r, _) = ui.allocate_exact_size(vec2(w, 28.0), Sense::hover());
    crate::icons::modern(ui.painter(), icon, ERect::from_min_size(pos2(r.min.x + 4.0, r.max.y - 20.0), vec2(16.0, 16.0)), 16.0, sx.accent_icon);
    ui.painter().text(pos2(r.min.x + 4.0 + 16.0 + 7.0, r.max.y - 12.0), Align2::LEFT_CENTER, text, theme::ui(16.0), sx.text);
}

/// One store row (SCC:447-471); returns the button centre when it was clicked.
#[allow(clippy::too_many_arguments)]
fn row(ui: &mut egui::Ui, sx: &Sx, tex: &TextureHandle, w: f32, icon: &str, title: &str, details: &str, button: Btn, enabled: bool, unlocked: bool, id: (&str, usize)) -> Option<Pos2> {
    let (r, _) = ui.allocate_exact_size(vec2(w, 46.0), Sense::hover());
    let p = ui.painter().clone();
    let a: f32 = if unlocked { 1.0 } else { 0.55 };
    p.rect_filled(r, CornerRadius::same(6), faded(sx.bg_panel, a.max(0.8)));
    let inner = ERect::from_min_max(r.min + vec2(12.0, 7.0), r.max - vec2(8.0, 7.0));
    crate::icons::modern(&p, icon, ERect::from_min_size(pos2(inner.min.x, inner.center().y - 9.0), vec2(18.0, 18.0)), 18.0, faded(sx.accent_icon, a));
    let bw = 94.0f32;
    let rest = inner.width() - 26.0 - bw - 8.0;
    let tw = rest * 1.4 / 2.6;
    let title_g = p.layout(title.to_string(), theme::ui(15.0), faded(sx.text, a), tw - 6.0);
    p.galley(pos2(inner.min.x + 26.0, inner.center().y - title_g.size().y / 2.0), title_g, faded(sx.text, a));
    let det_g = p.layout(details.to_string(), theme::ui(13.0), faded(sx.text, 0.75 * a), rest - tw);
    p.galley(pos2(inner.min.x + 26.0 + rest - det_g.size().x, inner.center().y - det_g.size().y / 2.0), det_g, faded(sx.text, 0.75 * a));
    let br = ERect::from_min_size(pos2(inner.max.x - bw, inner.center().y - 16.0), vec2(bw, 32.0));
    let resp = ui.interact(br, ui.scope_id().with(("store-buy", id)), if enabled { Sense::click() } else { Sense::hover() });
    p.rect_filled(br, CornerRadius::same(4), if enabled && resp.hovered() { sx.control_hover } else { sx.control });
    p.rect_stroke(br, CornerRadius::same(4), Stroke::new(1.0, sx.border), StrokeKind::Inside);
    let ink = if enabled { sx.text } else { faded(sx.text, 0.45) };
    match button {
        Btn::Text(t) => {
            p.text(br.center(), Align2::CENTER_CENTER, t, theme::ui(13.0), ink);
        }
        Btn::Price(price) => {
            let pw = p.layout_no_wrap(price.clone(), theme::ui(13.0), ink).size().x;
            let x = br.center().x - (12.0 + 6.0 + pw) / 2.0;
            p.image(tex.id(), ERect::from_min_size(pos2(x, br.center().y - 6.0), vec2(12.0, 12.0)), ERect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), if enabled { Color32::WHITE } else { faded(Color32::WHITE, 0.45) });
            p.text(pos2(x + 18.0, br.center().y), Align2::LEFT_CENTER, price, theme::ui(13.0), ink);
        }
    }
    resp.clicked().then(|| br.center())
}

/// SCC:101-142: the counter, rate, goal and progress over the logo canvas.
fn stats(ui: &egui::Ui, sx: &Sx, g: &Game, box_r: ERect) {
    let p = ui.painter();
    let x = box_r.min.x + 5.0 + 115.0;
    let mut y = box_r.min.y + 225.0;
    let counter = p.layout(format!("{} logos", fmt(g.logos)), theme::semibold(24.0), sx.accent_text, 230.0);
    p.galley(pos2(x - counter.size().x / 2.0, y), counter.clone(), sx.accent_text);
    y += counter.size().y + 4.0;
    p.text(pos2(x, y), Align2::CENTER_TOP, format!("+{}/sec  •  {} per click", fmt(g.per_second()), fmt(g.click_value())), theme::ui(12.0), faded(sx.text, 0.75));
    y += 16.0 + 4.0;
    let (name, remaining, progress) = g.goal();
    let goal = if name.is_empty() { "Screenshot empire complete!".to_string() } else { format!("Next: {name} • {} to go", fmt(remaining.max(0.0).ceil())) };
    let gg = p.layout(goal, theme::ui(11.0), faded(sx.text, 0.75), 230.0);
    p.galley(pos2(x - gg.size().x / 2.0, y), gg.clone(), faded(sx.text, 0.75));
    y += gg.size().y + 4.0;
    let bar = ERect::from_min_size(pos2(box_r.min.x + 5.0, y), vec2(230.0, 4.0));
    p.rect_filled(bar, CornerRadius::same(2), sx.control);
    p.rect_filled(ERect::from_min_size(bar.min, vec2(230.0 * progress as f32, 4.0)), CornerRadius::same(2), sx.accent);
    let tip_r = ERect::from_min_max(pos2(box_r.min.x + 5.0, box_r.min.y + 225.0), pos2(box_r.min.x + 235.0, bar.max.y));
    ui.interact(tip_r, ui.scope_id().with("about-stats"), Sense::hover()).on_hover_text(format!("{} lifetime logos • {} clicks • {} generators", fmt(g.lifetime), group(g.clicks), group(g.owned.iter().map(|&o| o as u64).sum())));
}

fn group(n: u64) -> String {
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

/// One 33 ms step: passive income, its particles and floats, the end of the game.
fn tick(g: &mut Game, now: Instant, logo_r: ERect, full: ERect) {
    let dt = now.duration_since(g.last).as_secs_f64();
    g.last = now;
    let dt = if dt > 2.0 { 0.0 } else { dt };
    let earned = g.per_second() * dt;
    g.logos += earned;
    g.lifetime += earned;
    g.passive += earned;
    g.carry += earned.min(140.0 * dt);
    while g.carry >= 1.0 {
        g.carry -= 1.0;
        let a = g.rand(0.0, std::f32::consts::TAU);
        let d = g.rand(0.0, 65.0);
        g.burst(logo_r.center() + vec2(a.cos() * d, a.sin() * d), 1);
    }
    if now.duration_since(g.passive_at).as_secs_f32() >= 1.0 {
        g.passive_at = now;
        let whole = g.passive.floor();
        g.passive -= whole;
        if whole >= 1.0 {
            let box_min = pos2(logo_r.center().x - 120.0, logo_r.min.y - 50.0);
            let at = box_min + vec2(120.0 + g.rand(-35.0, 35.0), 135.0 + g.rand(-20.0, 20.0));
            g.float(format!("+{}", fmt(whole)), at, 17.0, 0.65, full);
        }
    }
    if g.lifetime >= EMPIRE && UPGRADES.iter().all(|u| u.unlock <= g.lifetime) && !g.complete_shown {
        g.complete_shown = true;
        g.burst(full.center(), 80);
        g.float("Empire complete!".into(), full.center(), 24.0, 1.5, full);
    }
    // Physics.
    let step = dt as f32;
    for q in g.particles.iter_mut() {
        q.vel.y += 500.0 * step;
        q.at += q.vel * step;
        q.angle += q.spin * step;
    }
    g.particles.retain(|q| now.duration_since(q.born).as_secs_f32() < q.life && q.at.y < full.max.y && q.at.x > full.min.x - 20.0 && q.at.x < full.max.x + 20.0);
    g.floats.retain(|f| now.duration_since(f.born).as_secs_f32() < f.life);
}

/// Floating texts and logo particles over the whole window.
fn effects(p: &egui::Painter, sx: &Sx, g: &Game, tex: &TextureHandle, full: ERect) {
    let now = Instant::now();
    let p = p.clone().with_layer_id(egui::LayerId::new(egui::Order::Foreground, egui::Id::NULL.with("about-fx"))).with_clip_rect(full);
    for q in &g.particles {
        let age = now.duration_since(q.born).as_secs_f32();
        let alpha = ((q.life - age) / 0.35).clamp(0.0, 1.0);
        let mut mesh = egui::Mesh::with_texture(tex.id());
        mesh.add_rect_with_uv(ERect::from_center_size(q.at, vec2(15.0, 15.0)), ERect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), faded(Color32::WHITE, alpha));
        mesh.rotate(egui::emath::Rot2::from_angle(q.angle.to_radians()), q.at);
        p.add(mesh);
    }
    for f in &g.floats {
        let t = now.duration_since(f.born).as_secs_f32();
        let alpha = (1.0 - t / f.life).clamp(0.0, 1.0);
        p.text(f.at - vec2(0.0, 34.0 * t), Align2::CENTER_TOP, &f.text, theme::semibold(f.size), faded(sx.accent_text, alpha));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_as_sharex() {
        assert_eq!(fmt(999.9), "999");
        assert_eq!(fmt(1_500.0), "1.5K");
        assert_eq!(fmt(250_000.0), "250K");
        assert_eq!(fmt(12_345_678.0), "12.3M");
        assert_eq!(fmt(f64::NAN), "0");
        let mut g = Game::new();
        assert_eq!(g.click_value(), 1.0);
        g.bought[0] = true;
        g.bought[1] = true;
        assert_eq!(g.click_value(), 4.0);
        assert_eq!(g.cost(0, 1), 15.0);
        assert_eq!(g.cost(0, 2), 15.0 + 18.0);
        g.owned[0] = 10;
        assert_eq!(g.each(0), 2.0);
        g.lifetime = 5.0;
        assert_eq!(g.goal().0, "Store");
        g.lifetime = 30.0;
        assert_eq!(g.goal().0, "LawyerX Bot");
    }
}
