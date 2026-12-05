//! ShareX's Clipboard viewer (ShareX.Tools/Tools/ClipboardViewer/ClipboardViewerWindow.axaml): the
//! clipboard's formats at the left, the chosen one previewed at the right (text, hex of raw data,
//! or the image on a checkerboard), with Refresh and Clear. Spec:
//! docs/port/utility-tools-spec.md section 3.

use crate::sx::Sx;
use crate::toolui::{self as tu, CONTROL_H};
use egui::{pos2, vec2, Align2, Color32, CornerRadius, Id, Rect, Sense, Stroke, StrokeKind, TextureHandle, Ui};
use lx_platform::os::tools::ClipValue;

const ITEM_H: f32 = 34.0;

/// What one format shows (ClipboardViewerData.GetPreview).
#[derive(Clone, Debug, PartialEq)]
pub enum Preview {
    Text(String),
    Image(u32, u32),
}

/// The preview of a value: text, file paths one per line, hex of raw bytes, or an image.
pub fn preview_of(v: &ClipValue) -> Preview {
    match v {
        ClipValue::Text(t) => Preview::Text(t.clone()),
        ClipValue::Files(f) => Preview::Text(f.join("\r\n")),
        ClipValue::Bytes(b) => Preview::Text(b.iter().map(|x| format!("{x:02X}")).collect()),
        ClipValue::Image(img) => Preview::Image(img.width(), img.height()),
        ClipValue::Empty => Preview::Text(String::new()),
    }
}

/// "1 format" / "n formats".
pub fn count_text(n: usize) -> String {
    if n == 1 { "1 format".into() } else { format!("{n} formats") }
}

/// "Text  |  1,234 characters" (UTF-16 units, as .NET counts them).
pub fn text_details(t: &str) -> String {
    let n = t.encode_utf16().count().to_string();
    let mut grouped = String::new();
    for (i, c) in n.chars().enumerate() {
        if i > 0 && (n.len() - i).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(c);
    }
    format!("Text  |  {grouped} characters")
}

/// The fitted image rectangle (ImageComparisonSlider.GetImageBounds, StretchDirection Both).
pub fn fit(bounds: Rect, w: u32, h: u32) -> Rect {
    if w == 0 || h == 0 || bounds.width() <= 0.0 || bounds.height() <= 0.0 {
        return bounds;
    }
    let scale = (bounds.width() / w as f32).min(bounds.height() / h as f32);
    let (iw, ih) = (w as f32 * scale, h as f32 * scale);
    let l = (bounds.min.x + (bounds.width() - iw) / 2.0).round();
    let t = (bounds.min.y + (bounds.height() - ih) / 2.0).round();
    let r = (bounds.min.x + (bounds.width() + iw) / 2.0).round();
    let b = (bounds.min.y + (bounds.height() + ih) / 2.0).round();
    Rect::from_min_size(pos2(l, t), vec2((r - l).max(1.0), (b - t).max(1.0)))
}

#[derive(Default)]
pub struct ClipViewWin {
    formats: Option<Vec<(String, ClipValue)>>,
    selected: Option<usize>,
    /// Why the clipboard could not be read.
    error: Option<String>,
    texture: Option<(usize, TextureHandle)>,
    /// The chosen format's preview and its details line, made once per choice.
    preview: Option<(usize, Preview, String)>,
    shown: String,
    shown_for: Option<usize>,
}

/// The largest side a preview texture is given (the box is far smaller; GPUs stop at 16384).
const MAX_SIDE: u32 = 4096;

impl ClipViewWin {
    /// A viewer of these formats instead of the clipboard's (screenshots).
    #[cfg(test)]
    pub fn with(formats: Vec<(String, ClipValue)>) -> Self {
        let selected = (!formats.is_empty()).then_some(0);
        Self { formats: Some(formats), selected, ..Default::default() }
    }

    /// ClipboardViewerViewModel.Refresh: read again, keeping the chosen format if it is still there.
    fn refresh(&mut self) {
        let before = self.selected.and_then(|i| self.formats.as_ref()?.get(i)).map(|(n, _)| n.clone());
        self.texture = None;
        self.preview = None;
        self.shown_for = None;
        match lx_platform::os::tools::clipboard_snapshot() {
            Ok(f) => {
                self.selected = before.and_then(|b| f.iter().position(|(n, _)| *n == b)).or((!f.is_empty()).then_some(0));
                self.formats = Some(f);
                self.error = None;
            }
            Err(e) => {
                self.formats = Some(Vec::new());
                self.selected = None;
                self.error = Some(format!("Unable to read the clipboard\n{e}"));
            }
        }
    }

    pub fn show(&mut self, ui: &mut Ui, dark: bool) {
        let sx = Sx::of(dark);
        if self.formats.is_none() {
            self.refresh();
        }
        let id = Id::NULL.with("clip-viewer");
        let full = ui.max_rect();
        let p = ui.painter().clone();
        p.rect_filled(full, 0.0, sx.bg_main);
        let inner = full.shrink(16.0);
        let left = Rect::from_min_size(inner.min, vec2(250.0, inner.height()));
        let right = Rect::from_min_max(pos2(left.max.x + 12.0, inner.min.y), inner.max);
        let count = self.formats.as_ref().map_or(0, Vec::len);

        // Formats.
        tu::panel(&p, left, &sx);
        let (lx0, lx1) = (left.min.x + tu::PANEL_PAD, left.max.x - tu::PANEL_PAD);
        let hy = left.min.y + tu::PANEL_PAD + tu::HEADING_H / 2.0;
        tu::heading(&p, lx0, hy, "Formats", &sx);
        p.text(pos2(lx1, hy), Align2::RIGHT_CENTER, count_text(count), tu::font(), sx.text_secondary);
        let list = Rect::from_min_max(pos2(lx0, left.min.y + tu::PANEL_PAD + tu::HEADING_H + 10.0), pos2(lx1, left.max.y - tu::PANEL_PAD));
        if count == 0 {
            let top = list.center().y - (40.0 + 8.0 + 17.0) / 2.0;
            crate::icons::modern(&p, "clipboard-clear", Rect::from_center_size(pos2(list.center().x, top + 20.0), vec2(40.0, 40.0)), 40.0, sx.text_secondary);
            p.text(pos2(list.center().x, top + 48.0), Align2::CENTER_TOP, "No formats", tu::font(), sx.text_secondary);
        } else {
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(list).id_salt(id.with("list")));
            child.set_clip_rect(list.intersect(ui.clip_rect()));
            let mut clicked = None;
            egui::ScrollArea::vertical().id_salt(id.with("list-scroll")).auto_shrink([false, false]).show(&mut child, |ui| {
                let names: Vec<&str> = self.formats.iter().flatten().map(|(n, _)| n.as_str()).collect();
                for (i, name) in names.iter().enumerate() {
                    let (r, resp) = ui.allocate_exact_size(vec2(list.width(), ITEM_H), Sense::click());
                    let p = ui.painter();
                    let sel = self.selected == Some(i);
                    let ink = if sel { sx.on_accent } else { sx.text };
                    if sel {
                        p.rect_filled(r, CornerRadius::same(4), sx.accent);
                        p.rect_stroke(r, CornerRadius::same(4), Stroke::new(1.0, sx.accent_border), StrokeKind::Inside);
                    } else if resp.hovered() {
                        p.rect_filled(r, CornerRadius::same(4), sx.control_hover);
                    }
                    crate::icons::modern(p, "file-text", Rect::from_min_size(pos2(r.min.x + 10.0, r.min.y), vec2(13.0, r.height())), 13.0, if sel { sx.on_accent } else { sx.text_secondary });
                    let tx = r.min.x + 10.0 + 13.0 + 10.0;
                    p.text(pos2(tx, r.center().y), Align2::LEFT_CENTER, crate::mainwin::truncate(p, name, tu::font(), r.max.x - 10.0 - tx), tu::font(), ink);
                    if resp.clicked() {
                        clicked = Some(i);
                    }
                }
            });
            if clicked.is_some() && clicked != self.selected {
                self.selected = clicked;
                self.texture = None;
                self.preview = None;
                self.shown_for = None;
            }
        }

        // Preview.
        tu::panel(&p, right, &sx);
        if let Some(i) = self.selected.filter(|i| self.preview.as_ref().map(|p| p.0) != Some(*i)) {
            if let Some((_, v)) = self.formats.as_ref().and_then(|f| f.get(i)) {
                let pv = preview_of(v);
                let details = match &pv {
                    Preview::Image(w, h) => format!("Image  |  {w} \u{00D7} {h} px"),
                    Preview::Text(t) => text_details(t),
                };
                self.preview = Some((i, pv, details));
            }
        }
        let value = self.selected.and_then(|i| self.formats.as_ref()?.get(i));
        let preview = self.preview.as_ref().filter(|p| Some(p.0) == self.selected).map(|p| p.1.clone());
        let title = value.map(|(n, _)| n.clone()).unwrap_or_else(|| "Clipboard content".into());
        let details = self.preview.as_ref().filter(|p| Some(p.0) == self.selected).map(|p| p.2.clone()).unwrap_or_else(|| "Select a format to inspect its contents".into());
        let image = match value {
            Some((_, ClipValue::Image(img))) => Some(img),
            _ => None,
        };
        let head = Rect::from_min_size(pos2(right.min.x + 12.0, right.min.y + 12.0), vec2(right.width() - 24.0, CONTROL_H));
        let clear_w = tu::button_w(&p, Some("trash"), "Clear");
        let clear = Rect::from_min_size(pos2(head.max.x - clear_w, head.min.y), vec2(clear_w, CONTROL_H));
        let refresh_w = tu::button_w(&p, Some("refresh"), "Refresh");
        let refresh = Rect::from_min_size(pos2(clear.min.x - 8.0 - refresh_w, head.min.y), vec2(refresh_w, CONTROL_H));
        let text_w = refresh.min.x - 8.0 - head.min.x;
        p.text(pos2(head.min.x, head.center().y - 1.0), Align2::LEFT_BOTTOM, crate::mainwin::truncate(&p, &title, crate::theme::semibold(15.0), text_w), crate::theme::semibold(15.0), sx.text);
        p.text(pos2(head.min.x, head.center().y + 1.0), Align2::LEFT_TOP, details, tu::font(), sx.text_secondary);
        let refresh_now = tu::button(ui, &sx, refresh, id.with("refresh"), Some("refresh"), "Refresh", true).clicked();
        let clear_now = tu::button(ui, &sx, clear, id.with("clear"), Some("trash"), "Clear", count > 0).clicked();
        let area = Rect::from_min_max(pos2(right.min.x + 12.0, head.max.y + 12.0), pos2(right.max.x - 12.0, right.max.y - 12.0));
        p.rect_stroke(area, CornerRadius::same(4), Stroke::new(1.0, sx.border), StrokeKind::Inside);
        let body = area.shrink(1.0);
        let has_value = value.is_some();
        match (&preview, image) {
            (Some(Preview::Text(t)), _) if !t.is_empty() => {
                if self.shown_for != self.selected {
                    self.shown = t.replace("\r\n", "\n");
                    self.shown_for = self.selected;
                }
                tu::text_area(ui, &sx, body, id.with(("text", self.selected)), &self.shown, true, "");
            }
            (Some(Preview::Image(..)), Some(img)) => {
                let i = self.selected.unwrap_or(0);
                if self.texture.as_ref().map(|(k, _)| *k) != Some(i) {
                    let fitted;
                    let src = if img.width() > MAX_SIDE || img.height() > MAX_SIDE {
                        fitted = img.thumbnail(MAX_SIDE, MAX_SIDE);
                        &fitted
                    } else {
                        img
                    };
                    let ci = egui::ColorImage::from_rgba_unmultiplied([src.width() as usize, src.height() as usize], &src.to_rgba());
                    self.texture = Some((i, crate::gfx::load_texture(ui.ctx(), "clip-viewer-image", ci, egui::TextureOptions::LINEAR)));
                }
                let r = fit(body, img.width(), img.height());
                let clip = ui.painter().with_clip_rect(body);
                checker(&clip, r);
                if let Some((_, t)) = &self.texture {
                    clip.image(t.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                }
            }
            _ => {
                let msg = match (&self.error, has_value) {
                    (Some(e), _) => e.clone(),
                    (None, true) => "This format contains no previewable content".to_string(),
                    (None, false) => "The clipboard is empty".to_string(),
                };
                let g = p.layout(msg.clone(), tu::font(), sx.text_secondary, body.width().min(360.0));
                let total = 48.0 + 10.0 + g.size().y;
                let top = body.center().y - total / 2.0;
                crate::icons::modern(&p, "clipboard-list", Rect::from_center_size(pos2(body.center().x, top + 24.0), vec2(48.0, 48.0)), 48.0, sx.text_secondary);
                tu::wrapped_centred(&p, pos2(body.center().x, top + 58.0), body.width().min(360.0), &msg, sx.text_secondary);
            }
        }
        if clear_now {
            lx_platform::os::tools::clear_clipboard();
        }
        if refresh_now || clear_now {
            self.refresh();
        }
    }
}

/// ImageComparisonSlider's checkerboard: 12 px cells, #EBEBEB and #CDCDCD.
fn checker(p: &egui::Painter, r: Rect) {
    p.rect_filled(r, 0.0, Color32::from_rgb(0xEB, 0xEB, 0xEB));
    let dark = Color32::from_rgb(0xCD, 0xCD, 0xCD);
    let clip = p.with_clip_rect(r.intersect(p.clip_rect()));
    let (cols, rows) = ((r.width() / 12.0).ceil() as i32, (r.height() / 12.0).ceil() as i32);
    for y in 0..rows {
        for x in 0..cols {
            if (x + y) % 2 == 1 {
                clip.rect_filled(Rect::from_min_size(pos2(r.min.x + x as f32 * 12.0, r.min.y + y as f32 * 12.0), vec2(12.0, 12.0)), 0.0, dark);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn previews_read_like_sharex() {
        assert_eq!(preview_of(&ClipValue::Bytes(vec![0x0a, 0xff])), Preview::Text("0AFF".into()));
        assert_eq!(preview_of(&ClipValue::Files(vec!["a".into(), "b".into()])), Preview::Text("a\r\nb".into()));
        assert_eq!(preview_of(&ClipValue::Image(lx_core::Bitmap::filled(3, 2, [0, 0, 0, 255]))), Preview::Image(3, 2));
        assert_eq!(count_text(1), "1 format");
        assert_eq!(count_text(4), "4 formats");
        assert_eq!(text_details(&"x".repeat(1234)), "Text  |  1,234 characters");
    }

    #[test]
    fn images_fit_and_centre() {
        let b = Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 200.0));
        assert_eq!(fit(b, 100, 100), Rect::from_min_size(pos2(100.0, 0.0), vec2(200.0, 200.0)));
        // Small images grow to fill (StretchDirection.Both).
        assert_eq!(fit(b, 40, 10), Rect::from_min_size(pos2(0.0, 50.0), vec2(400.0, 100.0)));
    }
}
