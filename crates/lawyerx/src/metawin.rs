//! ShareX's Metadata window (ShareX.Tools/Tools/Metadata/MetadataWindow.axaml): a file, its
//! metadata in groups with a search box, Copy all, and Strip metadata... with ShareX's warning.
//! The readers are lx_core::metadata. Spec: docs/port/utility-tools-spec.md section 4.

use crate::mainwin::Request;
use crate::sx::Sx;
use crate::tools::{Out, Pick, PickKind, Tool};
use crate::toolui::{self as tu, BoxOpts, CONTROL_H};
use egui::{pos2, vec2, Align2, Color32, CornerRadius, Id, Rect, Sense, Stroke, StrokeKind, Ui};
use lx_core::metadata::MetaValue;
use std::path::Path;
use std::sync::mpsc::Receiver;

const ERROR: Color32 = Color32::from_rgb(0xEF, 0x44, 0x44);

/// MetadataEntry: a value and the first web address in it.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub group: String,
    pub tag: String,
    pub value: String,
    pub url: Option<String>,
}

/// The first "http(s)://..." run in a value (MetadataViewModel.UrlRegex).
pub fn first_url(v: &str) -> Option<String> {
    let lower = v.to_ascii_lowercase();
    let start = [lower.find("http://"), lower.find("https://")].into_iter().flatten().min()?;
    let rest = &v[start..];
    let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
    let scheme = if lower[start..].starts_with("https://") { 8 } else { 7 };
    (end > scheme).then(|| rest[..end].to_string())
}

fn entries(values: Vec<MetaValue>) -> Vec<Entry> {
    values.into_iter().map(|v| Entry { url: first_url(&v.value), group: v.group, tag: v.tag, value: v.value }).collect()
}

/// Groups in order of first appearance, names compared ignoring case (GroupBy with
/// OrdinalIgnoreCase); the group keeps the first spelling.
pub fn grouped<'a>(entries: impl Iterator<Item = &'a Entry>) -> Vec<(String, Vec<&'a Entry>)> {
    let mut out: Vec<(String, Vec<&Entry>)> = Vec::new();
    for e in entries {
        match out.iter_mut().find(|(g, _)| g.eq_ignore_ascii_case(&e.group) || g.to_lowercase() == e.group.to_lowercase()) {
            Some((_, list)) => list.push(e),
            None => out.push((e.group.clone(), vec![e])),
        }
    }
    out
}

/// ApplyFilter: entries whose group, tag or value contains the search text, ignoring case.
pub fn filter<'a>(all: &'a [Entry], search: &str) -> Vec<&'a Entry> {
    let f = search.trim().to_lowercase();
    all.iter().filter(|e| f.is_empty() || e.group.to_lowercase().contains(&f) || e.tag.to_lowercase().contains(&f) || e.value.to_lowercase().contains(&f)).collect()
}

/// BuildMetadataText: "# Group" then "    Tag: Value" lines, groups a blank line apart.
pub fn copy_text(all: &[Entry]) -> String {
    let mut out = String::new();
    for (g, list) in grouped(all.iter()) {
        if !out.is_empty() {
            out.push_str("\r\n");
        }
        out.push_str(&format!("# {g}\r\n"));
        for e in list {
            out.push_str(&format!("    {}: {}\r\n", e.tag, e.value));
        }
    }
    out.trim_end().to_string()
}

/// "1 tag" / "1,234 tags".
pub fn count_text(n: usize) -> String {
    if n == 1 {
        return "1 tag".into();
    }
    let s = n.to_string();
    let mut g = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            g.push(',');
        }
        g.push(c);
    }
    format!("{g} tags")
}

/// The file's metadata, its dates in the local time zone (as ShareX shows them).
pub fn read(path: &Path) -> Result<Vec<MetaValue>, String> {
    lx_core::metadata::read_with_local_offset(path, &crate::clock::offset_at)
}

enum Job {
    Read(Receiver<Result<Vec<MetaValue>, String>>),
    Strip(Receiver<Result<(), String>>),
}

pub struct MetaWin {
    path: String,
    all: Vec<Entry>,
    search: String,
    empty: String,
    job: Option<Job>,
    confirm: bool,
    started: bool,
    can_strip: bool,
    /// A picked file, opened on the next frame.
    open_next: Option<String>,
    /// Ask for a file on the next frame.
    browse_next: bool,
}

impl Default for MetaWin {
    fn default() -> Self {
        Self { path: String::new(), all: Vec::new(), search: String::new(), empty: "Open or drop a file to inspect its metadata".into(), job: None, confirm: false, started: false, can_strip: false, open_next: None, browse_next: false }
    }
}

impl MetaWin {
    /// The window for a file, read as it opens (TaskHelpers.OpenMetadataWindow(filePath)).
    #[allow(dead_code)]
    pub fn with_file(path: &str) -> Self {
        Self { path: path.into(), ..Default::default() }
    }

    fn exists(&self) -> bool {
        Path::new(&self.path).is_file()
    }

    fn busy(&self) -> bool {
        self.job.is_some()
    }

    /// The window title (MetadataViewModel.WindowTitle).
    pub fn title(&self) -> String {
        match Path::new(&self.path).file_name().filter(|_| self.exists()) {
            Some(n) => format!("LawyerX - Metadata - {}", n.to_string_lossy()),
            None => "LawyerX - Metadata".into(),
        }
    }

    fn load(&mut self, ctx: &egui::Context) {
        self.confirm = false;
        self.all.clear();
        self.empty = "Reading metadata...".into();
        let (tx, rx) = std::sync::mpsc::channel();
        let (path, ctx) = (self.path.clone(), ctx.clone());
        let _ = std::thread::Builder::new().name("lx-metadata".into()).spawn(move || {
            let r = if Path::new(&path).is_file() { read(Path::new(&path)) } else { Err("The selected file could not be found.".into()) };
            let _ = tx.send(r);
            ctx.request_repaint();
        });
        self.job = Some(Job::Read(rx));
    }

    /// OpenFileAsync: a new file clears the search and is read.
    fn open(&mut self, path: String, ctx: &egui::Context) {
        if self.busy() || !Path::new(&path).is_file() {
            return;
        }
        self.path = path;
        self.search.clear();
        self.can_strip = lx_core::metadata::can_strip(Path::new(&self.path));
        self.load(ctx);
    }

    fn poll(&mut self, ctx: &egui::Context) {
        match &self.job {
            Some(Job::Read(rx)) => match rx.try_recv() {
                Ok(Ok(values)) => {
                    self.all = entries(values);
                    self.empty = if self.all.is_empty() { "No metadata was found in this file" } else { "No metadata matches the current search" }.into();
                    self.job = None;
                }
                Ok(Err(e)) => {
                    self.empty = format!("Unable to read metadata\n{e}");
                    self.job = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(_) => self.job = None,
            },
            Some(Job::Strip(rx)) => match rx.try_recv() {
                Ok(Ok(())) => {
                    self.job = None;
                    self.can_strip = lx_core::metadata::can_strip(Path::new(&self.path));
                    self.load(ctx);
                }
                Ok(Err(e)) => {
                    self.empty = format!("Unable to strip metadata\n{e}");
                    self.job = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(_) => self.job = None,
            },
            None => {}
        }
    }

    fn strip(&mut self, ctx: &egui::Context) {
        self.confirm = false;
        let (tx, rx) = std::sync::mpsc::channel();
        let (path, ctx) = (self.path.clone(), ctx.clone());
        let _ = std::thread::Builder::new().name("lx-metadata-strip".into()).spawn(move || {
            let _ = tx.send(lx_core::metadata::strip(Path::new(&path)));
            ctx.request_repaint();
        });
        self.job = Some(Job::Strip(rx));
    }

    fn browse(&self, out: &mut Out) {
        out.pick(Pick { tool: Tool::Metadata, slot: 0, title: "Open file".into(), kind: PickKind::Open, filters: vec![], start: Path::new(&self.path).parent().map(Path::to_path_buf) });
    }

    pub fn picked(&mut self, _slot: u32, path: std::path::PathBuf) {
        self.open_next = Some(path.to_string_lossy().into_owned());
    }

    pub fn show(&mut self, ui: &mut Ui, dark: bool, out: &mut Out) {
        let sx = Sx::of(dark);
        let ctx = ui.ctx().clone();
        self.poll(&ctx);
        if !self.started {
            // StartAsync: read the file given, else ask for one once the window is on screen (its
            // first frame is drawn before it shows).
            self.started = true;
            if self.exists() {
                self.can_strip = lx_core::metadata::can_strip(Path::new(&self.path));
                self.load(&ctx);
            } else {
                self.browse_next = true;
                ctx.request_repaint();
            }
        } else if std::mem::take(&mut self.browse_next) {
            self.browse(out);
        }
        if let Some(p) = self.open_next.take() {
            self.open(p, &ctx);
        }
        let id = Id::NULL.with("metadata");
        let full = ui.max_rect();
        let p = ui.painter().clone();
        p.rect_filled(full, 0.0, sx.bg_main);
        let inner = full.shrink(16.0);
        let busy = self.busy();
        let modal = self.confirm;
        let can_copy = !busy && !self.all.is_empty();
        let can_strip = !busy && self.can_strip && self.exists();

        // File bar.
        let bar = Rect::from_min_size(inner.min, vec2(inner.width(), 66.0 + if busy { 13.0 } else { 0.0 }));
        tu::panel(&p, bar, &sx);
        let ry = bar.min.y + tu::PANEL_PAD;
        let (x0, x1) = (bar.min.x + tu::PANEL_PAD, bar.max.x - tu::PANEL_PAD);
        crate::icons::modern(&p, "file-search", Rect::from_min_size(pos2(x0, ry), vec2(28.0, CONTROL_H)), 28.0, sx.text_secondary);
        let mut bx = x1;
        let mut buttons = Vec::new();
        for (key, icon, text, enabled) in [("strip", "eraser", "Strip metadata...", can_strip), ("copy", "copy", "Copy all", can_copy), ("open", "folder-open", "Open...", !busy)] {
            let w = tu::button_w(&p, Some(icon), text);
            let r = Rect::from_min_size(pos2(bx - w, ry), vec2(w, CONTROL_H));
            bx = r.min.x - 10.0;
            buttons.push((key, tu::button(ui, &sx, r, id.with(key), Some(icon), text, enabled && !modal).clicked()));
        }
        let tx = x0 + 28.0 + 10.0;
        let tw = bx - tx;
        let (name, desc) = if self.exists() {
            (Path::new(&self.path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), self.path.clone())
        } else {
            ("No file selected".to_string(), "Open or drop any supported file".to_string())
        };
        let mid = ry + CONTROL_H / 2.0;
        p.text(pos2(tx, mid + 1.0), Align2::LEFT_BOTTOM, crate::mainwin::truncate(&p, &name, crate::theme::semibold(15.0), tw), crate::theme::semibold(15.0), sx.text);
        p.text(pos2(tx, mid + 1.0), Align2::LEFT_TOP, crate::mainwin::truncate(&p, &desc, tu::font(), tw), tu::font(), sx.text_secondary);
        if busy {
            tu::progress_busy(ui, Rect::from_min_size(pos2(x0, ry + CONTROL_H + 8.0), vec2(x1 - x0, 5.0)), &sx);
        }
        for (key, clicked) in buttons {
            if !clicked {
                continue;
            }
            match key {
                "open" => self.browse(out),
                "copy" => out.push(Request::CopyText(copy_text(&self.all))),
                _ => self.confirm = true,
            }
        }

        // Metadata.
        let panel = Rect::from_min_max(pos2(inner.min.x, bar.max.y + 12.0), inner.max);
        tu::panel(&p, panel, &sx);
        let head = Rect::from_min_size(pos2(panel.min.x + 12.0, panel.min.y + 12.0), vec2(panel.width() - 24.0, CONTROL_H));
        tu::heading(&p, head.min.x, head.center().y, "Metadata", &sx);
        let hw = tu::text_w(&p, "Metadata", crate::theme::semibold(15.0));
        p.text(pos2(head.min.x + hw + 8.0, head.center().y), Align2::LEFT_CENTER, count_text(self.all.len()), tu::font(), sx.text_secondary);
        let search = Rect::from_min_max(pos2(head.max.x - 10.0 - 260.0, head.min.y), pos2(head.max.x - 10.0, head.max.y));
        tu::text_box(ui, &sx, search, id.with("search"), &mut self.search, BoxOpts { hint: "Search metadata", disabled: !can_copy || modal, ..Default::default() });
        crate::icons::modern(&p, "search", Rect::from_min_size(pos2(search.max.x - 28.0, search.min.y), vec2(13.0, CONTROL_H)), 13.0, sx.text_secondary);
        let body = Rect::from_min_max(pos2(panel.min.x + 12.0, head.max.y + 12.0), pos2(panel.max.x - 12.0, panel.max.y - 12.0));
        let shown = filter(&self.all, &self.search);
        if shown.is_empty() {
            let msg = if self.all.is_empty() || busy { self.empty.clone() } else { "No metadata matches the current search".to_string() };
            let g = p.layout(msg.clone(), tu::font(), sx.text_secondary, body.width().min(420.0));
            let total = 48.0 + 10.0 + g.size().y;
            let top = body.center().y - total / 2.0;
            crate::icons::modern(&p, "tag", Rect::from_center_size(pos2(body.center().x, top + 24.0), vec2(48.0, 48.0)), 48.0, sx.text_secondary);
            tu::wrapped_centred(&p, pos2(body.center().x, top + 58.0), body.width().min(420.0), &msg, sx.text_secondary);
        } else {
            let groups = grouped(shown.into_iter());
            let mut open = None;
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(body).id_salt(id.with("groups")));
            child.set_clip_rect(body.intersect(ui.clip_rect()));
            egui::ScrollArea::vertical().id_salt(id.with("groups-scroll")).auto_shrink([false, false]).show(&mut child, |ui| {
                let w = body.width() - 10.0;
                for (gi, (name, list)) in groups.iter().enumerate() {
                    let top = ui.cursor().min;
                    // The rows' heights follow their wrapped text (min 32, margin 2 above and below).
                    let tag_w = 190.0;
                    let val_w = w - 20.0 - tag_w - 12.0;
                    let rows: Vec<(std::sync::Arc<egui::Galley>, std::sync::Arc<egui::Galley>, f32)> = list
                        .iter()
                        .map(|e| {
                            let tg = ui.painter().layout(e.tag.clone(), tu::font(), sx.text_secondary, tag_w);
                            let vg = ui.painter().layout(e.value.clone(), tu::font(), if e.url.is_some() { sx.accent_text } else { sx.text }, val_w);
                            let h = tg.size().y.max(vg.size().y).max(32.0);
                            (tg, vg, h)
                        })
                        .collect();
                    let head_h = 7.0 + tu::HEADING_H + 7.0;
                    let total = head_h + rows.iter().map(|r| r.2 + 4.0).sum::<f32>();
                    let (r, _) = ui.allocate_exact_size(vec2(w, total), Sense::hover());
                    let p = ui.painter().clone();
                    let hr = Rect::from_min_size(r.min, vec2(w, head_h));
                    p.rect_filled(hr, CornerRadius { nw: 4, ne: 4, sw: 0, se: 0 }, sx.control);
                    tu::heading(&p, hr.min.x + 10.0, hr.center().y, name, &sx);
                    p.text(pos2(hr.max.x - 10.0, hr.center().y), Align2::RIGHT_CENTER, format!("{} tags", list.len()), tu::font(), sx.text_secondary);
                    let mut y = hr.max.y;
                    for (i, ((tg, vg, h), e)) in rows.into_iter().zip(list.iter()).enumerate() {
                        let row = Rect::from_min_size(pos2(r.min.x + 10.0, y + 2.0), vec2(w - 20.0, h));
                        p.galley(pos2(row.min.x, row.center().y - tg.size().y / 2.0), tg, sx.text_secondary);
                        let vr = Rect::from_min_size(pos2(row.min.x + tag_w + 12.0, row.center().y - vg.size().y / 2.0), vg.size());
                        if let Some(url) = &e.url {
                            p.hline(vr.min.x..=vr.min.x + vg.rows.first().map_or(vr.width(), |r| r.rect().width()), vr.min.y + vg.rows.first().map_or(16.0, |r| r.rect().max.y) - 1.0, Stroke::new(1.0, sx.accent_text));
                            let resp = ui.interact(vr, id.with(("url", gi, i)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
                            if resp.clicked() && !modal {
                                open = Some(url.clone());
                            }
                        }
                        if e.url.is_some() {
                            ui.painter().galley(vr.min, vg, sx.text);
                        } else {
                            ui.put(vr, egui::Label::new(egui::RichText::new(&e.value).font(tu::font()).color(sx.text)).wrap().selectable(true));
                        }
                        y += h + 4.0;
                    }
                    let _ = top;
                    ui.painter().rect_stroke(r, CornerRadius::same(4), Stroke::new(1.0, sx.border), StrokeKind::Inside);
                    ui.add_space(7.0);
                }
            });
            if let Some(u) = open {
                out.push(Request::OpenPath(u));
            }
        }

        // A file dropped on the window.
        if let Some((path, _)) = tu::dropped_file_where(ui, |p| p.is_file()) {
            if !busy {
                self.open(path.to_string_lossy().into_owned(), &ctx);
            }
        }
        if modal {
            self.confirm_card(ui, full, &sx);
        }
    }

    /// MetadataWindow.axaml:179-208.
    fn confirm_card(&mut self, ui: &mut Ui, full: Rect, sx: &Sx) {
        let ctx = ui.ctx().clone();
        egui::Area::new(Id::NULL.with("metadata-confirm")).order(egui::Order::Foreground).fixed_pos(full.min).fade_in(false).constrain(false).show(&ctx, |ui| {
            ui.set_clip_rect(full);
            ui.allocate_rect(full, Sense::click());
            let p = ui.painter().clone();
            p.rect_filled(full, 0.0, sx.overlay_modal);
            let msg = "This permanently removes all non-essential metadata from the selected file. This action cannot be undone.";
            let g = p.layout(msg.to_string(), tu::font(), sx.text, 470.0 - 38.0);
            let h = 1.0 + 18.0 + 24.0 + 14.0 + g.size().y + 14.0 + CONTROL_H + 18.0 + 1.0;
            let card = Rect::from_center_size(full.center(), vec2(470.0, h));
            tu::panel(&p, card, sx);
            let x = card.min.x + 19.0;
            let mut y = card.min.y + 19.0;
            crate::icons::modern(&p, "warning", Rect::from_min_size(pos2(x, y), vec2(24.0, 24.0)), 24.0, ERROR);
            tu::heading(&p, x + 34.0, y + 12.0, "Strip all metadata?", sx);
            y += 24.0 + 14.0;
            p.galley(pos2(x, y), g.clone(), sx.text);
            y += g.size().y + 14.0;
            let cw = tu::button_w(&p, None, "Cancel");
            let cancel = Rect::from_min_size(pos2(card.max.x - 19.0 - cw, y), vec2(cw, CONTROL_H));
            let sw = tu::button_w(&p, Some("eraser"), "Strip metadata");
            let strip = Rect::from_min_size(pos2(cancel.min.x - 8.0 - sw, y), vec2(sw, CONTROL_H));
            if tu::button(ui, sx, strip, Id::NULL.with("metadata-strip-yes"), Some("eraser"), "Strip metadata", true).clicked() {
                self.strip(&ctx);
            } else if tu::button(ui, sx, cancel, Id::NULL.with("metadata-strip-no"), None, "Cancel", true).clicked() {
                self.confirm = false;
            }
        });
    }
}

#[cfg(test)]
impl MetaWin {
    /// A window showing these values, for the screenshots.
    pub fn sample(path: &str, values: Vec<MetaValue>, confirm: bool) -> Self {
        let all = entries(values);
        Self { path: path.into(), all, started: true, can_strip: true, confirm, ..Default::default() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(g: &str, t: &str, val: &str) -> MetaValue {
        MetaValue { group: g.into(), tag: t.into(), value: val.into() }
    }

    #[test]
    fn urls_groups_search_and_copy() {
        assert_eq!(first_url("see https://example.com/a?b=1 and more").as_deref(), Some("https://example.com/a?b=1"));
        assert_eq!(first_url("HTTP://X.org"), Some("HTTP://X.org".into()));
        assert_eq!(first_url("https:// x"), None);
        assert_eq!(first_url("no link"), None);
        let all = entries(vec![v("File", "Name", "a.png"), v("EXIF", "Make", "Canon"), v("file", "Size", "12 KB"), v("EXIF", "Software", "http://app.example")]);
        let g = grouped(all.iter());
        assert_eq!(g.iter().map(|(n, l)| (n.as_str(), l.len())).collect::<Vec<_>>(), [("File", 2), ("EXIF", 2)]);
        assert_eq!(filter(&all, " canon ").len(), 1);
        assert_eq!(filter(&all, "exif").len(), 2, "the group name matches too");
        assert_eq!(copy_text(&all), "# File\r\n    Name: a.png\r\n    Size: 12 KB\r\n\r\n# EXIF\r\n    Make: Canon\r\n    Software: http://app.example");
        assert_eq!(count_text(1), "1 tag");
        assert_eq!(count_text(1234), "1,234 tags");
    }

    #[test]
    fn title_names_the_file() {
        assert_eq!(MetaWin::default().title(), "LawyerX - Metadata");
    }
}
