//! ShareX's hotkey tasks (HotkeyType in ShareX/Enums.cs): every task a hotkey can run, with
//! ShareX's group, wording and icon. Generated from ShareX 22.5's source; LawyerX's own
//! additions are at the end. Stored in settings by ShareX's names, so its hotkeys import as is.

use crate::app::Action;
use crate::commands::{Cmd, Dialog, RecordArea};
use crate::settings::CaptureKind;
use crate::uploadwins::UpCmd;
use serde::{Deserialize, Serialize};

// The names are ShareX's, so settings and ShareX's HotkeysConfig.json read the same.
#[allow(clippy::upper_case_acronyms)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum Job {
    /// No task yet: a row just added in Hotkey settings.
    #[default]
    None,
    FileUpload,
    FolderUpload,
    ClipboardUpload,
    ClipboardUploadWithContentViewer,
    UploadText,
    UploadURL,
    DragDropUpload,
    ShortenURL,
    StopUploads,
    PrintScreen,
    ActiveWindow,
    CustomWindow,
    ActiveMonitor,
    RectangleRegion,
    RectangleTransparent,
    CustomRegion,
    LastRegion,
    ScrollingCapture,
    AutoCapture,
    StartAutoCapture,
    StopAutoCapture,
    ScreenRecorder,
    ScreenRecorderActiveWindow,
    ScreenRecorderCustomRegion,
    StartScreenRecorder,
    ScreenRecorderGIF,
    ScreenRecorderGIFActiveWindow,
    ScreenRecorderGIFCustomRegion,
    StartScreenRecorderGIF,
    StopScreenRecording,
    PauseScreenRecording,
    AbortScreenRecording,
    ColorPicker,
    ScreenColorPicker,
    Ruler,
    ClassicRuler,
    MouseHighlighter,
    PinToScreen,
    PinToScreenFromScreen,
    PinToScreenFromClipboard,
    PinToScreenFromFile,
    PinToScreenCloseAll,
    ImageEditor,
    PhotoEditor,
    PixelEditor,
    ImageBeautifier,
    ImageEffects,
    ImageViewer,
    BackgroundRemover,
    ImageComparer,
    IconConverter,
    ImageCombiner,
    ImageSplitter,
    ImageResizer,
    ImageConverter,
    ImageWatermark,
    ImageThumbnailer,
    VideoConverter,
    VideoTrimmer,
    VideoThumbnailer,
    AnalyzeImage,
    OCR,
    QRCode,
    QRCodeDecodeFromScreen,
    QRCodeScanRegion,
    HashCheck,
    Metadata,
    StripMetadata,
    IndexFolder,
    ClipboardViewer,
    BorderlessWindow,
    ActiveWindowBorderless,
    ActiveWindowTopMost,
    InspectWindow,
    NetworkMonitor,
    MonitorTest,
    DisableHotkeys,
    OpenMainWindow,
    OpenScreenshotsFolder,
    OpenHistory,
    OpenImageHistory,
    ToggleActionsToolbar,
    ToggleTrayMenu,
    ExitShareX,
    AnimatedGifTrimmer,
    /// LawyerX's command palette (not in ShareX).
    CommandPalette,
}

/// What LawyerX does for a task.
#[derive(Clone, Debug, PartialEq)]
pub enum Run {
    /// The same as the built-in action (menus, tray, palette), with the default task settings.
    Action(Action),
    /// A capture or screen tool that takes the row's own settings when it has them.
    Capture(CaptureKind),
    Cmd(Cmd),
}

impl Job {
    /// The built-in action this task is, if any.
    pub fn action(self) -> Option<Action> {
        Some(match self {
            Job::RectangleRegion => Action::Region,
            Job::PrintScreen => Action::Fullscreen,
            Job::ActiveWindow => Action::ActiveWindow,
            Job::LastRegion => Action::LastRegion,
            Job::ScreenRecorder => Action::Record,
            Job::ScreenRecorderGIF => Action::RecordGif,
            Job::CommandPalette => Action::Palette,
            _ => return None,
        })
    }

    /// The capture it makes, for tasks whose after-capture steps can be the row's own.
    pub fn capture_kind(self) -> Option<CaptureKind> {
        Some(match self {
            Job::RectangleRegion => CaptureKind::Region,
            Job::PrintScreen => CaptureKind::Fullscreen,
            Job::ActiveWindow => CaptureKind::Window,
            Job::ActiveMonitor => CaptureKind::ActiveMonitor,
            Job::LastRegion => CaptureKind::LastRegion,
            Job::RectangleTransparent => CaptureKind::RegionTransparent,
            Job::CustomRegion => CaptureKind::CustomRegion,
            Job::CustomWindow => CaptureKind::CustomWindow,
            Job::ScrollingCapture => CaptureKind::ScrollingCapture,
            Job::OCR => CaptureKind::Ocr,
            Job::QRCodeScanRegion => CaptureKind::QrScan,
            Job::ScreenColorPicker => CaptureKind::ColorPicker,
            Job::PinToScreenFromScreen => CaptureKind::PinRegion,
            Job::ClipboardUpload => CaptureKind::UploadClipboard,
            _ => return None,
        })
    }

    /// A command that is not a capture.
    pub fn cmd(self) -> Option<Cmd> {
        Some(match self {
            Job::FileUpload => Cmd::UploadFile,
            Job::ImageEditor => Cmd::OpenImageEditor,
            Job::ImageBeautifier => Cmd::ImageBeautifier(None),
            Job::StopUploads => Cmd::StopUploads,
            Job::MouseHighlighter => Cmd::ToggleMouseHighlighter,
            Job::QRCode => Cmd::QrFromClipboard,
            Job::PinToScreenFromFile => Cmd::PinFile,
            Job::PinToScreen => Cmd::Dialog(Dialog::PinToScreen),
            // ShareX's Measure window, not a region capture.
            Job::Ruler => Cmd::Ruler,
            Job::BackgroundRemover => Cmd::Dialog(Dialog::BackgroundRemover),
            Job::AutoCapture => Cmd::ToggleAutoCapture,
            Job::StartAutoCapture => Cmd::SetAutoCapture(true),
            Job::StopAutoCapture => Cmd::SetAutoCapture(false),
            Job::ScreenRecorderActiveWindow => Cmd::RecordFrom(RecordArea::ActiveWindow, false),
            Job::ScreenRecorderCustomRegion => Cmd::RecordFrom(RecordArea::CustomRegion, false),
            Job::StartScreenRecorder => Cmd::RecordFrom(RecordArea::LastRegion, false),
            Job::ScreenRecorderGIFActiveWindow => Cmd::RecordFrom(RecordArea::ActiveWindow, true),
            Job::ScreenRecorderGIFCustomRegion => Cmd::RecordFrom(RecordArea::CustomRegion, true),
            Job::StartScreenRecorderGIF => Cmd::RecordFrom(RecordArea::LastRegion, true),
            Job::StopScreenRecording => Cmd::StopRecording,
            Job::PauseScreenRecording => Cmd::PauseRecording,
            Job::AbortScreenRecording => Cmd::AbortRecording,
            Job::PinToScreenFromClipboard => Cmd::PinClipboard,
            Job::PinToScreenCloseAll => Cmd::PinCloseAll,
            Job::ActiveWindowTopMost => Cmd::ToggleTopMost,
            Job::DisableHotkeys => Cmd::ToggleHotkeys,
            Job::OpenMainWindow => Cmd::OpenMain,
            Job::OpenScreenshotsFolder => Cmd::ScreenshotsFolder,
            Job::OpenHistory => Cmd::Dialog(Dialog::History),
            Job::OpenImageHistory => Cmd::Dialog(Dialog::ImageHistory),
            Job::HashCheck => Cmd::Dialog(Dialog::Utility(crate::tools::Tool::HashChecker)),
            Job::IndexFolder => Cmd::IndexFolder,
            Job::ClipboardViewer => Cmd::Dialog(Dialog::Utility(crate::tools::Tool::ClipboardViewer)),
            Job::MonitorTest => Cmd::Dialog(Dialog::Utility(crate::tools::Tool::MonitorTest)),
            Job::NetworkMonitor => Cmd::Dialog(Dialog::Utility(crate::tools::Tool::NetworkMonitor)),
            Job::InspectWindow => Cmd::Dialog(Dialog::Utility(crate::tools::Tool::InspectWindow)),
            Job::BorderlessWindow => Cmd::Dialog(Dialog::Utility(crate::tools::Tool::BorderlessWindow)),
            Job::ClassicRuler => Cmd::Dialog(Dialog::Utility(crate::tools::Tool::ClassicRuler)),
            Job::Metadata => Cmd::Dialog(Dialog::Utility(crate::tools::Tool::Metadata)),
            Job::QRCodeDecodeFromScreen => Cmd::QrScanScreen,
            Job::AnalyzeImage => Cmd::AnalyzeImage,
            Job::StripMetadata => Cmd::StripMetadata,
            Job::ActiveWindowBorderless => Cmd::ActiveWindowBorderless,
            Job::ImageCombiner => Cmd::Dialog(Dialog::Tool(crate::toolwin::Tool::ImageCombiner)),
            Job::ImageSplitter => Cmd::Dialog(Dialog::Tool(crate::toolwin::Tool::ImageSplitter)),
            Job::ImageResizer => Cmd::Dialog(Dialog::Tool(crate::toolwin::Tool::ImageResizer)),
            Job::ImageConverter => Cmd::Dialog(Dialog::Tool(crate::toolwin::Tool::ImageConverter)),
            Job::ImageThumbnailer => Cmd::Dialog(Dialog::Tool(crate::toolwin::Tool::ImageThumbnailer)),
            Job::ImageWatermark => Cmd::Dialog(Dialog::Tool(crate::toolwin::Tool::ImageWatermark)),
            Job::ImageComparer => Cmd::Dialog(Dialog::Tool(crate::toolwin::Tool::ImageComparer)),
            Job::IconConverter => Cmd::Dialog(Dialog::Tool(crate::toolwin::Tool::IconConverter)),
            Job::VideoConverter => Cmd::Dialog(Dialog::VideoConverter),
            Job::VideoThumbnailer => Cmd::Dialog(Dialog::VideoThumbnailer),
            Job::VideoTrimmer => Cmd::Dialog(Dialog::VideoTrimmer),
            Job::AnimatedGifTrimmer => Cmd::Dialog(Dialog::GifTrimmer),
            Job::ImageEffects => Cmd::Effects(crate::fxwin::FxCmd::Tool),
            Job::ExitShareX => Cmd::Exit,
            Job::ToggleTrayMenu => Cmd::ShowTrayMenu,
            Job::ToggleActionsToolbar => Cmd::ToggleActionsToolbar,
            Job::FolderUpload => Cmd::Upload(UpCmd::Folder),
            Job::ClipboardUploadWithContentViewer => Cmd::Upload(UpCmd::ClipboardViewer),
            Job::UploadText => Cmd::Upload(UpCmd::Text),
            Job::UploadURL => Cmd::Upload(UpCmd::Url),
            Job::DragDropUpload => Cmd::Upload(UpCmd::DragDrop),
            Job::ShortenURL => Cmd::Upload(UpCmd::Shorten),
            Job::ImageViewer => Cmd::Common(crate::boxes::Common::ImageViewer),
            Job::ColorPicker => Cmd::Common(crate::boxes::Common::ColorPicker),
            _ => return None,
        })
    }

    /// How a hotkey row with this task runs; `custom` rows use their own settings.
    pub fn run(self, custom: bool) -> Option<Run> {
        match (self.action(), self.capture_kind()) {
            (Some(a), None) => Some(Run::Action(a)),
            (Some(a), Some(_)) if !custom => Some(Run::Action(a)),
            (_, Some(k)) => Some(Run::Capture(k)),
            (None, None) => self.cmd().map(Run::Cmd),
        }
    }

    /// LawyerX can run it (the others are listed greyed out).
    pub fn supported(self) -> bool {
        self.run(false).is_some()
    }

    /// The tasks a hotkey can run, grouped as ShareX's task menu groups them.
    pub fn groups() -> Vec<(&'static str, Vec<Job>)> {
        let mut out: Vec<(&'static str, Vec<Job>)> = Vec::new();
        for &job in Job::ALL {
            match out.iter_mut().find(|(c, _)| *c == job.category()) {
                Some((_, jobs)) => jobs.push(job),
                None => out.push((job.category(), vec![job])),
            }
        }
        out
    }

    /// Every task, in ShareX's order (then LawyerX's).
    pub const ALL: &'static [Job] = &[Job::None, Job::FileUpload, Job::FolderUpload, Job::ClipboardUpload, Job::ClipboardUploadWithContentViewer, Job::UploadText, Job::UploadURL, Job::DragDropUpload, Job::ShortenURL, Job::StopUploads, Job::PrintScreen, Job::ActiveWindow, Job::CustomWindow, Job::ActiveMonitor, Job::RectangleRegion, Job::RectangleTransparent, Job::CustomRegion, Job::LastRegion, Job::ScrollingCapture, Job::AutoCapture, Job::StartAutoCapture, Job::StopAutoCapture, Job::ScreenRecorder, Job::ScreenRecorderActiveWindow, Job::ScreenRecorderCustomRegion, Job::StartScreenRecorder, Job::ScreenRecorderGIF, Job::ScreenRecorderGIFActiveWindow, Job::ScreenRecorderGIFCustomRegion, Job::StartScreenRecorderGIF, Job::StopScreenRecording, Job::PauseScreenRecording, Job::AbortScreenRecording, Job::ColorPicker, Job::ScreenColorPicker, Job::Ruler, Job::ClassicRuler, Job::MouseHighlighter, Job::PinToScreen, Job::PinToScreenFromScreen, Job::PinToScreenFromClipboard, Job::PinToScreenFromFile, Job::PinToScreenCloseAll, Job::ImageEditor, Job::PhotoEditor, Job::PixelEditor, Job::ImageBeautifier, Job::ImageEffects, Job::ImageViewer, Job::BackgroundRemover, Job::ImageComparer, Job::IconConverter, Job::ImageCombiner, Job::ImageSplitter, Job::ImageResizer, Job::ImageConverter, Job::ImageWatermark, Job::ImageThumbnailer, Job::VideoConverter, Job::VideoTrimmer, Job::VideoThumbnailer, Job::AnalyzeImage, Job::OCR, Job::QRCode, Job::QRCodeDecodeFromScreen, Job::QRCodeScanRegion, Job::HashCheck, Job::Metadata, Job::StripMetadata, Job::IndexFolder, Job::ClipboardViewer, Job::BorderlessWindow, Job::ActiveWindowBorderless, Job::ActiveWindowTopMost, Job::InspectWindow, Job::NetworkMonitor, Job::MonitorTest, Job::DisableHotkeys, Job::OpenMainWindow, Job::OpenScreenshotsFolder, Job::OpenHistory, Job::OpenImageHistory, Job::ToggleActionsToolbar, Job::ToggleTrayMenu, Job::ExitShareX, Job::AnimatedGifTrimmer, Job::CommandPalette];

    /// ShareX's description of the task.
    pub fn name(self) -> &'static str {
        match self {
            Job::None => "None",
            Job::FileUpload => "Upload file",
            Job::FolderUpload => "Upload folder",
            Job::ClipboardUpload => "Upload from clipboard",
            Job::ClipboardUploadWithContentViewer => "Upload from clipboard with content viewer",
            Job::UploadText => "Upload text",
            Job::UploadURL => "Upload from URL",
            Job::DragDropUpload => "Drag and drop upload",
            Job::ShortenURL => "Shorten URL",
            Job::StopUploads => "Stop all active uploads",
            Job::PrintScreen => "Capture entire screen",
            Job::ActiveWindow => "Capture active window",
            Job::CustomWindow => "Capture pre configured window",
            Job::ActiveMonitor => "Capture active monitor",
            Job::RectangleRegion => "Capture region",
            Job::RectangleTransparent => "Capture region (Transparent)",
            Job::CustomRegion => "Capture pre configured region",
            Job::LastRegion => "Capture last region",
            Job::ScrollingCapture => "Start/Stop scrolling capture",
            Job::AutoCapture => "Auto capture",
            Job::StartAutoCapture => "Start auto capture using last region",
            Job::StopAutoCapture => "Stop auto capture",
            Job::ScreenRecorder => "Start/Stop screen recording",
            Job::ScreenRecorderActiveWindow => "Start/Stop screen recording using active window region",
            Job::ScreenRecorderCustomRegion => "Start/Stop screen recording using pre configured region",
            Job::StartScreenRecorder => "Start/Stop screen recording using last region",
            Job::ScreenRecorderGIF => "Start/Stop screen recording (GIF)",
            Job::ScreenRecorderGIFActiveWindow => "Start/Stop screen recording (GIF) using active window region",
            Job::ScreenRecorderGIFCustomRegion => "Start/Stop screen recording (GIF) using pre configured region",
            Job::StartScreenRecorderGIF => "Start/Stop screen recording (GIF) using last region",
            Job::StopScreenRecording => "Stop screen recording",
            Job::PauseScreenRecording => "Pause screen recording",
            Job::AbortScreenRecording => "Abort screen recording",
            Job::ColorPicker => "Color picker",
            Job::ScreenColorPicker => "Screen color picker",
            Job::Ruler => "Measure",
            Job::ClassicRuler => "Ruler",
            Job::MouseHighlighter => "Toggle mouse highlighter",
            Job::PinToScreen => "Pin to screen",
            Job::PinToScreenFromScreen => "Pin to screen (From screen)",
            Job::PinToScreenFromClipboard => "Pin to screen (From clipboard)",
            Job::PinToScreenFromFile => "Pin to screen (From file)",
            Job::PinToScreenCloseAll => "Pin to screen (Close all)",
            Job::ImageEditor => "Image editor",
            Job::PhotoEditor => "Photo editor",
            Job::PixelEditor => "Pixel editor",
            Job::ImageBeautifier => "Image beautifier",
            Job::ImageEffects => "Image effects",
            Job::ImageViewer => "Image viewer",
            Job::BackgroundRemover => "Background remover",
            Job::ImageComparer => "Image comparer",
            Job::IconConverter => "Icon converter",
            Job::ImageCombiner => "Image combiner",
            Job::ImageSplitter => "Image splitter",
            Job::ImageResizer => "Image resizer",
            Job::ImageConverter => "Image converter",
            Job::ImageWatermark => "Image watermark",
            Job::ImageThumbnailer => "Image thumbnailer",
            Job::VideoConverter => "Video converter",
            Job::VideoTrimmer => "Video trimmer",
            Job::VideoThumbnailer => "Video thumbnailer",
            Job::AnalyzeImage => "Analyze image",
            Job::OCR => "OCR",
            Job::QRCode => "QR code",
            Job::QRCodeDecodeFromScreen => "QR code (Scan screen)",
            Job::QRCodeScanRegion => "QR code (Scan region)",
            Job::HashCheck => "Hash checker",
            Job::Metadata => "Metadata",
            Job::StripMetadata => "Strip metadata",
            Job::IndexFolder => "Directory indexer",
            Job::ClipboardViewer => "Clipboard viewer",
            Job::BorderlessWindow => "Borderless window",
            Job::ActiveWindowBorderless => "Make active window borderless",
            Job::ActiveWindowTopMost => "Make active window top most",
            Job::InspectWindow => "Inspect window",
            Job::NetworkMonitor => "Network monitor",
            Job::MonitorTest => "Monitor test",
            Job::DisableHotkeys => "Disable/Enable hotkeys",
            Job::OpenMainWindow => "Open main window",
            Job::OpenScreenshotsFolder => "Open screenshots folder",
            Job::OpenHistory => "Open history window",
            Job::OpenImageHistory => "Open image history window",
            Job::ToggleActionsToolbar => "Toggle actions toolbar",
            Job::ToggleTrayMenu => "Toggle tray menu",
            Job::ExitShareX => "Exit ShareX",
            Job::AnimatedGifTrimmer => "Animated GIF trimmer",
            Job::CommandPalette => "Open command palette",
        }
    }

    /// The group the task is listed under (Upload, Screen capture, Screen record, Tools, Other).
    pub fn category(self) -> &'static str {
        match self {
            Job::None => "",
            Job::FileUpload => "Upload",
            Job::FolderUpload => "Upload",
            Job::ClipboardUpload => "Upload",
            Job::ClipboardUploadWithContentViewer => "Upload",
            Job::UploadText => "Upload",
            Job::UploadURL => "Upload",
            Job::DragDropUpload => "Upload",
            Job::ShortenURL => "Upload",
            Job::StopUploads => "Upload",
            Job::PrintScreen => "Screen capture",
            Job::ActiveWindow => "Screen capture",
            Job::CustomWindow => "Screen capture",
            Job::ActiveMonitor => "Screen capture",
            Job::RectangleRegion => "Screen capture",
            Job::RectangleTransparent => "Screen capture",
            Job::CustomRegion => "Screen capture",
            Job::LastRegion => "Screen capture",
            Job::ScrollingCapture => "Screen capture",
            Job::AutoCapture => "Screen capture",
            Job::StartAutoCapture => "Screen capture",
            Job::StopAutoCapture => "Screen capture",
            Job::ScreenRecorder => "Screen record",
            Job::ScreenRecorderActiveWindow => "Screen record",
            Job::ScreenRecorderCustomRegion => "Screen record",
            Job::StartScreenRecorder => "Screen record",
            Job::ScreenRecorderGIF => "Screen record",
            Job::ScreenRecorderGIFActiveWindow => "Screen record",
            Job::ScreenRecorderGIFCustomRegion => "Screen record",
            Job::StartScreenRecorderGIF => "Screen record",
            Job::StopScreenRecording => "Screen record",
            Job::PauseScreenRecording => "Screen record",
            Job::AbortScreenRecording => "Screen record",
            Job::ColorPicker => "Tools",
            Job::ScreenColorPicker => "Tools",
            Job::Ruler => "Tools",
            Job::ClassicRuler => "Tools",
            Job::MouseHighlighter => "Tools",
            Job::PinToScreen => "Tools",
            Job::PinToScreenFromScreen => "Tools",
            Job::PinToScreenFromClipboard => "Tools",
            Job::PinToScreenFromFile => "Tools",
            Job::PinToScreenCloseAll => "Tools",
            Job::ImageEditor => "Tools",
            Job::PhotoEditor => "Tools",
            Job::PixelEditor => "Tools",
            Job::ImageBeautifier => "Tools",
            Job::ImageEffects => "Tools",
            Job::ImageViewer => "Tools",
            Job::BackgroundRemover => "Tools",
            Job::ImageComparer => "Tools",
            Job::IconConverter => "Tools",
            Job::ImageCombiner => "Tools",
            Job::ImageSplitter => "Tools",
            Job::ImageResizer => "Tools",
            Job::ImageConverter => "Tools",
            Job::ImageWatermark => "Tools",
            Job::ImageThumbnailer => "Tools",
            Job::VideoConverter => "Tools",
            Job::VideoTrimmer => "Tools",
            Job::VideoThumbnailer => "Tools",
            Job::AnalyzeImage => "Tools",
            Job::OCR => "Tools",
            Job::QRCode => "Tools",
            Job::QRCodeDecodeFromScreen => "Tools",
            Job::QRCodeScanRegion => "Tools",
            Job::HashCheck => "Tools",
            Job::Metadata => "Tools",
            Job::StripMetadata => "Tools",
            Job::IndexFolder => "Tools",
            Job::ClipboardViewer => "Tools",
            Job::BorderlessWindow => "Tools",
            Job::ActiveWindowBorderless => "Tools",
            Job::ActiveWindowTopMost => "Tools",
            Job::InspectWindow => "Tools",
            Job::NetworkMonitor => "Tools",
            Job::MonitorTest => "Tools",
            Job::DisableHotkeys => "Other",
            Job::OpenMainWindow => "Other",
            Job::OpenScreenshotsFolder => "Other",
            Job::OpenHistory => "Other",
            Job::OpenImageHistory => "Other",
            Job::ToggleActionsToolbar => "Other",
            Job::ToggleTrayMenu => "Other",
            Job::ExitShareX => "Other",
            Job::AnimatedGifTrimmer => "Tools",
            Job::CommandPalette => "Other",
        }
    }

    /// The Modern icon ShareX shows for the task (TaskHelpers.FindMenuIcon).
    pub fn icon(self) -> &'static str {
        match self {
            Job::None => "",
            Job::FileUpload => "file-upload",
            Job::FolderUpload => "folder-upload",
            Job::ClipboardUpload => "upload-clipboard",
            Job::ClipboardUploadWithContentViewer => "clipboard-viewer",
            Job::UploadText => "file-text",
            Job::UploadURL => "link",
            Job::DragDropUpload => "drag-drop-upload",
            Job::ShortenURL => "short-link",
            Job::StopUploads => "circle-stop",
            Job::PrintScreen => "fullscreen",
            Job::ActiveWindow => "window",
            Job::CustomWindow => "window",
            Job::ActiveMonitor => "monitor",
            Job::RectangleRegion => "region",
            Job::RectangleTransparent => "region-transparent",
            Job::CustomRegion => "crop",
            Job::LastRegion => "last-region",
            Job::ScrollingCapture => "scrolling-capture",
            Job::AutoCapture => "auto-capture",
            Job::StartAutoCapture => "circle-play",
            Job::StopAutoCapture => "timer-off",
            Job::ScreenRecorder => "screen-recording",
            Job::ScreenRecorderActiveWindow => "window",
            Job::ScreenRecorderCustomRegion => "crop",
            Job::StartScreenRecorder => "circle-play",
            Job::ScreenRecorderGIF => "film",
            Job::ScreenRecorderGIFActiveWindow => "film",
            Job::ScreenRecorderGIFCustomRegion => "crop",
            Job::StartScreenRecorderGIF => "circle-play",
            Job::StopScreenRecording => "circle-stop",
            Job::PauseScreenRecording => "circle-pause",
            Job::AbortScreenRecording => "circle-x",
            Job::ColorPicker => "palette",
            Job::ScreenColorPicker => "screen-color-picker",
            Job::Ruler => "measure",
            Job::ClassicRuler => "ruler",
            Job::MouseHighlighter => "mouse-highlighter",
            Job::PinToScreen => "pin",
            Job::PinToScreenFromScreen => "picture-in-picture",
            Job::PinToScreenFromClipboard => "clipboard",
            Job::PinToScreenFromFile => "file-image",
            Job::PinToScreenCloseAll => "unpin",
            Job::ImageEditor => "image-editor",
            Job::PhotoEditor => "layers",
            Job::PixelEditor => "pixel-editor",
            Job::ImageBeautifier => "image-beautifier",
            Job::ImageEffects => "magic-wand",
            Job::ImageViewer => "eye",
            Job::BackgroundRemover => "background-remover",
            Job::ImageComparer => "image-comparer",
            Job::IconConverter => "icon-converter",
            Job::ImageCombiner => "combine",
            Job::ImageSplitter => "split",
            Job::ImageResizer => "resize",
            Job::ImageConverter => "image-converter",
            Job::ImageWatermark => "stamp",
            Job::ImageThumbnailer => "image-thumbnailer",
            Job::VideoConverter => "video-converter",
            Job::VideoTrimmer => "scissors",
            Job::VideoThumbnailer => "clapperboard",
            Job::AnalyzeImage => "robot",
            Job::OCR => "text-recognition",
            Job::QRCode => "qr-code",
            Job::QRCodeDecodeFromScreen => "scan-eye",
            Job::QRCodeScanRegion => "qr-scan",
            Job::HashCheck => "hash",
            Job::Metadata => "tag",
            Job::StripMetadata => "file-delete",
            Job::IndexFolder => "folder-tree",
            Job::ClipboardViewer => "clipboard-viewer",
            Job::BorderlessWindow => "borderless-window",
            Job::ActiveWindowBorderless => "borderless-window",
            Job::ActiveWindowTopMost => "pin",
            Job::InspectWindow => "inspect-window",
            Job::NetworkMonitor => "activity",
            Job::MonitorTest => "monitor-test",
            Job::DisableHotkeys => "keyboard-off",
            Job::OpenMainWindow => "window",
            Job::OpenScreenshotsFolder => "screenshots-folder",
            Job::OpenHistory => "history",
            Job::OpenImageHistory => "image-history",
            Job::ToggleActionsToolbar => "toolbar",
            Job::ToggleTrayMenu => "menu",
            Job::ExitShareX => "exit",
            Job::AnimatedGifTrimmer => "scissors-frame",
            Job::CommandPalette => "search",
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_task_has_a_name_and_a_modern_icon() {
        for &job in Job::ALL {
            assert!(!job.name().is_empty(), "{job:?}");
            if job != Job::None {
                assert!(crate::icons::modern_has(job.icon()), "{job:?} icon {} is not in the Modern pack", job.icon());
            }
        }
    }

    #[test]
    fn the_task_list_is_sharex_hotkeytype_in_order() {
        // ShareX's own enum, read from its source when it is checked out next to LawyerX.
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../reference/sharex/ShareX/Enums.cs");
        let Ok(text) = std::fs::read_to_string(&path) else { return };
        let start = text.find("public enum HotkeyType").unwrap();
        let body = &text[start..];
        let body = &body[body.find('{').unwrap() + 1..body.find('}').unwrap()];
        let names: Vec<&str> = body
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with("//") && !l.starts_with('['))
            .map(|l| l.trim_end_matches(',').split(|c: char| !c.is_alphanumeric() && c != '_').next().unwrap())
            .filter(|n| !n.is_empty())
            .collect();
        let ours: Vec<String> = Job::ALL.iter().filter(|j| **j != Job::CommandPalette).map(|j| format!("{j:?}")).collect();
        assert_eq!(ours, names);
    }

    #[test]
    fn the_parity_checklist_lists_exactly_the_tasks_lawyerx_runs() {
        let text = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/parity.ps1")).unwrap();
        let line = text.lines().find(|l| l.starts_with("$jobs = ")).unwrap();
        let mut listed: Vec<&str> = line["$jobs = ".len()..].split(',').map(|n| n.trim().trim_matches('\'')).collect();
        let mut ours: Vec<String> = Job::ALL.iter().filter(|j| j.supported() && **j != Job::CommandPalette).map(|j| format!("{j:?}")).collect();
        listed.sort();
        ours.sort();
        assert_eq!(listed, ours, "update $jobs in tools/parity.ps1");
    }

    #[test]
    fn groups_follow_sharex_categories() {
        let groups = Job::groups();
        let cats: Vec<&str> = groups.iter().map(|(c, _)| *c).collect();
        assert_eq!(cats, ["", "Upload", "Screen capture", "Screen record", "Tools", "Other"]);
        assert_eq!(groups[0].1, [Job::None]);
    }

    #[test]
    fn rows_run_as_the_menus_do_unless_they_have_their_own_settings() {
        assert_eq!(Job::RectangleRegion.run(false), Some(Run::Action(Action::Region)));
        assert_eq!(Job::RectangleRegion.run(true), Some(Run::Capture(CaptureKind::Region)));
        assert_eq!(Job::ScreenRecorder.run(true), Some(Run::Action(Action::Record)));
        assert_eq!(Job::OCR.run(false), Some(Run::Capture(CaptureKind::Ocr)));
        assert_eq!(Job::OpenHistory.run(false), Some(Run::Cmd(Cmd::Dialog(Dialog::History))));
        assert_eq!(Job::PhotoEditor.run(false), None);
        assert_eq!(Job::MouseHighlighter.run(false), Some(Run::Cmd(Cmd::ToggleMouseHighlighter)));
        assert!(!Job::None.supported());
    }
}
