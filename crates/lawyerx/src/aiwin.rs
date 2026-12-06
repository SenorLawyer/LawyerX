//! ShareX's Analyze image window and its options window (ShareX.Tools/Tools/AnalyzeImage:
//! AnalyzeImageWindow.axaml, AnalyzeImageOptionsWindow.axaml and their view models): an image
//! from a region, a file or a drop is sent with a prompt to OpenAI, Gemini or OpenRouter, and
//! the reply is shown. The requests and replies are in lx_core::ai. Spec:
//! docs/port/utility-tools-spec.md section 12.

use crate::commands::{Cmd, Dialog};
use crate::mainwin::{truncate, Request};
use crate::settings::Settings;
use crate::sx::Sx;
use crate::tasksettings::TaskDoc;
use crate::tools::{Out, Pick, PickKind, Tool};
use crate::toolui::{self as tu, BoxOpts, CONTROL_H};
use egui::{pos2, vec2, Align2, Color32, CornerRadius, Id, Rect, Sense, Stroke, StrokeKind, TextureHandle, Ui};
use lx_core::ai::{self, Options, Provider};
use lx_core::Bitmap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const KEY: &str = "ToolsSettings.AIOptions";
/// What ShareX writes before a [JsonEncrypt] value.
const ENCRYPTED: &str = "$DPAPIEncrypted$";
/// ShareX.Brush.TaskMode.Cancel.Border.
const ERROR: Color32 = Color32::from_rgb(0xEF, 0x44, 0x44);
const LEFT_W: f32 = 360.0;
/// The prompt panel: padding, heading, combo box and the 110 high text box, 9 apart.
const PROMPT_H: f32 = 13.0 + tu::HEADING_H + 9.0 + CONTROL_H + 9.0 + 110.0 + 13.0;
const NO_KEY: &str = "Configure an API key in Options before analyzing.";
const THINKING: &str = "Thinking...";

/// A [JsonEncrypt] value as ShareX reads it: decrypted when it carries the tag (nothing when
/// that fails, as on another PC), as it is otherwise.
fn secret(doc: &TaskDoc, path: &str) -> String {
    let v = doc.str(path);
    match v.strip_prefix(ENCRYPTED) {
        Some(enc) => lx_platform::os::tools::dpapi_decrypt(enc).unwrap_or_default(),
        None => v.to_string(),
    }
}

/// How ShareX writes it: encrypted and tagged, empty as null.
fn set_secret(doc: &mut TaskDoc, path: &str, v: &str) {
    if v.is_empty() {
        doc.set(path, serde_json::Value::Null);
    } else {
        let stored = lx_platform::os::tools::dpapi_encrypt(v).map(|e| format!("{ENCRYPTED}{e}")).unwrap_or_else(|| v.to_string());
        doc.set(path, stored);
    }
}

/// AIOptions, as kept in the task settings.
pub fn options(doc: &TaskDoc) -> Options {
    let k = |x: &str| format!("{KEY}.{x}");
    let d = Options::default();
    let s = |x: &str, def: &str| doc.get(&k(x)).and_then(|v| v.as_str()).unwrap_or(def).to_string();
    let b = |x: &str, def: bool| doc.get(&k(x)).and_then(|v| v.as_bool()).unwrap_or(def);
    Options {
        provider: Provider::from_name(doc.get(&k("Provider")).and_then(|v| v.as_str()).unwrap_or("OpenAI")),
        openai_key: secret(doc, &k("OpenAIAPIKey")),
        openai_model: s("OpenAIModel", &d.openai_model),
        openai_custom_url: s("OpenAICustomURL", ""),
        openai_reasoning: s("OpenAIReasoningEffort", &d.openai_reasoning),
        openai_verbosity: s("OpenAIVerbosity", &d.openai_verbosity),
        gemini_key: secret(doc, &k("GeminiAPIKey")),
        gemini_model: s("GeminiModel", &d.gemini_model),
        openrouter_key: secret(doc, &k("OpenRouterAPIKey")),
        openrouter_model: s("OpenRouterModel", &d.openrouter_model),
        input: s("Input", &d.input),
        auto_start_region: b("AutoStartRegion", d.auto_start_region),
        auto_start_analyze: b("AutoStartAnalyze", d.auto_start_analyze),
        auto_copy_result: b("AutoCopyResult", d.auto_copy_result),
    }
}

fn store(doc: &mut TaskDoc, o: &Options) {
    let k = |x: &str| format!("{KEY}.{x}");
    let opt = |v: &str| if v.is_empty() { serde_json::Value::Null } else { v.into() };
    doc.set(&k("Provider"), o.provider.name());
    set_secret(doc, &k("OpenAIAPIKey"), &o.openai_key);
    doc.set(&k("OpenAIModel"), o.openai_model.as_str());
    doc.set(&k("OpenAICustomURL"), opt(&o.openai_custom_url));
    doc.set(&k("OpenAIReasoningEffort"), o.openai_reasoning.as_str());
    doc.set(&k("OpenAIVerbosity"), o.openai_verbosity.as_str());
    set_secret(doc, &k("GeminiAPIKey"), &o.gemini_key);
    doc.set(&k("GeminiModel"), o.gemini_model.as_str());
    set_secret(doc, &k("OpenRouterAPIKey"), &o.openrouter_key);
    doc.set(&k("OpenRouterModel"), o.openrouter_model.as_str());
    doc.set(&k("Input"), o.input.as_str());
    doc.set(&k("AutoStartRegion"), o.auto_start_region);
    doc.set(&k("AutoStartAnalyze"), o.auto_start_analyze);
    doc.set(&k("AutoCopyResult"), o.auto_copy_result);
}

/// ReplaceLineEndings("\r\n"), as the result is copied.
fn crlf(t: &str) -> String {
    t.replace("\r\n", "\n").replace('\r', "\n").replace('\n', "\r\n")
}

/// The image as a provider gets it: OpenAI a JPEG at quality 90; Gemini and OpenRouter a PNG,
/// or a file's own bytes (SkiaImageHelpers.ImageFileToBase64).
fn encode(provider: Provider, image: &Bitmap, path: Option<&std::path::Path>) -> Result<ai::Image, String> {
    if provider.is_openai() {
        return lx_core::encode::jpeg_bytes(image, 90).map(|bytes| ai::Image { bytes, mime: "image/jpeg" }).map_err(|e| e.to_string());
    }
    if let Some(p) = path {
        return std::fs::read(p).map(|bytes| ai::Image { bytes, mime: "image/png" }).map_err(|e| e.to_string());
    }
    lx_core::encode::png_bytes(image, lx_core::encode::PngEffort::Fast).map(|bytes| ai::Image { bytes, mime: "image/png" }).map_err(|e| e.to_string())
}

type Slot<T> = Arc<Mutex<Option<T>>>;

#[derive(Default)]
pub struct AiWin {
    opts: Option<Options>,
    image: Option<Arc<Bitmap>>,
    path: Option<PathBuf>,
    texture: Option<TextureHandle>,
    preset: Option<usize>,
    result: String,
    elapsed: String,
    error: String,
    busy: Option<(Slot<Result<String, String>>, Instant)>,
    /// A region that came back, loaded on the next frame.
    pending: Option<Arc<Bitmap>>,
    /// The region being taken is analyzed when it comes back.
    region_then_analyze: bool,
    /// A picked file is analyzed on the next frame.
    analyze_next: bool,
    awaiting_region: bool,
    region_at: Option<Instant>,
    /// InitializeAsync has run.
    started: bool,
    /// A frame has been drawn: the window is on screen from the next one.
    drawn: bool,
    menus: tu::Menus,
    pub waker: Option<crate::qrwin::Waker>,
    /// The options window's draft while it is open (the window is modal to this one).
    options_win: Option<OptionsWin>,
}

impl AiWin {
    /// A region from the capture this window asked for (None when it was cancelled).
    pub fn region_result(&mut self, image: Option<Arc<Bitmap>>) {
        if image.is_none() {
            self.region_then_analyze = false;
        }
        self.pending = image;
        self.awaiting_region = true;
        if let Some(w) = &self.waker {
            w();
        }
    }

    /// Work that ends while the window is hidden.
    pub fn background(&mut self) -> Vec<Request> {
        let mut out = Vec::new();
        if self.region_at.is_some_and(|t| Instant::now() >= t) {
            self.region_at = None;
            out.push(Request::Cmd(Cmd::ToolRegion(Tool::AnalyzeImage)));
        }
        if std::mem::take(&mut self.awaiting_region) {
            out.push(Request::Cmd(Cmd::Dialog(Dialog::Utility(Tool::AnalyzeImage))));
        }
        out
    }

    /// Starts over as a new window would (InitializeAsync runs again), unless it is busy or its
    /// options window is open.
    pub fn restart(&mut self) {
        if self.is_busy() || self.options_win.is_some() || self.region_at.is_some() {
            return;
        }
        let waker = self.waker.take();
        *self = Self { waker, ..Default::default() };
    }

    /// The options window closed.
    pub fn options_closed(&mut self) {
        self.options_win = None;
    }

    pub fn picked(&mut self, _slot: u32, path: PathBuf) {
        // SelectImageAsync: a picked image is analyzed at once.
        if self.load_file(path) {
            self.analyze_next = true;
        }
    }

    fn opts(&mut self) -> &mut Options {
        self.opts.get_or_insert_with(Options::default)
    }

    fn is_busy(&self) -> bool {
        self.busy.is_some()
    }

    fn has_image(&self) -> bool {
        self.image.is_some()
    }

    fn can_analyze(&self) -> bool {
        self.has_image() && self.opts.as_ref().is_some_and(|o| o.has_api_key()) && !self.is_busy()
    }

    fn has_result(&self) -> bool {
        !self.result.trim().is_empty()
    }

    /// LoadImage(filePath).
    fn load_file(&mut self, path: PathBuf) -> bool {
        match lx_platform::os::image::load(&path) {
            Ok(b) => {
                self.set_image(Arc::new(b), Some(path));
                true
            }
            Err(e) => {
                self.error = e.to_string();
                false
            }
        }
    }

    fn set_image(&mut self, image: Arc<Bitmap>, path: Option<PathBuf>) {
        self.image = Some(image);
        self.path = path;
        self.texture = None;
        self.error.clear();
    }

    /// ImageDescription.
    fn description(&self) -> String {
        match &self.path {
            Some(p) => p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            None => "Captured region".into(),
        }
    }

    /// SelectRegionAsync: the window gets out of the way, then the region capture starts.
    fn begin_region(&mut self, analyze: bool, out: &mut Out) {
        self.region_then_analyze = analyze;
        out.push(Request::ShowDialog(Dialog::Utility(Tool::AnalyzeImage), false));
        self.region_at = Some(Instant::now() + Duration::from_millis(250));
        let w = self.waker.clone();
        let _ = std::thread::Builder::new().name("lx-ai-wait".into()).spawn(move || {
            std::thread::sleep(Duration::from_millis(250));
            if let Some(w) = w {
                w();
            }
        });
    }

    /// AnalyzeAsync, on a worker.
    fn analyze(&mut self, ctx: &egui::Context) {
        if !self.can_analyze() {
            if self.has_image() && !self.opts.as_ref().is_some_and(|o| o.has_api_key()) {
                self.error = NO_KEY.into();
            }
            return;
        }
        let (Some(img), Some(o)) = (self.image.clone(), self.opts.clone()) else { return };
        self.result = THINKING.into();
        self.elapsed.clear();
        self.error.clear();
        let path = self.path.clone();
        let slot: Slot<Result<String, String>> = Arc::new(Mutex::new(None));
        let (s, c) = (slot.clone(), ctx.clone());
        let _ = std::thread::Builder::new().name("lx-analyze-image".into()).spawn(move || {
            let r = encode(o.provider, &img, path.as_deref()).and_then(|image| {
                let req = ai::analyze_request(&o, &image);
                let reply = ai::send(&req)?;
                ai::parse_analyze(o.provider, &reply).map_err(|e| ai::redact(&e, &req.secret))
            });
            *s.lock().unwrap() = Some(r);
            c.request_repaint();
        });
        self.busy = Some((slot, Instant::now()));
    }

    fn poll(&mut self, out: &mut Out) {
        let Some((slot, started)) = &self.busy else { return };
        let Some(r) = slot.lock().unwrap().take() else { return };
        let ms = started.elapsed().as_millis();
        self.busy = None;
        match r {
            Ok(text) => {
                self.result = text.replace("\r\n", "\n");
                self.elapsed = ai::elapsed_text(ms);
                if self.opts.as_ref().is_some_and(|o| o.auto_copy_result) && self.has_result() {
                    out.push(Request::CopyText(crlf(&self.result)));
                }
            }
            Err(e) => {
                log::warn!("Image analysis failed: {e}");
                self.result.clear();
                self.error = e;
            }
        }
    }

    fn save_input(&mut self, s: &mut Settings, out: &mut Out) {
        let input = self.opts().input.clone();
        s.task_mut().set(&format!("{KEY}.Input"), input);
        out.push(Request::SaveSettings);
    }

    pub fn show(&mut self, ui: &mut Ui, s: &mut Settings, dark: bool, out: &mut Out) {
        let sx = Sx::of(dark);
        let ctx = ui.ctx().clone();
        if self.opts.is_none() {
            self.opts = Some(options(s.task_doc()));
        }
        self.poll(out);
        let modal = self.options_win.is_some();
        if let Some(img) = self.pending.take() {
            self.set_image(img, None);
            if std::mem::take(&mut self.region_then_analyze) {
                self.analyze(&ctx);
            }
        } else if std::mem::take(&mut self.analyze_next) {
            self.analyze(&ctx);
        }
        // InitializeAsync, from the second frame (a new window is shown after its first, and
        // stepping aside for a region before then would leave it on screen).
        if !self.started && !self.drawn {
            ctx.request_repaint();
        } else if !self.started {
            self.started = true;
            let o = self.opts().clone();
            if !self.has_image() && o.auto_start_region {
                self.begin_region(o.auto_start_analyze, out);
            } else if self.has_image() && o.auto_start_analyze {
                self.analyze(&ctx);
            }
        }
        self.drawn = true;
        // A dropped file is loaded (not analyzed).
        if !self.is_busy() && !modal {
            if let Some(p) = tu::dropped_paths(ui).into_iter().next() {
                self.load_file(p);
            }
        }

        let id = Id::NULL.with("analyze-image");
        let full = ui.max_rect();
        let p = ui.painter().clone();
        p.rect_filled(full, 0.0, sx.bg_main);
        let inner = full.shrink(16.0);
        let left = Rect::from_min_max(inner.min, pos2(inner.min.x + LEFT_W, inner.max.y));
        let right = Rect::from_min_max(pos2(left.max.x + 12.0, inner.min.y), inner.max);
        let prompt_r = Rect::from_min_max(pos2(left.min.x, left.max.y - PROMPT_H), left.max);
        let image_r = Rect::from_min_max(left.min, pos2(left.max.x, prompt_r.min.y - 12.0));
        let idle = !self.is_busy() && !modal;

        // The image panel.
        tu::panel(&p, image_r, &sx);
        let hy = image_r.min.y + 1.0 + 12.0 + tu::HEADING_H / 2.0;
        let hx = image_r.min.x + 1.0 + 12.0;
        tu::heading(&p, hx, hy, "Image", &sx);
        if self.has_image() {
            let x = hx + tu::text_w(&p, "Image", crate::theme::semibold(15.0)) + 8.0;
            let w = image_r.max.x - 13.0 - x;
            p.text(pos2(x, hy), Align2::LEFT_CENTER, truncate(&p, &self.description(), tu::font(), w), tu::font(), sx.text_secondary);
        }
        let by = image_r.min.y + 1.0 + 12.0 + tu::HEADING_H + 8.0;
        let mut bx = hx;
        for (i, (icon, text)) in [("crop", "Select region..."), ("image", "Select image...")].into_iter().enumerate() {
            let w = tu::button_w(&p, Some(icon), text);
            let r = Rect::from_min_size(pos2(bx, by), vec2(w, CONTROL_H));
            bx = r.max.x + 8.0;
            if tu::button(ui, &sx, r, id.with(("image-btn", i)), Some(icon), text, idle).clicked() {
                if i == 0 {
                    self.begin_region(true, out);
                } else {
                    out.pick(Pick { tool: Tool::AnalyzeImage, slot: 0, title: "Select image".into(), kind: PickKind::Open, filters: vec![("Images".into(), "*.png;*.jpg;*.jpeg;*.gif;*.bmp;*.webp;*.tif;*.tiff;*.ico".into()), ("All files".into(), "*.*".into())], start: None });
                }
            }
        }
        let preview = Rect::from_min_max(pos2(hx, by + CONTROL_H + 12.0), pos2(image_r.max.x - 13.0, image_r.max.y - 13.0));
        p.rect_filled(preview, CornerRadius::same(4), sx.control);
        p.rect_stroke(preview, CornerRadius::same(4), Stroke::new(1.0, sx.border), StrokeKind::Inside);
        if let Some(img) = self.image.clone() {
            let room = preview.shrink(1.0 + 8.0);
            let (w, h) = (img.width() as f32, img.height() as f32);
            let scale = (room.width() / w).min(room.height() / h);
            if scale > 0.0 && w > 0.0 && h > 0.0 {
                if self.texture.is_none() {
                    let ci = tu::texture_image(&img);
                    self.texture = Some(crate::gfx::load_texture(&ctx, "analyze-image", ci, egui::TextureOptions::LINEAR));
                }
                let r = Rect::from_center_size(room.center(), vec2(w * scale, h * scale));
                if let Some(t) = &self.texture {
                    p.with_clip_rect(preview).image(t.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                }
            }
        } else {
            let top = preview.center().y - (42.0 + 10.0 + 17.0) / 2.0;
            crate::icons::modern(&p, "image-upload", Rect::from_center_size(pos2(preview.center().x, top + 21.0), vec2(42.0, 42.0)), 42.0, sx.text_secondary);
            p.text(pos2(preview.center().x, top + 52.0), Align2::CENTER_TOP, "Select or drop an image", tu::font(), sx.text_secondary);
        }

        // The prompt panel.
        tu::panel(&p, prompt_r, &sx);
        let px0 = prompt_r.min.x + 13.0;
        let px1 = prompt_r.max.x - 13.0;
        tu::heading(&p, px0, prompt_r.min.y + 13.0 + tu::HEADING_H / 2.0, "Prompt", &sx);
        let combo = Rect::from_min_size(pos2(px0, prompt_r.min.y + 13.0 + tu::HEADING_H + 9.0), vec2(px1 - px0, CONTROL_H));
        let shown = self.preset.map(|i| ai::PRESET_PROMPTS[i]).unwrap_or("");
        if tu::combo(ui, &sx, combo, id.with("preset"), shown, !modal).clicked() {
            self.menus.open_choices(id, combo, 0, &ai::PRESET_PROMPTS, self.preset.unwrap_or(usize::MAX));
        }
        if self.preset.is_none() {
            p.text(pos2(combo.min.x + 12.0, combo.center().y), Align2::LEFT_CENTER, "Choose a preset prompt", tu::font(), sx.text_secondary);
        }
        let text_r = Rect::from_min_max(pos2(px0, combo.max.y + 9.0), pos2(px1, prompt_r.max.y - 13.0));
        let mut prompt = self.opts().input.clone();
        let resp = multiline(ui, &sx, text_r, id.with("prompt"), &mut prompt, 13.0, !modal, false);
        if prompt != self.opts().input {
            s.task_mut().set(&format!("{KEY}.Input"), prompt.as_str());
            self.opts().input = prompt;
        }
        if resp.lost_focus() {
            self.save_input(s, out);
        }

        // The result panel.
        tu::panel(&p, right, &sx);
        let rx0 = right.min.x + 1.0 + 12.0;
        let rx1 = right.max.x - 1.0 - 12.0;
        let head = Rect::from_min_max(pos2(rx0, right.min.y + 1.0 + 12.0), pos2(rx1, right.min.y + 1.0 + 12.0 + CONTROL_H));
        tu::heading(&p, rx0, head.center().y, "Result", &sx);
        let copy_w = tu::button_w(&p, Some("copy"), "Copy all");
        let copy_r = Rect::from_min_max(pos2(rx1 - copy_w, head.min.y), head.max);
        let opts_w = tu::button_w(&p, Some("settings"), "Options...");
        let opts_r = Rect::from_min_max(pos2(copy_r.min.x - 8.0 - opts_w, head.min.y), pos2(copy_r.min.x - 8.0, head.max.y));
        if tu::button(ui, &sx, opts_r, id.with("options"), Some("settings"), "Options...", idle).clicked() {
            self.options_win = Some(OptionsWin::new(self.opts().clone()));
            out.push(Request::Cmd(Cmd::Dialog(Dialog::Utility(Tool::AnalyzeImageOptions))));
        }
        if tu::button(ui, &sx, copy_r, id.with("copy"), Some("copy"), "Copy all", self.has_result() && !modal).clicked() {
            out.push(Request::CopyText(crlf(&self.result)));
        }
        let mut y = head.max.y + 12.0;
        if self.is_busy() {
            tu::progress_busy(ui, Rect::from_min_size(pos2(right.min.x + 1.0, y), vec2(right.width() - 2.0, 4.0)), &sx);
            y += 4.0;
        }
        let bottom = Rect::from_min_max(pos2(rx0, right.max.y - 1.0 - 12.0 - CONTROL_H), pos2(rx1, right.max.y - 1.0 - 12.0));
        let result_r = Rect::from_min_max(pos2(rx0, y), pos2(rx1, bottom.min.y - 12.0));
        let mut shown = self.result.clone();
        multiline(ui, &sx, result_r, id.with("result"), &mut shown, 15.0, true, true);
        if !self.error.trim().is_empty() {
            let max_w = 430.0f32.min(result_r.width() - 24.0);
            let g = p.layout(self.error.clone(), tu::font(), sx.text, max_w);
            let top = result_r.center().y - (38.0 + 10.0 + g.size().y) / 2.0;
            crate::icons::modern(&p, "warning", Rect::from_center_size(pos2(result_r.center().x, top + 19.0), vec2(38.0, 38.0)), 38.0, ERROR);
            tu::wrapped_centred(&p, pos2(result_r.center().x, top + 48.0), max_w, &self.error.clone(), sx.text);
        }
        p.text(pos2(bottom.min.x, bottom.center().y), Align2::LEFT_CENTER, &self.elapsed, tu::font(), sx.text_secondary);
        let an_w = tu::button_w(&p, Some("sparkles"), "Analyze image");
        let an_r = Rect::from_min_max(pos2(bottom.max.x - an_w, bottom.min.y), bottom.max);
        if tu::button(ui, &sx, an_r, id.with("analyze"), Some("sparkles"), "Analyze image", self.can_analyze() && !modal).clicked() {
            self.save_input(s, out);
            self.analyze(&ctx);
        }

        if let Some((_, i)) = self.menus.show(&ctx, dark).filter(|(_, i)| self.preset != Some(*i as usize)) {
            let i = i as usize;
            self.preset = Some(i);
            self.opts().input = ai::PRESET_PROMPTS[i].to_string();
            self.save_input(s, out);
        }
    }

    /// The options window (AnalyzeImageOptionsWindow).
    pub fn show_options(&mut self, ui: &mut Ui, s: &mut Settings, dark: bool, out: &mut Out) {
        // The analyze window was closed under it.
        let Some(w) = self.options_win.as_mut() else {
            out.push(Request::CloseDialog(Dialog::Utility(Tool::AnalyzeImageOptions)));
            return;
        };
        match w.show(ui, dark, out) {
            Some(true) => {
                let mut updated = w.draft.clone();
                updated.input = self.opts().input.clone();
                store(s.task_mut(), &updated);
                out.push(Request::SaveSettings);
                self.opts = Some(updated);
                self.options_win = None;
                out.push(Request::CloseDialog(Dialog::Utility(Tool::AnalyzeImageOptions)));
            }
            Some(false) => {
                self.options_win = None;
                out.push(Request::CloseDialog(Dialog::Utility(Tool::AnalyzeImageOptions)));
            }
            None => {}
        }
    }
}

/// A multi-line TextBox (control fill, border, 4 px corners, wrapping, scrolled as needed).
#[allow(clippy::too_many_arguments)]
fn multiline(ui: &mut Ui, sx: &Sx, r: Rect, id: Id, value: &mut String, size: f32, enabled: bool, read_only: bool) -> egui::Response {
    let p = ui.painter().clone();
    p.rect_filled(r, CornerRadius::same(4), if enabled && !read_only && ui.rect_contains_pointer(r) { sx.control_hover } else { sx.control });
    p.rect_stroke(r, CornerRadius::same(4), Stroke::new(1.0, sx.border), StrokeKind::Inside);
    let inner = r.shrink(1.0);
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner).id_salt(id));
    child.set_clip_rect(inner.intersect(ui.clip_rect()));
    child.visuals_mut().extreme_bg_color = Color32::TRANSPARENT;
    child.visuals_mut().selection.bg_fill = sx.accent;
    child.visuals_mut().selection.stroke = Stroke::new(1.0, sx.on_accent);
    let ink = if enabled { sx.text } else { tu::dim(sx.text) };
    egui::ScrollArea::vertical()
        .id_salt(id.with("scroll"))
        .auto_shrink([false, false])
        .show(&mut child, |ui| {
            fn edit(v: &mut dyn egui::TextBuffer, id: Id, size: f32, ink: Color32, min: egui::Vec2) -> egui::TextEdit<'_> {
                egui::TextEdit::multiline(v).id(id.with("edit")).font(crate::theme::ui(size)).text_color(ink).frame(egui::Frame::NONE.inner_margin(egui::Margin::symmetric(8, 6))).desired_width(f32::INFINITY).min_size(min)
            }
            if read_only {
                let mut shown: &str = value.as_str();
                ui.add_enabled(enabled, edit(&mut shown, id, size, ink, inner.size()))
            } else {
                ui.add_enabled(enabled, edit(value, id, size, ink, inner.size()))
            }
        })
        .inner
}

enum Done {
    /// The status line (ShareX keeps StatusSuccess too, but its window does not show it).
    Test(String),
    Models(Result<Vec<String>, String>),
}

/// AnalyzeImageOptionsViewModel.
pub struct OptionsWin {
    draft: Options,
    openai_models: Vec<String>,
    gemini_models: Vec<String>,
    openrouter_models: Vec<String>,
    busy: Option<Slot<Done>>,
    status: String,
    menus: tu::Menus,
}

impl OptionsWin {
    fn new(draft: Options) -> Self {
        let list = |l: &[&str], current: &str| {
            let mut v: Vec<String> = l.iter().map(|s| s.to_string()).collect();
            if !current.trim().is_empty() && !v.iter().any(|m| m == current) {
                v.push(current.to_string());
            }
            v
        };
        Self {
            openai_models: list(&ai::OPENAI_MODELS, &draft.openai_model),
            gemini_models: list(&ai::GEMINI_MODELS, &draft.gemini_model),
            openrouter_models: list(&ai::OPENROUTER_MODELS, &draft.openrouter_model),
            draft,
            busy: None,
            status: String::new(),
            menus: Default::default(),
        }
    }

    fn start(&mut self, ctx: &egui::Context, test: bool) {
        self.status = if test { "Testing..." } else { "Loading models..." }.into();
        let o = self.draft.clone();
        let slot: Slot<Done> = Arc::new(Mutex::new(None));
        let (s, c) = (slot.clone(), ctx.clone());
        let _ = std::thread::Builder::new().name("lx-ai-options".into()).spawn(move || {
            let reply = ai::models_request(&o).and_then(|req| ai::send(&req).map(|r| (r, req.secret)));
            let done = if test {
                match reply {
                    Ok((r, secret)) => Done::Test(ai::redact(&ai::connection_result(&r).1, &secret)),
                    Err(e) => Done::Test(e),
                }
            } else if !o.provider.is_openai() {
                Done::Models(Ok(Vec::new()))
            } else {
                Done::Models(reply.and_then(|(r, secret)| ai::parse_models(&r).map_err(|e| ai::redact(&e, &secret))))
            };
            *s.lock().unwrap() = Some(done);
            c.request_repaint();
        });
        self.busy = Some(slot);
    }

    fn poll(&mut self) {
        let Some(slot) = &self.busy else { return };
        let Some(done) = slot.lock().unwrap().take() else { return };
        self.busy = None;
        match done {
            Done::Test(msg) => self.status = msg,
            Done::Models(Ok(models)) => {
                if let Some(m) = ai::model_after_load(&self.draft.openai_model, &models) {
                    self.draft.openai_model = m;
                    self.status = format!("{} models loaded.", models.len());
                } else {
                    self.status = "No models found.".into();
                }
                self.openai_models = models;
                // An open model list shows the old names.
                self.menus = Default::default();
            }
            Done::Models(Err(e)) => self.status = e,
        }
    }

    /// Some(saved) when Save or Cancel was clicked.
    fn show(&mut self, ui: &mut Ui, dark: bool, out: &mut Out) -> Option<bool> {
        let sx = Sx::of(dark);
        let ctx = ui.ctx().clone();
        self.poll();
        let busy = self.busy.is_some();
        let id = Id::NULL.with("analyze-image-options");
        let full = ui.max_rect();
        let p = ui.painter().clone();
        p.rect_filled(full, 0.0, sx.bg_main);
        let inner = full.shrink(16.0);
        let mut result = None;

        // Provider.
        let top = Rect::from_min_size(inner.min, vec2(inner.width(), 13.0 + CONTROL_H + 13.0));
        tu::panel(&p, top, &sx);
        let row = top.shrink(13.0);
        tu::row_label(&p, row.min.x, row.center().y, "Provider", &sx);
        let key_w = tu::button_w(&p, Some("key"), "API key page...");
        let key_r = Rect::from_min_max(pos2(row.max.x - key_w, row.min.y), row.max);
        let combo = Rect::from_min_max(pos2(row.min.x + 100.0 + 10.0, row.min.y), pos2(key_r.min.x - 10.0, row.max.y));
        if tu::combo(ui, &sx, combo, id.with("provider"), self.draft.provider.label(), true).clicked() {
            let names: Vec<&str> = Provider::ALL.iter().map(|p| p.label()).collect();
            let sel = Provider::ALL.iter().position(|p| *p == self.draft.provider).unwrap_or(0);
            self.menus.open_choices(id, combo, 0, &names, sel);
        }
        if tu::button(ui, &sx, key_r, id.with("key-page"), Some("key"), "API key page...", true).on_hover_text("Get API key").clicked() {
            out.push(Request::OpenPath(self.draft.provider.api_key_page().into()));
        }

        // Bottom: Test connection, the status, Save and Cancel.
        let bar = Rect::from_min_max(pos2(inner.min.x, inner.max.y - CONTROL_H), inner.max);
        let test_w = tu::button_w(&p, Some("plug"), "Test connection");
        let test_r = Rect::from_min_size(bar.min, vec2(test_w, CONTROL_H));
        if tu::button(ui, &sx, test_r, id.with("test"), Some("plug"), "Test connection", !busy).clicked() {
            self.start(&ctx, true);
        }
        let cancel_w = tu::button_w(&p, None, "Cancel");
        let cancel_r = Rect::from_min_max(pos2(bar.max.x - cancel_w, bar.min.y), bar.max);
        let save_w = tu::button_w(&p, None, "Save");
        let save_r = Rect::from_min_max(pos2(cancel_r.min.x - 8.0 - save_w, bar.min.y), pos2(cancel_r.min.x - 8.0, bar.max.y));
        if !self.status.trim().is_empty() {
            let w = save_r.min.x - 8.0 - (test_r.max.x + 8.0);
            p.text(pos2(test_r.max.x + 8.0, bar.center().y), Align2::LEFT_CENTER, truncate(&p, &self.status, tu::font(), w), tu::font(), sx.text_secondary);
        }
        if tu::button(ui, &sx, save_r, id.with("save"), None, "Save", !busy).clicked() {
            result = Some(true);
        }
        if tu::button(ui, &sx, cancel_r, id.with("cancel"), None, "Cancel", !busy).clicked() {
            result = Some(false);
        }

        // The provider's panel and Behavior, scrolled.
        let area = Rect::from_min_max(pos2(inner.min.x, top.max.y + 12.0), pos2(inner.max.x, bar.min.y - 12.0));
        let provider_h = match self.draft.provider {
            Provider::OpenAI | Provider::OpenAILegacy => 13.0 + tu::HEADING_H + 4.0 * (10.0 + CONTROL_H) + 13.0,
            _ => 13.0 + tu::HEADING_H + 2.0 * (10.0 + CONTROL_H) + 13.0,
        };
        let behavior_h = 13.0 + tu::HEADING_H + 3.0 * (8.0 + 32.0) + 13.0;
        let content_h = provider_h + 12.0 + behavior_h;
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(area).id_salt(id.with("scroll-area")));
        child.set_clip_rect(area.intersect(ui.clip_rect()));
        egui::ScrollArea::vertical().id_salt(id.with("scroll")).auto_shrink([false, false]).show(&mut child, |ui| {
            let (r, _) = ui.allocate_exact_size(vec2(area.width(), content_h), Sense::hover());
            let p = ui.painter().clone();
            let pr = Rect::from_min_size(r.min, vec2(r.width(), provider_h));
            tu::panel(&p, pr, &sx);
            let (x0, x1) = (pr.min.x + 13.0, pr.max.x - 13.0);
            let mut y = pr.min.y + 13.0;
            let heading = match self.draft.provider {
                Provider::Gemini => "Google Gemini",
                Provider::OpenRouter => "OpenRouter",
                _ => "OpenAI",
            };
            tu::heading(&p, x0, y + tu::HEADING_H / 2.0, heading, &sx);
            y += tu::HEADING_H + 10.0;
            let field = |y: f32| Rect::from_min_max(pos2(x0 + 120.0 + 10.0, y), pos2(x1, y + CONTROL_H));
            tu::row_label(&p, x0, y + CONTROL_H / 2.0, "API key", &sx);
            let key = match self.draft.provider {
                Provider::OpenAI | Provider::OpenAILegacy => &mut self.draft.openai_key,
                Provider::Gemini => &mut self.draft.gemini_key,
                Provider::OpenRouter => &mut self.draft.openrouter_key,
            };
            tu::text_box(ui, &sx, field(y), id.with(("api-key", self.draft.provider.name())), key, BoxOpts { password: true, ..Default::default() });
            y += CONTROL_H + 10.0;
            tu::row_label(&p, x0, y + CONTROL_H / 2.0, "Model", &sx);
            let mut model_r = field(y);
            if self.draft.provider.is_openai() {
                let lw = tu::button_w(&p, Some("refresh"), "Load models");
                let lr = Rect::from_min_max(pos2(x1 - lw, y), pos2(x1, y + CONTROL_H));
                model_r.max.x = lr.min.x - 10.0;
                if tu::button(ui, &sx, lr, id.with("load-models"), Some("refresh"), "Load models", !busy).clicked() {
                    self.start(ui.ctx(), false);
                }
            }
            let (tag, model, list) = match self.draft.provider {
                Provider::OpenAI | Provider::OpenAILegacy => (1, &mut self.draft.openai_model, &self.openai_models),
                Provider::Gemini => (2, &mut self.draft.gemini_model, &self.gemini_models),
                Provider::OpenRouter => (3, &mut self.draft.openrouter_model, &self.openrouter_models),
            };
            let (_, arrow) = tu::combo_edit(ui, &sx, model_r, id.with(("model", tag)), model, true);
            if arrow {
                let names: Vec<&str> = list.iter().map(String::as_str).collect();
                let sel = list.iter().position(|m| m == model).unwrap_or(usize::MAX);
                self.menus.open_choices(id, model_r, tag, &names, sel);
            }
            y += CONTROL_H + 10.0;
            if self.draft.provider.is_openai() {
                tu::row_label(&p, x0, y + CONTROL_H / 2.0, "Custom base URL", &sx);
                tu::text_box(ui, &sx, field(y), id.with("base-url"), &mut self.draft.openai_custom_url, BoxOpts { hint: "https://api.openai.com", ..Default::default() });
                y += CONTROL_H + 10.0;
                let col = (x1 - x0 - 3.0 * 10.0 - 2.0 * 120.0) / 2.0;
                tu::row_label(&p, x0, y + CONTROL_H / 2.0, "Reasoning", &sx);
                let rr = Rect::from_min_size(pos2(x0 + 130.0, y), vec2(col, CONTROL_H));
                if tu::combo(ui, &sx, rr, id.with("reasoning"), ai::level_label(&self.draft.openai_reasoning), true).clicked() {
                    let sel = ai::REASONING_EFFORTS.iter().position(|e| *e == self.draft.openai_reasoning).unwrap_or(usize::MAX);
                    let names: Vec<&str> = ai::REASONING_EFFORTS.iter().map(|e| ai::level_label(e)).collect();
                    self.menus.open_choices(id, rr, 4, &names, sel);
                }
                tu::row_label(&p, rr.max.x + 10.0, y + CONTROL_H / 2.0, "Verbosity", &sx);
                let vr = Rect::from_min_max(pos2(rr.max.x + 10.0 + 120.0 + 10.0, y), pos2(x1, y + CONTROL_H));
                if tu::combo(ui, &sx, vr, id.with("verbosity"), ai::level_label(&self.draft.openai_verbosity), true).clicked() {
                    let sel = ai::VERBOSITY_LEVELS.iter().position(|e| *e == self.draft.openai_verbosity).unwrap_or(usize::MAX);
                    let names: Vec<&str> = ai::VERBOSITY_LEVELS.iter().map(|e| ai::level_label(e)).collect();
                    self.menus.open_choices(id, vr, 5, &names, sel);
                }
            }

            // Behavior.
            let br = Rect::from_min_max(pos2(r.min.x, pr.max.y + 12.0), r.max);
            tu::panel(&p, br, &sx);
            let (x0, x1) = (br.min.x + 13.0, br.max.x - 13.0);
            let mut y = br.min.y + 13.0;
            tu::heading(&p, x0, y + tu::HEADING_H / 2.0, "Behavior", &sx);
            y += tu::HEADING_H;
            let rows: [(&str, &mut bool); 3] = [
                ("Capture a region when opened without an image", &mut self.draft.auto_start_region),
                ("Analyze automatically when opened", &mut self.draft.auto_start_analyze),
                ("Copy result automatically", &mut self.draft.auto_copy_result),
            ];
            for (i, (text, v)) in rows.into_iter().enumerate() {
                y += 8.0;
                let row = Rect::from_min_max(pos2(x0, y), pos2(x1, y + 32.0));
                p.text(pos2(row.min.x, row.center().y), Align2::LEFT_CENTER, truncate(&p, text, tu::font(), row.width() - 52.0), tu::font(), sx.text);
                tu::toggle(ui, &sx, row, id.with(("behavior", i)), v, true);
                y += 32.0;
            }
        });

        if let Some((tag, i)) = self.menus.show(&ctx, dark) {
            let i = i as usize;
            match tag {
                0 => self.draft.provider = Provider::ALL[i],
                1 => self.draft.openai_model = self.openai_models.get(i).cloned().unwrap_or_else(|| self.draft.openai_model.clone()),
                2 => self.draft.gemini_model = self.gemini_models.get(i).cloned().unwrap_or_else(|| self.draft.gemini_model.clone()),
                3 => self.draft.openrouter_model = self.openrouter_models.get(i).cloned().unwrap_or_else(|| self.draft.openrouter_model.clone()),
                4 => self.draft.openai_reasoning = ai::REASONING_EFFORTS[i].into(),
                _ => self.draft.openai_verbosity = ai::VERBOSITY_LEVELS[i].into(),
            }
        }
        result
    }
}

#[cfg(test)]
impl AiWin {
    /// A window in a given state, for the screenshots.
    pub fn sample(image: Option<Bitmap>, result: &str, error: &str, busy: bool, key: bool) -> Self {
        let mut o = Options::default();
        if key {
            o.openai_key = "sk-sample".into();
        }
        let mut w = Self { opts: Some(o), started: true, result: result.into(), error: error.into(), ..Default::default() };
        if let Some(i) = image {
            w.image = Some(Arc::new(i));
        }
        if !result.is_empty() && !busy {
            w.elapsed = ai::elapsed_text(1834);
        }
        if busy {
            w.result = THINKING.into();
            w.busy = Some((Arc::new(Mutex::new(None)), Instant::now()));
        }
        w
    }

    /// The options window over a sample, for the screenshots.
    pub fn sample_options(provider: Provider, status: &str) -> Self {
        let o = Options { provider, openai_key: "sk-sample".into(), ..Default::default() };
        let mut ow = OptionsWin::new(o.clone());
        ow.status = status.into();
        Self { opts: Some(o), started: true, options_win: Some(ow), ..Default::default() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_round_trip_with_encrypted_keys() {
        let mut doc = TaskDoc::default();
        assert_eq!(options(&doc), Options::default());
        let o = Options {
            provider: Provider::OpenRouter,
            openai_key: "sk-1".into(),
            openai_custom_url: "http://localhost:8080".into(),
            gemini_key: String::new(),
            openrouter_key: "or-2".into(),
            input: "Hi".into(),
            auto_copy_result: true,
            ..Default::default()
        };
        store(&mut doc, &o);
        assert_eq!(doc.str(&format!("{KEY}.Provider")), "OpenRouter");
        let stored = doc.str(&format!("{KEY}.OpenAIAPIKey"));
        assert!(stored.starts_with(ENCRYPTED) && !stored.contains("sk-1"), "keys are written encrypted");
        assert!(doc.get(&format!("{KEY}.GeminiAPIKey")).is_none_or(|v| v.is_null()), "an empty key is null");
        assert_eq!(options(&doc), o);
        // A plain key (hand edited) is read as it is; one that cannot be decrypted is dropped.
        doc.set(&format!("{KEY}.GeminiAPIKey"), "plain");
        doc.set(&format!("{KEY}.OpenRouterAPIKey"), format!("{ENCRYPTED}AQID"));
        let r = options(&doc);
        assert_eq!((r.gemini_key.as_str(), r.openrouter_key.as_str()), ("plain", ""));
    }

    #[test]
    fn state_rules() {
        let mut w = AiWin::sample(None, "", "", false, false);
        assert!(!w.can_analyze());
        w.image = Some(Arc::new(Bitmap::filled(4, 4, [0, 0, 0, 255])));
        assert!(!w.can_analyze(), "no key");
        let ctx = egui::Context::default();
        w.analyze(&ctx);
        assert_eq!(w.error, NO_KEY);
        assert!(!w.is_busy());
        w.opts().openai_key = "k".into();
        assert!(w.can_analyze());
        assert_eq!(w.description(), "Captured region");
        w.path = Some(PathBuf::from(r"C:\a\b.png"));
        assert_eq!(w.description(), "b.png");
        assert_eq!(crlf("a\nb\r\nc"), "a\r\nb\r\nc");
        // A cancelled region clears the wish to analyze and shows the window again.
        w.region_then_analyze = true;
        w.region_result(None);
        assert!(!w.region_then_analyze);
        assert_eq!(w.background().len(), 1);
        assert!(w.background().is_empty());
        // Select region: the window steps aside, then asks for its own region.
        let mut out = Out::default();
        w.begin_region(true, &mut out);
        assert!(matches!(out.requests[..], [Request::ShowDialog(Dialog::Utility(Tool::AnalyzeImage), false)]));
        assert!(w.background().is_empty(), "not before 250 ms");
        w.region_at = Some(Instant::now());
        assert!(matches!(w.background()[..], [Request::Cmd(Cmd::ToolRegion(Tool::AnalyzeImage))]));
    }

    #[test]
    fn region_on_open_waits_for_the_second_frame() {
        let ctx = egui::Context::default();
        let mut w = AiWin::default();
        let mut s = Settings::default();
        let hides = |o: &Out| o.requests.iter().any(|r| matches!(r, Request::ShowDialog(Dialog::Utility(Tool::AnalyzeImage), false)));
        let mut out = Out::default();
        let mut frame = |w: &mut AiWin, out: &mut Out| {
            let mut done = ctx.run_ui(egui::RawInput::default(), |ui| w.show(ui, &mut s, true, out));
            done.textures_delta.clear();
        };
        frame(&mut w, &mut out);
        assert!(!hides(&out), "the first frame is drawn before the window shows");
        frame(&mut w, &mut out);
        assert!(hides(&out), "then the window steps aside for the region");
        // A restart while the region is pending changes nothing.
        w.restart();
        assert!(w.region_at.is_some());
    }

    #[test]
    fn options_window_model_lists() {
        let o = Options { openai_model: "my-model".into(), gemini_model: "gemini-2.0-flash".into(), ..Default::default() };
        let w = OptionsWin::new(o);
        assert_eq!(w.openai_models.last().map(String::as_str), Some("my-model"));
        assert_eq!(w.gemini_models.len(), ai::GEMINI_MODELS.len());
        assert_eq!(w.openrouter_models.len(), ai::OPENROUTER_MODELS.len() + 1, "the default model is added");
    }

    #[test]
    fn encodes_per_provider() {
        let b = Bitmap::filled(2, 2, [255, 0, 0, 255]);
        let j = encode(Provider::OpenAI, &b, None).unwrap();
        assert_eq!((j.mime, &j.bytes[..2]), ("image/jpeg", &[0xFF, 0xD8][..]));
        let png = encode(Provider::Gemini, &b, None).unwrap();
        assert_eq!((png.mime, &png.bytes[1..4]), ("image/png", &b"PNG"[..]));
    }
}
