//! The dialog windows, laid out like ShareX's: Hotkey settings, Application settings,
//! Task settings, Custom uploader settings, History, Image history and About.
//!
//! Improvements over ShareX: History and Image history search the text inside captures,
//! and a workflow's steps are edited inline under its hotkey row instead of in a further
//! window.

use crate::app::Action;
use crate::commands::Dialog;
use crate::editor::Gpu;
use crate::icons;
use crate::jobs::Job;
use crate::menus::{self, Entry as MenuEntry, Popup};
use crate::sx::{self, Sx};
use crate::mainwin::{truncate, Request};
use crate::services::LoadPurpose;
use crate::settings::{Settings, Workflow};
use crate::theme::{self, Palette};
use crate::widgets;
use egui::{pos2, vec2, Align2, Color32, CornerRadius, Id, Rect as ERect, RichText, Sense, Stroke, StrokeKind};
use lx_core::history::{Entry, Query};
use lx_core::Bitmap;
use std::collections::HashMap;

pub fn title(d: Dialog) -> &'static str {
    match d {
        Dialog::HotkeySettings => "LawyerX - Hotkey settings",
        Dialog::ApplicationSettings => "LawyerX - Application settings",
        Dialog::TaskSettings => "LawyerX - Task settings",
        Dialog::CustomUploaders => "LawyerX - Custom uploader settings",
        Dialog::History => "LawyerX - History",
        Dialog::ImageHistory => "LawyerX - Image History",
        Dialog::About => "LawyerX - About",
        Dialog::DebugLog => "LawyerX - Debug log",
        Dialog::MouseHighlighter => crate::mhwin::TITLE,
        Dialog::AutoCapture => "LawyerX - Auto capture",
        Dialog::ActionsToolbarEditor => "LawyerX - Edit actions toolbar",
        Dialog::ImportShareX => "LawyerX - Import from ShareX",
        // Set from the window's content when it opens (UploadWins::title).
        Dialog::Upload(_) => "LawyerX",
        Dialog::Tool(t) => t.title(),
        Dialog::Utility(t) => t.title(),
        d @ (Dialog::VideoConverter | Dialog::VideoThumbnailer | Dialog::FFmpegOptions | Dialog::GifMaker | Dialog::GifTrimmer | Dialog::VideoPlayer | Dialog::VideoTrimmer) => crate::videotools::title(d),
        Dialog::QuickTaskEditor => "LawyerX - Quick task menu editor",
        Dialog::StartScreen => crate::startscreen::TITLE,
        Dialog::PinToScreen => "LawyerX - Pin to Screen",
        Dialog::PinOptions(_) => "LawyerX - Pin to Screen options",
        Dialog::BackgroundRemover => "LawyerX - Background Remover",
        Dialog::ScrollingCapture => "LawyerX - Scrolling capture",
        Dialog::Effects(x) => crate::fxwin::Fx::title(x),
        Dialog::Stats => "LawyerX - Stats",
        Dialog::DisplayDiagnostics => "LawyerX - Display diagnostics",
        Dialog::IconPackPrompt => "Choose your icons",
    }
}

/// The smallest a dialog window can be made (ShareX's MinWidth and MinHeight where set).
pub fn min_size(d: Dialog) -> (f32, f32) {
    match d {
        Dialog::Tool(t) => t.min_size(),
        Dialog::Utility(t) => t.min_size(),
        d if crate::videotools::min_size(d).is_some() => crate::videotools::min_size(d).unwrap_or_default(),
        Dialog::About => (650.0, 500.0),
        Dialog::DebugLog => (600.0, 420.0),
        Dialog::MouseHighlighter => crate::mhwin::MIN,
        // Not resizable in ShareX.
        Dialog::AutoCapture => (460.0, 430.0),
        Dialog::ActionsToolbarEditor => (520.0, 430.0),
        Dialog::ImageHistory => (720.0, 500.0),
        Dialog::QuickTaskEditor => (620.0, 500.0),
        // Not resizable in ShareX.
        Dialog::StartScreen => size(d),
        Dialog::PinOptions(_) => crate::pinopts::MIN_SIZE,
        Dialog::BackgroundRemover => crate::bgremove::MIN_SIZE,
        Dialog::ScrollingCapture => crate::scrollwin::MIN_SIZE,
        // Not resizable in ShareX.
        Dialog::PinToScreen => size(d),
        Dialog::Effects(x) => x.min_size(),
        Dialog::Stats => crate::statswin::MIN,
        Dialog::DisplayDiagnostics => crate::displaydiag::MIN,
        // Not resizable in ShareX.
        Dialog::IconPackPrompt => (crate::iconpack::WIDTH, crate::iconpack::HEIGHT),
        _ => {
            let (w, h) = size(d);
            (w * 0.75, h * 0.75)
        }
    }
}

/// Window size in points, close to ShareX's own.
pub fn size(d: Dialog) -> (f32, f32) {
    match d {
        Dialog::HotkeySettings => (680.0, 600.0),
        // ShareX.Density.Settings.WindowWidth follows the Settings windows spacing.
        Dialog::ApplicationSettings => (crate::spacing::settings_window_w(crate::appwin::SIZE.0), crate::appwin::SIZE.1),
        Dialog::TaskSettings => (crate::spacing::settings_window_w(crate::taskwin::SIZE.0), crate::taskwin::SIZE.1),
        Dialog::CustomUploaders => crate::customuploaders::SIZE,
        Dialog::History => (1300.0, 700.0),
        Dialog::ImageHistory => (1100.0, 720.0),
        Dialog::About => (920.0, 540.0),
        Dialog::DebugLog => (850.0, 600.0),
        Dialog::MouseHighlighter => crate::mhwin::SIZE,
        Dialog::AutoCapture => (460.0, 430.0),
        Dialog::ActionsToolbarEditor => (620.0, 570.0),
        Dialog::ImportShareX => (640.0, 600.0),
        Dialog::Upload(w) => crate::uploadwins::attrs(w).size,
        Dialog::Tool(t) => t.size(),
        Dialog::Utility(t) => t.size(),
        d @ (Dialog::VideoConverter | Dialog::VideoThumbnailer | Dialog::FFmpegOptions | Dialog::GifMaker | Dialog::GifTrimmer | Dialog::VideoPlayer | Dialog::VideoTrimmer) => crate::videotools::size(d),
        Dialog::QuickTaskEditor => (760.0, 640.0),
        Dialog::StartScreen => (crate::startscreen::WIDTH, crate::startscreen::height()),
        Dialog::PinToScreen => (crate::pinstart::WIDTH, 16.0 + 67.0 + 12.0 + 88.0 + 16.0),
        Dialog::PinOptions(_) => crate::pinopts::SIZE,
        Dialog::BackgroundRemover => crate::bgremove::SIZE,
        Dialog::ScrollingCapture => crate::scrollwin::SIZE,
        Dialog::Effects(x) => x.size(),
        Dialog::Stats => crate::statswin::SIZE,
        Dialog::DisplayDiagnostics => crate::displaydiag::SIZE,
        Dialog::IconPackPrompt => (crate::iconpack::WIDTH, crate::iconpack::HEIGHT),
    }
}

pub struct Dialogs {
    pub requests: Vec<Request>,
    pub hotkey_errors: HashMap<Action, String>,
    pub recording: Option<Action>,
    /// Modifiers held while recording ("Ctrl + Shift"), shown on the button.
    pub recording_held: String,
    /// Why the last key pressed was not taken, or what "Find free keys" chose.
    pub recording_note: Option<String>,
    /// ShareX is running, so it likely holds keys LawyerX could not register.
    pub sharex_running: bool,
    /// The ShareX setup offered for import (read when that window opens).
    sharex: Option<crate::sharex::Found>,
    sharex_loaded: bool,
    /// Task settings: the default ones, or a hotkey's.
    pub taskwin: crate::taskwin::TaskWin,
    /// Application settings.
    pub appwin: crate::appwin::AppWin,
    /// What the last import did (or is doing).
    pub import_note: Option<String>,
    pub autostart: bool,
    /// Explorer's right-click entries are installed.
    pub explorer_menu: bool,
    pub notice: Option<String>,
    selected_row: Option<usize>,
    /// The task menu of a hotkey row: the popup, the row, and the task each entry picks.
    task_menu: Option<(Popup, usize, Vec<Job>)>,
    /// The right-click menu of a hotkey button, and its row.
    keys_menu: Option<(Popup, usize)>,
    confirm_reset: bool,
    /// ShareX's History window, and the title its window shows.
    pub historywin: crate::historywin::HistoryWin,
    pub history_title: String,
    pub imagehistorywin: crate::historywin::HistoryWin,
    pub image_history_title: String,
    debuglog: crate::debuglog::DebugLogWin,
    mhwin: crate::mhwin::MouseHighlighterWin,
    /// The highlighter's state for its window's button: on by hand, on for a recording.
    pub mh_state: (bool, bool),
    aboutwin: crate::about::AboutWin,
    autocapture: crate::autocapture::AutoCaptureWin,
    /// The Pin to screen window.
    pub pinstart: crate::pinstart::PinStartWin,
    /// The open pin options window and its pin.
    pub pinopts: Option<(u64, crate::pinopts::PinOptsWin)>,
    /// The Background remover window.
    pub bgremove: crate::bgremove::BgRemoverWin,
    /// The Scrolling capture window and the options it shows.
    pub scrollwin: crate::scrollwin::ScrollWin,
    pub scroll_opts: crate::scrollwin::ScrollOpts,
    atb_editor: crate::actionsbar::EditorWin,
    /// ShareX's Stats window (its picture is taken by the app for Share).
    pub statswin: crate::statswin::StatsWin,
    /// ShareX's Display diagnostics window (the app fills in its report).
    pub displaydiag: crate::displaydiag::DisplayDiagWin,
    iconpack: crate::iconpack::IconPackPrompt,
    /// The auto capture run as the window shows it, its count, and the virtual screen.
    pub auto_running: Option<crate::autocapture::Running>,
    pub auto_total: u64,
    pub desktop: lx_core::Rect,
    /// ShareX's upload windows.
    pub up: crate::uploadwins::UploadWins,
    /// ShareX's image tools.
    pub tools: crate::toolwin::Tools,
    /// ShareX's video tools.
    pub video: crate::videotools::Tools,
    /// ShareX's quick task menu editor and start screen.
    quick_editor: crate::quicktask::QuickTaskEditor,
    start_screen: crate::startscreen::StartScreen,
    /// ShareX's image effects windows.
    pub fx: crate::fxwin::Fx,
    /// ShareX's utility tool windows (tools.rs).
    pub utility: crate::tools::Tools,
}

/// Search serials for History are offset so replies can be routed.
pub const HISTORY_SERIAL: u64 = 1 << 41;
pub const IMAGE_HISTORY_SERIAL: u64 = 1 << 42;
pub const STATS_SERIAL: u64 = 1 << 43;

/// A ShareX button (ControlStyles.axaml): control fill, hover fill, 1 px border, 4 px corners;
/// an icon and label laid out as its compact toolbar buttons (9 px padding, 7 px gap).
#[allow(clippy::too_many_arguments)]
fn sx_button(ui: &mut egui::Ui, sx: &Sx, rect: ERect, id: Id, enabled: bool, icon: Option<&'static str>, label: &str, font: &egui::FontId) -> egui::Response {
    let r = ui.interact(rect, id, if enabled { Sense::click() } else { Sense::hover() });
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(4), if enabled && r.hovered() { sx.control_hover } else { sx.control });
    painter.rect_stroke(rect, CornerRadius::same(4), Stroke::new(1.0, sx.control_border), StrokeKind::Inside);
    let ink = if enabled { sx.text } else { sx.text.gamma_multiply(0.45) };
    match (icon, label.is_empty()) {
        (Some(i), true) => icons::modern(painter, i, rect, 16.0, ink),
        (Some(i), false) => {
            icons::modern(painter, i, ERect::from_min_size(pos2(rect.min.x + 9.0, rect.min.y), vec2(16.0, rect.height())), 16.0, ink);
            painter.text(pos2(rect.min.x + 9.0 + 16.0 + 7.0, rect.center().y), Align2::LEFT_CENTER, label, font.clone(), ink);
        }
        (None, false) => {
            painter.text(rect.center(), Align2::CENTER_CENTER, label, font.clone(), ink);
        }
        (None, true) => {}
    }
    r
}

fn group(ui: &mut egui::Ui, p: &Palette, title: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.add_space(4.0);
    ui.label(RichText::new(title).font(theme::semibold(13.0)).color(p.text));
    ui.add_space(4.0);
    egui::Frame::new().stroke(Stroke::new(1.0, p.line_strong)).inner_margin(egui::Margin::same(10)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui);
    });
    ui.add_space(8.0);
}

/// A dark WinForms-like button.
fn button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    ui.add(egui::Button::new(RichText::new(label).font(theme::ui(13.0))).min_size(vec2(90.0, 27.0)))
}

impl Dialogs {
    pub fn new() -> Self {
        Self {
            requests: Vec::new(),
            hotkey_errors: HashMap::new(),
            recording: None,
            recording_held: String::new(),
            recording_note: None,
            sharex_running: false,
            sharex: None,
            sharex_loaded: false,
            taskwin: crate::taskwin::TaskWin::new(None),
            appwin: crate::appwin::AppWin::new(),
            import_note: None,
            autostart: false,
            explorer_menu: false,
            notice: None,
            selected_row: None,
            task_menu: None,
            keys_menu: None,
            confirm_reset: false,
            historywin: crate::historywin::HistoryWin::new(),
            history_title: String::new(),
            imagehistorywin: crate::historywin::HistoryWin::new_images(),
            debuglog: Default::default(),
            mhwin: Default::default(),
            mh_state: (false, false),
            aboutwin: Default::default(),
            autocapture: Default::default(),
            pinstart: Default::default(),
            pinopts: None,
            bgremove: Default::default(),
            scrollwin: Default::default(),
            scroll_opts: Default::default(),
            atb_editor: Default::default(),
            statswin: Default::default(),
            displaydiag: Default::default(),
            iconpack: Default::default(),
            auto_running: None,
            auto_total: 0,
            desktop: lx_core::Rect::default(),
            tools: Default::default(),
            video: Default::default(),
            utility: Default::default(),
            image_history_title: String::new(),
            up: Default::default(),
            quick_editor: Default::default(),
            start_screen: Default::default(),
            fx: Default::default(),
        }
    }

    pub fn refresh(&mut self) {
        self.historywin.reload();
        self.imagehistorywin.reload();
    }

    /// Routes a search reply; returns false if it was not for a dialog.
    pub fn set_results(&mut self, serial: u64, entries: Vec<Entry>, total: u64) -> bool {
        if serial >= STATS_SERIAL {
            // SW.cs:126-160: the whole history, counted in local time.
            use chrono::TimeZone;
            // HistoryStats.cs:132 skips undated items (an imported "0001-01-01").
            let items: Vec<_> = entries.iter().filter(|e| e.created_ms > 0).filter_map(|e| chrono::Local.timestamp_millis_opt(e.created_ms).single().map(|t| (t.naive_local(), e, None))).collect();
            self.statswin.set(crate::stats::Stats::calculate(&items, chrono::Local::now().naive_local(), crate::stats::first_day_of_week()));
            return true;
        }
        if (HISTORY_SERIAL..IMAGE_HISTORY_SERIAL).contains(&serial) {
            self.historywin.set_items(entries);
            return true;
        }
        if serial >= IMAGE_HISTORY_SERIAL {
            self.imagehistorywin.set_items(entries);
            return true;
        }
        let _ = total;
        false
    }

    pub fn set_thumbnail(&mut self, id: i64, bitmap: Option<Bitmap>) {
        self.imagehistorywin.set_thumbnail(id, bitmap);
    }

    /// A dialog window closed. Its textures went with its surface.
    pub fn closed(&mut self, d: Dialog) {
        match d {
            Dialog::HotkeySettings => {
                self.recording = None;
                self.confirm_reset = false;
                self.task_menu = None;
                self.keys_menu = None;
            }
            Dialog::ImageHistory => {
                // A new window each time, as ShareX; its textures went with its surface.
                self.imagehistorywin = crate::historywin::HistoryWin::new_images();
                self.image_history_title.clear();
            }
            Dialog::DebugLog => self.debuglog = Default::default(),
            Dialog::MouseHighlighter => self.mhwin = Default::default(),
            Dialog::Tool(t) => self.tools.closed(t),
            // The clicker is never saved: a new game with every window.
            Dialog::About => self.aboutwin = Default::default(),
            Dialog::Utility(t) => self.utility.closed(t),
            Dialog::AutoCapture => self.autocapture = Default::default(),
            Dialog::QuickTaskEditor => self.quick_editor = Default::default(),
            Dialog::StartScreen => self.start_screen = Default::default(),
            Dialog::PinToScreen => self.pinstart = Default::default(),
            // A new window each time (its textures went with its surface; the worker ends).
            Dialog::BackgroundRemover => self.bgremove = Default::default(),
            Dialog::ScrollingCapture => self.scrollwin = Default::default(),
            Dialog::PinOptions(pid) => {
                if self.pinopts.as_ref().is_some_and(|(p, _)| *p == pid) {
                    self.pinopts = None;
                }
            }
            Dialog::ActionsToolbarEditor => self.atb_editor = Default::default(),
            Dialog::Stats => self.statswin = Default::default(),
            Dialog::DisplayDiagnostics => self.displaydiag = Default::default(),
            Dialog::History => {
                // A new window each time, as ShareX.
                self.historywin = crate::historywin::HistoryWin::new();
                self.history_title.clear();
            }
            Dialog::CustomUploaders => {
                self.notice = None;
                self.up.custom = Default::default();
            }
            d if crate::videotools::owns(d) => self.video.closed(d),
            Dialog::Effects(x) => self.fx.closed(x),
            Dialog::ImportShareX => {
                self.sharex = None;
                self.sharex_loaded = false;
                self.import_note = None;
            }
            _ => {}
        }
    }

    pub fn ui(&mut self, d: Dialog, ui: &mut egui::Ui, gpu: &mut Gpu, s: &mut Settings, dark: bool) {
        let p = Palette::of(dark);
        let full = ui.max_rect();
        ui.painter().rect_filled(full, 0.0, p.bg0);
        match d {
            Dialog::HotkeySettings => self.hotkeys(ui, full, s, &p),
            Dialog::ApplicationSettings => {
                self.appwin.show(ui, s, p.dark);
                for r in self.appwin.requests.drain(..) {
                    use crate::appwin::AppRequest as A;
                    self.requests.push(match r {
                        A::Save => Request::SaveSettings,
                        A::PickColor(path, current) => Request::PickColor { target: crate::boxes::ColorTarget::App, path, current },
                        A::Refresh => Request::ThemeChanged,
                        A::Rebind => Request::Rebind,
                        A::PickRecordingsFolder(true) => Request::PickFolder(true),
                        A::PickRecordingsFolder(false) => Request::DefaultRecordingsFolder,
                        A::SetAutostart(on) => Request::SetAutostart(on),
                        A::SetExplorerMenu(on) => Request::SetExplorerMenu(on),
                        A::SetEditMenu(on) => Request::SetEditMenu(on),
                        A::SetSendTo(on) => Request::SetSendTo(on),
                        A::PickScreenshotsFolder => Request::PickFolder(false),
                        A::OpenScreenshotsFolder => Request::OpenFolder,
                        A::ImportShareX => Request::Cmd(crate::commands::Cmd::Dialog(Dialog::ImportShareX)),
                        A::EditQuickTaskMenu => Request::Cmd(crate::commands::Cmd::Dialog(Dialog::QuickTaskEditor)),
                        A::InstallDevBuild => Request::Cmd(crate::commands::Cmd::InstallDevBuild),
                        A::ImagePrintSettings => Request::Cmd(crate::commands::Cmd::Common(crate::boxes::Common::PrintSettings)),
                        A::ExportBackup { settings, history } => Request::ExportBackup { settings, history },
                        A::ImportBackup => Request::ImportBackup,
                        A::ResetSettings => Request::ResetSettings,
                    });
                }
            }
            Dialog::TaskSettings => {
                self.taskwin.show(ui, s, p.dark);
                for r in self.taskwin.requests.drain(..) {
                    match r {
                        crate::taskwin::TaskRequest::Save => self.requests.push(Request::SaveSettings),
                        crate::taskwin::TaskRequest::PickColor(path, current) => self.requests.push(Request::PickColor { target: crate::boxes::ColorTarget::Task(self.taskwin.row), path, current }),
                        crate::taskwin::TaskRequest::PickScreenshotsFolder => self.requests.push(Request::PickTaskFolder(self.taskwin.row)),
                        crate::taskwin::TaskRequest::SelectRegion => self.requests.push(Request::SelectCustomRegion(self.taskwin.row)),
                        crate::taskwin::TaskRequest::BrowseProgram => self.requests.push(Request::BrowseActionProgram),
                        crate::taskwin::TaskRequest::PickSound(path) => self.requests.push(Request::PickSound(self.taskwin.row, path)),
                        crate::taskwin::TaskRequest::BrowseWatchFolder => self.requests.push(Request::BrowseWatchFolder),
                        crate::taskwin::TaskRequest::ScreenRecordingOptions => {
                            self.video.options_for(self.taskwin.row);
                            self.requests.push(Request::Cmd(crate::commands::Cmd::Dialog(Dialog::FFmpegOptions)));
                        }
                        crate::taskwin::TaskRequest::ImageEffects => self.requests.push(Request::Cmd(crate::commands::Cmd::Effects(crate::fxwin::FxCmd::Presets(self.taskwin.row)))),
                    }
                }
            }
            Dialog::CustomUploaders => {
                self.up.show_custom(ui, s, dark);
                self.requests.extend(self.up.requests.drain(..).map(Request::Upload));
            }
            Dialog::History => {
                self.historywin.show(ui, gpu, s, dark);
                self.history_requests(false);
            }
            Dialog::ImageHistory => {
                self.imagehistorywin.show(ui, gpu, s, dark);
                self.history_requests(true);
            }
            Dialog::MouseHighlighter => {
                self.mhwin.show(ui, s, dark, self.mh_state.0, self.mh_state.1);
                for r in std::mem::take(&mut self.mhwin.requests) {
                    self.requests.push(match r {
                        crate::mhwin::MhRequest::Close => Request::CloseDialog(Dialog::MouseHighlighter),
                        crate::mhwin::MhRequest::PickColor(path, current) => Request::PickColor { target: crate::boxes::ColorTarget::Task(None), path, current },
                        r => Request::MouseHighlighter(r),
                    });
                }
            }
            Dialog::About => {
                self.aboutwin.show(ui, dark);
                for r in std::mem::take(&mut self.aboutwin.requests) {
                    self.requests.push(match r {
                        crate::about::AboutRequest::OpenUrl(u) => Request::OpenPath(u),
                        crate::about::AboutRequest::Close => Request::CloseDialog(Dialog::About),
                    });
                }
            }
            Dialog::ActionsToolbarEditor => {
                let mut items = crate::actionsbar::items(s.app_doc());
                self.atb_editor.show(ui, &mut items, dark);
                if std::mem::take(&mut self.atb_editor.changed) {
                    crate::actionsbar::write_items(s.app_mut(), &items);
                    self.requests.push(Request::ActionsToolbarChanged);
                }
                if std::mem::take(&mut self.atb_editor.close) {
                    self.requests.push(Request::CloseDialog(Dialog::ActionsToolbarEditor));
                }
            }
            Dialog::AutoCapture => {
                let (running, total, desktop) = (self.auto_running, self.auto_total, self.desktop);
                self.autocapture.show(ui, s, running, total, desktop, dark);
                for r in std::mem::take(&mut self.autocapture.requests) {
                    self.requests.push(Request::Auto(r));
                }
            }
            Dialog::DebugLog => {
                self.debuglog.show(ui, dark);
                for r in std::mem::take(&mut self.debuglog.requests) {
                    use crate::debuglog::LogRequest as L;
                    self.requests.push(match r {
                        L::CopyText(t) => Request::CopyText(t),
                        L::OpenPath(p) => Request::OpenPath(p),
                        L::Upload(t) => Request::UploadText(t),
                        L::Close => Request::CloseDialog(Dialog::DebugLog),
                    });
                }
            }
            Dialog::ImportShareX => self.import_sharex(ui, full, s, &p),
            Dialog::Utility(t) => self.utility.show(t, ui, s, dark, &mut self.requests),
            Dialog::Upload(w) => {
                self.up.show(w, ui, s, dark);
                self.requests.extend(self.up.requests.drain(..).map(Request::Upload));
            }
            Dialog::Tool(t) => {
                for r in self.tools.show(t, ui, gpu, s, dark) {
                    use crate::toolwin::ToolRequest as T;
                    self.requests.push(match r {
                        T::Pick { slot, pick } => Request::ToolPick { tool: t, slot, pick },
                        T::Reveal(path) => Request::Reveal(path.to_string_lossy().into_owned()),
                        T::RunImageTask(bitmap) => Request::RunImageTask(bitmap),
                        T::SaveSettings => Request::SaveSettings,
                    });
                }
            }
            d @ (Dialog::VideoConverter | Dialog::VideoThumbnailer | Dialog::FFmpegOptions | Dialog::GifMaker | Dialog::GifTrimmer | Dialog::VideoPlayer | Dialog::VideoTrimmer) => self.video.ui(d, ui, s, dark, &mut self.requests),
            Dialog::QuickTaskEditor => {
                // A copy, so the application settings change only when something was changed.
                let mut doc = s.app_doc().clone();
                self.quick_editor.show(ui, &mut doc, dark);
                if doc != *s.app_doc() {
                    *s.app_mut() = doc;
                }
                for r in std::mem::take(&mut self.quick_editor.requests) {
                    use crate::quicktask::EditorRequest as E;
                    self.requests.push(match r {
                        E::Changed => Request::SaveSettings,
                        E::Close => Request::CloseDialog(d),
                    });
                }
            }
            Dialog::StartScreen => {
                // A copy, so the application settings change only when something was changed.
                let mut doc = s.app_doc().clone();
                self.start_screen.show(ui, &mut doc, self.autostart, dark);
                if doc != *s.app_doc() {
                    *s.app_mut() = doc;
                }
                for r in std::mem::take(&mut self.start_screen.requests) {
                    use crate::startscreen::StartRequest as S;
                    self.requests.push(match r {
                        S::Save => Request::SaveSettings,
                        S::Theme => Request::ThemeChanged,
                        S::SetAutostart(on) => Request::SetAutostart(on),
                        S::Close => Request::CloseDialog(d),
                    });
                }
            }
            Dialog::PinToScreen => {
                self.pinstart.show(ui, dark);
                for r in std::mem::take(&mut self.pinstart.requests) {
                    self.requests.push(Request::PinStart(r));
                }
            }
            Dialog::ScrollingCapture => {
                let opts = self.scroll_opts.clone();
                self.scrollwin.show(ui, gpu, &opts, dark);
                for r in std::mem::take(&mut self.scrollwin.requests) {
                    self.requests.push(Request::Scroll(r));
                }
            }
            Dialog::BackgroundRemover => {
                self.bgremove.show(ui, gpu, s, dark);
                for r in std::mem::take(&mut self.bgremove.requests) {
                    use crate::bgremove::BgRequest as B;
                    self.requests.push(match r {
                        B::OpenPath(p) => Request::OpenPath(p),
                        B::SaveSettings => Request::SaveSettings,
                        r => Request::BgRemover(r),
                    });
                }
            }
            Dialog::PinOptions(pid) => {
                if let Some((p, w)) = self.pinopts.as_mut().filter(|(p, _)| *p == pid) {
                    w.show(ui, dark);
                    for r in std::mem::take(&mut w.requests) {
                        self.requests.push(Request::PinOptions(*p, r));
                    }
                }
            }
            Dialog::Effects(x) => {
                self.fx.ui(x, ui, gpu, dark);
                for r in std::mem::take(&mut self.fx.requests) {
                    use crate::fxwin::FxRequest as F;
                    self.requests.push(match r {
                        F::Open(d) | F::OpenChild(d) => Request::Cmd(crate::commands::Cmd::Effects(crate::fxwin::FxCmd::Child(d))),
                        F::Close(d) => Request::CloseDialog(Dialog::Effects(d)),
                        r => Request::Effects(r),
                    });
                }
            }
            Dialog::Stats => {
                self.statswin.ui(ui, dark);
                for r in std::mem::take(&mut self.statswin.requests) {
                    use crate::statswin::StatsRequest as S;
                    self.requests.push(match r {
                        S::Load => Request::Search { query: Query { limit: 0, ..Default::default() }, serial: STATS_SERIAL },
                        S::Share => Request::Cmd(crate::commands::Cmd::Common(crate::boxes::Common::ShareStats)),
                        S::Close => Request::CloseDialog(Dialog::Stats),
                    });
                }
            }
            Dialog::IconPackPrompt => {
                // IPP.cs:131-136: asked once (ShareX notes it when the window closes).
                if s.app_doc().bool("ShowIconPackPrompt") {
                    s.app_mut().set("ShowIconPackPrompt", false);
                    self.requests.push(Request::SaveSettings);
                }
                let legacy = s.app_doc().str("ThemeOptions.IconPack") == "Legacy";
                self.iconpack.ui(ui, legacy, dark);
                for r in std::mem::take(&mut self.iconpack.requests) {
                    match r {
                        // Applied at once, so the windows behind change too (IPP.cs:111-115).
                        crate::iconpack::PackRequest::Choose(l) => {
                            s.app_mut().set("ThemeOptions.IconPack", if l { "Legacy" } else { "Modern" });
                            self.requests.push(Request::SaveSettings);
                            self.requests.push(Request::ThemeChanged);
                        }
                        crate::iconpack::PackRequest::Close => self.requests.push(Request::CloseDialog(Dialog::IconPackPrompt)),
                    }
                }
            }
            Dialog::DisplayDiagnostics => {
                self.displaydiag.ui(ui, dark);
                for r in std::mem::take(&mut self.displaydiag.requests) {
                    use crate::displaydiag::DiagRequest as D;
                    use crate::boxes::Common;
                    self.requests.push(match r {
                        D::Refresh => Request::Cmd(crate::commands::Cmd::Common(Common::DiagnosticsRefresh)),
                        D::Copy(t) => Request::CopyText(t),
                        D::Save(_) => Request::Cmd(crate::commands::Cmd::Common(Common::DiagnosticsSave)),
                        D::Close => Request::CloseDialog(Dialog::DisplayDiagnostics),
                    });
                }
            }
        }
    }

    /// What the History or Image history window asked for.
    fn history_requests(&mut self, images: bool) {
        let win = if images { &mut self.imagehistorywin } else { &mut self.historywin };
        let requests = std::mem::take(&mut win.requests);
        for r in requests {
            use crate::historywin::HistRequest as H;
            let win = if images { &self.imagehistorywin } else { &self.historywin };
            match r {
                H::LoadAll => self.requests.push(Request::Search { query: Query { limit: 0, ..Default::default() }, serial: if images { IMAGE_HISTORY_SERIAL } else { HISTORY_SERIAL } + 1 }),
                H::Preview(id) => self.requests.push(Request::Open(id, LoadPurpose::Preview(id))),
                H::Thumbnail(id) => self.requests.push(Request::Thumbnail(id)),
                H::Close => self.requests.push(Request::CloseDialog(if images { Dialog::ImageHistory } else { Dialog::History })),
                H::OpenPath(p) => self.requests.push(Request::OpenPath(p)),
                H::Reveal(p) => self.requests.push(Request::Reveal(p)),
                H::CopyText(t) => self.requests.push(Request::CopyText(t)),
                H::CopyFiles(f) => self.requests.push(Request::CopyFiles(f)),
                H::CopyImage(id) => self.requests.push(Request::Open(id, LoadPurpose::Copy)),
                H::Edit(id) => self.requests.push(Request::Open(id, LoadPurpose::Edit)),
                H::Pin(id) => self.requests.push(Request::Open(id, LoadPurpose::Pin)),
                H::Upload(p) => self.requests.push(Request::UploadPath(p)),
                H::Delete(ids) => self.requests.extend(ids.into_iter().map(Request::Delete)),
                H::DeleteFiles(files) => {
                    // Deleted for good, as ShareX's File.Delete.
                    for (id, path) in files {
                        if let Err(e) = std::fs::remove_file(&path) {
                            log::warn!("could not delete {path}: {e}");
                        }
                        self.requests.push(Request::Delete(id));
                    }
                }
                H::SetTags(id, tags) => self.requests.push(Request::SetTags(id, tags)),
                H::Rename(id, name) => {
                    let Some(old) = win.path_of(id) else { continue };
                    let p = std::path::Path::new(&old);
                    let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
                    let new = p.with_file_name(format!("{name}{ext}"));
                    // The same name (in any case) is no rename; an existing file is never replaced.
                    if new.to_string_lossy().eq_ignore_ascii_case(&old) {
                        continue;
                    }
                    let failed = if new.exists() {
                        Some(format!("A file named {} already exists.", new.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()))
                    } else {
                        std::fs::rename(p, &new).err().map(|e| e.to_string())
                    };
                    match failed {
                        None => self.requests.push(Request::SetPath(id, new.to_string_lossy().into_owned())),
                        // FileHelpers.cs:676: a message box.
                        Some(why) => self.requests.push(Request::Show(crate::boxes::Ask::message(format!("Rename file error:\r\n{why}"), "LawyerX - Error", crate::msgbox::Icon::Error))),
                    }
                }
                H::SaveSettings => self.requests.push(Request::SaveSettings),
                H::ShowImages(files, at) => self.requests.push(Request::Show(crate::boxes::Ask::ViewImages(files.into_iter().map(std::path::PathBuf::from).collect(), at))),
            }
        }
    }

    // ---- Hotkey settings (ShareX/Presentation/HotkeySettings/HotkeySettingsWindow.axaml) ----

    /// Hotkey settings, laid out as ShareX 22.5's window: a toolbar docked to the top, a
    /// banner while hotkeys are disabled, then the list (TASK, HOTKEY) of rows, each a task
    /// selector, an edit button, the hotkey button and its status icon. LawyerX adds, in
    /// place: held modifiers shown while recording, keys used twice refused, the reason a key
    /// failed in the status tip (click the red icon to pick free keys), a right-click menu on
    /// the hotkey, and tasks it cannot run yet greyed out.
    fn hotkeys(&mut self, ui: &mut egui::Ui, full: ERect, s: &mut Settings, p: &Palette) {
        let sx = Sx::of(p.dark);
        let painter = ui.painter().clone();
        let font = theme::ui(sx::FONT);
        let semi = theme::semibold(sx::FONT);
        painter.rect_filled(full, 0.0, sx.bg_main);
        let content = ERect::from_min_max(pos2(full.min.x + 10.0, full.min.y), pos2(full.max.x - 10.0, full.max.y - 10.0));
        if self.selected_row.is_some_and(|i| i >= s.workflows.len()) {
            self.selected_row = None;
        }
        let sel = self.selected_row;
        let modal = self.confirm_reset;
        let live = !modal;
        // A menu open when the frame starts takes Escape for itself.
        let menu_was_open = self.task_menu.is_some() || self.keys_menu.is_some();
        let mut changed = false;
        let mut rebind = false;
        let text_w = |t: &str, f: &egui::FontId| painter.layout_no_wrap(t.to_string(), f.clone(), Color32::WHITE).size().x;

        // Toolbar: Add, Remove, Edit task..., Duplicate, up, down ... Reset...
        let tb = ERect::from_min_size(content.min, vec2(content.width(), 1.0 + 8.0 + 34.0 + 8.0 + 1.0));
        painter.rect_filled(tb, CornerRadius { nw: 0, ne: 0, sw: 4, se: 4 }, sx.bg_panel);
        painter.rect_stroke(tb.with_min_y(tb.min.y - 6.0), CornerRadius { nw: 0, ne: 0, sw: 4, se: 4 }, Stroke::new(1.0, sx.border), StrokeKind::Inside);
        let compact_w = |label: &str| 9.0 + 16.0 + 7.0 + text_w(label, &semi) + 9.0;
        let y = tb.min.y + 1.0 + 8.0;
        let mut x = tb.min.x + 1.0 + 8.0;
        #[derive(Clone, Copy, PartialEq)]
        enum Tool {
            Add,
            Remove,
            Edit,
            Duplicate,
            Up,
            Down,
            Reset,
        }
        let mut tool = None;
        for (t, icon, label, enabled) in [(Tool::Add, "plus", "Add", true), (Tool::Remove, "trash", "Remove", sel.is_some()), (Tool::Edit, "settings", "Edit task...", sel.is_some()), (Tool::Duplicate, "duplicate", "Duplicate", sel.is_some())] {
            let r = ERect::from_min_size(pos2(x, y), vec2(compact_w(label), 34.0));
            if sx_button(ui, &sx, r, Id::NULL.with(("hk-tool", label)), enabled && live, Some(icon), label, &semi).clicked() {
                tool = Some(t);
            }
            x = r.max.x + 6.0;
        }
        let can_move = sel.is_some() && s.workflows.len() > 1;
        for (t, icon, tip) in [(Tool::Up, "chevron-up", "Move up"), (Tool::Down, "chevron-down", "Move down")] {
            let r = ERect::from_min_size(pos2(x, y), vec2(34.0, 34.0));
            let resp = sx_button(ui, &sx, r, Id::NULL.with(("hk-tool", tip)), can_move && live, Some(icon), "", &semi).on_hover_text(tip);
            if resp.clicked() {
                tool = Some(t);
            }
            x = r.max.x + 6.0;
        }
        let reset_w = compact_w("Reset...");
        let r = ERect::from_min_size(pos2(tb.max.x - 1.0 - 8.0 - reset_w, y), vec2(reset_w, 34.0));
        if sx_button(ui, &sx, r, Id::NULL.with("hk-reset"), live, Some("reset"), "Reset...", &semi).clicked() {
            tool = Some(Tool::Reset);
        }
        if tool.is_some() {
            // Row menus point at rows by number; the toolbar may be about to move them.
            self.task_menu = None;
            self.keys_menu = None;
        }
        if matches!(tool, Some(Tool::Up | Tool::Down)) {
            self.requests.push(Request::WorkflowsReplaced);
        }
        match tool {
            Some(Tool::Add) => {
                s.workflows.push(Workflow::default());
                self.selected_row = Some(s.workflows.len() - 1);
                changed = true;
            }
            Some(Tool::Remove) => {
                if let Some(i) = sel {
                    self.recording = None;
                    s.workflows.remove(i);
                    self.requests.push(Request::WorkflowRemoved(i));
                    self.selected_row = if s.workflows.is_empty() { None } else { Some(i.min(s.workflows.len() - 1)) };
                        changed = true;
                    rebind = true;
                }
            }
            Some(Tool::Edit) => {
                if let Some(i) = sel {
                    self.requests.push(Request::EditTask(i));
                }
            }
            Some(Tool::Duplicate) => {
                if let Some(i) = sel {
                    // ShareX copies the task settings; the copy has no keys yet.
                    s.workflows.push(Workflow { hotkey: String::new(), ..s.workflows[i].clone() });
                    self.selected_row = Some(s.workflows.len() - 1);
                    changed = true;
                }
            }
            Some(t @ (Tool::Up | Tool::Down)) => {
                if let Some(i) = sel {
                    let n = s.workflows.len();
                    let j = if t == Tool::Up { (i + n - 1) % n } else { (i + 1) % n };
                    let row = s.workflows.remove(i);
                    s.workflows.insert(j, row);
                    self.selected_row = Some(j);
                    self.recording = None;
                    changed = true;
                    rebind = true;
                }
            }
            Some(Tool::Reset) => self.confirm_reset = true,
            None => {}
        }

        // The banner while global hotkeys are disabled.
        let mut top = tb.max.y + 5.0;
        if !s.app().hotkeys_enabled {
            const CANCEL: Color32 = Color32::from_rgb(0xEF, 0x44, 0x44);
            let banner = ERect::from_min_size(pos2(content.min.x, top), vec2(content.width(), 1.0 + 6.0 + 34.0 + 6.0 + 1.0));
            painter.rect_filled(banner, CornerRadius::same(4), sx.control);
            painter.rect_stroke(banner, CornerRadius::same(4), Stroke::new(1.0, CANCEL), StrokeKind::Inside);
            let ix = banner.min.x + 1.0 + 8.0;
            icons::modern(&painter, "warning", ERect::from_min_size(pos2(ix, banner.min.y), vec2(18.0, banner.height())), 18.0, CANCEL);
            painter.text(pos2(ix + 18.0 + 9.0, banner.center().y), Align2::LEFT_CENTER, "Global hotkeys are currently disabled.", font.clone(), sx.text);
            let bw = 9.0 + text_w("Enable hotkeys", &semi) + 9.0;
            let b = ERect::from_min_size(pos2(banner.max.x - 1.0 - 8.0 - bw, banner.min.y + 1.0 + 6.0), vec2(bw, 34.0));
            if sx_button(ui, &sx, b, Id::NULL.with("hk-enable"), live, None, "Enable hotkeys", &semi).clicked() {
                s.app_mut().set("DisableHotkeys", false);
                changed = true;
                rebind = true;
            }
            top = banner.max.y + 5.0;
        }

        // The list panel.
        let panel = ERect::from_min_max(pos2(content.min.x, top), content.max);
        painter.rect_filled(panel, CornerRadius::same(4), sx.bg_panel);
        painter.rect_stroke(panel, CornerRadius::same(4), Stroke::new(1.0, sx.border), StrokeKind::Inside);
        let inner = panel.shrink(1.0 + 8.0);
        let shown_keys = |i: usize, w: &Workflow| -> String {
            if self.recording == Some(Action::Workflow(i)) {
                if self.recording_held.is_empty() { "Press a hotkey...".into() } else { format!("{} + ...", self.recording_held) }
            } else {
                crate::hotkeys::display(&w.hotkey)
            }
        };
        // The hotkey column is as wide as its widest button (a shared size group in ShareX).
        let normal = theme::ui(sx::FONT);
        let hk_w = s.workflows.iter().enumerate().map(|(i, w)| text_w(&shown_keys(i, w), &normal)).fold(0.0f32, f32::max) + 32.0;
        let group_w = hk_w + 4.0 + 32.0;
        let heading = theme::ui(12.0);
        let head_h = text_w("Ag", &heading).max(16.0);
        let head_y = inner.min.y + head_h / 2.0;
        painter.text(pos2(inner.min.x + 4.0, head_y), Align2::LEFT_CENTER, "TASK", heading.clone(), sx.text_secondary);
        painter.text(pos2(inner.max.x - 4.0 - group_w, head_y), Align2::LEFT_CENTER, "HOTKEY", heading, sx.text_secondary);
        let note = self.status_note(s, &sx);
        let note_h = if note.is_some() { 24.0 } else { 0.0 };
        let list = ERect::from_min_max(pos2(inner.min.x, inner.min.y + head_h + 2.0 + 4.0), pos2(inner.max.x, inner.max.y - note_h));
        if let Some((text, colour)) = &note {
            let at = pos2(inner.min.x + 4.0, inner.max.y - note_h / 2.0);
            let shown = truncate(&painter, text, theme::ui(12.0), inner.width() - 8.0);
            let r = ui.interact(ERect::from_min_max(pos2(inner.min.x, inner.max.y - note_h), inner.max), Id::NULL.with("hk-note"), Sense::hover());
            painter.text(at, Align2::LEFT_CENTER, shown, theme::ui(12.0), *colour);
            if r.hovered() {
                r.on_hover_text(text);
            }
        }

        if s.workflows.is_empty() {
            let c = list.center();
            icons::modern(&painter, "keyboard", ERect::from_center_size(pos2(c.x, c.y - 4.0 - 21.0), vec2(42.0, 42.0)), 42.0, sx.text_secondary);
            painter.text(pos2(c.x, c.y + 4.0 + 8.0), Align2::CENTER_CENTER, "Add a hotkey to create a workflow", font.clone(), sx.text);
        }

        enum RowAct {
            Select(usize),
            TaskMenu(usize, egui::Pos2),
            Edit(usize),
            Record(usize),
            KeysMenu(usize, egui::Pos2),
            FindFree(usize),
        }
        let mut acts: Vec<RowAct> = Vec::new();
        let mut lchild = ui.new_child(egui::UiBuilder::new().max_rect(list));
        lchild.set_clip_rect(list.intersect(ui.clip_rect()));
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(&mut lchild, |ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            for i in 0..s.workflows.len() {
                let w = &s.workflows[i];
                let width = ui.available_width();
                let (row, resp) = ui.allocate_exact_size(vec2(width, 3.0 + 34.0 + 3.0), Sense::click());
                let painter = ui.painter();
                let selected = sel == Some(i);
                if selected || (resp.hovered() && live) {
                    painter.rect_filled(row, CornerRadius::same(4), sx.control_hover);
                }
                if resp.clicked() && live {
                    acts.push(RowAct::Select(i));
                }
                let cell = row.shrink2(vec2(4.0, 3.0));
                let status = ERect::from_min_size(pos2(cell.max.x - 32.0, cell.min.y), vec2(32.0, 34.0));
                let hk = ERect::from_min_size(pos2(status.min.x - 4.0 - hk_w, cell.min.y), vec2(hk_w, 34.0));
                let edit = ERect::from_min_size(pos2(hk.min.x - 4.0 - 34.0, cell.min.y), vec2(34.0, 34.0));
                let task = ERect::from_min_max(cell.min, pos2(edit.min.x - 4.0, cell.max.y));
                let supported = w.job.supported();

                // The task selector: icon, name, a pencil when it has its own settings, chevron.
                let tr = sx_button(ui, &sx, task, Id::NULL.with(("hk-task", i)), live, None, "", &semi);
                let painter = ui.painter();
                let mut tx = task.min.x + 8.0;
                if !w.job.icon().is_empty() {
                    icons::modern(painter, w.job.icon(), ERect::from_min_size(pos2(tx, task.min.y), vec2(18.0, 34.0)), 16.0, if supported { sx.accent_icon } else { sx.accent_icon.gamma_multiply(0.4) });
                }
                tx += 18.0 + 7.0;
                let mut right = task.max.x - 8.0 - 14.0;
                icons::modern(painter, "chevron-down", ERect::from_min_size(pos2(right, task.min.y), vec2(14.0, 34.0)), 14.0, sx.text);
                if w.custom() {
                    right -= 7.0 + 14.0;
                    icons::modern(painter, "edit", ERect::from_min_size(pos2(right, task.min.y), vec2(14.0, 34.0)), 14.0, sx.accent_icon);
                }
                let name = truncate(painter, &w.title(), normal.clone(), right - 7.0 - tx);
                painter.text(pos2(tx, task.center().y), Align2::LEFT_CENTER, name, normal.clone(), if supported || w.job == Job::None { sx.text } else { sx.text.gamma_multiply(0.5) });
                let tip = if w.job != Job::None && !supported { "Not in LawyerX yet" } else if w.custom() { "This task has custom settings" } else { "" };
                let tr = if tip.is_empty() { tr } else { tr.on_hover_text(tip) };
                if tr.clicked() {
                    acts.push(RowAct::TaskMenu(i, task.left_bottom()));
                }

                // Edit task settings.
                let er = sx_button(ui, &sx, edit, Id::NULL.with(("hk-edit", i)), live, None, "", &semi).on_hover_text("Edit task settings...");
                icons::modern(ui.painter(), "edit", edit, 17.0, sx.text);
                if er.clicked() {
                    acts.push(RowAct::Edit(i));
                }

                // The hotkey button: click to record, right-click for more.
                let recording = self.recording == Some(Action::Workflow(i));
                let kr = sx_button(ui, &sx, hk, Id::NULL.with(("hk-keys", i)), live, None, "", &semi);
                if recording {
                    ui.painter().rect_stroke(hk, CornerRadius::same(4), Stroke::new(1.0, sx.accent_border), StrokeKind::Inside);
                }
                let label = truncate(ui.painter(), &shown_keys(i, w), normal.clone(), hk.width() - 32.0);
                ui.painter().text(hk.center(), Align2::CENTER_CENTER, label, normal.clone(), sx.text);
                let kr = kr.on_hover_text(if recording { "Hold Ctrl, Alt, Shift or Win and press a key. Esc cancels, Backspace clears." } else { "Click to record new keys; right-click for more." });
                if kr.clicked() {
                    acts.push(RowAct::Record(i));
                }
                if kr.secondary_clicked() && live {
                    acts.push(RowAct::KeysMenu(i, ui.input(|x| x.pointer.interact_pos()).unwrap_or(hk.left_bottom())));
                }

                // Status: registered, registration failed, or not configured.
                let error = self.hotkey_errors.get(&Action::Workflow(i));
                let (icon, colour, tip) = if w.hotkey.is_empty() || recording {
                    ("circle-dashed", sx.text_secondary, "Not configured".to_string())
                } else if !supported {
                    ("circle-dashed", sx.text_secondary, "Not configured: this task is not in LawyerX yet, so its keys are left free.".to_string())
                } else if !s.app().hotkeys_enabled && w.job != Job::DisableHotkeys {
                    // Disabled hotkeys are released, except the one that switches them back on.
                    ("circle-dashed", sx.text_secondary, "Not configured: hotkeys are disabled.".to_string())
                } else if let Some(e) = error {
                    ("circle-x", Color32::from_rgb(0xEF, 0x44, 0x44), format!("Registration failed\n\n{e}\n\nClick to choose keys no other program has taken."))
                } else {
                    ("circle-check", Color32::from_rgb(0x13, 0xDD, 0x9A), "Registered".to_string())
                };
                icons::modern(ui.painter(), icon, status, 19.0, colour);
                let failed = icon == "circle-x";
                let sr = ui.interact(status, Id::NULL.with(("hk-status", i)), if failed && live { Sense::click() } else { Sense::hover() }).on_hover_text(tip);
                if sr.clicked() {
                    acts.push(RowAct::FindFree(i));
                }

            }
        });
        for act in acts {
            match act {
                RowAct::Select(i) => self.selected_row = Some(i),
                RowAct::TaskMenu(i, at) => {
                    self.selected_row = Some(i);
                    let current = s.workflows[i].job;
                    let mut jobs = Vec::new();
                    let mut root = Vec::new();
                    for (cat, list) in Job::groups() {
                        let items: Vec<MenuEntry> = list
                            .into_iter()
                            .map(|job| {
                                jobs.push(job);
                                let icon = (!job.icon().is_empty()).then_some(job.icon());
                                let label = if job.supported() || job == Job::None { job.name().to_string() } else { format!("{}  (not in LawyerX yet)", job.name()) };
                                MenuEntry::Item { icon, label, shortcut: String::new(), checked: Some(job == current), enabled: job.supported() || job == Job::None, action: (jobs.len() - 1) as u32 }
                            })
                            .collect();
                        if cat.is_empty() {
                            root.extend(items);
                        } else {
                            root.push(MenuEntry::Sub { icon: None, label: cat.to_string(), entries: items });
                        }
                    }
                    self.task_menu = Some((Popup::new(Id::NULL.with("hk-task-menu"), at, root), i, jobs));
                }
                // As ShareX: Task settings for this hotkey.
                RowAct::Edit(i) => {
                    self.selected_row = Some(i);
                    self.requests.push(Request::EditTask(i));
                }
                RowAct::Record(i) => {
                    self.selected_row = Some(i);
                    let a = Action::Workflow(i);
                    self.recording = if self.recording == Some(a) { None } else { Some(a) };
                    self.recording_note = None;
                }
                RowAct::KeysMenu(i, at) => {
                    self.selected_row = Some(i);
                    let has = !s.workflows[i].hotkey.is_empty();
                    let entries = vec![
                        MenuEntry::item("keyboard", "Record new keys", 0),
                        MenuEntry::item("search", "Find free keys", 1),
                        MenuEntry::item("trash", "Clear", 2).enabled(has),
                    ];
                    self.keys_menu = Some((Popup::new(Id::NULL.with("hk-keys-menu"), at, entries), i));
                }
                RowAct::FindFree(i) => {
                    self.selected_row = Some(i);
                    self.recording = None;
                    self.requests.push(Request::FindFreeHotkey(Action::Workflow(i)));
                }
            }
        }

        // Menus opened from a row.
        if let Some((popup, row, jobs)) = self.task_menu.as_mut() {
            match menus::show(ui.ctx(), popup, p.dark) {
                menus::Outcome::Open => {}
                menus::Outcome::Dismissed => self.task_menu = None,
                menus::Outcome::Chose(a) => {
                    if let (Some(job), Some(w)) = (jobs.get(a as usize).copied(), s.workflows.get_mut(*row)) {
                        // As ShareX: only the task changes; its settings and description stay.
                        if w.job != job {
                            w.job = job;
                            changed = true;
                            rebind = true;
                        }
                    }
                    self.task_menu = None;
                }
            }
        }
        if let Some((popup, row)) = self.keys_menu.as_mut() {
            let row = *row;
            match menus::show(ui.ctx(), popup, p.dark) {
                menus::Outcome::Open => {}
                menus::Outcome::Dismissed => self.keys_menu = None,
                menus::Outcome::Chose(a) => {
                    self.keys_menu = None;
                    self.recording_note = None;
                    match a {
                        0 => self.recording = Some(Action::Workflow(row)),
                        1 => {
                            self.recording = None;
                            self.requests.push(Request::FindFreeHotkey(Action::Workflow(row)));
                        }
                        _ => {
                            self.recording = None;
                            if let Some(w) = s.workflows.get_mut(row) {
                                w.hotkey.clear();
                            }
                            changed = true;
                            rebind = true;
                        }
                    }
                }
            }
        }

        // Reset confirmation, over the whole window.
        if self.confirm_reset {
            let over = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground, Id::NULL.with("hk-reset-layer")));
            egui::Area::new(Id::NULL.with("hk-reset-area")).order(egui::Order::Foreground).fixed_pos(full.min).show(ui.ctx(), |ui| {
                ui.allocate_rect(full, Sense::click());
            });
            over.rect_filled(full, 0.0, sx.overlay_modal);
            let desc = "All hotkeys and their custom task settings will be replaced with the ShareX defaults.";
            let galley = over.layout(desc.to_string(), font.clone(), sx.text, 390.0 - 2.0 - 36.0);
            let btn_h = 40.0;
            let h = 1.0 + 18.0 + 22.0 + 12.0 + galley.size().y + 12.0 + btn_h + 18.0 + 1.0;
            let card = ERect::from_center_size(full.center(), vec2(390.0, h));
            over.rect_filled(card, CornerRadius::same(4), sx.bg_panel);
            over.rect_stroke(card, CornerRadius::same(4), Stroke::new(1.0, sx.border), StrokeKind::Inside);
            let ci = card.shrink(1.0 + 18.0);
            icons::modern(&over, "reset", ERect::from_min_size(ci.min, vec2(20.0, 22.0)), 20.0, sx.accent_icon);
            over.text(pos2(ci.min.x + 20.0 + 10.0, ci.min.y + 11.0), Align2::LEFT_CENTER, "Reset hotkeys?", theme::semibold(15.0), sx.text);
            over.galley(pos2(ci.min.x, ci.min.y + 22.0 + 12.0), galley, sx.text);
            let reset_w = 10.0 + text_w("Reset", &semi) + 10.0;
            let cancel_w = 10.0 + text_w("Cancel", &semi) + 10.0;
            let reset = ERect::from_min_size(pos2(ci.max.x - reset_w, ci.max.y - btn_h), vec2(reset_w, btn_h));
            let cancel = ERect::from_min_size(pos2(reset.min.x - 8.0 - cancel_w, reset.min.y), vec2(cancel_w, btn_h));
            let mut cancelled = false;
            let mut confirmed = false;
            egui::Area::new(Id::NULL.with("hk-reset-buttons")).order(egui::Order::Tooltip).fixed_pos(full.min).show(ui.ctx(), |ui| {
                cancelled = sx_button(ui, &sx, cancel, Id::NULL.with("hk-reset-cancel"), true, None, "Cancel", &semi).clicked();
                // task-mode-button danger: TaskMode.Cancel fill and border, the border colour on hover.
                let (fill, border) = (Color32::from_rgb(0xDC, 0x26, 0x26), Color32::from_rgb(0xEF, 0x44, 0x44));
                let r = ui.interact(reset, Id::NULL.with("hk-reset-ok"), Sense::click());
                ui.painter().rect_filled(reset, CornerRadius::same(4), if r.hovered() { border } else { fill });
                ui.painter().rect_stroke(reset, CornerRadius::same(4), Stroke::new(1.0, border), StrokeKind::Inside);
                ui.painter().text(reset.center(), Align2::CENTER_CENTER, "Reset", semi.clone(), Color32::WHITE);
                confirmed = r.clicked();
            });
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                cancelled = true;
            }
            if confirmed {
                self.recording = None;
                self.requests.push(Request::WorkflowsReplaced);
                s.workflows = crate::settings::default_hotkeys();
                self.selected_row = None;
                self.confirm_reset = false;
                changed = true;
                rebind = true;
            } else if cancelled {
                self.confirm_reset = false;
            }
        }

        // Escape closes the window, unless it is cancelling something first. (While keys are
        // being recorded the keyboard hook has Escape, to cancel the recording.)
        if !modal && !menu_was_open && self.recording.is_none() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.requests.push(Request::CloseDialog(Dialog::HotkeySettings));
        }
        if changed {
            self.requests.push(Request::SaveSettings);
        }
        if rebind {
            self.requests.push(Request::Rebind);
        }
    }

    #[cfg(test)]
    pub fn task_menu_close(&mut self) {
        self.task_menu = None;
    }

    #[cfg(test)]
    pub fn ask_reset(&mut self) {
        self.confirm_reset = true;
    }

    /// The line under the list: why a key was refused, what "Find free keys" chose, or that
    /// ShareX is running and holds keys LawyerX could not register.
    fn status_note(&self, s: &Settings, sx: &Sx) -> Option<(String, Color32)> {
        let red = Color32::from_rgb(0xEF, 0x44, 0x44);
        if let Some(note) = &self.recording_note {
            return Some((note.clone(), if self.recording.is_some() { red } else { sx.text_secondary }));
        }
        let failed = (0..s.workflows.len()).any(|i| self.hotkey_errors.contains_key(&Action::Workflow(i)) && s.workflows[i].job.supported() && !s.workflows[i].hotkey.is_empty());
        (failed && self.sharex_running && s.app().hotkeys_enabled).then(|| ("ShareX is running and may hold these keys: right-click its tray icon > Disable hotkeys, or exit it.".to_string(), red))
    }

    // ---- Import from ShareX ----

    fn import_sharex(&mut self, ui: &mut egui::Ui, full: ERect, s: &mut Settings, p: &Palette) {
        if !self.sharex_loaded {
            self.sharex = crate::sharex::default_dir().map(|d| crate::sharex::load(&d));
            self.sharex_loaded = true;
        }
        let inner = full.shrink(14.0);
        let footer_h = 74.0;
        let body = ERect::from_min_max(inner.min, pos2(inner.max.x, inner.max.y - footer_h));
        let mut c = ui.new_child(egui::UiBuilder::new().max_rect(body).layout(egui::Layout::top_down(egui::Align::Min)));
        let Some(found) = self.sharex.as_mut() else {
            c.label(RichText::new("No ShareX setup found").font(theme::semibold(15.0)).color(p.text));
            c.add_space(6.0);
            c.label(RichText::new("LawyerX looks for ShareX's settings in Documents\\ShareX. If ShareX keeps them somewhere else (a portable copy), start LawyerX with LAWYERX_SHAREX_DIR set to that folder.").font(theme::ui(13.0)).color(p.dim));
            return;
        };
        c.label(RichText::new("Bring your ShareX setup over").font(theme::semibold(15.0)).color(p.text));
        c.add_space(2.0);
        c.label(RichText::new(format!("From {}. Nothing in ShareX is changed. Untick anything you want to leave behind.", found.dir.display())).font(theme::ui(12.5)).color(p.dim));
        c.add_space(8.0);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(&mut c, |ui| {
            let text = |t: String| RichText::new(t).font(theme::ui(13.0));
            group(ui, p, &format!("Hotkeys ({})", found.hotkeys.len()), |ui| {
                if found.hotkeys.is_empty() {
                    ui.label(text("None set in ShareX.".into()).color(p.dim));
                }
                if !found.hotkeys.is_empty() {
                    ui.label(RichText::new("The ticked rows replace LawyerX's hotkey list, in ShareX's order. Your own workflows (rows with their own settings) and the command palette stay, after them.").font(theme::ui(12.0)).color(p.dim));
                }
                for h in found.hotkeys.iter_mut() {
                    let keys = if h.keys.is_empty() { "no keys".to_string() } else { widgets::pretty_keys(&h.keys).join(" + ") };
                    let usable = h.usable();
                    let kind = match &h.row {
                        None => "  (unknown task)",
                        Some(_) if !usable => "  (not in LawyerX yet: kept, greyed out)",
                        Some(w) if w.custom() => "  (its own settings)",
                        Some(_) => "",
                    };
                    ui.add_enabled(h.row.is_some(), egui::Checkbox::new(&mut h.selected, text(format!("{}: {keys}{kind}", h.label))));
                }
            });
            group(ui, p, "Settings", |ui| {
                if found.settings.is_empty() {
                    ui.label(text("ShareX's application settings were not found.".into()).color(p.dim));
                }
                for st in found.settings.iter_mut() {
                    ui.checkbox(&mut st.selected, text(format!("{}: {}", st.label, st.value)));
                }
            });
            group(ui, p, "Custom uploaders", |ui| {
                if found.uploaders.is_empty() {
                    ui.label(text("None in ShareX.".into()).color(p.dim));
                }
                for u in found.uploaders.iter_mut() {
                    ui.checkbox(&mut u.selected, text(u.destination.name.clone()));
                }
            });
            group(ui, p, "History", |ui| match found.history.as_mut() {
                Some(h) => {
                    ui.checkbox(&mut h.selected, text(format!("{} captures", h.count)));
                    ui.label(RichText::new("The files stay where ShareX saved them. LawyerX lists them in its history, searchable by window title, with their upload links. Thumbnails are made as you scroll.").font(theme::ui(12.0)).color(p.dim));
                }
                None => {
                    ui.label(text("No history found.".into()).color(p.dim));
                }
            });
        });

        // Footer: what happens, then the buttons.
        let note_rect = ERect::from_min_size(pos2(inner.min.x, inner.max.y - footer_h + 6.0), vec2(inner.width(), 30.0));
        let hotkeys_chosen = found.hotkeys.iter().any(|h| h.selected);
        let (note, colour) = match &self.import_note {
            Some(n) => (n.clone(), p.text),
            None if hotkeys_chosen && self.sharex_running => ("ShareX is running. After importing, right-click its tray icon > Disable hotkeys (or exit it) so these keys come to LawyerX.".to_string(), p.danger),
            None => ("Import copies the ticked items into LawyerX. You can change any of them afterwards.".to_string(), p.dim),
        };
        let mut nc = ui.new_child(egui::UiBuilder::new().max_rect(note_rect).layout(egui::Layout::top_down(egui::Align::Min)));
        nc.add(egui::Label::new(RichText::new(note).font(theme::ui(12.5)).color(colour)).wrap());
        let bar = ERect::from_min_size(pos2(inner.min.x, inner.max.y - 28.0), vec2(inner.width(), 28.0));
        let mut b = ui.new_child(egui::UiBuilder::new().max_rect(bar).layout(egui::Layout::left_to_right(egui::Align::Center)));
        b.spacing_mut().item_spacing.x = 8.0;
        let mut set_all = None;
        if button(&mut b, "Select all").clicked() {
            set_all = Some(true);
        }
        if button(&mut b, "Select none").clicked() {
            set_all = Some(false);
        }
        if let Some(on) = set_all {
            for h in found.hotkeys.iter_mut() {
                h.selected = on && h.row.is_some();
            }
            found.settings.iter_mut().for_each(|x| x.selected = on);
            found.uploaders.iter_mut().for_each(|x| x.selected = on);
            if let Some(h) = found.history.as_mut() {
                h.selected = on;
            }
        }
        b.with_layout(egui::Layout::right_to_left(egui::Align::Center), |b| {
            let import = egui::Button::new(RichText::new("Import").font(theme::semibold(13.0)).color(egui::Color32::WHITE)).fill(theme::ACCENT).min_size(vec2(110.0, 27.0));
            if b.add(import).clicked() {
                let done = crate::sharex::apply(found, s);
                let mut parts = Vec::new();
                for (n, what) in [(done.hotkeys, "hotkey"), (done.settings, "setting"), (done.uploaders, "uploader")] {
                    if n > 0 {
                        parts.push(format!("{n} {what}{}", if n == 1 { "" } else { "s" }));
                    }
                }
                let mut note = if parts.is_empty() { "Nothing new to import.".to_string() } else { format!("Imported {}.", parts.join(", ")) };
                if let Some(h) = found.history.as_ref().filter(|h| h.selected) {
                    self.requests.push(Request::ImportShareXHistory(h.db.clone()));
                    note.push_str(&format!(" Adding {} history captures...", h.count));
                }
                if done.hotkeys > 0 && self.sharex_running {
                    note.push_str(" ShareX is still running: disable its hotkeys so these keys come here.");
                }
                self.import_note = Some(note);
                if done.hotkeys > 0 {
                    self.recording = None;
                    self.requests.push(Request::WorkflowsReplaced);
                }
                self.requests.push(Request::SaveSettings);
                self.requests.push(Request::Rebind);
                self.requests.push(Request::ThemeChanged);
            }
        });
    }
}
