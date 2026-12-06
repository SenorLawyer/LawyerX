//! ShareX's OCR window (ShareX.Tools/Tools/OCR/OCRWindow.axaml and ShareX.Tools/Controls/
//! OCRPreview.cs): the image on a recessed canvas with a box over every piece of text it read
//! (hover shows the text, a click copies it, the wheel zooms, a drag pans), and beside it the result
//! with ShareX's options, web services and Copy all. Spec: docs/port/utility-tools-spec.md
//! section 11.

use crate::commands::{Cmd, Dialog};
use crate::mainwin::Request;
use crate::settings::Settings;
use crate::sx::Sx;
use crate::tasksettings::TaskDoc;
use crate::tools::{Out, Pick, PickKind, Tool};
use crate::toolui::{self as tu, BoxOpts, CONTROL_H};
use egui::{pos2, vec2, Align2, Color32, CornerRadius, Id, Pos2, Rect, Sense, Stroke, StrokeKind, TextureHandle, Ui, Vec2};
use lx_core::ocr::{lines_text, text_lines, TextLine, TextRegion};
use lx_core::Bitmap;
use std::sync::{Arc, Mutex};

const KEY: &str = "CaptureSettings.OCROptions";
const ERROR: Color32 = Color32::from_rgb(0xEF, 0x44, 0x44);
const MAX_FIT_ZOOM: f32 = 4.0;
const MAX_ZOOM_SCALE: f32 = 32.0;
const WHEEL_ZOOM: f32 = 1.25;
const PANEL_W: f32 = 420.0;
const PANEL_MIN_W: f32 = 300.0;
/// The image's room inside the canvas (left, top, right, bottom): the toolbar sits at the bottom.
const PREVIEW_PAD: [f32; 4] = [28.0, 28.0, 28.0, 84.0];

/// OCROptions.DefaultServiceLinks.
pub const DEFAULT_SERVICES: [(&str, &str); 6] = [
    ("Google Translate", "https://translate.google.com/?sl=auto&tl=en&text={0}&op=translate"),
    ("Google Search", "https://www.google.com/search?q={0}"),
    ("Google Images", "https://www.google.com/search?q={0}&tbm=isch"),
    ("Bing", "https://www.bing.com/search?q={0}"),
    ("DuckDuckGo", "https://duckduckgo.com/?q={0}"),
    ("DeepL", "https://www.deepl.com/translator#auto/en/{0}"),
];

/// OCROptions, as kept in the task settings.
#[derive(Clone, Debug, PartialEq)]
pub struct Opts {
    pub single_line: bool,
    pub separate_paragraphs: bool,
    pub silent: bool,
    pub auto_copy: bool,
    pub services: Vec<(String, String)>,
    pub close_after_service: bool,
    pub selected_service: usize,
    pub panel_width: f64,
}

pub fn options(doc: &TaskDoc) -> Opts {
    let k = |x: &str| format!("{KEY}.{x}");
    let services = doc
        .get(&k("ServiceLinks"))
        .and_then(|v| v.as_array())
        .map(|a| a.iter().map(|s| (s.get("Name").and_then(|v| v.as_str()).unwrap_or("").to_string(), s.get("Url").and_then(|v| v.as_str()).unwrap_or("").to_string())).collect())
        .unwrap_or_else(|| DEFAULT_SERVICES.iter().map(|(n, u)| (n.to_string(), u.to_string())).collect());
    Opts {
        single_line: doc.bool(&k("SingleLine")),
        separate_paragraphs: doc.get(&k("SeparateParagraphs")).and_then(|v| v.as_bool()).unwrap_or(true),
        silent: doc.bool(&k("Silent")),
        auto_copy: doc.bool(&k("AutoCopy")),
        services,
        close_after_service: doc.bool(&k("CloseWindowAfterOpeningServiceLink")),
        selected_service: doc.num(&k("SelectedServiceLink")).max(0.0) as usize,
        panel_width: doc.num(&k("ResultPanelWidth")),
    }
}

fn store(doc: &mut TaskDoc, o: &Opts) {
    let k = |x: &str| format!("{KEY}.{x}");
    doc.set(&k("SingleLine"), o.single_line);
    doc.set(&k("SeparateParagraphs"), o.separate_paragraphs);
    doc.set(&k("AutoCopy"), o.auto_copy);
    doc.set(&k("CloseWindowAfterOpeningServiceLink"), o.close_after_service);
    doc.set(&k("SelectedServiceLink"), o.selected_service as u64);
    doc.set(&k("ResultPanelWidth"), o.panel_width);
    let links: Vec<serde_json::Value> = o.services.iter().map(|(n, u)| serde_json::json!({ "Name": n, "Url": u })).collect();
    doc.set(&k("ServiceLinks"), serde_json::Value::Array(links));
}

/// OCRServiceLinkOption.GenerateLink: the URL with "{0}" replaced by the encoded text.
pub fn service_link(url: &str, text: &str) -> Option<String> {
    (!text.trim().is_empty() && !url.trim().is_empty()).then(|| url.replace("{0}", &lx_core::ocr::url_encode(text)))
}

/// Where the image sits for a zoom and pan (OCRPreview.TryGetLayout): fitted (at most 4x),
/// centred when smaller than the room, else kept covering it. Returns the image rectangle, its
/// scale and the pan that gives it.
pub fn layout(content: Rect, size: Vec2, zoom: f32, pan: Vec2) -> Option<(Rect, f32, Vec2)> {
    if size.x <= 0.0 || size.y <= 0.0 || content.width() <= 0.0 || content.height() <= 0.0 {
        return None;
    }
    let fit = (content.width() / size.x).min(content.height() / size.y).min(MAX_FIT_ZOOM);
    let scale = fit * zoom;
    let s = size * scale;
    let centred = pos2(content.min.x + (content.width() - s.x) / 2.0, content.min.y + (content.height() - s.y) / 2.0);
    let axis = |p: f32, len: f32, start: f32, end: f32| if len <= end - start { start + (end - start - len) / 2.0 } else { p.clamp(end - len, start) };
    let x = axis(centred.x + pan.x, s.x, content.min.x, content.max.x);
    let y = axis(centred.y + pan.y, s.y, content.min.y, content.max.y);
    Some((Rect::from_min_size(pos2(x, y), s), scale, vec2(x - centred.x, y - centred.y)))
}

enum Recognized {
    Ok(Vec<TextRegion>),
    Err(String),
}

pub struct OcrWin {
    opts: Option<Opts>,
    image: Option<Arc<Bitmap>>,
    texture: Option<(bool, TextureHandle)>,
    regions: Vec<TextRegion>,
    lines: Vec<TextLine>,
    result: String,
    error: String,
    no_text: bool,
    busy: Option<Arc<Mutex<Option<Recognized>>>>,
    /// A new image, recognised on the next frame.
    pending: Option<Arc<Bitmap>>,
    /// The window waits for a region it asked for.
    awaiting_region: bool,
    region_at: Option<std::time::Instant>,
    /// The window asked for the region being taken (a hotkey's OCR did not).
    asked: bool,
    zoom: f32,
    pan: Vec2,
    drag: Option<(Pos2, Vec2)>,
    press: Option<(Pos2, Option<usize>)>,
    hovered: Option<usize>,
    copied: Option<usize>,
    editing: Option<Option<usize>>,
    menus: tu::Menus,
    pub waker: Option<crate::qrwin::Waker>,
}

impl Default for OcrWin {
    fn default() -> Self {
        Self {
            opts: None,
            image: None,
            texture: None,
            regions: Vec::new(),
            lines: Vec::new(),
            result: String::new(),
            error: String::new(),
            no_text: false,
            busy: None,
            pending: None,
            awaiting_region: false,
            region_at: None,
            asked: false,
            zoom: 1.0,
            pan: Vec2::ZERO,
            drag: None,
            press: None,
            hovered: None,
            copied: None,
            editing: None,
            menus: Default::default(),
            waker: None,
        }
    }
}

impl OcrWin {
    /// The image to read (from region capture, or the window's own Select region).
    pub fn region_result(&mut self, image: Option<Arc<Bitmap>>) {
        self.asked = false;
        if let Some(i) = image {
            self.pending = Some(i);
        }
        self.awaiting_region = true;
        if let Some(w) = &self.waker {
            w();
        }
    }

    /// The window asked for the region being taken.
    pub fn asked(&self) -> bool {
        self.asked
    }

    /// Work that ends while the window is hidden or not yet open.
    pub fn background(&mut self) -> Vec<Request> {
        let mut out = Vec::new();
        if self.region_at.is_some_and(|t| std::time::Instant::now() >= t) {
            self.region_at = None;
            out.push(Request::Cmd(Cmd::ToolRegion(Tool::Ocr)));
        }
        if std::mem::take(&mut self.awaiting_region) {
            out.push(Request::Cmd(Cmd::Dialog(Dialog::Utility(Tool::Ocr))));
        }
        out
    }

    fn busy(&self) -> bool {
        self.busy.is_some()
    }

    fn opts(&mut self) -> &mut Opts {
        self.opts.get_or_insert_with(|| options(&TaskDoc::default()))
    }

    /// RecognizeAsync, on a worker.
    fn recognize(&mut self, img: Arc<Bitmap>, ctx: &egui::Context) {
        self.image = Some(img.clone());
        self.texture = None;
        self.zoom = 1.0;
        self.pan = Vec2::ZERO;
        self.hovered = None;
        self.copied = None;
        self.error.clear();
        self.result.clear();
        self.regions.clear();
        self.lines.clear();
        self.no_text = false;
        let slot = Arc::new(Mutex::new(None));
        let (s, c) = (slot.clone(), ctx.clone());
        let _ = std::thread::Builder::new().name("lx-ocr-window".into()).spawn(move || {
            let r = match lx_platform::os::ocr::recognize(&img, None) {
                Ok(r) => Recognized::Ok(r.regions()),
                Err(e) => Recognized::Err(e.to_string()),
            };
            *s.lock().unwrap() = Some(r);
            c.request_repaint();
        });
        self.busy = Some(slot);
    }

    fn reformat(&mut self) {
        let (single, sep) = self.opts.as_ref().map(|o| (o.single_line, o.separate_paragraphs)).unwrap_or((false, true));
        self.result = lines_text(&self.lines, single, sep);
    }

    fn poll(&mut self, out: &mut Out) {
        let Some(slot) = &self.busy else { return };
        let Some(r) = slot.lock().unwrap().take() else { return };
        self.busy = None;
        match r {
            Recognized::Ok(regions) => {
                self.no_text = regions.is_empty();
                self.lines = text_lines(&regions);
                self.regions = regions;
                self.reformat();
                if self.opts.as_ref().is_some_and(|o| o.auto_copy) && !self.result.trim().is_empty() {
                    out.push(Request::CopyText(self.result.clone()));
                }
            }
            Recognized::Err(e) => self.error = e,
        }
    }

    pub fn picked(&mut self, _slot: u32, path: std::path::PathBuf) {
        match lx_platform::os::image::load(&path) {
            Ok(b) => self.pending = Some(Arc::new(b)),
            Err(e) => log::warn!("could not open {}: {e}", path.display()),
        }
    }

    fn save(&self, s: &mut Settings, out: &mut Out) {
        if let Some(o) = &self.opts {
            store(s.task_mut(), o);
            out.push(Request::SaveSettings);
        }
    }

    pub fn show(&mut self, ui: &mut Ui, s: &mut Settings, dark: bool, out: &mut Out) {
        let sx = Sx::of(dark);
        if self.opts.is_none() {
            self.opts = Some(options(s.task_doc()));
        }
        if let Some(img) = self.pending.take() {
            self.recognize(img, ui.ctx());
        }
        self.poll(out);
        let id = Id::NULL.with("ocr-window");
        let full = ui.max_rect();
        let p = ui.painter().clone();
        p.rect_filled(full, 0.0, sx.bg_main);
        let inner = full.shrink(12.0);
        let panel_w = {
            let w = self.opts().panel_width as f32;
            (if w > 0.0 { w.max(PANEL_MIN_W) } else { PANEL_W }).min(inner.width() - 12.0 - 100.0)
        };
        let sheet = Rect::from_min_max(pos2(inner.max.x - panel_w, inner.min.y), inner.max);
        let canvas = Rect::from_min_max(inner.min, pos2(sheet.min.x - 12.0, inner.max.y));
        let modal = self.editing.is_some();

        // The splitter between them.
        let split = Rect::from_min_max(pos2(canvas.max.x, inner.min.y), pos2(sheet.min.x, inner.max.y));
        let sr = ui.interact(split, id.with("splitter"), Sense::drag()).on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
        if sr.dragged() && !modal {
            let w = (inner.max.x - sr.interact_pointer_pos().map_or(sheet.min.x, |p| p.x + 6.0)).max(PANEL_MIN_W);
            self.opts().panel_width = w.round() as f64;
        }
        if sr.drag_stopped() {
            self.save(s, out);
        }

        self.canvas(ui, &sx, canvas, id, modal, out);
        self.toolbar(ui, &sx, canvas, id, modal, out);
        self.sheet(ui, &sx, sheet, id, modal, s, out);

        let menu_was_open = self.menus.is_open();
        if let Some((tag, i)) = self.menus.show(ui.ctx(), dark) {
            let i = i as usize;
            if tag == 0 {
                self.opts().selected_service = i;
                self.save(s, out);
            } else {
                self.editing = Some(Some(i));
            }
        }
        if modal {
            self.editor(ui, &sx, full, id, s, out);
        }
        // Escape leaves the service editor first, then closes.
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) && !menu_was_open {
            if self.editing.is_some() {
                self.editing = None;
                self.save(s, out);
            } else {
                out.push(Request::CloseDialog(Dialog::Utility(Tool::Ocr)));
            }
        }
    }

    fn canvas(&mut self, ui: &mut Ui, sx: &Sx, canvas: Rect, id: Id, modal: bool, out: &mut Out) {
        let p = ui.painter().with_clip_rect(canvas);
        let bg = if sx.dark { Color32::from_rgb(0x1C, 0x1C, 0x1C) } else { Color32::from_rgb(0xE9, 0xE9, 0xEC) };
        p.rect_filled(canvas, CornerRadius::same(10), bg);
        let content = Rect::from_min_max(pos2(canvas.min.x + PREVIEW_PAD[0], canvas.min.y + PREVIEW_PAD[1]), pos2(canvas.max.x - PREVIEW_PAD[2], canvas.max.y - PREVIEW_PAD[3]));
        let resp = ui.interact(canvas, id.with("preview"), Sense::click_and_drag());
        if let Some(img) = self.image.clone() {
            let size = vec2(img.width() as f32, img.height() as f32);
            let Some((rect, scale, _)) = layout(content, size, self.zoom, self.pan) else { return };
            // Enlarged pixels stay sharp; shrinking is smoothed.
            let sharp = scale > 1.0;
            if self.texture.as_ref().map(|t| t.0) != Some(sharp) {
                let ci = tu::texture_image(&img);
                let opts = if sharp { egui::TextureOptions::NEAREST } else { egui::TextureOptions::LINEAR };
                self.texture = Some((sharp, crate::gfx::load_texture(ui.ctx(), "ocr-image", ci, opts)));
            }
            p.add(egui::epaint::Shadow { offset: [0, 6], blur: 24, spread: 0, color: Color32::from_black_alpha(90) }.as_shape(rect, CornerRadius::same(6)));
            if let Some((_, t)) = &self.texture {
                p.add(egui::Shape::Rect(egui::epaint::RectShape::filled(rect, CornerRadius::same(6), Color32::WHITE).with_texture(t.id(), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)))));
            }
            let accent = sx.accent;
            if self.busy() {
                // The scan line sweeps down and up (1.4 s each way, eased).
                let t = (ui.input(|i| i.time) % 2.8) as f32 / 1.4;
                let tri = if t < 1.0 { t } else { 2.0 - t };
                let pos = (1.0 - (std::f32::consts::PI * tri).cos()) / 2.0;
                let y = rect.min.y + pos * rect.height();
                let glow = (rect.height() / 4.0).clamp(8.0, 56.0);
                let clip = p.with_clip_rect(rect.intersect(canvas));
                clip.rect_filled(rect, CornerRadius::same(6), Color32::from_black_alpha(51));
                let mut mesh = egui::Mesh::default();
                let clear = Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 0);
                let mid = Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 110);
                for (i, (yy, c)) in [(y - glow, clear), (y, mid), (y + glow, clear)].into_iter().enumerate() {
                    mesh.colored_vertex(pos2(rect.min.x, yy), c);
                    mesh.colored_vertex(pos2(rect.max.x, yy), c);
                    if i > 0 {
                        let b = (i as u32 - 1) * 2;
                        mesh.add_triangle(b, b + 1, b + 2);
                        mesh.add_triangle(b + 1, b + 3, b + 2);
                    }
                }
                clip.add(egui::Shape::mesh(mesh));
                clip.hline(rect.x_range(), y, Stroke::new(2.0, accent));
                ui.ctx().request_repaint();
            }
            // The boxes: 14 % fill, 32 % hovered, 55 % just copied, a 1.5 px outline.
            let to_screen = |b: [f32; 4]| Rect::from_min_max(pos2(rect.min.x + b[0] * scale, rect.min.y + b[1] * scale), pos2(rect.min.x + b[2] * scale, rect.min.y + b[3] * scale));
            for (i, r) in self.regions.iter().enumerate() {
                let a = if self.copied == Some(i) { 0.55 } else if self.hovered == Some(i) { 0.32 } else { 0.14 };
                let box_r = to_screen(r.bounds);
                p.rect_filled(box_r, 0.0, accent.gamma_multiply(a));
                p.rect_stroke(box_r, 0.0, Stroke::new(1.5, accent), StrokeKind::Middle);
            }
            if modal {
                return;
            }
            let pointer = ui.input(|i| i.pointer.hover_pos());
            let hit = |pt: Pos2| -> Option<usize> {
                if !rect.contains(pt) {
                    return None;
                }
                let (ix, iy) = ((pt.x - rect.min.x) / scale, (pt.y - rect.min.y) / scale);
                self.regions.iter().position(|r| ix >= r.bounds[0] && ix <= r.bounds[2] && iy >= r.bounds[1] && iy <= r.bounds[3])
            };
            // The wheel zooms around the pointer.
            let wheel: f32 = ui.input(|i| i.events.iter().map(|e| if let egui::Event::MouseWheel { delta, .. } = e { delta.y } else { 0.0 }).sum());
            if wheel != 0.0 && resp.hovered() {
                if let Some(pt) = pointer {
                    let fit = scale / self.zoom;
                    let zoom = (self.zoom * WHEEL_ZOOM.powf(wheel.signum())).clamp(1.0, (MAX_ZOOM_SCALE / fit).max(1.0));
                    if zoom != self.zoom {
                        let new_scale = fit * zoom;
                        let ip = vec2((pt.x - rect.min.x) / scale, (pt.y - rect.min.y) / scale);
                        let top_left = pt - ip * new_scale;
                        let s = size * new_scale;
                        let centred = pos2(content.min.x + (content.width() - s.x) / 2.0, content.min.y + (content.height() - s.y) / 2.0);
                        if let Some((_, _, pan)) = layout(content, size, zoom, top_left - centred) {
                            self.zoom = zoom;
                            self.pan = pan;
                        }
                    }
                }
            }
            if resp.double_clicked() {
                self.zoom = 1.0;
                self.pan = Vec2::ZERO;
                self.drag = None;
            } else if resp.drag_started() {
                if let Some(pt) = resp.interact_pointer_pos() {
                    self.press = Some((pt, hit(pt)));
                    if self.zoom > 1.0 {
                        let (_, _, pan) = layout(content, size, self.zoom, self.pan).unwrap_or((rect, scale, self.pan));
                        self.drag = Some((pt, pan));
                    }
                }
            }
            if let (Some((start, from)), Some(pt)) = (self.drag, resp.interact_pointer_pos().filter(|_| resp.dragged())) {
                if let Some((_, _, pan)) = layout(content, size, self.zoom, from + (pt - start)) {
                    self.pan = pan;
                }
            }
            if resp.drag_stopped() {
                self.drag = None;
            }
            // A click (no more than 4 points of movement) on a box copies its text.
            if resp.clicked() {
                if let Some(i) = pointer.and_then(hit) {
                    self.copied = Some(i);
                    out.push(Request::CopyText(self.regions[i].text.clone()));
                }
            }
            let now_hover = pointer.and_then(hit);
            if now_hover != self.hovered {
                self.hovered = now_hover;
                self.copied = None;
            }
            let cursor = if self.drag.is_some() { egui::CursorIcon::Move } else if self.zoom > 1.0 || self.hovered.is_some() { egui::CursorIcon::PointingHand } else { egui::CursorIcon::Default };
            // Not over the splitter, whose resize cursor this would replace.
            if resp.hovered() || self.drag.is_some() {
                ui.ctx().set_cursor_icon(cursor);
            }
            if let Some(i) = self.hovered {
                let tip = if self.copied == Some(i) { "Copied to clipboard".to_string() } else { self.regions[i].text.clone() };
                resp.on_hover_text_at_pointer(tip);
            }
        }

    }

    /// The floating toolbar: Select region..., Select image... (drawn while the service editor
    /// is open too, disabled).
    fn toolbar(&mut self, ui: &mut Ui, sx: &Sx, canvas: Rect, id: Id, modal: bool, out: &mut Out) {
        let p = ui.painter().with_clip_rect(canvas);
        let font = tu::font();
        let items = [("crop", "Select region..."), ("image", "Select image...")];
        let widths: Vec<f32> = items.iter().map(|(_, t)| 14.0 + 13.0 + 8.0 + tu::text_w(&p, t, font.clone()) + 14.0).collect();
        let bar_w = 4.0 + widths.iter().sum::<f32>() + 2.0 * (items.len() - 1) as f32 + 4.0 + 2.0;
        let bar = Rect::from_min_size(pos2(canvas.center().x - bar_w / 2.0, canvas.max.y - 20.0 - 46.0), vec2(bar_w, 46.0));
        p.add(egui::epaint::Shadow { offset: [0, 10], blur: 20, spread: 0, color: Color32::from_black_alpha(0x60) }.as_shape(bar, CornerRadius::same(22)));
        p.rect_filled(bar, CornerRadius::same(22), sx.bg_popup);
        p.rect_stroke(bar, CornerRadius::same(22), Stroke::new(1.0, sx.border), StrokeKind::Inside);
        let mut x = bar.min.x + 5.0;
        let idle = !self.busy() && !modal;
        for (i, ((icon, text), w)) in items.iter().zip(widths).enumerate() {
            let r = Rect::from_min_size(pos2(x, bar.min.y + 5.0), vec2(w, 36.0));
            let resp = ui.interact(r, id.with(("tool", i)), if idle { Sense::click() } else { Sense::hover() });
            if idle && resp.hovered() {
                p.rect_filled(r, CornerRadius::same(18), sx.control_hover);
            }
            let ink = if idle { sx.text } else { tu::dim(sx.text) };
            crate::icons::modern(&p, icon, Rect::from_min_size(pos2(r.min.x + 14.0, r.min.y), vec2(13.0, 36.0)), 13.0, ink);
            p.text(pos2(r.min.x + 14.0 + 21.0, r.center().y), Align2::LEFT_CENTER, *text, font.clone(), ink);
            if resp.clicked() {
                if i == 0 {
                    // SelectRegionAsync: the window gets out of the way first.
                    out.push(Request::ShowDialog(Dialog::Utility(Tool::Ocr), false));
                    self.asked = true;
                    self.region_at = Some(std::time::Instant::now() + std::time::Duration::from_millis(250));
                    let w = self.waker.clone();
                    let _ = std::thread::Builder::new().name("lx-ocr-wait".into()).spawn(move || {
                        std::thread::sleep(std::time::Duration::from_millis(250));
                        if let Some(w) = w {
                            w();
                        }
                    });
                } else {
                    out.pick(Pick { tool: Tool::Ocr, slot: 0, title: "Select image".into(), kind: PickKind::Open, filters: vec![("Images".into(), "*.png;*.jpg;*.jpeg;*.gif;*.bmp;*.webp;*.tif;*.tiff;*.ico".into()), ("All files".into(), "*.*".into())], start: None });
                }
            }
            x = r.max.x + 2.0;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn sheet(&mut self, ui: &mut Ui, sx: &Sx, sheet: Rect, id: Id, modal: bool, s: &mut Settings, out: &mut Out) {
        let p = ui.painter().clone();
        p.rect_filled(sheet, CornerRadius::same(10), sx.bg_panel);
        p.rect_stroke(sheet, CornerRadius::same(10), Stroke::new(1.0, sx.border), StrokeKind::Inside);
        let idle = !self.busy() && !modal;
        // Header: the icon and "Result".
        let hy = sheet.min.y + 1.0 + 16.0 + tu::HEADING_H / 2.0;
        crate::icons::modern(&p, "text-recognition", Rect::from_center_size(pos2(sheet.min.x + 1.0 + 18.0 + 9.0, hy), vec2(18.0, 18.0)), 18.0, sx.accent_icon);
        tu::heading(&p, sheet.min.x + 1.0 + 18.0 + 18.0 + 10.0, hy, "Result", sx);
        let head_bottom = sheet.min.y + 1.0 + 16.0 + tu::HEADING_H + 8.0;
        // Bottom: services and Copy all; above them the options.
        let copy = Rect::from_min_max(pos2(sheet.min.x + 17.0, sheet.max.y - 17.0 - 42.0), pos2(sheet.max.x - 17.0, sheet.max.y - 17.0));
        let row = Rect::from_min_max(pos2(copy.min.x, copy.min.y - 16.0 - CONTROL_H), pos2(copy.max.x, copy.min.y - 16.0));
        let opts_h = 10.0 + 3.0 * 34.0 + 2.0 * 2.0 + 6.0;
        let opts_r = Rect::from_min_max(pos2(sheet.min.x + 1.0, row.min.y - 6.0 - opts_h), pos2(sheet.max.x - 1.0, row.min.y - 6.0));
        let can_use = !self.busy() && !self.result.trim().is_empty();

        // The result text.
        let text_r = Rect::from_min_max(pos2(sheet.min.x + 1.0, head_bottom), pos2(sheet.max.x - 1.0, opts_r.min.y));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(text_r).id_salt(id.with("result")));
        child.set_clip_rect(text_r.intersect(ui.clip_rect()));
        child.visuals_mut().selection.bg_fill = sx.accent;
        child.visuals_mut().selection.stroke = Stroke::new(1.0, sx.on_accent);
        let before = self.result.clone();
        egui::ScrollArea::vertical().id_salt(id.with("result-scroll")).auto_shrink([false, false]).show(&mut child, |ui| {
            ui.add_enabled(
                idle,
                egui::TextEdit::multiline(&mut self.result).font(crate::theme::ui(14.0)).text_color(sx.text).frame(egui::Frame::NONE.inner_margin(egui::Margin { left: 18, right: 18, top: 4, bottom: 12 })).desired_width(f32::INFINITY).min_size(text_r.size()),
            );
        });
        if self.result != before {
            self.error.clear();
        }
        if self.no_text && self.result.is_empty() && !self.busy() {
            let top = text_r.center().y - (34.0 + 10.0 + 17.0) / 2.0;
            crate::icons::modern(&p, "text-recognition", Rect::from_center_size(pos2(text_r.center().x, top + 17.0), vec2(34.0, 34.0)), 34.0, sx.text_secondary);
            p.text(pos2(text_r.center().x, top + 44.0), Align2::CENTER_TOP, "No text found", tu::font(), sx.text_secondary);
        }
        if !self.error.trim().is_empty() {
            let g = p.layout(self.error.clone(), tu::font(), sx.text, text_r.width() - 48.0);
            let top = text_r.center().y - (34.0 + 10.0 + g.size().y) / 2.0;
            crate::icons::modern(&p, "warning", Rect::from_center_size(pos2(text_r.center().x, top + 17.0), vec2(34.0, 34.0)), 34.0, ERROR);
            tu::wrapped_centred(&p, pos2(text_r.center().x, top + 44.0), text_r.width() - 48.0, &self.error.clone(), sx.text);
        }

        // Options.
        p.hline(opts_r.x_range(), opts_r.min.y + 0.5, Stroke::new(1.0, sx.separator));
        let o = self.opts.get_or_insert_with(|| options(&TaskDoc::default()));
        let mut y = opts_r.min.y + 10.0;
        let mut changed = false;
        let mut reformat = false;
        let can_sep = !o.single_line;
        for (i, (text, enabled)) in [("Single line", true), ("Separate paragraphs", can_sep), ("Copy recognized text automatically", true)].into_iter().enumerate() {
            let r = Rect::from_min_max(pos2(opts_r.min.x + 18.0, y), pos2(opts_r.max.x - 14.0, y + 34.0));
            let v = match i {
                0 => &mut o.single_line,
                1 => &mut o.separate_paragraphs,
                _ => &mut o.auto_copy,
            };
            let en = enabled && !modal;
            let ink = if en { sx.text } else { tu::dim(sx.text) };
            p.text(pos2(r.min.x, r.center().y), Align2::LEFT_CENTER, crate::mainwin::truncate(&p, text, tu::font(), r.width() - 52.0), tu::font(), ink);
            if tu::toggle(ui, sx, r, id.with(("opt", i)), v, en).clicked() {
                changed = true;
                reformat |= i < 2;
            }
            y += 34.0 + 2.0;
        }
        if reformat && !self.busy() && !self.lines.is_empty() {
            self.reformat();
        }
        if changed {
            self.save(s, out);
        }

        // Services: the choice, Open service..., Edit services.
        let o = self.opts.as_ref().cloned().unwrap_or_else(|| options(&TaskDoc::default()));
        let edit_r = Rect::from_min_max(pos2(row.max.x - 40.0, row.min.y), row.max);
        let open_r = Rect::from_min_max(pos2(edit_r.min.x - 6.0 - 40.0, row.min.y), pos2(edit_r.min.x - 6.0, row.max.y));
        let combo = Rect::from_min_max(row.min, pos2(open_r.min.x - 6.0, row.max.y));
        let sel = o.selected_service.min(o.services.len().saturating_sub(1));
        let name = o.services.get(sel).map(|x| x.0.as_str()).unwrap_or("");
        if tu::combo(ui, sx, combo, id.with("service"), name, !o.services.is_empty() && !modal).clicked() {
            let names: Vec<&str> = o.services.iter().map(|x| x.0.as_str()).collect();
            self.menus.open_choices(id, combo, 0, &names, sel);
        }
        if tu::button(ui, sx, open_r, id.with("open"), Some("external-link"), "", can_use && !modal).on_hover_text("Open service...").clicked() {
            if let Some(url) = o.services.get(sel).and_then(|(_, u)| service_link(u, self.result.trim())) {
                out.push(Request::OpenPath(url));
                if o.close_after_service {
                    out.push(Request::CloseDialog(Dialog::Utility(Tool::Ocr)));
                }
            }
        }
        if tu::button(ui, sx, edit_r, id.with("edit"), Some("settings"), "", !modal).on_hover_text("Edit services").clicked() {
            self.editing = Some((!o.services.is_empty()).then_some(sel));
        }
        if primary(ui, sx, copy, id.with("copy-all"), Some("copy"), "Copy all", can_use && !modal).clicked() {
            out.push(Request::CopyText(self.result.clone()));
        }
    }

    /// The service editor (OCRWindow.axaml:275-335).
    fn editor(&mut self, ui: &mut Ui, sx: &Sx, full: Rect, id: Id, s: &mut Settings, out: &mut Out) {
        let ctx = ui.ctx().clone();
        let mut close = false;
        let mut save = false;
        egui::Area::new(id.with("editor")).order(egui::Order::Foreground).fixed_pos(full.min).fade_in(false).constrain(false).show(&ctx, |ui| {
            ui.set_clip_rect(full);
            ui.allocate_rect(full, Sense::click());
            let p = ui.painter().clone();
            p.rect_filled(full, 0.0, sx.overlay_modal);
            let h = 1.0 + 20.0 + CONTROL_H + 14.0 + CONTROL_H + 14.0 + CONTROL_H + 10.0 + CONTROL_H + 14.0 + CONTROL_H + 20.0 + 1.0;
            let card = Rect::from_center_size(full.center(), vec2(620.0, h));
            p.add(egui::epaint::Shadow { offset: [0, 20], blur: 36, spread: 0, color: Color32::from_black_alpha(0x70) }.as_shape(card, CornerRadius::same(10)));
            p.rect_filled(card, CornerRadius::same(10), sx.bg_panel);
            p.rect_stroke(card, CornerRadius::same(10), Stroke::new(1.0, sx.border), StrokeKind::Inside);
            let (x0, x1) = (card.min.x + 21.0, card.max.x - 21.0);
            let mut y = card.min.y + 21.0;
            tu::heading(&p, x0, y + CONTROL_H / 2.0, "Edit services", sx);
            let o = self.opts.get_or_insert_with(|| options(&TaskDoc::default()));
            let current = self.editing.flatten().filter(|i| *i < o.services.len());
            let mut bx = x1;
            for (key, icon, text, enabled) in [(2, "reset", "Reset", true), (1, "trash", "Remove", current.is_some()), (0, "plus", "New", true)] {
                let w = tu::button_w(&p, Some(icon), text);
                let r = Rect::from_min_size(pos2(bx - w, y), vec2(w, CONTROL_H));
                bx = r.min.x - 8.0;
                if tu::button(ui, sx, r, id.with(("svc", key)), Some(icon), text, enabled).clicked() {
                    match key {
                        0 => {
                            o.services.push(("Name".into(), "https://example.com/search?q={0}".into()));
                            let n = o.services.len() - 1;
                            o.selected_service = n;
                            self.editing = Some(Some(n));
                        }
                        1 => {
                            if let Some(i) = current {
                                o.services.remove(i);
                                let next = (!o.services.is_empty()).then(|| i.saturating_sub(1).min(o.services.len() - 1));
                                o.selected_service = next.unwrap_or(0);
                                self.editing = Some(next);
                            }
                        }
                        _ => {
                            o.services = DEFAULT_SERVICES.iter().map(|(n, u)| (n.to_string(), u.to_string())).collect();
                            o.selected_service = 0;
                            self.editing = Some(Some(0));
                        }
                    }
                    save = true;
                }
            }
            y += CONTROL_H + 14.0;
            let current = self.editing.flatten().filter(|i| *i < o.services.len());
            let combo = Rect::from_min_max(pos2(x0, y), pos2(x1, y + CONTROL_H));
            let shown = current.map(|i| o.services[i].0.clone()).unwrap_or_default();
            if tu::combo(ui, sx, combo, id.with("svc-pick"), if shown.is_empty() && current.is_none() { "Select a service" } else { &shown }, true).clicked() {
                let names: Vec<&str> = o.services.iter().map(|x| x.0.as_str()).collect();
                self.menus.open_choices(id, combo, 1, &names, current.unwrap_or(usize::MAX));
            }
            y += CONTROL_H + 14.0;
            for (k, label) in [(0, "Name"), (1, "URL")] {
                tu::row_label(&p, x0, y + CONTROL_H / 2.0, label, sx);
                let r = Rect::from_min_max(pos2(x0 + 85.0, y), pos2(x1, y + CONTROL_H));
                let mut empty = String::new();
                let (value, hint) = match (current, k) {
                    (Some(i), 0) => (&mut o.services[i].0, ""),
                    (Some(i), _) => (&mut o.services[i].1, "Use {0} where the recognized text belongs"),
                    (None, _) => (&mut empty, if k == 1 { "Use {0} where the recognized text belongs" } else { "" }),
                };
                // Written when the field is left (or the editor closed), not on every key.
                if tu::text_box(ui, sx, r, id.with(("svc-field", k, current)), value, BoxOpts { hint, disabled: current.is_none(), ..Default::default() }).lost_focus() {
                    save = true;
                }
                y += CONTROL_H + 10.0;
            }
            y += 4.0;
            let cw = tu::check_w(&p, "Close after opening", true);
            let _ = cw;
            if tu::check(ui, sx, pos2(x0, y + (CONTROL_H - tu::CHECK_H) / 2.0), id.with("svc-close-after"), "Close after opening", &mut o.close_after_service, true, true).clicked() {
                save = true;
            }
            let bw = tu::button_w(&p, None, "Close").max(96.0);
            if primary(ui, sx, Rect::from_min_size(pos2(x1 - bw, y), vec2(bw, CONTROL_H)), id.with("svc-done"), None, "Close", true).clicked() {
                close = true;
            }
        });
        if save || close {
            self.save(s, out);
        }
        if close {
            self.editing = None;
        }
    }
}

/// A `primary` button: the accent fill in every state, `Accent.Foreground` ink.
fn primary(ui: &mut Ui, sx: &Sx, r: Rect, id: Id, icon: Option<&str>, text: &str, enabled: bool) -> egui::Response {
    let resp = ui.interact(r, id, if enabled { Sense::click() } else { Sense::hover() });
    let p = ui.painter();
    if enabled {
        p.rect_filled(r, CornerRadius::same(4), if resp.hovered() { sx.accent_end } else { sx.accent });
        p.rect_stroke(r, CornerRadius::same(4), Stroke::new(1.0, sx.accent_border), StrokeKind::Inside);
    } else {
        p.rect_filled(r, CornerRadius::same(4), tu::dim(sx.control));
    }
    let ink = if enabled { sx.on_accent } else { tu::dim(sx.text) };
    let tw = tu::text_w(p, text, tu::font());
    let iw = if icon.is_some() { 21.0 } else { 0.0 };
    let x = r.center().x - (iw + tw) / 2.0;
    if let Some(i) = icon {
        crate::icons::modern(p, i, Rect::from_min_size(pos2(x, r.min.y), vec2(13.0, r.height())), 13.0, ink);
    }
    p.text(pos2(x + iw, r.center().y), Align2::LEFT_CENTER, text, tu::font(), ink);
    resp
}

#[cfg(test)]
impl OcrWin {
    /// A window with an image and what was read from it, for the screenshots.
    pub fn sample(image: Bitmap, regions: Vec<TextRegion>, busy: bool, editing: bool) -> Self {
        let lines = text_lines(&regions);
        let mut w = Self { image: Some(Arc::new(image)), lines, regions, opts: Some(options(&TaskDoc::default())), ..Default::default() };
        w.reformat();
        if busy {
            w.busy = Some(Arc::new(Mutex::new(None)));
            w.result.clear();
        }
        if editing {
            w.editing = Some(Some(1));
        }
        w
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_services_and_layout() {
        let mut doc = TaskDoc::default();
        let o = options(&doc);
        assert_eq!((o.single_line, o.separate_paragraphs, o.services.len(), o.selected_service), (false, true, 6, 0));
        let mut changed = o.clone();
        changed.services.push(("Mine".into(), "https://x.test/?q={0}".into()));
        changed.single_line = true;
        changed.panel_width = 380.0;
        store(&mut doc, &changed);
        assert_eq!(options(&doc), changed);
        assert_eq!(service_link("https://www.bing.com/search?q={0}", "a b").as_deref(), Some("https://www.bing.com/search?q=a%20b"));
        assert_eq!(service_link("", "a"), None);
        // A small image is enlarged at most 4x and centred; a zoomed one covers the room.
        let room = Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 300.0));
        let (r, s, _) = layout(room, vec2(20.0, 10.0), 1.0, Vec2::ZERO).unwrap();
        assert_eq!((s, r), (4.0, Rect::from_min_size(pos2(160.0, 130.0), vec2(80.0, 40.0))));
        let (r, _, pan) = layout(room, vec2(400.0, 300.0), 2.0, vec2(1000.0, 0.0)).unwrap();
        assert_eq!((r.min.x, pan.x), (0.0, 200.0), "a pan is kept within the image");
    }
}
