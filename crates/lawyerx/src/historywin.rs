//! ShareX's History window (ShareX.HistoryLib/Views/HistoryWindow.axaml): the docked toolbar
//! with search, Advanced, Favorites, Stats, Import and Settings; the column list on the left
//! with ShareX's columns, multi-selection and right-click menu; the preview on the right.
//! Spec: docs/port/small-windows-spec.md section 1.

use crate::menus::{self, Entry as M, Popup};
use crate::sx::Sx;
use crate::theme;
use egui::{pos2, vec2, Align2, Color32, CornerRadius, Key, Pos2, Rect as ERect, Sense, Stroke, StrokeKind, TextureId};
use lx_core::history::{Entry, MediaKind};
use std::collections::BTreeSet;

#[path = "historywin_images.rs"]
mod images;

/// What the window asks of its host.
#[derive(Clone, Debug, PartialEq)]
pub enum HistRequest {
    /// Load every history item (ShareX reads the whole table).
    LoadAll,
    /// Load an item's image for the preview.
    Preview(i64),
    OpenPath(String),
    Reveal(String),
    CopyText(String),
    CopyFiles(Vec<String>),
    CopyImage(i64),
    Edit(i64),
    Pin(i64),
    Upload(String),
    Delete(Vec<i64>),
    DeleteFiles(Vec<(i64, String)>),
    SetTags(i64, Vec<String>),
    Rename(i64, String),
    SaveSettings,
    /// A card's thumbnail (Image history).
    Thumbnail(i64),
    /// Escape with no dialog open: close the window.
    Close,
    /// The image viewer on these files, starting at the index.
    ShowImages(Vec<String>, usize),
}

/// ShareX's list columns (HistoryColumn), in display order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Col {
    Date,
    FileName,
    FilePath,
    Type,
    Host,
    Url,
    ShortenedUrl,
    ProcessName,
    WindowTitle,
    Tag,
}

const COLS: [(Col, &str, &str, bool, f32); 10] = [
    (Col::Date, "Date", "Date", true, 105.0),
    (Col::FileName, "FileName", "File name", true, 220.0),
    (Col::FilePath, "FilePath", "File path", false, 250.0),
    (Col::Type, "Type", "Type", false, 60.0),
    (Col::Host, "Host", "Host", false, 120.0),
    (Col::Url, "URL", "URL", true, 250.0),
    (Col::ShortenedUrl, "ShortenedURL", "Shortened URL", false, 180.0),
    (Col::ProcessName, "ProcessName", "Process name", false, 110.0),
    (Col::WindowTitle, "WindowTitle", "Window title", false, 200.0),
    (Col::Tag, "Tag", "Tag", false, 120.0),
];

/// A dialog inside the window (the modal layer).
#[derive(Clone, Debug, PartialEq)]
enum Modal {
    Stats(String),
    Settings { remember_search: bool, remember_window: bool },
    ImageSettings(images::ImageSettings),
    Prompt { kind: PromptKind, ids: Vec<i64>, text: String, focus: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PromptKind {
    EditTag,
    Rename,
    Delete,
    DeleteFiles,
    /// Image history: a file that is not an image, text or video (IHW.cs:968-978).
    OpenFile,
}

#[derive(Clone, Debug)]
enum Act {
    Open(String),
    Reveal(String),
    Copy(String),
    CopyFiles(Vec<String>),
    CopyImage(i64),
    Favorite,
    EditTag,
    Rename,
    Delete,
    DeleteFiles,
    Preview,
    Upload(String),
    Edit(i64),
    Pin(i64),
}

#[derive(Default)]
pub struct HistoryWin {
    pub requests: Vec<HistRequest>,
    all: Vec<Entry>,
    loaded: bool,
    asked: bool,
    filtered: Vec<usize>,
    filter_key: Option<(String, bool, usize)>,
    /// The filter text of the last run: a new search selects the first item, a reload keeps
    /// the selection.
    last_text: String,
    pub search: String,
    favorites: bool,
    advanced: bool,
    /// Advanced filters: file name, URL, type on and chosen.
    adv_name: String,
    adv_url: String,
    adv_type_on: bool,
    adv_type: String,
    cols: Vec<(Col, bool, f32)>,
    list_w: f32,
    selected: BTreeSet<i64>,
    anchor: Option<usize>,
    preview: Option<(i64, Option<TextureId>, (f32, f32))>,
    pending_preview: Option<(i64, Option<lx_core::Bitmap>)>,
    menu: Option<(Popup, Vec<Act>)>,
    cols_menu: Option<Popup>,
    modal: Option<Modal>,
    restored: bool,
    /// The Image history window (thumbnail cards) rather than History (the list).
    images: bool,
    img: images::ImgState,
    /// A search or filter box had the keyboard this frame (its Enter is not the list's).
    typed: bool,
}

fn file_name(e: &Entry) -> String {
    e.path.as_deref().and_then(|p| std::path::Path::new(p).file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn kind_name(e: &Entry) -> &'static str {
    match e.kind {
        MediaKind::Image => "Image",
        _ if e.path.is_none() && e.url.is_some() => "URL",
        _ => "File",
    }
}

fn is_favorite(e: &Entry) -> bool {
    e.tags.iter().any(|t| t == "Favorite")
}

fn tag_of(e: &Entry) -> String {
    e.tags.iter().find_map(|t| t.strip_prefix("Tag=")).unwrap_or("").to_string()
}

fn has_ext(path: &str, exts: &[&str]) -> bool {
    let l = path.to_ascii_lowercase();
    exts.iter().any(|e| l.ends_with(&format!(".{e}")))
}

const IMAGE_EXTS: [&str; 7] = ["jpg", "jpeg", "png", "gif", "bmp", "ico", "webp"];
/// ShareX's FileHelpers lists (FileHelpers.cs:42-46).
const TEXT_EXTS: [&str; 30] = ["txt", "log", "nfo", "c", "cpp", "cc", "cxx", "h", "hpp", "hxx", "cs", "vb", "html", "htm", "xhtml", "xht", "xml", "css", "js", "php", "bat", "java", "lua", "py", "pl", "cfg", "ini", "dart", "go", "gohtml"];

/// What a search matches among an item's tags: the tag's value (ShareX's Tags dictionary),
/// not the Favorite flag or the "Tag=" key.
fn tag_values(e: &Entry) -> impl Iterator<Item = &str> {
    e.tags.iter().filter(|t| *t != "Favorite").map(|t| t.strip_prefix("Tag=").unwrap_or(t))
}

/// The keys of one frame. egui-winit turns Ctrl+C into a Copy event and Shift+Delete into a Cut
/// event (and sends no key press for them), so those count too.
pub(super) struct Keys {
    pub enter: bool,
    pub escape: bool,
    pub f5: bool,
    pub ctrl: bool,
    pub shift: bool,
    pub a: bool,
    pub u: bool,
    pub e: bool,
    pub p: bool,
    pub up: bool,
    pub down: bool,
    pub copy_url: bool,
    pub copy_paths: bool,
    pub copy_file: bool,
    pub copy_image: bool,
    pub delete: bool,
    pub delete_files: bool,
}

impl Keys {
    pub(super) fn read(ui: &egui::Ui) -> Self {
        ui.input(|i| {
            let m = i.modifiers;
            let c = i.key_pressed(Key::C);
            let copy_event = i.events.iter().any(|e| matches!(e, egui::Event::Copy));
            let cut_event = i.events.iter().any(|e| matches!(e, egui::Event::Cut));
            let del = i.key_pressed(Key::Delete);
            Keys {
                enter: i.key_pressed(Key::Enter),
                escape: i.key_pressed(Key::Escape),
                f5: i.key_pressed(Key::F5),
                ctrl: m.command,
                shift: m.shift,
                a: i.key_pressed(Key::A),
                u: i.key_pressed(Key::U),
                e: i.key_pressed(Key::E),
                p: i.key_pressed(Key::P),
                up: i.key_pressed(Key::ArrowUp),
                down: i.key_pressed(Key::ArrowDown),
                copy_url: (c && m.command && !m.shift) || (copy_event && !m.shift),
                copy_paths: (c || copy_event) && m.command && m.shift,
                copy_file: c && m.shift && !m.command,
                copy_image: c && m.alt && !m.command,
                delete: del && !m.shift,
                delete_files: (del && m.shift) || (cut_event && m.shift && !m.command),
            }
        })
    }
}

/// ShareX's file name pattern: `*` any run, `?` one character, unanchored, any case.
fn wildcard(pattern: &str, text: &str) -> bool {
    fn at(p: &[char], t: &[char]) -> bool {
        match p.split_first() {
            None => true,
            Some(('*', rest)) => (0..=t.len()).any(|i| at(rest, &t[i..])),
            Some(('?', rest)) => !t.is_empty() && at(rest, &t[1..]),
            Some((c, rest)) => t.first().is_some_and(|x| x == c) && at(rest, &t[1..]),
        }
    }
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let t: Vec<char> = text.to_lowercase().chars().collect();
    (0..=t.len()).any(|i| at(&p, &t[i..]))
}

/// Short date and time, as .NET's "g".
fn short_date(ms: i64) -> String {
    crate::clock::Local::from_millis(ms).map(|t| t.format("%d-%m-%Y %H:%M")).unwrap_or_default()
}

impl HistoryWin {
    pub fn new() -> Self {
        let mut w = Self { list_w: 720.0, ..Default::default() };
        w.reset_columns();
        w
    }

    fn reset_columns(&mut self) {
        self.cols = COLS.iter().map(|(c, _, _, v, w)| (*c, *v, *w)).collect();
    }

    /// The history items, all of them (newest added first).
    pub fn set_items(&mut self, entries: Vec<Entry>) {
        self.all = entries;
        self.loaded = true;
        self.filter_key = None;
        let ids: BTreeSet<i64> = self.all.iter().map(|e| e.id).collect();
        self.selected.retain(|id| ids.contains(id));
    }

    /// The history changed underneath: load again.
    pub fn reload(&mut self) {
        self.asked = false;
    }

    pub fn set_preview(&mut self, id: i64, bitmap: Option<lx_core::Bitmap>) {
        self.pending_preview = Some((id, bitmap));
    }

    /// An item's file, for renaming.
    pub fn path_of(&self, id: i64) -> Option<String> {
        self.all.iter().find(|e| e.id == id).and_then(|e| e.path.clone())
    }

    pub fn title(&self) -> String {
        let name = if self.images { "Image History" } else { "History" };
        if self.loaded {
            format!("LawyerX - {name} ({} items)", group_thousands(self.filtered.len()))
        } else {
            format!("LawyerX - {name}")
        }
    }

    /// The settings object of this window.
    fn key(&self, field: &str) -> String {
        format!("{}.{field}", if self.images { "ImageHistorySettings" } else { "HistorySettings" })
    }

    fn restore(&mut self, s: &crate::settings::Settings) {
        let d = s.app_doc();
        self.favorites = d.bool("HistorySettings.Favorites");
        if d.bool("HistorySettings.RememberSearchText") {
            self.search = d.str("HistorySettings.SearchText").to_string();
        }
        if d.bool("HistorySettings.RememberWindowState") {
            self.list_w = (d.num("HistorySettings.HistoryListWidth") as f32).max(500.0);
        }
        if let Some(cols) = d.get("HistorySettings.Columns").and_then(|v| v.as_array()) {
            for (c, name, _, _, _) in COLS {
                if let Some(saved) = cols.iter().find(|x| x.get("Name").and_then(|n| n.as_str()) == Some(name)) {
                    if let Some(slot) = self.cols.iter_mut().find(|x| x.0 == c) {
                        slot.1 = saved.get("Visible").and_then(|v| v.as_bool()).unwrap_or(slot.1);
                        if let Some(w) = saved.get("Width").and_then(|v| v.as_f64()).filter(|w| *w > 0.0) {
                            slot.2 = (w as f32).max(40.0);
                        }
                    }
                }
            }
            if !self.cols.iter().any(|c| c.1) {
                self.cols[1].1 = true;
            }
        }
    }

    fn save_layout(&mut self, s: &mut crate::settings::Settings) {
        if self.images {
            let d = s.app_mut();
            d.set("ImageHistorySettings.Favorites", self.favorites);
            if d.bool("ImageHistorySettings.RememberSearchText") {
                d.set("ImageHistorySettings.SearchText", self.search.clone());
            }
            self.requests.push(HistRequest::SaveSettings);
            return;
        }
        let cols: Vec<serde_json::Value> = self.cols.iter().map(|(c, v, w)| serde_json::json!({ "Name": COLS.iter().find(|x| x.0 == *c).unwrap().1, "Visible": v, "Width": w.round() })).collect();
        let d = s.app_mut();
        d.set("HistorySettings.Columns", serde_json::Value::Array(cols));
        d.set("HistorySettings.Favorites", self.favorites);
        d.set("HistorySettings.HistoryListWidth", self.list_w.round() as f64);
        if d.bool("HistorySettings.RememberSearchText") {
            d.set("HistorySettings.SearchText", self.search.clone());
        }
        self.requests.push(HistRequest::SaveSettings);
    }

    fn refilter(&mut self) {
        let key = (format!("{}\u{1}{}\u{1}{}\u{1}{}\u{1}{}", self.search, self.adv_name, self.adv_url, self.adv_type_on, self.adv_type), self.favorites || self.advanced, self.all.len() * 2 + self.advanced as usize);
        if self.filter_key.as_ref() == Some(&key) {
            return;
        }
        self.filter_key = Some(key);
        let (pattern, favorites) = if self.advanced { (self.adv_name.trim().to_string(), false) } else { (self.search.trim().to_string(), self.favorites) };
        self.filtered = self
            .all
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                if favorites {
                    return is_favorite(e);
                }
                if self.advanced && self.adv_type_on && !self.adv_type.is_empty() && !kind_name(e).eq_ignore_ascii_case(&self.adv_type) {
                    return false;
                }
                if !pattern.is_empty() {
                    let name_hit = wildcard(&pattern, &file_name(e));
                    let tag_hit = [e.app.as_str(), e.title.as_str(), e.text.as_str()].iter().any(|t| !t.is_empty() && wildcard(&pattern, t)) || tag_values(e).any(|t| wildcard(&pattern, t));
                    if !name_hit && !tag_hit {
                        return false;
                    }
                }
                if self.advanced && !self.adv_url.trim().is_empty() && !e.url.as_deref().unwrap_or("").to_lowercase().contains(&self.adv_url.trim().to_lowercase()) {
                    return false;
                }
                true
            })
            .map(|(i, _)| i)
            .collect();
        // A new filter selects the first item; a reload keeps what is still there.
        let text = self.filter_key.as_ref().map(|k| format!("{}\u{2}{}", k.0, k.1)).unwrap_or_default();
        let kept: BTreeSet<i64> = self.filtered.iter().map(|&i| self.all[i].id).filter(|id| self.selected.contains(id)).collect();
        if text != self.last_text || kept.is_empty() {
            self.selected.clear();
            if let Some(&i) = self.filtered.first() {
                self.selected.insert(self.all[i].id);
                self.anchor = Some(0);
            }
        } else {
            self.selected = kept;
        }
        if self.anchor.is_some_and(|a| a >= self.filtered.len()) {
            self.anchor = None;
        }
        self.last_text = text;
    }

    /// HW.cs:1097-1115, IHW.cs:982-1000: the selected image in the image viewer, with up to
    /// 100 items either side of it to step through.
    pub(super) fn show_selected_image(&mut self) {
        let is_image = |p: &str| std::path::Path::new(p).is_file() && crate::imageviewer::is_image_file(std::path::Path::new(p));
        let Some(e) = self.first_selected() else { return };
        let id = e.id;
        if !e.path.as_deref().is_some_and(is_image) {
            return;
        }
        let at = self.filtered.iter().position(|&i| self.all[i].id == id).unwrap_or(0);
        let start = at.saturating_sub(100);
        let end = (start + 201).min(self.filtered.len());
        let mut files = Vec::new();
        let mut selected = 0;
        for &i in &self.filtered[start..end] {
            let e = &self.all[i];
            let Some(p) = e.path.as_deref().filter(|p| is_image(p)) else { continue };
            if e.id == id {
                selected = files.len();
            }
            files.push(p.to_string());
        }
        self.requests.push(HistRequest::ShowImages(files, selected));
    }

    fn first_selected(&self) -> Option<&Entry> {
        self.filtered.iter().map(|&i| &self.all[i]).find(|e| self.selected.contains(&e.id))
    }

    fn selected_entries(&self) -> Vec<&Entry> {
        self.filtered.iter().map(|&i| &self.all[i]).filter(|e| self.selected.contains(&e.id)).collect()
    }

    pub fn show(&mut self, ui: &mut egui::Ui, gpu: &mut crate::editor::Gpu, s: &mut crate::settings::Settings, dark: bool) {
        let sx = Sx::of(dark);
        self.typed = false;
        if !self.restored {
            self.restored = true;
            if self.images {
                images::restore(self, s);
            } else {
                self.restore(s);
            }
        }
        if !self.asked {
            self.asked = true;
            self.requests.push(HistRequest::LoadAll);
        }
        if self.images {
            images::show(self, ui, gpu, s, &sx, dark);
            return;
        }
        if let Some((id, bitmap)) = self.pending_preview.take().filter(|(id, _)| self.preview.as_ref().is_some_and(|p| p.0 == *id && p.1.is_none())) {
            if let Some((_, Some(old), _)) = self.preview.take() {
                gpu.free(old);
            }
            let size = bitmap.as_ref().map(|b| (b.width() as f32, b.height() as f32)).unwrap_or((0.0, 0.0));
            let tex = bitmap.as_ref().and_then(|b| gpu.upload(b, false));
            self.preview = Some((id, tex, size));
        }
        self.refilter();
        // The preview follows the first selected item.
        let first = self.first_selected().map(|e| (e.id, e.kind, e.path.clone()));
        if first.as_ref().map(|f| f.0) != self.preview.as_ref().map(|p| p.0) {
            if let Some((_, Some(old), _)) = self.preview.take() {
                gpu.free(old);
            }
            if let Some((id, _, path)) = first {
                if path.as_deref().is_some_and(|p| has_ext(p, &IMAGE_EXTS) && std::path::Path::new(p).is_file()) {
                    self.preview = Some((id, None, (0.0, 0.0)));
                    self.requests.push(HistRequest::Preview(id));
                } else {
                    self.preview = Some((id, None, (0.0, 0.0)));
                }
            }
        }

        let full = ui.max_rect();
        ui.painter().rect_filled(full, 0.0, sx.bg_main);
        let inner = ERect::from_min_max(pos2(full.min.x + 10.0, full.min.y), pos2(full.max.x - 10.0, full.max.y - 10.0));
        let bar = ERect::from_min_size(inner.min, vec2(inner.width(), 56.0));
        self.toolbar(ui, bar, s, &sx);
        let main = ERect::from_min_max(pos2(inner.min.x, bar.max.y + 10.0), inner.max);
        let list_w = self.list_w.min(main.width() - 200.0).max(200.0);
        let list = ERect::from_min_size(main.min, vec2(list_w, main.height()));
        let right = ERect::from_min_max(pos2(list.max.x + 10.0, main.min.y), main.max);
        // The splitter between them.
        let split = ERect::from_min_max(pos2(list.max.x, main.min.y), pos2(right.min.x, main.max.y));
        let sr = ui.interact(split, ui.scope_id().with("hist-split"), Sense::drag());
        if sr.hovered() || sr.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }
        if sr.dragged() {
            self.list_w = (list_w + sr.drag_delta().x).max(200.0);
        }
        if sr.drag_stopped() {
            self.save_layout(s);
        }
        self.list(ui, list, s, &sx);
        self.right_pane(ui, right, &sx);
        self.keys(ui);
        self.menus(ui, s, dark);
        self.modal(ui, full, s, &sx);
    }

    fn toolbar(&mut self, ui: &mut egui::Ui, bar: ERect, s: &mut crate::settings::Settings, sx: &Sx) {
        let p = ui.painter().clone();
        let radius = CornerRadius { nw: 0, ne: 0, sw: 4, se: 4 };
        p.rect_filled(bar, radius, sx.bg_panel);
        p.rect_stroke(bar, radius, Stroke::new(1.0, sx.border), StrokeKind::Inside);
        let y = bar.min.y + 8.0;
        let search = ERect::from_min_size(pos2(bar.min.x + 8.0, y), vec2(if self.images { 280.0 } else { 250.0 }, 40.0));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(search));
        let before = self.search.clone();
        let edit = egui::TextEdit::singleline(&mut self.search).hint_text("Search file names and tags").align(egui::Align2::LEFT_CENTER).margin(egui::Margin { left: 12, right: 38, top: 7, bottom: 7 }).font(theme::ui(13.0)).text_color(sx.text).frame(egui::Frame::NONE).min_size(search.size()).desired_width(search.width());
        p.rect_filled(search, CornerRadius::same(4), sx.control);
        p.rect_stroke(search, CornerRadius::same(4), Stroke::new(1.0, sx.border), StrokeKind::Inside);
        let er = child.add_enabled(!self.advanced, edit);
        self.typed |= er.has_focus() || er.lost_focus();
        if std::mem::take(&mut self.img.focus_search) {
            er.request_focus();
        }
        crate::icons::modern(&p, "search", ERect::from_center_size(pos2(search.max.x - 20.0, search.center().y), vec2(16.0, 16.0)), 16.0, sx.text_secondary);
        if self.search != before && s.app_doc().bool(&self.key("RememberSearchText")) {
            let k = self.key("SearchText");
            s.app_mut().set(&k, self.search.clone());
        }
        let mut x = search.max.x + 6.0;
        let buttons: [(&str, &str, bool); 5] = [("filter", "Advanced", self.advanced), ("star", "Favorites", self.favorites), ("bar-chart", "Stats", false), ("folder-search", "Import", false), ("settings", "Settings", false)];
        for (n, (icon, label, active)) in buttons.into_iter().enumerate() {
            // Image history has no Advanced filters.
            if self.images && n == 0 {
                continue;
            }
            let enabled = n != 3;
            let tw = p.layout_no_wrap(label.to_string(), theme::ui(13.0), Color32::WHITE).size().x;
            let r = ERect::from_min_size(pos2(x, y), vec2(20.0 + 13.0 + 8.0 + tw, 40.0));
            x = r.max.x + 6.0;
            let resp = ui.interact(r, ui.scope_id().with(("hist-btn", n)), if enabled { Sense::click() } else { Sense::hover() });
            if active {
                p.rect_filled(r, CornerRadius::same(4), sx.accent);
            } else {
                p.rect_filled(r, CornerRadius::same(4), if enabled && resp.hovered() { sx.control_hover } else { sx.control });
                p.rect_stroke(r, CornerRadius::same(4), Stroke::new(1.0, sx.border), StrokeKind::Inside);
            }
            let ink = if active { sx.on_accent } else if enabled { sx.text } else { sx.text.gamma_multiply(0.35) };
            crate::icons::modern(&p, icon, ERect::from_min_size(pos2(r.min.x + 10.0, r.center().y - 6.5), vec2(13.0, 13.0)), 13.0, ink);
            p.text(pos2(r.min.x + 10.0 + 13.0 + 8.0, r.center().y), Align2::LEFT_CENTER, label, theme::ui(13.0), ink);
            let clicked = resp.clicked();
            if !enabled {
                resp.on_hover_text("Not in LawyerX yet");
            }
            if clicked {
                match n {
                    0 => {
                        self.advanced = !self.advanced;
                        self.filter_key = None;
                    }
                    1 => {
                        self.favorites = !self.favorites;
                        self.filter_key = None;
                        self.save_layout(s);
                    }
                    2 => self.modal = Some(Modal::Stats(stats(&self.all))),
                    4 if self.images => self.modal = Some(Modal::ImageSettings(self.image_settings(s))),
                    4 => {
                        let d = s.app_doc();
                        self.modal = Some(Modal::Settings { remember_search: d.bool("HistorySettings.RememberSearchText"), remember_window: d.bool("HistorySettings.RememberWindowState") });
                    }
                    _ => {}
                }
            }
        }
    }

    fn visible_cols(&self, width: f32) -> Vec<(Col, f32)> {
        let vis: Vec<(Col, f32)> = self.cols.iter().filter(|c| c.1).map(|c| (c.0, c.2)).collect();
        let fixed: f32 = vis.iter().take(vis.len().saturating_sub(1)).map(|c| c.1).sum::<f32>() + 18.0 + 8.0 * vis.len() as f32;
        let mut out = vis.clone();
        if let Some(last) = out.last_mut() {
            last.1 = (width - fixed).max(40.0);
        }
        out
    }

    fn list(&mut self, ui: &mut egui::Ui, area: ERect, s: &mut crate::settings::Settings, sx: &Sx) {
        let p = ui.painter().clone();
        p.rect_filled(area, CornerRadius::same(4), sx.bg_panel);
        p.rect_stroke(area, CornerRadius::same(4), Stroke::new(1.0, sx.border), StrokeKind::Inside);
        let header = ERect::from_min_size(area.min + vec2(1.0, 1.0), vec2(area.width() - 2.0, 36.0));
        p.rect_filled(header, CornerRadius { nw: 4, ne: 4, sw: 0, se: 0 }, sx.control);
        p.hline(header.x_range(), header.max.y, Stroke::new(1.0, sx.border));
        let cols = self.visible_cols(header.width() - 20.0);
        let hr = ui.interact(header, ui.scope_id().with("hist-header"), Sense::click());
        if hr.secondary_clicked() {
            let at = hr.interact_pointer_pos().unwrap_or(header.center());
            let visible = self.cols.iter().filter(|c| c.1).count();
            let mut entries: Vec<M> = self.cols.iter().enumerate().map(|(i, (c, v, _))| M::Item { icon: None, label: COLS.iter().find(|x| x.0 == *c).unwrap().2.into(), shortcut: String::new(), checked: Some(*v), enabled: !(*v && visible == 1), action: i as u32 }).collect();
            entries.push(M::Sep);
            entries.push(M::plain("Reset columns", 100));
            self.cols_menu = Some(Popup::new(ui.scope_id().with("hist-cols"), at, entries));
        }
        let mut x = header.min.x + 10.0 + 18.0 + 8.0;
        let n = cols.len();
        for (k, (c, w)) in cols.iter().enumerate() {
            let label = COLS.iter().find(|x| x.0 == *c).unwrap().2;
            p.text(pos2(x, header.center().y), Align2::LEFT_CENTER, label, theme::semibold(13.0), sx.text_secondary);
            if k + 1 < n {
                // The resize grip between this column and the next.
                let grip = ERect::from_min_max(pos2(x + w + 4.0 - 4.0, header.min.y), pos2(x + w + 4.0 + 4.0, header.max.y));
                p.vline(grip.center().x, (header.min.y + 5.0)..=(header.max.y - 5.0), Stroke::new(1.0, sx.separator));
                let gr = ui.interact(grip, ui.scope_id().with(("hist-grip", k)), Sense::drag());
                if gr.hovered() || gr.dragged() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                }
                if gr.dragged() {
                    if let Some(slot) = self.cols.iter_mut().find(|x| x.0 == *c) {
                        slot.2 = (slot.2 + gr.drag_delta().x).max(40.0);
                    }
                }
                if gr.drag_stopped() {
                    self.save_layout(s);
                }
            }
            x += w + 8.0;
        }
        let body = ERect::from_min_max(pos2(area.min.x + 1.0, header.max.y + 1.0), area.max - vec2(1.0, 1.0));
        if !self.loaded || self.filtered.is_empty() {
            let (icon, text) = if !self.loaded { ("loading", "Loading...") } else if self.all.is_empty() { ("history", "No history items") } else { ("history", "No items match the current filters") };
            crate::icons::modern(&p, icon, ERect::from_center_size(body.center() - vec2(0.0, 18.0), vec2(44.0, 44.0)), 44.0, if !self.loaded { sx.accent_icon } else { sx.text_secondary });
            p.text(body.center() + vec2(0.0, 22.0), Align2::CENTER_CENTER, text, theme::ui(13.0), sx.text_secondary);
            return;
        }
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(body));
        child.set_clip_rect(body);
        let row_h = 34.0;
        let count = self.filtered.len();
        let mut clicked: Option<(usize, egui::Modifiers, bool)> = None;
        let mut opened: Option<usize> = None;
        let mut right: Option<(usize, Pos2)> = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(&mut child, row_h, count, |ui, range| {
            for i in range {
                let e = &self.all[self.filtered[i]];
                let (row, resp) = ui.allocate_exact_size(vec2(ui.available_width(), row_h), Sense::click());
                let selected = self.selected.contains(&e.id);
                let p = ui.painter();
                if selected {
                    p.rect_filled(row, 0.0, sx.accent);
                    p.rect_stroke(row, 0.0, Stroke::new(1.0, sx.accent_border), StrokeKind::Inside);
                } else if resp.hovered() {
                    p.rect_filled(row, 0.0, sx.control_hover);
                }
                let ink = if selected { sx.on_accent } else { sx.text };
                let dim = if selected { sx.on_accent } else { sx.text_secondary };
                let icon = if is_favorite(e) {
                    "star"
                } else {
                    match kind_name(e) {
                        "Image" => "image",
                        "File" => "file",
                        _ => "link",
                    }
                };
                crate::icons::modern(p, icon, ERect::from_min_size(pos2(row.min.x + 10.0, row.center().y - 9.0), vec2(18.0, 18.0)), 16.0, dim);
                let mut x = row.min.x + 10.0 + 18.0 + 8.0;
                for (c, w) in &cols {
                    let (v, colour) = match c {
                        Col::Date => (short_date(e.created_ms), ink),
                        Col::FileName => (file_name(e), ink),
                        Col::FilePath => (e.path.clone().unwrap_or_default(), dim),
                        Col::Type => (kind_name(e).to_string(), ink),
                        Col::Host => (String::new(), ink),
                        Col::Url => (e.url.clone().unwrap_or_default(), dim),
                        Col::ShortenedUrl => (String::new(), dim),
                        Col::ProcessName => (e.app.clone(), ink),
                        Col::WindowTitle => (e.title.clone(), ink),
                        Col::Tag => (tag_of(e), ink),
                    };
                    let shown = crate::mainwin::truncate(p, &v, theme::ui(13.0), w - 2.0);
                    p.text(pos2(x, row.center().y), Align2::LEFT_CENTER, shown, theme::ui(13.0), colour);
                    x += w + 8.0;
                }
                if resp.double_clicked() {
                    opened = Some(i);
                } else if resp.clicked() {
                    clicked = Some((i, ui.input(|i| i.modifiers), selected));
                }
                if resp.secondary_clicked() {
                    right = Some((i, resp.interact_pointer_pos().unwrap_or(row.center())));
                }
            }
        });
        if let Some((i, m, _)) = clicked {
            let id = self.all[self.filtered[i]].id;
            if m.shift {
                let a = self.anchor.filter(|&a| a < self.filtered.len()).unwrap_or(i);
                if !m.ctrl {
                    self.selected.clear();
                }
                for k in a.min(i)..=a.max(i) {
                    self.selected.insert(self.all[self.filtered[k]].id);
                }
            } else if m.ctrl {
                if !self.selected.remove(&id) {
                    self.selected.insert(id);
                }
                self.anchor = Some(i);
            } else {
                self.selected.clear();
                self.selected.insert(id);
                self.anchor = Some(i);
            }
        }
        if let Some(i) = opened {
            self.open_item(self.filtered[i]);
        }
        if let Some((i, at)) = right {
            let id = self.all[self.filtered[i]].id;
            if !self.selected.contains(&id) {
                self.selected.clear();
                self.selected.insert(id);
                self.anchor = Some(i);
            }
            self.open_menu(ui, at);
        }
    }

    /// Double-click or Enter: the URL if set, else the file.
    fn open_item(&mut self, index: usize) {
        let e = &self.all[index];
        if let Some(u) = e.url.clone() {
            self.requests.push(HistRequest::OpenPath(u));
        } else if let Some(p) = e.path.clone().filter(|p| std::path::Path::new(p).is_file()) {
            self.requests.push(HistRequest::OpenPath(p));
        }
    }

    fn right_pane(&mut self, ui: &mut egui::Ui, area: ERect, sx: &Sx) {
        let p = ui.painter().clone();
        let mut top = area.min.y;
        if self.advanced {
            let panel = ERect::from_min_size(area.min, vec2(area.width(), 236.0));
            p.hline(panel.x_range(), panel.max.y, Stroke::new(1.0, sx.border));
            p.text(pos2(panel.min.x + 12.0, panel.min.y + 28.0), Align2::LEFT_CENTER, "Advanced filters", theme::semibold(15.0), sx.text);
            let reset = ERect::from_min_size(pos2(panel.max.x - 12.0 - 32.0, panel.min.y + 12.0), vec2(32.0, 32.0));
            let rr = ui.interact(reset, ui.scope_id().with("hist-reset"), Sense::click()).on_hover_text("Reset filters");
            p.rect_filled(reset, CornerRadius::same(4), if rr.hovered() { sx.control_hover } else { sx.control });
            crate::icons::modern(&p, "reset", reset, 18.0, sx.text);
            if rr.clicked() {
                self.adv_name.clear();
                self.adv_url.clear();
                self.adv_type_on = false;
                self.adv_type.clear();
                self.filter_key = None;
            }
            let fw = panel.width() - 24.0;
            let mut y = panel.min.y + 52.0;
            for (k, hint) in ["File name", "URL"].into_iter().enumerate() {
                let r = ERect::from_min_size(pos2(panel.min.x + 12.0, y), vec2(fw, 40.0));
                let mut c = ui.new_child(egui::UiBuilder::new().max_rect(r));
                p.rect_filled(r, CornerRadius::same(4), sx.control);
                p.rect_stroke(r, CornerRadius::same(4), Stroke::new(1.0, sx.border), StrokeKind::Inside);
                let text = if k == 0 { &mut self.adv_name } else { &mut self.adv_url };
                let before = text.clone();
                let tr = c.add(egui::TextEdit::singleline(text).hint_text(hint).margin(egui::Margin::symmetric(8, 6)).font(theme::ui(13.0)).text_color(sx.text).frame(egui::Frame::NONE).min_size(r.size()).desired_width(r.width()));
                if *text != before {
                    self.filter_key = None;
                }
                self.typed |= tr.has_focus() || tr.lost_focus();
                y += 48.0;
            }
            let r = ERect::from_min_size(pos2(panel.min.x + 12.0, y), vec2(fw, 40.0));
            let mut c = ui.new_child(egui::UiBuilder::new().max_rect(r).layout(egui::Layout::left_to_right(egui::Align::Center)));
            let before = (self.adv_type_on, self.adv_type.clone());
            c.checkbox(&mut self.adv_type_on, "Type");
            egui::ComboBox::from_id_salt("hist-type").selected_text(if self.adv_type.is_empty() { "All types" } else { self.adv_type.as_str() }).show_ui(&mut c, |ui| {
                for t in ["Image", "File", "URL"] {
                    ui.selectable_value(&mut self.adv_type, t.to_string(), t);
                }
            });
            if before != (self.adv_type_on, self.adv_type.clone()) {
                self.filter_key = None;
            }
            y += 48.0;
            p.text(pos2(panel.min.x + 12.0, y + 10.0), Align2::LEFT_CENTER, "Host and Date range: not in LawyerX yet", theme::ui(13.0), sx.text_secondary.gamma_multiply(0.6));
            top = panel.max.y + 1.0;
        }
        let pv = ERect::from_min_max(pos2(area.min.x, top), area.max);
        match &self.preview {
            None => {
                crate::icons::modern(&p, "pointer-click", ERect::from_center_size(pv.center() - vec2(0.0, 16.0), vec2(40.0, 40.0)), 40.0, sx.text_secondary);
                p.text(pv.center() + vec2(0.0, 22.0), Align2::CENTER_CENTER, "Select an item to preview", theme::ui(13.0), sx.text_secondary);
            }
            Some((_id, tex, (w, h))) => {
                crate::editor::checkerboard_rect(&p.with_clip_rect(pv), pv, sx.dark);
                p.rect_stroke(pv, CornerRadius::same(4), Stroke::new(1.0, sx.border), StrokeKind::Inside);
                let resp = ui.interact(pv, ui.scope_id().with("hist-preview"), Sense::click());
                match tex {
                    Some(t) => {
                        let s = (pv.width() / w.max(1.0)).min(pv.height() / h.max(1.0)).min(1.0);
                        p.image(*t, ERect::from_center_size(pv.center(), vec2(w * s, h * s)), ERect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                        if resp.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        // HW.cs:1093-1096: the image viewer.
                        if resp.clicked() {
                            self.show_selected_image();
                        }
                    }
                    None => {
                        crate::icons::modern(&p, "file", ERect::from_center_size(pv.center() - vec2(0.0, 16.0), vec2(38.0, 38.0)), 38.0, sx.text_secondary);
                        p.text(pv.center() + vec2(0.0, 22.0), Align2::CENTER_CENTER, "No image preview", theme::ui(13.0), sx.text_secondary);
                    }
                }
            }
        }
    }

    /// The item menu (HistoryContextMenu, or Image history's card menu): items hidden when they
    /// do not apply.
    fn open_menu(&mut self, ui: &egui::Ui, at: Pos2) {
        let sel = self.selected_entries();
        if sel.is_empty() {
            return;
        }
        let images = self.images;
        let single = sel.len() == 1;
        let first = sel[0];
        let file = first.path.clone().filter(|p| single && std::path::Path::new(p).is_file());
        let image_file = file.clone().filter(|p| has_ext(p, &IMAGE_EXTS));
        let text_file = file.clone().filter(|p| has_ext(p, &TEXT_EXTS));
        let urls: Vec<String> = sel.iter().filter_map(|e| e.url.clone()).filter(|u| !u.trim().is_empty()).collect();
        let files: Vec<String> = sel.iter().filter_map(|e| e.path.clone()).filter(|p| std::path::Path::new(p).is_file()).collect();
        let paths: Vec<String> = sel.iter().filter_map(|e| e.path.clone()).collect();
        let image_urls: Vec<String> = urls.iter().filter(|u| has_ext(u, &IMAGE_EXTS)).cloned().collect();
        let mut acts: Vec<Act> = Vec::new();
        let mut add = |a: Act| {
            acts.push(a);
            (acts.len() - 1) as u32
        };
        let join = |v: &[String]| v.join("\r\n");
        let item = |label: &str, shortcut: &str, action: u32| M::Item { icon: None, label: label.into(), shortcut: shortcut.into(), checked: None, enabled: true, action };
        let grey = |icon: &'static str, label: &str| M::Item { icon: Some(icon), label: label.into(), shortcut: String::new(), checked: None, enabled: false, action: 0 };
        let mut entries = Vec::new();
        if images {
            if let Some(f) = &image_file {
                let _ = f;
                entries.push(M::Item { icon: Some("image"), label: "Open image".into(), shortcut: "Enter".into(), checked: None, enabled: true, action: add(Act::Preview) });
            }
        }
        let mut open = Vec::new();
        if single && !urls.is_empty() {
            open.push(item("URL", if images { "" } else { "Enter" }, add(Act::Open(urls[0].clone()))));
        }
        if let Some(f) = &file {
            if !open.is_empty() {
                open.push(M::Sep);
            }
            open.push(item("File", "Ctrl+Enter", add(Act::Open(f.clone()))));
            open.push(item("Folder", "Shift+Enter", add(Act::Reveal(f.clone()))));
        }
        let html: Vec<String> = urls.iter().map(|u| format!("<a href=\"{u}\">{u}</a>")).collect();
        let html_img: Vec<String> = image_urls.iter().map(|u| format!("<img src=\"{u}\"/>")).collect();
        let forum: Vec<String> = urls.iter().map(|u| format!("[url]{u}[/url]")).collect();
        let forum_img: Vec<String> = image_urls.iter().map(|u| format!("[img]{u}[/img]")).collect();
        let md: Vec<String> = sel.iter().filter_map(|e| e.url.as_ref().filter(|u| !u.trim().is_empty()).map(|u| format!("[{}]({u})", file_name(e)))).collect();
        let md_img: Vec<String> = sel.iter().filter_map(|e| e.url.as_ref().filter(|u| has_ext(u, &IMAGE_EXTS)).map(|u| format!("![{}]({u})", file_name(e)))).collect();
        let names: Vec<String> = paths.iter().map(|p| std::path::Path::new(p).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()).collect();
        let full_names: Vec<String> = paths.iter().map(|p| std::path::Path::new(p).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()).collect();
        let folders: Vec<String> = paths.iter().filter_map(|p| std::path::Path::new(p).parent().map(|d| d.to_string_lossy().into_owned())).collect();
        let mut copy: Vec<Vec<M>> = Vec::new();
        if !urls.is_empty() {
            copy.push(vec![item("URL", "Ctrl+C", add(Act::Copy(join(&urls))))]);
        }
        let mut g = Vec::new();
        if !files.is_empty() {
            g.push(item("File", "Shift+C", add(Act::CopyFiles(files.clone()))));
        }
        if image_file.is_some() {
            g.push(item("Image", "Alt+C", add(Act::CopyImage(first.id))));
        }
        if let Some(t) = &text_file {
            if let Some(text) = std::fs::metadata(t).ok().filter(|m| m.len() <= 4 << 20).and_then(|_| std::fs::read_to_string(t).ok()) {
                g.push(item("Text", "", add(Act::Copy(text))));
            }
        }
        copy.push(g);
        if images {
            // IHW.axaml:254-300: HTML link with the path items, then the image formats.
            let mut g = Vec::new();
            if !urls.is_empty() {
                g.push(item("HTML link", "", add(Act::Copy(join(&html)))));
            }
            if !paths.is_empty() {
                g.push(item("File path", "", add(Act::Copy(join(&paths)))));
                g.push(item("File name", "", add(Act::Copy(join(&names)))));
                g.push(item("File name with extension", "", add(Act::Copy(join(&full_names)))));
                g.push(item("Folder", "", add(Act::Copy(join(&folders)))));
            }
            copy.push(g);
            let mut g = Vec::new();
            if !image_urls.is_empty() {
                g.push(item("HTML image", "", add(Act::Copy(join(&html_img)))));
            }
            if !urls.is_empty() {
                g.push(item("Forum link", "", add(Act::Copy(join(&forum)))));
            }
            if !image_urls.is_empty() {
                g.push(item("Forum image", "", add(Act::Copy(join(&forum_img)))));
            }
            if !urls.is_empty() {
                g.push(item("Markdown link", "", add(Act::Copy(join(&md)))));
            }
            if !image_urls.is_empty() {
                g.push(item("Markdown image", "", add(Act::Copy(join(&md_img)))));
            }
            copy.push(g);
        } else {
            if !urls.is_empty() {
                let mut g = vec![item("HTML link", "", add(Act::Copy(join(&html))))];
                if !image_urls.is_empty() {
                    g.push(item("HTML image", "", add(Act::Copy(join(&html_img)))));
                }
                copy.push(g);
                let mut g = vec![item("Forum (BBCode) link", "", add(Act::Copy(join(&forum))))];
                if !image_urls.is_empty() {
                    g.push(item("Forum (BBCode) image", "", add(Act::Copy(join(&forum_img)))));
                }
                copy.push(g);
                let mut g = vec![item("Markdown link", "", add(Act::Copy(join(&md))))];
                if !image_urls.is_empty() {
                    g.push(item("Markdown image", "", add(Act::Copy(join(&md_img)))));
                }
                copy.push(g);
            }
            if !paths.is_empty() {
                copy.push(vec![
                    item("File path", "Ctrl+Shift+C", add(Act::Copy(join(&paths)))),
                    item("File name", "", add(Act::Copy(join(&names)))),
                    item("File name with extension", "", add(Act::Copy(join(&full_names)))),
                    item("Folder", "", add(Act::Copy(join(&folders)))),
                ]);
            }
        }
        let mut copy_items = Vec::new();
        for g in copy.into_iter().filter(|g| !g.is_empty()) {
            if !copy_items.is_empty() {
                copy_items.push(M::Sep);
            }
            copy_items.extend(g);
        }
        if !open.is_empty() {
            entries.push(M::sub("external-link", "Open", open));
        }
        if !copy_items.is_empty() {
            entries.push(M::sub("copy", "Copy", copy_items));
        }
        entries.push(M::Sep);
        let favorite = if images { "Toggle favorite" } else if is_favorite(first) { "Unfavorite" } else { "Favorite" };
        entries.push(M::item("star", favorite, add(Act::Favorite)));
        if single {
            entries.push(M::item("tag", "Edit tag...", add(Act::EditTag)));
            entries.push(grey("edit", "Edit item..."));
        }
        if file.is_some() {
            entries.push(M::item("file-edit", "Rename file...", add(Act::Rename)));
        }
        entries.push(M::Item { icon: Some("clear-list"), label: "Delete from history...".into(), shortcut: "Delete".into(), checked: None, enabled: true, action: add(Act::Delete) });
        if !files.is_empty() {
            entries.push(M::Item { icon: Some("file-delete"), label: "Delete file and history item...".into(), shortcut: "Shift+Delete".into(), checked: None, enabled: true, action: add(Act::DeleteFiles) });
        }
        if let Some(f) = &file {
            entries.push(M::Sep);
            if image_file.is_some() && !images {
                entries.push(M::item("eye", "Show image preview", add(Act::Preview)));
            }
            entries.push(M::Item { icon: Some("upload"), label: "Upload file".into(), shortcut: "Ctrl+U".into(), checked: None, enabled: true, action: add(Act::Upload(f.clone())) });
            if image_file.is_some() {
                entries.push(M::Item { icon: Some("image-editor"), label: "Edit image...".into(), shortcut: "Ctrl+E".into(), checked: None, enabled: true, action: add(Act::Edit(first.id)) });
                entries.push(grey("layers", "Edit in Photo editor..."));
            }
            if has_ext(f, &images::VIDEO_EXTS) {
                entries.push(grey("scissors", "Trim video..."));
            }
            if has_ext(f, &["gif"]) {
                entries.push(grey("scissors", "Trim animated GIF..."));
            }
            if image_file.is_some() {
                entries.push(M::Item { icon: Some("pin"), label: "Pin to screen".into(), shortcut: "Ctrl+P".into(), checked: None, enabled: true, action: add(Act::Pin(first.id)) });
                entries.push(grey("inspect-window", "Analyze image..."));
            }
        }
        self.menu = Some((Popup::new(ui.scope_id().with("hist-menu"), at, entries), acts));
    }

    fn menus(&mut self, ui: &mut egui::Ui, s: &mut crate::settings::Settings, dark: bool) {
        if let Some(menu) = self.cols_menu.as_mut() {
            match menus::show(ui.ctx(), menu, dark) {
                menus::Outcome::Open => {}
                menus::Outcome::Dismissed => self.cols_menu = None,
                menus::Outcome::Chose(a) => {
                    self.cols_menu = None;
                    if a == 100 {
                        self.reset_columns();
                    } else if let Some(c) = self.cols.get_mut(a as usize) {
                        c.1 = !c.1;
                    }
                    self.save_layout(s);
                }
            }
        }
        let Some((menu, acts)) = self.menu.as_mut() else { return };
        match menus::show(ui.ctx(), menu, dark) {
            menus::Outcome::Open => {}
            menus::Outcome::Dismissed => self.menu = None,
            menus::Outcome::Chose(a) => {
                let act = acts.get(a as usize).cloned();
                self.menu = None;
                if let Some(act) = act {
                    self.act(act);
                }
            }
        }
    }

    fn act(&mut self, act: Act) {
        let ids: Vec<i64> = self.selected_entries().iter().map(|e| e.id).collect();
        match act {
            Act::Open(p) => self.requests.push(HistRequest::OpenPath(p)),
            Act::Reveal(p) => self.requests.push(HistRequest::Reveal(p)),
            Act::Copy(t) => self.requests.push(HistRequest::CopyText(t)),
            Act::CopyFiles(f) => self.requests.push(HistRequest::CopyFiles(f)),
            Act::CopyImage(id) => self.requests.push(HistRequest::CopyImage(id)),
            Act::Edit(id) => self.requests.push(HistRequest::Edit(id)),
            Act::Pin(id) => self.requests.push(HistRequest::Pin(id)),
            Act::Upload(p) => self.requests.push(HistRequest::Upload(p)),
            Act::Preview => self.show_selected_image(),
            Act::Favorite => {
                // Each selected item flips on its own.
                let mut changed = Vec::new();
                for e in self.all.iter_mut().filter(|e| ids.contains(&e.id)) {
                    if is_favorite(e) {
                        e.tags.retain(|t| t != "Favorite");
                    } else {
                        e.tags.push("Favorite".into());
                    }
                    changed.push((e.id, e.tags.clone()));
                }
                for (id, tags) in changed {
                    self.requests.push(HistRequest::SetTags(id, tags));
                }
                if self.favorites {
                    self.filter_key = None;
                }
            }
            Act::EditTag => {
                if let Some(e) = self.first_selected() {
                    self.modal = Some(Modal::Prompt { kind: PromptKind::EditTag, ids, text: tag_of(e), focus: true });
                }
            }
            Act::Rename => {
                if let Some(e) = self.first_selected() {
                    let stem = e.path.as_deref().and_then(|p| std::path::Path::new(p).file_stem()).map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                    self.modal = Some(Modal::Prompt { kind: PromptKind::Rename, ids, text: stem, focus: true });
                }
            }
            Act::Delete => self.modal = Some(Modal::Prompt { kind: PromptKind::Delete, ids, text: String::new(), focus: false }),
            Act::DeleteFiles => self.modal = Some(Modal::Prompt { kind: PromptKind::DeleteFiles, ids, text: String::new(), focus: false }),
        }
    }

    /// Keys of the list (HistoryWindow's tunnel handler) and the window (F5, Escape).
    fn keys(&mut self, ui: &mut egui::Ui) {
        // Keys belong to the list: not while a dialog or menu is open, and not the Enter that
        // just left the search box.
        if self.modal.is_some() || self.menu.is_some() || self.cols_menu.is_some() || ui.ctx().text_edit_focused() || self.typed {
            return;
        }
        let k = Keys::read(ui);
        if k.f5 {
            self.reload();
        }
        if k.escape {
            self.requests.push(HistRequest::Close);
            return;
        }
        let Some(first) = self.first_selected().cloned() else { return };
        // Looked at only when a key needs it (a disk check every frame would stall on a slow drive).
        let path = || first.path.clone().filter(|p| std::path::Path::new(p).is_file());
        let image = || path().filter(|p| has_ext(p, &IMAGE_EXTS));
        if k.enter {
            if k.ctrl {
                if let Some(p) = path() {
                    self.requests.push(HistRequest::OpenPath(p));
                }
            } else if k.shift {
                if let Some(p) = path() {
                    self.requests.push(HistRequest::Reveal(p));
                }
            } else if let Some(i) = self.all.iter().position(|e| e.id == first.id) {
                self.open_item(i);
            }
        }
        // Only when a key needs the selection (it can be every item).
        let wanted = k.copy_url || k.copy_paths || k.copy_file || k.delete || k.delete_files;
        let sel: Vec<Entry> = if wanted { self.selected_entries().into_iter().cloned().collect() } else { Vec::new() };
        if k.copy_paths {
            let v: Vec<String> = sel.iter().filter_map(|e| e.path.clone()).collect();
            self.requests.push(HistRequest::CopyText(v.join("\r\n")));
        } else if k.copy_url {
            let v: Vec<String> = sel.iter().filter_map(|e| e.url.clone()).filter(|u| !u.trim().is_empty()).collect();
            if !v.is_empty() {
                self.requests.push(HistRequest::CopyText(v.join("\r\n")));
            }
        } else if k.copy_file {
            let v: Vec<String> = sel.iter().filter_map(|e| e.path.clone()).filter(|p| std::path::Path::new(p).is_file()).collect();
            if !v.is_empty() {
                self.requests.push(HistRequest::CopyFiles(v));
            }
        } else if k.copy_image && image().is_some() {
            self.requests.push(HistRequest::CopyImage(first.id));
        }
        if k.delete || k.delete_files {
            let ids: Vec<i64> = sel.iter().map(|e| e.id).collect();
            let has_file = sel.iter().any(|e| e.path.as_deref().is_some_and(|p| std::path::Path::new(p).is_file()));
            if k.delete || has_file {
                self.modal = Some(Modal::Prompt { kind: if k.delete_files { PromptKind::DeleteFiles } else { PromptKind::Delete }, ids, text: String::new(), focus: false });
            }
        }
        if k.ctrl && k.u {
            if let Some(p) = path() {
                self.requests.push(HistRequest::Upload(p));
            }
        }
        if k.ctrl && k.e && image().is_some() {
            self.requests.push(HistRequest::Edit(first.id));
        }
        if k.ctrl && k.p && image().is_some() {
            self.requests.push(HistRequest::Pin(first.id));
        }
        if k.ctrl && k.a {
            self.selected = self.filtered.iter().map(|&i| self.all[i].id).collect();
        }
        if k.up || k.down {
            let at = self.filtered.iter().position(|&i| self.all[i].id == first.id).unwrap_or(0);
            let next = if k.up { at.saturating_sub(1) } else { (at + 1).min(self.filtered.len().saturating_sub(1)) };
            self.selected.clear();
            self.selected.insert(self.all[self.filtered[next]].id);
            self.anchor = Some(next);
        }
    }

    /// The in-window dialogs over the #80000000 backdrop.
    fn modal(&mut self, ui: &mut egui::Ui, full: ERect, s: &mut crate::settings::Settings, sx: &Sx) {
        let Some(modal) = self.modal.clone() else { return };
        let escape = ui.input(|i| i.key_pressed(Key::Escape));
        let mut close = escape;
        let mut next = None;
        egui::Area::new(ui.scope_id().with("hist-modal")).order(egui::Order::Foreground).fixed_pos(full.min).fade_in(false).constrain(false).show(ui.ctx(), |ui| {
            ui.set_clip_rect(full);
            ui.allocate_rect(full, Sense::click());
            let p = ui.painter().clone();
            p.rect_filled(full, 0.0, sx.overlay_modal);
            let (w, h): (f32, f32) = match &modal {
                Modal::Stats(_) => (640.0, 540.0),
                Modal::Settings { .. } => (440.0, 190.0),
                Modal::ImageSettings(_) => (480.0, 520.0),
                Modal::Prompt { kind, .. } => (480.0, if matches!(kind, PromptKind::EditTag | PromptKind::Rename | PromptKind::OpenFile) { 210.0 } else { 160.0 }),
            };
            let panel = ERect::from_center_size(full.center(), vec2(w.min(full.width() - 20.0), h.min(full.height() - 20.0)));
            p.rect_filled(panel, CornerRadius::same(4), sx.bg_panel);
            p.rect_stroke(panel, CornerRadius::same(4), Stroke::new(1.0, sx.border), StrokeKind::Inside);
            let inner = panel.shrink(18.0);
            let mut c = ui.new_child(egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::top_down(egui::Align::Min)));
            c.spacing_mut().item_spacing.y = 12.0;
            let heading = |c: &mut egui::Ui, t: &str| {
                c.label(egui::RichText::new(t).font(theme::semibold(15.0)).color(sx.text));
            };
            let footer = |c: &mut egui::Ui, buttons: &[&str]| -> Option<usize> {
                let r = ERect::from_min_max(pos2(inner.min.x, inner.max.y - 40.0), inner.max);
                let mut f = c.new_child(egui::UiBuilder::new().max_rect(r).layout(egui::Layout::right_to_left(egui::Align::Center)));
                let mut hit = None;
                for (k, b) in buttons.iter().enumerate().rev() {
                    if crate::settingsui::button_min(&mut f, sx, b, 84.0, true).clicked() {
                        hit = Some(k);
                    }
                }
                hit
            };
            match modal.clone() {
                Modal::Stats(text) => {
                    heading(&mut c, "History statistics");
                    egui::ScrollArea::both().max_height(inner.height() - 100.0).show(&mut c, |ui| {
                        ui.label(egui::RichText::new(text).font(theme::ui(13.0)).color(sx.text));
                    });
                    if footer(&mut c, &["Close"]).is_some() {
                        close = true;
                    }
                }
                Modal::Settings { mut remember_search, mut remember_window } => {
                    heading(&mut c, "History settings");
                    c.checkbox(&mut remember_search, "Remember search text");
                    c.checkbox(&mut remember_window, "Remember window size and position");
                    next = Some(Modal::Settings { remember_search, remember_window });
                    if footer(&mut c, &["Done"]).is_some() {
                        let d = s.app_mut();
                        d.set("HistorySettings.RememberSearchText", remember_search);
                        d.set("HistorySettings.RememberWindowState", remember_window);
                        d.set("HistorySettings.SearchText", if remember_search { self.search.clone() } else { String::new() });
                        self.requests.push(HistRequest::SaveSettings);
                        close = true;
                    }
                }
                Modal::ImageSettings(mut v) => {
                    heading(&mut c, "Image history settings");
                    let label = |c: &mut egui::Ui, t: &str| {
                        let (r, _) = c.allocate_exact_size(vec2(170.0, 32.0), Sense::hover());
                        c.painter().text(pos2(r.min.x, r.center().y), Align2::LEFT_CENTER, t, theme::ui(13.0), sx.text);
                    };
                    for (t, value, max, step) in [("Thumbnail width", &mut v.tw, 800.0, 10.0), ("Thumbnail height", &mut v.th, 800.0, 10.0)] {
                        c.horizontal(|c| {
                            label(c, t);
                            crate::settingsui::number_box(c, sx, value, 32.0, max, step, 0, true);
                        });
                    }
                    c.horizontal(|c| {
                        label(c, "Thumbnail header");
                        egui::ComboBox::from_id_salt("ih-header").width(160.0).selected_text(images::HEADERS[v.header.min(2)]).show_ui(c, |ui| {
                            for (k, h) in images::HEADERS.iter().enumerate() {
                                ui.selectable_value(&mut v.header, k, *h);
                            }
                        });
                    });
                    c.horizontal(|c| {
                        label(c, "Items per batch");
                        crate::settingsui::number_box(c, sx, &mut v.batch, 0.0, 100000.0, 50.0, 0, true);
                    });
                    images::toggle(&mut c, sx, "Load the next batch near the end", &mut v.auto_load);
                    images::toggle(&mut c, sx, "Hide missing files", &mut v.filter_missing);
                    images::toggle(&mut c, sx, "Show image and video files only", &mut v.image_only);
                    images::toggle(&mut c, sx, "Remember search text", &mut v.remember_search);
                    images::toggle(&mut c, sx, "Remember window size and position", &mut v.remember_window);
                    let done = footer(&mut c, &["Done"]).is_some();
                    if done {
                        self.apply_image_settings(&v, s);
                        close = true;
                    }
                    next = Some(Modal::ImageSettings(v));
                }
                Modal::Prompt { kind, ids, mut text, focus } => {
                    let count = ids.len();
                    let what = |one: &str, many: &str| if count == 1 { one.to_string() } else { format!("these {} {many}", group_thousands(count)) };
                    let (title, message, confirm) = match kind {
                        PromptKind::EditTag => ("Edit tag", "Enter a tag for this history item.".to_string(), "Save"),
                        PromptKind::Rename => ("Rename file", "Enter a new file name.".to_string(), "Rename"),
                        PromptKind::Delete => ("Delete history items?", format!("Do you really want to delete {}? This action cannot be undone.", what("this item", "items")), "Delete"),
                        PromptKind::DeleteFiles => ("Delete files?", format!("Do you really want to delete {}? This action cannot be undone.", what("this file", "files")), "Delete"),
                        PromptKind::OpenFile => ("Open file?", format!("Would you like to open this file?

{text}"), "Open"),
                    };
                    heading(&mut c, title);
                    c.label(egui::RichText::new(message).font(theme::ui(13.0)).color(sx.text));
                    if matches!(kind, PromptKind::EditTag | PromptKind::Rename) {
                        let r = c.add(egui::TextEdit::singleline(&mut text).font(theme::ui(13.0)).desired_width(inner.width()));
                        if focus {
                            r.request_focus();
                        }
                    }
                    next = Some(Modal::Prompt { kind, ids: ids.clone(), text: text.clone(), focus: false });
                    match footer(&mut c, &[confirm, "Cancel"]) {
                        Some(0) => {
                            self.confirm(kind, &ids, text.trim());
                            close = true;
                        }
                        Some(_) => close = true,
                        None => {}
                    }
                }
            }
        });
        if close {
            self.modal = None;
        } else if let Some(n) = next {
            self.modal = Some(n);
        }
    }

    fn confirm(&mut self, kind: PromptKind, ids: &[i64], text: &str) {
        match kind {
            PromptKind::EditTag => {
                if let Some(e) = self.all.iter_mut().find(|e| Some(e.id) == ids.first().copied()) {
                    e.tags.retain(|t| !t.starts_with("Tag="));
                    if !text.is_empty() {
                        e.tags.push(format!("Tag={text}"));
                    }
                    self.requests.push(HistRequest::SetTags(e.id, e.tags.clone()));
                }
            }
            PromptKind::Rename => {
                if let Some(&id) = ids.first() {
                    if !text.is_empty() {
                        self.requests.push(HistRequest::Rename(id, text.to_string()));
                    }
                }
            }
            PromptKind::Delete => {
                self.requests.push(HistRequest::Delete(ids.to_vec()));
                self.all.retain(|e| !ids.contains(&e.id));
                self.filter_key = None;
            }
            PromptKind::OpenFile => self.requests.push(HistRequest::OpenPath(text.to_string())),
            PromptKind::DeleteFiles => {
                let files: Vec<(i64, String)> = self.all.iter().filter(|e| ids.contains(&e.id)).filter_map(|e| e.path.clone().map(|p| (e.id, p))).collect();
                let rest: Vec<i64> = ids.iter().copied().filter(|id| !files.iter().any(|f| f.0 == *id)).collect();
                self.requests.push(HistRequest::DeleteFiles(files));
                if !rest.is_empty() {
                    self.requests.push(HistRequest::Delete(rest));
                }
                self.all.retain(|e| !ids.contains(&e.id));
                self.filter_key = None;
            }
        }
    }
}

fn group_thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// HistoryHelpers.OutputStats over all items.
fn stats(all: &[Entry]) -> String {
    use std::collections::HashMap;
    let total = all.len().max(1);
    let mut out = vec!["History item counts:".to_string(), format!("Total: {}", group_thousands(all.len()))];
    let count = |keys: Vec<String>| {
        let mut m: HashMap<String, usize> = HashMap::new();
        for k in keys {
            *m.entry(k).or_default() += 1;
        }
        let mut v: Vec<(String, usize)> = m.into_iter().collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        v
    };
    for (k, n) in count(all.iter().map(|e| kind_name(e).to_string()).collect()) {
        out.push(format!("{k}: {} ({:.0}%)", group_thousands(n), n as f64 / total as f64 * 100.0));
    }
    out.push(String::new());
    out.push("Yearly usages:".into());
    let mut years = count(all.iter().map(|e| crate::clock::Local::from_millis(e.created_ms).map(|t| t.format("%Y")).unwrap_or_default()).collect());
    years.sort_by(|a, b| b.0.cmp(&a.0));
    for (k, n) in years {
        out.push(format!("{k}: {} ({:.0}%)", group_thousands(n), n as f64 / total as f64 * 100.0));
    }
    out.push(String::new());
    out.push("File extensions:".into());
    for (k, n) in count(all.iter().map(file_name).filter(|n| !n.ends_with(')')).map(|n| std::path::Path::new(&n).extension().map(|x| x.to_string_lossy().into_owned()).unwrap_or_else(|| "(empty)".into())).collect()) {
        out.push(format!("[{n}] {k}"));
    }
    out.push(String::new());
    out.push("Hosts:".into());
    out.push(format!("[{}] (empty)", all.len()));
    out.push(String::new());
    out.push("Process names:".into());
    for (k, n) in count(all.iter().map(|e| if e.app.is_empty() { "(empty)".to_string() } else { e.app.clone() }).collect()) {
        out.push(format!("[{n}] {k}"));
    }
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcards_match_as_sharex() {
        assert!(wildcard("shot", "My Shot 2.png"));
        assert!(wildcard("s*t", "screenshot.png"));
        assert!(wildcard("2026-??-03", "2026-12-03 10.png"));
        assert!(!wildcard("x?z", "xz"));
        assert_eq!(group_thousands(1234567), "1,234,567");
    }

    #[test]
    fn every_history_icon_exists() {
        for k in ["search", "filter", "star", "bar-chart", "folder-search", "settings", "image", "file", "link", "loading", "history", "reset", "pointer-click", "external-link", "copy", "tag", "edit", "file-edit", "clear-list", "file-delete", "eye", "upload", "image-editor", "layers", "pin", "inspect-window"] {
            assert!(crate::icons::modern_exists(k), "{k}");
        }
    }
}
