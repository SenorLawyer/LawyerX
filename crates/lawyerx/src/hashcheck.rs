//! ShareX's Hash checker (ShareX.Tools/Tools/HashChecker/HashCheckerWindow.axaml): one or two
//! files, a hash type, Check / Stop with a progress bar, the result and a target hash that is
//! underlined green when they match and red when they differ. Spec:
//! docs/port/utility-tools-spec.md section 1.

use crate::tools::{Out, Pick, PickKind, Tool};
use crate::toolui::{self as tu, BoxOpts, CONTROL_H};
use crate::sx::Sx;
use egui::{pos2, vec2, Color32, Id, Rect, Ui};
use lx_core::hash::{compare, HashKind, HashOutcome};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::Arc;

const MATCH: Color32 = Color32::from_rgb(0x36, 0xB3, 0x7E);
const DIFFER: Color32 = Color32::from_rgb(0xE0, 0x52, 0x52);

/// Panel heights (HCW.axaml): files (one more row when comparing), hash type, results.
const FILES_H: f32 = tu::PANEL_PAD + tu::CHECK_H + 10.0 + CONTROL_H + tu::PANEL_PAD;
const TYPE_H: f32 = tu::PANEL_PAD + CONTROL_H + tu::PANEL_PAD;
const RESULTS_H: f32 = tu::PANEL_PAD + tu::HEADING_H + 10.0 + CONTROL_H + 10.0 + CONTROL_H + tu::PANEL_PAD;

/// The window's height for its content (SizeToContent="Height").
pub fn height(compare: bool) -> f32 {
    16.0 + FILES_H + if compare { 10.0 + CONTROL_H } else { 0.0 } + 12.0 + TYPE_H + 12.0 + RESULTS_H + 16.0
}

enum Msg {
    Progress(f64),
    First(Result<HashOutcome, String>),
    Second(Result<HashOutcome, String>),
}

struct Work {
    stop: Arc<AtomicBool>,
    rx: Receiver<Msg>,
}

pub struct HashWin {
    first: String,
    second: String,
    compare: bool,
    kind: HashKind,
    result: String,
    target: String,
    progress: f64,
    work: Option<Work>,
    /// Start at once on the first frame (opened with an existing file).
    auto: bool,
    menus: tu::Menus,
}

impl Default for HashWin {
    fn default() -> Self {
        Self { first: String::new(), second: String::new(), compare: false, kind: HashKind::Sha256, result: String::new(), target: String::new(), progress: 0.0, work: None, auto: false, menus: Default::default() }
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        // Closing the window stops the hashing (HashCheckerViewModel.Dispose).
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn hash_file(path: &Path, kind: HashKind, stop: &AtomicBool, progress: impl FnMut(f64)) -> Result<HashOutcome, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    let digest = lx_platform::os::tools::digest(kind).ok_or_else(|| format!("{} is not available", kind.name()))?;
    match lx_core::hash::hash_reader(file, len, digest, stop, progress).map_err(|e| e.to_string())? {
        HashOutcome::Done(h) if h.is_empty() => Err("Unable to calculate the file hash.".into()),
        r => Ok(r),
    }
}

impl HashWin {
    /// The window for a file, checked as soon as it opens.
    #[cfg(test)]
    pub fn with_file(path: &str) -> Self {
        Self { first: path.to_string(), auto: true, ..Default::default() }
    }

    fn working(&self) -> bool {
        self.work.is_some()
    }

    /// HashCheckerViewModel.CanCheck.
    fn can_check(&self) -> bool {
        !self.working() && Path::new(&self.first).is_file() && (!self.compare || Path::new(&self.second).is_file())
    }

    fn check(&mut self, ctx: &egui::Context) {
        if !self.can_check() {
            return;
        }
        self.progress = 0.0;
        self.result.clear();
        if self.compare {
            self.target.clear();
        }
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = std::sync::mpsc::channel();
        let (first, second, kind) = (PathBuf::from(&self.first), self.compare.then(|| PathBuf::from(&self.second)), self.kind);
        let (stop2, ctx) = (stop.clone(), ctx.clone());
        let spawned = std::thread::Builder::new().name("lx-hash".into()).spawn(move || {
            {
                let send = |m: Msg| {
                    let _ = tx.send(m);
                    ctx.request_repaint();
                };
                let r = hash_file(&first, kind, &stop2, |p| send(Msg::Progress(p)));
                let go_on = matches!(r, Ok(HashOutcome::Done(_)));
                send(Msg::First(r));
                if let (true, Some(second)) = (go_on, second) {
                    send(Msg::Progress(0.0));
                    let r = hash_file(&second, kind, &stop2, |p| send(Msg::Progress(p)));
                    send(Msg::Second(r));
                }
            }
            // The channel closes before the last repaint, so that frame sees the work end.
            drop(tx);
            ctx.request_repaint();
        });
        if spawned.is_ok() {
            self.work = Some(Work { stop, rx });
        }
    }

    fn poll(&mut self) {
        let Some(w) = &self.work else { return };
        loop {
            match w.rx.try_recv() {
                Ok(Msg::Progress(p)) => self.progress = p.clamp(0.0, 100.0),
                Ok(Msg::First(r)) => match r {
                    Ok(HashOutcome::Done(h)) => self.result = h,
                    Ok(HashOutcome::Stopped) => {}
                    Err(e) => log::warn!("hash check: {e}"),
                },
                Ok(Msg::Second(r)) => match r {
                    Ok(HashOutcome::Done(h)) => self.target = h,
                    Ok(HashOutcome::Stopped) => {}
                    Err(e) => log::warn!("hash check of the second file: {e}"),
                },
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    self.work = None;
                    return;
                }
            }
        }
    }

    pub fn picked(&mut self, slot: u32, path: PathBuf) {
        if self.working() {
            return;
        }
        let p = path.to_string_lossy().into_owned();
        if slot == 1 {
            self.second = p;
        } else {
            self.first = p;
        }
    }

    fn browse(&self, out: &mut Out, second: bool) {
        let current = if second { &self.second } else { &self.first };
        out.pick(Pick {
            tool: Tool::HashChecker,
            slot: second as u32,
            title: if second { "Select second file" } else { "Select file" }.into(),
            kind: PickKind::Open,
            filters: vec![("All files".into(), "*.*".into())],
            start: Path::new(current).parent().map(Path::to_path_buf),
        });
    }

    pub fn show(&mut self, ui: &mut Ui, dark: bool, out: &mut Out) {
        let sx = Sx::of(dark);
        self.poll();
        if std::mem::take(&mut self.auto) && Path::new(&self.first).is_file() {
            self.check(ui.ctx());
        }
        let full = ui.max_rect();
        let p = ui.painter().clone();
        p.rect_filled(full, 0.0, sx.bg_main);
        let id = Id::NULL.with("hash-checker");
        let idle = !self.working();
        let x0 = full.min.x + 16.0;
        let x1 = full.max.x - 16.0;

        // Files.
        let files = Rect::from_min_max(pos2(x0, full.min.y + 16.0), pos2(x1, full.min.y + 16.0 + FILES_H + if self.compare { 10.0 + CONTROL_H } else { 0.0 }));
        tu::panel(&p, files, &sx);
        let (ix0, ix1) = (files.min.x + tu::PANEL_PAD, files.max.x - tu::PANEL_PAD);
        let mut y = files.min.y + tu::PANEL_PAD;
        tu::heading(&p, ix0, y + tu::CHECK_H / 2.0, "Files", &sx);
        let cw = tu::check_w(&p, "Compare two files", true);
        let was = self.compare;
        tu::check(ui, &sx, pos2(ix1 - cw, y), id.with("compare"), "Compare two files", &mut self.compare, idle, true);
        if self.compare != was {
            out.fit(Tool::HashChecker, height(self.compare));
        }
        y += tu::CHECK_H + 10.0;
        let browse_w = tu::button_w(&p, None, "Browse...").max(88.0);
        let mut rows = vec![(false, y)];
        if self.compare {
            rows.push((true, y + CONTROL_H + 10.0));
        }
        let mut second_zone = None;
        for (second, ry) in rows {
            let label = if second { "Second file" } else { "File" };
            tu::row_label(&p, ix0, ry + CONTROL_H / 2.0, label, &sx);
            let bx = Rect::from_min_max(pos2(ix0 + 110.0, ry), pos2(ix1 - browse_w - 10.0, ry + CONTROL_H));
            let hint = if second { "Choose a second file or drop it here" } else { "Choose a file or drop it here" };
            let value = if second { &mut self.second } else { &mut self.first };
            tu::text_box(ui, &sx, bx, id.with(("path", second)), value, BoxOpts { hint, disabled: !idle, ..Default::default() });
            let br = Rect::from_min_max(pos2(ix1 - browse_w, ry), pos2(ix1, ry + CONTROL_H));
            if tu::button(ui, &sx, br, id.with(("browse", second)), None, "Browse...", idle).clicked() {
                self.browse(out, second);
            }
            if second {
                second_zone = Some(Rect::from_min_max(pos2(ix0, ry), pos2(ix1, ry + CONTROL_H)));
            }
        }

        // Hash type.
        let ty = Rect::from_min_size(pos2(x0, files.max.y + 12.0), vec2(x1 - x0, TYPE_H));
        tu::panel(&p, ty, &sx);
        let (ix0, ix1) = (ty.min.x + tu::PANEL_PAD, ty.max.x - tu::PANEL_PAD);
        let ry = ty.min.y + tu::PANEL_PAD;
        tu::row_label(&p, ix0, ry + CONTROL_H / 2.0, "Hash type", &sx);
        let combo = Rect::from_min_size(pos2(ix0 + 110.0, ry), vec2(180.0, CONTROL_H));
        if tu::combo(ui, &sx, combo, id.with("kind"), self.kind.name(), idle).clicked() {
            let names = HashKind::ALL.map(HashKind::name);
            let at = HashKind::ALL.iter().position(|k| *k == self.kind).unwrap_or(3);
            self.menus.open_choices(id, combo, 0, &names, at);
        }
        let (icon, text) = if idle { ("search-check", "Check") } else { ("stop", "Stop") };
        let bw = tu::button_w(&p, Some(icon), text);
        let br = Rect::from_min_max(pos2(ix1 - bw, ry), pos2(ix1, ry + CONTROL_H));
        let clicked = tu::button(ui, &sx, br, id.with(("go", idle)), Some(icon), text, !idle || self.can_check()).clicked();
        if !idle {
            let bar = Rect::from_min_max(pos2(combo.max.x + 10.0, ry + CONTROL_H / 2.0 - 3.0), pos2(br.min.x - 10.0, ry + CONTROL_H / 2.0 + 3.0));
            tu::progress(&p, bar, self.progress, &sx);
        }
        if clicked {
            match &self.work {
                Some(w) => w.stop.store(true, Ordering::Relaxed),
                None => self.check(ui.ctx()),
            }
        }

        // Results.
        let res = Rect::from_min_size(pos2(x0, ty.max.y + 12.0), vec2(x1 - x0, RESULTS_H));
        tu::panel(&p, res, &sx);
        let (ix0, ix1) = (res.min.x + tu::PANEL_PAD, res.max.x - tu::PANEL_PAD);
        let mut y = res.min.y + tu::PANEL_PAD;
        tu::heading(&p, ix0, y + tu::HEADING_H / 2.0, "Results", &sx);
        y += tu::HEADING_H + 10.0;
        tu::row_label(&p, ix0, y + CONTROL_H / 2.0, if self.compare { "First file hash" } else { "Result" }, &sx);
        let rb = Rect::from_min_max(pos2(ix0 + 110.0, y), pos2(ix1, y + CONTROL_H));
        tu::text_box(ui, &sx, rb, id.with("result"), &mut self.result, BoxOpts { hint: "Calculated hash will appear here", read_only: true, mono: true, ..Default::default() });
        y += CONTROL_H + 10.0;
        tu::row_label(&p, ix0, y + CONTROL_H / 2.0, if self.compare { "Second file hash" } else { "Target hash" }, &sx);
        let tb = Rect::from_min_max(pos2(ix0 + 110.0, y), pos2(ix1, y + CONTROL_H));
        tu::text_box(ui, &sx, tb, id.with("target"), &mut self.target, BoxOpts { hint: "Paste a hash to compare", read_only: self.compare, mono: true, ..Default::default() });
        if let Some(same) = compare(&self.result, &self.target) {
            let line = Rect::from_min_max(pos2(tb.min.x + 1.0, tb.max.y - 3.0), pos2(tb.max.x - 1.0, tb.max.y - 1.0));
            p.rect_filled(line, 0.0, if same { MATCH } else { DIFFER });
        }

        // A file dropped on the window: the second-file row takes it there, else the first file.
        if let Some((path, at)) = tu::dropped_file_where(ui, |p| p.is_file()) {
            let second = matches!((second_zone, at), (Some(z), Some(at)) if z.contains(at));
            self.picked(second as u32, path);
        }
        if let Some((0, i)) = self.menus.show(ui.ctx(), dark) {
            if let Some(k) = HashKind::ALL.get(i as usize) {
                self.kind = *k;
            }
        }
    }
}

#[cfg(test)]
impl HashWin {
    /// A window as it looks after a check, for the screenshots.
    pub fn sample(compare: bool, working: bool) -> Self {
        let mut w = Self { first: r"C:\Users\me\Downloads\LawyerX-setup.exe".into(), compare, ..Default::default() };
        w.result = "9F86D081884C7D659A2FEAA0C55AD015A3BF4F1B2B0B822CD15D6C15B0F00A08".into();
        if compare {
            w.second = r"C:\Users\me\Downloads\LawyerX-setup (1).exe".into();
            w.target = "60303AE22B998861BCE3B28F33EEC1BE758A213C86C93C076DBE9F558C11C752".into();
        } else {
            w.target = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08".into();
        }
        if working {
            let (tx, rx) = std::sync::mpsc::channel();
            std::mem::forget(tx);
            w.work = Some(Work { stop: Arc::new(AtomicBool::new(false)), rx });
            w.progress = 42.0;
            w.result.clear();
            w.target.clear();
        }
        w
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn height_follows_the_second_row() {
        assert_eq!(height(true) - height(false), 50.0);
        assert_eq!(height(false), 376.0);
    }

    #[test]
    fn checks_a_file_and_compares() {
        let dir = std::env::temp_dir().join(format!("lx-hash-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.txt"), dir.join("b.txt"));
        std::fs::write(&a, b"abc").unwrap();
        std::fs::write(&b, b"abd").unwrap();
        let ctx = egui::Context::default();
        let mut w = HashWin::with_file(&a.to_string_lossy());
        w.compare = true;
        w.second = b.to_string_lossy().into_owned();
        assert!(w.can_check());
        w.check(&ctx);
        while w.working() {
            std::thread::sleep(std::time::Duration::from_millis(5));
            w.poll();
        }
        assert_eq!(w.result, "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD");
        assert_eq!(compare(&w.result, &w.target), Some(false));
        assert_eq!(w.progress, 100.0);
        // A missing second file cannot be checked.
        w.second = dir.join("none").to_string_lossy().into_owned();
        assert!(!w.can_check());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
