//! The state of ShareX's upload windows and the questions upload threads wait on
//! (docs/port/upload-windows-spec.md). `Dialogs` holds one `UploadWins`; the app opens the
//! windows it names and handles the `UpRequest`s they make (app/uploads.rs).

use crate::customuploaders::{self, CustomUploadersWin, Type};
use crate::prompt::{Answer, Ask, DataKind, Pending};
use crate::settings::Settings;
use crate::sx::Sx;
use lx_core::upload::Destination;
use lx_core::Bitmap;
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;

/// One of the upload windows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Win {
    Destinations,
    TextUpload,
    Response,
    Select,
    ShortenUrl,
    UrlUpload,
    Clipboard,
    BeforeUpload,
    /// After upload, one per upload (by its capture number).
    AfterUpload(u64),
    /// Multi upload confirmation or Large file warning (one at a time).
    Confirm,
    FileExist,
    /// The drag and drop upload target.
    DragDrop,
}

/// How a window is made (its XAML Window attributes).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Attrs {
    pub size: (f32, f32),
    pub min: (f32, f32),
    pub resizable: bool,
    pub topmost: bool,
    pub taskbar: bool,
    pub maximize: bool,
    /// ShowActivated.
    pub activate: bool,
}

const fn sized(size: (f32, f32), min: (f32, f32)) -> Attrs {
    Attrs { size, min, resizable: true, topmost: false, taskbar: true, maximize: true, activate: true }
}

const fn fixed(w: f32, h: f32) -> Attrs {
    Attrs { size: (w, h), min: (w, h), resizable: false, topmost: false, taskbar: true, maximize: false, activate: true }
}

pub fn attrs(w: Win) -> Attrs {
    match w {
        Win::Destinations => sized(crate::destsettings::SIZE, crate::destsettings::MIN),
        Win::TextUpload => sized(crate::textupload::SIZE, crate::textupload::MIN),
        Win::Response => sized(crate::responsewin::SIZE, crate::responsewin::MIN),
        Win::Select => Attrs { topmost: true, ..fixed(200.0, 50.0) },
        Win::ShortenUrl | Win::UrlUpload => fixed(crate::shortenurl::WIDTH, crate::shortenurl::height(false)),
        Win::Clipboard => sized(crate::clipupload::SIZE, crate::clipupload::MIN),
        Win::BeforeUpload => Attrs { topmost: true, ..sized(crate::beforeupload::SIZE, crate::beforeupload::MIN) },
        Win::AfterUpload(_) => Attrs { activate: false, ..sized(crate::afterupload::SIZE, crate::afterupload::MIN) },
        Win::Confirm => Attrs { topmost: true, taskbar: false, ..fixed(crate::uploadconfirm::WIDTH, crate::uploadconfirm::height()) },
        Win::FileExist => Attrs { topmost: true, ..fixed(crate::fileexist::WIDTH, crate::fileexist::height()) },
        // Borderless; sized and placed from the settings when it opens (app/uploads.rs).
        Win::DragDrop => Attrs { topmost: true, taskbar: false, ..fixed(150.0, 150.0) },
    }
}

/// The upload commands of menus and hotkeys (ShareX's UploadManager entry points).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpCmd {
    /// Send this kind of upload to the custom uploader with this name (the Destinations menu).
    Choose(Type, String),
    /// UploadFolder: every file under a folder.
    Folder,
    /// The main window's clipboard upload: the content viewer when ShowClipboardContentViewer.
    ClipboardMain,
    /// ClipboardUploadWithContentViewer.
    ClipboardViewer,
    /// ShowTextUploadDialog.
    Text,
    /// UploadURL.
    Url,
    /// ShowShortenURLDialog.
    Shorten,
    /// OpenDropWindow.
    DragDrop,
}

/// What the windows ask of the app.
#[derive(Debug)]
#[allow(clippy::large_enum_variant)]
pub enum UpRequest {
    Close(Win),
    /// Move the window with the pointer (a press on the drop window).
    MoveWindow(Win),
    /// The window's content needs this client size (SizeToContent).
    Resize(Win, (f32, f32)),
    /// Upload these files (already confirmed when more than ten).
    UploadFiles(Vec<PathBuf>),
    /// A file whose actions have run (UseAfterCaptureTasksDuringFileUpload): upload it as it
    /// is now, with the type it had.
    UploadProcessed(PathBuf, crate::customuploaders::Type, bool),
    UploadText(String),
    UploadImage(Arc<Bitmap>),
    Shorten(String),
    /// Download this URL into the screenshots folder, then upload the file.
    DownloadUpload(String),
    CopyText(String),
    CopyImage(Arc<Bitmap>),
    Open(String),
    ShowInFolder(PathBuf),
    SaveSettings,
    /// Open Custom uploader settings (from Destination settings).
    OpenCustomUploaders,
    ImportUploaders,
    ExportUploader(usize),
    ExportAllUploaders,
    /// Test an uploader (by index) as this type, with this text for text uploaders.
    Test(Type, usize, Option<String>),
    /// A test finished: show its answer.
    TestDone(Box<Record>, Option<lx_core::upload::ResponseView>),
    /// A background step failed; tell the user.
    Notice(String),
    /// Windows were asked for again (another question took over a window): the loop turns.
    Refresh,
}

/// What the Multi upload window is confirming.
#[allow(clippy::large_enum_variant)]
enum Confirming {
    Files(Vec<PathBuf>),
    /// The large file warning of an upload thread's question.
    Upload(Pending),
}

/// What the Text upload window is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TextFor {
    Upload,
    /// The text of a Custom uploader test, for this uploader.
    Test(usize),
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TaskFlags {
    /// After capture task ShowBeforeUploadWindow.
    pub before_upload: bool,
    /// After upload task ShowAfterUploadWindow.
    pub after_upload: bool,
    /// AdvancedSettings.AutoCloseAfterUploadForm.
    pub auto_close: bool,
}

#[derive(Default)]
pub struct UploadWins {
    pub requests: Vec<UpRequest>,
    /// Windows to open (the app opens them on its next turn).
    pub open: Vec<Win>,
    pub custom: CustomUploadersWin,
    pub destinations: crate::destsettings::DestSettingsWin,
    confirm: Option<(crate::uploadconfirm::ConfirmWin, Confirming)>,
    text: Option<(crate::textupload::TextUploadWin, TextFor)>,
    response: Option<crate::responsewin::ResponseWin>,
    select: Option<(crate::parserselect::ParserSelectWin, Pending)>,
    shorten: Option<crate::shortenurl::UrlWin>,
    url_upload: Option<crate::shortenurl::UrlWin>,
    clipboard: Option<crate::clipupload::ClipUploadWin>,
    before: Option<(crate::beforeupload::BeforeUploadWin, Pending)>,
    after: HashMap<u64, crate::afterupload::AfterUploadWin>,
    file_exist: Option<(crate::fileexist::FileExistWin, Pending)>,
    pub drop: Option<crate::dragdrop::DropWin>,
    /// Files dropped on the drop window, uploaded together once the drop has arrived.
    pub dropped: Vec<PathBuf>,
    /// The client size each window last asked for.
    sizes: HashMap<Win, (f32, f32)>,
    /// Questions waiting their turn: one is shown at a time.
    asks: VecDeque<Pending>,
    /// The flags of each upload's task, by its capture number.
    tasks: HashMap<u64, TaskFlags>,
    /// The latest uploads' whole answers, newest last.
    records: VecDeque<Record>,
    /// The file each upload of a file sent.
    paths: HashMap<u64, PathBuf>,
    /// Files waiting for an open Large file or Multi upload question.
    waiting_files: VecDeque<Vec<PathBuf>>,
    /// Uploads that shortened a URL: their link is the shortened URL.
    shortens: std::collections::HashSet<u64>,
}

impl UploadWins {
    pub fn title(&self, w: Win) -> String {
        match w {
            Win::Destinations => "LawyerX - Destination settings".into(),
            Win::TextUpload => "LawyerX - Text upload".into(),
            Win::Response => "LawyerX - Response".into(),
            Win::Select => "LawyerX - Select".into(),
            Win::ShortenUrl => crate::shortenurl::Kind::Shorten.title().into(),
            Win::UrlUpload => crate::shortenurl::Kind::Upload.title().into(),
            Win::Clipboard => "LawyerX - Clipboard upload".into(),
            Win::BeforeUpload => "LawyerX - Before upload".into(),
            Win::AfterUpload(seq) => self.after.get(&seq).map(|a| a.title()).unwrap_or_else(|| "LawyerX - After upload".into()),
            Win::Confirm => self.confirm.as_ref().map(|(c, _)| c.kind.title()).unwrap_or("LawyerX").to_string(),
            Win::FileExist => "LawyerX - How should the file be saved?".into(),
            Win::DragDrop => "LawyerX - Drag and drop upload".into(),
        }
    }

    /// The window has something to show (an empty one is never opened).
    pub fn has(&self, w: Win) -> bool {
        match w {
            Win::Destinations => true,
            Win::TextUpload => self.text.is_some(),
            Win::Response => self.response.is_some(),
            Win::Select => self.select.is_some(),
            Win::ShortenUrl => self.shorten.is_some(),
            Win::UrlUpload => self.url_upload.is_some(),
            Win::Clipboard => self.clipboard.is_some(),
            Win::BeforeUpload => self.before.is_some(),
            Win::AfterUpload(seq) => self.after.contains_key(&seq),
            Win::Confirm => self.confirm.is_some(),
            Win::FileExist => self.file_exist.is_some(),
            Win::DragDrop => self.drop.is_some(),
        }
    }

    fn show_window(&mut self, w: Win) {
        if !self.open.contains(&w) {
            self.open.push(w);
        }
    }

    // ---- Opening ----

    /// Text upload: `content` given, else the clipboard's text.
    pub fn open_text(&mut self, content: Option<String>) {
        self.text = Some((crate::textupload::TextUploadWin::new(content), TextFor::Upload));
        self.show_window(Win::TextUpload);
    }

    /// Shorten URL or URL upload; `clipboard` fills the box when it is a URL.
    pub fn open_url(&mut self, shorten: bool, clipboard: Option<String>) {
        let initial = clipboard.filter(|t| crate::shortenurl::is_valid_url(t)).map(|t| t.trim().to_string());
        if shorten {
            self.shorten = Some(crate::shortenurl::UrlWin::new(crate::shortenurl::Kind::Shorten, initial));
            self.show_window(Win::ShortenUrl);
        } else {
            self.url_upload = Some(crate::urlupload::window(initial));
            self.show_window(Win::UrlUpload);
        }
    }

    /// The clipboard content viewer (one at a time, CBI:37-57).
    pub fn open_clipboard(&mut self, content: crate::clipupload::Content, dont_show_box: bool) {
        if self.clipboard.is_none() {
            self.clipboard = Some(crate::clipupload::ClipUploadWin::new(content, dont_show_box));
        }
        self.show_window(Win::Clipboard);
    }

    /// The drag and drop window (one at a time, DDI:37-57).
    pub fn open_drop(&mut self, s: &Settings) {
        if self.drop.is_none() {
            self.drop = Some(crate::dragdrop::DropWin::new(crate::dragdrop::DropSettings::of(s.app_doc())));
        }
        self.show_window(Win::DragDrop);
    }

    /// The Response window: a new result replaces the one shown.
    pub fn open_response(&mut self, r: Record) {
        match &mut self.response {
            Some(w) => w.update(r),
            None => self.response = Some(crate::responsewin::ResponseWin::new(r)),
        }
        self.show_window(Win::Response);
    }

    pub fn open_after_upload(&mut self, r: Record, preview: Option<Arc<Bitmap>>, s: &Settings) {
        let custom: Vec<(String, String)> = s
            .app_doc()
            .get("ClipboardContentFormats")
            .and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|f| Some((f.get("Description")?.as_str()?.to_string(), f.get("Format")?.as_str()?.to_string()))).collect())
            .unwrap_or_default();
        let seq = r.seq;
        let auto_close = self.task(seq, s).auto_close;
        self.after.insert(seq, crate::afterupload::AfterUploadWin::new(r, &custom, preview, auto_close));
        self.show_window(Win::AfterUpload(seq));
    }

    // ---- Tasks and records ----

    /// The flags of the task with this number (from the task that made it, else the defaults).
    pub fn note_task(&mut self, seq: u64, flags: TaskFlags) {
        if self.tasks.len() > 200 {
            self.tasks.clear();
        }
        self.tasks.insert(seq, flags);
    }

    pub fn task(&self, seq: u64, s: &Settings) -> TaskFlags {
        self.tasks.get(&seq).copied().unwrap_or_else(|| flags_of(s))
    }

    pub fn note_path(&mut self, seq: u64, path: PathBuf) {
        if self.paths.len() > 200 {
            self.paths.clear();
        }
        self.paths.insert(seq, path);
    }

    pub fn path_of(&self, seq: u64) -> Option<PathBuf> {
        self.paths.get(&seq).cloned()
    }

    pub fn note_shorten(&mut self, seq: u64) {
        self.shortens.insert(seq);
    }

    /// An upload's answer arrived; the last 50 are kept.
    pub fn record(&mut self, mut r: Record) {
        if self.shortens.remove(&r.seq) {
            r.shortened_url = std::mem::take(&mut r.url);
        }
        if r.file_path.is_none() {
            r.file_path = self.paths.get(&r.seq).cloned();
        }
        if self.records.len() >= 50 {
            self.records.pop_front();
        }
        self.records.push_back(r);
    }

    pub fn record_of(&self, seq: u64) -> Option<&Record> {
        self.records.iter().rev().find(|r| r.seq == seq)
    }

    /// Files to upload: asked first when there are more than ten (UploadManager.cs:66-92).
    pub fn upload_files(&mut self, files: Vec<PathBuf>, s: &Settings) {
        // A folder is every file in it (UploadManager.UploadFile(string), UploadManager.cs:56-63).
        let mut expanded = Vec::new();
        for f in files {
            if f.is_dir() {
                collect_files(&f, &mut expanded);
            } else {
                expanded.push(f);
            }
        }
        let files = expanded;
        if files.is_empty() {
            return;
        }
        if crate::uploadconfirm::needs_multi_confirm(files.len(), s.app_doc().bool("ShowMultiUploadWarning")) {
            if self.confirm.is_some() {
                // The other question is open: these wait for it.
                self.waiting_files.push_back(files);
                return;
            }
            let n = files.len();
            self.confirm = Some((crate::uploadconfirm::ConfirmWin::new(crate::uploadconfirm::Kind::Multi(n)), Confirming::Files(files)));
            self.show_window(Win::Confirm);
        } else {
            self.requests.push(UpRequest::UploadFiles(files));
        }
    }

    // ---- Questions from worker threads ----

    /// A question from a worker thread. Shown now, or after the one being answered.
    pub fn ask(&mut self, p: Pending, s: &Settings) {
        self.asks.push_back(p);
        self.next_ask(s);
    }

    fn asking(&self) -> bool {
        matches!(self.confirm, Some((_, Confirming::Upload(_)))) || self.before.is_some() || self.file_exist.is_some() || self.select.is_some()
    }

    fn next_ask(&mut self, s: &Settings) {
        while !self.asking() {
            let Some(mut p) = self.asks.pop_front() else { return };
            match &p.ask {
                Ask::Upload(u) => {
                    let app = s.app_doc();
                    if crate::prompt::is_large(u.bytes.len() as u64, app.num("ShowLargeFileSizeWarning") as i64, app.bool("BinaryUnits")) {
                        if self.confirm.is_some() {
                            // The Multi upload question is open: this one waits for it.
                            self.asks.push_front(p);
                            return;
                        }
                        self.confirm = Some((crate::uploadconfirm::ConfirmWin::new(crate::uploadconfirm::Kind::LargeFile), Confirming::Upload(p)));
                        self.show_window(Win::Confirm);
                        return;
                    }
                    self.before_or_go(p, s);
                }
                Ask::FileExist(path) => {
                    self.file_exist = Some((crate::fileexist::FileExistWin::new(path.clone()), p));
                    self.show_window(Win::FileExist);
                }
                Ask::Select(t) => {
                    let w = crate::parserselect::ParserSelectWin::new(t.clone());
                    if w.texts.is_empty() {
                        p.answer(Answer::Text(String::new()));
                        continue;
                    }
                    self.select = Some((w, p));
                    self.show_window(Win::Select);
                }
                // The app shows these in its common dialogs (App::on_ask); dropped, they answer
                // as their window closing.
                Ask::Input { .. } | Ask::Output { .. } => {}
            }
        }
    }

    /// After the large file check: Before upload when the task asks for it, else go.
    fn before_or_go(&mut self, mut p: Pending, s: &Settings) {
        let Ask::Upload(u) = &p.ask else { return };
        if !self.task(u.seq, s).before_upload {
            let dest = u.dest.clone();
            p.answer(Answer::Upload(Some(dest)));
            return;
        }
        let choices = choices(u.kind, &u.dest, s);
        let preview = (u.kind == DataKind::Image).then(|| lx_core::encode::decode_png(&u.bytes).ok()).flatten().map(Arc::new);
        self.before = Some((crate::beforeupload::BeforeUploadWin::new(u.name.clone(), choices, preview), p));
        self.show_window(Win::BeforeUpload);
    }

    // ---- Drawing ----

    pub fn show(&mut self, w: Win, ui: &mut egui::Ui, s: &mut Settings, dark: bool) {
        let sx = Sx::of(dark);
        let blank = |ui: &mut egui::Ui| {
            ui.painter().rect_filled(ui.max_rect(), 0.0, sx.bg_main);
        };
        match w {
            Win::Destinations => {
                if self.destinations.show(ui, s, dark) {
                    self.requests.push(UpRequest::SaveSettings);
                }
                if std::mem::take(&mut self.destinations.open_custom) {
                    self.requests.push(UpRequest::OpenCustomUploaders);
                }
                if std::mem::take(&mut self.destinations.close) {
                    self.requests.push(UpRequest::Close(w));
                }
            }
            Win::Confirm => {
                let Some((c, _)) = self.confirm.as_mut() else { return blank(ui) };
                if let Some(a) = c.show(ui, &sx) {
                    self.confirmed(a, s);
                    self.done_with(Win::Confirm);
                }
            }
            Win::TextUpload => {
                let Some((t, for_)) = self.text.as_mut() else { return blank(ui) };
                if let Some(out) = t.show(ui, &sx) {
                    let for_ = *for_;
                    self.text = None;
                    match (out, for_) {
                        (Some(text), TextFor::Upload) if !text.is_empty() => self.requests.push(UpRequest::UploadText(text)),
                        (Some(text), TextFor::Test(i)) if !text.is_empty() => self.requests.push(UpRequest::Test(Type::Text, i, Some(text))),
                        (_, TextFor::Test(_)) => self.custom.status = "Test cancelled.".into(),
                        _ => {}
                    }
                    self.requests.push(UpRequest::Close(Win::TextUpload));
                }
            }
            Win::Response => {
                let Some(r) = self.response.as_mut() else { return blank(ui) };
                for a in r.show(ui, &sx) {
                    self.requests.push(match a {
                        crate::responsewin::Action::Copy(t) => UpRequest::CopyText(t),
                        crate::responsewin::Action::Open(u) => UpRequest::Open(u),
                    });
                }
            }
            Win::Select => {
                let Some((sel, _)) = self.select.as_ref() else { return blank(ui) };
                let size = crate::parserselect::size(sel.texts.len(), sel.button_w(ui.painter()));
                self.resize(w, size);
                let Some((sel, _)) = self.select.as_mut() else { return };
                if let Some(t) = sel.show(ui, &sx) {
                    if let Some((_, mut p)) = self.select.take() {
                        p.answer(Answer::Text(t));
                    }
                    self.next_ask(s);
                    self.done_with(Win::Select);
                }
            }
            Win::ShortenUrl | Win::UrlUpload => {
                let shorten = w == Win::ShortenUrl;
                let slot = if shorten { &mut self.shorten } else { &mut self.url_upload };
                let Some(u) = slot.as_mut() else { return blank(ui) };
                let out = u.show(ui, &sx);
                let size = (crate::shortenurl::WIDTH, crate::shortenurl::height(u.invalid()));
                if let Some(out) = out {
                    *slot = None;
                    if let Some(url) = out {
                        self.requests.push(if shorten { UpRequest::Shorten(url) } else { UpRequest::DownloadUpload(url) });
                    }
                    self.requests.push(UpRequest::Close(w));
                } else {
                    self.resize(w, size);
                }
            }
            Win::Clipboard => {
                let Some(c) = self.clipboard.as_mut() else { return blank(ui) };
                if let Some(go) = c.show(ui, &sx) {
                    if c.show_dont_show_again && c.dont_show_again {
                        s.app_mut().set("ShowClipboardContentViewer", false);
                        self.requests.push(UpRequest::SaveSettings);
                    }
                    if go {
                        match c.content.clone() {
                            crate::clipupload::Content::Image(b) => self.requests.push(UpRequest::UploadImage(b)),
                            crate::clipupload::Content::Text(t) => self.requests.push(UpRequest::UploadText(t)),
                            crate::clipupload::Content::Files(f) => self.upload_files(f, s),
                            crate::clipupload::Content::Empty => {}
                        }
                    }
                    self.clipboard = None;
                    self.requests.push(UpRequest::Close(Win::Clipboard));
                }
            }
            Win::BeforeUpload => {
                let Some((b, _)) = self.before.as_mut() else { return blank(ui) };
                if let Some(dest) = b.show(ui, &sx) {
                    if let Some((_, mut p)) = self.before.take() {
                        p.answer(Answer::Upload(dest));
                    }
                    self.next_ask(s);
                    self.done_with(Win::BeforeUpload);
                }
            }
            Win::AfterUpload(seq) => {
                let Some(a) = self.after.get_mut(&seq) else { return blank(ui) };
                for action in a.show(ui, &sx) {
                    use crate::afterupload::Action as A;
                    self.requests.push(match action {
                        A::CopyText(t) => UpRequest::CopyText(t),
                        A::CopyImage(b) => UpRequest::CopyImage(b),
                        A::Open(u) => UpRequest::Open(u),
                        A::ShowInFolder(p) => UpRequest::ShowInFolder(p),
                        A::Close => UpRequest::Close(w),
                    });
                }
            }
            Win::DragDrop => {
                let Some(d) = self.drop.as_mut() else { return blank(ui) };
                match d.show(ui, &sx) {
                    Some(crate::dragdrop::Action::Move) => self.requests.push(UpRequest::MoveWindow(w)),
                    Some(crate::dragdrop::Action::Close) => self.requests.push(UpRequest::Close(w)),
                    None => {}
                }
            }
            Win::FileExist => {
                let Some((f, _)) = self.file_exist.as_mut() else { return blank(ui) };
                if let Some(path) = f.show(ui, &sx) {
                    if let Some((_, mut p)) = self.file_exist.take() {
                        p.answer(Answer::Path(path));
                    }
                    self.next_ask(s);
                    self.done_with(Win::FileExist);
                }
            }
        }
    }

    /// The Custom uploader settings window (Dialog::CustomUploaders).
    pub fn show_custom(&mut self, ui: &mut egui::Ui, s: &mut Settings, dark: bool) {
        self.custom.show(ui, s, dark);
        for r in std::mem::take(&mut self.custom.requests) {
            use customuploaders::CuRequest as C;
            match r {
                C::Import => self.requests.push(UpRequest::ImportUploaders),
                C::Export(i) => self.requests.push(UpRequest::ExportUploader(i)),
                C::ExportAll => self.requests.push(UpRequest::ExportAllUploaders),
                C::OpenUrl(u) => self.requests.push(UpRequest::Open(u)),
                C::SaveSettings => self.requests.push(UpRequest::SaveSettings),
                C::Test(Type::Text, i) => {
                    // CUS.cs:180-184: the text is asked for first.
                    self.text = Some((crate::textupload::TextUploadWin::new(Some("ShareX text upload test".into())), TextFor::Test(i)));
                    self.show_window(Win::TextUpload);
                }
                C::Test(t, i) => self.requests.push(UpRequest::Test(t, i, None)),
            }
        }
    }

    /// A question window was answered: it closes, unless the next question took its place
    /// (then the open window shows that one; closing it would answer it unseen).
    fn done_with(&mut self, w: Win) {
        let taken = match w {
            Win::Confirm => self.confirm.is_some(),
            Win::Select => self.select.is_some(),
            Win::BeforeUpload => self.before.is_some(),
            Win::FileExist => self.file_exist.is_some(),
            _ => false,
        };
        if taken {
            // The open window shows the next question: retitled and redrawn on the loop's turn.
            self.requests.push(UpRequest::Refresh);
        } else {
            self.requests.push(UpRequest::Close(w));
        }
    }

    fn resize(&mut self, w: Win, size: (f32, f32)) {
        if self.sizes.get(&w) != Some(&size) {
            self.sizes.insert(w, size);
            self.requests.push(UpRequest::Resize(w, size));
        }
    }

    fn confirmed(&mut self, a: crate::uploadconfirm::Answer, s: &mut Settings) {
        let Some((_, what)) = self.confirm.take() else { return };
        match what {
            Confirming::Files(files) => {
                if a.dont_show_again {
                    s.app_mut().set("ShowMultiUploadWarning", false);
                    self.requests.push(UpRequest::SaveSettings);
                }
                if a.go {
                    self.requests.push(UpRequest::UploadFiles(files));
                }
            }
            Confirming::Upload(mut p) => {
                if a.dont_show_again {
                    s.app_mut().set("ShowLargeFileSizeWarning", 0);
                    self.requests.push(UpRequest::SaveSettings);
                }
                if a.go {
                    self.before_or_go(p, s);
                } else {
                    p.answer(Answer::Upload(None));
                }
            }
        }
        self.next_ask(s);
        while self.confirm.is_none() {
            let Some(files) = self.waiting_files.pop_front() else { break };
            self.upload_files(files, s);
        }
    }

    /// The window closed (its title bar, or after a button): unanswered questions get the
    /// "closed" answer (spec 0.5).
    pub fn closed(&mut self, w: Win, s: &mut Settings) {
        self.sizes.remove(&w);
        // A takeover may have asked for this window again; it is gone now (next_ask asks anew).
        self.open.retain(|x| *x != w);
        match w {
            Win::Confirm => {
                if let Some((c, _)) = &self.confirm {
                    let a = c.closed();
                    self.confirmed(a, s);
                }
            }
            Win::Select => {
                if let Some((sel, mut p)) = self.select.take() {
                    p.answer(Answer::Text(sel.closed()));
                }
            }
            Win::BeforeUpload => {
                if let Some((_, mut p)) = self.before.take() {
                    p.answer(Answer::Upload(None));
                }
            }
            Win::FileExist => {
                if let Some((f, mut p)) = self.file_exist.take() {
                    p.answer(Answer::Path(Some(f.path.clone())));
                }
            }
            Win::TextUpload => {
                if let Some((_, TextFor::Test(_))) = self.text.take() {
                    self.custom.status = "Test cancelled.".into();
                }
            }
            Win::Response => self.response = None,
            Win::ShortenUrl => self.shorten = None,
            Win::UrlUpload => self.url_upload = None,
            Win::Clipboard => {
                // The tick counts however the window closes (ClipboardUploadWindowIntegration.cs:49-53).
                if let Some(c) = self.clipboard.take() {
                    if c.show_dont_show_again && c.dont_show_again {
                        s.app_mut().set("ShowClipboardContentViewer", false);
                        self.requests.push(UpRequest::SaveSettings);
                    }
                }
            }
            Win::AfterUpload(seq) => {
                self.after.remove(&seq);
            }
            Win::Destinations => self.destinations = Default::default(),
            Win::DragDrop => self.drop = None,
        }
        self.next_ask(s);
    }
}

/// The destinations Before upload offers (BU.cs:94-198), LawyerX's custom uploaders: the task's
/// own first, then the file uploader for images and text.
pub fn choices(kind: DataKind, own: &Destination, s: &Settings) -> Vec<crate::beforeupload::Choice> {
    let choice = |d: &Destination| crate::beforeupload::Choice { label: crate::beforeupload::label(d), dest: d.clone() };
    let file = customuploaders::destination_for(s, Type::File);
    match kind {
        DataKind::Image | DataKind::Text => {
            let mut v = vec![choice(own)];
            if let Some(f) = file.filter(|f| f.name != own.name) {
                v.push(choice(f));
            }
            v
        }
        DataKind::File => vec![choice(own)],
    }
}

/// Every file under `dir` (Directory.GetFiles with AllDirectories). Links to folders are not
/// followed, so a junction loop cannot recurse forever.
pub fn collect_files(dir: &std::path::Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = entries.flatten().filter_map(|e| Some((e.path(), e.file_type().ok()?))).collect();
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    for (p, t) in entries {
        if t.is_dir() && !t.is_symlink() {
            collect_files(&p, out);
        } else if p.is_file() {
            out.push(p);
        }
    }
}

/// The default task's flags.
pub fn flags_of(s: &Settings) -> TaskFlags {
    let doc = s.task_doc();
    TaskFlags {
        before_upload: doc.flags("AfterCaptureJob").contains(&"ShowBeforeUploadWindow"),
        after_upload: doc.flags("AfterUploadJob").contains(&"ShowAfterUploadWindow"),
        auto_close: doc.bool("AdvancedSettings.AutoCloseAfterUploadForm"),
    }
}

/// On the upload thread: the questions before an upload (WorkerTask.DoUploadJob). `None`
/// cancels it.
pub fn before_upload(seq: u64, name: &str, bytes: &Arc<Vec<u8>>, dest: Destination) -> Option<Destination> {
    let ask = Ask::Upload(crate::prompt::UploadAsk { seq, name: name.to_string(), bytes: bytes.clone(), kind: DataKind::of_name(name), dest: dest.clone() });
    match crate::prompt::ask(ask) {
        Some(Answer::Upload(d)) => d,
        // No UI to ask.
        _ => Some(dest),
    }
}

/// How uploads are evaluated: local time for name tokens, `{select:}` asked in Parser select,
/// `{inputbox}` and `{outputbox}` in the input and output boxes.
pub fn upload_options() -> lx_core::upload::UploadOptions {
    use lx_core::upload::Question;
    let chooser: lx_core::upload::Chooser = Arc::new(|q: Question<'_>| {
        let ask = match q {
            Question::Select(options) => Ask::Select(options.to_vec()),
            Question::Input { title, text } => Ask::Input { title: title.into(), text: text.into() },
            Question::Output { title, text } => Ask::Output { title: title.into(), text: text.into() },
        };
        match crate::prompt::ask(ask) {
            Some(Answer::Text(t)) => Some(t),
            _ => None,
        }
    });
    lx_core::upload::UploadOptions { utc_offset_seconds: crate::clock::Local::now().offset_secs(), ask: Some(chooser), ..Default::default() }
}

/// One upload's whole answer, for the Response and After upload windows (ShareX's
/// UploadResult with its ResponseInfo).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Record {
    pub seq: u64,
    pub destination: String,
    pub file_name: String,
    /// The file it came from, when there is one (After upload's local formats and buttons).
    pub file_path: Option<PathBuf>,
    pub url: String,
    pub shortened_url: String,
    pub thumbnail_url: String,
    pub deletion_url: String,
    /// What went wrong, safe to show.
    pub error: Option<String>,
    pub status: Option<u16>,
    pub response_url: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl Record {
    pub fn of(seq: u64, destination: &str, file_name: &str, outcome: &Result<lx_core::upload::Uploaded, lx_core::upload::UploadError>) -> Record {
        use lx_core::upload::UploadError as E;
        let mut r = Record { seq, destination: destination.to_string(), file_name: file_name.to_string(), ..Default::default() };
        match outcome {
            Ok(u) => {
                r.url = u.url.clone();
                r.thumbnail_url = u.thumbnail_url.clone().unwrap_or_default();
                r.deletion_url = u.deletion_url.clone().unwrap_or_default();
                r.status = Some(u.status);
                r.response_url = u.response_url.clone();
                r.headers = u.headers.clone();
                r.body = u.body.clone();
            }
            Err(e) => {
                r.error = Some(e.to_string());
                if let E::Status { status, body, .. } | E::NoUrl { status, body } = e {
                    r.status = Some(*status);
                    r.body = body.clone();
                }
            }
        }
        r
    }

    pub fn is_error(&self) -> bool {
        self.error.is_some()
    }
}

/// On a worker thread: a Custom uploader test (CUVM:427-476). Image and file uploaders send
/// LawyerX's logo as Test.png, text uploaders the text as Test.txt, shorteners and sharing
/// services ShareX's site.
pub fn run_test(t: Type, dest: &Destination, text: Option<&str>) -> (Record, Option<lx_core::upload::ResponseView>) {
    let logo;
    let (name, mime, bytes, input): (&str, &str, &[u8], Option<String>) = match t {
        Type::Image | Type::File => {
            let px = 256;
            let bmp = Bitmap::from_rgba(px, px, crate::logo::rgba(px)).unwrap_or_else(|| Bitmap::filled(px, px, [0, 0, 0, 0]));
            logo = lx_core::encode::png_bytes(&bmp, lx_core::encode::PngEffort::Fast).unwrap_or_default();
            ("Test.png", "image/png", &logo, None)
        }
        Type::Text => ("Test.txt", "text/plain; charset=utf-8", text.unwrap_or("").as_bytes(), None),
        Type::Shortener | Type::Sharing => ("", "text/plain", b"", Some("https://getsharex.com".to_string())),
    };
    let file = lx_core::upload::File { name, mime, bytes };
    let mut options = upload_options();
    options.input = input;
    let outcome = lx_core::upload::upload_with(dest, &file, std::time::Duration::from_secs(60), &options);
    let mut r = Record::of(0, &dest.name, name, &outcome);
    if matches!(t, Type::Shortener) {
        r.shortened_url = std::mem::take(&mut r.url);
    }
    let view = (r.status.is_some()).then(|| lx_core::upload::ResponseView { status: r.status.unwrap_or(0), headers: r.headers.clone(), body: r.body.clone(), url: r.response_url.clone() });
    (r, view)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prompt::UploadAsk;

    fn pending(ask: Ask) -> (Pending, std::sync::mpsc::Receiver<Answer>) {
        Pending::for_test(ask)
    }

    fn upload_ask(n: usize, dest: &Destination) -> Ask {
        Ask::Upload(UploadAsk { seq: 1, name: "a.png".into(), bytes: Arc::new(vec![0; n]), kind: DataKind::Image, dest: dest.clone() })
    }

    #[test]
    fn windows_are_made_as_their_xaml_says() {
        // (window, resizable, topmost, in the taskbar, activated)
        let table = [
            (Win::Destinations, true, false, true, true),
            (Win::TextUpload, true, false, true, true),
            (Win::Response, true, false, true, true),
            (Win::Select, false, true, true, true),
            (Win::ShortenUrl, false, false, true, true),
            (Win::UrlUpload, false, false, true, true),
            (Win::Clipboard, true, false, true, true),
            (Win::BeforeUpload, true, true, true, true),
            (Win::AfterUpload(1), true, false, true, false),
            (Win::Confirm, false, true, false, true),
            (Win::FileExist, false, true, true, true),
            (Win::DragDrop, false, true, false, true),
        ];
        for (w, resizable, topmost, taskbar, activate) in table {
            let a = attrs(w);
            assert_eq!((a.resizable, a.topmost, a.taskbar, a.activate), (resizable, topmost, taskbar, activate), "{w:?}");
            assert!(a.min.0 <= a.size.0 && a.min.1 <= a.size.1, "{w:?}");
        }
        assert_eq!(attrs(Win::BeforeUpload).size, (900.0, 560.0));
        assert_eq!(attrs(Win::AfterUpload(1)).min, (760.0, 460.0));
        assert_eq!(attrs(Win::Response).size, (820.0, 600.0));
    }

    #[test]
    fn many_files_are_confirmed_first() {
        let mut s = Settings::default();
        let mut u = UploadWins::default();
        let files: Vec<PathBuf> = (0..11).map(|i| PathBuf::from(format!("{i}.png"))).collect();
        u.upload_files(files.clone(), &s);
        assert_eq!(u.open, vec![Win::Confirm]);
        assert!(u.requests.is_empty());
        u.confirmed(crate::uploadconfirm::Answer { go: true, dont_show_again: true }, &mut s);
        assert!(matches!(&u.requests[..], [UpRequest::SaveSettings, UpRequest::UploadFiles(f)] if f.len() == 11));
        assert!(!s.app_doc().bool("ShowMultiUploadWarning"), "the check box turns the question off");
        let mut few = UploadWins::default();
        few.upload_files(files[..3].to_vec(), &s);
        assert!(few.open.is_empty() && matches!(&few.requests[..], [UpRequest::UploadFiles(_)]));
    }

    #[test]
    fn a_large_upload_waits_for_the_warning() {
        let mut s = Settings::default();
        s.app_mut().set("ShowLargeFileSizeWarning", 1);
        let mut u = UploadWins::default();
        let dest = Destination { name: "Host".into(), ..Default::default() };
        let (small, small_rx) = pending(upload_ask(10, &dest));
        u.ask(small, &s);
        assert_eq!(small_rx.recv().unwrap(), Answer::Upload(Some(dest.clone())), "small: straight on");
        let (big, big_rx) = pending(upload_ask(1_000_001, &dest));
        let (next, next_rx) = pending(upload_ask(10, &dest));
        u.ask(big, &s);
        u.ask(next, &s);
        assert_eq!(u.open, vec![Win::Confirm]);
        assert!(next_rx.try_recv().is_err(), "the next one waits its turn");
        u.closed(Win::Confirm, &mut s);
        assert_eq!(big_rx.recv().unwrap(), Answer::Upload(None), "closing the warning cancels");
        assert_eq!(next_rx.recv().unwrap(), Answer::Upload(Some(dest)));
    }

    #[test]
    fn a_large_upload_waits_for_an_open_multi_upload_question() {
        let mut s = Settings::default();
        s.app_mut().set("ShowLargeFileSizeWarning", 1);
        let mut u = UploadWins::default();
        u.upload_files((0..11).map(|i| PathBuf::from(format!("{i}.png"))).collect(), &s);
        let dest = Destination { name: "Host".into(), ..Default::default() };
        let (big, rx) = pending(upload_ask(2_000_000, &dest));
        u.ask(big, &s);
        assert!(rx.try_recv().is_err(), "not waved through while the other question is open");
        u.confirmed(crate::uploadconfirm::Answer { go: false, dont_show_again: false }, &mut s);
        assert!(matches!(u.confirm, Some((ref c, Confirming::Upload(_))) if c.kind == crate::uploadconfirm::Kind::LargeFile));
        u.closed(Win::Confirm, &mut s);
        assert_eq!(rx.recv().unwrap(), Answer::Upload(None));
    }

    #[test]
    fn the_next_question_of_a_kind_takes_over_the_open_window() {
        let mut s = Settings::default();
        let mut u = UploadWins::default();
        let (p, rx) = pending(Ask::FileExist(PathBuf::from(r"C:.png")));
        let (q, qrx) = pending(Ask::FileExist(PathBuf::from(r"C:.png")));
        u.ask(p, &s);
        u.ask(q, &s);
        // As the "Use unique name" button does.
        let (_, mut first) = u.file_exist.take().unwrap();
        first.answer(Answer::Path(Some(PathBuf::from(r"C: (2).png"))));
        u.next_ask(&s);
        u.done_with(Win::FileExist);
        assert_eq!(rx.recv().unwrap(), Answer::Path(Some(PathBuf::from(r"C: (2).png"))));
        assert!(u.requests.iter().all(|r| !matches!(r, UpRequest::Close(_))), "the window stays for the second question");
        assert!(qrx.try_recv().is_err(), "the second is shown, not answered");
        assert_eq!(u.file_exist.as_ref().unwrap().0.path, PathBuf::from(r"C:.png"));
        u.closed(Win::FileExist, &mut s);
        assert_eq!(qrx.recv().unwrap(), Answer::Path(Some(PathBuf::from(r"C:.png"))));
    }

    #[test]
    fn many_files_wait_for_an_open_large_file_warning() {
        let mut s = Settings::default();
        s.app_mut().set("ShowLargeFileSizeWarning", 1);
        let mut u = UploadWins::default();
        let dest = Destination::default();
        let (big, _rx) = pending(upload_ask(2_000_000, &dest));
        u.ask(big, &s);
        u.upload_files((0..12).map(|i| PathBuf::from(format!("{i}.png"))).collect(), &s);
        assert!(u.requests.is_empty(), "not uploaded unasked");
        u.confirmed(crate::uploadconfirm::Answer { go: false, dont_show_again: false }, &mut s);
        assert!(matches!(u.confirm, Some((ref c, Confirming::Files(_))) if c.kind == crate::uploadconfirm::Kind::Multi(12)));
    }

    #[test]
    fn before_upload_is_asked_when_the_task_says_so() {
        let mut s = Settings::default();
        let image = Destination { name: "Img".into(), url: "https://i.org".into(), ..Default::default() };
        let file = Destination { name: "Files".into(), url: "https://f.org".into(), ..Default::default() };
        s.destinations = vec![image.clone(), file.clone()];
        s.upload_to = Some("Img".into());
        s.custom_selected.file = Some("Files".into());
        let mut u = UploadWins::default();
        u.note_task(1, TaskFlags { before_upload: true, ..Default::default() });
        let (p, rx) = pending(upload_ask(10, &image));
        u.ask(p, &s);
        assert_eq!(u.open, vec![Win::BeforeUpload]);
        let labels: Vec<String> = u.before.as_ref().unwrap().0.choices.iter().map(|c| c.label.clone()).collect();
        assert_eq!(labels, ["Custom [Img]", "Custom [Files]"]);
        u.closed(Win::BeforeUpload, &mut s);
        assert_eq!(rx.recv().unwrap(), Answer::Upload(None), "closing Before upload cancels the upload");
    }

    #[test]
    fn file_exist_and_select_answer_their_closed_defaults() {
        let mut s = Settings::default();
        let mut u = UploadWins::default();
        let (p, rx) = pending(Ask::FileExist(PathBuf::from(r"C:\a.png")));
        let (q, qrx) = pending(Ask::Select(vec!["one".into(), "two".into()]));
        u.ask(p, &s);
        u.ask(q, &s);
        assert_eq!(u.open, vec![Win::FileExist]);
        u.closed(Win::FileExist, &mut s);
        assert_eq!(rx.recv().unwrap(), Answer::Path(Some(PathBuf::from(r"C:\a.png"))), "the title bar overwrites");
        assert_eq!(u.open, vec![Win::Select], "then the next question; the closed window is not reopened");
        u.closed(Win::Select, &mut s);
        assert_eq!(qrx.recv().unwrap(), Answer::Text("one".into()));
    }

    #[test]
    fn a_test_against_a_local_server() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut c, _) = listener.accept().unwrap();
            let mut buf = vec![0u8; 65536];
            let mut got = Vec::new();
            // Read until the body (the text) has arrived.
            while !String::from_utf8_lossy(&got).contains("hello test") {
                let n = c.read(&mut buf).unwrap();
                if n == 0 {
                    break;
                }
                got.extend_from_slice(&buf[..n]);
            }
            let body = "{\"url\":\"https://paste.example/abc\"}";
            let head = format!("HTTP/1.1 200 OK|Content-Type: application/json|Content-Length: {}|Connection: close||", body.len());
            c.write_all(head.replace('|', "\r\n").as_bytes()).unwrap();
            c.write_all(body.as_bytes()).unwrap();
        });
        let dest = Destination { name: "Paste".into(), url: format!("http://127.0.0.1:{port}/up"), body: lx_core::upload::Body::Multipart { file_field: "file".into() }, result_url: "{json:url}".into(), destination_types: vec!["TextUploader".into()], ..Default::default() };
        let (r, view) = run_test(Type::Text, &dest, Some("hello test"));
        server.join().unwrap();
        assert_eq!(r.url, "https://paste.example/abc");
        assert_eq!(r.status, Some(200));
        assert!(r.headers.iter().any(|(k, v)| k.eq_ignore_ascii_case("content-type") && v == "application/json"));
        assert_eq!(view.unwrap().body, "{\"url\":\"https://paste.example/abc\"}");
    }
}
