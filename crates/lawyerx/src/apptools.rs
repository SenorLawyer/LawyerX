//! The app side of ShareX's quick task menu and start screen: their windows, where they open,
//! and what their choices do. The windows' contents are drawn by `quicktask` and `startscreen`.
//!
//! This is a child module of `app`, so it works directly with the app's windows.

use super::*;
use crate::quicktask::{self, Choice, QuickMenu};
use crate::tasksettings::TaskDoc;

#[derive(Default)]
pub(super) struct Tools {
    /// Captures waiting in their quick task menus.
    pub quick: Vec<PendingQuick>,
    /// The quick task menu's answer for the capture delivered next: its hotkey row and task
    /// settings, and whether it is a window capture. The menu is not shown again for it (the
    /// After capture window still can be).
    pub quick_override: Option<(Option<usize>, TaskDoc, bool)>,
}

pub(super) struct PendingQuick {
    pub menu: QuickMenu,
    pub win: Option<WindowId>,
    /// The menu's size in points, once measured.
    pub size: Option<egui::Vec2>,
    capture: Capture,
    since: Instant,
    row: Option<usize>,
    doc: TaskDoc,
    /// A window capture (named with the window pattern).
    window: bool,
}

impl App {
    /// A borderless window of the app's own (the quick task menu), hidden until shown.
    #[allow(clippy::too_many_arguments)]
    fn tool_window(&mut self, el: &ActiveEventLoop, kind: WinKind, title: &str, pos: (i32, i32), size: (i32, i32), m: &MonitorInfo, topmost: bool, floating: bool) -> Option<WindowId> {
        let device = self.gfx.as_ref()?.device_index_for_monitor(&m.id);
        let attrs = Window::default_attributes()
            .with_title(title)
            .with_decorations(false)
            .with_resizable(false)
            .with_visible(false)
            .with_active(false)
            .with_position(PhysicalPosition::new(pos.0, pos.1))
            .with_inner_size(PhysicalSize::new(size.0.max(1) as u32, size.1.max(1) as u32))
            .with_window_level(if topmost { WindowLevel::AlwaysOnTop } else { WindowLevel::Normal })
            .with_skip_taskbar(true)
            .with_corner_preference(CornerPreference::DoNotRound)
            .with_theme(Some(if self.dark { winit::window::Theme::Dark } else { winit::window::Theme::Light }));
        let window = Arc::new(el.create_window(attrs).map_err(|e| log::error!("could not create the {title} window: {e}")).ok()?);
        if floating {
            wins::make_floating(hwnd_of(&window).0 as isize, false);
        }
        let surface = self.painters.get(device)?.create_surface(hwnd_of(&window), size.0.max(1) as u32, size.1.max(1) as u32).map_err(|e| log::error!("could not create the {title} surface: {e}")).ok()?;
        let id = window.id();
        let (egui, input) = self.new_egui(&window, id, crate::gfx::ATLAS_UI);
        self.wins.insert(id, Win { window, kind, egui, input, surface, device, repaint_at: None, last_present: Instant::now(), frame_tex: None, monitor: Some(m.clone()) });
        Some(id)
    }

    /// The next turn of the event loop: what the windows of this module asked for.
    pub(super) fn tools_wake(&mut self, el: &ActiveEventLoop) {
        self.open_quick_task_menu(el);
    }

    // ---- the quick task menu ----

    /// The task settings a capture runs with: the hotkey's own, or the defaults.
    pub(super) fn task_doc_for(&self, workflow: Option<&crate::settings::Workflow>) -> TaskDoc {
        workflow.filter(|w| w.custom()).map(|w| self.settings.row_doc(w)).unwrap_or_else(|| self.settings.task_doc().clone())
    }

    /// Holds the capture for the quick task menu (UploadManager.RunImageTask). Each capture has
    /// its own menu, as in ShareX: a second one does not drop the first.
    pub(super) fn ask_quick_task(&mut self, capture: Capture, since: Instant, row: Option<usize>, doc: TaskDoc, window: bool) {
        let presets = quicktask::presets(self.settings.app_doc());
        self.tools.quick.push(PendingQuick { menu: QuickMenu::new(&presets), win: None, size: None, capture, since, row, doc, window });
        let _ = self.proxy.send_event(UserEvent::Wake);
    }

    /// Opens every waiting quick task menu with "Continue" under the pointer.
    pub(super) fn open_quick_task_menu(&mut self, el: &ActiveEventLoop) {
        while let Some(i) = self.tools.quick.iter().position(|q| q.win.is_none()) {
            if !self.open_one_quick_task_menu(el, i) {
                log::warn!("could not open the quick task menu; the capture was dropped");
                self.tools.quick.remove(i);
            }
        }
    }

    fn open_one_quick_task_menu(&mut self, el: &ActiveEventLoop, i: usize) -> bool {
        let Some(gfx) = self.gfx.as_ref() else { return false };
        let monitors = gfx.monitors();
        let cursor = wins::cursor_pos();
        let Some(m) = monitors.iter().find(|m| m.rect.contains(cursor)).or_else(|| monitors.iter().find(|m| m.primary)).cloned() else { return false };
        // Measured on the first frame; then sized, placed and shown.
        let guess = ((260.0 * m.scale) as i32, (400.0 * m.scale) as i32);
        let Some(id) = self.tool_window(el, WinKind::QuickTask, "LawyerX - Quick task menu", (cursor.x, cursor.y), guess, &m, true, false) else { return false };
        self.tools.quick[i].win = Some(id);
        self.render(id);
        let Some(size_pt) = self.tools.quick.iter().find(|q| q.win == Some(id)).and_then(|q| q.size) else { return true };
        let size = ((size_pt.x * m.scale).ceil() as i32, (size_pt.y * m.scale).ceil() as i32);
        let at = quicktask::continue_centre(size_pt);
        let area = wins::work_area_at(cursor).unwrap_or(m.rect);
        // Slid to stay on screen (SlideX | SlideY).
        let x = (cursor.x - (at.x * m.scale) as i32).clamp(area.x, (area.right() - size.0).max(area.x));
        let y = (cursor.y - (at.y * m.scale) as i32).clamp(area.y, (area.bottom() - size.1).max(area.y));
        if let Some(w) = self.wins.get(&id) {
            let _ = w.window.request_inner_size(PhysicalSize::new(size.0 as u32, size.1 as u32));
            w.window.set_outer_position(PhysicalPosition::new(x, y));
        }
        self.render(id);
        if let Some(w) = self.wins.get(&id) {
            w.window.set_visible(true);
            if std::env::var_os("LAWYERX_TEST_NOFOCUS").is_none() {
                focus(&w.window);
            }
            w.window.request_redraw();
        }
        true
    }

    /// After a quick task menu frame: act on its answer (QuickTaskMenu.TaskInfoSelected).
    pub(super) fn quick_task_frame(&mut self, id: WindowId) {
        let Some(i) = self.tools.quick.iter().position(|q| q.win == Some(id) && q.menu.result.is_some()) else { return };
        let mut q = self.tools.quick.remove(i);
        self.close_window(id);
        match q.menu.result.take() {
            Some(Choice::Continue) => {
                self.tools.quick_override = Some((q.row, q.doc, q.window));
                self.deliver(q.capture, q.since);
            }
            Some(Choice::Preset(p)) => {
                q.doc.set("AfterCaptureJob", if p.capture.is_empty() { "None".to_string() } else { p.capture.join(", ") });
                q.doc.set("AfterUploadJob", if p.upload.is_empty() { "None".to_string() } else { p.upload.join(", ") });
                self.tools.quick_override = Some((q.row, q.doc, q.window));
                self.deliver(q.capture, q.since);
            }
            Some(Choice::Edit) => {
                self.pending_cmds.push(Cmd::Dialog(Dialog::QuickTaskEditor));
                let _ = self.proxy.send_event(UserEvent::Wake);
            }
            Some(Choice::Cancel) | None => {}
        }
    }

    /// A window of this module closed (by its own choice or by Alt+F4).
    pub(super) fn tool_window_closed(&mut self, id: WindowId, kind: &WinKind) {
        match kind {
            // Closed without an answer: that capture is dropped.
            WinKind::QuickTask => self.tools.quick.retain(|q| q.win != Some(id)),
            WinKind::Dialog(Dialog::StartScreen) => self.start_screen_closed(),
            _ => {}
        }
    }

    // ---- the start screen ----

    /// First run: ShareX's start screen while ShowStartScreen is set, else the main window.
    /// Headless runs (LAWYERX_TEST_*) skip it, as ShareX's sandbox mode does. The first run counts
    /// as done once the start screen closes, so it shows again if LawyerX stops before that.
    pub(super) fn first_run(&mut self, el: &ActiveEventLoop) {
        let sandbox = std::env::var_os("LAWYERX_TEST_NOFOCUS").is_some() || std::env::var_os("LAWYERX_TEST_NOTRAY").is_some();
        if !self.settings.app_doc().bool("ShowStartScreen") || sandbox || !self.open_start_screen(el) {
            self.settings.welcomed = true;
            if let Err(e) = self.settings.save() {
                log::error!("could not save settings: {e}");
            }
            self.open_main(el);
            if self.settings.app_doc().bool("ActionsToolbarRunAtStartup") {
                self.pending_cmds.push(Cmd::ToggleActionsToolbar);
            }
        }
    }

    /// Opens the start screen, no taller than the screen it is on (SSW.cs:65-83: the content
    /// then scrolls above the footer). Returns whether it opened.
    fn open_start_screen(&mut self, el: &ActiveEventLoop) -> bool {
        self.dialogs.autostart = wins::autostart_enabled();
        let d = Dialog::StartScreen;
        let (w, mut h) = dialogs::size(d);
        let cursor = wins::cursor_pos();
        if let Some(m) = self.gfx.as_ref().and_then(|g| g.monitors().into_iter().find(|m| m.rect.contains(cursor))) {
            let work = wins::work_area_at(cursor).unwrap_or(m.rect);
            // Room for the title bar, and inside open_app_window's own limit.
            let room = (work.h as f32 * 0.88).min(work.h as f32 - 40.0 * m.scale) / m.scale.max(0.5);
            h = h.min(room.max(300.0));
        }
        let Some(id) = self.open_app_window(el, WinKind::Dialog(d), dialogs::title(d), (w, h), (w, h)) else { return false };
        if let Some(win) = self.wins.get(&id) {
            win.window.set_resizable(false);
            win.window.set_enabled_buttons(winit::window::WindowButtons::CLOSE | winit::window::WindowButtons::MINIMIZE);
        }
        self.show_new(id);
        if let Some(win) = self.wins.get(&id) {
            if std::env::var_os("LAWYERX_TEST_NOFOCUS").is_none() {
                focus(&win.window);
            }
        }
        true
    }

    /// Closing the start screen by any route (SSW.cs:101-111); then the app carries on with its
    /// main window.
    fn start_screen_closed(&mut self) {
        self.settings.welcomed = true;
        self.settings.app_mut().set("ShowStartScreen", false);
        self.settings.app_mut().set("ShowIconPackPrompt", false);
        if let Err(e) = self.settings.save() {
            log::error!("could not save settings: {e}");
        }
        self.pending_cmds.push(Cmd::OpenMain);
        if self.settings.app_doc().bool("ActionsToolbarRunAtStartup") {
            self.pending_cmds.push(Cmd::ToggleActionsToolbar);
        }
        let _ = self.proxy.send_event(UserEvent::Wake);
    }
}
