//! The application: one event loop that owns every window, the GPU devices, the global
//! hotkeys and the tray icon.
//!
//! LawyerX is a resident process. Everything needed to answer a hotkey (devices,
//! shaders, fonts, overlay windows) is created at startup and kept, so the hotkey path
//! itself only captures, draws and shows.

use crate::editor::{Editor, Gpu, Request};
use crate::gfx::{Painter, Surface};
use crate::commands::{Builder, Cmd, Dialog, TaskFlag};
use crate::dialogs::{self, Dialogs};
use crate::mainwin::{self, MainWin};
use crate::menus::Entry as MenuEntry;
use crate::settings::CaptureKind;
use crate::palette::{self, CommandPalette};
use crate::services::{Job, LoadPurpose, Reply, Services};
use crate::overlay::{self, FrameTex, Outcome, Purpose, Session};
use crate::pipeline;
use crate::recbar;
use crate::pin::{self, Pin};
use crate::pipeline::Capture;
use crate::settings::{Settings, ThemePref};
use crate::theme;
use crate::toast::{self, Toast};
use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use lx_core::Rect;
use lx_platform::os::{self, wins, Frame, Gfx};
use lx_platform::MonitorInfo;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::collections::{HashMap, HashSet};
use std::str::FromStr;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tray_icon::menu::{CheckMenuItem, IconMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{TrayIcon, TrayIconBuilder};
use windows::Win32::Foundation::HWND;
use winit::application::ApplicationHandler;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoopProxy};
use winit::platform::windows::{CornerPreference, WindowAttributesExtWindows};
use winit::window::{Window, WindowId, WindowLevel};

#[derive(Debug)]
pub enum UserEvent {
    Hotkey(u32),
    Menu(String),
    /// A command from the command line or another instance; see `Command`.
    Command(u32),
    /// A command that carries a file path (`--edit-file`, `--upload-file`, `--pin-file`).
    CommandPath(u32, std::path::PathBuf),
    /// A watch folder saw this new file: the hotkey row (None: the defaults), and whether to
    /// move it to the screenshots folder first.
    Watched(Option<usize>, std::path::PathBuf, bool),
    Repaint(WindowId, Duration),
    /// Something queued work that needs the event loop (creating a window).
    Wake,
    /// The windows and controls region capture can snap to, for the overlay with this serial.
    Snaps(u64, Vec<wins::SnapRect>),
    /// A background service finished something.
    Service(Reply),
    /// The tray icon was clicked (true: double-clicked).
    /// A tray icon click: left (double or not) or middle.
    TrayClick(bool),
    TrayMiddleClick,
    /// The pointer moved onto the tray icon; the menu is refreshed before it can open.
    TrayHover,
    /// A recording was finalised (or failed).
    Recorded(Box<Capture>, Result<recording::Recorded, crate::ffrecord::Failure>),
    /// A worker thread waits for an answer (crate::prompt).
    Ask(Box<crate::prompt::Pending>),
    /// An update check or installation finished (or the hourly check is due).
    Update(UpdateMsg),
}

mod uploads;
mod backups;
mod updates;
pub use updates::UpdateMsg;

/// ShareX's notification sounds (NotificationSound).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sound {
    Capture,
    TaskCompleted,
    ActionCompleted,
    Error,
}

/// Started with `-silent` (StartupOptions.SilentRun).
pub static STARTED_SILENT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// What `main` does once this instance has ended: nothing, start LawyerX again (after an
/// update), or start it again elevated (Restart as administrator).
pub static RESTART: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
pub const RESTART_NORMAL: u8 = 1;
pub const RESTART_ADMIN: u8 = 2;
use uploads::{AfterUpload, UrlStage, UrlStep};

/// Command codes shared by the command line and the control channel.
pub mod command {
    pub const REGION: u32 = 1;
    pub const FULLSCREEN: u32 = 2;
    pub const WINDOW: u32 = 3;
    pub const CANCEL: u32 = 4;
    pub const QUIT: u32 = 5;
    pub const EDIT: u32 = 6;
    pub const SHOW: u32 = 7;
    pub const SETTINGS: u32 = 8;
    pub const PALETTE: u32 = 9;
    pub const RECORD: u32 = 10;
    pub const RECORD_GIF: u32 = 11;
    pub const PIN: u32 = 12;
    /// These three carry a file path (`lawyerx --edit-file <file>`), as Explorer's menu sends.
    pub const EDIT_FILE: u32 = 13;
    pub const UPLOAD_FILE: u32 = 14;
    pub const PIN_FILE: u32 = 15;
    /// ShareX's `-ImageEffect "<file>.sxie"`: import an image effect package.
    pub const IMAGE_EFFECT: u32 = 16;
    /// `lawyerx update`: check the update channel now and, if there is a newer build, install
    /// it and restart without asking (the command is the asking). `update-dev`: the same with
    /// the development build (Install dev build).
    pub const UPDATE: u32 = 17;
    pub const UPDATE_DEV: u32 = 18;

    pub fn takes_path(code: u32) -> bool {
        matches!(code, EDIT_FILE | UPLOAD_FILE | PIN_FILE | IMAGE_EFFECT)
    }

    pub fn parse(arg: &str) -> Option<u32> {
        Some(match arg.trim_start_matches('-') {
            "region" => REGION,
            "fullscreen" | "screen" => FULLSCREEN,
            "window" => WINDOW,
            "cancel" => CANCEL,
            "quit" | "exit" => QUIT,
            "edit" => EDIT,
            "show" | "history" => SHOW,
            "settings" => SETTINGS,
            "palette" => PALETTE,
            "record" => RECORD,
            "gif" | "record-gif" => RECORD_GIF,
            "pin" => PIN,
            // ShareX's `-ImageEditor "<file>"`, which its Explorer entry runs.
            "edit-file" | "edit-image" | "e" | "ImageEditor" | "imageeditor" => EDIT_FILE,
            "upload-file" | "upload" | "u" => UPLOAD_FILE,
            "pin-file" | "p" => PIN_FILE,
            "image-effect" | "imageeffect" | "ImageEffect" => IMAGE_EFFECT,
            "update" => UPDATE,
            "update-dev" => UPDATE_DEV,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Action {
    Region,
    Fullscreen,
    ActiveWindow,
    Palette,
    Record,
    RecordGif,
    LastRegion,
    /// A user-defined workflow, by index into `Settings::workflows`.
    Workflow(usize),
}

impl Action {
    /// The hotkey list row that runs it: the row itself for `Workflow`, else the first row
    /// with the same task (as ShareX shows a task's hotkey in its menus).
    pub fn row(self, s: &Settings) -> Option<usize> {
        match self {
            Action::Workflow(i) => (i < s.workflows.len()).then_some(i),
            a => s.workflows.iter().position(|w| w.job.action() == Some(a) && !w.hotkey.is_empty()),
        }
    }

    pub fn hotkey(self, s: &Settings) -> &str {
        self.row(s).map(|i| s.workflows[i].hotkey.as_str()).unwrap_or("")
    }

    /// The name shown for it in Hotkey settings.
    pub fn label(self, s: &Settings) -> String {
        match self {
            Action::Workflow(i) => s.workflows.get(i).map(|w| w.title()).unwrap_or_default(),
            a => crate::jobs::Job::ALL.iter().find(|j| j.action() == Some(a)).map(|j| j.name().to_string()).unwrap_or_default(),
        }
    }

    /// Keys worth trying first when looking for a free shortcut (a letter that names it).
    pub fn preferred_keys(self, s: &Settings) -> &'static [&'static str] {
        use crate::jobs::Job;
        let job = match self {
            Action::Workflow(i) => s.workflows.get(i).map(|w| w.job),
            a => Job::ALL.iter().copied().find(|j| j.action() == Some(a)),
        };
        match job {
            Some(Job::RectangleRegion) => &["KeyD", "KeyR", "KeyS", "Digit4"],
            Some(Job::PrintScreen) => &["KeyF", "Digit3"],
            Some(Job::ActiveWindow) => &["KeyW", "Digit2"],
            Some(Job::CommandPalette) => &["Space", "KeyP"],
            Some(Job::ScreenRecorder) => &["KeyV", "Digit5"],
            Some(Job::ScreenRecorderGIF) => &["KeyG", "Digit6"],
            Some(Job::LastRegion) => &["KeyL"],
            Some(Job::OCR) => &["KeyT"],
            Some(Job::ScreenColorPicker) => &["KeyC"],
            _ => &["Digit1", "Digit7", "Digit8", "Digit9"],
        }
    }

    pub fn hotkey_mut(self, s: &mut Settings) -> Option<&mut String> {
        let i = self.row(s)?;
        Some(&mut s.workflows[i].hotkey)
    }
}
#[derive(Clone, Debug, PartialEq)]
enum WinKind {
    /// Capture overlay for the monitor with this id.
    Overlay(String),
    /// Annotation editor; the number keys into `App::editors`.
    Editor(u64),
    /// The post-capture card.
    Toast,
    /// Launcher, history and settings.
    Main,
    /// Controls shown while recording.
    RecBar,
    /// The screen recorder setup bar (before recording).
    RecSetup,
    /// ShareX's After capture window for one capture; the number keys into `App::afters`.
    AfterCapture(u64),
    /// ShareX's quick task menu.
    QuickTask,
    /// ShareX's Actions toolbar.
    ActionsBar,
    /// One edge of the frame around the recorded area.
    RecFrame,
    /// A capture pinned to the screen; the number keys into `App::pins`.
    Pin(u64),
    /// The command palette.
    Palette,
    /// A settings or history window.
    Dialog(Dialog),
    /// ShareX's Measure window on the monitor with this index in `App::ruler`.
    Ruler(usize),
    /// A common dialog (message box, input box, ...); the number keys into `App::boxes`.
    Box(u64),
}

struct Win {
    window: Arc<Window>,
    kind: WinKind,
    egui: egui::Context,
    input: egui_winit::State,
    surface: Surface,
    device: usize,
    repaint_at: Option<Instant>,
    last_present: Instant,
    frame_tex: Option<FrameTex>,
    monitor: Option<MonitorInfo>,
}

struct ActiveOverlay {
    session: Session,
    /// Captured frames with the index of their monitor in the session.
    frames: Vec<(usize, Frame)>,
    t_hotkey: Instant,
    seen_revision: u64,
    /// Matches the window listing made for this overlay.
    serial: u64,
    /// The pointer when the hotkey was pressed, if screenshots show it.
    cursor: Option<wins::CursorShot>,
    /// Frame statistics for the log: frames drawn, total and slowest draw-and-present time.
    frames_drawn: u32,
    draw_total: Duration,
    draw_max: Duration,
}

pub struct App {
    proxy: EventLoopProxy<UserEvent>,
    gfx_init: GfxInit,
    process_start: Instant,
    ready: bool,
    gfx: Option<Gfx>,
    painters: Vec<Painter>,
    fonts: Option<theme::Fonts>,
    wins: HashMap<WindowId, Win>,
    overlay: Option<ActiveOverlay>,
    /// Counts region captures, so a late window listing never reaches a newer overlay.
    overlay_serial: u64,
    editors: HashMap<u64, Editor>,
    next_editor: u64,
    /// The most recent capture, kept so it can be edited or re-sent.
    last_capture: Option<Capture>,
    /// When `last_capture` was taken; unsaved captures are released after a while.
    last_capture_at: Option<Instant>,
    /// History entry of the most recent saved capture; lets `last_capture` be dropped.
    last_saved: Option<i64>,
    toast: Option<Toast>,
    /// A capture waiting for its card to be shown on the next turn of the event loop.
    pending_toast: Option<(Capture, bool)>,
    /// The capture under way is of a window: it is named with the window capture pattern.
    window_capture: bool,
    /// How long the next card stays: the capture's own task settings, else the defaults.
    /// The toast settings of the task being carried out (taken with its toast).
    toast_config: Option<toast::ToastConfig>,
    /// When the toast's timers look again.
    toast_next: Option<Instant>,
    /// The screen recorder setup bar, while it is open.
    rec_setup: Option<recording::SetupBar>,
    /// The Actions toolbar's window, files dragged over it, tasks its buttons asked for.
    actions_bar: Option<WindowId>,
    atb_drop: bool,
    pending_jobs: Vec<crate::jobs::Job>,
    /// Captures waiting in their After capture window.
    afters: HashMap<u64, PendingAfter>,
    /// Open common dialogs (crate::boxes).
    boxes: crate::boxes::Boxes,
    after_seq: u64,
    /// After capture windows to open on the next turn.
    pending_after: Vec<u64>,
    /// The After capture window's choice for the capture delivered next: its hotkey row,
    /// settings, steps and file name.
    after_override: Option<(Option<usize>, crate::tasksettings::TaskView, crate::settings::Tasks, String, bool)>,
    /// Captures whose upload is still running ("Wait until tasks complete").
    uploads_in_flight: std::cell::RefCell<std::collections::HashSet<u64>>,
    /// The quick task menu and the start screen (apptools.rs).
    tools: apptools::Tools,
    /// The hotkey row a recording runs for (its settings are the ones the bar edits).
    record_row: Option<usize>,
    /// The setup bar was just confirmed: the next start records at once.
    setup_passed: bool,
    /// A recording waiting out its start delay.
    /// What the setup bar asked for, carried out on the next turn of the event loop.
    pending_setup_action: Option<crate::recsetup::SetupAction>,
    /// The settings a recording started from a hotkey with its own settings uses.
    record_view: Option<crate::tasksettings::TaskView>,
    pending_edit: Option<Capture>,
    /// The hotkey row the next editor was opened for (its own ImageEditorOptions, if it has them).
    pending_edit_row: Option<usize>,
    /// Tool options changed in an editor, written to disk when it closes.
    options_unsaved: bool,
    services: Option<Services>,
    main: Option<MainWin>,
    dialogs: Dialogs,
    /// ShareX's image effects: the after capture step's state (fxapp.rs).
    fx: fxapp::FxState,
    /// Commands behind the tray menu's items, by the number in their id.
    tray_cmds: Vec<Cmd>,
    tray_icons: HashMap<&'static str, tray_icon::menu::Icon>,
    /// Menu commands waiting for the event loop (they may open windows).
    pending_cmds: Vec<Cmd>,
    /// A single tray click waits out the double-click time before it acts.
    pending_tray_click: Option<Instant>,
    /// When the tray icon was last double-clicked; Windows sends one more button-up after it.
    tray_double_at: Option<Instant>,
    /// Build the tray menu on the next turn of the event loop, after ready.
    pending_tray_menu: bool,
    /// File steps (copy file, copy path, show in folder) waiting for this capture's save.
    file_tasks: HashMap<u64, crate::settings::Tasks>,
    /// After upload steps of the capture with this number (copy link, open link).
    upload_tasks: Option<(u64, AfterUpload)>,
    /// Uploads that are a step after another upload (URL shortener, sharing service), by
    /// their own number; and the next such number (kept apart from capture numbers).
    url_steps: HashMap<u64, UrlStep>,
    url_step_seq: u64,
    /// The next editor opens with the Background panel (Image beautifier).
    editor_bg_next: bool,
    /// The watch folders running, and the settings they were made from.
    watches: Vec<os::watch::Watch>,
    watch_sig: String,
    /// When the last hotkey was taken (WindowsHotkeyHost.CheckRepeatLimitTime).
    last_hotkey: Option<Instant>,
    /// The next direct capture is this window's, see-through (CaptureTransparent).
    transparent_window: Option<isize>,
    /// The mouse highlighter while it runs; on by hand, on for a recording.
    mouse_hl: Option<os::mousehl::Highlighter>,
    mh_manual: bool,
    mh_recording: bool,
    /// Uploads stopped by "Stop all active uploads": their answers are dropped.
    stopped_uploads: std::collections::HashSet<u64>,
    /// The file to delete when this capture's upload ends ("Delete file locally").
    delete_after_upload: HashMap<u64, std::path::PathBuf>,
    palette: CommandPalette,
    hotkey_errors: HashMap<Action, String>,
    registered: Vec<HotKey>,
    modifiers: winit::keyboard::ModifiersState,
    pending_action: Option<(Cmd, Instant)>,
    pending_command: Option<palette::Command>,
    /// The capture about to get its card is also being uploaded.
    pending_upload: bool,
    /// When to check whether the overlay really lost keyboard focus.
    focus_check: Option<Instant>,
    recording: Option<recording::ActiveRecording>,
    /// Threads finalising recordings; joined on exit so no file is left half-written.
    finishing: Vec<std::thread::JoinHandle<()>>,
    pending_recording: Option<(Capture, bool)>,
    pins: HashMap<u64, Pin>,
    next_pin: u64,
    pending_pin: Option<Capture>,
    /// Where the pending pin's image was on screen (a region pinned from the screen).
    pending_pin_at: Option<lx_core::Point>,
    /// The Pin to screen window is waiting on its "Select region..." capture.
    pin_start_region: bool,
    /// The hotkey row (by name: rows move) whose task the next pin belongs to (ShareX's
    /// ToolsSettingsReference); its own Tools settings are used when it has them.
    pin_row: Option<String>,
    /// The same for the Pin to screen window that is open.
    pin_start_row: Option<String>,
    /// When the Pin to screen window's region capture starts (200 ms after it hides).
    pin_start_at: Option<Instant>,
    /// When the Scrolling capture window's selection starts (250 ms after it minimises).
    scroll_select_at: Option<Instant>,
    /// Pin to screen window choices, run where the event loop is at hand.
    pending_pin_start: Vec<crate::pinstart::StartRequest>,
    /// The Measure windows (the Ruler hotkey).
    ruler: Option<crate::ruler::Session>,
    /// The area of a Tools > OCR request, shown with the text once it is read.
    pending_ocr: Option<Capture>,
    /// A message to show in the toast on the next turn (no image to go with it).
    pending_text_notice: Option<String>,
    /// An area chosen for scrolling capture, started once the overlay is hidden.
    pending_scroll: Option<(Rect, Option<isize>)>,
    /// The Scrolling capture window is waiting on its window selection.
    scroll_selecting: bool,
    /// Close the Scrolling capture window once the running capture has stopped.
    scroll_close_after: bool,
    /// The hotkey row (by name) the Scrolling capture window was opened for: its capture settings
    /// when it has its own, and its after capture steps for Upload / Save.
    scroll_row: Option<String>,
    /// Where the last scrolling capture came from (area, program, window title).
    scroll_source: Option<(Rect, String, String)>,
    /// Covering windows to place again after a DPI change (id, whole desktop).
    recover: Vec<(WindowId, bool)>,
    /// Area of the last region screenshot, for "capture last region again".
    last_region: Option<Rect>,
    /// A transparent capture's area, captured live once the overlay is gone (for this row).
    pending_live: Option<(Rect, Option<usize>, Instant)>,
    /// "Select region..." was pressed in Task settings.
    pending_pick_region: bool,
    /// The capture whose actions are still running; its file steps wait for them.
    actions_pending: std::collections::HashSet<u64>,
    /// Each area of the last region capture (several in multi-region mode).
    last_regions: Vec<Rect>,
    /// Where a picked pre-configured region goes: a hotkey row, or the defaults (None).
    custom_region_for: Option<Option<usize>>,
    /// The next direct capture keeps only these areas (repeating a multi-region capture).
    direct_mask: Vec<Rect>,
    /// Screen area of the most recent capture, kept after its pixels are released.
    last_capture_rect: Option<Rect>,
    /// Where a pin being loaded from a file should appear.
    pin_rect_pending: Option<Rect>,
    /// Scrolling capture in progress.
    scrolling: Option<Scrolling>,
    /// When the next auto capture is due, while auto capture runs.
    auto_next: Option<Instant>,
    /// The running auto capture: its delay, whether it waits for uploads, when the
    /// current wait began (None before the first capture).
    auto_run: Option<(Duration, bool, Option<Instant>)>,
    /// Captures taken while the Auto capture window has been open.
    auto_count: u64,
    /// A region picked now goes to the Auto capture window.
    pick_for_auto: bool,
    /// Steps that replace the usual ones for the next capture (auto capture only saves).
    forced_tasks: Option<crate::settings::Tasks>,
    /// The workflow whose capture is in progress; its steps replace the default ones.
    active_workflow: Option<usize>,
    /// A delayed capture: which workflow (or plain action) and when.
    pending_delayed: Option<(Delayed, Instant)>,
    /// File > New from screenshot: the editor (and its window) waiting for the capture.
    capture_to_editor: Option<(u64, WindowId)>,
    updates: updates::Updates,
    /// Create the overlay windows on the next turn of the event loop.
    pending_warm: bool,
    /// Counts captures, so late replies are matched to the capture they belong to.
    capture_seq: u64,
    system_dark: bool,
    hotkeys: Option<GlobalHotKeyManager>,
    /// The keyboard hook for recording shortcuts could not be installed; the settings
    /// window's own key events are used instead.
    keyrec_failed: bool,
    /// When recording a shortcut began; recording gives up after a while with no key, since
    /// it keeps keys from every other program.
    keyrec_since: Option<Instant>,
    hotkey_actions: HashMap<u32, Action>,
    _tray: Option<TrayIcon>,
    /// The tray shows the white icon.
    tray_white: bool,
    settings: Settings,
    dark: bool,
}

#[path = "recording.rs"]
mod recording;
#[path = "apptools.rs"]
mod apptools;
#[path = "fxapp.rs"]
mod fxapp;
#[path = "boxwins.rs"]
mod boxwins;

/// The tallest scrolling capture: the largest texture side Direct3D 11 guarantees.
const MAX_STITCHED: u32 = 16_384;

/// A scrolling capture in progress (ScrollingCaptureManager.StartCapture).
struct Scrolling {
    area: Rect,
    /// The window being scrolled.
    hwnd: isize,
    opts: crate::scrollwin::ScrollOpts,
    /// Waiting the start delay (0), scrolled to the top (1), grabbing (2).
    step: u8,
    next_at: Instant,
    result: Option<lx_core::Bitmap>,
    prev: Option<lx_core::Bitmap>,
    combiner: lx_core::scrollstitch::Combiner,
    /// Stop at the next step (the hotkey again, or the window activated).
    stop: bool,
    /// The region frame (ScrollingCaptureRegionWindow) as four 1 px sides.
    frame: Vec<(WindowId, Rect)>,
    started: Instant,
    app: String,
    title: String,
}

/// A capture waiting out its delay.
#[derive(Clone, Debug)]
enum Delayed {
    Workflow(usize),
    Region,
    /// A capture command from a menu or a hotkey.
    Capture(Cmd),
    /// Capture this area of the live screen, for this hotkey row (after the transparent window).
    Live(Rect, Option<usize>),
    /// Pick the pre-configured region on screen (Task settings > Capture).
    PickCustomRegion,
}

/// Commands that capture the screen, so the main window must leave it first.
fn takes_screen(cmd: &Cmd, s: &Settings) -> bool {
    match cmd {
        Cmd::Workflow(i) => s.workflows.get(*i).is_some_and(row_takes_screen),
        Cmd::Capture(Action::Palette | Action::Workflow(_)) => false,
        _ => matches!(cmd, Cmd::Capture(_) | Cmd::CaptureMonitor(_) | Cmd::CaptureWindow(_) | Cmd::PinRegion | Cmd::OcrRegion | Cmd::QrScan | Cmd::ScreenColorPicker | Cmd::Ruler | Cmd::RegionTransparent | Cmd::CustomRegion),
    }
}

/// A hotkey row whose task captures or records the screen.
fn row_takes_screen(w: &crate::settings::Workflow) -> bool {
    w.job.capture_kind().is_some() || matches!(w.job.action(), Some(Action::Region | Action::Fullscreen | Action::ActiveWindow | Action::LastRegion | Action::Record | Action::RecordGif))
}

/// Text-recognition requests with this tag put the text on the clipboard.
const COPY_TEXT_TAG: u64 = u64::MAX;

/// Search serials at or above this belong to the palette, below it to the main window.
const PALETTE_SERIAL: u64 = 1 << 40;

/// The graphics devices and their renderers, created on a thread of their own at process
/// start (see `GfxInit::start`).
struct GfxReady {
    gfx: Gfx,
    painters: Vec<Painter>,
    /// When the work finished, for the start-up log.
    took: Duration,
}

// SAFETY: Direct3D 11 devices are free-threaded, and every device is created with
// multithread protection on its immediate context (`create_device`). The value is built
// on one thread and handed, whole and unused, to the event-loop thread.
unsafe impl Send for GfxReady {}

/// Creating the Direct3D device is most of LawyerX's start-up (about 57 ms of 76, almost
/// all of it the driver loading). It needs nothing else, so it runs on its own thread from
/// the first line of `main` while the event loop, settings, fonts, history and hotkeys are
/// prepared on the main thread.
pub struct GfxInit(Option<std::thread::JoinHandle<Result<GfxReady, String>>>);

impl GfxInit {
    pub fn start() -> Self {
        let handle = std::thread::Builder::new()
            .name("lx-gfx-init".into())
            .spawn(|| {
                let t = Instant::now();
                // Shader compilation needs no device: it runs beside the driver loading.
                let shaders = std::thread::spawn(crate::gfx::Shaders::compile);
                let gfx = Gfx::new().map_err(|e| format!("no usable graphics device: {e}"))?;
                let shaders = shaders.join().map_err(|_| "shader compiler panicked".to_string())?.map_err(|e| format!("shader compile failed: {e}"))?;
                let mut painters = Vec::new();
                for d in gfx.devices() {
                    painters.push(Painter::with_shaders(&d.device, &d.ctx, &shaders).map_err(|e| format!("renderer setup failed on {}: {e}", d.name))?);
                }
                Ok(GfxReady { gfx, painters, took: t.elapsed() })
            })
            .ok();
        Self(handle)
    }

    fn wait(&mut self) -> Result<GfxReady, String> {
        match self.0.take().map(|h| h.join()) {
            Some(Ok(r)) => r,
            Some(Err(_)) => Err("graphics start-up thread panicked".into()),
            None => Err("graphics start-up thread could not be started".into()),
        }
    }
}

fn hwnd_of(window: &Window) -> HWND {
    match window.window_handle().map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Win32(h)) => HWND(h.hwnd.get() as *mut _),
        _ => HWND::default(),
    }
}

/// Keyboard focus for one of our windows, without winit's synthetic Alt key press.
fn focus(window: &Window) {
    if !wins::bring_to_front(hwnd_of(window).0 as isize) {
        log::info!("Windows did not allow LawyerX to take the keyboard focus");
    }
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

impl App {
    pub fn new(proxy: EventLoopProxy<UserEvent>, process_start: Instant, gfx_init: GfxInit) -> Self {
        Self {
            proxy,
            gfx_init,
            process_start,
            ready: false,
            gfx: None,
            painters: Vec::new(),
            fonts: None,
            wins: HashMap::new(),
            overlay: None,
            overlay_serial: 0,
            editors: HashMap::new(),
            next_editor: 1,
            last_capture: None,
            last_capture_at: None,
            last_saved: None,
            toast: None,
            pending_toast: None,
            toast_config: None,
            toast_next: None,
            rec_setup: None,
            actions_bar: None,
            atb_drop: false,
            pending_jobs: Vec::new(),
            afters: HashMap::new(),
            boxes: Default::default(),
            after_seq: 0,
            pending_after: Vec::new(),
            after_override: None,
            tools: Default::default(),
            uploads_in_flight: Default::default(),
            record_row: None,
            setup_passed: false,
            pending_setup_action: None,
            window_capture: false,
            record_view: None,
            pending_edit: None,
            pending_edit_row: None,
            options_unsaved: false,
            services: None,
            main: None,
            dialogs: Dialogs::new(),
            fx: Default::default(),
            tray_cmds: Vec::new(),
            tray_icons: HashMap::new(),
            pending_cmds: Vec::new(),
            pending_tray_click: None,
            tray_double_at: None,
            pending_tray_menu: false,
            file_tasks: HashMap::new(),
            upload_tasks: None,
            url_steps: HashMap::new(),
            url_step_seq: 1 << 62,
            editor_bg_next: false,
            stopped_uploads: Default::default(),
            mouse_hl: None,
            watches: Vec::new(),
            watch_sig: String::new(),
            last_hotkey: None,
            transparent_window: None,
            tray_white: false,
            mh_manual: false,
            mh_recording: false,
            delete_after_upload: HashMap::new(),
            palette: CommandPalette::new(),
            hotkey_errors: HashMap::new(),
            keyrec_failed: false,
            keyrec_since: None,
            registered: Vec::new(),
            modifiers: Default::default(),
            pending_action: None,
            pending_command: None,
            pending_upload: false,
            focus_check: None,
            recording: None,
            finishing: Vec::new(),
            pending_recording: None,
            pins: HashMap::new(),
            next_pin: 1,
            pending_pin: None,
            pending_pin_at: None,
            pin_start_region: false,
            pin_row: None,
            pin_start_row: None,
            pin_start_at: None,
            scroll_select_at: None,
            pending_pin_start: Vec::new(),
            ruler: None,
            pending_ocr: None,
            pending_scroll: None,
            scroll_selecting: false,
            scroll_close_after: false,
            scroll_row: None,
            scroll_source: None,
            recover: Vec::new(),
            pending_text_notice: None,
            last_region: None,
            last_regions: Vec::new(),
            actions_pending: Default::default(),
            pending_live: None,
            pending_pick_region: false,
            custom_region_for: None,
            direct_mask: Vec::new(),
            last_capture_rect: None,
            pin_rect_pending: None,
            active_workflow: None,
            scrolling: None,
            auto_next: None,
            auto_run: None,
            auto_count: 0,
            pick_for_auto: false,
            forced_tasks: None,
            pending_delayed: None,
            capture_to_editor: None,
            updates: Default::default(),
            pending_warm: false,
            capture_seq: 0,
            system_dark: true,
            hotkeys: None,
            hotkey_actions: HashMap::new(),
            _tray: None,
            settings: Settings::load(),
            dark: true,
        }
    }

    fn init(&mut self, el: &ActiveEventLoop) {
        let t = Instant::now();
        os::clipboard::init();
        let proxy = self.proxy.clone();
        os::ipc::listen(Box::new(move |code, text| {
            let _ = proxy.send_event(match text {
                Some(t) if command::takes_path(code) => UserEvent::CommandPath(code, std::path::PathBuf::from(t)),
                _ => UserEvent::Command(code),
            });
        }));
        // Everything that does not need the device happens while it is still being made.
        self.fonts = Some(theme::Fonts::load());
        let t_fonts = t.elapsed();
        self.services = Some(Services::start(&crate::settings::home(), self.proxy.clone()));
        self.install_prompts();
        self.register_hotkeys();
        let t_other = t.elapsed();
        let ready = match self.gfx_init.wait() {
            Ok(r) => r,
            Err(e) => {
                log::error!("{e}");
                el.exit();
                return;
            }
        };
        let t_waited = t.elapsed();
        let gfx = ready.gfx;
        self.painters = ready.painters;
        self.dark = match self.settings.app().theme {
            ThemePref::Dark => true,
            ThemePref::Light => false,
            ThemePref::System => el.system_theme().map(|t| t == winit::window::Theme::Dark).unwrap_or(true),
        };
        self.system_dark = el.system_theme().map(|t| t == winit::window::Theme::Dark).unwrap_or(true);
        self.gfx = Some(gfx);
        // Overlay windows are made right after ready (see `warm_overlays`), so a hotkey never
        // waits for one in practice, and they do not hold up startup.
        self.create_tray();
        self.ready = true;
        crate::spacing::apply(self.settings.app_doc());
        crate::accent::apply(crate::accent::from_settings(self.settings.app_doc()));
        wins::set_browser_path(self.settings.app_doc().str("BrowserPath"));
        self.upload_limits();
        theme::set_full_scroll_bars(self.settings.app_doc().bool("ThemeOptions.AlwaysExpandScrollBars"));
        self.settings.load_counter();
        self.update_watches();
        // CleanupManager.CleanupAsync.
        let app_doc = self.settings.app_doc().clone();
        let _ = std::thread::Builder::new().name("lx-cleanup".into()).spawn(move || crate::settings::cleanup(&app_doc));
        self.start_updates();
        // MouseHighlighterManager.ActivateOnStartup.
        if self.mouse_hl_options().auto_activate {
            self.set_mouse_highlighter(Some(true), None);
        }
        self.pending_warm = true;
        // "Open at startup" (Program.cs:158-161).
        // On the first run, after the start screen (apptools first_run).
        if self.settings.welcomed && self.settings.app_doc().bool("ActionsToolbarRunAtStartup") {
            self.pending_cmds.push(Cmd::ToggleActionsToolbar);
        }
        let _ = self.proxy.send_event(UserEvent::Wake);
        // The icon pack before the first window is drawn.
        self.sync_icon_pack();
        if !self.settings.welcomed {
            // First run: ShareX's start screen, then the main window with its list of hotkeys.
            self.first_run(el);
        } else if !(STARTED_SILENT.load(std::sync::atomic::Ordering::Relaxed) || self.settings.app_doc().bool("SilentRun")) || !self.settings.app().show_tray {
            // Program.cs: the main window, unless started silently with a tray icon to come back to.
            self.open_main(el);
        }
        // A sign-in entry from before `-silent` gets it.
        if wins::autostart_enabled() {
            let _ = wins::set_autostart(true);
        }
        log::info!(
            "ready in {:.1} ms since process start (devices and renderer {:.1} on their own thread; meanwhile fonts {:.1}, history and hotkeys {:.1}; then waited {:.1} for the device, tray {:.1})",
            ms(self.process_start.elapsed()),
            ms(ready.took),
            ms(t_fonts),
            ms(t_other - t_fonts),
            ms(t_waited - t_other),
            ms(t.elapsed() - t_waited),
        );
        self.sync_icon_pack();
        self.show_last_crash();
    }

    /// Every hotkey: one per row of the hotkey list.
    fn all_actions(&self) -> Vec<Action> {
        (0..self.settings.workflows.len()).map(Action::Workflow).collect()
    }

    /// Lets go of every global shortcut (while one is being recorded), keeping the list of
    /// problems shown in settings.
    fn release_hotkeys(&mut self) {
        if let Some(manager) = self.hotkeys.as_ref() {
            for hk in self.registered.drain(..) {
                let _ = manager.unregister(hk);
            }
        }
        self.hotkey_actions.clear();
    }

    /// Keeps the keyboard hook in step with Hotkey settings: on while a shortcut is being
    /// recorded, with LawyerX's own shortcuts released (so pressing one records it rather
    /// than running it), off again afterwards. Turns what was pressed into the shortcut.
    fn sync_hotkey_recording(&mut self) {
        let want = self.dialogs.recording.is_some();
        if !want {
            // A hook that could not be installed once may work next time.
            self.keyrec_failed = false;
        }
        let on = os::keyrec::active();
        if want && !on && !self.keyrec_failed {
            let proxy = self.proxy.clone();
            if os::keyrec::start(move || {
                let _ = proxy.send_event(UserEvent::Wake);
            }) {
                self.release_hotkeys();
                self.dialogs.recording_held.clear();
                self.keyrec_since = Some(Instant::now());
            } else {
                // Falls back to the keys the settings window itself receives.
                self.keyrec_failed = true;
            }
        } else if !want && on {
            os::keyrec::stop();
            self.keyrec_since = None;
            self.dialogs.recording_held.clear();
            self.register_hotkeys();
            self.redraw_dialogs();
            return;
        }
        if !os::keyrec::active() {
            return;
        }
        if self.keyrec_since.is_some_and(|t| t.elapsed() > Duration::from_secs(20)) {
            self.dialogs.recording = None;
            self.dialogs.recording_note = Some("Stopped waiting for keys. Click the hotkey to try again.".into());
            os::keyrec::stop();
            self.keyrec_since = None;
            self.register_hotkeys();
            self.redraw_dialogs();
            return;
        }
        let m = os::keyrec::held();
        let mut held: Vec<&str> = Vec::new();
        for (on, name) in [(m.ctrl, "Ctrl"), (m.shift, "Shift"), (m.alt, "Alt"), (m.win, "Win")] {
            if on {
                held.push(name);
            }
        }
        let held = held.join(" + ");
        if held != self.dialogs.recording_held {
            self.dialogs.recording_held = held;
            self.redraw_dialogs();
        }
        if let Some((vk, m)) = os::keyrec::take() {
            self.recorded_key(vk, m);
        }
    }

    /// A key was pressed while recording a shortcut.
    fn recorded_key(&mut self, vk: u32, m: os::keyrec::Mods) {
        const ESCAPE: u32 = 0x1B;
        const BACKSPACE: u32 = 0x08;
        const DELETE: u32 = 0x2E;
        let Some(action) = self.dialogs.recording else { return };
        let set = if !m.any() && vk == ESCAPE {
            None
        } else if !m.any() && (vk == BACKSPACE || vk == DELETE) {
            Some(String::new())
        } else {
            let Some(text) = crate::hotkeys::combo(vk, m.ctrl, m.shift, m.alt, m.win) else {
                self.dialogs.recording_note = Some("That key cannot be used for a hotkey. Try another.".into());
                self.redraw_dialogs();
                return;
            };
            if let Some(why) = crate::hotkeys::blocks_typing(&text) {
                self.dialogs.recording_note = Some(why);
                self.redraw_dialogs();
                return;
            }
            let id = HotKey::from_str(&text).ok().map(|h| h.id());
            let clash = self.all_actions().into_iter().find(|a| *a != action && HotKey::from_str(a.hotkey(&self.settings)).ok().map(|h| h.id()) == id);
            if let Some(other) = clash {
                self.dialogs.recording_note = Some(format!("\"{}\" already uses {}. Press other keys, or change that one first.", other.label(&self.settings), crate::widgets::pretty_keys(&text).join(" + ")));
                self.redraw_dialogs();
                return;
            }
            Some(text)
        };
        if let Some(text) = set {
            if let Some(h) = action.hotkey_mut(&mut self.settings) {
                *h = text;
            }
            if let Err(e) = self.settings.save() {
                log::error!("could not save settings: {e}");
            }
        }
        self.dialogs.recording = None;
        self.dialogs.recording_note = None;
        os::keyrec::stop();
        self.keyrec_since = None;
        self.dialogs.recording_held.clear();
        self.register_hotkeys();
        self.redraw_dialogs();
    }

    /// Gives `action` the first suitable shortcut that no program (LawyerX included) has.
    fn find_free_hotkey(&mut self, action: Action) {
        let Some(manager) = self.hotkeys.as_ref() else { return };
        let others: HashSet<u32> = self.all_actions().into_iter().filter(|a| *a != action).filter_map(|a| HotKey::from_str(a.hotkey(&self.settings)).ok()).map(|h| h.id()).collect();
        let mut found = None;
        for text in crate::hotkeys::candidates(action.preferred_keys(&self.settings)) {
            let Ok(hk) = HotKey::from_str(&text) else { continue };
            if others.contains(&hk.id()) || self.registered.iter().any(|r| r.id() == hk.id()) {
                continue;
            }
            // Registering is the only way to ask Windows whether a shortcut is free.
            if manager.register(hk).is_ok() {
                let _ = manager.unregister(hk);
                found = Some(text);
                break;
            }
        }
        match found {
            Some(text) => {
                self.dialogs.recording_note = Some(format!("\"{}\" now uses {}, which nothing else had.", action.label(&self.settings), crate::widgets::pretty_keys(&text).join(" + ")));
                if let Some(h) = action.hotkey_mut(&mut self.settings) {
                    *h = text;
                }
                if let Err(e) = self.settings.save() {
                    log::error!("could not save settings: {e}");
                }
                self.register_hotkeys();
            }
            None => self.dialogs.recording_note = Some("No free shortcut found; record one yourself.".into()),
        }
        self.redraw_dialogs();
    }

    /// Registers the global shortcuts from settings. Safe to call again after a change:
    /// the previous set is released first.
    fn register_hotkeys(&mut self) {
        if self.hotkeys.is_none() {
            match GlobalHotKeyManager::new() {
                Ok(m) => {
                    let proxy = self.proxy.clone();
                    GlobalHotKeyEvent::set_event_handler(Some(move |e: GlobalHotKeyEvent| {
                        if e.state() == HotKeyState::Pressed {
                            let _ = proxy.send_event(UserEvent::Hotkey(e.id()));
                        }
                    }));
                    self.hotkeys = Some(m);
                }
                Err(e) => {
                    log::error!("global hotkeys unavailable: {e}");
                    return;
                }
            }
        }
        let Some(manager) = self.hotkeys.as_ref() else { return };
        for hk in self.registered.drain(..) {
            let _ = manager.unregister(hk);
        }
        self.hotkey_actions.clear();
        self.hotkey_errors.clear();
        // "Disable hotkeys" releases every hotkey but the ones that switch them back on (as
        // ShareX's HotkeyManager.ToggleHotkeys).
        let enabled = self.settings.app().hotkeys_enabled;
        let bindings: Vec<(Action, String)> = self
            .all_actions()
            .into_iter()
            .filter(|a| enabled || matches!(a, Action::Workflow(i) if self.settings.workflows.get(*i).is_some_and(|w| w.job == crate::jobs::Job::DisableHotkeys)))
            .map(|a| (a, a.hotkey(&self.settings).to_string()))
            .collect();
        // Which shortcut went to which action, to name the clash when two share one.
        let mut taken: HashMap<u32, Action> = HashMap::new();
        let sharex = wins::process_running("ShareX.exe");
        self.dialogs.sharex_running = sharex;
        for (action, text) in bindings {
            if text.trim().is_empty() {
                continue;
            }
            // A ShareX task LawyerX cannot run yet keeps its keys, unregistered, so the keys
            // still work in other programs.
            if let Action::Workflow(i) = action {
                if self.settings.workflows.get(i).is_some_and(|w| !w.job.supported()) {
                    self.hotkey_errors.insert(action, "Not registered: this task is not in LawyerX yet.".to_string());
                    continue;
                }
            }
            // A plain letter (or Shift+letter) registered globally would stop that key typing
            // anywhere, so it is never registered, even if settings ask for it.
            if crate::hotkeys::blocks_typing(&text).is_some() {
                log::warn!("hotkey {text:?} for {action:?} not registered: it would block typing");
                self.hotkey_errors.insert(action, "Not used: on its own this key would stop working for typing. Hold Ctrl, Alt or Win with it.".to_string());
                continue;
            }
            match HotKey::from_str(&text) {
                Ok(hk) => {
                    if let Some(other) = taken.get(&hk.id()) {
                        self.hotkey_errors.insert(action, format!("Same keys as \"{}\". Give one of them other keys.", other.label(&self.settings)));
                        continue;
                    }
                    taken.insert(hk.id(), action);
                    match manager.register(hk) {
                        Ok(()) => {
                            self.hotkey_actions.insert(hk.id(), action);
                            self.registered.push(hk);
                        }
                        Err(e) => {
                            // Another program already owns the combination.
                            log::warn!("hotkey {text} for {action:?} could not be registered: {e}");
                            let why = if sharex {
                                "Another program has these keys. ShareX is running and is the likely one: right-click its tray icon > Disable hotkeys, or exit it."
                            } else {
                                "Another program already uses these keys. Choose others, or right-click > Find free keys."
                            };
                            self.hotkey_errors.insert(action, why.to_string());
                        }
                    }
                }
                Err(e) => {
                    log::warn!("hotkey {text:?} for {action:?} is not valid: {e}");
                    self.hotkey_errors.insert(action, "Not a valid shortcut".to_string());
                }
            }
        }
        if let Some(main) = self.main.as_mut() {
            main.hotkey_errors = self.hotkey_errors.clone();
        }
        self.dialogs.hotkey_errors = self.hotkey_errors.clone();
        self.refresh_tray();
    }
    /// The tray icon: the mark, or in white (Application settings > UseWhiteShareXIcon).
    fn tray_rgba(&self, size: u32) -> Vec<u8> {
        if self.settings.app_doc().bool("UseWhiteShareXIcon") {
            crate::logo::rgba_white(size)
        } else {
            crate::logo::rgba(size)
        }
    }

    fn create_tray(&mut self) {
        // Benchmarks and headless tests leave the notification area alone.
        if std::env::var_os("LAWYERX_TEST_NOTRAY").is_some() || !self.settings.app().show_tray || self._tray.is_some() {
            return;
        }
        let proxy = self.proxy.clone();
        MenuEvent::set_event_handler(Some(Arc::new(move |e: MenuEvent| {
            let _ = proxy.send_event(UserEvent::Menu(e.id.0));
        })));
        let size = 32;
        let icon = tray_icon::Icon::from_rgba(self.tray_rgba(size), size, size).ok();
        let proxy = self.proxy.clone();
        tray_icon::TrayIconEvent::set_event_handler(Some(move |e: tray_icon::TrayIconEvent| {
            use tray_icon::{MouseButton, MouseButtonState, TrayIconEvent};
            let event = match e {
                TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } => UserEvent::TrayClick(false),
                TrayIconEvent::DoubleClick { button: MouseButton::Left, .. } => UserEvent::TrayClick(true),
                TrayIconEvent::Click { button: MouseButton::Middle, button_state: MouseButtonState::Up, .. } => UserEvent::TrayMiddleClick,
                TrayIconEvent::Enter { .. } => UserEvent::TrayHover,
                _ => return,
            };
            let _ = proxy.send_event(event);
        }));
        let mut builder = TrayIconBuilder::new().with_tooltip("LawyerX").with_menu_on_left_click(false);
        if let Some(icon) = icon {
            builder = builder.with_icon(icon);
        }
        match builder.build() {
            Ok(t) => {
                self._tray = Some(t);
                self.tray_white = self.settings.app_doc().bool("UseWhiteShareXIcon");
            }
            Err(e) => log::warn!("tray icon unavailable: {e}"),
        }
        // The menu (40 icons and the window list) is built just after ready.
        self.pending_tray_menu = true;
    }

    /// Rebuilds the tray menu (ShareX's, with its icons) from the current settings and windows.
    fn refresh_tray(&mut self) {
        if self._tray.is_none() {
            return;
        }
        let monitors = self.gfx.as_ref().map(|g| g.monitors()).unwrap_or_default();
        let windows = wins::list_windows();
        let mut b = Builder::default();
        let entries = b.tray(&self.settings, &monitors, &windows, self.settings.app().hotkeys_enabled);
        let menu = Menu::new();
        for item in self.tray_items(&entries) {
            let _ = menu.append(item.as_ref());
        }
        self.tray_cmds = b.cmds;
        if let Some(t) = &self._tray {
            t.set_menu(Some(Box::new(menu)));
        }
    }

    fn tray_items(&mut self, entries: &[MenuEntry]) -> Vec<Box<dyn tray_icon::menu::IsMenuItem>> {
        let mut v: Vec<Box<dyn tray_icon::menu::IsMenuItem>> = Vec::new();
        for e in entries {
            match e {
                MenuEntry::Sep => v.push(Box::new(PredefinedMenuItem::separator())),
                MenuEntry::Item { icon, label, shortcut, checked, enabled, action } => {
                    // Windows menus draw text after a tab in the shortcut column; '&' marks a mnemonic.
                    let label = label.replace('&', "&&");
                    let text = if shortcut.is_empty() { label } else { format!("{label}\t{shortcut}") };
                    let id = format!("cmd:{action}");
                    match (checked, icon) {
                        (Some(on), _) => v.push(Box::new(CheckMenuItem::with_id(id, text, *enabled, *on, None))),
                        (None, Some(name)) => {
                            let icon = self.tray_icon_image(name);
                            v.push(Box::new(IconMenuItem::with_id(id, text, *enabled, icon, None)));
                        }
                        (None, None) => v.push(Box::new(MenuItem::with_id(id, text, *enabled, None))),
                    }
                }
                MenuEntry::Sub { icon, label, entries } => {
                    let sub = Submenu::new(label.replace('&', "&&"), true);
                    if let Some(name) = icon {
                        sub.set_icon(self.tray_icon_image(name));
                    }
                    for child in self.tray_items(entries) {
                        let _ = sub.append(child.as_ref());
                    }
                    v.push(Box::new(sub));
                }
            }
        }
        v
    }

    /// A ShareX icon at the size Windows draws menu icons on the primary monitor.
    fn tray_icon_image(&mut self, name: &'static str) -> Option<tray_icon::menu::Icon> {
        if let Some(i) = self.tray_icons.get(name) {
            return Some(i.clone());
        }
        let scale = self.gfx.as_ref().and_then(|g| g.monitors().into_iter().find(|m| m.primary).map(|m| m.scale)).unwrap_or(1.0);
        let px = (16.0 * scale).round().max(16.0) as u32;
        let image = crate::icons::rasterize(name, px)?;
        let rgba: Vec<u8> = image.pixels().iter().flat_map(|c| c.to_srgba_unmultiplied()).collect();
        let icon = tray_icon::menu::Icon::from_rgba(rgba, px, px).ok()?;
        self.tray_icons.insert(name, icon.clone());
        Some(icon)
    }

    fn tray_click(&mut self, el: &ActiveEventLoop, double: bool) {
        // While recording, the tray icon is the quickest way to stop.
        if self.recording_active() {
            self.pending_tray_click = None;
            if !double {
                // As the recording window's tray icon: Start/Stop.
                self.recbar_action(crate::recbar::Action::StartStop);
            }
            return;
        }
        let dbl = Duration::from_millis(unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime() }.clamp(100, 900) as u64);
        let app = self.settings.app();
        let (single, double_job) = (app.tray_click, app.tray_double_click);
        // As ShareX (TrayIconService): with no double-click task, a click runs at once.
        if double_job == crate::jobs::Job::None {
            if !double {
                self.run_job(el, single);
            }
            return;
        }
        // Otherwise a click waits out the double-click time, and a double click runs only
        // its own task.
        if double {
            self.pending_tray_click = None;
            self.tray_double_at = Some(Instant::now());
            self.run_job(el, double_job);
            return;
        }
        if self.tray_double_at.take().is_some_and(|at| at.elapsed() < dbl) {
            // The button-up that ends a double click.
            return;
        }
        self.pending_tray_click = Some(Instant::now() + dbl);
    }

    /// Runs a ShareX task (HotkeyType) as a tray action does: with the default task settings.
    fn run_job(&mut self, el: &ActiveEventLoop, job: crate::jobs::Job) {
        use crate::jobs::Run;
        match job.run(false) {
            Some(Run::Action(a)) => self.run_action(el, a),
            Some(Run::Cmd(c)) => self.run_cmd(el, c),
            Some(Run::Capture(kind)) => {
                let cmd = match kind {
                    CaptureKind::Ocr => Cmd::OcrRegion,
                    CaptureKind::QrScan => Cmd::QrScan,
                    CaptureKind::ColorPicker => Cmd::ScreenColorPicker,
                    CaptureKind::Ruler => Cmd::Ruler,
                    CaptureKind::PinRegion => Cmd::PinRegion,
                    CaptureKind::UploadClipboard => Cmd::UploadClipboard,
                    CaptureKind::ScrollingCapture => Cmd::ScrollingCapture,
                    CaptureKind::ActiveMonitor => {
                        let cursor = wins::cursor_pos();
                        let i = self.gfx.as_ref().and_then(|g| g.monitors().iter().position(|m| m.rect.contains(cursor))).unwrap_or(0);
                        Cmd::CaptureMonitor(i)
                    }
                    CaptureKind::Region => Cmd::Capture(Action::Region),
                    CaptureKind::Window => Cmd::Capture(Action::ActiveWindow),
                    CaptureKind::Fullscreen => Cmd::Capture(Action::Fullscreen),
                    CaptureKind::LastRegion => Cmd::Capture(Action::LastRegion),
                    CaptureKind::RegionTransparent => Cmd::RegionTransparent,
                    CaptureKind::CustomRegion => Cmd::CustomRegion,
                    CaptureKind::CustomWindow => Cmd::CustomWindow,
                };
                self.run_cmd(el, cmd);
            }
            None => log::info!("tray task {job:?} is not in LawyerX yet"),
        }
    }
    /// Creates the hidden overlay window for every monitor, with fonts and shaders warm.
    fn warm_overlays(&mut self, el: &ActiveEventLoop) {
        let t = Instant::now();
        let Some(gfx) = self.gfx.as_ref() else { return };
        let monitors = gfx.monitors();
        let devices: Vec<usize> = monitors.iter().map(|m| gfx.device_index_for_monitor(&m.id)).collect();
        for (m, d) in monitors.iter().zip(devices) {
            self.ensure_overlay_window(el, m, d);
        }
        log::info!("overlay windows ready {:.1} ms after the app ({} monitors)", ms(t.elapsed()), monitors.len());
    }

    /// Makes sure every graphics device has a painter. Devices can appear after startup.
    fn sync_painters(&mut self) {
        let Some(gfx) = self.gfx.as_ref() else { return };
        for d in gfx.devices().iter().skip(self.painters.len()) {
            match Painter::new(&d.device, &d.ctx) {
                Ok(p) => self.painters.push(p),
                Err(e) => {
                    log::error!("renderer setup failed on {}: {e}", d.name);
                    return;
                }
            }
        }
    }

    /// A window's interface context. `atlas` is the side of its glyph atlas (gfx::ATLAS_UI).
    fn new_egui(&self, window: &Window, id: WindowId, atlas: usize) -> (egui::Context, egui_winit::State) {
        let ctx = egui::Context::default();
        if let Some(f) = &self.fonts {
            theme::install(&ctx, f, self.dark);
        }
        let proxy = self.proxy.clone();
        ctx.set_request_repaint_callback(move |info| {
            let _ = proxy.send_event(UserEvent::Repaint(id, info.delay));
        });
        let state = egui_winit::State::new(ctx.clone(), egui::ViewportId::ROOT, window, Some(window.scale_factor() as f32), None, Some(atlas));
        (ctx, state)
    }

    fn overlay_window_for(&self, monitor_id: &str) -> Option<WindowId> {
        self.wins.iter().find(|(_, w)| w.kind == WinKind::Overlay(monitor_id.to_string())).map(|(id, _)| *id)
    }

    /// Returns the overlay window for a monitor, creating or re-fitting it as needed.
    fn ensure_overlay_window(&mut self, el: &ActiveEventLoop, m: &MonitorInfo, device: usize) -> Option<WindowId> {
        if device >= self.painters.len() {
            log::error!("no renderer for the device driving {}", m.id);
            return None;
        }
        let size = PhysicalSize::new(m.rect.w as u32, m.rect.h as u32);
        let pos = PhysicalPosition::new(m.rect.x, m.rect.y);
        if let Some(id) = self.overlay_window_for(&m.id) {
            let win = self.wins.get_mut(&id)?;
            if win.device == device {
                if win.window.outer_position().ok() != Some(pos) {
                    win.window.set_outer_position(pos);
                }
                if win.window.inner_size() != size {
                    let _ = win.window.request_inner_size(size);
                }
                let _ = self.painters[device].resize(&mut win.surface, size.width, size.height);
                win.monitor = Some(m.clone());
                return Some(id);
            }
            // The monitor moved to another GPU: rebuild on the right device.
            self.wins.remove(&id);
        }
        let attrs = Window::default_attributes()
            .with_title("LawyerX capture")
            .with_decorations(false)
            .with_resizable(false)
            .with_visible(false)
            .with_active(false)
            .with_position(pos)
            .with_inner_size(size)
            .with_window_level(WindowLevel::AlwaysOnTop)
            .with_skip_taskbar(true)
            .with_no_redirection_bitmap(true)
            .with_undecorated_shadow(false)
            .with_corner_preference(CornerPreference::DoNotRound);
        let window = match el.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(e) => {
                log::error!("could not create overlay window: {e}");
                return None;
            }
        };
        let hwnd = hwnd_of(&window);
        os::wins::prepare_overlay_window(hwnd.0 as isize);
        let surface = match self.painters[device].create_surface(hwnd, size.width, size.height) {
            Ok(s) => s,
            Err(e) => {
                log::error!("could not create overlay surface: {e}");
                return None;
            }
        };
        let id = window.id();
        let (egui, mut input) = self.new_egui(&window, id, crate::gfx::ATLAS_OVERLAY);
        // Draw one opening frame now (without presenting it) so fonts, glyphs, icons, shaders
        // and GPU buffers are all warm before the first hotkey. It uses the window's own input:
        // glyphs are made per scale, and a default input (scale 1) left a 125% monitor's first
        // real frame to make them all again (`overlay_first_frame`: 1.94 -> 0.26 ms).
        let mut surface = surface;
        let raw = input.take_egui_input(&window);
        let mut warm = egui.run_ui(raw, |ui| crate::overlay::warm_up(ui, m));
        let prims = egui.tessellate(warm.shapes, warm.pixels_per_point);
        if let Err(e) = self.painters[device].paint(&mut surface, [0.0, 0.0, 0.0, 1.0], warm.pixels_per_point, &prims, &mut warm.textures_delta) {
            log::warn!("overlay warm-up draw failed: {e}");
        }
        self.wins.insert(
            id,
            Win {
                window,
                kind: WinKind::Overlay(m.id.clone()),
                egui,
                input,
                surface,
                device,
                repaint_at: None,
                last_present: Instant::now(),
                frame_tex: None,
                monitor: Some(m.clone()),
            },
        );
        Some(id)
    }

    // ---- capture actions ----

    pub fn run_action(&mut self, el: &ActiveEventLoop, action: Action) {
        if !self.ready || self.overlay.is_some() {
            return;
        }
        // ShareX's "Screenshot delay" applies to every screenshot, hotkeys included.
        let screenshot = matches!(action, Action::Region | Action::Fullscreen | Action::ActiveWindow | Action::LastRegion);
        if screenshot || matches!(action, Action::Record | Action::RecordGif) {
            self.auto_hide_toast();
        }
        let delay = self.settings.task().delay_s;
        // ScreenshotDelayJustOnce: this capture waits, the next ones do not.
        if screenshot && delay > 0.0 && self.settings.app_doc().bool("ScreenshotDelayJustOnce") {
            self.settings.task_mut().set("CaptureSettings.ScreenshotDelay", 0.0);
            self.settings_changed();
        }
        if screenshot && delay > 0.0 {
            self.pending_delayed = Some((Delayed::Capture(Cmd::Capture(action)), Instant::now() + Duration::from_secs_f32(delay)));
            return;
        }
        self.run_action_now(el, action);
    }

    fn run_action_now(&mut self, el: &ActiveEventLoop, action: Action) {
        if !self.ready || self.overlay.is_some() {
            return;
        }
        match action {
            Action::Region => self.begin_region(el, Purpose::Screenshot),
            Action::Record => self.toggle_recording(el, false),
            Action::RecordGif => self.toggle_recording(el, true),
            Action::Workflow(i) => self.start_workflow(el, i),
            Action::LastRegion => match self.last_region {
                Some(r) => {
                    self.direct_mask = self.last_regions.clone();
                    self.fx.region_next = true;
                    self.capture_direct(Some(r))
                }
                // Nothing to repeat yet: ask for an area instead.
                None => self.begin_region(el, Purpose::Screenshot),
            },
            Action::Fullscreen => self.capture_direct(None),
            Action::ActiveWindow => {
                let rect = wins::foreground_window().map(|w| self.window_capture_rect(w.id, w.rect));
                self.window_capture = true;
                self.capture_direct(rect);
            }
            Action::Palette => self.open_palette(el),
        }
    }

    /// What a window capture takes (Screenshot.CaptureWindow): its client area, or the window
    /// (with room for its shadow) captured over a backdrop for its transparency.
    fn window_capture_rect(&mut self, hwnd: u64, frame: Rect) -> Rect {
        let v = self.capture_view();
        if v.client_area {
            return wins::client_rect(hwnd as isize).unwrap_or(frame);
        }
        if v.transparent {
            self.transparent_window = Some(hwnd as isize);
            if v.shadow && !wins::is_maximized(hwnd as isize) {
                let o = v.shadow_offset;
                return Rect::new(frame.x - o, frame.y - o, frame.w + 2 * o, frame.h + 2 * o);
            }
        }
        frame
    }

    /// Screenshot_Transparent: the area over white, black and white again behind the window;
    /// the see-through window if both whites agree, else the plain capture.
    fn grab_transparent(&mut self, area: Rect, hwnd: isize) -> (Option<Result<lx_core::Bitmap, windows::core::Error>>, bool) {
        let Some(backdrop) = os::backdrop::Backdrop::new(area, hwnd) else {
            log::warn!("transparent capture: no backdrop; capturing as it is");
            return (self.grab(area), false);
        };
        let white = self.grab(area);
        backdrop.set_color([0, 0, 0]);
        let black = self.grab(area);
        backdrop.set_color([255, 255, 255]);
        let white2 = self.grab(area);
        drop(backdrop);
        match (white, black, white2) {
            (Some(Ok(w)), Some(Ok(b)), Some(Ok(w2))) if w.bgra() == w2.bgra() && w.width() == b.width() && w.height() == b.height() => {
                let px = os::backdrop::transparent_from(w.bgra(), b.bgra());
                match lx_core::Bitmap::from_bgra(w.width(), w.height(), px) {
                    Some(t) => (Some(Ok(t)), true),
                    None => (Some(Ok(w2)), false),
                }
            }
            (_, _, w2) => {
                log::info!("Transparent capture failed. Reason: Images not equal.");
                (w2, false)
            }
        }
    }

    /// Captures without an overlay: the given rectangle, or every screen.
    fn capture_direct(&mut self, rect: Option<Rect>) {
        let t = Instant::now();
        // Only this capture is a window capture, whether or not it succeeds.
        let window = std::mem::take(&mut self.window_capture);
        let fx_region = std::mem::take(&mut self.fx.region_next);
        let mask = std::mem::take(&mut self.direct_mask);
        let foreground = wins::foreground_window();
        let cursor = if self.capture_view().show_cursor && self.forced_tasks.is_none() { wins::cursor_shot() } else { None };
        os::capture::set_hdr_correction(self.capture_view().hdr_correction);
        let Some(gfx) = self.gfx.as_mut() else { return };
        if os::ipc::take_display_changed() {
            gfx.invalidate_outputs();
        }
        let desktop = gfx.virtual_desktop();
        let area = match rect {
            None => desktop,
            Some(r) => match r.intersect(&desktop) {
                Some(a) => a,
                None => {
                    // A minimized window, or a region on a monitor that is gone.
                    log::warn!("nothing to capture: {r:?} is not on any monitor");
                    self.active_workflow = None;
                    return;
                }
            },
        };
        // CaptureBase: the desktop icons out of the way (unless something fills the screen),
        // and Screenshot.CaptureWindow: the taskbar too when it covers the window.
        let view = self.capture_view();
        let icons_hidden = view.hide_desktop_icons && !wins::foreground_is_fullscreen() && wins::desktop_icons_visible();
        if icons_hidden {
            wins::set_desktop_icons(false);
        }
        let taskbar_hidden = window && view.hide_taskbar && wins::hide_taskbar_if_over(area);
        if icons_hidden {
            std::thread::sleep(Duration::from_millis(250));
        } else if taskbar_hidden {
            // A frame for the compositor to draw without it.
            std::thread::sleep(Duration::from_millis(60));
        }
        let (composed, see_through) = match std::mem::take(&mut self.transparent_window) {
            Some(hwnd) => self.grab_transparent(area, hwnd),
            None => (self.grab(area), false),
        };
        if taskbar_hidden {
            wins::show_taskbar();
        }
        if icons_hidden {
            wins::set_desktop_icons(true);
        }
        let Some(composed) = composed else {
            self.active_workflow = None;
            return;
        };
        match composed {
            Ok(mut bitmap) => {
                if let Some(c) = &cursor {
                    wins::draw_cursor(&mut bitmap, area.x, area.y, c);
                }
                // AutoCropImage to what is not see-through; without the shadow, its corners go.
                let mut area = area;
                if see_through {
                    if let Some((x, y, w, h)) = opaque_bounds(&bitmap) {
                        bitmap = bitmap.crop(Rect::new(x as i32, y as i32, w as i32, h as i32));
                        area = Rect::new(area.x + x as i32, area.y + y as i32, w as i32, h as i32);
                    }
                    if !view.shadow {
                        let (w, h) = (bitmap.width() as usize, bitmap.height() as usize);
                        os::backdrop::trim_shadow(bitmap.bgra_mut(), w, h);
                    }
                }
                if mask.len() > 1 {
                    crate::overlay::mask_outside(&mut bitmap, area, &mask);
                }
                let capture = Capture {
                    bitmap: Arc::new(bitmap),
                    rect: area,
                    app: foreground.as_ref().map(|w| w.app.clone()).unwrap_or_default(),
                    title: foreground.as_ref().map(|w| w.title.clone()).unwrap_or_default(),
                };
                self.window_capture = window;
                self.fx.region_next = fx_region;
                self.deliver(capture, t);
            }
            Err(e) => log::error!("capture failed: {e}"),
        }
    }

    /// Reads an area of the screen (already clipped to the desktop) as a bitmap, without
    /// any window. `None` if no monitor could be read.
    fn grab(&mut self, area: Rect) -> Option<Result<lx_core::Bitmap, windows::core::Error>> {
        os::capture::set_hdr_correction(self.capture_view().hdr_correction);
        let gfx = self.gfx.as_mut()?;
        let frames = os::capture_area(gfx, Some(area));
        if frames.is_empty() {
            log::error!("capture failed: no monitor could be read");
            return None;
        }
        let refs: Vec<&Frame> = frames.iter().collect();
        let composed = os::compose(gfx, &refs, area);
        drop(refs);
        drop(frames);
        // The frame textures are gone; hand their memory back now, not at the next overlay.
        gfx.release_unused();
        Some(composed)
    }

    // ---- auto capture ----

    /// One auto capture (ACW.cs:148-188): the region in ApplicationConfig, with the task's
    /// after capture steps but no editor and no toast.
    fn auto_capture_tick(&mut self) {
        let Some((delay, wait, _)) = self.auto_run else {
            self.auto_next = None;
            return;
        };
        // "Wait until tasks complete": an upload still running puts the capture off a second.
        if wait && !self.uploads_in_flight.borrow().is_empty() {
            let now = Instant::now();
            self.auto_next = Some(now + Duration::from_secs(1));
            // Shows 0.0 s at 100 % while it waits.
            self.auto_run = Some((delay, wait, now.checked_sub(delay)));
            self.redraw_dialogs();
            return;
        }
        let now = Instant::now();
        self.auto_next = Some(now + delay);
        self.auto_run = Some((delay, wait, Some(now)));
        self.auto_count += 1;
        self.redraw_dialogs();
        if self.overlay.is_some() || self.scrolling.is_some() || self.recording_active() {
            return;
        }
        let area = crate::tasksettings::parse_rect(self.settings.app_doc().str("AutoCaptureRegion"));
        if area.w <= 0 || area.h <= 0 {
            return;
        }
        let view = self.settings.task().clone();
        let mut tasks = crate::settings::Tasks::of(&view, self.settings.upload_target(&view));
        tasks.open_editor = false;
        tasks.show_card = false;
        self.forced_tasks = Some(tasks);
        self.capture_direct(Some(area));
        self.forced_tasks = None;
    }

    /// Start (ACW.cs:115-132): the first capture a second later, then every repeat time.
    fn start_auto_capture(&mut self) {
        let d = self.settings.app_doc();
        let delay = Duration::from_millis((d.num("AutoCaptureRepeatTime").clamp(1.0, 86400.0) * 1000.0) as u64);
        let wait = d.bool("AutoCaptureWaitUpload");
        let to_tray = d.bool("AutoCaptureMinimizeToTray");
        self.auto_run = Some((delay, wait, None));
        self.auto_next = Some(Instant::now() + Duration::from_secs(1));
        self.settings.auto_capture_running = true;
        log::info!("auto capture started (every {:.1} s)", delay.as_secs_f64());
        if to_tray {
            if let Some(w) = self.dialog_window(Dialog::AutoCapture).and_then(|id| self.wins.get(&id)) {
                w.window.set_visible(false);
            }
        }
        self.refresh_tray();
        self.redraw_dialogs();
    }

    fn stop_auto_capture(&mut self) {
        if self.auto_run.take().is_some() {
            log::info!("auto capture stopped");
        }
        self.auto_next = None;
        self.settings.auto_capture_running = false;
        self.refresh_tray();
        self.redraw_dialogs();
    }

    // ---- scrolling capture ----

    /// The Scrolling capture window's options: its hotkey row's capture settings, else the defaults.
    fn scroll_opts(&self) -> crate::scrollwin::ScrollOpts {
        let path = crate::scrollwin::PATH;
        let v = match self.scroll_options_row() {
            Some(i) => self.settings.workflows[i].task.get(path).cloned(),
            None => self.settings.task_doc().get(path).cloned(),
        };
        crate::scrollwin::ScrollOpts::from_value(v.as_ref())
    }

    /// The row whose own capture settings hold the scrolling options, if it keeps its own.
    fn scroll_options_row(&self) -> Option<usize> {
        self.row_named(self.scroll_row.as_deref()).filter(|i| self.own_section(*i, "UseDefaultCaptureSettings"))
    }

    /// The ScrollingCapture hotkey (ScrollingCaptureWindowIntegration.StartStopAsync): opens the
    /// window, which starts selecting at once; with the window open, starts or stops.
    fn scroll_hotkey(&mut self, el: &ActiveEventLoop) {
        if self.dialog_window(Dialog::ScrollingCapture).is_some() {
            self.active_workflow = None;
            return self.scroll_start_stop();
        }
        let row = self.active_workflow.take();
        self.scroll_row = self.row_name(row);
        self.dialogs.scroll_opts = self.scroll_opts();
        self.open_dialog(el, Dialog::ScrollingCapture);
        self.scroll_select();
    }

    /// Capture... (SCW.cs StartStopAsync): stops a running capture, else selects a window.
    fn scroll_start_stop(&mut self) {
        if let Some(s) = self.scrolling.as_mut() {
            s.stop = true;
            self.dialogs.scrollwin.status = Some(crate::scrollwin::Status::Stopping);
            self.redraw_dialogs();
            return;
        }
        if !self.scroll_selecting && self.overlay.is_none() {
            self.scroll_select();
        }
    }

    /// SelectWindowAsync: the window minimises, and the region capture starts 250 ms later.
    fn scroll_select(&mut self) {
        self.scroll_selecting = true;
        self.dialogs.scrollwin.close_options();
        self.dialogs.scrollwin.busy = true;
        if let Some(w) = self.dialog_window(Dialog::ScrollingCapture).and_then(|id| self.wins.get(&id)) {
            w.window.set_minimized(true);
        }
        // Its own timer: a capture waiting out its delay is not replaced, nor replaces this.
        self.scroll_select_at = Some(Instant::now() + Duration::from_millis(250));
    }

    /// The Scrolling capture window comes back (RestoreAndActivate).
    fn scroll_restore(&mut self) {
        self.dialogs.scrollwin.busy = self.scrolling.is_some();
        if let Some(w) = self.dialog_window(Dialog::ScrollingCapture).and_then(|id| self.wins.get(&id)) {
            w.window.set_minimized(false);
            w.window.set_visible(true);
            if std::env::var_os("LAWYERX_TEST_NOFOCUS").is_none() {
                focus(&w.window);
            }
            w.window.request_redraw();
        }
    }

    /// Starts scrolling `hwnd` in `area` (SCM StartCapture): the region frame, the window
    /// activated, then the start delay.
    fn start_scrolling(&mut self, el: &ActiveEventLoop, area: Rect, hwnd: Option<isize>) {
        self.scroll_selecting = false;
        let Some(hwnd) = hwnd.or_else(|| wins::top_level_at(area.center())) else {
            self.dialogs.scrollwin.status = Some(crate::scrollwin::Status::Cancelled);
            return self.scroll_restore();
        };
        let opts = self.scroll_opts();
        let info = wins::window_info(hwnd as u64);
        self.dialogs.scrollwin.clear();
        self.dialogs.scrollwin.status = Some(crate::scrollwin::Status::Capturing);
        let mut frame = Vec::new();
        if opts.show_region {
            let found = self.gfx.as_ref().and_then(|g| {
                let m = g.monitors().iter().find(|m| m.rect.contains(area.center())).cloned()?;
                Some((g.device_index_for_monitor(&m.id), m))
            });
            if let Some((device, m)) = found {
                frame = self.create_record_frame(el, area, &m, device);
            }
        }
        wins::bring_to_front(hwnd);
        let now = Instant::now();
        self.scrolling = Some(Scrolling {
            area,
            hwnd,
            step: 0,
            next_at: now + Duration::from_millis(opts.start_delay.max(0) as u64),
            result: None,
            prev: None,
            combiner: lx_core::scrollstitch::Combiner::new(opts.auto_ignore_bottom),
            stop: false,
            frame,
            started: now,
            app: info.as_ref().map(|w| w.app.clone()).unwrap_or_default(),
            title: info.map(|w| w.title).unwrap_or_default(),
            opts,
        });
        // The frame was drawn before the capture existed: draw it again in Lime.
        if let Some(s) = self.scrolling.as_ref() {
            for (id, _) in &s.frame {
                if let Some(w) = self.wins.get(id) {
                    w.window.request_redraw();
                }
            }
        }
        self.dialogs.scrollwin.busy = true;
        self.redraw_dialogs();
        log::info!("scrolling capture of {area:?} started");
    }

    /// One turn of the capture loop (SCM:110-190); called when its time comes.
    fn scrolling_step(&mut self) {
        let Some(mut job) = self.scrolling.take() else { return };
        if job.stop {
            return self.finish_scrolling(job);
        }
        if job.step == 0 {
            job.step = 2;
            if job.opts.auto_scroll_top {
                // Home, and SB_TOP to the window, then the scroll delay.
                wins::key_press(0x24);
                wins::send_vscroll(job.hwnd, 6);
                job.next_at = Instant::now() + Duration::from_millis(job.opts.scroll_delay.max(0) as u64);
                self.scrolling = Some(job);
                return;
            }
        }
        let Some(Ok(last)) = self.grab(job.area) else {
            log::warn!("scrolling capture: the area could not be read");
            self.finish_scrolling(job);
            self.dialogs.scrollwin.status = Some(crate::scrollwin::Status::Error("The screen could not be read.".into()));
            return;
        };
        // The same picture twice: the bottom was reached.
        if job.prev.as_ref() == Some(&last) {
            return self.finish_scrolling(job);
        }
        let amount = job.opts.amount.max(1);
        match job.opts.method {
            0 => {
                wins::scroll_wheel(amount);
            }
            1 => (0..amount).for_each(|_| {
                wins::key_press(0x28);
            }),
            2 => {
                wins::key_press(0x22);
            }
            _ => (0..amount).for_each(|_| wins::send_vscroll(job.hwnd, 1)),
        }
        let t = Instant::now();
        match job.combiner.combine(job.result.as_ref(), &last) {
            Some(r) => job.result = Some(r),
            None => return self.finish_scrolling(job),
        }
        // Textures stop at 16,384 px a side; a taller image could not be shown or edited.
        if job.stop || job.result.as_ref().is_some_and(|r| r.height() >= MAX_STITCHED) {
            return self.finish_scrolling(job);
        }
        job.prev = Some(last);
        job.next_at = t + Duration::from_millis(job.opts.scroll_delay.max(0) as u64);
        self.scrolling = Some(job);
    }

    /// The capture ended (SCW.cs:150-184): status, the result shown, the window back, and
    /// Upload / Save when set to happen automatically.
    fn finish_scrolling(&mut self, job: Scrolling) {
        for (id, _) in &job.frame {
            self.close_window(*id);
        }
        let status = if job.result.is_some() { job.combiner.status } else { lx_core::scrollstitch::Status::Failed };
        self.dialogs.scrollwin.status = Some(crate::scrollwin::Status::Done(status));
        if let Some(mut r) = job.result {
            if r.height() > MAX_STITCHED {
                r = r.crop(Rect::new(0, 0, r.width() as i32, MAX_STITCHED as i32));
            }
            log::info!("scrolling capture: {}x{} in {:.1} s ({status:?})", r.width(), r.height(), job.started.elapsed().as_secs_f32());
            self.dialogs.scrollwin.set_result(Arc::new(r));
            self.scroll_source = Some((job.area, job.app, job.title));
        }
        self.scroll_restore();
        if job.opts.auto_upload {
            self.scroll_upload();
        }
        if std::mem::take(&mut self.scroll_close_after) {
            if let Some(id) = self.dialog_window(Dialog::ScrollingCapture) {
                self.close_window(id);
            }
        }
    }

    /// A side of the scrolling capture's region frame: dashed, in Lime (SCRW.axaml AccentBrush).
    fn scroll_frame_info(&self, id: WindowId) -> Option<(Rect, lx_core::Point, egui::Color32)> {
        let s = self.scrolling.as_ref()?;
        let strip = s.frame.iter().find(|f| f.0 == id)?.1;
        Some((strip, lx_core::Point::new(s.area.x - 1, s.area.y - 1), egui::Color32::from_rgb(0, 255, 0)))
    }

    /// Upload / Save: the result through the task's after capture steps (UploadManager.RunImageTask).
    fn scroll_upload(&mut self) {
        let Some(bitmap) = self.dialogs.scrollwin.result() else { return };
        let (area, app, title) = self.scroll_source.clone().unwrap_or_default();
        let rect = Rect::new(area.x, area.y, bitmap.width() as i32, bitmap.height() as i32);
        self.active_workflow = self.row_named(self.scroll_row.as_deref());
        self.deliver(Capture { bitmap, rect, app, title }, Instant::now());
    }

    fn begin_region(&mut self, el: &ActiveEventLoop, purpose: Purpose) {
        if self.scrolling.is_some() {
            // The overlay would end up in the stitched frames.
            log::info!("region capture ignored: a scrolling capture is running");
            return;
        }
        self.auto_hide_toast();
        let t0 = Instant::now();
        // Taken before the overlay covers the screen (the pointer is hidden under it).
        let cursor_shot = if self.capture_view().show_cursor && matches!(purpose, Purpose::Screenshot | Purpose::Pin) { wins::cursor_shot() } else { None };
        let mut cursor = wins::cursor_pos();
        // Tests place a pretend cursor instead of moving the real one.
        if let Some(fake) = std::env::var("LAWYERX_TEST_CURSOR").ok().and_then(|v| v.split_once(',').and_then(|(x, y)| Some(lx_core::Point::new(x.trim().parse().ok()?, y.trim().parse().ok()?)))) {
            cursor = fake;
        }
        os::capture::set_hdr_correction(self.capture_view().hdr_correction);
        let Some(gfx) = self.gfx.as_mut() else { return };
        if os::ipc::take_display_changed() {
            gfx.invalidate_outputs();
        }
        // Ask the compositor for every monitor at once. Frames arrive a few milliseconds
        // later; that wait is spent preparing everything else.
        let mut job = os::CaptureJob::start(gfx);
        let monitors = gfx.monitors();
        if monitors.is_empty() {
            log::error!("no monitor to capture");
            return;
        }
        let device_of: Vec<usize> = gfx.outputs().iter().map(|o| o.device_index).collect();
        // A dock or external GPU plugged in since startup brings a new device.
        self.sync_painters();
        // ShareX's region capture options: the capture's task settings; Pin to screen uses the
        // defaults (as ShareX's PinToScreenFromScreen does).
        let opts = match purpose {
            Purpose::Pin => crate::overlay::RegionOpts::default(),
            // ShareX's scrolling selection: window detection on, only the active monitor setting
            // taken from the task's region options (SCM SelectWindowAsync).
            Purpose::Scroll => {
                let row = self.row_named(self.scroll_row.as_deref());
                let active = self.settings.view_for(row.and_then(|i| self.settings.workflows.get(i))).region.active_monitor;
                crate::overlay::RegionOpts { active_monitor: active, ..Default::default() }
            }
            _ => self.capture_view().region,
        };
        let cursor_monitor = monitors.iter().position(|m| m.rect.contains(cursor)).unwrap_or(0);
        // Active monitor mode: only the monitor under the pointer gets an overlay.
        let only = (opts.active_monitor && purpose != Purpose::ColorPicker).then_some(cursor_monitor);
        let ids: Vec<Option<WindowId>> = monitors.iter().zip(&device_of).enumerate().map(|(i, (m, d))| if only.is_some_and(|o| o != i) { None } else { self.ensure_overlay_window(el, m, *d) }).collect();
        // ShareX lists the windows and controls on a background thread once the overlay is
        // up; here it runs while the frames are still on their way.
        self.overlay_serial += 1;
        let serial = self.overlay_serial;
        if opts.detect_windows && !matches!(purpose, Purpose::ColorPicker | Purpose::Ruler | Purpose::Transparent) {
            let ignore: Vec<isize> = ids.iter().flatten().filter_map(|id| self.wins.get(id)).map(|w| hwnd_of(&w.window).0 as isize).collect();
            let (children, proxy) = (opts.detect_controls, self.proxy.clone());
            let _ = std::thread::Builder::new().name("snap-list".into()).spawn(move || {
                let t = Instant::now();
                let snaps = wins::snap_rects(children, &ignore, Duration::from_secs(5));
                log::info!("{} windows and controls listed in {:.2} ms", snaps.len(), ms(t.elapsed()));
                let _ = proxy.send_event(UserEvent::Snaps(serial, snaps));
            });
        }
        let mut session = Session::new(match only { Some(o) => vec![monitors[o].clone()], None => monitors.clone() }, cursor);
        session.purpose = purpose;
        session.picker = self.capture_view().picker;
        // Capture region offers ShareX's annotation toolbar, unless the task turns it off.
        if purpose == Purpose::Screenshot {
            let view_doc = self.active_workflow.and_then(|i| self.settings.workflows.get(i)).filter(|w| w.custom()).map(|w| self.settings.row_doc(w)).unwrap_or_else(|| self.settings.task_doc().clone());
            session.annot.enabled = !view_doc.bool("AdvancedSettings.RegionCaptureDisableAnnotation");
            session.annot.options = view_doc.get("ToolsSettings.ImageEditorOptions").cloned().unwrap_or_default();
            session.annot.doc = lx_core::annotate::Document::new(1, 1);
        }
        session.double_click = Duration::from_millis(unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime() } as u64);
        session.dark = self.dark;
        session.last_regions = self.last_regions.clone();
        let scale = monitors.iter().find(|m| m.rect.contains(cursor)).map(|m| m.scale).unwrap_or(1.0);
        session.set_opts(opts, scale);
        self.overlay = Some(ActiveOverlay { session, frames: Vec::new(), t_hotkey: t0, seen_revision: 0, serial, cursor: cursor_shot, frames_drawn: 0, draw_total: Duration::ZERO, draw_max: Duration::ZERO });
        let t_prep = t0.elapsed();

        let no_focus = std::env::var_os("LAWYERX_TEST_NOFOCUS").is_some();
        let mut shown: Vec<(usize, Duration)> = Vec::new();
        while job.pending() {
            let ready = match self.gfx.as_ref() {
                Some(gfx) => job.poll(gfx),
                None => break,
            };
            if ready.is_empty() {
                std::thread::yield_now();
                continue;
            }
            for (i, frame) in ready {
                if only.is_some_and(|o| o != i) {
                    continue;
                }
                let window = ids.get(i).copied().flatten();
                if let Some(win) = window.and_then(|id| self.wins.get_mut(&id)) {
                    let painter = &self.painters[win.device];
                    if let Some(old) = win.frame_tex.take() {
                        win.surface.free_texture(old.linear);
                        win.surface.free_texture(old.nearest);
                    }
                    match (painter.register_texture(&mut win.surface, &frame.texture, false, true), painter.register_texture(&mut win.surface, &frame.texture, true, true)) {
                        (Ok(linear), Ok(nearest)) => win.frame_tex = Some(FrameTex { linear, nearest }),
                        _ => log::error!("could not bind frame texture for {}", frame.monitor.id),
                    }
                }
                // Keep the frame even if its window could not be made: a selection that
                // crosses this monitor still needs its pixels.
                match self.overlay.as_mut() {
                    Some(ov) => ov.frames.push((i, frame)),
                    None => break,
                }
                let Some(id) = window else { continue };
                self.render(id);
                if self.overlay.is_none() {
                    // The session ended during its first frame; nothing more to show.
                    break;
                }
                if let Some(win) = self.wins.get(&id) {
                    wins::show_overlay_window(hwnd_of(&win.window).0 as isize, true);
                    if i == cursor_monitor && !no_focus {
                        focus(&win.window);
                    }
                }
                shown.push((i, t0.elapsed()));
            }
        }
        let t_all = t0.elapsed();
        if self.overlay.is_none() {
            return;
        }
        if shown.is_empty() {
            // Nothing could be captured or shown (locked screen, secure desktop). Without
            // this the session would stay open with no window to end it.
            log::error!("no monitor could be shown; capture abandoned");
            self.finish_overlay(Outcome::Cancelled);
            return;
        }
        if let Some(o) = only {
            // As ShareX: the pointer stays on that monitor while the overlay is open.
            wins::clip_cursor(Some(monitors[o].rect));
        }
        // Everything is on screen; now get the pixels CPU-readable while the user selects,
        // so releasing the mouse only copies rows (measured 4.4 -> 1.9 ms for a full monitor).
        if let (Some(ov), Some(gfx)) = (self.overlay.as_mut(), self.gfx.as_ref()) {
            for (_, f) in ov.frames.iter_mut() {
                if let Err(e) = f.prepare_readback(gfx) {
                    log::warn!("{}: readback not prepared ({e}); the selection is read on release", f.monitor.id);
                }
            }
        }

        for id in ids.iter().flatten() {
            if let Some(w) = self.wins.get(id) {
                w.window.request_redraw();
            }
        }
        // Tests choose the area here instead of dragging with the real mouse.
        if let Some(r) = std::env::var("LAWYERX_TEST_SELECT").ok().and_then(|v| {
            let n: Vec<i32> = v.split(',').filter_map(|s| s.trim().parse().ok()).collect();
            (n.len() == 4).then(|| Rect::new(n[0], n[1], n[2], n[3]))
        }) {
            self.finish_overlay(Outcome::Region(r));
            return;
        }
        let per: Vec<String> = shown.iter().map(|(i, t)| format!("{} {:.1}", monitors[*i].id.trim_start_matches("\\\\.\\"), ms(*t))).collect();
        log::info!(
            "overlay: prep {:.2} ms, monitors shown at [{}] ms, all shown {:.2} ms",
            ms(t_prep),
            per.join(", "),
            ms(t_all),
        );
    }
    fn finish_overlay(&mut self, outcome: Outcome) {
        let Some(mut ov) = self.overlay.take() else { return };
        // A colour for the colour picker window goes there, not to the clipboard.
        let outcome = match outcome {
            o if ov.session.purpose == Purpose::ColorPicker && matches!(self.boxes.picking, Some((_, None))) => {
                self.screen_color_picked(if let Outcome::Color(t) = &o { Some(t.clone()) } else { None });
                if matches!(o, Outcome::Color(_)) { Outcome::Color(String::new()) } else { o }
            }
            o => o,
        };
        if ov.session.opts.active_monitor {
            wins::clip_cursor(None);
        }
        // The magnifier's size and zoom, changed with the wheel, are kept (as ShareX writes
        // them into its options); not for Pin, which uses the defaults.
        // They go where the options came from: the hotkey row's own capture settings, or the
        // defaults. Written to disk once the capture is on its way.
        let save_options = ov.session.opts_changed && ov.session.purpose != Purpose::Pin;
        if save_options {
            let o = &ov.session.opts;
            let row = self.active_workflow.filter(|i| self.settings.workflows.get(*i).is_some_and(|w| w.custom() && !w.task.bool("UseDefaultCaptureSettings")));
            let doc = match row {
                Some(i) => &mut self.settings.workflows[i].task,
                None => self.settings.task_mut(),
            };
            doc.set("CaptureSettings.RegionCaptureOptions.MagnifierSize", o.magnifier_size);
            doc.set("CaptureSettings.RegionCaptureOptions.MagnifierPixelCount", o.magnifier_count);
            // Ctrl + wheel over the toolbar sets a custom button size.
            if let Some(size) = o.toolbar_button {
                doc.set("CaptureSettings.RegionCaptureOptions.UseCustomToolbarButtonSize", true);
                doc.set("CaptureSettings.RegionCaptureOptions.ToolbarButtonSize", size);
            }
        }
        let t = Instant::now();
        let mut capture = None;
        match &outcome {
            // The transparent window: the area is captured from the live screen once the
            // overlay is gone (ShareX waits 50 ms).
            Outcome::Region(rect) if ov.session.purpose == Purpose::Transparent => {
                self.last_region = Some(*rect);
                self.last_regions = vec![*rect];
                self.pending_live = Some((*rect, self.active_workflow, Instant::now() + Duration::from_millis(50)));
            }
            Outcome::Region(rect) if ov.session.purpose == Purpose::PickCustomRegion && std::mem::take(&mut self.pick_for_auto) => {
                self.settings.app_mut().set("AutoCaptureRegion", crate::tasksettings::rect_text(*rect));
                self.settings_changed();
            }
            Outcome::Region(rect) if ov.session.purpose == Purpose::PickCustomRegion => {
                let text = crate::tasksettings::rect_text(*rect);
                let path = "CaptureSettings.CaptureCustomRegion";
                match self.custom_region_for.take() {
                    Some(Some(i)) if i < self.settings.workflows.len() => self.settings.workflows[i].task.set(path, text),
                    Some(_) => self.settings.task_mut().set(path, text),
                    None => {}
                }
                self.settings_changed();
            }
            Outcome::Region(rect) => {
                if let Some(gfx) = self.gfx.as_ref() {
                    let frames: Vec<&Frame> = ov.frames.iter().map(|(_, f)| f).collect();
                    let composed = os::compose(gfx, &frames, *rect);
                    log::info!("selection {}x{} read back in {:.2} ms", rect.w, rect.h, ms(t.elapsed()));
                    match composed {
                        Ok(mut bitmap) => {
                            if let Some(c) = &ov.cursor {
                                wins::draw_cursor(&mut bitmap, rect.x, rect.y, c);
                            }
                            // Shapes drawn in the overlay go into the capture (before the mask, as
                            // ShareX takes its snapshot with the annotations, then masks).
                            let shapes = crate::overlay::shapes_in(&ov.session.annot, *rect);
                            if !shapes.is_empty() {
                                bitmap = self.flatten_annotations(bitmap, &shapes);
                            }
                            if ov.session.completed.len() > 1 {
                                crate::overlay::mask_outside(&mut bitmap, *rect, &ov.session.completed);
                            }
                            // The window for naming (RegionCaptureWindow.GetWindowInfo).
                            let source = ov.session.window_for(rect).and_then(wins::window_info);
                            capture = Some(Capture {
                                bitmap: Arc::new(bitmap),
                                rect: *rect,
                                app: source.as_ref().map(|w| w.app.clone()).unwrap_or_default(),
                                title: source.map(|w| w.title).unwrap_or_default(),
                            });
                        }
                        Err(e) => log::error!("reading the selected region failed: {e}"),
                    }
                }
            }
            // An empty format copies nothing (as ShareX).
            Outcome::Color(text) | Outcome::Text(text) if !text.is_empty() => {
                os::clipboard::set_text(text);
            }
            Outcome::Color(_) | Outcome::Text(_) => {}
            Outcome::Cancelled => {
                // A cancelled New from screenshot leaves the editor as it was.
                if let Some((_, wid)) = self.capture_to_editor.take() {
                    self.show_editor_again(wid);
                }
                if ov.session.purpose == Purpose::Pin {
                    self.pin_row = None;
                }
                if ov.session.purpose == Purpose::PickCustomRegion {
                    // A cancelled pick must not reach the next one.
                    self.custom_region_for = None;
                }
                self.active_workflow = None;
                self.pick_for_auto = false;
                // A recording's row settings must not reach the next one.
                self.record_view = None;
                self.record_row = None;
            }
        }
        let completed = std::mem::take(&mut ov.session.completed);
        if capture.is_none() {
            self.no_tool_region(ov.session.purpose);
            if let Some((_, wid)) = self.capture_to_editor.take() {
                self.show_editor_again(wid);
            }
        }
        if capture.is_none() && ov.session.purpose == Purpose::Scroll && std::mem::take(&mut self.scroll_selecting) {
            // SCW.cs:126-130: the selection was cancelled.
            self.dialogs.scrollwin.status = Some(crate::scrollwin::Status::Cancelled);
            self.scroll_restore();
        }
        if capture.is_none() && ov.session.purpose == Purpose::Pin && std::mem::take(&mut self.pin_start_region) {
            // The Pin to screen window's region was cancelled: it shows again with why (PTSVM:54-66).
            self.dialogs.pinstart.busy = false;
            self.dialogs.pinstart.error = crate::pinstart::NO_REGION.into();
            if let Some(w) = self.dialog_window(Dialog::PinToScreen).and_then(|id| self.wins.get(&id)) {
                w.window.set_visible(true);
                focus(&w.window);
            }
            self.fit_pin_start();
        }
        if let Some(c) = capture {
            match ov.session.purpose {
                Purpose::Pin => {
                    if std::mem::take(&mut self.pin_start_region) {
                        self.pin_row = self.pin_start_row.clone();
                        // The Pin to screen window's job is done.
                        if let Some(id) = self.dialog_window(Dialog::PinToScreen) {
                            self.close_window(id);
                        }
                    }
                    // ShareX's PinToScreenFromScreen pins it where it was taken.
                    self.pending_pin_at = Some(lx_core::Point::new(c.rect.x, c.rect.y));
                    self.pending_pin = Some(c);
                    let _ = self.proxy.send_event(UserEvent::Wake);
                }
                // TaskHelpers.OCRImage: the OCR window reads the area; with OCR options > Silent the
                // text is only copied.
                Purpose::Ocr => {
                    // Silent is for the hotkey; the window's own Select region always shows.
                    if self.settings.task_doc().bool("CaptureSettings.OCROptions.Silent") && !self.dialogs.utility.ocr.asked() {
                        self.pending_ocr = None;
                        self.service(Job::Recognize { tag: COPY_TEXT_TAG, bitmap: c.bitmap.clone() });
                    } else {
                        self.dialogs.utility.set_waker(self.tool_waker());
                        self.dialogs.utility.ocr.region_result(Some(c.bitmap.clone()));
                    }
                }
                // The Analyze image window that asked for the region gets it.
                Purpose::AnalyzeImage => {
                    self.dialogs.utility.set_waker(self.tool_waker());
                    self.dialogs.utility.ai.region_result(Some(c.bitmap.clone()));
                }
                // The QR code window reads the area and shows what it found.
                Purpose::QrCode => {
                    self.dialogs.utility.set_waker(self.tool_waker());
                    self.dialogs.utility.qr.region_result(Some(c.bitmap.clone()));
                }
                Purpose::Screenshot => {
                    self.last_region = Some(c.rect);
                    self.last_regions = completed;
                    self.fx.region_next = true;
                    self.deliver(c, t)
                }
                Purpose::ColorPicker | Purpose::Ruler | Purpose::Transparent | Purpose::PickCustomRegion => {}
                Purpose::Scroll => {
                    // The overlay has to be gone before the first grab; start on the next turn.
                    let hwnd = ov.session.window_for(&c.rect).map(|h| h as isize);
                    self.pending_scroll = Some((c.rect, hwnd));
                    let _ = self.proxy.send_event(UserEvent::Wake);
                }
                // Recording needs the event loop to make its windows; start it next turn.
                purpose @ (Purpose::Record | Purpose::RecordGif) => {
                    self.pending_recording = Some((c, purpose == Purpose::RecordGif));
                    let _ = self.proxy.send_event(UserEvent::Wake);
                }
            }
        }
        // Hide after the clipboard is set: the image is ready by the time the desktop is back.
        for win in self.wins.values_mut() {
            if matches!(win.kind, WinKind::Overlay(_)) {
                wins::show_overlay_window(hwnd_of(&win.window).0 as isize, false);
                if let Some(tex) = win.frame_tex.take() {
                    win.surface.free_texture(tex.linear);
                    win.surface.free_texture(tex.nearest);
                }
            }
        }
        // Whatever the overlay ended with, a workflow's steps apply to this capture only.
        self.active_workflow = None;
        if self.pending_delayed.is_some() || self.pending_pick_region || self.pending_live.is_some() {
            // A delayed capture was waiting for this overlay to close.
            let _ = self.proxy.send_event(UserEvent::Wake);
        }
        if save_options {
            if let Err(e) = self.settings.save() {
                log::error!("could not save settings: {e}");
            }
        }
        let on_screen = ov.t_hotkey.elapsed();
        let (ov_frames, ov_total, ov_max) = (ov.frames_drawn, ov.draw_total, ov.draw_max);
        drop(ov);
        if let Some(gfx) = self.gfx.as_ref() {
            gfx.release_unused();
        }
        let fps = ov_frames as f64 / on_screen.as_secs_f64().max(0.001);
        log::info!("overlay closed after {:.0} ms on screen ({outcome:?}), teardown {:.2} ms; {ov_frames} frames drawn ({fps:.0}/s over all monitors), mean {:.2} ms, slowest {:.2} ms (draw and present)", ms(on_screen), ms(t.elapsed()), ms(ov_total) / ov_frames.max(1) as f64, ms(ov_max));
    }

    fn deliver(&mut self, capture: Capture, since: Instant) {
        // File > New from screenshot: the capture goes into that editor, nothing else happens.
        if let Some((eid, wid)) = self.capture_to_editor.take() {
            let bitmap = Arc::try_unwrap(capture.bitmap).unwrap_or_else(|a| (*a).clone());
            if let Some(ed) = self.editors.get_mut(&eid) {
                ed.screenshot_taken(bitmap);
            }
            self.show_editor_again(wid);
            let _ = since;
            return;
        }
        // CaptureBase: the capture sound, once there is an image.
        self.play_sound(Sound::Capture);
        // Only this capture is a window capture.
        let window_capture = std::mem::take(&mut self.window_capture);
        // A workflow's own steps, or the defaults from After capture.
        let after = self.after_override.take();
        // The quick task menu's answer, when the capture comes back from it.
        let quick = if after.is_none() { self.tools.quick_override.take() } else { None };
        let window_capture = quick.as_ref().map_or(window_capture, |q| q.2);
        let row = match (&after, &quick) {
            (Some(a), _) => a.0,
            (None, Some(q)) => q.0,
            _ => self.active_workflow,
        };
        self.active_workflow = None;
        let workflow = row.and_then(|i| self.settings.workflows.get(i).cloned());
        // The hotkey's own settings (with what it takes from the defaults), or the defaults.
        let view = match (&after, &quick) {
            (Some(a), _) => a.1.clone(),
            (None, Some(q)) => crate::tasksettings::TaskView::of(&q.1),
            _ => self.settings.view_for(workflow.as_ref()),
        };
        // ShareX's quick task menu, then its After capture window, come first
        // (UploadManager.RunImageTask); never for auto capture.
        // (Before this counts as the latest capture: it may yet be cancelled.)
        if after.is_none() && quick.is_none() && self.forced_tasks.is_none() && view.quick_task_menu {
            let doc = self.task_doc_for(workflow.as_ref());
            self.ask_quick_task(capture, since, row, doc, window_capture);
            return;
        }
        if after.is_none() && self.forced_tasks.is_none() && view.after_capture_window {
            let doc = match quick {
                Some((_, doc, _)) => doc,
                None => self.task_doc_for(workflow.as_ref()),
            };
            self.ask_after_capture(capture, since, row, doc, window_capture);
            return;
        }
        self.capture_seq += 1;
        let fx_key = self.fx_region_key(&capture);
        let seq = self.capture_seq;
        self.last_capture = Some(capture.clone());
        self.last_capture_at = Some(Instant::now());
        self.last_capture_rect = Some(capture.rect);
        let (tasks, name, window_capture) = match after {
            Some((_, _, tasks, name, window)) => (tasks, Some(name).filter(|n| !n.is_empty()), window),
            None => (self.forced_tasks.take().unwrap_or_else(|| crate::settings::Tasks::of(&view, self.settings.upload_target(&view))), None, window_capture),
        };
        let mut format = self.settings.format_of(&view);
        // TaskHelpers.GetScreenshotsFolder: a task's own folder takes no sub folder.
        if view.screenshots_folder.is_some() {
            format.sub_folder.clear();
        }
        // ShareX names window captures with their own pattern ("%pn_%ra{10}").
        if window_capture && !view.name_pattern_window.trim().is_empty() {
            format.pattern = view.name_pattern_window.clone();
        }
        // The name typed in the After capture window, taken as it is ('%' is not a pattern).
        if let Some(n) = &name {
            format.pattern = n.replace('%', "%%");
        }
        // A capture with a window title goes in the window sub folder, when one is set
        // (TaskHelpers.GetScreenshotsFolder).
        if !capture.title.is_empty() && !self.settings.app().sub_folder_window.trim().is_empty() {
            format.sub_folder = self.settings.app().sub_folder_window.clone();
        }
        self.toast_config = view.show_card.then(|| view.toast.clone());
        let mut capture = capture;
        if tasks.beautify {
            // The result must still fit in one texture (editor, pins); padding shrinks if needed.
            if let Some(o) = lx_core::beautify::fitted(&self.settings.beautify_options(), capture.bitmap.width(), capture.bitmap.height(), MAX_STITCHED) {
                let t_b = Instant::now();
                capture.bitmap = Arc::new(lx_core::beautify::beautify(&capture.bitmap, &o));
                // Centred on where the capture was, so a pin lands around it.
                let p = o.padding as i32;
                capture.rect = Rect::new(capture.rect.x - p, capture.rect.y - p, capture.bitmap.width() as i32, capture.bitmap.height() as i32);
                log::info!("beautified in {:.1} ms", ms(t_b.elapsed()));
                self.last_capture = Some(capture.clone());
            }
        }
        // Add image effects (after Beautify, as ShareX); it may wait for the effects window.
        let Some(capture) = self.fx_after_capture(capture, fx_key, row, &view, &tasks, name.as_deref().unwrap_or(""), window_capture, since) else { return };
        let mut generation = None;
        if tasks.copy_image {
            let t_clip = Instant::now();
            generation = os::clipboard::set_image(capture.bitmap.clone());
            log::info!("clipboard: image promised in {:.2} ms", ms(t_clip.elapsed()));
            // Make the clipboard image real on the next turn, off the release path.
            let _ = self.proxy.send_event(UserEvent::Wake);
            if generation.is_none() {
                log::warn!("clipboard was busy; the capture was not copied");
            }
        }
        log::info!(
            "captured {}x{} from {:?} [{}]{}; on clipboard {:.2} ms after selection",
            capture.bitmap.width(),
            capture.bitmap.height(),
            capture.title,
            capture.app,
            workflow.as_ref().map(|w| format!(" by workflow {:?}", w.name)).unwrap_or_default(),
            ms(since.elapsed()),
        );
        let upload = tasks.upload.as_ref().and_then(|name| self.settings.destinations.iter().find(|d| &d.name == name)).cloned();
        // Uploader filters, by the extension the image will be written with.
        let upload = upload.map(|d| self.filtered_destination(&format!("x.{}", view.image.opts.format.extension())).unwrap_or(d));
        self.upload_tasks = Some((seq, AfterUpload::of(&tasks)));
        self.note_upload_task(seq, workflow.as_ref());
        let saved = tasks.save || tasks.save_as;
        if saved && (tasks.copy_file || tasks.copy_path || tasks.copy_folder || tasks.show_in_folder || tasks.delete_file || tasks.analyze_image || tasks.scan_qr) {
            self.file_tasks.insert(seq, tasks.clone());
        }
        // With a save dialog or actions, the file steps wait for the file those leave.
        if tasks.save_as || tasks.save && !tasks.actions.is_empty() {
            self.actions_pending.insert(seq);
        }
        if upload.is_some() {
            self.uploads_in_flight.borrow_mut().insert(seq);
            // AutoClearClipboard, unless the image itself goes there.
            if !tasks.copy_image {
                self.clear_clipboard_for_upload();
            }
        }
        if let Some(services) = &self.services {
            services.send(Job::Add {
                seq,
                capture: capture.clone(),
                save_dir: tasks.save.then(|| view.screenshots_folder.clone().unwrap_or_else(|| self.settings.save_dir())),
                clipboard_generation: generation,
                // HistoryCheckURL: only tasks that get a link go to the history.
                remember: self.settings.app().history && (upload.is_some() || !self.settings.app_doc().bool("HistoryCheckURL")),
                index_text: self.settings.app().index_text,
                upload: upload.clone(),
                format: format.clone(),
                actions: if tasks.save || tasks.save_as { tasks.actions.clone() } else { Vec::new() },
                save_as: tasks.save_as.then(|| (self.owner_hwnd(), view.screenshots_folder.clone().unwrap_or_else(|| self.settings.save_dir()))),
            });
            if tasks.copy_text {
                services.send(Job::Recognize { tag: COPY_TEXT_TAG, bitmap: capture.bitmap.clone() });
            }
        }
        if tasks.pin {
            self.pin_row = self.row_name(row);
            self.pending_pin = Some(capture.clone());
        }
        if tasks.print {
            // After the frozen screen is gone (as Pin and the editor wait).
            self.boxes.pending_print = Some(capture.bitmap.clone());
            let _ = self.proxy.send_event(UserEvent::Wake);
        }
        if tasks.open_editor {
            self.pending_edit = Some(capture.clone());
            self.pending_edit_row = row;
        }
        if tasks.show_card {
            self.pending_upload = upload.is_some();
            self.pending_toast = Some((capture, generation.is_some()));
        }
        if tasks.pin || tasks.open_editor || tasks.show_card {
            let _ = self.proxy.send_event(UserEvent::Wake);
        }
    }

    /// Runs a workflow: waits out its delay, then captures; ``deliver`` applies its steps.
    fn start_workflow(&mut self, el: &ActiveEventLoop, i: usize) {
        let Some(w) = self.settings.workflows.get(i).cloned() else { return };
        let kind = match w.job.run(w.custom()) {
            Some(crate::jobs::Run::Capture(k)) => k,
            Some(crate::jobs::Run::Action(a)) => {
                // A recording hotkey with its own capture settings records with them.
                if matches!(a, Action::Record | Action::RecordGif) && w.custom() && !self.recording_active() && self.rec_setup.is_none() && self.overlay.is_none() {
                    self.record_view = Some(self.settings.view_for(Some(&w)));
                    self.record_row = Some(i);
                }
                return self.run_action(el, a);
            }
            Some(crate::jobs::Run::Cmd(c @ Cmd::RecordFrom(..))) => {
                // Records with the row's own settings (its region, frame rate, cursor).
                self.active_workflow = Some(i);
                self.run_cmd(el, c);
                self.active_workflow = None;
                return;
            }
            Some(crate::jobs::Run::Cmd(c)) => {
                // Pin to screen from the clipboard, a file or its window: this row's pin options.
                self.pin_row = Some(w.name.clone());
                self.run_cmd(el, c);
                self.pin_row = None;
                return;
            }
            None => {
                log::info!("hotkey task {:?} is not in LawyerX yet", w.job);
                return;
            }
        };
        // Scrolling capture has no screenshot delay (ShareX's OpenScrollingCapture runs at once).
        if kind == crate::settings::CaptureKind::ScrollingCapture {
            self.active_workflow = Some(i);
            return self.scroll_hotkey(el);
        }
        // The row's own screenshot delay, or the default one, for screenshots.
        let delay = if kind.is_capture() || w.custom() { self.settings.view_for(Some(&w)).delay_s } else { 0.0 };
        // ScreenshotDelayJustOnce (CaptureBase): with the default capture settings, the delay
        // is used this once and set back to 0.
        if delay > 0.0 && self.settings.app_doc().bool("ScreenshotDelayJustOnce") && (!w.custom() || self.settings.row_doc(&w).bool("UseDefaultCaptureSettings")) {
            self.settings.task_mut().set("CaptureSettings.ScreenshotDelay", 0.0);
            self.settings_changed();
        }
        if delay > 0.0 {
            log::info!("hotkey {:?} captures in {delay} s", w.title());
            self.pending_delayed = Some((Delayed::Workflow(i), Instant::now() + Duration::from_secs_f32(delay)));
            return;
        }
        self.capture_for_workflow(el, i);
    }

    /// Task settings open on a hotkey row point at it by number: when rows move, it closes.
    fn close_row_task_settings(&mut self) {
        if self.dialogs.taskwin.row.is_some() {
            if let Some(id) = self.dialog_window(Dialog::TaskSettings) {
                self.close_window(id);
            }
        }
    }

    /// The hotkey list was reordered or replaced: a capture waiting to run a row, or one in
    /// progress for a row, no longer knows which row it meant, so it uses the defaults.
    fn forget_rows(&mut self) {
        if matches!(self.pending_delayed, Some((Delayed::Workflow(_), _))) {
            self.pending_delayed = None;
        }
        self.active_workflow = None;
        // Row numbers changed: what was saved for a row must not land in another.
        self.record_row = None;
        self.forget_setup_row();
        for a in self.afters.values_mut() {
            a.row = None;
        }
        self.fx_forget_rows();
    }

    /// The settings of the capture under way: its hotkey row's, or the defaults.
    fn capture_view(&self) -> crate::tasksettings::TaskView {
        self.settings.view_for(self.active_workflow.and_then(|i| self.settings.workflows.get(i)))
    }

    /// Runs a hotkey row whose wait is over: no further delay.
    fn run_workflow_now(&mut self, el: &ActiveEventLoop, i: usize) {
        let Some(w) = self.settings.workflows.get(i) else { return };
        match w.job.run(w.custom()) {
            Some(crate::jobs::Run::Action(a)) => self.run_action_now(el, a),
            Some(crate::jobs::Run::Capture(_)) => self.capture_for_workflow(el, i),
            Some(crate::jobs::Run::Cmd(c)) => self.run_cmd(el, c),
            None => {}
        }
    }

    fn capture_for_workflow(&mut self, el: &ActiveEventLoop, i: usize) {
        let Some(w) = self.settings.workflows.get(i).cloned() else { return };
        let Some(kind) = w.job.capture_kind() else { return };
        self.active_workflow = Some(i);
        use crate::settings::CaptureKind;
        match kind {
            CaptureKind::Region => self.begin_region(el, Purpose::Screenshot),
            CaptureKind::Window => {
                self.window_capture = true;
                self.capture_direct(wins::foreground_window().map(|w| w.rect))
            }
            CaptureKind::Fullscreen => self.capture_direct(None),
            CaptureKind::LastRegion => match self.last_region {
                Some(r) => {
                    self.direct_mask = self.last_regions.clone();
                    self.fx.region_next = true;
                    self.capture_direct(Some(r))
                }
                None => self.begin_region(el, Purpose::Screenshot),
            },
            CaptureKind::ActiveMonitor => {
                let cursor = wins::cursor_pos();
                let rect = self.gfx.as_ref().and_then(|g| g.monitors().into_iter().find(|m| m.rect.contains(cursor)).map(|m| m.rect));
                self.capture_direct(rect);
            }
            CaptureKind::ScrollingCapture => self.scroll_hotkey(el),
            // Tools: their result is their own, so the workflow's steps do not apply.
            CaptureKind::Ocr => {
                self.active_workflow = None;
                self.begin_region(el, Purpose::Ocr);
            }
            CaptureKind::QrScan => {
                self.active_workflow = None;
                self.begin_region(el, Purpose::QrCode);
            }
            // The row's own picker options are read as the overlay opens; the overlay ends the
            // workflow (a colour has no after capture steps).
            CaptureKind::ColorPicker => self.begin_region(el, Purpose::ColorPicker),
            CaptureKind::Ruler => {
                self.active_workflow = None;
                self.open_ruler(el);
            }
            CaptureKind::PinRegion => {
                self.pin_row = Some(w.name.clone());
                self.active_workflow = None;
                self.begin_region(el, Purpose::Pin);
            }
            CaptureKind::RegionTransparent => self.begin_region(el, Purpose::Transparent),
            CaptureKind::CustomRegion => {
                self.capture_custom_region();
                return;
            }
            CaptureKind::CustomWindow => {
                self.capture_custom_window(el);
                return;
            }
            CaptureKind::UploadClipboard => {
                self.active_workflow = None;
                self.upload_clipboard(el);
                return;
            }
        }
        // If the capture could not even start, the workflow must not leak into the next one.
        if self.overlay.is_none() {
            self.active_workflow = None;
        }
    }

    /// Runs a capture whose delay has passed.
    fn run_delayed(&mut self, el: &ActiveEventLoop, delayed: Delayed) {
        match delayed {
            Delayed::Workflow(i) => self.run_workflow_now(el, i),
            Delayed::Region => self.begin_region(el, Purpose::Screenshot),
            Delayed::Capture(cmd) => {
                self.capture_now(el, cmd);
                // New from screenshot whose capture never started: the editor comes back.
                if self.overlay.is_none() {
                    if let Some((_, wid)) = self.capture_to_editor.take() {
                        self.show_editor_again(wid);
                    }
                }
            }
            Delayed::PickCustomRegion => {
                // With that hotkey's own region capture options.
                self.active_workflow = self.custom_region_for.flatten();
                self.begin_region(el, Purpose::PickCustomRegion);
                if self.overlay.is_none() {
                    self.custom_region_for = None;
                    self.active_workflow = None;
                    self.pick_for_auto = false;
                }
            }
            Delayed::Live(rect, row) => {
                self.active_workflow = row;
                // A transparent region capture counts as a region capture.
                self.fx.region_next = true;
                self.capture_direct(Some(rect));
                self.active_workflow = None;
            }
        }
    }

    /// Captures the task settings' pre-configured region (CaptureCustomRegion).
    /// CaptureCustomWindow: the window with the set title (exact, else one whose title holds
    /// it), restored and brought forward, then captured.
    fn capture_custom_window(&mut self, _el: &ActiveEventLoop) {
        let title = self.capture_view().custom_window;
        if title.is_empty() {
            self.active_workflow = None;
            return;
        }
        match wins::search_window(&title) {
            None => {
                self.active_workflow = None;
                // CaptureCustomWindow.cs:47: a message box.
                self.boxes.ask(crate::boxes::Ask::message("Unable to find a window with specified window title.", "LawyerX", crate::msgbox::Icon::Information), crate::boxes::Then::Nothing);
            }
            Some(id) => {
                let restored = wins::restore_if_minimized(id);
                wins::bring_to_front(id as isize);
                self.schedule_capture(Cmd::CaptureWindow(id), Duration::from_millis(if restored { 350 } else { 100 }));
            }
        }
    }

    fn capture_custom_region(&mut self) {
        let r = self.capture_view().custom_region;
        if r.w > 0 && r.h > 0 {
            self.capture_direct(Some(r));
        } else {
            log::warn!("no pre-configured region is set (Task settings > Capture)");
        }
        self.active_workflow = None;
    }

    // ---- menu commands ----

    /// Runs a command from the main window, a dialog or the tray menu.
    fn run_cmd(&mut self, el: &ActiveEventLoop, cmd: Cmd) {
        match cmd {
            Cmd::Capture(a @ (Action::Region | Action::Fullscreen | Action::ActiveWindow | Action::LastRegion)) => self.schedule_capture(Cmd::Capture(a), Duration::ZERO),
            Cmd::Capture(a) => self.run_action(el, a),
            // A tool window's own region: it has stepped aside already.
            Cmd::ToolRegion(tool) => {
                let purpose = match tool {
                    crate::tools::Tool::Ocr => Purpose::Ocr,
                    crate::tools::Tool::QrCode => Purpose::QrCode,
                    _ => Purpose::AnalyzeImage,
                };
                // Started only when no other overlay is open and one opens now.
                let started = self.overlay.is_none() && {
                    self.begin_region(el, purpose);
                    self.overlay.is_some()
                };
                if !started {
                    self.no_tool_region(purpose);
                }
            }
            Cmd::CaptureMonitor(_) | Cmd::PinRegion | Cmd::OcrRegion | Cmd::QrScan | Cmd::ScreenColorPicker | Cmd::RegionTransparent | Cmd::CustomRegion => self.schedule_capture(cmd, Duration::ZERO),
            // Measure opens at once, as ShareX's (no screenshot delay).
            Cmd::Ruler => self.open_ruler(el),
            // The Scrolling capture window minimises itself and selects (SCW.cs SelectWindowAsync).
            Cmd::ScrollingCapture => self.scroll_hotkey(el),
            Cmd::CaptureWindow(id) => {
                // As ShareX: bring the window forward, give it a moment to draw, then capture it.
                wins::bring_to_front(id as isize);
                self.schedule_capture(cmd, Duration::from_millis(300));
            }
            Cmd::SetDelay(d) => {
                self.settings.task_mut().set("CaptureSettings.ScreenshotDelay", d as f64);
                self.settings_changed();
            }
            Cmd::CustomWindow => self.capture_custom_window(el),
            Cmd::ToggleActionsToolbar => self.toggle_actions_bar(el),
            Cmd::Common(c) => self.box_cmd(c),
            Cmd::ShowTrayMenu => {
                if let Some(t) = &self._tray {
                    t.show_menu();
                }
            }
            Cmd::UploadFile => self.upload_file(el),
            Cmd::UploadClipboard => self.upload_clipboard(el),
            // TaskHelpers.OpenQRCode: the QR code window, with the clipboard's text if it fits.
            Cmd::QrFromClipboard => {
                if let Some(t) = os::clipboard::get_text().filter(|t| lx_core::qr::content_ok(t)) {
                    self.dialogs.utility.qr.start(crate::qrwin::Start::Text(t));
                }
                self.open_dialog(el, Dialog::Utility(crate::tools::Tool::QrCode));
            }
            // TaskHelpers.AnalyzeImage: ShareX opens a new window each time; the one window starts
            // over (unless it is busy or its options are open) and is brought forward.
            Cmd::AnalyzeImage => {
                self.dialogs.utility.ai.restart();
                self.open_dialog(el, Dialog::Utility(crate::tools::Tool::AnalyzeImage));
            }
            // OpenQRCodeScanScreen.
            Cmd::QrScanScreen => {
                self.dialogs.utility.qr.start(crate::qrwin::Start::Screen);
                self.open_dialog(el, Dialog::Utility(crate::tools::Tool::QrCode));
            }
            Cmd::OpenImageEditor => self.open_image_file(el, false),
            Cmd::ImageBeautifier(path) => {
                let path = path.or_else(|| wins::pick_file(self.owner_hwnd(), "Image beautifier", "Images", "*.png;*.jpg;*.jpeg;*.gif;*.bmp;*.webp"));
                if let Some(path) = path.filter(|p| p.is_file()) {
                    match os::image::load(&path) {
                        Ok(bitmap) => {
                            let title = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                            let capture = Capture { rect: Rect::new(0, 0, bitmap.width() as i32, bitmap.height() as i32), bitmap: Arc::new(bitmap), app: String::new(), title };
                            self.editor_bg_next = true;
                            self.open_editor(el, &capture);
                            self.editor_bg_next = false;
                        }
                        Err(e) => log::warn!("could not open {}: {e}", path.display()),
                    }
                }
            }
            Cmd::OpenIn(tool, paths) => {
                use crate::commands::Opener;
                match tool {
                    Opener::ImageResizer => {
                        self.dialogs.tools.picked(crate::toolwin::Tool::ImageResizer, 0, paths);
                        self.open_dialog(el, Dialog::Tool(crate::toolwin::Tool::ImageResizer));
                    }
                    Opener::VideoTrimmer => {
                        self.dialogs.video.picked(Dialog::VideoTrimmer, "open", paths);
                        self.open_dialog(el, Dialog::VideoTrimmer);
                    }
                    Opener::GifTrimmer => {
                        self.dialogs.video.picked(Dialog::GifTrimmer, "open", paths);
                        self.open_dialog(el, Dialog::GifTrimmer);
                    }
                    Opener::AnalyzeImage => {
                        if let Some(p) = paths.into_iter().next() {
                            self.dialogs.utility.set_waker(self.tool_waker());
                            self.dialogs.utility.ai.restart();
                            self.dialogs.utility.ai.picked(0, p);
                            self.open_dialog(el, Dialog::Utility(crate::tools::Tool::AnalyzeImage));
                        }
                    }
                    Opener::Ocr => {
                        if let Some(p) = paths.into_iter().next() {
                            self.dialogs.utility.set_waker(self.tool_waker());
                            self.dialogs.utility.ocr.picked(0, p);
                            self.open_dialog(el, Dialog::Utility(crate::tools::Tool::Ocr));
                        }
                    }
                }
            }
            Cmd::ToggleMouseHighlighter => self.set_mouse_highlighter(Some(!self.mh_manual), None),
            Cmd::StopUploads => {
                // The requests cannot be cut off mid-way; they are stopped as far as LawyerX is
                // concerned: no link is copied, opened or shown, and no further step runs.
                let running: Vec<u64> = self.uploads_in_flight.borrow().iter().copied().collect();
                log::info!("stopping {} upload(s)", running.len());
                for seq in running {
                    self.stopped_uploads.insert(seq);
                    match self.url_steps.remove(&seq) {
                        Some(step) => self.upload_cancelled(step.orig),
                        None => self.upload_cancelled(seq),
                    }
                }
            }
            Cmd::RecentCopy(i) => {
                if let Some(t) = crate::recent::list(self.settings.app_doc()).get(i) {
                    os::clipboard::set_text(t.text());
                }
            }
            Cmd::RecentOpen(i) => {
                if let Some(t) = crate::recent::list(self.settings.app_doc()).get(i) {
                    wins::shell_open(std::path::Path::new(t.open_target()));
                }
            }
            Cmd::QrText(text) => {
                self.dialogs.utility.qr.start(crate::qrwin::Start::Text(text));
                self.open_dialog(el, Dialog::Utility(crate::tools::Tool::QrCode));
            }
            Cmd::PinFile => self.open_image_file(el, true),
            // From a menu: a capture waits for the menu to leave the screen, and for its delay.
            Cmd::Workflow(i) => match self.settings.workflows.get(i) {
                Some(w) if row_takes_screen(w) => {
                    let screenshot = w.job.capture_kind().is_some_and(|k| k.is_capture()) || matches!(w.job.action(), Some(Action::Region | Action::Fullscreen | Action::ActiveWindow | Action::LastRegion));
                    let delay = if screenshot || w.custom() { self.settings.view_for(Some(w)).delay_s } else { 0.0 };
                    let wait = Duration::from_secs_f32(delay).max(Duration::from_millis(150));
                    self.pending_delayed = Some((Delayed::Workflow(i), Instant::now() + wait));
                }
                Some(_) => self.start_workflow(el, i),
                None => {}
            },
            // Uploading needs somewhere to upload to first.
            Cmd::Toggle(TaskFlag::AfterCapture("UploadImageToHost")) if self.settings.destinations.is_empty() => self.open_dialog(el, Dialog::CustomUploaders),
            Cmd::Toggle(flag) => {
                use crate::tasksettings as ts;
                let s = &mut self.settings;
                match flag {
                    TaskFlag::AfterCapture(f) => {
                        let on = !s.task_doc().has_flag("AfterCaptureJob", f);
                        s.task_mut().set_flag("AfterCaptureJob", ts::AFTER_CAPTURE, f, on);
                        if f == "UploadImageToHost" && on && s.upload_to.is_none() {
                            s.upload_to = s.destinations.first().map(|d| d.name.clone());
                        }
                    }
                    TaskFlag::AfterUpload(f) => {
                        let on = !s.task_doc().has_flag("AfterUploadJob", f);
                        s.task_mut().set_flag("AfterUploadJob", ts::AFTER_UPLOAD, f, on);
                    }
                    TaskFlag::ShowCursor => {
                        let on = !s.task().show_cursor;
                        s.task_mut().set("CaptureSettings.ShowCursor", on);
                    }
                }
                self.settings_changed();
            }
            Cmd::SetDestination(d) => {
                self.settings.upload_to = d;
                self.settings_changed();
            }
            Cmd::Dialog(d) => self.open_dialog(el, d),
            Cmd::ScreenshotsFolder => {
                let dir = self.settings.save_dir();
                let _ = std::fs::create_dir_all(&dir);
                wins::shell_open(&dir);
            }
            Cmd::DebugLog => self.open_dialog(el, Dialog::DebugLog),
            Cmd::StripMetadata => {
                // TaskHelpers.StripMetadata: a file, its metadata removed in place.
                if let Some(path) = lx_platform::os::tools::pick_file_in(self.owner_hwnd(), "Open file", &[], None) {
                    if let Err(e) = lx_core::metadata::strip(&path) {
                        log::warn!("could not strip the metadata of {}: {e}", path.display());
                        self.show_notice(el, format!("Unable to strip metadata\n{e}"));
                    }
                }
            }
            Cmd::ActiveWindowBorderless => {
                if let Some(w) = wins::foreground_window() {
                    let keep_taskbar = crate::borderless::options(self.settings.task_doc()).exclude_taskbar;
                    lx_platform::os::inspect::toggle_borderless(w.id as isize, keep_taskbar);
                }
            }
            Cmd::IndexFolder => {
                // As ShareX's UploadManager.IndexFolder: a folder, its index, uploaded.
                if self.settings.upload_destination().is_none() {
                    self.open_dialog(el, Dialog::CustomUploaders);
                    return;
                }
                let Some(dir) = wins::pick_folder(self.owner_hwnd(), "Select folder to index", None) else { return };
                let opts = crate::dirindex::options(self.settings.task_doc(), self.settings.app_doc().bool("BinaryUnits"));
                let text = crate::dirindex::index(&dir.to_string_lossy(), &opts);
                match self.settings.upload_destination().cloned() {
                    Some(dest) if !text.is_empty() => self.upload_text_as(dest, text, "Directory index", opts.output.ext()),
                    Some(_) => {}
                    None => log::warn!("no upload destination is set"),
                }
            }
            Cmd::Upload(c) => self.upload_cmd(el, c),
            Cmd::Effects(c) => self.effects_cmd(el, c),
            Cmd::ToggleHotkeys => {
                let off = self.settings.app().hotkeys_enabled;
                self.settings.app_mut().set("DisableHotkeys", off);
                self.settings_changed();
                self.register_hotkeys();
            }
            // ACWI:47-69: start shows the window and starts; stop never opens it.
            Cmd::SetAutoCapture(true) => {
                self.open_dialog(el, Dialog::AutoCapture);
                if self.auto_run.is_none() {
                    self.start_auto_capture();
                }
            }
            Cmd::SetAutoCapture(false) => self.stop_auto_capture(),
            Cmd::RecordFrom(from, gif) => self.record_from(el, from, gif),
            Cmd::StopRecording => self.stop_recording(),
            Cmd::PauseRecording => self.recbar_action(crate::recbar::Action::PauseResume),
            Cmd::AbortRecording => self.abort_recording(),
            Cmd::PinClipboard => match os::clipboard::get_image().or_else(|| {
                // ShareX's TryGetImage also takes the first image file copied in Explorer.
                os::clipboard::get_files().into_iter().filter(|p| p.is_file()).find_map(|p| crate::services::load_file(&p).ok())
            }) {
                Some(bitmap) => {
                    // Not from the screen, so it goes where the options place it.
                    let rect = Rect::new(0, 0, bitmap.width() as i32, bitmap.height() as i32);
                    self.open_pin(el, Capture { bitmap: Arc::new(bitmap), rect, app: String::new(), title: "Clipboard".into() }, None);
                }
                // TaskHelpers.cs:2299.
                None => {
                    self.boxes.ask(crate::boxes::Ask::message("Clipboard does not contain an image.", "LawyerX - Pin to screen", crate::msgbox::Icon::Information), crate::boxes::Then::Nothing);
                }
            },
            Cmd::PinCloseAll => {
                let pins: Vec<WindowId> = self.wins.iter().filter(|(_, w)| matches!(w.kind, WinKind::Pin(_))).map(|(id, _)| *id).collect();
                for id in pins {
                    self.close_window(id);
                }
            }
            Cmd::ToggleTopMost => wins::toggle_topmost_foreground(),
            // "Auto capture...": the window (shown again if hidden).
            Cmd::ToggleAutoCapture => {
                if let Some(w) = self.dialog_window(Dialog::AutoCapture).and_then(|id| self.wins.get(&id)) {
                    w.window.set_visible(true);
                    w.window.set_minimized(false);
                    w.window.focus_window();
                } else {
                    self.open_dialog(el, Dialog::AutoCapture);
                }
            }
            Cmd::OpenMain => self.open_main(el),
            Cmd::EditTask(i) => self.open_task_settings(el, Some(i)),
            Cmd::Exit => {
                if std::mem::take(&mut self.options_unsaved) {
                    if let Err(e) = self.settings.save() {
                        log::error!("could not save settings: {e}");
                    }
                }
                el.exit()
            }
            Cmd::RestartAsAdmin => {
                RESTART.store(RESTART_ADMIN, std::sync::atomic::Ordering::SeqCst);
                self.run_cmd(el, Cmd::Exit);
            }
            Cmd::ToggleDelayOnce => {
                let on = !self.settings.app_doc().bool("ScreenshotDelayJustOnce");
                self.settings.app_mut().set("ScreenshotDelayJustOnce", on);
                self.settings_changed();
            }
            Cmd::TestUpload(which) => self.test_upload(which),
            Cmd::InstallDevBuild => self.check_updates(lx_core::update::Channel::Dev, true),
        }
    }

    /// Captures after menus have left the screen, plus the screenshot delay.
    fn schedule_capture(&mut self, cmd: Cmd, at_least: Duration) {
        let wait = Duration::from_secs_f32(self.settings.task().delay_s).max(at_least).max(Duration::from_millis(150));
        self.pending_delayed = Some((Delayed::Capture(cmd), Instant::now() + wait));
    }

    fn capture_now(&mut self, el: &ActiveEventLoop, cmd: Cmd) {
        if self.overlay.is_some() {
            return;
        }
        match cmd {
            Cmd::Capture(a) => self.run_action_now(el, a),
            Cmd::CaptureMonitor(i) => {
                if let Some(r) = self.gfx.as_ref().and_then(|g| g.monitors().get(i).map(|m| m.rect)) {
                    self.capture_direct(Some(r));
                }
            }
            Cmd::CaptureWindow(id) => match wins::list_windows().into_iter().find(|w| w.id == id) {
                Some(w) => {
                    self.window_capture = true;
                    let rect = self.window_capture_rect(w.id, w.rect);
                    self.capture_direct(Some(rect))
                }
                None => {
                    log::warn!("the window to capture has closed");
                    self.active_workflow = None;
                }
            },
            Cmd::PinRegion => {
                self.begin_region(el, Purpose::Pin);
                if self.overlay.is_none() && std::mem::take(&mut self.pin_start_region) {
                    // The region capture could not start: the Pin to screen window comes back.
                    self.dialogs.pinstart.busy = false;
                    self.dialogs.pinstart.error = crate::pinstart::NO_REGION.into();
                    if let Some(w) = self.dialog_window(Dialog::PinToScreen).and_then(|id| self.wins.get(&id)) {
                        w.window.set_visible(true);
                    }
                    self.fit_pin_start();
                }
            }
            Cmd::OcrRegion => self.begin_region(el, Purpose::Ocr),
            Cmd::QrScan => self.begin_region(el, Purpose::QrCode),
            Cmd::ScreenColorPicker => self.begin_region(el, Purpose::ColorPicker),
            Cmd::Ruler => self.open_ruler(el),
            Cmd::ScrollingCapture => {
                self.begin_region(el, Purpose::Scroll);
                if self.overlay.is_none() && self.pending_scroll.is_none() && std::mem::take(&mut self.scroll_selecting) {
                    // The selection could not start: the window comes back.
                    self.dialogs.scrollwin.status = Some(crate::scrollwin::Status::Cancelled);
                    self.scroll_restore();
                }
            }
            Cmd::RegionTransparent => self.begin_region(el, Purpose::Transparent),
            Cmd::CustomRegion => self.capture_custom_region(),
            Cmd::CustomWindow => self.capture_custom_window(el),
            other => self.run_cmd(el, other),
        }
    }

    /// Saves settings and refreshes everything that shows them.
    /// The default task's MouseHighlighterOptions.
    fn mouse_hl_options(&self) -> lx_core::mousehl::Options {
        self.settings.task_doc().get("ToolsSettings.MouseHighlighterOptions").map(lx_core::mousehl::Options::from_json).unwrap_or_default()
    }

    /// MouseHighlighterManager.ApplyState: runs while it is on by hand or for a recording.
    pub(super) fn set_mouse_highlighter(&mut self, manual: Option<bool>, recording: Option<bool>) {
        let before = (self.mh_manual, self.mh_recording);
        if let Some(m) = manual {
            self.mh_manual = m;
        }
        if let Some(r) = recording {
            self.mh_recording = r;
        }
        let want = self.mh_manual || self.mh_recording;
        if want && self.mouse_hl.is_none() {
            match os::mousehl::Highlighter::start(self.mouse_hl_options()) {
                Ok(h) => self.mouse_hl = Some(h),
                Err(e) => {
                    (self.mh_manual, self.mh_recording) = before;
                    log::error!("mouse highlighter: {e}");
                    self.boxes.ask(crate::boxes::Ask::message(format!("Could not start mouse highlighting. {e}"), "LawyerX", crate::msgbox::Icon::Error), crate::boxes::Then::Nothing);
                }
            }
        } else if !want {
            self.mouse_hl = None;
        }
        self.dialogs.mh_state = (self.mh_manual, self.mh_recording);
        self.redraw_dialogs();
    }

    /// WatchFolderManager.UpdateWatchFolders: the defaults' folders and every hotkey's, each
    /// watched while its task has WatchFolderEnabled. Restarted only when they change.
    fn update_watches(&mut self) {
        let mut wanted: Vec<(Option<usize>, serde_json::Value)> = Vec::new();
        let mut add = |row: Option<usize>, doc: &crate::tasksettings::TaskDoc| {
            if doc.bool("WatchFolderEnabled") {
                for f in crate::watchedit::folders(doc) {
                    wanted.push((row, f));
                }
            }
        };
        add(None, self.settings.task_doc());
        for (i, w) in self.settings.workflows.iter().enumerate() {
            add(Some(i), &w.task);
        }
        let sig = serde_json::to_string(&wanted.iter().map(|(r, f)| (r, f)).collect::<Vec<_>>()).unwrap_or_default();
        if sig == self.watch_sig {
            return;
        }
        self.watch_sig = sig;
        self.watches.clear();
        for (row, f) in wanted {
            let s = |k: &str| f.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
            let b = |k: &str| f.get(k).and_then(|v| v.as_bool()).unwrap_or(false);
            let folder = std::path::PathBuf::from(crate::pipeline::expand_folder_vars(&s("FolderPath")));
            if !folder.is_dir() {
                continue;
            }
            let proxy = self.proxy.clone();
            let move_file = b("MoveFilesToScreenshotsFolder");
            match os::watch::Watch::start(&folder, s("Filter"), b("IncludeSubdirectories"), move |p| {
                let _ = proxy.send_event(UserEvent::Watched(row, p, move_file));
            }) {
                Some(w) => self.watches.push(w),
                None => log::warn!("could not watch {}", folder.display()),
            }
        }
        log::info!("watching {} folder(s)", self.watches.len());
    }

    /// A watched folder's new file: moved to the screenshots folder when asked, then uploaded
    /// (WatchFolderManager.AddWatchFolder's trigger).
    fn watched_file(&mut self, row: Option<usize>, path: std::path::PathBuf, move_file: bool) {
        let mut dest = path.clone();
        if move_file {
            let w = row.and_then(|i| self.settings.workflows.get(i)).cloned();
            let view = self.settings.view_for(w.as_ref());
            let dir = view.screenshots_folder.clone().unwrap_or_else(|| self.settings.save_dir());
            let name = path.file_name().map(|n| n.to_owned()).unwrap_or_default();
            let mut target = dir.join(&name);
            // HandleExistsFile: a free name next to it.
            let stem = target.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let ext = target.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
            let mut n = 1;
            while target.exists() {
                target = dir.join(format!("{stem} ({n}){ext}"));
                n += 1;
            }
            let _ = std::fs::create_dir_all(&dir);
            let moved = std::fs::rename(&path, &target).is_ok() || (std::fs::copy(&path, &target).is_ok() && std::fs::remove_file(&path).is_ok());
            if moved {
                dest = target;
            } else {
                log::warn!("could not move {} to the screenshots folder", path.display());
            }
        }
        log::info!("watch folder: {}", dest.display());
        self.upload_files(vec![dest]);
    }

    fn settings_changed(&mut self) {
        self.settings.sync_counter();
        wins::set_browser_path(self.settings.app_doc().str("BrowserPath"));
        self.upload_limits();
        if theme::set_full_scroll_bars(self.settings.app_doc().bool("ThemeOptions.AlwaysExpandScrollBars")) {
            for w in self.wins.values() {
                theme::apply_style(&w.egui, self.dark);
            }
        }
        let accent = crate::accent::apply(crate::accent::from_settings(self.settings.app_doc()));
        if let Some(t) = &self._tray {
            let white = self.settings.app_doc().bool("UseWhiteShareXIcon");
            if self.tray_white != white {
                self.tray_white = white;
                let _ = t.set_icon(tray_icon::Icon::from_rgba(self.tray_rgba(32), 32, 32).ok());
            }
        }
        if crate::spacing::apply(self.settings.app_doc()) | accent {
            for w in self.wins.values() {
                w.window.request_redraw();
            }
        }
        self.update_watches();
        if let Err(e) = self.settings.save() {
            log::error!("could not save settings: {e}");
        }
        // The tray icon follows its setting at once.
        if self.settings.app().show_tray && self._tray.is_none() {
            self.create_tray();
            self.pending_tray_menu = false;
        } else if !self.settings.app().show_tray {
            self._tray = None;
        }
        self.refresh_tray();
        self.redraw_main();
        self.redraw_dialogs();
    }

    fn owner_hwnd(&self) -> isize {
        self.wins.values().find(|w| matches!(w.kind, WinKind::Main | WinKind::Dialog(_)) && w.window.has_focus()).or_else(|| self.wins.values().find(|w| w.kind == WinKind::Main)).map(|w| hwnd_of(&w.window).0 as isize).unwrap_or(0)
    }

    /// "Upload file...": picks a file and sends it to the chosen destination.
    fn upload_file(&mut self, el: &ActiveEventLoop) {
        if !self.upload_allowed() {
            return;
        }
        if self.settings.upload_destination().is_none() {
            // Nowhere to upload to yet: show where to add a destination.
            self.open_dialog(el, Dialog::CustomUploaders);
            return;
        }
        let Some(path) = wins::pick_file(self.owner_hwnd(), "Upload file", "Images and videos", "*.png;*.jpg;*.jpeg;*.gif;*.bmp;*.webp;*.tif;*.tiff;*.mp4;*.webm") else { return };
        // To the custom uploader for its kind (image, text or file).
        self.upload_files(vec![path]);
    }

    /// Uploads a file from disk as its own bytes, with the toast and a history entry.
    fn upload_path(&mut self, dest: lx_core::upload::Destination, path: std::path::PathBuf) {
        // The file goes up as it is (a JPEG stays a JPEG); it is only decoded for the toast.
        let bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let picture = os::image::load(&path).ok();
        let video = matches!(crate::services::mime_for(&path), "video/mp4" | "video/webm");
        // Videos and unreadable images get a plain thumbnail, and no size in history.
        let (w, h) = picture.as_ref().map(|b| (b.width(), b.height())).unwrap_or((0, 0));
        let bitmap = Arc::new(picture.unwrap_or_else(|| lx_core::Bitmap::filled(320, 180, [40, 40, 40, 255])));
        let title = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        self.capture_seq += 1;
        let kind = if video { lx_core::history::MediaKind::Video } else if crate::services::mime_for(&path) == "image/gif" { lx_core::history::MediaKind::Gif } else { lx_core::history::MediaKind::Image };
        self.service(Job::AddFile { seq: self.capture_seq, path: path.clone(), kind, width: w, height: h, bytes, thumb: bitmap.clone(), app: String::new(), title: title.clone(), remember: self.settings.app().history, upload: Some(dest), upload_name: self.file_upload_name(&path) });
        self.pending_upload = true;
        let rect = Rect::new(0, 0, bitmap.width() as i32, bitmap.height() as i32);
        self.pending_toast = Some((Capture { bitmap, rect, app: String::new(), title }, false));
        let _ = self.proxy.send_event(UserEvent::Wake);    }

    /// Text goes up as a text file, as ShareX's UploadManager.UploadText.
    fn upload_text(&mut self, dest: lx_core::upload::Destination, text: String, title: &str) {
        // AdvancedSettings.TextFileExtension.
        let ext = self.settings.task_doc().str("AdvancedSettings.TextFileExtension").trim().trim_start_matches('.').to_string();
        let ext = if ext.is_empty() { "txt".to_string() } else { ext };
        self.upload_text_as(dest, text, title, &ext);
    }

    /// UploadManager.ProcessTextUpload: a copied link is uploaded from (its contents),
    /// shortened or shared when the task says so; a copied folder path is indexed; other text
    /// goes up as text, through the custom text format.
    pub(super) fn process_text_upload(&mut self, text: String, fallback: lx_core::upload::Destination) {
        let doc = self.settings.task_doc();
        let url = text.trim().to_string();
        if crate::shortenurl::is_valid_url(&url) {
            if doc.bool("UploadSettings.ClipboardUploadURLContents") {
                return self.download_upload(url);
            }
            if doc.bool("UploadSettings.ClipboardUploadShortenURL") {
                return self.shorten(url);
            }
            if doc.bool("UploadSettings.ClipboardUploadShareURL") {
                return self.share_url(url);
            }
        }
        if doc.bool("UploadSettings.ClipboardUploadAutoIndexFolder") && text.chars().count() <= 260 && std::path::Path::new(text.trim()).is_dir() {
            let opts = crate::dirindex::options(doc, self.settings.app_doc().bool("BinaryUnits"));
            let index = crate::dirindex::index(text.trim(), &opts);
            if !index.is_empty() {
                self.upload_text_as(fallback, index, "Directory index", opts.output.ext());
            }
            return;
        }
        let text = custom_text(doc.str("AdvancedSettings.TextCustom"), doc.bool("AdvancedSettings.TextCustomEncodeInput"), text);
        let dest = crate::customuploaders::destination_for(&self.settings, crate::customuploaders::Type::Text).cloned().unwrap_or(fallback);
        self.upload_text(dest, text, "Clipboard text");
    }

    /// Text goes up as a file with this extension (the Directory indexer's index).
    fn upload_text_as(&mut self, dest: lx_core::upload::Destination, text: String, title: &str, ext: &str) {
        if !self.upload_allowed() {
            return;
        }
        self.clear_clipboard_for_upload();
        self.capture_seq += 1;
        let v = self.capture_view();
        let name = crate::pipeline::name_with(&v.name_pattern, crate::clock::Local::now(), "", "", ext, &crate::settings::name_opts(&v));
        // TextTaskSaveAsFile: the text is kept in the screenshots folder too.
        if self.settings.task_doc().bool("AdvancedSettings.TextTaskSaveAsFile") {
            let dir = v.screenshots_folder.clone().unwrap_or_else(|| self.settings.save_dir());
            let path = crate::pipeline::unique_path(&dir, &name);
            if let Err(e) = std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&path, text.as_bytes())) {
                log::warn!("could not save the text: {e}");
            } else {
                self.dialogs.up.note_path(self.capture_seq, path);
            }
        }
        let mime = match ext {
            "html" => "text/html; charset=utf-8",
            "xml" => "application/xml; charset=utf-8",
            "json" => "application/json; charset=utf-8",
            _ => "text/plain; charset=utf-8",
        };
        self.service(Job::UploadBytes { seq: self.capture_seq, name, mime, bytes: text.into_bytes(), dest });
        let blank = Capture { bitmap: Arc::new(lx_core::Bitmap::filled(180, 100, [32, 32, 32, 255])), rect: Rect::new(0, 0, 180, 100), app: String::new(), title: title.into() };
        self.pending_upload = true;
        self.pending_toast = Some((blank, false));
        let _ = self.proxy.send_event(UserEvent::Wake);
    }

    /// "Upload from clipboard": files copied in Explorer go up as they are; an image is
    /// uploaded in the chosen format; text goes up as a text file.
    fn upload_clipboard(&mut self, el: &ActiveEventLoop) {
        if !self.upload_allowed() {
            return;
        }
        let Some(dest) = self.settings.upload_destination().cloned() else {
            self.open_dialog(el, Dialog::CustomUploaders);
            return;
        };
        let files = os::clipboard::get_files();
        if !files.is_empty() {
            // As ShareX's UploadFile(string[]): every file, by its kind, confirmed above ten.
            self.upload_files(files);
            return;
        }
        match os::clipboard::get_image() {
            // UploadManager.ProcessImageUpload: through the after capture tasks when asked.
            Some(bitmap) if self.settings.task_doc().bool("AdvancedSettings.ProcessImagesDuringClipboardUpload") => self.process_image(Arc::new(bitmap), "Clipboard".into()),
            Some(bitmap) => {
                let rect = Rect::new(0, 0, bitmap.width() as i32, bitmap.height() as i32);
                let capture = Capture { bitmap: Arc::new(bitmap), rect, app: String::new(), title: "Clipboard".into() };
                self.capture_seq += 1;
                let save_dir = self.settings.task().save.then(|| self.settings.save_dir());
                self.service(Job::Add { seq: self.capture_seq, capture: capture.clone(), save_dir, clipboard_generation: None, remember: self.settings.app().history, index_text: self.settings.app().index_text, upload: Some(dest), format: self.settings.save_format(), actions: Vec::new(), save_as: None });
                self.pending_upload = true;
                self.pending_toast = Some((capture, false));
                let _ = self.proxy.send_event(UserEvent::Wake);
            }
            None => match os::clipboard::get_text().filter(|t| !t.trim().is_empty()) {
                // As ShareX: text goes up as a text file.
                Some(text) => self.process_text_upload(text, dest),
                None => self.show_notice(el, "The clipboard has nothing to upload".into()),
            },
        }
    }

    /// Edit, upload or pin a file named on the command line (Explorer's right-click menu).
    fn file_command(&mut self, el: &ActiveEventLoop, code: u32, path: std::path::PathBuf) {
        // Network paths are not followed (that alone would contact the server).
        if path.to_string_lossy().starts_with(r"\\") {
            log::warn!("network paths are not opened: {}", path.display());
            return;
        }
        // UploadManager.UploadFile: a folder uploads every file in it.
        if code == command::UPLOAD_FILE && path.is_dir() {
            let mut files = Vec::new();
            let mut stack = vec![path];
            while let Some(d) = stack.pop() {
                for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
                    let p = e.path();
                    if p.is_dir() {
                        stack.push(p);
                    } else {
                        files.push(p);
                    }
                }
            }
            files.sort();
            match self.settings.upload_destination() {
                Some(_) if !files.is_empty() => self.upload_files(files),
                Some(_) => {}
                None => self.open_dialog(el, Dialog::CustomUploaders),
            }
            return;
        }
        if !path.is_file() {
            log::warn!("no such file: {}", path.display());
            self.show_notice(el, format!("File not found: {}", path.display()));
            return;
        }
        if code == command::IMAGE_EFFECT {
            if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("sxie")) {
                self.effects_cmd(el, crate::fxwin::FxCmd::Import(path));
            }
            return;
        }
        if code == command::UPLOAD_FILE {
            // Any file, as ShareX: images to the image uploader, text and other files to theirs.
            match self.settings.upload_destination() {
                Some(_) => self.upload_files(vec![path]),
                None => self.open_dialog(el, Dialog::CustomUploaders),
            }
            return;
        }
        match os::image::load(&path) {
            Ok(bitmap) => {
                let pin = code == command::PIN_FILE;
                let rect = if pin { Rect::new(i32::MIN, i32::MIN, bitmap.width() as i32, bitmap.height() as i32) } else { Rect::new(0, 0, bitmap.width() as i32, bitmap.height() as i32) };
                let title = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let capture = Capture { bitmap: Arc::new(bitmap), rect, app: String::new(), title };
                if pin {
                    self.open_pin(el, capture, None);
                } else {
                    self.open_editor(el, &capture);
                }
            }
            Err(e) => log::warn!("could not open {}: {e}", path.display()),
        }
    }

    /// "Image editor..." and "Pin image file to screen...".
    fn open_image_file(&mut self, el: &ActiveEventLoop, pin: bool) {
        let title = if pin { "Pin image file to screen" } else { "Open image in editor" };
        let Some(path) = wins::pick_file(self.owner_hwnd(), title, "Images", "*.png;*.jpg;*.jpeg;*.gif;*.bmp;*.webp") else { return };
        match os::image::load(&path) {
            Ok(bitmap) => {
                let rect = if pin { Rect::new(i32::MIN, i32::MIN, bitmap.width() as i32, bitmap.height() as i32) } else { Rect::new(0, 0, bitmap.width() as i32, bitmap.height() as i32) };
                let title = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let capture = Capture { bitmap: Arc::new(bitmap), rect, app: String::new(), title };
                if pin {
                    self.open_pin(el, capture, None);
                } else {
                    self.open_editor(el, &capture);
                }
            }
            Err(e) => log::warn!("could not open {}: {e}", path.display()),
        }
    }
    // ---- rendering ----

    fn render(&mut self, id: WindowId) {
        let Some(win) = self.wins.get_mut(&id) else { return };
        let raw = win.input.take_egui_input(&win.window);
        let mut fx = overlay::Effects::default();
        let mut outcome = None;
        let mut toast_action = None;
        let mut recbar_action = None;
        let mut setup_action = None;
        let mut pin_actions = Vec::new();
        let mut ruler_out = (Vec::new(), false);
        let mut atb_out: Option<(Option<crate::actionsbar::BarAction>, f32)> = None;
        let kind = win.kind.clone();
        let recbar_view = if kind == WinKind::RecBar { self.recbar_view() } else { None };
        let frame_info = if kind == WinKind::RecFrame { self.scroll_frame_info(id).or_else(|| self.record_frame_info(id)) } else { None };
        let Some(win) = self.wins.get_mut(&id) else { return };
        let t_frame = Instant::now();
        let mut output = match &kind {
            WinKind::Overlay(_) => {
                // Colour readout: one pixel from the GPU, only when the pointer has moved.
                if let (Some(ov), Some(gfx)) = (self.overlay.as_mut().filter(|ov| ov.session.wants_pixel()), self.gfx.as_ref()) {
                    let at = ov.session.cursor;
                    if ov.session.pixel.map(|(p, _)| p) != Some(at) {
                        ov.session.pixel = ov.frames.iter().find(|(_, f)| f.monitor.rect.contains(at)).and_then(|(_, f)| f.read(gfx, Rect::new(at.x - f.monitor.rect.x, at.y - f.monitor.rect.y, 1, 1)).ok()).filter(|b| b.width() == 1).map(|b| (at, b.pixel(0, 0)));
                    }
                }
                let mut session = self.overlay.as_mut().map(|o| &mut o.session);
                let monitor = win.monitor.clone();
                let tex = win.frame_tex;
                let out = win.egui.run_ui(raw, |ui| {
                    if let (Some(s), Some(m)) = (session.as_deref_mut(), monitor.as_ref()) {
                        overlay::draw(ui, s, m, tex, &mut fx);
                    }
                });
                if let Some(ov) = self.overlay.as_mut() {
                    outcome = ov.session.outcome.take();
                    if ov.session.wants_pixel() && ov.session.pixel.map(|(p, _)| p) != Some(ov.session.cursor) {
                        // The pointer moved during this frame; draw once more with its colour.
                        win.window.request_redraw();
                    }
                }
                out
            }
            WinKind::Main => {
                let painter = &self.painters[win.device];
                let surface = &mut win.surface;
                let mut main = self.main.as_mut();
                let settings = &self.settings;
                let monitors = self.gfx.as_ref().map(|g| g.monitors()).unwrap_or_default();
                let dark = self.dark;
                let maximized = win.window.is_maximized();
                win.egui.run_ui(raw, |ui| {
                    if let Some(m) = main.as_deref_mut() {
                        m.maximized = maximized;
                        let mut gpu = Gpu { painter, surface: &mut *surface };
                        m.ui(ui, &mut gpu, settings, &monitors, dark);
                    }
                })
            }
            WinKind::Dialog(d) => {
                let painter = &self.painters[win.device];
                let surface = &mut win.surface;
                if *d == Dialog::AutoCapture {
                    let now = Instant::now();
                    self.dialogs.auto_running = self.auto_run.map(|(delay, _, from)| crate::autocapture::Running { delay, left: from.map(|f| delay.saturating_sub(now.duration_since(f))).unwrap_or(delay) });
                    self.dialogs.auto_total = self.auto_count;
                    self.dialogs.desktop = self.gfx.as_ref().map(|g| g.virtual_desktop()).unwrap_or_default();
                }
                let dialogs = &mut self.dialogs;
                let settings = &mut self.settings;
                let dark = self.dark;
                let d = *d;
                let out = win.egui.run_ui(raw, |ui| {
                    let mut gpu = Gpu { painter, surface: &mut *surface };
                    dialogs.ui(d, ui, &mut gpu, settings, dark);
                });
                // The image effects window shows its last result's size and time.
                if let Dialog::Effects(x) = d {
                    if let Some(title) = self.dialogs.fx.title_change(x) {
                        win.window.set_title(&title);
                    }
                }
                // ShareX's "History (N items)" title follows the filter.
                if d == Dialog::History {
                    let title = self.dialogs.historywin.title();
                    if self.dialogs.history_title != title {
                        win.window.set_title(&title);
                        self.dialogs.history_title = title;
                    }
                }
                if let Dialog::Utility(t) = d {
                    if let Some(title) = self.dialogs.utility.title_change(t) {
                        win.window.set_title(&title);
                    }
                }
                let (title, fullscreen) = self.dialogs.video.window_change(d);
                if let Some(title) = title {
                    win.window.set_title(&title);
                }
                if let Some(on) = fullscreen {
                    win.window.set_fullscreen(on.then_some(winit::window::Fullscreen::Borderless(None)));
                }
                if d == Dialog::ImageHistory {
                    let title = self.dialogs.imagehistorywin.title();
                    if self.dialogs.image_history_title != title {
                        win.window.set_title(&title);
                        self.dialogs.image_history_title = title;
                    }
                }
                out
            }
            WinKind::Palette => {
                let painter = &self.painters[win.device];
                let surface = &mut win.surface;
                let palette = &mut self.palette;
                let settings = &self.settings;
                let dark = self.dark;
                win.egui.run_ui(raw, |ui| {
                    let mut gpu = Gpu { painter, surface: &mut *surface };
                    palette.ui(ui, &mut gpu, settings, dark);
                })
            }
            WinKind::Ruler(i) => {
                let painter = &self.painters[win.device];
                let surface = &mut win.surface;
                let mut session = self.ruler.as_mut();
                let dark = self.dark;
                let i = *i;
                win.egui.run_ui(raw, |ui| {
                    if let Some(s) = session.as_deref_mut() {
                        let mut gpu = Gpu { painter, surface: &mut *surface };
                        ruler_out = s.ui(i, ui, &mut gpu, dark);
                    }
                })
            }
            WinKind::RecFrame => win.egui.run_ui(raw, |ui| {
                if let Some((strip, origin, accent)) = frame_info {
                    recbar::paint_frame(ui, strip, origin, accent);
                }
            }),
            WinKind::RecSetup => {
                let dark = self.dark;
                let mut state = self.rec_setup.as_mut();
                win.egui.run_ui(raw, |ui| {
                    if let Some(s) = state.as_deref_mut() {
                        setup_action = s.ui.ui(ui, dark);
                    }
                })
            }
            WinKind::Pin(pid) => {
                let painter = &self.painters[win.device];
                let surface = &mut win.surface;
                let mut state = self.pins.get_mut(pid);
                let dark = self.dark;
                win.egui.run_ui(raw, |ui| {
                    if let Some(pin) = state.as_deref_mut() {
                        let mut gpu = Gpu { painter, surface: &mut *surface };
                        pin_actions = pin.ui(ui, &mut gpu, dark);
                    }
                })
            }
            WinKind::RecBar => {
                let view = recbar_view;
                win.egui.run_ui(raw, |ui| {
                    if let Some(v) = &view {
                        recbar_action = recbar::ui(ui, v);
                    }
                })
            }
            WinKind::Toast => {
                let painter = &self.painters[win.device];
                let surface = &mut win.surface;
                let mut state = self.toast.as_mut();
                win.egui.run_ui(raw, |ui| {
                    if let Some(t) = state.as_deref_mut() {
                        let mut gpu = Gpu { painter, surface: &mut *surface };
                        if let Some(a) = toast::ui(ui, t, &mut gpu) {
                            toast_action = Some(a);
                        }
                    }
                })
            }
            WinKind::QuickTask => {
                let dark = self.dark;
                let mut state = self.tools.quick.iter_mut().find(|q| q.win == Some(id));
                win.egui.run_ui(raw, |ui| {
                    if let Some(q) = state.as_deref_mut() {
                        q.size = Some(q.menu.size(ui.ctx()));
                        q.menu.ui(ui, dark);
                    }
                })
            }
            WinKind::ActionsBar => {
                let items = crate::actionsbar::items(self.settings.app_doc());
                let locked = self.settings.app_doc().bool("ActionsToolbarLockPosition");
                let view = crate::actionsbar::BarView { items: &items, locked, dark: self.dark, drop_hover: self.atb_drop };
                win.egui.run_ui(raw, |ui| {
                    atb_out = Some(crate::actionsbar::ui(ui, &view));
                })
            }
            WinKind::AfterCapture(aid) => {
                let painter = &self.painters[win.device];
                let surface = &mut win.surface;
                let mut state = self.afters.get_mut(aid);
                let dark = self.dark;
                win.egui.run_ui(raw, |ui| {
                    if let Some(a) = state.as_deref_mut() {
                        if a.ui.tex.is_none() {
                            if let Some(b) = a.ui.bitmap.clone() {
                                let mut gpu = Gpu { painter, surface: &mut *surface };
                                a.ui.tex = gpu.upload(&b.thumbnail(1600, 1200), false);
                            }
                        }
                        a.ui.ui(ui, dark);
                    }
                })
            }
            WinKind::Box(bid) => {
                let painter = &self.painters[win.device];
                let surface = &mut win.surface;
                let (boxes, dark, bid) = (&mut self.boxes, self.dark, *bid);
                win.egui.run_ui(raw, |ui| {
                    let mut gpu = Gpu { painter, surface: &mut *surface };
                    boxes.ui(bid, ui, &mut gpu, dark);
                })
            }
            WinKind::Editor(eid) => {
                let painter = &self.painters[win.device];
                let surface = &mut win.surface;
                let mut editor = self.editors.get_mut(eid);
                if let Some(ed) = editor.as_deref_mut() {
                    ed.window_origin = win.window.inner_position().ok().map(|p| (p.x, p.y));
                }
                win.egui.run_ui(raw, |ui| {
                    if let Some(ed) = editor.as_deref_mut() {
                        let mut gpu = Gpu { painter, surface: &mut *surface };
                        ed.ui(ui, &mut gpu);
                    }
                })
            }
        };
        win.input.handle_platform_output(&win.window, std::mem::take(&mut output.platform_output));
        let ppp = output.pixels_per_point;
        let prims = win.egui.tessellate(std::mem::take(&mut output.shapes), ppp);
        let size = win.window.inner_size();
        let is_overlay = matches!(kind, WinKind::Overlay(_));
        let bg = theme::Palette::of(self.dark).bg0;
        let clear = if kind == WinKind::RecFrame { [20.0 / 255.0, 20.0 / 255.0, 20.0 / 255.0, 1.0] } else if is_overlay { [0.0, 0.0, 0.0, 1.0] } else { [bg.r() as f32 / 255.0, bg.g() as f32 / 255.0, bg.b() as f32 / 255.0, 1.0] };
        let painter = &mut self.painters[win.device];
        let _ = painter.resize(&mut win.surface, size.width, size.height);
        if let Err(e) = painter.paint(&mut win.surface, clear, ppp, &prims, &mut output.textures_delta) {
            log::error!("paint failed: {e}");
        }
        // Ordinary windows pace themselves to the display; the overlay never waits.
        painter.present(&mut win.surface, !is_overlay);
        win.last_present = Instant::now();
        if is_overlay {
            if let Some(ov) = self.overlay.as_mut() {
                let took = t_frame.elapsed();
                ov.frames_drawn += 1;
                ov.draw_total += took;
                ov.draw_max = ov.draw_max.max(took);
            }
        }
        // The card's timer is its deadline; a redraw must not cancel it.
        win.repaint_at = match kind {
            // The recording clock ticks; a quarter second keeps it current at no real cost.
            // The timer shows hundredths (ShareX refreshes it every 50 ms).
            WinKind::RecBar => Some(Instant::now() + Duration::from_millis(50)),
            _ => None,
        };

        if let Some((dx, dy)) = fx.nudge {
            let p = wins::cursor_pos();
            wins::set_cursor_pos(lx_core::Point::new(p.x + dx, p.y + dy));
        }

        // A change made through this window must show on the other monitors too.
        if let Some(ov) = self.overlay.as_mut() {
            if ov.session.revision != ov.seen_revision {
                ov.seen_revision = ov.session.revision;
                for (other, w) in &self.wins {
                    if *other != id && matches!(w.kind, WinKind::Overlay(_)) {
                        w.window.request_redraw();
                    }
                }
            }
        }
        if let Some(outcome) = outcome {
            self.finish_overlay(outcome);
        }
        if let WinKind::Editor(eid) = kind {
            self.editor_requests(id, eid);
        }
        if let Some(action) = toast_action {
            self.toast_action(action);
        }
        if let Some(action) = recbar_action {
            self.recbar_action(action);
        }
        if kind == WinKind::QuickTask {
            self.quick_task_frame(id);
        }
        if let WinKind::AfterCapture(aid) = kind {
            if let Some(b) = self.afters.get_mut(&aid).and_then(|a| if std::mem::take(&mut a.ui.show_image) { a.ui.bitmap.clone() } else { None }) {
                if let Some(v) = crate::imageviewer::ImageViewer::bitmap(b, None) {
                    self.boxes.show(crate::boxes::Kind::Viewer(v), crate::boxes::Then::Nothing);
                }
            }
            if self.afters.get(&aid).is_some_and(|a| a.ui.result.is_some()) {
                self.after_capture_done(id, aid);
                return;
            }
        }
        if let (WinKind::ActionsBar, Some((action, width))) = (&kind, atb_out) {
            self.actions_bar_after_frame(id, action, width);
        }
        if kind == WinKind::RecSetup {
            self.setup_after_frame(id, setup_action);
        }
        if let WinKind::Pin(pid) = &kind {
            for action in pin_actions {
                self.pin_action(id, *pid, action);
            }
        }
        if matches!(kind, WinKind::Ruler(_)) {
            let (actions, changed) = ruler_out;
            if changed {
                for w in self.wins.values().filter(|w| matches!(w.kind, WinKind::Ruler(_))) {
                    w.window.request_redraw();
                }
            }
            for a in actions {
                match a {
                    crate::ruler::RulerAction::CopyText(t) => {
                        os::clipboard::set_text(&t);
                    }
                    crate::ruler::RulerAction::Close => self.close_ruler(),
                }
            }
        }
        if let WinKind::Box(bid) = kind {
            self.box_after_frame(id, bid);
            return;
        }
        if kind == WinKind::Main {
            let requests = self.main.as_mut().map(|m| std::mem::take(&mut m.requests)).unwrap_or_default();
            self.handle_requests(requests, true);
        }
        if matches!(kind, WinKind::Dialog(_)) {
            let requests = std::mem::take(&mut self.dialogs.requests);
            self.handle_requests(requests, false);
        }
        if kind == WinKind::Palette {
            self.palette_requests();
        }
    }

    // ---- toast notification (ShareX's NotificationWindow) ----

    fn toast_window(&self) -> Option<WindowId> {
        self.wins.iter().find(|(_, w)| w.kind == WinKind::Toast).map(|(id, _)| *id)
    }

    /// The default task's toast settings (for messages, as ShareX's ShowNotificationTip).
    fn default_toast_config(&self) -> toast::ToastConfig {
        self.settings.task().toast.clone()
    }

    /// The toast for a finished capture, with that task's settings.
    fn show_toast(&mut self, el: &ActiveEventLoop, capture: Capture, copied: bool) -> bool {
        self.show_toast_with(el, capture, copied, |_| {})
    }

    /// Shows a capture's toast after `fill` sets its details; false when it did not show.
    fn show_toast_with(&mut self, el: &ActiveEventLoop, capture: Capture, copied: bool, fill: impl FnOnce(&mut Toast)) -> bool {
        let config = self.toast_config.take().unwrap_or_else(|| self.default_toast_config());
        if config.off_on_fullscreen && wins::foreground_is_fullscreen() {
            self.pending_upload = false;
            return false;
        }
        let mut t = Toast::new(Some(capture), config, self.capture_seq);
        t.copied = copied;
        t.uploading = std::mem::take(&mut self.pending_upload);
        fill(&mut t);
        let seq = t.seq;
        self.present_toast(el, t);
        self.toast.as_ref().is_some_and(|t| t.seq == seq)
    }

    /// A message card (no image).
    fn show_message_toast(&mut self, el: &ActiveEventLoop, title: &str, message: String, duration: Option<f32>) {
        let mut config = self.default_toast_config();
        if let Some(d) = duration {
            config.duration = d;
        }
        // ShowNotificationTip sets no click actions; no capture reply may match it.
        config.left = toast::ClickAction::CloseNotification;
        config.right = toast::ClickAction::CloseNotification;
        config.middle = toast::ClickAction::CloseNotification;
        let mut t = Toast::new(None, config, u64::MAX);
        t.title = title.into();
        t.message = Some(message);
        self.present_toast(el, t);
    }

    /// A message in the toast.
    fn show_notice(&mut self, el: &ActiveEventLoop, msg: String) {
        self.show_message_toast(el, "LawyerX", msg, None);
    }

    /// A failed task (TaskManager.cs:239-243): its error for 5 seconds, unless full screen.
    fn show_error_toast(&mut self, el: &ActiveEventLoop, msg: String) {
        // A toast still waiting on this upload or save must not stay held open.
        if let Some(t) = self.toast.as_mut() {
            t.uploading = false;
        }
        let config = self.default_toast_config();
        if !self.settings.task().show_card || (config.off_on_fullscreen && wins::foreground_is_fullscreen()) {
            return;
        }
        self.show_message_toast(el, "LawyerX - Error", msg, Some(5.0));
    }

    /// Copies text read from an area and shows the area with that text (or why there was none).
    fn show_text_toast(&mut self, el: &ActiveEventLoop, capture: Capture, result: Result<String, String>) {
        match result {
            Ok(text) => {
                let copied = os::clipboard::set_text(&text);
                self.capture_seq += 1;
                let shown = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("  ·  ");
                self.show_toast_with(el, capture, false, |t| {
                    t.link = Some(shown);
                    t.link_copied = copied;
                });
            }
            Err(e) => self.show_error_toast(el, e),
        }
    }

    /// Shows a toast, reusing the one window (NW.cs:132-149: no queue, no stacking).
    fn present_toast(&mut self, el: &ActiveEventLoop, mut t: Toast) {
        if !t.config.shows() || (t.capture.is_none() && t.text().trim().is_empty() && t.title.trim().is_empty()) {
            return;
        }
        let Some(gfx) = self.gfx.as_ref() else { return };
        let monitors = gfx.monitors();
        let primary = monitors.iter().find(|m| m.primary).or(monitors.first()).cloned();
        let m = match &t.config.monitor {
            toast::MonitorChoice::Active => {
                let c = wins::cursor_pos();
                monitors.iter().find(|m| m.rect.contains(c)).cloned().or(primary)
            }
            toast::MonitorChoice::Primary => primary,
            toast::MonitorChoice::Specific(name) => monitors.iter().find(|m| m.id.eq_ignore_ascii_case(name)).cloned().or(primary),
        };
        let Some(m) = m else { return };
        let device = gfx.device_index_for_monitor(&m.id);
        let image = t.capture.as_ref().map(|c| (c.bitmap.width(), c.bitmap.height()));
        let (tw, th) = toast::card_size(image, &t.config, None);
        let size = PhysicalSize::new((tw * m.scale).round().max(1.0) as u32, (th * m.scale).round().max(1.0) as u32);
        let work = wins::work_area_at(m.rect.center()).and_then(|w| w.intersect(&m.rect)).unwrap_or(m.rect);
        let (x, y) = toast::place(work, (size.width as i32, size.height as i32), t.config.placement);
        let pos = PhysicalPosition::new(x, y);

        // Reuse the window when it is on the right GPU; otherwise rebuild it there.
        let mut id = self.toast_window();
        if let Some(existing) = id {
            if self.wins.get(&existing).map(|w| w.device != device).unwrap_or(true) {
                self.close_window(existing);
                id = None;
            }
        }
        let id = match id {
            Some(id) => id,
            None => {
                let attrs = Window::default_attributes()
                    .with_title("LawyerX notification")
                    .with_decorations(false)
                    .with_resizable(false)
                    .with_visible(false)
                    .with_active(false)
                    .with_position(pos)
                    .with_inner_size(size)
                    .with_window_level(WindowLevel::AlwaysOnTop)
                    .with_skip_taskbar(true)
                    .with_undecorated_shadow(true)
                    .with_corner_preference(CornerPreference::RoundSmall);
                let window = match el.create_window(attrs) {
                    Ok(w) => Arc::new(w),
                    Err(e) => {
                        log::error!("could not create the toast: {e}");
                        return;
                    }
                };
                let hwnd = hwnd_of(&window);
                wins::make_floating(hwnd.0 as isize, std::env::var_os("LAWYERX_TEST_CAPTURABLE").is_none());
                let surface = match self.painters[device].create_surface(hwnd, size.width, size.height) {
                    Ok(s) => s,
                    Err(e) => {
                        log::error!("could not create the toast surface: {e}");
                        return;
                    }
                };
                let id = window.id();
                let (egui, input) = self.new_egui(&window, id, crate::gfx::ATLAS_UI);
                self.wins.insert(id, Win { window, kind: WinKind::Toast, egui, input, surface, device, repaint_at: None, last_present: Instant::now(), frame_tex: None, monitor: Some(m.clone()) });
                id
            }
        };
        // The old content and image go; timers and opacity start over.
        if let (Some(old), Some(win)) = (self.toast.take(), self.wins.get_mut(&id)) {
            if let Some(tex) = old.tex {
                win.surface.free_texture(tex);
            }
        }
        t.shown_at = Instant::now();
        t.hovered = false;
        self.toast = Some(t);
        if let Some(win) = self.wins.get_mut(&id) {
            wins::set_window_alpha(hwnd_of(&win.window).0 as isize, 1.0);
            win.window.set_outer_position(pos);
            let _ = win.window.request_inner_size(size);
        }
        self.render(id);
        // A text card knows its height once its text is laid out.
        if let Some((ww, wh)) = self.toast.as_ref().and_then(|t| t.want) {
            if (ww - tw).abs() > 0.5 || (wh - th).abs() > 0.5 {
                let size = PhysicalSize::new((ww * m.scale).round().max(1.0) as u32, (wh * m.scale).round().max(1.0) as u32);
                let (x, y) = toast::place(work, (size.width as i32, size.height as i32), self.toast.as_ref().map(|t| t.config.placement).unwrap_or(toast::Placement::BottomRight));
                if let Some(win) = self.wins.get_mut(&id) {
                    win.window.set_outer_position(PhysicalPosition::new(x, y));
                    let _ = win.window.request_inner_size(size);
                }
                self.render(id);
            }
        }
        if let Some(win) = self.wins.get_mut(&id) {
            wins::show_no_activate(hwnd_of(&win.window).0 as isize);
            win.window.request_redraw();
        }
        self.toast_next = Some(Instant::now());
    }

    fn redraw_toast(&self) {
        if let Some(w) = self.toast_window().and_then(|id| self.wins.get(&id)) {
            w.window.request_redraw();
        }
    }

    fn hide_toast(&mut self) {
        self.toast_next = None;
        let Some(id) = self.toast_window() else { return };
        if let Some(win) = self.wins.get_mut(&id) {
            wins::hide_window(hwnd_of(&win.window).0 as isize);
            wins::set_window_alpha(hwnd_of(&win.window).0 as isize, 1.0);
            win.repaint_at = None;
            if let Some(tex) = self.toast.take().and_then(|t| t.tex) {
                win.surface.free_texture(tex);
            }
        }
        self.toast = None;
        if let Some(gfx) = self.gfx.as_ref() {
            gfx.release_unused();
        }
    }

    /// ToastWindowAutoHide: the toast goes when a screen capture or recording starts.
    fn auto_hide_toast(&mut self) {
        if self.toast.as_ref().is_some_and(|t| t.config.auto_hide) {
            self.hide_toast();
        }
    }

    fn toast_action(&mut self, action: toast::Action) {
        match action {
            toast::Action::DragOut => {
                let Some(t) = self.toast.as_ref() else { return };
                // Drop targets want a file. Use the saved one, or write a temporary copy.
                let path = t.file().cloned().filter(|p| p.is_file()).or_else(|| {
                    let c = t.capture.as_ref()?;
                    let dir = std::env::temp_dir().join("LawyerX");
                    let _ = std::fs::create_dir_all(&dir);
                    let path = dir.join(pipeline::file_name(crate::clock::Local::now()));
                    let png = lx_core::encode::png_bytes(&c.bitmap, lx_core::encode::PngEffort::Fast).ok()?;
                    std::fs::write(&path, png).ok().map(|_| path)
                });
                if let Some(path) = path {
                    if os::dragdrop::drag_file(&path) {
                        log::info!("file dropped into another application");
                    }
                }
                // The fade starts over once the pointer is away (toast_tick).
                if let Some(t) = self.toast.as_mut() {
                    t.fade_from = None;
                }
            }
            toast::Action::Run(a) => {
                // The window always closes first, then the action runs if it can.
                let Some(t) = self.toast.as_ref() else { return };
                let job = ToastJob::of(t, a);
                self.hide_toast();
                if let Some(job) = job {
                    self.run_toast_job(job);
                }
            }
            toast::Action::Button(a, dismiss) => {
                let Some(t) = self.toast.as_ref() else { return };
                let job = ToastJob::of(t, a);
                if dismiss {
                    self.hide_toast();
                }
                if let Some(job) = job {
                    self.run_toast_job(job);
                }
            }
        }
    }

    /// NW.cs:725-743: what each toast action does.
    fn run_toast_job(&mut self, job: ToastJob) {
        use toast::ClickAction as C;
        // The file when there is one (it may have changed since), else the image in memory.
        let image = || -> Option<Capture> {
            match job.file.as_ref() {
                Some(p) => {
                    let b = os::image::load(p).ok()?;
                    let rect = Rect::new(0, 0, b.width() as i32, b.height() as i32);
                    Some(Capture { bitmap: Arc::new(b), rect, app: String::new(), title: p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() })
                }
                None => job.capture.clone(),
            }
        };
        match job.action {
            C::CloseNotification => {}
            C::AnnotateImage => {
                if let Some(c) = image() {
                    self.pending_edit = Some(c);
                    let _ = self.proxy.send_event(UserEvent::Wake);
                }
            }
            C::CopyImageToClipboard => {
                if let Some(c) = image() {
                    os::clipboard::set_image(c.bitmap);
                }
            }
            C::PinToScreen => {
                if let Some(c) = image() {
                    self.pending_pin = Some(c);
                    let _ = self.proxy.send_event(UserEvent::Wake);
                }
            }
            C::Upload => match self.settings.upload_destination().cloned() {
                Some(dest) => match (&job.file, &job.capture) {
                    (Some(f), _) => self.upload_path(dest, f.clone()),
                    (None, Some(c)) => {
                        self.capture_seq += 1;
                        self.service(Job::Add { seq: self.capture_seq, capture: c.clone(), save_dir: None, clipboard_generation: None, remember: self.settings.app().history, index_text: self.settings.app().index_text, upload: Some(dest), format: self.settings.save_format(), actions: Vec::new(), save_as: None });
                        self.pending_upload = true;
                        self.pending_toast = Some((c.clone(), false));
                        let _ = self.proxy.send_event(UserEvent::Wake);
                    }
                    _ => {}
                },
                None => log::warn!("no upload destination is set"),
            },
            C::CopyFile => {
                if let Some(f) = &job.file {
                    os::clipboard::set_files(std::slice::from_ref(f));
                }
            }
            C::CopyFilePath => {
                if let Some(f) = &job.file {
                    os::clipboard::set_text(&f.to_string_lossy());
                }
            }
            C::OpenFile => {
                if let Some(f) = &job.file {
                    wins::shell_open(f);
                }
            }
            C::OpenFolder => {
                if let Some(f) = &job.file {
                    wins::reveal_in_folder(f);
                }
            }
            C::CopyUrl => match (&job.url, &job.file) {
                (Some(u), _) => {
                    os::clipboard::set_text(u);
                }
                (None, Some(f)) => {
                    os::clipboard::set_text(&f.to_string_lossy());
                }
                _ => {}
            },
            C::OpenUrl => match (&job.url, &job.file) {
                (Some(u), _) => wins::shell_open(std::path::Path::new(u)),
                (None, Some(f)) => wins::shell_open(f),
                _ => {}
            },
            C::DeleteFile => {
                // TaskHelpers.ConfirmFileDelete (a message box), then the Recycle Bin.
                if let Some(f) = job.file.clone() {
                    self.delete_file_asking(f);
                }
            }
        }
    }

    /// The toast's timers (NW.cs:162-196, 325-487), polled every 40 ms while it shows.
    fn toast_tick(&mut self) {
        let Some(id) = self.toast_window() else {
            self.toast_next = None;
            return;
        };
        let Some(win) = self.wins.get(&id) else { return };
        let hwnd = hwnd_of(&win.window).0 as isize;
        // Hover is the global cursor over the card, so it works without the window active.
        let over = match (win.window.outer_position(), win.window.outer_size()) {
            (Ok(p), s) => Rect::new(p.x, p.y, s.width as i32, s.height as i32).contains(wins::cursor_pos()),
            _ => false,
        };
        let now = Instant::now();
        let Some(t) = self.toast.as_mut() else {
            self.toast_next = None;
            return;
        };
        let changed = t.hovered != over;
        t.hovered = over;
        let was_fading = t.fade_from.is_some();
        match toast::step(t, now, over) {
            toast::Phase::Shown(at) => {
                if was_fading {
                    wins::set_window_alpha(hwnd, 1.0);
                }
                self.toast_next = Some(at.min(now + Duration::from_millis(40)));
            }
            toast::Phase::Fading(a) => {
                wins::set_window_alpha(hwnd, a);
                self.toast_next = Some(now + Duration::from_millis(16));
                if !was_fading {
                    // Present once more with the layered style on.
                    win.window.request_redraw();
                }
            }
            toast::Phase::Close => {
                self.hide_toast();
                return;
            }
        }
        if changed {
            win.window.request_redraw();
        }
    }

    // ---- pins ----

    /// ShareX's Measure window (RulerWindow): one screenshot of every monitor, measured in
    /// windows that show it (RW.cs:52-82).
    fn open_ruler(&mut self, el: &ActiveEventLoop) {
        if self.ruler.is_some() {
            if let Some(w) = self.wins.values().find(|w| matches!(w.kind, WinKind::Ruler(_))) {
                focus(&w.window);
                return;
            }
            self.ruler = None;
        }
        self.sync_painters();
        let Some(monitors) = self.gfx.as_ref().map(|g| g.monitors().to_vec()) else { return };
        if monitors.is_empty() {
            return;
        }
        let desktop = monitors.iter().skip(1).fold(monitors[0].rect, |a, m| {
            let (l, t) = (a.x.min(m.rect.x), a.y.min(m.rect.y));
            let (r, b) = ((a.x + a.w).max(m.rect.x + m.rect.w), (a.y + a.h).max(m.rect.y + m.rect.h));
            Rect::new(l, t, r - l, b - t)
        });
        let bitmap = match self.grab(desktop) {
            Some(Ok(b)) => b,
            Some(Err(e)) => {
                log::error!("Measure: the screen could not be read: {e}");
                return;
            }
            None => return,
        };
        self.ruler = Some(crate::ruler::Session::new(desktop, &bitmap, monitors.iter().map(|m| m.rect).collect()));
        let cursor = wins::cursor_pos();
        let mut first = None;
        for (i, m) in monitors.iter().enumerate() {
            let Some(device) = self.gfx.as_ref().map(|g| g.device_index_for_monitor(&m.id)) else { return };
            if device >= self.painters.len() {
                continue;
            }
            let attrs = Window::default_attributes()
                .with_title("LawyerX - Measure")
                .with_decorations(false)
                .with_resizable(false)
                .with_visible(false)
                .with_position(PhysicalPosition::new(m.rect.x, m.rect.y))
                .with_inner_size(PhysicalSize::new(m.rect.w as u32, m.rect.h as u32))
                .with_window_level(WindowLevel::AlwaysOnTop)
                .with_skip_taskbar(true)
                .with_undecorated_shadow(false)
                .with_corner_preference(CornerPreference::DoNotRound);
            let window = match el.create_window(attrs) {
                Ok(w) => Arc::new(w),
                Err(e) => {
                    log::error!("could not create a Measure window: {e}");
                    continue;
                }
            };
            os::wins::prepare_overlay_window(hwnd_of(&window).0 as isize);
            let surface = match self.painters[device].create_surface(hwnd_of(&window), m.rect.w as u32, m.rect.h as u32) {
                Ok(s) => s,
                Err(e) => {
                    log::error!("could not create a Measure surface: {e}");
                    continue;
                }
            };
            let id = window.id();
            let (egui, input) = self.new_egui(&window, id, crate::gfx::ATLAS_UI);
            self.wins.insert(id, Win { window, kind: WinKind::Ruler(i), egui, input, surface, device, repaint_at: None, last_present: Instant::now(), frame_tex: None, monitor: Some(m.clone()) });
            self.render(id);
            if let Some(w) = self.wins.get(&id) {
                w.window.set_visible(true);
            }
            if m.rect.contains(cursor) || first.is_none() {
                first = Some(id);
            }
        }
        if first.is_none() {
            self.ruler = None;
            return;
        }
        if let Some(w) = first.and_then(|id| self.wins.get(&id)) {
            if std::env::var_os("LAWYERX_TEST_NOFOCUS").is_none() {
                focus(&w.window);
            }
        }
        log::info!("Measure opened over {}x{}", desktop.w, desktop.h);
    }

    fn close_ruler(&mut self) {
        let ids: Vec<WindowId> = self.wins.iter().filter(|(_, w)| matches!(w.kind, WinKind::Ruler(_))).map(|(id, _)| *id).collect();
        for id in ids {
            self.close_window(id);
        }
        self.ruler = None;
    }

    /// The hotkey row whose own Tools settings hold the pin options, else the defaults
    /// (ShareX's ToolsSettingsReference.PinToScreenOptions).
    /// A hotkey row by name.
    fn row_named(&self, name: Option<&str>) -> Option<usize> {
        let name = name?;
        self.settings.workflows.iter().position(|w| w.name == name)
    }

    /// The row's name, for keeping it across reorders.
    fn row_name(&self, i: Option<usize>) -> Option<String> {
        i.and_then(|i| self.settings.workflows.get(i)).map(|w| w.name.clone())
    }

    /// The row keeps this section of its own (TaskSettings.UseDefault... off; a missing flag
    /// means the defaults, as the task settings read it).
    fn own_section(&self, i: usize, flag: &str) -> bool {
        self.settings.workflows.get(i).is_some_and(|w| w.custom() && w.task.get(flag).and_then(serde_json::Value::as_bool) == Some(false))
    }

    fn pin_options(&mut self) -> (pin::PinOptions, Option<String>) {
        let name = self.pin_row.take();
        let row = self.row_named(name.as_deref()).filter(|i| self.own_section(*i, "UseDefaultToolsSettings"));
        let v = match row {
            Some(i) => self.settings.workflows[i].task.get(pin::PATH).cloned(),
            None => self.settings.task_doc().get(pin::PATH).cloned(),
        };
        (pin::PinOptions::from_value(v.as_ref()), row.map(|i| self.settings.workflows[i].name.clone()))
    }

    /// Pins an image (ShareX's PinToScreenManager.Pin). `at` is where the image was on screen
    /// (a region pinned from the screen); without it the options' placement decides, in the
    /// working area of the screen under the pointer (PTW.cs:91-120).
    fn open_pin(&mut self, el: &ActiveEventLoop, capture: Capture, at: Option<lx_core::Point>) {
        let (options, owner) = self.pin_options();
        let Some(gfx) = self.gfx.as_ref() else { return };
        let monitors = gfx.monitors();
        let pin = Pin::new(capture, options, owner);
        let anchor = at.unwrap_or_else(wins::cursor_pos);
        let Some(m) = monitors.iter().find(|m| m.rect.contains(anchor)).or_else(|| monitors.iter().find(|m| m.primary)).or(monitors.first()).cloned() else { return };
        let device = gfx.device_index_for_monitor(&m.id);
        let (w, h) = pin.window_px(m.scale);
        let pos = match at {
            Some(p) => {
                let inset = pin.border_px(m.scale) as i32;
                PhysicalPosition::new(p.x - inset, p.y - inset)
            }
            None => {
                let area = wins::work_area_at(anchor).unwrap_or(m.rect);
                let p = pin::position(pin.options.placement, pin.options.placement_offset, area, (w as i32, h as i32));
                PhysicalPosition::new(p.x, p.y)
            }
        };
        let attrs = Window::default_attributes()
            .with_title("Pinned image")
            .with_decorations(false)
            .with_resizable(false)
            .with_visible(false)
            .with_position(pos)
            .with_inner_size(PhysicalSize::new(w, h))
            .with_window_level(if pin.options.top_most { WindowLevel::AlwaysOnTop } else { WindowLevel::Normal })
            .with_skip_taskbar(true)
            // ShareX's 10 px drop shadow; here the system's (no per-pixel transparency).
            .with_undecorated_shadow(pin.options.shadow)
            .with_corner_preference(CornerPreference::DoNotRound);
        let window = match el.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(e) => {
                log::error!("could not create a pin window: {e}");
                return;
            }
        };
        os::wins::prepare_overlay_window(hwnd_of(&window).0 as isize);
        let Some(painter) = self.painters.get(device) else { return };
        let surface = match painter.create_surface(hwnd_of(&window), w, h) {
            Ok(s) => s,
            Err(e) => {
                log::error!("could not create a pin surface: {e}");
                return;
            }
        };
        let alpha = pin.alpha();
        let id = window.id();
        let (egui, input) = self.new_egui(&window, id, crate::gfx::ATLAS_UI);
        // Ctrl + / Ctrl - change the pin's opacity, not egui's zoom.
        egui.options_mut(|o| o.zoom_with_keyboard = false);
        let pid = self.next_pin;
        self.next_pin += 1;
        self.pins.insert(pid, pin);
        self.wins.insert(id, Win { window, kind: WinKind::Pin(pid), egui, input, surface, device, repaint_at: None, last_present: Instant::now(), frame_tex: None, monitor: Some(m) });
        self.render(id);
        if let Some(w) = self.wins.get(&id) {
            if alpha < 1.0 {
                wins::set_window_alpha(hwnd_of(&w.window).0 as isize, alpha);
            }
            w.window.set_visible(true);
            if std::env::var_os("LAWYERX_TEST_NOFOCUS").is_none() {
                focus(&w.window);
            }
        }
        log::info!("pinned a {w}x{h} image");
    }

    /// Sizes a pin's window for its scale, border and minimised state, around its centre when
    /// asked (ShareX's ResizeWindow).
    fn pin_resize(&mut self, id: WindowId, pid: u64, keep_center: bool) {
        let (Some(pin), Some(w)) = (self.pins.get(&pid), self.wins.get(&id)) else { return };
        let (pw, ph) = pin.window_px(w.window.scale_factor() as f32);
        let old = w.window.inner_size();
        if old.width == pw && old.height == ph {
            return;
        }
        if keep_center {
            if let Ok(pos) = w.window.outer_position() {
                w.window.set_outer_position(PhysicalPosition::new(pos.x + (old.width as i32 - pw as i32) / 2, pos.y + (old.height as i32 - ph as i32) / 2));
            }
        }
        let _ = w.window.request_inner_size(PhysicalSize::new(pw, ph));
        w.window.request_redraw();
    }

    fn pin_action(&mut self, id: WindowId, pid: u64, action: pin::Action) {
        match action {
            pin::Action::Drag => {
                if let Some(w) = self.wins.get(&id) {
                    let _ = w.window.drag_window();
                }
            }
            pin::Action::Resize => {
                let keep = self.pins.get(&pid).is_some_and(|p| p.options.keep_center);
                self.pin_resize(id, pid, keep);
            }
            pin::Action::Opacity => {
                if let (Some(pin), Some(w)) = (self.pins.get(&pid), self.wins.get(&id)) {
                    wins::set_window_alpha(hwnd_of(&w.window).0 as isize, pin.alpha());
                    w.window.request_redraw();
                }
            }
            pin::Action::Copy => {
                if let Some(pin) = self.pins.get(&pid) {
                    os::clipboard::set_image(pin.capture.bitmap.clone());
                }
            }
            pin::Action::Options => {
                self.pending_cmds.push(Cmd::Dialog(Dialog::PinOptions(pid)));
                let _ = self.proxy.send_event(UserEvent::Wake);
            }
            pin::Action::Move(dx, dy) => {
                if let Some(w) = self.wins.get(&id) {
                    if let Ok(pos) = w.window.outer_position() {
                        w.window.set_outer_position(PhysicalPosition::new(pos.x + dx, pos.y + dy));
                    }
                }
            }
            pin::Action::Close => self.close_window(id),
        }
    }

    /// The pin options window's Save: the pin takes them at once, and they are kept where they
    /// came from (PTOVM Save, PTW.cs:133-151).
    fn apply_pin_options(&mut self, pid: u64, options: pin::PinOptions) {
        let Some(id) = self.wins.iter().find(|(_, w)| w.kind == WinKind::Pin(pid)).map(|(id, _)| *id) else { return };
        let owner = self.pins.get(&pid).and_then(|p| p.owner.clone());
        let row = self.row_by_name(owner.as_deref());
        match row {
            Some(i) => self.settings.workflows[i].task.set(pin::PATH, options.to_value()),
            None => self.settings.task_mut().set(pin::PATH, options.to_value()),
        }
        if let Err(e) = self.settings.save() {
            log::error!("could not save the pin options: {e}");
        }
        let Some(pin) = self.pins.get_mut(&pid) else { return };
        pin.options = options;
        let (top, shadow, alpha) = (pin.options.top_most, pin.options.shadow, pin.alpha());
        if let Some(w) = self.wins.get(&id) {
            use winit::platform::windows::WindowExtWindows;
            w.window.set_window_level(if top { WindowLevel::AlwaysOnTop } else { WindowLevel::Normal });
            w.window.set_undecorated_shadow(shadow);
            wins::set_window_alpha(hwnd_of(&w.window).0 as isize, alpha);
        }
        let keep = self.pins.get(&pid).is_some_and(|p| p.options.keep_center);
        self.pin_resize(id, pid, keep);
        if let Some(w) = self.wins.get(&id) {
            w.window.request_redraw();
        }
    }

    // ---- command palette ----
    fn palette_window(&self) -> Option<WindowId> {
        self.wins.iter().find(|(_, w)| w.kind == WinKind::Palette).map(|(id, _)| *id)
    }

    fn redraw_palette(&self) {
        if let Some(w) = self.palette_window().and_then(|id| self.wins.get(&id)) {
            w.window.request_redraw();
        }
    }

    fn hide_palette(&mut self) {
        if let Some(w) = self.palette_window().and_then(|id| self.wins.get(&id)) {
            w.window.set_visible(false);
        }
    }

    /// Shows the palette on the monitor with the pointer, a little above centre.
    pub fn open_palette(&mut self, el: &ActiveEventLoop) {
        let no_focus = std::env::var_os("LAWYERX_TEST_NOFOCUS").is_some();
        let Some(gfx) = self.gfx.as_ref() else { return };
        let monitors = gfx.monitors();
        let cursor = wins::cursor_pos();
        let Some(m) = monitors.iter().find(|m| m.rect.contains(cursor)).or_else(|| monitors.iter().find(|m| m.primary)).or(monitors.first()).cloned() else { return };
        let device = gfx.device_index_for_monitor(&m.id);
        let w = (palette::WIDTH * m.scale).round() as u32;
        let h = (palette::HEIGHT * m.scale).round() as u32;
        let pos = PhysicalPosition::new(m.rect.x + (m.rect.w - w as i32) / 2, m.rect.y + ((m.rect.h - h as i32) as f32 * 0.36) as i32);
        let size = PhysicalSize::new(w, h);
        let mut id = self.palette_window();
        if let Some(existing) = id {
            if self.wins.get(&existing).map(|w| w.device != device).unwrap_or(true) {
                self.close_window(existing);
                self.palette = CommandPalette::new();
                id = None;
            }
        }
        let id = match id {
            Some(id) => id,
            None => {
                let attrs = Window::default_attributes()
                    .with_title("LawyerX")
                    .with_decorations(false)
                    .with_resizable(false)
                    .with_visible(false)
                    .with_active(!no_focus)
                    .with_position(pos)
                    .with_inner_size(size)
                    .with_window_level(WindowLevel::AlwaysOnTop)
                    .with_skip_taskbar(true)
                    .with_undecorated_shadow(true)
                    .with_corner_preference(CornerPreference::Round);
                let window = match el.create_window(attrs) {
                    Ok(w) => Arc::new(w),
                    Err(e) => {
                        log::error!("could not create the command palette: {e}");
                        return;
                    }
                };
                os::wins::prepare_overlay_window(hwnd_of(&window).0 as isize);
                let surface = match self.painters[device].create_surface(hwnd_of(&window), size.width, size.height) {
                    Ok(s) => s,
                    Err(e) => {
                        log::error!("could not create the command palette surface: {e}");
                        return;
                    }
                };
                let id = window.id();
                let (egui, input) = self.new_egui(&window, id, crate::gfx::ATLAS_UI);
                self.wins.insert(id, Win { window, kind: WinKind::Palette, egui, input, surface, device, repaint_at: None, last_present: Instant::now(), frame_tex: None, monitor: Some(m.clone()) });
                id
            }
        };
        let t_open = Instant::now();
        self.palette.reset();
        self.palette.workflows = self.settings.workflows.iter().map(|w| w.name.clone()).collect();
        if let Some(win) = self.wins.get_mut(&id) {
            win.window.set_outer_position(pos);
            let _ = win.window.request_inner_size(size);
        }
        self.render(id);
        if let Some(win) = self.wins.get(&id) {
            win.window.set_visible(true);
            if !no_focus {
                focus(&win.window);
            }
            win.window.request_redraw();
        }
        log::info!("palette shown in {:.2} ms", ms(t_open.elapsed()));
    }

    fn palette_requests(&mut self) {
        if self.palette.requests.is_empty() {
            return;
        }
        for request in std::mem::take(&mut self.palette.requests) {
            match request {
                palette::Request::Search { query, serial } => self.service(Job::Search { query, serial: serial + PALETTE_SERIAL }),
                palette::Request::Thumbnail(id) => self.service(Job::Thumbnail { id }),
                palette::Request::Open(id, purpose) => self.service(Job::Load { id, purpose }),
                palette::Request::Delete(id) => self.service(Job::Delete { ids: vec![id] }),
                palette::Request::Reveal(path) => wins::reveal_in_folder(std::path::Path::new(&path)),
                palette::Request::CopyText(text) => {
                    os::clipboard::set_text(&text);
                }
                palette::Request::Close => self.hide_palette(),
                palette::Request::Run(command) => {
                    self.hide_palette();
                    self.pending_command = Some(command);
                    let _ = self.proxy.send_event(UserEvent::Wake);
                }
            }
        }
    }

    fn run_palette_command(&mut self, el: &ActiveEventLoop, command: palette::Command) {
        match command {
            palette::Command::Capture(action) => {
                // Give the palette a moment to leave the screen before capturing it.
                self.pending_action = Some((Cmd::Capture(action), Instant::now() + Duration::from_millis(120)));
            }
            palette::Command::EditLast => self.edit_last(el),
            palette::Command::PinLast => self.pin_last(el),
            palette::Command::DelayedRegion(s) => self.pending_delayed = Some((Delayed::Region, Instant::now() + Duration::from_secs(s as u64))),
            palette::Command::Workflow(i) => self.start_workflow(el, i),
            palette::Command::Cmd(cmd) => self.run_cmd(el, cmd),
        }
    }

    // ---- main window ----
    fn main_window(&self) -> Option<WindowId> {
        self.wins.iter().find(|(_, w)| w.kind == WinKind::Main).map(|(id, _)| *id)
    }

    /// The main window's own title bar buttons and edges (it has no system frame).
    fn main_chrome(&mut self, a: crate::mainwin::ChromeAction) {
        use crate::mainwin::{ChromeAction as C, ResizeDir as D};
        use winit::window::{ResizeDirection, WindowLevel};
        let Some(id) = self.main_window() else { return };
        let Some(window) = self.wins.get(&id).map(|w| w.window.clone()) else { return };
        match a {
            C::ToggleTheme => {
                let a = self.settings.app_mut();
                a.set("ThemeOptions.UseSystemTheme", false);
                a.set("ThemeOptions.Theme", if self.dark { "Light" } else { "Dark" });
                if let Err(e) = self.settings.save() {
                    log::error!("could not save settings: {e}");
                }
                self.apply_theme(None);
            }
            C::ToggleTopmost => {
                if let Some(m) = self.main.as_mut() {
                    m.topmost = !m.topmost;
                    window.set_window_level(if m.topmost { WindowLevel::AlwaysOnTop } else { WindowLevel::Normal });
                }
            }
            C::Minimize => window.set_minimized(true),
            C::ToggleMaximize => window.set_maximized(!window.is_maximized()),
            C::Close => self.close_window(id),
            C::Drag => {
                let _ = window.drag_window();
            }
            C::Resize(d) => {
                let dir = match d {
                    D::North => ResizeDirection::North,
                    D::South => ResizeDirection::South,
                    D::East => ResizeDirection::East,
                    D::West => ResizeDirection::West,
                    D::NorthEast => ResizeDirection::NorthEast,
                    D::NorthWest => ResizeDirection::NorthWest,
                    D::SouthEast => ResizeDirection::SouthEast,
                    D::SouthWest => ResizeDirection::SouthWest,
                };
                let _ = window.drag_resize_window(dir);
            }
        }
        self.redraw_main();
    }

    fn redraw_main(&self) {
        if let Some(w) = self.main_window().and_then(|id| self.wins.get(&id)) {
            w.window.request_redraw();
        }
    }

    fn dialog_window(&self, d: Dialog) -> Option<WindowId> {
        self.wins.iter().find(|(_, w)| w.kind == WinKind::Dialog(d)).map(|(id, _)| *id)
    }

    fn redraw_dialogs(&self) {
        for w in self.wins.values().filter(|w| matches!(w.kind, WinKind::Dialog(_))) {
            w.window.request_redraw();
        }
    }

    /// Brings an open window of this kind forward. Returns false if there is none.
    fn raise(&self, id: Option<WindowId>) -> bool {
        let Some(w) = id.and_then(|id| self.wins.get(&id)) else { return false };
        w.window.set_minimized(false);
        // A window hidden while it waits on a capture (Pin to screen) comes back too.
        w.window.set_visible(true);
        if std::env::var_os("LAWYERX_TEST_NOFOCUS").is_none() {
            focus(&w.window);
        }
        w.window.request_redraw();
        true
    }

    /// Creates a normal, decorated app window (main window or a dialog), drawn before it shows.
    fn open_app_window(&mut self, el: &ActiveEventLoop, kind: WinKind, title: &str, size_pt: (f32, f32), min_pt: (f32, f32)) -> Option<WindowId> {
        self.open_app_window_with(el, kind, title, size_pt, min_pt, true)
    }

    /// `active`: take the focus when shown (ShareX's ShowActivated).
    fn open_app_window_with(&mut self, el: &ActiveEventLoop, kind: WinKind, title: &str, size_pt: (f32, f32), min_pt: (f32, f32), active: bool) -> Option<WindowId> {
        let no_focus = !active || std::env::var_os("LAWYERX_TEST_NOFOCUS").is_some();
        let gfx = self.gfx.as_ref()?;
        let monitors = gfx.monitors();
        // Open where the pointer is: that is the screen the user is looking at.
        let cursor = wins::cursor_pos();
        let m = monitors.iter().find(|m| m.rect.contains(cursor)).or_else(|| monitors.iter().find(|m| m.primary)).or(monitors.first()).cloned()?;
        let device = gfx.device_index_for_monitor(&m.id);
        let w = ((size_pt.0 * m.scale) as u32).min((m.rect.w as f32 * 0.92) as u32);
        let h = ((size_pt.1 * m.scale) as u32).min((m.rect.h as f32 * 0.88) as u32);
        let pos = PhysicalPosition::new(m.rect.x + (m.rect.w - w as i32) / 2, m.rect.y + (m.rect.h - h as i32) / 2);
        let icon = winit::window::Icon::from_rgba(crate::logo::rgba(48), 48, 48).ok();
        let attrs = Window::default_attributes()
            .with_title(title)
            .with_visible(false)
            .with_active(!no_focus)
            .with_position(pos)
            .with_inner_size(PhysicalSize::new(w, h))
            .with_min_inner_size(PhysicalSize::new((min_pt.0 * m.scale) as u32, (min_pt.1 * m.scale) as u32))
            .with_theme(Some(if self.dark { winit::window::Theme::Dark } else { winit::window::Theme::Light }))
            .with_window_icon(icon);
        let window = match el.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(e) => {
                log::error!("could not create the {title} window: {e}");
                return None;
            }
        };
        let size = window.inner_size();
        let surface = match self.painters[device].create_surface(hwnd_of(&window), size.width, size.height) {
            Ok(s) => s,
            Err(e) => {
                log::error!("could not create the {title} surface: {e}");
                return None;
            }
        };
        let id = window.id();
        let (egui, input) = self.new_egui(&window, id, crate::gfx::ATLAS_UI);
        self.wins.insert(id, Win { window, kind, egui, input, surface, device, repaint_at: None, last_present: Instant::now(), frame_tex: None, monitor: Some(m) });
        Some(id)
    }

    fn show_new(&mut self, id: WindowId) {
        self.render(id);
        if let Some(win) = self.wins.get(&id) {
            win.window.set_visible(true);
            win.window.request_redraw();
        }
    }

    /// Opens the main window, or brings it forward if it is open.
    pub fn open_main(&mut self, el: &ActiveEventLoop) {
        if self.raise(self.main_window()) {
            return;
        }
        let mut main = MainWin::new();
        main.hotkey_errors = self.hotkey_errors.clone();
        main.print_screen_blocked = wins::print_screen_taken_by_windows();
        self.main = Some(main);
        // ShareX 22.5's main window: 900 wide (760 at least), as tall as its navigation
        // (6 + 21 x 30 + 4 separators x 5) under the 38 px title bar, with its own title bar
        // instead of the system's.
        // RestoreWindowBounds: the saved size (in points) and position, if asked to remember them.
        let app = self.settings.app_doc();
        let pair = |k: &str| -> Option<(i32, i32)> {
            let s = app.str(k);
            let mut it = s.split(',').map(|x| x.trim().parse::<i32>().ok());
            match (it.next().flatten(), it.next().flatten()) {
                (Some(a), Some(b)) if (a, b) != (0, 0) => Some((a, b)),
                _ => None,
            }
        };
        let size = pair("MainFormSize").filter(|_| app.bool("RememberMainFormSize")).map(|(w, h)| ((w as f32).max(760.0), (h as f32).max(560.0))).unwrap_or((900.0, 696.0));
        let position = pair("MainFormPosition").filter(|_| app.bool("RememberMainFormPosition"));
        match self.open_app_window(el, WinKind::Main, "LawyerX", size, (760.0, 560.0)) {
            Some(id) => {
                if let Some(w) = self.wins.get(&id) {
                    use winit::platform::windows::WindowExtWindows;
                    w.window.set_decorations(false);
                    w.window.set_undecorated_shadow(true);
                    // Only where some screen's work area would show it.
                    if let Some((x, y)) = position {
                        let s = w.window.outer_size();
                        let r = Rect::new(x, y, s.width as i32, s.height as i32);
                        if self.gfx.as_ref().is_some_and(|g| g.monitors().iter().any(|m| m.rect.intersect(&r).is_some())) {
                            w.window.set_outer_position(PhysicalPosition::new(x, y));
                        }
                    }
                }
                self.show_new(id);
                // IconPackPromptWindow.ShowOnceWithMainWindow.
                if self.settings.app_doc().bool("ShowIconPackPrompt") {
                    self.pending_cmds.push(Cmd::Dialog(Dialog::IconPackPrompt));
                    let _ = self.proxy.send_event(UserEvent::Wake);
                }
            }
            None => self.main = None,
        }
    }

    /// Opens Task settings: the default task settings, or one hotkey's. Like ShareX, one Task
    /// settings window at a time: if one is open it is brought forward as it is.
    fn open_task_settings(&mut self, el: &ActiveEventLoop, row: Option<usize>) {
        let d = Dialog::TaskSettings;
        if self.raise(self.dialog_window(d)) {
            return;
        }
        self.dialogs.taskwin = crate::taskwin::TaskWin::new(row);
        let (w, h) = dialogs::size(d);
        let title = crate::taskwin::title(&self.settings, row);
        if let Some(id) = self.open_app_window(el, WinKind::Dialog(d), &title, (w, h), (w, 600.0)) {
            self.show_new(id);
        }
    }

    /// Opens one of the ShareX-style settings or history windows.
    pub fn open_dialog(&mut self, el: &ActiveEventLoop, d: Dialog) {
        if d == Dialog::TaskSettings {
            return self.open_task_settings(el, None);
        }
        // A tool window hidden while it works (the Inspect window's pick) shows again.
        if let Some(w) = self.dialog_window(d).and_then(|id| self.wins.get(&id)).filter(|w| w.window.is_visible() == Some(false) && matches!(d, Dialog::Utility(_))) {
            w.window.set_visible(true);
        }
        if let Dialog::Upload(w) = d {
            return self.open_upload_window(el, w);
        }
        if self.raise(self.dialog_window(d)) {
            return;
        }
        if d == Dialog::ApplicationSettings {
            self.dialogs.autostart = wins::autostart_enabled();
            self.dialogs.explorer_menu = wins::explorer_menu_enabled();
            self.dialogs.appwin = crate::appwin::AppWin::new();
            self.dialogs.appwin.integration = crate::appwin::Integration { autostart: self.dialogs.autostart, explorer_menu: self.dialogs.explorer_menu, edit_menu: wins::shell_entry_enabled(wins::ShellEntry::Edit), send_to: wins::send_to_enabled() };
        }
        if matches!(d, Dialog::History | Dialog::ImageHistory) {
            self.dialogs.refresh();
        }
        if d == Dialog::PinToScreen {
            self.pin_start_row = self.pin_row.take();
            self.pin_start_region = false;
        }
        if let Dialog::PinOptions(pid) = d {
            // A modal of its pin (PTW.cs:360-368): a copy of the pin's options. One at a time.
            let others: Vec<WindowId> = self.wins.iter().filter(|(_, w)| matches!(w.kind, WinKind::Dialog(Dialog::PinOptions(p)) if p != pid)).map(|(id, _)| *id).collect();
            for id in others {
                self.close_window(id);
            }
            let Some(options) = self.pins.get(&pid).map(|p| p.options.clone()) else { return };
            self.dialogs.pinopts = Some((pid, crate::pinopts::PinOptsWin::new(options)));
        }
        self.dialogs.hotkey_errors = self.hotkey_errors.clone();
        if let Dialog::Utility(_) = d {
            self.dialogs.utility.set_waker(self.tool_waker());
        }
        if let (Dialog::Utility(t), Some(gfx)) = (d, self.gfx.as_ref()) {
            self.dialogs.utility.opening(t, &gfx.monitors(), &self.settings);
        }
        let (w, h) = dialogs::size(d);
        if let Some(id) = self.open_app_window(el, WinKind::Dialog(d), dialogs::title(d), (w, h), dialogs::min_size(d)) {
            if let (Dialog::Utility(t), Some(w)) = (d, self.wins.get(&id)) {
                self.dialogs.utility.opened(t, hwnd_of(&w.window).0 as isize);
            }
            if let Some(c) = match d {
                Dialog::Utility(t) => t.cover(),
                _ => None,
            } {
                self.cover(id, c == crate::tools::Cover::Desktop);
            }
            if d == Dialog::PinToScreen {
                // CanResize="False", centred on the screen.
                if let Some(win) = self.wins.get(&id) {
                    win.window.set_resizable(false);
                }
            }
            if let Dialog::PinOptions(pid) = d {
                // WindowStartupLocation="CenterOwner": over its pin.
                let pin_win = self.wins.values().find(|w| w.kind == WinKind::Pin(pid)).and_then(|w| Some((w.window.outer_position().ok()?, w.window.outer_size())));
                if let (Some((pos, size)), Some(win)) = (pin_win, self.wins.get(&id)) {
                    let own = win.window.outer_size();
                    win.window.set_outer_position(PhysicalPosition::new(pos.x + (size.width as i32 - own.width as i32) / 2, pos.y + (size.height as i32 - own.height as i32) / 2));
                }
            }
            self.show_new(id);
        }
    }

    /// The Inspect window's picker: the window hides and a light layer over every monitor
    /// takes one click (InspectWindowWindow.StartPicking).
    fn inspect_pick(&mut self, top_level: bool) {
        let d = Dialog::Utility(crate::tools::Tool::InspectWindow);
        let Some(id) = self.dialog_window(d) else { return };
        let (Some(gfx), Some(fonts)) = (self.gfx.as_ref(), self.fonts.as_ref()) else { return };
        let mut layers = Vec::new();
        for m in gfx.monitors() {
            let dev = gfx.device_index_for_monitor(&m.id);
            if let Some(panel) = self.painters.get_mut(dev).and_then(|p| crate::inspectwin::picker_panel(p, fonts, self.dark, top_level, m.scale)) {
                layers.push((m.rect, panel, (16.0 * m.scale).round() as i32));
            }
        }
        if let Some(w) = self.wins.get(&id) {
            self.dialogs.utility.inspect.set_own(hwnd_of(&w.window).0 as isize);
            w.window.set_visible(false);
        }
        let proxy = self.proxy.clone();
        let overlay = lx_platform::os::inspect::PickOverlay::start(&layers, Box::new(move || {
            let _ = proxy.send_event(UserEvent::Wake);
        }));
        // No overlay could be made: the window comes back at once.
        if overlay.is_empty() {
            if let Some(w) = self.wins.get(&id) {
                w.window.set_visible(true);
            }
            return;
        }
        self.dialogs.utility.inspect.start_pick(overlay, top_level);
    }

    /// A tool's region capture ended without an image (cancelled, unreadable, or it never
    /// started): the window that stepped aside for it comes back. A hotkey's own scan leaves an
    /// open window alone (ShareX would have opened another); a hotkey QR scan with no window
    /// open shows it empty, as ShareX's new window would be.
    fn no_tool_region(&mut self, purpose: Purpose) {
        use crate::tools::Tool;
        let qr = self.dialogs.utility.qr.asked() || self.dialog_window(Dialog::Utility(Tool::QrCode)).is_none();
        let ocr = self.dialogs.utility.ocr.asked();
        let ai = self.dialog_window(Dialog::Utility(Tool::AnalyzeImage)).is_some();
        let waker = self.tool_waker();
        let tools = &mut self.dialogs.utility;
        match purpose {
            Purpose::QrCode if qr => {
                tools.set_waker(waker);
                tools.qr.region_result(None);
            }
            Purpose::Ocr if ocr => {
                tools.set_waker(waker);
                tools.ocr.region_result(None);
            }
            Purpose::AnalyzeImage if ai => {
                tools.set_waker(waker);
                tools.ai.region_result(None);
            }
            _ => {}
        }
    }

    /// Wakes the app from a tool's worker (its window may be hidden, so it cannot repaint).
    fn tool_waker(&self) -> crate::qrwin::Waker {
        let proxy = self.proxy.clone();
        Arc::new(move || {
            let _ = proxy.send_event(UserEvent::Wake);
        })
    }

    /// Makes a window borderless, topmost and out of the taskbar over its whole monitor, or over
    /// every monitor.
    fn cover(&self, id: WindowId, desktop: bool) {
        let Some(w) = self.wins.get(&id) else { return };
        let Some(r) = self.cover_rect(id, desktop) else { return };
        use winit::platform::windows::WindowExtWindows;
        w.window.set_decorations(false);
        w.window.set_skip_taskbar(true);
        w.window.set_window_level(WindowLevel::AlwaysOnTop);
        w.window.set_min_inner_size(None::<PhysicalSize<u32>>);
        w.window.set_outer_position(PhysicalPosition::new(r.x, r.y));
        let _ = w.window.request_inner_size(PhysicalSize::new(r.w as u32, r.h as u32));
    }

    /// The pixels a covering window takes: the whole desktop, or its monitor.
    fn cover_rect(&self, id: WindowId, desktop: bool) -> Option<Rect> {
        let w = self.wins.get(&id)?;
        if desktop {
            self.gfx.as_ref().and_then(|g| g.monitors().into_iter().map(|m| m.rect).reduce(|a, b| a.union(&b)))
        } else {
            w.monitor.as_ref().map(|m| m.rect)
        }
    }

    /// The Pin to screen window's height follows its content (SizeToContent="Height").
    fn fit_pin_start(&mut self) {
        let Some(id) = self.dialog_window(Dialog::PinToScreen) else { return };
        let Some(win) = self.wins.get(&id) else { return };
        let h = self.dialogs.pinstart.height(&win.egui);
        let scale = win.window.scale_factor() as f32;
        let size = PhysicalSize::new((crate::pinstart::WIDTH * scale).round() as u32, (h * scale).round() as u32);
        win.window.set_min_inner_size(Some(size));
        let _ = win.window.request_inner_size(size);
        win.window.request_redraw();
    }

    /// A choice in the Pin to screen window (PTSVM:54-105).
    fn pin_start(&mut self, el: &ActiveEventLoop, r: crate::pinstart::StartRequest) {
        use crate::pinstart::{self as ps, StartRequest as S};
        let win = self.dialog_window(Dialog::PinToScreen);
        let mut pinned = None;
        match r {
            S::Close => {
                if let Some(id) = win {
                    self.close_window(id);
                }
                return;
            }
            S::Region => {
                if self.overlay.is_some() || self.scrolling.is_some() || self.pin_start_region {
                    return;
                }
                // The window hides, and the region capture starts 200 ms later.
                self.dialogs.pinstart.error.clear();
                self.dialogs.pinstart.busy = true;
                if let Some(w) = win.and_then(|id| self.wins.get(&id)) {
                    w.window.set_visible(false);
                }
                self.pin_start_region = true;
                // Its own timer: a capture waiting out its delay is not replaced.
                self.pin_start_at = Some(Instant::now() + Duration::from_millis(200));
                return;
            }
            S::Clipboard => {
                let image = os::clipboard::get_image().or_else(|| os::clipboard::get_files().into_iter().filter(|p| p.is_file()).find_map(|p| crate::services::load_file(&p).ok()));
                match image {
                    Some(b) => pinned = Some(Capture { rect: Rect::new(0, 0, b.width() as i32, b.height() as i32), bitmap: Arc::new(b), app: String::new(), title: "Clipboard".into() }),
                    None => self.dialogs.pinstart.error = ps::NO_CLIPBOARD_IMAGE.into(),
                }
            }
            S::File => {
                let owner = win.and_then(|id| self.wins.get(&id)).map(|w| hwnd_of(&w.window).0 as isize).unwrap_or(0);
                match wins::pick_file(owner, "Select image", "Images", "*.png;*.jpg;*.jpeg;*.gif;*.bmp;*.webp;*.tif;*.tiff;*.ico") {
                    None => self.dialogs.pinstart.error = ps::NO_IMAGE.into(),
                    Some(path) => match os::image::load(&path) {
                        Ok(b) => {
                            let title = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                            pinned = Some(Capture { rect: Rect::new(0, 0, b.width() as i32, b.height() as i32), bitmap: Arc::new(b), app: String::new(), title });
                        }
                        Err(e) => {
                            log::warn!("Pin to screen: could not load {}: {e}", path.display());
                            self.dialogs.pinstart.error = ps::unable_to_load(&e.to_string());
                        }
                    },
                }
            }
        }
        match pinned {
            Some(capture) => {
                if let Some(id) = win {
                    self.close_window(id);
                }
                self.pin_row = self.pin_start_row.clone();
                self.open_pin(el, capture, None);
            }
            None => self.fit_pin_start(),
        }
    }

    fn handle_requests(&mut self, requests: Vec<mainwin::Request>, from_main: bool) {
        use mainwin::Request as R;
        // Deletes and tag changes of one frame go to the history together, so the windows
        // reload once rather than once per item.
        let mut deletes = Vec::new();
        let mut tags = Vec::new();
        for request in requests {
            match request {
                R::Cmd(cmd) if from_main && takes_screen(&cmd, &self.settings) => {
                    // Get the main window out of the picture first; it stays minimised.
                    if let Some(w) = self.main_window().and_then(|id| self.wins.get(&id)) {
                        w.window.set_minimized(true);
                    }
                    let screenshot = !matches!(cmd, Cmd::Capture(Action::Record | Action::RecordGif) | Cmd::Ruler);
                    let delay = if screenshot { Duration::from_secs_f32(self.settings.task().delay_s) } else { Duration::ZERO };
                    if let Cmd::CaptureWindow(id) = cmd {
                        wins::bring_to_front(id as isize);
                    }
                    self.pending_delayed = Some((Delayed::Capture(cmd), Instant::now() + delay.max(Duration::from_millis(250))));
                }
                R::Cmd(cmd) => {
                    self.pending_cmds.push(cmd);
                    let _ = self.proxy.send_event(UserEvent::Wake);
                }
                R::Search { query, serial } => self.service(Job::Search { query, serial }),
                R::Thumbnail(id) => self.service(Job::Thumbnail { id }),
                R::Open(id, purpose) => self.service(Job::Load { id, purpose }),
                R::Delete(id) => deletes.push(id),
                R::SetTags(id, t) => tags.push((id, t)),
                R::SetPath(id, path) => {
                    let bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                    self.service(Job::SetPath { id, path: Some(std::path::PathBuf::from(path)), bytes });
                }
                R::UploadPath(path) => match self.settings.upload_destination() {
                    Some(_) => self.upload_files(vec![std::path::PathBuf::from(path)]),
                    // Nowhere to upload to yet: show where to add a destination (as Upload file...).
                    None => {
                        self.pending_cmds.push(Cmd::Dialog(Dialog::CustomUploaders));
                        let _ = self.proxy.send_event(UserEvent::Wake);
                    }
                },
                R::ActionsToolbarChanged => {
                    if let Err(e) = self.settings.save() {
                        log::error!("could not save settings: {e}");
                    }
                    if let Some(w) = self.actions_bar.and_then(|id| self.wins.get(&id)) {
                        w.window.request_redraw();
                    }
                }
                R::Auto(a) => {
                    use crate::autocapture::AutoRequest as A;
                    match a {
                        A::Start => self.start_auto_capture(),
                        A::Stop => self.stop_auto_capture(),
                        A::SelectRegion => {
                            self.pick_for_auto = true;
                            self.pending_pick_region = true;
                            let _ = self.proxy.send_event(UserEvent::Wake);
                        }
                        A::Save => {
                            if let Err(e) = self.settings.save() {
                                log::error!("could not save settings: {e}");
                            }
                        }
                    }
                }
                R::UploadText(text) => match crate::customuploaders::destination_for(&self.settings, crate::customuploaders::Type::Text).cloned() {
                    Some(dest) => self.upload_text(dest, text, "Debug log"),
                    None => {
                        self.pending_text_notice = Some("No uploader is set up. Add one in Destinations first.".into());
                        let _ = self.proxy.send_event(UserEvent::Wake);
                    }
                },
                R::UploadTextFile(text, ext) => match self.settings.upload_destination().cloned() {
                    Some(dest) => self.upload_text_as(dest, text, "Directory index", &ext),
                    None => log::warn!("no upload destination is set"),
                },
                R::Reveal(path) => wins::reveal_in_folder(std::path::Path::new(&path)),
                R::OpenPath(path) => wins::shell_open(std::path::Path::new(&path)),
                R::CopyText(text) => {
                    os::clipboard::set_text(&text);
                }
                R::CopyFiles(paths) => {
                    let paths: Vec<std::path::PathBuf> = paths.into_iter().map(std::path::PathBuf::from).collect();
                    os::clipboard::set_files(&paths);
                }
                R::DragOut(path) => {
                    os::dragdrop::drag_file(std::path::Path::new(&path));
                }
                R::OpenFolder => {
                    let dir = self.settings.save_dir();
                    let _ = std::fs::create_dir_all(&dir);
                    wins::shell_open(&dir);
                }
                R::SaveSettings => self.settings_changed(),
                R::PickColor { target, path, current } => {
                    // ColorPickerWindowIntegration.PickColor with the recent colours.
                    let recent = self.settings.app_doc().strings("RecentColors").iter().filter_map(|s| crate::colorpicker::color_from_setting(s)).collect();
                    let selected = self.settings.task_doc().bool("ToolsSettings.ColorPickerOptions.RecentColorsSelected");
                    let p = crate::colorpicker::ColorPicker::selecting(current, recent, selected);
                    self.boxes.show(crate::boxes::Kind::Color(p), crate::boxes::Then::SetColor(target, path));
                }
                R::MouseHighlighter(r) => match r {
                    crate::mhwin::MhRequest::Toggle => self.set_mouse_highlighter(Some(!self.mh_manual), None),
                    crate::mhwin::MhRequest::Changed => {
                        self.settings_changed();
                        if let Some(h) = &self.mouse_hl {
                            h.update(self.mouse_hl_options());
                        }
                    }
                    crate::mhwin::MhRequest::Close | crate::mhwin::MhRequest::PickColor(..) => {}
                },
                R::Rebind => self.register_hotkeys(),
                R::FindFreeHotkey(action) => self.find_free_hotkey(action),
                R::SetListView(list) => {
                    self.settings.app_mut().set("TaskViewMode", if list { "ListView" } else { "ThumbnailView" });
                    self.settings_changed();
                }
                R::WorkflowsReplaced => {
                    self.forget_rows();
                    self.close_row_task_settings();
                }
                R::EditTask(i) => {
                    self.pending_cmds.push(Cmd::EditTask(i));
                    let _ = self.proxy.send_event(UserEvent::Wake);
                }
                R::Pick(pick) => {
                    let paths = crate::vtkit::run_pick(self.owner_hwnd(), &pick);
                    self.dialogs.video.picked(pick.dialog, pick.slot, paths);
                    self.redraw_dialogs();
                }
                R::DeleteFiles(files) => {
                    // TaskHelpers.ConfirmFileDelete, then FileHelpers.DeleteFile to the Recycle Bin.
                    let ask = self.settings.app_doc().bool("ShowFileDeleteConfirmation");
                    if !ask || wins::ask_yes_no("LawyerX - File delete confirmation", "Do you really want to delete this file?") {
                        for (_, f) in files.iter().filter(|(_, f)| !f.is_empty() && std::path::Path::new(f).is_file()) {
                            if !wins::recycle(std::path::Path::new(f)) {
                                log::warn!("could not delete {f}");
                            }
                        }
                        if let Some(m) = self.main.as_mut() {
                            m.hide(files.iter().map(|(id, _)| *id));
                        }
                        self.redraw_main();
                    }
                }
                R::Effects(r) => self.effects_request(r),
                R::CloseDialog(d) => {
                    if let Some(id) = self.dialog_window(d) {
                        self.close_window(id);
                    }
                }
                R::UtilityPick(pick) => {
                    let owner = self.dialog_window(Dialog::Utility(pick.tool)).and_then(|id| self.wins.get(&id)).map(|w| hwnd_of(&w.window).0 as isize).unwrap_or(0);
                    if let Some(path) = pick.run(owner) {
                        self.dialogs.utility.picked(pick.tool, pick.slot, path);
                        self.redraw_dialogs();
                    }
                }
                R::InspectPick(top_level) => self.inspect_pick(top_level),
                R::ShowDialog(d, show) => {
                    if let Some(w) = self.dialog_window(d).and_then(|id| self.wins.get(&id)) {
                        w.window.set_visible(show);
                        if show {
                            w.window.focus_window();
                            w.window.request_redraw();
                        }
                    }
                }
                R::FitDialog(d, height) => {
                    if let Some(w) = self.dialog_window(d).and_then(|id| self.wins.get(&id)) {
                        let scale = w.window.scale_factor();
                        let width = w.window.inner_size().width;
                        let (mw, _) = dialogs::min_size(d);
                        w.window.set_min_inner_size(Some(PhysicalSize::new((mw as f64 * scale) as u32, (height as f64 * scale) as u32)));
                        let _ = w.window.request_inner_size(PhysicalSize::new(width, (height as f64 * scale) as u32));
                    }
                }
                R::Upload(r) => self.upload_request(r),
                R::PinStart(r) => {
                    self.pending_pin_start.push(r);
                    let _ = self.proxy.send_event(UserEvent::Wake);
                }
                R::Scroll(r) => {
                    use crate::scrollwin::ScrollRequest as S;
                    match r {
                        S::Capture => self.scroll_start_stop(),
                        S::Upload => self.scroll_upload(),
                        S::Copy => {
                            if let Some(b) = self.dialogs.scrollwin.result() {
                                os::clipboard::set_image(b);
                            }
                        }
                        S::OpenUrl(u) => wins::shell_open(std::path::Path::new(&u)),
                        S::SaveOptions(o) => {
                            let path = crate::scrollwin::PATH;
                            match self.scroll_options_row() {
                                Some(i) => self.settings.workflows[i].task.set(path, o.to_value()),
                                None => self.settings.task_mut().set(path, o.to_value()),
                            }
                            self.dialogs.scroll_opts = o;
                            if let Err(e) = self.settings.save() {
                                log::error!("could not save the scrolling capture options: {e}");
                            }
                        }
                    }
                    self.redraw_dialogs();
                }
                R::BgRemover(r) => {
                    use crate::bgremove::BgRequest as B;
                    let owner = self.dialog_window(Dialog::BackgroundRemover).and_then(|id| self.wins.get(&id)).map(|w| hwnd_of(&w.window).0 as isize).unwrap_or(0);
                    match r {
                        B::Browse => {
                            if let Some(path) = wins::pick_file(owner, "Select image", "Images", "*.png;*.jpg;*.jpeg;*.gif;*.bmp;*.webp;*.tif;*.tiff;*.ico") {
                                self.dialogs.bgremove.load_image(&path);
                            }
                        }
                        B::SaveAs(name, dir) => {
                            // PNG only: WebP is not in LawyerX yet.
                            if let Some(path) = wins::save_file(owner, "Save image as", &name, dir.as_deref(), &[("PNG", "*.png")], 0, "png") {
                                self.dialogs.bgremove.save_to(&path);
                            }
                        }
                        B::OpenPath(p) => wins::shell_open(std::path::Path::new(&p)),
                        B::SaveSettings => {
                            if let Err(e) = self.settings.save() {
                                log::error!("could not save settings: {e}");
                            }
                        }
                    }
                    self.redraw_dialogs();
                }
                R::PinOptions(pid, r) => {
                    if let crate::pinopts::OptsRequest::Save(o) = r {
                        self.apply_pin_options(pid, o);
                    }
                    if let Some(id) = self.dialog_window(Dialog::PinOptions(pid)) {
                        self.close_window(id);
                    }
                }
                R::Show(ask) => {
                    self.boxes.ask(ask, crate::boxes::Then::Nothing);
                }
                R::SetAutostart(on) => {
                    if !wins::set_autostart(on) {
                        log::warn!("could not change the start-with-Windows setting");
                    }
                    self.dialogs.autostart = wins::autostart_enabled();
                    self.dialogs.appwin.integration.autostart = self.dialogs.autostart;
                }
                R::Combine(ids, vertical) => self.service(Job::Combine { ids, vertical }),
                R::ToolPick { tool, slot, pick } => {
                    let got = crate::toolwin::run_pick(self.owner_hwnd(), &pick);
                    self.dialogs.tools.picked(tool, slot, got);
                    self.redraw_dialogs();
                }
                R::RunImageTask(bitmap) => self.process_image(bitmap, String::new()),
                R::BrowseWatchFolder => {
                    if let Some(p) = wins::pick_folder(self.owner_hwnd(), "Choose watch folder", None) {
                        if let Some(e) = self.dialogs.taskwin.watch.edit.as_mut() {
                            e.path = p.to_string_lossy().into_owned();
                        }
                        self.redraw_dialogs();
                    }
                }
                R::BrowseActionProgram => {
                    if let Some(p) = wins::pick_file(self.owner_hwnd(), "Choose program", "All files", "*.*") {
                        if let Some(e) = self.dialogs.taskwin.actions.edit.as_mut() {
                            e.path = p.to_string_lossy().into_owned();
                        }
                        self.redraw_dialogs();
                    }
                }
                R::SelectCustomRegion(row) => {
                    self.custom_region_for = Some(row);
                    self.pending_pick_region = true;
                    let _ = self.proxy.send_event(UserEvent::Wake);
                }
                R::PickSound(row, path) => {
                    if let Some(file) = wins::pick_file(self.owner_hwnd(), "Choose sound", "Sound files (*.wav)", "*.wav") {
                        let value = file.to_string_lossy().into_owned();
                        match row.and_then(|i| self.settings.workflows.get_mut(i)) {
                            Some(w) => w.task.set(&path, value),
                            None => self.settings.task_mut().set(&path, value),
                        }
                        self.settings_changed();
                        self.redraw_dialogs();
                    }
                }
                R::PickTaskFolder(row) => {
                    let current = self.settings.save_dir();
                    if let Some(dir) = wins::pick_folder(self.owner_hwnd(), "Screenshots folder", Some(&current)) {
                        let path = dir.to_string_lossy().into_owned();
                        match row.and_then(|i| self.settings.workflows.get_mut(i)) {
                            Some(w) => w.task.set("ScreenshotsFolder", path),
                            None => self.settings.task_mut().set("ScreenshotsFolder", path),
                        }
                        self.settings_changed();
                        self.redraw_dialogs();
                    }
                }
                R::PickFolder(recordings) => {
                    let current = if recordings { self.settings.video_dir() } else { self.settings.save_dir() };
                    let title = if recordings { "Recordings folder" } else { "Screenshots folder" };
                    if let Some(dir) = wins::pick_folder(self.owner_hwnd(), title, Some(&current)) {
                        if recordings {
                            self.settings.recording.dir = Some(dir);
                        } else {
                            let a = self.settings.app_mut();
                            a.set("UseCustomScreenshotsPath", true);
                            a.set("CustomScreenshotsPath", dir.to_string_lossy().into_owned());
                        }
                        self.settings_changed();
                    }
                }
                R::SetExplorerMenu(on) => {
                    if !wins::set_explorer_menu(on) {
                        log::warn!("could not change Explorer's right-click entries");
                    }
                    self.dialogs.explorer_menu = wins::explorer_menu_enabled();
                    self.dialogs.appwin.integration.explorer_menu = self.dialogs.explorer_menu;
                }
                R::SetEditMenu(on) => {
                    if !wins::set_shell_entry(wins::ShellEntry::Edit, on) {
                        log::warn!("could not change Explorer's Edit entry");
                    }
                    self.dialogs.appwin.integration.edit_menu = wins::shell_entry_enabled(wins::ShellEntry::Edit);
                }
                R::SetSendTo(on) => {
                    if !wins::set_send_to(on) {
                        log::warn!("could not change the Send to shortcut");
                    }
                    self.dialogs.appwin.integration.send_to = wins::send_to_enabled();
                }
                R::DefaultRecordingsFolder => {
                    self.settings.recording.dir = None;
                    self.settings_changed();
                }
                R::ThemeChanged => self.apply_theme(None),
                R::Chrome(a) => self.main_chrome(a),
                R::SetToolHidden(name, hide) => {
                    let mut hidden = self.settings.app().hidden_tools.clone();
                    hidden.retain(|t| *t != name);
                    if hide {
                        hidden.push(name);
                    }
                    self.settings.app_mut().set("HiddenTools", hidden);
                    if let Err(e) = self.settings.save() {
                        log::error!("could not save settings: {e}");
                    }
                    self.redraw_main();
                }
                R::ImportShareXHistory(db) => self.service(Job::ImportShareXHistory { db }),
                R::ExportBackup { settings, history } => self.export_backup(settings, history),
                R::ImportBackup => self.import_backup(),
                R::ResetSettings => self.ask_reset_settings(),
                R::WorkflowRemoved(i) => {
                    self.close_row_task_settings();
                    // Indices after the removed one moved down by one.
                    let shift = |j: usize| if j > i { Some(j - 1) } else if j == i { None } else { Some(j) };
                    if let Some((Delayed::Workflow(j), _)) = &self.pending_delayed {
                        let j = *j;
                        match shift(j) {
                            Some(k) => {
                                if let Some((d, _)) = self.pending_delayed.as_mut() {
                                    *d = Delayed::Workflow(k);
                                }
                            }
                            None => self.pending_delayed = None,
                        }
                    }
                    self.active_workflow = self.active_workflow.and_then(shift);
                }
            }
        }
        if !deletes.is_empty() {
            self.service(Job::Delete { ids: deletes });
        }
        if !tags.is_empty() {
            self.service(Job::SetTags { items: tags });
        }
    }
    /// Opens the editor on the most recent capture, from memory or from its file.
    fn edit_last(&mut self, el: &ActiveEventLoop) {
        if let Some(c) = self.last_capture.clone() {
            self.open_editor(el, &c);
        } else if let Some(id) = self.last_saved {
            self.service(Job::Load { id, purpose: LoadPurpose::Edit });
        }
    }

    /// Pins the most recent capture, from memory or from its file.
    fn pin_last(&mut self, el: &ActiveEventLoop) {
        if let Some(c) = self.last_capture.clone() {
            self.open_pin(el, c, None);
        } else if let Some(id) = self.last_saved {
            self.pin_rect_pending = self.last_capture_rect;
            self.service(Job::Load { id, purpose: LoadPurpose::Pin });
        }
    }

    fn service(&self, job: Job) {
        self.track_upload(&job);
        if let Some(s) = &self.services {
            s.send(job);
        }
    }

    /// Notes a job that uploads, until its result comes back.
    fn track_upload(&self, job: &Job) {
        let seq = match job {
            Job::Add { seq, upload: Some(_), .. } | Job::AddFile { seq, upload: Some(_), .. } | Job::UploadBytes { seq, .. } => *seq,
            _ => return,
        };
        self.uploads_in_flight.borrow_mut().insert(seq);
    }

    /// Recomputes dark or light from settings (and the system, when following it) and
    /// restyles every open window.
    fn apply_theme(&mut self, system_dark: Option<bool>) {
        self.sync_icon_pack();
        // Windows' accent may have changed with its theme (Follow system accent color).
        if crate::accent::apply(crate::accent::from_settings(self.settings.app_doc())) {
            for w in self.wins.values() {
                w.window.request_redraw();
            }
        }
        let dark = match self.settings.app().theme {
            ThemePref::Dark => true,
            ThemePref::Light => false,
            ThemePref::System => system_dark.unwrap_or(self.system_dark),
        };
        if let Some(d) = system_dark {
            self.system_dark = d;
        }
        if dark == self.dark {
            return;
        }
        self.dark = dark;
        for win in self.wins.values() {
            theme::apply_style(&win.egui, dark);
            if !matches!(win.kind, WinKind::Overlay(_) | WinKind::Toast) {
                win.window.set_theme(Some(if dark { winit::window::Theme::Dark } else { winit::window::Theme::Light }));
            }
            win.window.request_redraw();
        }
        for editor in self.editors.values_mut() {
            editor.dark = dark;
        }
    }

    /// The after capture steps that use the saved file (WorkerTask.DoFileJobs), in ShareX's order.
    fn file_steps(&mut self, seq: u64, p: &std::path::Path) {
        let Some(tasks) = self.file_tasks.remove(&seq) else { return };
        // One of these, in this order, as ShareX.
        if tasks.copy_file {
            os::clipboard::set_files(&[p.to_path_buf()]);
        } else if tasks.copy_path {
            os::clipboard::set_text(&p.to_string_lossy());
        } else if tasks.copy_folder {
            if let Some(dir) = p.parent() {
                os::clipboard::set_text(&dir.to_string_lossy());
            }
        }
        if tasks.show_in_folder {
            wins::reveal_in_folder(p);
        }
        // Analyze image, then Scan QR code, on the saved image (TaskHelpers.AnalyzeImage,
        // OpenQRCodeScanFromImageFile).
        if tasks.analyze_image {
            self.dialogs.utility.set_waker(self.tool_waker());
            self.dialogs.utility.ai.restart();
            self.dialogs.utility.ai.picked(0, p.to_path_buf());
            self.pending_cmds.push(Cmd::Dialog(Dialog::Utility(crate::tools::Tool::AnalyzeImage)));
        }
        if tasks.scan_qr {
            self.dialogs.utility.set_waker(self.tool_waker());
            self.dialogs.utility.qr.picked(0, p.to_path_buf());
            self.pending_cmds.push(Cmd::Dialog(Dialog::Utility(crate::tools::Tool::QrCode)));
        }
        if tasks.analyze_image || tasks.scan_qr {
            let _ = self.proxy.send_event(UserEvent::Wake);
        }
        // "Delete file locally" runs when the task is done: now, or after the upload.
        if tasks.delete_file {
            if tasks.upload.is_some() {
                self.delete_after_upload.insert(seq, p.to_path_buf());
            } else if let Err(e) = std::fs::remove_file(p) {
                log::warn!("could not delete {}: {e}", p.display());
            }
        }
    }

    fn service_reply(&mut self, el: &ActiveEventLoop, reply: Reply) {
        match reply {
            Reply::ActionsDone { seq, path } => {
                self.actions_pending.remove(&seq);
                match path {
                    Some(p) => {
                        log::info!("actions done: {}", p.display());
                        self.file_steps(seq, &p);
                        if let Some(t) = self.toast.as_mut().filter(|t| t.seq == seq) {
                            t.saved = Some(p);
                        }
                    }
                    None => {
                        self.file_tasks.remove(&seq);
                    }
                }
            }
            Reply::Added { seq, id, path, error, ms } => {
                if path.is_some() && id.is_some() && seq == self.capture_seq {
                    // The file can be reloaded on demand, so the pixels need not stay in memory.
                    self.last_saved = id;
                    self.last_capture = None;
                }
                if let Some(p) = &path {
                    self.recent_task(Some(&p.to_string_lossy()), None);
                    // SaveSettingsAfterTaskCompleted.
                    if self.settings.app_doc().bool("SaveSettingsAfterTaskCompleted") {
                        let _ = self.settings.save();
                    }
                    log::info!("saved {} ({ms:.1} ms){}", p.display(), id.map(|i| format!(", history entry {i}")).unwrap_or_default());
                    // After capture steps that need the file, in ShareX's order (after the
                    // actions, when there are any).
                    if !self.actions_pending.contains(&seq) {
                        self.file_steps(seq, p);
                    }
                }
                if let Some(e) = &error {
                    log::error!("save failed: {e}");
                    self.play_sound(Sound::Error);
                } else if path.is_some() && seq != 0 && !self.uploads_in_flight.borrow().contains(&seq) {
                    // TaskManager: a task with a result (here, its file) and no upload to wait for.
                    self.play_sound(Sound::TaskCompleted);
                }
                // Only the card of the capture this reply is about may show it.
                if self.toast.as_ref().is_some_and(|t| t.seq == seq) {
                    if error.is_some() {
                        self.show_error_toast(el, "Could not save the capture".into());
                    } else if let Some(t) = self.toast.as_mut() {
                        t.saved = path;
                        self.redraw_toast();
                    }
                }
            }
            Reply::Results { serial, entries, total, .. } if serial >= dialogs::HISTORY_SERIAL => {
                self.dialogs.set_results(serial, entries, total);
                self.redraw_dialogs();
            }
            Reply::Results { serial, entries, .. } if serial >= PALETTE_SERIAL => {
                self.palette.set_results(serial - PALETTE_SERIAL, entries);
                self.redraw_palette();
            }
            Reply::Results { serial, entries, .. } => {
                if let Some(m) = self.main.as_mut() {
                    m.set_results(serial, entries);
                    self.redraw_main();
                }
            }
            Reply::Thumbnail { id, bitmap } => {
                if self.palette_window().map(|w| self.wins.get(&w).map(|w| w.window.is_visible().unwrap_or(false)).unwrap_or(false)).unwrap_or(false) {
                    self.palette.set_thumbnail(id, bitmap.clone());
                    self.redraw_palette();
                }
                if self.dialog_window(Dialog::ImageHistory).is_some() {
                    self.dialogs.set_thumbnail(id, bitmap.clone());
                    self.redraw_dialogs();
                }
                if let Some(m) = self.main.as_mut() {
                    m.set_thumbnail(id, bitmap);
                    self.redraw_main();
                }
            }
            Reply::Changed => {
                self.palette.refresh();
                self.redraw_palette();
                self.dialogs.refresh();
                self.redraw_dialogs();
                if let Some(m) = self.main.as_mut() {
                    m.refresh();
                    self.redraw_main();
                }
            }
            Reply::BackedUp { path, error } => self.backed_up(path, error),
            Reply::Restored { path, result } => self.restored(path, result),
            Reply::Imported { added, found, error } => {
                let msg = match error {
                    Some(e) => format!("ShareX's history could not be read: {e}"),
                    None if added == found => format!("Added all {added} captures from ShareX's history."),
                    None => format!("Added {added} of {found} captures from ShareX's history; the other {} were listed already.", found - added),
                };
                log::info!("{msg}");
                let note = self.dialogs.import_note.take().map(|n| n.split(" Adding ").next().unwrap_or(&n).to_string());
                self.dialogs.import_note = Some(match note {
                    Some(n) => format!("{n} {msg}"),
                    None => msg,
                });
                self.redraw_dialogs();
            }
            Reply::Uploaded { seq, destination, result } => {
                self.uploads_in_flight.borrow_mut().remove(&seq);
                if self.stopped_uploads.remove(&seq) {
                    log::info!("a stopped upload finished; its result is dropped");
                } else if let Some(step) = self.url_steps.remove(&seq) {
                    // A URL shortener or sharing step of an earlier upload: carry on with that one.
                    self.url_step_done(el, step, result);
                } else {
                    if let Some(p) = self.delete_after_upload.remove(&seq) {
                        if let Err(e) = std::fs::remove_file(&p) {
                            log::warn!("could not delete {}: {e}", p.display());
                        }
                    }
                    let after = match self.upload_tasks {
                        Some((s, a)) if s == seq => a,
                        _ => AfterUpload::of_view(self.settings.task()),
                    };
                    // URLRegexReplace and ResultForceHTTPS; AutoShortenURLLength shortens a long URL.
                    let opts = self.capture_view().result;
                    let result = result.map(|u| opts.url(&u));
                    let mut after = after;
                    if let Ok(u) = &result {
                        after.shorten |= opts.auto_shorten > 0 && u.chars().count() > opts.auto_shorten;
                    }
                    let next = match &result {
                        Ok(url) => self.next_url_step(UrlStep { orig: seq, destination: destination.clone(), url: url.clone(), shortened: None, stage: UrlStage::Upload, after }),
                        Err(_) => false,
                    };
                    if !next {
                        self.upload_done(el, seq, &destination, result, after);
                    }
                }
            }
            Reply::UploadInfo(record) => self.dialogs.up.record(*record),
            Reply::UploadCancelled { seq } => self.upload_cancelled(seq),
            Reply::Upload(r) => self.upload_reply(el, r),
            Reply::Recognized { tag: COPY_TEXT_TAG, result } => {
                // OCRHelper.OCR with the OCR options' Single line and Separate paragraphs.
                let o = crate::ocrwin::options(self.settings.task_doc());
                let none_found = matches!(&result, Ok(ocr) if ocr.text().trim().is_empty());
                let shown = match result {
                    Ok(ocr) if !ocr.text().trim().is_empty() => {
                        let text = lx_core::ocr::lines_text(&lx_core::ocr::text_lines(&ocr.regions()), o.single_line, o.separate_paragraphs);
                        log::info!("copied {} lines of recognised text", ocr.lines.len());
                        Ok(text)
                    }
                    Ok(_) => Err("No text found in the area".to_string()),
                    Err(e) => {
                        log::warn!("text recognition failed: {e}");
                        Err("Text recognition failed".to_string())
                    }
                };
                match self.pending_ocr.take() {
                    Some(c) => self.show_text_toast(el, c, shown),
                    // AsyncOCRImage: the text is copied, or the clipboard emptied when there is none.
                    None => match &shown {
                        Ok(text) => {
                            os::clipboard::set_text(text);
                        }
                        Err(_) if none_found => os::tools::clear_clipboard(),
                        Err(_) => {}
                    },
                }
            }
            Reply::Recognized { tag, result } => {
                if let Some(editor) = self.editors.get_mut(&tag) {
                    editor.set_text_result(result);
                    if let Some(w) = self.wins.values().find(|w| w.kind == WinKind::Editor(tag)) {
                        w.window.request_redraw();
                    }
                }
            }
            Reply::Loaded { purpose: LoadPurpose::Preview(id), capture, .. } => {
                self.dialogs.historywin.set_preview(id, capture.map(|c| (*c.bitmap).clone()));
                self.redraw_dialogs();
            }
            Reply::Loaded { purpose, capture, error, .. } => {
                if let Some(e) = error {
                    log::warn!("could not load the capture: {e}");
                    self.show_error_toast(el, e);
                }
                if let Some(capture) = capture {
                    match purpose {
                        LoadPurpose::Edit => self.open_editor(el, &capture),
                        LoadPurpose::Copy => {
                            os::clipboard::set_image(capture.bitmap.clone());
                        }
                        LoadPurpose::Preview(_) => {}
                        LoadPurpose::Pin => {
                            // ShareX's PinToScreen(filePath): placed by the options, not where it was taken.
                            self.pin_rect_pending = None;
                            self.open_pin(el, capture, None)
                        }
                    }
                }
            }
        }
    }

    /// While a shortcut is being recorded in settings, key presses belong to it.
    /// Returns true when the event was consumed.
    fn record_hotkey(&mut self, event: &winit::event::KeyEvent) -> bool {
        use winit::keyboard::{KeyCode, PhysicalKey};
        let Some(action) = self.dialogs.recording else { return false };
        let PhysicalKey::Code(code) = event.physical_key else { return true };
        let is_modifier = matches!(code, KeyCode::ControlLeft | KeyCode::ControlRight | KeyCode::ShiftLeft | KeyCode::ShiftRight | KeyCode::AltLeft | KeyCode::AltRight | KeyCode::SuperLeft | KeyCode::SuperRight);
        if is_modifier {
            return true;
        }
        // Print Screen only ever sends a key-up on Windows; everything else is taken on key-down.
        let wanted = if code == KeyCode::PrintScreen { !event.state.is_pressed() } else { event.state.is_pressed() && !event.repeat };
        if !wanted {
            return true;
        }
        if code == KeyCode::Escape {
            self.dialogs.recording = None;
            self.redraw_dialogs();
            return true;
        }
        let mut parts: Vec<String> = Vec::new();
        if self.modifiers.control_key() {
            parts.push("ctrl".into());
        }
        if self.modifiers.shift_key() {
            parts.push("shift".into());
        }
        if self.modifiers.alt_key() {
            parts.push("alt".into());
        }
        if self.modifiers.super_key() {
            parts.push("super".into());
        }
        parts.push(format!("{code:?}"));
        let combo = parts.join("+");
        if HotKey::from_str(&combo).is_err() {
            return true;
        }
        if let Some(why) = crate::hotkeys::blocks_typing(&combo) {
            self.dialogs.recording_note = Some(why);
            self.redraw_dialogs();
            return true;
        }
        if let Some(h) = action.hotkey_mut(&mut self.settings) {
            *h = combo;
        }
        self.dialogs.recording = None;
        if let Err(e) = self.settings.save() {
            log::error!("could not save settings: {e}");
        }
        self.register_hotkeys();
        self.redraw_dialogs();
        true
    }

    // ---- editor ----    /// Opens the editor on a capture, on the monitor the capture came from.
    pub fn open_editor(&mut self, el: &ActiveEventLoop, capture: &Capture) {
        self.open_editor_for(el, capture, None);
    }

    /// Where an editor's tool options live: the hotkey row's own Tools settings when it has
    /// them (ShareX's ToolsSettingsReference), else the defaults.
    fn options_owner(&self, row: Option<usize>) -> Option<usize> {
        row.filter(|i| self.settings.workflows.get(*i).is_some_and(|w| w.custom() && !w.task.bool("UseDefaultToolsSettings")))
    }

    /// The hotkey row an editor's options belong to, found again by name (rows can move), if it
    /// still keeps its own Tools settings.
    fn row_by_name(&self, name: Option<&str>) -> Option<usize> {
        let i = self.settings.workflows.iter().position(|w| Some(w.name.as_str()) == name)?;
        self.options_owner(Some(i))
    }

    fn editor_options(&self, row: Option<usize>) -> Option<serde_json::Value> {
        let path = "ToolsSettings.ImageEditorOptions";
        match self.options_owner(row) {
            Some(i) => self.settings.workflows[i].task.get(path).cloned(),
            None => self.settings.task_doc().get(path).cloned(),
        }
    }

    pub fn open_editor_for(&mut self, el: &ActiveEventLoop, capture: &Capture, row: Option<usize>) {
        let Some(gfx) = self.gfx.as_ref() else { return };
        let monitors = gfx.monitors();
        let centre = capture.rect.center();
        let Some(m) = monitors.iter().find(|m| m.rect.contains(centre)).or_else(|| monitors.iter().find(|m| m.primary)).or(monitors.first()).cloned() else { return };
        let device = gfx.device_index_for_monitor(&m.id);
        let source = if capture.title.is_empty() { capture.app.clone() } else { capture.title.clone() };
        let mut editor = Editor::new(capture.bitmap.clone(), source.clone(), self.dark);
        // The Image beautifier opens with the Background panel showing.
        editor.bg_open = self.editor_bg_next;
        editor.beautify = self.settings.beautify_options();
        if let Some(v) = self.editor_options(row) {
            editor.load_options(&v);
        }
        editor.options_row = self.options_owner(row).map(|i| self.settings.workflows[i].name.clone());
        // EditorWindow: maximised by default; AutoSizeWindow fits the image (maximised when it
        // cannot); RememberWindowState brings back the last size, place and maximised state.
        let opts = self.editor_options(row).unwrap_or_default();
        let ob = |k: &str, d: bool| opts.get(k).and_then(serde_json::Value::as_bool).unwrap_or(d);
        let on = |k: &str| opts.get(k).and_then(serde_json::Value::as_f64);
        let (mut w, mut h) = ((1280.0 * m.scale) as u32, (720.0 * m.scale) as u32);
        let mut place: Option<(i32, i32)> = None;
        let mut maximized = true;
        if ob("AutoSizeWindow", false) {
            let (fw, fh) = editor.preferred_window(u32::MAX, u32::MAX, m.scale);
            maximized = fw > m.rect.w as u32 || fh > m.rect.h as u32;
            (w, h) = (fw.min(m.rect.w as u32), fh.min(m.rect.h as u32));
        } else if ob("RememberWindowState", true) {
            if let (Some(sw), Some(sh)) = (on("WindowWidth").filter(|v| *v > 0.0), on("WindowHeight").filter(|v| *v > 0.0)) {
                (w, h) = ((sw * m.scale as f64) as u32, (sh * m.scale as f64) as u32);
            }
            if let (Some(x), Some(y)) = (on("WindowX"), on("WindowY")) {
                let r = Rect::new(x as i32, y as i32, w as i32, h as i32);
                if monitors.iter().any(|m| m.rect.intersect(&r).is_some()) {
                    place = Some((x as i32, y as i32));
                }
            }
            maximized = ob("IsWindowMaximized", true);
        }
        let (w, h) = (w.min(m.rect.w as u32).max(1), h.min(m.rect.h as u32).max(1));
        let pos = place.map(|(x, y)| PhysicalPosition::new(x, y)).unwrap_or_else(|| PhysicalPosition::new(m.rect.x + (m.rect.w - w as i32) / 2, m.rect.y + (m.rect.h - h as i32) / 2));
        // ShareX's title: "ShareX - Image Editor - {W}x{H}".
        let _ = &source;
        let title = format!("LawyerX - Image Editor - {}x{}", capture.bitmap.width(), capture.bitmap.height());
        let icon = winit::window::Icon::from_rgba(crate::logo::rgba(48), 48, 48).ok();
        let attrs = Window::default_attributes()
            .with_title(title)
            .with_visible(false)
            .with_active(std::env::var_os("LAWYERX_TEST_NOFOCUS").is_none())
            .with_position(pos)
            .with_inner_size(PhysicalSize::new(w, h))
            .with_maximized(maximized)
            .with_min_inner_size(PhysicalSize::new((780.0 * m.scale) as u32, (380.0 * m.scale) as u32))
            .with_theme(Some(if self.dark { winit::window::Theme::Dark } else { winit::window::Theme::Light }))
            .with_window_icon(icon);
        let window = match el.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(e) => {
                log::error!("could not create editor window: {e}");
                return;
            }
        };
        let size = window.inner_size();
        let surface = match self.painters[device].create_surface(hwnd_of(&window), size.width, size.height) {
            Ok(s) => s,
            Err(e) => {
                log::error!("could not create editor surface: {e}");
                return;
            }
        };
        let id = window.id();
        let (egui, input) = self.new_egui(&window, id, crate::gfx::ATLAS_EDITOR);
        let eid = self.next_editor;
        self.next_editor += 1;
        self.editors.insert(eid, editor);
        self.wins.insert(id, Win { window, kind: WinKind::Editor(eid), egui, input, surface, device, repaint_at: None, last_present: Instant::now(), frame_tex: None, monitor: Some(m) });
        // Draw before showing, so the window never appears empty.
        let t = Instant::now();
        self.render(id);
        if let Some(win) = self.wins.get(&id) {
            win.window.set_visible(true);
            win.window.request_redraw();
        }
        log::info!("editor opened in {:.2} ms", ms(t.elapsed()));
    }

    fn editor_requests(&mut self, id: WindowId, eid: u64) {
        // Tool options changed in the editor are kept as ShareX keeps them (ImageEditorOptions).
        let dirty = self.editors.get(&eid).filter(|e| e.options_dirty()).map(|e| e.options_row.clone());
        if let Some(row) = dirty {
            let path = "ToolsSettings.ImageEditorOptions";
            let mut v = self.editor_options(self.row_by_name(row.as_deref())).unwrap_or_else(|| serde_json::json!({}));
            if self.editors.get_mut(&eid).is_some_and(|e| e.take_options(&mut v)) {
                match self.row_by_name(row.as_deref()) {
                    Some(i) => self.settings.workflows[i].task.set(path, v),
                    None => self.settings.task_mut().set(path, v),
                }
                // Written to disk when the editor closes, not on every click.
                self.options_unsaved = true;
            }
        }
        let requests = match self.editors.get_mut(&eid) {
            Some(e) if !e.requests.is_empty() => std::mem::take(&mut e.requests),
            _ => return,
        };
        let device = self.wins.get(&id).map(|w| w.device).unwrap_or(0);
        for request in requests {
            match request {
                // MainViewModel.RequestClose: unsaved changes are asked about first.
                Request::Close => {
                    if self.editors.get(&eid).is_some_and(|e| e.general().exit_confirmation && e.is_dirty()) {
                        let ask = crate::boxes::Ask::Message {
                            text: "There are unsaved changes.

Would you like to save the changes before closing the image editor?".into(),
                            caption: "Exit Confirmation".into(),
                            buttons: crate::msgbox::Buttons::YesNoCancel,
                            icon: crate::msgbox::Icon::Warning,
                        };
                        self.boxes.ask(ask, crate::boxes::Then::EditorExit(eid));
                        continue;
                    }
                    self.close_window(id);
                    return;
                }
                Request::CloseAfterTask => {
                    self.close_window(id);
                    return;
                }
                Request::Recognize => {
                    if let Some(bitmap) = self.editors.get(&eid).map(|e| e.base.clone()) {
                        self.service(Job::Recognize { tag: eid, bitmap });
                    }
                }
                Request::Pin => {
                    if let Some(bitmap) = self.export_editor(eid, device) {
                        let rect = Rect::new(i32::MIN, i32::MIN, bitmap.width() as i32, bitmap.height() as i32);
                        let source = self.editors.get(&eid).map(|e| e.source.clone()).unwrap_or_default();
                        self.pending_pin = Some(Capture { bitmap: Arc::new(bitmap), rect, app: String::new(), title: source });
                        let _ = self.proxy.send_event(UserEvent::Wake);
                    }
                }
                Request::CopyText => {
                    if let Some(text) = self.editors.get_mut(&eid).and_then(|e| e.text_to_copy.take()) {
                        os::clipboard::set_text(&text);
                    }
                }
                Request::Copy { close } => {
                    let t = Instant::now();
                    if let Some(bitmap) = self.export_editor(eid, device) {
                        let bitmap = Arc::new(bitmap);
                        let ok = os::clipboard::set_image(bitmap.clone()).is_some();
                        log::info!("editor: exported {}x{} and copied in {:.2} ms (copied: {ok})", bitmap.width(), bitmap.height(), ms(t.elapsed()));
                    }
                    if close {
                        self.close_window(id);
                        return;
                    }
                }
                Request::PickImage => {
                    let Some(w) = self.wins.get(&id) else { continue };
                    let hwnd = hwnd_of(&w.window).0 as isize;
                    // The centre of the monitor the pointer is on, in the window's points.
                    let scale = w.window.scale_factor() as f32;
                    let origin = w.window.inner_position().map(|p| (p.x, p.y)).unwrap_or((0, 0));
                    let path = wins::pick_file(hwnd, "Select image", "Image files", "*.png;*.jpg;*.jpeg;*.bmp;*.gif;*.webp;*.ico;*.tif;*.tiff");
                    let centre = wins::monitor_rect_at(wins::cursor_pos()).map(|m| {
                        let c = m.center();
                        egui::pos2((c.x - origin.0) as f32 / scale, (c.y - origin.1) as f32 / scale)
                    });
                    let Some(path) = path else { continue };
                    let loaded = os::image::load(&path);
                    if let Some(ed) = self.editors.get_mut(&eid) {
                        match loaded {
                            Ok(bmp) => ed.insert_image(bmp, centre),
                            Err(e) => ed.image_load_failed(&e),
                        }
                    }
                    if let Some(w) = self.wins.get(&id) {
                        w.window.request_redraw();
                    }
                }
                Request::PickBackground => {
                    let Some(w) = self.wins.get(&id) else { continue };
                    let hwnd = hwnd_of(&w.window).0 as isize;
                    if let Some(path) = wins::pick_file(hwnd, "Select background image", "Image files", "*.png;*.jpg;*.jpeg;*.bmp;*.gif;*.webp;*.tif;*.tiff") {
                        if let Some(ed) = self.editors.get_mut(&eid) {
                            ed.set_background_image(path.display().to_string());
                        }
                    }
                    if let Some(w) = self.wins.get(&id) {
                        w.window.request_redraw();
                    }
                }
                Request::Transform(t) => {
                    // Annotations go into the image first, so they turn with it.
                    if let Some(flat) = self.export_editor_flat(eid, device) {
                        let turned = t.apply(&flat);
                        if let Some(ed) = self.editors.get_mut(&eid) {
                            ed.replace_base(turned);
                        }
                        if let Some(w) = self.wins.get(&id) {
                            w.window.request_redraw();
                        }
                    }
                }
                Request::Upload => {
                    let Some(dest) = self.settings.upload_destination().cloned() else {
                        // Nowhere to upload to yet: show where to add a destination.
                        self.pending_cmds.push(Cmd::Dialog(Dialog::CustomUploaders));
                        let _ = self.proxy.send_event(UserEvent::Wake);
                        continue;
                    };
                    if let Some(bitmap) = self.export_editor(eid, device) {
                        let source = self.editors.get(&eid).map(|e| e.source.clone()).unwrap_or_default();
                        let rect = Rect::new(0, 0, bitmap.width() as i32, bitmap.height() as i32);
                        let capture = Capture { bitmap: Arc::new(bitmap), rect, app: String::new(), title: source };
                        self.capture_seq += 1;
                        self.service(Job::Add { seq: self.capture_seq, capture: capture.clone(), save_dir: Some(self.settings.save_dir()), clipboard_generation: None, remember: self.settings.app().history, index_text: self.settings.app().index_text, upload: Some(dest), format: self.settings.save_format(), actions: Vec::new(), save_as: None });
                        self.pending_upload = true;
                        self.pending_toast = Some((capture, false));
                        let _ = self.proxy.send_event(UserEvent::Wake);
                    }
                }
                Request::Open => {
                    let Some(w) = self.wins.get(&id) else { continue };
                    let hwnd = hwnd_of(&w.window).0 as isize;
                    let Some(path) = wins::pick_file(hwnd, "Open image", "Image files", "*.png;*.jpg;*.jpeg;*.bmp;*.gif;*.webp;*.ico;*.tif;*.tiff") else { continue };
                    let loaded = os::image::load(&path);
                    if let Some(ed) = self.editors.get_mut(&eid) {
                        ed.opened(loaded.map_err(|e| e.to_string()), &path);
                    }
                    if let Some(w) = self.wins.get(&id) {
                        w.window.request_redraw();
                    }
                }
                // OnNewFromScreenshotRequested: the editor hides for 250 ms, then the capture.
                Request::NewFromScreenshot { region } => {
                    if self.overlay.is_some() || self.capture_to_editor.is_some() {
                        continue;
                    }
                    if let Some(w) = self.wins.get(&id) {
                        w.window.set_visible(false);
                    }
                    self.capture_to_editor = Some((eid, id));
                    let action = if region { Action::Region } else { Action::Fullscreen };
                    self.pending_delayed = Some((Delayed::Capture(Cmd::Capture(action)), Instant::now() + Duration::from_millis(250)));
                    let _ = self.proxy.send_event(UserEvent::Wake);
                }
                Request::SaveAs => {
                    let Some(w) = self.wins.get(&id) else { continue };
                    let hwnd = hwnd_of(&w.window).0 as isize;
                    if let Some(bitmap) = self.export_editor(eid, device) {
                        let source = self.editors.get(&eid).map(|e| e.source.clone()).unwrap_or_default();
                        let rect = Rect::new(0, 0, bitmap.width() as i32, bitmap.height() as i32);
                        let capture = Capture { bitmap: Arc::new(bitmap), rect, app: String::new(), title: source };
                        if let Some(services) = &self.services {
                            services.send(Job::Add { seq: 0, capture, save_dir: None, clipboard_generation: None, remember: self.settings.app().history, index_text: self.settings.app().index_text, upload: None, format: self.settings.save_format(), actions: Vec::new(), save_as: Some((hwnd, self.settings.save_dir())) });
                        }
                    }
                }
                Request::Save => {
                    if let Some(bitmap) = self.export_editor(eid, device) {
                        let source = self.editors.get(&eid).map(|e| e.source.clone()).unwrap_or_default();
                        let rect = Rect::new(0, 0, bitmap.width() as i32, bitmap.height() as i32);
                        let capture = Capture { bitmap: Arc::new(bitmap), rect, app: String::new(), title: source };
                        if let Some(services) = &self.services {
                            services.send(Job::Add { seq: 0, capture, save_dir: Some(self.settings.save_dir()), clipboard_generation: None, remember: self.settings.app().history, index_text: self.settings.app().index_text, upload: None, format: self.settings.save_format(), actions: Vec::new(), save_as: None });
                        }
                    }
                }
            }
        }
    }

    /// The editor window hidden for New from screenshot, shown and in front again.
    fn show_editor_again(&mut self, wid: WindowId) {
        if let Some(w) = self.wins.get(&wid) {
            w.window.set_visible(true);
            focus(&w.window);
            w.window.request_redraw();
        }
    }

    /// Draws annotation shapes into a capture with the editor's renderer.
    /// Draws annotation shapes into a capture with the editor's renderer (the capture back
    /// unchanged if that fails).
    fn flatten_annotations(&mut self, bitmap: lx_core::Bitmap, shapes: &[(lx_core::annotate::Shape, lx_core::annotate::Style)]) -> lx_core::Bitmap {
        let base = Arc::new(bitmap);
        let out = match (self.fonts.as_ref(), self.painters.first_mut()) {
            (Some(fonts), Some(painter)) => {
                let mut ed = Editor::new(base.clone(), String::new(), self.dark);
                for (shape, style) in shapes {
                    ed.doc.add(shape.clone(), *style);
                }
                ed.export(painter, fonts)
            }
            _ => None,
        };
        out.unwrap_or_else(|| {
            log::error!("could not draw the annotations into the capture");
            Arc::try_unwrap(base).unwrap_or_else(|a| (*a).clone())
        })
    }

    /// Without the Background panel's effect (rotate and flip).
    fn export_editor_flat(&mut self, eid: u64, device: usize) -> Option<lx_core::Bitmap> {
        let editor = self.editors.get(&eid)?;
        let fonts = self.fonts.as_ref()?;
        editor.export_flat(&mut self.painters[device], fonts)
    }

    fn export_editor(&mut self, eid: u64, device: usize) -> Option<lx_core::Bitmap> {
        let editor = self.editors.get_mut(&eid)?;
        let fonts = self.fonts.as_ref()?;
        let out = editor.export(&mut self.painters[device], fonts);
        if out.is_none() {
            log::error!("editor export failed");
        }
        out
    }

    /// FileUploadUseNamePattern: an uploaded file goes up named by the name pattern, keeping
    /// its extension.
    fn file_upload_name(&self, path: &std::path::Path) -> Option<String> {
        let v = self.capture_view();
        if !self.settings.task_doc().bool("UploadSettings.FileUploadUseNamePattern") {
            return None;
        }
        let ext = path.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
        let name = crate::pipeline::name_with(&v.name_pattern, crate::clock::Local::now(), "", "", &ext, &crate::settings::name_opts(&v));
        Some(if ext.is_empty() { name.trim_end_matches('.').to_string() } else { name })
    }

    fn upload_limits(&self) {
        use std::sync::atomic::Ordering::Relaxed;
        let app = self.settings.app_doc();
        crate::services::REPLACE_URL_CHARACTERS.store(self.settings.task_doc().bool("UploadSettings.FileUploadReplaceProblematicCharacters"), Relaxed);
        os::image::set_rotate_by_exif(app.bool("RotateImageByExifOrientationData"));
        os::clipboard::set_options(app.bool("UseAlternativeClipboardCopyImage"), app.bool("DefaultClipboardCopyImageFillBackground"), app.bool("UseAlternativeClipboardGetImage"));
        // ProxyInfo.GetWebProxy: none, the one given, or Windows' own.
        let (user, password) = (app.str("ProxySettings.Username"), app.str("ProxySettings.Password"));
        let proxy = match app.str("ProxySettings.ProxyMethod") {
            "Manual" => lx_core::net::proxy_url(app.str("ProxySettings.Host"), app.num("ProxySettings.Port").clamp(0.0, 65535.0) as u16, user, password),
            "Automatic" => wins::system_proxy().and_then(|h| lx_core::net::proxy_url(&h, 0, user, password)),
            _ => None,
        };
        lx_core::net::set_proxy(proxy);
        crate::services::UPLOAD_LIMIT.store(app.num("UploadLimit").clamp(0.0, 25.0) as u32, Relaxed);
        crate::services::UPLOAD_RETRIES.store(app.num("MaxUploadFailRetry").clamp(0.0, 5.0) as u32, Relaxed);
    }

    /// UploadManager.RunImageTask: an image that is not a capture through the default tasks,
    /// placed around the cursor (pin, card), with the last capture and any pending hotkey left
    /// as they were.
    pub(super) fn process_image(&mut self, bitmap: Arc<lx_core::Bitmap>, title: String) {
        let (w, h, c) = (bitmap.width() as i32, bitmap.height() as i32, wins::cursor_pos());
        let rect = Rect::new(c.x - w / 2, c.y - h / 2, w, h);
        let kept = (self.active_workflow.take(), self.forced_tasks.take(), self.last_capture.take(), self.last_capture_at.take(), self.last_capture_rect.take());
        self.deliver(Capture { bitmap, rect, app: String::new(), title }, Instant::now());
        (self.active_workflow, self.forced_tasks, self.last_capture, self.last_capture_at, self.last_capture_rect) = kept;
    }

    /// AutoClearClipboard: an upload task starts with an empty clipboard.
    pub(super) fn clear_clipboard_for_upload(&self) {
        if self.capture_view().result.clear_clipboard {
            os::clipboard::clear();
        }
    }

    /// TaskHelpers.PlayNotificationSoundAsync for the current task's settings.
    pub(super) fn play_sound(&self, sound: Sound) {
        let v = self.capture_view();
        use crate::packed::Wav;
        let (on, wav, i) = match sound {
            Sound::Capture => (v.sound_capture, Wav::Capture, 0),
            Sound::TaskCompleted => (v.sound_upload, Wav::TaskCompleted, 1),
            Sound::ActionCompleted => (v.sound_action, Wav::ActionCompleted, 2),
            Sound::Error => (v.sound_upload, Wav::Error, 3),
        };
        if !on || cfg!(test) || std::env::var_os("LAWYERX_TEST_NOSOUND").is_some() {
            return;
        }
        match &v.custom_sounds[i] {
            Some(p) => os::sound::play_file(p),
            None => os::sound::play_wav(crate::packed::wav(wav)),
        }
    }

    /// RecentTaskManager.Add: kept (if asked) and listed in the tray.
    pub(super) fn recent_task(&mut self, file: Option<&str>, url: Option<&str>) {
        if crate::recent::add(self.settings.app_mut(), file, url) {
            if let Err(e) = self.settings.save() {
                log::error!("could not save settings: {e}");
            }
            self.refresh_tray();
        }
    }

    /// The editor window's last normal size and place (RememberWindowState).
    fn note_editor_bounds(&mut self, id: WindowId) {
        let Some(w) = self.wins.get(&id) else { return };
        let WinKind::Editor(eid) = w.kind else { return };
        if w.window.is_minimized() == Some(true) || w.window.is_maximized() {
            return;
        }
        let (Ok(pos), size, scale) = (w.window.outer_position(), w.window.inner_size(), w.window.scale_factor()) else { return };
        if let Some(e) = self.editors.get_mut(&eid) {
            e.normal_bounds = Some((size.width as f64 / scale, size.height as f64 / scale, pos.x, pos.y));
        }
    }

    /// EditorWindow.SaveWindowState, into the editor's ImageEditorOptions.
    fn save_editor_window(&mut self, id: WindowId, eid: u64) {
        self.note_editor_bounds(id);
        let maximized = self.wins.get(&id).is_some_and(|w| w.window.is_maximized());
        let Some(e) = self.editors.get(&eid) else { return };
        let (bounds, row) = (e.normal_bounds, e.options_row.clone());
        let row = self.row_by_name(row.as_deref());
        let mut v = self.editor_options(row).unwrap_or_else(|| serde_json::json!({}));
        if !v.get("RememberWindowState").and_then(serde_json::Value::as_bool).unwrap_or(true) {
            return;
        }
        if let Some(o) = v.as_object_mut() {
            if let Some((w, h, x, y)) = bounds {
                o.insert("WindowWidth".into(), serde_json::json!(w.round()));
                o.insert("WindowHeight".into(), serde_json::json!(h.round()));
                o.insert("WindowX".into(), serde_json::json!(x));
                o.insert("WindowY".into(), serde_json::json!(y));
            }
            o.insert("IsWindowMaximized".into(), serde_json::json!(maximized));
        }
        let path = "ToolsSettings.ImageEditorOptions";
        match row {
            Some(i) => self.settings.workflows[i].task.set(path, v),
            None => self.settings.task_mut().set(path, v),
        }
        self.options_unsaved = true;
    }

    /// SaveWindowBounds: the main window's place and size (points), when it is neither
    /// minimised nor maximised.
    fn save_main_bounds(&mut self) {
        let Some(w) = self.main_window().and_then(|id| self.wins.get(&id)) else { return };
        if w.window.is_minimized() == Some(true) || w.window.is_maximized() {
            return;
        }
        let (Ok(pos), size, scale) = (w.window.outer_position(), w.window.inner_size(), w.window.scale_factor()) else { return };
        let (pw, ph) = ((size.width as f64 / scale).round() as i64, (size.height as f64 / scale).round() as i64);
        let app = self.settings.app_mut();
        app.set("MainFormPosition", format!("{}, {}", pos.x, pos.y));
        app.set("MainFormSize", format!("{pw}, {ph}"));
    }

    fn close_window(&mut self, id: WindowId) {
        if self.wins.get(&id).is_some_and(|w| w.kind == WinKind::Main) {
            self.save_main_bounds();
            if let Err(e) = self.settings.save() {
                log::error!("could not save settings: {e}");
            }
        }
        if let Some(eid) = self.wins.get(&id).and_then(|w| if let WinKind::Editor(e) = w.kind { Some(e) } else { None }) {
            self.save_editor_window(id, eid);
        }
        if let Some(win) = self.wins.remove(&id) {
            if let WinKind::Editor(eid) = win.kind {
                self.editors.remove(&eid);
                if std::mem::take(&mut self.options_unsaved) {
                    if let Err(e) = self.settings.save() {
                        log::error!("could not save settings: {e}");
                    }
                }
            }
            if let WinKind::Dialog(d) = win.kind {
                self.dialogs.closed(d);
                // Tool windows that share state (Analyze image and its options) draw again.
                if let Dialog::Utility(_) = d {
                    for w in self.wins.values().filter(|w| matches!(w.kind, WinKind::Dialog(Dialog::Utility(_)))) {
                        w.window.request_redraw();
                    }
                }
                if matches!(d, Dialog::Effects(_)) {
                    self.effects_closed();
                }
                // Closing the Auto capture window stops the run and its count.
                if d == Dialog::AutoCapture {
                    self.stop_auto_capture();
                    self.auto_count = 0;
                }
                if let Dialog::Upload(w) = d {
                    self.upload_closed(w);
                }
                if std::mem::take(&mut self.dialogs.video.save_pending) {
                    self.settings_changed();
                }
            }
            if win.kind == WinKind::Main {
                self.main = None;
            }
            if let WinKind::AfterCapture(aid) = win.kind {
                // Closed with the title bar: cancelled.
                self.afters.remove(&aid);
            }
            self.tool_window_closed(id, &win.kind);
            if let WinKind::Pin(pid) = win.kind {
                self.pins.remove(&pid);
                // Its options window goes with it (a modal of the pin in ShareX).
                if let Some(opts) = self.dialog_window(Dialog::PinOptions(pid)) {
                    self.close_window(opts);
                }
            }
            if let WinKind::Box(bid) = win.kind {
                self.boxes.closed(bid);
            }
            // Release the swap chain before its window goes away.
            let Win { surface, window, .. } = win;
            drop(surface);
            if let Some(gfx) = self.gfx.as_ref() {
                gfx.release_unused();
            }
            drop(window);
        }
    }
}
impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if !self.ready {
            self.init(el);
        }
    }

    fn user_event(&mut self, el: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::Hotkey(id) => {
                // HotkeyRepeatLimit: presses closer together than this (ms) are dropped.
                let limit = self.settings.app_doc().num("HotkeyRepeatLimit").max(0.0) as u64;
                if limit > 0 {
                    if self.last_hotkey.is_some_and(|t| t.elapsed() < Duration::from_millis(limit)) {
                        return;
                    }
                    self.last_hotkey = Some(Instant::now());
                }
                // DisableHotkeysOnFullscreen (HotkeyManager): a game or video in front keeps its keys.
                if self.settings.app_doc().bool("DisableHotkeysOnFullscreen") && wins::foreground_is_fullscreen() {
                    return;
                }
                if let Some(action) = self.hotkey_actions.get(&id).copied() {
                    self.run_action(el, action);
                }
            }
            UserEvent::Menu(id) if id.starts_with("atb:") => self.actions_bar_menu(el, &id[4..]),
            UserEvent::Menu(id) => {
                let cmd = id.strip_prefix("cmd:").and_then(|n| n.parse::<usize>().ok()).and_then(|n| self.tray_cmds.get(n).cloned());
                if let Some(cmd) = cmd {
                    self.run_cmd(el, cmd);
                }
            }
            UserEvent::TrayClick(double) => self.tray_click(el, double),
            UserEvent::TrayMiddleClick => {
                let job = self.settings.app().tray_middle_click;
                self.run_job(el, job);
            }
            UserEvent::TrayHover => self.refresh_tray(),
            UserEvent::Recorded(capture, result) => self.recorded(el, *capture, result),
            UserEvent::CommandPath(code, path) => self.file_command(el, code, path),
            UserEvent::Watched(row, path, move_file) => self.watched_file(row, path, move_file),
            UserEvent::Service(reply) => self.service_reply(el, reply),
            UserEvent::Ask(p) => self.on_ask(el, *p),
            UserEvent::Update(m) => self.update_msg(m),
            UserEvent::Command(code) => match code {
                command::SHOW => self.open_main(el),
                command::SETTINGS => self.open_dialog(el, Dialog::ApplicationSettings),
                command::PALETTE => self.open_palette(el),
                command::RECORD => self.run_action(el, Action::Record),
                command::RECORD_GIF => self.run_action(el, Action::RecordGif),
                command::PIN => self.pin_last(el),
                command::REGION => self.run_action(el, Action::Region),
                command::FULLSCREEN => self.run_action(el, Action::Fullscreen),
                command::WINDOW => self.run_action(el, Action::ActiveWindow),
                command::CANCEL => self.finish_overlay(Outcome::Cancelled),
                command::QUIT => el.exit(),
                command::UPDATE => self.update_now(None),
                command::UPDATE_DEV => self.update_now(Some(lx_core::update::Channel::Dev)),
                command::EDIT => self.edit_last(el),
                _ => {}
            },
            UserEvent::Repaint(id, delay) => {
                if let Some(win) = self.wins.get_mut(&id) {
                    if delay.is_zero() {
                        win.window.request_redraw();
                    } else if let Some(at) = Instant::now().checked_add(delay) {
                        win.repaint_at = Some(win.repaint_at.map_or(at, |t| t.min(at)));
                    }
                }
            }
            UserEvent::Snaps(serial, snaps) => {
                if let Some(ov) = self.overlay.as_mut().filter(|ov| ov.serial == serial) {
                    ov.session.set_snaps(snaps);
                    for w in self.wins.values().filter(|w| matches!(w.kind, WinKind::Overlay(_))) {
                        w.window.request_redraw();
                    }
                }
            }
            UserEvent::Wake => {
                os::clipboard::settle();
                // Only the place: the size was kept, and a move that changes nothing ends here.
                for (id, desktop) in std::mem::take(&mut self.recover) {
                    if let (Some(r), Some(w)) = (self.cover_rect(id, desktop), self.wins.get(&id)) {
                        w.window.set_outer_position(PhysicalPosition::new(r.x, r.y));
                    }
                }
                // A tool window's work that ended while it was hidden (the Inspect window's pick).
                let ctx = self.dialog_window(Dialog::Utility(crate::tools::Tool::InspectWindow)).and_then(|id| self.wins.get(&id)).map(|w| w.egui.clone());
                let requests = self.dialogs.utility.background(ctx.as_ref());
                if !requests.is_empty() {
                    self.handle_requests(requests, false);
                }
                // LAWYERX_TEST_NOWARM measures what the warm overlay windows cost at rest.
                if std::mem::take(&mut self.pending_warm) && std::env::var_os("LAWYERX_TEST_NOWARM").is_none() {
                    self.warm_overlays(el);
                }
                if std::mem::take(&mut self.pending_tray_menu) {
                    self.refresh_tray();
                    // After ready, off the start-up path: keep Explorer's entries pointing here.
                    wins::refresh_explorer_menu();
                }
                if let Some((capture, copied)) = self.pending_toast.take() {
                    self.show_toast(el, capture, copied);
                }
                self.tools_wake(el);
                for job in std::mem::take(&mut self.pending_jobs) {
                    self.run_job(el, job);
                }
                for id in std::mem::take(&mut self.pending_after) {
                    if let Some(w) = self.open_app_window(el, WinKind::AfterCapture(id), "LawyerX - After capture", (1040.0, 680.0), (820.0, 540.0)) {
                        // Topmost, as ShareX's.
                        if let Some(win) = self.wins.get(&w) {
                            win.window.set_window_level(WindowLevel::AlwaysOnTop);
                        }
                        self.show_new(w);
                    } else {
                        self.afters.remove(&id);
                    }
                }
                if let Some(capture) = self.pending_edit.take() {
                    let row = self.pending_edit_row.take();
                    self.open_editor_for(el, &capture, row);
                }
                if let Some(capture) = self.pending_pin.take() {
                    let at = self.pending_pin_at.take();
                    self.open_pin(el, capture, at);
                }
                for r in std::mem::take(&mut self.pending_pin_start) {
                    self.pin_start(el, r);
                }
                if self.pending_live.is_some_and(|(_, _, at)| Instant::now() >= at) && self.overlay.is_none() {
                    if let Some((rect, row, _)) = self.pending_live.take() {
                        self.run_delayed(el, Delayed::Live(rect, row));
                    }
                }
                if self.pending_pick_region && self.overlay.is_none() {
                    self.pending_pick_region = false;
                    self.run_delayed(el, Delayed::PickCustomRegion);
                }
                if self.pending_delayed.as_ref().is_some_and(|(_, at)| Instant::now() >= *at) && self.overlay.is_none() {
                    if let Some((delayed, _)) = self.pending_delayed.take() {
                        self.run_delayed(el, delayed);
                    }
                }
                if self.auto_next.is_some_and(|at| Instant::now() >= at) {
                    self.auto_capture_tick();
                }
                if let Some(msg) = self.pending_text_notice.take() {
                    self.show_notice(el, msg);
                }
                if self.scroll_select_at.is_some_and(|at| Instant::now() >= at) && self.overlay.is_none() {
                    self.scroll_select_at = None;
                    self.capture_now(el, Cmd::ScrollingCapture);
                }
                if self.pin_start_at.is_some_and(|at| Instant::now() >= at) && self.overlay.is_none() {
                    self.pin_start_at = None;
                    self.capture_now(el, Cmd::PinRegion);
                }
                if let Some((area, hwnd)) = self.pending_scroll.take() {
                    self.start_scrolling(el, area, hwnd);
                }
                if self.scrolling.as_ref().is_some_and(|s| Instant::now() >= s.next_at) {
                    self.scrolling_step();
                }
                for cmd in std::mem::take(&mut self.pending_cmds) {
                    self.run_cmd(el, cmd);
                }
                self.open_upload_windows(el);
                if self.pending_tray_click.is_some_and(|at| Instant::now() >= at) {
                    self.pending_tray_click = None;
                    let job = self.settings.app().tray_click;
                    self.run_job(el, job);
                }
                if let Some((capture, gif)) = self.pending_recording.take() {
                    self.start_recording(el, capture, gif);
                }
                if let Some(a) = self.pending_setup_action.take() {
                    self.setup_action(el, a);
                }
                if let Some(command) = self.pending_command.take() {
                    self.run_palette_command(el, command);
                }
                if self.pending_action.as_ref().is_some_and(|(_, at)| Instant::now() >= *at) {
                    if let Some((cmd, _)) = self.pending_action.take() {
                        self.capture_now(el, cmd);
                    }
                }
            }
        }
    }

    fn window_event(&mut self, _el: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(win) = self.wins.get_mut(&id) else { return };
        match &event {
            WindowEvent::RedrawRequested => {
                // Only draw overlay windows while a capture is in progress.
                if matches!(win.kind, WinKind::Overlay(_)) && self.overlay.is_none() {
                    return;
                }
                let kind = win.kind.clone();
                if kind == WinKind::RecBar {
                    self.recording_health();
                    if !self.recording_active() {
                        return;
                    }
                }
                if matches!(kind, WinKind::Toast) && self.toast.is_none() {
                    return;
                }
                self.render(id);
                return;
            }
            WindowEvent::CloseRequested if matches!(win.kind, WinKind::RecBar | WinKind::RecFrame) => return,
            // A Yes/No message box has no close answer: it stays (MessageBox.axaml.cs:404-419).
            WindowEvent::CloseRequested if matches!(win.kind, WinKind::Box(_)) => {
                if let WinKind::Box(bid) = win.kind {
                    if self.boxes.close_requested(bid) {
                        self.close_window(id);
                        self.box_outputs();
                    }
                }
                return;
            }
            // The editor's close button asks about unsaved changes as its Exit does.
            WindowEvent::CloseRequested if matches!(win.kind, WinKind::Editor(_)) => {
                if let WinKind::Editor(eid) = win.kind {
                    if let Some(e) = self.editors.get_mut(&eid) {
                        e.requests.push(crate::editor::Request::Close);
                    }
                    self.editor_requests(id, eid);
                }
                return;
            }
            WindowEvent::CloseRequested if win.kind == WinKind::RecSetup => {
                self.pending_setup_action = Some(crate::recsetup::SetupAction::Cancel);
                let _ = self.proxy.send_event(UserEvent::Wake);
                return;
            }
            // Minimising the Auto capture window hides it to the tray when that is set.
            WindowEvent::Resized(_) if win.kind == WinKind::Dialog(Dialog::AutoCapture) && win.window.is_minimized() == Some(true) && self.settings.app_doc().bool("AutoCaptureMinimizeToTray") => {
                win.window.set_visible(false);
            }
            WindowEvent::Moved(_) if win.kind == WinKind::ActionsBar => {
                self.clamp_actions_bar();
            }
            WindowEvent::Moved(_) if matches!(win.kind, WinKind::Editor(_)) => self.note_editor_bounds(id),
            WindowEvent::Resized(_) if matches!(win.kind, WinKind::Editor(_)) => {
                win.window.request_redraw();
                self.note_editor_bounds(id);
            }
            WindowEvent::HoveredFile(_) if win.kind == WinKind::ActionsBar => {
                self.atb_drop = true;
                win.window.request_redraw();
            }
            WindowEvent::HoveredFileCancelled if win.kind == WinKind::ActionsBar => {
                self.atb_drop = false;
                win.window.request_redraw();
            }
            WindowEvent::DroppedFile(path) if win.kind == WinKind::ActionsBar => {
                self.atb_drop = false;
                win.window.request_redraw();
                // UploadManager.DragDropUpload: files are uploaded.
                match self.settings.upload_destination().cloned() {
                    Some(dest) if path.is_file() => self.upload_path(dest, path.clone()),
                    Some(_) => {}
                    None => {
                        self.pending_text_notice = Some("No uploader is set up. Add one in Destinations first.".into());
                        let _ = self.proxy.send_event(UserEvent::Wake);
                    }
                }
                return;
            }
            // The image viewer closes when it loses the focus (ImageViewerWindow.axaml.cs:190).
            WindowEvent::Focused(false) if matches!(win.kind, WinKind::Box(_)) => {
                if let WinKind::Box(bid) = win.kind {
                    self.boxes.focus_lost(bid);
                    if self.boxes.finished(bid) {
                        self.close_window(id);
                        self.box_outputs();
                        return;
                    }
                }
            }
            WindowEvent::Focused(false) if win.kind == WinKind::RecSetup => {
                // Losing focus closes the open settings panel.
                if let Some(s) = self.rec_setup.as_mut() {
                    s.ui.close_panel();
                }
                win.window.request_redraw();
            }
            // Closing while capturing stops first (SCW.cs OnClosing).
            WindowEvent::CloseRequested if win.kind == WinKind::Dialog(Dialog::ScrollingCapture) && self.scrolling.is_some() => {
                self.scroll_close_after = true;
                self.scroll_start_stop();
                return;
            }
            // Activating the window stops a running capture (SCW.cs OnActivated).
            WindowEvent::Focused(true) if win.kind == WinKind::Dialog(Dialog::ScrollingCapture) && self.scrolling.as_ref().is_some_and(|s| !s.stop) => {
                self.scroll_start_stop();
            }
            WindowEvent::CloseRequested if matches!(win.kind, WinKind::Ruler(_)) => {
                self.close_ruler();
                return;
            }
            WindowEvent::CloseRequested => {
                if matches!(win.kind, WinKind::Overlay(_)) {
                    if self.overlay.is_some() {
                        self.finish_overlay(Outcome::Cancelled);
                    }
                } else {
                    self.close_window(id);
                }
                return;
            }
            WindowEvent::Resized(_) => win.window.request_redraw(),
            // An image dropped on the Background remover (BRW.cs:144-176).
            WindowEvent::DroppedFile(path) if win.kind == WinKind::Dialog(Dialog::BackgroundRemover) => {
                self.dialogs.bgremove.load_image(path);
                win.window.request_redraw();
                return;
            }
            WindowEvent::DroppedFile(path) => {
                let path = path.clone();
                self.dropped_file(id, path);
                return;
            }
            WindowEvent::HoveredFile(_) | WindowEvent::HoveredFileCancelled => {
                let over = matches!(event, WindowEvent::HoveredFile(_));
                self.drag_hover(id, over);
                return;
            }
            WindowEvent::ModifiersChanged(m) => self.modifiers = m.state(),
            WindowEvent::ThemeChanged(t) => {
                let dark = *t == winit::window::Theme::Dark;
                self.apply_theme(Some(dark));
                return;
            }
            WindowEvent::KeyboardInput { event: key, .. } if win.kind == WinKind::Dialog(Dialog::HotkeySettings) => {
                let key = key.clone();
                if self.record_hotkey(&key) {
                    return;
                }
            }
            WindowEvent::Focused(false) if win.kind == WinKind::Dialog(Dialog::HotkeySettings) && self.dialogs.recording.is_some() => {
                // Recording keeps keys from other programs: never past leaving the window.
                self.dialogs.recording = None;
                self.sync_hotkey_recording();
            }
            WindowEvent::Focused(false) if win.kind == WinKind::Palette => {
                // Like any launcher, the palette goes away when you click elsewhere.
                if std::env::var_os("LAWYERX_TEST_NOFOCUS").is_none() {
                    self.hide_palette();
                    return;
                }
            }
            WindowEvent::Focused(false) => {
                // Losing focus (Alt+Tab, Win key) must not leave a frozen screen behind.
                // But focus also moves between our own overlay windows, and the old one
                // is told it lost focus before the new one is told it gained it. So look
                // again in a moment instead of cancelling now.
                if matches!(win.kind, WinKind::Overlay(_)) && self.overlay.is_some() && std::env::var_os("LAWYERX_TEST_NOFOCUS").is_none() {
                    self.focus_check = Some(Instant::now() + Duration::from_millis(90));
                }
            }
            WindowEvent::ScaleFactorChanged { inner_size_writer, .. } => {
                // A window covering the desktop or a monitor keeps its pixel size when part of it
                // moves to a monitor of another DPI (winit would scale it by new/old; ShareX
                // re-applies the pixel size), and its place is set again once Windows has moved it.
                let cover = match &win.kind {
                    WinKind::Dialog(Dialog::Utility(t)) => t.cover(),
                    _ => None,
                };
                if let Some(desktop) = cover.map(|c| c == crate::tools::Cover::Desktop) {
                    // As cover_rect (the window is borrowed here).
                    let rect = if desktop { self.gfx.as_ref().and_then(|g| g.monitors().into_iter().map(|m| m.rect).reduce(|a, b| a.union(&b))) } else { win.monitor.as_ref().map(|m| m.rect) };
                    if let Some(r) = rect {
                        let _ = inner_size_writer.clone().request_inner_size(PhysicalSize::new(r.w as u32, r.h as u32));
                        self.recover.push((id, desktop));
                        let _ = self.proxy.send_event(UserEvent::Wake);
                    }
                }
                if let Some(gfx) = self.gfx.as_mut() {
                    gfx.invalidate_outputs();
                }
                // A pin stays pixel for pixel on a monitor with another scale (PTW.cs:122-131):
                // its size goes through winit's writer, which would otherwise scale it.
                if let (WindowEvent::ScaleFactorChanged { scale_factor, inner_size_writer }, WinKind::Pin(pid)) = (&event, &win.kind) {
                    if let Some(pin) = self.pins.get(pid) {
                        let (w, h) = pin.window_px(*scale_factor as f32);
                        let _ = inner_size_writer.clone().request_inner_size(PhysicalSize::new(w, h));
                    }
                }
            }
            _ => {}
        }
        let Some(win) = self.wins.get_mut(&id) else { return };
        let response = win.input.on_window_event(&win.window, &event);
        if response.repaint {
            win.window.request_redraw();
        }
    }

    fn exiting(&mut self, _el: &ActiveEventLoop) {
        if self.main_window().is_some() {
            self.save_main_bounds();
            let _ = self.settings.save();
        }
        // An open Image effects window keeps its presets.
        self.fx_exit();
        // The `%i` counter moved with the names it made.
        if self.settings.sync_counter() {
            if let Err(e) = self.settings.save() {
                log::error!("could not save settings: {e}");
            }
        }
        // Tool options changed in an editor that is still open.
        if std::mem::take(&mut self.options_unsaved) {
            if let Err(e) = self.settings.save() {
                log::error!("could not save settings: {e}");
            }
        }
        // A recording in progress is finalised, not lost.
        self.stop_recording();
        for t in self.finishing.drain(..) {
            let _ = t.join();
        }
        // An image copied from LawyerX must stay pasteable after LawyerX has gone.
        os::clipboard::flush();
        // Swap chains go before the windows they present to.
        for (_, win) in self.wins.drain() {
            let Win { surface, window, .. } = win;
            drop(surface);
            drop(window);
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        self.sync_hotkey_recording();
        self.open_boxes(el);
        // Any image promised to the clipboard (captures, the editor, history) becomes real
        // data once the event that copied it has been handled.
        os::clipboard::settle();
        let now = Instant::now();
        let mut next: Option<Instant> = None;
        if self.toast_next.is_some_and(|at| at <= now) {
            self.toast_tick();
        }
        // The recording's countdown, fixed duration and health, whether or not its toolbar
        // window draws.
        if self.recording.is_some() {
            self.recording_health();
        }
        // Recording a shortcut gives up after 20 s without a key; wake for that.
        if let Some(t) = self.keyrec_since {
            next = Some(t + Duration::from_secs(20) + Duration::from_millis(50));
        }
        // An unsaved last capture is kept for "edit last" and "pin last", but not forever:
        // a full-desktop image is tens of megabytes. (Saved ones are reloaded from disk.)
        if let Some(at) = self.last_capture_at.filter(|_| self.last_capture.is_some()) {
            let keep = std::env::var("LAWYERX_TEST_KEEP_LAST_SECS").ok().and_then(|v| v.parse().ok()).unwrap_or(120u64);
            let until = at + Duration::from_secs(keep);
            if now >= until {
                self.last_capture = None;
                self.last_capture_at = None;
                log::info!("released the unsaved last capture from memory");
            } else {
                next = Some(until);
            }
        }
        if let Some(at) = self.focus_check {
            if at <= now {
                self.focus_check = None;
                let ours = self.wins.values().any(|w| matches!(w.kind, WinKind::Overlay(_)) && w.window.has_focus());
                if self.overlay.is_some() && !ours {
                    self.finish_overlay(Outcome::Cancelled);
                }
            } else {
                next = Some(at);
            }
        }
        if let Some((_, _, at)) = self.pending_live {
            if at <= now && self.overlay.is_none() {
                let _ = self.proxy.send_event(UserEvent::Wake);
            } else if at > now {
                next = Some(next.map_or(at, |n: Instant| n.min(at)));
            }
        }
        if let Some((_, at)) = self.pending_delayed.as_ref().map(|(d, at)| (d, *at)) {
            // While an overlay is open the delayed capture waits; closing it sends a wake.
            if at <= now && self.overlay.is_none() {
                let _ = self.proxy.send_event(UserEvent::Wake);
            } else if at > now {
                next = Some(next.map_or(at, |n: Instant| n.min(at)));
            }
            // Otherwise an overlay is open; finish_overlay sends the wake when it closes.
        }
        if let Some(at) = self.auto_next {
            if at <= now {
                let _ = self.proxy.send_event(UserEvent::Wake);
            } else {
                next = Some(next.map_or(at, |n: Instant| n.min(at)));
            }
        }
        // Waiting while a capture overlay is open; its end wakes the loop.
        for at in [self.scroll_select_at, self.pin_start_at].into_iter().flatten().filter(|_| self.overlay.is_none()) {
            if at <= now {
                let _ = self.proxy.send_event(UserEvent::Wake);
            } else {
                next = Some(next.map_or(at, |n: Instant| n.min(at)));
            }
        }
        if let Some(at) = self.scrolling.as_ref().map(|s| s.next_at) {
            if at <= now {
                let _ = self.proxy.send_event(UserEvent::Wake);
            } else {
                next = Some(next.map_or(at, |n: Instant| n.min(at)));
            }
        }
        if let Some(at) = self.pending_tray_click {
            if at <= now {
                let _ = self.proxy.send_event(UserEvent::Wake);
            } else {
                next = Some(next.map_or(at, |n: Instant| n.min(at)));
            }
        }
        if let Some((_, at)) = self.pending_action.as_ref().map(|(c, at)| (c, *at)) {
            if at <= now {
                let _ = self.proxy.send_event(UserEvent::Wake);
            } else {
                next = Some(next.map_or(at, |n: Instant| n.min(at)));
            }
        }
        for win in self.wins.values_mut() {
            if let Some(at) = win.repaint_at {
                if at <= now {
                    win.repaint_at = None;
                    win.window.request_redraw();
                } else {
                    next = Some(next.map_or(at, |n| n.min(at)));
                }
            }
        }
        // The toast's timers and a delayed recording start (merged last, so nothing above
        // replaces them).
        if let Some(at) = self.toast_next {
            next = Some(next.map_or(at, |n: Instant| n.min(at)));
        }
        if let Some(at) = self.recording_next_check(now) {
            next = Some(next.map_or(at, |n: Instant| n.min(at)));
        }
        el.set_control_flow(match next {
            Some(at) => ControlFlow::WaitUntil(at),
            None => ControlFlow::Wait,
        });
    }
}

/// What a toast action needs, taken before the toast closes (ShareX copies the image first).
struct ToastJob {
    action: toast::ClickAction,
    capture: Option<Capture>,
    file: Option<std::path::PathBuf>,
    url: Option<String>,
}

impl ToastJob {
    fn of(t: &Toast, action: toast::ClickAction) -> Option<Self> {
        t.can_run(action).then(|| ToastJob { action, capture: t.capture.clone(), file: t.file().cloned(), url: t.url().map(String::from) })
    }
}

/// A capture waiting in its After capture window.
struct PendingAfter {
    ui: crate::aftercapture::AfterWin,
    capture: Capture,
    since: Instant,
    row: Option<usize>,
    /// The task's settings (the hotkey's own, or the defaults), changed on Continue.
    doc: crate::tasksettings::TaskDoc,
    /// A window capture (named with the window pattern).
    window: bool,
}

impl App {
    /// Opens the After capture window for this capture (TaskHelpers.ShowAfterCaptureWindow).
    fn ask_after_capture(&mut self, capture: Capture, since: Instant, row: Option<usize>, doc: crate::tasksettings::TaskDoc, window: bool) {
        let flags: Vec<String> = doc.flags("AfterCaptureJob").into_iter().map(String::from).collect();
        let upload: Vec<String> = doc.flags("AfterUploadJob").into_iter().map(String::from).collect();
        let destinations: Vec<String> = self.settings.destinations.iter().map(|d| d.name.clone()).collect();
        let view = crate::tasksettings::TaskView::of(&doc);
        let pattern = if window && !view.name_pattern_window.trim().is_empty() { view.name_pattern_window.clone() } else { self.settings.format_of(&view).pattern };
        let full = pipeline::name_from_pattern(&pattern, crate::clock::Local::now(), &capture.app, &capture.title, "x");
        let name = full.strip_suffix(".x").unwrap_or(&full).to_string();
        let ui = crate::aftercapture::AfterWin::new(Some(capture.bitmap.clone()), false, flags, upload, destinations, self.settings.upload_to.as_deref(), name);
        self.after_seq += 1;
        let id = self.after_seq;
        self.afters.insert(id, PendingAfter { ui, capture, since, row, doc, window });
        self.pending_after.push(id);
        let _ = self.proxy.send_event(UserEvent::Wake);
    }

    /// Continue, Copy image or Cancel in an After capture window.
    fn after_capture_done(&mut self, win: WindowId, id: u64) {
        let Some(mut a) = self.afters.remove(&id) else { return };
        self.close_window(win);
        match a.ui.result.take() {
            Some(crate::aftercapture::AfterResult::Continue { capture, upload, destination, name }) => {
                a.doc.set("AfterCaptureJob", if capture.is_empty() { "None".to_string() } else { capture.join(", ") });
                a.doc.set("AfterUploadJob", if upload.is_empty() { "None".to_string() } else { upload.join(", ") });
                let view = crate::tasksettings::TaskView::of(&a.doc);
                let dest = destination.or_else(|| self.settings.upload_to.clone());
                let tasks = crate::settings::Tasks::of(&view, dest.as_deref());
                self.after_override = Some((a.row, view, tasks, name, a.window));
                self.deliver(a.capture, a.since);
            }
            Some(crate::aftercapture::AfterResult::CopyImage) => {
                os::clipboard::set_image(a.capture.bitmap.clone());
                let _ = self.proxy.send_event(UserEvent::Wake);
            }
            _ => {}
        }
    }
}

impl App {
    /// ATWI.Toggle: open the Actions toolbar, or close it.
    fn toggle_actions_bar(&mut self, el: &ActiveEventLoop) {
        if let Some(id) = self.actions_bar.take() {
            self.close_window(id);
            if let Err(e) = self.settings.save() {
                log::error!("could not save settings: {e}");
            }
            return;
        }
        let Some(gfx) = self.gfx.as_ref() else { return };
        let monitors = gfx.monitors();
        let d = self.settings.app_doc();
        let saved = crate::tasksettings::parse_rect(&format!("{}, 0, 0", d.str("ActionsToolbarPosition")));
        let saved = lx_core::Point::new(saved.x, saved.y);
        let topmost = d.bool("ActionsToolbarStayTopMost");
        // A saved spot inside a work area, else the bottom-right of the screen under the pointer.
        let cursor = wins::cursor_pos();
        let m = monitors.iter().find(|m| m.rect.contains(cursor)).or_else(|| monitors.iter().find(|m| m.primary)).or(monitors.first()).cloned();
        let Some(m) = m else { return };
        let device = gfx.device_index_for_monitor(&m.id);
        let size = PhysicalSize::new((300.0 * m.scale) as u32, (crate::actionsbar::HEIGHT * m.scale).round() as u32);
        let use_saved = (saved.x != 0 || saved.y != 0) && wins::work_area_at(saved).is_some_and(|w| w.contains(saved));
        let work = wins::work_area_at(m.rect.center()).unwrap_or(m.rect);
        let pos = if use_saved { PhysicalPosition::new(saved.x, saved.y) } else { PhysicalPosition::new(work.right() - size.width as i32, work.bottom() - size.height as i32) };
        let attrs = Window::default_attributes()
            .with_title("LawyerX - Actions toolbar")
            .with_decorations(false)
            .with_resizable(false)
            .with_visible(false)
            .with_position(pos)
            .with_inner_size(size)
            .with_window_level(if topmost { WindowLevel::AlwaysOnTop } else { WindowLevel::Normal })
            .with_skip_taskbar(true)
            .with_undecorated_shadow(true)
            .with_corner_preference(CornerPreference::RoundSmall);
        let window = match el.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(e) => {
                log::error!("could not create the actions toolbar: {e}");
                return;
            }
        };
        let hwnd = hwnd_of(&window);
        let Some(surface) = self.painters.get(device).and_then(|p| p.create_surface(hwnd, size.width, size.height).map_err(|e| log::error!("could not create the actions toolbar surface: {e}")).ok()) else { return };
        let id = window.id();
        let (egui, input) = self.new_egui(&window, id, crate::gfx::ATLAS_UI);
        self.wins.insert(id, Win { window, kind: WinKind::ActionsBar, egui, input, surface, device, repaint_at: None, last_present: Instant::now(), frame_tex: None, monitor: Some(m.clone()) });
        self.actions_bar = Some(id);
        // The first frame measures it; it is then sized, shown and activated.
        self.render(id);
        if let Some(w) = self.wins.get(&id) {
            if !use_saved {
                // Bottom-right, now its width is known.
                let s = w.window.outer_size();
                w.window.set_outer_position(PhysicalPosition::new(work.right() - s.width as i32, work.bottom() - s.height as i32));
            }
            w.window.set_visible(true);
            // Out of Alt+Tab, after winit has set its own styles.
            wins::make_tool_window(hwnd_of(&w.window).0 as isize, false);
            w.window.focus_window();
        }
        self.clamp_actions_bar();
    }

    /// After a frame: fit the width, then act on the click.
    fn actions_bar_after_frame(&mut self, id: WindowId, action: Option<crate::actionsbar::BarAction>, width: f32) {
        use crate::actionsbar::BarAction as B;
        if let Some(w) = self.wins.get(&id) {
            let s = w.window.scale_factor() as f32;
            let want = PhysicalSize::new((width * s).round().max(1.0) as u32, (crate::actionsbar::HEIGHT * s).round() as u32);
            if w.window.inner_size() != want {
                // Grows to the left when it sits at the bottom-right (it keeps inside the screen).
                let _ = w.window.request_inner_size(want);
                w.window.request_redraw();
                self.clamp_actions_bar();
            }
        }
        match action {
            Some(B::Drag) => {
                if let Some(w) = self.wins.get(&id) {
                    let _ = w.window.drag_window();
                }
            }
            Some(B::Close) => {
                self.actions_bar = Some(id);
                self.pending_cmds.push(Cmd::ToggleActionsToolbar);
                let _ = self.proxy.send_event(UserEvent::Wake);
            }
            Some(B::Run(job)) => {
                self.pending_jobs.push(job);
                let _ = self.proxy.send_event(UserEvent::Wake);
            }
            Some(B::Menu) => {
                let Some(hwnd) = self.wins.get(&id).map(|w| hwnd_of(&w.window).0 as isize) else { return };
                use tray_icon::menu::ContextMenu;
                let d = self.settings.app_doc();
                let menu = Menu::new();
                let _ = menu.append(&MenuItem::with_id("atb:close", "Close", true, None));
                let _ = menu.append(&PredefinedMenuItem::separator());
                let _ = menu.append(&CheckMenuItem::with_id("atb:lock", "Lock position", true, d.bool("ActionsToolbarLockPosition"), None));
                let _ = menu.append(&CheckMenuItem::with_id("atb:top", "Stay on top", true, d.bool("ActionsToolbarStayTopMost"), None));
                let _ = menu.append(&CheckMenuItem::with_id("atb:startup", "Open at LawyerX startup", true, d.bool("ActionsToolbarRunAtStartup"), None));
                let _ = menu.append(&PredefinedMenuItem::separator());
                let _ = menu.append(&MenuItem::with_id("atb:edit", "Edit...", true, None));
                unsafe {
                    menu.show_context_menu_for_hwnd(hwnd, None);
                }
            }
            None => {}
        }
    }

    /// The toolbar's menu (ATW.cs:147-206).
    fn actions_bar_menu(&mut self, el: &ActiveEventLoop, what: &str) {
        let flip = |s: &mut crate::settings::Settings, key: &str| {
            let on = !s.app_doc().bool(key);
            s.app_mut().set(key, on);
            on
        };
        match what {
            "close" => {
                if self.actions_bar.is_some() {
                    self.toggle_actions_bar(el);
                }
            }
            "lock" => {
                flip(&mut self.settings, "ActionsToolbarLockPosition");
            }
            "top" => {
                let on = flip(&mut self.settings, "ActionsToolbarStayTopMost");
                if let Some(w) = self.actions_bar.and_then(|id| self.wins.get(&id)) {
                    w.window.set_window_level(if on { WindowLevel::AlwaysOnTop } else { WindowLevel::Normal });
                    wins::make_tool_window(hwnd_of(&w.window).0 as isize, false);
                }
            }
            "startup" => {
                flip(&mut self.settings, "ActionsToolbarRunAtStartup");
            }
            "edit" => self.open_dialog(el, Dialog::ActionsToolbarEditor),
            _ => return,
        }
        if let Err(e) = self.settings.save() {
            log::error!("could not save settings: {e}");
        }
    }

    /// Keeps the toolbar inside the work area of its screen and remembers where it is.
    fn clamp_actions_bar(&mut self) {
        let Some(w) = self.actions_bar.and_then(|id| self.wins.get(&id)) else { return };
        let Ok(p) = w.window.outer_position() else { return };
        let size = w.window.outer_size();
        let work = wins::work_area_at(lx_core::Point::new(p.x, p.y)).unwrap_or(Rect::new(p.x, p.y, size.width as i32, size.height as i32));
        let x = p.x.clamp(work.x, (work.right() - size.width as i32).max(work.x));
        let y = p.y.clamp(work.y, (work.bottom() - size.height as i32).max(work.y));
        if (x, y) != (p.x, p.y) {
            w.window.set_outer_position(PhysicalPosition::new(x, y));
        }
        self.settings.app_mut().set("ActionsToolbarPosition", format!("{x}, {y}"));
    }
}


/// The bounds of the pixels that are not fully see-through, as (x, y, w, h).
fn opaque_bounds(b: &lx_core::Bitmap) -> Option<(u32, u32, u32, u32)> {
    let (w, h) = (b.width() as usize, b.height() as usize);
    let px = b.bgra();
    let a = |x: usize, y: usize| px[(y * w + x) * 4 + 3] != 0;
    let top = (0..h).find(|&y| (0..w).any(|x| a(x, y)))?;
    let bottom = (0..h).rev().find(|&y| (0..w).any(|x| a(x, y)))?;
    let left = (0..w).find(|&x| (top..=bottom).any(|y| a(x, y)))?;
    let right = (0..w).rev().find(|&x| (top..=bottom).any(|y| a(x, y)))?;
    Some((left as u32, top as u32, (right - left + 1) as u32, (bottom - top + 1) as u32))
}

/// UploadManager.UploadText's custom text: `%input` in the format becomes the text (HTML-encoded
/// when asked); no format, the text as it is.
fn custom_text(format: &str, encode: bool, text: String) -> String {
    if format.is_empty() {
        return text;
    }
    let input = if encode { text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;") } else { text };
    format.replace("%input", &input)
}

#[cfg(test)]
mod custom_text_tests {
    #[test]
    fn the_custom_text_wraps_the_input() {
        assert_eq!(super::custom_text("", true, "a<b".into()), "a<b");
        assert_eq!(super::custom_text("<pre>%input</pre>", true, "a<b".into()), "<pre>a&lt;b</pre>");
        assert_eq!(super::custom_text("> %input", false, "a<b".into()), "> a<b");
    }
}
