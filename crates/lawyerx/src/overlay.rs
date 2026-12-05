//! The capture overlay, ported from ShareX 22.5's region capture (RegionCaptureWindow,
//! RegionSelectionOverlay, MagnifierPixelGrid; docs/port/region-capture-spec.md): a frozen image
//! of every monitor on which the user picks a region, with ShareX's dim, outline, centre and
//! screen crosshairs, resize nodes, magnifier and info labels, and its mouse and keyboard.
//!
//! ShareX uses one window over all monitors; LawyerX keeps one per monitor (each shows its own
//! frame straight from the GPU, so the overlay is up within a frame), which looks the same: all
//! state lives in `Session` in physical desktop pixels, and each window draws its part. Sizes of
//! the magnifier and labels are in points of the window they are on, as ShareX's are in [dip]
//! times the monitor's factor.

use crate::theme;
use egui::{pos2, vec2, Color32, CornerRadius, Pos2, Rect as ERect, Stroke, StrokeKind, TextureId};
use lx_core::{Point, Rect};
use lx_platform::os::wins::SnapRect;
use lx_platform::MonitorInfo;
use std::time::{Duration, Instant};

#[path = "overlay_annot.rs"]
mod annot;
pub use annot::{shapes_in, Annot};

/// What the user asked the overlay for.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Cancelled,
    Region(Rect),
    /// Copy this colour value (already formatted) instead of an image.
    Color(String),
    /// Copy this text (a ruler measurement).
    Text(String),
}

/// What the selected area will be used for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Purpose {
    #[default]
    Screenshot,
    Record,
    RecordGif,
    /// The area is pinned to the screen.
    Pin,
    /// The text in the area is read and copied.
    Ocr,
    /// QR codes in the area are read and copied.
    QrCode,
    /// The area goes to the Analyze image window.
    AnalyzeImage,
    /// The area (or window) is scrolled and captured whole.
    Scroll,
    /// A click copies the colour under the pointer; there is no selection.
    ColorPicker,
    /// Drag to measure; the measurement stays until the next drag, Enter or C copies it.
    Ruler,
    /// ShareX's transparent region window: only a white and black outline over the screen; the
    /// area is captured live afterwards.
    Transparent,
    /// Picks the task settings' pre-configured region.
    PickCustomRegion,
}

/// ShareX's RegionCaptureAction: what a right, middle, X1 or X2 click does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegionAction {
    None,
    CancelCapture,
    RemoveShapeCancelCapture,
    RemoveShape,
    SwapToolType,
    CaptureFullscreen,
    CaptureActiveMonitor,
    CaptureLastRegion,
    CaptureSelection,
}

impl RegionAction {
    pub fn parse(s: &str) -> Self {
        match s {
            "CancelCapture" => Self::CancelCapture,
            "RemoveShapeCancelCapture" => Self::RemoveShapeCancelCapture,
            "RemoveShape" => Self::RemoveShape,
            "SwapToolType" => Self::SwapToolType,
            "CaptureFullscreen" => Self::CaptureFullscreen,
            "CaptureActiveMonitor" => Self::CaptureActiveMonitor,
            "CaptureLastRegion" => Self::CaptureLastRegion,
            "CaptureSelection" => Self::CaptureSelection,
            _ => Self::None,
        }
    }
}

/// ShareX's ScreenColorPickerOptions.
#[derive(Clone, Debug, PartialEq)]
pub struct PickerOpts {
    /// What a click copies (pixel info codes).
    pub format: String,
    /// What a Ctrl + click copies.
    pub format_ctrl: String,
    /// The text beside the colour swatch.
    pub info_text: String,
    pub show_magnifier: bool,
}

impl Default for PickerOpts {
    fn default() -> Self {
        Self { format: "$HEX".into(), format_ctrl: "$r255, $g255, $b255".into(), info_text: "#$HEX".into(), show_magnifier: true }
    }
}

impl PickerOpts {
    pub fn of(doc: &crate::tasksettings::TaskDoc) -> Self {
        let k = |x: &str| format!("ToolsSettings.ScreenColorPickerOptions.{x}");
        Self { format: doc.str(&k("Format")).to_string(), format_ctrl: doc.str(&k("FormatCtrl")).to_string(), info_text: doc.str(&k("InfoText")).to_string(), show_magnifier: doc.bool(&k("ShowMagnifier")) }
    }

    pub const PATHS: &'static [&'static str] = &["Format", "FormatCtrl", "InfoText", "ShowMagnifier"];
}

/// ShareX's RegionCaptureOptions, as the overlay uses them.
#[derive(Clone, Debug, PartialEq)]
pub struct RegionOpts {
    pub quick_capture: bool,
    /// Several areas can be picked and are captured together (MultiRegionMode).
    pub multi_region: bool,
    /// The overlay covers only the monitor under the pointer, which it cannot leave
    /// (ActiveMonitorMode).
    pub active_monitor: bool,
    pub detect_windows: bool,
    /// Controls and client areas are snapped to as well (DetectControls).
    pub detect_controls: bool,
    /// Background dim, 0..100 %.
    pub dim_strength: f64,
    pub dim_all_except_selection: bool,
    pub right: RegionAction,
    pub middle: RegionAction,
    pub x1: RegionAction,
    pub x2: RegionAction,
    /// The wheel zooms the magnifier (else resizes it); Ctrl swaps.
    pub wheel_zooms: bool,
    pub show_info: bool,
    pub custom_info: Option<String>,
    pub show_magnifier: bool,
    pub square_magnifier: bool,
    pub magnifier_size: i32,
    pub magnifier_count: i32,
    pub center_crosshair: bool,
    pub screen_crosshair: bool,
    /// The toolbar: compact (ShareX 21's short row), and its buttons this tall (16-96) when a
    /// custom size is set (CompactToolbar, UseCustomToolbarButtonSize, ToolbarButtonSize).
    pub compact_toolbar: bool,
    /// The toolbar's items as Customize toolbar left them (RegionCaptureOptions.ToolbarItems).
    pub toolbar: Vec<crate::tbcustom::Item>,
    pub toolbar_button: Option<i32>,
}

impl Default for RegionOpts {
    fn default() -> Self {
        Self {
            quick_capture: true,
            multi_region: false,
            active_monitor: false,
            detect_windows: true,
            detect_controls: true,
            dim_strength: 20.0,
            dim_all_except_selection: false,
            right: RegionAction::RemoveShapeCancelCapture,
            middle: RegionAction::SwapToolType,
            x1: RegionAction::CaptureFullscreen,
            x2: RegionAction::CaptureActiveMonitor,
            wheel_zooms: false,
            show_info: true,
            custom_info: None,
            show_magnifier: true,
            square_magnifier: false,
            magnifier_size: 150,
            magnifier_count: 15,
            center_crosshair: true,
            screen_crosshair: false,
            compact_toolbar: false,
            toolbar_button: None,
            toolbar: crate::tbcustom::items(None, &crate::tbcustom::region()),
        }
    }
}

impl RegionOpts {
    /// From a task's CaptureSettings.RegionCaptureOptions.
    pub fn of(doc: &crate::tasksettings::TaskDoc) -> Self {
        let k = |x: &str| format!("CaptureSettings.RegionCaptureOptions.{x}");
        let custom = doc.bool(&k("UseCustomInfoText")).then(|| doc.str(&k("CustomInfoText")).to_string());
        Self {
            quick_capture: doc.bool(&k("QuickCapture")),
            multi_region: doc.bool(&k("MultiRegionMode")),
            active_monitor: doc.bool(&k("ActiveMonitorMode")),
            detect_windows: doc.bool(&k("DetectWindows")),
            detect_controls: doc.bool(&k("DetectControls")),
            dim_strength: doc.num(&k("BackgroundDimStrength")),
            dim_all_except_selection: doc.bool(&k("DimAllExceptSelection")),
            right: RegionAction::parse(doc.str(&k("RegionCaptureActionRightClick"))),
            middle: RegionAction::parse(doc.str(&k("RegionCaptureActionMiddleClick"))),
            x1: RegionAction::parse(doc.str(&k("RegionCaptureActionX1Click"))),
            x2: RegionAction::parse(doc.str(&k("RegionCaptureActionX2Click"))),
            wheel_zooms: doc.str(&k("MagnifierScrollAction")) == "Zoom",
            show_info: doc.bool(&k("ShowInfo")),
            custom_info: custom,
            show_magnifier: doc.bool(&k("ShowMagnifier")),
            square_magnifier: doc.bool(&k("UseSquareMagnifier")),
            magnifier_size: doc.num(&k("MagnifierSize")) as i32,
            magnifier_count: doc.num(&k("MagnifierPixelCount")) as i32,
            center_crosshair: doc.bool(&k("ShowCenterCrosshair")),
            screen_crosshair: doc.bool(&k("ShowScreenCrosshair")),
            compact_toolbar: doc.bool(&k("CompactToolbar")),
            toolbar: crate::tbcustom::items(doc.get(&k("ToolbarItems")), &crate::tbcustom::region()),
            toolbar_button: doc.bool(&k("UseCustomToolbarButtonSize")).then(|| (doc.num(&k("ToolbarButtonSize")) as i32).clamp(16, 96)),
        }
    }

    /// The fields above, for the "acted on" list of task settings.
    pub const PATHS: &'static [&'static str] = &[
        "QuickCapture",
        "MultiRegionMode",
        "ActiveMonitorMode",
        "DetectWindows",
        "DetectControls",
        "BackgroundDimStrength",
        "DimAllExceptSelection",
        "RegionCaptureActionRightClick",
        "RegionCaptureActionMiddleClick",
        "RegionCaptureActionX1Click",
        "RegionCaptureActionX2Click",
        "MagnifierScrollAction",
        "ShowInfo",
        "UseCustomInfoText",
        "CustomInfoText",
        "ShowMagnifier",
        "UseSquareMagnifier",
        "MagnifierSize",
        "MagnifierPixelCount",
        "ShowCenterCrosshair",
        "ShowScreenCrosshair",
        "CompactToolbar",
        "UseCustomToolbarButtonSize",
        "ToolbarButtonSize",
        "ToolbarItems",
    ];

    /// The dim's alpha (RegionCaptureWindow: round(strength / 100 * 255)).
    fn dim_alpha(&self) -> u8 {
        if self.dim_strength <= 0.0 { 0 } else { (self.dim_strength / 100.0 * 255.0).round_ties_even().clamp(0.0, 255.0) as u8 }
    }
}

/// The magnifier's pixel count for a size: odd, 3..35, at most a third of the size in pixels
/// (NormalizeMagnifierPixelCount).
pub fn normalize_count(requested: i32, size: i32, scaling: f32) -> i32 {
    let mut max = ((size as f32 * scaling / 3.0).floor() as i32).clamp(3, 35);
    if max % 2 == 0 {
        max -= 1;
    }
    let mut count = requested.clamp(3, max);
    if count % 2 == 0 {
        count = if count < max { count + 1 } else { count - 1 };
    }
    count
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Interaction {
    None,
    /// Pressed on a hovered window, not yet dragged 4 px.
    PendingHover,
    Creating,
    Moving { start: Rect, press: Point },
    Resizing { node: Node, start: Rect, press: Point },
}

/// The eight resize nodes, clockwise from the top left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Node {
    TopLeft,
    TopCenter,
    TopRight,
    RightCenter,
    BottomRight,
    BottomCenter,
    BottomLeft,
    LeftCenter,
}

const NODES: [Node; 8] = [Node::TopLeft, Node::TopCenter, Node::TopRight, Node::RightCenter, Node::BottomRight, Node::BottomCenter, Node::BottomLeft, Node::LeftCenter];

/// The parts of `surface` no hole covers, as non-overlapping rectangles: a column sweep over
/// every distinct left and right edge, each column filled between merged spans
/// (ShareX's GetUncoveredRectangles), so nothing is dimmed twice.
pub fn uncovered(surface: Rect, holes: &[Rect]) -> Vec<Rect> {
    let holes: Vec<Rect> = holes.iter().filter_map(|h| h.intersect(&surface)).collect();
    if holes.is_empty() {
        return vec![surface];
    }
    let mut xs: Vec<i32> = vec![surface.x, surface.right()];
    for h in &holes {
        xs.push(h.x);
        xs.push(h.right());
    }
    xs.sort_unstable();
    xs.dedup();
    let mut out = Vec::new();
    let mut spans: Vec<(i32, i32)> = Vec::new();
    for w in xs.windows(2) {
        let (x0, x1) = (w[0], w[1]);
        spans.clear();
        spans.extend(holes.iter().filter(|h| h.x <= x0 && h.right() >= x1).map(|h| (h.y, h.bottom())));
        spans.sort_unstable();
        let mut y = surface.y;
        for &(a, b) in &spans {
            if a > y {
                out.push(Rect::new(x0, y, x1 - x0, a - y));
            }
            y = y.max(b);
        }
        if y < surface.bottom() {
            out.push(Rect::new(x0, y, x1 - x0, surface.bottom() - y));
        }
    }
    out
}

/// Makes everything outside `rects` transparent in a capture of `area` (several areas
/// captured together, as ShareX's region mask).
pub fn mask_outside(bitmap: &mut lx_core::Bitmap, area: Rect, rects: &[Rect]) {
    let (w, h) = (bitmap.width() as i32, bitmap.height() as i32);
    let keep: Vec<Rect> = rects.iter().filter_map(|r| r.intersect(&area)).map(|r| Rect::new(r.x - area.x, r.y - area.y, r.w, r.h)).collect();
    let px = bitmap.bgra_mut();
    // Fully cleared, colour too, as ShareX starts from an empty image: a format or app that
    // ignores alpha must not show what was left out.
    for r in uncovered(Rect::new(0, 0, w, h), &keep) {
        for y in r.y..r.bottom() {
            let row = (y * w) as usize * 4;
            px[row + r.x as usize * 4..row + r.right() as usize * 4].fill(0);
        }
    }
}

/// A selection must be at least this big to capture (MinimumSize).
const MIN_SIZE: i32 = 5;
/// Keys other than Escape wait this long after the overlay opens (InputDelay).
const INPUT_DELAY: Duration = Duration::from_millis(500);

pub struct Session {
    pub purpose: Purpose,
    pub monitors: Vec<MonitorInfo>,
    /// What a click can snap to (windows, controls, client areas), in ShareX's order. None
    /// until the background listing arrives; until then nothing is hovered.
    snaps: Option<Vec<SnapRect>>,
    /// The top-level window the selection was picked from; dropped when the selection changes.
    picked_window: Option<u64>,
    hover_window: Option<u64>,
    pub opts: RegionOpts,
    /// The overlay follows the dark theme (labels).
    pub dark: bool,
    /// The last capture's areas, for CaptureLastRegion.
    pub last_regions: Vec<Rect>,
    /// Areas already picked in multi-region mode (the selection is the one being edited).
    regions: Vec<Rect>,
    /// On completion: every area captured (more than one in multi-region mode).
    pub completed: Vec<Rect>,
    /// The completion was the whole screen, a monitor or the last region: no window to name.
    whole: bool,
    /// Colour of the frozen frame under the pointer, with the position it was read at.
    /// The host reads this single pixel from the GPU when the pointer moves, which is
    /// far cheaper than copying whole frames to memory for a readout.
    pub pixel: Option<(Point, [u8; 4])>,
    pub cursor: Point,
    /// Ctrl and Shift as the focused overlay window last saw them (the others see neither).
    ctrl: bool,
    shift: bool,
    /// The last left press, for telling a double click.
    last_press: Option<(Instant, Point)>,
    /// The system's double-click time.
    pub double_click: Duration,
    /// The colour picker picks on a release that follows a press in the overlay.
    picker_armed: bool,
    /// The colour picker's options, and the pixel (and its colour, if read) at the press.
    pub picker: PickerOpts,
    pick: Option<(Point, Option<[u8; 4]>)>,
    pub selection: Option<Rect>,
    hover: Option<Rect>,
    interaction: Interaction,
    anchor: Point,
    press: Point,
    /// Ctrl was held at the last creation update (a Ctrl press while drawing moves the area).
    ctrl_was: bool,
    ctrl_moving: bool,
    last_creation: Point,
    swallow_right: bool,
    /// The window hovered when the button went down: captured if the drag stays too small.
    pressed_hover: Option<Rect>,
    /// The magnifier was scrolled away for this capture.
    magnifier_hidden: bool,
    opened: Instant,
    /// The magnifier's size or pixel count changed (saved into the options, as ShareX does).
    pub opts_changed: bool,
    pub outcome: Option<Outcome>,
    /// Bumped whenever something changed that every overlay window must redraw.
    pub revision: u64,
    /// The last ruler measurement: from and to, in desktop pixels.
    pub measured: Option<(Point, Point)>,
    /// The annotation toolbar and the shapes drawn on the screen (Capture region).
    pub annot: Annot,
}

impl Session {
    pub fn new(monitors: Vec<MonitorInfo>, cursor: Point) -> Self {
        let mut s = Self {
            monitors,
            snaps: None,
            picked_window: None,
            hover_window: None,
            opts: RegionOpts::default(),
            dark: true,
            last_regions: Vec::new(),
            regions: Vec::new(),
            completed: Vec::new(),
            whole: false,
            pixel: None,
            cursor,
            ctrl: false,
            shift: false,
            last_press: None,
            double_click: Duration::from_millis(500),
            picker_armed: false,
            picker: PickerOpts::default(),
            pick: None,
            selection: None,
            hover: None,
            interaction: Interaction::None,
            anchor: cursor,
            press: cursor,
            ctrl_was: false,
            ctrl_moving: false,
            last_creation: cursor,
            swallow_right: false,
            pressed_hover: None,
            magnifier_hidden: false,
            opened: Instant::now(),
            opts_changed: false,
            outcome: None,
            revision: 0,
            purpose: Purpose::Screenshot,
            measured: None,
            annot: Annot::default(),
        };
        s.update_hover();
        s
    }

    /// Sets the options, as the overlay opens (the magnifier's count normalised for its size).
    pub fn set_opts(&mut self, opts: RegionOpts, scaling: f32) {
        self.opts = opts;
        self.opts.magnifier_size = self.opts.magnifier_size.clamp(50, 500);
        self.opts.magnifier_count = normalize_count(self.opts.magnifier_count, self.opts.magnifier_size, scaling);
        self.update_hover();
        self.revision += 1;
    }

    fn desktop(&self) -> Rect {
        self.monitors.iter().fold(Rect::default(), |a, m| a.union(&m.rect))
    }

    fn monitor_at(&self, p: Point) -> Option<&MonitorInfo> {
        self.monitors.iter().find(|m| m.rect.contains(p))
    }

    /// The transparent window's own test: more than 5 pixels each way.
    fn transparent_valid(r: &Rect) -> bool {
        r.w > 5 && r.h > 5
    }

    fn capturable(r: &Rect) -> bool {
        r.w >= MIN_SIZE && r.h >= MIN_SIZE
    }

    fn valid_selection(&self) -> Option<Rect> {
        self.selection.filter(Self::capturable)
    }

    /// Multi-region mode: only for Capture region (ShareX allows it for no other caller).
    fn multi(&self) -> bool {
        self.opts.multi_region && self.purpose == Purpose::Screenshot
    }

    /// Quick capture: the first area completes on release (never in multi-region mode).
    fn quick(&self) -> bool {
        self.opts.quick_capture && !self.multi()
    }

    fn in_any_region(&self, p: Point) -> bool {
        self.valid_selection().is_some_and(|r| r.contains(p)) || self.regions.iter().any(|r| r.contains(p))
    }

    /// Multi-region mode: the selection joins the picked areas before a new one starts.
    fn stash_selection(&mut self) {
        if self.multi() {
            if let Some(sel) = self.valid_selection() {
                self.regions.push(sel);
                self.revision += 1;
            }
        }
    }

    /// The areas already picked in multi-region mode.
    pub fn regions(&self) -> &[Rect] {
        &self.regions
    }

    /// The hovered window while an area is selected (multi-region mode, idle).
    pub fn extra_hover(&self) -> Option<Rect> {
        let sel = self.valid_selection()?;
        self.hover.filter(|h| self.multi() && self.interaction == Interaction::None && *h != sel)
    }

    /// The listing of windows and controls arrived (ShareX builds it after the overlay opens).
    pub fn set_snaps(&mut self, snaps: Vec<SnapRect>) {
        self.snaps = Some(snaps);
        self.update_hover();
        self.revision += 1;
    }

    /// The first window, control or client area under the pointer, clipped to the desktop,
    /// with its window handle when it is a top-level window. Over the bare desktop: the
    /// monitor (LawyerX leaves the desktop window out so each monitor snaps on its own).
    fn hover_at(&self, p: Point) -> Option<(Rect, Option<u64>)> {
        if !self.opts.detect_windows {
            return None;
        }
        let snaps = self.snaps.as_ref()?;
        if let Some(s) = snaps.iter().find(|s| s.rect.contains(p)) {
            return s.rect.intersect(&self.desktop()).map(|r| (r, s.window.then_some(s.hwnd)));
        }
        self.monitor_at(p).map(|m| (m.rect, None))
    }

    /// The window a capture of `rect` came from, for naming (GetWindowInfo): the window it
    /// was picked from, else the first window holding the pointer (if inside) or the centre.
    pub fn window_for(&self, rect: &Rect) -> Option<u64> {
        if self.whole {
            return None;
        }
        if self.picked_window.is_some() {
            return self.picked_window;
        }
        if !self.opts.detect_windows {
            return None;
        }
        let p = if rect.contains(self.cursor) { self.cursor } else { Point::new(rect.x + rect.w / 2, rect.y + rect.h / 2) };
        self.snaps.as_ref()?.iter().find(|s| s.window && s.rect.contains(p)).map(|s| s.hwnd)
    }

    fn update_hover(&mut self) {
        let hover = if matches!(self.purpose, Purpose::ColorPicker | Purpose::Ruler | Purpose::Transparent) || self.annotating() {
            None
        } else if self.interaction == Interaction::None && (if self.multi() { !self.in_any_region(self.cursor) } else { self.valid_selection().is_none() }) {
            self.hover_at(self.cursor)
        } else {
            None
        };
        self.hover_window = hover.and_then(|h| h.1);
        let hover = hover.map(|h| h.0);
        if hover != self.hover {
            self.hover = hover;
            self.revision += 1;
        }
    }

    #[cfg(test)]
    /// The thing a plain click would capture right now.
    pub fn snap_target(&self) -> Option<Rect> {
        self.hover_at(self.cursor).map(|h| h.0)
    }

    /// The rectangle drawn: the selection when it has a size, else the hovered window.
    pub fn active(&self) -> Option<Rect> {
        match self.purpose {
            Purpose::ColorPicker => None,
            Purpose::Ruler => {
                if self.interaction == Interaction::Creating { self.selection } else { self.measured.map(|(a, b)| Rect::from_corners(a, b)) }
            }
            // Shown once it would be captured (larger than 5 x 5).
            Purpose::Transparent => self.selection.filter(Self::transparent_valid),
            _ => self.selection.filter(|r| r.w > 0 && r.h > 0).or(self.hover),
        }
    }

    pub fn pixel_at(&self, p: Point) -> Option<[u8; 4]> {
        self.pixel.filter(|(at, _)| *at == p).map(|(_, px)| px)
    }

    /// The colour last read, for the readout while the one under the pointer is on its way
    /// (so the label does not change shape on every move).
    fn shown_pixel(&self) -> Option<[u8; 4]> {
        self.pixel.map(|(_, px)| px)
    }

    /// The colour picker's result: the colour at the press, in the format for Ctrl or not.
    fn picked_text(&self, ctrl: bool) -> Option<String> {
        let (p, c) = self.pick.or(Some((self.cursor, None)))?;
        let c = c.or_else(|| self.pixel_at(p)).or_else(|| self.shown_pixel())?;
        Some(pixel_info(if ctrl { &self.picker.format_ctrl } else { &self.picker.format }, c, p.x, p.y))
    }

    /// Whether the colour under the pointer is shown: the colour picker, or custom info text.
    pub fn wants_pixel(&self) -> bool {
        self.purpose == Purpose::ColorPicker || self.opts.show_info && self.opts.custom_info.is_some()
    }

    fn nodes_visible(&self) -> bool {
        self.interaction == Interaction::None && !self.quick() && self.valid_selection().is_some() && !matches!(self.purpose, Purpose::Ruler | Purpose::Transparent)
    }

    fn node_at(&self, p: Point) -> Option<Node> {
        let sel = self.valid_selection()?;
        NODES.into_iter().find(|n| {
            let c = node_centre(&sel, *n);
            (p.x as f32 + 0.5 - c.0).abs() <= 7.5 && (p.y as f32 + 0.5 - c.1).abs() <= 7.5
        })
    }

    fn set_selection(&mut self, r: Option<Rect>) {
        let r = r.and_then(|r| r.intersect(&self.desktop()));
        if r != self.selection {
            self.selection = r;
            self.picked_window = None;
            self.revision += 1;
        }
    }

    fn complete(&mut self, r: Rect) {
        self.complete_many(vec![r]);
    }

    /// Completes with these areas (clipped to the desktop); the result is their bounds.
    fn complete_many(&mut self, rects: Vec<Rect>) {
        let d = self.desktop();
        let rects: Vec<Rect> = rects.iter().filter_map(|r| r.intersect(&d)).filter(|r| r.w > 0 && r.h > 0).collect();
        if let Some(first) = rects.first() {
            let bounds = rects.iter().fold(*first, |a, r| a.union(r));
            self.outcome = Some(Outcome::Region(bounds));
            self.completed = rects;
        }
    }

    /// The whole screen, a monitor or the last region: no window names the capture.
    fn complete_whole(&mut self, rects: Vec<Rect>) {
        self.whole = true;
        self.complete_many(rects);
        if self.outcome.is_none() {
            self.whole = false;
        }
    }

    /// Every picked area and the selection.
    fn complete_all(&mut self) {
        let mut all = self.regions.clone();
        all.extend(self.valid_selection());
        if all.len() > 1 {
            self.picked_window = None;
        }
        self.complete_many(all);
    }

    /// Completes with what is picked, or the hovered window when nothing is (TryCompleteSelection).
    fn try_complete(&mut self) {
        if self.valid_selection().is_none() && self.regions.is_empty() {
            if let Some(h) = self.hover {
                self.set_selection(Some(h));
                self.picked_window = self.hover_window;
            }
        }
        self.complete_all();
    }

    fn set_cursor(&mut self, p: Point, ctrl: bool, shift: bool) {
        let d = self.desktop();
        let p = Point::new(p.x.clamp(d.x, d.right() - 1), p.y.clamp(d.y, d.bottom() - 1));
        let moved = p != self.cursor;
        self.cursor = p;
        match self.interaction {
            Interaction::None => self.update_hover(),
            Interaction::PendingHover => {
                let (dx, dy) = ((p.x - self.press.x) as f64, (p.y - self.press.y) as f64);
                if (dx * dx + dy * dy).sqrt() >= 4.0 {
                    // The hovered window is forgotten; a new area starts from the press.
                    self.interaction = Interaction::Creating;
                    self.set_selection(None);
                    self.create(p, ctrl, shift);
                }
            }
            Interaction::Creating => self.create(p, ctrl, shift),
            Interaction::Moving { start, press } => {
                let (mut dx, mut dy) = (p.x - press.x, p.y - press.y);
                dx = dx.clamp(d.x - start.x, d.right() - start.right());
                dy = dy.clamp(d.y - start.y, d.bottom() - start.bottom());
                self.set_selection(Some(Rect::new(start.x + dx, start.y + dy, start.w, start.h)));
            }
            Interaction::Resizing { node, start, press } => self.set_selection(Some(resize(start, node, p.x - press.x, p.y - press.y))),
        }
        if moved {
            self.revision += 1;
        }
    }

    /// The area being drawn: anchor to pointer, both end pixels included; Shift makes a
    /// square; Ctrl moves the whole area (SelectionCreating).
    fn create(&mut self, p: Point, ctrl: bool, shift: bool) {
        // The transparent window knows no Ctrl or Shift.
        let (ctrl, shift) = if self.purpose == Purpose::Transparent { (false, false) } else { (ctrl, shift) };
        let d = self.desktop();
        if let Some(sel) = self.selection.filter(|r| r.w > 0 && r.h > 0) {
            if ctrl && (self.ctrl_moving || !self.ctrl_was) {
                self.ctrl_moving = true;
                let (mut dx, mut dy) = (p.x - self.last_creation.x, p.y - self.last_creation.y);
                dx = dx.clamp(d.x - sel.x, d.right() - sel.right());
                dy = dy.clamp(d.y - sel.y, d.bottom() - sel.bottom());
                self.anchor = Point::new(self.anchor.x + dx, self.anchor.y + dy);
                self.set_selection(Some(Rect::new(sel.x + dx, sel.y + dy, sel.w, sel.h)));
                self.last_creation = p;
                self.ctrl_was = ctrl;
                return;
            }
        }
        if !ctrl {
            self.ctrl_moving = false;
        }
        self.ctrl_was = ctrl;
        self.last_creation = p;
        let a = self.anchor;
        let end = if shift {
            let (dx, dy) = (p.x - a.x, p.y - a.y);
            let room_x = if dx < 0 { a.x - d.x } else { d.right() - 1 - a.x };
            let room_y = if dy < 0 { a.y - d.y } else { d.bottom() - 1 - a.y };
            let side = dx.abs().max(dy.abs()).min(room_x).min(room_y);
            Point::new(a.x + side * dx.signum().max(if dx == 0 { 1 } else { -1 }), a.y + side * dy.signum().max(if dy == 0 { 1 } else { -1 }))
        } else {
            p
        };
        self.set_selection(Some(Rect::from_corners(a, end)));
    }

    fn press(&mut self) {
        let p = self.cursor;
        let now = Instant::now();
        let double = self.last_press.is_some_and(|(t, q)| now.duration_since(t) <= self.double_click && (q.x - p.x).abs() <= 2 && (q.y - p.y).abs() <= 2);
        self.last_press = if double { None } else { Some((now, p)) };
        self.picker_armed = true;
        if matches!(self.purpose, Purpose::ColorPicker) {
            // The colour at the press is the one copied (ScreenColorPickerWindow).
            self.pick = Some((p, self.pixel_at(p)));
            return;
        }
        if matches!(self.purpose, Purpose::Ruler | Purpose::Transparent) {
            self.interaction = Interaction::Creating;
            self.anchor = p;
            self.press = p;
            self.set_selection(Some(Rect::new(p.x, p.y, 1, 1)));
            return;
        }
        if double && self.in_any_region(p) {
            self.complete_all();
            return;
        }
        if self.nodes_visible() {
            if let Some(node) = self.node_at(p) {
                // Measured from the node's centre, so the edge jumps to the pointer.
                let c = node_centre(&self.selection.unwrap(), node);
                self.interaction = Interaction::Resizing { node, start: self.selection.unwrap(), press: Point::new(c.0.round() as i32, c.1.round() as i32) };
                self.revision += 1;
                return;
            }
        }
        if let Some(sel) = self.valid_selection().filter(|r| r.contains(p)) {
            self.interaction = Interaction::Moving { start: sel, press: p };
            self.revision += 1;
            return;
        }
        // A picked area (topmost first) becomes the selection again, to be moved.
        if let Some(i) = self.regions.iter().rposition(|r| r.contains(p)) {
            let picked = self.regions.remove(i);
            self.stash_selection();
            self.set_selection(Some(picked));
            self.interaction = Interaction::Moving { start: picked, press: p };
            self.hover = None;
            self.revision += 1;
            return;
        }
        self.stash_selection();
        self.press = p;
        self.anchor = p;
        self.last_creation = p;
        self.ctrl_moving = false;
        // Ctrl held at the press does not move the area until it is pressed again.
        self.ctrl_was = self.ctrl;
        self.pressed_hover = self.hover;
        match self.hover {
            Some(h) => {
                self.set_selection(Some(h));
                self.picked_window = self.hover_window;
                self.interaction = Interaction::PendingHover;
            }
            None => {
                self.set_selection(None);
                self.interaction = Interaction::Creating;
            }
        }
        self.hover = None;
        self.revision += 1;
    }

    fn release(&mut self) {
        let was = self.interaction;
        if was == Interaction::None {
            return;
        }
        self.interaction = Interaction::None;
        self.ctrl_moving = false;
        if self.purpose == Purpose::Transparent {
            match self.selection.take().filter(Self::transparent_valid) {
                Some(r) => self.complete(r),
                None => self.revision += 1,
            }
            return;
        }
        if self.purpose == Purpose::Ruler {
            if let Some(r) = self.selection.take() {
                if r.w > 1 || r.h > 1 {
                    self.measured = Some((self.anchor, self.cursor));
                }
            }
            self.revision += 1;
            return;
        }
        if self.valid_selection().is_none() {
            // A drag too small to count that started on a hovered window: that window.
            let pick = self.pressed_hover.filter(|_| matches!(was, Interaction::Creating | Interaction::PendingHover));
            self.set_selection(pick.filter(Self::capturable));
        }
        self.pressed_hover = None;
        match self.valid_selection() {
            Some(sel) if self.quick() => self.complete(sel),
            Some(_) => {}
            None => self.update_hover(),
        }
        self.revision += 1;
    }

    /// The right button: cancels an area being drawn on press; its action runs on release.
    fn right_press(&mut self) {
        if matches!(self.interaction, Interaction::Creating | Interaction::PendingHover) {
            self.interaction = Interaction::None;
            self.set_selection(None);
            self.swallow_right = true;
            self.update_hover();
        }
    }

    fn right_release(&mut self) {
        if std::mem::take(&mut self.swallow_right) {
            return;
        }
        // The transparent window and the screen colour picker always cancel on a right click.
        if matches!(self.purpose, Purpose::Transparent | Purpose::ColorPicker) {
            self.outcome = Some(Outcome::Cancelled);
            return;
        }
        self.run(self.opts.right);
    }

    fn run(&mut self, action: RegionAction) {
        let p = self.cursor;
        match action {
            RegionAction::None => {}
            RegionAction::SwapToolType => self.swap_tool(),
            RegionAction::CancelCapture => self.outcome = Some(Outcome::Cancelled),
            RegionAction::RemoveShapeCancelCapture | RegionAction::RemoveShape => {
                if self.valid_selection().is_some_and(|r| r.contains(p)) {
                    self.set_selection(None);
                    self.update_hover();
                } else if let Some(i) = self.regions.iter().rposition(|r| r.contains(p)) {
                    self.regions.remove(i);
                    self.revision += 1;
                    self.update_hover();
                } else if action == RegionAction::RemoveShapeCancelCapture {
                    self.outcome = Some(Outcome::Cancelled);
                }
            }
            RegionAction::CaptureFullscreen => self.complete_whole(vec![self.desktop()]),
            RegionAction::CaptureActiveMonitor => {
                if let Some(m) = self.monitor_at(p).map(|m| m.rect) {
                    self.complete_whole(vec![m]);
                }
            }
            RegionAction::CaptureLastRegion => self.complete_whole(self.last_regions.clone()),
            RegionAction::CaptureSelection => self.try_complete(),
        }
    }

    /// Delete: the selection, else the last picked area.
    fn delete(&mut self) {
        if self.valid_selection().is_some() {
            self.set_selection(None);
        } else if self.regions.pop().is_some() {
            self.revision += 1;
        } else {
            return;
        }
        self.update_hover();
    }

    /// The wheel over the overlay: resize the magnifier (keeping its cell size) or zoom it
    /// (keeping its size); Ctrl swaps the two.
    fn wheel(&mut self, up: bool, ctrl: bool, scaling: f32) {
        if !self.opts.show_magnifier {
            return;
        }
        if self.magnifier_hidden {
            if up {
                self.magnifier_hidden = false;
                self.revision += 1;
            }
            return;
        }
        let zoom = self.opts.wheel_zooms != ctrl;
        let size = self.opts.magnifier_size.clamp(50, 500);
        let n = normalize_count(self.opts.magnifier_count, size, scaling);
        if zoom {
            self.opts.magnifier_count = normalize_count(n + if up { -2 } else { 2 }, size, scaling);
        } else {
            let n2 = n + if up { 2 } else { -2 };
            let new_size = (size as f64 / n as f64 * n2 as f64).round_ties_even() as i32;
            if new_size < 50 && size == 50 {
                self.magnifier_hidden = true;
                self.revision += 1;
                return;
            }
            let new_size = new_size.clamp(50, 500);
            if new_size == size {
                return;
            }
            self.opts.magnifier_size = new_size;
            self.opts.magnifier_count = normalize_count(n2.clamp(3, 35), new_size, scaling);
        }
        self.opts_changed = true;
        self.revision += 1;
    }
}

/// The centre of a resize node on a selection (no 0.5 offset), in desktop pixels.
fn node_centre(r: &Rect, n: Node) -> (f32, f32) {
    let (l, t, rr, b) = (r.x as f32, r.y as f32, (r.x + r.w) as f32, (r.y + r.h) as f32);
    let (cx, cy) = ((l + rr) / 2.0, (t + b) / 2.0);
    match n {
        Node::TopLeft => (l, t),
        Node::TopCenter => (cx, t),
        Node::TopRight => (rr, t),
        Node::RightCenter => (rr, cy),
        Node::BottomRight => (rr, b),
        Node::BottomCenter => (cx, b),
        Node::BottomLeft => (l, b),
        Node::LeftCenter => (l, cy),
    }
}

/// SelectionResizeNode.Resize: right and bottom edges add the delta; left and top move by it,
/// keeping at least one pixel.
fn resize(start: Rect, n: Node, dx: i32, dy: i32) -> Rect {
    let (mut l, mut t, mut r, mut b) = (start.x, start.y, start.x + start.w, start.y + start.h);
    let left = matches!(n, Node::TopLeft | Node::LeftCenter | Node::BottomLeft);
    let right = matches!(n, Node::TopRight | Node::RightCenter | Node::BottomRight);
    let top = matches!(n, Node::TopLeft | Node::TopCenter | Node::TopRight);
    let bottom = matches!(n, Node::BottomLeft | Node::BottomCenter | Node::BottomRight);
    if left {
        l += dx.min(start.w - 1);
    }
    if right {
        r = (r + dx).max(l + 1);
    }
    if top {
        t += dy.min(start.h - 1);
    }
    if bottom {
        b = (b + dy).max(t + 1);
    }
    Rect::new(l, t, r - l, b - t)
}

/// Width, height, length and angle of a ruler line from `a` to `b` (pixels inclusive, angle
/// counter-clockwise from the right, as on paper).
pub fn ruler_text(a: Point, b: Point) -> String {
    let r = Rect::from_corners(a, b);
    let (dx, dy) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
    let length = (dx * dx + dy * dy).sqrt();
    let angle = (-dy).atan2(dx).to_degrees();
    format!("W: {} H: {} Length: {:.1} px Angle: {:.1}°", r.w, r.h, length, angle)
}

fn hex(c: [u8; 4]) -> String {
    format!("#{:02X}{:02X}{:02X}", c[2], c[1], c[0])
}

/// ShareX's pixel info codes (CodeMenuEntryPixelInfo.Parse), replaced in its order. `c` is
/// BGRA.
pub fn pixel_info(format: &str, c: [u8; 4], x: i32, y: i32) -> String {
    let (r, g, b) = (c[2], c[1], c[0]);
    let mut s = format.to_string();
    // The codes are ASCII, so they are matched byte by byte (ignoring ASCII case) in the
    // text itself: lower-casing the whole text could change its length.
    fn find_ci(s: &str, pat: &str, from: usize) -> Option<usize> {
        let (b, p) = (s.as_bytes(), pat.as_bytes());
        (from..(b.len() + 1).saturating_sub(p.len())).find(|&i| b[i..i + p.len()].eq_ignore_ascii_case(p))
    }
    fn ci(s: &str, pat: &str, with: &str) -> String {
        let mut out = String::new();
        let mut i = 0;
        while let Some(at) = find_ci(s, pat, i) {
            out.push_str(&s[i..at]);
            out.push_str(with);
            i = at + pat.len();
        }
        out.push_str(&s[i..]);
        out
    }
    for (code, v) in [("$r255", r), ("$g255", g), ("$b255", b)] {
        s = ci(&s, code, &v.to_string());
    }
    for (code, v) in [("$rHEX", r), ("$gHEX", g), ("$bHEX", b)] {
        s = s.replace(code, &format!("{v:02X}"));
    }
    for (code, v) in [("$rhex", r), ("$ghex", g), ("$bhex", b)] {
        s = ci(&s, code, &format!("{v:02x}"));
    }
    s = s.replace("$HEX", &format!("{r:02X}{g:02X}{b:02X}"));
    s = ci(&s, "$hex", &format!("{r:02x}{g:02x}{b:02x}"));
    let (cc, m, yy, k) = if (r, g, b) == (0, 0, 0) {
        (0.0, 0.0, 0.0, 1.0)
    } else {
        let (c1, m1, y1) = (1.0 - r as f64 / 255.0, 1.0 - g as f64 / 255.0, 1.0 - b as f64 / 255.0);
        let k = c1.min(m1).min(y1);
        ((c1 - k) / (1.0 - k), (m1 - k) / (1.0 - k), (y1 - k) / (1.0 - k), k)
    };
    let pct = |v: f64| {
        let v = (v * 100.0 * 100.0).round() / 100.0;
        if v.fract() == 0.0 { format!("{}", v as i64) } else { format!("{v}") }
    };
    for (code, v) in [("$c100", cc), ("$m100", m), ("$y100", yy), ("$k100", k)] {
        s = ci(&s, code, &pct(v));
    }
    s = ci(&s, "$name", crate::colors::name_of(r, g, b));
    s = ci(&s, "$x", &x.to_string());
    s = ci(&s, "$y", &y.to_string());
    s = ci(&s, "$n", "\n");
    // $r1{n}: 0..1 with n decimals.
    for (code, v) in [("$r1{", r), ("$g1{", g), ("$b1{", b)] {
        while let Some(at) = find_ci(&s, code, 0) {
            let rest = &s[at + code.len()..];
            let Some(close) = rest.find('}') else { break };
            let n: usize = rest[..close].trim().parse::<usize>().unwrap_or(3).min(15);
            let value = format!("{:.*}", n, v as f64 / 255.0);
            s = format!("{}{}{}", &s[..at], value, &rest[close + 1..]);
        }
    }
    for (code, v) in [("$r1", r), ("$g1", g), ("$b1", b)] {
        s = ci(&s, code, &format!("{:.3}", v as f64 / 255.0));
    }
    for (code, v) in [("$r", r), ("$g", g), ("$b", b)] {
        s = ci(&s, code, &v.to_string());
    }
    s
}

/// Textures of one monitor's frozen frame: smooth for the full view, nearest for the loupe.
#[derive(Clone, Copy)]
pub struct FrameTex {
    pub linear: TextureId,
    pub nearest: TextureId,
}

/// Requests the window host must carry out, because egui cannot.
#[derive(Default)]
pub struct Effects {
    /// Move the OS cursor by this many pixels (arrow-key nudging).
    pub nudge: Option<(i32, i32)>,
}

/// The overlay's colours: the accent, its halo (black or white, whichever contrasts more),
/// and the label colours of the theme.
struct Ink {
    accent: Color32,
    halo: Color32,
    label_bg: Color32,
    label_border: Color32,
    label_text: Color32,
}

fn ink(dark: bool) -> Ink {
    let sx = crate::sx::Sx::of(dark);
    let accent = sx.accent;
    // WCAG contrast of the accent against black and white.
    let lin = |c: u8| {
        let c = c as f64 / 255.0;
        if c <= 0.03928 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    let l = 0.2126 * lin(accent.r()) + 0.7152 * lin(accent.g()) + 0.0722 * lin(accent.b());
    let halo = if (l + 0.05) / 0.05 >= 1.05 / (l + 0.05) { Color32::BLACK } else { Color32::WHITE };
    Ink { accent, halo, label_bg: sx.bg_main, label_border: sx.border, label_text: sx.text }
}

/// Draws a typical opening frame for `monitor` with no captured image (the pointer's
/// crosshair, magnifier, colour and position labels, the annotation toolbar), so that the
/// window's first real frame finds its glyphs, icons and buffers already made.
pub fn warm_up(ui: &mut egui::Ui, monitor: &MonitorInfo) {
    let r = monitor.rect;
    let at = Point::new(r.x + r.w / 2, r.y + r.h / 2);
    let mut s = Session::new(vec![monitor.clone()], at);
    s.pixel = Some((at, [128, 128, 128, 255]));
    s.annot.enabled = true;
    s.set_opts(RegionOpts { screen_crosshair: true, ..Default::default() }, monitor.scale);
    draw(ui, &mut s, monitor, None, &mut Effects::default());
}

/// Draws one monitor's overlay window and feeds its input into the session.
pub fn draw(ui: &mut egui::Ui, s: &mut Session, monitor: &MonitorInfo, tex: Option<FrameTex>, fx: &mut Effects) {
    let ppp = ui.ctx().pixels_per_point();
    let origin = monitor.rect;
    let full = ui.max_rect();
    let to_local = |p: (f32, f32)| -> Pos2 { pos2((p.0 - origin.x as f32) / ppp, (p.1 - origin.y as f32) / ppp) };
    let rect_local = |r: Rect| -> ERect { ERect::from_min_max(to_local((r.x as f32, r.y as f32)), to_local((r.right() as f32, r.bottom() as f32))) };

    // ---- input ----
    let ready = s.opened.elapsed() >= INPUT_DELAY;
    let input = ui.input(|i| {
        let mut nudge = (0, 0);
        let step = if i.modifiers.shift { 10 } else { 1 };
        for (key, dx, dy) in [(egui::Key::ArrowLeft, -1, 0), (egui::Key::ArrowRight, 1, 0), (egui::Key::ArrowUp, 0, -1), (egui::Key::ArrowDown, 0, 1)] {
            if i.key_pressed(key) {
                nudge = (nudge.0 + dx * step, nudge.1 + dy * step);
            }
        }
        let pressed = |b| i.pointer.button_pressed(b);
        let released = |b| i.pointer.button_released(b);
        // One step per wheel notch, as ShareX reads PointerWheelChanged.
        let wheel: f32 = i.raw.events.iter().filter_map(|e| if let egui::Event::MouseWheel { delta, .. } = e { Some(delta.y) } else { None }).find(|d| *d != 0.0).unwrap_or(0.0);
        (
            i.pointer.latest_pos(),
            (pressed(egui::PointerButton::Primary), released(egui::PointerButton::Primary)),
            (pressed(egui::PointerButton::Secondary), released(egui::PointerButton::Secondary)),
            (pressed(egui::PointerButton::Middle), pressed(egui::PointerButton::Extra1), pressed(egui::PointerButton::Extra2)),
            (wheel, i.focused, i.modifiers.ctrl, i.modifiers.shift),
            (i.key_released(egui::Key::Escape) || i.key_pressed(egui::Key::Escape) && matches!(s.purpose, Purpose::ColorPicker | Purpose::Transparent), i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Space), i.key_pressed(egui::Key::Backtick), i.key_pressed(egui::Key::Delete), i.key_pressed(egui::Key::C) || crate::widgets::copy_pressed(i), nudge),
        )
    });
    let (pos, (l_down, l_up), (r_down, r_up), (m_down, x1_down, x2_down), (scroll, focused, ctrl, shift), (escape, enter, space, tilde, delete, key_c, nudge)) = input;

    // Only the focused window sees the keyboard; the others would report Ctrl and Shift as up.
    if focused && (ctrl, shift) != (s.ctrl, s.shift) {
        (s.ctrl, s.shift) = (ctrl, shift);
        if s.interaction == Interaction::Creating {
            // Shift or Ctrl pressed or let go while drawing apply at once.
            let p = s.cursor;
            s.create(p, ctrl, shift);
        }
    }
    // The transparent window knows no Ctrl or Shift.
    let (ctrl, shift) = if s.purpose == Purpose::Transparent { (false, false) } else { (s.ctrl, s.shift) };
    if let Some(pos) = pos {
        let p = Point::new(origin.x + (pos.x * ppp).floor() as i32, origin.y + (pos.y * ppp).floor() as i32);
        s.set_cursor(p, ctrl, shift);
    }
    // The annotation toolbar, drawn above everything; presses on it are its own.
    let mut top = ui.new_child(egui::UiBuilder::new().layer_id(egui::LayerId::new(egui::Order::Foreground, ui.scope_id().with("rc-toolbar"))).max_rect(full));
    let bar = annot::toolbar(&mut top, s, monitor, ppp, ready);
    // Presses on the toolbar are its own; releases always go through, so a region drag that
    // ends over it still finishes.
    let (l_down, r_down, m_down, x1_down, x2_down, scroll) = if bar.over { (false, false, false, false, false, 0.0) } else { (l_down, r_down, m_down, x1_down, x2_down, scroll) };
    if l_down {
        // The first press anywhere stops the toolbar following the pointer.
        s.annot.following = false;
    }
    if l_up {
        s.annot.bar_drag = None;
    }
    let annotating = s.annotating();
    if annotating {
        annot::pointer(s, l_down, l_up, r_down, r_up);
    }
    let (l_down, l_up, r_down, r_up) = if annotating { (false, false, false, false) } else { (l_down, l_up, r_down, r_up) };
    if l_down {
        s.press();
    }
    if l_up {
        if s.purpose == Purpose::ColorPicker && std::mem::take(&mut s.picker_armed) {
            if let Some(text) = s.picked_text(ctrl) {
                s.outcome = Some(Outcome::Color(text));
            }
        }
        s.release();
    }
    if r_down {
        s.right_press();
    }
    if r_up {
        s.right_release();
    }
    // The colour picker and ruler have no area for these to act on.
    if !matches!(s.purpose, Purpose::ColorPicker | Purpose::Ruler | Purpose::Transparent) {
        for (down, action) in [(m_down, s.opts.middle), (x1_down, s.opts.x1), (x2_down, s.opts.x2)] {
            if !down {
                continue;
            }
            if annotating && matches!(action, RegionAction::RemoveShape | RegionAction::RemoveShapeCancelCapture) {
                annot::button_action(s, action);
            } else {
                s.run(action);
            }
        }
    }
    // The colour picker and the transparent window have no region magnifier to resize; nor
    // does the annotation tool, which hides it.
    if scroll != 0.0 && !annotating && !matches!(s.purpose, Purpose::ColorPicker | Purpose::Transparent) {
        s.wheel(scroll > 0.0, ctrl, ppp);
    }
    if escape && (!annotating || annot::escape(s)) {
        s.outcome = Some(Outcome::Cancelled);
    }
    let ruler_line = if s.purpose == Purpose::Ruler { (s.interaction == Interaction::Creating).then_some((s.anchor, s.cursor)).or(s.measured) } else { None };
    if ready {
        match s.purpose {
            Purpose::Ruler => {
                if enter || key_c {
                    if let Some((a, b)) = ruler_line {
                        s.outcome = Some(Outcome::Text(ruler_text(a, b)));
                    }
                }
            }
            // No other keys in the transparent window.
            Purpose::Transparent => {}
            Purpose::ColorPicker => {
                // LawyerX also takes Enter or C, copying the colour under the pointer.
                if enter || key_c {
                    s.pick = None;
                    if let Some(text) = s.picked_text(ctrl) {
                        s.outcome = Some(Outcome::Color(text));
                    }
                }
            }
            _ => {
                if enter {
                    s.try_complete();
                }
                // Space, ~ and Delete belong to the region tool; Delete removes the selected
                // drawing in the annotation tool.
                if space && !annotating {
                    let d = s.desktop();
                    s.complete_whole(vec![d]);
                }
                if tilde && !annotating {
                    s.run(RegionAction::CaptureActiveMonitor);
                }
                if delete {
                    if annotating {
                        annot::delete(s);
                    } else {
                        s.delete();
                    }
                }
            }
        }
        if nudge != (0, 0) && !annotating {
            fx.nudge = Some(nudge);
        }
    }
    let over_node = s.nodes_visible() && s.node_at(s.cursor).is_some();
    ui.ctx().set_cursor_icon(match s.interaction {
        Interaction::Moving { .. } | Interaction::Resizing { .. } => egui::CursorIcon::Grabbing,
        _ if over_node => egui::CursorIcon::Grab,
        _ => egui::CursorIcon::Crosshair,
    });

    // ---- paint ----
    let painter = ui.painter().clone();
    if let Some(t) = tex {
        painter.image(t.linear, full, ERect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
    }
    annot::paint(&painter, s, origin, ppp);
    // While annotating, the region layer (dim, outlines) shows only with quick capture off
    // and an area picked.
    let region_layer = !s.annotating() || (!s.quick() && s.valid_selection().is_some());
    let ink = ink(s.dark);
    let px = 1.0 / ppp;

    // Dim, leaving the active area clear (unless "dim all except selection" and nothing is
    // selected yet).
    let alpha = s.opts.dim_alpha();
    let active = s.active();
    // The screen colour picker is a clear window over the desktop: no dim.
    if alpha > 0 && region_layer && !matches!(s.purpose, Purpose::ColorPicker | Purpose::Transparent) {
        let dim = Color32::from_black_alpha(alpha);
        let pending = matches!(s.interaction, Interaction::PendingHover) || s.valid_selection().is_none() && s.interaction == Interaction::None;
        // Picked areas are never dimmed; the extra hover only without "dim all except selection".
        let mut holes: Vec<Rect> = s.regions().to_vec();
        if !(s.opts.dim_all_except_selection && pending) {
            holes.extend(active);
        }
        if !s.opts.dim_all_except_selection {
            holes.extend(s.extra_hover());
        }
        for r in uncovered(origin, &holes) {
            painter.rect_filled(rect_local(r), 0.0, dim);
        }
    }

    // The "ant" outline through the outermost pixels: accent, then the halo's dashes.
    // Lines are level or upright, from `a` to `b` (desktop pixels, `a` first). Only the part on
    // this monitor is drawn, with the dashes still counted from `a`.
    // The transparent window's outline is white with black dashes.
    let transparent = s.purpose == Purpose::Transparent;
    let solid = if transparent { Color32::WHITE } else { ink.accent };
    let dash_stroke = Stroke::new(px, if transparent { Color32::BLACK } else { ink.halo.gamma_multiply(230.0 / 255.0) });
    let ant = |a: (f32, f32), b: (f32, f32)| {
        let (ol, ot, or, ob) = (origin.x as f32, origin.y as f32, origin.right() as f32, origin.bottom() as f32);
        let level = a.1 == b.1;
        let (fixed, s0, s1, lo, hi, flo, fhi) = if level { (a.1, a.0, b.0, ol, or, ot, ob) } else { (a.0, a.1, b.1, ot, ob, ol, or) };
        let (c0, c1) = (s0.max(lo), s1.min(hi));
        if fixed < flo || fixed > fhi || c1 < c0 {
            return;
        }
        let pt = |t: f32| if level { to_local((t, fixed)) } else { to_local((fixed, t)) };
        painter.line_segment([pt(c0), pt(c1)], Stroke::new(px, solid));
        let mut d0 = s0 + ((c0 - s0) / 10.0).floor() * 10.0;
        while d0 <= c1 {
            let (x0, x1) = (d0.max(c0), (d0 + 5.0).min(c1));
            if x1 > x0 {
                painter.line_segment([pt(x0), pt(x1)], dash_stroke);
            }
            d0 += 10.0;
        }
    };
    let outline = |a: Rect| {
        if a.intersect(&origin).is_none() {
            return;
        }
        let (l, t) = (a.x as f32 + 0.5, a.y as f32 + 0.5);
        let (r, b) = (l + (a.w - 1).max(0) as f32, t + (a.h - 1).max(0) as f32);
        ant((l, t), (r, t));
        ant((l, t), (l, b));
        ant((r, t), (r, b));
        ant((l, b), (r, b));
    };
    let active = active.filter(|_| region_layer);
    if region_layer {
        for r in s.regions() {
            outline(*r);
        }
        if let Some(h) = s.extra_hover() {
            outline(h);
        }
    }
    if let Some(a) = active {
        outline(a);
        if let Some((p, q)) = ruler_line {
            let (lp, lq) = (to_local((p.x as f32 + 0.5, p.y as f32 + 0.5)), to_local((q.x as f32 + 0.5, q.y as f32 + 0.5)));
            painter.line_segment([lp, lq], Stroke::new(3.0 * px, ink.halo));
            painter.line_segment([lp, lq], Stroke::new(px, ink.accent));
        }
    }
    // The centre crosshair of a selection: a 21 px pixel cross, halo then accent.
    if let Some(sel) = s.selection.filter(|r| r.w > 0 && r.h > 0 && s.opts.center_crosshair && !matches!(s.purpose, Purpose::Ruler | Purpose::Transparent)) {
        let (cx, cy) = (((sel.x as f32 + sel.right() as f32) / 2.0).floor(), ((sel.y as f32 + sel.bottom() as f32) / 2.0).floor());
        for (dx, colour) in [(-1.0, ink.halo), (0.0, ink.accent)] {
            let (x, y) = (cx + dx, cy + dx);
            painter.rect_filled(ERect::from_min_max(to_local((x - 10.0, y)), to_local((x + 11.0, y + 1.0))), 0.0, colour);
            painter.rect_filled(ERect::from_min_max(to_local((x, y - 10.0)), to_local((x + 1.0, y + 11.0))), 0.0, colour);
        }
    }
    // The screen crosshair: across every monitor, with a 5 px gap around the pointer.
    if s.opts.screen_crosshair && !s.annotating() && !matches!(s.purpose, Purpose::ColorPicker | Purpose::Transparent) {
        let d = s.desktop();
        let (x, y) = (s.cursor.x as f32 + 0.5, s.cursor.y as f32 + 0.5);
        let (l, t, r, b) = (d.x as f32, d.y as f32, d.right() as f32, d.bottom() as f32);
        for (a, z) in [((l, y), (x - 5.0, y)), ((x + 5.0, y), (r, y)), ((x, t), (x, y - 5.0)), ((x, y + 5.0), (x, b))] {
            if z.0 > a.0 || z.1 > a.1 {
                ant(a, z);
            }
        }
    }
    // Resize nodes: 15 px white circles with a soft shadow.
    if s.nodes_visible() {
        let sel = s.selection.unwrap();
        for n in NODES {
            let c = to_local(node_centre(&sel, n));
            let r = 7.5 * px;
            let shadow = egui::epaint::Shadow { offset: [0, 0], blur: (8.0 * px).round().max(1.0) as u8, spread: 0, color: Color32::from_black_alpha(0x64) };
            painter.add(shadow.as_shape(ERect::from_center_size(c, vec2(15.0 * px, 15.0 * px)), CornerRadius::same(255)));
            painter.circle_filled(c, r, Color32::WHITE);
        }
    }

    // ---- HUD: magnifier and pointer info, then the selection size label ----
    let cursor_here = origin.contains(s.cursor);
    let busy = matches!(s.interaction, Interaction::Moving { .. } | Interaction::Resizing { .. });
    let _ = busy;
    if s.annotating() {
        // The magnifier and the size label are hidden in the annotation tool.
    } else if cursor_here && s.purpose == Purpose::ColorPicker {
        draw_picker_card(&painter, s, monitor, tex, to_local((s.cursor.x as f32, s.cursor.y as f32)), full, ppp);
    } else if cursor_here && !transparent {
        let info = s.opts.show_info.then(|| match (&s.opts.custom_info, s.shown_pixel()) {
            (Some(f), Some(c)) if !f.is_empty() => pixel_info(f, c, s.cursor.x, s.cursor.y),
            (Some(_), Some(c)) => format!("RGB: {}, {}, {}\nHex: {}\nX: {} Y: {}", c[2], c[1], c[0], &hex(c)[1..], s.cursor.x, s.cursor.y),
            (Some(_), None) => format!("X: {} Y: {}", s.cursor.x, s.cursor.y),
            (None, _) if s.purpose == Purpose::ColorPicker => match s.shown_pixel() {
                Some(c) => format!("X: {} Y: {}\nR: {} G: {} B: {}\nHex: {}", s.cursor.x, s.cursor.y, c[2], c[1], c[0], hex(c)),
                None => format!("X: {} Y: {}", s.cursor.x, s.cursor.y),
            },
            (None, _) => format!("X: {} Y: {}", s.cursor.x, s.cursor.y),
        });
        let magnifier = s.opts.show_magnifier && !s.magnifier_hidden;
        let c = to_local((s.cursor.x as f32, s.cursor.y as f32));
        draw_hud(&painter, s, monitor, tex.filter(|_| magnifier), c, full, ppp, info.as_deref(), &ink);
    }
    if s.opts.show_info && !s.annotating() && !matches!(s.purpose, Purpose::ColorPicker | Purpose::Transparent) {
        if let Some(a) = active {
            let text = match ruler_line {
                Some((p, q)) => ruler_text(p, q),
                None => format!("X: {} Y: {} W: {} H: {}", a.x, a.y, a.w.max(1), a.h.max(1)),
            };
            // Below the area if it fits on the monitor holding its bottom-left; else above it, on
            // the monitor holding its top-left. Decided once for the desktop, so only one
            // monitor draws it.
            let size = label_size(&painter, &text);
            let mon_of = |p: Point| s.monitors.iter().find(|m| m.rect.contains(p));
            let bottom_left = Point::new(a.x, a.bottom().max(a.y + 1) - 1);
            let place = match mon_of(bottom_left) {
                Some(m) if a.bottom() as f32 + (8.0 + size.y) * m.scale <= m.rect.bottom() as f32 => Some((m.rect, true)),
                _ => mon_of(Point::new(a.x, a.y)).or_else(|| s.monitors.iter().find(|m| a.intersect(&m.rect).is_some())).map(|m| (m.rect, false)),
            };
            if let Some((_, below)) = place.filter(|(r, _)| *r == origin) {
                let y = if below { rect_local(a).max.y + 8.0 } else { rect_local(a).min.y - size.y };
                label(&painter, &text, pos2(rect_local(a).min.x, y), full, false, &ink);
            }
        }
    }
}

const LABEL_PAD: egui::Vec2 = vec2(7.0, 4.0);

fn label_size(painter: &egui::Painter, text: &str) -> egui::Vec2 {
    painter.layout(text.to_string(), theme::semibold(12.0), Color32::WHITE, f32::INFINITY).size() + LABEL_PAD * 2.0 + vec2(2.0, 2.0)
}

/// ShareX's HUD label: padding 7,4, radius 5, the main background, a 1 px border, 12 px
/// semibold text. Kept inside `bounds`.
fn label(painter: &egui::Painter, text: &str, at: Pos2, bounds: ERect, centred: bool, ink: &Ink) -> ERect {
    let galley = painter.layout(text.to_string(), theme::semibold(12.0), ink.label_text, f32::INFINITY);
    let size = galley.size() + LABEL_PAD * 2.0 + vec2(2.0, 2.0);
    let x = at.x.clamp(bounds.min.x, (bounds.max.x - size.x).max(bounds.min.x));
    let y = at.y.clamp(bounds.min.y, (bounds.max.y - size.y).max(bounds.min.y));
    let rect = ERect::from_min_size(pos2(x.round(), y.round()), size);
    painter.rect_filled(rect, CornerRadius::same(5), ink.label_bg);
    painter.rect_stroke(rect, CornerRadius::same(5), Stroke::new(1.0, ink.label_border), StrokeKind::Inside);
    let gx = if centred { rect.center().x - galley.size().x / 2.0 } else { rect.min.x + 1.0 + LABEL_PAD.x };
    painter.galley(pos2(gx, rect.min.y + 1.0 + LABEL_PAD.y), galley, ink.label_text);
    rect
}

/// The magnifier panel beside the pointer: the magnifier, then the pointer info under it, 10
/// apart; 18 from the pointer, flipped left or up when it would leave the monitor.
#[allow(clippy::too_many_arguments)]
fn draw_hud(painter: &egui::Painter, s: &Session, monitor: &MonitorInfo, tex: Option<FrameTex>, c: Pos2, full: ERect, ppp: f32, info: Option<&str>, ink: &Ink) {
    let size = s.opts.magnifier_size.clamp(50, 500) as f32;
    let outer = size + 2.0;
    let info_size = info.map(|t| label_size(painter, t)).unwrap_or(egui::Vec2::ZERO);
    let mag_h = if tex.is_some() { outer } else { 0.0 };
    let w = if tex.is_some() { outer.max(info_size.x) } else { info_size.x };
    let h = mag_h + if tex.is_some() && info.is_some() { 10.0 } else { 0.0 } + info_size.y;
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let offset = 18.0;
    let mut x = c.x + offset;
    if x + w > full.max.x {
        x = c.x - w - offset;
    }
    let mut y = c.y + offset;
    if y + h > full.max.y {
        y = c.y - h - offset;
    }
    x = x.clamp(full.min.x, (full.max.x - w).max(full.min.x));
    y = y.clamp(full.min.y, (full.max.y - h).max(full.min.y));
    let (x, y) = ((x * ppp).round() / ppp, (y * ppp).round() / ppp);
    if let Some(tex) = tex {
        let box_ = ERect::from_min_size(pos2(x + (w - outer) / 2.0, y), vec2(outer, outer));
        draw_magnifier(painter, s, monitor, tex, box_, ppp, ink);
    }
    if let Some(t) = info {
        let at = pos2(x + (w - info_size.x) / 2.0, y + mag_h + if tex.is_some() { 10.0 } else { 0.0 });
        label(painter, t, at, full, true, ink);
    }
}

/// ShareX's screen colour picker card beside the pointer (ScreenColorPickerWindow): 15 x 15
/// pixels at 9 points each with a white centre marker, then the colour swatch and the info
/// text. 18 from the pointer, flipped left or up when it would leave the monitor.
fn draw_picker_card(painter: &egui::Painter, s: &Session, monitor: &MonitorInfo, tex: Option<FrameTex>, c: Pos2, full: ERect, ppp: f32) {
    let sx = crate::sx::Sx::of(s.dark);
    let colour = s.shown_pixel();
    let text = colour.map(|px| pixel_info(&s.picker.info_text, px, s.cursor.x, s.cursor.y)).unwrap_or_else(|| "#000000".into());
    let galley = painter.layout(text, theme::semibold(14.0), sx.text, 240.0);
    let mag = s.picker.show_magnifier && tex.is_some();
    let row = vec2(28.0 + 8.0 + galley.size().x, galley.size().y.max(28.0));
    let inner = vec2(if mag { row.x.max(136.0) } else { row.x }, row.y + if mag { 136.0 + 8.0 } else { 0.0 });
    let size = inner + vec2(18.0, 18.0);
    let mut x = c.x + 18.0;
    if x + size.x > full.max.x {
        x = c.x - size.x - 18.0;
    }
    let mut y = c.y + 18.0;
    if y + size.y > full.max.y {
        y = c.y - size.y - 18.0;
    }
    x = x.clamp(full.min.x, (full.max.x - size.x).max(full.min.x));
    y = y.clamp(full.min.y, (full.max.y - size.y).max(full.min.y));
    let card = ERect::from_min_size(pos2((x * ppp).round() / ppp, (y * ppp).round() / ppp), size);
    let shadow = egui::epaint::Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(0x66) };
    painter.add(shadow.as_shape(card, CornerRadius::same(8)));
    painter.rect_filled(card, CornerRadius::same(8), sx.bg_main);
    painter.rect_stroke(card, CornerRadius::same(8), Stroke::new(1.0, sx.border), StrokeKind::Inside);
    let content = card.shrink(9.0);
    let mut top = content.min.y;
    if let (true, Some(tex)) = (mag, tex) {
        let panel = ERect::from_min_size(pos2(content.min.x, top), vec2(136.0, 136.0));
        let img = ERect::from_center_size(panel.center(), vec2(135.0, 135.0));
        let (mw, mh) = (monitor.rect.w as f32, monitor.rect.h as f32);
        let (lx, ly) = ((s.cursor.x - monitor.rect.x - 7) as f32, (s.cursor.y - monitor.rect.y - 7) as f32);
        // Pixels beyond the monitor are black, as a screen copy there would be.
        painter.rect_filled(img, 0.0, Color32::BLACK);
        let (u0, v0) = (lx.max(0.0), ly.max(0.0));
        let (u1, v1) = ((lx + 15.0).min(mw), (ly + 15.0).min(mh));
        if u1 > u0 && v1 > v0 {
            let cell = 135.0 / 15.0;
            let part = ERect::from_min_max(pos2(img.min.x + (u0 - lx) * cell, img.min.y + (v0 - ly) * cell), pos2(img.min.x + (u1 - lx) * cell, img.min.y + (v1 - ly) * cell));
            painter.image(tex.nearest, part, ERect::from_min_max(pos2(u0 / mw, v0 / mh), pos2(u1 / mw, v1 / mh)), Color32::WHITE);
        }
        let marker = ERect::from_center_size(panel.center(), vec2(11.0, 11.0));
        painter.rect_stroke(marker, 0.0, Stroke::new(1.0, Color32::from_black_alpha(0xCC)), StrokeKind::Outside);
        painter.rect_stroke(marker, 0.0, Stroke::new(1.0, Color32::WHITE), StrokeKind::Inside);
        top += 136.0 + 8.0;
    }
    let swatch = ERect::from_min_size(pos2(content.min.x, top + (row.y - 28.0) / 2.0), vec2(28.0, 28.0));
    let fill = colour.map(|px| Color32::from_rgb(px[2], px[1], px[0])).unwrap_or(Color32::BLACK);
    painter.rect_filled(swatch, CornerRadius::same(4), fill);
    painter.rect_stroke(swatch, CornerRadius::same(4), Stroke::new(1.0, sx.border), StrokeKind::Inside);
    let gy = top + (row.y - galley.size().y) / 2.0;
    painter.galley(pos2(swatch.max.x + 8.0, gy), galley, sx.text);
}

/// The magnifier (MagnifierPixelGrid): `count` x `count` pixels around the pointer, nearest
/// neighbour, in a white ring with a black edge; the grid, the tinted centre row and column,
/// and the centre pixel outlined black then white.
fn draw_magnifier(painter: &egui::Painter, s: &Session, monitor: &MonitorInfo, tex: FrameTex, box_: ERect, ppp: f32, ink: &Ink) {
    let size = box_.width() - 2.0;
    let content = box_.shrink(1.0);
    let count = normalize_count(s.opts.magnifier_count, s.opts.magnifier_size.clamp(50, 500), ppp);
    let half = count / 2;
    let (mw, mh) = (monitor.rect.w as f32, monitor.rect.h as f32);
    let lx = (s.cursor.x - monitor.rect.x - half) as f32;
    let ly = (s.cursor.y - monitor.rect.y - half) as f32;
    let uv = ERect::from_min_max(pos2(lx / mw, ly / mh), pos2((lx + count as f32) / mw, (ly + count as f32) / mh));
    let round = !s.opts.square_magnifier;
    let centre = box_.center();
    if round {
        painter.circle_filled(centre, box_.width() / 2.0, Color32::WHITE);
        // The pixels, as a textured disc.
        let uv_at = |p: Pos2| pos2(uv.min.x + (p.x - content.min.x) / size * uv.width(), uv.min.y + (p.y - content.min.y) / size * uv.height());
        let mut mesh = egui::Mesh::with_texture(tex.nearest);
        let segments = 96u32;
        let radius = size / 2.0;
        mesh.vertices.push(egui::epaint::Vertex { pos: centre, uv: uv_at(centre), color: Color32::WHITE });
        for k in 0..=segments {
            let a = k as f32 / segments as f32 * std::f32::consts::TAU;
            let p = centre + vec2(a.cos(), a.sin()) * radius;
            mesh.vertices.push(egui::epaint::Vertex { pos: p, uv: uv_at(p), color: Color32::WHITE });
            if k > 0 {
                mesh.indices.extend_from_slice(&[0, k, k + 1]);
            }
        }
        painter.add(egui::Shape::mesh(mesh));
    } else {
        painter.rect_filled(box_, 0.0, Color32::WHITE);
        painter.image(tex.nearest, content, uv, Color32::WHITE);
    }
    // The grid in physical pixels, clipped to the disc for the round magnifier.
    let clip = if round { None } else { Some(content) };
    let radius = size / 2.0;
    let inside = |r: ERect| -> Option<ERect> {
        match clip {
            Some(c) => Some(r.intersect(c)).filter(|r| r.is_positive()),
            None => Some(r),
        }
    };
    let snap = |v: f32| (v * ppp).round() / ppp;
    let edge = |k: i32, from: f32| snap(from + k as f32 * size / count as f32);
    let (left, top, right, bottom) = (snap(content.min.x), snap(content.min.y), snap(content.max.x), snap(content.max.y));
    let c = half;
    let (cl, cr) = (edge(c, content.min.x), edge(c + 1, content.min.x));
    let (ct, cb) = (edge(c, content.min.y), edge(c + 1, content.min.y));
    let p1 = 1.0 / ppp;
    let chord = |d: f32| (radius * radius - d * d).max(0.0).sqrt();
    let fill = |r: ERect, colour: Color32| {
        if round {
            // Clip each band to the disc: cut its ends at the circle.
            let (cx, cy) = (centre.x, centre.y);
            let r = if r.width() > r.height() {
                let h = chord(((r.min.y + r.max.y) / 2.0 - cy).abs());
                r.intersect(ERect::from_min_max(pos2(cx - h, r.min.y), pos2(cx + h, r.max.y)))
            } else {
                let h = chord(((r.min.x + r.max.x) / 2.0 - cx).abs());
                r.intersect(ERect::from_min_max(pos2(r.min.x, cy - h), pos2(r.max.x, cy + h)))
            };
            if r.is_positive() {
                painter.rect_filled(r, 0.0, colour);
            }
        } else if let Some(r) = inside(r) {
            painter.rect_filled(r, 0.0, colour);
        }
    };
    let band = Color32::from_rgba_unmultiplied(ink.accent.r(), ink.accent.g(), ink.accent.b(), 75);
    fill(ERect::from_min_max(pos2(left, ct), pos2(cl, cb - p1)), band);
    fill(ERect::from_min_max(pos2(cr, ct), pos2(right, cb - p1)), band);
    fill(ERect::from_min_max(pos2(cl, top), pos2(cr - p1, ct)), band);
    fill(ERect::from_min_max(pos2(cl, cb), pos2(cr - p1, bottom)), band);
    let grid = Color32::from_black_alpha(75);
    for k in 1..count {
        let xk = edge(k, content.min.x);
        let yk = edge(k, content.min.y);
        fill(ERect::from_min_max(pos2(xk - p1, top), pos2(xk, bottom)), grid);
        fill(ERect::from_min_max(pos2(left, yk - p1), pos2(right, yk)), grid);
    }
    let outline = |r: ERect, colour: Color32| painter.rect_stroke(r, 0.0, Stroke::new(p1, colour), StrokeKind::Inside);
    outline(ERect::from_min_max(pos2(cl - p1, ct - p1), pos2(cr, cb)), Color32::BLACK);
    outline(ERect::from_min_max(pos2(cl, ct), pos2(cr - p1, cb - p1)), Color32::WHITE);
    // The black edge of the content.
    if round {
        painter.circle_stroke(centre, radius - 0.5 * p1, Stroke::new(1.0, Color32::BLACK));
    } else {
        painter.rect_stroke(content, 0.0, Stroke::new(1.0, Color32::BLACK), StrokeKind::Inside);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitors() -> Vec<MonitorInfo> {
        let m = |id: &str, x: i32| MonitorInfo { id: id.into(), rect: Rect::new(x, 0, 2560, 1440), scale: 1.25, primary: x == 0, hdr: false, refresh_hz: 60.0 };
        vec![m("L", -2560), m("C", 0), m("R", 2560)]
    }

    fn window(x: i32, y: i32, w: i32, h: i32) -> SnapRect {
        SnapRect { rect: Rect::new(x, y, w, h), hwnd: 1, window: true }
    }

    /// A session whose window listing has arrived.
    fn session(cursor: Point, snaps: Vec<SnapRect>) -> Session {
        let mut s = Session::new(monitors(), cursor);
        s.set_snaps(snaps);
        s
    }

    fn at(s: &mut Session, x: i32, y: i32) {
        s.set_cursor(Point::new(x, y), false, false);
    }

    #[test]
    fn click_without_drag_captures_window_under_cursor() {
        let mut s = session(Point::new(500, 500), vec![window(100, 100, 800, 600), window(0, 0, 2560, 1440)]);
        at(&mut s, 500, 500);
        s.press();
        at(&mut s, 502, 501); // jitter below ShareX's 4 px
        s.release();
        assert_eq!(s.outcome, Some(Outcome::Region(Rect::new(100, 100, 800, 600))));
    }

    #[test]
    fn click_on_empty_desktop_captures_the_monitor() {
        let mut s = session(Point::new(-100, 50), vec![]);
        s.press();
        s.release();
        assert_eq!(s.outcome, Some(Outcome::Region(Rect::new(-2560, 0, 2560, 1440))));
    }

    #[test]
    fn drag_spans_monitors_and_is_pixel_inclusive() {
        let mut s = session(Point::new(-10, 10), vec![]);
        s.press();
        at(&mut s, 9, 29);
        s.release();
        assert_eq!(s.outcome, Some(Outcome::Region(Rect::new(-10, 10, 20, 20))));
    }

    #[test]
    fn drag_is_clipped_to_the_desktop() {
        let mut s = session(Point::new(10, 10), vec![]);
        s.press();
        at(&mut s, 100, 5000);
        s.release();
        assert_eq!(s.outcome, Some(Outcome::Region(Rect::new(10, 10, 91, 1430))));
    }

    #[test]
    fn a_drag_smaller_than_five_pixels_captures_what_was_hovered() {
        // As ShareX: hover is not recomputed during a drag, so a tiny drag that started on a
        // window takes that window.
        let mut s = session(Point::new(150, 150), vec![window(100, 100, 800, 600)]);
        at(&mut s, 150, 150);
        s.press();
        at(&mut s, 156, 152);
        s.release();
        assert_eq!(s.outcome, Some(Outcome::Region(Rect::new(100, 100, 800, 600))));
    }

    #[test]
    fn shift_draws_a_square_and_ctrl_moves_the_area() {
        let mut s = session(Point::new(100, 100), vec![]);
        s.press();
        s.set_cursor(Point::new(160, 120), false, true);
        assert_eq!(s.selection, Some(Rect::new(100, 100, 61, 61)));
        s.set_cursor(Point::new(200, 200), false, false);
        assert_eq!(s.selection, Some(Rect::new(100, 100, 101, 101)));
        // Ctrl pressed while drawing: the area follows the pointer.
        s.set_cursor(Point::new(200, 200), true, false);
        s.set_cursor(Point::new(210, 205), true, false);
        assert_eq!(s.selection, Some(Rect::new(110, 105, 101, 101)));
    }

    #[test]
    fn without_quick_capture_the_area_can_be_moved_resized_and_completed() {
        let mut s = session(Point::new(100, 100), vec![]);
        s.opts.quick_capture = false;
        s.press();
        at(&mut s, 199, 199);
        s.release();
        assert_eq!(s.outcome, None, "stays open");
        assert!(s.nodes_visible());
        // Drag from inside: move.
        at(&mut s, 150, 150);
        s.press();
        at(&mut s, 160, 170);
        s.release();
        assert_eq!(s.selection, Some(Rect::new(110, 120, 100, 100)));
        // The bottom-right node: resize.
        at(&mut s, 210, 220);
        s.press();
        at(&mut s, 230, 240);
        s.release();
        assert_eq!(s.selection, Some(Rect::new(110, 120, 120, 120)));
        s.try_complete();
        assert_eq!(s.outcome, Some(Outcome::Region(Rect::new(110, 120, 120, 120))));
    }

    #[test]
    fn mouse_actions_follow_the_options() {
        let mut s = session(Point::new(-100, 50), vec![]);
        s.run(s.opts.x1);
        assert_eq!(s.outcome, Some(Outcome::Region(Rect::new(-2560, 0, 7680, 1440))), "Mouse 4: fullscreen");
        let mut s = session(Point::new(3000, 50), vec![]);
        s.run(s.opts.x2);
        assert_eq!(s.outcome, Some(Outcome::Region(Rect::new(2560, 0, 2560, 1440))), "Mouse 5: active monitor");
        // Right click with nothing selected cancels; while drawing it only drops the area.
        let mut s = session(Point::new(10, 10), vec![]);
        s.press();
        at(&mut s, 100, 100);
        s.right_press();
        s.right_release();
        assert_eq!((s.outcome.clone(), s.selection), (None, None));
        s.right_release();
        assert_eq!(s.outcome, Some(Outcome::Cancelled));
    }

    #[test]
    fn the_wheel_resizes_or_zooms_the_magnifier_as_sharex() {
        let mut s = session(Point::new(10, 10), vec![]);
        s.wheel(true, false, 1.0);
        assert_eq!((s.opts.magnifier_size, s.opts.magnifier_count), (170, 17), "resize keeps the 10 px cells");
        s.wheel(true, true, 1.0);
        assert_eq!((s.opts.magnifier_size, s.opts.magnifier_count), (170, 15), "Ctrl zooms");
        assert!(s.opts_changed);
        let mut s = session(Point::new(10, 10), vec![]);
        s.opts.magnifier_size = 50;
        s.opts.magnifier_count = 5;
        s.wheel(false, false, 1.0);
        assert!(s.magnifier_hidden, "smaller than 50 hides it for this capture");
    }

    #[test]
    fn magnifier_counts_are_odd_and_fit_the_size() {
        assert_eq!(normalize_count(15, 150, 1.0), 15);
        assert_eq!(normalize_count(16, 150, 1.0), 17);
        assert_eq!(normalize_count(40, 150, 1.0), 35);
        assert_eq!(normalize_count(40, 50, 1.0), 15);
        assert_eq!(normalize_count(2, 150, 1.0), 3);
    }

    #[test]
    fn pixel_codes_replace_in_sharex_order() {
        let c = [0x30, 0x20, 0x10, 255]; // BGRA: r 16, g 32, b 48
        assert_eq!(pixel_info("X: $x, Y: $y$nR: $r, G: $g, B: $b$nHex: $hex", c, 5, 6), "X: 5, Y: 6\nR: 16, G: 32, B: 48\nHex: 102030");
        assert_eq!(pixel_info("$r255 $HEX $rHEX $r1{2}", c, 0, 0), "16 102030 10 0.06");
        assert_eq!(pixel_info("$k100", [0, 0, 0, 255], 0, 0), "100");
    }

    #[test]
    fn controls_win_over_their_window_and_naming_follows_the_pick() {
        let control = SnapRect { rect: Rect::new(120, 150, 200, 30), hwnd: 2, window: false };
        let mut s = session(Point::new(130, 160), vec![control, window(100, 100, 800, 600)]);
        assert_eq!(s.snap_target(), Some(control.rect));
        // A picked control names the capture after the window holding the pointer.
        s.press();
        s.release();
        assert_eq!(s.outcome, Some(Outcome::Region(control.rect)));
        assert_eq!(s.window_for(&control.rect), Some(1));
        // A picked window is that window even if another lies on top at the centre.
        let mut s = session(Point::new(105, 105), vec![SnapRect { rect: Rect::new(400, 300, 50, 50), hwnd: 7, window: true }, window(100, 100, 800, 600)]);
        s.press();
        s.release();
        assert_eq!(s.window_for(&Rect::new(100, 100, 800, 600)), Some(1));
    }

    #[test]
    fn shapes_drawn_in_the_annotation_tool_stay_and_the_region_tool_comes_back() {
        let mut s = session(Point::new(100, 100), vec![window(0, 0, 2560, 1440)]);
        s.annot.enabled = true;
        s.swap_tool();
        assert!(s.annotating());
        assert_eq!(s.active(), None, "no hover while annotating");
        annot::pointer(&mut s, true, false, false, false);
        at(&mut s, 300, 200);
        annot::pointer(&mut s, false, true, false, false);
        assert_eq!(s.annot.doc.items().len(), 1, "a rectangle (the first tool)");
        // A click is not a shape.
        annot::pointer(&mut s, true, false, false, false);
        at(&mut s, 302, 201);
        annot::pointer(&mut s, false, true, false, false);
        assert_eq!(s.annot.doc.items().len(), 1);
        // The right button removes the shape under the pointer.
        at(&mut s, 150, 150);
        annot::pointer(&mut s, false, false, true, false);
        assert_eq!(s.annot.doc.items().len(), 1, "the right button acts on its release");
        annot::pointer(&mut s, false, false, false, true);
        assert!(s.annot.doc.items().is_empty());
        assert_eq!(s.outcome, None);
        s.swap_tool();
        assert!(!s.annotating());
        assert!(s.active().is_some(), "hover is back");
        let shapes = shapes_in(&s.annot, Rect::new(100, 100, 10, 10));
        assert!(shapes.is_empty());
    }

    #[test]
    fn the_transparent_window_needs_more_than_five_pixels() {
        let mut s = session(Point::new(10, 10), vec![window(0, 0, 500, 500)]);
        s.purpose = Purpose::Transparent;
        s.update_hover();
        assert_eq!(s.active(), None, "no window detection");
        s.press();
        at(&mut s, 14, 14);
        assert_eq!(s.active(), None, "6 x 6 is the smallest shown");
        s.release();
        assert_eq!(s.outcome, None);
        s.press();
        s.set_cursor(Point::new(30, 40), true, true);
        assert_eq!(s.active(), Some(Rect::new(14, 14, 17, 27)), "no square, no Ctrl move");
        s.release();
        assert_eq!(s.outcome, Some(Outcome::Region(Rect::new(14, 14, 17, 27))));
        let mut s = session(Point::new(10, 10), vec![]);
        s.purpose = Purpose::Transparent;
        s.right_release();
        assert_eq!(s.outcome, Some(Outcome::Cancelled));
    }

    #[test]
    fn ctrl_drag_from_a_hovered_window_draws_a_new_area() {
        let mut s = session(Point::new(150, 150), vec![window(100, 100, 800, 600)]);
        s.ctrl = true;
        s.press();
        s.set_cursor(Point::new(170, 160), true, false);
        assert_eq!(s.selection, Some(Rect::new(150, 150, 21, 11)), "Ctrl held at the press does not move");
        assert_eq!(s.window_for(&Rect::new(150, 150, 21, 11)), Some(1), "named after the window under the pointer");
    }

    #[test]
    fn a_double_click_inside_the_selection_completes() {
        let mut s = session(Point::new(10, 10), vec![]);
        s.set_opts(RegionOpts { quick_capture: false, ..Default::default() }, 1.0);
        s.press();
        at(&mut s, 60, 60);
        s.release();
        assert_eq!(s.outcome, None);
        at(&mut s, 30, 30);
        s.press(); // starts moving
        s.release();
        s.press();
        assert_eq!(s.outcome, Some(Outcome::Region(Rect::new(10, 10, 51, 51))));
    }

    #[test]
    fn codes_in_text_with_letters_that_change_length() {
        assert_eq!(pixel_info("İ $x K $R $r1{2}", [0, 0, 255, 255], 7, 8), "İ 7 K 255 1.00");
        assert_eq!(pixel_info("İİ $X$Y", [0, 0, 0, 255], 1, 2), "İİ 12");
    }

    #[test]
    fn uncovered_parts_tile_the_surface_once() {
        let surface = Rect::new(0, 0, 100, 100);
        let holes = [Rect::new(10, 10, 30, 30), Rect::new(30, 20, 40, 50), Rect::new(-5, 90, 20, 30)];
        let parts = uncovered(surface, &holes);
        let mut covered = vec![0u8; 100 * 100];
        for r in &parts {
            for y in r.y..r.bottom() {
                for x in r.x..r.right() {
                    covered[(y * 100 + x) as usize] += 1;
                }
            }
        }
        for y in 0..100 {
            for x in 0..100 {
                let in_hole = holes.iter().any(|h| h.contains(Point::new(x, y)));
                assert_eq!(covered[(y * 100 + x) as usize], u8::from(!in_hole), "at {x},{y}");
            }
        }
        assert_eq!(uncovered(surface, &[]), vec![surface]);
    }

    #[test]
    fn multi_region_keeps_each_area_and_captures_them_together() {
        let mut s = session(Point::new(10, 10), vec![]);
        s.set_opts(RegionOpts { multi_region: true, ..Default::default() }, 1.0);
        let drag = |s: &mut Session, a: (i32, i32), b: (i32, i32)| {
            at(s, a.0, a.1);
            s.press();
            at(s, b.0, b.1);
            s.release();
        };
        drag(&mut s, (10, 10), (59, 59));
        assert_eq!(s.outcome, None, "no quick capture in multi-region mode");
        drag(&mut s, (100, 100), (149, 129));
        drag(&mut s, (300, 300), (319, 319));
        assert_eq!(s.regions(), &[Rect::new(10, 10, 50, 50), Rect::new(100, 100, 50, 30)]);
        // Delete drops the selection, then the last area.
        s.delete();
        assert_eq!(s.regions().len(), 2);
        s.delete();
        assert_eq!(s.regions(), &[Rect::new(10, 10, 50, 50)]);
        drag(&mut s, (100, 100), (149, 129));
        // Pressing on a picked area takes it back as the selection, to be moved.
        drag(&mut s, (20, 20), (30, 20));
        assert_eq!(s.selection, Some(Rect::new(20, 10, 50, 50)));
        assert_eq!(s.regions(), &[Rect::new(100, 100, 50, 30)]);
        // The right button removes the area under the pointer.
        at(&mut s, 110, 110);
        s.run(RegionAction::RemoveShape);
        assert!(s.regions().is_empty());
        drag(&mut s, (100, 100), (149, 129));
        s.try_complete();
        assert_eq!(s.outcome, Some(Outcome::Region(Rect::new(20, 10, 130, 120))));
        assert_eq!(s.completed, vec![Rect::new(20, 10, 50, 50), Rect::new(100, 100, 50, 30)]);
        assert_eq!(s.window_for(&Rect::new(20, 10, 130, 120)), None);
    }

    #[test]
    fn the_mask_clears_only_what_lies_outside() {
        let mut b = lx_core::Bitmap::filled(10, 10, [1, 2, 3, 255]);
        mask_outside(&mut b, Rect::new(100, 100, 10, 10), &[Rect::new(100, 100, 3, 3), Rect::new(105, 105, 5, 5)]);
        assert_eq!(b.pixel(1, 1)[3], 255);
        assert_eq!(b.pixel(9, 9)[3], 255);
        assert_eq!(b.pixel(4, 4), [0, 0, 0, 0]);
        assert_eq!(b.pixel(9, 0), [0, 0, 0, 0]);
    }

    #[test]
    fn nothing_is_hovered_until_the_listing_arrives() {
        let mut s = Session::new(monitors(), Point::new(500, 500));
        assert_eq!(s.active(), None);
        s.set_snaps(vec![window(100, 100, 800, 600)]);
        assert_eq!(s.active(), Some(Rect::new(100, 100, 800, 600)));
        // Window detection off: no hover at all, as ShareX.
        s.set_opts(RegionOpts { detect_windows: false, ..Default::default() }, 1.0);
        assert_eq!(s.active(), None);
    }

    #[test]
    fn window_partly_off_screen_is_clipped() {
        let s = session(Point::new(2600, 1400), vec![window(2500, 1300, 4000, 400)]);
        assert_eq!(s.snap_target(), Some(Rect::new(2500, 1300, 2620, 140)));
    }

    #[test]
    fn resize_nodes_keep_a_pixel() {
        let r = Rect::new(10, 10, 20, 20);
        assert_eq!(resize(r, Node::TopLeft, 100, 100), Rect::new(29, 29, 1, 1));
        assert_eq!(resize(r, Node::RightCenter, -100, 0), Rect::new(10, 10, 1, 20));
    }
}

#[cfg(test)]
mod ruler_tests {
    use super::*;

    #[test]
    fn ruler_keeps_the_measurement_and_reports_it() {
        let m = vec![MonitorInfo { id: "M".into(), rect: Rect::new(0, 0, 1920, 1080), scale: 1.0, primary: true, hdr: false, refresh_hz: 60.0 }];
        let mut s = Session::new(m, Point::new(100, 100));
        s.purpose = Purpose::Ruler;
        s.press();
        s.set_cursor(Point::new(400, 500), false, false);
        s.release();
        assert_eq!(s.outcome, None, "releasing keeps the ruler open");
        assert_eq!(s.measured, Some((Point::new(100, 100), Point::new(400, 500))));
        assert_eq!(s.active(), Some(Rect::new(100, 100, 301, 401)));
        assert_eq!(ruler_text(Point::new(100, 100), Point::new(400, 500)), "W: 301 H: 401 Length: 500.0 px Angle: -53.1°");
        assert_eq!(ruler_text(Point::new(0, 10), Point::new(10, 0)), "W: 11 H: 11 Length: 14.1 px Angle: 45.0°");
    }
}
