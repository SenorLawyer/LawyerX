//! Task settings, ported from ShareX 22.5's TaskSettingsWindow and TaskSettingsPageBuilder
//! (docs/port/task-settings-spec.md lists every page and control). The same window edits the
//! default task settings or one hotkey's: for a hotkey, the Task page comes first and each
//! section has its "Override ..." card; sections it does not override show the defaults,
//! greyed out.
//!
//! Every control is bound to its field in the task document (tasksettings.rs). Fields LawyerX
//! does not act on yet (`tasksettings::honoured`) are shown in place, greyed out, so nothing
//! of ShareX's window is missing and nothing pretends to work.

use crate::jobs::Job;
use crate::menus::Entry as MenuEntry;
use crate::settings::{Settings, Workflow};
use crate::settingsui::{NavItem, PageUi, SettingsUi};
use crate::sx::Sx;
use crate::tasksettings::{self as ts, TaskDoc};
use serde_json::Value;

pub const SIZE: (f32, f32) = (950.0, 720.0);

/// What the window asks of the app.
#[derive(Clone, Debug, PartialEq)]
pub enum TaskRequest {
    /// Settings changed: save them (and re-read what depends on them).
    Save,
    /// Pick the screenshots folder for this hotkey.
    PickScreenshotsFolder,
    /// Select the pre-configured region on screen (for this hotkey, or the defaults).
    SelectRegion,
    /// Choose the program for the action being edited.
    BrowseProgram,
    /// Open Screen recording options (FFmpegOptionsWindow) for this task.
    ScreenRecordingOptions,
    /// Image effects configuration...: the preset window for this hotkey (or the defaults).
    ImageEffects,
    /// Browse... in the watch folder editor.
    BrowseWatchFolder,
    /// A colour button: pick a colour for this field, starting from this one ([r, g, b, a]).
    PickColor(String, [u8; 4]),
    /// A custom sound's "...": choose the sound file for this field.
    PickSound(String),
}

pub struct TaskWin {
    pub ui: SettingsUi,
    /// The hotkey row whose settings are edited, or `None` for the default task settings.
    pub row: Option<usize>,
    pub requests: Vec<TaskRequest>,
    /// The Actions page's selection and action editor.
    pub actions: crate::actionedit::ActionsUi,
    pub watch: crate::watchedit::WatchUi,
    /// The Uploader filters page: the selected filter, and the uploader and extensions being edited.
    pub filters: FilterUi,
    /// The Notification buttons editor.
    pub notif: crate::notifbtns::NotifUi,
    /// "Customize toolbar..." for the image editor or region capture.
    pub toolbar: Option<crate::tbcustom::Dialog>,
}

/// Set by a "Customize toolbar..." button: 1 the image editor's, 2 region capture's.
static CUSTOMIZE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

fn nav(row: bool) -> Vec<NavItem> {
    let mut v = Vec::new();
    if row {
        v.push(NavItem::new("task", "Task", "keyboard"));
    }
    v.extend([
        NavItem::new("general", "General", "settings").with(vec![NavItem::new("general-notifications", "Notifications", "bell")]),
        NavItem::new("image", "Image", "image").with(vec![NavItem::new("image-effects", "Effects", "magic-wand"), NavItem::new("image-thumbnail", "Thumbnail", "images")]),
        NavItem::new("capture", "Capture", "camera").with(vec![NavItem::new("capture-region", "Region capture", "crop"), NavItem::new("capture-screen-recorder", "Screen recorder", "video"), NavItem::new("capture-ocr", "OCR", "text-recognition")]),
        NavItem::new("upload", "Upload", "upload").with(vec![NavItem::new("upload-file-naming", "File naming", "file-edit"), NavItem::new("upload-clipboard", "Clipboard upload", "clipboard"), NavItem::new("upload-filters", "Uploader filters", "filter")]),
        NavItem::new("tools", "Tools", "wrench").with(vec![NavItem::new("tools-image-editor", "Image editor", "image"), NavItem::new("tools-mouse-highlighter", "Mouse highlighter", "pointer-click")]),
        NavItem::new("actions", "Actions", "zap"),
        NavItem::new("watch-folders", "Watch folders", "folder-search"),
        NavItem::new("advanced", "Advanced", "sliders"),
    ]);
    v
}

/// The window title (ShareX: "ShareX - Task settings" / "... for {task}").
pub fn title(s: &Settings, row: Option<usize>) -> String {
    match row.and_then(|i| s.workflows.get(i)) {
        Some(w) => format!("LawyerX - Task settings for {}", w.title()),
        None => "LawyerX - Task settings".into(),
    }
}

impl TaskWin {
    pub fn new(row: Option<usize>) -> Self {
        Self { ui: SettingsUi::new(if row.is_some() { "task" } else { "general-notifications" }), row, requests: Vec::new(), actions: Default::default(), watch: Default::default(), filters: Default::default(), notif: Default::default(), toolbar: None }
    }

    pub fn show(&mut self, ui: &mut egui::Ui, s: &mut Settings, dark: bool) {
        let sx = Sx::of(dark);
        let row = self.row.filter(|i| *i < s.workflows.len());
        // In the default settings, General and Upload open their first page (they hold only
        // the override card, which the defaults do not have).
        if row.is_none() {
            match self.ui.selected {
                "general" => self.ui.selected = "general-notifications",
                "upload" => self.ui.selected = "upload-file-naming",
                "task" => self.ui.selected = "general-notifications",
                _ => {}
            }
        }
        let mut doc = match row {
            Some(i) => s.row_doc(&s.workflows[i]),
            None => s.task_doc().clone(),
        };
        let before = doc.clone();
        let mut wf = row.map(|i| s.workflows[i].clone());
        let destinations: Vec<String> = s.destinations.iter().map(|d| d.name.clone()).collect();
        let mut pick_folder = false;
        let mut pick_sound: Option<String> = None;
        let mut select_region = false;
        let mut open_effects = false;
        let mut notif_buttons = false;
        let mut goto: Option<&'static str> = None;
        let items = nav(row.is_some());
        let is_row = row.is_some();
        self.ui.show(ui, &sx, &items, |id, p| {
            let mut c = Ctx::new(&mut doc, is_row);
            match id {
                "task" => {
                    if let Some(w) = wf.as_mut() {
                        task_page(p, &mut c, w, &destinations, &mut pick_folder);
                    }
                }
                "general" => {
                    c.override_card(p, "UseDefaultGeneralSettings", "Override general settings");
                }
                "general-notifications" => notifications_page(p, &mut c, &mut pick_sound, &mut notif_buttons),
                "image" => image_page(p, &mut c),
                "image-effects" => effects_page(p, &mut c, &mut open_effects),
                "image-thumbnail" => thumbnail_page(p, &mut c),
                "capture" => capture_page(p, &mut c, &mut select_region),
                "capture-region" => region_page(p, &mut c),
                "capture-screen-recorder" => {
                    if recorder_page(p, &mut c) {
                        goto = Some("tools-mouse-highlighter");
                    }
                }
                "capture-ocr" => ocr_page(p, &mut c),
                "upload" => {
                    c.override_card(p, "UseDefaultUploadSettings", "Override upload settings");
                }
                "upload-file-naming" => naming_page(p, &mut c),
                "upload-clipboard" => clipboard_page(p, &mut c),
                "upload-filters" => filters_page(p, &mut c, &mut self.filters, &destinations),
                "tools" => tools_page(p, &mut c),
                "tools-image-editor" => image_editor_page(p, &mut c),
                "tools-mouse-highlighter" => highlighter_page(p, &mut c),
                "actions" => actions_page(p, &mut c, &mut self.actions),
                "watch-folders" => watch_page(p, &mut c, &mut self.watch),
                "advanced" => advanced_page(p, &mut c),
                _ => {}
            }
        });
        if notif_buttons {
            self.notif.open(&doc);
        }
        match CUSTOMIZE.swap(0, std::sync::atomic::Ordering::Relaxed) {
            1 => self.toolbar = Some(crate::tbcustom::Dialog::open(&doc, false)),
            2 => self.toolbar = Some(crate::tbcustom::Dialog::open(&doc, true)),
            _ => {}
        }
        // Customize toolbar, over the whole window.
        if let Some(d) = self.toolbar.as_mut() {
            let full = ui.ctx().content_rect();
            let closed = egui::Area::new(egui::Id::NULL.with("toolbar-customization"))
                .order(egui::Order::Tooltip)
                .fade_in(false)
                .constrain(false)
                .fixed_pos(full.min)
                .show(ui.ctx(), |ui| crate::tbcustom::dialog(ui, full, &sx, d, &mut doc))
                .inner;
            if closed {
                self.toolbar = None;
            }
        }
        // The Notification buttons editor, over the whole window.
        if self.notif.edit.is_some() {
            let full = ui.ctx().content_rect();
            let notif = &mut self.notif;
            egui::Area::new(egui::Id::NULL.with("notification-buttons-editor"))
                .order(egui::Order::Tooltip)
                .fade_in(false)
                .constrain(false)
                .fixed_pos(full.min)
                .show(ui.ctx(), |ui| crate::notifbtns::editor(ui, full, &sx, dark, notif, &mut doc));
        }
        // The action editor, over the whole window.
        if self.actions.edit.is_some() {
            let full = ui.ctx().content_rect();
            let actions = &mut self.actions;
            let request = egui::Area::new(egui::Id::NULL.with("action-editor"))
                // Above the settings pages, which draw some of their parts in the foreground.
                .order(egui::Order::Tooltip)
                .fade_in(false)
                .constrain(false)
                .fixed_pos(full.min)
                .show(ui.ctx(), |ui| crate::actionedit::editor(ui, full, &sx, actions, &mut doc))
                .inner;
            if let Some(crate::actionedit::EditorRequest::Browse) = request {
                self.requests.push(TaskRequest::BrowseProgram);
            }
        }
        // The watch folder editor, over the whole window.
        if self.watch.edit.is_some() {
            let full = ui.ctx().content_rect();
            let watch = &mut self.watch;
            let request = egui::Area::new(egui::Id::NULL.with("watch-editor"))
                .order(egui::Order::Tooltip)
                .fade_in(false)
                .constrain(false)
                .fixed_pos(full.min)
                .show(ui.ctx(), |ui| crate::watchedit::editor(ui, full, &sx, watch, &mut doc))
                .inner;
            if let Some(crate::watchedit::EditorRequest::Browse) = request {
                self.requests.push(TaskRequest::BrowseWatchFolder);
            }
        }
        if let Some(g) = goto {
            self.ui.selected = g;
        }
        if crate::ffmpegopts::OPEN_REQUESTED.swap(false, std::sync::atomic::Ordering::SeqCst) {
            self.requests.push(TaskRequest::ScreenRecordingOptions);
        }
        if pick_folder {
            self.requests.push(TaskRequest::PickScreenshotsFolder);
        }
        if let Some(path) = pick_sound {
            self.requests.push(TaskRequest::PickSound(path));
        }
        if select_region {
            self.requests.push(TaskRequest::SelectRegion);
        }
        if open_effects {
            self.requests.push(TaskRequest::ImageEffects);
        }
        if let Some((path, c)) = self.ui.pick.take() {
            self.requests.push(TaskRequest::PickColor(path, c));
        }
        let mut changed = false;
        if let (Some(i), Some(w)) = (row, wf) {
            if w.job != s.workflows[i].job || w.name != s.workflows[i].name {
                s.workflows[i].job = w.job;
                s.workflows[i].name = w.name;
                changed = true;
            }
        }
        if doc != before {
            match row {
                Some(i) => s.workflows[i].task = ts::cleaned(&doc),
                None => *s.task_mut() = doc,
            }
            changed = true;
        }
        if changed {
            self.requests.push(TaskRequest::Save);
        }
    }
}

use crate::bind::{Ctx, NOT_YET};

// ---- pages (TaskSettingsPageBuilder.Build*Page, in order) ----

/// The menu button's text (the chosen tasks' names, or "None") and icon (the last one's).
fn flags_text(doc: &TaskDoc, path: &str, info: &'static [(&'static str, &'static str, &'static str)]) -> (String, &'static str) {
    let set = doc.flags(path);
    let names: Vec<&str> = info.iter().filter(|(f, _, _)| set.contains(f)).map(|(_, l, _)| *l).collect();
    let icon = info.iter().rev().find(|(f, _, _)| set.contains(f)).map(|(_, _, i)| *i).unwrap_or("");
    (if names.is_empty() { "None".into() } else { names.join(", ") }, icon)
}

fn flag_entries(doc: &TaskDoc, path: &str, info: &[(&str, &str, &'static str)], done: &[&str]) -> Vec<MenuEntry> {
    info.iter()
        .enumerate()
        .map(|(i, (f, l, icon))| {
            let ok = done.contains(f);
            MenuEntry::Item { icon: Some(icon), label: if ok { l.to_string() } else { format!("{l}  (not in LawyerX yet)") }, shortcut: String::new(), checked: Some(doc.has_flag(path, f)), enabled: ok, action: i as u32 }
        })
        .collect()
}

fn task_page(p: &mut PageUi, c: &mut Ctx<TaskDoc>, w: &mut Workflow, destinations: &[String], pick_folder: &mut bool) {
    p.card("Task", |p| {
        let job = w.job;
        let icon = if job == Job::None { "circle-dashed" } else { job.icon() };
        let mut jobs = Vec::new();
        let chosen = p.row("Task:", None, |p| {
            p.menu_button("task-job", icon, job.name(), 250.0, false, || {
                let mut root = Vec::new();
                for (cat, list) in Job::groups() {
                    let items: Vec<MenuEntry> = list
                        .into_iter()
                        .map(|j| {
                            jobs.push(j);
                            let ok = j.supported() || j == Job::None;
                            MenuEntry::Item { icon: Some(if j == Job::None { "circle-dashed" } else { j.icon() }), label: if ok { j.name().into() } else { format!("{}  (not in LawyerX yet)", j.name()) }, shortcut: String::new(), checked: Some(j == job), enabled: ok, action: (jobs.len() - 1) as u32 }
                        })
                        .collect();
                    if cat.is_empty() {
                        root.extend(items);
                    } else {
                        root.push(MenuEntry::Sub { icon: None, label: cat.into(), entries: items });
                    }
                }
                root
            })
        })
        .flatten();
        if let Some(a) = chosen {
            if let Some(j) = Job::groups().into_iter().flat_map(|(_, l)| l).nth(a as usize) {
                w.job = j;
            }
        }
        p.row("Description:", None, |p| p.text(&mut w.name));
    });
    p.card("After capture tasks", |p| {
        c.check_inv(p, "Override after capture tasks", "UseDefaultAfterCaptureJob", true);
        let own = c.own("UseDefaultAfterCaptureJob");
        let (text, icon) = flags_text(c.doc, "AfterCaptureJob", ts::AFTER_CAPTURE_INFO);
        let doc = c.doc.clone();
        let mut chosen = None;
        p.enabled(own, |p| chosen = p.menu_button("task-after-capture", if icon.is_empty() { "image-upload" } else { icon }, &text, 300.0, true, || flag_entries(&doc, "AfterCaptureJob", ts::AFTER_CAPTURE_INFO, ts::AFTER_CAPTURE_DONE)));
        if let Some((f, _, _)) = chosen.and_then(|a| ts::AFTER_CAPTURE_INFO.get(a as usize)) {
            let on = !c.doc.has_flag("AfterCaptureJob", f);
            c.doc.set_flag("AfterCaptureJob", ts::AFTER_CAPTURE, f, on);
        }
    });
    p.card("After upload tasks", |p| {
        c.check_inv(p, "Override after upload tasks", "UseDefaultAfterUploadJob", true);
        let own = c.own("UseDefaultAfterUploadJob");
        let (text, icon) = flags_text(c.doc, "AfterUploadJob", ts::AFTER_UPLOAD_INFO);
        let doc = c.doc.clone();
        let mut chosen = None;
        p.enabled(own, |p| chosen = p.menu_button("task-after-upload", if icon.is_empty() { "cloud-upload" } else { icon }, &text, 300.0, true, || flag_entries(&doc, "AfterUploadJob", ts::AFTER_UPLOAD_INFO, ts::AFTER_UPLOAD_DONE)));
        if let Some((f, _, _)) = chosen.and_then(|a| ts::AFTER_UPLOAD_INFO.get(a as usize)) {
            let on = !c.doc.has_flag("AfterUploadJob", f);
            c.doc.set_flag("AfterUploadJob", ts::AFTER_UPLOAD, f, on);
        }
    });
    p.card("Destinations", |p| {
        c.check_inv(p, "Override destinations", "UseDefaultDestinations", false);
        p.enabled(false, |p| {
            p.menu_button("task-destinations", "destinations", "Destinations...", 300.0, true, Vec::new);
        });
    });
    p.card("Uploader accounts", |p| {
        if !destinations.is_empty() {
            c.check(p, "Override default custom uploader", "OverrideCustomUploader");
            let on = c.b("OverrideCustomUploader");
            let mut i = (c.doc.num("CustomUploaderIndex").max(0.0) as usize).min(destinations.len() - 1);
            let names: Vec<&str> = destinations.iter().map(String::as_str).collect();
            let avail = vec![true; names.len()];
            p.enabled(on, |p| {
                if p.row("Custom uploader:", None, |p| p.combo("task-custom-uploader", &mut i, &names, &avail)) == Some(true) {
                    c.doc.set("CustomUploaderIndex", i as i64);
                }
            });
        }
    });
    p.card("Screenshots folder", |p| {
        c.check(p, "Override screenshots folder", "OverrideScreenshotsFolder");
        let on = c.b("OverrideScreenshotsFolder");
        let mut folder = c.doc.str("ScreenshotsFolder").to_string();
        p.enabled(on, |p| {
            let (changed, b) = p.text_with_buttons(&mut folder, &[("Browse...", true)]);
            if changed {
                c.doc.set("ScreenshotsFolder", folder.clone());
            }
            if b == Some(0) {
                *pick_folder = true;
            }
        });
    });
}

fn notifications_page(p: &mut PageUi, c: &mut Ctx<TaskDoc>, pick_sound: &mut Option<String>, notif_buttons: &mut bool) {
    let live = c.own("UseDefaultGeneralSettings");
    p.card_enabled(live, "Sounds", |p| {
        c.check(p, "Play sound after capture is made", "GeneralSettings.PlaySoundAfterCapture");
        c.check(p, "Play sound after task is completed", "GeneralSettings.PlaySoundAfterUpload");
        c.check(p, "Play sound after action is completed", "GeneralSettings.PlaySoundAfterAction");
    });
    p.card_enabled(live, "Toast notification", |p| {
        c.check(p, "Show toast notification after task is completed", "GeneralSettings.ShowToastNotificationAfterTaskCompleted");
        let on = c.b("GeneralSettings.ShowToastNotificationAfterTaskCompleted");
        p.enabled(on, |p| {
            c.number(p, "Duration (seconds):", "GeneralSettings.ToastWindowDuration", 0.0, 60.0, 0.1, 1, None);
            c.number(p, "Fade duration (seconds):", "GeneralSettings.ToastWindowFadeDuration", 0.0, 10.0, 0.1, 1, None);
            let places = ["TopLeft", "TopCenter", "TopRight", "MiddleLeft", "MiddleCenter", "MiddleRight", "BottomLeft", "BottomCenter", "BottomRight"];
            let opts: Vec<(&str, &str)> = places.iter().map(|x| (*x, *x)).collect();
            c.combo(p, "Placement:", "GeneralSettings.ToastWindowPlacement", &opts, None);
            c.combo(p, "Monitor:", "GeneralSettings.ToastWindowMonitor", &[("ActiveMonitor", "Active monitor"), ("PrimaryMonitor", "Primary monitor")], None);
            size_part(p, c, "Width:", "GeneralSettings.ToastWindowSize", 0, 100.0);
            size_part(p, c, "Height:", "GeneralSettings.ToastWindowSize", 1, 50.0);
            let clicks = [
                ("CloseNotification", "Close notification"),
                ("AnnotateImage", "Edit image"),
                ("CopyImageToClipboard", "Copy image"),
                ("CopyFile", "Copy file"),
                ("CopyFilePath", "Copy file path"),
                ("CopyUrl", "Copy link"),
                ("OpenFile", "Open file"),
                ("OpenFolder", "Open folder"),
                ("OpenUrl", "Open link"),
                ("Upload", "Upload file"),
                ("PinToScreen", "Pin to screen"),
                ("DeleteFile", "Delete file locally"),
            ];
            c.combo(p, "Left click action:", "GeneralSettings.ToastWindowLeftClickAction", &clicks, None);
            c.combo(p, "Right click action:", "GeneralSettings.ToastWindowRightClickAction", &clicks, None);
            c.combo(p, "Middle click action:", "GeneralSettings.ToastWindowMiddleClickAction", &clicks, None);
            c.number(p, "Notification button size:", "GeneralSettings.ToastWindowButtonSize", 16.0, 128.0, 1.0, 0, None);
            if p.row("Notification buttons:", None, |p| p.button("Configure...")) == Some(true) {
                *notif_buttons = true;
            }
            c.check(p, "Automatically hide on screen capture", "GeneralSettings.ToastWindowAutoHide");
            c.check(p, "Disable toast notifications on fullscreen", "GeneralSettings.DisableNotificationsOnFullscreen");
        });
    });
    p.card_enabled(live, "Custom sounds", |p| {
        for (label, flag, path) in [
            ("Use custom capture sound", "GeneralSettings.UseCustomCaptureSound", "GeneralSettings.CustomCaptureSoundPath"),
            ("Use custom task completed sound", "GeneralSettings.UseCustomTaskCompletedSound", "GeneralSettings.CustomTaskCompletedSoundPath"),
            ("Use custom action completed sound", "GeneralSettings.UseCustomActionCompletedSound", "GeneralSettings.CustomActionCompletedSoundPath"),
            ("Use custom error sound", "GeneralSettings.UseCustomErrorSound", "GeneralSettings.CustomErrorSoundPath"),
        ] {
            c.check(p, label, flag);
            let mut v = c.doc.str(path).to_string();
            let on = c.doc.bool(flag);
            let (changed, button) = p.enabled(on, |p| p.text_with_buttons(&mut v, &[("...", true)]));
            if changed {
                c.doc.set(path, v);
            }
            if button.is_some() {
                *pick_sound = Some(path.to_string());
            }
        }
    });
}

/// One part of a "W, H" size stored as text ("400, 300").
fn size_part(p: &mut PageUi, c: &mut Ctx<TaskDoc>, label: &str, path: &str, part: usize, min: f64) {
    let text = c.doc.str(path).to_string();
    let mut parts: Vec<f64> = text.split(',').map(|x| x.trim().parse().unwrap_or(0.0)).collect();
    parts.resize(2, 0.0);
    let mut v = parts[part];
    let live = ts::honoured(path);
    let mut changed = false;
    p.enabled(live, |p| {
        p.row(label, if live { None } else { Some(NOT_YET) }, |p| changed = p.number(&mut v, min, 2000.0, 1.0, 0));
    });
    if changed {
        parts[part] = v.round();
        c.doc.set(path, format!("{}, {}", parts[0], parts[1]));
    }
}

fn image_page(p: &mut PageUi, c: &mut Ctx<TaskDoc>) {
    let live = c.override_card(p, "UseDefaultImageSettings", "Override image settings");
    let format = c.doc.str("ImageSettings.ImageFormat").to_string();
    p.card_enabled(live, "Image quality", |p| {
        c.combo(p, "Image format:", "ImageSettings.ImageFormat", &[("PNG", "PNG"), ("JPEG", "JPEG"), ("WebP", "WebP"), ("GIF", "GIF"), ("BMP", "BMP")], None);
        match format.as_str() {
            "PNG" => {
                c.combo(p, "PNG bit depth:", "ImageSettings.ImagePNGBitDepth", &[("Default", "Default"), ("Automatic", "Automatically detect"), ("Bit32", "32 bit"), ("Bit24", "24 bit")], None);
                let levels: Vec<String> = (0..=9).map(|i| i.to_string()).collect();
                let opts: Vec<(&str, &str)> = levels.iter().map(|x| (x.as_str(), x.as_str())).collect();
                let mut i = c.doc.num("ImageSettings.ImagePNGCompressionLevel").clamp(0.0, 9.0) as usize;
                let texts: Vec<&str> = opts.iter().map(|o| o.1).collect();
                if p.row("PNG compression level:", Some("0 = no compression, 1 = fastest, 9 = smallest files. All levels are lossless."), |p| p.combo("png-level", &mut i, &texts, &[true; 10])) == Some(true) {
                    c.doc.set("ImageSettings.ImagePNGCompressionLevel", i as i64);
                }
                c.combo(p, "PNG filter:", "ImageSettings.ImagePNGFilter", &[("AllFilters", "Automatic (all filters)"), ("NoFilters", "No filtering"), ("Sub", "Sub (left pixel)"), ("Up", "Up (pixel above)"), ("Avg", "Average (left and above)"), ("Paeth", "Paeth (prediction)")], None);
            }
            "JPEG" => {
                c.number(p, "JPEG quality:", "ImageSettings.ImageJPEGQuality", 0.0, 100.0, 1.0, 0, None);
                c.combo(p, "JPEG chroma subsampling:", "ImageSettings.ImageJPEGSubsampling", &[("Downsample420", "4:2:0 (smaller files)"), ("Downsample422", "4:2:2 (balanced)"), ("Downsample444", "4:4:4 (full color resolution)")], Some("4:4:4 preserves more color detail around text and sharp edges, but usually produces larger files."));
            }
            "GIF" => c.combo(p, "GIF quality:", "ImageSettings.ImageGIFQuality", &[("Default", "Default .NET encoding (Fast encoding but average quality)"), ("Bit8", "Octree quantizer 256 colors (Slow encoding but better quality)"), ("Bit4", "Octree quantizer 16 colors"), ("Grayscale", "Palette quantizer grayscale 256 colors"), ("Adaptive", "Adaptive quantizer 256 colors")], None),
            "BMP" => c.combo(p, "BMP bit depth:", "ImageSettings.ImageBMPBitDepth", &[("Automatic", "Automatically detect"), ("Bit32", "32 bit"), ("Bit24", "24 bit")], None),
            "WebP" => {
                c.check(p, "Lossless", "ImageSettings.ImageWebPLossless");
                if c.b("ImageSettings.ImageWebPLossless") {
                    c.number(p, "WebP compression effort:", "ImageSettings.ImageWebPCompressionEffort", 0.0, 100.0, 1.0, 0, Some("Lower values encode faster. Higher values produce smaller files. All values preserve image quality."));
                } else {
                    c.number(p, "WebP quality:", "ImageSettings.ImageWebPQuality", 0.0, 100.0, 1.0, 0, None);
                }
            }
            _ => {}
        }
        c.combo(p, "If file exists:", "ImageSettings.FileExistAction", &[("Ask", "Ask what to do"), ("Overwrite", "Overwrite file"), ("UniqueName", "Append number to the filename"), ("Cancel", "Do not save")], None);
    });
    if format != "JPEG" {
        p.card_enabled(live, "Automatic JPEG", |p| {
            c.check(p, "Use JPEG if image size is bigger than the specified size", "ImageSettings.ImageAutoUseJPEG");
            let on = c.b("ImageSettings.ImageAutoUseJPEG");
            p.enabled(on, |p| {
                c.number(p, "Size limit (kB):", "ImageSettings.ImageAutoUseJPEGSize", 0.0, 2147483647.0, 1.0, 0, None);
                c.check(p, "Adjust JPEG quality automatically to keep image size near the specified size", "ImageSettings.ImageAutoJPEGQuality");
            });
        });
    }
}

fn effects_page(p: &mut PageUi, c: &mut Ctx<TaskDoc>, open: &mut bool) {
    let live = c.own("UseDefaultImageSettings");
    p.card_enabled(live, "Image effects", |p| {
        c.check(p, "Show image effects window after capture", "ImageSettings.ShowImageEffectsWindowAfterCapture");
        c.check(p, "Only apply effects to region capture", "ImageSettings.ImageEffectOnlyRegionCapture");
        c.check(p, "Use random image effect", "ImageSettings.UseRandomImageEffect");
        if p.button("Image effects configuration...") {
            *open = true;
        }
        p.hint("You can enable or disable image effects from After capture tasks \u{2192} Add image effects.");
    });
}

fn thumbnail_page(p: &mut PageUi, c: &mut Ctx<TaskDoc>) {
    let live = c.own("UseDefaultImageSettings");
    p.card_enabled(live, "Thumbnail", |p| {
        c.number(p, "Width:", "ImageSettings.ThumbnailWidth", 0.0, 10000.0, 1.0, 0, None);
        c.number(p, "Height:", "ImageSettings.ThumbnailHeight", 0.0, 10000.0, 1.0, 0, None);
        c.text(p, "Thumbnail name:", "ImageSettings.ThumbnailName");
        let preview = format!("ImageName{}.jpg", c.doc.str("ImageSettings.ThumbnailName"));
        p.row("Preview:", None, |p| p.label(&preview));
        c.check(p, "Create thumbnail only if image is bigger than thumbnail size", "ImageSettings.ThumbnailCheckSize");
    });
}

fn capture_page(p: &mut PageUi, c: &mut Ctx<TaskDoc>, select_region: &mut bool) {
    let live = c.override_card(p, "UseDefaultCaptureSettings", "Override capture settings");
    p.card_enabled(live, "Screenshots", |p| {
        c.check(p, "Show cursor in screenshots", "CaptureSettings.ShowCursor");
        c.number(p, "Screenshot delay (seconds):", "CaptureSettings.ScreenshotDelay", 0.0, 60.0, 0.1, 1, None);
        c.check(p, "Capture window with transparency", "CaptureSettings.CaptureTransparent");
        let transparent = c.b("CaptureSettings.CaptureTransparent");
        p.enabled(transparent, |p| {
            c.check(p, "Capture window with shadow", "CaptureSettings.CaptureShadow");
            c.number(p, "Shadow offset:", "CaptureSettings.CaptureShadowOffset", 0.0, 1000.0, 1.0, 0, None);
        });
        c.check(p, "Capture client area for window captures", "CaptureSettings.CaptureClientArea");
        c.check(p, "Hide taskbar when it intersects a captured window", "CaptureSettings.CaptureAutoHideTaskbar");
        c.check(p, "Automatically hide desktop icons", "CaptureSettings.CaptureAutoHideDesktopIcons");
        c.check(p, "HDR screenshot color corrector", "CaptureSettings.HDRScreenshotColorCorrection");
    });
    p.card_enabled(live, "Preconfigured region", |p| {
        let path = "CaptureSettings.CaptureCustomRegion";
        let r = ts::parse_rect(c.doc.str(path));
        let mut v = [r.x as f64, r.y as f64, r.w as f64, r.h as f64];
        let mut changed = false;
        for (pair, labels) in [(0usize, ["X:", "Y:"]), (2, ["Width:", "Height:"])] {
            p.line(|p| {
                for k in 0..2 {
                    p.label(labels[k]);
                    let min = if pair == 0 { -100000.0 } else { 0.0 };
                    changed |= p.number(&mut v[pair + k], min, 100000.0, 1.0, 0);
                }
            });
        }
        if changed {
            c.doc.set(path, ts::rect_text(lx_core::Rect::new(v[0] as i32, v[1] as i32, v[2] as i32, v[3] as i32)));
        }
        if p.button("Select region...") {
            *select_region = true;
        }
    });
    p.card_enabled(live, "Preconfigured window", |p| {
        c.text(p, "Window title:", "CaptureSettings.CaptureCustomWindow");
    });
}

fn region_page(p: &mut PageUi, c: &mut Ctx<TaskDoc>) {
    let live = c.own("UseDefaultCaptureSettings");
    let r = "CaptureSettings.RegionCaptureOptions.";
    let path = |k: &str| format!("{r}{k}");
    p.card_enabled(live, "Selection", |p| {
        let multi = c.b(&path("MultiRegionMode"));
        p.enabled(!multi, |p| c.check(p, "Quick capture", &path("QuickCapture")));
        c.check(p, "Multi region mode", &path("MultiRegionMode"));
        c.check(p, "Detect window regions", &path("DetectWindows"));
        let detect = c.b(&path("DetectWindows"));
        p.enabled(detect, |p| c.check(p, "Also detect controls inside windows", &path("DetectControls")));
        c.check(p, "Restrict capture and cursor to the active monitor", &path("ActiveMonitorMode"));
        c.number(p, "Background dim strength (%):", &path("BackgroundDimStrength"), 0.0, 100.0, 1.0, 0, None);
        c.check(p, "Dim hovered windows and controls", &path("DimAllExceptSelection"));
        c.check(p, "Compact region capture toolbar", &path("CompactToolbar"));
        c.check(p, "Use custom toolbar button size", &path("UseCustomToolbarButtonSize"));
        let custom = c.b(&path("UseCustomToolbarButtonSize"));
        p.enabled(custom, |p| c.number(p, "Toolbar button size (pixels):", &path("ToolbarButtonSize"), 16.0, 96.0, 1.0, 0, None));
        if p.button("Customize toolbar...") {
            CUSTOMIZE.store(2, std::sync::atomic::Ordering::Relaxed);
        }
    });
    p.card_enabled(live, "Mouse actions", |p| {
        let actions = [
            ("None", "Do nothing"),
            ("CancelCapture", "Cancel capture"),
            ("RemoveShapeCancelCapture", "Remove shape or cancel capture"),
            ("RemoveShape", "Remove shape"),
            ("SwapToolType", "Swap tool type"),
            ("CaptureFullscreen", "Capture fullscreen"),
            ("CaptureActiveMonitor", "Capture active monitor"),
            ("CaptureLastRegion", "Capture last region"),
            ("CaptureSelectedRegion", "Capture selected region"),
        ];
        c.combo(p, "Right click:", &path("RegionCaptureActionRightClick"), &actions, None);
        c.combo(p, "Middle click:", &path("RegionCaptureActionMiddleClick"), &actions, None);
        c.combo(p, "Mouse 4 click:", &path("RegionCaptureActionX1Click"), &actions, None);
        c.combo(p, "Mouse 5 click:", &path("RegionCaptureActionX2Click"), &actions, None);
        c.combo(p, "Mouse wheel:", &path("MagnifierScrollAction"), &[("Resize", "Resize magnifier"), ("Zoom", "Zoom magnifier")], Some("What scrolling does to the magnifier. Hold Ctrl while scrolling to do the other one."));
    });
    p.card_enabled(live, "Information and magnifier", |p| {
        c.check(p, "Show position and size info", &path("ShowInfo"));
        c.check(p, "Use custom info text", &path("UseCustomInfoText"));
        let custom = c.b(&path("UseCustomInfoText"));
        p.enabled(custom, |p| c.text(p, "", &path("CustomInfoText")));
        c.check(p, "Show magnifier near cursor", &path("ShowMagnifier"));
        let mag = c.b(&path("ShowMagnifier"));
        p.enabled(mag, |p| {
            c.check(p, "Use square magnifier", &path("UseSquareMagnifier"));
            c.number(p, "Magnifier size:", &path("MagnifierSize"), 50.0, 500.0, 1.0, 0, None);
            c.number(p, "Magnifier pixel count:", &path("MagnifierPixelCount"), 3.0, 35.0, 1.0, 0, None);
        });
        c.check(p, "Show center crosshair", &path("ShowCenterCrosshair"));
        c.check(p, "Show screen-wide crosshair", &path("ShowScreenCrosshair"));
    });
}

/// Returns true when "Mouse highlighter options..." was clicked.
fn recorder_page(p: &mut PageUi, c: &mut Ctx<TaskDoc>) -> bool {
    let live = c.own("UseDefaultCaptureSettings");
    let k = |x: &str| format!("CaptureSettings.{x}");
    let native = c.b(&k("ScreenRecordUseNative"));
    let mut highlighter = false;
    p.card_enabled(live, "Built-in screen recorder", |p| {
        c.check(p, "Use built-in screen recorder", &k("ScreenRecordUseNative"));
        p.enabled(native, |p| {
            c.check(p, "Record system audio", &k("ScreenRecordSystemAudio"));
            // AudioCaptureDevices, read when the page is drawn the first time.
            let (outs, mics) = crate::recsetup::audio_devices();
            let list = |first: &'static str, all: &'static [(String, String)]| -> Vec<(&'static str, &'static str)> { std::iter::once(("", first)).chain(all.iter().map(|(id, n)| (id.as_str(), n.as_str()))).collect() };
            let sa = c.b(&k("ScreenRecordSystemAudio"));
            p.enabled(sa, |p| c.combo(p, "System audio device:", &k("ScreenRecordSystemAudioDeviceId"), &list("Default output device", outs), None));
            c.check(p, "Record microphone", &k("ScreenRecordMicrophone"));
            let mic = c.b(&k("ScreenRecordMicrophone"));
            p.enabled(mic, |p| c.combo(p, "Microphone:", &k("ScreenRecordMicrophoneDeviceId"), &list("Default microphone", mics), None));
            c.check(p, "Require hardware video encoding", &k("ScreenRecordRequireHardwareEncoder"));
            c.number(p, "Video bitrate (kbps):", &k("ScreenRecordVideoBitrate"), 100.0, 200000.0, 100.0, 0, None);
            c.check(p, "HDR tone mapping", &k("ScreenRecordHDRToneMapping"));
        });
    });
    p.card_enabled(live, "Camera overlay", |p| {
        p.enabled(native, |p| {
            c.check(p, "Show camera overlay", &k("ScreenRecordCamera"));
            let cam = c.b(&k("ScreenRecordCamera"));
            p.enabled(cam, |p| {
                // CameraCaptureDevices.GetCameras, read once.
                static CAMERAS: std::sync::OnceLock<Vec<(String, String)>> = std::sync::OnceLock::new();
                let cams = CAMERAS.get_or_init(lx_platform::os::camera::cameras);
                let list: Vec<(&str, &str)> = std::iter::once(("", "First available camera")).chain(cams.iter().map(|(id, n)| (id.as_str(), n.as_str()))).collect();
                c.combo(p, "Camera:", &k("ScreenRecordCameraDeviceId"), &list, None);
                c.combo(p, "Capture resolution:", &k("ScreenRecordCameraResolution"), &[("Size640x480", "640 \u{d7} 480"), ("Size1280x720", "1280 \u{d7} 720"), ("Size1920x1080", "1920 \u{d7} 1080")], None);
                c.number(p, "Camera FPS:", &k("ScreenRecordCameraFPS"), 1.0, 60.0, 1.0, 0, None);
                c.combo(p, "Shape:", &k("ScreenRecordCameraShape"), &[("Rectangle", "Rectangle"), ("Circle", "Circle")], None);
                c.combo(p, "Placement:", &k("ScreenRecordCameraPosition"), &[("TopLeft", "Top left"), ("TopRight", "Top right"), ("BottomLeft", "Bottom left"), ("BottomRight", "Bottom right")], None);
                c.number(p, "Width (% of recording):", &k("ScreenRecordCameraWidthPercent"), 5.0, 50.0, 1.0, 0, None);
                c.number(p, "Margin (pixels):", &k("ScreenRecordCameraMargin"), 0.0, 1000.0, 1.0, 0, None);
            });
        });
    });
    p.card_enabled(live, "Recording", |p| {
        c.check(p, "Show recorder bar before recording", &k("ScreenRecordShowBar"));
        c.number(p, "Screen recording FPS:", &k("ScreenRecordFPS"), 1.0, 120.0, 1.0, 0, None);
        c.number(p, "GIF FPS:", &k("GIFFPS"), 1.0, 30.0, 1.0, 0, None);
        c.check(p, "Show cursor in recording", &k("ScreenRecordShowCursor"));
        c.check(p, "Automatically start mouse highlighter", &k("ScreenRecordMouseHighlighter"));
        if p.button("Mouse highlighter options...") {
            highlighter = true;
        }
        c.check(p, "Show recording timer", &k("ScreenRecordShowTimer"));
        c.check(p, "Show recording toolbar button labels", &k("ScreenRecordShowButtonLabels"));
        c.check(p, "Use start delay", &k("ScreenRecordStartDelayEnabled"));
        let sd = c.b(&k("ScreenRecordStartDelayEnabled"));
        p.enabled(sd, |p| c.number(p, "Start delay (seconds):", &k("ScreenRecordStartDelay"), 0.0, 3600.0, 0.1, 1, None));
        c.check(p, "Use fixed duration", &k("ScreenRecordFixedDuration"));
        let fd = c.b(&k("ScreenRecordFixedDuration"));
        p.enabled(fd, |p| c.number(p, "Duration (seconds):", &k("ScreenRecordDuration"), 0.0, 86400.0, 0.1, 1, None));
    });
    p.card_enabled(live, "Encoding and capture", |p| {
        p.enabled(!native, |p| c.check(p, "Record losslessly first, then apply encoding options", &k("ScreenRecordTwoPassEncoding")));
        c.check(p, "Ask for confirmation when aborting", &k("ScreenRecordAskConfirmationOnAbort"));
        if p.button("Screen recording options...") {
            crate::ffmpegopts::OPEN_REQUESTED.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    });
    highlighter
}

fn ocr_page(p: &mut PageUi, c: &mut Ctx<TaskDoc>) {
    let live = c.own("UseDefaultCaptureSettings");
    p.card_enabled(live, "Optical character recognition", |p| {
        c.check(p, "Process OCR silently", "CaptureSettings.OCROptions.Silent");
        let silent = c.b("CaptureSettings.OCROptions.Silent");
        p.enabled(!silent, |p| c.check(p, "Automatically copy results to clipboard", "CaptureSettings.OCROptions.AutoCopy"));
        c.check(p, "Close OCR window after opening service link", "CaptureSettings.OCROptions.CloseWindowAfterOpeningServiceLink");
    });
}

fn naming_page(p: &mut PageUi, c: &mut Ctx<TaskDoc>) {
    let live = c.own("UseDefaultUploadSettings");
    p.card_enabled(live, "Name patterns", |p| {
        c.text(p, "Capture or clipboard upload:", "UploadSettings.NameFormatPattern");
        let preview = crate::pipeline::name_preview(c.doc.str("UploadSettings.NameFormatPattern"), crate::clock::Local::now(), "", "", "png");
        p.row("Preview:", None, |p| p.label(&preview));
        c.text(p, "Window capture:", "UploadSettings.NameFormatPatternActiveWindow");
        let preview = crate::pipeline::name_preview(c.doc.str("UploadSettings.NameFormatPatternActiveWindow"), crate::clock::Local::now(), "LawyerX - Task settings", "LawyerX", "png");
        p.row("Preview:", None, |p| p.label(&preview));
        c.check(p, "Use name pattern for file uploads", "UploadSettings.FileUploadUseNamePattern");
        c.check(p, "Replace URL-problematic characters with underscores", "UploadSettings.FileUploadReplaceProblematicCharacters");
        // ApplicationConfig.NameParserAutoIncrementNumber, shared by every task.
        let mut n = crate::pipeline::AUTO_INCREMENT.load(std::sync::atomic::Ordering::SeqCst) as f64;
        if p.row("Auto increment number:", None, |p| p.number(&mut n, 0.0, 2147483647.0, 1.0, 0)) == Some(true) {
            crate::pipeline::AUTO_INCREMENT.store(n as i32, std::sync::atomic::Ordering::SeqCst);
        }
    });
    p.card_enabled(live, "Time zone", |p| {
        c.check(p, "Use custom time zone", "UploadSettings.UseCustomTimeZone");
        // TimeZoneInfo.GetSystemTimeZones, read once.
        static ZONES: std::sync::OnceLock<Vec<lx_platform::os::timezone::Zone>> = std::sync::OnceLock::new();
        let zones = ZONES.get_or_init(lx_platform::os::timezone::zones);
        let id = c.doc.get("UploadSettings.CustomTimeZone").and_then(|z| z.get("Id")).and_then(Value::as_str).unwrap_or("UTC").to_string();
        let names: Vec<&str> = zones.iter().map(|z| z.display.as_str()).collect();
        let mut i = zones.iter().position(|z| z.id == id).unwrap_or(0);
        let on = c.b("UploadSettings.UseCustomTimeZone");
        let picked = p.enabled(on, |p| p.row("Time zone:", None, |p| p.combo("time-zone", &mut i, &names, &vec![true; names.len()])));
        if picked == Some(true) {
            if let Some(z) = zones.get(i) {
                let off = z.base_offset;
                let base = format!("{}{:02}:{:02}:00", if off < 0 { "-" } else { "" }, off.abs() / 60, off.abs() % 60);
                c.doc.set(
                    "UploadSettings.CustomTimeZone",
                    serde_json::json!({ "Id": z.id, "DisplayName": z.display, "StandardName": z.standard, "DaylightName": z.daylight, "BaseUtcOffset": base, "AdjustmentRules": null, "SupportsDaylightSavingTime": z.standard != z.daylight }),
                );
            }
        }
    });
    p.card_enabled(live, "URL replacement", |p| {
        c.check(p, "Replace result URL using a regular expression", "UploadSettings.URLRegexReplace");
        let on = c.b("UploadSettings.URLRegexReplace");
        p.enabled(on, |p| {
            c.text(p, "Pattern:", "UploadSettings.URLRegexReplacePattern");
            c.text(p, "Replacement:", "UploadSettings.URLRegexReplaceReplacement");
        });
    });
}

fn clipboard_page(p: &mut PageUi, c: &mut Ctx<TaskDoc>) {
    let live = c.own("UseDefaultUploadSettings");
    p.card_enabled(live, "Clipboard content", |p| {
        c.check(p, "If clipboard contains a file URL, download and upload it", "UploadSettings.ClipboardUploadURLContents");
        c.check(p, "If clipboard contains a URL, use URL shortener", "UploadSettings.ClipboardUploadShortenURL");
        c.check(p, "If clipboard contains a URL, share it using URL sharing service", "UploadSettings.ClipboardUploadShareURL");
        c.check(p, "If clipboard contains a folder path, index and upload it", "UploadSettings.ClipboardUploadAutoIndexFolder");
    });
}

#[derive(Default)]
pub struct FilterUi {
    pub selected: Option<usize>,
    pub uploader: usize,
    pub extensions: String,
}

/// UploaderFilter.ServiceIdentifier of the custom file uploader; the others are custom
/// uploaders by name (LawyerX has no built-in services).
pub const CUSTOM_FILE_UPLOADER: &str = "CustomFileUploader";

/// TaskSettingsPageBuilder.BuildUploaderFiltersPage: the filters, and Add / Update / Remove of
/// the uploader and extensions above them.
fn filters_page(p: &mut PageUi, c: &mut Ctx<TaskDoc>, st: &mut FilterUi, destinations: &[String]) {
    let live = c.own("UseDefaultUploadSettings");
    let mut list: Vec<Value> = c.doc.get("UploadSettings.UploaderFilters").and_then(Value::as_array).cloned().unwrap_or_default();
    let uploader_of = |f: &Value| f.get("Uploader").and_then(Value::as_str).unwrap_or("").to_string();
    let exts_of = |f: &Value| f.get("Extensions").and_then(Value::as_array).map(|e| e.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")).unwrap_or_default();
    let mut choices: Vec<(String, String)> = vec![(CUSTOM_FILE_UPLOADER.to_string(), "Custom file uploader".to_string())];
    choices.extend(destinations.iter().map(|d| (d.clone(), d.clone())));
    let label = |id: &str| choices.iter().find(|c| c.0 == id).map(|c| c.1.clone()).unwrap_or_else(|| id.to_string());
    let rows: Vec<String> = list.iter().map(|f| format!("{} \u{2014} {}", label(&uploader_of(f)), exts_of(f))).collect();
    let mut changed = false;
    p.card_enabled(live, "Filters", |p| {
        let words: Vec<&str> = rows.iter().map(String::as_str).collect();
        p.custom(&words, |ui, sx, enabled| {
            let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 180.0), egui::Sense::hover());
            ui.painter().rect_filled(r, 0.0, sx.bg_main);
            ui.painter().rect_stroke(r, 0.0, egui::Stroke::new(1.0, sx.border), egui::StrokeKind::Inside);
            let font = crate::settingsui::label_font();
            for (i, t) in rows.iter().enumerate() {
                let row = egui::Rect::from_min_size(egui::pos2(r.min.x + 2.0, r.min.y + 2.0 + i as f32 * 28.0), egui::vec2(r.width() - 4.0, 26.0));
                if row.max.y > r.max.y {
                    break;
                }
                let resp = ui.interact(row, egui::Id::NULL.with(("uploader-filter", i)), if enabled { egui::Sense::click() } else { egui::Sense::hover() });
                if resp.clicked() {
                    st.selected = Some(i);
                    // LoadSelection: the filter's uploader and extensions go into the boxes.
                    let id = uploader_of(&list[i]);
                    st.uploader = choices.iter().position(|c| c.0 == id).unwrap_or(0);
                    st.extensions = exts_of(&list[i]);
                }
                if st.selected == Some(i) {
                    ui.painter().rect_filled(row, egui::CornerRadius::same(4), sx.control_hover);
                }
                ui.painter().text(egui::pos2(row.min.x + 6.0, row.center().y), egui::Align2::LEFT_CENTER, t, font.clone(), sx.text);
            }
        });
        let names: Vec<&str> = choices.iter().map(|c| c.1.as_str()).collect();
        st.uploader = st.uploader.min(names.len() - 1);
        p.row("Uploader:", None, |p| p.combo("filter-uploader", &mut st.uploader, &names, &vec![true; names.len()]));
        p.row("Extensions:", None, |p| p.text(&mut st.extensions));
        p.hint("Separate extensions with commas, for example: png, jpg, jpeg");
        // UploaderFilter.SetExtensions: split on commas, trimmed, empties dropped.
        let filter = |st: &FilterUi| {
            let exts: Vec<Value> = st.extensions.split(',').map(str::trim).filter(|x| !x.is_empty()).map(|x| Value::from(x.to_string())).collect();
            serde_json::json!({ "Uploader": choices[st.uploader.min(choices.len() - 1)].0, "Extensions": exts })
        };
        let (mut add, mut update, mut remove) = (false, false, false);
        let selected = st.selected.is_some();
        p.line(|p| {
            add = p.button("Add");
            update = p.enabled(selected, |p| p.button("Update"));
            remove = p.enabled(selected, |p| p.button("Remove"));
        });
        if add {
            list.push(filter(st));
            st.selected = Some(list.len() - 1);
            changed = true;
        } else if update {
            if let Some(i) = st.selected.filter(|i| *i < list.len()) {
                list[i] = filter(st);
                changed = true;
            }
        } else if remove {
            if let Some(i) = st.selected.filter(|i| *i < list.len()) {
                list.remove(i);
                st.selected = None;
                changed = true;
            }
        }
    });
    if changed {
        c.doc.set("UploadSettings.UploaderFilters", Value::Array(list));
    }
}

/// UploaderFilter.IsValidFilter over a task's filters: the uploader of the first filter whose
/// extensions take this file name (CustomFileUploader or a custom uploader's name).
pub fn filter_uploader(doc: &TaskDoc, file_name: &str) -> Option<String> {
    let ext = std::path::Path::new(file_name).extension()?.to_string_lossy().to_string();
    doc.get("UploadSettings.UploaderFilters")?.as_array()?.iter().find_map(|f| {
        let hit = f.get("Extensions")?.as_array()?.iter().filter_map(Value::as_str).any(|x| x.trim_start_matches('.').eq_ignore_ascii_case(&ext));
        if hit { f.get("Uploader").and_then(Value::as_str).map(str::to_string) } else { None }
    })
}

fn tools_page(p: &mut PageUi, c: &mut Ctx<TaskDoc>) {
    let live = c.override_card(p, "UseDefaultToolsSettings", "Override tools settings");
    let k = |x: &str| format!("ToolsSettings.ScreenColorPickerOptions.{x}");
    p.card_enabled(live, "Screen color picker", |p| {
        c.text(p, "Format:", &k("Format"));
        c.text(p, "Format (Ctrl + click):", &k("FormatCtrl"));
        c.text(p, "Info text:", &k("InfoText"));
        c.check(p, "Show magnifier", &k("ShowMagnifier"));
    });
}

fn image_editor_page(p: &mut PageUi, c: &mut Ctx<TaskDoc>) {
    let live = c.own("UseDefaultToolsSettings");
    let k = |x: &str| format!("ToolsSettings.ImageEditorOptions.{x}");
    p.card_enabled(live, "General", |p| {
        for (label, key) in [
            ("Remember window state", "RememberWindowState"),
            ("Size window to fit image", "AutoSizeWindow"),
            ("Show exit confirmation", "ShowExitConfirmation"),
            ("Zoom to fit on open", "ZoomToFitOnOpen"),
            ("Quick crop", "QuickCrop"),
            ("Right-click deletes the shape under the cursor", "RightClickDeletesShape"),
            ("Auto close editor on task", "AutoCloseEditorOnTask"),
            ("Auto copy image to clipboard", "AutoCopyImageToClipboard"),
            ("Show insert image dialog", "ShowInsertImageDialog"),
            ("Auto-expand canvas when text or shapes go beyond the edge", "AutoExpandCanvas"),
        ] {
            c.check(p, label, &k(key));
        }
        c.color(p, "Fill color for added canvas area:", &k("CanvasFillColorHex"));
        c.check(p, "Show notifications", &k("ShowNotifications"));
        c.check(p, "Compact image editor toolbar", &k("CompactToolbar"));
        if p.button("Customize toolbar...") {
            CUSTOMIZE.store(1, std::sync::atomic::Ordering::Relaxed);
        }
    });
}

pub(crate) fn highlighter_page(p: &mut PageUi, c: &mut Ctx<TaskDoc>) {
    let live = c.own("UseDefaultToolsSettings");
    let k = |x: &str| format!("ToolsSettings.MouseHighlighterOptions.{x}");
    let ripple = c.doc.str(&k("Mode")) != "Circle";
    p.card_enabled(live, "Mouse highlighter", |p| {
        c.combo(p, "Highlight mode:", &k("Mode"), &[("Circle", "Circle highlight"), ("Ripple", "Ripple")], None);
        for (label, flag, color, cross) in [
            ("Primary button color:", "HighlightPrimaryClicks", "PrimaryColor", ("Show crosshairs on primary button release", "ShowPrimaryReleaseCrosshairs")),
            ("Secondary button color:", "HighlightSecondaryClicks", "SecondaryColor", ("Show crosshairs on secondary button release", "ShowSecondaryReleaseCrosshairs")),
            ("Middle button color:", "HighlightMiddleClicks", "MiddleColor", ("Show crosshairs on middle button release", "ShowMiddleReleaseCrosshairs")),
        ] {
            // EnabledColorRow: the check box turns the button's colour on.
            c.check(p, label, &k(flag));
            let on = c.b(&k(flag));
            p.enabled(on, |p| c.color(p, "Color:", &k(color)));
            if ripple {
                let on = c.b(&k(flag));
                p.enabled(on, |p| c.check(p, cross.0, &k(cross.1)));
            }
        }
        if ripple {
            c.number(p, "Ripple size (px):", &k("RippleSize"), 10.0, 300.0, 1.0, 0, None);
            c.number(p, "Ripple intensity:", &k("RippleIntensity"), 0.15, 1.35, 0.05, 2, None);
            c.number(p, "Ripple duration (ms):", &k("RippleDuration"), 60.0, 2000.0, 10.0, 0, None);
            c.check(p, "Follow cursor while a button is held", &k("FollowCursorWhileHeld"));
        } else {
            c.color(p, "Always highlight color:", &k("AlwaysColor"));
            p.hint("Use a transparent color to disable the persistent highlight.");
            c.number(p, "Radius (px):", &k("Radius"), 5.0, 500.0, 1.0, 0, None);
            c.number(p, "Fade delay (ms):", &k("FadeDelay"), 0.0, 10000.0, 10.0, 0, None);
            c.number(p, "Fade duration (ms):", &k("FadeDuration"), 0.0, 10000.0, 10.0, 0, None);
        }
        c.check(p, "Automatically activate when LawyerX starts", &k("AutoActivate"));
    });
}

fn actions_page(p: &mut PageUi, c: &mut Ctx<TaskDoc>, st: &mut crate::actionedit::ActionsUi) {
    let live = c.override_card(p, "UseDefaultActions", "Override actions");
    p.card_enabled(live, "Actions", |p| {
        crate::actionedit::page(p, c.doc, live, st);
        p.hint("You can enable or disable actions from After capture tasks \u{2192} Perform actions.");
    });
}

fn watch_page(p: &mut PageUi, c: &mut Ctx<TaskDoc>, st: &mut crate::watchedit::WatchUi) {
    p.card("Watch folders", |p| {
        c.check(p, "Watch folders and upload newly created files", "WatchFolderEnabled");
        crate::watchedit::page(p, c.doc, st);
    });
}

fn advanced_page(p: &mut PageUi, c: &mut Ctx<TaskDoc>) {
    let live = c.override_card(p, "UseDefaultAdvancedSettings", "Override advanced settings");
    let k = |x: &str| format!("AdvancedSettings.{x}");
    p.card_enabled(live, "General", |p| {
        c.check(p, "Process images during file upload", &k("ProcessImagesDuringFileUpload"));
        c.check(p, "Process images during clipboard upload", &k("ProcessImagesDuringClipboardUpload"));
        c.check(p, "Process images during extension upload", &k("ProcessImagesDuringExtensionUpload"));
        c.check(p, "Use after capture tasks during file upload", &k("UseAfterCaptureTasksDuringFileUpload"));
        c.check(p, "Save text tasks as files", &k("TextTaskSaveAsFile"));
        c.check(p, "Automatically clear clipboard", &k("AutoClearClipboard"));
    });
    p.card_enabled(live, "Capture", |p| {
        c.check(p, "Disable region capture annotations", &k("RegionCaptureDisableAnnotation"));
    });
    p.card_enabled(live, "Upload", |p| {
        c.list_text(p, "Image extensions:", &k("ImageExtensions"));
        c.list_text(p, "Text extensions:", &k("TextExtensions"));
        c.check(p, "Copy URL before upload", &k("EarlyCopyURL"));
    });
    p.card_enabled(live, "Upload text", |p| {
        c.text(p, "Text file extension:", &k("TextFileExtension"));
        c.text(p, "Text format:", &k("TextFormat"));
        c.text(p, "Custom text:", &k("TextCustom"));
        c.check(p, "HTML encode custom text input", &k("TextCustomEncodeInput"));
    });
    p.card_enabled(live, "After upload", |p| {
        c.check(p, "Force HTTPS for result URLs", &k("ResultForceHTTPS"));
        c.text(p, "Clipboard content format:", &k("ClipboardContentFormat"));
        c.text(p, "Notification content format:", &k("BalloonTipContentFormat"));
        c.text(p, "Open URL format:", &k("OpenURLFormat"));
        c.number(p, "Automatic URL shortening length:", &k("AutoShortenURLLength"), -2147483648.0, 2147483647.0, 1.0, 0, None);
        c.check(p, "Automatically close after-upload window", &k("AutoCloseAfterUploadForm"));
    });
    p.card_enabled(live, "Name pattern", |p| {
        c.number(p, "Maximum name pattern length:", &k("NamePatternMaxLength"), -2147483648.0, 2147483647.0, 1.0, 0, None);
        c.number(p, "Maximum name pattern title length:", &k("NamePatternMaxTitleLength"), -2147483648.0, 2147483647.0, 1.0, 0, None);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every field a page binds exists in ShareX's default task settings (a typo would
    /// silently read a default). Runs every page, for a hotkey and for the defaults.
    #[test]
    fn every_bound_field_is_a_sharex_field() {
        let defaults = crate::tasksettings::sharex_defaults();
        let sx = Sx::of(true);
        let mut total = 0;
        for row in [true, false] {
            for item in nav(row).iter().flat_map(|i| std::iter::once(i).chain(i.children.iter())) {
                let mut doc = TaskDoc::sharex();
                let mut c = Ctx::new(&mut doc, row);
                let mut p = PageUi::collect(&sx);
                let mut w = Workflow::default();
                let mut f = false;
                match item.id {
                    "task" => task_page(&mut p, &mut c, &mut w, &["x".into()], &mut f),
                    "general" => {
                        c.override_card(&mut p, "UseDefaultGeneralSettings", "Override general settings");
                    }
                    "general-notifications" => notifications_page(&mut p, &mut c, &mut None, &mut false),
                    "image" => image_page(&mut p, &mut c),
                    "image-effects" => effects_page(&mut p, &mut c, &mut false),
                    "image-thumbnail" => thumbnail_page(&mut p, &mut c),
                    "capture" => capture_page(&mut p, &mut c, &mut false),
                    "capture-region" => region_page(&mut p, &mut c),
                    "capture-screen-recorder" => {
                        recorder_page(&mut p, &mut c);
                    }
                    "capture-ocr" => ocr_page(&mut p, &mut c),
                    "upload" => {
                        c.override_card(&mut p, "UseDefaultUploadSettings", "Override upload settings");
                    }
                    "upload-file-naming" => naming_page(&mut p, &mut c),
                    "upload-clipboard" => clipboard_page(&mut p, &mut c),
                    "upload-filters" => filters_page(&mut p, &mut c, &mut Default::default(), &[]),
                    "tools" => tools_page(&mut p, &mut c),
                    "tools-image-editor" => image_editor_page(&mut p, &mut c),
                    "tools-mouse-highlighter" => highlighter_page(&mut p, &mut c),
                    "actions" => actions_page(&mut p, &mut c, &mut Default::default()),
                    "watch-folders" => watch_page(&mut p, &mut c, &mut Default::default()),
                    "advanced" => advanced_page(&mut p, &mut c),
                    other => panic!("page {other} is not built"),
                }
                for path in &c.seen {
                    assert!(path.split('.').try_fold(defaults, |v, k| v.get(k)).is_some(), "page {}: {path} is not in sharex-task-defaults.json", item.id);
                    if std::env::var_os("LX_PRINT_GREYED").is_some() && !crate::tasksettings::honoured(path) {
                        eprintln!("GREYED {} {path}", item.id);
                    }
                }
                total += c.seen.len();
            }
        }
        assert!(total > 150, "only {total} bound fields seen");
    }

    #[test]
    fn uploader_filters_pick_by_extension() {
        let mut doc = TaskDoc::sharex();
        doc.set("UploadSettings.UploaderFilters", serde_json::json!([{ "Uploader": "Host A", "Extensions": ["png", ".JPG"] }, { "Uploader": CUSTOM_FILE_UPLOADER, "Extensions": ["zip"] }]));
        assert_eq!(filter_uploader(&doc, "shot.PNG").as_deref(), Some("Host A"));
        assert_eq!(filter_uploader(&doc, "photo.jpg").as_deref(), Some("Host A"));
        assert_eq!(filter_uploader(&doc, "a.zip").as_deref(), Some(CUSTOM_FILE_UPLOADER));
        assert_eq!(filter_uploader(&doc, "a.txt"), None);
        assert_eq!(filter_uploader(&doc, "noext"), None);
    }

    /// The format page shows the other format panels too (each is reached by the combo).
    #[test]
    fn every_image_format_panel_binds_sharex_fields() {
        let sx = Sx::of(true);
        for f in ["PNG", "JPEG", "WebP", "GIF", "BMP"] {
            let mut doc = TaskDoc::sharex();
            doc.set("ImageSettings.ImageFormat", f);
            for lossless in [true, false] {
                doc.set("ImageSettings.ImageWebPLossless", lossless);
                let mut d2 = doc.clone();
                let mut c = Ctx::new(&mut d2, false);
                let mut p = PageUi::collect(&sx);
                image_page(&mut p, &mut c);
                for path in &c.seen {
                    assert!(c.doc.0.pointer(&format!("/{}", path.replace('.', "/"))).is_some(), "{f}: {path}");
                }
            }
        }
    }
}
