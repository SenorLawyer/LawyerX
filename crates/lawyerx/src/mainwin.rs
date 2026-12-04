//! The main window, laid out like ShareX's: the menu on the left, the captures on the right
//! as thumbnails (or a list), and ShareX's task menu on right-click. Settings live in
//! separate dialog windows (see `dialogs.rs`), as in ShareX.

use crate::app::Action;
use crate::commands::{Builder, Cmd, Dialog};
use crate::editor::Gpu;
use crate::icons;
use crate::menus::{self, Entry as MenuEntry, Popup};
use crate::services::LoadPurpose;
use crate::settings::Settings;
use crate::sx::{self, Sx};
use crate::theme;
use crate::widgets;
use egui::{pos2, vec2, Align2, Color32, CornerRadius, Id, Rect as ERect, Sense, Stroke, StrokeKind, TextureId};
use lx_core::history::{Entry, Query};
use lx_core::Bitmap;
use lx_platform::MonitorInfo;
use std::collections::{HashMap, HashSet};

/// Requests from the main window and the dialogs to the app.
pub enum Request {
    Cmd(Cmd),
    Search { query: Query, serial: u64 },
    Thumbnail(i64),
    Open(i64, LoadPurpose),
    Delete(i64),
    Reveal(String),
    OpenPath(String),
    CopyText(String),
    CopyFiles(Vec<String>),
    SaveSettings,
    Rebind,
    OpenFolder,
    SetAutostart(bool),
    /// Join these captures into one image (vertically if true) and open it in the editor.
    Combine(Vec<i64>, bool),
    /// Choose the screenshots folder (false) or the recordings folder (true).
    PickFolder(bool),
    /// Select the pre-configured region on screen, for this hotkey row (or the defaults).
    SelectCustomRegion(Option<usize>),
    /// Choose the program of the action being edited in Task settings.
    BrowseActionProgram,
    /// A history item's tags, file and upload (History window).
    SetTags(i64, Vec<String>),
    SetPath(i64, String),
    UploadPath(String),
    /// Browse... in Task settings' watch folder editor.
    BrowseWatchFolder,
    /// Browse... for a task's own screenshots folder (a hotkey row, or the defaults).
    PickTaskFolder(Option<usize>),
    /// A custom notification sound for this task settings field.
    PickSound(Option<usize>, String),
    /// Open the colour picker for a colour setting; OK writes it to that field.
    PickColor { target: crate::boxes::ColorTarget, path: String, current: [u8; 4] },
    /// From the Mouse highlighter window.
    MouseHighlighter(crate::mhwin::MhRequest),
    /// Upload this text as a text file (Debug log's Upload log...).
    UploadText(String),
    /// Upload this text as a file with this extension (Directory indexer's index).
    UploadTextFile(String, String),
    /// From the Auto capture window.
    Auto(crate::autocapture::AutoRequest),
    /// The Actions toolbar's list changed: rebuild it and save.
    ActionsToolbarChanged,
    /// Add or remove Explorer's right-click entries.
    SetExplorerMenu(bool),
    SetEditMenu(bool),
    SetSendTo(bool),
    ThemeChanged,
    WorkflowRemoved(usize),
    DragOut(String),
    /// Give this hotkey a shortcut no program has taken.
    FindFreeHotkey(crate::app::Action),
    /// List a ShareX history (its History.db) in LawyerX's.
    ImportShareXHistory(std::path::PathBuf),
    /// Application settings > Export / Import / Reset settings.
    ExportBackup { settings: bool, history: bool },
    ImportBackup,
    ResetSettings,
    /// The main window's own title bar and edges (it has no system frame).
    Chrome(ChromeAction),
    /// Hide (true) or show a tool in the Tools grid, by its name.
    SetToolHidden(String, bool),
    /// Go back to the default recordings folder (Videos/LawyerX).
    DefaultRecordingsFolder,
    /// Switch the main window to the list view (true) or thumbnails, and save it.
    SetListView(bool),
    /// Open Task settings for this hotkey row (Hotkey settings > Edit task...).
    EditTask(usize),
    /// The hotkey list was reordered or replaced: row numbers held elsewhere are stale.
    WorkflowsReplaced,
    /// Close this dialog window (Escape in Hotkey settings, as ShareX).
    CloseDialog(crate::commands::Dialog),
    /// A tool window asks for a file or folder (answered through `Tools::picked`).
    UtilityPick(crate::tools::Pick),
    /// Make this dialog window this many points high (ShareX's SizeToContent="Height").
    FitDialog(crate::commands::Dialog, f32),
    /// Inspect window: hide it and pick a window (true) or a control on screen.
    InspectPick(bool),
    /// Show (true) or hide a dialog window without closing it.
    ShowDialog(crate::commands::Dialog, bool),
    /// What an upload window asks for (crate::uploadwins).
    Upload(crate::uploadwins::UpRequest),
    /// A file or folder picker for an image tool; the answer goes back to `tool`.
    ToolPick { tool: crate::toolwin::Tool, slot: u8, pick: crate::toolwin::Pick },
    /// Run the after-capture tasks on an image (Image combiner's result).
    RunImageTask(std::sync::Arc<lx_core::Bitmap>),
    /// A file or folder dialog for a video tool window.
    Pick(crate::vtkit::Pick),
    /// Send these captures' files to the Recycle Bin, after asking, and take them all off the
    /// list (Delete selected file...).
    DeleteFiles(Vec<(i64, String)>),
    /// From the Pin to screen window.
    PinStart(crate::pinstart::StartRequest),
    /// From a pin's options window.
    PinOptions(u64, crate::pinopts::OptsRequest),
    /// From the Background remover window.
    BgRemover(crate::bgremove::BgRequest),
    /// From the Scrolling capture window.
    Scroll(crate::scrollwin::ScrollRequest),
    /// From the image effects windows (fxwin.rs).
    Effects(crate::fxwin::FxRequest),
    /// Show a common dialog (message box, image viewer, ...).
    Show(crate::boxes::Ask),
}

/// What the main window's title bar and edges ask of its window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChromeAction {
    ToggleTheme,
    ToggleTopmost,
    Minimize,
    ToggleMaximize,
    Close,
    /// Start moving the window with the pointer.
    Drag,
    /// Start resizing it from this edge or corner.
    Resize(ResizeDir),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum ResizeDir {
    North,
    South,
    East,
    West,
    NorthEast,
    NorthWest,
    SouthEast,
    SouthWest,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    Thumbnails,
    List,
}

struct Thumb {
    tex: Option<TextureId>,
    /// The texture's size in pixels (imported history entries do not record one).
    size: egui::Vec2,
    requested: bool,
}

/// The main window's layout from Application settings > Main window.
#[derive(Clone, Copy)]
struct Layout {
    thumb: egui::Vec2,
    title: bool,
    title_top: bool,
    columns: bool,
    /// 0 show, 1 hide, 2 automatic (ImagePreviewVisibility).
    preview: u8,
    preview_bottom: bool,
    /// ThumbnailViewClickAction, as named in the settings ("Default", "Select", ...).
    click: &'static str,
}

/// MainWindow_HotkeyHint.
const HOTKEY_HINT: &str = "Use a hotkey to capture or upload. Your results will appear here as thumbnails.";

pub struct MainWin {
    pub requests: Vec<Request>,
    pub hotkey_errors: HashMap<Action, String>,
    pub print_screen_blocked: bool,
    /// The window's state, kept by the app, for the title bar's buttons.
    pub maximized: bool,
    pub topmost: bool,
    serial: u64,
    sent: bool,
    entries: Vec<Entry>,
    hidden: HashSet<i64>,
    thumbs: HashMap<i64, Thumb>,
    pending_thumbs: Vec<(i64, Option<Bitmap>)>,
    selected: HashSet<i64>,
    last_clicked: Option<i64>,
    view: View,
    layout: Layout,
    menu: Option<(Popup, MenuKind)>,
    /// The Tools grid, while open.
    grid: Option<ToolGrid>,
    /// Settings' hidden tools, kept for the grid.
    hidden_tools: Vec<String>,
    /// Which left-menu item has its dropdown open, by index.
    open_item: Option<usize>,
    loaded: bool,
}

/// Formats a capture time the way a person would say it.
pub fn relative_time(created_ms: i64) -> String {
    let now = crate::clock::Local::now();
    let Some(then) = crate::clock::Local::from_millis(created_ms) else {
        return String::new();
    };
    let secs = (now.timestamp() - then.timestamp()).max(0);
    match secs {
        0..=59 => "just now".to_string(),
        60..=3599 => format!("{} min ago", secs / 60),
        3600..=86_399 if now.date_naive() == then.date_naive() => format!("{} h ago", secs / 3600),
        _ if (now.date_naive() - then.date_naive()).num_days() == 1 => format!("yesterday {}", then.format("%H:%M")),
        _ if (now.date_naive() - then.date_naive()).num_days() < 7 => then.format("%a %H:%M").to_string(),
        _ => then.format("%-d %b %Y").to_string(),
    }
}

/// Shortens text with an ellipsis to fit `max_width`.
pub fn truncate(painter: &egui::Painter, text: &str, font: egui::FontId, max_width: f32) -> String {
    if painter.layout_no_wrap(text.to_string(), font.clone(), Color32::WHITE).size().x <= max_width {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let (mut lo, mut hi) = (0, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let candidate: String = chars[..mid].iter().collect::<String>() + "…";
        if painter.layout_no_wrap(candidate, font.clone(), Color32::WHITE).size().x <= max_width {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    chars[..lo].iter().collect::<String>() + "…"
}

fn file_name(path: &str) -> String {
    std::path::Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// What a navigation entry does.
enum Nav {
    Run(Cmd),
    Url(&'static str),
    Menu(NavMenu),
    /// A ShareX entry LawyerX does not have yet: shown, greyed out (none left today).
    #[allow(dead_code)]
    NotYet,
}

#[derive(Clone, Copy)]
enum NavMenu {
    Capture,
    Upload,
    Workflows,
    Tools,
    AfterCapture,
    AfterUpload,
    Destinations,
    Debug,
}

struct NavItem {
    sx_icon: &'static str,
    label: &'static str,
    does: Nav,
}

/// ShareX 22.5's left navigation (MainMenuBuilder.BuildNavigation), in its order and words.
fn nav_items() -> Vec<NavItem> {
    let n = |sx_icon, label, does| NavItem { sx_icon, label, does };
    vec![
        n("camera", "Capture", Nav::Menu(NavMenu::Capture)),
        n("upload", "Upload", Nav::Menu(NavMenu::Upload)),
        n("workflows", "Workflows", Nav::Menu(NavMenu::Workflows)),
        n("wrench", "Tools", Nav::Menu(NavMenu::Tools)),
        n("after-capture-tasks", "After capture tasks", Nav::Menu(NavMenu::AfterCapture)),
        n("after-upload-tasks", "After upload tasks", Nav::Menu(NavMenu::AfterUpload)),
        n("destinations", "Destinations", Nav::Menu(NavMenu::Destinations)),
        n("settings", "Application settings...", Nav::Run(Cmd::Dialog(Dialog::ApplicationSettings))),
        n("sliders", "Task settings...", Nav::Run(Cmd::Dialog(Dialog::TaskSettings))),
        n("keyboard", "Hotkey settings...", Nav::Run(Cmd::Dialog(Dialog::HotkeySettings))),
        n("destination-settings", "Destination settings...", Nav::Run(Cmd::Dialog(Dialog::Upload(crate::uploadwins::Win::Destinations)))),
        n("custom-uploader-settings", "Custom uploader settings...", Nav::Run(Cmd::Dialog(Dialog::CustomUploaders))),
        n("screenshots-folder", "Screenshots folder...", Nav::Run(Cmd::ScreenshotsFolder)),
        n("history", "History...", Nav::Run(Cmd::Dialog(Dialog::History))),
        n("image-history", "Image history...", Nav::Run(Cmd::Dialog(Dialog::ImageHistory))),
        n("bar-chart", "Stats...", Nav::Run(Cmd::Dialog(Dialog::Stats))),
        n("bug", "Debug", Nav::Menu(NavMenu::Debug)),
        n("heart", "Donate...", Nav::Url("https://getsharex.com/donate")),
        n("follow", "Follow ShareX...", Nav::Url("https://x.com/ShareX")),
        n("discord", "Discord...", Nav::Url("https://discord.gg/ShareX")),
        n("info", "About...", Nav::Run(Cmd::Dialog(Dialog::About))),
    ]
}

/// A capture's details, for its card's tooltip.
fn details(e: &Entry) -> String {
    let mut lines = vec![e.path.as_deref().map(file_name).unwrap_or_else(|| e.title.clone())];
    let size = widgets::dims(e.width, e.height, " x ");
    if !size.is_empty() {
        lines.push(size);
    }
    lines.push(relative_time(e.created_ms));
    if !e.title.is_empty() {
        lines.push(e.title.clone());
    }
    if let Some(url) = &e.url {
        lines.push(url.clone());
    }
    lines.join("\n")
}

/// ShareX.Brush.Checkered: 15 px squares, behind images that may be transparent.
fn checkerboard(painter: &egui::Painter, rect: ERect, sx: &Sx) {
    painter.rect_filled(rect, CornerRadius::same(4), sx.checker.0);
    let p = painter.with_clip_rect(rect.shrink(1.0).intersect(painter.clip_rect()));
    let cell = 15.0;
    let (cols, rows) = ((rect.width() / cell).ceil() as i32, (rect.height() / cell).ceil() as i32);
    for r in 0..rows {
        for c in 0..cols {
            if (r + c) % 2 == 0 {
                p.rect_filled(ERect::from_min_size(rect.min + vec2(c as f32 * cell, r as f32 * cell), vec2(cell, cell)), 0.0, sx.checker.1);
            }
        }
    }
}

/// The app's icon as a texture, for the title bar.
fn logo_texture(ctx: &egui::Context, size_pt: f32) -> Option<egui::TextureHandle> {
    let px = (size_pt * ctx.pixels_per_point()).round().max(1.0) as u32;
    let id = Id::NULL.with(("lx-logo", px));
    if let Some(t) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)) {
        return Some(t);
    }
    let rgba = crate::logo::rgba(px);
    let img = egui::ColorImage::from_rgba_unmultiplied([px as usize, px as usize], &rgba);
    let t = ctx.load_texture("lx-logo", img, egui::TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(id, t.clone()));
    Some(t)
}
impl MainWin {
    /// Takes these captures off the list (their files were deleted).
    pub fn hide(&mut self, ids: impl IntoIterator<Item = i64>) {
        for id in ids {
            self.hidden.insert(id);
            self.selected.remove(&id);
        }
    }

    pub fn new() -> Self {
        Self {
            requests: Vec::new(),
            hotkey_errors: HashMap::new(),
            print_screen_blocked: false,
            maximized: false,
            topmost: false,
            serial: 0,
            sent: false,
            entries: Vec::new(),
            hidden: HashSet::new(),
            thumbs: HashMap::new(),
            pending_thumbs: Vec::new(),
            selected: HashSet::new(),
            last_clicked: None,
            view: View::Thumbnails,
            layout: Layout { thumb: vec2(200.0, 150.0), title: true, title_top: true, columns: true, preview: 0, preview_bottom: false, click: "Default" },
            menu: None,
            grid: None,
            hidden_tools: Vec::new(),
            open_item: None,
            loaded: false,
        }
    }

    /// History changed underneath us; ask again on the next frame.
    pub fn refresh(&mut self) {
        self.sent = false;
    }

    pub fn set_results(&mut self, serial: u64, entries: Vec<Entry>) {
        if serial == self.serial {
            self.entries = entries;
            self.loaded = true;
        }
    }

    pub fn set_thumbnail(&mut self, id: i64, bitmap: Option<Bitmap>) {
        self.pending_thumbs.push((id, bitmap));
    }

    fn sync(&mut self, gpu: &mut Gpu) {
        for (id, bitmap) in self.pending_thumbs.drain(..) {
            // Only thumbnails this window asked for (the Image history asks for many more).
            if !self.thumbs.get(&id).is_some_and(|t| t.requested && t.tex.is_none()) {
                continue;
            }
            let tex = bitmap.as_ref().and_then(|b| gpu.upload(b, false));
            let size = bitmap.as_ref().map(|b| vec2(b.width().max(1) as f32, b.height().max(1) as f32)).unwrap_or(vec2(1.0, 1.0));
            if let Some(old) = self.thumbs.insert(id, Thumb { tex, size, requested: true }).and_then(|t| t.tex) {
                gpu.free(old);
            }
        }
        if !self.sent {
            self.serial += 1;
            self.requests.push(Request::Search { query: Query { limit: 200, ..Default::default() }, serial: self.serial });
            self.sent = true;
        }
    }

    fn visible(&self) -> Vec<&Entry> {
        self.entries.iter().filter(|e| !self.hidden.contains(&e.id)).collect()
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, gpu: &mut Gpu, settings: &Settings, monitors: &[MonitorInfo], dark: bool) {
        let sx = Sx::of(dark);
        self.sync(gpu);
        self.hidden_tools.clone_from(&settings.app().hidden_tools);
        let app = settings.app();
        self.view = if app.list_view { View::List } else { View::Thumbnails };
        let preview = match app.image_preview.as_str() {
            "Hide" => 1,
            "Automatic" => 2,
            _ => 0,
        };
        self.layout = Layout { thumb: vec2(app.thumb_size.0, app.thumb_size.1), title: app.thumb_title, title_top: app.thumb_title_top, columns: app.show_columns, preview, preview_bottom: app.preview_bottom, click: match app.thumb_click.as_str() {
            "Select" => "Select",
            "OpenImageViewer" => "OpenImageViewer",
            "OpenFile" => "OpenFile",
            "OpenFolder" => "OpenFolder",
            "OpenURL" => "OpenURL",
            "EditImage" => "EditImage",
            _ => "Default",
        } };
        let full = ui.max_rect();
        // WindowFrame: the main background inside a 1 px border.
        ui.painter().rect_filled(full, 0.0, sx.bg_main);
        let bar = ERect::from_min_size(full.min, vec2(full.width(), sx::TITLE_BAR_H));
        let body = ERect::from_min_max(pos2(full.min.x, bar.max.y), full.max);
        let nav = ERect::from_min_max(body.min, pos2(body.min.x + sx::nav_min_w(), body.max.y));
        let content = ERect::from_min_max(pos2(nav.max.x + 1.0, body.min.y), body.max);
        self.navigation(ui, nav, settings, monitors, &sx);
        // Newest first, as ShareX 22.5 inserts new tasks at the top (MainWindow.axaml.cs:1395;
        // its ShowMostRecentTaskFirst setting is read by nothing).
        let visible: Vec<Entry> = self.visible().into_iter().cloned().collect();
        if self.loaded && visible.is_empty() {
            self.empty_state(ui, content, settings, &sx);
        } else {
            match self.view {
                View::Thumbnails => self.thumbnails(ui, content, &visible, &sx),
                View::List => self.list(ui, content, &visible, &sx),
            }
        }
        self.title_bar(ui, bar, &sx);
        ui.painter().rect_stroke(full, 0.0, Stroke::new(1.0, sx.border), StrokeKind::Inside);
        self.resize_edges(ui, full);
        if self.menu.is_none() && self.grid.is_none() && !ui.ctx().text_edit_focused() {
            self.task_keys(ui);
        }
        self.popups(ui, dark);
    }

    /// The task list's keys (MainWindow.OnWindowKeyDown, MW.cs:2225-2262): the shortcuts the
    /// task menu shows. Keys for what LawyerX cannot do yet (Ctrl+D) do nothing.
    fn task_keys(&mut self, ui: &egui::Ui) {
        let (enter, c, copy_event, v, u, e, p, del, m) = ui.input(|i| {
            (
                i.key_pressed(egui::Key::Enter),
                i.key_pressed(egui::Key::C),
                i.events.iter().any(|e| matches!(e, egui::Event::Copy)),
                i.key_pressed(egui::Key::V) || i.events.iter().any(|e| matches!(e, egui::Event::Paste(_))),
                i.key_pressed(egui::Key::U),
                i.key_pressed(egui::Key::E),
                i.key_pressed(egui::Key::P),
                i.key_pressed(egui::Key::Delete),
                i.modifiers,
            )
        });
        // Ctrl+V uploads the clipboard, with or without a selection.
        if v && m.command && !m.shift && !m.alt {
            self.requests.push(Request::Cmd(Cmd::UploadClipboard));
            return;
        }
        let sel: Vec<Entry> = self.entries.iter().filter(|x| self.selected.contains(&x.id)).cloned().collect();
        let Some(first) = sel.first().cloned() else { return };
        let path = first.path.clone().filter(|p| std::path::Path::new(p).is_file());
        let image = path.as_deref().is_some_and(is_image);
        let paths: Vec<String> = sel.iter().filter_map(|x| x.path.clone()).filter(|p| !p.is_empty() && !extension(p).is_empty()).collect();
        let urls: Vec<String> = sel.iter().filter_map(|x| x.url.clone()).filter(|u| !u.is_empty()).collect();
        let c_cmd = (c || copy_event) && m.command;
        let action = if enter && m.command {
            path.clone().map(TaskAction::OpenFile)
        } else if enter && m.shift {
            path.clone().map(TaskAction::Reveal)
        } else if enter {
            // TryOpen: the URL, else the file.
            first.url.clone().filter(|u| !u.is_empty()).map(TaskAction::OpenUrl).or_else(|| path.clone().map(TaskAction::OpenFile))
        } else if c_cmd && m.shift {
            (!paths.is_empty()).then(|| TaskAction::CopyText(paths.join("
")))
        } else if c && m.shift {
            path.as_ref().map(|_| TaskAction::CopyFile)
        } else if c && m.alt {
            image.then_some(TaskAction::CopyImage(first.id))
        } else if c_cmd {
            // TryCopy: the URLs, else the file paths.
            if first.url.as_deref().is_some_and(|u| !u.is_empty()) {
                Some(TaskAction::CopyText(urls.join("
")))
            } else {
                (!paths.is_empty()).then(|| TaskAction::CopyText(paths.join("
")))
            }
        } else if u && m.command {
            path.clone().map(TaskAction::UploadFile)
        } else if e && m.command {
            image.then_some(TaskAction::Edit(first.id))
        } else if p && m.command {
            image.then_some(TaskAction::Pin(first.id))
        } else if del && m.shift {
            path.as_ref().map(|_| TaskAction::DeleteFiles(sel.iter().map(|x| (x.id, x.path.clone().unwrap_or_default())).collect()))
        } else if del {
            Some(TaskAction::Hide)
        } else {
            None
        };
        if let Some(a) = action {
            self.run_task_action(a);
        }
    }

    // ---- title bar (MainWindow.axaml: TitleBar) ----

    fn title_bar(&mut self, ui: &mut egui::Ui, bar: ERect, sx: &Sx) {
        ui.painter().rect_filled(bar, 0.0, sx.bg_toolbar);
        ui.painter().hline(bar.x_range(), bar.max.y - 0.5, Stroke::new(1.0, sx.separator));
        let buttons: [(ChromeAction, &str, &str); 5] = [
            (ChromeAction::ToggleTheme, if sx.dark { "caption-moon" } else { "caption-sun" }, if sx.dark { "Switch to light theme" } else { "Switch to dark theme" }),
            (ChromeAction::ToggleTopmost, if self.topmost { "caption-unpin" } else { "caption-pin" }, "Always on top"),
            (ChromeAction::Minimize, "caption-minimize", "Minimize"),
            (ChromeAction::ToggleMaximize, if self.maximized { "caption-restore" } else { "caption-maximize" }, "Maximize or restore"),
            (ChromeAction::Close, "caption-close", "Close"),
        ];
        let strip_w = sx::CAPTION_BUTTON_W * buttons.len() as f32;
        // The draggable part: everything left of the caption buttons.
        let drag = ERect::from_min_max(bar.min, pos2(bar.max.x - strip_w, bar.max.y));
        let dr = ui.interact(drag, Id::NULL.with("title-drag"), Sense::click_and_drag());
        if dr.double_clicked() {
            self.requests.push(Request::Chrome(ChromeAction::ToggleMaximize));
        } else if dr.drag_started() {
            self.requests.push(Request::Chrome(ChromeAction::Drag));
        }
        // Icon (20 px) and title, 14 px in, 9 px apart.
        let icon = ERect::from_min_size(pos2(bar.min.x + 14.0, bar.center().y - 10.0), vec2(20.0, 20.0));
        if let Some(tex) = logo_texture(ui.ctx(), 20.0) {
            ui.painter().image(tex.id(), icon, ERect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        }
        ui.painter().text(pos2(icon.max.x + 9.0, bar.center().y), Align2::LEFT_CENTER, "LawyerX", theme::semibold(sx::FONT), sx.text);
        for (i, (action, icon, tip)) in buttons.into_iter().enumerate() {
            let r = ERect::from_min_size(pos2(bar.max.x - strip_w + i as f32 * sx::CAPTION_BUTTON_W, bar.min.y), vec2(sx::CAPTION_BUTTON_W, sx::TITLE_BAR_H));
            let resp = ui.interact(r, Id::NULL.with(("caption", i)), Sense::click());
            let close = matches!(action, ChromeAction::Close);
            let pressed = resp.is_pointer_button_down_on();
            let fill = match (close, resp.hovered(), pressed) {
                (true, _, true) => Some(sx::CLOSE_PRESSED),
                (true, true, _) => Some(sx::CLOSE_HOVER),
                (false, _, true) => Some(sx.control),
                (false, true, _) => Some(sx.control_hover),
                _ => None,
            };
            if let Some(fill) = fill {
                // The close button's top-right corner follows the window's (7 px), unless maximized.
                let radius = if close && !self.maximized { CornerRadius { ne: 7, ..Default::default() } } else { CornerRadius::ZERO };
                ui.painter().rect_filled(r, radius, fill);
            }
            let colour = if close && resp.hovered() { Color32::WHITE } else { sx.text };
            icons::modern(ui.painter(), icon, r, 16.0, colour);
            if resp.on_hover_text(tip).clicked() {
                self.requests.push(Request::Chrome(action));
            }
        }
    }

    /// The window has no system frame; its edges resize it, as Avalonia's BorderOnly windows.
    fn resize_edges(&mut self, ui: &mut egui::Ui, full: ERect) {
        if self.maximized {
            return;
        }
        let e = 5.0;
        let zones = [
            (ResizeDir::NorthWest, ERect::from_min_size(full.min, vec2(e, e)), egui::CursorIcon::ResizeNorthWest),
            (ResizeDir::NorthEast, ERect::from_min_size(pos2(full.max.x - e, full.min.y), vec2(e, e)), egui::CursorIcon::ResizeNorthEast),
            (ResizeDir::SouthWest, ERect::from_min_size(pos2(full.min.x, full.max.y - e), vec2(e, e)), egui::CursorIcon::ResizeSouthWest),
            (ResizeDir::SouthEast, ERect::from_min_size(pos2(full.max.x - e, full.max.y - e), vec2(e, e)), egui::CursorIcon::ResizeSouthEast),
            (ResizeDir::North, ERect::from_min_max(pos2(full.min.x + e, full.min.y), pos2(full.max.x - e, full.min.y + 3.0)), egui::CursorIcon::ResizeVertical),
            (ResizeDir::South, ERect::from_min_max(pos2(full.min.x + e, full.max.y - e), pos2(full.max.x - e, full.max.y)), egui::CursorIcon::ResizeVertical),
            (ResizeDir::West, ERect::from_min_max(pos2(full.min.x, full.min.y + e), pos2(full.min.x + e, full.max.y - e)), egui::CursorIcon::ResizeHorizontal),
            (ResizeDir::East, ERect::from_min_max(pos2(full.max.x - e, full.min.y + e), pos2(full.max.x, full.max.y - e)), egui::CursorIcon::ResizeHorizontal),
        ];
        for (dir, rect, cursor) in zones {
            let r = ui.interact(rect, Id::NULL.with(("resize", dir as u8)), Sense::drag());
            if r.hovered() || r.dragged() {
                ui.ctx().set_cursor_icon(cursor);
            }
            if r.drag_started() {
                self.requests.push(Request::Chrome(ChromeAction::Resize(dir)));
            }
        }
    }

    // ---- left navigation (MainMenuBuilder.BuildNavigation) ----

    fn navigation(&mut self, ui: &mut egui::Ui, side: ERect, s: &Settings, monitors: &[MonitorInfo], sx: &Sx) {
        ui.painter().rect_filled(side, 0.0, sx.bg_toolbar);
        ui.painter().vline(side.max.x + 0.5, side.y_range(), Stroke::new(1.0, sx.border));
        let x0 = side.min.x + sx::nav_margin();
        let w = side.width() - 2.0 * sx::nav_margin();
        let mut y = side.min.y + sx::nav_margin();
        for (i, item) in nav_items().into_iter().enumerate() {
            // ShareX puts separators before the 5th, 8th, 13th and 17th entries.
            if matches!(i, 4 | 7 | 12 | 16) {
                ui.painter().hline((x0 + 5.0)..=(x0 + w - 5.0), (y + 2.0).round() + 0.5, Stroke::new(1.0, sx.separator));
                y += 5.0;
            }
            let row = ERect::from_min_size(pos2(x0, y), vec2(w, sx::nav_button_h()));
            let enabled = !matches!(item.does, Nav::NotYet);
            let resp = ui.interact(row, Id::NULL.with(("nav", i)), if enabled { Sense::click() } else { Sense::hover() });
            let open = self.open_item == Some(i);
            if enabled && (resp.hovered() || open) {
                ui.painter().rect_filled(row, CornerRadius::same(4), sx.control_hover);
            }
            let (icon_c, text_c) = if enabled { (sx.accent_icon, sx.text) } else { (sx.accent_icon.gamma_multiply(0.4), sx.text.gamma_multiply(0.45)) };
            // Grid "20,*,Auto": 16 px accent icon, label 7 px after, chevron for menus.
            let icon_cell = ERect::from_min_size(pos2(row.min.x + sx::nav_pad_x(), row.min.y), vec2(20.0, sx::nav_button_h()));
            icons::modern(ui.painter(), item.sx_icon, icon_cell, 16.0, icon_c);
            ui.painter().text(pos2(icon_cell.max.x + sx::nav_label_gap(), row.center().y), Align2::LEFT_CENTER, item.label, theme::ui(sx::FONT), text_c);
            if matches!(item.does, Nav::Menu(_)) {
                let chevron = ERect::from_min_size(pos2(row.max.x - sx::nav_pad_x() - 14.0, row.min.y), vec2(14.0, sx::nav_button_h()));
                icons::modern(ui.painter(), "chevron-right", chevron, 14.0, sx.accent_icon.gamma_multiply(0.7));
            }
            if !enabled {
                resp.on_hover_text("Not in LawyerX yet");
            } else if resp.clicked() {
                match item.does {
                    Nav::Run(cmd) => self.requests.push(Request::Cmd(cmd)),
                    Nav::Url(url) => self.requests.push(Request::OpenPath(url.into())),
                    Nav::Menu(NavMenu::Tools) => {
                        // Tools opens ShareX's category grid, to the right of the button.
                        let mut b = Builder::default();
                        let cats = b.tool_categories();
                        self.grid = Some(ToolGrid { anchor: pos2(row.max.x + 1.0, row.min.y), editing: false, builder: b, cats });
                        self.menu = None;
                        self.open_item = Some(i);
                    }
                    Nav::Menu(which) => {
                        let mut b = Builder::default();
                        let entries = match which {
                            NavMenu::Capture => b.capture(s, monitors, &lx_platform::os::wins::list_windows()),
                            NavMenu::Upload => b.upload(),
                            NavMenu::Workflows => b.workflows(s, false),
                            NavMenu::Tools => b.tools(s),
                            NavMenu::AfterCapture => b.after_capture(s),
                            NavMenu::AfterUpload => b.after_upload(s),
                            NavMenu::Destinations => b.destinations(s),
                            NavMenu::Debug => b.debug(),
                        };
                        // Opens to the right of the button, aligned with its top.
                        self.menu = Some((Popup::new(Id::NULL.with("side-menu"), pos2(row.max.x + 1.0, row.min.y), entries), MenuKind::Commands(b)));
                        self.open_item = Some(i);
                    }
                    Nav::NotYet => {}
                }
            }
            y += sx::nav_button_h();
        }
    }

    // ---- captures ----

    fn select(&mut self, id: i64, ctrl: bool, shift: bool, order: &[i64]) {
        if shift {
            if let (Some(a), Some(b)) = (self.last_clicked.and_then(|l| order.iter().position(|x| *x == l)), order.iter().position(|x| *x == id)) {
                let (lo, hi) = (a.min(b), a.max(b));
                self.selected = order[lo..=hi].iter().copied().collect();
                return;
            }
        }
        if ctrl {
            if !self.selected.remove(&id) {
                self.selected.insert(id);
            }
        } else {
            self.selected.clear();
            self.selected.insert(id);
        }
        self.last_clicked = Some(id);
    }

    /// The thumbnail view: cards of 200x150 previews with the file name above, in rows
    /// (MainWindow.axaml: "thumbnail-card").
    fn thumbnails(&mut self, ui: &mut egui::Ui, area: ERect, entries: &[Entry], sx: &Sx) {
        let order: Vec<i64> = entries.iter().map(|e| e.id).collect();
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(area));
        child.set_clip_rect(area);
        let mut clicked_empty = true;
        let mut context: Option<i64> = None;
        let Layout { thumb, title: show_title, title_top, .. } = self.layout;
        let title_h = if show_title { 17.0 } else { 0.0 };
        let title_gap = if show_title { 3.0 } else { 0.0 };
        let card = vec2(thumb.x + 2.0 * sx::CARD_PAD + 2.0, title_h + title_gap + thumb.y + 2.0 * sx::CARD_PAD + 2.0);
        let cell = card + vec2(2.0 * sx::CARD_MARGIN, 2.0 * sx::CARD_MARGIN);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(&mut child, |ui| {
            let width = ui.available_width() - 12.0;
            let cols = ((width / cell.x).floor() as usize).max(1);
            let rows = entries.len().div_ceil(cols);
            let (rect, bg) = ui.allocate_exact_size(vec2(width + 12.0, rows as f32 * cell.y + 12.0), Sense::click());
            let (mods, double) = ui.input(|i| (i.modifiers, i.pointer.button_double_clicked(egui::PointerButton::Primary)));
            for (n, e) in entries.iter().enumerate() {
                let (r, c) = (n / cols, n % cols);
                let cr = ERect::from_min_size(pos2(rect.min.x + 6.0 + c as f32 * cell.x + sx::CARD_MARGIN, rect.min.y + 6.0 + r as f32 * cell.y + sx::CARD_MARGIN), card);
                if !cr.intersects(ui.clip_rect()) {
                    continue;
                }
                let resp = ui.interact(cr, Id::NULL.with(("tile", e.id)), Sense::click_and_drag());
                let selected = self.selected.contains(&e.id);
                let lit = selected || resp.hovered();
                ui.painter().rect_filled(cr, CornerRadius::same(sx::CARD_RADIUS), if lit { sx.control_hover } else { sx.control });
                ui.painter().rect_stroke(cr, CornerRadius::same(sx::CARD_RADIUS), Stroke::new(1.0, if lit { sx.accent_border } else { sx.border }), StrokeKind::Inside);
                let inner = cr.shrink(1.0 + sx::CARD_PAD);
                // The title above or below (ThumbnailTitleLocation), one line, centred, trimmed.
                let (title_y, preview_y) = if title_top { (inner.min.y, inner.min.y + title_h + title_gap) } else { (inner.min.y + thumb.y + title_gap, inner.min.y) };
                if show_title {
                    let title = e.path.as_deref().map(file_name).filter(|n| !n.is_empty()).unwrap_or_else(|| e.title.clone());
                    let shown = truncate(ui.painter(), &title, theme::ui(sx::FONT), inner.width());
                    ui.painter().text(pos2(inner.center().x, title_y + title_h / 2.0), Align2::CENTER_CENTER, shown, theme::ui(sx::FONT), sx.text);
                }
                let preview = ERect::from_min_size(pos2(inner.min.x, preview_y), thumb);
                ui.painter().rect_filled(preview, CornerRadius::same(4), sx.bg_panel);
                let state = self.thumbs.entry(e.id).or_insert(Thumb { tex: None, size: vec2(1.0, 1.0), requested: false });
                if !state.requested {
                    state.requested = true;
                    self.requests.push(Request::Thumbnail(e.id));
                }
                match state.tex {
                    Some(tex) => {
                        // Stretch="Uniform": scaled to fit, centred.
                        let size = state.size;
                        let s = (preview.width() / size.x).min(preview.height() / size.y);
                        ui.painter().image(tex, ERect::from_center_size(preview.center(), size * s), ERect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                    }
                    None => {
                        let icon = if matches!(e.kind, lx_core::history::MediaKind::Video) { "file-video" } else { "file-image" };
                        icons::modern(ui.painter(), icon, preview, 42.0, sx.text.gamma_multiply(0.45));
                    }
                }
                if matches!(e.kind, lx_core::history::MediaKind::Video) {
                    // The play badge: 50 px, #B8181818, a 18 px play glyph in #A9A9A9.
                    let badge = ERect::from_center_size(preview.center(), vec2(50.0, 50.0));
                    ui.painter().circle_filled(badge.center(), 25.0, Color32::from_rgba_unmultiplied(0x18, 0x18, 0x18, 0xB8));
                    icons::modern(ui.painter(), "play", badge, 18.0, Color32::from_rgb(0xA9, 0xA9, 0xA9));
                }
                if resp.clicked() || resp.secondary_clicked() {
                    clicked_empty = false;
                    if !(resp.secondary_clicked() && selected) {
                        self.select(e.id, mods.ctrl, mods.shift, &order);
                    }
                }
                if resp.secondary_clicked() {
                    context = Some(e.id);
                }
                // HandleTaskPointerReleased: a plain click runs the click action (Select only
                // selects; then a double click opens the file).
                let plain = !mods.ctrl && !mods.shift;
                if resp.clicked() && plain && self.layout.click != "Select" {
                    self.thumbnail_click(e, entries, self.layout.click);
                } else if resp.hovered() && double && plain && self.layout.click == "Select" {
                    self.thumbnail_click(e, entries, "OpenFile");
                }
                if resp.drag_started() {
                    clicked_empty = false;
                    if let Some(path) = &e.path {
                        self.requests.push(Request::DragOut(path.clone()));
                    }
                }
                resp.on_hover_text(details(e));
            }
            if bg.clicked() && clicked_empty {
                self.selected.clear();
            }
            if bg.secondary_clicked() && context.is_none() && !self.selected.is_empty() {
                context = self.selected.iter().next().copied();
            }
        });
        if let Some(id) = context {
            self.open_task_menu(ui, id);
        }
    }

    /// The list view: ShareX's task list columns, with the image preview beside it.
    fn list(&mut self, ui: &mut egui::Ui, full: ERect, entries: &[Entry], sx: &Sx) {
        // UpdateImagePreview: shown always, never, or when the selected task is an image file.
        let selected = self.last_clicked.and_then(|id| entries.iter().find(|e| e.id == id)).or(entries.first());
        let is_image = selected.and_then(|e| e.path.as_deref()).is_some_and(|p| crate::imageviewer::is_image_file(std::path::Path::new(p)) && std::path::Path::new(p).is_file());
        let shown = match self.layout.preview {
            1 => false,
            2 => is_image,
            _ => true,
        };
        let area = if !shown {
            full
        } else if self.layout.preview_bottom {
            let h = if full.height() >= 360.0 { (full.height() * 0.4).clamp(140.0, 320.0) } else { 0.0 };
            let area = ERect::from_min_max(full.min, pos2(full.max.x, full.max.y - h));
            if h > 0.0 {
                self.preview(ui, ERect::from_min_max(pos2(full.min.x, area.max.y), full.max), entries, sx);
            }
            area
        } else {
            let w = if full.width() >= 640.0 { (full.width() * 0.32).clamp(220.0, 360.0) } else { 0.0 };
            let area = ERect::from_min_max(full.min, pos2(full.max.x - w, full.max.y));
            if w > 0.0 {
                self.preview(ui, ERect::from_min_max(pos2(area.max.x, full.min.y), full.max), entries, sx);
            }
            area
        };
        let order: Vec<i64> = entries.iter().map(|e| e.id).collect();
        // TaskListColumnLayout: a 22 px status icon column, then these defaults; URL takes the rest.
        let names = ["Filename", "Status", "Progress", "Speed", "Elapsed", "Remaining", "URL"];
        let widths = [150.0, 65.0, 125.0, 80.0, 55.0, 70.0];
        // Application settings > List view > Show columns.
        let header = ERect::from_min_size(area.min, vec2(area.width(), if self.layout.columns { sx::TASK_HEADER_H } else { 0.0 }));
        let header_painter = if self.layout.columns { ui.painter().clone() } else { ui.painter().with_clip_rect(ERect::NOTHING) };
        header_painter.rect_filled(header, 0.0, sx.bg_toolbar);
        header_painter.hline(header.x_range(), header.max.y - 0.5, Stroke::new(1.0, sx.separator));
        let mut x = header.min.x + 22.0;
        for (i, name) in names.iter().enumerate() {
            let w = widths.get(i).copied().unwrap_or((header.max.x - x).max(40.0));
            let t = truncate(ui.painter(), name, theme::semibold(12.0), w - 8.0);
            header_painter.text(pos2(x + 4.0, header.center().y), Align2::LEFT_CENTER, t, theme::semibold(12.0), sx.text_secondary);
            if i < widths.len() {
                header_painter.vline(x + w - 0.5, (header.min.y + 5.0)..=(header.max.y - 5.0), Stroke::new(1.0, sx.separator));
            }
            x += w;
        }
        let body = ERect::from_min_max(pos2(area.min.x, header.max.y), area.max);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(body));
        child.set_clip_rect(body);
        let mut context = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(&mut child, |ui| {
            // Rows are 22 px and touch, as in ShareX's task list.
            ui.spacing_mut().item_spacing.y = 0.0;
            let mods = ui.input(|i| i.modifiers);
            for e in entries {
                let (row, resp) = ui.allocate_exact_size(vec2(body.width(), sx::TASK_ROW_H), Sense::click_and_drag());
                let selected = self.selected.contains(&e.id);
                if selected {
                    ui.painter().rect_filled(row, 0.0, sx.accent);
                } else if resp.hovered() {
                    ui.painter().rect_filled(row, 0.0, sx.control_hover);
                }
                let ink = if selected { sx.on_accent } else { sx.text };
                let (status, icon) = if e.url.is_some() || e.path.is_some() { ("Done", "circle-check") } else { ("Stopped", "circle") };
                icons::modern(ui.painter(), icon, ERect::from_min_size(row.min, vec2(22.0, row.height())), 13.0, if selected { sx.on_accent } else { sx.text_secondary });
                let values = [e.path.as_deref().map(file_name).unwrap_or_else(|| e.title.clone()), status.to_string(), "100%".to_string(), String::new(), String::new(), String::new(), e.url.clone().unwrap_or_default()];
                let mut x = row.min.x + 22.0;
                for (i, v) in values.iter().enumerate() {
                    let w = widths.get(i).copied().unwrap_or((row.max.x - x).max(40.0));
                    let t = truncate(ui.painter(), v, theme::ui(12.0), w - 8.0);
                    ui.painter().text(pos2(x + 4.0, row.center().y), Align2::LEFT_CENTER, t, theme::ui(12.0), ink);
                    x += w;
                }
                if resp.clicked() || (resp.secondary_clicked() && !selected) {
                    self.select(e.id, mods.ctrl, mods.shift, &order);
                }
                if resp.secondary_clicked() {
                    context = Some(e.id);
                }
                if resp.double_clicked() {
                    if let Some(path) = &e.path {
                        self.requests.push(Request::OpenPath(path.clone()));
                    }
                }
                if resp.drag_started() {
                    if let Some(path) = &e.path {
                        self.requests.push(Request::DragOut(path.clone()));
                    }
                }
            }
        });
        if let Some(id) = context {
            self.open_task_menu(ui, id);
        }
    }

    /// ExecuteThumbnailClick.
    fn thumbnail_click(&mut self, e: &Entry, entries: &[Entry], action: &str) {
        let path = e.path.clone().filter(|p| std::path::Path::new(p).is_file());
        let image = path.as_deref().is_some_and(|p| crate::imageviewer::is_image_file(std::path::Path::new(p)));
        match action {
            "Default" => match path {
                Some(p) if image => {
                    let images: Vec<std::path::PathBuf> = entries.iter().filter_map(|x| x.path.as_deref()).map(std::path::PathBuf::from).filter(|q| q.is_file() && crate::imageviewer::is_image_file(q)).collect();
                    let at = images.iter().position(|q| q.as_os_str() == std::ffi::OsStr::new(&p)).unwrap_or(0);
                    self.requests.push(Request::Show(crate::boxes::Ask::ViewImages(images, at)));
                }
                Some(p) => self.requests.push(Request::OpenPath(p)),
                None => {}
            },
            "OpenImageViewer" if image => self.requests.push(Request::Show(crate::boxes::Ask::ViewImage(path.map(std::path::PathBuf::from).unwrap_or_default()))),
            "OpenFile" => {
                if let Some(p) = e.path.clone() {
                    self.requests.push(Request::OpenPath(p));
                }
            }
            "OpenFolder" => {
                if let Some(p) = e.path.clone() {
                    self.requests.push(Request::Reveal(p));
                }
            }
            "OpenURL" => {
                if let Some(u) = e.url.clone() {
                    self.requests.push(Request::OpenPath(u));
                }
            }
            "EditImage" if image => self.requests.push(Request::Open(e.id, LoadPurpose::Edit)),
            _ => {}
        }
    }

    /// The image preview beside the list: a checkered, rounded frame 6 px in.
    fn preview(&mut self, ui: &mut egui::Ui, pane: ERect, entries: &[Entry], sx: &Sx) {
        ui.painter().rect_filled(pane, 0.0, sx.bg_panel);
        if self.layout.preview_bottom {
            ui.painter().hline(pane.x_range(), pane.min.y + 0.5, Stroke::new(1.0, sx.separator));
        } else {
            ui.painter().vline(pane.min.x + 0.5, pane.y_range(), Stroke::new(1.0, sx.separator));
        }
        let Some(e) = self.last_clicked.and_then(|id| entries.iter().find(|e| e.id == id)).or(entries.first()) else { return };
        let state = self.thumbs.entry(e.id).or_insert(Thumb { tex: None, size: vec2(1.0, 1.0), requested: false });
        if !state.requested {
            state.requested = true;
            self.requests.push(Request::Thumbnail(e.id));
        }
        let Some(tex) = state.tex else { return };
        let frame = pane.shrink(6.0);
        checkerboard(ui.painter(), frame, sx);
        ui.painter().rect_stroke(frame, CornerRadius::same(4), Stroke::new(1.0, sx.border), StrokeKind::Inside);
        // StretchDirection="DownOnly": never enlarged.
        let size = state.size;
        let s = (frame.width() / size.x).min(frame.height() / size.y).min(1.0);
        ui.painter().image(tex, ERect::from_center_size(frame.center(), size * s), ERect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        // MainWindow.axaml.cs:585-601: a click shows the task list's images in the image viewer.
        if ui.interact(frame, Id::NULL.with("preview-click"), Sense::click()).clicked() {
            if let Some(path) = e.path.clone() {
                let images: Vec<std::path::PathBuf> = entries.iter().filter_map(|x| x.path.as_deref()).map(std::path::PathBuf::from).filter(|p| p.is_file() && crate::imageviewer::is_image_file(p)).collect();
                let at = images.iter().position(|p| p.as_os_str() == std::ffi::OsStr::new(&path)).unwrap_or(0);
                self.requests.push(Request::Show(crate::boxes::Ask::ViewImages(images, at)));
            }
        }
    }

    /// With nothing captured yet: the "hotkeys" panel (MainWindow.axaml: hotkey-panel).
    fn empty_state(&mut self, ui: &mut egui::Ui, area: ERect, s: &Settings, sx: &Sx) {
        // The hotkey list's rows that have keys and a task.
        let tips: Vec<(Action, String, String)> = (0..s.workflows.len())
            .filter(|&i| !s.workflows[i].hotkey.is_empty() && s.workflows[i].job != crate::jobs::Job::None)
            .map(|i| (Action::Workflow(i), crate::hotkeys::display(&s.workflows[i].hotkey), s.workflows[i].title()))
            .collect();
        let pad = 18.0;
        let row_h = 17.0 + 16.0;
        let inner_w = (area.width() - 56.0).min(530.0) - 2.0 * pad;
        let hint_font = theme::ui(sx::FONT);
        let hint = ui.painter().layout(HOTKEY_HINT.to_string(), hint_font.clone(), sx.text, inner_w - 16.0);
        let content_h = 28.0 + 8.0 + hint.size().y + 8.0 + 8.0 + tips.len() as f32 * row_h;
        let panel_h = (content_h + 2.0 * pad).min(430.0).min(area.height() - 56.0);
        let panel = ERect::from_center_size(area.center(), vec2(inner_w + 2.0 * pad, panel_h));
        ui.painter().rect_filled(panel, CornerRadius::same(8), sx.bg_panel);
        ui.painter().rect_stroke(panel, CornerRadius::same(8), Stroke::new(1.0, sx.border), StrokeKind::Inside);
        let inner = panel.shrink(pad);
        // Heading: keyboard icon (22, accent) and "LawyerX hotkeys" (19, semibold), 9 apart.
        let title_font = theme::semibold(19.0);
        let title = ui.painter().layout_no_wrap("LawyerX hotkeys".into(), title_font, sx.text);
        let head_w = 22.0 + 9.0 + title.size().x;
        let head_x = inner.center().x - head_w / 2.0;
        icons::modern(ui.painter(), "keyboard", ERect::from_min_size(pos2(head_x, inner.min.y), vec2(22.0, 28.0)), 22.0, sx.accent_icon);
        ui.painter().galley(pos2(head_x + 31.0, inner.min.y + 14.0 - title.size().y / 2.0), title, sx.text);
        let mut y = inner.min.y + 28.0 + 8.0;
        ui.painter().galley(pos2(inner.center().x - hint.size().x / 2.0, y), hint.clone(), sx.text);
        y += hint.size().y + 16.0;
        let key_w = tips.iter().map(|(_, k, _)| ui.painter().layout_no_wrap(k.clone(), theme::mono(sx::FONT), sx.text).size().x).fold(155.0f32, f32::max);
        for (action, keys, desc) in &tips {
            if y + row_h > inner.max.y + 1.0 {
                break;
            }
            let row = ERect::from_min_size(pos2(inner.min.x, y), vec2(inner.width(), row_h));
            ui.painter().hline(row.x_range(), row.min.y + 0.5, Stroke::new(1.0, sx.border));
            let ok = !self.hotkey_errors.contains_key(action);
            let cell = ERect::from_min_size(pos2(row.min.x + 6.0, row.min.y), vec2(24.0, row_h));
            icons::modern(ui.painter(), if ok { "circle-check" } else { "circle-x" }, cell, 17.0, if ok { sx.accent_icon } else { sx::FAILED });
            ui.painter().text(pos2(cell.max.x + 10.0, row.center().y), Align2::LEFT_CENTER, keys, theme::mono(sx::FONT), sx.text);
            let dx = cell.max.x + 10.0 + key_w + 10.0;
            let d = truncate(ui.painter(), desc, theme::ui(sx::FONT), row.max.x - 6.0 - dx);
            ui.painter().text(pos2(dx, row.center().y), Align2::LEFT_CENTER, d, theme::ui(sx::FONT), sx.text);
            y += row_h;
        }
    }

    // ---- menus ----

    /// ShareX's task right-click menu, for the selected captures (MainWindow.BuildTaskContextMenu).
    /// As in ShareX, items that do not apply to the selection are left out; those LawyerX cannot
    /// do yet are greyed. The items that list ShareX's built-in services (Delete item remotely,
    /// Shorten / Share selected URL) are not there.
    fn open_task_menu(&mut self, ui: &egui::Ui, id: i64) {
        let Some(e) = self.entries.iter().find(|e| e.id == id).cloned() else { return };
        let at = ui.input(|i| i.pointer.interact_pos()).unwrap_or(pos2(0.0, 0.0));
        let sel: Vec<Entry> = self.entries.iter().filter(|x| x.id == e.id || self.selected.contains(&x.id)).cloned().collect();
        let entries = task_menu_entries(&e, &sel, self.view == View::List, !self.entries.iter().all(|x| self.hidden.contains(&x.id)));
        self.menu = Some((Popup::new(Id::NULL.with("task-menu"), at, entries.0), MenuKind::Task(entries.1.0)));
        self.open_item = None;
    }

    /// ShareX's Tools grid (MainWindow.axaml.cs BuildGridMenuContent): each category a centred
    /// accent heading over a three-column grid of 34 px buttons, separated by 1 px lines;
    /// "Edit" in the corner switches to choosing which tools show.
    fn tool_grid(&mut self, ctx: &egui::Context, sx: &Sx) {
        let Some(g) = self.grid.as_mut() else { return };
        let font = theme::ui(sx::FONT);
        // ShareX.Density.ToolGrid.*, by the Tool menus spacing.
        use crate::spacing::{px, text_px, Area::ToolMenus as T};
        let (button_h, pad, gap, bpad) = (px(T, 26.0, 34.0), px(T, 6.0, 10.0), px(T, 6.0, 8.0), px(T, 6.0, 8.0));
        let (sep_top, sep_bottom, head_m, first_top, first_bottom) = (px(T, 5.0, 9.0), px(T, 4.0, 7.0), px(T, 1.0, 3.0), px(T, 0.0, 1.0), px(T, 1.0, 3.0));
        let header_font = theme::ui(text_px(T, 14.0, 16.0));
        let badge_font = theme::semibold(10.0);
        let is_new = |label: &str| matches!(label, "Photo editor..." | "Pixel editor...");
        let label_of = |e: &MenuEntry| match e {
            MenuEntry::Item { label, .. } | MenuEntry::Sub { label, .. } => label.clone(),
            MenuEntry::Sep => String::new(),
        };
        // UniformGrid: every column as wide as the widest item.
        let probe = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, Id::NULL.with("grid-probe")));
        let switch_w = if g.editing { 40.0 + 2.0 } else { 0.0 };
        let mut col_w: f32 = 120.0;
        for (_, entries) in &g.cats {
            for e in entries {
                let l = label_of(e);
                let text = probe.layout_no_wrap(l.clone(), font.clone(), Color32::WHITE).size().x;
                let badge = if is_new(&l) { 8.0 + probe.layout_no_wrap("New".into(), badge_font.clone(), Color32::WHITE).size().x + 12.0 } else { 0.0 };
                col_w = col_w.max(switch_w + 16.0 + gap + text + badge + 2.0 * bpad);
            }
        }
        let visible = |e: &MenuEntry, hidden: &[String], editing: bool| editing || !hidden.contains(&label_of(e));
        let cats: Vec<(&'static str, Vec<MenuEntry>)> = g.cats.iter().map(|(h, es)| (*h, es.iter().filter(|e| visible(e, &self.hidden_tools, g.editing)).cloned().collect::<Vec<_>>())).filter(|(_, es)| !es.is_empty()).collect();
        let header_h = probe.layout_no_wrap("Ag".into(), header_font.clone(), Color32::WHITE).size().y;
        let mut h = 2.0 * pad + 2.0;
        for (i, (_, es)) in cats.iter().enumerate() {
            h += if i == 0 { first_top + header_h + first_bottom } else { sep_top + 1.0 + sep_bottom + head_m + header_h + head_m };
            h += es.len().div_ceil(3) as f32 * button_h;
        }
        let w = 3.0 * col_w + 2.0 * pad + 2.0;
        let screen = ctx.content_rect();
        let o = pos2(g.anchor.x.min(screen.max.x - w).max(screen.min.x), g.anchor.y.min(screen.max.y - h).max(screen.min.y));
        let rect = ERect::from_min_size(o, vec2(w, h));
        let mut chosen: Option<Cmd> = None;
        let mut toggle: Option<(String, bool)> = None;
        let mut flip_edit = false;
        let mut over = false;
        egui::Area::new(Id::NULL.with("tool-grid")).order(egui::Order::Foreground).fixed_pos(o).constrain(false).fade_in(false).interactable(true).show(ctx, |ui| {
            let painter = ui.painter().clone();
            painter.rect_filled(rect.translate(vec2(0.0, 2.0)).expand(2.0), CornerRadius::same(10), Color32::from_black_alpha(if sx.dark { 70 } else { 30 }));
            painter.rect_filled(rect, CornerRadius::same(8), sx.bg_menu);
            painter.rect_stroke(rect, CornerRadius::same(8), Stroke::new(1.0, sx.border), StrokeKind::Inside);
            over |= ui.allocate_rect(rect, Sense::click()).hovered();
            let inner = rect.shrink(1.0 + pad);
            // The Edit / Done button, top right, over the first heading.
            let edit_label = if g.editing { "Done" } else { "Edit" };
            let edit_w = 5.0 + 14.0 + 6.0 + probe.layout_no_wrap(edit_label.into(), theme::ui(11.0), Color32::WHITE).size().x + 5.0;
            let edit = ERect::from_min_size(pos2(inner.max.x - edit_w - 2.0, inner.min.y), vec2(edit_w, 22.0));
            let er = ui.interact(edit, Id::NULL.with("grid-edit"), Sense::click());
            if er.hovered() {
                painter.rect_filled(edit, CornerRadius::same(5), sx.control_hover);
            }
            icons::modern(&painter, if g.editing { "check" } else { "edit" }, ERect::from_min_size(pos2(edit.min.x + 5.0, edit.min.y), vec2(14.0, 22.0)), 14.0, sx.accent_icon);
            painter.text(pos2(edit.min.x + 5.0 + 14.0 + 6.0, edit.center().y), Align2::LEFT_CENTER, edit_label, theme::ui(11.0), sx.text);
            if er.clicked() {
                flip_edit = true;
            }
            let mut y = inner.min.y;
            for (ci, (header, entries)) in cats.iter().enumerate() {
                if ci > 0 {
                    y += sep_top;
                    painter.hline((inner.min.x + 7.0)..=(inner.max.x - 7.0), y + 0.5, Stroke::new(1.0, sx.separator));
                    y += 1.0 + sep_bottom + head_m;
                } else {
                    y += first_top;
                }
                painter.text(pos2(inner.center().x, y + header_h / 2.0), Align2::CENTER_CENTER, *header, header_font.clone(), sx.accent_text);
                y += header_h + if ci > 0 { head_m } else { first_bottom };
                for (n, e) in entries.iter().enumerate() {
                    let MenuEntry::Item { icon, label, enabled, action, .. } = e else { continue };
                    let cell = ERect::from_min_size(pos2(inner.min.x + (n % 3) as f32 * col_w, y + (n / 3) as f32 * button_h), vec2(col_w, button_h));
                    let shown = !self.hidden_tools.contains(label);
                    let active = if g.editing { true } else { *enabled };
                    let r = ui.interact(cell, Id::NULL.with(("grid-item", ci, n)), if active { Sense::click() } else { Sense::hover() });
                    if active && r.hovered() {
                        painter.rect_filled(cell, CornerRadius::same(5), sx.control_hover);
                    }
                    let mut x = cell.min.x + bpad;
                    if g.editing {
                        // A ToggleSwitch: accent track and dark knob when on, outline when off.
                        let track = ERect::from_min_size(pos2(x, cell.center().y - 10.0), vec2(40.0, 20.0));
                        if shown {
                            painter.rect_filled(track, CornerRadius::same(10), sx.accent);
                            painter.circle_filled(pos2(track.max.x - 10.0, track.center().y), 6.0, sx.on_accent);
                        } else {
                            painter.rect_stroke(track, CornerRadius::same(10), Stroke::new(1.0, sx.text), StrokeKind::Inside);
                            painter.circle_filled(pos2(track.min.x + 10.0, track.center().y), 5.0, sx.text);
                        }
                        x = track.max.x + 2.0 + 6.0;
                    }
                    let ink = if active { sx.text } else { sx.text.gamma_multiply(0.45) };
                    if let Some(name) = icon {
                        icons::modern(&painter, name, ERect::from_min_size(pos2(x, cell.min.y), vec2(16.0, button_h)), 16.0, if active { sx.accent_icon } else { sx.accent_icon.gamma_multiply(0.4) });
                    }
                    x += 16.0 + gap;
                    let badge_w = if is_new(label) { probe.layout_no_wrap("New".into(), badge_font.clone(), Color32::WHITE).size().x + 12.0 } else { 0.0 };
                    let text = truncate(&painter, label, font.clone(), cell.max.x - bpad - x - if badge_w > 0.0 { badge_w + 8.0 } else { 0.0 });
                    let tw = painter.layout_no_wrap(text.clone(), font.clone(), ink).size().x;
                    painter.text(pos2(x, cell.center().y), Align2::LEFT_CENTER, &text, font.clone(), ink);
                    if badge_w > 0.0 {
                        let badge = ERect::from_min_size(pos2(x + tw + 8.0, cell.center().y - 8.0), vec2(badge_w, 16.0));
                        painter.rect_filled(badge, CornerRadius::same(8), sx.accent);
                        painter.text(badge.center(), Align2::CENTER_CENTER, "New", badge_font.clone(), sx.on_accent);
                    }
                    let r = if !*enabled && !g.editing { r.on_hover_text("Not in LawyerX yet") } else { r };
                    if r.clicked() {
                        if g.editing {
                            toggle = Some((label.clone(), shown));
                        } else if let Some(cmd) = g.builder.get(*action) {
                            chosen = Some(cmd);
                        }
                    }
                }
                y += entries.len().div_ceil(3) as f32 * button_h;
            }
        });
        if flip_edit {
            g.editing = !g.editing;
        }
        if let Some((name, hide)) = toggle {
            // Optimistic: the grid redraws with the change before the app saves it.
            if hide {
                self.hidden_tools.push(name.clone());
            } else {
                self.hidden_tools.retain(|t| *t != name);
            }
            self.requests.push(Request::SetToolHidden(name, hide));
        }
        if let Some(cmd) = chosen {
            self.requests.push(Request::Cmd(cmd));
            self.grid = None;
            self.open_item = None;
            return;
        }
        let (escape, pressed) = ctx.input(|i| (i.key_pressed(egui::Key::Escape), i.pointer.any_pressed()));
        if escape || (pressed && !over && !flip_edit) {
            self.grid = None;
            self.open_item = None;
        }
    }

    fn popups(&mut self, ui: &mut egui::Ui, dark: bool) {
        if self.grid.is_some() {
            self.tool_grid(ui.ctx(), &Sx::of(dark));
        }
        let Some((popup, _)) = self.menu.as_mut() else { return };
        match menus::show(ui.ctx(), popup, dark) {
            menus::Outcome::Open => {}
            menus::Outcome::Dismissed => {
                self.menu = None;
                self.open_item = None;
            }
            menus::Outcome::Chose(a) => {
                let (_, kind) = self.menu.take().unwrap();
                self.open_item = None;
                match kind {
                    MenuKind::Commands(b) => {
                        if let Some(cmd) = b.get(a) {
                            self.requests.push(Request::Cmd(cmd));
                        }
                    }
                    MenuKind::Task(actions) => {
                        if let Some(t) = actions.get(a as usize).cloned() {
                            self.run_task_action(t);
                        }
                    }
                }
            }
        }
    }

    fn run_task_action(&mut self, a: TaskAction) {
        let selected: Vec<i64> = self.selected.iter().copied().collect();
        let paths: Vec<String> = self.entries.iter().filter(|e| self.selected.contains(&e.id)).filter_map(|e| e.path.clone()).collect();
        match a {
            TaskAction::OpenUrl(u) | TaskAction::OpenFile(u) => self.requests.push(Request::OpenPath(u)),
            TaskAction::Reveal(p) => self.requests.push(Request::Reveal(p)),
            TaskAction::CopyText(t) => self.requests.push(Request::CopyText(t)),
            TaskAction::CopyFile => self.requests.push(Request::CopyFiles(paths)),
            TaskAction::CopyImage(id) => self.requests.push(Request::Open(id, LoadPurpose::Copy)),
            TaskAction::Edit(id) => self.requests.push(Request::Open(id, LoadPurpose::Edit)),
            TaskAction::Pin(id) => self.requests.push(Request::Open(id, LoadPurpose::Pin)),
            TaskAction::UploadFile(p) => self.requests.push(Request::UploadPath(p)),
            TaskAction::CopyFileText(p) => match std::fs::read_to_string(&p) {
                Ok(t) => self.requests.push(Request::CopyText(t)),
                Err(e) => log::warn!("could not read {p}: {e}"),
            },
            TaskAction::DeleteFiles(files) => self.requests.push(Request::DeleteFiles(files)),
            TaskAction::QrText(t) => self.requests.push(Request::Cmd(crate::commands::Cmd::QrText(t))),
            TaskAction::Beautify(path) => self.requests.push(Request::Cmd(crate::commands::Cmd::ImageBeautifier(Some(path.into())))),
            TaskAction::OpenIn(tool, paths) => self.requests.push(Request::Cmd(crate::commands::Cmd::OpenIn(tool, paths))),
            TaskAction::Effects(path) => self.requests.push(Request::Cmd(crate::commands::Cmd::Effects(crate::fxwin::FxCmd::ToolFile(std::path::PathBuf::from(path))))),
            TaskAction::Hide => {
                self.hidden.extend(selected.iter().copied());
                self.selected.clear();
            }
            TaskAction::ClearList => {
                self.hidden.extend(self.entries.iter().map(|e| e.id));
                self.selected.clear();
            }
            // As ShareX: switching saves Task view mode.
            TaskAction::SwitchView => self.requests.push(Request::SetListView(self.view == View::Thumbnails)),
            TaskAction::Combine(vertical) => {
                // In the order shown (newest first, as in the list).
                let ids: Vec<i64> = self.entries.iter().filter(|e| self.selected.contains(&e.id)).map(|e| e.id).collect();
                self.requests.push(Request::Combine(ids, vertical));
            }
        }
    }
}

/// The Tools grid while open: where, whether choosing which tools show, and its commands.
struct ToolGrid {
    anchor: egui::Pos2,
    editing: bool,
    builder: Builder,
    cats: Vec<(&'static str, Vec<MenuEntry>)>,
}

enum MenuKind {
    Commands(Builder),
    Task(Vec<TaskAction>),
}

#[derive(Default)]
struct TaskMenu(Vec<TaskAction>);

#[derive(Clone, Debug)]
enum TaskAction {
    /// Upload the file to the chosen destination.
    UploadFile(String),
    /// Copy a text file's contents.
    CopyFileText(String),
    /// Send the selected files to the Recycle Bin (asks first) and take them off the list.
    DeleteFiles(Vec<(i64, String)>),
    OpenUrl(String),
    OpenFile(String),
    Reveal(String),
    CopyText(String),
    CopyFile,
    CopyImage(i64),
    Edit(i64),
    Pin(i64),
    /// Add image effects...: the image in the Image effects window (tool mode).
    Effects(String),
    /// Show QR code...: the link in the QR code window.
    QrText(String),
    /// Beautify image...: the image in the editor with the Background panel.
    Beautify(String),
    /// Resize image..., Trim video..., Trim animated GIF...: the files in that tool.
    OpenIn(crate::commands::Opener, Vec<std::path::PathBuf>),
    Hide,
    ClearList,
    SwitchView,
    /// Image combiner: the selected images, vertically (true) or side by side.
    Combine(bool),
}

/// The extension of a path or URL, lower case, without the dot (query and fragment left out).
fn extension(path: &str) -> String {
    let path = path.split(['?', '#']).next().unwrap_or("");
    let name = path.rsplit(['/', '\\']).next().unwrap_or("");
    name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default()
}

/// FileHelpers.IsImageFile / IsVideoFile / IsTextFile, by extension.
fn is_image(path: &str) -> bool {
    matches!(extension(path).as_str(), "jpg" | "jpeg" | "png" | "gif" | "bmp" | "ico" | "tif" | "tiff" | "webp" | "avif" | "heic" | "jxl")
}

fn is_video(path: &str) -> bool {
    matches!(extension(path).as_str(), "mp4" | "webm" | "mkv" | "avi" | "mov" | "flv" | "wmv" | "m4v" | "mpg" | "mpeg" | "3gp" | "vob" | "ogv")
}

fn is_text(path: &str) -> bool {
    matches!(extension(path).as_str(), "txt" | "log" | "json" | "xml" | "html" | "htm" | "css" | "js" | "md" | "csv" | "ini" | "cfg" | "yaml" | "yml" | "cs" | "rs" | "py" | "nfo")
}

/// URLHelpers.IsFileURL: a URL whose path ends in a file name with an extension.
fn is_file_url(url: &str) -> bool {
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    rest.split_once('/').is_some_and(|(_, p)| !extension(p).is_empty())
}

/// ShareX's task right-click menu for `e` (the item clicked) and `sel` (every selected item, `e`
/// among them), item for item (MW.cs:1898-2049). `list_view` names the view switch; `has_items`
/// shows Clear. Returns the entries and the action each one runs.
fn task_menu_entries(e: &Entry, sel: &[Entry], list_view: bool, has_items: bool) -> (Vec<MenuEntry>, TaskMenu) {
    let mut b = TaskMenu::default();
    let mut act = |a: TaskAction| -> u32 {
        b.0.push(a);
        (b.0.len() - 1) as u32
    };
    let item = |icon: &'static str, label: &str, keys: &str, action: Option<u32>| MenuEntry::Item { icon: Some(icon), label: label.into(), shortcut: keys.into(), checked: None, enabled: action.is_some(), action: action.unwrap_or(u32::MAX) };
    let path = e.path.clone().unwrap_or_default();
    // IsFilePathValid / IsFileExist; the image, video and text tests ShareX makes on them.
    let path_valid = !path.is_empty() && !extension(&path).is_empty();
    let exists = path_valid && std::path::Path::new(&path).is_file();
    let image = exists && is_image(&path);
    let any_image = sel.iter().any(|x| x.path.as_deref().is_some_and(|p| is_image(p) && std::path::Path::new(p).is_file()));
    let images = sel.iter().filter(|x| x.path.as_deref().is_some_and(|p| is_image(p) && std::path::Path::new(p).is_file())).count();
    let url = e.url.clone().filter(|u| !u.is_empty());
    let urls: Vec<&str> = sel.iter().filter_map(|x| x.url.as_deref()).filter(|u| !u.is_empty()).collect();
    let image_urls: Vec<&str> = urls.iter().copied().filter(|u| is_file_url(u) && is_image(u)).collect();
    let paths: Vec<String> = sel.iter().filter_map(|x| x.path.clone()).filter(|p| !p.is_empty() && !extension(p).is_empty()).collect();
    let join = |v: Vec<String>| v.join("\r\n");
    let name_of = |p: &str| file_name(p);
    let stem_of = |p: &str| std::path::Path::new(p).file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let folder_of = |p: &str| std::path::Path::new(p).parent().map(|d| d.display().to_string()).unwrap_or_default();

    // Open > (MW.cs:1983-2000).
    let mut open = Vec::new();
    if let Some(u) = &url {
        open.push(item("link", "URL", "Enter", Some(act(TaskAction::OpenUrl(u.clone())))));
    }
    open.push(MenuEntry::Sep);
    if exists {
        open.push(item("file", "File", "Ctrl+Enter", Some(act(TaskAction::OpenFile(path.clone())))));
        open.push(item("folder-open", "Folder", "Shift+Enter", Some(act(TaskAction::Reveal(path.clone())))));
    }

    // Copy > (MW.cs:2002-2049).
    let mut copy = Vec::new();
    if !urls.is_empty() {
        copy.push(item("link", "URL", "Ctrl+C", Some(act(TaskAction::CopyText(join(urls.iter().map(|u| u.to_string()).collect()))))));
    }
    copy.push(MenuEntry::Sep);
    if exists {
        copy.push(item("file", "File", "Shift+C", Some(act(TaskAction::CopyFile))));
    }
    if image {
        copy.push(item("image", "Image", "Alt+C", Some(act(TaskAction::CopyImage(e.id)))));
        copy.push(item("ruler", "Image dimensions", "", Some(act(TaskAction::CopyText(format!("{} x {}", e.width, e.height))))));
    }
    if exists && is_text(&path) {
        copy.push(item("file-text", "Text", "", Some(act(TaskAction::CopyFileText(path.clone())))));
    }
    copy.push(MenuEntry::Sep);
    let fmt = |v: &[&str], f: &dyn Fn(&str) -> String| join(v.iter().map(|u| f(u)).collect());
    if !urls.is_empty() {
        copy.push(item("code", "HTML link", "", Some(act(TaskAction::CopyText(fmt(&urls, &|u| format!("<a href=\"{u}\">{u}</a>")))))));
    }
    if !image_urls.is_empty() {
        copy.push(item("file-code", "HTML image", "", Some(act(TaskAction::CopyText(fmt(&image_urls, &|u| format!("<img src=\"{u}\">")))))));
    }
    if !urls.is_empty() {
        copy.push(item("message", "Forum link", "", Some(act(TaskAction::CopyText(fmt(&urls, &|u| format!("[url]{u}[/url]")))))));
    }
    if !image_urls.is_empty() {
        copy.push(item("messages", "Forum image", "", Some(act(TaskAction::CopyText(fmt(&image_urls, &|u| format!("[img]{u}[/img]")))))));
    }
    if !urls.is_empty() {
        copy.push(item("link", "Markdown link", "", Some(act(TaskAction::CopyText(fmt(&urls, &|u| format!("[{u}]({u})")))))));
    }
    if !image_urls.is_empty() {
        copy.push(item("image", "Markdown image", "", Some(act(TaskAction::CopyText(fmt(&image_urls, &|u| format!("![]({u})")))))));
    }
    copy.push(MenuEntry::Sep);
    if !paths.is_empty() {
        copy.push(item("file-path", "File path", "Ctrl+Shift+C", Some(act(TaskAction::CopyText(join(paths.clone()))))));
        copy.push(item("file", "File name", "", Some(act(TaskAction::CopyText(join(paths.iter().map(|p| stem_of(p)).collect()))))));
        copy.push(item("files", "File name with extension", "", Some(act(TaskAction::CopyText(join(paths.iter().map(|p| name_of(p)).collect()))))));
        copy.push(item("folder", "Folder", "", Some(act(TaskAction::CopyText(join(paths.iter().map(|p| folder_of(p)).collect()))))));
    }

    let mut v = vec![MenuEntry::sub("external-link", "Open", open), MenuEntry::sub("copy", "Copy", copy)];
    if exists {
        v.push(item("file-upload", "Upload selected file", "Ctrl+U", Some(act(TaskAction::UploadFile(path.clone())))));
    }
    if url.as_deref().is_some_and(is_file_url) {
        v.push(item("download", "Download selected URL", "Ctrl+D", None));
    }
    if image {
        v.push(item("image-editor", "Edit image...", "Ctrl+E", Some(act(TaskAction::Edit(e.id)))));
    }
    if any_image {
        v.push(item("layers", "Edit in Photo editor...", "", None));
        v.push(item("pixel-editor", "Edit in Pixel editor...", "", None));
        let images: Vec<std::path::PathBuf> = paths.iter().filter(|p| is_image(p)).map(std::path::PathBuf::from).collect();
        v.push(item("resize", "Resize image...", "", (!images.is_empty()).then(|| act(TaskAction::OpenIn(crate::commands::Opener::ImageResizer, images)))));
    }
    if exists && is_video(&path) {
        v.push(item("scissors", "Trim video...", "", Some(act(TaskAction::OpenIn(crate::commands::Opener::VideoTrimmer, vec![path.clone().into()])))));
    }
    if exists && extension(&path) == "gif" {
        v.push(item("scissors", "Trim animated GIF...", "", Some(act(TaskAction::OpenIn(crate::commands::Opener::GifTrimmer, vec![path.clone().into()])))));
    }
    if image {
        v.push(item("image-beautifier", "Beautify image...", "", exists.then(|| act(TaskAction::Beautify(path.clone())))));
        v.push(item("magic-wand", "Add image effects...", "", exists.then(|| act(TaskAction::Effects(path.clone())))));
        v.push(item("pin", "Pin to screen", "Ctrl+P", Some(act(TaskAction::Pin(e.id)))));
    }
    v.push(item("trash", "Delete selected item", "Delete", Some(act(TaskAction::Hide))));
    if exists {
        // Every selected item leaves the list; the files that exist go to the Recycle Bin.
        let files: Vec<(i64, String)> = sel.iter().map(|x| (x.id, x.path.clone().unwrap_or_default())).collect();
        v.push(item("file-delete", "Delete selected file...", "Shift+Delete", Some(act(TaskAction::DeleteFiles(files)))));
    }
    if image {
        v.push(item("robot", "Analyze image...", "", exists.then(|| act(TaskAction::OpenIn(crate::commands::Opener::AnalyzeImage, vec![path.clone().into()])))));
    }
    if let Some(u) = &url {
        let enc: String = u.bytes().map(|c| if c.is_ascii_alphanumeric() || b"-_.~".contains(&c) { (c as char).to_string() } else { format!("%{c:02X}") }).collect();
        v.push(item("search", "Search with Google Lens...", "", Some(act(TaskAction::OpenUrl(format!("https://lens.google.com/uploadbyurl?url={enc}"))))));
        v.push(item("inspect-window", "Search with Bing Visual Search...", "", Some(act(TaskAction::OpenUrl(format!("https://www.bing.com/images/search?view=detailv2&iss=sbi&q=imgurl:{enc}"))))));
        v.push(item("qr-code", "Show QR code...", "", Some(act(TaskAction::QrText(u.clone())))));
    }
    if image {
        // ShareX's OCR window on the file (TaskHelpers.OCRImage).
        v.push(item("text-recognition", "OCR image...", "", exists.then(|| act(TaskAction::OpenIn(crate::commands::Opener::Ocr, vec![path.clone().into()])))));
    }
    if images > 1 {
        v.push(MenuEntry::sub("combine", "Combine images...", vec![
            item("columns", "Horizontally", "", Some(act(TaskAction::Combine(false)))),
            item("rows", "Vertically", "", Some(act(TaskAction::Combine(true)))),
        ]));
    }
    v.push(MenuEntry::Sep);
    if has_items {
        v.push(item("clear-list", if list_view { "Clear task list" } else { "Clear thumbnail view" }, "", Some(act(TaskAction::ClearList))));
    }
    v.push(if list_view { item("grid", "Switch to thumbnail view", "", Some(act(TaskAction::SwitchView))) } else { item("list-view", "Switch to list view", "", Some(act(TaskAction::SwitchView))) });
    (v, b)
}

/// The task menu's entries, for the screenshot test.
#[cfg(test)]
pub(crate) fn task_menu_for_shot(e: &Entry, sel: &[Entry], list_view: bool) -> Vec<MenuEntry> {
    task_menu_entries(e, sel, list_view, true).0
}

#[cfg(test)]
mod task_menu_tests {
    use super::*;

    fn labels(entries: &[MenuEntry]) -> Vec<String> {
        entries.iter().map(|e| match e {
            MenuEntry::Item { label, enabled, .. } => if *enabled { label.clone() } else { format!("({label})") },
            MenuEntry::Sub { label, .. } => format!("{label} >"),
            MenuEntry::Sep => "-".into(),
        }).collect()
    }

    fn entry(path: Option<String>, url: Option<&str>) -> Entry {
        Entry { id: 1, created_ms: 0, kind: lx_core::history::MediaKind::Image, path, width: 640, height: 480, bytes: 0, app: String::new(), title: String::new(), text: String::new(), url: url.map(String::from), tags: vec![], pinned: false }
    }

    #[test]
    fn a_missing_file_shows_only_what_applies() {
        let e = entry(Some("C:\\nowhere\\x.png".into()), None);
        let (v, _) = task_menu_entries(&e, std::slice::from_ref(&e), true, true);
        assert_eq!(labels(&v), ["Open >", "Copy >", "Delete selected item", "-", "Clear task list", "Switch to thumbnail view"]);
    }

    #[test]
    fn an_image_file_with_a_url_has_sharex_s_items_in_order() {
        let dir = std::env::temp_dir().join(format!("lx-taskmenu-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("shot.png");
        std::fs::write(&f, b"x").unwrap();
        let e = entry(Some(f.display().to_string()), Some("https://i.example.com/a/shot.png"));
        let (v, menu) = task_menu_entries(&e, std::slice::from_ref(&e), false, true);
        assert_eq!(labels(&v), [
            "Open >", "Copy >", "Upload selected file", "(Download selected URL)", "Edit image...", "(Edit in Photo editor...)", "(Edit in Pixel editor...)", "Resize image...",
            "Beautify image...", "Add image effects...", "Pin to screen", "Delete selected item", "Delete selected file...", "Analyze image...",
            "Search with Google Lens...", "Search with Bing Visual Search...", "Show QR code...", "OCR image...", "-", "Clear thumbnail view", "Switch to list view",
        ]);
        let MenuEntry::Sub { entries: copy, .. } = &v[1] else { panic!() };
        assert_eq!(labels(copy), ["URL", "-", "File", "Image", "Image dimensions", "-", "HTML link", "HTML image", "Forum link", "Forum image", "Markdown link", "Markdown image", "-", "File path", "File name", "File name with extension", "Folder"]);
        // Markdown link is ShareX's "[$url]($url)".
        let MenuEntry::Item { action, .. } = &copy[10] else { panic!() };
        assert!(matches!(&menu.0[*action as usize], TaskAction::CopyText(t) if t == "[https://i.example.com/a/shot.png](https://i.example.com/a/shot.png)"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn file_urls_and_kinds_are_read_from_extensions() {
        assert!(is_file_url("https://i.imgur.com/abc.png?x=1"));
        assert!(!is_file_url("https://example.com/"));
        assert!(!is_file_url("https://example.com"));
        assert!(is_image("C:\\a\\B.JPG") && is_video("x.webm") && is_text("notes.txt") && !is_image("x"));
    }
}
