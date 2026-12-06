//! ShareX's QR code window (ShareX.Tools/Tools/QRCode/QRCodeWindow.axaml): text in, a QR code out
//! (copy, save as PNG, JPEG, BMP or SVG, upload), and scanning the screen, a region or an image
//! file for codes. Spec: docs/port/utility-tools-spec.md section 10.

use crate::commands::{Cmd, Dialog};
use crate::mainwin::Request;
use crate::sx::Sx;
use crate::tools::{Out, Pick, PickKind, Tool};
use crate::toolui::{self as tu, CONTROL_H};
use egui::{pos2, vec2, Align2, Color32, CornerRadius, Id, Rect, TextureHandle, Ui};
use lx_core::Bitmap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// How the window starts (QRCodeWindowOptions).
#[derive(Clone, Debug, PartialEq)]
pub enum Start {
    /// The clipboard's text, if it can be a QR code (TaskHelpers.OpenQRCode).
    Text(String),
    Screen,
}

/// What a scan found, filled in by a worker.
type Found = Arc<Mutex<Option<Option<Vec<String>>>>>;

pub type Waker = Arc<dyn Fn() + Send + Sync>;

/// GetSuggestedFileName: the first 80 characters, file-name safe, + ".png".
pub fn suggested_name(text: &str) -> String {
    let bad = |c: char| c.is_control() || "\"<>|:*?\\/".contains(c);
    let name: String = text.chars().take(80).map(|c| if bad(c) { '_' } else { c }).collect::<String>().trim().to_string();
    if name.is_empty() { "qr-code.png".into() } else { format!("{name}.png") }
}

/// ApplyScanResultsAsync: the texts a blank line apart, or nothing.
pub fn scan_text(found: &Option<Vec<String>>) -> String {
    match found {
        Some(v) if !v.is_empty() => v.join("\r\n\r\n"),
        _ => String::new(),
    }
}

pub struct QrWin {
    text: String,
    /// QR code size, 0 = fit the preview.
    size: f64,
    /// The preview's room, in points (SetAvailableSize).
    avail: u32,
    preview: Option<((String, u32), TextureHandle)>,
    scanning: bool,
    found: Option<Found>,
    /// A region scan waits for this long, then asks for the region.
    region_at: Option<std::time::Instant>,
    start: Option<Start>,
    /// The window asked for the region being taken (a hotkey's scan did not).
    asked: bool,
    /// A frame has been drawn: the window is on screen from the next one.
    drawn: bool,
    pub waker: Option<Waker>,
}

impl Default for QrWin {
    fn default() -> Self {
        Self { text: String::new(), size: 0.0, avail: 400, preview: None, scanning: false, found: None, region_at: None, start: None, asked: false, drawn: false, waker: None }
    }
}

fn wake(w: &Option<Waker>) {
    if let Some(w) = w {
        w();
    }
}

impl QrWin {
    pub fn start(&mut self, s: Start) {
        self.start = Some(s);
    }

    /// The window asked for the region being taken.
    pub fn asked(&self) -> bool {
        self.asked
    }

    /// EffectiveSize.
    fn effective(&self) -> u32 {
        (if self.size > 0.0 { self.size as u32 } else { self.avail }).max(64)
    }

    fn has_code(&self) -> bool {
        lx_core::qr::content_ok(&self.text)
    }

    fn bitmap(&self) -> Option<Bitmap> {
        lx_core::qr::zxing_bitmap(&self.text, self.effective())
    }

    /// Scan screen: the window hides, and a quarter second later the whole desktop is read.
    fn scan_screen(&mut self, out: &mut Out) {
        if self.scanning {
            return;
        }
        self.scanning = true;
        out.push(Request::ShowDialog(Dialog::Utility(Tool::QrCode), false));
        let found: Found = Arc::new(Mutex::new(None));
        let (f, w) = (found.clone(), self.waker.clone());
        let _ = std::thread::Builder::new().name("lx-qr-screen".into()).spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(250));
            let shot = lx_platform::os::list_monitors().ok().and_then(|ms| {
                let desk = ms.iter().map(|m| m.rect).reduce(|a, b| a.union(&b))?;
                lx_platform::os::gdi_compose(&ms, desk)
            });
            *f.lock().unwrap() = Some(shot.map(|b| lx_core::qr::decode(&b)));
            wake(&w);
        });
        self.found = Some(found);
    }

    /// Scan region: the window hides, then region capture picks the area (its result comes back
    /// through `region_result`).
    fn scan_region(&mut self, out: &mut Out) {
        if self.scanning {
            return;
        }
        self.scanning = true;
        self.asked = true;
        out.push(Request::ShowDialog(Dialog::Utility(Tool::QrCode), false));
        self.region_at = Some(std::time::Instant::now() + std::time::Duration::from_millis(250));
        let w = self.waker.clone();
        let _ = std::thread::Builder::new().name("lx-qr-wait".into()).spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(250));
            wake(&w);
        });
    }

    /// The region capture's image (None: cancelled); read on a worker.
    pub fn region_result(&mut self, image: Option<Arc<Bitmap>>) {
        self.asked = false;
        self.scanning = true;
        let found: Found = Arc::new(Mutex::new(None));
        let (f, w) = (found.clone(), self.waker.clone());
        let _ = std::thread::Builder::new().name("lx-qr-read".into()).spawn(move || {
            *f.lock().unwrap() = Some(image.map(|b| lx_core::qr::decode(&b)));
            wake(&w);
        });
        self.found = Some(found);
    }

    fn scan_file(&mut self, path: PathBuf) {
        self.scanning = true;
        let found: Found = Arc::new(Mutex::new(None));
        let (f, w) = (found.clone(), self.waker.clone());
        let _ = std::thread::Builder::new().name("lx-qr-file".into()).spawn(move || {
            *f.lock().unwrap() = Some(lx_platform::os::image::load(&path).ok().map(|b| lx_core::qr::decode(&b)));
            wake(&w);
        });
        self.found = Some(found);
    }

    /// Work that ends while the window is hidden or not yet open: what it asks of the app.
    pub fn background(&mut self) -> Vec<Request> {
        let mut out = Vec::new();
        if self.region_at.is_some_and(|t| std::time::Instant::now() >= t) {
            self.region_at = None;
            out.push(Request::Cmd(Cmd::ToolRegion(Tool::QrCode)));
        }
        let done = self.found.as_ref().and_then(|f| f.lock().unwrap().take());
        if let Some(result) = done {
            self.found = None;
            self.scanning = false;
            self.text = scan_text(&result);
            out.push(Request::Cmd(Cmd::Dialog(Dialog::Utility(Tool::QrCode))));
        }
        out
    }

    pub fn picked(&mut self, slot: u32, path: PathBuf) {
        match slot {
            0 => self.scan_file(path),
            _ => self.save(&path),
        }
    }

    /// SaveQRCodeAsync: SVG by its writer, else the image in the file's format.
    fn save(&self, path: &Path) {
        let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let r = if ext == "svg" {
            lx_core::qr::zxing_svg(&self.text, self.effective()).map(|s| std::fs::write(path, s))
        } else {
            self.bitmap().map(|b| {
                let bytes = match ext.as_str() {
                    "jpg" | "jpeg" => lx_core::encode::jpeg_bytes(&b, 90).map_err(|e| std::io::Error::other(e.to_string())),
                    "bmp" => Ok(lx_core::encode::bmp_bytes(&b)),
                    _ => lx_core::encode::png_bytes(&b, lx_core::encode::PngEffort::Fast).map_err(|e| std::io::Error::other(e.to_string())),
                };
                bytes.and_then(|v| std::fs::write(path, v))
            })
        };
        if let Some(Err(e)) = r {
            log::warn!("could not save the QR code: {e}");
        }
    }

    pub fn show(&mut self, ui: &mut Ui, dark: bool, out: &mut Out) {
        let sx = Sx::of(dark);
        match self.start.take() {
            Some(Start::Text(t)) => self.text = t,
            // A new window is shown after its first frame: scan from the next one, or the window
            // would be on the screen it scans.
            Some(Start::Screen) if !self.drawn => {
                self.start = Some(Start::Screen);
                ui.ctx().request_repaint();
            }
            Some(Start::Screen) => self.scan_screen(out),
            None => {}
        }
        self.drawn = true;
        let id = Id::NULL.with("qr-code");
        let full = ui.max_rect();
        let p = ui.painter().clone();
        p.rect_filled(full, 0.0, sx.bg_main);
        let inner = full.shrink(16.0);
        let idle = !self.scanning;

        // Scan screen, Scan region..., Scan image...
        let mut x = inner.min.x;
        for (key, icon, text) in [(0, "qr-scan", "Scan screen"), (1, "scan-line", "Scan region..."), (2, "file-search", "Scan image...")] {
            let w = tu::button_w(&p, Some(icon), text);
            let r = Rect::from_min_size(pos2(x, inner.min.y), vec2(w, CONTROL_H));
            if tu::button(ui, &sx, r, id.with(("scan", key)), Some(icon), text, idle).clicked() {
                match key {
                    0 => self.scan_screen(out),
                    1 => self.scan_region(out),
                    _ => out.pick(Pick { tool: Tool::QrCode, slot: 0, title: "Select image containing a QR code".into(), kind: PickKind::Open, filters: vec![("Images".into(), "*.png;*.jpg;*.jpeg;*.gif;*.bmp;*.webp;*.tif;*.tiff;*.ico".into()), ("All files".into(), "*.*".into())], start: None }),
                }
            }
            x = r.max.x + 8.0;
        }

        // Copy image, Save..., Upload.
        let has = self.has_code();
        let bottom = inner.max.y - CONTROL_H;
        let mut bx = inner.max.x;
        let mut clicks = Vec::new();
        for (key, icon, text) in [(2, "upload", "Upload"), (1, "save", "Save..."), (0, "copy", "Copy image")] {
            let w = tu::button_w(&p, Some(icon), text);
            let r = Rect::from_min_size(pos2(bx - w, bottom), vec2(w, CONTROL_H));
            bx = r.min.x - 8.0;
            clicks.push((key, tu::button(ui, &sx, r, id.with(("act", key)), Some(icon), text, has).clicked()));
        }
        for (key, clicked) in clicks {
            if !clicked {
                continue;
            }
            match key {
                0 => {
                    if let Some(b) = self.bitmap() {
                        lx_platform::os::clipboard::set_image(Arc::new(b));
                    }
                }
                1 => out.pick(Pick {
                    tool: Tool::QrCode,
                    slot: 1,
                    title: "Save QR code".into(),
                    kind: PickKind::Save { name: suggested_name(&self.text), ext: "png".into() },
                    filters: vec![("PNG image".into(), "*.png".into()), ("JPEG image".into(), "*.jpg;*.jpeg".into()), ("Bitmap image".into(), "*.bmp".into()), ("SVG image".into(), "*.svg".into())],
                    start: None,
                }),
                _ => {
                    // UploadQRCodeImage: the image goes up as a capture would.
                    if let Some(b) = self.bitmap() {
                        let dir = std::env::temp_dir().join("LawyerX-QR");
                        let path = dir.join(suggested_name(&self.text));
                        let ok = std::fs::create_dir_all(&dir).is_ok() && lx_core::encode::png_bytes(&b, lx_core::encode::PngEffort::Fast).ok().is_some_and(|v| std::fs::write(&path, v).is_ok());
                        if ok {
                            out.push(Request::UploadPath(path.to_string_lossy().into_owned()));
                        }
                    }
                }
            }
        }

        // Content at the left, the code at the right.
        let body = Rect::from_min_max(pos2(inner.min.x, inner.min.y + CONTROL_H + 12.0), pos2(inner.max.x, bottom - 12.0));
        let left = Rect::from_min_size(body.min, vec2(430.0, body.height()));
        let right = Rect::from_min_max(pos2(left.max.x + 12.0, body.min.y), body.max);
        tu::panel(&p, left, &sx);
        let (lx0, lx1) = (left.min.x + 17.0, left.max.x - 17.0);
        tu::heading(&p, lx0, left.min.y + 17.0 + tu::HEADING_H / 2.0, "Content", &sx);
        let size_row = Rect::from_min_max(pos2(lx0, left.max.y - 17.0 - CONTROL_H), pos2(lx1, left.max.y - 17.0));
        let tbox = Rect::from_min_max(pos2(lx0, left.min.y + 17.0 + tu::HEADING_H + 10.0), pos2(lx1, size_row.min.y - 10.0));
        self.content_box(ui, &sx, tbox, id, out);
        let lw = tu::text_w(&p, "QR code size", tu::font());
        p.text(pos2(size_row.min.x, size_row.center().y), Align2::LEFT_CENTER, "QR code size", tu::font(), sx.text_secondary);
        let nr = Rect::from_min_size(pos2(size_row.min.x + lw + 8.0, size_row.min.y), vec2(120.0, CONTROL_H));
        tu::number(ui, &sx, nr, id.with("size"), &mut self.size, 0.0, 2048.0, 64.0, true);
        p.text(pos2(nr.max.x + 8.0, size_row.center().y), Align2::LEFT_CENTER, "px", tu::font(), sx.text_secondary);

        tu::panel(&p, right, &sx);
        // SetAvailableSize: the preview's room less 48.
        self.avail = ((right.width() - 48.0).min(right.height() - 48.0)).floor().max(64.0) as u32;
        let area = right.shrink(17.0);
        if has {
            let key = (self.text.clone(), self.effective());
            if self.preview.as_ref().map(|p| &p.0) != Some(&key) {
                if let Some((n, m)) = lx_core::qr::zxing_matrix(&self.text, key.1, 1) {
                    let px: Vec<Color32> = m.iter().map(|d| if *d { Color32::BLACK } else { Color32::WHITE }).collect();
                    let img = egui::ColorImage::new([n as usize, n as usize], px);
                    self.preview = Some((key, crate::gfx::load_texture(ui.ctx(), "qr-preview", img, egui::TextureOptions::NEAREST)));
                }
            }
            p.rect_filled(area, CornerRadius::same(2), Color32::WHITE);
            if let Some((_, t)) = &self.preview {
                let room = area.shrink(8.0);
                let side = room.width().min(room.height());
                let r = Rect::from_center_size(room.center(), vec2(side, side));
                p.image(t.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
            }
        } else {
            self.preview = None;
            let top = area.center().y - (48.0 + 8.0 + 17.0) / 2.0;
            crate::icons::modern(&p, "qr-code", Rect::from_center_size(pos2(area.center().x, top + 24.0), vec2(48.0, 48.0)), 48.0, sx.text_secondary);
            p.text(pos2(area.center().x, top + 56.0), Align2::CENTER_TOP, "Enter content to generate a QR code", tu::font(), sx.text_secondary);
        }

        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            out.push(Request::CloseDialog(Dialog::Utility(Tool::QrCode)));
        }
    }

    /// The content box: wrapping text, at most 2952 characters, its web addresses underlined in
    /// the link colour; Ctrl+click opens one (TextBoxLinkHighlighter).
    fn content_box(&mut self, ui: &mut Ui, sx: &Sx, r: Rect, id: Id, out: &mut Out) {
        let p = ui.painter().clone();
        let hover = ui.rect_contains_pointer(r);
        p.rect_filled(r, CornerRadius::same(4), if hover { sx.control_hover } else { sx.control });
        p.rect_stroke(r, CornerRadius::same(4), egui::Stroke::new(1.0, sx.border), egui::StrokeKind::Inside);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r).id_salt(id.with("content")));
        child.set_clip_rect(r.intersect(ui.clip_rect()));
        child.visuals_mut().selection.bg_fill = sx.accent;
        child.visuals_mut().selection.stroke = egui::Stroke::new(1.0, sx.on_accent);
        let (text_c, link_c) = (sx.text, sx.link);
        let mut layouter = |ui: &egui::Ui, buf: &dyn egui::TextBuffer, wrap: f32| {
            let s = buf.as_str();
            let mut job = egui::text::LayoutJob::default();
            job.wrap.max_width = wrap;
            let mut at = 0;
            let plain = egui::TextFormat { font_id: tu::font(), color: text_c, ..Default::default() };
            let link = egui::TextFormat { font_id: tu::font(), color: link_c, underline: egui::Stroke::new(1.0, link_c), ..Default::default() };
            for l in lx_core::textlinks::links(s) {
                job.append(&s[at..l.start], 0.0, plain.clone());
                job.append(&s[l.clone()], 0.0, link.clone());
                at = l.end;
            }
            job.append(&s[at..], 0.0, plain);
            ui.ctx().fonts_mut(|f| f.layout_job(job))
        };
        let hint = egui::RichText::new("Enter text or a URL to encode").font(tu::font()).color(sx.text_secondary.gamma_multiply(0.6));
        let mut ctrl_click = None;
        egui::ScrollArea::vertical().id_salt(id.with("content-scroll")).auto_shrink([false, false]).show(&mut child, |ui| {
            let o = egui::TextEdit::multiline(&mut self.text)
                .id(id.with("content-edit"))
                .char_limit(2952)
                .hint_text(hint)
                .frame(egui::Frame::NONE.inner_margin(egui::Margin::symmetric(8, 6)))
                .desired_width(f32::INFINITY)
                .min_size(r.size())
                .layouter(&mut layouter)
                .show(ui);
            if o.response.clicked() && ui.input(|i| i.modifiers.ctrl) {
                ctrl_click = o.cursor_range.map(|c| c.primary.index.0);
            }
        });
        if let Some(ci) = ctrl_click {
            let byte = self.text.char_indices().nth(ci).map(|(b, _)| b).unwrap_or(self.text.len());
            if let Some(l) = lx_core::textlinks::links(&self.text).into_iter().find(|l| l.start <= byte && byte < l.end) {
                let url = &self.text[l];
                let url = if url.to_ascii_lowercase().starts_with("www.") { format!("http://{url}") } else { url.to_string() };
                out.push(Request::OpenPath(url));
            }
        }
    }
}

#[cfg(test)]
impl QrWin {
    pub fn sample(text: &str) -> Self {
        Self { text: text.into(), ..Default::default() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_results() {
        assert_eq!(suggested_name("https://a.b/c?d"), "https___a.b_c_d.png");
        assert_eq!(suggested_name("   "), "qr-code.png");
        assert_eq!(suggested_name(&"x".repeat(100)).len(), 84);
        assert_eq!(scan_text(&Some(vec!["a".into(), "b".into()])), "a\r\n\r\nb");
        assert_eq!(scan_text(&None), "");
        let mut w = QrWin::sample("hello");
        assert!(w.has_code());
        assert_eq!(w.effective(), 400);
        w.size = 10.0;
        assert_eq!(w.effective(), 64, "at least 64");
    }
}
