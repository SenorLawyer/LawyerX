//! ShareX's Directory indexer (ShareX.Tools/Tools/DirectoryIndexer/DirectoryIndexerWindow.axaml):
//! a folder, its index options at the left, the generated output at the right, Save as... and
//! Upload at the bottom. The index itself is lx_core::indexer. Spec:
//! docs/port/utility-tools-spec.md section 2.

use crate::commands::Dialog;
use crate::mainwin::Request;
use crate::settings::Settings;
use crate::sx::Sx;
use crate::tasksettings::TaskDoc;
use crate::tools::{Out, Pick, PickKind, Tool};
use crate::toolui::{self as tu, BoxOpts, CONTROL_H};
use egui::{pos2, vec2, Align2, Color32, Id, Rect, Sense, Ui};
use lx_core::indexer::{self, Output, Settings as Opts};
use std::sync::mpsc::Receiver;

const KEY: &str = "ToolsSettings.IndexerSettings";
/// ShareX.Brush.TaskMode.Cancel.Border.
const ERROR: Color32 = Color32::from_rgb(0xEF, 0x44, 0x44);
/// The output choices in ShareX's order (DirectoryIndexerViewModel.OutputChoices).
const OUTPUTS: [(Output, &str); 4] = [(Output::Html, "HTML"), (Output::Txt, "Text"), (Output::Xml, "XML"), (Output::Json, "JSON")];
const ROW: f32 = 32.0;

/// The indexer options in the task settings (TaskSettings.ToolsSettings.IndexerSettings), with
/// Application settings > Use binary units.
pub fn options(doc: &TaskDoc, binary_units: bool) -> Opts {
    let k = |x: &str| format!("{KEY}.{x}");
    let d = Opts::default();
    let b = |x: &str, def: bool| doc.get(&k(x)).and_then(|v| v.as_bool()).unwrap_or(def);
    Opts {
        output: Output::from_key(doc.get(&k("Output")).and_then(|v| v.as_str()).unwrap_or("Html")),
        skip_hidden_folders: b("SkipHiddenFolders", d.skip_hidden_folders),
        skip_hidden_files: b("SkipHiddenFiles", d.skip_hidden_files),
        skip_files: b("SkipFiles", d.skip_files),
        max_depth: doc.get(&k("MaxDepthLevel")).and_then(|v| v.as_i64()).unwrap_or(0).max(0) as u32,
        show_size: b("ShowSizeInfo", d.show_size),
        add_footer: b("AddFooter", d.add_footer),
        indentation: doc.get(&k("IndentationText")).and_then(|v| v.as_str()).map(str::to_string).unwrap_or(d.indentation),
        empty_line_after_folders: b("AddEmptyLineAfterFolders", d.empty_line_after_folders),
        use_custom_css: b("UseCustomCSSFile", d.use_custom_css),
        display_path: b("DisplayPath", d.display_path),
        display_path_limited: b("DisplayPathLimited", d.display_path_limited),
        custom_css_path: doc.get(&k("CustomCSSFilePath")).and_then(|v| v.as_str()).unwrap_or("").to_string(),
        use_attribute: b("UseAttribute", d.use_attribute),
        parseable_json: b("CreateParseableJson", d.parseable_json),
        binary_units,
    }
}

/// Writes the options back (DirectoryIndexerViewModel.PersistSettings).
fn store(doc: &mut TaskDoc, o: &Opts) {
    let k = |x: &str| format!("{KEY}.{x}");
    doc.set(&k("Output"), o.output.key());
    doc.set(&k("SkipHiddenFolders"), o.skip_hidden_folders);
    doc.set(&k("SkipHiddenFiles"), o.skip_hidden_files);
    doc.set(&k("SkipFiles"), o.skip_files);
    doc.set(&k("MaxDepthLevel"), o.max_depth);
    doc.set(&k("ShowSizeInfo"), o.show_size);
    doc.set(&k("AddFooter"), o.add_footer);
    doc.set(&k("IndentationText"), o.indentation.as_str());
    doc.set(&k("AddEmptyLineAfterFolders"), o.empty_line_after_folders);
    doc.set(&k("UseCustomCSSFile"), o.use_custom_css);
    doc.set(&k("DisplayPath"), o.display_path);
    doc.set(&k("DisplayPathLimited"), o.display_path_limited);
    doc.set(&k("CustomCSSFilePath"), o.custom_css_path.as_str());
    doc.set(&k("UseAttribute"), o.use_attribute);
    doc.set(&k("CreateParseableJson"), o.parseable_json);
}

/// The footer's maker and time (IndexerText/IndexerHtml GetFooter, in UTC).
pub fn footer() -> indexer::Footer {
    indexer::Footer { product: "LawyerX".into(), when: crate::clock::Local::now().utc().format("%Y-%m-%d at %H:%M:%S UTC").to_string() }
}

/// The index of `folder` (on the calling thread).
pub fn index(folder: &str, o: &Opts) -> String {
    indexer::index_with(folder, o, &footer(), lx_platform::os::tools::culture_order)
}

#[derive(Default)]
pub struct DirIndexWin {
    opts: Option<Opts>,
    folder: String,
    source: String,
    /// The source with Windows line ends made plain, for the preview.
    shown: String,
    error: String,
    busy: Option<Receiver<String>>,
    /// A folder was just picked: index it on the next frame.
    index_next: bool,
    /// Frames drawn, to ask for a folder once the window shows.
    frames: u8,
    /// Requests made outside `show` (after a pick), sent with the next frame.
    pending: Vec<Request>,
    menus: tu::Menus,
}

impl DirIndexWin {
    fn opts(&mut self) -> &mut Opts {
        self.opts.get_or_insert_with(Opts::default)
    }

    fn output(&self) -> Output {
        self.opts.as_ref().map(|o| o.output).unwrap_or(Output::Html)
    }

    fn can_index(&self) -> bool {
        self.busy.is_none() && std::path::Path::new(&self.folder).is_dir()
    }

    /// DirectoryIndexerViewModel.IndexAsync.
    fn index(&mut self, ctx: &egui::Context, s: &mut Settings, out: &mut Out) {
        if !self.can_index() {
            return;
        }
        let o = self.opts().clone();
        store(s.task_mut(), &o);
        out.push(Request::SaveSettings);
        self.source.clear();
        self.shown.clear();
        self.error.clear();
        let (tx, rx) = std::sync::mpsc::channel();
        let (folder, ctx) = (self.folder.clone(), ctx.clone());
        let spawned = std::thread::Builder::new().name("lx-index".into()).spawn(move || {
            let _ = tx.send(index(&folder, &o));
            ctx.request_repaint();
        });
        match spawned {
            Ok(_) => self.busy = Some(rx),
            Err(e) => self.error = e.to_string(),
        }
    }

    fn poll(&mut self) {
        let Some(rx) = &self.busy else { return };
        match rx.try_recv() {
            Ok(text) => {
                self.shown = text.replace("\r\n", "\n");
                self.source = text;
                self.busy = None;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.error = "Directory indexing failed.".into();
                self.busy = None;
            }
        }
    }

    fn browse_folder(&self, out: &mut Out) {
        if self.busy.is_none() {
            out.pick(Pick { tool: Tool::DirectoryIndexer, slot: 0, title: "Select folder to index".into(), kind: PickKind::Folder, filters: vec![], start: None });
        }
    }

    pub fn picked(&mut self, slot: u32, path: std::path::PathBuf) {
        let p = path.to_string_lossy().into_owned();
        match slot {
            // A folder from Browse...: indexed at once (BrowseFolderAsync).
            0 => {
                self.folder = p;
                self.index_next = true;
            }
            1 => self.opts().custom_css_path = p,
            // Save as: UTF-8 with a byte order mark, then the window closes.
            _ => {
                let mut bytes = vec![0xEF, 0xBB, 0xBF];
                bytes.extend_from_slice(self.source.as_bytes());
                match std::fs::write(&path, bytes) {
                    Ok(()) => self.pending.push(Request::CloseDialog(Dialog::Utility(Tool::DirectoryIndexer))),
                    Err(e) => self.error = e.to_string(),
                }
            }
        }
    }

    pub fn show(&mut self, ui: &mut Ui, s: &mut Settings, dark: bool, out: &mut Out) {
        let sx = Sx::of(dark);
        self.poll();
        if self.opts.is_none() {
            self.opts = Some(options(s.task_doc(), s.app_doc().bool("BinaryUnits")));
            self.frames = 0;
        }
        // The window asks for a folder as it opens (InitializeAsync), once it is on screen.
        if self.frames < 2 {
            self.frames += 1;
            if self.frames == 2 {
                self.browse_folder(out);
            } else {
                ui.ctx().request_repaint();
            }
        }
        out.requests.append(&mut self.pending);
        if std::mem::take(&mut self.index_next) {
            self.index(ui.ctx(), s, out);
        }
        let id = Id::NULL.with("dir-indexer");
        let full = ui.max_rect();
        let p = ui.painter().clone();
        p.rect_filled(full, 0.0, sx.bg_main);
        let inner = full.shrink(16.0);
        let idle = self.busy.is_none();

        // Folder bar.
        let bar = Rect::from_min_size(inner.min, vec2(inner.width(), 66.0));
        tu::panel(&p, bar, &sx);
        let ry = bar.min.y + tu::PANEL_PAD;
        let mid = ry + CONTROL_H / 2.0;
        tu::heading(&p, bar.min.x + tu::PANEL_PAD, mid, "Folder", &sx);
        let hw = tu::text_w(&p, "Folder", crate::theme::semibold(15.0));
        let gen_w = tu::button_w(&p, Some("folder-search"), "Generate output");
        let gen = Rect::from_min_size(pos2(bar.max.x - tu::PANEL_PAD - gen_w, ry), vec2(gen_w, CONTROL_H));
        let br_w = tu::button_w(&p, None, "Browse...");
        let browse = Rect::from_min_size(pos2(gen.min.x - 10.0 - br_w, ry), vec2(br_w, CONTROL_H));
        let path_x = bar.min.x + tu::PANEL_PAD + hw + 10.0;
        p.text(pos2(path_x, mid), Align2::LEFT_CENTER, crate::mainwin::truncate(&p, &self.folder, tu::font(), browse.min.x - 10.0 - path_x), tu::font(), sx.text_secondary);
        if tu::button(ui, &sx, browse, id.with("browse"), None, "Browse...", idle).clicked() {
            self.browse_folder(out);
        }
        if tu::button(ui, &sx, gen, id.with("generate"), Some("folder-search"), "Generate output", self.can_index()).clicked() {
            self.index(ui.ctx(), s, out);
        }

        // Bottom row: the error, Save as..., Upload.
        let bottom = Rect::from_min_max(pos2(inner.min.x, inner.max.y - CONTROL_H), inner.max);
        let has = !self.source.trim().is_empty();
        let up_w = tu::button_w(&p, Some("upload"), "Upload");
        let up = Rect::from_min_size(pos2(bottom.max.x - up_w, bottom.min.y), vec2(up_w, CONTROL_H));
        let save_w = tu::button_w(&p, Some("save"), "Save as...");
        let save = Rect::from_min_size(pos2(up.min.x - 8.0 - save_w, bottom.min.y), vec2(save_w, CONTROL_H));
        if !self.error.trim().is_empty() {
            let g = p.layout(self.error.clone(), tu::font(), ERROR, save.min.x - 8.0 - bottom.min.x);
            p.galley(pos2(bottom.min.x, bottom.center().y - g.size().y / 2.0), g, ERROR);
        }
        if tu::button(ui, &sx, save, id.with("save"), Some("save"), "Save as...", has).clicked() {
            let ext = self.output().ext();
            out.pick(Pick {
                tool: Tool::DirectoryIndexer,
                slot: 2,
                title: "Save directory index".into(),
                kind: PickKind::Save { name: indexer::suggested_name(&self.folder), ext: ext.into() },
                filters: vec![(format!("{} file", ext.to_uppercase()), format!("*.{ext}")), ("All files".into(), "*.*".into())],
                start: None,
            });
        }
        if tu::button(ui, &sx, up, id.with("upload"), Some("upload"), "Upload", has).clicked() {
            if s.upload_destination().is_some() {
                out.push(Request::UploadTextFile(self.source.clone(), self.output().ext().into()));
                out.push(Request::CloseDialog(Dialog::Utility(Tool::DirectoryIndexer)));
            } else {
                // Nowhere to upload to yet: show where to add a destination (the index stays).
                out.push(Request::Cmd(crate::commands::Cmd::Dialog(Dialog::CustomUploaders)));
            }
        }

        // Options at the left (scrolled), output at the right.
        let body = Rect::from_min_max(pos2(inner.min.x, bar.max.y + 12.0), pos2(inner.max.x, bottom.min.y - 12.0));
        let left = Rect::from_min_size(body.min, vec2(360.0, body.height()));
        let right = Rect::from_min_max(pos2(left.max.x + 12.0, body.min.y), body.max);
        self.options_column(ui, &sx, left, id, s, out);
        self.output_panel(ui, &sx, right, id);

        // A folder dropped on the window (SetFolder: no index until asked).
        if let Some(path) = tu::dropped_paths(ui).into_iter().find(|p| p.is_dir()) {
            if idle {
                self.folder = path.to_string_lossy().into_owned();
            }
        }
        if let Some((tag, i)) = self.menus.show(ui.ctx(), dark) {
            if tag == 0 {
                if let Some((o, _)) = OUTPUTS.get(i as usize) {
                    if self.output() != *o {
                        self.opts().output = *o;
                        // Kept at once, and a new output format re-indexes (OnSelectedOutputChanged).
                        if let Some(o) = &self.opts {
                            store(s.task_mut(), o);
                            out.push(Request::SaveSettings);
                        }
                        self.index(ui.ctx(), s, out);
                    }
                }
            }
        }
    }

    /// The height of the option panels for this output.
    fn options_height(&self) -> f32 {
        let pad = 2.0 * tu::PANEL_PAD;
        let main = pad + tu::HEADING_H + 8.0 + CONTROL_H + 8.0 + CONTROL_H + 3.0 * (8.0 + ROW) + 8.0 + ROW + 8.0 + ROW;
        let extra = match self.output() {
            Output::Txt => pad + tu::HEADING_H + 10.0 + CONTROL_H + 10.0 + ROW,
            Output::Html => pad + tu::HEADING_H + 3.0 * (9.0 + ROW) + 9.0 + CONTROL_H,
            Output::Xml | Output::Json => pad + tu::HEADING_H + 9.0 + ROW,
        };
        main + 12.0 + extra
    }

    fn options_column(&mut self, ui: &mut Ui, sx: &Sx, left: Rect, id: Id, s: &mut Settings, out: &mut Out) {
        let h = self.options_height();
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(left).id_salt(id.with("options")));
        child.set_clip_rect(left.intersect(ui.clip_rect()));
        let mut changed = false;
        egui::ScrollArea::vertical().id_salt(id.with("opts-scroll")).auto_shrink([false, false]).show(&mut child, |ui| {
            let (area, _) = ui.allocate_exact_size(vec2(left.width(), h), Sense::hover());
            // StackPanel margin 0,0,10,0: the panels end 10 before the scroll bar.
            let w = area.width() - 10.0;
            let p = ui.painter().clone();
            let x0 = area.min.x + tu::PANEL_PAD;
            let x1 = area.min.x + w - tu::PANEL_PAD;
            let output = self.output();
            let o = self.opts.get_or_insert_with(Opts::default);

            let main_h = 2.0 * tu::PANEL_PAD + tu::HEADING_H + 8.0 + CONTROL_H + 8.0 + CONTROL_H + 3.0 * (8.0 + ROW) + 8.0 + ROW + 8.0 + ROW;
            let panel = Rect::from_min_size(area.min, vec2(w, main_h));
            tu::panel(&p, panel, sx);
            let mut y = panel.min.y + tu::PANEL_PAD;
            tu::heading(&p, x0, y + tu::HEADING_H / 2.0, "Index options", sx);
            y += tu::HEADING_H + 8.0;
            tu::row_label(&p, x0, y + CONTROL_H / 2.0, "Output format", sx);
            let combo = Rect::from_min_max(pos2(x0 + 125.0, y), pos2(x1, y + CONTROL_H));
            let name = OUTPUTS.iter().find(|(k, _)| *k == output).map(|(_, n)| *n).unwrap_or("HTML");
            if tu::combo(ui, sx, combo, id.with("output"), name, true).clicked() {
                let names = OUTPUTS.map(|(_, n)| n);
                let at = OUTPUTS.iter().position(|(k, _)| *k == output).unwrap_or(0);
                self.menus.open_choices(id, combo, 0, &names, at);
            }
            y += CONTROL_H + 8.0;
            tu::row_label(&p, x0, y + CONTROL_H / 2.0, "Maximum depth", sx);
            let mut depth = o.max_depth as f64;
            if tu::number(ui, sx, Rect::from_min_max(pos2(x0 + 125.0, y), pos2(x1, y + CONTROL_H)), id.with("depth"), &mut depth, 0.0, 1000.0, 1.0, true) {
                o.max_depth = depth as u32;
                changed = true;
            }
            y += CONTROL_H + 8.0;
            let rows: [(&str, &mut bool); 5] = [("Skip hidden folders", &mut o.skip_hidden_folders), ("Skip hidden files", &mut o.skip_hidden_files), ("Folders only", &mut o.skip_files), ("Show sizes", &mut o.show_size), ("Add generated-by footer", &mut o.add_footer)];
            for (i, (text, v)) in rows.into_iter().enumerate() {
                changed |= tu::toggle_row(ui, sx, Rect::from_min_max(pos2(x0, y), pos2(x1, y + ROW)), id.with(("t", i)), text, v, true);
                y += ROW + 8.0;
            }

            let mut y = panel.max.y + 12.0;
            let px0 = x0;
            match output {
                Output::Txt => {
                    let panel = Rect::from_min_size(pos2(area.min.x, y), vec2(w, 2.0 * tu::PANEL_PAD + tu::HEADING_H + 10.0 + CONTROL_H + 10.0 + ROW));
                    tu::panel(&p, panel, sx);
                    y += tu::PANEL_PAD;
                    tu::heading(&p, px0, y + tu::HEADING_H / 2.0, "Text output", sx);
                    y += tu::HEADING_H + 10.0;
                    tu::row_label(&p, px0, y + CONTROL_H / 2.0, "Indentation", sx);
                    changed |= tu::text_box(ui, sx, Rect::from_min_max(pos2(px0 + 125.0, y), pos2(x1, y + CONTROL_H)), id.with("indent"), &mut o.indentation, BoxOpts::default()).changed();
                    y += CONTROL_H + 10.0;
                    changed |= tu::toggle_row(ui, sx, Rect::from_min_max(pos2(px0, y), pos2(x1, y + ROW)), id.with("emptyline"), "Empty line after folders", &mut o.empty_line_after_folders, true);
                }
                Output::Html => {
                    let panel = Rect::from_min_size(pos2(area.min.x, y), vec2(w, 2.0 * tu::PANEL_PAD + tu::HEADING_H + 3.0 * (9.0 + ROW) + 9.0 + CONTROL_H));
                    tu::panel(&p, panel, sx);
                    y += tu::PANEL_PAD;
                    tu::heading(&p, px0, y + tu::HEADING_H / 2.0, "HTML output", sx);
                    y += tu::HEADING_H + 9.0;
                    changed |= tu::toggle_row(ui, sx, Rect::from_min_max(pos2(px0, y), pos2(x1, y + ROW)), id.with("dpath"), "Display folder paths", &mut o.display_path, true);
                    y += ROW + 9.0;
                    let can_limit = o.display_path;
                    changed |= tu::toggle_row(ui, sx, Rect::from_min_max(pos2(px0, y), pos2(x1, y + ROW)), id.with("limit"), "Limit paths to root folder", &mut o.display_path_limited, can_limit);
                    y += ROW + 9.0;
                    changed |= tu::toggle_row(ui, sx, Rect::from_min_max(pos2(px0, y), pos2(x1, y + ROW)), id.with("css"), "Use custom CSS file", &mut o.use_custom_css, true);
                    y += ROW + 9.0;
                    let css_on = o.use_custom_css;
                    let bw = tu::button_w(&p, None, "Browse...");
                    let b = Rect::from_min_max(pos2(x1 - bw, y), pos2(x1, y + CONTROL_H));
                    changed |= tu::text_box(ui, sx, Rect::from_min_max(pos2(px0, y), pos2(b.min.x - 8.0, y + CONTROL_H)), id.with("csspath"), &mut o.custom_css_path, BoxOpts { hint: "Select a CSS file", disabled: !css_on, ..Default::default() }).changed();
                    if tu::button(ui, sx, b, id.with("cssbrowse"), None, "Browse...", css_on).clicked() {
                        out.pick(Pick { tool: Tool::DirectoryIndexer, slot: 1, title: "Select CSS file".into(), kind: PickKind::Open, filters: vec![("CSS files".into(), "*.css".into()), ("All files".into(), "*.*".into())], start: None });
                    }
                }
                Output::Xml | Output::Json => {
                    let (title, text, v) = if output == Output::Xml { ("XML output", "Write information as attributes", &mut o.use_attribute) } else { ("JSON output", "Create parseable structured JSON", &mut o.parseable_json) };
                    let panel = Rect::from_min_size(pos2(area.min.x, y), vec2(w, 2.0 * tu::PANEL_PAD + tu::HEADING_H + 9.0 + ROW));
                    tu::panel(&p, panel, sx);
                    y += tu::PANEL_PAD;
                    tu::heading(&p, px0, y + tu::HEADING_H / 2.0, title, sx);
                    y += tu::HEADING_H + 9.0;
                    changed |= tu::toggle_row(ui, sx, Rect::from_min_max(pos2(px0, y), pos2(x1, y + ROW)), id.with("fmt"), text, v, true);
                }
            }
        });
        if changed {
            if let Some(o) = &self.opts {
                store(s.task_mut(), o);
                out.push(Request::SaveSettings);
            }
        }
    }

    fn output_panel(&mut self, ui: &mut Ui, sx: &Sx, r: Rect, id: Id) {
        let p = ui.painter().clone();
        tu::panel(&p, r, sx);
        let has = !self.source.trim().is_empty();
        let head_y = r.min.y + 12.0 + tu::HEADING_H / 2.0;
        tu::heading(&p, r.min.x + 12.0, head_y, "Generated output", sx);
        if has {
            p.text(pos2(r.max.x - 12.0, head_y), Align2::RIGHT_CENTER, "Ready to save or upload", tu::font(), sx.accent_text);
        }
        let mut y = r.min.y + 12.0 + tu::HEADING_H + 12.0;
        if self.busy.is_some() {
            tu::progress_busy(ui, Rect::from_min_max(pos2(r.min.x + 1.0, y), pos2(r.max.x - 1.0, y + 4.0)), sx);
            y += 4.0;
        }
        let area = Rect::from_min_max(pos2(r.min.x + 12.0, y), pos2(r.max.x - 12.0, r.max.y - 12.0));
        if has && self.output() != Output::Html {
            tu::text_area(ui, sx, area, id.with("source"), &self.shown, true, "");
            return;
        }
        let (icon, text) = if has {
            ("file-code", "The HTML index was generated successfully. HTML preview is unavailable, but the output is ready to save or upload.")
        } else {
            ("folder-tree", "Choose a folder and generate output. Nothing is saved until you use Save as or Upload.")
        };
        let g = p.layout(text.to_string(), tu::font(), sx.text_secondary, area.width().min(390.0));
        let total = 44.0 + 10.0 + g.size().y;
        let top = area.center().y - total / 2.0;
        crate::icons::modern(&p, icon, Rect::from_center_size(pos2(area.center().x, top + 22.0), vec2(44.0, 44.0)), 44.0, sx.text_secondary);
        tu::wrapped_centred(&p, pos2(area.center().x, top + 54.0), area.width().min(390.0), text, sx.text_secondary);
    }
}

#[cfg(test)]
impl DirIndexWin {
    /// A window with an index made, for the screenshots.
    pub fn sample(output: Output, source: &str) -> Self {
        let opts = Opts { output, ..Default::default() };
        Self { opts: Some(opts), folder: r"C:\Users\me\Documents\Projects".into(), shown: source.replace("\r\n", "\n"), source: source.into(), frames: 2, ..Default::default() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_round_trip_through_task_settings() {
        let mut doc = TaskDoc::default();
        assert_eq!(options(&doc, false), Opts::default(), "ShareX's defaults");
        let o = Opts { output: Output::Json, max_depth: 3, indentation: "--".into(), parseable_json: false, ..Default::default() };
        store(&mut doc, &o);
        assert_eq!(doc.str("ToolsSettings.IndexerSettings.Output"), "Json");
        assert_eq!(options(&doc, false), o);
        assert!(options(&doc, true).binary_units);
    }
}
