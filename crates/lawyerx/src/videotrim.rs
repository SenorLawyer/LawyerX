//! ShareX's Video trimmer (ShareX.Tools/Tools/VideoTrimmer): Media Foundation preview and
//! filmstrip, a start and end on ShareX's timeline, and ffmpeg's lossless stream copy or an
//! H.264/AAC re-encode for exact cuts. Spec: docs/port/video-tools-spec.md section 7.

use crate::commands::Dialog;
use crate::ffmpeg;
use crate::settings::Settings;
use crate::sx::Sx;
use crate::trimkit::{self as tk, Drag, Thumb, ThumbAt, TimelineAct};
use crate::vtkit::{self as k, Pick, PickKind, VtRequest};
use egui::{pos2, vec2, Align2, Color32, CornerRadius, Key, Rect as ERect, Sense};
use lx_platform::os::player::Player;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;

/// `0.######` (VTS:37).
pub fn timestamp(seconds: f64) -> String {
    let s = format!("{seconds:.6}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-0" {
        "0".into()
    } else {
        s.into()
    }
}

/// BuildTrimArguments (VTS:39-55), with RunAsync's leading `-hide_banner -nostdin`.
pub fn trim_args(input: &str, output: &str, start: f64, end: f64, precise: bool) -> Vec<String> {
    let mut a: Vec<String> = ["-hide_banner", "-nostdin", "-v", "error", "-ss"].iter().map(|s| s.to_string()).collect();
    a.push(timestamp(start));
    a.push("-i".into());
    a.push(input.into());
    a.push("-t".into());
    a.push(timestamp(end - start));
    a.extend(["-map", "0:V:0", "-map", "0:a?", "-map_chapters", "-1"].iter().map(|s| s.to_string()));
    if precise {
        a.extend(["-c:v", "libx264", "-preset", "fast", "-crf", "18", "-vf", "pad=ceil(iw/2)*2:ceil(ih/2)*2", "-pix_fmt", "yuv420p", "-c:a", "aac", "-b:a", "192k", "-movflags", "+faststart"].iter().map(|s| s.to_string()));
    } else {
        a.extend(["-map", "0:s?", "-c", "copy", "-avoid_negative_ts", "make_zero"].iter().map(|s| s.to_string()));
    }
    a.extend(["-progress", "pipe:1", "-nostats", "-n"].iter().map(|s| s.to_string()));
    a.push(output.into());
    a
}

fn same_file(a: &Path, b: &Path) -> bool {
    let full = |p: &Path| std::path::absolute(p).ok().map(|p| p.to_string_lossy().to_lowercase());
    full(a).is_some() && full(a) == full(b)
}

/// TrimAsync (VTS:57-93): checks, then ffmpeg into a temporary file that replaces the output.
#[allow(clippy::too_many_arguments)]
pub fn trim(exe: &Path, input: &Path, output: &Path, start: f64, end: f64, duration: f64, precise: bool, progress: &dyn Fn(f64), cancel: &AtomicBool) -> Result<(), String> {
    if !start.is_finite() || !end.is_finite() || start < 0.0 || end <= start || end > duration + 1e-9 {
        return Err("The selection is not inside the video.".into());
    }
    if same_file(input, output) {
        return Err("The trimmed video cannot replace the original video. Save it with a different file name or in another folder.".into());
    }
    let ext = if precise { ".mp4".to_string() } else { input.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default() };
    let out_ext = output.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    if !out_ext.eq_ignore_ascii_case(&ext) {
        return Err(format!("Use the {ext} extension for this export mode."));
    }
    let dir = output.parent().ok_or("no folder")?;
    let tmp = dir.join(format!(".sharex-trim-{}-{}{ext}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)));
    let r = (|| {
        let args = trim_args(&input.to_string_lossy(), &tmp.to_string_lossy(), start, end, precise);
        let mut run = ffmpeg::Run::start_args(exe, &args, Some(end - start), None).map_err(|e| e.to_string())?;
        let ok = loop {
            if let Some(ok) = run.finished() {
                break ok;
            }
            if cancel.load(Ordering::SeqCst) {
                // ShareX kills the process tree on cancel.
                run.kill();
                run.wait();
                return Err("cancelled".to_string());
            }
            if let Some(p) = run.percent() {
                progress(p as f64);
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        };
        if !ok {
            let log = run.output().lines().filter(|l| !l.starts_with("out_time") && !l.contains('=')).collect::<Vec<_>>().join("\n");
            return Err(log.trim().to_string());
        }
        if !tmp.is_file() || std::fs::metadata(&tmp).map(|m| m.len() == 0).unwrap_or(true) {
            return Err("FFmpeg did not produce an output video.".into());
        }
        std::fs::rename(&tmp, output).or_else(|_| std::fs::copy(&tmp, output).map(|_| ())).map_err(|e| e.to_string())
    })();
    let _ = std::fs::remove_file(&tmp);
    r
}

/// The filmstrip: each thumbnail's time and picture.
type ThumbsResult = Result<Vec<(f64, lx_core::Bitmap)>, String>;

struct Export {
    rx: Receiver<Result<(), String>>,
    progress: Arc<std::sync::Mutex<f64>>,
    cancel: Arc<AtomicBool>,
    output: PathBuf,
}

pub struct VideoTrimmerWin {
    pub requests: Vec<VtRequest>,
    player: Option<Player>,
    input: String,
    output: String,
    duration: f64,
    position: f64,
    start: f64,
    end: f64,
    playing: bool,
    precise: bool,
    loading: bool,
    thumbs_rx: Option<(Receiver<ThumbsResult>, Arc<AtomicBool>)>,
    thumbs: Vec<(f64, egui::TextureHandle)>,
    texture: Option<egui::TextureHandle>,
    serial: u64,
    export: Option<Export>,
    progress: f64,
    status: String,
    error: Option<String>,
    drag: Drag,
    start_text: Option<String>,
    end_text: Option<String>,
    pending_open: Option<PathBuf>,
    pending_save: Option<PathBuf>,
    missing: Option<String>,
    /// Tests: no sound.
    pub test_muted: bool,
    /// The last time a seek was asked for, so holding still on the timeline does not seek again.
    last_seek: Option<f64>,
}

impl Default for VideoTrimmerWin {
    fn default() -> Self {
        Self { requests: Vec::new(), player: None, input: String::new(), output: String::new(), duration: 0.0, position: 0.0, start: 0.0, end: 0.0, playing: false, precise: false, loading: false, thumbs_rx: None, thumbs: Vec::new(), texture: None, serial: 0, export: None, progress: 0.0, status: "Open or drop a video to begin".into(), error: None, drag: Drag::default(), start_text: None, end_text: None, pending_open: None, pending_save: None, missing: None, test_muted: false, last_seek: None }
    }
}

impl Drop for VideoTrimmerWin {
    fn drop(&mut self) {
        if let Some((_, c)) = &self.thumbs_rx {
            c.store(true, Ordering::SeqCst);
        }
        if let Some(e) = &self.export {
            e.cancel.store(true, Ordering::SeqCst);
        }
    }
}

impl VideoTrimmerWin {
    fn has_video(&self) -> bool {
        self.duration > 0.0
    }
    fn exporting(&self) -> bool {
        self.export.is_some()
    }
    fn can_edit(&self) -> bool {
        self.has_video() && !self.exporting()
    }
    fn can_trim(&self) -> bool {
        self.can_edit() && (self.start >= 0.001 || self.end <= self.duration - 0.001)
    }
    fn min_sel(&self) -> f64 {
        0.001f64.min(self.duration)
    }

    pub fn picked(&mut self, slot: &str, paths: Vec<PathBuf>) {
        let Some(p) = paths.into_iter().next() else { return };
        match slot {
            "open" => self.pending_open = Some(p),
            "save" => self.pending_save = Some(p),
            _ => {}
        }
    }

    /// LoadInputAsync (VTVM:148-216).
    pub fn load(&mut self, path: PathBuf, ctx: &egui::Context) {
        if self.exporting() {
            return;
        }
        if let Some((_, c)) = self.thumbs_rx.take() {
            c.store(true, Ordering::SeqCst);
        }
        self.player = None;
        self.duration = 0.0;
        self.position = 0.0;
        self.start = 0.0;
        self.end = 0.0;
        self.playing = false;
        self.thumbs.clear();
        self.texture = None;
        self.input = path.to_string_lossy().into_owned();
        self.output.clear();
        self.last_seek = None;
        self.loading = true;
        self.status = "Preparing timeline previews\u{2026}".into();
        if !path.is_file() {
            return self.failed("Select a video with a known, finite duration.");
        }
        let ctx = ctx.clone();
        self.player = Some(Player::open(&path, 1.0, self.test_muted, move || ctx.request_repaint()));
    }

    fn failed(&mut self, e: &str) {
        if let Some((_, c)) = self.thumbs_rx.take() {
            c.store(true, Ordering::SeqCst);
        }
        self.player = None;
        self.loading = false;
        self.duration = 0.0;
        self.thumbs.clear();
        self.texture = None;
        let m = format!("Windows could not play this video. Check that Windows supports its format and that the Windows media components are installed. {e}");
        self.status = m.clone();
        self.error = Some(m);
    }

    fn set_position(&mut self, t: f64) {
        if !self.has_video() {
            return;
        }
        let t = if t.is_finite() { t.clamp(0.0, self.duration) } else { 0.0 };
        // Position only "changes" (and seeks) when the value does (ObservableProperty).
        if self.last_seek == Some(t) {
            return;
        }
        self.last_seek = Some(t);
        self.position = t;
        if let Some(p) = &self.player {
            p.seek(t);
        }
        self.playing = false;
    }

    fn set_start(&mut self, v: f64) {
        let v = if v.is_finite() { v.clamp(0.0, (self.end - self.min_sel()).max(0.0)) } else { 0.0 };
        self.start = v;
        self.set_position(v);
    }

    fn set_end(&mut self, v: f64) {
        let v = if v.is_finite() { v.clamp(self.duration.min(self.start + self.min_sel()), self.duration) } else { self.duration };
        self.end = v;
        self.set_position(v);
    }

    fn toggle_play(&mut self) {
        if !self.can_edit() {
            return;
        }
        let Some(p) = &self.player else { return };
        if self.playing {
            p.pause();
            self.playing = false;
        } else {
            if self.position < self.start || self.position >= self.end - 0.001 {
                let s = self.start;
                self.position = s;
                p.seek(s);
            }
            p.play();
            self.playing = true;
            self.last_seek = None;
        }
    }

    fn step(&mut self, fwd: bool) {
        if !self.can_edit() {
            return;
        }
        self.last_seek = None;
        if let Some(p) = &self.player {
            p.step(fwd);
        }
        self.playing = false;
    }

    fn sync(&mut self, ctx: &egui::Context) {
        let Some(p) = &self.player else { return };
        let (loaded, duration, position, playing, error, serial, busy) = p.peek(|s| (s.loaded, s.duration, s.position, s.playing, s.error.clone(), s.frame_serial, s.seeking()));
        if let Some(e) = error {
            return self.failed(&e);
        }
        if loaded && self.loading && !self.has_video() {
            self.duration = duration;
            self.end = duration;
            self.position = 0.0;
            // The filmstrip has its own reader (NativeVideoThumbnails).
            let (tx, rx) = channel();
            let cancel = Arc::new(AtomicBool::new(false));
            let (c2, ctx2, path) = (cancel.clone(), ctx.clone(), PathBuf::from(&self.input));
            std::thread::spawn(move || {
                let r = lx_platform::os::player::thumbnails(&path, duration, 12, &|| c2.load(Ordering::SeqCst));
                let _ = tx.send(r);
                ctx2.request_repaint();
            });
            self.thumbs_rx = Some((rx, cancel));
        }
        if loaded && !busy {
            self.position = position.clamp(0.0, self.duration.max(0.0));
            self.playing = playing || (self.playing && !loaded);
        }
        // Playback stops at the selection's end (UpdatePlaybackPosition).
        if self.playing && self.position >= self.end && self.has_video() {
            p.pause();
            p.seek(self.end);
            self.position = self.end;
            self.playing = false;
        }
        if serial != self.serial {
            self.serial = serial;
            if let Some(b) = p.peek(|s| s.frame.clone()) {
                let img = egui::ColorImage::from_rgba_unmultiplied([b.width() as usize, b.height() as usize], &b.to_rgba());
                match &mut self.texture {
                    Some(t) if t.resolution() == [b.width() as usize, b.height() as usize] => t.set(img, egui::TextureOptions::LINEAR),
                    _ => self.texture = Some(crate::gfx::load_texture(ctx, "video-trimmer-frame", img, egui::TextureOptions::LINEAR)),
                }
            }
        }
        if let Some((rx, _)) = &self.thumbs_rx {
            if let Ok(r) = rx.try_recv() {
                self.thumbs_rx = None;
                self.loading = false;
                // Filmstrip failures are not fatal; playback may support more than the reader.
                if let Ok(list) = r {
                    self.thumbs = list.iter().enumerate().map(|(i, (t, b))| (*t, crate::gfx::load_texture(ctx, format!("video-trim-thumb-{i}"), egui::ColorImage::from_rgba_unmultiplied([b.width() as usize, b.height() as usize], &b.to_rgba()), egui::TextureOptions::LINEAR))).collect();
                }
                if !self.exporting() {
                    self.status.clear();
                }
            }
        }
    }

    fn start_export(&mut self, output: PathBuf, s: &Settings, ctx: &egui::Context) {
        if !self.can_trim() {
            return;
        }
        let Some(exe) = ffmpeg::locate(s.task_doc()) else {
            self.missing = Some(ffmpeg::missing_message(s.task_doc()));
            return;
        };
        if let Some((_, c)) = self.thumbs_rx.take() {
            c.store(true, Ordering::SeqCst);
            self.loading = false;
        }
        if let Some(p) = &self.player {
            p.pause();
        }
        self.playing = false;
        let (tx, rx) = channel();
        let progress = Arc::new(std::sync::Mutex::new(0.0));
        let cancel = Arc::new(AtomicBool::new(false));
        let (input, out2, start, end, duration, precise) = (PathBuf::from(&self.input), output.clone(), self.start, self.end, self.duration, self.precise);
        let (p2, c2, ctx2) = (progress.clone(), cancel.clone(), ctx.clone());
        std::thread::spawn(move || {
            let report = |v: f64| {
                *p2.lock().unwrap_or_else(|e| e.into_inner()) = v;
                ctx2.request_repaint();
            };
            let r = trim(&exe, &input, &out2, start, end, duration, precise, &report, &c2);
            let _ = tx.send(r);
            ctx2.request_repaint();
        });
        self.progress = 0.0;
        self.status = "Saving trimmed video\u{2026}".into();
        self.export = Some(Export { rx, progress, cancel, output });
    }

    fn poll_export(&mut self, ctx: &egui::Context) {
        let Some(e) = &self.export else { return };
        self.progress = *e.progress.lock().unwrap_or_else(|x| x.into_inner());
        let r = match e.rx.try_recv() {
            Ok(r) => r,
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
                return;
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Err("FFmpeg did not produce an output video.".into()),
        };
        let output = e.output.clone();
        self.export = None;
        match r {
            Ok(()) => {
                self.progress = 100.0;
                self.output = output.to_string_lossy().into_owned();
                self.status = format!("Saved: {}", output.display());
            }
            Err(e) if e == "cancelled" => {
                self.progress = 0.0;
                self.status = "Cancelled.".into();
            }
            Err(e) => {
                self.progress = 0.0;
                self.status = e.clone();
                self.error = Some(e);
            }
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui, s: &mut Settings, dark: bool) {
        let sx = Sx::of(dark);
        let ctx = ui.ctx().clone();
        if let Some(p) = self.pending_open.take() {
            self.load(p, &ctx);
        }
        if let Some(p) = self.pending_save.take() {
            self.start_export(p, s, &ctx);
        }
        if !self.exporting() {
            if let Some(p) = k::dropped(ui).into_iter().next() {
                self.load(p, &ctx);
            }
        }
        self.sync(&ctx);
        self.poll_export(&ctx);
        if self.player.is_some() && self.playing {
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
        }
        let full = ui.max_rect();
        let p = ui.painter().clone();
        p.rect_filled(full, 0.0, sx.bg_main);
        let inner = full.shrink(16.0);
        let modal = self.error.is_some() || self.missing.is_some();
        let edit = self.can_edit() && !modal;

        // Row 0.
        let top = ERect::from_min_size(inner.min, vec2(inner.width(), 64.0));
        k::panel(ui, &sx, top);
        let row = top.shrink(12.0);
        let hw = k::text_w(ui, "Video", &k::semi(15.0));
        k::label(ui, ERect::from_min_size(row.min, vec2(hw, row.height())), "Video", k::semi(15.0), sx.text);
        let ow = k::button_w(ui, Some("folder-open"), "Open video\u{2026}");
        let ob = ERect::from_min_max(pos2(row.max.x - ow, row.min.y), row.max);
        let shown = if self.input.is_empty() { "Open or drop a video to begin" } else { self.input.as_str() };
        let pr = ERect::from_min_max(pos2(row.min.x + hw + 12.0, row.min.y), pos2(ob.min.x - 12.0, row.max.y));
        k::label(ui, pr, shown, k::normal(13.0), sx.text_secondary);
        if !self.input.is_empty() {
            ui.interact(pr, ui.scope_id().with("vt-path"), Sense::hover()).on_hover_text(&self.input);
        }
        if k::button(ui, &sx, ob, "open", Some("folder-open"), "Open video\u{2026}", !self.exporting() && !modal, None).clicked() {
            self.requests.push(VtRequest::Pick(Pick::new(Dialog::VideoTrimmer, "open", PickKind::File, "Open video\u{2026}").filter("Video files", "*.mp4;*.mkv;*.webm;*.mov;*.avi;*.m4v;*.wmv;*.ts;*.mts;*.m2ts")));
        }

        // Row 2.
        let bottom = ERect::from_min_max(pos2(inner.min.x, inner.max.y - 64.0), inner.max);
        k::panel(ui, &sx, bottom);
        let b = bottom.shrink(12.0);
        let tm = k::text_w(ui, "Trim mode:", &k::normal(13.0));
        k::label(ui, ERect::from_min_size(b.min, vec2(tm, 40.0)), "Trim mode:", k::normal(13.0), sx.text_secondary);
        let mut x = b.min.x + tm + 16.0;
        let lw = k::radio_w(ui, "Lossless");
        let can_browse = !self.exporting() && !modal;
        if k::radio(ui, &sx, ERect::from_min_size(pos2(x, b.min.y), vec2(lw, 40.0)), "lossless", "Lossless", !self.precise, can_browse, Some("Copies the original streams without re-encoding. Cut points may shift to nearby keyframes.")).clicked() {
            self.precise = false;
        }
        x += lw + 16.0;
        let rw = k::radio_w(ui, "Re-encode");
        if k::radio(ui, &sx, ERect::from_min_size(pos2(x, b.min.y), vec2(rw, 40.0)), "precise", "Re-encode", self.precise, can_browse, Some("Re-encodes to H.264 / AAC MP4 for exact cut points.")).clicked() {
            self.precise = true;
        }
        let fo = ERect::from_min_size(pos2(b.max.x - 40.0, b.min.y), vec2(40.0, 40.0));
        if k::button(ui, &sx, fo, "show-output", Some("folder-open"), "", !self.output.is_empty() && !modal, Some("Show output folder...")).clicked() {
            self.requests.push(VtRequest::Reveal(PathBuf::from(&self.output)));
        }
        let (icon, text) = if self.exporting() { ("close", "Cancel") } else { ("scissors", "Save trimmed video\u{2026}") };
        let pw = k::button_w(ui, Some(icon), text);
        let pb = ERect::from_min_size(pos2(fo.min.x - 8.0 - pw, b.min.y), vec2(pw, 40.0));
        if k::button(ui, &sx, pb, "primary", Some(icon), text, (self.exporting() || self.can_trim()) && !modal, None).clicked() {
            if let Some(e) = &self.export {
                e.cancel.store(true, Ordering::SeqCst);
            } else if ffmpeg::locate(s.task_doc()).is_none() {
                // Playback works without ffmpeg; export needs it (ResolveFFmpegPath).
                self.missing = Some(ffmpeg::missing_message(s.task_doc()));
            } else {
                let inp = Path::new(&self.input);
                let ext = if self.precise { "mp4".to_string() } else { inp.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default() };
                let name = format!("{}-trimmed.{ext}", inp.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
                self.requests.push(VtRequest::Pick(Pick::new(Dialog::VideoTrimmer, "save", PickKind::Save, "Save trimmed video\u{2026}").filter("Video files", &format!("*.{ext}")).start(inp.parent().map(Path::to_path_buf)).name(&name)));
            }
        }

        // Row 1.
        let mid = ERect::from_min_max(pos2(inner.min.x, top.max.y + 12.0), pos2(inner.max.x, bottom.min.y - 12.0));
        k::panel(ui, &sx, mid);
        let m = mid.shrink(12.0);
        let status_h = if self.status.is_empty() { 0.0 } else { k::wrapped_height(ui, &self.status, k::normal(13.0), m.width()) };
        let status_r = ERect::from_min_max(pos2(m.min.x, m.max.y - status_h), m.max);
        let se_row = ERect::from_min_size(pos2(m.min.x, status_r.min.y - 8.0 - 40.0), vec2(m.width(), 40.0));
        let prog = ERect::from_min_size(pos2(m.min.x, se_row.min.y - 8.0 - 4.0), vec2(m.width(), 4.0));
        let tl = ERect::from_min_size(pos2(m.min.x, prog.min.y - 8.0 - 72.0), vec2(m.width(), 72.0));
        let tr = ERect::from_min_size(pos2(m.min.x, tl.min.y - 8.0 - 40.0), vec2(m.width(), 40.0));
        let pv = ERect::from_min_max(m.min, pos2(m.max.x, tr.min.y - 4.0 - 8.0));
        p.rect_filled(pv, CornerRadius::same(4), if self.has_video() { Color32::BLACK } else { sx.bg_main });
        if let (Some(t), true) = (&self.texture, self.has_video()) {
            let sz = t.resolution_vec2();
            let sc = (pv.width() / sz.x).min(pv.height() / sz.y);
            let r = ERect::from_center_size(pv.center(), sz * sc);
            p.with_clip_rect(pv).image(t.id(), r, ERect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        } else if !self.has_video() {
            let c = pv.center();
            k::icon(ui, "film", pos2(c.x, c.y - 18.0), 36.0, sx.text_secondary);
            p.text(pos2(c.x, c.y + 12.0), Align2::CENTER_TOP, "Open or drop a video to begin", k::normal(13.0), sx.text_secondary);
        }

        // Transport.
        let fmt = tk::format_time;
        let texts = [(fmt(self.position), sx.text), ("/".to_string(), sx.text_secondary), (fmt(self.duration), sx.text_secondary)];
        let widths: Vec<f32> = texts.iter().map(|(t, _)| k::text_w(ui, t, &k::normal(13.0))).collect();
        let total = 40.0 * 3.0 + 16.0 + 16.0 + widths.iter().sum::<f32>() + 12.0;
        let mut x = tr.center().x - total / 2.0;
        let mut act = None;
        for (id, icon, tip) in [("back", "step-back", "Previous frame"), ("play", if self.playing { "pause" } else { "play" }, if self.playing { "Pause" } else { "Play" }), ("fwd", "step-forward", "Next frame")] {
            if k::button(ui, &sx, ERect::from_min_size(pos2(x, tr.min.y), vec2(40.0, 40.0)), id, Some(icon), "", edit, Some(tip)).clicked() {
                act = Some(id);
            }
            x += 48.0;
        }
        x += 8.0;
        for ((t, c), w) in texts.iter().zip(widths) {
            p.text(pos2(x, tr.center().y), Align2::LEFT_CENTER, t, k::normal(13.0), *c);
            x += w + 6.0;
        }
        match act {
            Some("back") => self.step(false),
            Some("fwd") => self.step(true),
            Some("play") => self.toggle_play(),
            _ => {}
        }

        // Timeline.
        let thumbs: Vec<Thumb> = self.thumbs.iter().map(|(t, h)| Thumb { texture: h, at: ThumbAt::Time(*t) }).collect();
        let has_video = self.has_video();
        let (tresp, tact) = tk::timeline(ui, &sx, tl, "video", &mut self.drag, self.duration, self.start, self.end, self.position, &thumbs, has_video, edit);
        match tact {
            Some(TimelineAct::Start(v)) => self.set_start(v),
            Some(TimelineAct::End(v)) => self.set_end(v),
            Some(TimelineAct::Seek(v)) => self.set_position(v),
            None => {}
        }
        if tresp.has_focus() && edit {
            let (l, r, home, end, i, o, space, shift) = ui.input(|i| (i.key_pressed(Key::ArrowLeft), i.key_pressed(Key::ArrowRight), i.key_pressed(Key::Home), i.key_pressed(Key::End), i.key_pressed(Key::I), i.key_pressed(Key::O), i.key_pressed(Key::Space), i.modifiers.shift));
            // , and . step a frame (VideoTrimmerTimeline.OnKeyDown).
            let (comma, period) = ui.input(|i| (i.key_pressed(Key::Comma), i.key_pressed(Key::Period)));
            if comma {
                self.step(false);
            }
            if period {
                self.step(true);
            }
            let step = if shift { 1.0 } else { 0.1 };
            if l {
                self.set_position((self.position - step).max(0.0));
            }
            if r {
                self.set_position((self.position + step).min(self.duration));
            }
            if home {
                self.set_position(self.start);
            }
            if end {
                self.set_position(self.end);
            }
            if i {
                let p = self.position;
                self.set_start(p);
            }
            if o {
                let p = self.position;
                self.set_end(p);
            }
            if space {
                self.toggle_play();
            }
        }
        if self.loading || self.exporting() {
            k::progress(ui, &sx, prog, if self.exporting() { Some((self.progress / 100.0) as f32) } else { None });
        }

        // Start / End / Duration / Reset.
        let dlabel = k::text_w(ui, "Duration:", &k::normal(13.0));
        let dval = fmt((self.end - self.start).max(0.0));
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
            let value = if i == 0 { self.start } else { self.end };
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
                let p = self.position;
                if i == 0 {
                    self.set_start(p);
                } else {
                    self.set_end(p);
                }
            }
        }
        k::label(ui, ERect::from_min_size(dur_r.min, vec2(dlabel, 40.0)), "Duration:", k::normal(13.0), if edit { sx.text_secondary } else { k::dim(sx.text_secondary) });
        p.text(pos2(dur_r.min.x + dlabel + 6.0, se_row.center().y), Align2::LEFT_CENTER, &dval, k::normal(13.0), if edit { sx.text } else { k::dim(sx.text) });
        if k::button(ui, &sx, reset, "reset", Some("reset"), "", edit, Some("Reset selection")).clicked() {
            self.start = 0.0;
            self.end = self.duration;
            self.set_position(0.0);
        }
        if !self.status.is_empty() {
            k::wrapped(ui, status_r, &self.status, k::normal(13.0), sx.text_secondary);
        }

        if let Some(e) = self.error.clone() {
            if k::message_card(ui, &sx, full, "vt-error", "LawyerX - Video trimmer", &e, true) {
                self.error = None;
            }
        } else if let Some(m) = self.missing.clone() {
            if k::message_card(ui, &sx, full, "vt-missing", "FFmpeg is missing", &m, false) {
                self.missing = None;
            }
        }
    }

    #[cfg(test)]
    pub fn wait_loaded(&mut self, ctx: &egui::Context) -> bool {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while std::time::Instant::now() < until && (self.loading || self.texture.is_none()) && self.player.is_some() {
            self.sync(ctx);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        self.has_video()
    }

    #[cfg(test)]
    pub fn select_for_test(&mut self, start: f64, end: f64) {
        self.set_end(end);
        self.set_start(start);
        std::thread::sleep(std::time::Duration::from_millis(400));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_match_sharex() {
        assert_eq!(timestamp(1.5), "1.5");
        assert_eq!(timestamp(2.0), "2");
        assert_eq!(timestamp(0.1234567), "0.123457");
        let a = trim_args(r"C:\v\in.mkv", r"C:\v\.t.mkv", 1.25, 4.0, false).join(" ");
        assert_eq!(a, r"-hide_banner -nostdin -v error -ss 1.25 -i C:\v\in.mkv -t 2.75 -map 0:V:0 -map 0:a? -map_chapters -1 -map 0:s? -c copy -avoid_negative_ts make_zero -progress pipe:1 -nostats -n C:\v\.t.mkv");
        let a = trim_args("in.mp4", "o.mp4", 0.0, 1.0, true).join(" ");
        assert_eq!(a, "-hide_banner -nostdin -v error -ss 0 -i in.mp4 -t 1 -map 0:V:0 -map 0:a? -map_chapters -1 -c:v libx264 -preset fast -crf 18 -vf pad=ceil(iw/2)*2:ceil(ih/2)*2 -pix_fmt yuv420p -c:a aac -b:a 192k -movflags +faststart -progress pipe:1 -nostats -n o.mp4");
    }

    #[test]
    fn trims_with_ffmpeg() {
        let Some(exe) = ffmpeg::locate(&crate::tasksettings::TaskDoc::default()) else {
            eprintln!("skipped: no ffmpeg on this PC");
            return;
        };
        let dir = std::env::temp_dir().join(format!("lx-vtrim-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let clip = dir.join("clip.mp4");
        let (ok, out) = ffmpeg::run_to_end(&exe, &format!("-hide_banner -f lavfi -i testsrc=size=160x90:rate=10 -t 4 -pix_fmt yuv420p -y \"{}\"", clip.display()), std::time::Duration::from_secs(60));
        assert!(ok, "{out}");
        let cancel = AtomicBool::new(false);
        let out = dir.join("clip-trimmed.mp4");
        trim(&exe, &clip, &out, 1.0, 2.5, 4.0, true, &|_| {}, &cancel).unwrap();
        let (_, probe) = ffmpeg::run_to_end(&exe, &format!("-hide_banner -i \"{}\"", out.display()), std::time::Duration::from_secs(30));
        let info = ffmpeg::video_info(&out, &probe).unwrap();
        assert!((info.duration - 1.5).abs() < 0.2, "{}", info.duration);
        assert!(trim(&exe, &clip, &clip, 1.0, 2.0, 4.0, false, &|_| {}, &cancel).is_err());
        assert_eq!(trim(&exe, &clip, &dir.join("x.mkv"), 1.0, 2.0, 4.0, true, &|_| {}, &cancel), Err("Use the .mp4 extension for this export mode.".into()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn selection_rules() {
        let mut w = VideoTrimmerWin::default();
        w.duration = 10.0;
        w.end = 10.0;
        w.set_start(12.0);
        assert!((w.start - 9.999).abs() < 1e-9);
        w.set_end(1.0);
        assert!((w.end - 10.0).abs() < 1e-9);
        w.set_start(2.0);
        w.set_end(1.0);
        assert!((w.end - 2.001).abs() < 1e-9);
        assert!(w.can_trim());
    }
}
