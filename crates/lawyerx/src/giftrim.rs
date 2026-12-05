//! ShareX's Animated GIF trimmer (ShareX.Tools/Tools/AnimatedGifTrimmer): frame-exact trimming on
//! a filmstrip timeline, playback, cropping on the preview and resizing, saved losslessly (the
//! original frames' bytes) or re-encoded. Spec: docs/port/video-tools-spec.md section 5.

use crate::commands::Dialog;
use crate::sx::Sx;
use crate::trimkit::{self as tk, Drag, Thumb, ThumbAt, TimelineAct};
use crate::vtkit::{self as k, Pick, PickKind, VtRequest};
use egui::{pos2, vec2, Align2, Color32, CornerRadius, Rect as ERect, Sense, Stroke, StrokeKind};
use lx_core::gifanim::{GifFrames, GifWriter};
use lx_core::Bitmap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;

/// The cut, in frames, and the document's times (AnimatedGifTrimmerDocument).
pub struct Doc {
    pub frames: Arc<GifFrames>,
    starts: Vec<u64>,
}

impl Doc {
    pub fn new(frames: GifFrames) -> Self {
        let mut starts = vec![0u64];
        for i in 0..frames.index.frames.len() {
            starts.push(starts[i] + frames.index.delay(i) as u64);
        }
        Doc { frames: Arc::new(frames), starts }
    }
    pub fn count(&self) -> usize {
        self.starts.len() - 1
    }
    pub fn duration(&self) -> f64 {
        *self.starts.last().unwrap_or(&0) as f64 / 100.0
    }
    pub fn start(&self, i: usize) -> f64 {
        self.starts[i.min(self.count())] as f64 / 100.0
    }
    pub fn end_of(&self, i: usize) -> f64 {
        self.start(i + 1)
    }
    /// FrameAt (GTS:97-102).
    pub fn frame_at(&self, seconds: f64) -> usize {
        let last = *self.starts.last().unwrap_or(&1);
        let cs = (seconds * 100.0).floor().clamp(0.0, last.saturating_sub(1) as f64) as u64;
        let i = match self.starts.binary_search(&cs) {
            Ok(i) => i,
            Err(i) => i.saturating_sub(1),
        };
        i.min(self.count() - 1)
    }
    /// NearestBoundary (GTS:104-115).
    pub fn nearest(&self, seconds: f64, include_end: bool) -> usize {
        let last = *self.starts.last().unwrap_or(&0);
        let cs = (seconds * 100.0).round().clamp(0.0, last as f64) as u64;
        let i = match self.starts.binary_search(&cs) {
            Ok(i) => i,
            Err(i) => {
                if i > 0 && (i == self.starts.len() || cs - self.starts[i - 1] < self.starts[i] - cs) {
                    i - 1
                } else {
                    i
                }
            }
        };
        i.min(if include_end { self.count() } else { self.count() - 1 })
    }
}

/// Crop then scale (GTS:200-207).
fn crop_resize(b: &Bitmap, crop: (i32, i32, i32, i32), size: (u32, u32)) -> Bitmap {
    let c = b.crop(lx_core::Rect::new(crop.0, crop.1, crop.2, crop.3));
    if (c.width(), c.height()) == size {
        c
    } else {
        c.resized(size.0, size.1)
    }
}

/// Export (GTS:150-181). Ok(false) when the lossless cut needs earlier frames.
#[allow(clippy::too_many_arguments)]
pub fn export(doc: &Doc, input: &Path, output: &Path, first: usize, end: usize, reencode: bool, crop: (i32, i32, i32, i32), size: (u32, u32), progress: &dyn Fn(f64), cancel: &AtomicBool) -> Result<bool, String> {
    let idx = &doc.frames.index;
    let whole = (0, 0, idx.width as i32, idx.height as i32);
    let reencode = reencode || crop != whole || size != (crop.2 as u32, crop.3 as u32);
    if size.0 as u64 * size.1 as u64 > lx_core::gifanim::MAX_PIXELS {
        return Err("The output size is too large.".into());
    }
    let same = |a: &Path, b: &Path| a.canonicalize().ok().zip(b.parent().and_then(|p| p.canonicalize().ok()).map(|p| p.join(b.file_name().unwrap_or_default()))).is_some_and(|(a, b)| a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy()));
    if same(input, output) {
        return Err("Save the trimmed GIF with a different file name or in another folder.".into());
    }
    if !output.extension().is_some_and(|e| e.eq_ignore_ascii_case("gif")) {
        return Err("Use the .gif extension for the output file.".into());
    }
    if !reencode && !idx.can_copy_selection(first, end) {
        return Ok(false);
    }
    let dir = output.parent().ok_or("no folder")?;
    let tmp = dir.join(format!(".sharex-gif-trim-{}-{}.gif", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)));
    let result = (|| {
        if reencode {
            let file = std::io::BufWriter::new(std::fs::File::create(&tmp).map_err(|e| e.to_string())?);
            let mut w = GifWriter::new(file, size.0, size.1, idx.looped.then_some(idx.repeat))?;
            for i in first..end {
                if cancel.load(Ordering::SeqCst) {
                    return Err("cancelled".to_string());
                }
                let frame = doc.frames.render(i)?;
                let frame = if (crop, size) != (whole, (whole.2 as u32, whole.3 as u32)) { crop_resize(&frame, crop, size) } else { frame };
                w.frame(&frame, idx.delay(i).min(u16::MAX as u32) as u16)?;
                progress((i - first + 1) as f64 / (end - first) as f64 * 100.0);
            }
            let mut f = w.finish()?;
            std::io::Write::flush(&mut f).map_err(|e| e.to_string())?;
        } else {
            let bytes = idx.copy(doc.frames.bytes(), first, end, progress)?;
            std::fs::write(&tmp, &bytes).map_err(|e| e.to_string())?;
            if cancel.load(Ordering::SeqCst) {
                return Err("cancelled".to_string());
            }
            if idx.needs_visual_validation(first) {
                // FirstFrameMatches: the cut may be a single frame.
                if lx_core::gifanim::first_frame(&bytes)?.bgra() != doc.frames.render(first)?.bgra() {
                    return Ok(false);
                }
            }
        }
        std::fs::rename(&tmp, output).or_else(|_| std::fs::copy(&tmp, output).map(|_| ())).map_err(|e| e.to_string())?;
        Ok(true)
    })();
    let _ = std::fs::remove_file(&tmp);
    result
}

enum LoadMsg {
    Doc(Doc),
    First(Bitmap),
    Thumb(usize, Bitmap),
    Done,
    Failed(String),
}

struct Renderer {
    tx: Sender<(u64, usize)>,
    rx: Receiver<(u64, usize, Result<Bitmap, String>)>,
}

impl Renderer {
    fn new(frames: Arc<GifFrames>, ctx: egui::Context) -> Self {
        let (tx, rx_req) = channel::<(u64, usize)>();
        let (tx_out, rx) = channel();
        std::thread::spawn(move || {
            while let Ok(mut req) = rx_req.recv() {
                // Only the newest request matters.
                while let Ok(r) = rx_req.try_recv() {
                    req = r;
                }
                if tx_out.send((req.0, req.1, frames.render(req.1))).is_err() {
                    break;
                }
                ctx.request_repaint();
            }
        });
        Renderer { tx, rx }
    }
}

fn texture(ctx: &egui::Context, name: &str, b: &Bitmap) -> egui::TextureHandle {
    crate::gfx::load_texture(ctx, name, egui::ColorImage::from_rgba_unmultiplied([b.width() as usize, b.height() as usize], &b.to_rgba()), egui::TextureOptions::LINEAR)
}

fn shrink(b: &Bitmap, max: u32) -> Bitmap {
    let s = (max as f64 / b.width().max(b.height()) as f64).min(1.0);
    if s >= 1.0 {
        b.clone()
    } else {
        b.resized(((b.width() as f64 * s).round() as u32).max(1), ((b.height() as f64 * s).round() as u32).max(1))
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Edges {
    None,
    Some { l: bool, t: bool, r: bool, b: bool },
    Move,
    New,
}

type CropDrag = (Edges, (f64, f64), (i32, i32, i32, i32));

struct Export {
    rx: Receiver<Result<bool, String>>,
    progress: Arc<std::sync::Mutex<f64>>,
    cancel: Arc<AtomicBool>,
    output: PathBuf,
}

pub struct GifTrimmerWin {
    pub requests: Vec<VtRequest>,
    input: String,
    output: String,
    doc: Option<Doc>,
    loading: Option<(Receiver<LoadMsg>, Arc<AtomicBool>)>,
    renderer: Option<Renderer>,
    version: u64,
    shown: u64,
    preview: Option<egui::TextureHandle>,
    thumbs: Vec<(usize, egui::TextureHandle)>,
    pos: usize,
    start: usize,
    end: usize,
    crop: (i32, i32, i32, i32),
    scale: f64,
    reencode: bool,
    playing: bool,
    next_at: f64,
    export: Option<Export>,
    progress: f64,
    status: String,
    error: Option<String>,
    drag: Drag,
    /// The crop drag: what is dragged, where it started (source pixels) and the crop then.
    crop_drag: Option<CropDrag>,
    start_text: Option<String>,
    end_text: Option<String>,
    pending_save: Option<PathBuf>,
    pending_open: Option<PathBuf>,
}

impl Default for GifTrimmerWin {
    fn default() -> Self {
        Self { requests: Vec::new(), input: String::new(), output: String::new(), doc: None, loading: None, renderer: None, version: 0, shown: 0, preview: None, thumbs: Vec::new(), pos: 0, start: 0, end: 0, crop: (0, 0, 0, 0), scale: 1.0, reencode: false, playing: false, next_at: 0.0, export: None, progress: 0.0, status: String::new(), error: None, drag: Drag::default(), crop_drag: None, start_text: None, end_text: None, pending_save: None, pending_open: None }
    }
}

impl Drop for GifTrimmerWin {
    fn drop(&mut self) {
        if let Some((_, c)) = &self.loading {
            c.store(true, Ordering::SeqCst);
        }
        if let Some(e) = &self.export {
            e.cancel.store(true, Ordering::SeqCst);
        }
    }
}

impl GifTrimmerWin {
    fn exporting(&self) -> bool {
        self.export.is_some()
    }
    fn can_edit(&self) -> bool {
        self.doc.is_some() && self.loading.is_none() && !self.exporting()
    }
    fn can_play(&self) -> bool {
        self.can_edit() && self.end.saturating_sub(self.start) > 1
    }
    fn whole(&self) -> (i32, i32, i32, i32) {
        self.doc.as_ref().map(|d| (0, 0, d.frames.index.width as i32, d.frames.index.height as i32)).unwrap_or_default()
    }
    fn out_size(&self) -> (u32, u32) {
        (((self.crop.2 as f64 * self.scale).round()).clamp(1.0, 65535.0) as u32, ((self.crop.3 as f64 * self.scale).round()).clamp(1.0, 65535.0) as u32)
    }
    fn transformed(&self) -> bool {
        self.doc.is_some() && (self.crop != self.whole() || self.out_size() != (self.crop.2 as u32, self.crop.3 as u32))
    }
    fn can_trim(&self) -> bool {
        self.can_edit() && self.doc.as_ref().is_some_and(|d| self.start > 0 || self.end < d.count() || self.transformed())
    }

    pub fn picked(&mut self, slot: &str, paths: Vec<PathBuf>) {
        let Some(p) = paths.into_iter().next() else { return };
        match slot {
            "open" => self.pending_open(p),
            "save" => self.pending_save = Some(p),
            _ => {}
        }
    }

    fn pending_open(&mut self, p: PathBuf) {
        self.pending_open = Some(p);
    }

    /// LoadInputAsync (GTVM:272-335).
    fn load(&mut self, path: PathBuf, ctx: &egui::Context) {
        if self.exporting() {
            return;
        }
        if let Some((_, c)) = self.loading.take() {
            c.store(true, Ordering::SeqCst);
        }
        self.playing = false;
        self.doc = None;
        self.renderer = None;
        self.preview = None;
        self.thumbs.clear();
        self.input = path.to_string_lossy().into_owned();
        self.output.clear();
        self.pos = 0;
        self.start = 0;
        self.end = 0;
        self.version = 0;
        self.shown = 0;
        self.status = "Preparing GIF timeline\u{2026}".into();
        let (tx, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let (c2, ctx2) = (cancel.clone(), ctx.clone());
        std::thread::spawn(move || {
            let send = |m| {
                let _ = tx.send(m);
                ctx2.request_repaint();
            };
            let r = (|| {
                if !path.is_file() || !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("gif")) {
                    return Err(lx_core::gifanim::INVALID.to_string());
                }
                let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
                let frames = GifFrames::open(bytes, || c2.load(Ordering::SeqCst))?;
                let doc = Doc::new(frames);
                let frames = doc.frames.clone();
                let d = doc.duration();
                let starts: Vec<usize> = (0..12).map(|i| doc.frame_at(d * i as f64 / 12.0)).collect();
                send(LoadMsg::Doc(doc));
                send(LoadMsg::First(frames.render(0)?));
                for (i, f) in starts.into_iter().enumerate() {
                    if c2.load(Ordering::SeqCst) {
                        return Ok(());
                    }
                    send(LoadMsg::Thumb(i, shrink(&frames.render(f)?, 640)));
                }
                Ok(())
            })();
            send(match r {
                Ok(()) => LoadMsg::Done,
                Err(e) => LoadMsg::Failed(e),
            });
        });
        self.loading = Some((rx, cancel));
    }

    fn set_pos(&mut self, i: usize) {
        if self.doc.is_none() || i == self.pos {
            return;
        }
        self.pos = i;
        self.version += 1;
        if let Some(r) = &self.renderer {
            let _ = r.tx.send((self.version, i));
        }
    }

    fn selection_changed(&mut self) {
        if let Some(d) = &self.doc {
            if self.loading.is_none() && !self.exporting() {
                self.status = if self.reencode || d.frames.index.can_copy_selection(self.start, self.end) { String::new() } else { "This cut needs earlier frames and cannot be saved losslessly. Select Re-encode trim mode and save again.".into() };
            }
        }
    }

    fn set_start_index(&mut self, i: usize) {
        if self.doc.is_none() || i == self.start {
            return;
        }
        self.playing = false;
        self.start = i;
        self.selection_changed();
        self.set_pos(i);
    }

    fn set_end_index(&mut self, i: usize) {
        let Some(count) = self.doc.as_ref().map(Doc::count) else { return };
        if i == self.end {
            return;
        }
        self.playing = false;
        self.end = i;
        self.selection_changed();
        self.set_pos(i.saturating_sub(1).min(count - 1));
    }

    fn set_start(&mut self, seconds: f64) {
        let Some(d) = &self.doc else { return };
        let i = d.nearest(seconds, false).min(self.end.saturating_sub(1));
        self.set_start_index(i);
    }

    fn set_end(&mut self, seconds: f64) {
        let Some(d) = &self.doc else { return };
        let i = d.nearest(seconds, true).max(self.start + 1);
        self.set_end_index(i);
    }

    fn seek(&mut self, seconds: f64) {
        let Some(d) = &self.doc else { return };
        self.playing = false;
        let i = d.frame_at(seconds);
        self.set_pos(i);
    }

    fn step(&mut self, n: isize) {
        let Some(count) = self.doc.as_ref().map(Doc::count) else { return };
        if !self.can_edit() {
            return;
        }
        self.playing = false;
        self.set_pos((self.pos as isize + n).clamp(0, count as isize - 1) as usize);
    }

    fn set_crop(&mut self, c: (i32, i32, i32, i32)) {
        let (_, _, w, h) = self.whole();
        let x0 = c.0.clamp(0, w);
        let y0 = c.1.clamp(0, h);
        let x1 = (c.0 + c.2).clamp(0, w);
        let y1 = (c.1 + c.3).clamp(0, h);
        let c = (x0, y0, x1 - x0, y1 - y0);
        if c.2 < 1 || c.3 < 1 || c == self.crop {
            return;
        }
        self.crop = c;
        self.transform_changed();
    }

    fn transform_changed(&mut self) {
        // Lossless mode copies the original frames, so it can't crop or resize.
        if self.transformed() {
            self.reencode = true;
            self.selection_changed();
        }
    }

    fn reset_crop(&mut self) {
        if self.doc.is_none() {
            return;
        }
        self.scale = 1.0;
        self.crop = self.whole();
        self.transform_changed();
    }

    fn start_export(&mut self, output: PathBuf, ctx: &egui::Context) {
        let Some(doc) = &self.doc else { return };
        if !self.can_trim() {
            return;
        }
        self.playing = false;
        let (tx, rx) = channel();
        let progress = Arc::new(std::sync::Mutex::new(0.0));
        let cancel = Arc::new(AtomicBool::new(false));
        let frames = doc.frames.clone();
        let (input, out2, first, end, reencode, crop, size) = (PathBuf::from(&self.input), output.clone(), self.start, self.end, self.reencode, self.crop, self.out_size());
        let (p2, c2, ctx2) = (progress.clone(), cancel.clone(), ctx.clone());
        std::thread::spawn(move || {
            let doc = Doc::new_shared(frames);
            let report = |v: f64| {
                *p2.lock().unwrap_or_else(|e| e.into_inner()) = v;
                ctx2.request_repaint();
            };
            let r = export(&doc, &input, &out2, first, end, reencode, crop, size, &report, &c2);
            // A cancel that came after the file was saved does not undo it.
            let _ = tx.send(if c2.load(Ordering::SeqCst) && !matches!(r, Ok(true)) { Err("cancelled".into()) } else { r });
            ctx2.request_repaint();
        });
        self.progress = 0.0;
        self.status = "Saving trimmed GIF\u{2026}".into();
        self.export = Some(Export { rx, progress, cancel, output });
    }

    fn poll(&mut self, ctx: &egui::Context, now: f64) {
        if let Some((rx, _)) = &self.loading {
            let mut msgs = Vec::new();
            while let Ok(m) = rx.try_recv() {
                msgs.push(m);
            }
            for m in msgs {
                match m {
                    LoadMsg::Doc(d) => {
                        self.end = d.count();
                        self.crop = (0, 0, d.frames.index.width as i32, d.frames.index.height as i32);
                        self.scale = 1.0;
                        self.renderer = Some(Renderer::new(d.frames.clone(), ctx.clone()));
                        self.doc = Some(d);
                        self.selection_changed();
                    }
                    LoadMsg::First(b) => self.preview = Some(texture(ctx, "gif-trim-preview", &b)),
                    LoadMsg::Thumb(i, b) => self.thumbs.push((i, texture(ctx, &format!("gif-trim-thumb-{i}"), &b))),
                    LoadMsg::Done => {
                        self.loading = None;
                        self.status.clear();
                        self.selection_changed();
                    }
                    LoadMsg::Failed(e) => {
                        self.loading = None;
                        self.doc = None;
                        self.renderer = None;
                        self.preview = None;
                        self.thumbs.clear();
                        self.status = e.clone();
                        self.error = Some(e);
                    }
                }
            }
        }
        if let Some(r) = &self.renderer {
            let mut latest = None;
            while let Ok(m) = r.rx.try_recv() {
                latest = Some(m);
            }
            if let Some((v, _, res)) = latest {
                if v >= self.shown {
                    match res {
                        Ok(b) => {
                            self.preview = Some(texture(ctx, "gif-trim-preview", &b));
                            self.shown = v;
                        }
                        Err(e) => {
                            self.playing = false;
                            self.error = Some(e);
                        }
                    }
                }
            }
        }
        if let Some(e) = &self.export {
            self.progress = self.progress.max(*e.progress.lock().unwrap_or_else(|x| x.into_inner()));
            if let Ok(r) = e.rx.try_recv() {
                let output = e.output.clone();
                self.export = None;
                match r {
                    Ok(true) => {
                        self.output = output.to_string_lossy().into_owned();
                        self.reset_crop();
                        self.progress = 100.0;
                        self.status = format!("Saved: {}", output.display());
                    }
                    Ok(false) => {
                        self.progress = 0.0;
                        let m = "This cut needs earlier frames and cannot be saved losslessly. Select Re-encode trim mode and save again.".to_string();
                        self.status = m.clone();
                        self.error = Some(m);
                    }
                    Err(e) if e == "cancelled" => self.status = "Cancelled.".into(),
                    Err(e) => {
                        self.status = e.clone();
                        self.error = Some(e);
                    }
                }
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
        }
        // Playback: each frame for its own delay (GTVM:383-418).
        if self.playing && self.doc.is_some() {
            {
                if now >= self.next_at {
                    if self.pos + 1 >= self.end {
                        self.playing = false;
                    } else {
                        let next = self.pos + 1;
                        self.set_pos(next);
                        let d = self.doc.as_ref().expect("loaded");
                        self.next_at = now + (d.end_of(next) - d.start(next));
                    }
                }
                if self.playing {
                    ctx.request_repaint_after(std::time::Duration::from_secs_f64((self.next_at - now).max(0.005)));
                }
            }
        }
        if self.loading.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }

    fn toggle_play(&mut self, now: f64) {
        if !self.can_play() {
            return;
        }
        if self.playing {
            self.playing = false;
            return;
        }
        if self.pos < self.start || self.pos + 1 >= self.end {
            let s = self.start;
            self.set_pos(s);
        }
        let d = self.doc.as_ref().expect("loaded");
        self.playing = true;
        self.next_at = now + (d.end_of(self.pos) - d.start(self.pos));
    }

    pub fn show(&mut self, ui: &mut egui::Ui, dark: bool) {
        let sx = Sx::of(dark);
        let ctx = ui.ctx().clone();
        let now = ui.input(|i| i.time);
        if let Some(p) = self.pending_open.take() {
            self.load(p, &ctx);
        }
        if let Some(p) = self.pending_save.take() {
            self.start_export(p, &ctx);
        }
        if !self.exporting() {
            if let Some(p) = k::dropped(ui).into_iter().next() {
                self.load(p, &ctx);
            }
        }
        self.poll(&ctx, now);
        let full = ui.max_rect();
        let p = ui.painter().clone();
        p.rect_filled(full, 0.0, sx.bg_main);
        let inner = full.shrink(16.0);
        let modal = self.error.is_some();
        let edit = self.can_edit() && !modal;

        // Row 0.
        let top = ERect::from_min_size(inner.min, vec2(inner.width(), 64.0));
        k::panel(ui, &sx, top);
        let row = top.shrink(12.0);
        let hw = k::text_w(ui, "Animated GIF", &k::semi(15.0));
        k::label(ui, ERect::from_min_size(row.min, vec2(hw, row.height())), "Animated GIF", k::semi(15.0), sx.text);
        let ow = k::button_w(ui, Some("folder-open"), "Open GIF\u{2026}");
        let ob = ERect::from_min_max(pos2(row.max.x - ow, row.min.y), row.max);
        let shown = if self.input.is_empty() { "Open or drop an animated GIF to begin" } else { self.input.as_str() };
        let pr = ERect::from_min_max(pos2(row.min.x + hw + 12.0, row.min.y), pos2(ob.min.x - 12.0, row.max.y));
        k::label(ui, pr, shown, k::normal(13.0), sx.text_secondary);
        if !self.input.is_empty() {
            ui.interact(pr, ui.scope_id().with("gt-path"), Sense::hover()).on_hover_text(&self.input);
        }
        if k::button(ui, &sx, ob, "open", Some("folder-open"), "Open GIF\u{2026}", !self.exporting() && !modal, None).clicked() {
            self.requests.push(VtRequest::Pick(Pick::new(Dialog::GifTrimmer, "open", PickKind::File, "Open GIF\u{2026}").filter("GIF files", "*.gif")));
        }

        // Row 2.
        let bottom = ERect::from_min_max(pos2(inner.min.x, inner.max.y - 64.0), inner.max);
        k::panel(ui, &sx, bottom);
        let b = bottom.shrink(12.0);
        let tm = k::text_w(ui, "Trim mode:", &k::normal(13.0));
        k::label(ui, ERect::from_min_size(b.min, vec2(tm, 40.0)), "Trim mode:", k::normal(13.0), sx.text_secondary);
        let mut x = b.min.x + tm + 16.0;
        let lw = k::radio_w(ui, "Lossless");
        let lossless_ok = !self.exporting() && !self.transformed() && !modal;
        if k::radio(ui, &sx, ERect::from_min_size(pos2(x, b.min.y), vec2(lw, 40.0)), "lossless", "Lossless", !self.reencode, lossless_ok, None).clicked() {
            self.reencode = false;
            self.selection_changed();
        }
        x += lw + 16.0;
        let rw = k::radio_w(ui, "Re-encode");
        if k::radio(ui, &sx, ERect::from_min_size(pos2(x, b.min.y), vec2(rw, 40.0)), "reencode", "Re-encode", self.reencode, !self.exporting() && !modal, None).clicked() {
            self.reencode = true;
            self.selection_changed();
        }
        let fo = ERect::from_min_size(pos2(b.max.x - 40.0, b.min.y), vec2(40.0, 40.0));
        if k::button(ui, &sx, fo, "show-output", Some("folder-open"), "", !self.output.is_empty() && !modal, Some("Show output folder...")).clicked() {
            self.requests.push(VtRequest::Reveal(PathBuf::from(&self.output)));
        }
        let (icon, text) = if self.exporting() { ("close", "Cancel") } else { ("scissors", "Save trimmed GIF\u{2026}") };
        let pw = k::button_w(ui, Some(icon), text);
        let pb = ERect::from_min_size(pos2(fo.min.x - 8.0 - pw, b.min.y), vec2(pw, 40.0));
        if k::button(ui, &sx, pb, "primary", Some(icon), text, (self.exporting() || self.can_trim()) && !modal, None).clicked() {
            if let Some(e) = &self.export {
                e.cancel.store(true, Ordering::SeqCst);
            } else if let Some(d) = &self.doc {
                if !self.reencode && !d.frames.index.can_copy_selection(self.start, self.end) {
                    self.error = Some("This cut needs earlier frames and cannot be saved losslessly. Select Re-encode trim mode and save again.".into());
                } else {
                    let inp = Path::new(&self.input);
                    let name = format!("{}-trimmed.gif", inp.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
                    self.requests.push(VtRequest::Pick(Pick::new(Dialog::GifTrimmer, "save", PickKind::Save, "Save trimmed GIF\u{2026}").filter("GIF files", "*.gif").start(inp.parent().map(Path::to_path_buf)).name(&name)));
                }
            }
        }

        // Row 1.
        let mid = ERect::from_min_max(pos2(inner.min.x, top.max.y + 12.0), pos2(inner.max.x, bottom.min.y - 12.0));
        k::panel(ui, &sx, mid);
        let m = mid.shrink(12.0);
        let working = self.loading.is_some() || self.exporting();
        let size_row = ERect::from_min_max(pos2(m.min.x, m.max.y - 40.0), m.max);
        let se_row = ERect::from_min_size(pos2(m.min.x, size_row.min.y - 8.0 - 40.0), vec2(m.width(), 40.0));
        let prog = ERect::from_min_size(pos2(m.min.x, se_row.min.y - 8.0 - 4.0), vec2(m.width(), 4.0));
        let tl = ERect::from_min_size(pos2(m.min.x, prog.min.y - 8.0 - 72.0), vec2(m.width(), 72.0));
        let tr = ERect::from_min_size(pos2(m.min.x, tl.min.y - 8.0 - 40.0), vec2(m.width(), 40.0));
        let pv = ERect::from_min_max(m.min, pos2(m.max.x, tr.min.y - 4.0 - 8.0));
        self.preview_area(ui, &sx, pv, edit);

        // Transport.
        let d = self.doc.as_ref();
        let fmt = tk::format_time;
        let pos_t = d.map(|d| d.start(self.pos)).unwrap_or(0.0);
        let dur = d.map(Doc::duration).unwrap_or(0.0);
        let frame_text = d.map(|d| format!("Frame {} of {}", self.pos + 1, d.count())).unwrap_or_default();
        let texts = [(fmt(pos_t), sx.text), ("/".to_string(), sx.text_secondary), (fmt(dur), sx.text_secondary), (frame_text, sx.text_secondary)];
        let widths: Vec<f32> = texts.iter().map(|(t, _)| k::text_w(ui, t, &k::normal(13.0))).collect();
        let text_w = widths.iter().sum::<f32>() + 8.0 * (texts.iter().filter(|t| !t.0.is_empty()).count().saturating_sub(1)) as f32;
        let total = 40.0 * 3.0 + 16.0 + 16.0 + text_w;
        let mut x = tr.center().x - total / 2.0;
        let can_play = self.can_play() && !modal;
        let mut act = None;
        for (id, icon, en, tip) in [("back", "step-back", edit, "Previous frame"), ("play", if self.playing { "pause" } else { "play" }, can_play, if self.playing { "Pause" } else { "Play" }), ("fwd", "step-forward", edit, "Next frame")] {
            if k::button(ui, &sx, ERect::from_min_size(pos2(x, tr.min.y), vec2(40.0, 40.0)), id, Some(icon), "", en, Some(tip)).clicked() {
                act = Some(id);
            }
            x += 40.0 + 8.0;
        }
        x += 16.0 - 8.0;
        for ((t, c), w) in texts.iter().zip(widths) {
            if t.is_empty() {
                continue;
            }
            p.text(pos2(x, tr.center().y), Align2::LEFT_CENTER, t, k::normal(13.0), *c);
            x += w + 8.0;
        }
        match act {
            Some("back") => self.step(-1),
            Some("fwd") => self.step(1),
            Some("play") => self.toggle_play(now),
            _ => {}
        }

        // Timeline.
        let (dur, st, en, ps) = self.doc.as_ref().map(|d| (d.duration(), d.start(self.start), d.start(self.end), d.start(self.pos))).unwrap_or((0.0, 0.0, 0.0, 0.0));
        let thumbs: Vec<Thumb> = self.thumbs.iter().map(|(i, t)| Thumb { texture: t, at: ThumbAt::Cell(*i) }).collect();
        let (tresp, tact) = tk::timeline(ui, &sx, tl, "gif", &mut self.drag, dur, st, en, ps, &thumbs, self.doc.is_some(), edit);
        match tact {
            Some(TimelineAct::Start(v)) => self.set_start(v),
            Some(TimelineAct::End(v)) => self.set_end(v),
            Some(TimelineAct::Seek(v)) => self.seek(v),
            None => {}
        }
        if tresp.has_focus() && edit {
            let (left, right, home, end, i, o, shift) = ui.input(|i| (i.key_pressed(egui::Key::ArrowLeft), i.key_pressed(egui::Key::ArrowRight), i.key_pressed(egui::Key::Home), i.key_pressed(egui::Key::End), i.key_pressed(egui::Key::I), i.key_pressed(egui::Key::O), i.modifiers.shift));
            let n = if shift { 10 } else { 1 };
            if left {
                self.step(-n);
            }
            if right {
                self.step(n);
            }
            if home {
                self.seek(st);
            }
            if end {
                self.seek(en);
            }
            if i {
                self.set_start_index(self.pos.min(self.end.saturating_sub(1)));
            }
            if o {
                self.set_end_index((self.pos + 1).max(self.start + 1));
            }
        }
        if working {
            k::progress(ui, &sx, prog, if self.loading.is_some() { None } else { Some((self.progress / 100.0) as f32) });
        }

        // Start / End / Duration / Reset.
        let dlabel = k::text_w(ui, "Duration:", &k::normal(13.0));
        let dval = fmt((en - st).max(0.0));
        let dw = dlabel + 6.0 + k::text_w(ui, &dval, &k::normal(13.0));
        let reset = ERect::from_min_size(pos2(se_row.max.x - 40.0, se_row.min.y), vec2(40.0, 40.0));
        let dur_r = ERect::from_min_size(pos2(reset.min.x - 16.0 - dw, se_row.min.y), vec2(dw, 40.0));
        let colw = (dur_r.min.x - 16.0 - se_row.min.x - 16.0) / 2.0;
        for (i, (label, tip, icon)) in [("Start:", "Set start here", "arrow-left-to-line"), ("End:", "Set end here", "arrow-right-to-line")].into_iter().enumerate() {
            let x0 = se_row.min.x + i as f32 * (colw + 16.0);
            let lw = k::text_w(ui, label, &k::normal(13.0));
            k::label(ui, ERect::from_min_size(pos2(x0, se_row.min.y), vec2(lw, 40.0)), label, k::normal(13.0), if edit { sx.text_secondary } else { k::dim(sx.text_secondary) });
            let br = ERect::from_min_size(pos2(x0 + colw - 40.0, se_row.min.y), vec2(40.0, 40.0));
            let boxr = ERect::from_min_max(pos2(x0 + lw + 8.0, se_row.min.y), pos2(br.min.x - 8.0, se_row.max.y));
            let value = if i == 0 { st } else { en };
            let typed = if i == 0 { &mut self.start_text } else { &mut self.end_text };
            if let Some(t) = tk::time_box(ui, &sx, boxr, label, value, typed, edit) {
                if let Some(v) = tk::parse_time(&t) {
                    if i == 0 {
                        self.set_start(v);
                    } else {
                        self.set_end(v);
                    }
                }
            }
            if k::button(ui, &sx, br, ("set", i), Some(icon), "", edit, Some(tip)).clicked() {
                if i == 0 {
                    self.set_start_index(self.pos.min(self.end.saturating_sub(1)));
                } else {
                    self.set_end_index((self.pos + 1).max(self.start + 1));
                }
            }
        }
        k::label(ui, ERect::from_min_size(dur_r.min, vec2(dlabel, 40.0)), "Duration:", k::normal(13.0), if edit { sx.text_secondary } else { k::dim(sx.text_secondary) });
        p.text(pos2(dur_r.min.x + dlabel + 6.0, se_row.center().y), Align2::LEFT_CENTER, &dval, k::normal(13.0), if edit { sx.text } else { k::dim(sx.text) });
        if k::button(ui, &sx, reset, "reset", Some("reset"), "", edit, Some("Reset selection")).clicked() {
            if let Some(c) = self.doc.as_ref().map(Doc::count) {
                self.set_start_index(0);
                self.set_end_index(c);
                self.set_pos(0);
            }
        }

        // Output size.
        let sl = k::text_w(ui, "Output size", &k::normal(13.0));
        k::label(ui, ERect::from_min_size(size_row.min, vec2(sl, 40.0)), "Output size", k::normal(13.0), if edit { sx.text_secondary } else { k::dim(sx.text_secondary) });
        let (ow, oh) = self.out_size();
        let mut wv = if self.doc.is_some() { ow as f64 } else { 0.0 };
        let mut hv = if self.doc.is_some() { oh as f64 } else { 0.0 };
        let x0 = size_row.min.x + sl + 8.0;
        let has_doc = self.doc.is_some();
        // Without a GIF the boxes are empty (OutputWidth is null).
        let empty = |ui: &mut egui::Ui, r: ERect, id: &str| {
            let mut none = String::new();
            k::text_box(ui, &sx, r, id, &mut none, "", false, true);
        };
        if !has_doc {
            empty(ui, ERect::from_min_size(pos2(x0, size_row.min.y), vec2(120.0, 40.0)), "out-w-empty");
        } else if k::number(ui, &sx, ERect::from_min_size(pos2(x0, size_row.min.y), vec2(120.0, 40.0)), "out-w", &mut wv, 1.0, 65535.0, 1.0, edit) && self.crop.2 > 0 {
            self.scale = wv / self.crop.2 as f64;
            self.transform_changed();
        }
        let xw = k::text_w(ui, "\u{00D7}", &k::normal(13.0));
        p.text(pos2(x0 + 128.0, size_row.center().y), Align2::LEFT_CENTER, "\u{00D7}", k::normal(13.0), sx.text_secondary);
        let x1 = x0 + 128.0 + xw + 8.0;
        if !has_doc {
            empty(ui, ERect::from_min_size(pos2(x1, size_row.min.y), vec2(120.0, 40.0)), "out-h-empty");
        } else if k::number(ui, &sx, ERect::from_min_size(pos2(x1, size_row.min.y), vec2(120.0, 40.0)), "out-h", &mut hv, 1.0, 65535.0, 1.0, edit) && self.crop.3 > 0 {
            self.scale = hv / self.crop.3 as f64;
            self.transform_changed();
        }
        let rc = ERect::from_min_size(pos2(x1 + 128.0, size_row.min.y), vec2(40.0, 40.0));
        if k::button(ui, &sx, rc, "reset-crop", Some("reset"), "", edit && self.transformed(), Some("Reset crop and size")).clicked() {
            self.reset_crop();
        }
        k::label(ui, ERect::from_min_max(pos2(rc.max.x + 8.0, size_row.min.y), size_row.max), "Drag on the preview to crop", k::normal(13.0), if edit { sx.text_secondary } else { k::dim(sx.text_secondary) });

        if let Some(e) = self.error.clone() {
            if k::message_card(ui, &sx, full, "gt-error", "LawyerX - Animated GIF trimmer", &e, true) {
                self.error = None;
            }
        }
    }

    /// The preview: the frame (down-scaled to fit only), the crop overlay (GTC), or the empty state.
    fn preview_area(&mut self, ui: &mut egui::Ui, sx: &Sx, r: ERect, edit: bool) {
        let p = ui.painter().clone();
        p.rect_filled(r, CornerRadius::same(4), sx.bg_main);
        let Some(d) = &self.doc else {
            let c = r.center();
            k::icon(ui, "film", pos2(c.x, c.y - 18.0), 36.0, sx.text_secondary);
            p.text(pos2(c.x, c.y + 12.0), Align2::CENTER_TOP, "Open or drop an animated GIF to begin", k::normal(13.0), sx.text_secondary);
            return;
        };
        let ppp = ui.ctx().pixels_per_point();
        let (sw, sh) = (d.frames.index.width as f32, d.frames.index.height as f32);
        let scale = (r.width() * ppp / sw).min(r.height() * ppp / sh).min(1.0);
        let img = ERect::from_center_size(r.center(), vec2(sw * scale / ppp, sh * scale / ppp));
        let clip = p.with_clip_rect(r.intersect(p.clip_rect()));
        if let Some(t) = &self.preview {
            clip.image(t.id(), img, ERect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        }
        // Crop overlay.
        let per = img.width() / sw;
        let to_view = |c: (i32, i32, i32, i32)| ERect::from_min_size(pos2(img.min.x + c.0 as f32 * per, img.min.y + c.1 as f32 * per), vec2(c.2 as f32 * per, c.3 as f32 * per));
        let to_src = |pt: egui::Pos2| (((pt.x - img.min.x) / per).clamp(0.0, sw) as f64, ((pt.y - img.min.y) / per).clamp(0.0, sh) as f64);
        let crop = to_view(self.crop);
        let shade = Color32::from_black_alpha(150);
        clip.rect_filled(ERect::from_min_max(img.min, pos2(img.max.x, crop.min.y)), 0.0, shade);
        clip.rect_filled(ERect::from_min_max(pos2(img.min.x, crop.max.y), img.max), 0.0, shade);
        clip.rect_filled(ERect::from_min_max(pos2(img.min.x, crop.min.y), pos2(crop.min.x, crop.max.y)), 0.0, shade);
        clip.rect_filled(ERect::from_min_max(pos2(crop.max.x, crop.min.y), pos2(img.max.x, crop.max.y)), 0.0, shade);
        let frame = crop.shrink(1.0);
        let halo = tk::halo(sx.accent);
        clip.rect_stroke(frame, 0.0, Stroke::new(3.0, halo), StrokeKind::Middle);
        clip.rect_stroke(frame, 0.0, Stroke::new(1.5, sx.accent), StrokeKind::Middle);
        if edit {
            for y in [frame.min.y, frame.center().y, frame.max.y] {
                for x in [frame.min.x, frame.center().x, frame.max.x] {
                    if x != frame.center().x || y != frame.center().y {
                        let h = ERect::from_center_size(pos2(x, y), vec2(8.0, 8.0));
                        clip.rect_filled(h, 0.0, sx.accent);
                        clip.rect_stroke(h, 0.0, Stroke::new(1.0, halo), StrokeKind::Middle);
                    }
                }
            }
        }
        let hit = img.expand(8.0);
        let resp = ui.interact(hit.intersect(r), ui.scope_id().with("gt-crop"), if edit { Sense::click_and_drag() } else { Sense::hover() });
        let edges_at = |pt: egui::Pos2| -> Edges {
            if !edit || !hit.contains(pt) {
                return Edges::None;
            }
            let g = 8.0;
            let in_y = pt.y >= crop.min.y - g && pt.y <= crop.max.y + g;
            let in_x = pt.x >= crop.min.x - g && pt.x <= crop.max.x + g;
            let l = in_y && (pt.x - crop.min.x).abs() <= g;
            let rr = !l && in_y && (pt.x - crop.max.x).abs() <= g;
            let t = in_x && (pt.y - crop.min.y).abs() <= g;
            let b = !t && in_x && (pt.y - crop.max.y).abs() <= g;
            if l || rr || t || b {
                Edges::Some { l, t, r: rr, b }
            } else if crop.contains(pt) {
                Edges::Move
            } else {
                Edges::New
            }
        };
        let hover = ui.input(|i| i.pointer.hover_pos());
        let cursor_edges = self.crop_drag.map(|d| d.0).or_else(|| hover.filter(|h| hit.contains(*h) && r.contains(*h)).map(edges_at));
        if let Some(e) = cursor_edges {
            let icon = match e {
                Edges::Some { l, t, r: rr, b } if (l && t) || (rr && b) => Some(egui::CursorIcon::ResizeNwSe),
                Edges::Some { l, t, r: rr, b } if (rr && t) || (l && b) => Some(egui::CursorIcon::ResizeNeSw),
                Edges::Some { l, r: rr, .. } if l || rr => Some(egui::CursorIcon::ResizeHorizontal),
                Edges::Some { .. } => Some(egui::CursorIcon::ResizeVertical),
                Edges::Move => Some(egui::CursorIcon::Move),
                Edges::New => Some(egui::CursorIcon::Crosshair),
                Edges::None => None,
            };
            if let Some(c) = icon {
                ui.ctx().set_cursor_icon(c);
            }
        }
        if resp.drag_started() || (resp.is_pointer_button_down_on() && self.crop_drag.is_none()) {
            if let Some(pt) = resp.interact_pointer_pos() {
                let e = edges_at(pt);
                if e != Edges::None {
                    self.crop_drag = Some((e, to_src(pt), self.crop));
                }
            }
        }
        if let Some((e, start, c0)) = self.crop_drag {
            if let Some(pt) = ui.input(|i| i.pointer.latest_pos()) {
                let (cx, cy) = to_src(pt);
                let (x, y) = (cx.round() as i32, cy.round() as i32);
                let (mut l, mut t, mut rr, mut b) = (c0.0, c0.1, c0.0 + c0.2, c0.1 + c0.3);
                match e {
                    Edges::New => {
                        let (sx0, sy0) = (start.0.round() as i32, start.1.round() as i32);
                        l = sx0.min(x);
                        t = sy0.min(y);
                        rr = sx0.max(x);
                        b = sy0.max(y);
                    }
                    Edges::Move => {
                        let dx = ((cx - start.0).round() as i32).clamp(-c0.0, sw as i32 - (c0.0 + c0.2));
                        let dy = ((cy - start.1).round() as i32).clamp(-c0.1, sh as i32 - (c0.1 + c0.3));
                        l += dx;
                        rr += dx;
                        t += dy;
                        b += dy;
                    }
                    Edges::Some { l: el, t: et, r: er, b: eb } => {
                        if el {
                            l = x.min(rr - 1);
                        }
                        if er {
                            rr = x.max(l + 1);
                        }
                        if et {
                            t = y.min(b - 1);
                        }
                        if eb {
                            b = y.max(t + 1);
                        }
                    }
                    Edges::None => {}
                }
                // A click without a drag keeps the current box instead of making a 0 pixel one.
                if rr - l >= 1 && b - t >= 1 {
                    self.set_crop((l, t, rr - l, b - t));
                }
            }
            if !ui.input(|i| i.pointer.primary_down()) {
                self.crop_drag = None;
            }
        }
    }

    #[cfg(test)]
    pub fn load_now(&mut self, path: &Path, ctx: &egui::Context) {
        self.load(path.to_path_buf(), ctx);
        let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while self.loading.is_some() && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(10));
            self.poll(ctx, 0.0);
        }
    }

    #[cfg(test)]
    pub fn select_for_test(&mut self, start: usize, end: usize, crop: Option<(i32, i32, i32, i32)>) {
        self.set_start_index(start);
        self.set_end_index(end);
        if let Some(c) = crop {
            self.set_crop(c);
        }
    }
}

impl Doc {
    fn new_shared(frames: Arc<GifFrames>) -> Self {
        let mut starts = vec![0u64];
        for i in 0..frames.index.frames.len() {
            starts.push(starts[i] + frames.index.delay(i) as u64);
        }
        Doc { frames, starts }
    }
}

#[cfg(test)]
pub(crate) fn test_gif(path: &Path, n: u8) {
    let mut w = GifWriter::new(std::fs::File::create(path).unwrap(), 64, 40, Some(0)).unwrap();
    for i in 0..n {
        let mut b = Bitmap::filled(64, 40, [0x30, 0x30, 0x30, 255]);
        for y in 10..30 {
            for x in (i as u32 * 4)..(i as u32 * 4 + 12).min(64) {
                b.set_pixel(x, y, [0x09, 0xAA, 0xFF, 255]);
            }
        }
        w.frame(&b, 10 + (i % 3) as u16 * 5).unwrap();
    }
    w.finish().unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_snap_to_frames() {
        let dir = std::env::temp_dir().join(format!("lx-giftrim-times-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("a.gif");
        test_gif(&f, 6);
        let doc = Doc::new(GifFrames::open(std::fs::read(&f).unwrap(), || false).unwrap());
        // Delays 10, 15, 20, 10, 15, 20 cs: starts 0, .10, .25, .45, .55, .70, end .90.
        assert_eq!(doc.count(), 6);
        assert!((doc.duration() - 0.9).abs() < 1e-9);
        assert_eq!(doc.frame_at(0.30), 2);
        assert_eq!(doc.frame_at(5.0), 5);
        assert_eq!(doc.nearest(0.32, false), 2);
        assert_eq!(doc.nearest(0.40, false), 3);
        assert_eq!(doc.nearest(0.89, true), 6);
        assert_eq!(doc.nearest(0.89, false), 5);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn exports_lossless_and_reencoded() {
        let dir = std::env::temp_dir().join(format!("lx-giftrim-export-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("a.gif");
        test_gif(&f, 8);
        let doc = Doc::new(GifFrames::open(std::fs::read(&f).unwrap(), || false).unwrap());
        let cancel = AtomicBool::new(false);
        let out = dir.join("a-trimmed.gif");
        // Frames from 2 cover the screen without transparency: a plain copy.
        assert_eq!(export(&doc, &f, &out, 2, 5, false, (0, 0, 64, 40), (64, 40), &|_| {}, &cancel), Ok(true));
        let t = lx_core::gifanim::GifIndex::parse(&std::fs::read(&out).unwrap()).unwrap();
        assert_eq!(t.frames.len(), 3);
        // Cropped and halved: re-encoded at 16 x 10.
        assert_eq!(export(&doc, &f, &out, 0, 8, false, (0, 0, 32, 20), (16, 10), &|_| {}, &cancel), Ok(true));
        let t = lx_core::gifanim::GifIndex::parse(&std::fs::read(&out).unwrap()).unwrap();
        assert_eq!((t.width, t.height, t.frames.len()), (16, 10, 8));
        assert!(export(&doc, &f, &f, 0, 2, true, (0, 0, 64, 40), (64, 40), &|_| {}, &cancel).is_err());
        assert!(export(&doc, &f, &dir.join("x.png"), 0, 2, true, (0, 0, 64, 40), (64, 40), &|_| {}, &cancel).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn window_selection_rules() {
        let dir = std::env::temp_dir().join(format!("lx-giftrim-win-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("a.gif");
        test_gif(&f, 6);
        let ctx = egui::Context::default();
        let mut w = GifTrimmerWin::default();
        w.load_now(&f, &ctx);
        assert_eq!((w.start, w.end, w.pos), (0, 6, 0));
        assert!(!w.can_trim());
        w.set_start(0.30);
        assert_eq!((w.start, w.pos), (2, 2));
        w.set_end(0.1);
        assert_eq!(w.end, 3, "end stays after start");
        assert!(w.can_trim());
        w.set_crop((10, 5, 20, 20));
        assert!(w.reencode && w.transformed());
        w.reset_crop();
        assert!(!w.transformed());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
