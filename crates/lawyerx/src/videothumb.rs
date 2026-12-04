//! ShareX's Video thumbnailer (ShareX.Tools/Tools/VideoThumbnailer): frames taken by ffmpeg
//! at even (or random) times, optionally combined into a contact sheet with the video's info and
//! timestamps, then saved, opened or uploaded. Spec: docs/port/video-tools-spec.md section 2.

use crate::commands::Dialog;
use crate::ffmpeg::{self, VideoInfo};
use crate::settings::Settings;
use crate::sx::Sx;
use crate::vtkit::{self as k, Dropdowns, Pick, PickKind, VtRequest};
use egui::{pos2, vec2, Rect as ERect};
use lx_core::Bitmap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::time::Duration;

const OPTIONS: &str = "ToolsSettings.VideoThumbnailOptions";
pub const FORMATS: [(&str, &str, &str); 5] = [("PNG", "PNG", "png"), ("JPEG", "JPEG", "jpg"), ("WEBP", "WebP", "webp"), ("GIF", "GIF", "gif"), ("BMP", "BMP", "bmp")];
pub const LOCATIONS: [(&str, &str); 3] = [("DefaultFolder", "Default screenshots folder"), ("ParentFolder", "Same folder as video"), ("CustomFolder", "Custom folder")];

/// VideoThumbnailOptions, as the window edits them.
#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    pub video: String,
    pub location: usize,
    pub custom_dir: String,
    pub format: usize,
    pub count: f64,
    pub suffix: String,
    pub random: bool,
    pub upload: bool,
    pub keep: bool,
    pub open_dir: bool,
    pub max_width: f64,
    pub combine: bool,
    pub padding: f64,
    pub spacing: f64,
    pub columns: f64,
    pub add_info: bool,
    pub timestamp: bool,
    pub shadow: bool,
    pub border: bool,
    /// The task's screenshots folder (DefaultOutputDirectory).
    pub default_dir: PathBuf,
}

impl Options {
    fn read(s: &Settings) -> Self {
        let d = s.task_doc();
        let g = |f: &str| d.str(&format!("{OPTIONS}.{f}")).to_string();
        let n = |f: &str| d.num(&format!("{OPTIONS}.{f}"));
        let b = |f: &str| d.bool(&format!("{OPTIONS}.{f}"));
        let loc = g("OutputLocation");
        let fmt = g("ImageFormat");
        Options {
            video: g("LastVideoPath"),
            location: LOCATIONS.iter().position(|(j, _)| j.eq_ignore_ascii_case(&loc)).unwrap_or(0),
            custom_dir: g("CustomOutputDirectory"),
            format: FORMATS.iter().position(|(j, _, _)| j.eq_ignore_ascii_case(&fmt)).unwrap_or(0),
            count: n("ThumbnailCount").max(1.0),
            suffix: g("FilenameSuffix"),
            random: b("RandomFrame"),
            upload: b("UploadThumbnails"),
            keep: b("KeepScreenshots"),
            open_dir: b("OpenDirectory"),
            max_width: n("MaxThumbnailWidth").max(0.0),
            combine: b("CombineScreenshots"),
            padding: n("Padding").max(0.0),
            spacing: n("Spacing").max(0.0),
            columns: n("ColumnCount").max(1.0),
            add_info: b("AddVideoInfo"),
            timestamp: b("AddTimestamp"),
            shadow: b("DrawShadow"),
            border: b("DrawBorder"),
            // GetScreenshotsFolder: the screenshots folder and its sub folder pattern.
            default_dir: {
                let dir = s.save_dir();
                crate::pipeline::folder_from_pattern(&s.app().sub_folder, crate::clock::Local::now(), "", "").map(|sub| dir.join(sub)).unwrap_or(dir)
            },
        }
    }

    fn write(&self, s: &mut Settings) {
        let t = s.task_mut();
        let k = |f: &str| format!("{OPTIONS}.{f}");
        t.set(&k("LastVideoPath"), self.video.clone());
        t.set(&k("OutputLocation"), LOCATIONS[self.location].0);
        t.set(&k("CustomOutputDirectory"), self.custom_dir.clone());
        t.set(&k("ImageFormat"), FORMATS[self.format].0);
        t.set(&k("ThumbnailCount"), self.count as i64);
        t.set(&k("FilenameSuffix"), self.suffix.clone());
        t.set(&k("RandomFrame"), self.random);
        t.set(&k("UploadThumbnails"), self.upload);
        t.set(&k("KeepScreenshots"), self.keep);
        t.set(&k("OpenDirectory"), self.open_dir);
        t.set(&k("MaxThumbnailWidth"), self.max_width as i64);
        t.set(&k("CombineScreenshots"), self.combine);
        t.set(&k("Padding"), self.padding as i64);
        t.set(&k("Spacing"), self.spacing as i64);
        t.set(&k("ColumnCount"), self.columns as i64);
        t.set(&k("AddVideoInfo"), self.add_info);
        t.set(&k("AddTimestamp"), self.timestamp);
        t.set(&k("DrawShadow"), self.shadow);
        t.set(&k("DrawBorder"), self.border);
    }

    /// GetOutputDirectory (VTH:160-181).
    pub fn output_dir(&self, video: &Path) -> PathBuf {
        match LOCATIONS[self.location].0 {
            "ParentFolder" => video.parent().map(Path::to_path_buf).unwrap_or_default(),
            "CustomFolder" => PathBuf::from(ffmpeg::expand(&self.custom_dir)),
            _ => self.default_dir.clone(),
        }
    }
}

/// The seconds of each thumbnail (VTH:72-85, 183-198).
pub fn times(duration: f64, count: usize, random: bool, mut rnd: impl FnMut() -> f64) -> Vec<i64> {
    let slice = |n: usize| (duration / n as f64) as i64;
    (0..count)
        .map(|i| {
            if random {
                let seek: Vec<i64> = (1..count + 2).map(|j| slice(count + 2) * j as i64).collect();
                (rnd() * (seek[i + 1] - seek[i]) as f64 + seek[i] as f64) as i64
            } else {
                slice(count) * (i as i64 + 1)
            }
        })
        .collect()
}

/// `TimeSpan.ToString()` of whole seconds: `hh:mm:ss` (with `d.` days when over a day).
pub fn timespan(seconds: i64) -> String {
    let (d, rest) = (seconds / 86400, seconds % 86400);
    let s = format!("{:02}:{:02}:{:02}", rest / 3600, rest % 3600 / 60, rest % 60);
    if d > 0 {
        format!("{d}.{s}")
    } else {
        s
    }
}

/// ShareX's ImageFont sizes are points: Arial 12 pt and 10 pt bold at 96 dpi.
const INFO_PX: i32 = 16;
const STAMP_PX: i32 = 13;

/// CombineScreenshots (VTH:200-340): the contact sheet.
pub fn contact_sheet(o: &Options, info: Option<&VideoInfo>, images: &[(Bitmap, i64)]) -> Option<Bitmap> {
    let first = images.first()?;
    let pad = o.padding as i64;
    let spacing = o.spacing as i64;
    let cols = (o.columns as i64).max(1);
    let fit = |b: &Bitmap| {
        let mw = o.max_width as u32;
        if mw > 0 && b.width() > mw {
            let h = (mw as f32 / b.width() as f32 * b.height() as f32) as u32;
            b.resized(mw, h.max(1))
        } else {
            b.clone()
        }
    };
    let images: Vec<(Bitmap, i64)> = images.iter().map(|(b, t)| (fit(b), *t)).collect();
    let _ = first;
    let (tw, th) = (images[0].0.width() as i64, images[0].0.height() as i64);
    let info_text = if o.add_info { info.map(VideoInfo::summary).unwrap_or_default() } else { String::new() };
    let info_h = if o.add_info { crate::gditext::measure(&info_text, "Arial", INFO_PX, false).1 as i64 } else { 0 };
    let rows = (images.len() as i64 + cols - 1) / cols;
    let w = pad * 2 + tw * cols + (cols - 1) * spacing;
    let h = pad * 3 + info_h + th * rows + (rows - 1) * spacing;
    if w <= 0 || h <= 0 || w > 65535 || h > 65535 {
        return None;
    }
    let mut sheet = Bitmap::filled(w as u32, h as u32, [0xF5, 0xF5, 0xF5, 0xFF]);
    if !info_text.is_empty() {
        crate::gditext::draw(&mut sheet, pad as i32, pad as i32, &info_text, "Arial", INFO_PX, false, [0, 0, 0]);
    }
    let mut y = pad * 2 + info_h;
    let mut i = 0;
    'rows: for _ in 0..rows {
        let mut x = pad;
        for _ in 0..cols {
            if o.shadow {
                blend_rect(&mut sheet, x + 3, y + 3, tw, th, 75);
            }
            draw_scaled(&mut sheet, &images[i].0, x, y, tw, th);
            if o.border {
                frame(&mut sheet, x, y, tw, th);
            }
            if o.timestamp {
                let t = timespan(images[i].1);
                crate::gditext::draw(&mut sheet, (x + 11) as i32, (y + 11) as i32, &t, "Arial", STAMP_PX, true, [0, 0, 0]);
                crate::gditext::draw(&mut sheet, (x + 10) as i32, (y + 10) as i32, &t, "Arial", STAMP_PX, true, [255, 255, 255]);
            }
            i += 1;
            if i >= images.len() {
                break 'rows;
            }
            x += tw + spacing;
        }
        y += th + spacing;
    }
    Some(sheet)
}

fn blend_rect(b: &mut Bitmap, x: i64, y: i64, w: i64, h: i64, alpha: u32) {
    for yy in y.max(0)..(y + h).min(b.height() as i64) {
        for xx in x.max(0)..(x + w).min(b.width() as i64) {
            let mut p = b.pixel(xx as u32, yy as u32);
            for c in p.iter_mut().take(3) {
                *c = (*c as u32 * (255 - alpha) / 255) as u8;
            }
            b.set_pixel(xx as u32, yy as u32, p);
        }
    }
}

/// Draws `src` into the w x h box (the first thumbnail's size), scaled when it differs.
fn draw_scaled(dst: &mut Bitmap, src: &Bitmap, x: i64, y: i64, w: i64, h: i64) {
    let scaled;
    let s = if src.width() as i64 == w && src.height() as i64 == h {
        src
    } else {
        scaled = src.resized(w as u32, h as u32);
        &scaled
    };
    let mut opaque = s.clone();
    opaque.make_opaque();
    dst.blit(&opaque, x as i32, y as i32);
}

/// A 1 px black rectangle on the edge of the w x h box (DrawRectangleProper).
fn frame(b: &mut Bitmap, x: i64, y: i64, w: i64, h: i64) {
    let mut put = |px: i64, py: i64| {
        if px >= 0 && py >= 0 && px < b.width() as i64 && py < b.height() as i64 {
            b.set_pixel(px as u32, py as u32, [0, 0, 0, 255]);
        }
    };
    for xx in x..x + w {
        put(xx, y);
        put(xx, y + h - 1);
    }
    for yy in y..y + h {
        put(x, yy);
        put(x + w - 1, yy);
    }
}

/// Saves an image in the thumbnail format; WebP and GIF are encoded by ffmpeg from a PNG.
fn save(b: &Bitmap, path: &Path, ext: &str, exe: &Path) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let bytes = match ext {
        "jpg" => lx_core::encode::jpeg_bytes(b, 90).map_err(|e| e.to_string())?,
        "bmp" => lx_core::encode::bmp_bytes(b),
        "png" => lx_core::encode::png_bytes(b, lx_core::encode::PngEffort::Fast).map_err(|e| e.to_string())?,
        _ => {
            let tmp = path.with_extension("lawyerx-tmp.png");
            std::fs::write(&tmp, lx_core::encode::png_bytes(b, lx_core::encode::PngEffort::Fast).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
            let (ok, out) = ffmpeg::run_to_end(exe, &format!("-hide_banner -i \"{}\" -y \"{}\"", tmp.display(), path.display()), Duration::from_secs(60));
            let _ = std::fs::remove_file(&tmp);
            return if ok { Ok(()) } else { Err(ffmpeg::last_line(&out).unwrap_or_default()) };
        }
    };
    std::fs::write(path, bytes).map_err(|e| e.to_string())
}

enum Msg {
    Progress(usize, usize),
    Done(Result<Vec<PathBuf>, String>),
}

/// TakeThumbnails + Finish (VTH:59-153), off the UI thread.
fn take(exe: PathBuf, video: PathBuf, o: Options, tx: std::sync::mpsc::Sender<Msg>, ctx: egui::Context, stop: std::sync::Arc<std::sync::atomic::AtomicBool>) {
    let send = |m: Msg| {
        let _ = tx.send(m);
        ctx.request_repaint();
    };
    let (_, out) = ffmpeg::run_to_end(&exe, &format!("-i \"{}\"", video.display()), Duration::from_secs(60));
    let Some(info) = ffmpeg::video_info(&video, &out).filter(|i| i.duration > 0.0) else {
        return send(Msg::Done(Ok(Vec::new())));
    };
    let count = o.count as usize;
    let mut seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(7) | 1;
    let rnd = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 11) as f64 / (1u64 << 53) as f64
    };
    let ext = FORMATS[o.format].2;
    let dir = o.output_dir(&video);
    if let Err(e) = std::fs::create_dir_all(&dir) {
        return send(Msg::Done(Err(e.to_string())));
    }
    let name = video.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut taken: Vec<(PathBuf, i64)> = Vec::new();
    for (i, t) in times(info.duration, count, o.random, rnd).into_iter().enumerate() {
        if stop.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        let path = dir.join(format!("{name}-{t}.{ext}"));
        let args = format!("-ss {t} -i \"{}\" -f image2 -vframes 1 -y \"{}\"", video.display(), path.display());
        if let Ok(mut run) = ffmpeg::Run::start(&exe, &args, None, None) {
            run.wait_for(Duration::from_secs(30));
        }
        if path.is_file() {
            taken.push((path, t));
        }
        send(Msg::Progress(i + 1, count));
    }
    if taken.is_empty() {
        return send(Msg::Done(Ok(Vec::new())));
    }
    let mut result: Vec<PathBuf> = Vec::new();
    if o.combine {
        let images: Vec<(Bitmap, i64)> = taken.iter().filter_map(|(p, t)| lx_platform::os::image::load(p).ok().map(|b| (b, *t))).collect();
        if images.is_empty() {
            return send(Msg::Done(Err("The thumbnails could not be read.".into())));
        }
        let Some(sheet) = contact_sheet(&o, Some(&info), &images) else {
            return send(Msg::Done(Err("The contact sheet is too large.".into())));
        };
        let path = dir.join(format!("{name}{}.{ext}", o.suffix));
        if let Err(e) = save(&sheet, &path, ext, &exe) {
            return send(Msg::Done(Err(e)));
        }
        result.push(path);
        if !o.keep {
            for (p, _) in &taken {
                let _ = std::fs::remove_file(p);
            }
        }
    } else {
        result.extend(taken.into_iter().map(|(p, _)| p));
    }
    send(Msg::Done(Ok(result)));
}

struct Job {
    rx: Receiver<Msg>,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

#[derive(Default)]
pub struct VideoThumbnailerWin {
    pub requests: Vec<VtRequest>,
    o: Option<Options>,
    job: Option<Job>,
    progress: (usize, usize),
    error: String,
    dd: Dropdowns,
    missing: Option<String>,
    ffmpeg: Option<PathBuf>,
    saved: Option<Options>,
    gate: k::SaveGate,
    video_ok: Option<(String, bool)>,
}

impl VideoThumbnailerWin {
    /// An edit is in the settings but not yet saved to disk.
    pub fn save_pending(&self) -> bool {
        self.gate.pending()
    }

    pub fn picked(&mut self, slot: &str, paths: Vec<PathBuf>) {
        let (Some(o), Some(p)) = (self.o.as_mut(), paths.into_iter().next()) else { return };
        if self.job.is_some() {
            return;
        }
        match slot {
            "video" => {
                o.video = p.to_string_lossy().into_owned();
                self.error.clear();
            }
            "folder" => o.custom_dir = p.to_string_lossy().into_owned(),
            _ => {}
        }
    }

    fn start(&mut self, ctx: &egui::Context) {
        let (Some(o), Some(exe)) = (self.o.clone(), self.ffmpeg.clone()) else { return };
        let (tx, rx) = channel();
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (ctx2, stop2) = (ctx.clone(), stop.clone());
        let video = PathBuf::from(&o.video);
        std::thread::spawn(move || take(exe, video, o, tx, ctx2, stop2));
        self.error.clear();
        self.progress = (0, self.o.as_ref().map(|o| o.count as usize).unwrap_or(1).max(1));
        self.job = Some(Job { rx, stop });
    }

    fn poll(&mut self) {
        let Some(job) = &self.job else { return };
        let mut done = None;
        loop {
            match job.rx.try_recv() {
                Ok(Msg::Progress(i, n)) => self.progress = (i, n.max(1)),
                Ok(Msg::Done(r)) => done = Some(r),
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                // The worker ended without an answer.
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    done = done.or_else(|| Some(Err("The thumbnails could not be made.".into())));
                    break;
                }
            }
        }
        let Some(r) = done else { return };
        self.job = None;
        match r {
            Ok(files) if files.is_empty() => self.error = "No thumbnails were created. Check that the video is valid and FFmpeg can read it.".into(),
            Ok(files) => {
                let o = self.o.as_ref().expect("loaded");
                if o.open_dir {
                    self.requests.push(VtRequest::Reveal(files[0].clone()));
                }
                if o.upload {
                    self.requests.extend(files.into_iter().map(VtRequest::Upload));
                }
            }
            Err(e) => self.error = e,
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui, s: &mut Settings, dark: bool) {
        let sx = Sx::of(dark);
        if self.o.is_none() {
            self.o = Some(Options::read(s));
            self.ffmpeg = ffmpeg::locate(s.task_doc());
            if self.ffmpeg.is_none() {
                self.missing = Some(ffmpeg::missing_message(s.task_doc()));
            }
        }
        self.poll();
        let busy = self.job.is_some();
        if busy {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        }
        let mut o = self.o.clone().expect("loaded");
        if !busy {
            if let Some(p) = k::dropped(ui).into_iter().next() {
                o.video = p.to_string_lossy().into_owned();
                self.error.clear();
            }
        }
        let full = ui.max_rect();
        ui.painter().rect_filled(full, 0.0, sx.bg_main);
        let inner = full.shrink(16.0);
        let modal = self.missing.is_some();
        let idle = !busy && !modal;

        // Video row.
        let top = ERect::from_min_size(inner.min, vec2(inner.width(), 64.0));
        k::panel(ui, &sx, top);
        let row = top.shrink(12.0);
        let hw = k::text_w(ui, "Video", &k::semi(15.0));
        k::label(ui, ERect::from_min_size(row.min, vec2(hw, row.height())), "Video", k::semi(15.0), sx.text);
        let bw = k::button_w(ui, None, "Browse...");
        let browse = ERect::from_min_max(pos2(row.max.x - bw, row.min.y), row.max);
        let shown = if o.video.trim().is_empty() { "No video selected" } else { o.video.as_str() };
        k::label(ui, ERect::from_min_max(pos2(row.min.x + hw + 12.0, row.min.y), pos2(browse.min.x - 12.0, row.max.y)), shown, k::normal(13.0), sx.text_secondary);
        if k::button(ui, &sx, browse, "browse", None, "Browse...", idle, None).clicked() {
            self.requests.push(VtRequest::Pick(Pick::new(Dialog::VideoThumbnailer, "video", PickKind::File, "Select video").filter("Video files", "*.mp4;*.mkv;*.webm;*.avi;*.mov;*.wmv;*.m4v;*.mpg;*.mpeg;*.flv")));
        }

        // Footer.
        let foot = ERect::from_min_max(pos2(inner.min.x, inner.max.y - 40.0), inner.max);
        let bottom = if busy { foot.min.y - 8.0 - 5.0 } else { foot.min.y };
        let mid = ERect::from_min_max(pos2(inner.min.x, top.max.y + 12.0), pos2(inner.max.x, bottom - 12.0));
        let cw = (mid.width() - 12.0) / 2.0;
        let left = ERect::from_min_size(mid.min, vec2(cw, mid.height()));
        let right = ERect::from_min_max(pos2(left.max.x + 12.0, mid.min.y), mid.max);
        let ctx = ui.ctx().clone();

        // Thumbnails panel.
        let thumbs = ERect::from_min_size(left.min, vec2(cw, 12.0 + 20.0 + 10.0 + 4.0 * 50.0 + 30.0 + 12.0));
        k::panel(ui, &sx, thumbs);
        let t = thumbs.shrink(12.0);
        let mut y = t.min.y;
        k::label(ui, ERect::from_min_size(pos2(t.min.x, y), vec2(t.width(), 20.0)), "Thumbnails", k::semi(15.0), sx.text);
        y += 30.0;
        let lab = |ui: &mut egui::Ui, y: f32, x: f32, w: f32, text: &str| k::label(ui, ERect::from_min_size(pos2(x, y), vec2(w, k::H)), text, k::normal(13.0), sx.text_secondary);
        let ex = t.min.x + 125.0 + 10.0;
        let ew = t.max.x - ex;
        lab(ui, y, t.min.x, 125.0, "Count");
        k::number(ui, &sx, ERect::from_min_size(pos2(ex, y), vec2(ew, k::H)), "count", &mut o.count, 1.0, 100.0, 1.0, !modal);
        y += 50.0;
        lab(ui, y, t.min.x, 125.0, "Image format");
        let fr = ERect::from_min_size(pos2(ex, y), vec2(ew, k::H));
        if k::combo_box(ui, &sx, fr, "format", FORMATS[o.format].1, !modal).clicked() {
            let names: Vec<String> = FORMATS.iter().map(|f| f.1.to_string()).collect();
            self.dd.open("format", fr, &names, o.format, &[]);
        }
        y += 50.0;
        lab(ui, y, t.min.x, 125.0, "Maximum width");
        k::number(ui, &sx, ERect::from_min_size(pos2(ex, y), vec2(ew, k::H)), "maxw", &mut o.max_width, 0.0, 10000.0, 1.0, !modal);
        y += 50.0;
        lab(ui, y, t.min.x, 125.0, "Filename suffix");
        k::text_box(ui, &sx, ERect::from_min_size(pos2(ex, y), vec2(ew, k::H)), "suffix", &mut o.suffix, "", !modal, false);
        y += 50.0;
        k::switch_row(ui, &sx, ERect::from_min_size(pos2(t.min.x, y), vec2(t.width(), 30.0)), "random", "Choose a random frame for each thumbnail", &mut o.random, !modal);

        // Output panel. In a small window its rows scroll inside it rather than run over the footer.
        let out = ERect::from_min_max(pos2(left.min.x, thumbs.max.y + 12.0), left.max);
        k::panel(ui, &sx, out);
        let outer_clip = ui.clip_rect();
        let custom = o.location == 2;
        let content_h = 12.0 + 30.0 + k::H + if custom { 10.0 + k::H } else { 0.0 } + 10.0 + 38.0 + 30.0 + 12.0;
        let view = out.shrink(1.0);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(view).id_salt("thumb-output"));
        child.set_clip_rect(view.intersect(outer_clip));
        egui::ScrollArea::vertical().id_salt("thumb-output-scroll").auto_shrink([false, false]).show(&mut child, |ui| {
            let (all, _) = ui.allocate_exact_size(vec2(view.width(), content_h.max(view.height())), egui::Sense::hover());
            let t = ERect::from_min_max(all.min + vec2(11.0, 11.0), pos2(all.max.x - 11.0, all.max.y - 11.0));
            let ex = t.min.x + 125.0 + 10.0;
            let ew = t.max.x - ex;
            let mut y = t.min.y;
            k::label(ui, ERect::from_min_size(pos2(t.min.x, y), vec2(t.width(), 20.0)), "Output", k::semi(15.0), sx.text);
            y += 30.0;
            k::label(ui, ERect::from_min_size(pos2(t.min.x, y), vec2(125.0, k::H)), "Save to", k::normal(13.0), sx.text_secondary);
            let lr = ERect::from_min_size(pos2(ex, y), vec2(ew, k::H));
            if k::combo_box(ui, &sx, lr, "location", LOCATIONS[o.location].1, !modal).clicked() {
                let names: Vec<String> = LOCATIONS.iter().map(|f| f.1.to_string()).collect();
                self.dd.open("location", lr, &names, o.location, &[]);
            }
            y += k::H;
            if custom {
                y += 10.0;
                let bw = k::button_w(ui, None, "Browse...");
                let br = ERect::from_min_size(pos2(t.max.x - bw, y), vec2(bw, k::H));
                k::text_box(ui, &sx, ERect::from_min_max(pos2(t.min.x, y), pos2(br.min.x - 8.0, y + k::H)), "custom", &mut o.custom_dir, "Choose an output folder", !modal, false);
                if k::button(ui, &sx, br, "custom-browse", None, "Browse...", idle, None).clicked() {
                    self.requests.push(VtRequest::Pick(Pick::new(Dialog::VideoThumbnailer, "folder", PickKind::Folder, "Select output folder").start(Some(PathBuf::from(&o.custom_dir)))));
                }
                y += k::H;
            }
            y += 10.0;
            k::switch_row(ui, &sx, ERect::from_min_size(pos2(t.min.x, y), vec2(t.width(), 30.0)), "upload", "Upload created thumbnails", &mut o.upload, !modal);
            y += 38.0;
            k::switch_row(ui, &sx, ERect::from_min_size(pos2(t.min.x, y), vec2(t.width(), 30.0)), "open", "Open output folder when finished", &mut o.open_dir, !modal);
        });

        // Contact sheet panel.
        k::panel(ui, &sx, right);
        ui.set_clip_rect(right.shrink(1.0).intersect(outer_clip));
        let t = right.shrink(12.0);
        let mut y = t.min.y;
        k::label(ui, ERect::from_min_size(pos2(t.min.x, y), vec2(t.width() - 48.0, 30.0)), "Combined contact sheet", k::semi(15.0), sx.text);
        k::switch(ui, &sx, ERect::from_min_size(pos2(t.min.x, y), vec2(t.width(), 30.0)), "combine", &mut o.combine, idle);
        y += 30.0 + 12.0;
        let en = o.combine && idle;
        let ex2 = t.min.x + 150.0 + 10.0;
        let ew2 = t.max.x - ex2;
        let lab2 = |ui: &mut egui::Ui, y: f32, text: &str| k::label(ui, ERect::from_min_size(pos2(t.min.x, y), vec2(150.0, k::H)), text, k::normal(13.0), if en { sx.text_secondary } else { k::dim(sx.text_secondary) });
        lab2(ui, y, "Columns");
        k::number(ui, &sx, ERect::from_min_size(pos2(ex2, y), vec2(ew2, k::H)), "cols", &mut o.columns, 1.0, 20.0, 1.0, en);
        y += 50.0;
        lab2(ui, y, "Outer padding");
        k::number(ui, &sx, ERect::from_min_size(pos2(ex2, y), vec2(ew2, k::H)), "pad", &mut o.padding, 0.0, 500.0, 1.0, en);
        y += 50.0;
        lab2(ui, y, "Thumbnail spacing");
        k::number(ui, &sx, ERect::from_min_size(pos2(ex2, y), vec2(ew2, k::H)), "spacing", &mut o.spacing, 0.0, 500.0, 1.0, en);
        y += 50.0;
        for (id, text, v) in [("info", "Add video information", &mut o.add_info), ("stamp", "Show timestamps", &mut o.timestamp), ("shadow", "Draw thumbnail shadows", &mut o.shadow), ("border", "Draw thumbnail borders", &mut o.border), ("keep", "Keep individual screenshots", &mut o.keep)] {
            k::switch_row(ui, &sx, ERect::from_min_size(pos2(t.min.x, y), vec2(t.width(), 30.0)), id, text, v, en);
            y += 40.0;
        }
        ui.set_clip_rect(outer_clip);

        // Footer.
        if busy {
            let (i, n) = self.progress;
            k::progress(ui, &sx, ERect::from_min_size(pos2(inner.min.x, foot.min.y - 13.0), vec2(inner.width(), 5.0)), Some(i as f32 / n.max(1) as f32));
        }
        let bw = k::button_w(ui, Some("images"), "Create thumbnails");
        let br = ERect::from_min_max(pos2(foot.max.x - bw, foot.min.y), foot.max);
        if !self.error.is_empty() {
            let h = k::wrapped_height(ui, &self.error, k::normal(13.0), br.min.x - 12.0 - foot.min.x);
            k::wrapped(ui, ERect::from_min_max(pos2(foot.min.x, foot.center().y - h / 2.0), pos2(br.min.x - 12.0, foot.max.y)), &self.error, k::normal(13.0), k::ERROR_RED);
        }
        // Checked when the path changes, not every frame (a share can be slow to answer).
        if self.video_ok.as_ref().is_none_or(|(p, _)| *p != o.video) {
            self.video_ok = Some((o.video.clone(), Path::new(&o.video).is_file()));
        }
        let can_start = self.video_ok.as_ref().is_some_and(|v| v.1) && self.ffmpeg.is_some() && !busy && !modal;
        let video_changed = self.o.as_ref().is_some_and(|old| old.video != o.video);
        if video_changed {
            self.error.clear();
        }
        self.o = Some(o);
        if k::button(ui, &sx, br, "create", Some("images"), "Create thumbnails", can_start, None).clicked() {
            self.start(&ctx);
        }

        if let Some((tag, i)) = self.dd.show(ui.ctx(), dark) {
            let o = self.o.as_mut().expect("loaded");
            match tag {
                "format" => o.format = i.min(FORMATS.len() - 1),
                "location" => o.location = i.min(LOCATIONS.len() - 1),
                _ => {}
            }
        }
        if let Some(msg) = self.missing.clone() {
            if k::message_card(ui, &sx, full, "missing", "FFmpeg is missing", &msg, false) {
                self.missing = None;
                self.requests.push(VtRequest::Close);
            }
        }
        // Only this window's own edits are written (the folder it was given is not one).
        let mut now = self.o.clone().expect("loaded");
        now.default_dir = PathBuf::new();
        if self.saved.as_ref() != Some(&now) {
            if self.saved.is_some() {
                now.write(s);
                self.gate.changed();
            }
            self.saved = Some(now);
        }
        if self.gate.due(ui.ctx()) {
            self.requests.push(VtRequest::Save);
        }
    }

    #[cfg(test)]
    pub fn set_for_test(&mut self, s: &Settings, video: &str, error: &str) {
        let mut o = Options::read(s);
        o.video = video.into();
        if error.is_empty() {
            // The custom folder row shows too.
            o.location = 2;
            o.custom_dir = r"D:\Thumbnails".into();
        }
        self.o = Some(o);
        self.ffmpeg = Some(PathBuf::from("ffmpeg.exe"));
        self.error = error.into();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_even_slices() {
        assert_eq!(times(100.0, 9, false, || 0.0), vec![11, 22, 33, 44, 55, 66, 77, 88, 99]);
        // Random: inside slice i of count + 2 slices.
        let t = times(110.0, 9, true, || 0.5);
        assert_eq!(t[0], 15);
        assert!(t.windows(2).all(|w| w[0] < w[1]));
        assert_eq!(timespan(3725), "01:02:05");
    }

    #[test]
    fn sheet_is_laid_out_as_sharex() {
        let s = Settings::default();
        let mut o = Options::read(&s);
        o.add_info = false;
        o.max_width = 100.0;
        let img = Bitmap::filled(200, 100, [0, 0, 255, 255]);
        let images: Vec<(Bitmap, i64)> = (0..4).map(|i| (img.clone(), i * 10)).collect();
        let sheet = contact_sheet(&o, None, &images).unwrap();
        // 2*10 + 3*100 + 2*10 wide; 3*10 + 2*50 + 10 high.
        assert_eq!((sheet.width(), sheet.height()), (340, 140));
        assert_eq!(sheet.pixel(0, 0), [0xF5, 0xF5, 0xF5, 0xFF]);
        assert_eq!(sheet.pixel(10, 20), [0, 0, 0, 255], "border at the cell's corner");
        assert_eq!(sheet.pixel(60, 60)[2], 255, "the image inside");
    }

    #[test]
    fn output_folders() {
        let s = Settings::default();
        let mut o = Options::read(&s);
        // The screenshots folder with its sub folder pattern ("%y-%mo" by default).
        let default = o.output_dir(Path::new(r"C:\v\a.mp4"));
        assert!(default.starts_with(s.save_dir()) && default != s.save_dir(), "{}", default.display());
        o.location = 1;
        assert_eq!(o.output_dir(Path::new(r"C:\v\a.mp4")), PathBuf::from(r"C:\v"));
        assert_eq!((o.count, o.columns, FORMATS[o.format].2), (9.0, 3.0, "png"));
    }
}

#[cfg(test)]
mod run_tests {
    use super::*;

    /// The whole thumbnailer with the ffmpeg on this PC, if any: a 4 s test clip, 4 frames, a sheet.
    #[test]
    fn makes_a_contact_sheet_with_ffmpeg() {
        let s = Settings::default();
        let Some(exe) = ffmpeg::locate(s.task_doc()) else {
            eprintln!("skipped: no ffmpeg on this PC");
            return;
        };
        let dir = std::env::temp_dir().join(format!("lx-thumb-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let clip = dir.join("clip.mp4");
        let (ok, out) = ffmpeg::run_to_end(&exe, &format!("-hide_banner -f lavfi -i testsrc=size=320x180:rate=10 -t 4 -pix_fmt yuv420p -y \"{}\"", clip.display()), Duration::from_secs(60));
        assert!(ok, "{out}");
        let mut o = Options::read(&s);
        o.location = 1;
        o.count = 4.0;
        o.columns = 2.0;
        let (tx, rx) = channel();
        take(exe, clip.clone(), o, tx, egui::Context::default(), std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)));
        let files = rx.try_iter().find_map(|m| if let Msg::Done(r) = m { Some(r) } else { None }).unwrap().unwrap();
        assert_eq!(files, vec![dir.join("clip_Thumbnail.png")]);
        let sheet = lx_platform::os::image::load(&files[0]).unwrap();
        if let Some(out) = std::env::var_os("LAWYERX_TEST_OUT") {
            let _ = std::fs::copy(&files[0], std::path::Path::new(&out).join("video-thumbnailer-sheet.png"));
        }
        // 2 columns of 320 with padding 10 and spacing 10; 2 rows of 180 plus the info line.
        assert_eq!(sheet.width(), 10 * 2 + 320 * 2 + 10);
        assert!(sheet.height() > 10 * 3 + 180 * 2 + 10);
        // The single frames were removed (Keep individual screenshots is off).
        assert!(!dir.join("clip-1.png").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
