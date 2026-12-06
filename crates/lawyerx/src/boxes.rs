//! The common dialogs that carry their own data and can be open more than once: MessageBox,
//! InputBox, OutputBox, ErrorWindow (and the image viewer, colour picker and print windows).
//! Each open one is a window keyed by a number; the app draws it, and when it is answered the
//! answer goes back with what the asker wanted done with it (`Then`).
//!
//! ShareX shows these modally and waits; LawyerX's event loop cannot wait, so the follow-up is
//! data instead of code after the call. Spec: docs/port/common-dialogs-spec.md sections 0.2-0.3.

use crate::colorpicker::{ColorPicker, PickerOut, Rgba};
use crate::editor::Gpu;
use crate::errorwin::{ErrorAction, ErrorWin};
use crate::imageviewer::ImageViewer;
use crate::inputbox::InputBox;
use crate::msgbox::{self, Buttons, Icon, MsgBox};
use crate::outputbox::OutputBox;
use crate::printwin::{PrintOut, PrintPreview, PrintSettings, PrintWin};
use std::collections::HashMap;
use std::path::PathBuf;

/// A dialog to show, as asked for by a window or the app.
#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    Message { text: String, caption: String, buttons: Buttons, icon: Icon },
    /// InputBoxWindowIntegration.Show(title, inputText).
    Input { title: String, text: String },
    /// OutputBoxWindowIntegration.Show(text, title, scrollToEnd).
    Output { title: String, text: String, scroll_to_end: bool },
    /// The image viewer on this file, stepping through its folder.
    ViewImage(PathBuf),
    /// The image viewer on this list, starting at the index.
    ViewImages(Vec<PathBuf>, usize),
}

impl Ask {
    /// An OK message box.
    pub fn message(text: impl Into<String>, caption: impl Into<String>, icon: Icon) -> Self {
        Ask::Message { text: text.into(), caption: caption.into(), buttons: Buttons::Ok, icon }
    }
}

// One per window, a handful at a time: boxing the large ones would gain nothing.
#[allow(clippy::large_enum_variant)]
pub enum Kind {
    Message(MsgBox),
    Input(InputBox),
    Output(OutputBox),
    Error(ErrorWin),
    Viewer(ImageViewer),
    Color(ColorPicker),
    Print(PrintWin),
    PrintPreview(PrintPreview),
}

/// A common dialog a menu entry or hotkey task opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Common {
    /// TaskHelpers.OpenImageViewer: choose an image, then view it with its folder.
    ImageViewer,
    /// TaskHelpers.ShowColorPickerDialog.
    ColorPicker,
    /// Application settings > Print > "Image print settings...": the print options for a
    /// screenshot of the active screen, preview only.
    PrintSettings,
    /// Stats > Share: a picture of the Stats page through the after capture tasks.
    ShareStats,
    /// Display diagnostics: read the displays again; save the report.
    DiagnosticsRefresh,
    DiagnosticsSave,
}

/// What to do with the answer.
#[derive(Clone, Debug, PartialEq)]
pub enum Then {
    Nothing,
    /// TaskHelpers.ConfirmFileDelete: Yes moves this file to the Recycle Bin; the check box is
    /// "Don't remind me again".
    DeleteFile(PathBuf),
    /// Answer the worker thread's question with this number (custom uploaders' `{inputbox}`
    /// and `{outputbox}`, which wait for the window), kept in `Boxes::prompts`.
    Prompt(u64),
    /// Write the picked colour to this settings field ("A, R, G, B").
    SetColor(ColorTarget, String),
    /// Application settings > Reset settings...: Yes resets them.
    ResetSettings,
    /// The image editor's exit confirmation (its number): Yes saves and closes, No closes.
    EditorExit(u64),
    /// "Update is available": Yes downloads and installs it.
    InstallUpdate,
    /// "LawyerX was updated": Yes restarts it.
    RestartAfterUpdate,
}

/// Which settings a picked colour goes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorTarget {
    /// A hotkey row's task settings, or the defaults.
    Task(Option<usize>),
    App,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    /// A message box button, and whether its check box was ticked.
    Button(msgbox::Answer, bool),
    /// An input box: the text after OK, `None` after Cancel.
    Text(Option<String>),
    /// A colour picked for a setting (`None` after Cancel).
    Color(Option<crate::colorpicker::Rgba>),
    /// A window with nothing to answer was closed.
    Closed,
}

/// What the dialogs ask of the app.
#[derive(Clone, Debug, PartialEq)]
pub enum Out {
    Answered(Then, Answer),
    CopyText(String),
    OpenPath(String),
    Quit,
    /// The colour picker's recent colours changed (saved, and shared by every picker).
    RecentColors(Vec<Rgba>),
    /// ColorPickerOptions.RecentColorsSelected changed.
    RecentColorsSelected(bool),
    /// This colour picker wants a colour from the screen.
    PickScreenColor(u64),
    /// This colour picker wants the clipboard's text.
    ReadClipboard(u64),
    /// The print options changed.
    PrintSettings(PrintSettings),
    /// Show the print preview of this image.
    PrintPreview(std::sync::Arc<lx_core::Bitmap>, PrintSettings),
    /// Print this image, asked by this window (a preview closes once printed).
    Print(std::sync::Arc<lx_core::Bitmap>, PrintSettings, u64),
}

/// How a dialog's window is made.
#[derive(Clone, Debug, PartialEq)]
pub struct Spec {
    pub title: String,
    pub size: (f32, f32),
    pub min: (f32, f32),
    /// Largest size, where ShareX limits it (InputBox's 1000 x 120).
    pub max: Option<(f32, f32)>,
    pub resizable: bool,
    pub topmost: bool,
    /// Shown in the taskbar (ShareX's MessageBox has ShowInTaskbar="False").
    pub taskbar: bool,
    /// Borderless over the whole active screen (the image viewer).
    pub fullscreen: bool,
}

pub struct Entry {
    pub kind: Kind,
    pub then: Then,
    /// The window height last asked for (fitting to the content), in pixels.
    pub asked_h: Option<u32>,
}

#[derive(Default)]
pub struct Boxes {
    next: u64,
    pub open: HashMap<u64, Entry>,
    /// Waiting for a window.
    pub to_open: Vec<u64>,
    pub out: Vec<Out>,
    /// The colour picker waiting for a colour from the screen, and when to start picking
    /// (`None` once its screen colour picker is up).
    pub picking: Option<(u64, Option<std::time::Instant>)>,
    /// A capture for the "Print image" after capture task, waiting for the overlay to go.
    pub pending_print: Option<std::sync::Arc<lx_core::Bitmap>>,
    /// Worker-thread questions waiting on an input or output box, by `Then::Prompt` number.
    pub prompts: HashMap<u64, crate::prompt::Pending>,
}

impl Boxes {
    /// Queues a dialog; the app makes its window on its next turn. Returns its number.
    pub fn show(&mut self, kind: Kind, then: Then) -> u64 {
        self.next += 1;
        self.open.insert(self.next, Entry { kind, then, asked_h: None });
        self.to_open.push(self.next);
        self.next
    }

    /// Queues the dialog asked for; `None` when there is nothing to show (an image viewer
    /// for files that are not images).
    pub fn ask(&mut self, ask: Ask, then: Then) -> Option<u64> {
        let kind = match ask {
            Ask::Message { text, caption, buttons, icon } => Kind::Message(MsgBox::new(text, caption, buttons, icon)),
            Ask::Input { title, text } => Kind::Input(InputBox::new(title, Some(&text), None, None)),
            Ask::Output { title, text, scroll_to_end } => Kind::Output(OutputBox::new(text, title, scroll_to_end)),
            Ask::ViewImage(p) => Kind::Viewer(ImageViewer::file(&p)?),
            Ask::ViewImages(list, at) => Kind::Viewer(ImageViewer::files(&list, at)?),
        };
        Some(self.show(kind, then))
    }

    /// A worker thread's `{inputbox}` or `{outputbox}`: its window, answered when it closes.
    pub fn ask_prompt(&mut self, p: crate::prompt::Pending) {
        let ask = match &p.ask {
            crate::prompt::Ask::Input { title, text } => Ask::Input { title: title.clone(), text: text.clone() },
            crate::prompt::Ask::Output { title, text } => Ask::Output { title: title.clone(), text: text.clone(), scroll_to_end: false },
            // Not a box's question: dropping it answers as its window closing.
            _ => return,
        };
        let key = self.next + 1;
        if self.ask(ask, Then::Prompt(key)).is_some() {
            self.prompts.insert(key, p);
        }
    }

    /// The worker thread's answer: the input box's text (nothing after Cancel, as ShareX's
    /// null), or nothing once the output box closes.
    pub fn answer_prompt(&mut self, key: u64, answer: &Answer) {
        if let Some(mut p) = self.prompts.remove(&key) {
            let text = match answer {
                Answer::Text(t) => t.clone().unwrap_or_default(),
                _ => String::new(),
            };
            p.answer(crate::prompt::Answer::Text(text));
        }
    }

    /// The window to make. A message box starts at its smallest height and is fitted to its text
    /// after its first frame, before it shows.
    pub fn spec(&self, id: u64) -> Option<Spec> {
        let e = self.open.get(&id)?;
        let s = |title: String, size, min, max, resizable, topmost, taskbar| Spec { title, size, min, max, resizable, topmost, taskbar, fullscreen: false };
        Some(match &e.kind {
            Kind::Message(m) => {
                let h = 90.0 + msgbox::FOOTER_H;
                s(m.caption.clone(), (msgbox::WIDTH, h), (msgbox::WIDTH, h), None, false, false, false)
            }
            Kind::Input(b) => {
                let (w, h) = crate::inputbox::SIZE;
                s(b.window_title(), (w, h), (crate::inputbox::MIN_W, h), Some((crate::inputbox::MAX_W, h)), true, true, false)
            }
            Kind::Output(b) => s(b.window_title(), crate::outputbox::SIZE, crate::outputbox::MIN, None, true, false, true),
            Kind::Error(_) => s("LawyerX - Error".into(), crate::errorwin::SIZE, crate::errorwin::MIN, None, true, true, true),
            Kind::Viewer(_) => Spec { fullscreen: true, ..s("LawyerX - Image viewer".into(), (1200.0, 760.0), (200.0, 200.0), None, false, true, true) },
            Kind::Color(c) => s("LawyerX - Color picker".into(), (790.0, c.height()), (760.0, c.height()), None, false, c.selecting, !c.selecting),
            Kind::Print(_) => s("LawyerX - Print options".into(), (crate::printwin::WIDTH, crate::printwin::HEIGHT), (crate::printwin::WIDTH, crate::printwin::HEIGHT), None, false, false, true),
            Kind::PrintPreview(_) => s("Preview".into(), crate::printwin::PREVIEW_SIZE, crate::printwin::PREVIEW_MIN, None, true, false, true),
        })
    }

    pub fn is_message(&self, id: u64) -> bool {
        matches!(self.open.get(&id).map(|e| &e.kind), Some(Kind::Message(_)))
    }

    /// The height this dialog wants now (MessageBox sizes to its content).
    pub fn fit_height(&self, id: u64, ctx: &egui::Context) -> Option<f32> {
        match &self.open.get(&id)?.kind {
            Kind::Message(m) => Some(m.height(ctx)),
            Kind::Color(c) => Some(c.height()),
            _ => None,
        }
    }

    pub fn ui(&mut self, id: u64, ui: &mut egui::Ui, gpu: &mut Gpu, dark: bool) {
        let Some(e) = self.open.get_mut(&id) else { return };
        match &mut e.kind {
            Kind::Message(m) => m.ui(ui, dark),
            Kind::Input(b) => b.ui(ui, dark),
            Kind::Output(b) => {
                b.ui(ui, dark);
                if let Some(t) = b.copy.take() {
                    self.out.push(Out::CopyText(t));
                }
            }
            Kind::Error(w) => {
                w.ui(ui, dark);
                for a in w.actions.drain(..) {
                    self.out.push(match a {
                        ErrorAction::OpenPath(p) => Out::OpenPath(p),
                        ErrorAction::Quit => Out::Quit,
                    });
                }
            }
            Kind::Viewer(v) => v.ui(ui, gpu, dark),
            Kind::Color(c) => {
                c.ui(ui, gpu, dark);
                for o in c.out.drain(..) {
                    self.out.push(match o {
                        PickerOut::CopyText(t) => Out::CopyText(t),
                        PickerOut::Recent(list) => Out::RecentColors(list),
                        PickerOut::RecentSelected(on) => Out::RecentColorsSelected(on),
                        PickerOut::PickScreen => Out::PickScreenColor(id),
                        PickerOut::ReadClipboard => Out::ReadClipboard(id),
                    });
                }
            }
            Kind::Print(w) => {
                w.ui(ui, dark);
                for o in w.out.drain(..) {
                    self.out.push(match o {
                        PrintOut::Settings(s) => Out::PrintSettings(s),
                        PrintOut::Preview => Out::PrintPreview(w.image.clone(), w.s.clone()),
                        PrintOut::Print => Out::Print(w.image.clone(), w.s.clone(), id),
                    });
                }
            }
            Kind::PrintPreview(v) => {
                v.ui(ui, gpu, dark);
                if std::mem::take(&mut v.print) {
                    self.out.push(Out::Print(v.image.clone(), v.s.clone(), id));
                }
            }
        }
    }

    /// The colour pickers open now.
    pub fn pickers(&mut self) -> impl Iterator<Item = &mut ColorPicker> {
        self.open.values_mut().filter_map(|e| if let Kind::Color(c) = &mut e.kind { Some(c) } else { None })
    }

    /// A print preview printed: it closes (PrintPreviewWindow.cs:44).
    pub fn printed(&mut self, id: u64) {
        if let Some(Kind::PrintPreview(v)) = self.open.get_mut(&id).map(|e| &mut e.kind) {
            v.closed = true;
        }
    }

    pub fn picker(&mut self, id: u64) -> Option<&mut ColorPicker> {
        match self.open.get_mut(&id).map(|e| &mut e.kind) {
            Some(Kind::Color(c)) => Some(c),
            _ => None,
        }
    }

    /// The window lost the focus (the image viewer closes).
    pub fn focus_lost(&mut self, id: u64) {
        if let Some(Kind::Viewer(v)) = self.open.get_mut(&id).map(|e| &mut e.kind) {
            v.focus_lost();
        }
    }

    /// The dialog was answered and its window should close.
    pub fn finished(&self, id: u64) -> bool {
        self.open.get(&id).is_some_and(|e| match &e.kind {
            Kind::Message(m) => m.result.is_some(),
            Kind::Input(b) => b.result.is_some(),
            Kind::Output(b) => b.closed,
            Kind::Error(w) => w.closed,
            Kind::Viewer(v) => v.closed,
            Kind::Color(c) => c.closed,
            Kind::Print(w) => w.closed,
            Kind::PrintPreview(v) => v.closed,
        })
    }

    /// The window's close button (or Alt+F4) was pressed: true if it may close.
    pub fn close_requested(&mut self, id: u64) -> bool {
        match self.open.get_mut(&id).map(|e| &mut e.kind) {
            Some(Kind::Message(m)) => m.try_close(),
            Some(Kind::Color(c)) => {
                c.close();
                self.out.extend(c.out.drain(..).filter_map(|o| if let PickerOut::Recent(l) = o { Some(Out::RecentColors(l)) } else { None }));
                true
            }
            _ => true,
        }
    }

    /// The window is gone: the dialog answers (with its close result if it had none yet).
    pub fn closed(&mut self, id: u64) {
        self.to_open.retain(|i| *i != id);
        let Some(e) = self.open.remove(&id) else { return };
        let answer = match e.kind {
            Kind::Message(mut m) => {
                m.try_close();
                match m.result {
                    Some(a) => Answer::Button(a, m.checked()),
                    None => Answer::Closed,
                }
            }
            Kind::Input(b) => Answer::Text(b.result.flatten()),
            Kind::Color(c) if c.selecting => Answer::Color(c.selected),
            Kind::Output(_) | Kind::Error(_) | Kind::Viewer(_) | Kind::Color(_) | Kind::Print(_) | Kind::PrintPreview(_) => Answer::Closed,
        };
        self.out.push(Out::Answered(e.then, answer));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_carry_their_follow_up() {
        let mut b = Boxes::default();
        let path = PathBuf::from(r"C:\x\a.png");
        let mut m = MsgBox::new("Delete?", "LawyerX - File delete confirmation", Buttons::YesNo, Icon::None).with_check("Don't remind me again");
        m.check.as_mut().unwrap().1 = true;
        m.result = Some(msgbox::Answer::Yes);
        let id = b.show(Kind::Message(m), Then::DeleteFile(path.clone()));
        assert_eq!(b.to_open, vec![id]);
        assert!(b.finished(id));
        b.closed(id);
        assert_eq!(b.out, vec![Out::Answered(Then::DeleteFile(path), Answer::Button(msgbox::Answer::Yes, true))]);
        assert!(b.open.is_empty() && b.to_open.is_empty());
    }

    #[test]
    fn yes_no_cannot_be_closed_from_the_title_bar() {
        let mut b = Boxes::default();
        let id = b.ask(Ask::Message { text: "x".into(), caption: "y".into(), buttons: Buttons::YesNo, icon: Icon::Question }, Then::Nothing).unwrap();
        assert!(!b.close_requested(id));
        let id2 = b.ask(Ask::message("x", "y", Icon::Information), Then::Nothing).unwrap();
        assert!(b.close_requested(id2));
        b.closed(id2);
        assert_eq!(b.out, vec![Out::Answered(Then::Nothing, Answer::Button(msgbox::Answer::Ok, false))]);
    }

    #[test]
    fn closing_an_input_box_gives_no_text() {
        let mut b = Boxes::default();
        let id = b.ask(Ask::Input { title: "Name".into(), text: "a".into() }, Then::Nothing).unwrap();
        b.closed(id);
        assert_eq!(b.out, vec![Out::Answered(Then::Nothing, Answer::Text(None))]);
    }

    #[test]
    fn an_upload_waits_for_its_input_or_output_box() {
        use crate::prompt::{Answer as A, Ask as Q, Pending};
        let mut b = Boxes::default();
        let (p, rx) = Pending::for_test(Q::Input { title: "Subdomain".into(), text: "i".into() });
        b.ask_prompt(p);
        let id = *b.to_open.last().unwrap();
        assert!(matches!(&b.open[&id].kind, Kind::Input(_)));
        if let Kind::Input(i) = &mut b.open.get_mut(&id).unwrap().kind {
            i.result = Some(Some("typed".into()));
        }
        b.closed(id);
        let Some(Out::Answered(then, answer)) = b.out.pop() else { panic!() };
        b.answer_prompt(match then {
            Then::Prompt(k) => k,
            t => panic!("{t:?}"),
        }, &answer);
        assert_eq!(rx.try_recv().unwrap(), A::Text("typed".into()));

        // Cancel, or the window closed: nothing, as ShareX's null.
        let (p, rx) = Pending::for_test(Q::Input { title: "T".into(), text: "x".into() });
        b.ask_prompt(p);
        let id = *b.to_open.last().unwrap();
        b.closed(id);
        let Some(Out::Answered(Then::Prompt(k), answer)) = b.out.pop() else { panic!() };
        b.answer_prompt(k, &answer);
        assert_eq!(rx.try_recv().unwrap(), A::Text(String::new()));

        // The output box answers once it is closed.
        let (p, rx) = Pending::for_test(Q::Output { title: "Done".into(), text: "ok".into() });
        b.ask_prompt(p);
        let id = *b.to_open.last().unwrap();
        assert!(matches!(&b.open[&id].kind, Kind::Output(o) if o.window_title() == "LawyerX - Done"));
        assert!(rx.try_recv().is_err(), "waits for the window");
        b.closed(id);
        let Some(Out::Answered(Then::Prompt(k), answer)) = b.out.pop() else { panic!() };
        b.answer_prompt(k, &answer);
        assert_eq!(rx.try_recv().unwrap(), A::Text(String::new()));
        assert!(b.prompts.is_empty());
    }
}
