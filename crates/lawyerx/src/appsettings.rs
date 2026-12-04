//! Application settings in ShareX's own shape (ShareX/ApplicationConfig.cs as Json.NET writes
//! ApplicationConfig.json, without DefaultTaskSettings, which LawyerX keeps as its task
//! settings). ShareX's file imports as it is, and every option of its Application settings
//! window has a place.
//!
//! As with task settings, the document is the stored truth and LawyerX reads `AppView`, made
//! when it changes. `HONOURED` lists the fields LawyerX acts on; the window greys out the rest.

use crate::jobs::Job;
use crate::settings::ThemePref;
use crate::tasksettings::{lookup, set_path};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::PathBuf;
use std::sync::OnceLock;

/// ShareX 22.5's defaults for a new ApplicationConfig.
pub fn sharex_defaults() -> &'static Value {
    static D: OnceLock<Value> = OnceLock::new();
    D.get_or_init(|| serde_json::from_str(include_str!("../res/sharex-app-defaults.json")).expect("sharex-app-defaults.json is valid JSON"))
}

/// The application settings document. Missing fields read as ShareX's defaults.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AppDoc(pub Value);

impl Default for AppDoc {
    fn default() -> Self {
        AppDoc(Value::Object(Map::new()))
    }
}

impl AppDoc {
    pub fn get(&self, path: &str) -> Option<&Value> {
        lookup(&self.0, path).or_else(|| lookup(sharex_defaults(), path))
    }

    pub fn bool(&self, path: &str) -> bool {
        self.get(path).and_then(Value::as_bool).unwrap_or(false)
    }

    pub fn num(&self, path: &str) -> f64 {
        self.get(path).and_then(Value::as_f64).unwrap_or(0.0)
    }

    pub fn str(&self, path: &str) -> &str {
        self.get(path).and_then(Value::as_str).unwrap_or("")
    }

    pub fn set(&mut self, path: &str, value: impl Into<Value>) {
        set_path(&mut self.0, path, value.into(), sharex_defaults());
    }

    /// A list of strings (HiddenTools).
    pub fn strings(&self, path: &str) -> Vec<String> {
        self.get(path).and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default()
    }
}

/// Every field `AppView` reads; the Application settings window greys out the rest.
pub const HONOURED: &[&str] = &[
    "ShowTray",
    "AutoCheckUpdate",
    "UpdateChannel",
    "ScreenshotDelayJustOnce",
    "TrayLeftClickAction",
    "TrayLeftDoubleClickAction",
    "TrayMiddleClickAction",
    "ThemeOptions.UseSystemTheme",
    "ThemeOptions.Theme",
    "ThemeOptions.IconPack",
    "UseCustomScreenshotsPath",
    "CustomScreenshotsPath",
    "SaveImageSubFolderPattern",
    "SaveImageSubFolderPatternWindow",
    "HistorySaveTasks",
    "HistorySaveOCRText",
    "WorkflowsOnlyShowEdited",
    "DisableHotkeys",
    "DontShowPrintSettingsDialog",
    "PrintSettings.ShowPrintDialog",
    "PrintSettings.DefaultPrinterOverride",
    "HiddenTools",
    "TaskViewMode",
    "ShowColumns",
    "ShowThumbnailTitle",
    "ThumbnailTitleLocation",
    "ThumbnailSize",
    "AutoCleanupBackupFiles",
    "AutoCleanupLogFiles",
    "CleanupKeepFileCount",
    "ThemeOptions.CompactMode",
    "ThemeOptions.SidebarSpacing",
    "ThemeOptions.MenuSpacing",
    "ThemeOptions.ToolMenuSpacing",
    "ThemeOptions.SettingsSpacing",
    "ThemeOptions.UseSystemAccentColor",
    "ThemeOptions.AccentColorHex",
    "BinaryUnits",
    "DevMode",
    "DropSize",
    "DropOffset",
    "DropOpacity",
    "DropHoverOpacity",
    "ShowClipboardContentViewer",
    "ShowFileDeleteConfirmation",
    "ShowLargeFileSizeWarning",
    "ShowMultiUploadWarning",
    "SilentRun",
    "RememberMainFormPosition",
    "RememberMainFormSize",
    "HotkeyRepeatLimit",
    "DisableHotkeysOnFullscreen",
    "DisableUpload",
    "BrowserPath",
    "ImagePreview",
    "ImagePreviewLocation",
    // Shown by ShareX 22.5 but read by nothing: newest tasks are always at the top.
    "ShowMostRecentTaskFirst",
    "RecentTasksSave",
    "RecentTasksMaxCount",
    "RecentTasksShowInTrayMenu",
    "RecentTasksTrayMenuMostRecentFirst",
    // The main window lists the history, recent tasks included.
    "RecentTasksShowInMainWindow",
    "SaveSettingsAfterTaskCompleted",
    // LawyerX's PNG encoder writes no gAMA, cHRM, sRGB or iCCP chunks: always stripped.
    "PNGStripColorSpaceInformation",
    "UseWhiteShareXIcon",
    "UploadLimit",
    "MaxUploadFailRetry",
    // The upload stream's buffer: ureq sizes its own, so this only keeps ShareX's value.
    "BufferSizePower",
    "ProxySettings.ProxyMethod",
    "ProxySettings.Host",
    "ProxySettings.Port",
    "ProxySettings.Username",
    "ProxySettings.Password",
    "ThumbnailClickAction",
    "UseAlternativeClipboardCopyImage",
    "DefaultClipboardCopyImageFillBackground",
    "UseAlternativeClipboardGetImage",
    // ShareX only applies it to Amazon S3 paths, an upload service LawyerX leaves out.
    "URLEncodeIgnoreEmoji",
    "HistoryCheckURL",
    "ThemeOptions.AlwaysExpandScrollBars",
    "RotateImageByExifOrientationData",
];

pub fn honoured(path: &str) -> bool {
    HONOURED.contains(&path)
}

/// What LawyerX does with the application settings, read once from the document.
#[derive(Clone, Debug, PartialEq)]
pub struct AppView {
    pub theme: ThemePref,
    pub show_tray: bool,
    pub tray_click: Job,
    pub tray_double_click: Job,
    pub tray_middle_click: Job,
    /// The screenshots folder chosen in Paths, if one is.
    pub save_dir: Option<PathBuf>,
    /// The sub folder captures are saved in (ShareX name pattern, "%y-%mo").
    pub sub_folder: String,
    /// The sub folder of window captures, when set.
    pub sub_folder_window: String,
    pub history: bool,
    pub index_text: bool,
    pub workflows_only_edited: bool,
    pub hotkeys_enabled: bool,
    pub hidden_tools: Vec<String>,
    /// Main window: the list view (else thumbnails), its column headers, the thumbnails'
    /// size and title.
    pub list_view: bool,
    pub show_columns: bool,
    pub thumb_size: (f32, f32),
    pub thumb_title: bool,
    pub thumb_title_top: bool,
    /// List view image preview: "Show", "Hide" or "Automatic", and below the list (else beside).
    pub image_preview: String,
    pub preview_bottom: bool,
    /// ThumbnailClickAction: what a click on a thumbnail does.
    pub thumb_click: String,
}

fn job(doc: &AppDoc, path: &str) -> Job {
    serde_json::from_value(Value::String(doc.str(path).to_string())).unwrap_or(Job::None)
}

impl AppView {
    pub fn of(doc: &AppDoc) -> Self {
        let theme = if doc.bool("ThemeOptions.UseSystemTheme") {
            ThemePref::System
        } else if doc.str("ThemeOptions.Theme").to_ascii_lowercase().contains("light") {
            ThemePref::Light
        } else {
            ThemePref::Dark
        };
        let custom = doc.str("CustomScreenshotsPath").trim().to_string();
        Self {
            theme,
            show_tray: doc.bool("ShowTray"),
            tray_click: job(doc, "TrayLeftClickAction"),
            tray_double_click: job(doc, "TrayLeftDoubleClickAction"),
            tray_middle_click: job(doc, "TrayMiddleClickAction"),
            save_dir: (doc.bool("UseCustomScreenshotsPath") && !custom.is_empty()).then(|| PathBuf::from(custom)),
            sub_folder: doc.str("SaveImageSubFolderPattern").to_string(),
            sub_folder_window: doc.str("SaveImageSubFolderPatternWindow").to_string(),
            history: doc.bool("HistorySaveTasks"),
            index_text: doc.bool("HistorySaveOCRText"),
            workflows_only_edited: doc.bool("WorkflowsOnlyShowEdited"),
            hotkeys_enabled: !doc.bool("DisableHotkeys"),
            hidden_tools: doc.strings("HiddenTools"),
            list_view: doc.str("TaskViewMode") == "ListView",
            show_columns: doc.bool("ShowColumns"),
            thumb_size: {
                let v: Vec<f32> = doc.str("ThumbnailSize").split(',').filter_map(|x| x.trim().parse().ok()).collect();
                (v.first().copied().unwrap_or(200.0).clamp(50.0, 500.0), v.get(1).copied().unwrap_or(150.0).clamp(50.0, 500.0))
            },
            thumb_title: doc.bool("ShowThumbnailTitle"),
            thumb_title_top: doc.str("ThumbnailTitleLocation") != "Bottom",
            image_preview: doc.str("ImagePreview").to_string(),
            preview_bottom: doc.str("ImagePreviewLocation") == "Bottom",
            thumb_click: doc.str("ThumbnailClickAction").to_string(),
        }
    }
}

/// Settings files written before application settings moved into ShareX's shape kept them as
/// separate fields. Moves them into the document, in place.
pub(crate) fn migrate(obj: &mut Map<String, Value>) {
    let old = ["theme", "save_dir", "history", "index_text", "hotkeys_enabled", "tray_left_click", "show_tray", "hidden_tools"];
    if obj.contains_key("app") || !old.iter().any(|k| obj.contains_key(*k)) {
        return;
    }
    let b = |k: &str, d: bool| obj.get(k).and_then(Value::as_bool).unwrap_or(d);
    let mut doc = AppDoc::default();
    // LawyerX's defaults of that time, where a field was never saved.
    match obj.get("theme").and_then(Value::as_str).unwrap_or("system") {
        "dark" => doc.set("ThemeOptions.UseSystemTheme", false),
        "light" => {
            doc.set("ThemeOptions.UseSystemTheme", false);
            doc.set("ThemeOptions.Theme", "Light");
        }
        _ => doc.set("ThemeOptions.UseSystemTheme", true),
    }
    if let Some(dir) = obj.get("save_dir").and_then(Value::as_str) {
        doc.set("UseCustomScreenshotsPath", true);
        doc.set("CustomScreenshotsPath", dir);
    }
    doc.set("HistorySaveTasks", b("history", true));
    doc.set("HistorySaveOCRText", b("index_text", true));
    doc.set("DisableHotkeys", !b("hotkeys_enabled", true));
    doc.set("ShowTray", b("show_tray", true));
    let tray = match obj.get("tray_left_click").and_then(Value::as_str).unwrap_or("region") {
        "main_window" => "OpenMainWindow",
        "palette" => "CommandPalette",
        _ => "RectangleRegion",
    };
    doc.set("TrayLeftClickAction", tray);
    if let Some(h) = obj.get("hidden_tools").cloned() {
        doc.set("HiddenTools", h);
    }
    for k in old {
        obj.remove(k);
    }
    obj.insert("app".into(), doc.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn honoured_fields_exist_in_sharex_defaults() {
        for p in HONOURED {
            assert!(lookup(sharex_defaults(), p).is_some() || p.split('.').try_fold(sharex_defaults(), |v, k| v.get(k)).is_some(), "{p} is not an ApplicationConfig field");
        }
    }

    #[test]
    fn defaults_read_as_sharex_sets_them() {
        let v = AppView::of(&AppDoc::default());
        assert_eq!(v.theme, ThemePref::Dark);
        assert!(v.show_tray && v.history && !v.index_text && v.hotkeys_enabled);
        assert_eq!((v.tray_click, v.tray_double_click), (Job::RectangleRegion, Job::OpenMainWindow));
        assert_eq!(v.sub_folder, "%y-%mo");
        assert_eq!(v.save_dir, None);
    }

    #[test]
    fn old_fields_move_into_the_document() {
        let mut v = serde_json::json!({ "theme": "light", "save_dir": "D:\\Shots", "history": false, "index_text": true, "hotkeys_enabled": false, "tray_left_click": "palette", "hidden_tools": ["Ruler..."] });
        migrate(v.as_object_mut().unwrap());
        let doc = AppDoc(v["app"].clone());
        let a = AppView::of(&doc);
        assert_eq!(a.theme, ThemePref::Light);
        assert_eq!(a.save_dir, Some(PathBuf::from("D:\\Shots")));
        assert!(!a.history && a.index_text && !a.hotkeys_enabled && a.show_tray);
        assert_eq!(a.tray_click, Job::CommandPalette);
        assert_eq!(a.hidden_tools, ["Ruler..."]);
        assert!(v.get("theme").is_none(), "old fields are gone");
        // A file that never saved its theme followed Windows.
        let mut v = serde_json::json!({ "history": true });
        migrate(v.as_object_mut().unwrap());
        assert_eq!(AppView::of(&AppDoc(v["app"].clone())).theme, ThemePref::System);
    }
}
