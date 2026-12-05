//! ShareX's start screen (ShareX/Presentation/StartScreen/StartScreenWindow): shown on the first
//! start, it thanks the user and offers the theme, accent colour, icon pack, spacing, language
//! and "Run when Windows starts", then "Get started". Options LawyerX does not act on yet are
//! shown greyed out. Spec: docs/port/app-windows-spec.md section 5.

use crate::appsettings::{honoured, AppDoc};
use crate::sx::Sx;
use crate::theme;
use egui::{pos2, vec2, Align2, Color32, CornerRadius, Id, Key, Rect as ERect, Sense, Stroke, StrokeKind, TextureHandle};

pub const TITLE: &str = "Welcome to LawyerX";
pub const WIDTH: f32 = 700.0;
const MARGIN: f32 = 32.0;
const SECTION_TOP: f32 = 22.0;
const SECTION_BOTTOM: f32 = 10.0;
const HEADING_H: f32 = 19.0;
const THEME_TILE_H: f32 = 8.0 + 84.0 + 8.0 + 17.0 + 10.0;
const PACK_TILE_H: f32 = 12.0 + 22.0 + 12.0;
const SWATCH: f32 = 34.0;
const ROW_H: f32 = 56.0;
const FOOTER_H: f32 = 20.0 + 40.0 + 24.0;
/// SSVM:73-76: the first is ShareX's default accent.
pub const ACCENTS: [u32; 8] = [0x09AAFF, 0x6366F1, 0x8B5CF6, 0xEC4899, 0xEF4444, 0xF97316, 0x10B981, 0x64748B];
const NOT_YET: &str = "Not in LawyerX yet";

/// The window's height for its content (SizeToContent="Height").
pub fn height() -> f32 {
    let section = SECTION_TOP + HEADING_H + SECTION_BOTTOM;
    MARGIN + 72.0 + 16.0 + 32.0 + 6.0 + section + THEME_TILE_H + section + SWATCH + section + PACK_TILE_H + section + PACK_TILE_H + 24.0 + 2.0 * ROW_H + 1.0 + 2.0 + FOOTER_H
}

#[derive(Clone, Debug, PartialEq)]
pub enum StartRequest {
    /// Settings changed: save them.
    Save,
    /// The theme changed: repaint every window in it.
    Theme,
    SetAutostart(bool),
    /// Get started.
    Close,
}

#[derive(Default)]
pub struct StartScreen {
    pub requests: Vec<StartRequest>,
    logo: Option<TextureHandle>,
}

fn hex(rgb: u32) -> Color32 {
    Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

/// "System", "Light" or "Dark", as the theme settings read (SSVM.SelectedTheme).
pub fn theme_choice(doc: &AppDoc) -> &'static str {
    if doc.bool("ThemeOptions.UseSystemTheme") {
        "System"
    } else if doc.str("ThemeOptions.Theme").eq_ignore_ascii_case("light") {
        "Light"
    } else {
        "Dark"
    }
}

/// SSVM.SelectedTheme's setter.
pub fn set_theme_choice(doc: &mut AppDoc, choice: &str) {
    if choice == "System" {
        doc.set("ThemeOptions.UseSystemTheme", true);
    } else {
        doc.set("ThemeOptions.Theme", choice);
        doc.set("ThemeOptions.UseSystemTheme", false);
    }
}

/// The small picture of a window on a theme tile (SSW.axaml:21-42), in ShareX's light or dark
/// colours whatever the current theme.
fn mini_window(p: &egui::Painter, r: ERect, dark: bool, accent: Color32) {
    let (frame, border, sidebar, side_border, line) = if dark { (0x272727, 0x3A3A3A, 0x222222, 0x333333, 0x454545) } else { (0xF5F5F7, 0xDBDBDF, 0xFDFDFD, 0xE5E5E8, 0xD4D4D8) };
    p.rect_filled(r, CornerRadius::same(6), hex(frame));
    let side = ERect::from_min_size(r.min, vec2(28.0, r.height()));
    p.rect_filled(side, CornerRadius { nw: 6, sw: 6, ne: 0, se: 0 }, hex(sidebar));
    p.vline(side.max.x - 0.5, r.y_range(), Stroke::new(1.0, hex(side_border)));
    let bar = |x: f32, y: f32, w: f32, h: f32, c: Color32| p.rect_filled(ERect::from_min_size(pos2(x, y), vec2(w, h)), CornerRadius::same((h / 2.0) as u8), c);
    let mut y = r.min.y + 10.0;
    bar(side.min.x + 7.0, y, 14.0, 4.0, accent);
    for _ in 0..3 {
        y += 10.0;
        bar(side.min.x + 7.0, y, 14.0, 4.0, hex(line));
    }
    let x = side.max.x + 10.0;
    bar(x, r.min.y + 10.0, 64.0, 5.0, hex(line));
    bar(x, r.min.y + 21.0, 96.0, 5.0, hex(line));
    bar(x, r.min.y + 32.0, 48.0, 5.0, hex(line));
    p.rect_filled(ERect::from_min_size(pos2(x, r.min.y + 48.0), vec2(46.0, 13.0)), CornerRadius::same(4), accent);
    p.rect_stroke(r, CornerRadius::same(6), Stroke::new(1.0, hex(border)), StrokeKind::Inside);
}

/// A choice tile (Border.tile): panel fill, 1 px border, corner 10; hover fill; the selected one
/// with a 2 px accent border, 1 px larger.
fn tile(ui: &mut egui::Ui, sx: &Sx, r: ERect, id: Id, selected: bool, enabled: bool) -> egui::Response {
    let resp = ui.interact(r, id, if enabled { Sense::click() } else { Sense::hover() });
    let p = ui.painter();
    let fill = if enabled && resp.hovered() { sx.control_hover } else { sx.bg_panel };
    if selected {
        let big = r.expand(1.0);
        p.rect_filled(big, CornerRadius::same(10), fill);
        p.rect_stroke(big, CornerRadius::same(10), Stroke::new(2.0, sx.accent_border), StrokeKind::Inside);
    } else {
        p.rect_filled(r, CornerRadius::same(10), fill);
        p.rect_stroke(r, CornerRadius::same(10), Stroke::new(1.0, sx.border), StrokeKind::Inside);
    }
    if enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

fn heading(p: &egui::Painter, sx: &Sx, x: f32, y: &mut f32, text: &str) {
    *y += SECTION_TOP;
    p.text(pos2(x + 2.0, *y), Align2::LEFT_TOP, text, theme::semibold(14.0), sx.text);
    *y += HEADING_H + SECTION_BOTTOM;
}

impl StartScreen {
    pub fn show(&mut self, ui: &mut egui::Ui, doc: &mut AppDoc, autostart: bool, dark: bool) {
        let sx = Sx::of(dark);
        let full = ui.max_rect();
        let p = ui.painter().clone();
        p.rect_filled(full, 0.0, sx.bg_main);
        let before = doc.clone();
        let x0 = full.min.x + MARGIN;
        let w = full.width() - 2.0 * MARGIN;

        // Footer: the note and Get started.
        let footer = ERect::from_min_max(pos2(x0, full.max.y - FOOTER_H + 20.0), pos2(x0 + w, full.max.y - 24.0));
        let label = "Get started";
        let bw = p.layout_no_wrap(label.into(), theme::semibold(13.0), Color32::WHITE).size().x + 48.0;
        let button = ERect::from_min_size(pos2(footer.max.x - bw, footer.min.y), vec2(bw, 40.0));
        let br = ui.interact(button, Id::NULL.with("ss-start"), Sense::click());
        p.rect_filled(button, CornerRadius::same(8), if br.hovered() { sx.accent_end } else { sx.accent });
        p.text(button.center(), Align2::CENTER_CENTER, label, theme::semibold(13.0), sx.on_accent);
        // IsDefault: Enter clicks it (there is no cancel button, so Escape does nothing).
        if br.clicked() || ui.input(|i| i.key_pressed(Key::Enter)) {
            self.requests.push(StartRequest::Close);
        }
        let note = p.layout("You can change these options anytime in Application settings.".into(), theme::ui(12.0), sx.text_secondary, button.min.x - 16.0 - x0);
        p.galley(pos2(x0, button.center().y - note.size().y / 2.0), note, sx.text_secondary);

        // The content scrolls above the footer when the screen is too short for all of it.
        let region = ERect::from_min_max(full.min, pos2(full.max.x, full.max.y - FOOTER_H));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(region));
        egui::ScrollArea::vertical().id_salt("ss-scroll").auto_shrink([false, false]).show(&mut child, |ui| {
            let (r, _) = ui.allocate_exact_size(vec2(region.width(), height() - FOOTER_H), Sense::hover());
            self.content(ui, r, doc, autostart, &sx);
        });

        if *doc != before {
            let theme_changed = theme_choice(doc) != theme_choice(&before);
            self.requests.push(StartRequest::Save);
            if theme_changed {
                self.requests.push(StartRequest::Theme);
            }
        }
    }
    /// Everything above the footer, drawn in `full` (the logo down to the settings list).
    fn content(&mut self, ui: &mut egui::Ui, full: ERect, doc: &mut AppDoc, autostart: bool, sx: &Sx) {
        let sx = *sx;
        let p = ui.painter().clone();
        let x0 = full.min.x + MARGIN;
        let w = full.width() - 2.0 * MARGIN;
        // Logo and thanks.
        let mut y = full.min.y + MARGIN;
        let logo = self.logo.get_or_insert_with(|| {
            let px = 144;
            let img = egui::ColorImage::from_rgba_unmultiplied([px as usize, px as usize], &crate::logo::rgba(px));
            crate::gfx::load_texture(ui.ctx(), "start-screen-logo", img, egui::TextureOptions::LINEAR)
        });
        p.image(logo.id(), ERect::from_center_size(pos2(full.center().x, y + 36.0), vec2(72.0, 72.0)), ERect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        y += 72.0 + 16.0;
        p.text(pos2(full.center().x, y + 16.0), Align2::CENTER_CENTER, "Thank you for downloading LawyerX", theme::semibold(24.0), sx.text);
        y += 32.0 + 6.0;

        // Theme.
        heading(&p, &sx, x0, &mut y, "Theme");
        let tw = (w - 2.0 * 12.0) / 3.0;
        let theme_on = honoured("ThemeOptions.Theme") && honoured("ThemeOptions.UseSystemTheme");
        let current = theme_choice(doc);
        for (k, (value, name)) in [("System", "Use system setting"), ("Light", "Light"), ("Dark", "Dark")].into_iter().enumerate() {
            let r = ERect::from_min_size(pos2(x0 + k as f32 * (tw + 12.0), y), vec2(tw, THEME_TILE_H));
            let resp = tile(ui, &sx, r, Id::NULL.with(("ss-theme", k)), current == value, theme_on);
            let mini = ERect::from_min_size(pos2(r.center().x - 93.0, r.min.y + 8.0), vec2(186.0, 84.0));
            match value {
                "System" => {
                    mini_window(&p, mini, false, sx.accent);
                    // The dark half, clipped to the polygon (140,0) (186,0) (186,84) (98,84).
                    let rows = 84;
                    for i in 0..rows {
                        let t = (i as f32 + 0.5) / rows as f32;
                        let left = mini.min.x + 140.0 - 42.0 * t;
                        let strip = ERect::from_min_max(pos2(left, mini.min.y + i as f32), pos2(mini.max.x, mini.min.y + i as f32 + 1.0));
                        mini_window(&p.with_clip_rect(strip), mini, true, sx.accent);
                    }
                }
                v => mini_window(&p, mini, v == "Dark", sx.accent),
            }
            p.text(pos2(r.center().x, mini.max.y + 8.0 + 8.5), Align2::CENTER_CENTER, name, theme::ui(13.0), sx.text);
            if resp.clicked() && current != value {
                set_theme_choice(doc, value);
            }
        }
        y += THEME_TILE_H;

        // Accent color.
        heading(&p, &sx, x0, &mut y, "Accent color");
        let follow = doc.bool("ThemeOptions.UseSystemAccentColor");
        let accent_on = honoured("ThemeOptions.AccentColorHex");
        let editable = accent_on && !follow;
        let current = u32::from_str_radix(doc.str("ThemeOptions.AccentColorHex").trim_start_matches('#'), 16).unwrap_or(ACCENTS[0]);
        let dim = |c: Color32, on: bool| if on { c } else { c.gamma_multiply(0.4) };
        let mut x = x0;
        for (k, rgb) in ACCENTS.iter().enumerate() {
            let r = ERect::from_min_size(pos2(x, y), vec2(SWATCH, SWATCH));
            let resp = ui.interact(r, Id::NULL.with(("ss-accent", k)), if editable { Sense::click() } else { Sense::hover() });
            let ring = if current == *rgb { sx.text } else if editable && resp.hovered() { sx.control_border } else { Color32::TRANSPARENT };
            p.circle_stroke(r.center(), 16.0, Stroke::new(2.0, dim(ring, editable)));
            p.circle_filled(r.center(), 12.0, dim(hex(*rgb), editable));
            if !accent_on {
                resp.on_hover_text(NOT_YET);
            } else if resp.clicked() {
                doc.set("ThemeOptions.AccentColorHex", format!("#{rgb:06X}"));
            }
            x += SWATCH + 2.0;
        }
        // The colour picker dropdown (64 wide): a swatch of the current colour and a chevron.
        let picker = ERect::from_min_size(pos2(x + 8.0, y + 2.0), vec2(64.0, 30.0));
        let pr = ui.interact(picker, Id::NULL.with("ss-picker"), Sense::hover());
        p.rect_filled(picker, CornerRadius::same(4), dim(sx.control, editable));
        p.rect_stroke(picker, CornerRadius::same(4), Stroke::new(1.0, sx.control_border), StrokeKind::Inside);
        p.rect_filled(ERect::from_min_size(pos2(picker.min.x + 8.0, picker.center().y - 8.0), vec2(24.0, 16.0)), CornerRadius::same(3), dim(hex(current), editable));
        crate::icons::modern(&p, "chevron-down", ERect::from_min_size(pos2(picker.max.x - 24.0, picker.min.y), vec2(16.0, picker.height())), 12.0, dim(sx.text, editable));
        if !accent_on {
            pr.on_hover_text(NOT_YET);
        }
        // Follow system accent color, right-aligned.
        let label = "Follow system accent color";
        let lw = p.layout_no_wrap(label.into(), theme::ui(13.0), Color32::WHITE).size().x + 28.0;
        let cr = ERect::from_min_size(pos2(x0 + w - lw, y + 1.0), vec2(lw, 32.0));
        let mut c = ui.new_child(egui::UiBuilder::new().max_rect(cr).layout(egui::Layout::left_to_right(egui::Align::Center)));
        let mut on = follow;
        let resp = crate::settingsui::check_box_response(&mut c, &sx, label, &mut on, honoured("ThemeOptions.UseSystemAccentColor"));
        if !honoured("ThemeOptions.UseSystemAccentColor") {
            resp.on_hover_text(NOT_YET);
        }
        if on != follow {
            doc.set("ThemeOptions.UseSystemAccentColor", on);
        }
        y += SWATCH;

        // Icon pack.
        heading(&p, &sx, x0, &mut y, "Icon pack");
        let pack_on = honoured("ThemeOptions.IconPack");
        let pack = if doc.str("ThemeOptions.IconPack") == "Legacy" { "Legacy" } else { "Modern" };
        let half = (w - 12.0) / 2.0;
        for (k, value) in ["Modern", "Legacy"].into_iter().enumerate() {
            let r = ERect::from_min_size(pos2(x0 + k as f32 * (half + 12.0), y), vec2(half, PACK_TILE_H));
            let resp = tile(ui, &sx, r, Id::NULL.with(("ss-pack", k)), pack == value, pack_on);
            let mut ix = r.min.x + 14.0;
            for name in ["camera", "screen-recording", "image-editor", "cloud-upload", "history"] {
                let ir = ERect::from_min_size(pos2(ix, r.center().y - 10.0), vec2(20.0, 20.0));
                if value == "Modern" {
                    crate::icons::modern(&p, name, ir, 20.0, dim(sx.text, pack_on));
                } else {
                    crate::icons::paint(&p, name, ir, 20.0, !pack_on);
                }
                ix += 20.0 + 12.0;
            }
            p.text(pos2(r.max.x - 14.0, r.center().y), Align2::RIGHT_CENTER, value, theme::ui(13.0), dim(sx.text, pack_on));
            if !pack_on {
                resp.on_hover_text(NOT_YET);
            } else if resp.clicked() {
                doc.set("ThemeOptions.IconPack", value);
            }
        }
        y += PACK_TILE_H;

        // Spacing.
        heading(&p, &sx, x0, &mut y, "Spacing");
        let spacing_on = honoured("ThemeOptions.CompactMode");
        let compact = doc.bool("ThemeOptions.CompactMode");
        for (k, (is_compact, name)) in [(false, "Spacious"), (true, "Compact")].into_iter().enumerate() {
            let r = ERect::from_min_size(pos2(x0 + k as f32 * (half + 12.0), y), vec2(half, PACK_TILE_H));
            let resp = tile(ui, &sx, r, Id::NULL.with(("ss-spacing", k)), compact == is_compact, spacing_on);
            let gap = if is_compact { 2.0 } else { 6.0 };
            let total = 3.0 * 4.0 + 2.0 * gap;
            let mut by = r.center().y - total / 2.0;
            for bw in [72.0, 56.0, 64.0] {
                p.rect_filled(ERect::from_min_size(pos2(r.min.x + 14.0, by), vec2(bw, 4.0)), CornerRadius::same(2), dim(sx.text_secondary, spacing_on).gamma_multiply(0.6));
                by += 4.0 + gap;
            }
            p.text(pos2(r.max.x - 14.0, r.center().y), Align2::RIGHT_CENTER, name, theme::ui(13.0), dim(sx.text, spacing_on));
            if !spacing_on {
                resp.on_hover_text(NOT_YET);
            } else if resp.clicked() && compact != is_compact {
                // As the settings window: compact mode is a preset, so it drops per-area spacings.
                for k in ["SidebarSpacing", "MenuSpacing", "ToolMenuSpacing", "SettingsSpacing"] {
                    doc.set(&format!("ThemeOptions.{k}"), serde_json::Value::Null);
                }
                doc.set("ThemeOptions.CompactMode", is_compact);
            }
        }
        y += PACK_TILE_H;

        // General: Language and Run when Windows starts.
        y += 24.0;
        let list = ERect::from_min_size(pos2(x0, y), vec2(w, 2.0 * ROW_H + 1.0 + 2.0));
        p.rect_filled(list, CornerRadius::same(10), sx.bg_panel);
        p.rect_stroke(list, CornerRadius::same(10), Stroke::new(1.0, sx.border), StrokeKind::Inside);
        let row1 = ERect::from_min_size(pos2(list.min.x + 16.0, list.min.y + 1.0), vec2(w - 32.0, ROW_H));
        let row2 = ERect::from_min_size(pos2(row1.min.x, row1.max.y + 1.0), vec2(row1.width(), ROW_H));
        p.hline(list.min.x + 1.0..=list.max.x - 1.0, row1.max.y + 0.5, Stroke::new(1.0, sx.border));
        for (row, icon, title) in [(row1, "language", "Language"), (row2, "rocket", "Run LawyerX when Windows starts")] {
            crate::icons::modern(&p, icon, ERect::from_min_size(pos2(row.min.x, row.center().y - 11.0), vec2(22.0, 22.0)), 18.0, sx.accent_icon);
            p.text(pos2(row.min.x + 22.0 + 12.0, row.center().y), Align2::LEFT_CENTER, title, theme::ui(14.0), sx.text);
        }
        // Language: a combo box 200 wide; LawyerX has its English text only.
        let lang_on = honoured("Language");
        let combo = ERect::from_min_size(pos2(row1.max.x - 200.0, row1.center().y - 17.0), vec2(200.0, 34.0));
        let cr = ui.interact(combo, Id::NULL.with("ss-language"), Sense::hover());
        p.rect_filled(combo, CornerRadius::same(4), dim(sx.control, lang_on));
        p.rect_stroke(combo, CornerRadius::same(4), Stroke::new(1.0, sx.control_border), StrokeKind::Inside);
        crate::icons::modern(&p, "language", ERect::from_min_size(pos2(combo.min.x + 10.0, combo.center().y - 8.0), vec2(16.0, 16.0)), 16.0, dim(sx.text, lang_on));
        p.text(pos2(combo.min.x + 10.0 + 16.0 + 8.0, combo.center().y), Align2::LEFT_CENTER, "Automatic", theme::ui(13.0), dim(sx.text, lang_on));
        crate::icons::modern(&p, "chevron-down", ERect::from_min_size(pos2(combo.max.x - 26.0, combo.min.y), vec2(16.0, combo.height())), 12.0, dim(sx.text, lang_on));
        if !lang_on {
            cr.on_hover_text(NOT_YET);
        }
        // A toggle switch (40 x 20).
        let track = ERect::from_min_size(pos2(row2.max.x - 40.0, row2.center().y - 10.0), vec2(40.0, 20.0));
        let tr = ui.interact(track.expand(4.0), Id::NULL.with("ss-autostart"), Sense::click());
        if autostart {
            p.rect_filled(track, CornerRadius::same(10), if tr.hovered() { sx.accent_end } else { sx.accent });
            p.circle_filled(pos2(track.max.x - 10.0, track.center().y), 6.0, sx.on_accent);
        } else {
            p.rect_filled(track, CornerRadius::same(10), if tr.hovered() { sx.control_hover } else { Color32::TRANSPARENT });
            p.rect_stroke(track, CornerRadius::same(10), Stroke::new(1.0, sx.text), StrokeKind::Inside);
            p.circle_filled(pos2(track.min.x + 10.0, track.center().y), 5.0, sx.text);
        }
        if tr.clicked() {
            self.requests.push(StartRequest::SetAutostart(!autostart));
        }

    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_theme_choice_covers_both_settings() {
        let mut doc = AppDoc::default();
        assert_eq!(theme_choice(&doc), "Dark", "ShareX's default");
        set_theme_choice(&mut doc, "System");
        assert_eq!(theme_choice(&doc), "System");
        set_theme_choice(&mut doc, "Light");
        assert_eq!(theme_choice(&doc), "Light");
        assert!(!doc.bool("ThemeOptions.UseSystemTheme"));
    }

    #[test]
    fn the_window_fits_a_1080p_screen() {
        let h = height();
        assert!(h > 700.0 && h < 1000.0, "{h}");
    }

    #[test]
    fn the_first_accent_is_sharex_s_default() {
        let doc = AppDoc::default();
        assert_eq!(doc.str("ThemeOptions.AccentColorHex").trim_start_matches('#'), format!("{:06X}", ACCENTS[0]));
    }
}
