//! Application settings, ported from ShareX 22.5's ApplicationSettingsWindow
//! (docs/port/application-settings-spec.md lists every page and control): twelve pages with
//! search, every control bound to its ApplicationConfig field. Fields LawyerX does not act on
//! yet are shown in place, greyed out.

use crate::appsettings::AppDoc;
use crate::bind::Ctx;
use crate::jobs::Job;
use crate::settings::Settings;
use crate::settingsui::{NavItem, PageUi, SettingsUi};
use crate::sx::Sx;
use serde_json::Value;

pub const SIZE: (f32, f32) = (950.0, 720.0);

/// What the window asks of the app.
#[derive(Clone, Debug, PartialEq)]
pub enum AppRequest {
    Save,
    /// A colour button: pick a colour for this field, starting from this one ([r, g, b, a]).
    PickColor(String, [u8; 4]),
    /// Settings that change how the app looks or what it shows (theme, tray).
    Refresh,
    /// Hotkeys were switched off or on: register them again.
    Rebind,
    /// Choose the recordings folder (LawyerX's own), or go back to the default (false).
    PickRecordingsFolder(bool),
    SetAutostart(bool),
    SetExplorerMenu(bool),
    /// "Edit with LawyerX Image editor" in Explorer.
    SetEditMenu(bool),
    /// LawyerX in Explorer's "Send to" menu.
    SetSendTo(bool),
    PickScreenshotsFolder,
    OpenScreenshotsFolder,
    /// LawyerX's import of a ShareX setup.
    ImportShareX,
    /// Open ShareX's quick task menu editor.
    EditQuickTaskMenu,
    /// CheckDevBuildAsync: the development build, offered if it is not the one running.
    InstallDevBuild,
    /// Print > "Image print settings...".
    ImagePrintSettings,
    /// Settings > Export...: a backup with the settings and/or the history.
    ExportBackup { settings: bool, history: bool },
    /// Settings > Import...
    ImportBackup,
    /// Settings > Reset settings... (asks first).
    ResetSettings,
}

/// The Export and import card's state (ApplicationSettingsViewModel's ExportSettings,
/// ExportHistory and IsBusy; not saved).
#[derive(Clone, Copy, Debug)]
pub struct BackupUi {
    pub settings: bool,
    pub history: bool,
    pub busy: bool,
}

impl Default for BackupUi {
    fn default() -> Self {
        Self { settings: true, history: true, busy: false }
    }
}

/// State read from Windows when the window opens (the Integration page).
#[derive(Clone, Debug, Default)]
pub struct Integration {
    pub autostart: bool,
    pub explorer_menu: bool,
    pub edit_menu: bool,
    pub send_to: bool,
}

pub struct AppWin {
    pub ui: SettingsUi,
    pub requests: Vec<AppRequest>,
    pub integration: Integration,
    pub backup: BackupUi,
    pub clip: crate::clipedit::ClipUi,
    /// Which part the spacing preview draws (not saved; follows the last slider moved).
    pub spacing_preview: usize,
}

fn nav() -> Vec<NavItem> {
    vec![
        NavItem::new("general", "General", "settings"),
        NavItem::new("theme", "Theme", "palette"),
        NavItem::new("integration", "Integration", "plug"),
        NavItem::new("paths", "Paths", "folder"),
        NavItem::new("settings", "Settings", "database-backup"),
        NavItem::new("main-window", "Main window", "monitor"),
        NavItem::new("clipboard-formats", "Clipboard formats", "clipboard-list"),
        NavItem::new("upload", "Upload", "upload"),
        NavItem::new("history", "History", "history"),
        NavItem::new("print", "Print", "printer"),
        NavItem::new("proxy", "Proxy", "network"),
        NavItem::new("advanced", "Advanced", "sliders"),
    ]
}

impl AppWin {
    pub fn new() -> Self {
        Self { ui: SettingsUi::new("general"), requests: Vec::new(), integration: Integration::default(), backup: BackupUi::default(), clip: Default::default(), spacing_preview: 0 }
    }

    pub fn show(&mut self, ui: &mut egui::Ui, s: &mut Settings, dark: bool) {
        let sx = Sx::of(dark);
        let mut doc = s.app_doc().clone();
        let before = doc.clone();
        let screenshots = s.save_dir();
        let recordings = s.video_dir();
        let recordings_custom = s.recording.dir.is_some();
        let mut integ = self.integration.clone();
        let mut out: Vec<AppRequest> = Vec::new();
        let items = nav();
        let mut backup = self.backup;
        let mut spacing_preview_area = self.spacing_preview;
        let clip = &mut self.clip;
        self.ui.show(ui, &sx, &items, |id, p| {
            let mut c = Ctx::new(&mut doc, false);
            match id {
                "general" => {
                    let (quick, dev) = general_page(p, &mut c);
                    if quick {
                        out.push(AppRequest::EditQuickTaskMenu);
                    }
                    if dev {
                        out.push(AppRequest::InstallDevBuild);
                    }
                }
                "theme" => theme_page(p, &mut c, &mut spacing_preview_area),
                "integration" => integration_page(p, &mut integ, &mut out),
                "paths" => paths_page(p, &mut c, &screenshots, (&recordings, recordings_custom), &mut out),
                "settings" => settings_page(p, &mut c, &mut backup, &mut out),
                "main-window" => main_window_page(p, &mut c),
                "clipboard-formats" => crate::clipedit::page(p, c.doc, clip),
                "upload" => upload_page(p, &mut c),
                "history" => history_page(p, &mut c),
                "print" => {
                    if print_page(p, &mut c) {
                        out.push(AppRequest::ImagePrintSettings);
                    }
                }
                "proxy" => proxy_page(p, &mut c),
                "advanced" => advanced_page(p, &mut c),
                _ => {}
            }
        });
        if integ.autostart != self.integration.autostart {
            out.push(AppRequest::SetAutostart(integ.autostart));
        }
        if integ.explorer_menu != self.integration.explorer_menu {
            out.push(AppRequest::SetExplorerMenu(integ.explorer_menu));
        }
        if integ.edit_menu != self.integration.edit_menu {
            out.push(AppRequest::SetEditMenu(integ.edit_menu));
        }
        if integ.send_to != self.integration.send_to {
            out.push(AppRequest::SetSendTo(integ.send_to));
        }
        self.integration = integ;
        self.backup = backup;
        self.spacing_preview = spacing_preview_area;
        // The clipboard format editor, over the whole window.
        if self.clip.edit.is_some() {
            let full = ui.ctx().content_rect();
            let clip = &mut self.clip;
            let doc = &mut doc;
            egui::Area::new(egui::Id::NULL.with("clipboard-format-editor"))
                .order(egui::Order::Middle)
                .fade_in(false)
                .constrain(false)
                .fixed_pos(full.min)
                .show(ui.ctx(), |ui| crate::clipedit::editor(ui, full, &sx, dark, clip, doc));
        }
        if let Some((path, c)) = self.ui.pick.take() {
            out.push(AppRequest::PickColor(path, c));
        }
        if doc != before {
            let hotkeys = doc.bool("DisableHotkeys") != before.bool("DisableHotkeys");
            *s.app_mut() = doc;
            out.push(AppRequest::Save);
            out.push(AppRequest::Refresh);
            if hotkeys {
                out.push(AppRequest::Rebind);
            }
        }
        self.requests.extend(out);
    }
}

impl Default for AppWin {
    fn default() -> Self {
        Self::new()
    }
}

/// Every HotkeyType, for the tray action drop-downs (in ShareX's order, LawyerX's last).
fn job_options() -> Vec<(String, &'static str)> {
    Job::ALL.iter().map(|j| (format!("{j:?}"), j.name())).collect()
}

/// Returns whether "Edit quick task menu..." was clicked.
/// The General page; true for each of Edit quick task menu and Install dev build pressed.
fn general_page(p: &mut PageUi, c: &mut Ctx<AppDoc>) -> (bool, bool) {
    let mut edit_quick = false;
    let mut dev_build = false;
    p.card("Application", |p| {
        c.label_w = 190.0;
        c.combo(p, "Language:", "Language", &[("Automatic", "Automatic")], None);
        c.check(p, "Show tray icon", "ShowTray");
        let tray = c.doc.bool("ShowTray");
        p.enabled(tray, |p| c.check(p, "Minimize to tray on start", "SilentRun"));
        c.check(p, "Show progress in tray icon", "TrayIconProgressEnabled");
        c.check(p, "Show progress in taskbar button", "TaskbarProgressEnabled");
        c.check(p, "Use white LawyerX icon", "UseWhiteShareXIcon");
        c.check(p, "Remember main window position", "RememberMainFormPosition");
        c.check(p, "Remember main window size", "RememberMainFormSize");
    });
    p.card("Tray actions", |p| {
        c.label_w = 220.0;
        let jobs = job_options();
        let opts: Vec<(&str, &str)> = jobs.iter().map(|(v, t)| (v.as_str(), *t)).collect();
        // Tasks LawyerX cannot run yet are listed greyed out.
        let available: Vec<bool> = Job::ALL.iter().map(|j| j.supported() || *j == Job::None).collect();
        c.combo_some(p, "On tray icon double left click:", "TrayLeftDoubleClickAction", &opts, &available);
        c.combo_some(p, "On tray icon left click:", "TrayLeftClickAction", &opts, &available);
        c.combo_some(p, "On tray icon middle click:", "TrayMiddleClickAction", &opts, &available);
        if p.button("Edit quick task menu...") {
            edit_quick = true;
        }
    });
    p.card("Updates", |p| {
        c.label_w = 190.0;
        c.check(p, "Automatically check for updates", "AutoCheckUpdate");
        let auto = c.doc.bool("AutoCheckUpdate");
        p.enabled(auto, |p| c.combo(p, "Update channel:", "UpdateChannel", &[("Release", "Release"), ("PreRelease", "Pre-release")], None));
        if p.button("Install dev build...") {
            dev_build = true;
        }
    });
    (edit_quick, dev_build)
}

/// ThemeOptions.ResetSpacing: every area follows Compact mode again.
fn reset_spacing(doc: &mut AppDoc) {
    for (_, _, path) in crate::spacing::AREAS {
        doc.set(path, Value::Null);
    }
}

/// SpacingPreview: a piece of the main window drawn at the chosen area's spacing.
fn spacing_preview(ui: &mut egui::Ui, sx: &Sx, area: usize) {
    use crate::sx as s;
    use egui::{pos2, vec2, Align2, CornerRadius, Rect, Sense, Stroke, StrokeKind};
    let font = crate::theme::ui(s::FONT);
    let h = match area {
        0 => 4.0 * (s::nav_button_h() + 2.0) + 2.0 * s::nav_margin() + 16.0,
        1 => 5.0 * s::menu_item_h() + 2.0 * 2.0 + 18.0,
        _ => {
            use crate::spacing::{px, Area::ToolMenus as T};
            2.0 * px(T, 26.0, 34.0) + 2.0 * px(T, 6.0, 10.0) + 60.0
        }
    };
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
    let p = ui.painter();
    p.rect_filled(r, CornerRadius::same(6), sx.bg_main);
    p.rect_stroke(r, CornerRadius::same(6), Stroke::new(1.0, sx.border), StrokeKind::Inside);
    let o = r.min + vec2(8.0, 8.0);
    match area {
        0 => {
            let w = s::nav_min_w();
            let panel = Rect::from_min_size(o, vec2(w, h - 16.0));
            p.rect_filled(panel, 0.0, sx.bg_toolbar);
            let mut y = panel.min.y + s::nav_margin();
            for (i, (icon, label)) in [("camera", "Capture"), ("upload", "Upload"), ("wrench", "Tools"), ("history", "History")].into_iter().enumerate() {
                let b = Rect::from_min_size(pos2(panel.min.x + s::nav_margin(), y), vec2(w - 2.0 * s::nav_margin(), s::nav_button_h()));
                if i == 0 {
                    p.rect_filled(b, CornerRadius::same(4), sx.control_hover);
                }
                crate::icons::modern(p, icon, Rect::from_min_size(pos2(b.min.x + s::nav_pad_x(), b.min.y), vec2(16.0, b.height())), 16.0, sx.accent_icon);
                p.text(pos2(b.min.x + s::nav_pad_x() + 16.0 + s::nav_label_gap(), b.center().y), Align2::LEFT_CENTER, label, font.clone(), sx.text);
                y += s::nav_button_h() + 2.0;
            }
        }
        1 => {
            let w = 220.0;
            let panel = Rect::from_min_size(o, vec2(w, 5.0 * s::menu_item_h() + 4.0));
            p.rect_filled(panel, CornerRadius::same(6), sx.bg_menu);
            p.rect_stroke(panel, CornerRadius::same(6), Stroke::new(1.0, sx.border), StrokeKind::Inside);
            for (i, (icon, label)) in [("region", "Region..."), ("fullscreen", "Fullscreen"), ("window", "Window"), ("screen-recording", "Screen recording..."), ("scrolling-capture", "Scrolling capture...")].into_iter().enumerate() {
                let row = Rect::from_min_size(pos2(panel.min.x + s::menu_pad().0, panel.min.y + 2.0 + i as f32 * s::menu_item_h()), vec2(w - 2.0 * s::menu_pad().0, s::menu_item_h()));
                if i == 0 {
                    p.rect_filled(row, CornerRadius::same(4), sx.control_hover);
                }
                crate::icons::modern(p, icon, Rect::from_min_size(pos2(row.min.x + s::menu_item_pad_x(), row.min.y), vec2(16.0, row.height())), 16.0, sx.accent_icon);
                p.text(pos2(row.min.x + s::menu_item_pad_x() + 24.0, row.center().y), Align2::LEFT_CENTER, label, font.clone(), sx.text);
            }
        }
        _ => {
            use crate::spacing::{px, text_px, Area::ToolMenus as T};
            let (bh, pad, gap, bpad) = (px(T, 26.0, 34.0), px(T, 6.0, 10.0), px(T, 6.0, 8.0), px(T, 6.0, 8.0));
            let col = 170.0;
            let panel = Rect::from_min_size(o, vec2(3.0 * col + 2.0 * pad, h - 16.0));
            p.rect_filled(panel, CornerRadius::same(8), sx.bg_menu);
            p.rect_stroke(panel, CornerRadius::same(8), Stroke::new(1.0, sx.border), StrokeKind::Inside);
            let head = crate::theme::ui(text_px(T, 14.0, 16.0));
            p.text(pos2(panel.center().x, panel.min.y + pad + 10.0), Align2::CENTER_CENTER, "Tools", head, sx.accent_text);
            let y0 = panel.min.y + pad + 24.0;
            for (n, (icon, label)) in [("palette", "Color picker..."), ("ruler", "Ruler..."), ("image-editor", "Image editor..."), ("qr-code", "QR code..."), ("text-recognition", "OCR..."), ("monitor-test", "Monitor test...")].into_iter().enumerate() {
                let cell = Rect::from_min_size(pos2(panel.min.x + pad + (n % 3) as f32 * col, y0 + (n / 3) as f32 * bh), vec2(col, bh));
                crate::icons::modern(p, icon, Rect::from_min_size(pos2(cell.min.x + bpad, cell.min.y), vec2(16.0, bh)), 16.0, sx.accent_icon);
                p.text(pos2(cell.min.x + bpad + 16.0 + gap, cell.center().y), Align2::LEFT_CENTER, label, font.clone(), sx.text);
            }
        }
    }
}

fn theme_page(p: &mut PageUi, c: &mut Ctx<AppDoc>, preview: &mut usize) {
    p.card("Application theme", |p| {
        c.label_w = 190.0;
        c.check(p, "Follow system theme", "ThemeOptions.UseSystemTheme");
        if !c.doc.bool("ThemeOptions.UseSystemTheme") {
            c.combo(p, "Theme:", "ThemeOptions.Theme", &[("Dark", "Dark"), ("Light", "Light")], None);
        }
        c.check(p, "Always show full-width scroll bars", "ThemeOptions.AlwaysExpandScrollBars");
    });
    p.card("Spacing", |p| {
        c.label_w = 190.0;
        let was_compact = c.doc.bool("ThemeOptions.CompactMode");
        c.check(p, "Compact mode", "ThemeOptions.CompactMode");
        if c.doc.bool("ThemeOptions.CompactMode") != was_compact {
            // Compact mode is a preset for the spacing sliders, so switching it drops any slider adjustments.
            reset_spacing(c.doc);
        }
        for (area, label, path) in crate::spacing::AREAS {
            let v = crate::spacing::get(c.doc, area);
            if let Some(n) = p.slider(label, 190.0, v as f64, (crate::spacing::COMPACT as f64, crate::spacing::MAXIMUM as f64), &crate::spacing::text(v)) {
                let n = crate::spacing::snap(n);
                if n != v {
                    c.doc.set(path, n);
                    // Show the part being adjusted (the settings windows have no preview: this is one).
                    if area != crate::spacing::Area::SettingsWindows {
                        *preview = area as usize;
                    }
                }
            }
        }
        if p.button("Reset") {
            reset_spacing(c.doc);
        }
        p.row_w("Preview:", 190.0, None, |p| p.combo("spacing-preview", preview, &["Sidebar", "Menus", "Tool menus"], &[true; 3]));
        p.custom(&[], |ui, sx, _| spacing_preview(ui, sx, *preview));
    });
    p.card("Icons", |p| {
        c.label_w = 190.0;
        c.combo(p, "Icon pack:", "ThemeOptions.IconPack", &[("Modern", "Modern"), ("Legacy", "Legacy")], None);
    });
    p.card("Accent color", |p| {
        c.label_w = 190.0;
        c.check(p, "Follow system accent color", "ThemeOptions.UseSystemAccentColor");
        if !c.doc.bool("ThemeOptions.UseSystemAccentColor") {
            let rgb = crate::accent::parse_hex(c.doc.str("ThemeOptions.AccentColorHex")).unwrap_or(crate::accent::DEFAULT);
            let current = [rgb[0], rgb[1], rgb[2], 255];
            if p.row_w("Accent color:", 190.0, None, |p| p.color_button(current)) == Some(true) {
                p.pick = Some(("ThemeOptions.AccentColorHex".into(), current));
            }
        }
    });
}

fn integration_page(p: &mut PageUi, integ: &mut Integration, _out: &mut Vec<AppRequest>) {
    p.card("Windows", |p| {
        p.check("Run LawyerX when Windows starts", &mut integ.autostart);
        p.check("Show \"Upload with LawyerX\" button in Windows Explorer context menu", &mut integ.explorer_menu);
        p.check("Show \"Edit with LawyerX Image editor\" button in Windows Explorer context menu", &mut integ.edit_menu);
        p.check("Show LawyerX in \"Send to\" menu", &mut integ.send_to);
    });
    // ShareX's Chrome extension and Firefox addon cards are left out: no browser extension.
}

fn paths_page(p: &mut PageUi, c: &mut Ctx<AppDoc>, screenshots: &std::path::Path, recordings: (&std::path::Path, bool), out: &mut Vec<AppRequest>) {
    p.card("LawyerX personal folder", |p| {
        let home = crate::settings::home().display().to_string();
        let mut v = String::new();
        p.enabled(false, |p| {
            p.text_with_buttons(&mut v, &[("Browse...", false), ("Open...", false)]);
        });
        p.hint(&home);
        p.hint("Changes to the personal folder are stored immediately and take effect after restart.");
    });
    p.card("Screenshots folder", |p| {
        c.label_w = 210.0;
        c.check(p, "Use custom screenshots folder", "UseCustomScreenshotsPath");
        let mut path = c.doc.str("CustomScreenshotsPath").to_string();
        let (changed, clicked) = p.text_with_buttons(&mut path, &[("Browse...", true)]);
        if changed {
            c.doc.set("CustomScreenshotsPath", path);
        }
        let browse = clicked == Some(0);
        if browse {
            out.push(AppRequest::PickScreenshotsFolder);
        }
        c.text(p, "Sub folder pattern:", "SaveImageSubFolderPattern");
        c.text(p, "Sub folder pattern for window:", "SaveImageSubFolderPatternWindow");
        let sub = crate::pipeline::folder_from_pattern(c.doc.str("SaveImageSubFolderPattern"), crate::clock::Local::now(), "", "");
        let preview = sub.map(|s| screenshots.join(s)).unwrap_or_else(|| screenshots.to_path_buf()).display().to_string();
        let mut open = false;
        p.line(|p| {
            p.label(&preview);
            open = p.button("Open...");
        });
        if open {
            out.push(AppRequest::OpenScreenshotsFolder);
        }
    });
    // LawyerX's own: recordings are kept apart from screenshots.
    p.card("Recordings folder", |p| {
        p.label(&recordings.0.display().to_string());
        p.line(|p| {
            if p.button("Browse...") {
                out.push(AppRequest::PickRecordingsFolder(true));
            }
            p.enabled(recordings.1, |p| {
                if p.button("Default") {
                    out.push(AppRequest::PickRecordingsFolder(false));
                }
            });
        });
    });
}

fn settings_page(p: &mut PageUi, c: &mut Ctx<AppDoc>, b: &mut BackupUi, out: &mut Vec<AppRequest>) {
    p.card("Export and import", |p| {
        p.hint("Do not share an exported backup. It can contain private information such as account details and upload history.");
        p.line(|p| {
            p.check("Settings", &mut b.settings);
            p.check("History", &mut b.history);
        });
        let idle = !b.busy;
        p.line(|p| {
            // CanExport: not busy, and something to export.
            if p.enabled(idle && (b.settings || b.history), |p| p.button("Export...")) {
                out.push(AppRequest::ExportBackup { settings: b.settings, history: b.history });
            }
            if p.enabled(idle, |p| p.button("Import...")) {
                out.push(AppRequest::ImportBackup);
            }
            if p.enabled(idle, |p| p.button("Reset settings...")) {
                out.push(AppRequest::ResetSettings);
            }
        });
        // LawyerX's own: bring a ShareX setup over (hotkeys, settings, uploaders, history).
        if p.button("Import from ShareX...") {
            out.push(AppRequest::ImportShareX);
        }
    });
    p.card("Automatic cleanup", |p| {
        c.label_w = 190.0;
        c.check(p, "Automatically cleanup old backup files", "AutoCleanupBackupFiles");
        c.check(p, "Automatically cleanup old log files", "AutoCleanupLogFiles");
        c.number(p, "Number of files to keep:", "CleanupKeepFileCount", 1.0, 10000.0, 1.0, 0, None);
    });
}

fn main_window_page(p: &mut PageUi, c: &mut Ctx<AppDoc>) {
    p.card("", |p| {
        c.label_w = 180.0;
        c.combo(p, "Task view mode:", "TaskViewMode", &[("ListView", "List view"), ("ThumbnailView", "Thumbnail view")], None);
    });
    p.card("List view", |p| {
        c.label_w = 180.0;
        c.check(p, "Show columns", "ShowColumns");
        c.combo(p, "Image preview visibility:", "ImagePreview", &[("Show", "Show"), ("Hide", "Hide"), ("Automatic", "Automatic")], None);
        c.combo(p, "Image preview location:", "ImagePreviewLocation", &[("Side", "Side"), ("Bottom", "Bottom")], None);
    });
    p.card("Thumbnail view", |p| {
        c.label_w = 180.0;
        c.check(p, "Show title", "ShowThumbnailTitle");
        c.combo(p, "Title location:", "ThumbnailTitleLocation", &[("Top", "Top"), ("Bottom", "Bottom")], None);
        // Width x height, 50 to 500 each, and Reset (200 x 150).
        let size = c.doc.str("ThumbnailSize").to_string();
        let mut it = size.split(',').map(|x| x.trim().parse::<i64>().unwrap_or(0));
        let (mut w, mut h) = (it.next().unwrap_or(200).clamp(50, 500) as f64, it.next().unwrap_or(150).clamp(50, 500) as f64);
        let mut reset = false;
        let changed = p.row_w("Thumbnail size:", 180.0, None, |p| {
            let mut ch = false;
            p.line(|p| {
                ch |= p.number(&mut w, 50.0, 500.0, 1.0, 0);
                p.label("\u{d7}");
                ch |= p.number(&mut h, 50.0, 500.0, 1.0, 0);
                reset = p.button("Reset");
            });
            ch
        });
        if reset {
            c.doc.set("ThumbnailSize", "200, 150");
        } else if changed == Some(true) {
            c.doc.set("ThumbnailSize", format!("{}, {}", w.round() as i64, h.round() as i64));
        }
        c.combo(
            p,
            "Thumbnail click action:",
            "ThumbnailClickAction",
            &[("Default", "Default"), ("Select", "Select"), ("OpenImageViewer", "Open image viewer"), ("OpenFile", "Open file"), ("OpenFolder", "Open folder"), ("OpenURL", "Open URL"), ("EditImage", "Edit image")],
            None,
        );
    });
}

fn upload_page(p: &mut PageUi, c: &mut Ctx<AppDoc>) {
    p.card("", |p| {
        c.label_w = 240.0;
        c.number(p, "Simultaneous upload limit:", "UploadLimit", 0.0, 25.0, 1.0, 0, None);
        p.hint("0 disables the limit");
        let binary = c.doc.bool("BinaryUnits");
        let sizes: Vec<String> = (0..14u32)
            .map(|pw| {
                let bytes = 1024f64 * 2f64.powi(pw as i32);
                if binary { format!("{} KiB", (bytes / 1024.0).round()) } else { format!("{} KB", (bytes / 1000.0).round()) }
            })
            .collect();
        let values: Vec<String> = (0..14).map(|i: i32| i.to_string()).collect();
        let mut i = c.doc.num("BufferSizePower").clamp(0.0, 13.0) as usize;
        let texts: Vec<&str> = sizes.iter().map(String::as_str).collect();
        let _ = values;
        if p.row_w("Buffer size:", 240.0, None, |p| p.combo("buffer-size", &mut i, &texts, &[true; 14])) == Some(true) {
            c.doc.set("BufferSizePower", i as i64);
        }
        c.number(p, "Number of times to retry if upload fails:", "MaxUploadFailRetry", 0.0, 5.0, 1.0, 0, None);
    });
}

fn history_page(p: &mut PageUi, c: &mut Ctx<AppDoc>) {
    p.card("History", |p| {
        c.check(p, "Save tasks to history", "HistorySaveTasks");
        c.check(p, "Only save if URL is not empty", "HistoryCheckURL");
        c.check(p, "Make text in captures searchable in history", "HistorySaveOCRText");
    });
    p.card("Recent tasks", |p| {
        c.label_w = 230.0;
        c.check(p, "Save recent tasks", "RecentTasksSave");
        c.number(p, "Maximum number of tasks to save:", "RecentTasksMaxCount", 1.0, 10000.0, 1.0, 0, None);
        c.check(p, "Show recent tasks in main window on startup", "RecentTasksShowInMainWindow");
        c.check(p, "Show recent tasks in tray menu", "RecentTasksShowInTrayMenu");
        c.check(p, "In tray menu show most recent tasks first", "RecentTasksTrayMenuMostRecentFirst");
    });
}

/// True when "Image print settings..." was pressed.
fn print_page(p: &mut PageUi, c: &mut Ctx<AppDoc>) -> bool {
    let mut open = false;
    p.card("", |p| {
        c.label_w = 190.0;
        c.check(p, "Don't show image print settings dialog", "DontShowPrintSettingsDialog");
        open = p.button("Image print settings...");
        // Stored inverted: the check is "don't show", the field is ShowPrintDialog.
        c.check_inv(p, "Don't show Windows print dialog", "PrintSettings.ShowPrintDialog", true);
        if !c.doc.bool("PrintSettings.ShowPrintDialog") {
            c.text(p, "Default printer override:", "PrintSettings.DefaultPrinterOverride");
        }
    });
    open
}

fn proxy_page(p: &mut PageUi, c: &mut Ctx<AppDoc>) {
    p.card("", |p| {
        c.label_w = 170.0;
        c.combo(p, "Proxy configuration:", "ProxySettings.ProxyMethod", &[("None", "None"), ("Manual", "Manual"), ("Automatic", "Automatic")], None);
        let method = c.doc.str("ProxySettings.ProxyMethod").to_string();
        p.enabled(method != "None", |p| {
            c.text(p, "Username:", "ProxySettings.Username");
            // The password is never shown as text here.
            let mut password = c.doc.str("ProxySettings.Password").to_string();
            if p.row_w("Password:", 170.0, None, |p| p.password(&mut password)) == Some(true) {
                c.doc.set("ProxySettings.Password", password);
            }
        });
        p.enabled(method == "Manual", |p| {
            c.text(p, "Host:", "ProxySettings.Host");
            c.number(p, "Port:", "ProxySettings.Port", 0.0, 65535.0, 1.0, 0, None);
        });
    });
}

fn advanced_page(p: &mut PageUi, c: &mut Ctx<AppDoc>) {
    p.card("Application", |p| {
        c.label_w = 240.0;
        c.check(p, "Use binary units", "BinaryUnits");
        c.check(p, "Show the most recent task first", "ShowMostRecentTaskFirst");
        c.check(p, "Show only customized workflows", "WorkflowsOnlyShowEdited");
        c.check(p, "Automatically expand the capture menu", "TrayAutoExpandCaptureMenu");
        c.check(p, "Ask for confirmation before deleting files", "ShowFileDeleteConfirmation");
        c.text(p, "Browser path", "BrowserPath");
        c.check(p, "Save settings after a task completes", "SaveSettingsAfterTaskCompleted");
        c.check(p, "Developer mode", "DevMode");
    });
    p.card("Hotkeys", |p| {
        c.label_w = 240.0;
        c.check(p, "Disable hotkeys", "DisableHotkeys");
        c.check(p, "Disable hotkeys in fullscreen applications", "DisableHotkeysOnFullscreen");
        c.number(p, "Hotkey repeat interval (milliseconds)", "HotkeyRepeatLimit", 200.0, 2147483647.0, 1.0, 0, None);
    });
    p.card("Clipboard", |p| {
        c.check(p, "Show the clipboard content viewer", "ShowClipboardContentViewer");
        c.check(p, "Fill the image background when copying", "DefaultClipboardCopyImageFillBackground");
        c.check(p, "Use alternative image copying", "UseAlternativeClipboardCopyImage");
        c.check(p, "Use alternative image retrieval", "UseAlternativeClipboardGetImage");
    });
    p.card("Image", |p| {
        c.check(p, "Rotate images using EXIF orientation", "RotateImageByExifOrientationData");
        c.check(p, "Remove PNG color-space information", "PNGStripColorSpaceInformation");
    });
    p.card("Upload", |p| {
        c.label_w = 240.0;
        c.check(p, "Disable uploads", "DisableUpload");
        c.check(p, "Ignore emoji when URL encoding", "URLEncodeIgnoreEmoji");
        c.check(p, "Warn before uploading more than 10 files", "ShowMultiUploadWarning");
        c.number(p, "Large-file warning threshold (MB)", "ShowLargeFileSizeWarning", 0.0, 2147483647.0, 1.0, 0, None);
    });
    p.card("Paths", |p| {
        c.label_w = 240.0;
        c.check(p, "Use a machine-specific uploaders configuration", "UseMachineSpecificUploadersConfig");
        c.text(p, "Custom uploaders configuration path", "CustomUploadersConfigPath");
        c.text(p, "Custom hotkeys configuration path", "CustomHotkeysConfigPath");
        c.text(p, "Secondary screenshots path", "CustomScreenshotsPath2");
    });
    p.card("Drag and drop window", |p| {
        c.label_w = 240.0;
        c.number(p, "Drop window size", "DropSize", 1.0, 2147483647.0, 1.0, 0, None);
        c.number(p, "Drop window offset", "DropOffset", -2147483648.0, 2147483647.0, 1.0, 0, None);
        c.combo(
            p,
            "Drop window position",
            "DropAlignment",
            &[
                ("TopLeft", "Top left"),
                ("TopCenter", "Top center"),
                ("TopRight", "Top right"),
                ("MiddleLeft", "Middle left"),
                ("MiddleCenter", "Center"),
                ("MiddleRight", "Middle right"),
                ("BottomLeft", "Bottom left"),
                ("BottomCenter", "Bottom center"),
                ("BottomRight", "Bottom right"),
            ],
            None,
        );
        c.number(p, "Drop window opacity", "DropOpacity", 0.0, 255.0, 1.0, 0, None);
        c.number(p, "Drop window hover opacity", "DropHoverOpacity", 0.0, 255.0, 1.0, 0, None);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every field a page binds exists in ShareX's default ApplicationConfig.
    #[test]
    fn every_bound_field_is_an_application_config_field() {
        let defaults = crate::appsettings::sharex_defaults();
        let sx = Sx::of(true);
        let mut total = 0;
        for item in nav() {
            let mut doc = AppDoc(defaults.clone());
            let mut c = Ctx::new(&mut doc, false);
            let mut p = PageUi::collect(&sx);
            let mut integ = Integration::default();
            let mut out = Vec::new();
            match item.id {
                "general" => {
                    general_page(&mut p, &mut c);
                }
                "theme" => theme_page(&mut p, &mut c, &mut 0),
                "integration" => integration_page(&mut p, &mut integ, &mut out),
                "paths" => paths_page(&mut p, &mut c, std::path::Path::new("C:\\x"), (std::path::Path::new("C:\\v"), false), &mut out),
                "settings" => settings_page(&mut p, &mut c, &mut BackupUi::default(), &mut out),
                "main-window" => main_window_page(&mut p, &mut c),
                "clipboard-formats" => crate::clipedit::page(&mut p, c.doc, &mut Default::default()),
                "upload" => upload_page(&mut p, &mut c),
                "history" => history_page(&mut p, &mut c),
                "print" => {
                    print_page(&mut p, &mut c);
                }
                "proxy" => proxy_page(&mut p, &mut c),
                "advanced" => advanced_page(&mut p, &mut c),
                other => panic!("page {other} is not built"),
            }
            for path in &c.seen {
                assert!(path.split('.').try_fold(defaults, |v, k| v.get(k)).is_some(), "page {}: {path} is not in sharex-app-defaults.json", item.id);
            }
            total += c.seen.len();
        }
        assert!(total > 60, "only {total} bound fields seen");
    }
}
