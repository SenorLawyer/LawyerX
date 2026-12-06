//! User settings, stored as readable JSON.
//!
//! Location, first match wins:
//! 1. `LAWYERX_HOME` environment variable (used by tests and benchmarks),
//! 2. a `data` folder next to the executable (portable mode),
//! 3. the per-user config directory (`%APPDATA%\LawyerX` on Windows).

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use crate::jobs::Job;
use crate::appsettings::{AppDoc, AppView};
use crate::tasksettings::{self, TaskDoc, TaskView};

/// ShareX's default hotkey list (HotkeyManager.GetDefaultHotkeyList), then LawyerX's palette.
pub fn default_hotkeys() -> Vec<Workflow> {
    [
        (Job::RectangleRegion, "ctrl+PrintScreen"),
        (Job::PrintScreen, "PrintScreen"),
        (Job::ActiveWindow, "alt+PrintScreen"),
        (Job::ScreenRecorder, "shift+PrintScreen"),
        (Job::ScreenRecorderGIF, "ctrl+shift+PrintScreen"),
        (Job::CommandPalette, "alt+shift+Space"),
    ]
    .into_iter()
    .map(|(job, keys)| Workflow { job, hotkey: keys.into(), ..Default::default() })
    .collect()
}

/// Brings a settings file of any earlier layout up to date, in place: first the hotkey list,
/// then the task settings.
fn migrate(v: &mut serde_json::Value) {
    migrate_hotkeys(v);
    migrate_tasks(v);
    if let Some(obj) = v.as_object_mut() {
        crate::appsettings::migrate(obj);
    }
}

/// Settings files written before task settings moved into ShareX's shape kept the after
/// capture tasks, image, capture and recording settings as separate fields, and a workflow's
/// own steps as `custom`, `delay_s` and `tasks`. Moves them into the task documents, in place.
fn migrate_tasks(v: &mut serde_json::Value) {
    use serde_json::Value;
    let Some(obj) = v.as_object_mut() else { return };
    let flat = ["copy_to_clipboard", "save_to_disk", "show_card", "card_seconds", "copy_link", "capture_delay_s", "after_open_editor", "after_pin", "after_copy_file", "after_copy_path", "after_show_in_folder", "after_ocr", "open_link", "name_pattern", "image_format", "jpeg_quality", "auto_jpeg_kb", "after_beautify", "show_cursor"];
    let old_recording = obj.get("recording").and_then(|r| r.as_object()).is_some_and(|r| r.contains_key("fps") || r.contains_key("gif_fps"));
    if !obj.contains_key("default_task") && (flat.iter().any(|k| obj.contains_key(*k)) || old_recording) {
        let b = |k: &str, d: bool| obj.get(k).and_then(Value::as_bool).unwrap_or(d);
        let n = |k: &str, d: f64| obj.get(k).and_then(Value::as_f64).unwrap_or(d);
        let mut doc = TaskDoc::default();
        // LawyerX's defaults of that time, where a field was never saved.
        let uploading = obj.get("upload_to").is_some_and(|u| u.is_string());
        let steps = [
            ("BeautifyImage", b("after_beautify", false)),
            ("AnnotateImage", b("after_open_editor", false)),
            ("CopyImageToClipboard", b("copy_to_clipboard", true)),
            ("PinToScreen", b("after_pin", false)),
            ("SaveImageToFile", b("save_to_disk", true)),
            ("CopyFileToClipboard", b("after_copy_file", false)),
            ("CopyFilePathToClipboard", b("after_copy_path", false)),
            ("ShowInExplorer", b("after_show_in_folder", false)),
            ("DoOCR", b("after_ocr", false)),
            ("UploadImageToHost", uploading),
        ];
        for (flag, on) in steps {
            doc.set_flag("AfterCaptureJob", tasksettings::AFTER_CAPTURE, flag, on);
        }
        doc.set_flag("AfterUploadJob", tasksettings::AFTER_UPLOAD, "CopyURLToClipboard", b("copy_link", true));
        doc.set_flag("AfterUploadJob", tasksettings::AFTER_UPLOAD, "OpenURL", b("open_link", false));
        doc.set("GeneralSettings.ShowToastNotificationAfterTaskCompleted", b("show_card", true));
        doc.set("GeneralSettings.ToastWindowDuration", n("card_seconds", 5.0));
        let format = obj.get("image_format").and_then(Value::as_str).unwrap_or("png").to_string();
        doc.set("ImageSettings.ImageFormat", if format == "jpeg" { "JPEG" } else { "PNG" });
        doc.set("ImageSettings.ImageAutoUseJPEG", format == "auto");
        doc.set("ImageSettings.ImageJPEGQuality", n("jpeg_quality", 90.0));
        doc.set("ImageSettings.ImageAutoUseJPEGSize", n("auto_jpeg_kb", 2048.0));
        doc.set("CaptureSettings.ShowCursor", b("show_cursor", false));
        doc.set("CaptureSettings.ScreenshotDelay", n("capture_delay_s", 0.0));
        let rec = obj.get("recording").cloned().unwrap_or(Value::Null);
        doc.set("CaptureSettings.ScreenRecordFPS", rec.get("fps").and_then(Value::as_f64).unwrap_or(30.0));
        doc.set("CaptureSettings.GIFFPS", rec.get("gif_fps").and_then(Value::as_f64).unwrap_or(15.0));
        doc.set("CaptureSettings.ScreenRecordShowCursor", rec.get("cursor").and_then(Value::as_bool).unwrap_or(true));
        doc.set("CaptureSettings.ScreenRecordSystemAudio", rec.get("system_audio").and_then(Value::as_bool).unwrap_or(false));
        let pattern = obj.get("name_pattern").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| crate::pipeline::DEFAULT_PATTERN.to_string());
        doc.set("UploadSettings.NameFormatPattern", pattern);
        for k in flat {
            obj.remove(k);
        }
        if let Some(r) = obj.get_mut("recording").and_then(|r| r.as_object_mut()) {
            for k in ["fps", "gif_fps", "cursor", "system_audio"] {
                r.remove(k);
            }
        }
        obj.insert("default_task".into(), doc.0);
    }
    // A workflow's own steps become its own after capture tasks; its delay, its own capture
    // settings.
    // A row's own capture settings start from the default ones.
    let base_capture = obj.get("default_task").and_then(|d| d.get("CaptureSettings")).filter(|c| c.is_object()).cloned().unwrap_or_else(|| tasksettings::sharex_defaults()["CaptureSettings"].clone());
    let base_general = obj.get("default_task").and_then(|d| d.get("GeneralSettings")).filter(|c| c.is_object()).cloned().unwrap_or_else(|| tasksettings::sharex_defaults()["GeneralSettings"].clone());
    let default_card = base_general.get("ShowToastNotificationAfterTaskCompleted").and_then(Value::as_bool).unwrap_or(true);
    let Some(rows) = obj.get_mut("workflows").and_then(|w| w.as_array_mut()) else { return };
    for row in rows {
        let Some(r) = row.as_object_mut() else { continue };
        if r.contains_key("task") || !(r.contains_key("custom") || r.contains_key("tasks") || r.contains_key("delay_s")) {
            continue;
        }
        let custom = r.remove("custom").and_then(|c| c.as_bool()).unwrap_or(false);
        let steps = r.remove("tasks").unwrap_or(Value::Null);
        let delay = r.remove("delay_s").and_then(|d| d.as_f64()).unwrap_or(0.0);
        let mut doc = TaskDoc::default();
        if custom {
            let b = |k: &str, d: bool| steps.get(k).and_then(Value::as_bool).unwrap_or(d);
            doc.set("UseDefaultAfterCaptureJob", false);
            for (flag, on) in [
                ("BeautifyImage", b("beautify", false)),
                ("AnnotateImage", b("open_editor", false)),
                ("CopyImageToClipboard", b("copy_image", true)),
                ("PinToScreen", b("pin", false)),
                ("SaveImageToFile", b("save", true)),
                ("CopyFileToClipboard", b("copy_file", false)),
                ("CopyFilePathToClipboard", b("copy_path", false)),
                ("ShowInExplorer", b("show_in_folder", false)),
                ("DoOCR", b("copy_text", false)),
                ("UploadImageToHost", steps.get("upload").is_some_and(Value::is_string)),
            ] {
                doc.set_flag("AfterCaptureJob", tasksettings::AFTER_CAPTURE, flag, on);
            }
            // A workflow could hide the card shown after a capture: its own notification settings.
            let card = b("show_card", true);
            if card != default_card {
                doc.set("UseDefaultGeneralSettings", false);
                let mut general = base_general.clone();
                if let Some(g) = general.as_object_mut() {
                    g.insert("ShowToastNotificationAfterTaskCompleted".into(), card.into());
                }
                doc.set("GeneralSettings", general);
            }
            if delay > 0.0 {
                doc.set("UseDefaultCaptureSettings", false);
                let mut capture = base_capture.clone();
                if let Some(c) = capture.as_object_mut() {
                    c.insert("ScreenshotDelay".into(), delay.into());
                }
                doc.set("CaptureSettings", capture);
            }
        }
        r.insert("task".into(), doc.0);
    }
}

/// Settings files written before the hotkey list had a fixed set of shortcuts (`hotkeys`, an
/// object) and workflows with a `capture` kind. Turns them into rows of the list, in place.
fn migrate_hotkeys(v: &mut serde_json::Value) {
    let Some(obj) = v.as_object_mut() else { return };
    let Some(old) = obj.get("hotkeys").and_then(|h| h.as_object()).cloned() else { return };
    let mut rows = Vec::new();
    for (key, job) in [("region", "RectangleRegion"), ("fullscreen", "PrintScreen"), ("window", "ActiveWindow"), ("record", "ScreenRecorder"), ("record_gif", "ScreenRecorderGIF"), ("last_region", "LastRegion"), ("palette", "CommandPalette")] {
        // Keys never saved were the defaults of that time.
        let default = match key {
            "region" => "PrintScreen",
            "fullscreen" => "ctrl+PrintScreen",
            "window" => "alt+PrintScreen",
            "record" => "shift+PrintScreen",
            "record_gif" => "ctrl+shift+PrintScreen",
            "palette" => "alt+shift+Space",
            _ => "",
        };
        let keys = old.get(key).and_then(|k| k.as_str()).unwrap_or(default);
        if !keys.is_empty() {
            rows.push(serde_json::json!({ "job": job, "hotkey": keys, "name": "" }));
        }
    }
    let workflows = obj.get("workflows").and_then(|w| w.as_array()).cloned().unwrap_or_default();
    for mut w in workflows {
        let Some(wo) = w.as_object_mut() else { continue };
        let capture = wo.remove("capture").and_then(|c| c.as_str().map(str::to_string)).unwrap_or_else(|| "region".into());
        let job = match capture.as_str() {
            "window" => "ActiveWindow",
            "fullscreen" => "PrintScreen",
            "last_region" => "LastRegion",
            "active_monitor" => "ActiveMonitor",
            "scrolling_capture" => "ScrollingCapture",
            "ocr" => "OCR",
            "qr_scan" => "QRCodeScanRegion",
            "color_picker" => "ScreenColorPicker",
            "ruler" => "Ruler",
            "pin_region" => "PinToScreenFromScreen",
            "upload_clipboard" => "ClipboardUpload",
            _ => "RectangleRegion",
        };
        wo.insert("job".into(), job.into());
        // A workflow always had its own steps.
        wo.insert("custom".into(), true.into());
        rows.push(w);
    }
    obj.remove("hotkeys");
    obj.insert("workflows".into(), serde_json::Value::Array(rows));
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum ThemePref {
    #[default]
    System,
    Dark,
    Light,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    /// The application settings (ShareX's ApplicationConfig, in its own shape). Read them with
    /// `app()`, change them with `app_mut()`.
    app: AppDoc,
    #[serde(skip)]
    app_view: AppCache,
    /// The default task settings (ShareX's DefaultTaskSettings, in its own shape): after
    /// capture and after upload tasks, image, capture, recording and naming settings. Read it
    /// with `task()`, change it with `task_mut()`.
    default_task: TaskDoc,
    #[serde(skip)]
    view: ViewCache,
    /// Upload destinations the user has added. Nothing is uploaded unless one is
    /// chosen in `upload_to`.
    pub destinations: Vec<lx_core::upload::Destination>,
    /// The custom uploader captures go to when "Upload image to host" is on.
    pub upload_to: Option<String>,
    /// The custom uploaders chosen for text, files, URL shortening and URL sharing (ShareX's
    /// Custom*Selected); unset ones use `upload_to`.
    #[serde(default)]
    pub custom_selected: crate::customuploaders::Selected,
    pub recording: RecordingSettings,
    /// The first-run welcome has been dismissed.
    pub welcomed: bool,
    /// The hotkey list (ShareX's HotkeysConfig.Hotkeys): each row is a task with its keys and,
    /// when `custom`, its own after-capture steps. Also listed in the Workflows menu.
    pub workflows: Vec<Workflow>,
    pub beautify_padding: u32,
    pub beautify_radius: u32,
    pub beautify_shadow: bool,
    /// Index into `lx_core::beautify::BACKGROUNDS`.
    pub beautify_background: usize,
    /// Auto capture: what and how often. Auto captures are only saved (no clipboard, no toast).
    pub auto_capture_area: CaptureKind,
    pub auto_capture_interval_s: u32,
    /// Auto capture is running (not saved: it never starts on its own after a restart).
    #[serde(skip)]
    pub auto_capture_running: bool,
    /// The last screen recording's area (ShareX's ScreenRecordRegion), for "using last region".
    #[serde(default)]
    pub last_record_region: Option<lx_core::Rect>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum ImageFormat {
    #[default]
    Png,
    Jpeg,
    /// PNG for screenshots of text and UI, JPEG when the PNG would be large (photos).
    Auto,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum CaptureKind {
    #[default]
    Region,
    Window,
    Fullscreen,
    LastRegion,
    /// The monitor the pointer is on.
    ActiveMonitor,
    /// Region capture over the live screen.
    RegionTransparent,
    /// The task settings' pre-configured region.
    CustomRegion,
    /// The window with the task settings' window title.
    CustomWindow,
    // Tools a hotkey can start, as in ShareX's hotkey task list. Their after-capture steps
    // are their own (copy the text, copy the colour, ...).
    ScrollingCapture,
    Ocr,
    QrScan,
    ColorPicker,
    Ruler,
    PinRegion,
    UploadClipboard,
}

impl CaptureKind {
    /// A capture whose after-capture steps apply (the others are tools with their own result).
    pub fn is_capture(self) -> bool {
        matches!(self, CaptureKind::Region | CaptureKind::Window | CaptureKind::Fullscreen | CaptureKind::LastRegion | CaptureKind::ActiveMonitor | CaptureKind::ScrollingCapture | CaptureKind::RegionTransparent | CaptureKind::CustomRegion | CaptureKind::CustomWindow)
    }
}

/// What happens after a workflow's capture. Each step is independent.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Tasks {
    pub copy_image: bool,
    pub save: bool,
    /// Name of the destination to upload to.
    pub upload: Option<String>,
    pub open_editor: bool,
    pub pin: bool,
    /// "Print image" (SendImageToPrinter).
    pub print: bool,
    /// Read the text in the capture and put it on the clipboard.
    pub copy_text: bool,
    pub show_card: bool,
    /// Put the saved file itself on the clipboard.
    pub copy_file: bool,
    /// Put the saved file's path on the clipboard.
    pub copy_path: bool,
    /// Open the folder with the saved file selected.
    pub show_in_folder: bool,
    /// Put the image on a background first (see `Settings::beautify_options`).
    pub beautify: bool,
    /// After upload: put the link on the clipboard, open it.
    pub copy_link: bool,
    pub open_link: bool,
    /// Put the saved file's folder on the clipboard.
    pub copy_folder: bool,
    /// Delete the saved file once everything else is done (after the upload, if any).
    pub delete_file: bool,
    /// "Save image to file as...": ask where to save it as well.
    pub save_as: bool,
    /// Analyze image and Scan QR code, on the saved file (WorkerTask.DoFileJobs).
    pub analyze_image: bool,
    pub scan_qr: bool,
    /// After upload, before the link is copied or opened: URL shortener, sharing service;
    /// then the QR code window (WorkerTask.DoAfterUploadJobs).
    pub use_shortener: bool,
    pub share_url: bool,
    pub show_qr: bool,
    /// "Perform actions": programs run on the saved file before anything else uses it.
    #[serde(skip)]
    pub actions: Vec<crate::pipeline::ExternalProgram>,
}

impl Tasks {
    /// The steps a task's settings ask for; uploads go to `upload_to`.
    pub fn of(v: &TaskView, upload_to: Option<&str>) -> Self {
        Self {
            copy_image: v.copy_image,
            // Analyze image needs the file, so ShareX saves it for that too (WorkerTask.cs:638).
            save: v.save || v.analyze_image,
            upload: upload_to.filter(|_| v.upload).map(str::to_string),
            open_editor: v.open_editor,
            pin: v.pin,
            print: v.print,
            copy_text: v.copy_text,
            show_card: v.show_card,
            copy_file: v.copy_file,
            copy_path: v.copy_path,
            show_in_folder: v.show_in_folder,
            beautify: v.beautify,
            copy_link: v.copy_link,
            open_link: v.open_link,
            copy_folder: v.copy_folder,
            delete_file: v.delete_file,
            actions: v.actions.clone(),
            save_as: v.save_as,
            analyze_image: v.analyze_image,
            scan_qr: v.scan_qr,
            use_shortener: v.use_shortener,
            share_url: v.share_url,
            show_qr: v.show_qr,
        }
    }
}

impl Default for Tasks {
    fn default() -> Self {
        Self { copy_image: true, save: true, upload: None, open_editor: false, pin: false, print: false, copy_text: false, show_card: true, copy_file: false, copy_path: false, show_in_folder: false, beautify: false, copy_link: true, open_link: false, copy_folder: false, delete_file: false, actions: Vec::new(), save_as: false, analyze_image: false, scan_qr: false, use_shortener: false, share_url: false, show_qr: false }
    }
}

/// The application settings' view, made on first use after a change.
#[derive(Clone, Debug, Default)]
pub struct AppCache(std::cell::OnceCell<AppView>);

impl PartialEq for AppCache {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// The default task settings' view, made on first use after a change.
#[derive(Clone, Debug, Default)]
pub struct ViewCache(std::cell::OnceCell<TaskView>);

impl PartialEq for ViewCache {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Workflow {
    /// ShareX's task description; empty shows the task's own name.
    pub name: String,
    pub hotkey: String,
    /// What the hotkey runs (ShareX's HotkeyType).
    pub job: Job,
    /// Its task settings (ShareX's HotkeySettings.TaskSettings), stored as ShareX does: the
    /// sections it takes from the default task settings are left out.
    pub task: TaskDoc,
}

impl Default for Workflow {
    fn default() -> Self {
        Self { name: String::new(), hotkey: String::new(), job: Job::None, task: TaskDoc::default() }
    }
}

impl Workflow {
    /// It has task settings of its own (ShareX: not IsUsingDefaultSettings).
    pub fn custom(&self) -> bool {
        !tasksettings::using_defaults(&self.task)
    }

    /// The name shown for the row: its description, or the task's name.
    pub fn title(&self) -> String {
        if self.name.trim().is_empty() { self.job.name().to_string() } else { self.name.clone() }
    }

    /// Sample workflows for tests.
    #[cfg(test)]
    pub fn templates() -> Vec<Workflow> {
        let own = |flags: &str, delay: f64| {
            let mut t = TaskDoc::default();
            t.set("UseDefaultAfterCaptureJob", false);
            t.set("AfterCaptureJob", flags);
            if delay > 0.0 {
                t.set("UseDefaultCaptureSettings", false);
                t.set("CaptureSettings.ScreenshotDelay", delay);
            }
            t
        };
        vec![
            Workflow { name: "Annotate".into(), job: Job::RectangleRegion, task: own("AnnotateImage, SaveImageToFile", 0.0), ..Default::default() },
            Workflow { name: "Reference pin".into(), task: own("PinToScreen", 0.0), ..Default::default() },
            Workflow { name: "Grab text".into(), task: own("DoOCR", 0.0), ..Default::default() },
            Workflow { name: "Menu in 3 seconds".into(), task: own("CopyImageToClipboard, SaveImageToFile", 3.0), ..Default::default() },
        ]
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct RecordingSettings {
    /// GIFs wider than this are scaled down; GIF files grow fast with size.
    pub gif_max_width: u32,
    /// Where recordings are saved. `None` means Videos/LawyerX.
    pub dir: Option<PathBuf>,
}

impl Default for RecordingSettings {
    fn default() -> Self {
        Self { gif_max_width: 960, dir: None }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self { app: fresh_app(), app_view: AppCache::default(), default_task: TaskDoc::default(), view: ViewCache::default(), destinations: Vec::new(), upload_to: None, custom_selected: Default::default(), recording: RecordingSettings::default(), welcomed: false, workflows: default_hotkeys(), beautify_padding: 64, beautify_radius: 12, beautify_shadow: true, beautify_background: 0, auto_capture_area: CaptureKind::Fullscreen, auto_capture_interval_s: 60, auto_capture_running: false, last_record_region: None }
    }
}

/// A new install's application settings: ShareX's, with text in captures searchable in
/// history (LawyerX reads it on this machine; ShareX leaves it off).
fn fresh_app() -> AppDoc {
    let mut a = AppDoc::default();
    a.set("HistorySaveOCRText", true);
    a
}

pub fn home() -> PathBuf {
    if let Some(p) = std::env::var_os("LAWYERX_HOME") {
        return PathBuf::from(p);
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let portable = dir.join("data");
            if portable.is_dir() {
                return portable;
            }
        }
    }
    dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("LawyerX")
}

impl Settings {
    pub fn path() -> PathBuf {
        home().join("settings.json")
    }

    /// ShareX's SettingManager.BackupFolder: the copy kept by each save and the weekly copies.
    pub fn backup_folder() -> PathBuf {
        home().join("Backup")
    }

    /// Loads settings. A missing file gives defaults. A broken file is kept aside as
    /// `settings.broken.json` rather than being overwritten, and, as ShareX's
    /// SettingsBase.Load, the temporary file, the last save's copy and the newest weekly copy
    /// are tried in turn before the defaults.
    pub fn load() -> Self {
        let path = Self::path();
        let backups = Self::backup_folder();
        let mut tries = vec![path.clone(), path.with_extension("json.tmp"), backups.join("settings.json")];
        if let Some(weekly) = weekly_backups(&backups).into_iter().max() {
            tries.push(weekly);
        }
        for (i, p) in tries.iter().enumerate() {
            let Ok(text) = std::fs::read_to_string(p) else { continue };
            match Self::parse(&text) {
                Ok(s) => {
                    if i > 0 {
                        log::warn!("settings loaded from {}", p.display());
                    }
                    return s;
                }
                Err(e) => {
                    log::error!("{} is not valid ({e})", p.display());
                    if i == 0 {
                        let _ = std::fs::rename(&path, path.with_file_name("settings.broken.json"));
                    }
                }
            }
        }
        Self::default()
    }

    /// Reads settings JSON, older layouts included.
    pub fn parse(text: &str) -> serde_json::Result<Self> {
        // Notepad and Windows PowerShell 5.1 (`Set-Content -Encoding utf8`) write a byte order
        // mark, which serde_json rejects; without this, an edited file reset every setting.
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut v: serde_json::Value = serde_json::from_str(text)?;
        migrate(&mut v);
        match serde_json::from_value(v.clone()) {
            Ok(s) => Ok(s),
            Err(e) => {
                // One setting LawyerX cannot read (a value from a newer version, an edit by
                // hand) loses only that setting, not the whole file.
                let Some(obj) = v.as_object() else { return Err(e) };
                let mut kept = serde_json::Map::new();
                for (k, x) in obj {
                    let one = serde_json::Value::Object(std::iter::once((k.clone(), x.clone())).collect());
                    if serde_json::from_value::<Settings>(one).is_ok() {
                        kept.insert(k.clone(), x.clone());
                    } else {
                        log::warn!("settings.json: {k} could not be read ({e}); using its default");
                    }
                }
                serde_json::from_value(serde_json::Value::Object(kept))
            }
        }
    }

    /// The `%i` counter into the application settings (saved with them); true if it moved.
    pub fn sync_counter(&mut self) -> bool {
        let n = crate::pipeline::AUTO_INCREMENT.load(std::sync::atomic::Ordering::SeqCst);
        if self.app_doc().num("NameParserAutoIncrementNumber") as i32 == n {
            return false;
        }
        self.app_mut().set("NameParserAutoIncrementNumber", n as i64);
        true
    }

    /// Takes the `%i` counter from the application settings (at start).
    pub fn load_counter(&self) {
        crate::pipeline::AUTO_INCREMENT.store(self.app_doc().num("NameParserAutoIncrementNumber") as i32, std::sync::atomic::Ordering::SeqCst);
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = Self::path();
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        // The first save after task settings moved into ShareX's shape keeps the older file.
        if let Ok(old) = std::fs::read_to_string(&path) {
            let backup = path.with_file_name("settings.before-task-settings.json");
            if !old.contains("\"default_task\"") && !backup.exists() {
                let _ = std::fs::write(&backup, old);
            }
        }
        // Write to a temp file and rename, so a crash mid-write cannot corrupt settings.
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?)?;
        // CreateBackup: the file being replaced is kept in the backup folder; CreateWeeklyBackup:
        // one copy a week (FileHelpers.BackupFileWeekly).
        let backups = Self::backup_folder();
        if path.exists() && std::fs::create_dir_all(&backups).is_ok() {
            let _ = std::fs::copy(&path, backups.join("settings.json"));
        }
        std::fs::rename(&tmp, &path)?;
        let weekly = backups.join(weekly_name("settings", "json", crate::clock::Local::now().date_naive()));
        if !weekly.exists() && std::fs::create_dir_all(&backups).is_ok() {
            let _ = std::fs::copy(&path, weekly);
        }
        Ok(())
    }

    /// The application settings, as LawyerX acts on them.
    pub fn app(&self) -> &AppView {
        self.app_view.0.get_or_init(|| AppView::of(&self.app))
    }

    pub fn app_doc(&self) -> &AppDoc {
        &self.app
    }

    /// Changes the application settings.
    pub fn app_mut(&mut self) -> &mut AppDoc {
        self.app_view = AppCache::default();
        &mut self.app
    }

    /// The default task settings, as LawyerX acts on them.
    pub fn task(&self) -> &TaskView {
        self.view.0.get_or_init(|| TaskView::of(&self.default_task))
    }

    /// The default task settings document.
    pub fn task_doc(&self) -> &TaskDoc {
        &self.default_task
    }

    /// Changes the default task settings.
    pub fn task_mut(&mut self) -> &mut TaskDoc {
        self.view = ViewCache::default();
        &mut self.default_task
    }

    /// A hotkey row's settings, with what it takes from the defaults filled in.
    pub fn row_doc(&self, w: &Workflow) -> TaskDoc {
        tasksettings::effective(&w.task, &self.default_task)
    }

    /// The settings a capture runs with: the hotkey row's (with its inherited sections), or
    /// the defaults.
    pub fn view_for(&self, workflow: Option<&Workflow>) -> TaskView {
        match workflow {
            Some(w) if w.custom() => TaskView::of(&self.row_doc(w)),
            _ => self.task().clone(),
        }
    }

    #[cfg(test)]
    /// The steps that follow a capture.
    pub fn tasks_for(&self, workflow: Option<&Workflow>) -> Tasks {
        let v = self.view_for(workflow);
        Tasks::of(&v, self.upload_target(&v))
    }

    /// Where a task uploads: its own custom uploader when it overrides it, else the chosen one.
    pub fn upload_target(&self, v: &TaskView) -> Option<&str> {
        // Application settings > Upload > Disable upload: captures are never uploaded.
        if self.app.bool("DisableUpload") {
            return None;
        }
        v.custom_uploader.and_then(|i| self.destinations.get(i)).map(|d| d.name.as_str()).or(self.upload_to.as_deref())
    }

    pub fn beautify_options(&self) -> lx_core::beautify::Beautify {
        let (_, from, to) = lx_core::beautify::BACKGROUNDS[self.beautify_background.min(lx_core::beautify::BACKGROUNDS.len() - 1)];
        lx_core::beautify::Beautify { padding: self.beautify_padding.min(400), radius: self.beautify_radius.min(200), shadow: if self.beautify_shadow { 24 } else { 0 }, from, to }
    }

    /// How saved and uploaded captures are named and encoded.
    pub fn save_format(&self) -> crate::services::SaveFormat {
        self.format_of(self.task())
    }

    pub fn format_of(&self, v: &TaskView) -> crate::services::SaveFormat {
        let format = if v.jpeg { ImageFormat::Jpeg } else if v.auto_jpeg { ImageFormat::Auto } else { ImageFormat::Png };
        let thumbnail = v.save_thumbnail.then(|| v.thumbnail.clone());
        crate::services::SaveFormat { pattern: v.name_pattern.clone(), format, jpeg_quality: v.jpeg_quality.clamp(1, 100), auto_jpeg_kb: v.auto_jpeg_kb.max(1), thumbnail, sub_folder: self.app().sub_folder.clone(), file_exist: v.file_exist.clone(), name: name_opts(v), image: Some(Box::new(v.image.clone())) }
    }

    /// The custom uploader uploads go to (the After capture task "Upload image to host"
    /// decides whether captures go there; Upload file and Upload clipboard always do).
    pub fn upload_destination(&self) -> Option<&lx_core::upload::Destination> {
        let name = self.upload_to.as_ref()?;
        self.destinations.iter().find(|d| &d.name == name)
    }

    pub fn video_dir(&self) -> PathBuf {
        self.recording.dir.clone().unwrap_or_else(|| known_folder(dirs::video_dir(), "Videos").join("LawyerX"))
    }

    pub fn save_dir(&self) -> PathBuf {
        self.app().save_dir.clone().unwrap_or_else(|| known_folder(dirs::picture_dir(), "Pictures").join("LawyerX"))
    }
}

/// A Windows known folder (Pictures, Videos) only when it is really there. Windows can keep
/// pointing it somewhere that no longer exists, such as a OneDrive folder from an old setup;
/// then the plain folder in the user's profile is used instead.
fn known_folder(found: Option<PathBuf>, name: &str) -> PathBuf {
    match found {
        Some(d) if d.is_dir() => d,
        _ => dirs::home_dir().map(|h| h.join(name)).unwrap_or_else(home),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_and_missing_fields_are_tolerated() {
        let s = Settings::parse(r#"{ "future_field": 1, "theme": "dark" }"#).unwrap();
        assert_eq!(s.app().theme, ThemePref::Dark, "the old theme field moved into the application settings");
        assert_eq!(s.workflows, default_hotkeys(), "a file without a hotkey list gets ShareX's defaults");
        assert!(s.task().copy_image && s.task().save, "and ShareX's default task settings");
    }

    #[test]
    fn a_byte_order_mark_is_not_an_error() {
        let s = Settings::parse("\u{feff}{ \"welcomed\": true, \"theme\": \"dark\" }").unwrap();
        assert!(s.welcomed);
        assert_eq!(s.app().theme, ThemePref::Dark);
    }

    #[test]
    fn old_hotkeys_and_workflows_become_rows_of_the_list() {
        let s = Settings::parse(
            r#"{ "hotkeys": { "region": "ctrl+shift+KeyD", "fullscreen": "", "last_region": "ctrl+KeyL" },
                 "workflows": [ { "name": "Text", "hotkey": "ctrl+alt+KeyT", "capture": "ocr", "tasks": { "pin": true } } ] }"#,
        )
        .unwrap();
        let rows: Vec<(Job, &str, bool)> = s.workflows.iter().map(|w| (w.job, w.hotkey.as_str(), w.custom())).collect();
        assert_eq!(
            rows,
            [
                (Job::RectangleRegion, "ctrl+shift+KeyD", false),
                // Never saved: the default of that time.
                (Job::ActiveWindow, "alt+PrintScreen", false),
                (Job::ScreenRecorder, "shift+PrintScreen", false),
                (Job::ScreenRecorderGIF, "ctrl+shift+PrintScreen", false),
                (Job::LastRegion, "ctrl+KeyL", false),
                (Job::CommandPalette, "alt+shift+Space", false),
                (Job::OCR, "ctrl+alt+KeyT", true),
            ]
        );
        let text = s.workflows.last().unwrap();
        assert_eq!(text.title(), "Text");
        let t = s.tasks_for(Some(text));
        assert!(t.pin && t.copy_image && t.show_card, "missing steps keep their defaults");
        // A workflow that hid the card keeps it hidden.
        let quiet = Settings::parse(r#"{ "hotkeys": {}, "workflows": [ { "name": "Q", "capture": "region", "tasks": { "show_card": false } } ] }"#).unwrap();
        let q = quiet.workflows.iter().find(|w| w.name == "Q").unwrap();
        assert!(!quiet.tasks_for(Some(q)).show_card && quiet.task().show_card);
        assert_eq!(s.workflows[0].title(), "Capture region");
        // Saved again, it reads back the same and is not migrated twice.
        assert_eq!(Settings::parse(&serde_json::to_string(&s).unwrap()).unwrap(), s);
    }

    /// The layout the user's own settings.json had when task settings moved into ShareX's
    /// shape: the oldest hotkeys block, flat after capture fields, recording rates.
    #[test]
    fn the_oldest_layout_keeps_every_choice() {
        let s = Settings::parse(
            r#"{ "hotkeys": { "region": "shift+super+KeyD", "fullscreen": "PrintScreen", "window": "alt+PrintScreen", "palette": "alt+shift+Space", "record": "shift+PrintScreen", "record_gif": "ctrl+shift+PrintScreen", "last_region": "" },
                 "theme": "dark", "copy_to_clipboard": true, "save_to_disk": false, "show_card": true, "card_seconds": 4.0,
                 "upload_to": null, "copy_link": false, "open_link": true, "workflows": [], "capture_delay_s": 2,
                 "after_open_editor": true, "after_pin": false, "after_ocr": true, "after_beautify": true,
                 "name_pattern": "%y-%mo-%d", "image_format": "auto", "jpeg_quality": 80, "auto_jpeg_kb": 1000, "show_cursor": true,
                 "recording": { "fps": 60, "gif_fps": 20, "gif_max_width": 800, "cursor": false, "system_audio": true } }"#,
        )
        .unwrap();
        let t = s.task();
        assert!(t.copy_image && !t.save && t.open_editor && t.copy_text && t.beautify && !t.pin && !t.upload);
        assert!(!t.copy_link && t.open_link && t.show_card && t.show_cursor);
        assert_eq!((t.card_seconds, t.delay_s), (4.0, 2.0));
        assert_eq!(t.name_pattern, "%y-%mo-%d");
        assert!(!t.jpeg && t.auto_jpeg);
        assert_eq!((t.jpeg_quality, t.auto_jpeg_kb), (80, 1000));
        assert_eq!((t.fps, t.gif_fps, t.record_cursor, t.system_audio), (60, 20, false, true));
        assert_eq!(s.recording.gif_max_width, 800);
        assert_eq!(s.workflows.len(), 6);
        assert_eq!(s.task_doc().str("AfterCaptureJob"), "BeautifyImage, AnnotateImage, CopyImageToClipboard, DoOCR");
        assert_eq!(Settings::parse(&serde_json::to_string(&s).unwrap()).unwrap(), s);
    }

    #[test]
    fn one_unreadable_setting_keeps_the_others() {
        let s = Settings::parse(r#"{ "recording": "oops", "welcomed": true, "upload_to": "x" }"#).unwrap();
        assert_eq!(s.recording, RecordingSettings::default(), "the bad one falls back");
        assert!(s.welcomed && s.upload_to.as_deref() == Some("x"), "the rest are kept");
    }

    #[test]
    fn workflows_round_trip() {
        let s = Settings { workflows: Workflow::templates(), ..Default::default() };
        let back = Settings::parse(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(s, back);
    }

    #[test]
    fn jobs_are_stored_by_sharex_names() {
        for &job in Job::ALL {
            let w = Workflow { job, ..Default::default() };
            let text = serde_json::to_string(&w).unwrap();
            assert!(text.contains(&format!("\"job\":\"{job:?}\"")), "{text}");
            let back: Workflow = serde_json::from_str(&text).unwrap();
            assert_eq!(back.job, job);
        }
        assert!(!CaptureKind::Ocr.is_capture() && CaptureKind::ActiveMonitor.is_capture());
    }

    #[test]
    fn workflow_steps_replace_the_defaults_only_for_that_workflow() {
        let mut s = Settings { upload_to: Some("x".into()), ..Default::default() };
        s.task_mut().set_flag("AfterCaptureJob", tasksettings::AFTER_CAPTURE, "CopyImageToClipboard", false);
        s.task_mut().set_flag("AfterCaptureJob", tasksettings::AFTER_CAPTURE, "UploadImageToHost", true);
        let defaults = s.tasks_for(None);
        assert!(!defaults.copy_image && defaults.save && defaults.upload.as_deref() == Some("x") && !defaults.pin);
        let pin = Workflow::templates().into_iter().find(|w| w.name == "Reference pin").unwrap();
        let t = s.tasks_for(Some(&pin));
        assert!(t.pin && !t.save && !t.copy_image && t.upload.is_none(), "a workflow's own steps replace the defaults");
        let plain = Workflow { task: TaskDoc::default(), ..pin };
        assert_eq!(s.tasks_for(Some(&plain)), defaults, "a row without its own settings uses the defaults");
    }

    #[test]
    fn the_view_follows_changes() {
        let mut s = Settings::default();
        assert!(s.task().save);
        s.task_mut().set_flag("AfterCaptureJob", tasksettings::AFTER_CAPTURE, "SaveImageToFile", false);
        assert!(!s.task().save, "task_mut() drops the cached view");
    }

    #[test]
    fn round_trips() {
        let mut s = Settings::default();
        s.app_mut().set("ThemeOptions.Theme", "Light");
        s.task_mut().set("CaptureSettings.ShowCursor", false);
        let back: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(s, back);
    }
}

#[cfg(test)]
mod bench {
    use super::*;

    /// What a capture pays to learn its steps: the cached defaults, and a hotkey row with its
    /// own settings (merged with the defaults each time).
    #[test]
    #[ignore]
    fn steps_for_a_capture() {
        let s = Settings { workflows: Workflow::templates(), ..Default::default() };
        let row = s.workflows[0].clone();
        let n = 2000;
        let t = std::time::Instant::now();
        for _ in 0..n {
            std::hint::black_box(s.tasks_for(None));
        }
        let defaults = t.elapsed() / n;
        let t = std::time::Instant::now();
        for _ in 0..n {
            std::hint::black_box(s.tasks_for(Some(&row)));
        }
        let own = t.elapsed() / n;
        let t = std::time::Instant::now();
        let text = serde_json::to_string(&s).unwrap();
        let parsed = Settings::parse(&text).unwrap();
        let load = t.elapsed();
        std::hint::black_box(parsed);
        println!("steps for a capture: defaults {defaults:?}, own settings {own:?}; settings.json {} KB parsed in {load:?}", text.len() / 1024);
    }
}

/// FileHelpers.BackupFileWeekly's name: `{name}-{yyyy-MM}-W{week:00}.{ext}`, the week counted
/// from the first day of the year, weeks starting on Monday (CalendarWeekRule.FirstDay).
pub fn weekly_name(name: &str, ext: &str, d: crate::clock::NaiveDate) -> String {
    let jan1 = crate::clock::NaiveDate::from_ymd_opt(d.year(), 1, 1).unwrap_or(d);
    let week = (d.ordinal0() + jan1.days_from_monday()) / 7 + 1;
    format!("{name}-{}-W{week:02}.{ext}", d.format("%Y-%m"))
}

/// The weekly copies of settings.json in `dir`.
fn weekly_backups(dir: &std::path::Path) -> Vec<PathBuf> {
    files_like(dir, "settings-", ".json")
}

fn files_like(dir: &std::path::Path, prefix: &str, suffix: &str) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    rd.filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter(|e| e.file_name().to_str().is_some_and(|n| n.len() > prefix.len() + suffix.len() && n.to_ascii_lowercase().starts_with(prefix) && n.to_ascii_lowercase().ends_with(suffix)))
        .map(|e| e.path())
        .collect()
}

/// CleanupManager.CleanupFolder: all but the newest `keep` files of `dir` named
/// `{prefix}*{suffix}` are deleted (newest by the time they were last written).
pub fn cleanup_folder(dir: &std::path::Path, prefix: &str, suffix: &str, keep: usize) -> usize {
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = files_like(dir, prefix, suffix)
        .into_iter()
        .map(|p| (std::fs::metadata(&p).and_then(|m| m.modified().or_else(|_| m.created())).unwrap_or(std::time::UNIX_EPOCH), p))
        .collect();
    files.sort_by_key(|f| std::cmp::Reverse(f.0));
    let mut removed = 0;
    for (_, p) in files.into_iter().skip(keep) {
        if std::fs::remove_file(&p).is_ok() {
            log::info!("File deleted: {}", p.display());
            removed += 1;
        }
    }
    removed
}

/// CleanupManager.Cleanup, at start: LawyerX's temp folder, then (if switched on) old weekly
/// settings copies and old log files.
pub fn cleanup(app: &crate::appsettings::AppDoc) {
    let _ = std::fs::remove_dir_all(std::env::temp_dir().join("LawyerX"));
    let keep = app.num("CleanupKeepFileCount").max(0.0) as usize;
    if app.bool("AutoCleanupBackupFiles") {
        cleanup_folder(&Settings::backup_folder(), "settings-", ".json", keep);
    }
    if app.bool("AutoCleanupLogFiles") {
        cleanup_folder(&home().join("logs"), "lawyerx", ".log", keep.max(1));
    }
}

#[cfg(test)]
mod backup_tests {
    use super::*;

    #[test]
    fn weekly_names_count_weeks_from_the_first_monday_rule() {
        let d = |y, m, dd| crate::clock::NaiveDate::from_ymd_opt(y, m, dd).unwrap();
        // 2026-01-01 is a Thursday: Monday 5 January starts week 2.
        assert_eq!(weekly_name("settings", "json", d(2026, 1, 1)), "settings-2026-01-W01.json");
        assert_eq!(weekly_name("settings", "json", d(2026, 1, 4)), "settings-2026-01-W01.json");
        assert_eq!(weekly_name("settings", "json", d(2026, 1, 5)), "settings-2026-01-W02.json");
        assert_eq!(weekly_name("settings", "json", d(2026, 12, 4)), "settings-2026-12-W49.json");
    }

    #[test]
    fn cleanup_keeps_the_newest_files_of_the_pattern() {
        let dir = std::env::temp_dir().join(format!("lx-cleanup-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for (i, n) in ["settings-2026-01-W01.json", "settings-2026-01-W02.json", "settings-2026-01-W03.json", "other.json", "settings.json"].iter().enumerate() {
            let p = dir.join(n);
            std::fs::write(&p, "{}").unwrap();
            let f = std::fs::File::options().write(true).open(&p).unwrap();
            f.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000 + i as u64 * 100)).unwrap();
        }
        assert_eq!(cleanup_folder(&dir, "settings-", ".json", 1), 2);
        assert!(dir.join("settings-2026-01-W03.json").exists() && !dir.join("settings-2026-01-W01.json").exists());
        assert!(dir.join("other.json").exists() && dir.join("settings.json").exists());
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// A task's NameParser settings, with its time zone's offset now.
pub fn name_opts(v: &TaskView) -> crate::pipeline::NameOpts {
    crate::pipeline::NameOpts { max_name: v.max_name, max_title: v.max_title, utc_offset: v.time_zone.as_deref().and_then(lx_platform::os::timezone::offset_now) }
}
