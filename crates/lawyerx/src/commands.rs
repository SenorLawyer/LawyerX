//! Every command the menus can run, and the ShareX menu structure built from them.
//!
//! The same menu definitions feed the main window's left menu, the tray menu and the
//! task right-click menu, so they never disagree. Labels follow ShareX's wording.

use crate::app::Action;
use crate::menus::Entry;
use crate::settings::Settings;
use crate::toolwin::Tool;
use lx_platform::{MonitorInfo, WindowInfo};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Dialog {
    HotkeySettings,
    ApplicationSettings,
    TaskSettings,
    CustomUploaders,
    History,
    ImageHistory,
    About,
    /// ShareX's Debug log window.
    DebugLog,
    /// ShareX's Mouse highlighter window.
    MouseHighlighter,
    /// ShareX's Auto capture window.
    AutoCapture,
    /// The Actions toolbar's editor.
    ActionsToolbarEditor,
    /// Bring hotkeys, settings, uploaders and history over from ShareX.
    ImportShareX,
    /// One of ShareX's upload windows (crate::uploadwins).
    Upload(crate::uploadwins::Win),
    /// One of ShareX's image tools (Image combiner, splitter, ...).
    Tool(crate::toolwin::Tool),
    /// ShareX's video tools (videotools.rs).
    VideoConverter,
    VideoThumbnailer,
    FFmpegOptions,
    GifMaker,
    GifTrimmer,
    VideoPlayer,
    VideoTrimmer,
    /// ShareX's quick task menu editor.
    QuickTaskEditor,
    /// ShareX's first-run start screen.
    StartScreen,
    /// ShareX's Pin to screen window (the PinToScreen hotkey).
    PinToScreen,
    /// ShareX's Pin to screen options window, for the pin with this number.
    PinOptions(u64),
    /// ShareX's Background remover window.
    BackgroundRemover,
    /// ShareX's Scrolling capture window.
    ScrollingCapture,
    /// ShareX's image effects windows (fxwin.rs).
    Effects(crate::fxwin::FxDialog),
    /// ShareX's Stats window.
    Stats,
    /// ShareX's Display diagnostics window.
    DisplayDiagnostics,
    /// ShareX's icon pack prompt, shown once with the main window.
    IconPackPrompt,
    /// One of ShareX's utility tool windows (tools.rs).
    Utility(crate::tools::Tool),
}

/// A flag in "After capture tasks" or "After upload tasks" (ShareX's flag name), or Capture >
/// Show cursor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskFlag {
    AfterCapture(&'static str),
    AfterUpload(&'static str),
    ShowCursor,
}

/// Where a recording started without the overlay takes its area from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordArea {
    ActiveWindow,
    /// The task settings' pre-configured region.
    CustomRegion,
    /// The last recording's area (a region pick when there is none yet).
    LastRegion,
}

/// A tool that takes files from the task menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opener {
    ImageResizer,
    VideoTrimmer,
    GifTrimmer,
    AnalyzeImage,
    Ocr,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Cmd {
    /// The tray's Recent items: copy or open one (RecentTask.Copy / Open), by index.
    RecentCopy(usize),
    RecentOpen(usize),
    Capture(Action),
    CaptureMonitor(usize),
    CaptureWindow(u64),
    SetDelay(u32),
    /// Region capture whose result is pinned / read as text / used for its colour.
    PinRegion,
    OcrRegion,
    /// A region for the tool window that asked for it (OCR, QR code, Analyze image): no
    /// capture delay, and the window hears back even if no region could start.
    ToolRegion(crate::tools::Tool),
    /// The Analyze image window, started afresh (TaskHelpers.AnalyzeImage).
    AnalyzeImage,
    QrScan,
    /// The QR code window, with the clipboard's text (TaskHelpers.OpenQRCode).
    QrFromClipboard,
    /// The QR code window, scanning the screen (OpenQRCodeScanScreen).
    QrScanScreen,
    ScreenColorPicker,
    /// Region capture over the live screen (ShareX's transparent region window).
    RegionTransparent,
    /// The task settings' pre-configured region.
    CustomRegion,
    /// The window with the task settings' window title.
    CustomWindow,
    /// Measure on screen.
    Ruler,
    ScrollingCapture,
    ToggleAutoCapture,
    /// Start (true) or stop auto capture.
    SetAutoCapture(bool),
    /// Start or stop recording this area (GIF if true).
    RecordFrom(RecordArea, bool),
    StopRecording,
    PauseRecording,
    /// Stop recording and throw the recording away.
    AbortRecording,
    /// Pin the clipboard's image.
    PinClipboard,
    PinCloseAll,
    /// Keep the active window above the others, or stop.
    ToggleTopMost,
    UploadFile,
    UploadClipboard,
    OpenImageEditor,
    PinFile,
    /// ShareX's Image beautifier: an image (picked first when none is given) in the editor
    /// with the Background panel open (TaskHelpers.OpenImageBeautifier).
    ImageBeautifier(Option<std::path::PathBuf>),
    /// Files opened in one of the tools (the task menu's Resize image, Trim video, ...).
    OpenIn(Opener, Vec<std::path::PathBuf>),
    /// The QR code window showing this text (TaskHelpers.OpenQRCode).
    QrText(String),
    /// Stop all active uploads (TaskManager.StopAllTasks).
    StopUploads,
    /// Start or stop the mouse highlighter (MouseHighlighterManager.Toggle).
    ToggleMouseHighlighter,
    Workflow(usize),
    Toggle(TaskFlag),
    SetDestination(Option<String>),
    Dialog(Dialog),
    ScreenshotsFolder,
    DebugLog,
    /// Pick a folder, index it and upload the index (ShareX's UploadManager.IndexFolder).
    IndexFolder,
    /// Make the active window borderless, or give its border back (MakeActiveWindowBorderless).
    ActiveWindowBorderless,
    /// Pick a file and remove its metadata (TaskHelpers.StripMetadata).
    StripMetadata,
    ToggleHotkeys,
    OpenMain,
    /// Task settings for this hotkey row.
    EditTask(usize),
    Exit,
    /// ApplicationLifecycle.Restart(asAdmin: true): exit, then start again elevated.
    RestartAsAdmin,
    /// The Debug menu's tests: image, text and file upload, URL shortener, URL sharing.
    TestUpload(u8),
    /// ScreenshotDelayJustOnce: the screenshot delay goes back to 0 after one capture.
    ToggleDelayOnce,
    /// Application settings > Install dev build...
    InstallDevBuild,
    /// Open the tray icon's menu (ShareX's Toggle tray menu).
    ShowTrayMenu,
    /// Show or close ShareX's Actions toolbar.
    ToggleActionsToolbar,
    /// Open one of ShareX's upload windows or run its upload (crate::uploadwins).
    Upload(crate::uploadwins::UpCmd),
    /// ShareX's image effects (fxapp.rs).
    Effects(crate::fxwin::FxCmd),
    /// A common dialog from a menu or hotkey (image viewer, colour picker, ...).
    Common(crate::boxes::Common),
}

/// A delay in seconds as .NET's "0.#" writes it (1.5, 2, 0.3).
fn delay_text(seconds: f32) -> String {
    let t = (seconds * 10.0).round() / 10.0;
    if t.fract() == 0.0 { format!("{t:.0}") } else { format!("{t:.1}") }
}

/// Builds menus: entries refer to commands by index into `cmds`.
#[derive(Default)]
pub struct Builder {
    pub cmds: Vec<Cmd>,
}

impl Builder {
    fn id(&mut self, c: Cmd) -> u32 {
        self.cmds.push(c);
        (self.cmds.len() - 1) as u32
    }

    pub fn item(&mut self, icon: &'static str, label: &str, c: Cmd) -> Entry {
        let id = self.id(c);
        Entry::item(icon, label, id)
    }

    fn check(&mut self, label: &str, on: bool, c: Cmd) -> Entry {
        let id = self.id(c);
        Entry::check(label, on, id)
    }

    pub fn get(&self, action: u32) -> Option<Cmd> {
        self.cmds.get(action as usize).cloned()
    }

    /// A ShareX entry LawyerX does not have yet: shown in its place, greyed out.
    fn soon(icon: &'static str, label: &str) -> Entry {
        Entry::item(icon, label, u32::MAX).enabled(false)
    }

    /// Capture (MainMenuBuilder.BuildCaptureMenu).
    pub fn capture(&mut self, s: &Settings, monitors: &[MonitorInfo], windows: &[WindowInfo]) -> Vec<Entry> {
        let mut window_items: Vec<Entry> = windows
            .iter()
            .filter(|w| !w.title.trim().is_empty())
            .map(|w| {
                // ShareX truncates titles to 50 characters with "...".
                let title = if w.title.chars().count() > 50 { format!("{}...", w.title.chars().take(47).collect::<String>()) } else { w.title.clone() };
                self.item("window", &title, Cmd::CaptureWindow(w.id))
            })
            .collect();
        if window_items.is_empty() {
            window_items.push(Entry::item("window", "No windows found", u32::MAX).enabled(false));
        }
        let monitor_items: Vec<Entry> = monitors.iter().enumerate().map(|(i, m)| self.item("monitor", &format!("{}. {}x{}", i + 1, m.rect.w, m.rect.h), Cmd::CaptureMonitor(i))).collect();
        // ShareX: the current delay as "0.#", and a tick only on an exact match (within 0.01).
        let current = s.task().delay_s;
        let delay = delay_text(current);
        let mut delays: Vec<Entry> = (0..=5u32)
            .map(|d| {
                let id = self.id(Cmd::SetDelay(d));
                Entry::Item { icon: Some(if d == 0 { "timer-off" } else { "timer" }), label: format!("Screenshot delay: {d}s"), shortcut: String::new(), checked: Some((current - d as f32).abs() < 0.01), enabled: true, action: id }
            })
            .collect();
        delays.push(Entry::Sep);
        delays.push({
            let id = self.id(Cmd::ToggleDelayOnce);
            Entry::Item { icon: Some("timer"), label: "Just once".into(), shortcut: String::new(), checked: Some(s.app_doc().bool("ScreenshotDelayJustOnce")), enabled: true, action: id }
        });
        let show_cursor = {
            let id = self.id(Cmd::Toggle(TaskFlag::ShowCursor));
            Entry::Item { icon: Some("pointer"), label: "Show cursor".into(), shortcut: String::new(), checked: Some(s.task().show_cursor), enabled: true, action: id }
        };
        vec![
            self.item("fullscreen", "Fullscreen", Cmd::Capture(Action::Fullscreen)),
            Entry::sub("window", "Window", window_items),
            Entry::sub("monitor", "Monitor", monitor_items),
            self.item("region", "Region...", Cmd::Capture(Action::Region)),
            self.item("region-transparent", "Region (Transparent)...", Cmd::RegionTransparent),
            self.item("last-region", "Last region", Cmd::Capture(Action::LastRegion)),
            self.item("screen-recording", "Screen recording...", Cmd::Capture(Action::Record)),
            self.item("film", "Screen recording (GIF)...", Cmd::Capture(Action::RecordGif)),
            self.item("scrolling-capture", "Scrolling capture...", Cmd::ScrollingCapture),
            self.item("auto-capture", "Auto capture...", Cmd::ToggleAutoCapture),
            Entry::Sep,
            show_cursor,
            Entry::sub("timer", format!("Screenshot delay: {delay}s"), delays),
        ]
    }

    /// Upload (MainMenuBuilder.BuildUploadMenu).
    pub fn upload(&mut self) -> Vec<Entry> {
        vec![
            self.item("file-upload", "Upload file...", Cmd::UploadFile),
            self.item("folder-upload", "Upload folder...", Cmd::Upload(crate::uploadwins::UpCmd::Folder)),
            self.item("upload-clipboard", "Upload clipboard...", Cmd::Upload(crate::uploadwins::UpCmd::ClipboardMain)),
            self.item("file-text", "Upload text...", Cmd::Upload(crate::uploadwins::UpCmd::Text)),
            self.item("link", "Upload URL...", Cmd::Upload(crate::uploadwins::UpCmd::Url)),
            self.item("drag-drop-upload", "Drag and drop upload...", Cmd::Upload(crate::uploadwins::UpCmd::DragDrop)),
            self.item("short-link", "Shorten URL...", Cmd::Upload(crate::uploadwins::UpCmd::Shorten)),
        ]
    }

    /// Workflows (MainMenuBuilder.BuildWorkflowsMenu): every hotkey row, "*" after the name of
    /// one with its own settings, its keys after four spaces. The tray leaves out the link to
    /// Hotkey settings.
    pub fn workflows(&mut self, s: &Settings, tray: bool) -> Vec<Entry> {
        let mut v: Vec<Entry> = s
            .workflows
            .iter()
            .enumerate()
            .filter(|(_, w)| w.job != crate::jobs::Job::None)
            // Advanced > "Show only customized workflows".
            .filter(|(_, w)| !s.app().workflows_only_edited || w.custom())
            .map(|(i, w)| {
                let id = self.id(Cmd::Workflow(i));
                let keys = if w.hotkey.is_empty() { String::new() } else { crate::hotkeys::display(&w.hotkey) };
                let mut title = w.title();
                if w.custom() {
                    title.push('*');
                }
                if !keys.is_empty() {
                    title = format!("{title}    {keys}");
                }
                Entry::item(w.job.icon(), title, id).enabled(w.job.supported())
            })
            .collect();
        if !tray {
            if !v.is_empty() {
                v.push(Entry::Sep);
            }
            v.push(self.item("keyboard", "Add workflows from Hotkey settings...", Cmd::Dialog(Dialog::HotkeySettings)));
        }
        v
    }

    /// Tools (MainMenuBuilder.BuildToolCategories): five categories, each in ShareX's order.
    pub fn tool_categories(&mut self) -> Vec<(&'static str, Vec<Entry>)> {
        vec![
            ("Screen & color", vec![
                self.item("palette", "Color picker...", Cmd::Common(crate::boxes::Common::ColorPicker)),
                self.item("measure", "Measure...", Cmd::Ruler),
                self.item("mouse-highlighter", "Mouse highlighter...", Cmd::Dialog(Dialog::MouseHighlighter)),
                self.item("pin", "Pin to screen...", Cmd::PinRegion),
                self.item("ruler", "Ruler...", Cmd::Dialog(Dialog::Utility(crate::tools::Tool::ClassicRuler))),
                self.item("screen-color-picker", "Screen color picker...", Cmd::ScreenColorPicker),
            ]),
            ("Images", vec![
                self.item("background-remover", "Background remover...", Cmd::Dialog(Dialog::BackgroundRemover)),
                self.item("icon-converter", "Icon converter...", Cmd::Dialog(Dialog::Tool(Tool::IconConverter))),
                self.item("image-beautifier", "Image beautifier...", Cmd::ImageBeautifier(None)),
                self.item("combine", "Image combiner...", Cmd::Dialog(Dialog::Tool(Tool::ImageCombiner))),
                self.item("image-comparer", "Image comparer...", Cmd::Dialog(Dialog::Tool(Tool::ImageComparer))),
                self.item("image-converter", "Image converter...", Cmd::Dialog(Dialog::Tool(Tool::ImageConverter))),
                self.item("image-editor", "Image editor...", Cmd::OpenImageEditor),
                self.item("magic-wand", "Image effects...", Cmd::Effects(crate::fxwin::FxCmd::Tool)),
                self.item("resize", "Image resizer...", Cmd::Dialog(Dialog::Tool(Tool::ImageResizer))),
                self.item("split", "Image splitter...", Cmd::Dialog(Dialog::Tool(Tool::ImageSplitter))),
                self.item("image-thumbnailer", "Image thumbnailer...", Cmd::Dialog(Dialog::Tool(Tool::ImageThumbnailer))),
                Self::soon("layers", "Photo editor..."),
                Self::soon("pixel-editor", "Pixel editor..."),
                self.item("eye", "Image viewer...", Cmd::Common(crate::boxes::Common::ImageViewer)),
                self.item("stamp", "Image watermark...", Cmd::Dialog(Dialog::Tool(Tool::ImageWatermark))),
            ]),
            ("Video", vec![
                self.item("animated-gif-maker", "Animated GIF maker...", Cmd::Dialog(Dialog::GifMaker)),
                self.item("scissors-frame", "Animated GIF trimmer...", Cmd::Dialog(Dialog::GifTrimmer)),
                self.item("video-converter", "Video converter...", Cmd::Dialog(Dialog::VideoConverter)),
                self.item("circle-play", "Video player...", Cmd::Dialog(Dialog::VideoPlayer)),
                self.item("clapperboard", "Video thumbnailer...", Cmd::Dialog(Dialog::VideoThumbnailer)),
                self.item("scissors", "Video trimmer...", Cmd::Dialog(Dialog::VideoTrimmer)),
            ]),
            ("Data & text", vec![
                self.item("robot", "Analyze image...", Cmd::AnalyzeImage),
                self.item("hash", "Hash checker...", Cmd::Dialog(Dialog::Utility(crate::tools::Tool::HashChecker))),
                self.item("folder-tree", "Index folder...", Cmd::Dialog(Dialog::Utility(crate::tools::Tool::DirectoryIndexer))),
                self.item("tag", "Metadata...", Cmd::Dialog(Dialog::Utility(crate::tools::Tool::Metadata))),
                self.item("text-recognition", "OCR...", Cmd::OcrRegion),
                self.item("qr-code", "QR code...", Cmd::QrFromClipboard),
                Self::soon("remote-storage-browser", "Remote storage browser..."),
            ]),
            ("System", vec![
                self.item("borderless-window", "Borderless window...", Cmd::Dialog(Dialog::Utility(crate::tools::Tool::BorderlessWindow))),
                self.item("clipboard-viewer", "Clipboard viewer...", Cmd::Dialog(Dialog::Utility(crate::tools::Tool::ClipboardViewer))),
                self.item("inspect-window", "Inspect window...", Cmd::Dialog(Dialog::Utility(crate::tools::Tool::InspectWindow))),
                self.item("monitor-test", "Monitor test...", Cmd::Dialog(Dialog::Utility(crate::tools::Tool::MonitorTest))),
                self.item("activity", "Network monitor...", Cmd::Dialog(Dialog::Utility(crate::tools::Tool::NetworkMonitor))),
            ]),
        ]
    }

    /// Tools as one menu, its categories divided by separators (MainMenuBuilder.BuildToolsMenu).
    pub fn tools(&mut self, _s: &Settings) -> Vec<Entry> {
        let mut out = Vec::new();
        for (_, entries) in self.tool_categories() {
            if !out.is_empty() {
                out.push(Entry::Sep);
            }
            out.extend(entries);
        }
        out
    }

    /// After capture tasks (AfterCaptureTasks, in ShareX's order and words). Tasks LawyerX
    /// does not carry out yet show their saved state, greyed out.
    pub fn after_capture(&mut self, s: &Settings) -> Vec<Entry> {
        use crate::tasksettings as ts;
        let doc = s.task_doc();
        ts::AFTER_CAPTURE_INFO
            .iter()
            .map(|(flag, label, icon)| {
                let on = doc.has_flag("AfterCaptureJob", flag);
                if ts::AFTER_CAPTURE_DONE.contains(flag) {
                    let id = self.id(Cmd::Toggle(TaskFlag::AfterCapture(flag)));
                    Entry::Item { icon: Some(icon), label: (*label).into(), shortcut: String::new(), checked: Some(on), enabled: true, action: id }
                } else {
                    Entry::Item { icon: Some(icon), label: (*label).into(), shortcut: String::new(), checked: Some(on), enabled: false, action: u32::MAX }
                }
            })
            .collect::<Vec<Entry>>()
            .into_iter()
            .fold(Vec::new(), |mut out, e| {
                let effects = matches!(&e, Entry::Item { label, .. } if label == "Add image effects");
                out.push(e);
                if effects {
                    out.push(self.effect_presets(s));
                }
                out
            })
    }

    /// The presets of "Add image effects" (MainMenuBuilder.BuildImageEffectPresetMenu), as a
    /// submenu after it: LawyerX's menus cannot hang a submenu off a check item.
    fn effect_presets(&mut self, s: &Settings) -> Entry {
        let doc = s.task_doc();
        let presets = lx_core::effects::json::presets_from(doc.get("ImageSettings.ImageEffectPresets"));
        let sel = doc.num("ImageSettings.SelectedImageEffectPreset").max(0.0) as usize;
        let mut items: Vec<Entry> = presets.iter().enumerate().map(|(i, p)| {
            let id = self.id(Cmd::Effects(crate::fxwin::FxCmd::Select(i)));
            Entry::check(p.menu_name(), i == sel, id)
        }).collect();
        if items.is_empty() {
            items.push(Entry::plain("No image effect presets", u32::MAX).enabled(false));
        }
        Entry::sub("magic-wand", "Image effect preset", items)
    }

    /// After upload tasks (AfterUploadTasks).
    pub fn after_upload(&mut self, s: &Settings) -> Vec<Entry> {
        use crate::tasksettings as ts;
        let doc = s.task_doc();
        ts::AFTER_UPLOAD_INFO
            .iter()
            .map(|(flag, label, icon)| {
                let on = doc.has_flag("AfterUploadJob", flag);
                if ts::AFTER_UPLOAD_DONE.contains(flag) {
                    let id = self.id(Cmd::Toggle(TaskFlag::AfterUpload(flag)));
                    Entry::Item { icon: Some(icon), label: (*label).into(), shortcut: String::new(), checked: Some(on), enabled: true, action: id }
                } else {
                    Entry::Item { icon: Some(icon), label: (*label).into(), shortcut: String::new(), checked: Some(on), enabled: false, action: u32::MAX }
                }
            })
            .collect()
    }

    /// Destinations (MainMenuBuilder.BuildDestinationsMenu). LawyerX uploads through custom
    /// uploaders only (ShareX's built-in services are out of scope), and the one chosen here
    /// takes images, text and files alike, so there is one choice.
    pub fn destinations(&mut self, s: &Settings) -> Vec<Entry> {
        let current = s.upload_to.clone().unwrap_or_else(|| "None".into());
        let mut uploaders = vec![self.check("None", s.upload_to.is_none(), Cmd::SetDestination(None))];
        for d in &s.destinations {
            uploaders.push(self.check(&d.name, s.upload_to.as_deref() == Some(d.name.as_str()), Cmd::SetDestination(Some(d.name.clone()))));
        }
        let mut out = vec![Entry::sub("image", format!("Image uploader: {current}"), uploaders)];
        // The other kinds go to the custom uploader chosen for them (LawyerX has no built-in services).
        use crate::customuploaders::Type;
        for (t, icon) in [(Type::Text, "file-text"), (Type::File, "file-upload"), (Type::Shortener, "short-link"), (Type::Sharing, "share")] {
            let chosen = crate::customuploaders::selected_name(s, t).map(str::to_string);
            let list: Vec<Entry> = crate::destsettings::candidates(s, t).into_iter().map(|i| &s.destinations[i]).map(|d| self.check(&crate::customuploaders::title_of(d), chosen.as_deref() == Some(d.name.as_str()), Cmd::Upload(crate::uploadwins::UpCmd::Choose(t, d.name.clone())))).collect();
            let shown = chosen.as_deref().and_then(|n| s.destinations.iter().find(|d| d.name == n)).map(crate::customuploaders::title_of).unwrap_or_else(|| "None".into());
            out.push(if list.is_empty() { Self::soon(icon, &format!("{}: None", t.label())) } else { Entry::sub(icon, format!("{}: {shown}", t.label()), list) });
        }
        out
    }

    /// Debug (MainMenuBuilder.BuildDebugMenu).
    pub fn debug(&mut self) -> Vec<Entry> {
        vec![
            self.item("file-text", "Show debug log...", Cmd::DebugLog),
            self.item("monitor", "Display diagnostics...", Cmd::Dialog(Dialog::DisplayDiagnostics)),
            self.item("image-upload", "Test image upload", Cmd::TestUpload(0)),
            self.item("file-upload", "Test text upload", Cmd::TestUpload(1)),
            self.item("upload", "Test file upload", Cmd::TestUpload(2)),
            self.item("short-link", "Test URL shortener", Cmd::TestUpload(3)),
            self.item("share", "Test URL sharing", Cmd::TestUpload(4)),
        ]
    }

    /// The tray menu (MainMenuBuilder.BuildTrayMenu).
    pub fn tray(&mut self, s: &Settings, monitors: &[MonitorInfo], windows: &[WindowInfo], hotkeys_on: bool) -> Vec<Entry> {
        let capture = self.capture(s, monitors, windows);
        let upload = self.upload();
        let workflows = self.workflows(s, true);
        let tools = self.tools(s);
        let after_capture = self.after_capture(s);
        let after_upload = self.after_upload(s);
        let destinations = self.destinations(s);
        let mut out = vec![
            Entry::sub("camera", "Capture", capture),
            Entry::sub("upload", "Upload", upload),
            Entry::sub("workflows", "Workflows", workflows),
            Entry::sub("wrench", "Tools", tools),
            Entry::Sep,
            Entry::sub("after-capture-tasks", "After capture tasks", after_capture),
            Entry::sub("after-upload-tasks", "After upload tasks", after_upload),
            Entry::sub("destinations", "Destinations", destinations),
            Entry::Sep,
            self.item("settings", "Application settings...", Cmd::Dialog(Dialog::ApplicationSettings)),
            self.item("sliders", "Task settings...", Cmd::Dialog(Dialog::TaskSettings)),
            self.item("keyboard", "Hotkey settings...", Cmd::Dialog(Dialog::HotkeySettings)),
            self.item(if hotkeys_on { "keyboard-off" } else { "keyboard" }, if hotkeys_on { "Disable hotkeys" } else { "Enable hotkeys" }, Cmd::ToggleHotkeys),
            self.item("destination-settings", "Destination settings...", Cmd::Dialog(Dialog::Upload(crate::uploadwins::Win::Destinations))),
            self.item("custom-uploader-settings", "Custom uploader settings...", Cmd::Dialog(Dialog::CustomUploaders)),
            Entry::Sep,
            self.item("screenshots-folder", "Screenshots folder...", Cmd::ScreenshotsFolder),
            self.item("history", "History...", Cmd::Dialog(Dialog::History)),
            self.item("image-history", "Image history...", Cmd::Dialog(Dialog::ImageHistory)),
            Entry::Sep,
            self.item("restart-as-admin", "Restart as administrator", Cmd::RestartAsAdmin),
        ];
        // Recent items, when they are kept and shown here and there are some.
        let app = s.app_doc();
        let recent = crate::recent::list(app);
        if app.bool("RecentTasksSave") && app.bool("RecentTasksShowInTrayMenu") && !recent.is_empty() {
            let mut order: Vec<usize> = (0..recent.len()).collect();
            if app.bool("RecentTasksTrayMenuMostRecentFirst") {
                order.reverse();
            }
            let items = order.into_iter().map(|i| {
                let t = &recent[i];
                Entry::sub(t.icon(), t.tray_text(), vec![self.item("copy", "Copy", Cmd::RecentCopy(i)), self.item("external-link", "Open", Cmd::RecentOpen(i))])
            }).collect();
            out.push(Entry::sub("recent-items", "Recent items", items));
        }
        out.extend([
            self.item("toolbar", "Actions toolbar", Cmd::ToggleActionsToolbar),
            self.item("window", "Show LawyerX", Cmd::OpenMain),
            self.item("exit", "Exit", Cmd::Exit),
        ]);
        out
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    fn icons(entries: &[Entry], out: &mut Vec<&'static str>) {
        for e in entries {
            match e {
                Entry::Item { icon: Some(i), .. } => out.push(i),
                Entry::Sub { icon, entries, .. } => {
                    out.extend(icon.iter());
                    icons(entries, out);
                }
                _ => {}
            }
        }
    }

    #[test]
    fn the_delay_reads_as_sharex_writes_it() {
        assert_eq!(delay_text(0.0), "0");
        assert_eq!(delay_text(1.5), "1.5");
        assert_eq!(delay_text(2.04), "2");
    }

    #[test]
    fn tray_menu_has_sharex_order_and_every_icon_exists() {
        let mut s = Settings::default();
        s.workflows.push(crate::settings::Workflow { name: "Grab text".into(), ..Default::default() });
        let monitors = vec![MonitorInfo { id: "M".into(), rect: lx_core::Rect::new(0, 0, 1920, 1080), scale: 1.0, primary: true, hdr: false, refresh_hz: 60.0 }];
        let windows = vec![WindowInfo { id: 7, rect: lx_core::Rect::new(0, 0, 100, 100), title: "Notes".into(), app: String::new(), pid: 0 }];
        let mut b = Builder::default();
        let entries = b.tray(&s, &monitors, &windows, true);
        let labels: Vec<&str> = entries
            .iter()
            .filter_map(|e| match e {
                Entry::Item { label, .. } | Entry::Sub { label, .. } => Some(label.as_str()),
                Entry::Sep => None,
            })
            .collect();
        assert_eq!(&labels[..4], ["Capture", "Upload", "Workflows", "Tools"]);
        assert_eq!(labels.last(), Some(&"Exit"));
        let mut names = Vec::new();
        icons(&entries, &mut names);
        for n in names {
            assert!(crate::icons::exists(n), "missing icon {n}");
        }
        // Every action number refers to a command.
        fn actions(entries: &[Entry], out: &mut Vec<u32>) {
            for e in entries {
                match e {
                    Entry::Item { action, enabled: true, .. } => out.push(*action),
                    Entry::Sub { entries, .. } => actions(entries, out),
                    _ => {}
                }
            }
        }
        let mut ids = Vec::new();
        actions(&entries, &mut ids);
        assert!(ids.iter().all(|&a| b.get(a).is_some()));
        assert_eq!(b.get(ids[0]), Some(Cmd::Capture(Action::Fullscreen)));
    }
}
