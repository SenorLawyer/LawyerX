//! The app's side of the common dialogs (crate::boxes): making their windows, sizing a message
//! box to its text, closing them when answered, and doing what the answers ask.

use super::*;
use crate::boxes::{Answer, Out, Then};

impl App {
    /// Makes windows for the dialogs queued since the last turn.
    pub(super) fn open_boxes(&mut self, el: &ActiveEventLoop) {
        self.pick_screen_color(el);
        if self.overlay.is_none() {
            if let Some(image) = self.boxes.pending_print.take() {
                self.print_after_capture(image);
            }
        }
        for bid in std::mem::take(&mut self.boxes.to_open) {
            let Some(spec) = self.boxes.spec(bid) else { continue };
            // A message box with no LawyerX window active to sit over is topmost (MB.cs:223-233).
            let topmost = spec.topmost || (self.boxes.is_message(bid) && !self.wins.values().any(|w| w.window.has_focus()));
            let Some(id) = self.open_app_window(el, WinKind::Box(bid), &spec.title, spec.size, spec.min) else {
                // No window: answer as if closed, so nothing waits forever.
                self.boxes.closed(bid);
                continue;
            };
            if let Some(w) = self.wins.get(&id) {
                use winit::platform::windows::WindowExtWindows;
                w.window.set_resizable(spec.resizable);
                if let (Some((mw, mh)), Some(m)) = (spec.max, w.monitor.as_ref()) {
                    w.window.set_max_inner_size(Some(PhysicalSize::new((mw * m.scale) as u32, (mh * m.scale) as u32)));
                }
                if topmost {
                    w.window.set_window_level(WindowLevel::AlwaysOnTop);
                }
                w.window.set_skip_taskbar(!spec.taskbar);
                if !spec.resizable {
                    w.window.set_enabled_buttons(winit::window::WindowButtons::CLOSE);
                }
                if spec.fullscreen {
                    // ImageViewerWindow.axaml: WindowState="FullScreen", no decorations, on the
                    // active screen (the one under the pointer).
                    w.window.set_decorations(false);
                    w.window.set_fullscreen(Some(winit::window::Fullscreen::Borderless(w.window.current_monitor())));
                }
            }
            self.show_new(id);
        }
        self.box_outputs();
    }

    /// A common dialog from a menu or hotkey.
    pub(super) fn box_cmd(&mut self, c: crate::boxes::Common) {
        match c {
            // ImageViewerWindow.axaml.cs:66-87: choose an image first; nothing chosen, no window.
            crate::boxes::Common::ImageViewer => {
                if let Some(path) = wins::pick_file(self.owner_hwnd(), "Open image", "Images", "*.png;*.jpg;*.jpeg;*.gif;*.bmp;*.ico;*.webp") {
                    self.boxes.ask(crate::boxes::Ask::ViewImage(path), Then::Nothing);
                }
            }
            // TaskHelpers.cs:976-982: with the default task's options, and the recent colours.
            crate::boxes::Common::ColorPicker => {
                let recent = self.settings.app_doc().strings("RecentColors").iter().filter_map(|s| crate::colorpicker::color_from_setting(s)).collect();
                let selected = self.settings.task_doc().bool("ToolsSettings.ColorPickerOptions.RecentColorsSelected");
                let clip = os::clipboard::get_text();
                let p = crate::colorpicker::ColorPicker::new(recent, selected, clip.as_deref());
                self.boxes.show(crate::boxes::Kind::Color(p), Then::Nothing);
            }
            crate::boxes::Common::ShareStats => self.share_stats(),
            crate::boxes::Common::DiagnosticsRefresh => self.diagnostics_refresh(),
            crate::boxes::Common::DiagnosticsSave => self.diagnostics_save(),
            // ApplicationSettingsViewModel.cs:877-884: the active screen, preview only.
            crate::boxes::Common::PrintSettings => {
                let cursor = wins::cursor_pos();
                let monitor = self.gfx.as_ref().and_then(|g| g.monitors().into_iter().find(|m| m.rect.contains(cursor)).or_else(|| g.monitors().into_iter().next()));
                if let Some(image) = monitor.and_then(|m| os::capture::gdi_capture(m.rect)) {
                    let s = crate::printwin::PrintSettings::of(self.settings.app_doc());
                    self.boxes.show(crate::boxes::Kind::Print(crate::printwin::PrintWin::new(Arc::new(image), s, true)), Then::Nothing);
                }
            }
        }
    }

    /// Stats > Share (StatsWindow.axaml.cs:89-124): the whole page drawn as it looks (also what
    /// is scrolled out of view, without the title's buttons), then run as a capture by the
    /// default after capture tasks (TaskHelpers.cs:962-966).
    fn share_stats(&mut self) {
        let Some(win) = self.dialog_window(Dialog::Stats).and_then(|id| self.wins.get(&id)) else { return };
        let (device, scale) = (win.device, win.window.scale_factor() as f32);
        let width = win.window.inner_size().width as f32 / scale;
        let height = self.dialogs.statswin.page_height();
        let (pw, ph) = ((width * scale).round() as u32, (height * scale).round() as u32);
        let Some(fonts) = self.fonts.as_ref() else { return };
        let painter = &mut self.painters[device];
        let Ok(mut surface) = painter.create_offscreen(pw, ph) else {
            log::warn!("could not draw the stats picture");
            return;
        };
        let ctx = egui::Context::default();
        theme::install(&ctx, fonts, self.dark);
        let mut input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, height))), ..Default::default() };
        input.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = Some(scale);
        let stats = &mut self.dialogs.statswin;
        let dark = self.dark;
        // Twice: the first frame lays out the fonts.
        for _ in 0..2 {
            let mut out = ctx.run_ui(input.clone(), |ui| stats.snapshot(ui, dark));
            let prims = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
            if let Err(e) = painter.paint(&mut surface, [0.0, 0.0, 0.0, 1.0], out.pixels_per_point, &prims, &mut out.textures_delta) {
                log::warn!("could not draw the stats picture: {e}");
                return;
            }
        }
        match painter.read_offscreen(&surface) {
            Ok(bitmap) => {
                let rect = lx_core::Rect::new(0, 0, bitmap.width() as i32, bitmap.height() as i32);
                // With the default task settings, whatever capture was under way (TaskHelpers.cs:962-966).
                self.active_workflow = None;
                self.after_override = None;
                self.forced_tasks = None;
                self.deliver(Capture { bitmap: Arc::new(bitmap), rect, app: "LawyerX".into(), title: "LawyerX - Stats".into() }, Instant::now());
            }
            Err(e) => log::warn!("could not read the stats picture: {e}"),
        }
    }

    /// DisplayDiagnosticsWindow.RefreshReport: what Windows and LawyerX see now.
    fn diagnostics_refresh(&mut self) {
        let win = self.dialog_window(Dialog::DisplayDiagnostics).and_then(|id| self.wins.get(&id));
        let window = win.map(|w| {
            let (b, d) = os::display::window_bounds_and_dpi(hwnd_of(&w.window).0 as isize);
            (b, d, w.window.scale_factor() as f32)
        });
        let t = self.settings.task_doc();
        let yn = |k: &str| if t.bool(k) { "Yes".to_string() } else { "No".to_string() };
        let rc = |k: &str| yn(&format!("CaptureSettings.RegionCaptureOptions.{k}"));
        let toast = t.str("GeneralSettings.ToastWindowMonitor").to_string();
        let device = t.str("GeneralSettings.ToastWindowMonitorDeviceName").to_string();
        let extra = crate::displaydiag::Extra {
            generated: crate::clock::Local::now().format("%Y-%m-%d %H:%M:%S %:z").to_string(),
            monitors: self.gfx.as_ref().map(|g| g.monitors()).unwrap_or_default(),
            capture_bounds: self.gfx.as_ref().map(|g| g.virtual_desktop()).unwrap_or_default(),
            window: window.unwrap_or((None, None, 1.0)),
            capture: vec![
                ("Show cursor", yn("CaptureSettings.ShowCursor")),
                ("Capture transparent", yn("CaptureSettings.CaptureTransparent")),
                ("HDR colour correction", yn("CaptureSettings.HDRScreenshotColorCorrection")),
                ("Restrict to active monitor", rc("ActiveMonitorMode")),
                ("Detect windows", rc("DetectWindows")),
                ("Detect controls", rc("DetectControls")),
                ("Show magnifier", rc("ShowMagnifier")),
                ("Screen recorder", "LawyerX (native)".into()),
                ("Toast monitor", if device.is_empty() { toast } else { format!("{toast} ({device})") }),
            ],
        };
        let report = crate::displaydiag::build(&os::display::collect_info(), &extra);
        self.dialogs.displaydiag.report = Some(report);
        self.redraw_dialogs();
    }

    /// "Save as .txt..." (DisplayDiagnosticsWindow.axaml.cs:116-144).
    fn diagnostics_save(&mut self) {
        let Some(text) = self.dialogs.displaydiag.report.as_ref().map(|r| r.text.clone()) else { return };
        let owner = self.dialog_window(Dialog::DisplayDiagnostics).and_then(|id| self.wins.get(&id)).map(|w| hwnd_of(&w.window).0 as isize).unwrap_or(0);
        let name = format!("LawyerX-display-diagnostics-{}.txt", crate::clock::Local::now().format("%Y-%m-%d-%H%M%S"));
        let Some(path) = wins::save_file(owner, "Save display diagnostics", &name, None, &[("Text file", "*.txt")], 0, "txt") else { return };
        match std::fs::write(&path, text) {
            Ok(()) => self.dialogs.displaydiag.status(format!("Saved the report to {}", path.display())),
            Err(e) => {
                self.boxes.ask(crate::boxes::Ask::message(e.to_string(), "LawyerX - Display diagnostics", crate::msgbox::Icon::Error), Then::Nothing);
            }
        }
        self.redraw_dialogs();
    }

    /// The "Print image" after capture task (TaskHelpers.PrintImage, TaskHelpers.cs:735-753):
    /// the print options window, or straight to the printer when it is not to be shown.
    pub(super) fn print_after_capture(&mut self, image: Arc<lx_core::Bitmap>) {
        let s = crate::printwin::PrintSettings::of(self.settings.app_doc());
        // The Windows print dialog needs a window to belong to: with none open, the print
        // options window is shown anyway.
        let owner = self.owner_hwnd();
        if self.settings.app_doc().bool("DontShowPrintSettingsDialog") && (owner != 0 || !s.show_dialog) {
            self.print_image(image, s, owner);
        } else {
            self.boxes.show(crate::boxes::Kind::Print(crate::printwin::PrintWin::new(image, s, false)), Then::Nothing);
        }
    }

    /// PrintHelper.Print: the Windows print dialog (when set) or the printer override or the
    /// default printer, then the page, rendered and sent off the event loop. True once sent.
    fn print_image(&mut self, image: Arc<lx_core::Bitmap>, s: crate::printwin::PrintSettings, owner: isize) -> bool {
        match os::print::choose(owner, s.show_dialog, if s.show_dialog { "" } else { &s.printer }) {
            Ok((Some(printer), missing)) => {
                if missing {
                    // PrintHelper.cs:113-126.
                    let text = format!("Printer \"{}\" does not exist. Continuing with the Windows default printer. You can set the default printer override in the application settings.", s.printer);
                    self.boxes.ask(crate::boxes::Ask::message(text, "Invalid printer name", crate::msgbox::Icon::Information), Then::Nothing);
                }
                std::thread::spawn(move || {
                    if let Err(e) = printer.print("LawyerX", |page| crate::printwin::render_page(&image, page, &s)) {
                        log::warn!("printing failed: {e}");
                    }
                });
                true
            }
            Ok((None, _)) => false,
            Err(e) => {
                log::warn!("could not print: {e}");
                false
            }
        }
    }

    /// The colour picker's "Pick color from screen..." (CPW.cs:214-275): its window hides, and
    /// after 250 ms the screen colour picker starts; its colour goes back to the window.
    fn pick_screen_color(&mut self, el: &ActiveEventLoop) {
        let Some((bid, Some(at))) = self.boxes.picking else { return };
        // Not over another capture: wait for it to finish.
        if Instant::now() < at || self.overlay.is_some() {
            return;
        }
        self.begin_region(el, Purpose::ColorPicker);
        match self.overlay.as_mut() {
            Some(ov) => {
                self.boxes.picking = Some((bid, None));
                // The colour comes back as text this window reads, whatever the task's format.
                ov.session.picker.format = "$r255, $g255, $b255".into();
                ov.session.picker.format_ctrl = "$r255, $g255, $b255".into();
            }
            None => self.screen_color_picked(None),
        }
    }

    /// The screen colour picker ended: its colour (as "r, g, b") goes to the waiting picker.
    pub(super) fn screen_color_picked(&mut self, text: Option<String>) {
        let Some((bid, _)) = self.boxes.picking.take() else { return };
        if let (Some(c), Some(p)) = (text.as_deref().and_then(crate::colorpicker::parse_color), self.boxes.picker(bid)) {
            p.picked(c);
        }
        if let Some(w) = self.wins.values().find(|w| w.kind == WinKind::Box(bid)) {
            w.window.set_visible(true);
            focus(&w.window);
            w.window.request_redraw();
        }
        self.box_outputs();
    }

    /// After a dialog's frame: close it if answered, keep a message box as tall as its text.
    pub(super) fn box_after_frame(&mut self, id: WindowId, bid: u64) {
        // What it asked for first, while its window is still there (the print dialog belongs to it).
        self.box_outputs();
        if self.boxes.finished(bid) {
            self.close_window(id);
        } else if let Some(win) = self.wins.get(&id) {
            // Asked once per height: a size Windows will not give must not ask again each frame.
            if let Some(h) = self.boxes.fit_height(bid, &win.egui) {
                let want = (h * win.window.scale_factor() as f32).round() as u32;
                if let Some(e) = self.boxes.open.get_mut(&bid).filter(|e| e.asked_h != Some(want)) {
                    e.asked_h = Some(want);
                    // These windows cannot be resized by hand, so no lower limit is needed.
                    win.window.set_min_inner_size(None::<PhysicalSize<u32>>);
                    let _ = win.window.request_inner_size(PhysicalSize::new(win.window.inner_size().width, want));
                }
            }
        }
        self.box_outputs();
    }

    /// Does what the dialogs asked for.
    pub(super) fn box_outputs(&mut self) {
        for out in std::mem::take(&mut self.boxes.out) {
            match out {
                Out::CopyText(t) => {
                    os::clipboard::set_text(&t);
                }
                Out::OpenPath(p) => wins::shell_open(std::path::Path::new(&p)),
                Out::Quit => {
                    self.pending_cmds.push(Cmd::Exit);
                    let _ = self.proxy.send_event(UserEvent::Wake);
                }
                Out::Answered(then, answer) => self.box_answered(then, answer),
                Out::RecentColors(list) => {
                    let saved: Vec<String> = list.iter().map(|c| crate::colorpicker::color_to_setting(*c)).collect();
                    self.settings.app_mut().set("RecentColors", saved);
                    self.settings_changed();
                    for p in self.boxes.pickers() {
                        p.recent = list.clone();
                    }
                }
                Out::RecentColorsSelected(on) => {
                    self.settings.task_mut().set("ToolsSettings.ColorPickerOptions.RecentColorsSelected", on);
                    self.settings_changed();
                }
                Out::PrintSettings(s) => {
                    for (k, v) in s.fields() {
                        self.settings.app_mut().set(k, v);
                    }
                    self.settings_changed();
                }
                Out::PrintPreview(image, s) => {
                    let page = os::print::default_page().unwrap_or((850, 1100));
                    self.boxes.show(crate::boxes::Kind::PrintPreview(crate::printwin::PrintPreview::new(image, s, page)), Then::Nothing);
                }
                Out::Print(image, s, from) => {
                    let win = self.wins.values().find(|w| w.kind == WinKind::Box(from));
                    let owner = win.map(|w| hwnd_of(&w.window).0 as isize).filter(|h| *h != 0).unwrap_or_else(|| self.owner_hwnd());
                    if self.print_image(image, s, owner) {
                        self.boxes.printed(from);
                        if let Some(w) = self.wins.values().find(|w| w.kind == WinKind::Box(from)) {
                            w.window.request_redraw();
                        }
                    }
                }
                Out::ReadClipboard(bid) => {
                    if let (Some(t), Some(p)) = (os::clipboard::get_text(), self.boxes.picker(bid)) {
                        p.paste(&t);
                    }
                }
                Out::PickScreenColor(bid) => {
                    if self.overlay.is_none() && self.boxes.picking.is_none() {
                        if let Some(w) = self.wins.values().find(|w| w.kind == WinKind::Box(bid)) {
                            w.window.set_visible(false);
                        }
                        self.boxes.picking = Some((bid, Some(Instant::now() + Duration::from_millis(250))));
                        let proxy = self.proxy.clone();
                        std::thread::spawn(move || {
                            std::thread::sleep(Duration::from_millis(260));
                            let _ = proxy.send_event(UserEvent::Wake);
                        });
                    }
                }
            }
        }
    }

    fn box_answered(&mut self, then: Then, answer: Answer) {
        if let Then::Prompt(key) = then {
            self.boxes.answer_prompt(key, &answer);
            return;
        }
        if let (Then::SetColor(target, path), Answer::Color(Some(c))) = (&then, &answer) {
            // A .NET Color as ShareX writes it: "A, R, G, B", or its name when see-through black.
            let text = if path.ends_with("AccentColorHex") {
                // ThemeOptions.AccentColor is kept as "#RRGGBB" (opaque).
                format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2])
            } else if path.ends_with("ColorHex") {
                // The image editor's colours: "#AARRGGBB".
                format!("#{:02X}{:02X}{:02X}{:02X}", c[3], c[0], c[1], c[2])
            } else if *c == [0, 0, 0, 0] {
                "Transparent".to_string()
            } else {
                format!("{}, {}, {}, {}", c[3], c[0], c[1], c[2])
            };
            match target {
                crate::boxes::ColorTarget::Task(Some(i)) => {
                    if let Some(w) = self.settings.workflows.get_mut(*i) {
                        w.task.set(path, text);
                    }
                }
                crate::boxes::ColorTarget::Task(None) => self.settings.task_mut().set(path, text),
                crate::boxes::ColorTarget::App => self.settings.app_mut().set(path, text),
            }
            self.settings_changed();
            if path.starts_with("ToolsSettings.MouseHighlighterOptions") {
                if let Some(h) = &self.mouse_hl {
                    h.update(self.mouse_hl_options());
                }
            }
            self.redraw_dialogs();
            return;
        }
        if matches!(then, Then::InstallUpdate) {
            self.update_answer(matches!(answer, Answer::Button(crate::msgbox::Answer::Yes, _)));
            return;
        }
        if matches!(then, Then::RestartAfterUpdate) {
            if matches!(answer, Answer::Button(crate::msgbox::Answer::Yes, _)) {
                RESTART.store(RESTART_NORMAL, std::sync::atomic::Ordering::SeqCst);
                self.pending_cmds.push(Cmd::Exit);
                let _ = self.proxy.send_event(UserEvent::Wake);
            }
            return;
        }
        if let (Then::EditorExit(eid), Answer::Button(a, _)) = (&then, &answer) {
            let eid = *eid;
            match a {
                crate::msgbox::Answer::Yes => {
                    if let Some(e) = self.editors.get_mut(&eid) {
                        e.mark_saved();
                        e.requests.extend([crate::editor::Request::Save, crate::editor::Request::CloseAfterTask]);
                    }
                }
                crate::msgbox::Answer::No => {
                    if let Some(e) = self.editors.get_mut(&eid) {
                        e.requests.push(crate::editor::Request::CloseAfterTask);
                    }
                }
                _ => return,
            }
            if let Some(id) = self.wins.iter().find(|(_, w)| w.kind == WinKind::Editor(eid)).map(|(id, _)| *id) {
                self.editor_requests(id, eid);
            }
            return;
        }
        if let (Then::ResetSettings, Answer::Button(crate::msgbox::Answer::Yes, _)) = (&then, &answer) {
            self.reset_settings();
            return;
        }
        if let (Then::DeleteFile(f), Answer::Button(crate::msgbox::Answer::Yes, dont_remind)) = (then, answer) {
            // TaskHelpers.cs:719-735: "Don't remind me again" turns the question off.
            if dont_remind {
                self.settings.app_mut().set("ShowFileDeleteConfirmation", false);
                self.settings_changed();
            }
            recycle(f);
        }
    }

    /// Application settings > Theme > Icon pack (ThemeOptions.IconPack), in every window at once.
    pub(super) fn sync_icon_pack(&mut self) {
        if crate::icons::set_legacy(self.settings.app_doc().str("ThemeOptions.IconPack") == "Legacy") {
            for w in self.wins.values() {
                w.window.request_redraw();
            }
        }
    }

    /// ShareX's ErrorWindow for the crash the last run ended with (errorwin::save_crash), with
    /// that run's log.
    pub(super) fn show_last_crash(&mut self) {
        let Some(dir) = crate::logger::file().and_then(|f| f.parent().map(std::path::Path::to_path_buf)) else { return };
        if let Some((title, details)) = crate::errorwin::take_crash(&dir) {
            let log = dir.join("lawyerx.previous.log").to_string_lossy().into_owned();
            let w = crate::errorwin::ErrorWin::new(title, details, Some(log), None, true);
            self.boxes.show(crate::boxes::Kind::Error(w), Then::Nothing);
        }
    }

    /// TaskHelpers.ConfirmFileDelete, then the Recycle Bin.
    pub(super) fn delete_file_asking(&mut self, f: std::path::PathBuf) {
        if self.settings.app_doc().bool("ShowFileDeleteConfirmation") {
            let m = crate::msgbox::MsgBox::new("Do you really want to delete this file?", "LawyerX - File delete confirmation", crate::msgbox::Buttons::YesNo, crate::msgbox::Icon::None).with_check("Don't remind me again");
            self.boxes.show(crate::boxes::Kind::Message(m), Then::DeleteFile(f));
        } else {
            recycle(f);
        }
    }
}

fn recycle(f: std::path::PathBuf) {
    // Off the event loop: the shell can take a moment.
    std::thread::spawn(move || {
        if wins::recycle(&f) {
            log::info!("moved to the Recycle Bin: {}", f.display());
        } else {
            log::warn!("could not move to the Recycle Bin: {}", f.display());
        }
    });
}
