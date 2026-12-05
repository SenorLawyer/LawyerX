//! ShareX's Animated GIF maker (ShareX.Tools/Tools/AnimatedGifMaker): a list of images, a frame
//! delay and looping, a playing preview, and a GIF made of the images fitted into the first
//! one's size. Spec: docs/port/video-tools-spec.md section 4.

use crate::commands::Dialog;
use crate::sx::Sx;
use crate::vtkit::{self as k, Pick, PickKind, VtRequest};
use egui::{pos2, vec2, Align2, CornerRadius, Rect as ERect, Sense, Stroke};
use lx_core::Bitmap;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};

const MAX_PREVIEW: u32 = 1200;

/// GetFitDestinationRectangle + Resize(Fit): `src` scaled to fit w x h, centred, transparent around.
pub fn fit(src: &Bitmap, w: u32, h: u32) -> Bitmap {
    let mut out = Bitmap::new(w, h);
    if src.width() == 0 || src.height() == 0 || w == 0 || h == 0 {
        return out;
    }
    let scale = (w as f64 / src.width() as f64).min(h as f64 / src.height() as f64);
    let dw = ((src.width() as f64 * scale).round() as u32).clamp(1, w);
    let dh = ((src.height() as f64 * scale).round() as u32).clamp(1, h);
    let scaled = if dw == src.width() && dh == src.height() { src.clone() } else { src.resized(dw, dh) };
    out.blit(&scaled, ((w - dw) / 2) as i32, ((h - dh) / 2) as i32);
    out
}

/// GetPreviewSize (GMS:122-133).
pub fn preview_size(w: u32, h: u32) -> (u32, u32) {
    let largest = w.max(h);
    if largest <= MAX_PREVIEW {
        return (w, h);
    }
    let s = MAX_PREVIEW as f64 / largest as f64;
    (((w as f64 * s).round() as u32).max(1), ((h as f64 * s).round() as u32).max(1))
}

fn load(path: &str) -> Result<Bitmap, String> {
    lx_platform::os::image::load(Path::new(path)).map_err(|_| format!("Unable to load image: {}", Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()))
}

/// AnimatedGifMakerService.Create (GMS:56-99): written beside the output, then moved over it.
pub fn create(output: &Path, images: &[String], delay_ms: u32, looped: bool, repeat: u16) -> Result<(), String> {
    if images.len() < 2 {
        return Err("At least two images are required.".into());
    }
    let dir = output.parent().filter(|d| !d.as_os_str().is_empty()).ok_or("An output folder is required.")?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let first = load(&images[0])?;
    let (w, h) = (first.width(), first.height());
    let tmp = dir.join(format!(".{}.{}.tmp", output.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), std::process::id()));
    let result = (|| {
        let file = std::io::BufWriter::new(std::fs::File::create(&tmp).map_err(|e| e.to_string())?);
        let mut gif = lx_core::gifanim::GifWriter::new(file, w, h, looped.then_some(repeat))?;
        let delay_cs = (delay_ms / 10).min(u16::MAX as u32) as u16;
        gif.frame(&fit(&first, w, h), delay_cs)?;
        for p in &images[1..] {
            gif.frame(&fit(&load(p)?, w, h), delay_cs)?;
        }
        let mut file = gif.finish()?;
        std::io::Write::flush(&mut file).map_err(|e| e.to_string())?;
        drop(file);
        std::fs::rename(&tmp, output).or_else(|_| std::fs::copy(&tmp, output).map(|_| ())).map_err(|e| e.to_string())
    })();
    let _ = std::fs::remove_file(&tmp);
    result
}

/// A preview build: its version and the fitted frames.
type PreviewResult = (u64, Result<Vec<Bitmap>, String>);

struct Preview {
    frames: Vec<egui::TextureHandle>,
    size: (u32, u32),
}

pub struct GifMakerWin {
    pub requests: Vec<VtRequest>,
    images: Vec<String>,
    selected: BTreeSet<usize>,
    current: Option<usize>,
    delay: f64,
    looped: bool,
    repeat: f64,
    output: String,
    message: String,
    busy: Option<Receiver<Result<PathBuf, String>>>,
    preview: Option<Preview>,
    loading: Option<(u64, Receiver<PreviewResult>)>,
    version: u64,
    /// When the preview should be rebuilt (100 ms after a change).
    rebuild_at: Option<f64>,
    frame: usize,
    repeats_done: u32,
    frame_since: f64,
    stopped: bool,
    scroll_to: Option<usize>,
    pending_save: Option<PathBuf>,
}

impl Default for GifMakerWin {
    fn default() -> Self {
        Self { requests: Vec::new(), images: Vec::new(), selected: BTreeSet::new(), current: None, delay: 500.0, looped: true, repeat: 0.0, output: String::new(), message: String::new(), busy: None, preview: None, loading: None, version: 0, rebuild_at: None, frame: 0, repeats_done: 0, frame_since: 0.0, stopped: false, scroll_to: None, pending_save: None }
    }
}

impl GifMakerWin {
    /// AddFiles (GMVM:114-132).
    pub fn add_files(&mut self, files: Vec<PathBuf>, now: f64) {
        let before = self.images.len();
        self.images.extend(files.into_iter().filter(|f| f.is_file()).map(|f| f.to_string_lossy().into_owned()));
        if self.current.is_none() && !self.images.is_empty() {
            self.current = Some(0);
            self.selected = [0].into();
        }
        if self.images.len() != before {
            self.list_changed(now);
        }
    }

    fn list_changed(&mut self, now: f64) {
        self.output.clear();
        self.message.clear();
        self.version += 1;
        self.rebuild_at = Some(now + 0.1);
        if self.images.len() < 2 {
            self.preview = None;
            self.loading = None;
        }
    }

    fn options_changed(&mut self) {
        self.output.clear();
        self.message.clear();
        self.restart();
    }

    fn restart(&mut self) {
        self.frame = 0;
        self.repeats_done = 0;
        self.frame_since = -1.0;
        self.stopped = false;
    }

    pub fn picked(&mut self, slot: &str, paths: Vec<PathBuf>) {
        match slot {
            "add" => self.add_files(paths, 0.0),
            "save" => self.pending_save = paths.into_iter().next(),
            _ => {}
        }
    }

    fn can_create(&self) -> bool {
        self.busy.is_none() && self.images.len() > 1 && (10.0..=655350.0).contains(&self.delay) && (0.0..=65535.0).contains(&self.repeat)
    }

    fn create(&mut self, output: PathBuf, ctx: &egui::Context) {
        if !self.can_create() {
            return;
        }
        let (tx, rx) = channel();
        let (images, delay, looped, repeat, ctx) = (self.images.clone(), self.delay as u32, self.looped, self.repeat as u16, ctx.clone());
        std::thread::spawn(move || {
            let r = create(&output, &images, delay, looped, repeat).map(|_| output);
            let _ = tx.send(r);
            ctx.request_repaint();
        });
        self.message = "Creating animated GIF...".into();
        self.busy = Some(rx);
    }

    fn remove(&mut self, now: f64) {
        let gone: Vec<usize> = if !self.selected.is_empty() { self.selected.iter().copied().collect() } else { self.current.into_iter().collect() };
        for i in gone.into_iter().rev() {
            if i < self.images.len() {
                self.images.remove(i);
            }
        }
        self.selected.clear();
        self.current = (!self.images.is_empty()).then_some(0);
        if self.current.is_some() {
            self.selected.insert(0);
        }
        self.list_changed(now);
    }

    fn move_by(&mut self, d: isize, now: f64) {
        let Some(i) = self.current else { return };
        let j = i as isize + d;
        if j < 0 || j as usize >= self.images.len() {
            return;
        }
        let j = j as usize;
        self.images.swap(i, j);
        let swap = |x: usize| if x == i { j } else if x == j { i } else { x };
        self.selected = self.selected.iter().map(|x| swap(*x)).collect();
        self.current = Some(j);
        self.scroll_to = Some(j);
        self.list_changed(now);
    }

    fn poll(&mut self, ctx: &egui::Context, now: f64) {
        if let Some(rx) = &self.busy {
            if let Ok(r) = rx.try_recv() {
                self.busy = None;
                match r {
                    Ok(p) => {
                        self.output = p.to_string_lossy().into_owned();
                        self.message = "Animated GIF created.".into();
                    }
                    Err(e) => self.message = format!("Failed to create GIF: {e}"),
                }
            }
        }
        if self.rebuild_at.is_some_and(|t| now >= t) {
            self.rebuild_at = None;
            if self.images.len() >= 2 {
                let (tx, rx) = channel();
                let (images, v, ctx2) = (self.images.clone(), self.version, ctx.clone());
                std::thread::spawn(move || {
                    let r = (|| {
                        let first = load(&images[0])?;
                        let (w, h) = preview_size(first.width(), first.height());
                        let mut out = vec![fit(&first, w, h)];
                        for p in &images[1..] {
                            out.push(fit(&load(p)?, w, h));
                        }
                        Ok(out)
                    })();
                    let _ = tx.send((v, r));
                    ctx2.request_repaint();
                });
                self.loading = Some((v, rx));
            }
        }
        if let Some((_, rx)) = &self.loading {
            if let Ok((v, r)) = rx.try_recv() {
                self.loading = None;
                if v == self.version {
                    match r {
                        Ok(frames) => {
                            let size = frames.first().map(|b| (b.width(), b.height())).unwrap_or((1, 1));
                            let textures = frames.iter().enumerate().map(|(i, b)| crate::gfx::load_texture(ctx, format!("gif-maker-{v}-{i}"), egui::ColorImage::from_rgba_unmultiplied([b.width() as usize, b.height() as usize], &b.to_rgba()), egui::TextureOptions::LINEAR)).collect();
                            self.preview = Some(Preview { frames: textures, size });
                            self.restart();
                        }
                        Err(e) => {
                            self.preview = None;
                            self.message = format!("Preview failed: {e}");
                        }
                    }
                }
            }
        }
        // The preview timer (GMVM:375-407).
        if let Some(p) = &self.preview {
            let n = p.frames.len();
            if n > 1 && !self.stopped {
                let interval = (self.delay.clamp(10.0, 655350.0)) / 1000.0;
                if self.frame_since < 0.0 {
                    self.frame_since = now;
                }
                while now - self.frame_since >= interval && !self.stopped {
                    self.frame_since += interval;
                    if self.frame < n - 1 {
                        self.frame += 1;
                    } else if !self.looped || self.repeat > 0.0 && self.repeats_done >= self.repeat as u32 {
                        self.stopped = true;
                    } else {
                        self.repeats_done += 1;
                        self.frame = 0;
                    }
                }
                if !self.stopped {
                    ctx.request_repaint_after(std::time::Duration::from_secs_f64((self.frame_since + interval - now).max(0.005)));
                }
            }
        }
        if self.rebuild_at.is_some() || self.loading.is_some() || self.busy.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui, dark: bool) {
        let sx = Sx::of(dark);
        let now = ui.input(|i| i.time);
        let ctx = ui.ctx().clone();
        let dropped = k::dropped(ui);
        if !dropped.is_empty() {
            self.add_files(dropped, now);
        }
        if let Some(p) = self.pending_save.take() {
            self.create(p.with_extension("gif"), &ctx);
        }
        self.poll(&ctx, now);
        let full = ui.max_rect();
        ui.painter().rect_filled(full, 0.0, sx.bg_main);
        let inner = full.shrink(16.0);
        let foot = ERect::from_min_max(pos2(inner.min.x, inner.max.y - 40.0), inner.max);
        let top = ERect::from_min_max(inner.min, pos2(inner.max.x, foot.min.y - 12.0));
        let c1 = ERect::from_min_size(top.min, vec2(360.0, top.height()));
        let c2 = ERect::from_min_size(pos2(c1.max.x + 12.0, top.min.y), vec2(320.0, top.height()));
        let c3 = ERect::from_min_max(pos2(c2.max.x + 12.0, top.min.y), top.max);

        // Images.
        k::panel(ui, &sx, c1);
        let p1 = c1.shrink(12.0);
        let mut x = p1.min.x;
        let aw = k::button_w(ui, Some("plus"), "Add...");
        if k::button(ui, &sx, ERect::from_min_size(pos2(x, p1.min.y), vec2(aw, 40.0)), "add", Some("plus"), "Add...", true, None).clicked() {
            self.requests.push(VtRequest::Pick(Pick::new(Dialog::GifMaker, "add", PickKind::Files, "Add images").filter("All images", "*.png;*.jpg;*.jpeg;*.gif;*.bmp;*.webp;*.tif;*.tiff;*.ico")));
        }
        x += aw + 8.0;
        let can_remove = !self.selected.is_empty() || self.current.is_some();
        let can_up = self.current.is_some_and(|i| i > 0);
        let can_down = self.current.is_some_and(|i| i + 1 < self.images.len());
        let mut act = None;
        for (id, icon, en) in [("remove", "trash", can_remove), ("up", "arrow-up", can_up), ("down", "arrow-down", can_down)] {
            if k::button(ui, &sx, ERect::from_min_size(pos2(x, p1.min.y), vec2(33.0, 40.0)), id, Some(icon), "", en, None).clicked() {
                act = Some(id);
            }
            x += 33.0 + 8.0;
        }
        match act {
            Some("remove") => self.remove(now),
            Some("up") => self.move_by(-1, now),
            Some("down") => self.move_by(1, now),
            _ => {}
        }
        let count = if self.images.len() == 1 { "1 image".to_string() } else { format!("{} images", self.images.len()) };
        ui.painter().text(pos2(p1.max.x, p1.min.y + 20.0), Align2::RIGHT_CENTER, count, k::semi(13.0), sx.text_secondary);
        let list = ERect::from_min_max(pos2(p1.min.x, p1.min.y + 50.0), p1.max);
        self.list(ui, &sx, list);

        // Animation.
        let anim = ERect::from_min_size(c2.min, vec2(c2.width(), 16.0 + 20.0 + 10.0 + 40.0 + 10.0 + 32.0 + 10.0 + 40.0 + 10.0 + 17.0 + 16.0));
        k::panel(ui, &sx, anim);
        let a = anim.shrink(16.0);
        let mut y = a.min.y;
        k::label(ui, ERect::from_min_size(pos2(a.min.x, y), vec2(a.width(), 20.0)), "Animation", k::semi(15.0), sx.text);
        y += 30.0;
        let ms_w = k::text_w(ui, "ms", &k::normal(13.0));
        k::label(ui, ERect::from_min_size(pos2(a.min.x, y), vec2(110.0, 40.0)), "Frame delay", k::normal(13.0), sx.text_secondary);
        let nr = ERect::from_min_max(pos2(a.min.x + 120.0, y), pos2(a.max.x - ms_w - 10.0, y + 40.0));
        if k::number(ui, &sx, nr, "delay", &mut self.delay, 10.0, 60000.0, 100.0, true) {
            self.options_changed();
        }
        k::label(ui, ERect::from_min_max(pos2(nr.max.x + 10.0, y), pos2(a.max.x, y + 40.0)), "ms", k::normal(13.0), sx.text_secondary);
        y += 50.0;
        let t = "Loop animation";
        if k::check(ui, &sx, ERect::from_min_size(pos2(a.min.x, y), vec2(k::check_w(ui, t, &k::semi(13.0)), 32.0)), "loop", t, &mut self.looped, true, k::semi(13.0)) {
            self.options_changed();
        }
        y += 42.0;
        k::label(ui, ERect::from_min_size(pos2(a.min.x, y), vec2(110.0, 40.0)), "Repeat count", k::normal(13.0), if self.looped { sx.text_secondary } else { k::dim(sx.text_secondary) });
        if k::number(ui, &sx, ERect::from_min_max(pos2(a.min.x + 120.0, y), pos2(a.max.x, y + 40.0)), "repeat", &mut self.repeat, 0.0, 65535.0, 1.0, self.looped) {
            self.options_changed();
        }
        y += 50.0;
        k::wrapped(ui, ERect::from_min_size(pos2(a.min.x, y), vec2(a.width(), 40.0)), "0 repeats forever.", k::semi(13.0), sx.text_secondary);
        let mut y = anim.max.y + 12.0;
        // HasOutput: the file was written (checked once, when the output was set).
        if !self.output.is_empty() {
            let r = ERect::from_min_size(pos2(c2.min.x, y), vec2(c2.width(), 12.0 + 20.0 + 8.0 + 40.0 + 12.0));
            k::panel(ui, &sx, r);
            let o = r.shrink(12.0);
            k::label(ui, ERect::from_min_size(o.min, vec2(o.width(), 20.0)), "Output", k::semi(15.0), sx.text);
            let br = ERect::from_min_size(pos2(o.max.x - 33.0, o.min.y + 28.0), vec2(33.0, 40.0));
            k::label(ui, ERect::from_min_max(pos2(o.min.x, br.min.y), pos2(br.min.x - 8.0, br.max.y)), &self.output, k::normal(13.0), sx.text_secondary);
            if k::button(ui, &sx, br, "open-output", Some("folder-open"), "", true, None).clicked() {
                self.requests.push(VtRequest::Reveal(PathBuf::from(&self.output)));
            }
            y = r.max.y + 12.0;
        }
        if !self.message.is_empty() {
            let h = k::wrapped_height(ui, &self.message, k::semi(13.0), c2.width() - 24.0);
            let r = ERect::from_min_size(pos2(c2.min.x, y), vec2(c2.width(), h + 24.0));
            k::panel(ui, &sx, r);
            k::wrapped(ui, r.shrink(12.0), &self.message, k::semi(13.0), sx.text_secondary);
        }

        // Preview.
        k::panel(ui, &sx, c3);
        let head = ERect::from_min_size(c3.min + vec2(1.0, 1.0), vec2(c3.width() - 2.0, 10.0 + 20.0 + 10.0));
        let p = ui.painter().clone();
        p.rect_filled(head, CornerRadius { nw: 3, ne: 3, sw: 0, se: 0 }, sx.bg_toolbar);
        p.hline(head.x_range(), head.max.y, Stroke::new(1.0, sx.border));
        k::label(ui, ERect::from_min_max(pos2(head.min.x + 12.0, head.min.y), head.max), "Preview", k::semi(15.0), sx.text);
        p.text(pos2(head.max.x - 12.0, head.center().y), Align2::RIGHT_CENTER, format!("{} frames \u{2022} {} ms", self.images.len(), self.delay as i64), k::semi(13.0), sx.text_secondary);
        let body = ERect::from_min_max(pos2(c3.min.x + 1.0, head.max.y + 1.0), c3.max - vec2(1.0, 1.0));
        if self.rebuild_at.is_some() || self.loading.is_some() {
            k::progress(ui, &sx, ERect::from_min_size(body.min, vec2(body.width(), 4.0)), None);
        }
        match &self.preview {
            Some(pv) if !pv.frames.is_empty() => {
                let area = body.shrink(12.0);
                let (w, h) = (pv.size.0 as f32 / ui.ctx().pixels_per_point(), pv.size.1 as f32 / ui.ctx().pixels_per_point());
                let s = (area.width() / w).min(area.height() / h).min(1.0);
                let r = ERect::from_center_size(area.center(), vec2(w * s, h * s));
                let tex = &pv.frames[self.frame.min(pv.frames.len() - 1)];
                p.image(tex.id(), r, ERect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), egui::Color32::WHITE);
            }
            _ => {
                let c = body.center();
                k::icon(ui, "film", pos2(c.x, c.y - 20.0), 54.0, sx.text_secondary);
                p.text(pos2(c.x, c.y + 7.0 + 8.0), Align2::CENTER_TOP, "Add at least two images to preview the animation.", k::semi(13.0), sx.text_secondary);
            }
        }

        // Create GIF...
        let cw = k::button_w(ui, Some("film"), "Create GIF...");
        if k::button(ui, &sx, ERect::from_min_max(pos2(foot.max.x - cw, foot.min.y), foot.max), "create", Some("film"), "Create GIF...", self.can_create(), None).clicked() {
            let first = Path::new(&self.images[0]);
            let name = format!("{}_animated.gif", first.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
            self.requests.push(VtRequest::Pick(Pick::new(Dialog::GifMaker, "save", PickKind::Save, "Save animated GIF").filter("GIF images", "*.gif").start(first.parent().map(Path::to_path_buf)).name(&name)));
        }
    }

    fn list(&mut self, ui: &mut egui::Ui, sx: &Sx, r: ERect) {
        let p = ui.painter().clone();
        p.rect_filled(r, CornerRadius::same(4), sx.bg_main);
        if self.images.is_empty() {
            let c = r.center();
            k::icon(ui, "drag-drop-upload", pos2(c.x, c.y - 25.0), 42.0, sx.text_secondary);
            p.text(pos2(c.x, c.y + 4.0), Align2::CENTER_TOP, "Drop images here or use the Add button", k::semi(13.0), sx.text_secondary);
            return;
        }
        let row_h = 32.0;
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r).id_salt("gif-list"));
        child.set_clip_rect(r);
        let mut clicked = None;
        let scroll_to = self.scroll_to.take();
        egui::ScrollArea::vertical().id_salt("gif-list-scroll").auto_shrink([false, false]).show(&mut child, |ui| {
            for (i, path) in self.images.iter().enumerate() {
                let (row, resp) = ui.allocate_exact_size(vec2(r.width(), row_h), Sense::click());
                if scroll_to == Some(i) {
                    ui.scroll_to_rect(row, None);
                }
                let sel = self.selected.contains(&i);
                let p = ui.painter();
                if sel {
                    p.rect_filled(row.shrink(1.0), CornerRadius::same(4), sx.accent);
                } else if resp.hovered() {
                    p.rect_filled(row.shrink(1.0), CornerRadius::same(4), sx.control_hover);
                }
                let ink = if sel { sx.on_accent } else { sx.text_secondary };
                crate::icons::modern(p, "image", ERect::from_min_size(pos2(row.min.x + 8.0, row.center().y - 8.0), vec2(16.0, 16.0)), 16.0, ink);
                k::label(ui, ERect::from_min_max(pos2(row.min.x + 8.0 + 16.0 + 10.0, row.min.y), pos2(row.max.x - 8.0, row.max.y)), path, k::semi(13.0), ink);
                if resp.clicked() {
                    clicked = Some(i);
                }
            }
        });
        // SelectionMode="Multiple": a click selects the item alone, Ctrl+click adds or
        // removes it, Shift+click selects the range from the last clicked item.
        if let Some(i) = clicked {
            let m = ui.input(|i| i.modifiers);
            if m.command {
                if !self.selected.remove(&i) {
                    self.selected.insert(i);
                }
            } else if m.shift {
                let a = self.current.unwrap_or(i);
                self.selected = (a.min(i)..=a.max(i)).collect();
            } else {
                self.selected = [i].into();
            }
            self.current = Some(i);
        }
    }

    #[cfg(test)]
    pub fn load_preview_now(&mut self, ctx: &egui::Context) {
        self.rebuild_at = Some(0.0);
        self.poll(ctx, 0.0);
        if let Some((_, rx)) = &self.loading {
            let (v, r) = rx.recv().unwrap();
            let (tx, rx2) = channel();
            tx.send((v, r)).unwrap();
            self.loading = Some((v, rx2));
        }
        self.poll(ctx, 0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fits_and_previews_as_sharex() {
        let b = Bitmap::filled(100, 50, [9, 9, 9, 255]);
        let f = fit(&b, 100, 100);
        assert_eq!(f.pixel(50, 10)[3], 0, "transparent band above");
        assert_eq!(f.pixel(50, 50), [9, 9, 9, 255]);
        assert_eq!(preview_size(2400, 1200), (1200, 600));
        assert_eq!(preview_size(800, 600), (800, 600));
    }

    #[test]
    fn list_editing() {
        let dir = std::env::temp_dir().join(format!("lx-gifmaker-list-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let files: Vec<PathBuf> = (0..3).map(|i| dir.join(format!("{i}.png"))).collect();
        for f in &files {
            std::fs::write(f, lx_core::encode::png_bytes(&Bitmap::filled(4, 4, [1, 2, 3, 255]), lx_core::encode::PngEffort::Fast).unwrap()).unwrap();
        }
        let mut w = GifMakerWin::default();
        w.add_files(files.clone(), 0.0);
        assert_eq!((w.images.len(), w.current), (3, Some(0)));
        w.move_by(1, 0.0);
        assert_eq!(w.images[1], files[0].to_string_lossy());
        assert_eq!(w.current, Some(1));
        w.remove(0.0);
        assert_eq!(w.images.len(), 2);
        assert!(w.can_create());
        w.delay = 5.0;
        assert!(!w.can_create());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn creates_a_gif_with_the_delay_and_repeat() {
        let dir = std::env::temp_dir().join(format!("lx-gifmaker-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut files = Vec::new();
        for (i, c) in [[0, 0, 255, 255], [0, 255, 0, 255], [255, 0, 0, 255]].iter().enumerate() {
            let f = dir.join(format!("{i}.png"));
            let size = if i == 1 { (40, 20) } else { (20, 20) };
            std::fs::write(&f, lx_core::encode::png_bytes(&Bitmap::filled(size.0, size.1, *c), lx_core::encode::PngEffort::Fast).unwrap()).unwrap();
            files.push(f.to_string_lossy().into_owned());
        }
        let out = dir.join("out.gif");
        create(&out, &files, 250, true, 2).unwrap();
        let idx = lx_core::gifanim::GifIndex::parse(&std::fs::read(&out).unwrap()).unwrap();
        assert_eq!((idx.width, idx.height, idx.frames.len()), (20, 20, 3));
        assert!(idx.frames.iter().all(|f| f.delay == 25));
        assert!(idx.looped && idx.repeat == 2);
        create(&out, &files, 100, false, 0).unwrap();
        assert!(!lx_core::gifanim::GifIndex::parse(&std::fs::read(&out).unwrap()).unwrap().looped);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
