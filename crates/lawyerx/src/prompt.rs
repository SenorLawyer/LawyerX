//! Questions a worker thread waits on, as ShareX's upload windows are (spec section 0.5): the
//! large file warning and Before upload before each upload, File exist when a save would
//! replace a file, Parser select for `{select:a|b}`, and the input and output boxes for
//! `{inputbox}` and `{outputbox}`.
//!
//! The thread sends the question to the UI and blocks until it is answered. A question the UI
//! drops (its window closed without a button) answers with ShareX's "closed" result. With no UI
//! (tests, or before the app started) `ask` returns `None` and the caller goes on as if nobody
//! needed asking.

use lx_core::upload::Destination;
use std::path::PathBuf;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};

/// What kind of data an upload carries (ShareX's EDataType).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DataKind {
    Image,
    Text,
    File,
}

impl DataKind {
    /// From a file name, as TaskHelpers.FindDataType does with the default ImageExtensions and
    /// TextExtensions (FileHelpers.cs:42-44).
    pub fn of_name(name: &str) -> DataKind {
        let ext = std::path::Path::new(name).extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        match ext.as_str() {
            "jpg" | "jpeg" | "png" | "gif" | "bmp" | "ico" | "webp" => DataKind::Image,
            "txt" | "log" | "nfo" | "c" | "cpp" | "cc" | "cxx" | "h" | "hpp" | "hxx" | "cs" | "vb" | "html" | "htm" | "xhtml" | "xht" | "xml" | "css" | "js" | "php" | "bat" | "java" | "lua" | "py" | "pl" | "cfg" | "ini" | "dart" | "go" | "gohtml" => DataKind::Text,
            _ => DataKind::File,
        }
    }
}

/// An upload about to start (WorkerTask.DoUploadJob).
#[derive(Clone)]
pub struct UploadAsk {
    pub seq: u64,
    pub name: String,
    pub bytes: Arc<Vec<u8>>,
    pub kind: DataKind,
    pub dest: Destination,
}

// The destination carries credentials and the bytes can be large: neither is printed.
impl std::fmt::Debug for UploadAsk {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UploadAsk").field("seq", &self.seq).field("name", &self.name).field("bytes", &self.bytes.len()).field("kind", &self.kind).field("dest", &self.dest.name).finish()
    }
}

#[derive(Debug)]
#[allow(clippy::large_enum_variant)]
pub enum Ask {
    Upload(UploadAsk),
    /// Saving would replace this file.
    FileExist(PathBuf),
    /// `{select:...}`: pick one of these.
    Select(Vec<String>),
    /// `{inputbox:title|default}`: the text typed (CustomUploaderFunctionInputBox).
    Input { title: String, text: String },
    /// `{outputbox:title|text}`: shown until closed (CustomUploaderFunctionOutputBox).
    Output { title: String, text: String },
}

#[derive(Clone, Debug, PartialEq)]
#[allow(clippy::large_enum_variant)]
pub enum Answer {
    /// Upload there, or cancel.
    Upload(Option<Destination>),
    /// Save there, or do not save.
    Path(Option<PathBuf>),
    Text(String),
}

/// A question on its way to, or shown by, the UI.
#[derive(Debug)]
pub struct Pending {
    pub ask: Ask,
    reply: Option<mpsc::Sender<Answer>>,
}

impl Pending {
    pub fn answer(&mut self, a: Answer) {
        if let Some(tx) = self.reply.take() {
            let _ = tx.send(a);
        }
    }

    /// What closing the window without a button returns (spec 0.5).
    pub fn closed_answer(ask: &Ask) -> Answer {
        match ask {
            Ask::Upload(_) => Answer::Upload(None),
            Ask::FileExist(p) => Answer::Path(Some(p.clone())),
            Ask::Select(t) => Answer::Text(t.first().cloned().unwrap_or_default()),
            // InputBoxWindow.SubmittedText is null unless OK was pressed.
            Ask::Input { .. } | Ask::Output { .. } => Answer::Text(String::new()),
        }
    }

    /// A question and the end its answer arrives at, without a UI.
    #[cfg(test)]
    pub fn for_test(ask: Ask) -> (Pending, mpsc::Receiver<Answer>) {
        let (tx, rx) = mpsc::channel();
        (Pending { ask, reply: Some(tx) }, rx)
    }
}

impl Drop for Pending {
    /// Never answered (the app is closing, or no window could show it): as its window closing,
    /// except that a file is never replaced unasked.
    fn drop(&mut self) {
        let a = match &self.ask {
            Ask::FileExist(p) => Answer::Path(Some(crate::fileexist::unique_file_path(p))),
            other => Self::closed_answer(other),
        };
        self.answer(a);
    }
}

type Sink = Box<dyn Fn(Pending) -> Result<(), Pending> + Send + Sync>;

static SINK: Mutex<Option<Sink>> = Mutex::new(None);

/// Where questions go: the event loop, from App::new.
pub fn install(sink: impl Fn(Pending) -> Result<(), Pending> + Send + Sync + 'static) {
    *SINK.lock().unwrap_or_else(|e| e.into_inner()) = Some(Box::new(sink));
}

/// Asks and waits. `None` when there is no UI to ask.
pub fn ask(ask: Ask) -> Option<Answer> {
    let (tx, rx) = mpsc::channel();
    let pending = Pending { ask, reply: Some(tx) };
    {
        let sink = SINK.lock().unwrap_or_else(|e| e.into_inner());
        let send = sink.as_ref()?;
        if let Err(mut p) = send(pending) {
            // Nobody to show it: no answer, not the "closed" one.
            p.reply = None;
            return None;
        }
    }
    rx.recv().ok()
}

/// ShareX's large file test (WorkerTask.cs:373-376): the setting is in MB, or MiB with binary
/// units; 0 turns it off.
pub fn is_large(size: u64, threshold_mb: i64, binary_units: bool) -> bool {
    if threshold_mb <= 0 {
        return false;
    }
    let unit: u64 = if binary_units { 1024 * 1024 } else { 1000 * 1000 };
    size > threshold_mb as u64 * unit
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dropped_question_answers_as_its_window_closed() {
        let (tx, rx) = mpsc::channel();
        let free = std::env::temp_dir().join(format!("lx-prompt-free-{}.png", std::process::id()));
        drop(Pending { ask: Ask::FileExist(free.clone()), reply: Some(tx) });
        assert_eq!(rx.recv().unwrap(), Answer::Path(Some(free)), "a free name is kept; a taken one would get a unique name");
        let (tx, rx) = mpsc::channel();
        drop(Pending { ask: Ask::Select(vec!["one".into(), "two".into()]), reply: Some(tx) });
        assert_eq!(rx.recv().unwrap(), Answer::Text("one".into()));
        let (tx, rx) = mpsc::channel();
        let mut p = Pending { ask: Ask::Select(vec!["one".into(), "two".into()]), reply: Some(tx) };
        p.answer(Answer::Text("two".into()));
        drop(p);
        assert_eq!(rx.recv().unwrap(), Answer::Text("two".into()), "answered once");
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn large_files_follow_the_unit_setting() {
        assert!(!is_large(200_000_000, 0, false), "0 is off");
        assert!(is_large(100_000_001, 100, false));
        assert!(!is_large(100_000_001, 100, true), "100 MiB is 104,857,600 bytes");
        assert!(is_large(104_857_601, 100, true));
    }

    #[test]
    fn data_kind_comes_from_the_extension() {
        assert_eq!(DataKind::of_name("a.PNG"), DataKind::Image);
        assert_eq!(DataKind::of_name("notes.txt"), DataKind::Text);
        assert_eq!(DataKind::of_name("video.mp4"), DataKind::File);
        assert_eq!(DataKind::of_name("noext"), DataKind::File);
    }
}
