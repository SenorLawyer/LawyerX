//! Renders every window offscreen, the way they look in use, for checking by eye.
//!
//! `LAWYERX_TEST_OUT=dir cargo test -p lawyerx shots -- --ignored --test-threads 1`
//! writes one PNG per window. Nothing is shown on screen and no input is sent to Windows.

use crate::commands::Dialog;
use crate::dialogs::{self, Dialogs};
use crate::editor::Gpu;
use crate::gfx::{Painter, Surface};
use crate::mainwin::MainWin;
use crate::overlay::{self, FrameTex, Purpose, Session};
use crate::jobs::Job;
use crate::settings::{Settings, Workflow};
use crate::theme;
use egui::{pos2, vec2, Rect as ERect};
use lx_core::history::{Entry, MediaKind};
use lx_core::{Bitmap, Point, Rect};
use lx_platform::os::Gfx;
use lx_platform::MonitorInfo;

struct Rig {
    painter: Painter,
    surface: Surface,
    ctx: egui::Context,
    size: (f32, f32),
    time: f64,
}

impl Rig {
    fn new(w: f32, h: f32, dark: bool) -> Option<Self> {
        let gfx = Gfx::new().ok()?;
        let d = gfx.device(0);
        let painter = Painter::new(&d.device, &d.ctx).ok()?;
        let surface = painter.create_offscreen(w as u32, h as u32).ok()?;
        let ctx = egui::Context::default();
        theme::install(&ctx, &theme::Fonts::load(), dark);
        Some(Self { painter, surface, ctx, size: (w, h), time: 0.0 })
    }

    fn frame(&mut self, events: Vec<egui::Event>, mut f: impl FnMut(&mut egui::Ui, &mut Gpu)) {
        self.time += 1.0 / 60.0;
        let input = egui::RawInput { screen_rect: Some(ERect::from_min_size(pos2(0.0, 0.0), vec2(self.size.0, self.size.1))), time: Some(self.time), events, focused: true, ..Default::default() };
        let (painter, surface) = (&self.painter, &mut self.surface);
        let mut out = self.ctx.run_ui(input, |ui| {
            let mut gpu = Gpu { painter, surface: &mut *surface };
            f(ui, &mut gpu);
        });
        let prims = self.ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
        self.painter.paint(&mut self.surface, [0.0, 0.0, 0.0, 1.0], out.pixels_per_point, &prims, &mut out.textures_delta).unwrap();
    }

    fn save(&mut self, name: &str) {
        if let Some(dir) = std::env::var_os("LAWYERX_TEST_OUT") {
            let bmp = self.painter.read_offscreen(&self.surface).unwrap();
            std::fs::write(std::path::Path::new(&dir).join(name), lx_core::encode::png_bytes(&bmp, lx_core::encode::PngEffort::Fast).unwrap()).unwrap();
        }
    }
}

fn click(at: egui::Pos2) -> Vec<Vec<egui::Event>> {
    let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    vec![vec![egui::Event::PointerMoved(at)], vec![button(true)], vec![button(false)], vec![]]
}

fn hover(at: egui::Pos2) -> Vec<Vec<egui::Event>> {
    vec![vec![egui::Event::PointerMoved(at)], vec![], vec![]]
}

fn entries() -> Vec<Entry> {
    let titles = [
        ("Build failed - Visual Studio Code", "Code.exe"),
        ("Invoice March.pdf - Edge", "msedge.exe"),
        ("general - Discord", "Discord.exe"),
        ("Untitled - Paint", "mspaint.exe"),
        ("Downloads - File Explorer", "explorer.exe"),
        ("Pull request #42 - GitHub", "chrome.exe"),
        ("Spreadsheet Q3 - Excel", "EXCEL.EXE"),
    ];
    titles
        .iter()
        .enumerate()
        .map(|(i, (t, a))| {
            let id = i as i64 + 1;
            Entry { id, created_ms: crate::clock::Local::now().timestamp_millis() - id * 900_000, kind: MediaKind::Image, path: Some(format!("C:\\Users\\me\\Pictures\\LawyerX\\2026-12\\LawyerX_{id:03}.png")), width: 1280 + id as u32 * 20, height: 720, bytes: 100_000, app: (*a).into(), title: (*t).into(), text: String::new(), url: None, tags: vec![], pinned: false }
        })
        .collect()
}

/// A stand-in for a capture: a window with a title bar, text lines and a coloured block.
fn fake_window(w: u32, h: u32, accent: [u8; 4]) -> Bitmap {
    let mut b = Bitmap::filled(w, h, [0xF4, 0xF4, 0xF4, 255]);
    for y in 0..(h / 9).max(8) {
        for x in 0..w {
            b.set_pixel(x, y, [0x30, 0x2B, 0x28, 255]);
        }
    }
    for line in 0..8 {
        let y0 = h / 5 + line * (h / 14);
        let len = w * (5 + (line * 3) % 4) / 10;
        for y in y0..(y0 + h / 40).min(h) {
            for x in w / 12..(w / 12 + len).min(w) {
                b.set_pixel(x, y, [0xA0, 0xA0, 0xA0, 255]);
            }
        }
    }
    for y in h * 6 / 10..h * 9 / 10 {
        for x in w * 6 / 10..w * 9 / 10 {
            b.set_pixel(x, y, accent);
        }
    }
    b
}

fn settings() -> Settings {
    let mut workflows = crate::settings::default_hotkeys();
    workflows[0].hotkey = "shift+super+KeyD".into();
    workflows.push(Workflow { name: "Grab text".into(), hotkey: "ctrl+shift+KeyT".into(), job: Job::OCR, ..Default::default() });
    let mut pin = crate::tasksettings::TaskDoc::default();
    pin.set("UseDefaultAfterCaptureJob", false);
    pin.set("AfterCaptureJob", "PinToScreen");
    workflows.push(Workflow { name: "Pin region".into(), job: Job::RectangleRegion, task: pin, ..Default::default() });
    workflows.push(Workflow { hotkey: "ctrl+shift+KeyH".into(), job: Job::HashCheck, ..Default::default() });
    let mut s = Settings::default();
    s.workflows = workflows;
    s
}

fn monitors() -> Vec<MonitorInfo> {
    vec![MonitorInfo { id: "M".into(), rect: Rect::new(0, 0, 1280, 800), scale: 1.0, primary: true, hdr: false, refresh_hz: 60.0 }]
}

#[test]
#[ignore]
fn shots_main_window() {
    let Some(mut rig) = Rig::new(900.0, 696.0, true) else { return };
    let s = settings();
    let ms = monitors();
    let mut main = MainWin::new();
    rig.frame(vec![], |ui, gpu| main.ui(ui, gpu, &s, &ms, true));
    main.requests.clear();
    main.set_results(1, vec![]);
    rig.frame(vec![], |ui, gpu| main.ui(ui, gpu, &s, &ms, true));
    rig.frame(vec![], |ui, gpu| main.ui(ui, gpu, &s, &ms, true));
    rig.save("main-empty.png");

    main.set_results(1, entries());
    let colours = [[0xF2, 0x8C, 0x30, 255], [0x50, 0xB0, 0x40, 255], [0x40, 0x40, 0xE0, 255], [0xC0, 0x60, 0xC0, 255]];
    for (i, e) in entries().iter().enumerate() {
        main.set_thumbnail(e.id, Some(fake_window(e.width / 4, e.height / 4, colours[i % 4])));
    }
    for _ in 0..3 {
        rig.frame(vec![], |ui, gpu| main.ui(ui, gpu, &s, &ms, true));
    }
    rig.save("main-thumbnails.png");
    let mut list = s.clone();
    list.app_mut().set("TaskViewMode", "ListView");
    for (i, e) in entries().iter().enumerate() {
        main.set_thumbnail(e.id, Some(fake_window(e.width / 4, e.height / 4, colours[i % 4])));
    }
    for events in click(pos2(300.0, 73.0)) {
        rig.frame(events, |ui, gpu| main.ui(ui, gpu, &list, &ms, true));
    }
    rig.frame(vec![], |ui, gpu| main.ui(ui, gpu, &list, &ms, true));
    rig.frame(vec![], |ui, gpu| main.ui(ui, gpu, &list, &ms, true));
    rig.save("main-list.png");
    // Back to thumbnails for the menus below.
    let mut main = { let mut m = MainWin::new(); rig.frame(vec![], |ui, gpu| m.ui(ui, gpu, &s, &ms, true)); m.set_results(1, entries()); for (i, e) in entries().iter().enumerate() { m.set_thumbnail(e.id, Some(fake_window(e.width / 4, e.height / 4, colours[i % 4]))); } m };
    for _ in 0..3 {
        rig.frame(vec![], |ui, gpu| main.ui(ui, gpu, &s, &ms, true));
    }

    for events in click(pos2(60.0, 59.0)).into_iter().chain(hover(pos2(260.0, 160.0))) {
        rig.frame(events, |ui, gpu| main.ui(ui, gpu, &s, &ms, true));
    }
    rig.save("main-capture-menu.png");
    for events in click(pos2(800.0, 650.0)).into_iter().chain(click(pos2(60.0, 184.0))).chain(hover(pos2(260.0, 200.0))) {
        rig.frame(events, |ui, gpu| main.ui(ui, gpu, &s, &ms, true));
    }
    rig.save("main-after-capture-menu.png");
    // Tools: ShareX's category grid.
    for events in click(pos2(800.0, 650.0)).into_iter().chain(click(pos2(60.0, 149.0))).chain(hover(pos2(330.0, 230.0))) {
        rig.frame(events, |ui, gpu| main.ui(ui, gpu, &s, &ms, true));
    }
    rig.save("main-tools-grid.png");
    // Right-click on the first thumbnail: ShareX's task menu.
    let at = pos2(320.0, 130.0);
    let right = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed, modifiers: egui::Modifiers::NONE };
    for events in click(pos2(800.0, 680.0)).into_iter().chain([vec![egui::Event::PointerMoved(at)], vec![right(true)], vec![right(false)], vec![]]).chain(hover(pos2(350.0, 145.0))) {
        rig.frame(events, |ui, gpu| main.ui(ui, gpu, &s, &ms, true));
    }
    rig.save("main-task-menu.png");
}

#[test]
#[ignore]
fn shots_dialogs() {
    // The import window reads a sample ShareX setup, not the machine's.
    std::env::set_var("LAWYERX_SHAREX_DIR", crate::sharex::tests::sample_dir());
    for d in [Dialog::HotkeySettings, Dialog::ApplicationSettings, Dialog::TaskSettings, Dialog::CustomUploaders, Dialog::History, Dialog::ImageHistory, Dialog::About, Dialog::DebugLog, Dialog::ImportShareX] {
        let (w, h) = dialogs::size(d);
        let Some(mut rig) = Rig::new(w, h, true) else { return };
        let mut s = settings();
        let mut dl = Dialogs::new();
        rig.frame(vec![], |ui, gpu| dl.ui(d, ui, gpu, &mut s, true));
        dl.requests.clear();
        dl.set_results(dialogs::HISTORY_SERIAL + 1, entries(), 7);
        dl.set_results(dialogs::IMAGE_HISTORY_SERIAL + 1, entries(), 7);
        for e in entries() {
            dl.set_thumbnail(e.id, Some(fake_window(e.width / 4, e.height / 4, [0xF2, 0x8C, 0x30, 255])));
        }
        if d == Dialog::TaskSettings {
            // The Capture page (image format and naming).
            for events in click(pos2(60.0, 103.0)) {
                rig.frame(events, |ui, gpu| dl.ui(d, ui, gpu, &mut s, true));
            }
        }
        for _ in 0..3 {
            rig.frame(vec![], |ui, gpu| dl.ui(d, ui, gpu, &mut s, true));
        }
        rig.save(&format!("dialog-{d:?}.png").to_lowercase());
    }
}

/// Hotkey settings in the states that need explaining: a key another program holds (with
/// ShareX running), recording with modifiers held, and a refused key.
#[test]
#[ignore]
fn shots_hotkey_states() {
    use crate::app::Action;
    let d = Dialog::HotkeySettings;
    let (w, h) = dialogs::size(d);
    let Some(mut rig) = Rig::new(w, h, true) else { return };
    let mut s = settings();
    let mut dl = Dialogs::new();
    dl.sharex_running = true;
    dl.hotkey_errors.insert(Action::Workflow(0), "Another program has these keys. ShareX is running and is the likely one: right-click its tray icon > Disable hotkeys, or exit it.".into());
    for _ in 0..3 {
        rig.frame(vec![], |ui, gpu| dl.ui(d, ui, gpu, &mut s, true));
    }
    rig.save("hotkeys-taken.png");
    dl.hotkey_errors.clear();
    dl.recording = Some(Action::Workflow(1));
    dl.recording_held = "Ctrl + Shift".into();
    for _ in 0..3 {
        rig.frame(vec![], |ui, gpu| dl.ui(d, ui, gpu, &mut s, true));
    }
    rig.save("hotkeys-recording.png");
    dl.recording_note = crate::hotkeys::blocks_typing("KeyD");
    dl.recording_held.clear();
    for _ in 0..3 {
        rig.frame(vec![], |ui, gpu| dl.ui(d, ui, gpu, &mut s, true));
    }
    rig.save("hotkeys-refused.png");
    // The task menu of the first row, with the Screen capture group open.
    dl.recording = None;
    dl.recording_note = None;
    for events in click(pos2(120.0, 108.0)).into_iter().chain(hover(pos2(120.0, 200.0))) {
        rig.frame(events, |ui, gpu| dl.ui(d, ui, gpu, &mut s, true));
    }
    rig.save("hotkeys-task-menu.png");
    // Hotkeys disabled, and the reset question.
    dl.task_menu_close();
    s.app_mut().set("DisableHotkeys", true);
    dl.ask_reset();
    for _ in 0..3 {
        rig.frame(vec![], |ui, gpu| dl.ui(d, ui, gpu, &mut s, true));
    }
    rig.save("hotkeys-reset.png");
    s.workflows.clear();
    dl.closed(d);
    for _ in 0..3 {
        rig.frame(vec![], |ui, gpu| dl.ui(d, ui, gpu, &mut s, true));
    }
    rig.save("hotkeys-empty.png");
}

#[test]
#[ignore]
fn shots_toast() {
    use crate::pipeline::Capture;
    use crate::toast::{self, Toast, ToastConfig};
    let capture = Capture { bitmap: std::sync::Arc::new(fake_window(1280, 720, [0x30, 0x8C, 0xF2, 255])), rect: Rect::new(0, 0, 1280, 720), app: String::new(), title: String::new() };
    let config = ToastConfig::default();
    let (w, h) = toast::card_size(Some((1280, 720)), &config, None);
    let Some(mut rig) = Rig::new(w, h, true) else { return };
    let mut t = Toast::new(Some(capture), config.clone(), 1);
    t.saved = Some(r"C:\Users\me\Pictures\LawyerX\2026-12\LawyerX_2026-12-03_14-02-11.png".into());
    rig.frame(vec![], |ui, gpu| {
        toast::ui(ui, &mut t, gpu);
    });
    rig.save("toast.png");
    t.hovered = true;
    t.link = Some("https://i.example.com/Ab3dE9.png".into());
    for events in hover(pos2(200.0, 120.0)) {
        rig.frame(events, |ui, gpu| {
            toast::ui(ui, &mut t, gpu);
        });
    }
    rig.save("toast-hover.png");
    // A message card.
    let mut m = Toast::new(None, config.clone(), 2);
    m.title = "LawyerX - Error".into();
    m.message = Some("Upload to Imgur failed: the server took too long to answer. The capture is saved in your screenshots folder.".into());
    let Some(mut rig) = Rig::new(400.0, 120.0, true) else { return };
    rig.frame(vec![], |ui, gpu| {
        toast::ui(ui, &mut m, gpu);
    });
    let want = m.want.unwrap_or((400.0, 120.0));
    let Some(mut rig2) = Rig::new(want.0, want.1, true) else { return };
    rig2.frame(vec![], |ui, gpu| {
        toast::ui(ui, &mut m, gpu);
    });
    drop(rig);
    rig2.save("toast-text.png");
}

#[test]
#[ignore]
fn shots_editor() {
    use crate::editor::Editor;
    let Some(mut rig) = Rig::new(1280.0, 720.0, true) else { return };
    let mut ed = Editor::new(std::sync::Arc::new(fake_window(800, 480, [0x30, 0x8C, 0xF2, 255])), "test".into(), true);
    rig.frame(vec![], |ui, gpu| ed.ui(ui, gpu));
    rig.frame(vec![], |ui, gpu| ed.ui(ui, gpu));
    rig.save("editor.png");
    // The File menu (the File button follows the drag handle).
    let bar_x = (1280.0 - 1153.0) / 2.0;
    for events in click(pos2(bar_x + 4.0 + 14.0 + 4.0 + 27.0, 24.0)) {
        rig.frame(events, |ui, gpu| ed.ui(ui, gpu));
    }
    rig.save("editor-file-menu.png");
    // The border colour popup of the Arrow tool's options row.
    for events in click(pos2(640.0, 400.0)).into_iter().chain(click(pos2(640.0 - 40.0, 70.0))) {
        rig.frame(events, |ui, gpu| ed.ui(ui, gpu));
    }
    rig.save("editor-style.png");
    // The canvas menu.
    let right = |down| egui::Event::PointerButton { pos: pos2(700.0, 420.0), button: egui::PointerButton::Secondary, pressed: down, modifiers: egui::Modifiers::NONE };
    for events in [vec![egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: false, repeat: false, modifiers: egui::Modifiers::NONE }], vec![egui::Event::PointerMoved(pos2(700.0, 420.0))], vec![right(true)], vec![right(false)], vec![], vec![]] {
        rig.frame(events, |ui, gpu| ed.ui(ui, gpu));
    }
    rig.save("editor-canvas-menu.png");
}

#[test]
#[ignore]
fn shots_editor_compact() {
    use crate::editor::Editor;
    let Some(mut rig) = Rig::new(1280.0, 720.0, true) else { return };
    let mut ed = Editor::new(std::sync::Arc::new(fake_window(800, 480, [0x30, 0x8C, 0xF2, 255])), "test".into(), true);
    ed.load_options(&serde_json::json!({ "CompactToolbar": true, "LastUsedAnnotationTool": "Rectangle" }));
    rig.frame(vec![], |ui, gpu| ed.ui(ui, gpu));
    rig.frame(vec![], |ui, gpu| ed.ui(ui, gpu));
    rig.save("editor-compact.png");
    ed.open_dialog(ed.dialog_for(1));
    rig.frame(vec![], |ui, gpu| ed.ui(ui, gpu));
    rig.frame(vec![], |ui, gpu| ed.ui(ui, gpu));
    rig.save("editor-resize-image.png");
}

#[test]
#[ignore]
fn shots_overlay() {
    let (w, h) = (1280.0, 800.0);
    let Some(mut rig) = Rig::new(w, h, true) else { return };
    let mut desktop = Bitmap::filled(1280, 800, [0x8A, 0x5A, 0x2E, 255]);
    desktop.blit(&fake_window(700, 460, [0x30, 0x8C, 0xF2, 255]), 160, 120);
    desktop.blit(&fake_window(420, 300, [0x40, 0xB0, 0x50, 255]), 760, 360);
    let ms = monitors();
    let mut tex = None;
    for (name, purpose, drag) in [("overlay-hover.png", Purpose::Screenshot, false), ("overlay-drag.png", Purpose::Screenshot, true), ("overlay-colour.png", Purpose::ColorPicker, false), ("overlay-ruler.png", Purpose::Ruler, true)] {
        let mut s = Session::new(ms.clone(), Point::new(420, 300));
        s.purpose = purpose;
        s.set_snaps(vec![lx_platform::os::wins::SnapRect { rect: Rect::new(160, 120, 700, 460), hwnd: 1, window: true }]);
        s.pixel = Some((Point::new(420, 300), desktop.pixel(420, 300)));
        let m = ms[0].clone();
        let mut fx = overlay::Effects::default();
        let mut frame = |rig: &mut Rig, s: &mut Session, events: Vec<egui::Event>| {
            rig.frame(events, |ui, gpu| {
                if tex.is_none() {
                    tex = gpu.upload_pair(&desktop).map(|[linear, nearest]| FrameTex { linear, nearest });
                }
                overlay::draw(ui, s, &m, tex, &mut fx);
            });
        };
        frame(&mut rig, &mut s, vec![egui::Event::PointerMoved(pos2(420.0, 300.0))]);
        if drag {
            let press = egui::Event::PointerButton { pos: pos2(300.0, 200.0), button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE };
            frame(&mut rig, &mut s, vec![egui::Event::PointerMoved(pos2(300.0, 200.0))]);
            frame(&mut rig, &mut s, vec![press]);
            frame(&mut rig, &mut s, vec![egui::Event::PointerMoved(pos2(620.0, 430.0))]);
            s.pixel = Some((Point::new(620, 430), desktop.pixel(620, 430)));
        }
        frame(&mut rig, &mut s, vec![]);
        rig.save(name);
    }
    // Quick capture off: the area stays, with its resize nodes; a square magnifier and the
    // screen crosshair.
    let mut s = Session::new(ms.clone(), Point::new(300, 200));
    s.set_snaps(vec![]);
    let mut o = overlay::RegionOpts { quick_capture: false, square_magnifier: true, screen_crosshair: true, ..Default::default() };
    o.custom_info = Some("X: $x, Y: $y$nR: $r, G: $g, B: $b$nHex: $hex".into());
    s.set_opts(o, 1.0);
    s.pixel = Some((Point::new(620, 430), desktop.pixel(620, 430)));
    let m = ms[0].clone();
    let mut fx = overlay::Effects::default();
    let press = |down| egui::Event::PointerButton { pos: if down { pos2(300.0, 200.0) } else { pos2(620.0, 430.0) }, button: egui::PointerButton::Primary, pressed: down, modifiers: egui::Modifiers::NONE };
    for events in [vec![egui::Event::PointerMoved(pos2(300.0, 200.0))], vec![press(true)], vec![egui::Event::PointerMoved(pos2(620.0, 430.0))], vec![press(false)], vec![]] {
        rig.frame(events, |ui, gpu| {
            if tex.is_none() {
                tex = gpu.upload_pair(&desktop).map(|[linear, nearest]| FrameTex { linear, nearest });
            }
            overlay::draw(ui, &mut s, &m, tex, &mut fx);
        });
    }
    rig.save("overlay-edit.png");

    // Multi-region: two picked areas stay undimmed and outlined, and the window under the
    // pointer is outlined as well.
    let mut s = Session::new(ms.clone(), Point::new(200, 150));
    s.set_snaps(vec![lx_platform::os::wins::SnapRect { rect: Rect::new(760, 360, 420, 300), hwnd: 2, window: true }]);
    s.set_opts(overlay::RegionOpts { multi_region: true, ..Default::default() }, 1.0);
    let button = |x: f32, y: f32, down| egui::Event::PointerButton { pos: pos2(x, y), button: egui::PointerButton::Primary, pressed: down, modifiers: egui::Modifiers::NONE };
    let mv = |x: f32, y: f32| egui::Event::PointerMoved(pos2(x, y));
    let steps = vec![
        vec![mv(200.0, 150.0)], vec![button(200.0, 150.0, true)], vec![mv(400.0, 300.0)], vec![button(400.0, 300.0, false)],
        vec![mv(450.0, 380.0)], vec![button(450.0, 380.0, true)], vec![mv(620.0, 520.0)], vec![button(620.0, 520.0, false)],
        vec![mv(1000.0, 600.0)], vec![],
    ];
    s.pixel = Some((Point::new(1000, 600), desktop.pixel(1000, 600)));
    for events in steps {
        rig.frame(events, |ui, gpu| {
            if tex.is_none() {
                tex = gpu.upload_pair(&desktop).map(|[linear, nearest]| FrameTex { linear, nearest });
            }
            overlay::draw(ui, &mut s, &m, tex, &mut fx);
        });
    }
    rig.save("overlay-multi.png");

    // The annotation toolbar at the top, and an arrow drawn with it.
    let mut s = Session::new(ms.clone(), Point::new(640, 400));
    s.set_snaps(vec![lx_platform::os::wins::SnapRect { rect: Rect::new(160, 120, 700, 460), hwnd: 1, window: true }]);
    s.annot.enabled = true;
    let key = |k| egui::Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    let steps = vec![
        vec![mv(640.0, 400.0)], vec![key(egui::Key::A)], vec![], vec![button(400.0, 500.0, true)], vec![mv(600.0, 300.0)], vec![mv(700.0, 250.0)], vec![button(700.0, 250.0, false)], vec![mv(900.0, 600.0)], vec![],
    ];
    for events in steps {
        rig.frame(events, |ui, gpu| {
            if tex.is_none() {
                tex = gpu.upload_pair(&desktop).map(|[linear, nearest]| FrameTex { linear, nearest });
            }
            overlay::draw(ui, &mut s, &m, tex, &mut fx);
        });
    }
    rig.save("overlay-annotate.png");
}

#[test]
#[ignore]
fn shots_light_theme() {
    let ms = monitors();
    let s = settings();
    let Some(mut rig) = Rig::new(900.0, 580.0, false) else { return };
    let mut main = MainWin::new();
    rig.frame(vec![], |ui, gpu| main.ui(ui, gpu, &s, &ms, false));
    main.set_results(1, entries());
    for e in entries() {
        main.set_thumbnail(e.id, Some(fake_window(e.width / 4, e.height / 4, [0xF2, 0x8C, 0x30, 255])));
    }
    for events in [vec![], vec![]].into_iter().chain(click(pos2(60.0, 140.0))).chain(hover(pos2(250.0, 160.0))) {
        rig.frame(events, |ui, gpu| main.ui(ui, gpu, &s, &ms, false));
    }
    rig.save("light-main.png");

    let Some(mut rig) = Rig::new(1000.0, 640.0, false) else { return };
    let mut ed = crate::editor::Editor::new(std::sync::Arc::new(fake_window(800, 480, [0x30, 0x8C, 0xF2, 255])), "test".into(), false);
    rig.frame(vec![], |ui, gpu| ed.ui(ui, gpu));
    rig.frame(vec![], |ui, gpu| ed.ui(ui, gpu));
    rig.save("light-editor.png");

    let d = Dialog::HotkeySettings;
    let (w, h) = dialogs::size(d);
    let Some(mut rig) = Rig::new(w, h, false) else { return };
    let mut s = settings();
    let mut dl = Dialogs::new();
    for _ in 0..3 {
        rig.frame(vec![], |ui, gpu| dl.ui(d, ui, gpu, &mut s, false));
    }
    rig.save("light-hotkeys.png");
}

/// First frame (fresh interface context: glyphs and icons rasterised) against the next
/// one, per window. `cargo test -p lawyerx --release first_frames -- --ignored --nocapture`
#[test]
#[ignore]
fn first_frames() {
    let ms_ = |t: std::time::Instant| t.elapsed().as_secs_f64() * 1000.0;
    let s = settings();
    let mons = monitors();
    {
        let Some(mut rig) = Rig::new(900.0, 580.0, true) else { return };
        let mut main = MainWin::new();
        let t = std::time::Instant::now();
        rig.frame(vec![], |ui, gpu| main.ui(ui, gpu, &s, &mons, true));
        let first = ms_(t);
        let t = std::time::Instant::now();
        rig.frame(vec![], |ui, gpu| main.ui(ui, gpu, &s, &mons, true));
        println!("main window: first frame {first:.1} ms, next {:.2} ms", ms_(t));
    }
    for d in [Dialog::HotkeySettings, Dialog::TaskSettings, Dialog::History] {
        let (w, h) = dialogs::size(d);
        let Some(mut rig) = Rig::new(w, h, true) else { return };
        let mut st = settings();
        let mut dl = Dialogs::new();
        let t = std::time::Instant::now();
        rig.frame(vec![], |ui, gpu| dl.ui(d, ui, gpu, &mut st, true));
        let first = ms_(t);
        let t = std::time::Instant::now();
        rig.frame(vec![], |ui, gpu| dl.ui(d, ui, gpu, &mut st, true));
        println!("{d:?}: first frame {first:.1} ms, next {:.2} ms", ms_(t));
    }
    {
        let Some(mut rig) = Rig::new(1280.0, 800.0, true) else { return };
        let mut ed = crate::editor::Editor::new(std::sync::Arc::new(fake_window(1200, 700, [0x30, 0x8C, 0xF2, 255])), "t".into(), true);
        let t = std::time::Instant::now();
        rig.frame(vec![], |ui, gpu| ed.ui(ui, gpu));
        let first = ms_(t);
        let t = std::time::Instant::now();
        rig.frame(vec![], |ui, gpu| ed.ui(ui, gpu));
        println!("editor: first frame {first:.1} ms, next {:.2} ms", ms_(t));
    }
    {
        // The card shown after every capture: its first frame includes uploading the image.
        use crate::pipeline::Capture;
        use crate::toast::{self, Toast};
        let capture = Capture { bitmap: std::sync::Arc::new(fake_window(2560, 1440, [0x30, 0x8C, 0xF2, 255])), rect: Rect::new(0, 0, 2560, 1440), app: String::new(), title: String::new() };
        let (w, h) = toast::card_size(Some((2560, 1440)), &toast::ToastConfig::default(), None);
        let Some(mut rig) = Rig::new(w, h, true) else { return };
        let mut card = Toast::new(Some(capture), toast::ToastConfig::default(), 1);
        let t = std::time::Instant::now();
        rig.frame(vec![], |ui, gpu| {
            toast::ui(ui, &mut card, gpu);
        });
        let first = ms_(t);
        let t = std::time::Instant::now();
        rig.frame(vec![], |ui, gpu| {
            toast::ui(ui, &mut card, gpu);
        });
        println!("toast (2560x1440 capture): first frame {first:.1} ms, next {:.2} ms", ms_(t));
    }
}

/// The first real overlay frame of a fresh window at 125%, after each kind of warm-up: the
/// cost the first capture after start-up pays on every monitor.
/// `cargo test -p lawyerx --release overlay_first_frame -- --ignored --nocapture`
#[test]
#[ignore]
fn overlay_first_frame() {
    let gfx = Gfx::new().unwrap();
    let d = gfx.device(0);
    let mut painter = Painter::new(&d.device, &d.ctx).unwrap();
    let fonts = theme::Fonts::load();
    let scale = 1.25;
    let m = MonitorInfo { id: "M".into(), rect: Rect::new(0, 0, 2560, 1440), scale, primary: true, hdr: false, refresh_hz: 165.0 };
    let desktop = Bitmap::filled(2560, 1440, [0x8A, 0x5A, 0x2E, 255]);
    let input = |ppp: Option<f32>, events: Vec<egui::Event>| {
        let mut i = egui::RawInput { screen_rect: Some(ERect::from_min_size(pos2(0.0, 0.0), vec2(2560.0 / scale, 1440.0 / scale))), events, focused: true, ..Default::default() };
        if let Some(p) = ppp {
            i.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = Some(p);
        } else {
            i.screen_rect = None;
        }
        i
    };
    for mode in ["none", "text label, default input (before)", "overlay at the window's scale (after)"] {
        let mut first = Vec::new();
        let mut second = Vec::new();
        for _ in 0..8 {
            let ctx = egui::Context::default();
            theme::install(&ctx, &fonts, true);
            let mut surface = painter.create_offscreen(2560, 1440).unwrap();
            fn run(ctx: &egui::Context, painter: &mut Painter, raw: egui::RawInput, surface: &mut Surface, f: &mut dyn FnMut(&mut egui::Ui, &mut Gpu)) {
                let mut out = ctx.run_ui(raw, |ui| {
                    let mut gpu = Gpu { painter: &*painter, surface: &mut *surface };
                    f(ui, &mut gpu);
                });
                let prims = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
                painter.paint(surface, [0.0, 0.0, 0.0, 1.0], out.pixels_per_point, &prims, &mut out.textures_delta).unwrap();
            }
            match mode {
                "none" => {}
                "text label, default input (before)" => run(&ctx, &mut painter, input(None, vec![]), &mut surface, &mut |ui, _| {
                    let text = "X: Y: W: H: R: G: B: Hex: #0123456789ABCDEF -Press F1 to show hotkeys";
                    ui.painter().text(pos2(0.0, 0.0), egui::Align2::LEFT_TOP, text, egui::FontId::new(12.0, egui::FontFamily::Name(theme::FAMILY_INFO.into())), egui::Color32::WHITE);
                }),
                _ => run(&ctx, &mut painter, input(Some(scale), vec![]), &mut surface, &mut |ui, _| overlay::warm_up(ui, &m)),
            }
            let tex = painter.upload_bgra_pair(&mut surface, 2560, 1440, desktop.bgra()).ok().map(|[linear, nearest]| FrameTex { linear, nearest });
            let mut s = Session::new(vec![m.clone()], Point::new(1200, 700));
            s.pixel = Some((Point::new(1200, 700), [10, 20, 30, 255]));
            s.annot.enabled = true;
            s.set_opts(overlay::RegionOpts::default(), scale);
            let mut fx = overlay::Effects::default();
            for (k, times) in [&mut first, &mut second].into_iter().enumerate() {
                let at = pos2(960.0 + k as f32, 560.0);
                let t = std::time::Instant::now();
                run(&ctx, &mut painter, input(Some(scale), vec![egui::Event::PointerMoved(at)]), &mut surface, &mut |ui, _| overlay::draw(ui, &mut s, &m, tex, &mut fx));
                times.push(t.elapsed().as_secs_f64() * 1000.0);
            }
        }
        first.sort_by(|a, b| a.partial_cmp(b).unwrap());
        second.sort_by(|a, b| a.partial_cmp(b).unwrap());
        println!("warm-up {mode:<40} first overlay frame median {:6.2} ms (max {:6.2}), next {:5.2} ms", first[first.len() / 2], first[first.len() - 1], second[second.len() / 2]);
    }
}

/// Drawing one overlay frame at 2560x1440 (frozen screen, dim, magnifier, labels), warm.
/// `cargo test -p lawyerx --release overlay_frame_cost -- --ignored --nocapture`
#[test]
#[ignore]
fn overlay_frame_cost() {
    let (w, h) = (2560.0, 1440.0);
    let Some(mut rig) = Rig::new(w, h, true) else { return };
    let desktop = fake_window(2560, 1440, [0x30, 0x8C, 0xF2, 255]);
    let ms = vec![MonitorInfo { id: "M".into(), rect: Rect::new(0, 0, 2560, 1440), scale: 1.0, primary: true, hdr: false, refresh_hz: 165.0 }];
    let mut s = Session::new(ms.clone(), Point::new(900, 600));
    let m = ms[0].clone();
    let mut tex = None;
    let mut fx = overlay::Effects::default();
    let mut times = Vec::new();
    for i in 0..120 {
        let at = pos2(900.0 + (i % 40) as f32 * 3.0, 600.0);
        s.pixel = Some((Point::new(at.x as i32, at.y as i32), [200, 200, 200, 255]));
        let t = std::time::Instant::now();
        rig.frame(vec![egui::Event::PointerMoved(at)], |ui, gpu| {
            if tex.is_none() {
                tex = gpu.upload_pair(&desktop).map(|[linear, nearest]| FrameTex { linear, nearest });
            }
            overlay::draw(ui, &mut s, &m, tex, &mut fx);
        });
        if i >= 20 {
            times.push(t.elapsed().as_secs_f64() * 1000.0);
        }
    }
    times.sort_by(|a, b| a.partial_cmp(b).unwrap());
    println!("overlay frame 2560x1440 (CPU: interface, tessellation, draw calls): median {:.2} ms, p95 {:.2} ms", times[times.len() / 2], times[times.len() * 95 / 100]);
}

#[test]
#[ignore]
fn shots_beautify() {
    if let Some(dir) = std::env::var_os("LAWYERX_TEST_OUT") {
        let src = fake_window(900, 520, [0x30, 0x8C, 0xF2, 255]);
        let out = lx_core::beautify::beautify(&src, &settings().beautify_options());
        std::fs::write(std::path::Path::new(&dir).join("beautify.png"), lx_core::encode::png_bytes(&out, lx_core::encode::PngEffort::Fast).unwrap()).unwrap();
    }
}

#[test]
#[ignore]
fn shots_light_dialogs() {
    for d in [Dialog::ApplicationSettings, Dialog::TaskSettings, Dialog::History, Dialog::CustomUploaders] {
        let (w, h) = dialogs::size(d);
        let Some(mut rig) = Rig::new(w, h, false) else { return };
        let mut s = settings();
        let mut dl = Dialogs::new();
        rig.frame(vec![], |ui, gpu| dl.ui(d, ui, gpu, &mut s, false));
        dl.set_results(dialogs::HISTORY_SERIAL + 1, entries(), 7);
        if d == Dialog::TaskSettings {
            for events in click(pos2(60.0, 47.0)) {
                rig.frame(events, |ui, gpu| dl.ui(d, ui, gpu, &mut s, false));
            }
        }
        for _ in 0..3 {
            rig.frame(vec![], |ui, gpu| dl.ui(d, ui, gpu, &mut s, false));
        }
        rig.save(&format!("light-{d:?}.png").to_lowercase());
    }
}

#[test]
#[ignore]
fn shots_history_menu() {
    let d = Dialog::History;
    let (w, h) = dialogs::size(d);
    let Some(mut rig) = Rig::new(w, h, true) else { return };
    let mut s = settings();
    let mut dl = Dialogs::new();
    rig.frame(vec![], |ui, gpu| dl.ui(d, ui, gpu, &mut s, true));
    dl.set_results(dialogs::HISTORY_SERIAL + 1, entries(), 7);
    rig.frame(vec![], |ui, gpu| dl.ui(d, ui, gpu, &mut s, true));
    let at = pos2(300.0, 102.0);
    let right = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed, modifiers: egui::Modifiers::NONE };
    for events in [vec![egui::Event::PointerMoved(at)], vec![right(true)], vec![right(false)], vec![]].into_iter().chain(hover(pos2(330.0, 140.0))) {
        rig.frame(events, |ui, gpu| dl.ui(d, ui, gpu, &mut s, true));
    }
    rig.save("history-menu.png");
}

/// The shared settings window pieces (settingsui.rs) on a sample page: every kind of control,
/// a row, the override card, a greyed card, then the same with a search typed in.
#[test]
#[ignore]
fn shots_settings_controls() {
    use crate::settingsui::{NavItem, SettingsUi};
    let nav = vec![
        NavItem::new("task", "Task", "settings").with(vec![NavItem::new("notifications", "Notifications", "bell")]),
        NavItem::new("image", "Image", "image").with(vec![NavItem::new("effects", "Effects", "magic-wand"), NavItem::new("thumbnail", "Thumbnail", "image-thumbnailer")]),
        NavItem::new("capture", "Capture", "camera"),
    ];
    for dark in [true, false] {
        let Some(mut rig) = Rig::new(950.0, 720.0, dark) else { return };
        let sx = crate::sx::Sx::of(dark);
        let mut st = SettingsUi::new("capture");
        let (mut over, mut cursor, mut delay, mut fmt, mut name, mut fps) = (true, true, 0.0f64, 0usize, "%y-%mo-%d_%h-%mi".to_string(), 30i64);
        let mut draw = |st: &mut SettingsUi, ui: &mut egui::Ui| {
            st.show(ui, &sx, &nav, |id, p| {
                if id != "capture" {
                    p.card("Sample", |p| p.label(id));
                    return;
                }
                p.override_card(&mut over, "Override capture settings");
                p.card("Capture", |p| {
                    p.check("Show cursor in screenshots", &mut cursor);
                    p.row("Screenshot delay:", Some("Seconds to wait before capturing"), |p| p.number(&mut delay, 0.0, 10.0, 0.1, 1));
                    p.row("Image format:", None, |p| p.combo("fmt", &mut fmt, &["PNG", "JPEG", "GIF", "BMP", "TIFF", "WebP"], &[true, true, false, false, false, false]));
                    p.row("File name:", None, |p| p.text(&mut name));
                    p.hint("Use %y, %mo, %d for the date.");
                    p.check_soon("Capture with transparency", false);
                    p.line(|p| {
                        p.button("Open folder");
                        p.button("Test");
                    });
                });
                p.card_enabled(false, "Screen recording", |p| {
                    p.row("Frames per second:", None, |p| p.number_i(&mut fps, 1, 120, 1));
                    p.check("Show recording bar", &mut cursor);
                });
            });
        };
        for _ in 0..3 {
            rig.frame(vec![], |ui, _| draw(&mut st, ui));
        }
        rig.save(if dark { "settings-controls.png" } else { "light-settings-controls.png" });
        if dark {
            st.search = "format".into();
            for _ in 0..3 {
                rig.frame(vec![], |ui, _| draw(&mut st, ui));
            }
            rig.save("settings-search.png");
        }
    }
}

/// Task settings (taskwin.rs): the defaults on several pages, and one hotkey's Task page with
/// its override cards, in both themes.
#[test]
#[ignore]
fn shots_task_settings() {
    use crate::taskwin::TaskWin;
    let (w, h) = crate::taskwin::SIZE;
    for dark in [true, false] {
        let Some(mut rig) = Rig::new(w, h, dark) else { return };
        let mut s = settings();
        let pages: &[(Option<usize>, &'static str)] = if dark {
            &[(None, "general-notifications"), (None, "image"), (None, "capture"), (None, "capture-screen-recorder"), (None, "upload-file-naming"), (None, "advanced"), (Some(7), "task"), (Some(7), "capture"), (Some(0), "task")]
        } else {
            &[(None, "capture"), (Some(7), "task")]
        };
        for (row, page) in pages {
            let mut tw = TaskWin::new(*row);
            tw.ui.selected = page;
            for _ in 0..3 {
                rig.frame(vec![], |ui, _| tw.show(ui, &mut s, dark));
            }
            let row_name = row.map(|r| format!("-row{r}")).unwrap_or_default();
            rig.save(&format!("{}task-{page}{row_name}.png", if dark { "" } else { "light-" }));
        }
        // The Actions page with two actions, then its editor open.
        s.task_mut().set("ExternalPrograms", serde_json::json!([
            { "IsActive": true, "Name": "Paint", "Path": "%windir%\\system32\\mspaint.exe", "Args": "\"$input\"" },
            { "IsActive": false, "Name": "Optimise PNG", "Path": "C:\\Tools\\oxipng.exe", "Args": "-o 4 \"$input\"", "Extensions": "png", "HiddenWindow": true }
        ]));
        let mut tw = TaskWin::new(None);
        tw.ui.selected = "actions";
        tw.actions.selected = Some(1);
        for _ in 0..3 {
            rig.frame(vec![], |ui, _| tw.show(ui, &mut s, dark));
        }
        rig.save(&format!("{}task-actions.png", if dark { "" } else { "light-" }));
        tw.actions.add();
        for _ in 0..3 {
            rig.frame(vec![], |ui, _| tw.show(ui, &mut s, dark));
        }
        rig.save(&format!("{}task-action-editor.png", if dark { "" } else { "light-" }));
        // The Notification buttons editor.
        let mut tw = TaskWin::new(None);
        tw.ui.selected = "general-notifications";
        tw.notif.open(s.task_doc());
        for _ in 0..3 {
            rig.frame(vec![], |ui, _| tw.show(ui, &mut s, dark));
        }
        rig.save(&format!("{}task-notification-buttons.png", if dark { "" } else { "light-" }));
        // Customize toolbar (image editor).
        let mut tw = TaskWin::new(None);
        tw.ui.selected = "tools-image-editor";
        tw.toolbar = Some(crate::tbcustom::Dialog::open(s.task_doc(), false));
        for _ in 0..3 {
            rig.frame(vec![], |ui, _| tw.show(ui, &mut s, dark));
        }
        rig.save(&format!("{}task-customize-toolbar.png", if dark { "" } else { "light-" }));
    }
}

/// Application settings (appwin.rs) on its pages, dark, and one page light.
#[test]
#[ignore]
fn shots_app_settings() {
    use crate::appwin::AppWin;
    let (w, h) = crate::appwin::SIZE;
    for dark in [true, false] {
        let Some(mut rig) = Rig::new(w, h, dark) else { return };
        let mut s = settings();
        let pages: &[&'static str] = if dark { &["general", "theme", "integration", "paths", "main-window", "history", "advanced"] } else { &["general"] };
        for page in pages {
            let mut aw = AppWin::new();
            aw.ui.selected = page;
            for _ in 0..3 {
                rig.frame(vec![], |ui, _| aw.show(ui, &mut s, dark));
            }
            rig.save(&format!("{}app-{page}.png", if dark { "" } else { "light-" }));
        }
    }
    // The clipboard formats page, its editor, and the status line over the Settings page.
    let Some(mut rig) = Rig::new(w, h, true) else { return };
    let mut s = settings();
    let mut aw = AppWin::new();
    aw.ui.selected = "clipboard-formats";
    for _ in 0..3 {
        rig.frame(vec![], |ui, _| aw.show(ui, &mut s, true));
    }
    rig.save("app-clipboard-formats.png");
    aw.clip.add();
    for _ in 0..3 {
        rig.frame(vec![], |ui, _| aw.show(ui, &mut s, true));
    }
    rig.save("app-clipboard-format-editor.png");
    aw.clip.edit = None;
    aw.ui.selected = "settings";
    aw.ui.status = Some((r"Backup exported to C:\Users\me\Documents\LawyerX-1.0.0-pc-backup.sxb".into(), false));
    for _ in 0..3 {
        rig.frame(vec![], |ui, _| aw.show(ui, &mut s, true));
    }
    rig.save("app-settings-status.png");
    // Compact spacing, with the menus preview and the tool menus preview.
    let mut s = settings();
    s.app_mut().set("ThemeOptions.CompactMode", true);
    crate::spacing::apply(s.app_doc());
    for preview in [1usize, 2] {
        let mut aw = AppWin::new();
        aw.ui.selected = "theme";
        aw.spacing_preview = preview;
        for _ in 0..3 {
            rig.frame(vec![], |ui, _| aw.show(ui, &mut s, true));
        }
        rig.save(&format!("app-theme-compact-{preview}.png"));
    }
    s.app_mut().set("ThemeOptions.CompactMode", false);
    crate::spacing::apply(s.app_doc());
    // A pink accent, both themes.
    crate::accent::apply([0xEC, 0x48, 0x99]);
    for dark in [true, false] {
        let Some(mut rig) = Rig::new(w, h, dark) else { return };
        let mut aw = AppWin::new();
        aw.ui.selected = "theme";
        for _ in 0..3 {
            rig.frame(vec![], |ui, _| aw.show(ui, &mut s, dark));
        }
        rig.save(&format!("{}app-theme-pink.png", if dark { "" } else { "light-" }));
    }
    crate::accent::apply(crate::accent::DEFAULT);
}

/// How long the region overlay takes to draw one frame of one monitor: building the shapes,
/// tessellating them, and painting (2560 x 1440, a large hovered window, the screen
/// crosshair, the magnifier, three picked areas).
#[test]
#[ignore]
fn bench_overlay_draw() {
    let (w, h) = (2560.0, 1440.0);
    let Some(mut rig) = Rig::new(w, h, true) else { return };
    let ms = vec![MonitorInfo { id: "M".into(), rect: Rect::new(0, 0, 2560, 1440), scale: 1.0, primary: true, hdr: false, refresh_hz: 60.0 }];
    let desktop = Bitmap::filled(2560, 1440, [0x8A, 0x5A, 0x2E, 255]);
    let mut tex = None;
    for (label, multi) in [("hover", false), ("multi-region", true)] {
        let mut s = Session::new(ms.clone(), Point::new(1200, 700));
        s.set_snaps(vec![lx_platform::os::wins::SnapRect { rect: Rect::new(40, 30, 2480, 1380), hwnd: 1, window: true }]);
        s.set_opts(overlay::RegionOpts { screen_crosshair: true, multi_region: multi, ..Default::default() }, 1.0);
        let m = ms[0].clone();
        let mut fx = overlay::Effects::default();
        let mv = |x: f32, y: f32| egui::Event::PointerMoved(pos2(x, y));
        let button = |x: f32, y: f32, down| egui::Event::PointerButton { pos: pos2(x, y), button: egui::PointerButton::Primary, pressed: down, modifiers: egui::Modifiers::NONE };
        if multi {
            for (a, b) in [((100.0, 100.0), (900.0, 600.0)), ((1000.0, 200.0), (2000.0, 1200.0)), ((300.0, 800.0), (800.0, 1300.0))] {
                for ev in [vec![mv(a.0, a.1)], vec![button(a.0, a.1, true)], vec![mv(b.0, b.1)], vec![button(b.0, b.1, false)]] {
                    rig.frame(ev, |ui, gpu| {
                        if tex.is_none() {
                            tex = gpu.upload_pair(&desktop).map(|[linear, nearest]| FrameTex { linear, nearest });
                        }
                        overlay::draw(ui, &mut s, &m, tex, &mut fx);
                    });
                }
            }
        }
        let n = 300;
        let mut times = Vec::with_capacity(n);
        for i in 0..n {
            let x = 1100.0 + (i % 50) as f32 * 3.0;
            let t = std::time::Instant::now();
            rig.frame(vec![mv(x, 700.0)], |ui, gpu| {
                if tex.is_none() {
                    tex = gpu.upload_pair(&desktop).map(|[linear, nearest]| FrameTex { linear, nearest });
                }
                overlay::draw(ui, &mut s, &m, tex, &mut fx);
            });
            times.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        times.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let mean = times.iter().sum::<f64>() / n as f64;
        eprintln!("overlay draw ({label}): mean {mean:.3} ms, median {:.3} ms, p95 {:.3} ms, max {:.3} ms", times[n / 2], times[n * 95 / 100], times[n - 1]);
    }
}

/// The editor's shapes in ShareX's styles: filled and dashed boxes, the five arrow heads,
/// smoothed freehand with a head, outlined text and steps.
#[test]
#[ignore]
fn shots_editor_shapes() {
    use crate::editor::Editor;
    use lx_core::annotate::{ArrowHead, Dash, Pt, Shape, Style};
    let Some(mut rig) = Rig::new(1280.0, 720.0, true) else { return };
    let mut ed = Editor::new(std::sync::Arc::new(Bitmap::filled(1000, 560, [0xF4, 0xF4, 0xF4, 255])), "test".into(), true);
    let base = Style::default();
    let d = &mut ed.doc;
    d.add(Shape::Rect { a: Pt::new(40.0, 40.0), b: Pt::new(220.0, 160.0) }, Style { fill: [0x30, 0x8C, 0xF2, 0x80], ..base });
    d.add(Shape::Rect { a: Pt::new(260.0, 40.0), b: Pt::new(440.0, 160.0) }, Style { dash: Dash::Dash, radius: 15.0, ..base });
    d.add(Shape::Ellipse { a: Pt::new(480.0, 40.0), b: Pt::new(660.0, 160.0) }, Style { dash: Dash::DashDot, width: 6.0, ..base });
    d.add(Shape::Line { from: Pt::new(700.0, 60.0), to: Pt::new(960.0, 140.0) }, Style { dash: Dash::Dot, width: 6.0, ..base });
    for (k, head) in ArrowHead::ALL.iter().enumerate() {
        let y = 220.0 + k as f32 * 50.0;
        d.add(Shape::Arrow { from: Pt::new(40.0, y), to: Pt::new(300.0, y) }, Style { arrow: *head, ..base });
    }
    let wave: Vec<Pt> = (0..60).map(|i| Pt::new(360.0 + i as f32 * 5.0, 260.0 + (i as f32 * 0.25).sin() * 40.0)).collect();
    d.add(Shape::Pen { points: wave }, Style { freehand_arrow: true, ..base });
    d.add(Shape::Text { at: Pt::new(360.0, 360.0), text: "Outlined text".into() }, Style { width: 8.0, size: 48.0, ..base });
    let step = Style { rgb: [0, 0, 0], alpha: 0, size: 30.0, fill: [0xF2, 0x3C, 0x3C, 255], ..base };
    d.add(Shape::Step { at: Pt::new(760.0, 260.0), number: 1 }, step);
    d.add(Shape::Step { at: Pt::new(840.0, 260.0), number: 12 }, step);
    d.add(Shape::Rect { a: Pt::new(720.0, 340.0), b: Pt::new(940.0, 460.0) }, Style { shadow: true, fill: [255, 255, 255, 255], ..base });
    for _ in 0..3 {
        rig.frame(vec![], |ui, gpu| ed.ui(ui, gpu));
    }
    rig.save("editor-shapes-sharex.png");
}

/// ShareX's History window with a few items, one selected, and its right-click menu.
#[test]
#[ignore]
fn shots_history_window() {
    use crate::historywin::HistoryWin;
    let Some(mut rig) = Rig::new(1300.0, 700.0, true) else { return };
    let mut s = settings();
    let mut w = HistoryWin::new();
    let now = 1_764_800_000_000i64;
    let items: Vec<Entry> = (0..40)
        .map(|i| Entry {
            id: 100 - i,
            created_ms: now - i * 3_600_000,
            kind: if i % 7 == 3 { MediaKind::Video } else { MediaKind::Image },
            path: Some(format!(r"C:\Users\me\Documents\LawyerX\Screenshots\2026-12\Code_{i:02}.png")),
            width: 1920,
            height: 1080,
            bytes: 123_456,
            app: "Code.exe".into(),
            title: format!("Window {i}"),
            text: String::new(),
            url: (i % 3 == 0).then(|| format!("https://i.example.com/{i}.png")),
            tags: if i % 5 == 1 { vec!["Favorite".into()] } else { vec![] },
            pinned: false,
        })
        .collect();
    w.set_items(items);
    for _ in 0..3 {
        rig.frame(vec![], |ui, gpu| w.show(ui, gpu, &mut s, true));
    }
    rig.save("history.png");
    let right = |down| egui::Event::PointerButton { pos: pos2(300.0, 220.0), button: egui::PointerButton::Secondary, pressed: down, modifiers: egui::Modifiers::NONE };
    for events in [vec![egui::Event::PointerMoved(pos2(300.0, 220.0))], vec![right(true)], vec![right(false)], vec![], vec![]] {
        rig.frame(events, |ui, gpu| w.show(ui, gpu, &mut s, true));
    }
    rig.save("history-menu.png");
}

/// ShareX's Image history window: thumbnail cards, a favorite, a video, a selection, the menu
/// and the settings dialog.
#[test]
#[ignore]
fn shots_image_history_window() {
    use crate::historywin::{HistRequest, HistoryWin};
    let Some(mut rig) = Rig::new(1100.0, 720.0, true) else { return };
    let mut s = settings();
    let mut w = HistoryWin::new_images();
    let now = 1_764_800_000_000i64;
    let items: Vec<Entry> = (0..60)
        .map(|i| Entry {
            id: 200 - i,
            created_ms: now - i * 3_600_000,
            kind: if i % 7 == 3 { MediaKind::Video } else { MediaKind::Image },
            path: Some(if i % 7 == 3 { format!(r"C:\Users\me\Videos\LawyerX\Recording_{i:02}.mp4") } else { format!(r"C:\Users\me\Documents\LawyerX\Screenshots\2026-12\Code_{i:02}.png") }),
            width: 1920,
            height: 1080,
            bytes: 123_456,
            app: "Code.exe".into(),
            title: format!("Window {i}"),
            text: String::new(),
            url: None,
            tags: if i % 5 == 1 { vec!["Favorite".into()] } else { vec![] },
            pinned: false,
        })
        .collect();
    w.set_items(items);
    let feed = |w: &mut HistoryWin| {
        let ids: Vec<i64> = w.requests.drain(..).filter_map(|r| if let HistRequest::Thumbnail(id) = r { Some(id) } else { None }).collect();
        for id in ids {
            // Leave one card loading.
            if id == 196 {
                continue;
            }
            let shade = (id * 37 % 200) as u8;
            w.set_thumbnail(id, Some(fake_window(480, 270, [shade, 0x60, 0xC0 - shade / 2, 255])));
        }
    };
    for _ in 0..4 {
        rig.frame(vec![], |ui, gpu| w.show(ui, gpu, &mut s, true));
        feed(&mut w);
    }
    // Select a card with a press (and keep the pointer down so it does not open).
    let at = pos2(400.0, 200.0);
    let press = |down| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: down, modifiers: egui::Modifiers::NONE };
    for events in [vec![egui::Event::PointerMoved(at)], vec![press(true)], vec![]] {
        rig.frame(events, |ui, gpu| w.show(ui, gpu, &mut s, true));
        feed(&mut w);
    }
    rig.save("image-history.png");
    assert!(!w.requests.iter().any(|r| matches!(r, HistRequest::OpenPath(_))));
    let right = |down| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed: down, modifiers: egui::Modifiers::NONE };
    for events in [vec![press(false), egui::Event::PointerMoved(at)], vec![right(true)], vec![right(false)], vec![], vec![]] {
        rig.frame(events, |ui, gpu| w.show(ui, gpu, &mut s, true));
        feed(&mut w);
    }
    rig.save("image-history-menu.png");
    let esc = egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    rig.frame(vec![esc], |ui, gpu| w.show(ui, gpu, &mut s, true));
    w.open_settings(&s);
    for events in [vec![], vec![], vec![]] {
        rig.frame(events, |ui, gpu| w.show(ui, gpu, &mut s, true));
        feed(&mut w);
    }
    rig.save("image-history-settings.png");
}

/// ShareX's Debug log window with a few lines, then its upload warning.
#[test]
#[ignore]
fn shots_debug_log_window() {
    let Some(mut rig) = Rig::new(850.0, 600.0, true) else { return };
    for l in ["LawyerX 0.1.0 started", "Settings loaded in 3 ms", "Hotkeys registered: 12", "Region capture: 2560x1440 at 0,0", r"Saved C:\Users\me\Pictures\LawyerX\2026-12\Code_01.png", "Upload done: https://i.example.com/abc.png"] {
        crate::logger::push_for_test(l);
    }
    let mut w = crate::debuglog::DebugLogWin::default();
    for _ in 0..3 {
        rig.frame(vec![], |ui, _| w.show(ui, true));
    }
    rig.save("debug-log.png");
    w.ask_upload();
    for _ in 0..2 {
        rig.frame(vec![], |ui, _| w.show(ui, true));
    }
    rig.save("debug-log-upload.png");
}

/// ShareX's About window, then its clicker game with the store open.
#[test]
#[ignore]
fn shots_about_window() {
    let Some(mut rig) = Rig::new(920.0, 540.0, true) else { return };
    let mut w = crate::about::AboutWin::default();
    for _ in 0..3 {
        rig.frame(vec![], |ui, _| w.show(ui, true));
    }
    rig.save("about.png");
    w.click_for_test(140);
    // A real press on the logo too, for the effects.
    let at = pos2(150.0, 150.0);
    let press = |down| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: down, modifiers: egui::Modifiers::NONE };
    for events in [vec![egui::Event::PointerMoved(at)], vec![press(true)], vec![press(false)], vec![], vec![]] {
        rig.frame(events, |ui, _| w.show(ui, true));
    }
    rig.save("about-clicker.png");
}

/// ShareX's Hash checker: a match, two files that differ, and a check under way.
#[test]
#[ignore]
fn shots_hash_checker() {
    for (name, compare, working, dark) in [("hash-checker.png", false, false, true), ("hash-checker-compare.png", true, false, true), ("hash-checker-working.png", false, true, true), ("hash-checker-light.png", true, false, false)] {
        let h = crate::hashcheck::height(compare);
        let Some(mut rig) = Rig::new(700.0, h, dark) else { return };
        let mut w = crate::hashcheck::HashWin::sample(compare, working);
        let mut out = crate::tools::Out::default();
        for _ in 0..3 {
            rig.frame(vec![], |ui, _| w.show(ui, dark, &mut out));
        }
        rig.save(name);
    }
}

/// ShareX's Directory indexer: before a folder, a text index, and an HTML one.
#[test]
#[ignore]
fn shots_directory_indexer() {
    use lx_core::indexer::{FileEntry, Folder, Output, Settings as Opts};
    let mut root = Folder::new(r"C:\Users\me\Documents\Projects");
    root.files = vec![FileEntry { name: "notes.md".into(), len: 4_210 }, FileEntry { name: "todo.txt".into(), len: 312 }];
    let mut app = Folder::new(r"C:\Users\me\Documents\Projects\app");
    app.files = (1..=14).map(|i| FileEntry { name: format!("module_{i:02}.rs"), len: 1_000 * i }).collect();
    root.folders = vec![app, Folder::new(r"C:\Users\me\Documents\Projects\assets")];
    root.update();
    let footer = lx_core::indexer::Footer { product: "LawyerX".into(), when: "2026-12-03 at 10:00:00 UTC".into() };
    let text = lx_core::indexer::text(&root, &Opts::default(), &footer);
    let mut s = settings();
    for (name, output, source) in [("dir-indexer-empty.png", Output::Html, String::new()), ("dir-indexer-text.png", Output::Txt, text), ("dir-indexer-html.png", Output::Html, "<html></html>".to_string())] {
        let Some(mut rig) = Rig::new(980.0, 680.0, true) else { return };
        let mut w = crate::dirindex::DirIndexWin::sample(output, &source);
        let mut out = crate::tools::Out::default();
        for _ in 0..3 {
            rig.frame(vec![], |ui, _| w.show(ui, &mut s, true, &mut out));
        }
        rig.save(name);
    }
}

/// ShareX's Clipboard viewer with made-up formats: text, an image, raw bytes, an empty one.
#[test]
#[ignore]
fn shots_clipboard_viewer() {
    use lx_platform::os::tools::ClipValue;
    let formats = || {
        vec![
            ("UnicodeText".to_string(), ClipValue::Text("fn main() {\r\n    println!(\"Hello from the clipboard\");\r\n}\r\n".into())),
            ("PNG".to_string(), ClipValue::Image(fake_window(640, 400, [0x09, 0xAA, 0xFF, 255]))),
            ("HTML Format".to_string(), ClipValue::Bytes(b"Version:0.9\r\nStartHTML:00000097".to_vec())),
            ("CF_LOCALE".to_string(), ClipValue::Empty),
            ("Format17".to_string(), ClipValue::Image(fake_window(320, 200, [0xF2, 0x3C, 0x3C, 255]))),
        ]
    };
    for (name, pick, dark) in [("clipboard-viewer-text.png", 0usize, true), ("clipboard-viewer-image.png", 1, true), ("clipboard-viewer-bytes.png", 2, false), ("clipboard-viewer-none.png", 3, true)] {
        let Some(mut rig) = Rig::new(900.0, 580.0, dark) else { return };
        let mut w = crate::clipview::ClipViewWin::with(formats());
        let item = pos2(16.0 + 13.0 + 20.0, 16.0 + 13.0 + 20.0 + 10.0 + 34.0 * pick as f32 + 17.0);
        let mut steps = click(item);
        steps.push(vec![]);
        for ev in steps {
            rig.frame(ev, |ui, _| w.show(ui, dark));
        }
        rig.save(name);
    }
}

/// ShareX's Monitor test: each mode with its panel, and the colour flyout.
#[test]
#[ignore]
fn shots_monitor_test() {
    use crate::monitortest::{Mode, MonitorTestWin};
    for (name, mode, click_at) in [("monitor-test-gray.png", Mode::Grayscale, None), ("monitor-test-rgb.png", Mode::Rgb, Some(pos2(700.0, 159.0))), ("monitor-test-gradient.png", Mode::Gradient, None), ("monitor-test-pattern.png", Mode::Pattern, None), ("monitor-test-motion.png", Mode::Motion, None)] {
        let Some(mut rig) = Rig::new(1280.0, 720.0, true) else { return };
        let mut w = MonitorTestWin::sample(mode);
        let mut out = crate::tools::Out::default();
        let mut steps = vec![vec![], vec![]];
        if let Some(at) = click_at {
            steps.extend(click(at));
        }
        for ev in steps {
            rig.frame(ev, |ui, _| w.show(ui, true, &mut out));
        }
        rig.save(name);
    }
}

/// ShareX's Network monitor with a made-up hour: latency, two drops, the events.
#[test]
#[ignore]
fn shots_network_monitor() {
    use lx_core::netmon::{Event, Sample};
    let now = crate::clock::Local::now().timestamp_millis();
    let samples: Vec<Sample> = (0..150)
        .map(|i| {
            let at = now - (150 - i) * 2000;
            let down = (40..44).contains(&i) || (110..112).contains(&i);
            Sample { at_ms: at, success: !down, latency: (!down).then_some(12.0 + ((i * 7) % 23) as f64 + if i % 31 == 0 { 40.0 } else { 0.0 }) }
        })
        .collect();
    let events = vec![
        Event { at_ms: now - 38 * 2000, connected: true },
        Event { at_ms: now - 40 * 2000, connected: false },
        Event { at_ms: now - 106 * 2000, connected: true },
        Event { at_ms: now - 110 * 2000, connected: false },
        Event { at_ms: now - 150 * 2000, connected: true },
    ];
    for (name, dark, empty) in [("network-monitor.png", true, false), ("network-monitor-light.png", false, false), ("network-monitor-empty.png", true, true)] {
        let Some(mut rig) = Rig::new(1080.0, 760.0, dark) else { return };
        let mut w = if empty { crate::netmon::NetMonWin::sample(vec![], vec![], None) } else { crate::netmon::NetMonWin::sample(samples.clone(), events.clone(), Some(true)) };
        let mut out = crate::tools::Out::default();
        for _ in 0..3 {
            rig.frame(vec![], |ui, _| w.show(ui, dark, &mut out));
        }
        rig.save(name);
    }
}

/// ShareX's screen recorder setup bar: icons only, with labels, the Options panel and the
/// start delay menu.
#[test]
#[ignore]
fn shots_record_setup_bar() {
    use crate::recsetup::{Draft, RecSetup};
    let doc = crate::tasksettings::TaskDoc::default();
    let shoot = |name: &str, labels: bool, options: Option<usize>, delay: bool| {
        let mut d = Draft::of(&doc);
        d.labels = labels;
        d.start_delay_on = delay;
        let mut bar = RecSetup::new(d, false);
        bar.open_for_test(options, delay);
        // Measure, then draw at the measured size.
        let Some(mut rig) = Rig::new(900.0, 500.0, true) else { return };
        rig.frame(vec![], |ui, _| {
            bar.ui(ui, true);
        });
        let (w, h) = bar.want;
        let Some(mut rig) = Rig::new(w, h, true) else { return };
        for _ in 0..2 {
            rig.frame(vec![], |ui, _| {
                bar.ui(ui, true);
            });
        }
        rig.save(name);
    };
    shoot("record-bar.png", false, None, false);
    shoot("record-bar-labels.png", true, None, false);
    shoot("record-bar-options.png", false, Some(0), false);
    shoot("record-bar-delay.png", false, None, true);
}

/// ShareX's screen recording window: the toolbar recording, paused with labels, waiting
/// without the timer, the abort question, and a frame side.
#[test]
#[ignore]
fn shots_recording_window() {
    use crate::recbar::{self, Status, View};
    let shoot = |name: &str, v: View| {
        let w = recbar::width(v.show_timer, v.labels, v.confirm);
        let Some(mut rig) = Rig::new(w, recbar::HEIGHT, true) else { return };
        for _ in 0..2 {
            rig.frame(vec![], |ui, _| {
                recbar::ui(ui, &v);
            });
        }
        rig.save(name);
    };
    let base = View { status: Status::Recording, timer: std::time::Duration::from_millis(75_430), show_timer: true, labels: false, confirm: false, dark: true };
    shoot("recording-bar.png", View { ..base });
    shoot("recording-bar-paused-labels.png", View { status: Status::Paused, labels: true, ..base });
    shoot("recording-bar-waiting.png", View { status: Status::Waiting, timer: std::time::Duration::from_millis(2_400), ..base });
    shoot("recording-bar-confirm.png", View { confirm: true, ..base });
    let Some(mut rig) = Rig::new(200.0, 4.0, true) else { return };
    rig.frame(vec![], |ui, _| recbar::paint_frame(ui, lx_core::Rect::new(0, 0, 200, 4), lx_core::Point::new(0, 0), recbar::RED));
    rig.save("recording-frame.png");
}

/// ShareX's Auto capture window, ready and running.
#[test]
#[ignore]
fn shots_auto_capture_window() {
    use crate::autocapture::{AutoCaptureWin, Running};
    let mut s = settings();
    s.app_mut().set("AutoCaptureRegion", "100, 200, 1280, 720");
    let mut w = AutoCaptureWin::default();
    let desktop = Rect::new(0, 0, 2560, 1440);
    let Some(mut rig) = Rig::new(460.0, 430.0, true) else { return };
    for _ in 0..2 {
        rig.frame(vec![], |ui, _| w.show(ui, &mut s, None, 0, desktop, true));
    }
    rig.save("auto-capture.png");
    let run = Running { delay: std::time::Duration::from_secs(60), left: std::time::Duration::from_secs(42) };
    for _ in 0..2 {
        rig.frame(vec![], |ui, _| w.show(ui, &mut s, Some(run), 7, desktop, true));
    }
    rig.save("auto-capture-running.png");
}

/// ShareX's After capture window for a capture (goal Copy image), then with Copy URL.
#[test]
#[ignore]
fn shots_after_capture_window() {
    use crate::aftercapture::AfterWin;
    let bitmap = std::sync::Arc::new(fake_window(1280, 720, [0x30, 0x8C, 0xF2, 255]));
    let flags: Vec<String> = ["CopyImageToClipboard", "SaveImageToFile"].iter().map(|s| s.to_string()).collect();
    let mut w = AfterWin::new(Some(bitmap.clone()), false, flags, vec!["CopyURLToClipboard".into()], vec!["Imgur".into()], Some("Imgur"), "LawyerX_2026-12-03_14-02-11".into());
    let Some(mut rig) = Rig::new(1040.0, 680.0, true) else { return };
    for _ in 0..3 {
        rig.frame(vec![], |ui, gpu| {
            if w.tex.is_none() {
                w.tex = gpu.upload(&bitmap.thumbnail(1600, 1200), false);
            }
            w.ui(ui, true);
        });
    }
    rig.save("after-capture.png");
    // Pick Copy URL (the fifth goal).
    let at = pos2(18.0 + 4.0 + 8.0 + 40.0, 64.0 + 14.0 + 4.0 + 6.0 + 20.0 + 36.0 + 10.0 + 4.0 * 44.0 + 13.0);
    for events in click(at) {
        rig.frame(events, |ui, _| w.ui(ui, true));
    }
    rig.frame(vec![], |ui, _| w.ui(ui, true));
    rig.save("after-capture-url.png");
}


/// A pinned image at 100% with the toolbar (pointer over it), then at 150% minimised and with
/// no border; the Pin to screen options and the Pin to screen window, with an error.
#[test]
#[ignore]
fn shots_pin_windows() {
    use crate::pin::{Pin, PinOptions};
    use crate::pipeline::Capture;
    let mut b = Bitmap::new(420, 260);
    for y in 0..260u32 {
        for x in 0..420u32 {
            b.set_pixel(x, y, [(x * 255 / 420) as u8, (y * 255 / 260) as u8, 160, 255]);
        }
    }
    let capture = Capture { bitmap: std::sync::Arc::new(b), rect: Rect::new(0, 0, 420, 260), app: String::new(), title: String::new() };
    let mut pin = Pin::new(capture, PinOptions::default(), None);
    let (w, h) = pin.window_px(1.0);
    let Some(mut rig) = Rig::new(w as f32, h as f32, true) else { return };
    for ev in hover(pos2(200.0, 150.0)) {
        rig.frame(ev, |ui, gpu| {
            pin.ui(ui, gpu, true);
        });
    }
    rig.save("pin.png");

    pin.toggle_minimized();
    let (w, h) = pin.window_px(1.0);
    let Some(mut rig) = Rig::new(w as f32, h as f32, true) else { return };
    for _ in 0..2 {
        rig.frame(vec![], |ui, gpu| {
            pin.ui(ui, gpu, true);
        });
    }
    rig.save("pin-minimized.png");

    let mut opts = crate::pinopts::PinOptsWin::new(PinOptions::default());
    let Some(mut rig) = Rig::new(crate::pinopts::SIZE.0, crate::pinopts::SIZE.1, true) else { return };
    for _ in 0..2 {
        rig.frame(vec![], |ui, _| opts.show(ui, true));
    }
    rig.save("pin-options.png");
    let Some(mut rig) = Rig::new(crate::pinopts::SIZE.0, crate::pinopts::SIZE.1, false) else { return };
    for _ in 0..2 {
        rig.frame(vec![], |ui, _| opts.show(ui, false));
    }
    rig.save("pin-options-light.png");

    let mut start = crate::pinstart::PinStartWin::default();
    let (sw, sh) = dialogs::size(Dialog::PinToScreen);
    let Some(mut rig) = Rig::new(sw, sh, true) else { return };
    for ev in hover(pos2(100.0, 140.0)) {
        rig.frame(ev, |ui, _| start.show(ui, true));
    }
    rig.save("pin-start.png");
    start.error = crate::pinstart::NO_REGION.into();
    let h = start.height(&rig.ctx);
    let Some(mut rig) = Rig::new(sw, h, true) else { return };
    for _ in 0..2 {
        rig.frame(vec![], |ui, _| start.show(ui, true));
    }
    rig.save("pin-start-error.png");
}

/// The Measure window over a made-up screen: a kept line, a snapped box and the hover line.
#[test]
#[ignore]
fn shots_ruler_window() {
    use crate::ruler::Session;
    let (w, h) = (900u32, 560u32);
    let mut b = Bitmap::filled(w, h, [0xF3, 0xF3, 0xF3, 255]);
    let mut fill = |r: Rect, c: [u8; 4]| {
        for y in r.y..r.y + r.h {
            for x in r.x..r.x + r.w {
                b.set_pixel(x as u32, y as u32, c);
            }
        }
    };
    fill(Rect::new(0, 0, 900, 48), [0x30, 0x30, 0x30, 255]);
    fill(Rect::new(60, 110, 340, 200), [0xE0, 0x9A, 0x3B, 255]);
    fill(Rect::new(480, 140, 300, 120), [0x55, 0x99, 0x22, 255]);
    fill(Rect::new(500, 330, 180, 40), [0xFF, 0xFF, 0xFF, 255]);
    let mut s = Session::new(Rect::new(0, 0, w as i32, h as i32), &b, vec![Rect::new(0, 0, w as i32, h as i32)]);
    s.ruler.press_left(lx_core::Point::new(200, 200));
    s.ruler.release_left(lx_core::Point::new(200, 200));
    s.ruler.press_left(lx_core::Point::new(470, 120));
    s.ruler.pointer_moved(lx_core::Point::new(800, 280));
    s.ruler.release_left(lx_core::Point::new(800, 280));
    s.ruler.set_axis(crate::ruler::Axis::Vertical);
    let Some(mut rig) = Rig::new(w as f32, h as f32, true) else { return };
    for ev in hover(pos2(590.0, 200.0)) {
        rig.frame(ev, |ui, gpu| {
            s.ui(0, ui, gpu, true);
        });
    }
    rig.save("ruler.png");
}

/// The Background remover: empty (no models, the guide button lit), then an image with its
/// result half compared, and the notification.
#[test]
#[ignore]
fn shots_background_remover_window() {
    use crate::bgremove::BgRemoverWin;
    let dir = std::env::temp_dir().join(format!("lx-bg-shot-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut s = settings();
    let mut w = BgRemoverWin::new(dir.clone());
    let (sw, sh) = crate::bgremove::SIZE;
    let Some(mut rig) = Rig::new(sw, sh, true) else { return };
    for _ in 0..2 {
        rig.frame(vec![], |ui, gpu| w.show(ui, gpu, &mut s, true));
    }
    rig.save("bg-remover.png");
    std::fs::write(dir.join("u2netp.onnx"), vec![0u8; 4_574_861]).unwrap();
    let mut w = BgRemoverWin::new(dir.clone());
    let mut src = Bitmap::filled(640, 420, [0x40, 0x90, 0x30, 255]);
    let mut out = Bitmap::filled(640, 420, [0, 0, 0, 0]);
    for y in 0..420u32 {
        for x in 0..640u32 {
            let (dx, dy) = (x as f32 - 320.0, y as f32 - 210.0);
            if dx * dx / 160.0f32.powi(2) + dy * dy / 150.0f32.powi(2) < 1.0 {
                src.set_pixel(x, y, [0x30, 0x60, 0xE0, 255]);
                out.set_pixel(x, y, [0x30, 0x60, 0xE0, 255]);
            }
        }
    }
    w.set_images(r"C:\Users\me\Pictures\photo.jpg", src, Some(out), 0.45);
    w.notify_for_test("Background removed in 412 ms.");
    let Some(mut rig) = Rig::new(sw, sh, true) else { return };
    for _ in 0..2 {
        rig.frame(vec![], |ui, gpu| w.show(ui, gpu, &mut s, true));
    }
    rig.save("bg-remover-result.png");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The Scrolling capture window: ready, with a stitched result, and its options.
#[test]
#[ignore]
fn shots_scrolling_capture_window() {
    use crate::scrollwin::{ScrollOpts, ScrollWin, Status};
    let (w, h) = crate::scrollwin::SIZE;
    let mut win = ScrollWin::default();
    let opts = ScrollOpts::default();
    let Some(mut rig) = Rig::new(w, h, true) else { return };
    for _ in 0..2 {
        rig.frame(vec![], |ui, gpu| win.show(ui, gpu, &opts, true));
    }
    rig.save("scrolling-capture.png");
    let mut page = Bitmap::filled(700, 2400, [0xFA, 0xFA, 0xFA, 255]);
    for y in (40..2400u32).step_by(60) {
        for x in 40..660u32 {
            for k in 0..14 {
                page.set_pixel(x, y + k, if x < 300 { [0x30, 0x30, 0x30, 255] } else { [0xC0, 0xC0, 0xC0, 255] });
            }
        }
    }
    win.set_result(std::sync::Arc::new(page));
    win.status = Some(Status::Done(lx_core::scrollstitch::Status::Successful));
    let Some(mut rig) = Rig::new(w, h, true) else { return };
    for _ in 0..2 {
        rig.frame(vec![], |ui, gpu| win.show(ui, gpu, &opts, true));
    }
    rig.save("scrolling-capture-result.png");
    win.open_options(opts.clone());
    for _ in 0..2 {
        rig.frame(vec![], |ui, gpu| win.show(ui, gpu, &opts, true));
    }
    rig.save("scrolling-capture-options.png");
}
/// ShareX's Actions toolbar (default list) and its editor.
#[test]
#[ignore]
fn shots_actions_toolbar() {
    use crate::actionsbar::{self, BarView, EditorWin};
    use crate::jobs::Job;
    let mut items = vec![Some(Job::RectangleRegion), Some(Job::PrintScreen), Some(Job::ScreenRecorder), None, Some(Job::FileUpload), Some(Job::ClipboardUploadWithContentViewer)];
    let mut width = 300.0;
    if let Some(mut rig) = Rig::new(300.0, actionsbar::HEIGHT, true) {
        rig.frame(vec![], |ui, _| width = actionsbar::ui(ui, &BarView { items: &items, locked: false, dark: true, drop_hover: false }).1);
    }
    let Some(mut rig) = Rig::new(width, actionsbar::HEIGHT, true) else { return };
    for _ in 0..2 {
        rig.frame(vec![], |ui, _| {
            actionsbar::ui(ui, &BarView { items: &items, locked: false, dark: true, drop_hover: false });
        });
    }
    rig.save("actions-toolbar.png");
    rig.frame(vec![], |ui, _| {
        actionsbar::ui(ui, &BarView { items: &items, locked: false, dark: true, drop_hover: true });
    });
    rig.save("actions-toolbar-drop.png");
    let mut ed = EditorWin::default();
    let Some(mut rig) = Rig::new(620.0, 570.0, true) else { return };
    for _ in 0..2 {
        rig.frame(vec![], |ui, _| ed.show(ui, &mut items, true));
    }
    rig.save("actions-toolbar-editor.png");
}

/// The image editor's Magnify (rectangle with a border, and ellipse), Smart eraser and
/// Spotlight (two, one ellipse, with blur) over a busy image.
#[test]
#[ignore]
fn shots_editor_effects() {
    use crate::editor::Editor;
    use lx_core::annotate::{Pt, Shape, Style};
    let Some(mut rig) = Rig::new(1280.0, 720.0, true) else { return };
    let mut ed = Editor::new(std::sync::Arc::new(fake_window(1000, 560, [0x30, 0x8C, 0xF2, 255])), "test".into(), true);
    let base = Style::default();
    let d = &mut ed.doc;
    d.add(Shape::Magnify { a: Pt::new(60.0, 70.0), b: Pt::new(300.0, 200.0) }, Style { strength: 2.0, rgb: [0x30, 0x30, 0x30], alpha: 255, width: 4.0, ..base });
    d.add(Shape::Magnify { a: Pt::new(340.0, 60.0), b: Pt::new(520.0, 220.0) }, Style { strength: 3.0, alpha: 0, ellipse: true, ..base });
    d.add(Shape::SmartEraser { a: Pt::new(100.0, 300.0), b: Pt::new(400.0, 330.0) }, base);
    d.add(Shape::Spotlight { a: Pt::new(600.0, 120.0), b: Pt::new(880.0, 300.0) }, Style { strength: 60.0, blur: 6.0, ..base });
    d.add(Shape::Spotlight { a: Pt::new(560.0, 360.0), b: Pt::new(760.0, 500.0) }, Style { strength: 30.0, ellipse: true, ..base });
    for _ in 0..3 {
        rig.frame(vec![], |ui, gpu| ed.ui(ui, gpu));
    }
    rig.save("editor-effects.png");
}

// ---- ShareX's upload windows (docs/port/upload-windows-spec.md) ----

fn upload_settings() -> Settings {
    use lx_core::upload::{Body, Destination};
    let d = |name: &str, url: &str, types: &[&str]| Destination { name: name.into(), url: url.into(), body: Body::Multipart { file_field: "file".into() }, arguments: vec![("reqtype".into(), "fileupload".into()), ("expiry".into(), "24h".into())], headers: vec![("Accept".into(), "application/json".into())], result_url: "{json:files[0].url}".into(), thumbnail_url: "{json:files[0].thumb}".into(), destination_types: types.iter().map(|t| t.to_string()).collect(), ..Default::default() };
    let mut s = Settings::default();
    s.destinations = vec![
        d("Catbox", "https://catbox.example/user/api.php", &["ImageUploader", "TextUploader", "FileUploader"]),
        d("", "https://www.share.example.org/upload", &["ImageUploader"]),
        d("Team paste", "https://paste.example.net/api/v1/paste", &["TextUploader"]),
        d("Short", "https://s.example.io/api/shorten", &["URLShortener"]),
    ];
    s.upload_to = Some("Catbox".into());
    s
}

fn frames(rig: &mut Rig, n: usize, mut f: impl FnMut(&mut egui::Ui)) {
    for _ in 0..n {
        rig.frame(vec![], |ui, _| f(ui));
    }
}

/// Custom uploader settings: each section, then the URL syntax test.
#[test]
#[ignore]
fn shots_custom_uploaders() {
    let (w, h) = crate::customuploaders::SIZE;
    let Some(mut rig) = Rig::new(w, h, true) else { return };
    let mut s = upload_settings();
    let mut up = crate::uploadwins::UploadWins::default();
    frames(&mut rig, 3, |ui| up.show_custom(ui, &mut s, true));
    rig.save("custom-uploaders.png");
    // The section bar: Overview, Request, Body, Response, Test (bar at 276,124).
    let tabs = [("request", 427.0), ("body", 512.0), ("response", 600.0), ("test", 688.0)];
    for (name, x) in tabs {
        for events in click(pos2(x, 84.0)) {
            rig.frame(events, |ui, _| up.show_custom(ui, &mut s, true));
        }
        frames(&mut rig, 2, |ui| up.show_custom(ui, &mut s, true));
        rig.save(&format!("custom-uploaders-{name}.png"));
    }
    up.requests.clear();
    let mut empty = Settings::default();
    let mut up2 = crate::uploadwins::UploadWins::default();
    frames(&mut rig, 3, |ui| up2.show_custom(ui, &mut empty, true));
    rig.save("custom-uploaders-empty.png");
    let Some(mut light) = Rig::new(w, h, false) else { return };
    let mut up3 = crate::uploadwins::UploadWins::default();
    frames(&mut light, 3, |ui| up3.show_custom(ui, &mut s, false));
    light.save("custom-uploaders-light.png");
}

#[test]
#[ignore]
fn shots_editor_balloon() {
    use crate::editor::Editor;
    use lx_core::annotate::{Pt, Shape, Style};
    let Some(mut rig) = Rig::new(1280.0, 720.0, true) else { return };
    let mut ed = Editor::new(std::sync::Arc::new(fake_window(1000, 560, [0x30, 0x8C, 0xF2, 255])), "test".into(), true);
    let red = Style { rgb: [0xFF, 0xFF, 0xFF], alpha: 0, fill: [0xF2, 0x3C, 0x3C, 0xFF], text: [0xFA, 0xFA, 0xFA, 0xFF], size: 28.0, ..Style::default() };
    ed.doc.add(Shape::Balloon { a: Pt::new(80.0, 80.0), b: Pt::new(380.0, 200.0), tail: None, placed: false, text: "Click here to start".into() }, red);
    ed.doc.add(Shape::Balloon { a: Pt::new(500.0, 120.0), b: Pt::new(760.0, 240.0), tail: Some(Pt::new(880.0, 360.0)), placed: true, text: "Bordered, with a placed tail".into() }, Style { rgb: [0x20, 0x20, 0x20], alpha: 255, width: 4.0, fill: [0xFF, 0xFF, 0xFF, 0xFF], text: [0x20, 0x20, 0x20, 0xFF], size: 24.0, radius: 20.0, ..Style::default() });
    ed.doc.add(Shape::Balloon { a: Pt::new(120.0, 330.0), b: Pt::new(330.0, 430.0), tail: Some(Pt::new(40.0, 520.0)), placed: true, text: String::new() }, Style { fill: [0x30, 0x8C, 0xF2, 0x99], alpha: 0, ..red });
    for _ in 0..3 {
        rig.frame(vec![], |ui, gpu| ed.ui(ui, gpu));
    }
    rig.save("editor-balloon.png");
}

#[test]
#[ignore]
fn shots_editor_canvas_size() {
    use crate::editor::{Editor, Sizing};
    let Some(mut rig) = Rig::new(1280.0, 720.0, true) else { return };
    let mut ed = Editor::new(std::sync::Arc::new(fake_window(800, 450, [0x30, 0x8C, 0xF2, 255])), "test".into(), true);
    rig.frame(vec![], |ui, gpu| ed.ui(ui, gpu));
    ed.sizing = Some(Sizing { frame: lx_core::Rect::new(-60, 0, 920, 380), drag: None, saved_zoom: None });
    for _ in 0..3 {
        rig.frame(vec![], |ui, gpu| ed.ui(ui, gpu));
    }
    rig.save("editor-canvas-size.png");
}

#[test]
#[ignore]
fn shots_editor_blur_pixelate() {
    use crate::editor::Editor;
    use lx_core::annotate::{Pt, Shape, Style};
    let Some(mut rig) = Rig::new(1280.0, 720.0, true) else { return };
    let mut ed = Editor::new(std::sync::Arc::new(fake_window(1000, 560, [0x30, 0x8C, 0xF2, 255])), "test".into(), true);
    ed.doc.add(Shape::Blur { a: Pt::new(40.0, 100.0), b: Pt::new(480.0, 300.0) }, Style { strength: 30.0, ..Style::default() });
    ed.doc.add(Shape::Pixelate { a: Pt::new(520.0, 100.0), b: Pt::new(960.0, 300.0) }, Style { strength: 20.0, ..Style::default() });
    ed.doc.add(Shape::Blur { a: Pt::new(40.0, 340.0), b: Pt::new(480.0, 520.0) }, Style { strength: 5.0, ..Style::default() });
    ed.doc.add(Shape::Pixelate { a: Pt::new(520.0, 340.0), b: Pt::new(960.0, 520.0) }, Style { strength: 60.0, ..Style::default() });
    let key = |pressed| vec![egui::Event::Key { key: egui::Key::B, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE }];
    rig.frame(key(true), |ui, gpu| ed.ui(ui, gpu));
    rig.frame(key(false), |ui, gpu| ed.ui(ui, gpu));
    for _ in 0..3 {
        rig.frame(vec![], |ui, gpu| ed.ui(ui, gpu));
    }
    rig.save("editor-blur-pixelate.png");
}

#[test]
#[ignore]
fn shots_editor_background() {
    use crate::editor::Editor;
    let Some(mut rig) = Rig::new(1280.0, 800.0, true) else { return };
    let mut ed = Editor::new(std::sync::Arc::new(fake_window(1000, 560, [0x30, 0x8C, 0xF2, 255])), "test".into(), true);
    let key = |pressed| vec![egui::Event::Key { key: egui::Key::V, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE }];
    rig.frame(key(true), |ui, gpu| ed.ui(ui, gpu));
    rig.frame(key(false), |ui, gpu| ed.ui(ui, gpu));
    ed.bg_open = true;
    ed.set_background_image(String::new());
    for _ in 0..2 {
        rig.frame(vec![], |ui, gpu| ed.ui(ui, gpu));
    }
    // Pick the Gradient background, through the panel's own list.
    ed.set_background_kind_for_test("Gradient");
    for _ in 0..4 {
        rig.frame(vec![], |ui, gpu| ed.ui(ui, gpu));
    }
    rig.save("editor-background.png");
}

#[test]
#[ignore]
fn shots_editor_emoji() {
    use crate::editor::{EmojiPicker, Editor};
    let Some(mut rig) = Rig::new(1280.0, 720.0, true) else { return };
    let mut ed = Editor::new(std::sync::Arc::new(fake_window(1000, 560, [0x30, 0x8C, 0xF2, 255])), "test".into(), true);
    ed.insert_emoji("1f60d", None);
    ed.emoji = Some(EmojiPicker::default());
    for _ in 0..12 {
        rig.frame(vec![], |ui, gpu| ed.ui(ui, gpu));
    }
    rig.save("editor-emoji-picker.png");
    ed.emoji = None;
    for _ in 0..3 {
        rig.frame(vec![], |ui, gpu| ed.ui(ui, gpu));
    }
    rig.save("editor-emoji.png");
}

#[test]
#[ignore]
fn shots_destination_settings() {
    let (w, h) = crate::destsettings::SIZE;
    let Some(mut rig) = Rig::new(w, h, true) else { return };
    let mut s = upload_settings();
    let mut d = crate::destsettings::DestSettingsWin::default();
    frames(&mut rig, 3, |ui| {
        d.show(ui, &mut s, true);
    });
    rig.save("destination-settings.png");
    let mut empty = Settings::default();
    let mut d = crate::destsettings::DestSettingsWin::default();
    frames(&mut rig, 3, |ui| {
        d.show(ui, &mut empty, true);
    });
    rig.save("destination-settings-empty.png");
}

#[test]
#[ignore]
fn shots_text_upload() {
    let (w, h) = crate::textupload::SIZE;
    let Some(mut rig) = Rig::new(w, h, true) else { return };
    let mut s = Settings::default();
    let mut up = crate::uploadwins::UploadWins::default();
    up.open_text(Some("fn main() {\n    println!(\"Hello from LawyerX\");\n}\n".into()));
    frames(&mut rig, 3, |ui| up.show(crate::uploadwins::Win::TextUpload, ui, &mut s, true));
    rig.save("text-upload.png");
}

#[test]
#[ignore]
fn shots_response() {
    let (w, h) = crate::responsewin::SIZE;
    let Some(mut rig) = Rig::new(w, h, true) else { return };
    let r = crate::uploadwins::Record { url: "https://catbox.example/abc123.png".into(), thumbnail_url: "https://catbox.example/thumb/abc123.png".into(), deletion_url: "https://catbox.example/delete/abc123".into(), status: Some(200), response_url: "https://catbox.example/user/api.php".into(), headers: vec![("Content-Type".into(), "application/json; charset=utf-8".into()), ("Server".into(), "nginx".into())], body: "{\"success\":true,\"files\":[{\"url\":\"https://catbox.example/abc123.png\"}]}".into(), ..Default::default() };
    let mut w1 = crate::responsewin::ResponseWin::new(r);
    let sx = crate::sx::Sx::of(true);
    for (i, name) in ["response.png", "response-info.png", "response-text.png"].iter().enumerate() {
        w1.select(i);
        frames(&mut rig, 3, |ui| {
            w1.show(ui, &sx);
        });
        rig.save(name);
    }
    let mut w2 = crate::responsewin::ResponseWin::new(crate::uploadwins::Record { error: Some("server returned HTTP 413".into()), status: Some(413), body: "<html>Too large</html>".into(), ..Default::default() });
    frames(&mut rig, 3, |ui| {
        w2.show(ui, &sx);
    });
    rig.save("response-error.png");
}

#[test]
#[ignore]
fn shots_parser_select() {
    let texts: Vec<String> = ["png", "jpg", "gif", "webp", "bmp", "tiff", "ico", "avif", "heic", "jxl", "svg", "pdf"].iter().map(|s| s.to_string()).collect();
    let w = crate::parserselect::ParserSelectWin::new(texts.clone());
    // Sized as the window would be.
    let Some(mut probe) = Rig::new(400.0, 200.0, true) else { return };
    let mut bw = 0.0;
    probe.frame(vec![], |ui, _| bw = w.button_w(ui.painter()));
    let (cw, ch) = crate::parserselect::size(texts.len(), bw);
    let Some(mut rig) = Rig::new(cw, ch, true) else { return };
    let mut s = Settings::default();
    let mut up = crate::uploadwins::UploadWins::default();
    let (p, _rx) = crate::prompt::Pending::for_test(crate::prompt::Ask::Select(texts));
    up.ask(p, &s);
    frames(&mut rig, 3, |ui| up.show(crate::uploadwins::Win::Select, ui, &mut s, true));
    rig.save("parser-select.png");
}

#[test]
#[ignore]
fn shots_shorten_url() {
    let Some(mut rig) = Rig::new(crate::shortenurl::WIDTH, crate::shortenurl::height(false), true) else { return };
    let mut s = Settings::default();
    let mut up = crate::uploadwins::UploadWins::default();
    up.open_url(true, Some("https://getsharex.com/docs/custom-uploader".into()));
    frames(&mut rig, 3, |ui| up.show(crate::uploadwins::Win::ShortenUrl, ui, &mut s, true));
    rig.save("shorten-url.png");
    let Some(mut bad) = Rig::new(crate::shortenurl::WIDTH, crate::shortenurl::height(true), true) else { return };
    up.open_url(true, None);
    for ev in [vec![], vec![egui::Event::Text("not a url".into())], vec![], vec![]] {
        bad.frame(ev, |ui, _| up.show(crate::uploadwins::Win::ShortenUrl, ui, &mut s, true));
    }
    bad.save("shorten-url-invalid.png");
}

#[test]
#[ignore]
fn shots_url_upload() {
    let Some(mut rig) = Rig::new(crate::shortenurl::WIDTH, crate::shortenurl::height(false), true) else { return };
    let mut s = Settings::default();
    let mut up = crate::uploadwins::UploadWins::default();
    up.open_url(false, Some("https://example.com/files/report.pdf".into()));
    frames(&mut rig, 3, |ui| up.show(crate::uploadwins::Win::UrlUpload, ui, &mut s, true));
    rig.save("url-upload.png");
}

#[test]
#[ignore]
fn shots_clipboard_upload() {
    use crate::clipupload::Content;
    let (w, h) = crate::clipupload::SIZE;
    let mut s = Settings::default();
    let image = Content::Image(std::sync::Arc::new(fake_window(1280, 720, [0x09, 0xAA, 0xFF, 255])));
    let text = Content::Text("Meeting notes\n- ship the upload windows\n- review on Friday".into());
    let files = Content::Files(vec![r"C:\Users\me\Documents\Report Q3.pdf".into(), r"C:\Users\me\Pictures\Shot 01.png".into()]);
    for (name, content, check) in [("clipboard-upload-image.png", image, true), ("clipboard-upload-text.png", text, false), ("clipboard-upload-files.png", files, false), ("clipboard-upload-empty.png", Content::Empty, false)] {
        let Some(mut rig) = Rig::new(w, h, true) else { return };
        let mut up = crate::uploadwins::UploadWins::default();
        up.open_clipboard(content, check);
        frames(&mut rig, 3, |ui| up.show(crate::uploadwins::Win::Clipboard, ui, &mut s, true));
        rig.save(name);
    }
}

/// ShareX's Inspect window: nothing picked, a window, a control; and the picker's layer over a
/// made-up desktop.
#[test]
#[ignore]
fn shots_inspect_window() {
    for (name, sample, dark) in [("inspect-empty.png", None, true), ("inspect-window.png", Some(true), true), ("inspect-control.png", Some(false), false)] {
        let Some(mut rig) = Rig::new(940.0, 650.0, dark) else { return };
        let mut w = match sample {
            Some(top) => crate::inspectwin::InspectWin::sample(top),
            None => Default::default(),
        };
        let mut out = crate::tools::Out::default();
        for _ in 0..3 {
            rig.frame(vec![], |ui, _| w.show(ui, dark, &mut out));
        }
        rig.save(name);
    }
    // The picker: its panel drawn by egui, laid over a desktop as the layered window shows it.
    let Some(mut rig) = Rig::new(900.0, 46.0, true) else { return };
    let Some(panel) = crate::inspectwin::picker_panel(&mut rig.painter, &theme::Fonts::load(), true, true, 1.0) else { return };
    let (w, h) = (1280u32, 720u32);
    let desk = fake_window(w, h, [0x40, 0x90, 0x20, 255]);
    let layer = lx_platform::os::inspect::layer_pixels(w, h, &panel, 16);
    let mut out = desk.clone();
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            let a = layer[i + 3] as u32;
            let d = desk.pixel(x, y);
            let mix = |c: usize| (layer[i + c] as u32 + d[c] as u32 * (255 - a) / 255) as u8;
            out.set_pixel(x, y, [mix(0), mix(1), mix(2), 255]);
        }
    }
    if let Some(dir) = std::env::var_os("LAWYERX_TEST_OUT") {
        std::fs::write(std::path::Path::new(&dir).join("inspect-picker.png"), lx_core::encode::png_bytes(&out, lx_core::encode::PngEffort::Fast).unwrap()).unwrap();
    }
}

/// ShareX's Borderless window: a remembered title, and the not-found error.
#[test]
#[ignore]
fn shots_borderless_window() {
    let mut s = settings();
    for (name, error, dark) in [("borderless.png", "", true), ("borderless-error.png", "Unable to find a window with the specified title.", false)] {
        let mut w = crate::borderless::BorderlessWin::sample("Minecraft 1.21.4", error);
        let h = crate::borderless::height(if error.is_empty() { 0.0 } else { 17.0 });
        let Some(mut rig) = Rig::new(580.0, h, dark) else { return };
        let mut out = crate::tools::Out::default();
        for _ in 0..3 {
            rig.frame(vec![], |ui, _| w.show(ui, &mut s, dark, &mut out));
        }
        rig.save(name);
    }
}

/// ShareX's classic ruler over a made-up screen: a rectangle being measured, and hovering.
#[test]
#[ignore]
fn shots_classic_ruler() {
    use lx_core::{Point, Rect};
    for (name, sel, pointer) in [("classic-ruler.png", Some(Rect::new(300, 160, 520, 300)), Point::new(980, 520)), ("classic-ruler-pointer.png", None, Point::new(400, 300))] {
        let Some(mut rig) = Rig::new(1280.0, 720.0, true) else { return };
        let mut w = crate::classicruler::ClassicRulerWin::sample(fake_window(1280, 720, [0x30, 0x90, 0xE0, 255]), sel, pointer);
        let mut out = crate::tools::Out::default();
        for _ in 0..3 {
            rig.frame(vec![], |ui, _| w.show(ui, true, &mut out));
        }
        rig.save(name);
    }
}

/// ShareX's Metadata window with a photo's tags, and its strip warning.
#[test]
#[ignore]
fn shots_metadata_window() {
    use lx_core::metadata::MetaValue;
    let v = |g: &str, t: &str, val: &str| MetaValue { group: g.into(), tag: t.into(), value: val.into() };
    let values = vec![
        v("File", "File name", "IMG_2041.jpg"),
        v("File", "File size", "4.21 MB"),
        v("File", "MIME type", "image/jpeg"),
        v("Image", "Width", "4032 px"),
        v("Image", "Height", "3024 px"),
        v("EXIF", "Make", "Apple"),
        v("EXIF", "Model", "iPhone 13"),
        v("EXIF", "Date taken", "2026:11:28 14:02:11"),
        v("EXIF", "Software", "17.1 https://www.apple.com/ios"),
        v("GPS", "Latitude", "52.0907 N"),
        v("GPS", "Longitude", "5.1214 E"),
    ];
    for (name, confirm, dark) in [("metadata.png", false, true), ("metadata-strip.png", true, false)] {
        let Some(mut rig) = Rig::new(900.0, 650.0, dark) else { return };
        let mut w = crate::metawin::MetaWin::sample(r"C:\Users\me\Pictures\IMG_2041.jpg", values.clone(), confirm);
        let mut out = crate::tools::Out::default();
        for _ in 0..3 {
            rig.frame(vec![], |ui, _| w.show(ui, dark, &mut out));
        }
        rig.save(name);
    }
}

/// ShareX's QR code window: a code for a link, and empty.
#[test]
#[ignore]
fn shots_qr_code_window() {
    for (name, text, dark) in [("qr-code.png", "https://github.com/ShareX/ShareX\nScanned on 2026-12-04", true), ("qr-code-empty.png", "", false)] {
        let Some(mut rig) = Rig::new(940.0, 610.0, dark) else { return };
        let mut w = crate::qrwin::QrWin::sample(text);
        let mut out = crate::tools::Out::default();
        for _ in 0..3 {
            rig.frame(vec![], |ui, _| w.show(ui, dark, &mut out));
        }
        rig.save(name);
    }
}

/// ShareX's OCR window: what was read from a made-up window, reading, and the service editor.
#[test]
#[ignore]
fn shots_ocr_window() {
    use lx_core::ocr::TextRegion;
    let r = |t: &str, l: f32, top: f32, right: f32, b: f32| TextRegion { text: t.into(), bounds: [l, top, right, b] };
    let regions = vec![r("Build failed", 40.0, 70.0, 300.0, 92.0), r("error[E0308]: mismatched types", 40.0, 110.0, 470.0, 128.0), r("expected u32, found f64", 40.0, 134.0, 400.0, 152.0), r("Run cargo fix to apply", 40.0, 190.0, 380.0, 208.0)];
    for (name, busy, editing, dark) in [("ocr.png", false, false, true), ("ocr-reading.png", true, false, true), ("ocr-services.png", false, true, false)] {
        let Some(mut rig) = Rig::new(1100.0, 680.0, dark) else { return };
        let mut w = crate::ocrwin::OcrWin::sample(fake_window(640, 300, [0x60, 0x40, 0xC0, 255]), regions.clone(), busy, editing);
        let mut s = settings();
        let mut out = crate::tools::Out::default();
        for ev in [vec![], vec![egui::Event::PointerMoved(pos2(300.0, 260.0))], vec![]] {
            rig.frame(ev, |ui, _| w.show(ui, &mut s, dark, &mut out));
        }
        rig.save(name);
    }
}

#[test]
#[ignore]
fn shots_analyze_image_window() {
    let text = "The image shows a code editor with a build error.\n\nThe compiler reports **error[E0308]: mismatched types**: a function expected a `u32` but was given an `f64`.\n\nThe last line suggests running `cargo fix` to apply the suggested changes.";
    let cases = [
        ("analyze-image.png", true, text, "", false, true),
        ("analyze-image-empty.png", false, "", "", false, false),
        ("analyze-image-thinking.png", true, "", "", true, true),
        ("analyze-image-error.png", true, "", "Response status code does not indicate success: 401 (Unauthorized).", false, false),
    ];
    for (name, image, result, error, busy, dark) in cases {
        let Some(mut rig) = Rig::new(1000.0, 650.0, dark) else { return };
        let img = image.then(|| fake_window(640, 300, [0x60, 0x40, 0xC0, 255]));
        let mut w = crate::aiwin::AiWin::sample(img, result, error, busy, true);
        let mut s = settings();
        let mut out = crate::tools::Out::default();
        for _ in 0..3 {
            rig.frame(vec![], |ui, _| w.show(ui, &mut s, dark, &mut out));
        }
        rig.save(name);
    }
    for (name, provider, status, dark) in [("analyze-image-options.png", lx_core::ai::Provider::OpenAI, "Connection OK.", true), ("analyze-image-options-gemini.png", lx_core::ai::Provider::Gemini, "", false)] {
        let Some(mut rig) = Rig::new(650.0, 590.0, dark) else { return };
        let mut w = crate::aiwin::AiWin::sample_options(provider, status);
        let mut s = settings();
        let mut out = crate::tools::Out::default();
        for _ in 0..3 {
            rig.frame(vec![], |ui, _| w.show_options(ui, &mut s, dark, &mut out));
        }
        rig.save(name);
    }
}

#[test]
#[ignore]
fn shots_drag_drop() {
    let mut s = Settings::default();
    let Some(mut rig) = Rig::new(150.0, 150.0, true) else { return };
    let mut up = crate::uploadwins::UploadWins::default();
    up.open_drop(&s);
    frames(&mut rig, 3, |ui| up.show(crate::uploadwins::Win::DragDrop, ui, &mut s, true));
    rig.save("drag-drop.png");
    if let Some(d) = up.drop.as_mut() {
        d.hovered = true;
    }
    frames(&mut rig, 2, |ui| up.show(crate::uploadwins::Win::DragDrop, ui, &mut s, true));
    rig.save("drag-drop-hover.png");
}

#[test]
#[ignore]
fn shots_before_upload() {
    let (w, h) = crate::beforeupload::SIZE;
    let Some(mut rig) = Rig::new(w, h, true) else { return };
    let mut s = upload_settings();
    s.custom_selected.file = Some("Catbox".into());
    let mut up = crate::uploadwins::UploadWins::default();
    up.note_task(7, crate::uploadwins::TaskFlags { before_upload: true, ..Default::default() });
    let png = lx_core::encode::png_bytes(&fake_window(960, 540, [0xF2, 0x8C, 0x30, 255]), lx_core::encode::PngEffort::Fast).unwrap();
    let dest = s.destinations[1].clone();
    let (p, _rx) = crate::prompt::Pending::for_test(crate::prompt::Ask::Upload(crate::prompt::UploadAsk { seq: 7, name: "LawyerX 2026-12-03 10.15.42.png".into(), bytes: std::sync::Arc::new(png), kind: crate::prompt::DataKind::Image, dest }));
    up.ask(p, &s);
    frames(&mut rig, 3, |ui| up.show(crate::uploadwins::Win::BeforeUpload, ui, &mut s, true));
    rig.save("before-upload.png");
}

#[test]
#[ignore]
fn shots_after_upload() {
    let (w, h) = crate::afterupload::SIZE;
    let Some(mut rig) = Rig::new(w, h, true) else { return };
    let mut s = Settings::default();
    let mut up = crate::uploadwins::UploadWins::default();
    let r = crate::uploadwins::Record { seq: 3, file_name: "LawyerX 2026-12-03 10.15.42.png".into(), url: "https://catbox.example/abc123.png".into(), thumbnail_url: "https://catbox.example/thumb/abc123.png".into(), ..Default::default() };
    up.open_after_upload(r, Some(std::sync::Arc::new(fake_window(1280, 720, [0x30, 0xB3, 0x6A, 255]))), &s);
    frames(&mut rig, 3, |ui| up.show(crate::uploadwins::Win::AfterUpload(3), ui, &mut s, true));
    rig.save("after-upload.png");
}

#[test]
#[ignore]
fn shots_upload_confirm() {
    let mut s = Settings::default();
    let Some(mut rig) = Rig::new(crate::uploadconfirm::WIDTH, crate::uploadconfirm::height(), true) else { return };
    let mut up = crate::uploadwins::UploadWins::default();
    up.upload_files((0..24).map(|i| std::path::PathBuf::from(format!("{i}.png"))).collect(), &s);
    frames(&mut rig, 3, |ui| up.show(crate::uploadwins::Win::Confirm, ui, &mut s, true));
    rig.save("multi-upload.png");
    let Some(mut rig) = Rig::new(crate::uploadconfirm::WIDTH, crate::uploadconfirm::height(), true) else { return };
    s.app_mut().set("ShowLargeFileSizeWarning", 1);
    let mut up = crate::uploadwins::UploadWins::default();
    let (p, _rx) = crate::prompt::Pending::for_test(crate::prompt::Ask::Upload(crate::prompt::UploadAsk { seq: 1, name: "video.mp4".into(), bytes: std::sync::Arc::new(vec![0; 1_000_001]), kind: crate::prompt::DataKind::File, dest: Default::default() }));
    up.ask(p, &s);
    frames(&mut rig, 3, |ui| up.show(crate::uploadwins::Win::Confirm, ui, &mut s, true));
    rig.save("large-file.png");
}

#[test]
#[ignore]
fn shots_file_exist() {
    let Some(mut rig) = Rig::new(crate::fileexist::WIDTH, crate::fileexist::height(), true) else { return };
    let mut s = Settings::default();
    let mut up = crate::uploadwins::UploadWins::default();
    let (p, _rx) = crate::prompt::Pending::for_test(crate::prompt::Ask::FileExist(std::path::PathBuf::from(r"C:\Users\me\Pictures\LawyerX\2026-12\Code_01.png")));
    up.ask(p, &s);
    frames(&mut rig, 3, |ui| up.show(crate::uploadwins::Win::FileExist, ui, &mut s, true));
    rig.save("file-exist.png");
}

/// A test image file in a fresh folder: a colourful gradient, `w` x `h`.
fn tool_image(dir: &std::path::Path, name: &str, w: u32, h: u32) -> std::path::PathBuf {
    let mut b = Bitmap::new(w, h);
    for y in 0..h {
        for x in 0..w {
            b.set_pixel(x, y, [(x * 255 / w) as u8, (y * 255 / h) as u8, 0xC0, 255]);
        }
    }
    let path = dir.join(name);
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(&path, lx_core::encode::png_bytes(&b, lx_core::encode::PngEffort::Fast).unwrap()).unwrap();
    path
}

fn tool_dir(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("lawyerx-shots-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

/// ShareX's Image splitter, empty and then with an image and a 3 x 2 grid.
#[test]
#[ignore]
fn shots_image_splitter() {
    use crate::toolwin::Tool;
    let d = Dialog::Tool(Tool::ImageSplitter);
    let (w, h) = dialogs::size(d);
    let Some(mut rig) = Rig::new(w, h, true) else { return };
    let mut s = settings();
    let mut dl = Dialogs::new();
    for _ in 0..2 {
        rig.frame(vec![], |ui, gpu| dl.ui(d, ui, gpu, &mut s, true));
    }
    rig.save("image-splitter-empty.png");
    let dir = tool_dir("splitter");
    let img = tool_image(&dir, "screenshot.png", 300, 200);
    dl.tools.picked(Tool::ImageSplitter, 0, vec![img]);
    dl.tools.splitter.columns = 3;
    dl.tools.splitter.rows = 2;
    for _ in 0..2 {
        rig.frame(vec![], |ui, gpu| dl.ui(d, ui, gpu, &mut s, true));
    }
    rig.save("image-splitter.png");
    assert!(dl.requests.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// ShareX's Image combiner: empty, then three images side by side, centred, with a gap.
#[test]
#[ignore]
fn shots_image_combiner() {
    use crate::toolwin::Tool;
    let d = Dialog::Tool(Tool::ImageCombiner);
    let (w, h) = dialogs::size(d);
    let Some(mut rig) = Rig::new(w, h, true) else { return };
    let mut s = settings();
    let mut dl = Dialogs::new();
    for _ in 0..2 {
        rig.frame(vec![], |ui, gpu| dl.ui(d, ui, gpu, &mut s, true));
    }
    rig.save("image-combiner-empty.png");
    let dir = tool_dir("combiner");
    let files = vec![tool_image(&dir, "first.png", 320, 200), tool_image(&dir, "second.png", 200, 260), tool_image(&dir, "third.png", 260, 160)];
    dl.tools.picked(Tool::ImageCombiner, 0, files);
    dl.tools.combiner.options = Some(crate::imgcombiner::Options { horizontal: true, align: lx_core::imagetools::layout::Align::Center, space: 12, wrap_after: 0, auto_fill: false });
    dl.tools.combiner.list.selected = vec![1];
    rig.frame(vec![], |ui, gpu| dl.ui(d, ui, gpu, &mut s, true));
    let (painter, surface) = (&rig.painter, &mut rig.surface);
    let mut gpu = Gpu { painter, surface };
    assert!(dl.tools.combiner.wait_preview(&mut gpu));
    for _ in 0..2 {
        rig.frame(vec![], |ui, gpu| dl.ui(d, ui, gpu, &mut s, true));
    }
    rig.save("image-combiner.png");
    let _ = std::fs::remove_dir_all(&dir);
}

/// ShareX's Image resizer with two images, JPEG output and the preview.
#[test]
#[ignore]
fn shots_image_resizer() {
    use crate::toolwin::Tool;
    let d = Dialog::Tool(Tool::ImageResizer);
    let (w, h) = dialogs::size(d);
    let Some(mut rig) = Rig::new(w, h, true) else { return };
    let mut s = settings();
    let mut dl = Dialogs::new();
    for _ in 0..2 {
        rig.frame(vec![], |ui, gpu| dl.ui(d, ui, gpu, &mut s, true));
    }
    rig.save("image-resizer-empty.png");
    let dir = tool_dir("resizer");
    let files = vec![tool_image(&dir, "holiday.png", 900, 600), tool_image(&dir, "receipt.png", 300, 800)];
    dl.tools.picked(Tool::ImageResizer, 0, files);
    dl.tools.resizer.out.jpeg = true;
    dl.tools.resizer.width = 800;
    dl.tools.resizer.height = 800;
    dl.tools.resizer.message = "Access to the path is denied.".into();
    rig.frame(vec![], |ui, gpu| dl.ui(d, ui, gpu, &mut s, true));
    let (painter, surface) = (&rig.painter, &mut rig.surface);
    let mut gpu = Gpu { painter, surface };
    assert!(dl.tools.resizer.wait_preview(&mut gpu));
    for _ in 0..2 {
        rig.frame(vec![], |ui, gpu| dl.ui(d, ui, gpu, &mut s, true));
    }
    rig.save("image-resizer.png");
    let _ = std::fs::remove_dir_all(&dir);
}

/// ShareX's Image converter: PNG options, then GIF with the grey palette, then the format list
/// with WebP greyed out.
#[test]
#[ignore]
fn shots_image_converter() {
    use crate::toolwin::Tool;
    let d = Dialog::Tool(Tool::ImageConverter);
    let (w, h) = dialogs::size(d);
    let Some(mut rig) = Rig::new(w, h, true) else { return };
    let mut s = settings();
    let mut dl = Dialogs::new();
    let dir = tool_dir("converter");
    dl.tools.picked(Tool::ImageConverter, 0, vec![tool_image(&dir, "diagram.png", 640, 400), tool_image(&dir, "logo.png", 256, 256)]);
    rig.frame(vec![], |ui, gpu| dl.ui(d, ui, gpu, &mut s, true));
    let (painter, surface) = (&rig.painter, &mut rig.surface);
    assert!(dl.tools.converter.wait_preview(&mut Gpu { painter, surface }));
    for _ in 0..2 {
        rig.frame(vec![], |ui, gpu| dl.ui(d, ui, gpu, &mut s, true));
    }
    rig.save("image-converter.png");
    dl.tools.converter.opts.format = lx_core::imagetools::convert::Format::Gif;
    dl.tools.converter.opts.gif_quality = lx_core::imagetools::convert::GifQuality::Grayscale;
    dl.tools.converter.refresh_soon();
    rig.frame(vec![], |ui, gpu| dl.ui(d, ui, gpu, &mut s, true));
    let (painter, surface) = (&rig.painter, &mut rig.surface);
    assert!(dl.tools.converter.wait_preview(&mut Gpu { painter, surface }));
    for _ in 0..2 {
        rig.frame(vec![], |ui, gpu| dl.ui(d, ui, gpu, &mut s, true));
    }
    rig.save("image-converter-gif.png");
    // Open the format list.
    for events in click(pos2(388.0 + 120.0 + 100.0, 16.0 + 17.0 + 20.0 + 10.0 + 20.0)).into_iter().chain([vec![]]) {
        rig.frame(events, |ui, gpu| dl.ui(d, ui, gpu, &mut s, true));
    }
    rig.save("image-converter-formats.png");
    let _ = std::fs::remove_dir_all(&dir);
}


/// ShareX's Image thumbnailer with three images, one selected, and a finished run's message.
#[test]
#[ignore]
fn shots_image_thumbnailer() {
    use crate::toolwin::Tool;
    let d = Dialog::Tool(Tool::ImageThumbnailer);
    let (w, h) = dialogs::size(d);
    let Some(mut rig) = Rig::new(w, h, true) else { return };
    let mut s = settings();
    let mut dl = Dialogs::new();
    let dir = tool_dir("thumbnailer");
    dl.tools.picked(Tool::ImageThumbnailer, 0, vec![tool_image(&dir, "a.png", 64, 64), tool_image(&dir, "b.png", 64, 64), tool_image(&dir, "c.png", 64, 64)]);
    dl.tools.thumbnailer.list.selected = vec![2];
    dl.tools.thumbnailer.message = crate::imgthumbnailer::generated(3);
    for _ in 0..2 {
        rig.frame(vec![], |ui, gpu| dl.ui(d, ui, gpu, &mut s, true));
    }
    rig.save("image-thumbnailer.png");
    let _ = std::fs::remove_dir_all(&dir);
}

/// ShareX's Image watermark: the default text watermark rotated, then an image watermark.
#[test]
#[ignore]
fn shots_image_watermark() {
    use crate::toolwin::Tool;
    let d = Dialog::Tool(Tool::ImageWatermark);
    let (w, h) = dialogs::size(d);
    let Some(mut rig) = Rig::new(w, h, true) else { return };
    let mut s = settings();
    let mut dl = Dialogs::new();
    let dir = tool_dir("watermark");
    dl.tools.picked(Tool::ImageWatermark, 0, vec![tool_image(&dir, "beach.png", 1200, 800)]);
    dl.tools.watermark.opts.rotation = -20.0;
    dl.tools.watermark.opts.opacity = 90;
    rig.frame(vec![], |ui, gpu| dl.ui(d, ui, gpu, &mut s, true));
    let (painter, surface) = (&rig.painter, &mut rig.surface);
    assert!(dl.tools.watermark.wait_preview(&mut Gpu { painter, surface }));
    for _ in 0..2 {
        rig.frame(vec![], |ui, gpu| dl.ui(d, ui, gpu, &mut s, true));
    }
    rig.save("image-watermark.png");
    let logo = tool_image(&dir, "logo.png", 200, 120);
    dl.tools.watermark.opts.kind = lx_core::imagetools::watermark::Kind::Image;
    dl.tools.watermark.opts.position = lx_core::imagetools::watermark::Position::TopLeft;
    dl.tools.picked(Tool::ImageWatermark, 2, vec![logo]);
    rig.frame(vec![], |ui, gpu| dl.ui(d, ui, gpu, &mut s, true));
    let (painter, surface) = (&rig.painter, &mut rig.surface);
    assert!(dl.tools.watermark.wait_preview(&mut Gpu { painter, surface }));
    for _ in 0..2 {
        rig.frame(vec![], |ui, gpu| dl.ui(d, ui, gpu, &mut s, true));
    }
    rig.save("image-watermark-image.png");
    let _ = std::fs::remove_dir_all(&dir);
}

/// ShareX's Icon converter: empty, then with an image loaded and 8 bits chosen.
#[test]
#[ignore]
fn shots_icon_converter() {
    use crate::toolwin::Tool;
    let d = Dialog::Tool(Tool::IconConverter);
    let (w, h) = dialogs::size(d);
    let Some(mut rig) = Rig::new(w, h, true) else { return };
    let mut s = settings();
    let mut dl = Dialogs::new();
    for _ in 0..2 {
        rig.frame(vec![], |ui, gpu| dl.ui(d, ui, gpu, &mut s, true));
    }
    rig.save("icon-converter-empty.png");
    let dir = tool_dir("icon");
    dl.tools.picked(Tool::IconConverter, 0, vec![tool_image(&dir, "app-logo.png", 512, 512)]);
    dl.tools.icon.depth = lx_core::imagetools::ico::BitDepth::Palette8;
    dl.tools.icon.sizes[2] = false;
    dl.tools.icon.status = r"Icon saved to C:\Users\me\Desktop\app-logo.ico".into();
    for _ in 0..2 {
        rig.frame(vec![], |ui, gpu| dl.ui(d, ui, gpu, &mut s, true));
    }
    rig.save("icon-converter.png");
    let _ = std::fs::remove_dir_all(&dir);
}

/// ShareX's Image comparer: empty, then two slightly different images with the slider, then
/// the diff view.
#[test]
#[ignore]
fn shots_image_comparer() {
    use crate::toolwin::Tool;
    let d = Dialog::Tool(Tool::ImageComparer);
    let (w, h) = dialogs::size(d);
    let Some(mut rig) = Rig::new(w, h, true) else { return };
    let mut s = settings();
    let mut dl = Dialogs::new();
    for _ in 0..2 {
        rig.frame(vec![], |ui, gpu| dl.ui(d, ui, gpu, &mut s, true));
    }
    rig.save("image-comparer-empty.png");
    let dir = tool_dir("comparer");
    let a = tool_image(&dir, "before.png", 800, 500);
    let mut other = Bitmap::new(800, 500);
    for y in 0..500 {
        for x in 0..800 {
            let v = if (300..420).contains(&x) && (180..260).contains(&y) { [255, 255, 255, 255] } else { [(x * 255 / 800) as u8, (y * 255 / 500) as u8, 0xC0, 255] };
            other.set_pixel(x, y, v);
        }
    }
    let b = dir.join("after.png");
    std::fs::write(&b, lx_core::encode::png_bytes(&other, lx_core::encode::PngEffort::Fast).unwrap()).unwrap();
    dl.tools.picked(Tool::ImageComparer, 0, vec![a]);
    dl.tools.picked(Tool::ImageComparer, 1, vec![b]);
    dl.tools.comparer.divider = Some(0.4);
    for _ in 0..2 {
        rig.frame(vec![], |ui, gpu| dl.ui(d, ui, gpu, &mut s, true));
    }
    rig.save("image-comparer.png");
    dl.tools.comparer.diff_view = true;
    for _ in 0..2 {
        rig.frame(vec![], |ui, gpu| dl.ui(d, ui, gpu, &mut s, true));
    }
    rig.save("image-comparer-diff.png");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The converter's JPEG options with the background colour picker open.
#[test]
#[ignore]
fn shots_image_converter_jpeg() {
    use crate::toolwin::Tool;
    let d = Dialog::Tool(Tool::ImageConverter);
    let (w, h) = dialogs::size(d);
    let Some(mut rig) = Rig::new(w, h, true) else { return };
    let mut s = settings();
    let mut dl = Dialogs::new();
    dl.tools.converter.opts.format = lx_core::imagetools::convert::Format::Jpeg;
    for events in [vec![], vec![]].into_iter().chain(click(pos2(600.0, 250.0))).chain([vec![]]) {
        rig.frame(events, |ui, gpu| dl.ui(d, ui, gpu, &mut s, true));
    }
    rig.save("image-converter-jpeg.png");
}

/// Real clicks: Browse asks for a picker, and a click on a row selects only that row.
#[test]
fn tool_windows_answer_clicks() {
    use crate::toolwin::{Pick, Tool};
    let d = Dialog::Tool(Tool::ImageSplitter);
    let (w, h) = dialogs::size(d);
    let Some(mut rig) = Rig::new(w, h, true) else { return };
    let mut s = settings();
    let mut dl = Dialogs::new();
    rig.frame(vec![], |ui, gpu| dl.ui(d, ui, gpu, &mut s, true));
    for events in click(pos2(620.0, 49.0)) {
        rig.frame(events, |ui, gpu| dl.ui(d, ui, gpu, &mut s, true));
    }
    assert!(dl.requests.iter().any(|r| matches!(r, crate::mainwin::Request::ToolPick { tool: Tool::ImageSplitter, slot: 0, pick: Pick::Images { many: false, .. } })), "{:?}", dl.requests.len());

    let d = Dialog::Tool(Tool::ImageResizer);
    let (w, h) = dialogs::size(d);
    let Some(mut rig) = Rig::new(w, h, true) else { return };
    let mut dl = Dialogs::new();
    let dir = tool_dir("clicks");
    dl.tools.picked(Tool::ImageResizer, 0, vec![tool_image(&dir, "a.png", 20, 20), tool_image(&dir, "b.png", 20, 20)]);
    assert_eq!(dl.tools.resizer.list.selected, vec![0]);
    rig.frame(vec![], |ui, gpu| dl.ui(d, ui, gpu, &mut s, true));
    for events in click(pos2(150.0, 78.0 + crate::toolwin::ROW_H * 1.5)) {
        rig.frame(events, |ui, gpu| dl.ui(d, ui, gpu, &mut s, true));
    }
    assert_eq!(dl.tools.resizer.list.selected, vec![1]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
#[ignore]
fn shots_editor_clone() {
    use crate::editor::Editor;
    use lx_core::annotate::{PictureKind, Pt, Shape, Style};
    let Some(mut rig) = Rig::new(1280.0, 720.0, true) else { return };
    let img = fake_window(1000, 560, [0x30, 0x8C, 0xF2, 255]);
    let mut ed = Editor::new(std::sync::Arc::new(img.clone()), "test".into(), true);
    let (rect, bmp) = lx_core::annotate::clone_rect(&img, Pt::new(0.0, 0.0), Pt::new(320.0, 160.0)).unwrap();
    let key = ed.doc.add_picture(bmp);
    let _ = rect;
    ed.doc.add(Shape::Picture { a: Pt::new(560.0, 300.0), b: Pt::new(880.0, 460.0), key, kind: PictureKind::Clone }, Style::default());
    for _ in 0..3 {
        rig.frame(vec![], |ui, gpu| ed.ui(ui, gpu));
    }
    rig.save("editor-clone.png");
}

#[test]
#[ignore]
fn shots_editor_insert_image() {
    use crate::editor::Editor;
    let Some(mut rig) = Rig::new(1280.0, 720.0, true) else { return };
    let mut ed = Editor::new(std::sync::Arc::new(fake_window(1000, 560, [0x30, 0x8C, 0xF2, 255])), "test".into(), true);
    rig.frame(vec![], |ui, gpu| ed.ui(ui, gpu));
    ed.insert_image(fake_window(300, 200, [0xF2, 0x3C, 0x3C, 255]), None);
    for ev in hover(egui::pos2(640.0, 330.0)) {
        rig.frame(ev, |ui, gpu| ed.ui(ui, gpu));
    }
    rig.frame(vec![], |ui, gpu| ed.ui(ui, gpu));
    rig.save("editor-insert-image.png");
}

#[test]
#[ignore]
fn shots_editor_cursor() {
    use crate::editor::{cursor_picture, Editor};
    use lx_core::annotate::{PictureKind, Pt, Shape, Style};
    let Some(mut rig) = Rig::new(1280.0, 720.0, true) else { return };
    let mut ed = Editor::new(std::sync::Arc::new(fake_window(1000, 560, [0x30, 0x8C, 0xF2, 255])), "test".into(), true);
    for (n, kind) in [1u8, 4, 7, 12, 20, 27].into_iter().enumerate() {
        let bmp = cursor_picture(kind).unwrap();
        let (w, h) = (bmp.width() as f32, bmp.height() as f32);
        let key = ed.doc.add_shared_picture(bmp);
        let at = Pt::new(120.0 + n as f32 * 60.0, 420.0);
        ed.doc.add(Shape::Picture { a: at, b: Pt::new(at.x + w, at.y + h), key, kind: PictureKind::Cursor(kind) }, Style::default());
    }
    let key = |pressed| vec![egui::Event::Key { key: egui::Key::K, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE }];
    rig.frame(vec![], |ui, gpu| ed.ui(ui, gpu));
    rig.frame(key(true), |ui, gpu| ed.ui(ui, gpu));
    rig.frame(key(false), |ui, gpu| ed.ui(ui, gpu));
    rig.frame(vec![], |ui, gpu| ed.ui(ui, gpu));
    for ev in click(egui::pos2(660.0, 68.0)) {
        rig.frame(ev, |ui, gpu| ed.ui(ui, gpu));
    }
    for _ in 0..3 {
        rig.frame(vec![], |ui, gpu| ed.ui(ui, gpu));
    }
    rig.save("editor-cursor.png");
}


/// ShareX's Video converter: empty, then with an input, VP9 quality and a result.
#[test]
#[ignore]
fn shots_video_converter() {
    use crate::videoconv::{Choice, Codec, OutputInfo, VideoConverterWin};
    for dark in [true, false] {
        let Some(mut rig) = Rig::new(850.0, 550.0, dark) else { return };
        let mut s = Settings::default();
        let mut w = VideoConverterWin::default();
        w.set_for_test(Choice { input: String::new(), folder: String::new(), name: String::new(), codec: Codec::X264, use_bitrate: false, quality: 23.0, bitrate: 3000.0, auto_open: true }, "Choose a video or animation to get started.", None);
        for _ in 0..3 {
            rig.frame(vec![], |ui, _| w.show(ui, &mut s, dark));
        }
        rig.save(if dark { "video-converter-empty.png" } else { "video-converter-empty-light.png" });
    }
    let Some(mut rig) = Rig::new(850.0, 550.0, true) else { return };
    let mut s = Settings::default();
    let mut w = VideoConverterWin::default();
    let dir = r"C:\Users\me\Videos\LawyerX";
    w.set_for_test(
        Choice { input: format!(r"{dir}\Code_2026-12-03_10-12-44.mp4"), folder: dir.into(), name: "Code_2026-12-03_10-12-44-output".into(), codec: Codec::Vp9, use_bitrate: false, quality: 31.0, bitrate: 3000.0, auto_open: true },
        &format!(r"Conversion complete: {dir}\Code_2026-12-03_10-12-44-output.webm"),
        Some(OutputInfo { size: 4_820_113, bitrate: Some(1284.0), resolution: Some((1920, 1080)) }),
    );
    for _ in 0..3 {
        rig.frame(vec![], |ui, _| w.show(ui, &mut s, true));
    }
    rig.save("video-converter-result.png");
}

/// ShareX's Video thumbnailer with a video chosen (dark), and with its error (light).
#[test]
#[ignore]
fn shots_video_thumbnailer() {
    use crate::videothumb::VideoThumbnailerWin;
    for dark in [true, false] {
        let Some(mut rig) = Rig::new(900.0, 650.0, dark) else { return };
        let mut s = Settings::default();
        let mut w = VideoThumbnailerWin::default();
        let error = if dark { "" } else { "No thumbnails were created. Check that the video is valid and FFmpeg can read it." };
        w.set_for_test(&s, r"C:\Users\me\Videos\LawyerX\Code_2026-12-03_10-12-44.mp4", error);
        for _ in 0..3 {
            rig.frame(vec![], |ui, _| w.show(ui, &mut s, dark));
        }
        rig.save(if dark { "video-thumbnailer.png" } else { "video-thumbnailer-light.png" });
    }
}

/// ShareX's Screen recording options: its four tabs (a slow x264 preset shows the warning).
#[test]
#[ignore]
fn shots_ffmpeg_options() {
    use crate::ffmpegopts::FFmpegOptionsWin;
    let mut s = Settings::default();
    s.task_mut().set("CaptureSettings.FFmpegOptions.x264_Preset", "slow");
    for (tab, name) in [(0, "ffmpeg-options-sources.png"), (1, "ffmpeg-options-video.png"), (2, "ffmpeg-options-audio.png"), (3, "ffmpeg-options-advanced.png")] {
        let Some(mut rig) = Rig::new(940.0, 720.0, true) else { return };
        let mut w = FFmpegOptionsWin::default();
        w.set_tab(tab);
        for _ in 0..4 {
            rig.frame(vec![], |ui, _| w.show(ui, &mut s, true));
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        rig.save(name);
    }
    let Some(mut rig) = Rig::new(940.0, 720.0, false) else { return };
    let mut w = FFmpegOptionsWin::default();
    w.set_tab(0);
    for _ in 0..4 {
        rig.frame(vec![], |ui, _| w.show(ui, &mut s, false));
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    rig.save("ffmpeg-options-sources-light.png");
}

/// ShareX's Animated GIF maker: empty, then with three images, the preview and a message.
#[test]
#[ignore]
fn shots_gif_maker() {
    use crate::gifmaker::GifMakerWin;
    let Some(mut rig) = Rig::new(1120.0, 650.0, true) else { return };
    let mut w = GifMakerWin::default();
    for _ in 0..3 {
        rig.frame(vec![], |ui, _| w.show(ui, true));
    }
    rig.save("gif-maker-empty.png");
    let dir = std::env::temp_dir().join(format!("lx-shot-gifmaker-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut files = Vec::new();
    for (i, c) in [[0xE6, 0x99, 0x08, 255], [0x5A, 0xB5, 0x79, 255], [0x44, 0x44, 0xEF, 255]].iter().enumerate() {
        let mut b = Bitmap::filled(640, 400, *c);
        for y in 150..250 {
            for x in (100 + i as u32 * 150)..(200 + i as u32 * 150) {
                b.set_pixel(x, y, [255, 255, 255, 255]);
            }
        }
        let f = dir.join(format!("Frame_{:02}.png", i + 1));
        std::fs::write(&f, lx_core::encode::png_bytes(&b, lx_core::encode::PngEffort::Fast).unwrap()).unwrap();
        files.push(f);
    }
    w.add_files(files, 0.0);
    let ctx = rig.ctx.clone();
    w.load_preview_now(&ctx);
    for _ in 0..3 {
        rig.frame(vec![], |ui, _| w.show(ui, true));
    }
    rig.save("gif-maker.png");
    let _ = std::fs::remove_dir_all(&dir);
}

/// ShareX's Animated GIF trimmer: empty, then a GIF with a selection and a crop.
#[test]
#[ignore]
fn shots_gif_trimmer() {
    use crate::giftrim::GifTrimmerWin;
    let Some(mut rig) = Rig::new(900.0, 720.0, true) else { return };
    let mut w = GifTrimmerWin::default();
    for _ in 0..3 {
        rig.frame(vec![], |ui, _| w.show(ui, true));
    }
    rig.save("gif-trimmer-empty.png");
    let dir = std::env::temp_dir().join(format!("lx-shot-giftrim-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("Code_2026-12-03_10-12-44.gif");
    crate::giftrim::test_gif(&f, 14);
    let ctx = rig.ctx.clone();
    w.load_now(&f, &ctx);
    w.select_for_test(3, 11, Some((8, 6, 40, 28)));
    for _ in 0..6 {
        rig.frame(vec![], |ui, _| w.show(ui, true));
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    rig.save("gif-trimmer.png");
    let Some(mut rig) = Rig::new(900.0, 720.0, false) else { return };
    let mut w = GifTrimmerWin::default();
    let ctx = rig.ctx.clone();
    w.load_now(&f, &ctx);
    for _ in 0..6 {
        rig.frame(vec![], |ui, _| w.show(ui, false));
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    rig.save("gif-trimmer-light.png");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A short test clip made by the ffmpeg on this PC (headless), if there is one.
fn test_clip(dir: &std::path::Path, seconds: u32) -> Option<std::path::PathBuf> {
    let exe = crate::ffmpeg::locate(&crate::tasksettings::TaskDoc::default())?;
    let clip = dir.join("Code_2026-12-03_10-12-44.mp4");
    let (ok, _) = crate::ffmpeg::run_to_end(&exe, &format!("-hide_banner -f lavfi -i testsrc2=size=1280x720:rate=30 -t {seconds} -pix_fmt yuv420p -y \"{}\"", clip.display()), std::time::Duration::from_secs(60));
    ok.then_some(clip)
}

/// ShareX's Video player: empty, then a clip (muted, paused) with its bar.
#[test]
#[ignore]
fn shots_video_player() {
    use crate::videoplayer::VideoPlayerWin;
    let Some(mut rig) = Rig::new(960.0, 600.0, true) else { return };
    let mut w = VideoPlayerWin::default();
    for _ in 0..3 {
        rig.frame(vec![], |ui, _| w.show(ui, true));
    }
    rig.save("video-player-empty.png");
    let dir = std::env::temp_dir().join(format!("lx-shot-player-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let Some(clip) = test_clip(&dir, 4) else { return };
    w.test_muted = true;
    let ctx = rig.ctx.clone();
    w.load(clip, &ctx);
    assert!(w.wait_loaded(&ctx), "the clip plays");
    w.pause_for_test();
    for _ in 0..4 {
        rig.frame(hover(pos2(480.0, 300.0)).concat(), |ui, _| w.show(ui, true));
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    rig.save("video-player.png");
    drop(w);
    let _ = std::fs::remove_dir_all(&dir);
}

/// ShareX's Video trimmer: empty, then a clip (muted) with a selection and its filmstrip.
#[test]
#[ignore]
fn shots_video_trimmer() {
    use crate::videotrim::VideoTrimmerWin;
    let Some(mut rig) = Rig::new(900.0, 720.0, true) else { return };
    let mut s = Settings::default();
    let mut w = VideoTrimmerWin::default();
    for _ in 0..3 {
        rig.frame(vec![], |ui, _| w.show(ui, &mut s, true));
    }
    rig.save("video-trimmer-empty.png");
    let dir = std::env::temp_dir().join(format!("lx-shot-vtrim-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let Some(clip) = test_clip(&dir, 12) else { return };
    w.test_muted = true;
    let ctx = rig.ctx.clone();
    w.load(clip, &ctx);
    assert!(w.wait_loaded(&ctx), "the clip opens");
    w.select_for_test(2.5, 9.0);
    for _ in 0..6 {
        rig.frame(vec![], |ui, _| w.show(ui, &mut s, true));
        std::thread::sleep(std::time::Duration::from_millis(40));
    }
    rig.save("video-trimmer.png");
    drop(w);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The Video thumbnailer at ShareX's minimum size, with the custom folder row: rows are cut at
/// the panel's edge, not drawn over the footer.
#[test]
#[ignore]
fn shots_video_thumbnailer_small() {
    use crate::videothumb::VideoThumbnailerWin;
    let Some(mut rig) = Rig::new(760.0, 580.0, true) else { return };
    let mut s = Settings::default();
    let mut w = VideoThumbnailerWin::default();
    w.set_for_test(&s, r"C:\Users\me\Videos\clip.mp4", "");
    for _ in 0..3 {
        rig.frame(vec![], |ui, _| w.show(ui, &mut s, true));
    }
    rig.save("video-thumbnailer-small.png");
}

/// ShareX's quick task menu with its default presets.
#[test]
#[ignore]
fn shots_quick_task_menu() {
    use crate::quicktask::{defaults, QuickMenu};
    let mut menu = QuickMenu::new(&defaults());
    // The window is the menu's size.
    let Some(mut probe) = Rig::new(400.0, 600.0, true) else { return };
    let mut size = egui::Vec2::ZERO;
    probe.frame(vec![], |ui, _| size = menu.size(ui.ctx()));
    for dark in [true, false] {
        let Some(mut rig) = Rig::new(size.x, size.y, dark) else { return };
        for events in hover(pos2(40.0, 3.0 + 28.0 + 5.0 + 28.0 + 14.0)) {
            rig.frame(events, |ui, _| menu.ui(ui, dark));
        }
        rig.save(if dark { "quick-task-menu-dark.png" } else { "quick-task-menu-light.png" });
    }
    assert!(menu.result.is_none());
}

/// ShareX's quick task menu editor, its item editor (Add...) and its reset question.
#[test]
#[ignore]
fn shots_quick_task_editor() {
    let mut doc = crate::appsettings::AppDoc::default();
    let mut e = crate::quicktask::QuickTaskEditor::default();
    let Some(mut rig) = Rig::new(760.0, 640.0, true) else { return };
    for _ in 0..2 {
        rig.frame(vec![], |ui, _| e.show(ui, &mut doc, true));
    }
    rig.save("quick-task-editor.png");
    // Edit... on the first preset.
    for events in click(pos2(12.0 + 8.0 + 80.0 + 6.0 + 30.0, 8.0 + 17.0)) {
        rig.frame(events, |ui, _| e.show(ui, &mut doc, true));
    }
    rig.frame(vec![], |ui, _| e.show(ui, &mut doc, true));
    rig.save("quick-task-editor-item.png");
    rig.frame(vec![egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }], |ui, _| e.show(ui, &mut doc, true));
    // Reset... at the far right.
    for events in click(pos2(760.0 - 12.0 - 8.0 - 30.0, 8.0 + 17.0)) {
        rig.frame(events, |ui, _| e.show(ui, &mut doc, true));
    }
    rig.save("quick-task-editor-reset.png");
}

/// ShareX's start screen, in both themes.
#[test]
#[ignore]
fn shots_start_screen() {
    for dark in [true, false] {
        let mut doc = crate::appsettings::AppDoc::default();
        if !dark {
            crate::startscreen::set_theme_choice(&mut doc, "Light");
        }
        let mut s = crate::startscreen::StartScreen::default();
        let Some(mut rig) = Rig::new(crate::startscreen::WIDTH, crate::startscreen::height(), dark) else { return };
        for _ in 0..2 {
            rig.frame(vec![], |ui, _| s.show(ui, &mut doc, false, dark));
        }
        rig.save(if dark { "start-screen-dark.png" } else { "start-screen-light.png" });
        // Nothing here writes the start-with-Windows setting; only a click asks for it.
        assert!(s.requests.iter().all(|r| !matches!(r, crate::startscreen::StartRequest::SetAutostart(_))));
    }
}

/// The main window's task right-click menu for a saved image with a URL, with Copy open.
#[test]
#[ignore]
fn shots_task_menu() {
    let dir = std::env::temp_dir().join(format!("lx-shot-taskmenu-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("LawyerX_001.png");
    std::fs::write(&f, b"x").unwrap();
    let mut e = entries().remove(0);
    e.path = Some(f.display().to_string());
    e.url = Some("https://i.example.com/u/LawyerX_001.png".into());
    let items = crate::mainwin::task_menu_for_shot(&e, std::slice::from_ref(&e), false);
    let Some(mut rig) = Rig::new(640.0, 760.0, true) else { return };
    let mut popup = crate::menus::Popup::new(egui::Id::NULL.with("shot-task-menu"), pos2(10.0, 10.0), items);
    // Hover Copy (the second row) to open its submenu.
    let at = pos2(60.0, 10.0 + 3.0 + 28.0 + 14.0);
    for events in hover(at).into_iter().chain((0..4).map(|_| vec![egui::Event::PointerMoved(at)])) {
        rig.frame(events, |ui, _| {
            crate::menus::show(ui.ctx(), &mut popup, true);
        });
    }
    rig.save("task-menu.png");
    std::fs::remove_dir_all(&dir).ok();
}

/// The start screen on a short screen: the content scrolls above the footer.
#[test]
#[ignore]
fn shots_start_screen_short() {
    let mut doc = crate::appsettings::AppDoc::default();
    let mut s = crate::startscreen::StartScreen::default();
    let Some(mut rig) = Rig::new(crate::startscreen::WIDTH, 560.0, true) else { return };
    for _ in 0..2 {
        rig.frame(vec![], |ui, _| s.show(ui, &mut doc, false, true));
    }
    rig.save("start-screen-short.png");
}

/// Runs the image effects window until its preview has the full-size result.
fn settle_effects(rig: &mut Rig, w: &mut crate::fxwin::FxMain) {
    for _ in 0..400 {
        rig.frame(vec![], |ui, gpu| w.show(ui, gpu, true));
        if w.settled_for_test() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(15));
    }
    rig.frame(vec![], |ui, gpu| w.show(ui, gpu, true));
}

/// A preset of several effects, for the image effects shots.
fn neon_preset() -> lx_core::effects::Preset {
    use lx_core::effects::{Effect, Kind, Preset, Val};
    let mut glow = Effect::new(Kind::Glow, 2);
    glow.set("Size", Val::Num(16.0));
    glow.set("UseGradient", Val::Bool(true));
    let mut corners = Effect::new(Kind::RoundedCorners, 0);
    corners.set("CornerRadius", Val::Num(18.0));
    let mut text = Effect::new(Kind::Text, 1);
    text.set("Text", Val::Text("LawyerX".into()));
    text.set("Placement", Val::Enum(512));
    text.set("Offset", Val::Pair(0, 24));
    text.set("UseGradient", Val::Bool(true));
    text.set("Outline", Val::Bool(true));
    text.set("OutlineColor", Val::Color(lx_core::effects::Color::argb(255, 20, 20, 20)));
    let mut sat = Effect::new(Kind::Saturation, 0);
    sat.set("Value", Val::Num(1.4));
    sat.enabled = false;
    Preset { name: "Neon".into(), effects: vec![corners, glow, text, sat], extra: Default::default() }
}

/// ShareX's Image effects window in tool mode: ShareX's default preset on a capture, the
/// Text watermark's options, then the Add effect menu with its Filters list.
#[test]
#[ignore]
fn shots_image_effects_window() {
    use crate::fxwin::{FxMain, Mode};
    let Some(mut rig) = Rig::new(1180.0, 760.0, true) else { return };
    let src = std::sync::Arc::new(fake_window(1600, 1000, [0xE0, 0x90, 0x30, 255]));
    let presets = vec![lx_core::effects::Preset::sharex_default(), neon_preset()];
    let mut w = FxMain::new(Some(src), presets, 0, Mode::Tool, r"C:\Users\me\Pictures\LawyerX\Code_01.png".into(), true);
    w.select_effect_for_test(1);
    settle_effects(&mut rig, &mut w);
    rig.save("image-effects.png");
    // Add effect (the first of the six buttons under the list), then Filters.
    for events in click(pos2(52.0, 661.0)) {
        rig.frame(events, |ui, gpu| w.show(ui, gpu, true));
    }
    for events in hover(pos2(80.0, 790.0 - 100.0)) {
        rig.frame(events, |ui, gpu| w.show(ui, gpu, true));
    }
    rig.save("image-effects-add.png");
}

/// The preset window (Task settings > Image effects configuration...): ShareX's sample image
/// with a Neon preset, the Glow's options and its gradient editor.
#[test]
#[ignore]
fn shots_image_effects_presets() {
    use crate::fxwin::{FxMain, Mode};
    let Some(mut rig) = Rig::new(1180.0, 760.0, true) else { return };
    let mut w = FxMain::new(None, vec![neon_preset()], 0, Mode::Presets, String::new(), true);
    w.select_effect_for_test(1);
    settle_effects(&mut rig, &mut w);
    rig.save("image-effects-presets.png");
    w.open_gradient_for_test(4);
    for _ in 0..3 {
        rig.frame(vec![], |ui, gpu| w.show(ui, gpu, true));
    }
    rig.save("image-effects-gradient.png");
    // Editor mode (after capture): Continue and Cancel.
    let src = std::sync::Arc::new(fake_window(1200, 700, [0x40, 0xB0, 0x60, 255]));
    let mut e = FxMain::new(Some(src), vec![lx_core::effects::Preset::sharex_default()], 0, Mode::Editor, String::new(), true);
    settle_effects(&mut rig, &mut e);
    rig.save("image-effects-editor.png");
}

/// ShareX's Package image effect window, after a refused package.
#[test]
#[ignore]
fn shots_image_effect_packager() {
    let (w, h) = crate::fxpack::SIZE;
    let Some(mut rig) = Rig::new(w, h, true) else { return };
    let mut p = crate::fxpack::Packager::new("{}".into(), "Neon", std::path::PathBuf::from(r"C:\Users\me\Documents\LawyerX\ImageEffects"));
    for _ in 0..3 {
        rig.frame(vec![], |ui, _| p.show(ui, true));
    }
    rig.save("image-effect-packager.png");
    p.status = "A package already exists at this path. Enable overwrite to replace it.".into();
    rig.frame(vec![], |ui, _| p.show(ui, true));
    rig.save("image-effect-packager-status.png");
}

/// ShareX's image effects Confirmation window (Clear effects).
#[test]
#[ignore]
fn shots_image_effects_confirmation() {
    let (w, h) = crate::fxconfirm::SIZE;
    let Some(mut rig) = Rig::new(w, h, true) else { return };
    let mut c = crate::fxconfirm::Confirm::new("Clear all effects from the selected preset?");
    for _ in 0..3 {
        rig.frame(vec![], |ui, _| c.show(ui, true));
    }
    rig.save("image-effects-confirmation.png");
}

/// ShareX's MessageBox: an information note, the delete question with its check box, and a
/// long error that scrolls.
#[test]
#[ignore]
fn shots_message_box() {
    use crate::msgbox::{Buttons, Icon, MsgBox};
    let cases = [
        ("message-box-info.png", MsgBox::new("Clipboard does not contain an image.", "LawyerX - Pin to screen", Buttons::Ok, Icon::Information), true),
        ("message-box-delete.png", MsgBox::new("Do you really want to delete this file?", "LawyerX - File delete confirmation", Buttons::YesNo, Icon::None).with_check("Don't remind me again"), true),
        ("message-box-error-light.png", MsgBox::new(format!("Rename file error:\r\n{}", "The process cannot access the file because it is being used by another process. (os error 32) ".repeat(3)), "LawyerX - Error", Buttons::Ok, Icon::Error), false),
        ("message-box-warning.png", MsgBox::new("Hotkey registration failed:\n\nCtrl + Print Screen\nAlt + Print Screen\n\nAnother program is using these keys.", "LawyerX - Hotkey registration failed", Buttons::YesNoCancel, Icon::Warning), true),
    ];
    for (name, mut m, dark) in cases {
        let Some(mut probe) = Rig::new(480.0, 200.0, dark) else { return };
        probe.frame(vec![], |_, _| {});
        let h = m.height(&probe.ctx);
        let Some(mut rig) = Rig::new(crate::msgbox::WIDTH, h, dark) else { return };
        for _ in 0..2 {
            rig.frame(vec![], |ui, _| m.ui(ui, dark));
        }
        rig.save(name);
    }
}

/// ShareX's InputBox and OutputBox.
#[test]
#[ignore]
fn shots_input_output_box() {
    let (w, h) = crate::inputbox::SIZE;
    let Some(mut rig) = Rig::new(w, h, true) else { return };
    let mut b = crate::inputbox::InputBox::new("Subdomain", Some("images"), None, None);
    for _ in 0..3 {
        rig.frame(vec![], |ui, _| b.ui(ui, true));
    }
    rig.save("input-box.png");
    let (w, h) = crate::outputbox::SIZE;
    let Some(mut rig) = Rig::new(w, h, true) else { return };
    let text = (1..=60).map(|i| format!("{i:>3}  {{\"status\": 200, \"url\": \"https://i.example.com/{i:04}.png\", \"delete\": \"https://example.com/d/{i:04}\"}}")).collect::<Vec<_>>().join("\n");
    let mut b = crate::outputbox::OutputBox::new(text, "Response", false);
    for _ in 0..3 {
        rig.frame(vec![], |ui, _| b.ui(ui, true));
    }
    rig.save("output-box.png");
}

/// ShareX's ErrorWindow for an unexpected error (Continue, Quit) and for upload errors (OK).
#[test]
#[ignore]
fn shots_error_window() {
    let (w, h) = crate::errorwin::SIZE;
    let log = std::env::temp_dir().join("lx-shots-error.log");
    let _ = std::fs::write(&log, "x");
    let trace = "thread 'main' panicked at crates/lawyerx/src/editor.rs:812:9:\nindex out of bounds: the len is 3 but the index is 7\nstack backtrace:\n   0: std::panicking::begin_panic_handler\n   1: core::panicking::panic_fmt\n   2: lawyerx::editor::Editor::apply\n   3: lawyerx::app::App::render\n\nLawyerX 0.1.0";
    for (name, unhandled, dark) in [("error-window.png", true, true), ("error-window-upload-light.png", false, false)] {
        let Some(mut rig) = Rig::new(w, h, dark) else { return };
        let mut e = crate::errorwin::ErrorWin::new(if unhandled { "index out of bounds: the len is 3 but the index is 7" } else { "Upload errors" }, if unhandled { trace } else { "Custom uploader: 403 Forbidden\r\n{\"error\": \"bad key\"}" }, Some(log.to_string_lossy().into_owned()), None, unhandled);
        for _ in 0..3 {
            rig.frame(vec![], |ui, _| e.ui(ui, dark));
        }
        rig.save(name);
    }
    let _ = std::fs::remove_file(&log);
}

/// ShareX's image viewer: the second of three images in a folder (both arrows), then an image
/// handed over in memory, zoomed in, in the light theme.
#[test]
#[ignore]
fn shots_image_viewer() {
    use crate::imageviewer::ImageViewer;
    let dir = std::env::temp_dir().join("lx-shots-viewer");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (i, accent) in [[0x30, 0x8C, 0xF2, 255], [0xE5, 0x53, 0x35, 255], [0x2F, 0xB3, 0x6A, 255]].into_iter().enumerate() {
        let png = lx_core::encode::png_bytes(&fake_window(1600, 900, accent), lx_core::encode::PngEffort::Fast).unwrap();
        std::fs::write(dir.join(format!("LawyerX_2026-12-0{}_10-00-00.png", i + 1)), png).unwrap();
    }
    let Some(mut rig) = Rig::new(1280.0, 720.0, true) else { return };
    let mut v = ImageViewer::file(&dir.join("LawyerX_2026-12-02_10-00-00.png")).unwrap();
    for _ in 0..3 {
        rig.frame(vec![], |ui, gpu| v.ui(ui, gpu, true));
    }
    rig.save("image-viewer.png");
    let Some(mut rig) = Rig::new(1280.0, 720.0, false) else { return };
    let mut v = ImageViewer::bitmap(std::sync::Arc::new(fake_window(640, 360, [0x9B, 0x5D, 0xE5, 255])), Some("QR code".into())).unwrap();
    let at = pos2(500.0, 300.0);
    let wheel = egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: vec2(0.0, 3.0), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Wheel, modifiers: egui::Modifiers::CTRL };
    for events in [vec![egui::Event::PointerMoved(at)], vec![egui::Event::Key { key: egui::Key::A, physical_key: None, pressed: false, repeat: false, modifiers: egui::Modifiers::CTRL }, wheel], vec![]] {
        rig.frame(events, |ui, gpu| v.ui(ui, gpu, false));
    }
    rig.save("image-viewer-zoom-light.png");
    let _ = std::fs::remove_dir_all(&dir);
}

/// ShareX's colour picker: a colour from the clipboard with red as previous and some recent
/// colours; then the standard colours in Saturation mode, light, with the Copy menu open.
#[test]
#[ignore]
fn shots_color_picker() {
    use crate::colorpicker::ColorPicker;
    let recent: Vec<[u8; 4]> = (0..20u8).map(|i| [i.wrapping_mul(53), 255 - i * 9, i.wrapping_mul(97), 255]).collect();
    let mut p = ColorPicker::new(recent, true, Some("#2D8CF0"));
    let Some(mut rig) = Rig::new(790.0, p.height(), true) else { return };
    for _ in 0..3 {
        rig.frame(vec![], |ui, gpu| p.ui(ui, gpu, true));
    }
    rig.save("color-picker.png");
    let mut p = ColorPicker::new(vec![], false, None);
    p.mode = crate::colorpicker::Mode::Saturation;
    p.set([0xE5, 0x53, 0x35, 200]);
    let Some(mut rig) = Rig::new(790.0, p.height(), false) else { return };
    rig.frame(vec![], |ui, gpu| p.ui(ui, gpu, false));
    // The Copy button: the third cell of the fifth row on the right.
    let at = pos2(790.0 - 16.0 - 13.0 - 40.0, 16.0 + 13.0 + 4.0 * (17.0 + 4.0 + 40.0 + 9.0) + 17.0 + 4.0 + 20.0);
    for events in click(at) {
        rig.frame(events, |ui, gpu| p.ui(ui, gpu, false));
    }
    rig.frame(vec![], |ui, gpu| p.ui(ui, gpu, false));
    rig.save("color-picker-light-copy.png");
}

/// ShareX's Print options window (from the settings: Print greyed), and its preview.
#[test]
#[ignore]
fn shots_print_window() {
    use crate::printwin::{PrintPreview, PrintSettings, PrintWin};
    let s = PrintSettings { margin: 5, auto_rotate: true, auto_scale: true, allow_enlarge: false, center: false, show_dialog: true, printer: String::new() };
    let image = std::sync::Arc::new(fake_window(1600, 900, [0x30, 0x8C, 0xF2, 255]));
    let Some(mut rig) = Rig::new(crate::printwin::WIDTH, crate::printwin::HEIGHT, true) else { return };
    let mut w = PrintWin::new(image.clone(), s.clone(), true);
    for _ in 0..3 {
        rig.frame(vec![], |ui, _| w.ui(ui, true));
    }
    rig.save("print-window.png");
    let Some(mut rig) = Rig::new(crate::printwin::WIDTH, crate::printwin::HEIGHT, false) else { return };
    let mut w = PrintWin::new(image.clone(), PrintSettings { auto_scale: false, show_dialog: false, ..s.clone() }, false);
    for _ in 0..3 {
        rig.frame(vec![], |ui, _| w.ui(ui, false));
    }
    rig.save("print-window-light.png");
    let (pw, ph) = crate::printwin::PREVIEW_SIZE;
    let Some(mut rig) = Rig::new(pw, ph, true) else { return };
    let mut v = PrintPreview::new(image, PrintSettings { center: true, ..s }, (850, 1100));
    for _ in 0..2 {
        rig.frame(vec![], |ui, gpu| v.ui(ui, gpu, true));
    }
    rig.save("print-preview.png");
}

/// ShareX's Stats window over a year of made-up history: the window as it opens, and the
/// whole page as Share pictures it (light).
#[test]
#[ignore]
fn shots_stats_window() {
    use crate::clock::{Duration, NaiveDate};
    use crate::stats::Stats;
    let apps = ["Code", "chrome", "Discord", "explorer", "RobloxStudioBeta", "Figma", "Slack", "notepad", "obs64"];
    let exts = ["png", "png", "png", "jpg", "mp4", "gif", "png", "webp"];
    let entries: Vec<lx_core::history::Entry> = (0..1400u32)
        .map(|i| {
            let ext = exts[(i * 7 % 8) as usize];
            lx_core::history::Entry { id: i as i64, created_ms: 0, kind: lx_core::history::MediaKind::Image, path: Some(format!("C:/x/{i}.{ext}")), width: 1, height: 1, bytes: 1, app: apps[(i * i % 9) as usize].into(), title: String::new(), text: String::new(), url: None, tags: vec![], pinned: false }
        })
        .collect();
    let today = NaiveDate::from_ymd_opt(2026, 12, 3).unwrap();
    let items: Vec<_> = entries
        .iter()
        .enumerate()
        .filter_map(|(i, e)| {
            let back = (i as i64 * 37 % 420) - (i as i64 % 3) * 30;
            let day = today - Duration::days(back.max(0));
            let hour = [9, 10, 11, 14, 15, 16, 21, 2][i % 8] as u32;
            (back % 11 != 0 || i % 5 == 0).then(|| (day.and_hms_opt(hour, 15, 0).unwrap(), e, None))
        })
        .collect();
    let s = Stats::calculate(&items, today.and_hms_opt(18, 0, 0).unwrap(), 1);
    let mut w = crate::statswin::StatsWin::default();
    w.set(s);
    let Some(mut rig) = Rig::new(1060.0, 900.0, true) else { return };
    for _ in 0..3 {
        rig.frame(vec![], |ui, _| w.ui(ui, true));
    }
    rig.save("stats.png");
    let h = w.page_height();
    let Some(mut rig) = Rig::new(1060.0, h, false) else { return };
    for _ in 0..2 {
        rig.frame(vec![], |ui, _| w.snapshot(ui, false));
    }
    rig.save("stats-share-light.png");
}

/// ShareX's Display diagnostics window for two monitors at different scales.
#[test]
#[ignore]
fn shots_display_diagnostics() {
    let (info, extra) = crate::displaydiag::tests::sample();
    for (name, dark) in [("display-diagnostics.png", true), ("display-diagnostics-light.png", false)] {
        let mut w = crate::displaydiag::DisplayDiagWin::default();
        w.report = Some(crate::displaydiag::build(&info, &extra));
        let (sw, sh) = crate::displaydiag::SIZE;
        let Some(mut rig) = Rig::new(sw, sh, dark) else { return };
        for _ in 0..3 {
            rig.frame(vec![], |ui, _| w.ui(ui, dark));
        }
        if !dark {
            w.status("Copied the report to the clipboard.");
            for _ in 0..2 {
                rig.frame(vec![], |ui, _| w.ui(ui, dark));
            }
        }
        rig.save(name);
    }
}

/// ShareX's icon pack prompt, Modern chosen (dark), then Legacy (light).
#[test]
#[ignore]
fn shots_icon_pack_prompt() {
    for (name, legacy, dark) in [("icon-pack-prompt.png", false, true), ("icon-pack-prompt-legacy-light.png", true, false)] {
        let Some(mut rig) = Rig::new(crate::iconpack::WIDTH, crate::iconpack::HEIGHT, dark) else { return };
        let mut w = crate::iconpack::IconPackPrompt::default();
        for _ in 0..3 {
            rig.frame(vec![], |ui, _| w.ui(ui, legacy, dark));
        }
        rig.save(name);
    }
}

/// ShareX's Mouse highlighter window: stopped, then on while a recording runs.
#[test]
#[ignore]
fn shots_mouse_highlighter_window() {
    let (w, h) = crate::mhwin::SIZE;
    let Some(mut rig) = Rig::new(w, h, true) else { return };
    let mut s = settings();
    let mut win = crate::mhwin::MouseHighlighterWin::default();
    for _ in 0..3 {
        rig.frame(vec![], |ui, _| win.show(ui, &mut s, true, false, false));
    }
    rig.save("mouse-highlighter.png");
    for _ in 0..2 {
        rig.frame(vec![], |ui, _| win.show(ui, &mut s, true, true, true));
    }
    rig.save("mouse-highlighter-recording.png");
}
