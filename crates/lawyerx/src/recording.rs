//! Screen recording, as the user experiences it.
//!
//! The record shortcut opens the same overlay as a screenshot. The chosen area is then
//! recorded to MP4 by the hardware encoder; a thin accent frame marks the area and a
//! small bar shows the time with pause and stop. Pressing the shortcut again stops.
//!
//! GIFs are recorded as MP4 first and converted afterwards, on a worker thread. That
//! keeps recording itself as light as a video recording, and does the slow part (colour
//! reduction) when nothing else is competing for the machine.
//!
//! This is a child module of `app`, so it works directly with the app's windows.

use super::*;
use crate::overlay::Purpose;
use crate::recbar;
use egui::Color32;
use lx_core::Point;
use std::path::PathBuf;

/// The screen recorder setup bar while it is open (ShareX's ScreenRecorderBar).
pub(super) struct SetupBar {
    win: WindowId,
    frame: Vec<(WindowId, Rect)>,
    capture: Capture,
    gif: bool,
    row: Option<usize>,
    area: Rect,
    work: Rect,
    scale: f32,
    /// The size the window was last given, in pixels.
    size: (u32, u32),
    placed: bool,
    pub(super) ui: crate::recsetup::RecSetup,
}

/// A finished recording, as reported back to the event loop.
#[derive(Debug)]
pub struct Recorded {
    pub path: PathBuf,
    pub duration: Duration,
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
    pub gif: bool,
}

pub(super) struct ActiveRecording {
    #[cfg(feature = "record")]
    recorder: Option<os::record::Recorder>,
    /// The ffmpeg recorder, when the task does not use the built-in one.
    ff: Option<crate::ffrecord::FfRecorder>,
    gif: bool,
    /// What the recording shows, for the card and history: the frozen first frame.
    capture: Capture,
    path: PathBuf,
    bar: Option<WindowId>,
    /// The frame's four sides: window and its strip in desktop pixels.
    frame: Vec<(WindowId, Rect)>,
    shown_at: Instant,
    /// The task settings it records with (the hotkey's own, or the defaults).
    view: crate::tasksettings::TaskView,
    /// Counting down the start delay (ShareX's Waiting): recording starts then.
    starts_at: Option<Instant>,
    monitor: MonitorInfo,
    area: Rect,
    /// The "Abort this recording?" strip is showing.
    confirm_abort: bool,
    /// The frame colour last drawn, so the sides redraw when it changes.
    accent: Option<Color32>,
    /// The state last seen, so a change hides the abort question.
    status: Option<recbar::Status>,
}

impl App {
    pub(super) fn recording_active(&self) -> bool {
        self.recording.is_some()
    }

    /// The record shortcut: start choosing an area, or Start/Stop on the recording window.
    pub(super) fn toggle_recording(&mut self, el: &ActiveEventLoop, gif: bool) {
        // While the setup bar is open the record shortcut means Record.
        if self.rec_setup.is_some() {
            self.setup_action(el, crate::recsetup::SetupAction::Record);
            return;
        }
        if self.recording.is_some() {
            self.recbar_action(recbar::Action::StartStop);
        } else if self.overlay.is_none() && self.pending_recording.is_none() {
            self.begin_region(el, if gif { Purpose::RecordGif } else { Purpose::Record });
        }
    }

    /// Starts recording an area known without the overlay, or Start/Stop on the running one
    /// (ShareX's Start/Stop screen recording using active window / pre configured / last region).
    pub(super) fn record_from(&mut self, el: &ActiveEventLoop, from: crate::commands::RecordArea, gif: bool) {
        use crate::commands::RecordArea;
        if self.rec_setup.is_some() {
            self.setup_action(el, crate::recsetup::SetupAction::Record);
            return;
        }
        if self.recording.is_some() {
            self.recbar_action(recbar::Action::StartStop);
            return;
        }
        if self.overlay.is_some() || self.pending_recording.is_some() {
            return;
        }
        let area = match from {
            RecordArea::ActiveWindow => wins::foreground_window().map(|w| w.rect),
            RecordArea::CustomRegion => Some(self.capture_view().custom_region).filter(|r| r.w > 0 && r.h > 0),
            RecordArea::LastRegion => self.settings.last_record_region,
        };
        let desktop = self.gfx.as_ref().map(|g| g.virtual_desktop());
        let Some(area) = area.zip(desktop).and_then(|(a, d)| a.intersect(&d)) else {
            log::warn!("nothing to record: no {from:?} area");
            return;
        };
        let Some(Ok(bitmap)) = self.grab(area) else { return };
        self.record_view = Some(self.capture_view());
        self.record_row = self.active_workflow;
        let capture = Capture { bitmap: Arc::new(bitmap), rect: area, app: String::new(), title: String::new() };
        self.start_recording(el, capture, gif);
    }

    /// Stops recording and deletes what was recorded (ShareX's Abort screen recording).
    pub(super) fn abort_recording(&mut self) {
        // The abort shortcut cancels the setup bar.
        if self.rec_setup.is_some() {
            self.setup_cancel();
            return;
        }
        let Some(mut active) = self.recording.take() else { return };
        self.set_mouse_highlighter(None, Some(false));
        for id in active.bar.take().into_iter().chain(active.frame.drain(..).map(|f| f.0)) {
            self.close_window(id);
        }
        if let Some(ff) = active.ff.take() {
            self.finishing.retain(|t| !t.is_finished());
            if let Ok(t) = std::thread::Builder::new().name("lx-record-abort".into()).spawn(move || ff.abort()) {
                self.finishing.push(t);
            }
        }
        #[cfg(feature = "record")]
        if let Some(recorder) = active.recorder.take() {
            let mp4 = active.path.clone();
            self.finishing.retain(|t| !t.is_finished());
            if let Ok(t) = std::thread::Builder::new().name("lx-record-abort".into()).spawn(move || {
                let _ = recorder.stop();
                let _ = std::fs::remove_file(&mp4);
            }) {
                self.finishing.push(t);
            }
        }
        log::info!("recording aborted");
    }

    /// Where the next recording is written (a GIF goes through a temporary MP4).
    fn record_path(&self, gif: bool) -> Option<PathBuf> {
        let now = crate::clock::Local::now();
        let stem = pipeline::file_name(now).trim_end_matches(".png").to_string();
        if gif {
            // Unique even for two recordings in one second (Restart, or a GIF still converting).
            static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            return Some(std::env::temp_dir().join(format!("{stem} {} {n}.mp4", std::process::id())));
        }
        let dir = self.settings.video_dir().join(now.format("%Y-%m"));
        if let Err(e) = std::fs::create_dir_all(&dir) {
            log::error!("could not create {}: {e}", dir.display());
            return None;
        }
        Some(pipeline::unique_path(&dir, &format!("{stem}.mp4")))
    }

    /// Called with the area picked in the overlay.
    pub(super) fn start_recording(&mut self, el: &ActiveEventLoop, capture: Capture, gif: bool) {
        // Taken first, so no early return leaves them for the next recording.
        let passed = std::mem::take(&mut self.setup_passed);
        let row = self.record_row.take();
        let view = self.record_view.take().unwrap_or_else(|| self.settings.task().clone());
        if self.recording.is_some() || self.rec_setup.is_some() {
            log::warn!("a recording is already running; the new one was not started");
            return;
        }
        self.auto_hide_toast();
        let Some(gfx) = self.gfx.as_ref() else { return };
        let monitors = gfx.monitors();
        // A recording covers one monitor: keep the part of the area on the monitor that
        // holds most of it.
        let Some(monitor) = monitors.iter().max_by_key(|m| m.rect.intersect(&capture.rect).map(|r| r.area()).unwrap_or(0)).cloned() else { return };
        let Some(area) = capture.rect.intersect(&monitor.rect) else { return };
        // ShareX's setup bar comes first, unless it was just confirmed.
        if view.record_bar && !passed {
            self.open_record_setup(el, Capture { rect: area, ..capture }, gif, row, &monitor);
            return;
        }
        #[cfg(not(feature = "record"))]
        {
            let _ = (el, area, monitor, gif, view);
            self.recording_failed(capture, "This build cannot record".into());
        }
        #[cfg(feature = "record")]
        {
            let Some(path) = self.record_path(gif) else { return };
            if self.settings.last_record_region != Some(area) {
                self.settings.last_record_region = Some(area);
                if let Err(e) = self.settings.save() {
                    log::error!("could not save settings: {e}");
                }
            }
            let device = self.gfx.as_ref().map(|g| g.device_index_for_monitor(&monitor.id)).unwrap_or(0);
            // The start delay counts down in the window (ScreenRecordManager.cs:305-313).
            let starts_at = view.start_delay.map(|d| Instant::now() + Duration::from_secs_f32(d));
            // ScreenRecordManager: the highlighter runs for the recording when asked to.
            if view.record_highlighter {
                self.set_mouse_highlighter(None, Some(true));
            }
            self.recording = Some(ActiveRecording { recorder: None, ff: None, gif, capture: Capture { rect: area, ..capture }, path, bar: None, frame: Vec::new(), shown_at: Instant::now(), view, starts_at, monitor: monitor.clone(), area, confirm_abort: false, accent: None, status: None });
            let frame = self.create_record_frame(el, area, &monitor, device);
            let bar = self.create_record_bar(el, area, &monitor, device);
            // Drawn once more now they are known, in the state's colour.
            for (id, _) in &frame {
                if let Some(w) = self.wins.get(id) {
                    w.window.request_redraw();
                }
            }
            if let Some(r) = self.recording.as_mut() {
                r.frame = frame;
                r.bar = bar;
            }
            if starts_at.is_none() {
                self.launch_recorder();
            }
        }
    }

    /// Starts the recorder for the recording window (after the countdown, at once, or again
    /// after Restart).
    #[cfg(feature = "record")]
    fn launch_recorder(&mut self) {
        use os::record::{Options, Recorder, Target};
        if self.recording.as_ref().is_some_and(|r| !r.view.use_native) {
            self.launch_ffmpeg();
            return;
        }
        let Some(r) = self.recording.as_mut() else { return };
        r.starts_at = None;
        let target = if r.area == r.monitor.rect { Target::Monitor(r.monitor.id.clone()) } else { Target::Region(r.area) };
        let t = &r.view;
        let gif = r.gif;
        let options = Options { fps: if gif { t.gif_fps.max(10) * 2 } else { t.fps }, bitrate_kbps: (!gif).then_some(t.bitrate_kbps), cursor: t.record_cursor,
            system_audio: t.system_audio && !gif,
            system_audio_device: Some(t.system_audio_device.clone()).filter(|d| !d.is_empty()),
            system_audio_gain: t.system_audio_gain,
            // ShareX: no audio in a GIF.
            microphone: (t.microphone && !gif).then(|| Some(t.microphone_device.clone()).filter(|d| !d.is_empty())),
            microphone_gain: t.microphone_gain,
            camera: t.camera.clone(),
            // ShareX's GIF is not made by the H.264 encoder, so the requirement does not apply.
            require_hardware: t.require_hardware && !gif,
            hdr_tone_mapping: t.hdr_tone_mapping,
            path: r.path.clone(),
        };
        log::info!("recording {}x{} at ({}, {}) to {}", r.area.w, r.area.h, r.area.x, r.area.y, r.path.display());
        match Recorder::start(target, options) {
            Ok(rec) => r.recorder = Some(rec),
            Err(e) => {
                log::error!("recording could not start: {e}");
                let Some(mut active) = self.recording.take() else { return };
                for id in active.bar.take().into_iter().chain(active.frame.drain(..).map(|f| f.0)) {
                    self.close_window(id);
                }
                self.recording_failed(active.capture, format!("Could not record: {e}"));
            }
        }
    }

    /// A small always-on-top window that is invisible to capture and never takes focus.
    fn floating_window(&mut self, el: &ActiveEventLoop, kind: WinKind, pos: PhysicalPosition<i32>, size: PhysicalSize<u32>, device: usize, monitor: &MonitorInfo, rounded: bool) -> Option<WindowId> {
        let attrs = Window::default_attributes()
            .with_title("LawyerX - Screen recording")
            .with_decorations(false)
            .with_resizable(false)
            .with_visible(false)
            .with_active(false)
            .with_position(pos)
            .with_inner_size(size)
            .with_window_level(WindowLevel::AlwaysOnTop)
            .with_skip_taskbar(true)
            .with_undecorated_shadow(rounded)
            .with_corner_preference(if rounded { CornerPreference::Round } else { CornerPreference::DoNotRound });
        let window = Arc::new(el.create_window(attrs).map_err(|e| log::error!("could not create a recording window: {e}")).ok()?);
        let hwnd = hwnd_of(&window);
        wins::make_floating(hwnd.0 as isize, std::env::var_os("LAWYERX_TEST_CAPTURABLE").is_none());
        os::wins::prepare_overlay_window(hwnd.0 as isize);
        let surface = self.painters.get(device)?.create_surface(hwnd, size.width, size.height).map_err(|e| log::error!("could not create a recording surface: {e}")).ok()?;
        let id = window.id();
        let (egui, input) = self.new_egui(&window, id, crate::gfx::ATLAS_UI);
        self.wins.insert(id, Win { window, kind, egui, input, surface, device, repaint_at: None, last_present: Instant::now(), frame_tex: None, monitor: Some(monitor.clone()) });
        self.render(id);
        if let Some(w) = self.wins.get(&id) {
            wins::show_no_activate(hwnd_of(&w.window).0 as isize);
        }
        Some(id)
    }

    /// The frame 1 px outside the recorded area (RecordingRegionBorder), as four 1 px sides.
    pub(super) fn create_record_frame(&mut self, el: &ActiveEventLoop, area: Rect, monitor: &MonitorInfo, device: usize) -> Vec<(WindowId, Rect)> {
        let strips = [
            Rect::new(area.x - 1, area.y - 1, area.w + 2, 1),
            Rect::new(area.x - 1, area.bottom(), area.w + 2, 1),
            Rect::new(area.x - 1, area.y, 1, area.h),
            Rect::new(area.right(), area.y, 1, area.h),
        ];
        strips
            .iter()
            // A whole-screen recording has no outside; its frame would be off screen.
            .filter_map(|s| s.intersect(&monitor.rect))
            .filter_map(|s| self.floating_window(el, WinKind::RecFrame, PhysicalPosition::new(s.x, s.y), PhysicalSize::new(s.w as u32, s.h as u32), device, monitor, false).map(|id| (id, s)))
            .collect()
    }

    /// The toolbar's size and place (SRW.cs:604-711): centred on the area, below it when it
    /// fits, else above when that fits, else below.
    fn record_bar_geometry(&self) -> Option<(PhysicalPosition<i32>, PhysicalSize<u32>)> {
        let r = self.recording.as_ref()?;
        let s = r.monitor.scale.max(0.5);
        let w = (recbar::width(r.view.show_timer, r.view.button_labels, r.confirm_abort) * s).ceil() as i32;
        let h = (recbar::HEIGHT * s).ceil() as i32;
        let work = wins::work_area_at(Point::new(r.area.x, r.area.y)).unwrap_or(r.monitor.rect);
        let frame_top = r.area.y - 1;
        let frame_h = r.area.h + 2;
        let fits_below = frame_top + frame_h + 3 + h <= work.bottom();
        let fits_above = frame_top - 3 - h >= work.y;
        let y = if !fits_below && fits_above { frame_top - 3 - h } else { frame_top + frame_h + 3 };
        let x = r.area.x + r.area.w / 2 - w / 2;
        Some((PhysicalPosition::new(x, y), PhysicalSize::new(w as u32, h as u32)))
    }

    fn create_record_bar(&mut self, el: &ActiveEventLoop, _area: Rect, monitor: &MonitorInfo, device: usize) -> Option<WindowId> {
        let (pos, size) = self.record_bar_geometry()?;
        self.floating_window(el, WinKind::RecBar, pos, size, device, monitor, true)
    }

    /// The toolbar widens for the abort question and back.
    fn place_record_bar(&mut self) {
        let Some((pos, size)) = self.record_bar_geometry() else { return };
        if let Some(w) = self.recording.as_ref().and_then(|r| r.bar).and_then(|id| self.wins.get(&id)) {
            w.window.set_outer_position(pos);
            let _ = w.window.request_inner_size(size);
            w.window.request_redraw();
        }
    }

    /// Starts ShareX's ffmpeg recorder for the recording window.
    fn launch_ffmpeg(&mut self) {
        // ddagrab's output index counts the primary screen first.
        let mut monitors: Vec<(bool, (i32, i32, i32, i32))> = self.gfx.as_ref().map(|g| g.monitors().iter().map(|m| (m.primary, (m.rect.x, m.rect.y, m.rect.w, m.rect.h))).collect()).unwrap_or_default();
        monitors.sort_by_key(|m| !m.0);
        let Some(r) = self.recording.as_mut() else { return };
        r.starts_at = None;
        let t = &r.view;
        let mut doc = t.ffmpeg.clone();
        // ShareX: a GIF recording uses the GIF encoder.
        if r.gif {
            doc.set("CaptureSettings.FFmpegOptions.VideoCodec", "gif");
        }
        let mut area = r.area;
        if !crate::ffmpegopts::animated(&doc) {
            area.w -= area.w % 2;
            area.h -= area.h % 2;
        }
        let base = r.path.with_extension("");
        let job = crate::ffmpegopts::Job {
            preview: crate::ffmpegopts::Preview { fps: if r.gif { t.gif_fps } else { t.fps }, area: (area.x, area.y, area.w, area.h), duration: t.fixed_duration.unwrap_or(0.0), cursor: t.record_cursor, output: base.to_string_lossy().into_owned() },
            lossless: false,
            input: None,
            monitors: monitors.into_iter().map(|m| m.1).collect(),
        };
        match crate::ffrecord::FfRecorder::start(doc, job, t.two_pass) {
            Ok(ff) => r.ff = Some(ff),
            Err(e) => {
                log::error!("ffmpeg recording could not start: {e}");
                let Some(mut active) = self.recording.take() else { return };
                for id in active.bar.take().into_iter().chain(active.frame.drain(..).map(|f| f.0)) {
                    self.close_window(id);
                }
                self.recording_failed(active.capture, e);
            }
        }
    }

    /// The recording's state as the window shows it.
    fn record_status(&self) -> Option<(recbar::Status, Duration)> {
        let r = self.recording.as_ref()?;
        if let Some(at) = r.starts_at {
            return Some((recbar::Status::Waiting, at.saturating_duration_since(Instant::now())));
        }
        if !r.view.use_native {
            let Some(ff) = r.ff.as_ref() else { return Some((recbar::Status::Working, Duration::ZERO)) };
            let elapsed = ff.elapsed();
            let shown = match r.view.fixed_duration {
                Some(d) => Duration::from_secs_f32(d).saturating_sub(elapsed),
                None => elapsed,
            };
            return Some((if ff.is_paused() { recbar::Status::Paused } else { recbar::Status::Recording }, shown));
        }
        #[cfg(feature = "record")]
        {
            let Some(rec) = r.recorder.as_ref() else { return Some((recbar::Status::Waiting, Duration::ZERO)) };
            let elapsed = rec.elapsed();
            // A fixed duration counts down.
            let shown = match r.view.fixed_duration {
                Some(d) => Duration::from_secs_f32(d).saturating_sub(elapsed),
                None => elapsed,
            };
            Some(match rec.status() {
                os::record::Status::Starting => (recbar::Status::Working, Duration::ZERO),
                _ if rec.is_paused() => (recbar::Status::Paused, shown),
                _ => (recbar::Status::Recording, shown),
            })
        }
        #[cfg(not(feature = "record"))]
        Some((recbar::Status::Working, Duration::ZERO))
    }

    pub(super) fn recbar_view(&self) -> Option<recbar::View> {
        let r = self.recording.as_ref()?;
        let (status, timer) = self.record_status()?;
        Some(recbar::View { status, timer, show_timer: r.view.show_timer, labels: r.view.button_labels, confirm: r.confirm_abort, dark: self.dark })
    }

    /// A frame side's strip, frame corner and colour, for drawing it.
    pub(super) fn record_frame_info(&self, id: WindowId) -> Option<(Rect, Point, Color32)> {
        // The setup bar's outline (ShareX draws it the same way, in Goldenrod).
        if let Some(s) = self.rec_setup.as_ref() {
            if let Some(f) = s.frame.iter().find(|f| f.0 == id) {
                return Some((f.1, Point::new(s.area.x - 1, s.area.y - 1), recbar::GOLDENROD));
            }
        }
        let r = self.recording.as_ref()?;
        let strip = r.frame.iter().find(|f| f.0 == id)?.1;
        let accent = self.recbar_view().map(|v| v.accent()).unwrap_or(recbar::GOLDENROD);
        Some((strip, Point::new(r.area.x - 1, r.area.y - 1), accent))
    }

    /// Checked on every toolbar redraw (50 ms): the countdown ends, a recorder that failed on
    /// its own is stopped, a fixed duration ends, and the frame follows the state's colour.
    pub(super) fn recording_health(&mut self) {
        #[cfg(feature = "record")]
        {
            // The countdown ends (not over an open capture overlay, which would be recorded).
            if self.overlay.is_none() && self.recording.as_ref().and_then(|r| r.starts_at).is_some_and(|at| Instant::now() >= at) {
                self.launch_recorder();
            }
            // ffmpeg ended by itself (fixed duration) or failed: finish what it wrote.
            let ff_done = self.recording.as_mut().and_then(|r| r.ff.as_mut()).is_some_and(|ff| matches!(ff.state(), crate::ffrecord::State::Ended | crate::ffrecord::State::Failed(_)));
            let failed = ff_done || self.recording.as_ref().and_then(|r| r.recorder.as_ref()).map(|rec| matches!(rec.status(), os::record::Status::Failed(_))).unwrap_or(false);
            // "Use fixed duration": stop once the recording is that long.
            let done = self.recording.as_ref().is_some_and(|r| r.view.fixed_duration.zip(r.recorder.as_ref()).is_some_and(|(d, rec)| rec.elapsed().as_secs_f32() >= d) || r.view.fixed_duration.zip(r.ff.as_ref()).is_some_and(|(d, ff)| ff.elapsed().as_secs_f32() >= d + 2.0));
            if failed || done {
                self.stop_recording();
                return;
            }
        }
        let accent = self.recbar_view().map(|v| v.accent());
        let status = self.record_status().map(|s| s.0);
        let mut replace = false;
        if let Some(r) = self.recording.as_mut() {
            // Every state change hides the abort question (UpdateUI).
            if r.status != status {
                r.status = status;
                if r.confirm_abort {
                    r.confirm_abort = false;
                    replace = true;
                }
                if let Some(w) = r.bar.and_then(|id| self.wins.get(&id)) {
                    w.window.request_redraw();
                }
            }
            if r.accent != accent {
                r.accent = accent;
                for (id, _) in &r.frame {
                    if let Some(w) = self.wins.get(id) {
                        w.window.request_redraw();
                    }
                }
            }
        }
        if replace {
            self.place_record_bar();
        }
    }

    /// When the recording needs looking at next: the end of the countdown, or soon while
    /// recording (fixed duration, a failed recorder).
    pub(super) fn recording_next_check(&self, now: Instant) -> Option<Instant> {
        let r = self.recording.as_ref()?;
        Some(match r.starts_at {
            Some(at) if at > now => at,
            _ => now + Duration::from_millis(100),
        })
    }

    /// The toolbar's buttons and the recording hotkeys (SRW.cs:251-333, 579-589).
    pub(super) fn recbar_action(&mut self, action: recbar::Action) {
        use recbar::{Action as A, Status as S};
        let Some((status, _)) = self.record_status() else { return };
        match action {
            A::StartStop => match status {
                // Start now: the countdown is cut short.
                S::Waiting => {
                    #[cfg(feature = "record")]
                    self.launch_recorder();
                }
                // As ShareX: Start/Stop while the recorder is starting aborts.
                S::Working => self.abort_recording(),
                S::Recording | S::Paused => self.stop_recording(),
            },
            A::PauseResume => match status {
                S::Waiting => {
                    #[cfg(feature = "record")]
                    self.launch_recorder();
                }
                S::Working => {}
                S::Recording | S::Paused => {
                    let mut resume_failed = None;
                    if let Some(ff) = self.recording.as_mut().and_then(|r| r.ff.as_mut()) {
                        if ff.is_paused() {
                            resume_failed = ff.resume().err();
                        } else {
                            ff.pause();
                        }
                    }
                    if let Some(e) = resume_failed {
                        log::error!("ffmpeg recording could not resume: {e}");
                        self.stop_recording();
                        return;
                    }
                    #[cfg(feature = "record")]
                    if let Some(rec) = self.recording.as_ref().and_then(|r| r.recorder.as_ref()) {
                        if rec.is_paused() {
                            rec.resume();
                        } else {
                            rec.pause();
                        }
                    }
                }
            },
            A::Restart if matches!(status, S::Recording | S::Paused) => {
                // The partial file goes; recording starts over at once.
                #[cfg(feature = "record")]
                {
                    let gif = self.recording.as_ref().is_some_and(|r| r.gif);
                    let Some(path) = self.record_path(gif) else { return };
                    if let Some(ff) = self.recording.as_mut().and_then(|r| r.ff.take()) {
                        self.finishing.retain(|t| !t.is_finished());
                        if let Ok(t) = std::thread::Builder::new().name("lx-record-restart".into()).spawn(move || ff.abort()) {
                            self.finishing.push(t);
                        }
                    }
                    if let Some(r) = self.recording.as_mut() {
                        let old = r.recorder.take();
                        let old_path = std::mem::replace(&mut r.path, path);
                        r.shown_at = Instant::now();
                        if let Some(old) = old {
                            self.finishing.retain(|t| !t.is_finished());
                            if let Ok(t) = std::thread::Builder::new().name("lx-record-restart".into()).spawn(move || {
                                let _ = old.stop();
                                let _ = std::fs::remove_file(&old_path);
                            }) {
                                self.finishing.push(t);
                            }
                        }
                    }
                    self.launch_recorder();
                }
            }
            A::Restart => {}
            A::RequestAbort => {
                if self.recording.as_ref().is_some_and(|r| r.view.ask_abort) {
                    if let Some(r) = self.recording.as_mut() {
                        r.confirm_abort = true;
                    }
                    self.place_record_bar();
                } else {
                    self.abort_recording();
                }
            }
            A::CancelAbort => {
                if let Some(r) = self.recording.as_mut() {
                    r.confirm_abort = false;
                }
                self.place_record_bar();
            }
            A::ConfirmAbort => self.abort_recording(),
        }
        // Every state change hides the question.
        if !matches!(action, A::RequestAbort) {
            if let Some(r) = self.recording.as_mut().filter(|r| r.confirm_abort) {
                r.confirm_abort = false;
                self.place_record_bar();
            }
        }
        if let Some(w) = self.recording.as_ref().and_then(|r| r.bar).and_then(|id| self.wins.get(&id)) {
            w.window.request_redraw();
        }
    }

    /// Stops and finalises on a worker thread: writing the file index (and, for a GIF,
    /// the conversion) must not freeze the interface.
    pub(super) fn stop_recording(&mut self) {
        if self.rec_setup.is_some() {
            self.setup_cancel();
            return;
        }
        // Stop during the countdown calls the recording off.
        if self.recording.as_ref().is_some_and(|r| r.starts_at.is_some()) {
            self.abort_recording();
            return;
        }
        let Some(mut active) = self.recording.take() else { return };
        self.set_mouse_highlighter(None, Some(false));
        for id in active.bar.take().into_iter().chain(active.frame.drain(..).map(|f| f.0)) {
            self.close_window(id);
        }
        let proxy = self.proxy.clone();
        let gif = active.gif;
        let capture = active.capture.clone();
        let settings = self.settings.recording.clone();
        let gif_fps = active.view.gif_fps;
        let gif_dir = self.settings.video_dir();
        if let Some(ff) = active.ff.take() {
            let (w, h) = (active.area.w as u32, active.area.h as u32);
            let dir = if gif { gif_dir.join(crate::clock::Local::now().format("%Y-%m")) } else { active.path.parent().map(std::path::Path::to_path_buf).unwrap_or_default() };
            let stem = active.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            self.finishing.retain(|t| !t.is_finished());
            if let Ok(t) = std::thread::Builder::new().name("lx-record-finish".into()).spawn(move || {
                let result = ff
                    .finish(|ext| {
                        let _ = std::fs::create_dir_all(&dir);
                        // A GIF's recording went to the temp folder; the result gets a normal name.
                        let name = if gif { pipeline::file_name(crate::clock::Local::now()).replace(".png", &format!(".{ext}")) } else { format!("{stem}.{ext}") };
                        pipeline::unique_path(&dir, &name)
                    })
                    .map(|(path, duration)| {
                        let bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                        let animated = matches!(path.extension().and_then(|e| e.to_str()), Some("gif" | "webp" | "apng"));
                        Recorded { path, duration, width: w, height: h, bytes, gif: animated }
                    });
                let _ = proxy.send_event(UserEvent::Recorded(Box::new(capture), result));
            }) {
                self.finishing.push(t);
            }
            return;
        }
        #[cfg(feature = "record")]
        {
            let Some(recorder) = active.recorder.take() else { return };
            let mp4 = active.path.clone();
            self.finishing.retain(|t| !t.is_finished());
            if let Ok(t) = std::thread::Builder::new().name("lx-record-finish".into()).spawn(move || {
                let result = finish(recorder, mp4, gif, &settings, gif_fps, &gif_dir).map_err(Into::into);
                let _ = proxy.send_event(UserEvent::Recorded(Box::new(capture), result));
            }) {
                self.finishing.push(t);
            }
        }
        #[cfg(not(feature = "record"))]
        {
            let _ = (proxy, gif, settings, gif_dir, capture);
        }
    }

    fn recording_failed(&mut self, capture: Capture, message: String) {
        let _ = self.proxy.send_event(UserEvent::Recorded(Box::new(capture), Err(message.into())));
    }

    /// The event loop's side of a finished recording.
    pub(super) fn recorded(&mut self, el: &ActiveEventLoop, capture: Capture, result: Result<Recorded, crate::ffrecord::Failure>) {
        self.capture_seq += 1;
        match result {
            Ok(rec) => {
                log::info!("recording saved: {} ({:.1} s, {} KB)", rec.path.display(), rec.duration.as_secs_f64(), rec.bytes / 1024);
                // ScreenRecordManager: the recording is done.
                self.play_sound(Sound::ActionCompleted);
                // As a file on the clipboard it pastes as an attachment in chat and mail.
                let copied = self.settings.task().copy_image && os::clipboard::set_files(std::slice::from_ref(&rec.path));
                let upload = self.settings.upload_destination().filter(|_| self.settings.task().upload).cloned();
                self.pending_upload = upload.is_some();
                if upload.is_some() {
                    self.uploads_in_flight.borrow_mut().insert(self.capture_seq);
                }
                if let Some(services) = &self.services {
                    services.send(Job::AddFile {
                        seq: self.capture_seq,
                        path: rec.path.clone(),
                        kind: if rec.gif { lx_core::history::MediaKind::Gif } else { lx_core::history::MediaKind::Video },
                        width: rec.width,
                        height: rec.height,
                        bytes: rec.bytes,
                        thumb: capture.bitmap.clone(),
                        app: capture.app.clone(),
                        title: capture.title.clone(),
                        remember: self.settings.app().history,
                        upload,
                        upload_name: None,
                    });
                }
                self.show_toast_with(el, capture, copied, |t| {
                    t.saved = Some(rec.path.clone());
                    t.video = Some((rec.path, rec.duration, rec.gif));
                });
            }
            Err(failure) => {
                self.pending_upload = false;
                let _ = (capture, el);
                let ask = match failure {
                    // ScreenRecordManager.cs:401: a message box.
                    crate::ffrecord::Failure::Message(message) => {
                        log::error!("recording failed: {message}");
                        crate::boxes::Ask::message(message, "LawyerX", crate::msgbox::Icon::Error)
                    }
                    // FFmpegCLIManager.cs:98-101: ffmpeg's output, scrolled to the end.
                    crate::ffrecord::Failure::FFmpeg(output) => {
                        log::error!("recording failed: {}", crate::ffmpeg::last_line(&output).unwrap_or_default());
                        crate::boxes::Ask::Output { title: "FFmpeg error".into(), text: output, scroll_to_end: true }
                    }
                };
                self.boxes.ask(ask, crate::boxes::Then::Nothing);
            }
        }
    }
}

/// Stops the recorder and, for a GIF, converts the intermediate MP4.
#[cfg(feature = "record")]
fn finish(recorder: os::record::Recorder, mp4: PathBuf, gif: bool, settings: &crate::settings::RecordingSettings, gif_fps: u32, gif_dir: &std::path::Path) -> Result<Recorded, String> {
    let t = Instant::now();
    let done = match recorder.stop() {
        Ok(d) => d,
        Err(e) => {
            if gif {
                let _ = std::fs::remove_file(&mp4);
            }
            return Err(e.to_string());
        }
    };
    log::info!("recording finalised in {:.0} ms: {} frames, {} dropped, encoder {}", t.elapsed().as_secs_f64() * 1000.0, done.frames, done.dropped, done.encoder);
    let duration = Duration::from_millis(done.duration_ms);
    if !gif {
        return Ok(Recorded { path: done.path, duration, width: done.width, height: done.height, bytes: done.bytes, gif: false });
    }
    let result = to_gif(&done, settings, gif_fps, gif_dir, duration);
    let _ = std::fs::remove_file(&mp4);
    result
}

#[cfg(feature = "record")]
fn to_gif(done: &os::record::Finished, settings: &crate::settings::RecordingSettings, gif_fps: u32, dir: &std::path::Path, duration: Duration) -> Result<Recorded, String> {
    use lx_core::gifenc::{GifEncoder, GifOptions};
    let t = Instant::now();
    let now = crate::clock::Local::now();
    let dir = dir.join(now.format("%Y-%m"));
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let name = pipeline::file_name(now).replace(".png", ".gif");
    let path = pipeline::unique_path(&dir, &name);
    let file = std::io::BufWriter::new(std::fs::File::create(&path).map_err(|e| format!("{}: {e}", path.display()))?);
    let fps = gif_fps.clamp(5, 50);
    let options = GifOptions { fps, max_width: Some(settings.gif_max_width.max(160)), repeat: true };
    // Any failure from here on must not leave a half-written GIF behind.
    let result = (|| -> Result<(u64, (u32, u32)), String> {
        let mut encoder = GifEncoder::new(file, done.width, done.height, options).map_err(|e| e.to_string())?;
        let mut error = None;
        // Decoding runs on its own thread, ahead of the encoder, instead of taking turns.
        let frames = os::video::decode_overlapped(&done.path, fps, done.width, done.height, 8, |bitmap, _| match encoder.frame(&bitmap) {
            Ok(()) => true,
            Err(e) => {
                error = Some(e.to_string());
                false
            }
        })?;
        if let Some(e) = error {
            return Err(e);
        }
        let size = encoder.size();
        encoder.finish().map_err(|e| e.to_string())?;
        Ok((frames, size))
    })();
    let (frames, (w, h)) = match result {
        Ok(v) => v,
        Err(e) => {
            let _ = std::fs::remove_file(&path);
            return Err(e);
        }
    };
    let bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    log::info!("GIF made from {frames} frames in {:.0} ms ({} KB)", t.elapsed().as_secs_f64() * 1000.0, bytes / 1024);
    Ok(Recorded { path, duration, width: w, height: h, bytes, gif: true })
}

impl App {
    // ---- the setup bar (ShareX's ScreenRecorderBar) ----

    /// Opens the bar for this area (ScreenRecordManager.StartRecording), with the area outlined.
    fn open_record_setup(&mut self, el: &ActiveEventLoop, capture: Capture, gif: bool, row: Option<usize>, monitor: &MonitorInfo) {
        let doc = match row.and_then(|i| self.settings.workflows.get(i)).filter(|w| w.custom()) {
            Some(w) => self.settings.row_doc(w),
            None => self.settings.task_doc().clone(),
        };
        let draft = crate::recsetup::Draft::of(&doc);
        let Some(gfx) = self.gfx.as_ref() else { return };
        let device = gfx.device_index_for_monitor(&monitor.id);
        let area = capture.rect;
        let work = wins::work_area_at(monitor.rect.center()).and_then(|r| r.intersect(&monitor.rect)).unwrap_or(monitor.rect);
        let size = PhysicalSize::new((520.0 * monitor.scale).round() as u32, (46.0 * monitor.scale).round() as u32);
        let attrs = Window::default_attributes()
            .with_title("Built-in screen recorder")
            .with_decorations(false)
            .with_resizable(false)
            .with_visible(false)
            .with_position(PhysicalPosition::new(work.x, work.y))
            .with_inner_size(size)
            .with_window_level(WindowLevel::AlwaysOnTop)
            .with_skip_taskbar(true)
            .with_undecorated_shadow(true)
            .with_corner_preference(CornerPreference::Round);
        let window = match el.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(e) => {
                log::error!("could not create the recorder bar: {e}");
                return;
            }
        };
        let hwnd = hwnd_of(&window);
        // A tool window (not in Alt+Tab), kept out of captures; it does take focus.
        wins::make_tool_window(hwnd.0 as isize, std::env::var_os("LAWYERX_TEST_CAPTURABLE").is_none());
        let Some(surface) = self.painters.get(device).and_then(|p| p.create_surface(hwnd, size.width, size.height).map_err(|e| log::error!("could not create the recorder bar surface: {e}")).ok()) else { return };
        let id = window.id();
        let (egui, input) = self.new_egui(&window, id, crate::gfx::ATLAS_UI);
        self.wins.insert(id, Win { window, kind: WinKind::RecSetup, egui, input, surface, device, repaint_at: None, last_present: Instant::now(), frame_tex: None, monitor: Some(monitor.clone()) });
        let frame = self.create_record_frame(el, area, monitor, device);
        for (fid, _) in &frame {
            if let Some(w) = self.wins.get(fid) {
                w.window.request_redraw();
            }
        }
        self.rec_setup = Some(SetupBar { win: id, frame, capture, gif, row, area, work, scale: monitor.scale, size: (size.width, size.height), placed: false, ui: crate::recsetup::RecSetup::new(draft, gif) });
        // The first frame measures the bar; it is then sized, placed and shown.
        self.render(id);
        if let Some(w) = self.wins.get(&id) {
            w.window.set_visible(true);
            // winit rewrites the extended style when showing; apply the tool style after.
            wins::make_tool_window(hwnd_of(&w.window).0 as isize, std::env::var_os("LAWYERX_TEST_CAPTURABLE").is_none());
            w.window.focus_window();
            w.window.request_redraw();
        }
    }

    /// After each frame of the bar: fit the window to its content and act on what it asked.
    pub(super) fn setup_after_frame(&mut self, id: WindowId, action: Option<crate::recsetup::SetupAction>) {
        if let Some(s) = self.rec_setup.as_mut() {
            let (w, h) = s.ui.want;
            if let Some(win) = self.wins.get(&id) {
                if s.placed {
                    // The screen the bar is on now (it may have been dragged), at its scale.
                    s.scale = win.window.scale_factor() as f32;
                    if let Ok(p) = win.window.outer_position() {
                        if let Some(work) = wins::work_area_at(lx_core::Point::new(p.x, p.y)) {
                            s.work = work;
                        }
                    }
                }
                let want = ((w * s.scale).round().max(1.0) as u32, (h * s.scale).round().max(1.0) as u32);
                if want != s.size || !s.placed {
                    s.size = want;
                    let size = (want.0 as i32, want.1 as i32);
                    let (x, y) = if s.placed {
                        // Keep where the user put it, inside the work area.
                        let p = win.window.outer_position().map(|p| (p.x, p.y)).unwrap_or((s.work.x, s.work.y));
                        (p.0.clamp(s.work.x, (s.work.right() - size.0).max(s.work.x)), p.1.clamp(s.work.y, (s.work.bottom() - size.1).max(s.work.y)))
                    } else {
                        crate::recsetup::place(s.area, s.work, size, s.scale)
                    };
                    s.placed = true;
                    win.window.set_outer_position(PhysicalPosition::new(x, y));
                    let _ = win.window.request_inner_size(PhysicalSize::new(want.0, want.1));
                    win.window.request_redraw();
                }
            }
        }
        match action {
            Some(crate::recsetup::SetupAction::Drag) => {
                if let Some(win) = self.wins.get(&id) {
                    let _ = win.window.drag_window();
                }
            }
            Some(a) => {
                self.pending_setup_action = Some(a);
                let _ = self.proxy.send_event(UserEvent::Wake);
            }
            None => {}
        }
    }

    /// Writes the bar's draft into the settings that own the capture settings (the hotkey
    /// row's own, or the defaults), on Record and on Cancel alike (SRBS:43-88).
    fn setup_commit(&mut self) -> Option<SetupBar> {
        let s = self.rec_setup.take()?;
        if let Some(d) = s.ui.draft.as_ref() {
            let own = s.row.filter(|&i| self.settings.workflows.get(i).is_some_and(|w| w.custom() && !w.task.bool("UseDefaultCaptureSettings")));
            match own {
                Some(i) => d.write(&mut self.settings.workflows[i].task),
                None => d.write(self.settings.task_mut()),
            }
            if let Err(e) = self.settings.save() {
                log::error!("could not save settings: {e}");
            }
        }
        for id in std::iter::once(s.win).chain(s.frame.iter().map(|f| f.0)) {
            self.close_window(id);
        }
        Some(s)
    }

    fn setup_cancel(&mut self) {
        self.setup_commit();
    }

    /// Hotkey rows were reordered or removed: the open bar no longer knows its row, so it
    /// saves to the defaults.
    pub(super) fn forget_setup_row(&mut self) {
        if let Some(s) = self.rec_setup.as_mut() {
            s.row = None;
        }
    }

    pub(super) fn setup_action(&mut self, el: &ActiveEventLoop, action: crate::recsetup::SetupAction) {
        use crate::recsetup::SetupAction as A;
        match action {
            A::Cancel => self.setup_cancel(),
            A::Drag => {}
            A::Record => {
                let Some(s) = self.setup_commit() else { return };
                // Record with what was just saved (the start delay, if on, follows).
                self.record_view = Some(self.settings.view_for(s.row.and_then(|i| self.settings.workflows.get(i))));
                self.record_row = s.row;
                self.setup_passed = true;
                self.start_recording(el, s.capture, s.gif);
            }
        }
    }
}

