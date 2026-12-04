//! The annotation editor.
//!
//! One toolbar, one canvas, one status line. Every tool has a single-letter key, and
//! Enter finishes the job (copy the result and close), so marking up a capture is:
//! press a letter, drag, press Enter.
//!
//! Drawing goes through `paint_item`, which is also what `export` runs against an
//! offscreen surface. The exported image is therefore the picture that was on screen,
//! rendered again at exactly one image pixel per pixel.

use crate::gfx::{Painter, Surface};
use crate::theme::{self, Palette};
use egui::{pos2, vec2, Align2, Color32, CornerRadius, Key, Pos2, Rect as ERect, Sense, Shape as EShape, Stroke, StrokeKind, TextureId, Vec2};
use lx_core::annotate::{self, Document, Item, Pt, Shape, Style};
use lx_core::ocr::OcrResult;
use lx_core::redact;
use lx_core::{Bitmap, Rect};
use std::collections::HashMap;
use std::sync::Arc;

/// Lets interface code create and free textures in the window it is drawing into.
pub struct Gpu<'a> {
    pub painter: &'a Painter,
    pub surface: &'a mut Surface,
}

impl Gpu<'_> {
    pub fn upload(&mut self, bitmap: &Bitmap, nearest: bool) -> Option<TextureId> {
        if bitmap.width() == 0 || bitmap.height() == 0 {
            return None;
        }
        self.painter.upload_bgra(self.surface, bitmap.width(), bitmap.height(), bitmap.bgra(), nearest).ok()
    }

    /// One texture, two samplers: [smooth, nearest].
    pub fn upload_pair(&mut self, bitmap: &Bitmap) -> Option<[TextureId; 2]> {
        if bitmap.width() == 0 || bitmap.height() == 0 {
            return None;
        }
        self.painter.upload_bgra_pair(self.surface, bitmap.width(), bitmap.height(), bitmap.bgra()).ok()
    }

    pub fn free(&mut self, id: TextureId) {
        self.surface.free_texture(id);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tool {
    Select,
    Arrow,
    Line,
    Rect,
    Ellipse,
    Pen,
    Highlight,
    Text,
    Step,
    Blur,
    Pixelate,
    Redact,
    Crop,
    Magnify,
    SmartEraser,
    Spotlight,
    CutOut,
    Clone,
    Cursor,
    Balloon,
}

/// A cursor type's picture (ShareX's WindowsCursorBitmapRenderer), made once per type: the
/// bundled `.cur` for the split, no-move and pan cursors, else the Windows system cursor.
pub(crate) fn cursor_picture(kind: u8) -> Option<Arc<Bitmap>> {
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<u8, Option<Arc<Bitmap>>>>> = OnceLock::new();
    const BUNDLED: [(u8, &[u8]); 13] = [
        (6, include_bytes!("../res/cursors/hsplit.cur")),
        (9, include_bytes!("../res/cursors/nomove2d.cur")),
        (10, include_bytes!("../res/cursors/nomoveh.cur")),
        (11, include_bytes!("../res/cursors/nomovev.cur")),
        (12, include_bytes!("../res/cursors/east.cur")),
        (13, include_bytes!("../res/cursors/ne.cur")),
        (14, include_bytes!("../res/cursors/north.cur")),
        (15, include_bytes!("../res/cursors/nw.cur")),
        (16, include_bytes!("../res/cursors/se.cur")),
        (17, include_bytes!("../res/cursors/south.cur")),
        (18, include_bytes!("../res/cursors/sw.cur")),
        (19, include_bytes!("../res/cursors/west.cur")),
        (26, include_bytes!("../res/cursors/vsplit.cur")),
    ];
    // LoadCursor ids by CursorType (0 for the bundled ones).
    const SYSTEM: [u16; 28] = [32650, 32512, 32515, 32512, 32649, 32651, 0, 32513, 32648, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 32646, 32643, 32645, 32642, 32644, 32516, 0, 32514];
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut cache = cache.lock().unwrap_or_else(|e| e.into_inner());
    cache
        .entry(kind)
        .or_insert_with(|| {
            let bmp = match BUNDLED.iter().find(|(k, _)| *k == kind) {
                Some((_, data)) => annotate::mono_cur(data),
                None => SYSTEM.get(kind as usize).filter(|id| **id != 0).and_then(|id| lx_platform::os::wins::system_cursor_bitmap(*id)),
            };
            bmp.map(Arc::new)
        })
        .clone()
}

/// The image as textures draw it: premultiplied alpha (captures are opaque and stay as they
/// are; a transparent PNG is converted once).
fn premultiplied(base: Arc<Bitmap>) -> Arc<Bitmap> {
    if base.is_opaque() {
        return base;
    }
    let mut b = (*base).clone();
    b.premultiply();
    Arc::new(b)
}

/// ShareX's emoji catalog (Assets/emoji-catalog.json) and its groups, read once.
pub(crate) fn emoji_catalog() -> &'static (Vec<lx_core::emoji::Entry>, Vec<String>) {
    static CATALOG: std::sync::OnceLock<(Vec<lx_core::emoji::Entry>, Vec<String>)> = std::sync::OnceLock::new();
    CATALOG.get_or_init(|| {
        let c = lx_core::emoji::parse_catalog(include_str!("../res/emoji-catalog.json"));
        let g = lx_core::emoji::groups(&c);
        (c, g)
    })
}

/// An emoji drawn into a `size` square (WindowsEmojiBitmapRenderer.RenderSquareBitmap).
pub(crate) fn emoji_bitmap(unicode: &str, size: u32, padding: u32) -> Option<Bitmap> {
    let (canvas, font) = lx_core::emoji::raw_canvas(size);
    let raw = lx_platform::os::emoji::render_glyph(&lx_core::emoji::glyph(unicode), canvas, font)?;
    lx_core::emoji::square(&raw, size, padding)
}

/// The largest size an emoji picture is drawn at.
const EMOJI_MAX: u32 = 1024;

/// The Canvas size tool (EditorView.CanvasResize): the new canvas being dragged, in image
/// pixels, the edge drag under way, and the zoom it replaced.
pub(crate) struct Sizing {
    pub frame: Rect,
    /// Edges being dragged (1 left, 2 top, 4 right, 8 bottom), the frame and the pointer at
    /// the press.
    pub drag: Option<(u8, Rect, Pos2)>,
    /// The view before the tool zoomed out: zoom, fit and pan.
    pub saved_zoom: Option<(f32, bool, Vec2)>,
}

/// A crop drawn with Quick crop off, waiting to be adjusted and confirmed.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PendingCrop {
    pub frame: Rect,
    /// What a drag moves (1 left, 2 top, 4 right, 8 bottom edges; 16 the whole frame; 32 a
    /// new frame from the press), the frame and the pointer at the press (image pixels).
    pub drag: Option<(u8, Rect, Pt)>,
}

/// The emoji picker's state: the search text and the group shown.
#[derive(Default)]
pub(crate) struct EmojiPicker {
    pub search: String,
    pub group: usize,
    pub focused_once: bool,
}

/// A picture drawn at exactly its own pixel size.
fn at_own_size(p: &Bitmap, a: Pt, b: Pt) -> bool {
    ((a.x - b.x).abs() - p.width() as f32).abs() < 0.01 && ((a.y - b.y).abs() - p.height() as f32).abs() < 0.01
}

/// Height kept free at the top for the toolbar and its options row, and at the bottom for
/// the bottom toolbar, when the image is fitted.
const TOOLBAR_ZONE: f32 = 100.0;

#[path = "editor_chrome.rs"]
mod chrome;
#[path = "editor_options.rs"]
mod options;
#[path = "editor_dialogs.rs"]
mod dialogs;
pub(crate) use dialogs::EditDialog;

pub(crate) use chrome::tool_button;

/// The style a new shape of `tool` gets from a task's ImageEditorOptions (region capture's
/// annotations use the same remembered options as the editor).
pub fn tool_style(options: &serde_json::Value, tool: Tool) -> Style {
    options::ToolStyles::load(options).style_for(tool)
}

/// ShareX's transparent-canvas checkerboard: 15 px squares in two greys.
fn checkerboard(painter: &egui::Painter, rect: ERect, dark: bool) {
    let (a, b) = if dark { (Color32::from_gray(46), Color32::from_gray(39)) } else { (Color32::from_gray(255), Color32::from_gray(230)) };
    // Only the cells that can be seen: a zoomed-in image can be far larger than the window.
    let visible = rect.intersect(painter.clip_rect());
    if !visible.is_positive() {
        return;
    }
    painter.rect_filled(visible, 0.0, a);
    let cell = 15.0;
    let mut mesh = egui::Mesh::default();
    let (x0, y0) = (((visible.min.x - rect.min.x) / cell).floor() as i32, ((visible.min.y - rect.min.y) / cell).floor() as i32);
    let (x1, y1) = (((visible.max.x - rect.min.x) / cell).ceil() as i32, ((visible.max.y - rect.min.y) / cell).ceil() as i32);
    for y in y0..y1 {
        for x in x0..x1 {
            if (x + y) % 2 == 1 {
                let r = ERect::from_min_size(pos2(rect.min.x + x as f32 * cell, rect.min.y + y as f32 * cell), vec2(cell, cell)).intersect(visible);
                mesh.add_colored_rect(r, b);
            }
        }
    }
    painter.add(EShape::mesh(mesh));
}

/// The checkered board under transparent pixels, for other windows' previews.
pub fn checkerboard_rect(painter: &egui::Painter, rect: ERect, dark: bool) {
    checkerboard(painter, rect, dark);
}

/// Annotation colours. Chosen to stay distinct from each other and readable on both
/// light and dark screenshots.
pub const COLORS: &[[u8; 3]] = &[
    [0xE5, 0x35, 0x35],
    [0xF2, 0x8C, 0x28],
    [0xF2, 0xC2, 0x30],
    [0x2F, 0xB3, 0x6A],
    [0x2D, 0x8C, 0xF0],
    [0x9B, 0x5D, 0xE5],
    [0x14, 0x15, 0x17],
    [0xFF, 0xFF, 0xFF],
];


/// Whole-image rotations and flips (ShareX's Image menu).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transform {
    RotateCw,
    RotateCcw,
    Rotate180,
    FlipHorizontal,
    FlipVertical,
    /// Background, padding, rounded corners and shadow.
    Beautify(lx_core::beautify::Beautify),
}

impl Transform {
    pub fn apply(self, b: &Bitmap) -> Bitmap {
        match self {
            Transform::RotateCw => b.rotate_cw(),
            Transform::RotateCcw => b.rotate_ccw(),
            Transform::Rotate180 => b.rotate_180(),
            Transform::FlipHorizontal => b.flip_horizontal(),
            Transform::FlipVertical => b.flip_vertical(),
            // Padding shrinks so the result still fits in one texture.
            Transform::Beautify(o) => match lx_core::beautify::fitted(&o, b.width(), b.height(), 16_384) {
                Some(o) => lx_core::beautify::beautify(b, &o),
                None => b.clone(),
            },
        }
    }
}

/// What the editor asks its host to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    Copy { close: bool },
    /// Read the text in the image; the host answers with `set_text_result`.
    Recognize,
    /// Put this text on the clipboard.
    CopyText,
    /// Pin the result to the screen.
    Pin,
    Save,
    /// Upload the result to the chosen destination.
    Upload,
    /// Flatten the annotations into the image and rotate or flip it; the host answers with
    /// `replace_base`.
    Transform(Transform),
    /// The Image tool: pick an image file ("Select image"); the host answers with
    /// `insert_image`.
    PickImage,
    /// The Background panel's "Browse background image..."; the host answers with
    /// `set_background_image`.
    PickBackground,
    /// Close, asking first when there are unsaved changes and ShowExitConfirmation is on.
    Close,
    /// Close after a task action (AutoCloseEditorOnTask): never asks.
    CloseAfterTask,
    /// File > Open...: pick an image; the host answers with `opened`.
    Open,
    /// File > New from screenshot: the host hides the editor, captures (a region, or the
    /// whole screen) and answers with `screenshot_taken`.
    NewFromScreenshot { region: bool },
    /// File > Save as...: the host asks where.
    SaveAs,
}

/// Where Insert image puts the incoming image (InsertImageDialogView).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InsertAt {
    /// Keeps the canvas size.
    Centre,
    /// Grows the canvas downward.
    Below,
    /// Grows the canvas to the right.
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TextPurpose {
    Copy,
    FindSensitive,
}

enum Drag {
    /// A new shape: where it started, the pointer at the last update, and the Ctrl state
    /// (Ctrl pressed after the button went down moves the shape being drawn).
    Create { id: u64, start: Pt, last: Pt, ctrl_was: bool, moving: bool },
    /// One of a box shape's 8 resize nodes (0 = top-left, clockwise).
    Resize { id: u64, node: u8, start: (Pt, Pt), press: Pt },
    Move { id: u64, last: Pt },
    Handle { id: u64, first: bool },
    Pan { last: Pos2 },
    Crop { from: Pt, to: Pt },
    /// Cut out: the press, and the pointer (both clamped into the image).
    CutOut { from: Pt, to: Pt },
    /// Clone: the box being dragged (clamped into the image).
    Clone { from: Pt, to: Pt },
    /// A speech balloon's tail tip.
    Tail { id: u64 },
}

struct EffectTex {
    key: (Rect, u8, [u8; 3]),
    tex: TextureId,
}

struct TextEditing {
    /// Existing item being edited, or `None` for a new one.
    id: Option<u64>,
    at: Pt,
    buf: String,
    focused_once: bool,
    /// A speech balloon's text (the box is the balloon's body).
    balloon: bool,
}

pub struct Editor {
    pub base: Arc<Bitmap>,
    pub doc: Document,
    pub source: String,
    tool: Tool,
    style: Style,
    selected: Option<u64>,
    drag: Option<Drag>,
    /// Screen pixels per image pixel.
    zoom: f32,
    /// Offset of the image's top-left from the canvas centre position, in points.
    pan: Vec2,
    fit: bool,
    base_tex: Option<[TextureId; 2]>,
    effects: HashMap<u64, EffectTex>,
    /// The whole image blurred for spotlights, and the blur it was made with.
    spot_blur: Option<(u32, TextureId)>,
    /// Picture annotations' textures, by picture key: [smooth, nearest].
    pictures: HashMap<u64, [TextureId; 2]>,
    /// An image waiting for the Insert image dialog, and the point (window points) it is
    /// centred on if put in the centre.
    pub(crate) insert_pending: Option<(Bitmap, Option<Pos2>)>,
    /// New image, Resize image, Resize canvas or Crop image, while open.
    pub(crate) edit_dialog: Option<EditDialog>,
    /// The canvas as last drawn: where the image is, and the visible area.
    view: Option<(Xf, ERect)>,
    /// Where the window's client area is on screen (physical pixels), set by the host each
    /// frame, to find the centre of the monitor the pointer is on.
    pub window_origin: Option<(i32, i32)>,
    /// The Background panel is open (its effects show and export only then), the output
    /// ratio picked (index into `background::RATIOS`, not saved), the background picture and
    /// its texture, and the smart padding found for the current image.
    pub(crate) bg_open: bool,
    bg_ratio: usize,
    /// The background picture per path (None: it could not be read; not tried again).
    bg_picture: Option<(String, Option<Arc<Bitmap>>)>,
    bg_tex: Option<(String, TextureId)>,
    /// The smart padding found, with the image it was found in (held, so it cannot be
    /// mistaken for a later image).
    bg_insets: Option<(Arc<Bitmap>, Option<Rect>)>,
    /// The Canvas size tool, while open, and a toolbar click asking to apply it.
    pub(crate) sizing: Option<Sizing>,
    /// The crop being adjusted (Quick crop off).
    pub(crate) pending_crop: Option<PendingCrop>,
    pending_sizing_apply: bool,
    /// Enter applied the Canvas size tool: its repeats do nothing until it is let go.
    swallow_enter: bool,
    /// The emoji picker, while open.
    pub(crate) emoji: Option<EmojiPicker>,
    /// The picker's tile previews by code (None: it could not be drawn), and those the last
    /// frame showed without one.
    emoji_previews: HashMap<String, Option<TextureId>>,
    emoji_wanted: Vec<String>,
    /// Each emoji picture's code, by picture key, to draw it again at a new size.
    emoji_codes: HashMap<u64, String>,
    /// The cursor type picker's previews, by cursor type.
    cursor_previews: HashMap<u8, (TextureId, Vec2)>,
    text: Option<TextEditing>,
    pub requests: Vec<Request>,
    pub dark: bool,
    /// Why text recognition was asked for, while it is running.
    waiting: Option<TextPurpose>,
    /// Sensitive items found and not yet redacted or dismissed.
    findings: Vec<redact::Finding>,
    /// Text ready for the host to copy.
    pub text_to_copy: Option<String>,
    notice: Option<String>,
    /// The image and annotations before each rotate or flip, so undo can go back past it.
    before_transform: Vec<(Arc<Bitmap>, Document)>,
    /// Transforms undone, so redo can bring them back.
    after_transform: Vec<(Arc<Bitmap>, Document)>,
    /// Textures of a replaced image, freed on the next frame (when the GPU is at hand).
    retired: Vec<TextureId>,
    /// What Image > Beautify does (from Task settings).
    pub beautify: lx_core::beautify::Beautify,
    /// The toolbars, menus and toast (editor_chrome.rs).
    chrome: chrome::Chrome,
    /// Each tool's remembered style (ImageEditorOptions).
    styles: options::ToolStyles,
    /// The toolbar's items as Customize toolbar left them (ImageEditorOptions.ToolbarItems).
    pub(crate) toolbar: Vec<crate::tbcustom::Item>,
    /// The hotkey row (by name) whose ImageEditorOptions these are (None: the defaults).
    pub options_row: Option<String>,
    /// The edit state when the image was opened or last saved (IsDirty is false there), and
    /// the one last copied by AutoCopyImageToClipboard.
    clean: (u64, usize),
    copied: Option<(u64, usize)>,
    /// The window's last normal (not maximised) size in points and place, kept by the host
    /// for RememberWindowState.
    pub normal_bounds: Option<(f64, f64, i32, i32)>,
}

/// Maps image pixels to interface points.
#[derive(Clone, Copy)]
pub struct Xf {
    pub origin: Pos2,
    /// Points per image pixel.
    pub scale: f32,
}

impl Xf {
    pub fn p(&self, p: Pt) -> Pos2 {
        pos2(self.origin.x + p.x * self.scale, self.origin.y + p.y * self.scale)
    }

    pub fn inv(&self, p: Pos2) -> Pt {
        Pt::new((p.x - self.origin.x) / self.scale, (p.y - self.origin.y) / self.scale)
    }

    pub fn rect(&self, r: Rect) -> ERect {
        ERect::from_min_max(self.p(Pt::new(r.x as f32, r.y as f32)), self.p(Pt::new(r.right() as f32, r.bottom() as f32)))
    }
}


fn luminance(c: [u8; 3]) -> f32 {
    (0.2126 * c[0] as f32 + 0.7152 * c[1] as f32 + 0.0722 * c[2] as f32) / 255.0
}

fn effect_code(shape: &Shape) -> Option<u8> {
    match shape {
        Shape::Highlight { .. } => Some(0),
        Shape::Blur { .. } => Some(1),
        Shape::Pixelate { .. } => Some(2),
        Shape::Magnify { .. } => Some(3),
        Shape::SmartEraser { .. } => Some(4),
        _ => None,
    }
}

/// Computes an effect item's pixels from the untouched base image.
fn effect_bitmap(base: &Bitmap, item: &Item) -> Option<(Rect, Bitmap)> {
    let (a, b) = item.shape.ends()?;
    let rect = annotate::pixel_rect(a, b, base.width(), base.height())?;
    // The style's strength (ShareX: Blur 30, Pixelate 20); shapes from before it was kept
    // take LawyerX's old one from the box size.
    let strength = if item.style.strength >= 1.0 { item.style.strength } else { annotate::effect_strength(rect) as f32 };
    let bmp = match item.shape {
        Shape::Highlight { .. } => annotate::highlight(base, rect, item.style.rgb),
        Shape::Blur { .. } => annotate::blur_sigma(base, rect, strength),
        Shape::Pixelate { .. } => annotate::pixelate_cells(base, rect, strength as u32),
        Shape::Magnify { .. } => annotate::magnify(base, rect, item.style.strength.max(1.0)),
        // Sampled at the corner the box was drawn from.
        Shape::SmartEraser { a, .. } => annotate::smart_erase(base, rect, item.style.sample.unwrap_or(a)),
        _ => return None,
    };
    Some((rect, bmp))
}


/// A speech balloon (SpeechBalloonControl): the rounded body joined with the tail, filled with
/// the fill colour, stroked with the border colour; then the text, wrapped inside a padding
/// of 12 and centred up and down.
#[allow(clippy::too_many_arguments)]
fn paint_balloon(painter: &egui::Painter, st: &Style, xf: &Xf, a: Pt, b: Pt, tail: Option<Pt>, text: &str, with_text: bool) {
    let (mn, mx) = annotate::balloon_body(a, b);
    let tri = if st.tail { annotate::balloon_tail(mn, mx, annotate::balloon_tip(a, b, tail)) } else { None };
    let (outline, star) = annotate::balloon_outline(mn, mx, st.radius, tri);
    let pts: Vec<Pos2> = outline.iter().map(|p| xf.p(*p)).collect();
    let fill = rgba(st.fill);
    let color = border(st);
    let w = st.width * xf.scale;
    if fill.a() > 0 && pts.len() >= 3 {
        // A fan from a point that sees the whole outline; a 1 px line of the fill smooths the
        // edge where no border covers it.
        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(xf.p(star), fill);
        for p in &pts {
            mesh.colored_vertex(*p, fill);
        }
        let n = pts.len() as u32;
        for i in 0..n {
            mesh.add_triangle(0, 1 + i, 1 + (i + 1) % n);
        }
        painter.add(mesh);
        if color.a() == 0 || w <= 0.0 {
            painter.add(EShape::closed_line(pts.clone(), Stroke::new(1.0, fill)));
        }
    }
    if color.a() > 0 && w > 0.0 {
        painter.add(EShape::closed_line(pts, Stroke::new(w.max(1.0), color)));
    }
    if with_text && !text.is_empty() {
        let pad = 12.0 * xf.scale;
        let body = ERect::from_min_max(xf.p(mn), xf.p(mx));
        let wrap = (body.width() - 2.0 * pad).max(1.0);
        let galley = balloon_galley(painter, st, xf.scale, text, wrap, rgba(st.text));
        let h = galley.size().y;
        // Centred, but at least the padding from the top and the bottom.
        let y = (body.center().y - h / 2.0).min(body.max.y - pad - h).max(body.min.y + pad);
        // A centred layout is drawn about its middle.
        painter.with_clip_rect(body).galley(pos2(body.min.x + pad + wrap / 2.0, y), galley, rgba(st.text));
    }
}

/// A balloon's text laid out at `wrap` points wide, centred.
fn balloon_galley(painter: &egui::Painter, st: &Style, scale: f32, text: &str, wrap: f32, color: Color32) -> Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple(text.to_string(), text_font_of(st, scale), color, wrap);
    job.halign = egui::Align::Center;
    painter.layout_job(job)
}

/// A selected balloon's tail node: the tip, when the tail shows.
fn balloon_tail_node(item: &Item) -> Option<Pt> {
    let Shape::Balloon { a, b, tail, .. } = &item.shape else { return None };
    // Shown whenever the tail is on, even with the tip inside the body, so it can be dragged
    // back out (EditorSelectionController 1127-1130).
    item.style.tail.then(|| annotate::balloon_tip(*a, *b, *tail))
}

/// Measured size of a text item in image pixels.
/// How far each side (left, top, right, bottom) grows so `mn`..`mx` fits a `w` x `h` canvas
/// with 16 px to spare, as AutoExpandCanvasToFit; None when it fits (half a pixel of slack).
fn expand_sides(mn: Pt, mx: Pt, w: f32, h: f32) -> Option<(i32, i32, i32, i32)> {
    const MARGIN: f32 = 16.0;
    const SLACK: f32 = 0.5;
    let side = |over: bool, by: f32| if over { (by.ceil() as i32).clamp(0, 20000) } else { 0 };
    let s = (side(mn.x < -SLACK, MARGIN - mn.x), side(mn.y < -SLACK, MARGIN - mn.y), side(mx.x > w + SLACK, mx.x + MARGIN - w), side(mx.y > h + SLACK, mx.y + MARGIN - h));
    (s != (0, 0, 0, 0)).then_some(s)
}

fn text_size(painter: &egui::Painter, item: &Item) -> Option<(f32, f32)> {
    let Shape::Text { text, .. } = &item.shape else { return None };
    // Measure at a fixed scale so the answer does not depend on the current zoom.
    let g = painter.layout_no_wrap(text.clone(), text_font_of(&item.style, 1.0), Color32::WHITE);
    Some((g.size().x, g.size().y))
}

/// The stroke colour of a style (its border colour and alpha).
fn border(st: &Style) -> Color32 {
    Color32::from_rgba_unmultiplied(st.rgb[0], st.rgb[1], st.rgb[2], st.alpha)
}

fn rgba(c: [u8; 4]) -> Color32 {
    Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3])
}

/// Strokes a polyline with ShareX's border style: solid, or dashes measured in stroke widths.
fn stroke_path(painter: &egui::Painter, pts: &[Pos2], closed: bool, stroke: Stroke, dash: annotate::Dash, round_caps: bool) {
    if pts.len() < 2 || stroke.color.a() == 0 {
        return;
    }
    let pattern = dash.pattern();
    if pattern.is_empty() {
        let mut v = pts.to_vec();
        if closed {
            painter.add(EShape::closed_line(v, stroke));
        } else {
            if round_caps {
                painter.circle_filled(pts[0], stroke.width / 2.0, stroke.color);
                painter.circle_filled(*pts.last().unwrap(), stroke.width / 2.0, stroke.color);
            }
            if v.len() == 2 {
                painter.line_segment([v[0], v[1]], stroke);
            } else {
                v.dedup_by(|a, b| a.distance(*b) < 0.01);
                painter.add(EShape::line(v, stroke));
            }
        }
        return;
    }
    let unit = stroke.width.max(1.0);
    let mut all = pts.to_vec();
    if closed {
        all.push(pts[0]);
    }
    let (mut k, mut left, mut on) = (0usize, pattern[0] * unit, true);
    let mut current: Vec<Pos2> = vec![all[0]];
    for w in all.windows(2) {
        let (mut a, b) = (w[0], w[1]);
        let mut seg = a.distance(b);
        while seg > 0.0 {
            let step = left.min(seg);
            let t = step / seg;
            let p = a + (b - a) * t;
            if on {
                current.push(p);
            }
            seg -= step;
            left -= step;
            a = p;
            if left <= 1e-4 {
                if on && current.len() >= 2 {
                    painter.add(EShape::line(std::mem::take(&mut current), stroke));
                }
                current.clear();
                k = (k + 1) % pattern.len();
                on = !on;
                left = pattern[k] * unit;
                if on {
                    current.push(a);
                }
            }
        }
    }
    if on && current.len() >= 2 {
        painter.add(EShape::line(current, stroke));
    }
}

/// Fills a polygon that every point can see from its first point (arrow heads).
fn fill_fan(painter: &egui::Painter, pts: &[Pos2], color: Color32) {
    if pts.len() < 3 || color.a() == 0 {
        return;
    }
    let mut mesh = egui::Mesh::default();
    for p in pts {
        mesh.colored_vertex(*p, color);
    }
    for i in 1..pts.len() as u32 - 1 {
        mesh.add_triangle(0, i, i + 1);
    }
    painter.add(EShape::mesh(mesh));
}

/// The outline of a rounded rectangle as points (for dashes).
fn rounded_rect_points(r: ERect, radius: f32) -> Vec<Pos2> {
    let rad = radius.min(r.width() / 2.0).min(r.height() / 2.0).max(0.0);
    if rad < 0.5 {
        return vec![r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()];
    }
    let mut out = Vec::with_capacity(40);
    for (c, start) in [(pos2(r.max.x - rad, r.min.y + rad), -90.0f32), (pos2(r.max.x - rad, r.max.y - rad), 0.0), (pos2(r.min.x + rad, r.max.y - rad), 90.0), (pos2(r.min.x + rad, r.min.y + rad), 180.0)] {
        for k in 0..=8 {
            let a = (start + k as f32 * 90.0 / 8.0).to_radians();
            out.push(c + vec2(a.cos(), a.sin()) * rad);
        }
    }
    out
}

fn ellipse_points(r: ERect) -> Vec<Pos2> {
    let (c, rx, ry) = (r.center(), r.width() / 2.0, r.height() / 2.0);
    (0..72).map(|k| { let a = k as f32 / 72.0 * std::f32::consts::TAU; c + vec2(a.cos() * rx, a.sin() * ry) }).collect()
}

/// Freehand smoothing (FreehandAnnotation): through the midpoints with quadratic curves.
fn smooth(points: &[Pos2]) -> Vec<Pos2> {
    if points.len() < 3 {
        return points.to_vec();
    }
    let mid = |a: Pos2, b: Pos2| pos2((a.x + b.x) / 2.0, (a.y + b.y) / 2.0);
    let mut out = vec![points[0], mid(points[0], points[1])];
    for i in 1..points.len() - 1 {
        let (from, c, to) = (mid(points[i - 1], points[i]), points[i], mid(points[i], points[i + 1]));
        for k in 1..=4 {
            let t = k as f32 / 4.0;
            let (u, v, w) = ((1.0 - t) * (1.0 - t), 2.0 * (1.0 - t) * t, t * t);
            out.push(pos2(u * from.x + v * c.x + w * to.x, u * from.y + v * c.y + w * to.y));
        }
    }
    out.push(*points.last().unwrap());
    out
}

/// A drop shadow (ShareX's shadow: offset 3, 3, #80000000): the shape again, offset and in
/// the shadow colour, under it.
const SHADOW_OFFSET: f32 = 3.0;

/// Draws one annotation. Used for the screen and for export.
pub fn paint_item(painter: &egui::Painter, item: &Item, xf: &Xf, effect: Option<(TextureId, Rect)>) {
    let st = &item.style;
    if st.shadow && matches!(item.shape, Shape::Rect { .. } | Shape::Ellipse { .. } | Shape::Line { .. } | Shape::Arrow { .. } | Shape::Pen { .. } | Shape::Text { .. } | Shape::Step { .. } | Shape::Balloon { .. }) {
        let mut shadow = item.clone();
        shadow.style.shadow = false;
        shadow.shape.map_points(|p| Pt::new(p.x + SHADOW_OFFSET, p.y + SHADOW_OFFSET));
        let dark = [0, 0, 0, 0x80];
        shadow.style.rgb = [0, 0, 0];
        shadow.style.alpha = if st.alpha == 0 { 0 } else { 0x80 };
        shadow.style.fill = if st.fill[3] == 0 { [0; 4] } else { dark };
        shadow.style.text = dark;
        paint_shape(painter, &shadow, xf, None);
    }
    paint_shape(painter, item, xf, effect);
}

fn paint_shape(painter: &egui::Painter, item: &Item, xf: &Xf, effect: Option<(TextureId, Rect)>) {
    let st = &item.style;
    let color = border(st);
    let w = (st.width * xf.scale).max(if st.width > 0.0 { 1.0 } else { 0.0 });
    match &item.shape {
        Shape::Arrow { from, to } => {
            let shape = annotate::arrow_shape(*from, *to, st.width.max(1.0), st.arrow);
            let stroke = Stroke::new(w, color);
            if let Some((a, b)) = shape.shaft {
                stroke_path(painter, &[xf.p(a), xf.p(b)], false, stroke, annotate::Dash::Solid, st.rounded);
            }
            for poly in &shape.filled {
                let pts: Vec<Pos2> = poly.iter().map(|p| xf.p(*p)).collect();
                // Stroke and fill are both the border colour. The stroke has round joins (a
                // circle at each corner) so the head is as big as ShareX's without mitre spikes;
                // the Modern arrow is fill only.
                fill_fan(painter, &pts, color);
                // A see-through colour is fill only (overlapping strokes would darken it).
                if st.arrow != annotate::ArrowHead::Modern && color.a() == 255 {
                    let mut ring = pts.clone();
                    ring.push(pts[0]);
                    for e in ring.windows(2) {
                        painter.line_segment([e[0], e[1]], Stroke::new(w, color));
                    }
                    for p in &pts {
                        painter.circle_filled(*p, w / 2.0, color);
                    }
                }
            }
            if let Some(v) = shape.open {
                stroke_path(painter, &v.map(|p| xf.p(p)), false, stroke, annotate::Dash::Solid, st.rounded);
            }
        }
        Shape::Line { from, to } => {
            stroke_path(painter, &[xf.p(*from), xf.p(*to)], false, Stroke::new(w, color), st.dash, st.dash == annotate::Dash::Solid);
        }
        Shape::Rect { a, b } => {
            // The stroke sits inside the bounds; the fill stops half a stroke inside.
            let r = ERect::from_two_pos(xf.p(*a), xf.p(*b)).shrink(w / 2.0);
            let radius = (st.radius * xf.scale).max(0.0);
            if st.fill[3] > 0 && r.is_positive() {
                painter.rect_filled(r, CornerRadius::same(radius.min(255.0) as u8), rgba(st.fill));
            }
            if st.dash == annotate::Dash::Solid {
                painter.rect_stroke(r, CornerRadius::same(radius.min(255.0) as u8), Stroke::new(w, color), StrokeKind::Middle);
            } else {
                stroke_path(painter, &rounded_rect_points(r, radius), true, Stroke::new(w, color), st.dash, false);
            }
        }
        Shape::Ellipse { a, b } => {
            let r = ERect::from_two_pos(xf.p(*a), xf.p(*b)).shrink(w / 2.0);
            if st.fill[3] > 0 {
                painter.add(EShape::ellipse_filled(r.center(), r.size() / 2.0, rgba(st.fill)));
            }
            if st.dash == annotate::Dash::Solid {
                painter.add(EShape::ellipse_stroke(r.center(), r.size() / 2.0, Stroke::new(w, color)));
            } else {
                stroke_path(painter, &ellipse_points(r), true, Stroke::new(w, color), st.dash, false);
            }
        }
        Shape::Pen { points } => {
            let pts: Vec<Pos2> = points.iter().map(|p| xf.p(*p)).collect();
            if pts.len() == 1 {
                painter.circle_filled(pts[0], w / 2.0, color);
            } else if pts.len() > 1 {
                stroke_path(painter, &smooth(&pts), false, Stroke::new(w, color), st.dash, st.dash == annotate::Dash::Solid);
                if st.freehand_arrow {
                    // A Classic head at the end, aimed from about one head length back.
                    let hs = 2.0 * st.width;
                    let tip = *points.last().unwrap();
                    let back = points.iter().rev().find(|p| p.dist(tip) >= 3.0 * hs).copied().unwrap_or(points[0]);
                    let head = annotate::arrow_shape(back, tip, st.width, annotate::ArrowHead::Classic);
                    for poly in &head.filled {
                        let hp: Vec<Pos2> = poly.iter().map(|p| xf.p(*p)).collect();
                        fill_fan(painter, &hp, color);
                    }
                }
            }
        }
        Shape::Text { at, text } => {
            // OutlinedTextControl: padding 8 + thickness; the outline in the border colour at
            // the thickness, then the text colour over it.
            let font = text_font_of(st, xf.scale);
            let pad = (8.0 + st.width) * xf.scale;
            let pos = xf.p(*at) + vec2(pad, pad);
            let fill = rgba(st.text);
            let ow = st.width * xf.scale / 2.0;
            // Laid out once, painted several times.
            let galley = painter.layout_no_wrap(text.clone(), font, Color32::WHITE);
            if ow > 0.0 && color.a() > 0 {
                // The outline as copies around a ring; a see-through colour is split over the
                // copies so they add up to it instead of turning solid.
                let n = 12;
                let ink = if color.a() == 255 { color } else { color.gamma_multiply(1.0 - (1.0 - color.a() as f32 / 255.0).powf(0.25)) };
                for k in 0..n {
                    let a = k as f32 / n as f32 * std::f32::consts::TAU;
                    painter.galley_with_override_text_color(pos + vec2(a.cos(), a.sin()) * ow, galley.clone(), ink);
                }
            }
            if fill.a() > 0 {
                painter.galley_with_override_text_color(pos, galley, fill);
            }
        }
        Shape::Step { at, number } => {
            let label = annotate::step_label(*number);
            let font = if st.bold { theme::semibold((0.6 * st.size * xf.scale).max(1.0)) } else { theme::ui((0.6 * st.size * xf.scale).max(1.0)) };
            let galley = painter.layout_no_wrap(label, font, rgba(st.text));
            // The same radius the hit test and selection outline use.
            let r = annotate::step_radius_for(st.size, annotate::step_label_size(*number, st.size)) * xf.scale;
            let c = xf.p(*at);
            painter.circle_filled(c, r, rgba(st.fill));
            if color.a() > 0 && w > 0.0 {
                painter.circle_stroke(c, r, Stroke::new(w, color));
            }
            let size = galley.size();
            painter.galley(c - size / 2.0, galley, rgba(st.text));
        }
        Shape::Highlight { .. } | Shape::Blur { .. } | Shape::Pixelate { .. } => {
            if let Some((tex, rect)) = effect {
                painter.image(tex, xf.rect(rect), ERect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
            }
        }
        Shape::Redact { a, b } => {
            painter.rect_filled(ERect::from_two_pos(xf.p(*a), xf.p(*b)), 0.0, Color32::from_rgb(0x0B, 0x0B, 0x0C));
        }
        Shape::SmartEraser { .. } => {
            if let Some((tex, rect)) = effect {
                painter.image(tex, xf.rect(rect), ERect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
            }
        }
        // MagnifyAnnotation: the zoomed pixels over the box (clipped to an ellipse when set),
        // and a border inside the bounds when its colour is not transparent.
        Shape::Magnify { a, b } => {
            let r = ERect::from_two_pos(xf.p(*a), xf.p(*b));
            // The pixels cover the box's part on the image (V = R ∩ image), not past its edge.
            if let Some((tex, v)) = effect {
                let vr = xf.rect(v);
                if st.ellipse {
                    // The ellipse of the whole box, its uv mapped from V, clipped to V.
                    let uv = |p: Pos2| pos2((p.x - vr.min.x) / vr.width().max(0.001), (p.y - vr.min.y) / vr.height().max(0.001));
                    textured_ellipse(&painter.with_clip_rect(vr.intersect(painter.clip_rect())), tex, r, ERect::from_min_max(uv(r.min), uv(r.max)));
                } else {
                    painter.image(tex, vr, ERect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                }
            }
            if color.a() > 0 && w > 0.0 {
                let inner = r.shrink(w / 2.0);
                let pts: Vec<Pos2> = if st.ellipse { ellipse_points(inner) } else { vec![inner.left_top(), inner.right_top(), inner.right_bottom(), inner.left_bottom()] };
                stroke_path(painter, &pts, true, Stroke::new(w, color), st.dash, false);
            }
        }
        // Spotlights share one overlay (paint_spotlights); their own item draws nothing.
        Shape::Spotlight { .. } => {}
        Shape::Balloon { a, b, tail, text, .. } => paint_balloon(painter, st, xf, *a, *b, *tail, text, true),
        // A picture stretched over its box.
        Shape::Picture { a, b, .. } => {
            if let Some((tex, _)) = effect {
                painter.image(tex, ERect::from_two_pos(xf.p(*a), xf.p(*b)), ERect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
            }
        }
    }
}

/// A texture drawn into the ellipse inscribed in `r`, `uv` covering `r`'s bounds.
fn textured_ellipse(painter: &egui::Painter, tex: TextureId, r: ERect, uv: ERect) {
    let pts = ellipse_points(r);
    if pts.len() < 3 {
        return;
    }
    let mut mesh = egui::Mesh::with_texture(tex);
    let uv_of = |p: Pos2| pos2(uv.min.x + (p.x - r.min.x) / r.width().max(0.001) * uv.width(), uv.min.y + (p.y - r.min.y) / r.height().max(0.001) * uv.height());
    let c = r.center();
    mesh.vertices.push(egui::epaint::Vertex { pos: c, uv: uv_of(c), color: Color32::WHITE });
    for p in &pts {
        mesh.vertices.push(egui::epaint::Vertex { pos: *p, uv: uv_of(*p), color: Color32::WHITE });
    }
    let n = pts.len() as u32;
    for i in 0..n {
        mesh.add_triangle(0, 1 + i, 1 + (i + 1) % n);
    }
    painter.add(mesh);
}

/// SpotlightOverlayControl: over the whole image, the blur (the largest of all spotlights,
/// when any), then black at the largest darkness, with each spotlight's box or ellipse
/// showing the image itself. `base` covers `base_rect` (image pixels).
fn paint_spotlights(painter: &egui::Painter, items: &[Item], xf: &Xf, base: TextureId, base_rect: Rect, blurred: Option<TextureId>) {
    let spots: Vec<&Item> = items.iter().filter(|i| matches!(i.shape, Shape::Spotlight { .. })).collect();
    if spots.is_empty() {
        return;
    }
    let full = xf.rect(base_rect);
    let whole = ERect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    if let Some(t) = blurred {
        painter.image(t, full, whole, Color32::WHITE);
    }
    let darkness = spots.iter().map(|s| (s.style.strength.clamp(0.0, 100.0) / 100.0 * 255.0) as u8).max().unwrap_or(0);
    painter.rect_filled(full, 0.0, Color32::from_black_alpha(darkness));
    for s in spots {
        let Some((a, b)) = s.shape.ends() else { continue };
        let (mn, mx) = (Pt::new(a.x.min(b.x), a.y.min(b.y)), Pt::new(a.x.max(b.x), a.y.max(b.y)));
        let r = ERect::from_min_max(xf.p(mn), xf.p(mx)).intersect(full);
        if r.width() <= 0.0 || r.height() <= 0.0 {
            continue;
        }
        let uv = |p: Pos2| pos2((p.x - full.min.x) / full.width().max(0.001), (p.y - full.min.y) / full.height().max(0.001));
        let sub = ERect::from_min_max(uv(r.min), uv(r.max));
        if s.style.ellipse {
            // The ellipse of the spotlight's own box (clipped to the image above).
            let box_r = ERect::from_min_max(xf.p(mn), xf.p(mx));
            textured_ellipse(&painter.with_clip_rect(full), base, box_r, ERect::from_min_max(uv(box_r.min), uv(box_r.max)));
        } else {
            painter.image(base, r, sub, Color32::WHITE);
        }
    }
}

/// The resize handles a shape has (SelectionResizeNode): a line's two ends, or a box's 8.
enum Handles {
    None,
    Ends(Pt, Pt),
    Box(Pt, Pt),
}

fn handles(item: &Item) -> Handles {
    match &item.shape {
        Shape::Arrow { from, to } | Shape::Line { from, to } => Handles::Ends(*from, *to),
        // The body's 8 handles (the tail has its own node).
        Shape::Balloon { a, b, .. } => {
            let (mn, mx) = annotate::balloon_body(*a, *b);
            Handles::Box(mn, mx)
        }
        // Cursors only move (EIC: no handles, no rotation).
        Shape::Picture { kind: annotate::PictureKind::Cursor(_), .. } => Handles::None,
        Shape::Rect { a, b } | Shape::Ellipse { a, b } | Shape::Highlight { a, b } | Shape::Blur { a, b } | Shape::Pixelate { a, b } | Shape::Redact { a, b } | Shape::Magnify { a, b } | Shape::SmartEraser { a, b } | Shape::Spotlight { a, b } | Shape::Picture { a, b, .. } => {
            Handles::Box(Pt::new(a.x.min(b.x), a.y.min(b.y)), Pt::new(a.x.max(b.x), a.y.max(b.y)))
        }
        _ => Handles::None,
    }
}

/// A box's 8 nodes, clockwise from the top-left.
fn box_nodes(mn: Pt, mx: Pt) -> [Pt; 8] {
    let (cx, cy) = ((mn.x + mx.x) / 2.0, (mn.y + mx.y) / 2.0);
    [mn, Pt::new(cx, mn.y), Pt::new(mx.x, mn.y), Pt::new(mx.x, cy), mx, Pt::new(cx, mx.y), Pt::new(mn.x, mx.y), Pt::new(mn.x, cy)]
}

/// ShareX's hover and selection outline: a black and a white 1 px line, dashed 3, 3, the
/// white one offset by 3; around boxes 2 px out, along lines and freehand strokes.
pub(crate) fn outline(painter: &egui::Painter, item: &Item, xf: &Xf, text: Option<(f32, f32)>) {
    let pts: Vec<Pos2> = match &item.shape {
        Shape::Arrow { from, to } | Shape::Line { from, to } => vec![xf.p(*from), xf.p(*to)],
        Shape::Pen { points } => points.iter().map(|p| xf.p(*p)).collect(),
        Shape::Ellipse { a, b } => ellipse_points(ERect::from_two_pos(xf.p(*a), xf.p(*b)).expand(2.0 * xf.scale)),
        // The body (the tail has its own node).
        Shape::Balloon { a, b, .. } => {
            let (mn, mx) = annotate::balloon_body(*a, *b);
            let r = ERect::from_min_max(xf.p(mn), xf.p(mx)).expand(2.0 * xf.scale);
            vec![r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()]
        }
        _ => {
            let (mn, mx) = item.bounds(text);
            let r = ERect::from_min_max(xf.p(mn), xf.p(mx)).expand(2.0 * xf.scale);
            vec![r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()]
        }
    };
    let closed = !matches!(item.shape, Shape::Arrow { .. } | Shape::Line { .. } | Shape::Pen { .. });
    let mut path = pts.clone();
    if closed && !path.is_empty() {
        path.push(path[0]);
    }
    painter.add(EShape::line(path.clone(), Stroke::new(1.0, Color32::BLACK)));
    let dashes = EShape::dashed_line_with_offset(&path, Stroke::new(1.0, Color32::WHITE), &[3.0], &[3.0], 3.0);
    painter.extend(dashes);
}

/// A text item's font: its size, bold or not.
fn text_font_of(st: &Style, scale: f32) -> egui::FontId {
    let size = (st.size * scale).max(1.0);
    if st.bold { theme::semibold(size) } else { theme::ui(size) }
}

impl Editor {
    pub fn new(base: Arc<Bitmap>, source: String, dark: bool) -> Self {
        let base = premultiplied(base);
        let doc = Document::new(base.width(), base.height());
        Self {
            base,
            doc,
            source,
            tool: options::ToolStyles::default().last_tool,
            style: options::ToolStyles::default().style_for(options::ToolStyles::default().last_tool),
            selected: None,
            drag: None,
            zoom: 1.0,
            pan: Vec2::ZERO,
            fit: true,
            base_tex: None,
            effects: HashMap::new(),
            spot_blur: None,
            pictures: HashMap::new(),
            cursor_previews: HashMap::new(),
            insert_pending: None,
            edit_dialog: None,
            window_origin: None,
            bg_open: false,
            bg_ratio: 0,
            bg_picture: None,
            bg_tex: None,
            bg_insets: None,
            sizing: None,
            pending_crop: None,
            pending_sizing_apply: false,
            swallow_enter: false,
            emoji: None,
            emoji_previews: HashMap::new(),
            emoji_wanted: Vec::new(),
            emoji_codes: HashMap::new(),
            view: None,
            text: None,
            requests: Vec::new(),
            dark,
            waiting: None,
            findings: Vec::new(),
            text_to_copy: None,
            notice: None,
            clean: (0, 0),
            copied: None,
            normal_bounds: None,
            before_transform: Vec::new(),
            after_transform: Vec::new(),
            retired: Vec::new(),
            beautify: lx_core::beautify::Beautify::default(),
            chrome: chrome::Chrome::default(),
            styles: options::ToolStyles::default(),
            toolbar: crate::tbcustom::items(None, &crate::tbcustom::EDITOR),
            options_row: None,
        }
    }

    /// A good first window size (in physical pixels) for this image on a monitor of
    /// the given size and scale: the image at 100% if it fits, never tiny.
    pub fn preferred_window(&self, monitor_w: u32, monitor_h: u32, scale: f32) -> (u32, u32) {
        let chrome_w = (48.0 * scale) as u32;
        let chrome_h = ((TOOLBAR_ZONE + 48.0) * scale) as u32;
        let w = (self.base.width() + chrome_w).clamp((780.0 * scale) as u32, (monitor_w as f32 * 0.86) as u32);
        let h = (self.base.height() + chrome_h).clamp((480.0 * scale) as u32, (monitor_h as f32 * 0.84) as u32);
        (w, h)
    }

    /// Replaces the image after a rotate or flip (the annotations are already in it). The
    /// previous image and annotations are kept for undo.
    pub fn replace_base(&mut self, mut bitmap: Bitmap) {
        bitmap.premultiply();
        let fresh = Document::new(bitmap.width(), bitmap.height());
        let old_doc = std::mem::replace(&mut self.doc, fresh);
        let old_base = std::mem::replace(&mut self.base, Arc::new(bitmap));
        self.before_transform.push((old_base, old_doc));
        self.after_transform.clear();
        self.reset_view();
    }

    /// An image from the Image tool (EV.II:45-269): through the Insert image dialog when
    /// ShowInsertImageDialog is on, else in the centre. `centre` is the centre of the monitor
    /// the pointer is on, in window points.
    pub fn insert_image(&mut self, mut img: Bitmap, centre: Option<Pos2>) {
        if img.width() == 0 || img.height() == 0 {
            return;
        }
        img.premultiply();
        if self.styles.show_insert_dialog {
            self.insert_pending = Some((img, centre));
        } else {
            self.place_image(img, InsertAt::Centre, centre);
        }
    }

    /// The centre of the monitor the pointer is on, in window points.
    fn monitor_centre(&self, ppp: f32) -> Option<Pos2> {
        let (ox, oy) = self.window_origin?;
        let c = lx_platform::os::wins::monitor_rect_at(lx_platform::os::wins::cursor_pos())?.center();
        Some(pos2((c.x - ox) as f32 / ppp, (c.y - oy) as f32 / ppp))
    }

    /// A picked emoji (EV:1741-1780): a 160 x 160 picture centred on the centre of the
    /// pointer's monitor (clamped into the canvas), else the canvas centre; selected, with the
    /// tool on Select.
    pub(crate) fn insert_emoji(&mut self, code: &str, centre: Option<Pos2>) {
        let size = lx_core::emoji::STICKER_SIZE;
        let Some(bmp) = emoji_bitmap(code, size, lx_core::emoji::STICKER_PADDING) else { return };
        let o = self.doc.output_rect();
        let (ox, oy, ow, oh) = (o.x as f32, o.y as f32, o.w as f32, o.h as f32);
        let c = match centre.and_then(|c| self.view.map(|(xf, _)| xf.inv(c))) {
            Some(c) => Pt::new(c.x.clamp(ox, ox + ow), c.y.clamp(oy, oy + oh)),
            None => Pt::new(ox + ow / 2.0, oy + oh / 2.0),
        };
        let half = size as f32 / 2.0;
        let at = Pt::new((c.x - half).round(), (c.y - half).round());
        self.set_tool(Tool::Select);
        self.doc.checkpoint();
        let key = self.doc.add_picture(bmp);
        self.emoji_codes.insert(key, code.to_string());
        let id = self.doc.add(Shape::Picture { a: at, b: Pt::new(at.x + size as f32, at.y + size as f32), key, kind: annotate::PictureKind::Emoji }, self.style);
        self.selected = Some(id);
    }

    /// An emoji resized: drawn again at its new size (ceil of the larger side), in the same
    /// undo step as the resize.
    fn redraw_emoji(&mut self, id: u64) {
        let Some(Shape::Picture { a, b, key, kind: annotate::PictureKind::Emoji }) = self.doc.get(id).map(|i| i.shape.clone()) else { return };
        let Some(code) = self.emoji_codes.get(&key).cloned() else { return };
        // Drawn at most 1024 square and stretched beyond that, so a big resize cannot stall
        // the editor.
        let size = ((b.x - a.x).abs().max((b.y - a.y).abs()).ceil().max(1.0) as u32).min(EMOJI_MAX);
        if self.doc.picture(key).is_some_and(|p| p.width() == size) {
            return;
        }
        if let Some(bmp) = emoji_bitmap(&code, size, lx_core::emoji::STICKER_PADDING) {
            let fresh = self.doc.add_picture(bmp);
            self.emoji_codes.insert(fresh, code);
            self.doc.edit(id, |i| {
                if let Shape::Picture { key, .. } = &mut i.shape {
                    *key = fresh;
                }
            });
        }
    }

    /// The Background panel's picture, picked by the user.
    pub fn set_background_image(&mut self, path: String) {
        self.styles.bg.image = path;
        self.styles.bg.kind = "Image".into();
        self.styles.changed = true;
    }

    #[cfg(test)]
    pub(crate) fn set_background_kind_for_test(&mut self, kind: &str) {
        self.styles.bg.kind = kind.into();
    }

    /// The picked image could not be read.
    pub fn image_load_failed(&mut self, error: &str) {
        self.notify(format!("Failed to load image file.\n{error}"), "image-editor.image");
    }

    /// Adds the image as a picture at its natural size, selected, with the tool back on Select.
    pub(crate) fn place_image(&mut self, img: Bitmap, how: InsertAt, centre: Option<Pos2>) {
        let (w, h) = (img.width() as f32, img.height() as f32);
        // The canvas is what the output covers (a crop, else the whole image).
        let o = self.doc.output_rect();
        let (ox, oy, ow, oh) = (o.x as f32, o.y as f32, o.w as f32, o.h as f32);
        let at = match how {
            InsertAt::Centre => {
                // The monitor's centre on the canvas, else the visible canvas's centre;
                // clamped into the canvas.
                let c = self.view.map(|(xf, area)| xf.inv(centre.unwrap_or(area.center()))).unwrap_or(Pt::new(ox + ow / 2.0, oy + oh / 2.0));
                let c = Pt::new(c.x.clamp(ox, ox + ow), c.y.clamp(oy, oy + oh));
                Pt::new((c.x - w / 2.0).round(), (c.y - h / 2.0).round())
            }
            InsertAt::Below => {
                // The grown canvas starts at 0,0.
                self.grow_output((w - ow).max(0.0) as u32, h as u32);
                Pt::new(0.0, oh)
            }
            InsertAt::Right => {
                self.grow_output(w as u32, (h - oh).max(0.0) as u32);
                Pt::new(ow, 0.0)
            }
        };
        self.set_tool(Tool::Select);
        self.doc.checkpoint();
        let key = self.doc.add_picture(img);
        let id = self.doc.add(Shape::Picture { a: at, b: Pt::new(at.x + w, at.y + h), key, kind: annotate::PictureKind::Image }, self.style);
        self.selected = Some(id);
        self.notify("Image inserted.", "image-editor.image");
    }

    /// Grows the canvas (the output: a crop, else the whole image) right and down with
    /// transparent pixels; a crop is applied first. Annotations keep their place on the
    /// canvas. Undo goes back to the smaller canvas.
    fn grow_output(&mut self, right: u32, down: u32) {
        if right == 0 && down == 0 {
            return;
        }
        let o = self.doc.output_rect();
        // Only the cropped part is kept; the rest of the new canvas is transparent.
        self.set_canvas(Rect::new(o.x, o.y, o.w + right as i32, o.h + down as i32), [0, 0, 0, 0], o);
        self.reset_view();
    }

    /// Makes `frame` (image pixels, may reach past the image) the new canvas: the image's
    /// pixels inside it are kept, the rest is `fill` (RGBA); annotations keep their place on
    /// the canvas; a crop is dropped. Undo goes back to the old canvas. The view is the
    /// caller's to reset.
    fn set_canvas(&mut self, frame: Rect, fill: [u8; 4], keep: Rect) {
        let (w, h) = (frame.w.max(1) as u32, frame.h.max(1) as u32);
        let a = fill[3] as u32;
        let pm = |c: u8| ((c as u32 * a + 127) / 255) as u8;
        let mut bitmap = Bitmap::filled(w, h, [pm(fill[2]), pm(fill[1]), pm(fill[0]), fill[3]]);
        if let Some(keep) = frame.intersect(&self.base.bounds()).and_then(|f| f.intersect(&keep)) {
            let src = self.base.crop(keep);
            let (ox, oy) = ((keep.x - frame.x) as u32, (keep.y - frame.y) as u32);
            let row = src.width() as usize * 4;
            for y in 0..src.height() {
                let s = (y as usize) * row;
                let d = (((oy + y) * w + ox) * 4) as usize;
                bitmap.bgra_mut()[d..d + row].copy_from_slice(&src.bgra()[s..s + row]);
            }
        }
        let mut doc = Document::new(w, h);
        doc.copy_pictures_from(&self.doc);
        let (dx, dy) = (-(frame.x as f32), -(frame.y as f32));
        let shift = |p: Pt| Pt::new(p.x + dx, p.y + dy);
        // Annotations wholly in a cropped-away part stay away.
        let cropped = keep != Rect::new(0, 0, self.base.width() as i32, self.base.height() as i32);
        for item in self.doc.items() {
            if cropped {
                let (mn, mx) = item.bounds(None);
                if mx.x <= keep.x as f32 || mn.x >= keep.right() as f32 || mx.y <= keep.y as f32 || mn.y >= keep.bottom() as f32 {
                    continue;
                }
            }
            let mut shape = item.shape.clone();
            shape.map_points(shift);
            doc.add(shape, Style { sample: item.style.sample.map(shift), ..item.style });
        }
        let old_doc = std::mem::replace(&mut self.doc, doc);
        let old_base = std::mem::replace(&mut self.base, Arc::new(bitmap));
        self.before_transform.push((old_base, old_doc));
        self.after_transform.clear();
    }

    /// AutoExpandCanvasToFit (EC:386-470): after a shape or text is drawn, moved or resized
    /// past the edge, the canvas grows on the sides it crosses, 16 px past it, filled with the
    /// canvas fill colour; annotations move with the image. One undo step. Effects, crops
    /// and cut-outs never grow it.
    fn auto_expand(&mut self, id: u64) {
        if !self.styles.general.auto_expand || self.doc.crop().is_some() {
            return;
        }
        let Some(index) = self.doc.items().iter().position(|i| i.id == id) else { return };
        let item = &self.doc.items()[index];
        if item.shape.is_effect() {
            return;
        }
        let (mn, mx) = item.bounds(None);
        if ![mn.x, mn.y, mx.x, mx.y].iter().all(|v| v.is_finite()) {
            return;
        }
        let Some((left, top, right, bottom)) = expand_sides(mn, mx, self.base.width() as f32, self.base.height() as f32) else { return };
        let (w, h) = (self.base.width() as i32, self.base.height() as i32);
        let view = (self.zoom, self.fit, self.pan, self.view.map(|v| v.0.scale).unwrap_or(1.0));
        self.set_canvas(Rect::new(-left, -top, w + left + right, h + top + bottom), self.styles.canvas_fill, Rect::new(0, 0, w, h));
        self.reset_view();
        // The view stays where it was (unless it was fitting the window).
        (self.zoom, self.fit) = (view.0, view.1);
        self.pan = view.2 + vec2((right - left) as f32, (bottom - top) as f32) * view.3 / 2.0;
        self.selected = self.doc.items().get(index).map(|i| i.id);
    }

    /// Cut out (EC:747-794): the strip goes and the two parts join. Annotations inside it go,
    /// those after it move back, those across it are squeezed. One undo step.
    fn cut_out(&mut self, vertical: bool, start: i32, len: i32) {
        let bitmap = annotate::cut_strip(&self.base, vertical, start, len);
        let mut doc = Document::new(bitmap.width(), bitmap.height());
        doc.copy_pictures_from(&self.doc);
        let map = |p: Pt| if vertical { Pt::new(annotate::cut_map(p.x, start, len), p.y) } else { Pt::new(p.x, annotate::cut_map(p.y, start, len)) };
        let (s, e) = (start as f32, (start + len) as f32);
        for item in self.doc.items() {
            let (mn, mx) = item.bounds(None);
            let (lo, hi) = if vertical { (mn.x, mx.x) } else { (mn.y, mx.y) };
            if lo >= s && hi <= e {
                continue;
            }
            let mut shape = item.shape.clone();
            shape.map_points(map);
            // A smart eraser's sample point moves with it.
            let style = Style { sample: item.style.sample.map(map), ..item.style };
            doc.add(shape, style);
        }
        if let Some(c) = self.doc.crop() {
            let a = map(Pt::new(c.x as f32, c.y as f32));
            let b = map(Pt::new(c.right() as f32, c.bottom() as f32));
            let r = Rect::new(a.x as i32, a.y as i32, (b.x - a.x) as i32, (b.y - a.y) as i32);
            doc.set_crop((r.w > 0 && r.h > 0).then_some(r));
        }
        let (w, h) = (bitmap.width(), bitmap.height());
        let old_doc = std::mem::replace(&mut self.doc, doc);
        let old_base = std::mem::replace(&mut self.base, Arc::new(bitmap));
        self.before_transform.push((old_base, old_doc));
        self.after_transform.clear();
        self.selected = None;
        self.reset_view();
        self.notify(format!("Image cut out.
Size: {w}x{h}"), "image-editor.cut-out");
    }

    /// PerformCrop: the output becomes `rect` (one undo step).
    fn apply_crop(&mut self, rect: Rect) {
        self.pending_crop = None;
        self.doc.checkpoint();
        self.doc.set_crop(Some(rect));
        self.fit = true;
    }

    /// Undo, reaching back past rotations and flips.
    fn undo(&mut self) {
        self.close_sizing();
        if self.doc.can_undo() {
            self.doc.undo();
        } else if let Some((base, doc)) = self.before_transform.pop() {
            let now_base = std::mem::replace(&mut self.base, base);
            let now_doc = std::mem::replace(&mut self.doc, doc);
            self.after_transform.push((now_base, now_doc));
            self.reset_view();
        }
        self.selected = None;
    }

    /// Redo, including a rotate or flip that was undone.
    fn redo(&mut self) {
        self.close_sizing();
        if self.doc.can_redo() {
            self.doc.redo();
        } else if let Some((base, doc)) = self.after_transform.pop() {
            let now_base = std::mem::replace(&mut self.base, base);
            let now_doc = std::mem::replace(&mut self.doc, doc);
            self.before_transform.push((now_base, now_doc));
            self.reset_view();
        }
        self.selected = None;
    }

    fn can_redo(&self) -> bool {
        self.doc.can_redo() || !self.after_transform.is_empty()
    }

    fn can_undo(&self) -> bool {
        self.doc.can_undo() || !self.before_transform.is_empty()
    }

    /// After the image itself changed: new textures, fit to the window, nothing selected.
    fn reset_view(&mut self) {
        self.retired.extend(self.base_tex.take().into_iter().flatten());
        self.retired.extend(self.effects.drain().map(|(_, e)| e.tex));
        // The spotlight blur was made from the old image.
        self.retired.extend(self.spot_blur.take().map(|s| s.1));
        self.retired.extend(self.pictures.drain().flat_map(|(_, t)| t));
        // The Canvas size tool closes when the image changes under it.
        self.sizing = None;
        self.pending_crop = None;
        self.pending_sizing_apply = false;
        self.selected = None;
        self.drag = None;
        self.findings.clear();
        self.fit = true;
    }

    fn sync_textures(&mut self, gpu: &mut Gpu) {
        for tex in self.retired.drain(..) {
            gpu.free(tex);
        }
        if self.base_tex.is_none() {
            self.base_tex = gpu.upload_pair(&self.base);
        }
        // Drop effect textures whose item is gone, refresh those whose inputs changed.
        let live: Vec<u64> = self.doc.items().iter().filter(|i| effect_code(&i.shape).is_some()).map(|i| i.id).collect();
        let stale: Vec<u64> = self.effects.keys().copied().filter(|id| !live.contains(id)).collect();
        for id in stale {
            if let Some(e) = self.effects.remove(&id) {
                gpu.free(e.tex);
            }
        }
        // The Background panel's picture.
        let want = self.bg_open.then(|| self.bg_picture.clone().and_then(|(p, b)| b.map(|b| (p, b)))).flatten();
        if self.bg_tex.as_ref().map(|t| &t.0) != want.as_ref().map(|w| &w.0) {
            self.retired.extend(self.bg_tex.take().map(|t| t.1));
            if let Some((path, b)) = want {
                if let Some(t) = gpu.upload(&b, false) {
                    self.bg_tex = Some((path, t));
                }
            }
        }
        // The emoji picker's previews: a few per frame, so it opens at once.
        for code in std::mem::take(&mut self.emoji_wanted).into_iter().take(12) {
            if let std::collections::hash_map::Entry::Vacant(slot) = self.emoji_previews.entry(code) {
                let tex = emoji_bitmap(slot.key(), lx_core::emoji::PREVIEW_SIZE, lx_core::emoji::PREVIEW_PADDING).and_then(|b| gpu.upload(&b, false));
                slot.insert(tex);
            }
        }
        // The cursor type picker's previews, while it can show.
        if self.current_tool() == Tool::Cursor && self.cursor_previews.is_empty() {
            for k in 0..annotate::CURSOR_TYPES.len() as u8 {
                if let Some(b) = cursor_picture(k) {
                    if let Some(t) = gpu.upload(&b, false) {
                        self.cursor_previews.insert(k, (t, vec2(b.width() as f32, b.height() as f32)));
                    }
                }
            }
        }
        // Pictures: their textures, once each.
        // Pictures: their textures, once each; freed once no item shows them (undo uploads
        // them again).
        let keys: Vec<u64> = self.doc.items().iter().filter_map(|i| if let Shape::Picture { key, .. } = i.shape { Some(key) } else { None }).collect();
        let unused: Vec<u64> = self.pictures.keys().copied().filter(|k| !keys.contains(k)).collect();
        for k in unused {
            for t in self.pictures.remove(&k).into_iter().flatten() {
                gpu.free(t);
            }
        }
        for key in keys {
            if !self.pictures.contains_key(&key) {
                if let Some(t) = self.doc.picture(key).and_then(|b| gpu.upload_pair(b)) {
                    self.pictures.insert(key, t);
                }
            }
        }
        // Spotlights: the image blurred by the largest blur of them.
        let blur = self.doc.items().iter().filter(|i| matches!(i.shape, Shape::Spotlight { .. })).map(|i| i.style.blur.max(0.0).round() as u32).max().unwrap_or(0);
        if self.spot_blur.map(|s| s.0) != Some(blur).filter(|b| *b > 0) {
            if let Some((_, t)) = self.spot_blur.take() {
                gpu.free(t);
            }
            if blur > 0 {
                let all = Rect::new(0, 0, self.base.width() as i32, self.base.height() as i32);
                if let Some(t) = gpu.upload(&annotate::blur_sigma(&self.base, all, blur as f32), false) {
                    self.spot_blur = Some((blur, t));
                }
            }
        }
        for item in self.doc.items() {
            let Some(code) = effect_code(&item.shape) else { continue };
            let Some((a, b)) = item.shape.ends() else { continue };
            let Some(rect) = annotate::pixel_rect(a, b, self.base.width(), self.base.height()) else {
                // Wholly off the image: nothing to show (as the export).
                if let Some(old) = self.effects.remove(&item.id) {
                    gpu.free(old.tex);
                }
                continue;
            };
            // Also the colour (highlight), the zoom (magnify) or the sampled corner (smart eraser).
            let extra = match &item.shape {
                Shape::Highlight { .. } => item.style.rgb,
                Shape::Magnify { .. } | Shape::Blur { .. } | Shape::Pixelate { .. } => [item.style.strength.clamp(0.0, 255.0) as u8, 0, 0],
                Shape::SmartEraser { a, .. } => {
                    let s = item.style.sample.unwrap_or(*a);
                    [(s.x.round() as i32 & 0xFF) as u8, (s.y.round() as i32 & 0xFF) as u8, ((s.x.round() as i32 >> 8) ^ (s.y.round() as i32 >> 8)) as u8]
                }
                _ => [0; 3],
            };
            let key = (rect, code, extra);
            if self.effects.get(&item.id).map(|e| e.key == key).unwrap_or(false) {
                continue;
            }
            if let Some(old) = self.effects.remove(&item.id) {
                gpu.free(old.tex);
            }
            if let Some((_, bmp)) = effect_bitmap(&self.base, item) {
                if let Some(tex) = gpu.upload(&bmp, false) {
                    self.effects.insert(item.id, EffectTex { key, tex });
                }
            }
        }
    }

    fn ask_text(&mut self, purpose: TextPurpose) {
        if self.waiting.is_none() {
            self.waiting = Some(purpose);
            self.notice = Some(match purpose {
                TextPurpose::Copy => "Reading text…".into(),
                TextPurpose::FindSensitive => "Looking for sensitive information…".into(),
            });
            self.requests.push(Request::Recognize);
        }
    }

    /// The host calls this with the result of the text recognition it was asked for.
    pub fn set_text_result(&mut self, result: Result<OcrResult, String>) {
        let Some(purpose) = self.waiting.take() else { return };
        match (purpose, result) {
            (_, Err(e)) => self.notice = Some(format!("Could not read text: {e}")),
            (TextPurpose::Copy, Ok(ocr)) => {
                let text = ocr.text();
                if text.trim().is_empty() {
                    self.notice = Some("No text found in this image".into());
                } else {
                    self.notice = Some(format!("Copied {} lines of text", ocr.lines.len()));
                    self.text_to_copy = Some(text);
                    self.requests.push(Request::CopyText);
                }
            }
            (TextPurpose::FindSensitive, Ok(ocr)) => {
                self.findings = redact::scan(&ocr);
                self.notice = if self.findings.is_empty() { Some("Nothing sensitive found. Check by eye before sharing.".into()) } else { None };
            }
        }
    }

    /// Covers one finding with opaque boxes, slightly larger than the text.
    fn redact_finding(&mut self, finding: &redact::Finding) {
        for r in &finding.rects {
            let r = r.inflate(2);
            self.doc.add(Shape::Redact { a: Pt::new(r.x as f32, r.y as f32), b: Pt::new(r.right() as f32, r.bottom() as f32) }, self.style);
        }
    }

    fn redact_all(&mut self) {
        if self.findings.is_empty() {
            return;
        }
        self.doc.checkpoint();
        for f in std::mem::take(&mut self.findings) {
            self.redact_finding(&f);
        }
        self.notice = Some("Redacted. Check by eye before sharing.".into());
    }
    fn set_tool(&mut self, tool: Tool) {
        self.commit_text();
        // Another tool cancels a crop waiting for confirmation (CancelCrop).
        if tool != Tool::Crop {
            self.pending_crop = None;
        }
        self.tool = tool;
        if tool != Tool::Select {
            self.selected = None;
            // The tool's remembered options (ImageEditorOptions).
            self.style = self.styles.style_for(tool);
            self.styles.used(tool);
        }
    }

    /// Opens a balloon's text editor. A new balloon smaller than 50 x 30 grows to 200 x 100
    /// from its top-left first, unless it sizes itself (ESC.TE:64-96).
    fn start_balloon_text(&mut self, id: u64, new: bool) {
        let Some(item) = self.doc.get(id) else { return };
        let Shape::Balloon { a, b, text, .. } = &item.shape else { return };
        let (mn, mx) = annotate::balloon_body(*a, *b);
        let buf = text.clone();
        let style = item.style;
        if new && !style.auto_size && (mx.x - mn.x < 50.0 || mx.y - mn.y < 30.0) {
            let (w, h) = ((mx.x - mn.x).max(200.0), (mx.y - mn.y).max(100.0));
            self.doc.edit(id, |i| i.shape.set_ends(mn, Pt::new(mn.x + w, mn.y + h)));
        }
        self.style = style;
        self.selected = Some(id);
        self.text = Some(TextEditing { id: Some(id), at: mn, buf, focused_once: false, balloon: true });
    }

    /// Auto size (SpeechBalloonAnnotation.TextFit): the body fits the text, keeping its
    /// top-left; the tail is pinned first so it keeps pointing at the same spot.
    fn fit_balloon(&mut self, id: u64, text: &str, measure: impl Fn(&Style, &str) -> (f32, f32)) {
        let Some(item) = self.doc.get(id) else { return };
        let Shape::Balloon { a, b, tail, .. } = &item.shape else { return };
        if !item.style.auto_size {
            return;
        }
        let (mn, _) = annotate::balloon_body(*a, *b);
        let (tw, th) = measure(&item.style, text);
        let stroke = item.style.width;
        let (w, h) = ((tw + 24.0 + stroke + 1.0).ceil(), (th + 24.0 + stroke).ceil());
        // The tail point is set (not placed: it still moves with the box), so resizing does not
        // swing it (EnsureTailPointInitialized).
        let pin = item.style.tail && tail.is_none();
        let tip = annotate::balloon_tip(*a, *b, *tail);
        let fresh = Pt::new(mn.x + w, mn.y + h);
        if (fresh.x - b.x.max(a.x)).abs() > 0.01 || (fresh.y - b.y.max(a.y)).abs() > 0.01 {
            self.doc.edit(id, |i| {
                if let Shape::Balloon { a, b, tail, .. } = &mut i.shape {
                    *a = mn;
                    *b = fresh;
                    if pin {
                        *tail = Some(tip);
                    }
                }
            });
        }
    }

    /// The Background panel's effect on the view: the background over the whole output, the
    /// card's shadow and padding ring, then the image (its shown part) with rounded corners.
    #[allow(clippy::too_many_arguments)]
    fn paint_background(&self, painter: &egui::Painter, xf: &Xf, o: &lx_core::background::Background, l: &lx_core::background::Layout, out: Rect, f0: Vec2, fsize: Vec2) {
        use lx_core::background::Fill;
        let s = xf.scale;
        let frame = ERect::from_min_size(xf.origin + f0 * s, fsize * s);
        let at = |x: i32, y: i32| frame.min + vec2(x as f32, y as f32) * s;
        match &o.fill {
            Fill::Transparent => checkerboard(&painter.with_clip_rect(frame.intersect(painter.clip_rect())), frame, self.dark),
            Fill::Color(c) => {
                painter.rect_filled(frame, 0.0, rgba(*c));
            }
            Fill::Gradient(c0, c1) => {
                // Linear top-left to bottom-right: t at the other two corners follows the shape.
                let (w, h) = (fsize.x, fsize.y);
                let d2 = (w * w + h * h).max(1.0);
                let mix = |t: f32| {
                    let m = |k: usize| (c0[k] as f32 * (1.0 - t) + c1[k] as f32 * t).round() as u8;
                    Color32::from_rgba_unmultiplied(m(0), m(1), m(2), m(3))
                };
                let mut mesh = egui::Mesh::default();
                mesh.colored_vertex(frame.left_top(), mix(0.0));
                mesh.colored_vertex(frame.right_top(), mix(w * w / d2));
                mesh.colored_vertex(frame.right_bottom(), mix(1.0));
                mesh.colored_vertex(frame.left_bottom(), mix(h * h / d2));
                mesh.add_triangle(0, 1, 2);
                mesh.add_triangle(0, 2, 3);
                painter.add(mesh);
            }
            Fill::Image(b) => {
                if let Some((_, tex)) = &self.bg_tex {
                    // UniformToFill: the picture covers the frame, centred, the rest cropped.
                    let sc = (fsize.x / b.width() as f32).max(fsize.y / b.height() as f32);
                    let (uw, uh) = (fsize.x / (b.width() as f32 * sc), fsize.y / (b.height() as f32 * sc));
                    let uv = ERect::from_center_size(pos2(0.5, 0.5), vec2(uw, uh));
                    painter.image(*tex, frame, uv, Color32::WHITE);
                }
            }
        }
        let card = ERect::from_min_max(at(l.card.x, l.card.y), at(l.card.right(), l.card.bottom()));
        let cr = |r: f32| CornerRadius::same((r * s).round().clamp(0.0, 255.0) as u8);
        if o.shadow > 0 {
            let shadow = egui::epaint::Shadow { offset: [0, (10.0 * s).round().clamp(-127.0, 127.0) as i8], blur: (o.shadow as f32 * s).round().clamp(0.0, 255.0) as u8, spread: 0, color: Color32::from_black_alpha(80) };
            painter.add(shadow.as_shape(card, cr(o.radius as f32)));
        }
        if o.padding > 0 {
            let c = self.base.pixel(out.x as u32, out.y as u32);
            painter.rect_filled(card, cr(o.radius as f32), Color32::from_rgba_premultiplied(c[2], c[1], c[0], c[3]));
        }
        let shown = ERect::from_min_size(at(l.image_at.0, l.image_at.1), vec2(l.shown.w as f32, l.shown.h as f32) * s);
        let (bw, bh) = (self.base.width() as f32, self.base.height() as f32);
        let (sx0, sy0) = ((out.x + l.shown.x) as f32, (out.y + l.shown.y) as f32);
        let uv = ERect::from_min_max(pos2(sx0 / bw, sy0 / bh), pos2((sx0 + l.shown.w as f32) / bw, (sy0 + l.shown.h as f32) / bh));
        let irad = if o.padding == 0 { o.radius as f32 } else { (o.radius as f32 - o.padding as f32).max(0.0) };
        if let Some([linear, nearest]) = self.base_tex {
            let tex = if self.zoom >= 1.0 { nearest } else { linear };
            painter.add(egui::epaint::RectShape::filled(shown, cr(irad), Color32::WHITE).with_texture(tex, uv));
        }
    }

    /// The Background panel's effect, while it is open.
    pub(crate) fn background(&mut self) -> Option<lx_core::background::Background> {
        use lx_core::background::{Background, Fill, RATIOS};
        if !self.bg_open {
            return None;
        }
        let o = &self.styles.bg;
        let fill = match o.kind.as_str() {
            "Gradient" => Fill::Gradient(o.grad1, o.grad2),
            "Color" => Fill::Color(o.color),
            "Image" | "Wallpaper" => {
                let path = if o.kind == "Image" { o.image.clone() } else { lx_platform::os::wins::wallpaper_path().unwrap_or_default() };
                if self.bg_picture.as_ref().is_none_or(|(p, _)| *p != path) {
                    let pic = (!path.is_empty()).then(|| lx_platform::os::image::load(std::path::Path::new(&path)).ok()).flatten().map(|mut b| {
                        b.premultiply();
                        Arc::new(b)
                    });
                    self.bg_picture = Some((path.clone(), pic));
                }
                self.bg_picture.as_ref().and_then(|(_, b)| b.clone()).map(Fill::Image).unwrap_or(Fill::Transparent)
            }
            _ => Fill::Transparent,
        };
        let o = &self.styles.bg;
        Some(Background { margin: o.margin.round() as u32, padding: o.padding.round() as u32, smart_padding: o.smart, radius: o.radius.round() as u32, shadow: o.shadow.round() as u32, ratio: RATIOS[self.bg_ratio.min(8)].1, fill })
    }

    /// The smart padding cut for the current image (found once per image); when there is
    /// none, the option switches itself off.
    fn background_insets(&mut self) -> Option<Rect> {
        if !self.styles.bg.smart {
            return None;
        }
        if self.bg_insets.as_ref().is_none_or(|(b, _)| !Arc::ptr_eq(b, &self.base)) {
            self.bg_insets = Some((self.base.clone(), lx_core::background::smart_insets(&self.base)));
        }
        let found = self.bg_insets.as_ref().and_then(|(_, r)| *r);
        if found.is_none() {
            self.styles.bg.smart = false;
            self.styles.changed = true;
        }
        found
    }

    /// The export with the Background panel's effect when it is open (what Copy, Save, Upload
    /// and Pin hand out).
    pub fn export(&mut self, painter: &mut Painter, fonts: &theme::Fonts) -> Option<Bitmap> {
        let flat = self.export_flat(painter, fonts)?;
        let Some(bg) = self.background() else { return Some(flat) };
        let whole = self.doc.output_rect() == Rect::new(0, 0, self.base.width() as i32, self.base.height() as i32);
        let insets = if bg.smart_padding && whole { self.background_insets() } else { None };
        Some(lx_core::background::compose(&flat, insets, &bg))
    }

    /// A moved picture lands on whole pixels, so it stays sharp.
    fn snap_picture(&mut self, id: u64) {
        if let Some(Shape::Picture { a, .. }) = self.doc.get(id).map(|i| &i.shape) {
            let (dx, dy) = (a.x.round() - a.x, a.y.round() - a.y);
            if dx != 0.0 || dy != 0.0 {
                self.doc.edit(id, |i| i.shape.translate(dx, dy));
            }
        }
    }

    /// The cursor type picker: remembered for the Cursor tool, and a selected cursor takes it.
    fn set_cursor_type(&mut self, kind: u8) {
        self.styles.set_cursor(kind);
        let Some(id) = self.selected else { return };
        let Some(Shape::Picture { a, kind: annotate::PictureKind::Cursor(old), .. }) = self.doc.get(id).map(|i| i.shape.clone()) else { return };
        if old == kind {
            return;
        }
        if let Some(bmp) = cursor_picture(kind) {
            self.doc.checkpoint();
            let (w, h) = (bmp.width() as f32, bmp.height() as f32);
            let key = self.doc.add_shared_picture(bmp);
            self.doc.edit(id, |i| i.shape = Shape::Picture { a, b: Pt::new(a.x + w, a.y + h), key, kind: annotate::PictureKind::Cursor(kind) });
        }
    }

    fn commit_text(&mut self) {
        let Some(t) = self.text.take() else { return };
        // A balloon's text is set as it is (no undo step of its own; ESC.TE:42-133).
        if t.balloon {
            if let Some(id) = t.id {
                self.doc.edit(id, |i| {
                    if let Shape::Balloon { text, .. } = &mut i.shape {
                        *text = t.buf.clone();
                    }
                });
                self.selected = Some(id);
            }
            return;
        }
        let text = t.buf.trim_end().to_string();
        match (t.id, text.is_empty()) {
            (Some(id), true) => {
                self.doc.checkpoint();
                self.doc.remove(id);
            }
            (Some(id), false) => {
                if self.doc.get(id).map(|i| !matches!(&i.shape, Shape::Text { text: old, .. } if *old == text)).unwrap_or(false) {
                    self.doc.checkpoint();
                    self.doc.edit(id, |i| i.shape = Shape::Text { at: t.at, text });
                }
            }
            (None, false) => {
                self.doc.checkpoint();
                let id = self.doc.add(Shape::Text { at: t.at, text }, self.style);
                self.selected = Some(id);
                self.auto_expand(id);
            }
            (None, true) => {}
        }
    }

    fn apply_style(&mut self, f: impl Fn(&mut Style)) {
        self.apply_style_step(f, true);
    }

    /// As `apply_style`; `step` false changes a selected shape without a new undo step (the
    /// frames of a slider drag after its first).
    fn apply_style_step(&mut self, f: impl Fn(&mut Style), step: bool) {
        f(&mut self.style);
        // The tool whose options these are: the selected shape's, or the current tool's.
        let mut tool = self.tool;
        if let Some(id) = self.selected {
            // An undo step only when the shape's look actually changes.
            if let Some(i) = self.doc.get(id) {
                let mut after = i.style;
                f(&mut after);
                if after != i.style {
                    if step {
                        self.doc.checkpoint();
                    }
                    self.doc.edit(id, |i| f(&mut i.style));
                }
            }
            if let Some(i) = self.doc.get(id) {
                tool = chrome::tool_of(&i.shape);
            }
        }
        let st = self.style;
        self.styles.store(tool, &st);
    }

    /// Takes the tools' styles from the task's ImageEditorOptions, and opens on the last tool.
    pub fn load_options(&mut self, v: &serde_json::Value) {
        self.styles = options::ToolStyles::load(v);
        self.toolbar = crate::tbcustom::items(v.get("ToolbarItems"), &crate::tbcustom::EDITOR);
        self.tool = self.styles.last_tool;
        self.style = self.styles.style_for(self.tool);
        // ZoomToFitOnOpen: else the image opens at 100%.
        self.fit = self.styles.general.zoom_to_fit;
        if !self.fit {
            self.zoom = 1.0;
            self.pan = Vec2::ZERO;
        }
        self.clean = self.edit_state();
    }

    /// The image editor's general options.
    pub(crate) fn general(&self) -> options::General {
        self.styles.general
    }

    fn edit_state(&self) -> (u64, usize) {
        (self.doc.revision(), self.before_transform.len())
    }

    /// IsDirty: changed since it was opened or saved.
    pub fn is_dirty(&self) -> bool {
        self.edit_state() != self.clean
    }

    /// After Save: no unsaved changes.
    pub fn mark_saved(&mut self) {
        self.clean = self.edit_state();
    }

    /// AutoCopyImageToClipboard: the image goes to the clipboard when it opens and after each
    /// change (no toast; ShareX's QueueAutoCopyImageToClipboard).
    fn auto_copy(&mut self) {
        if !self.styles.general.auto_copy || self.drag.is_some() {
            return;
        }
        let now = self.edit_state();
        if self.copied != Some(now) {
            self.copied = Some(now);
            self.requests.push(Request::Copy { close: false });
        }
    }

    /// A tool's options changed since they were last taken.
    pub fn options_dirty(&self) -> bool {
        self.styles.changed
    }

    /// Writes changed tool styles into ImageEditorOptions; true if anything changed.
    pub fn take_options(&mut self, v: &mut serde_json::Value) -> bool {
        if !self.styles.changed {
            return false;
        }
        self.styles.changed = false;
        self.styles.write(v);
        true
    }

    // ---- interface ----

    pub fn ui(&mut self, ui: &mut egui::Ui, gpu: &mut Gpu) {
        let p = Palette::of(self.dark);
        self.sync_textures(gpu);
        self.auto_copy();
        let full = ui.max_rect();
        self.chrome.now = ui.input(|i| i.time);
        ui.painter().rect_filled(full, 0.0, crate::sx::Sx::of(self.dark).bg_main);
        // Before anything reacts to this frame's presses: whether a press or Escape was
        // meant for an open menu, popup, text box or toolbar.
        self.chrome.before_input(ui, self.text.is_some());
        // A modal dialog takes the keys and the pointer.
        if self.insert_pending.is_none() && self.emoji.is_none() {
            self.keys(ui);
        }
        // The canvas fills the window less an 8 px margin; the toolbars float over it, and the
        // image fits between them.
        let mut canvas = full.shrink(8.0);
        // The Background panel takes the left 282.
        if self.bg_open {
            canvas.min.x = (canvas.min.x + 282.0).min(canvas.max.x - 1.0);
        }
        self.canvas(ui, canvas, &p);
        self.chrome_ui(ui, full);
        self.insert_dialog(ui, full);
        self.edit_dialog_ui(ui, full);
        self.emoji_dialog(ui, full);
        if !self.emoji_wanted.is_empty() {
            ui.ctx().request_repaint();
        }
        // Effect textures may have changed during this frame's input handling.
        self.sync_textures(gpu);
    }

    fn canvas(&mut self, ui: &mut egui::Ui, canvas: ERect, _p: &Palette) {
        let ppp = ui.ctx().pixels_per_point();
        let (iw, ih) = (self.base.width() as f32, self.base.height() as f32);
        // With the Background panel open the view is the whole output: the frame (its
        // top-left in image pixels, and its size) around the image.
        let bg = self.background();
        let out = self.doc.output_rect();
        let whole = out == Rect::new(0, 0, iw as i32, ih as i32);
        let bg_layout = match &bg {
            Some(o) => {
                let insets = if o.smart_padding && whole { self.background_insets() } else { None };
                Some(lx_core::background::layout(out.w as u32, out.h as u32, insets, o))
            }
            None => None,
        };
        let (f0, fw, fh) = match bg_layout {
            Some(l) => (vec2((out.x + l.shown.x - l.image_at.0) as f32, (out.y + l.shown.y - l.image_at.1) as f32), l.out_w as f32, l.out_h as f32),
            None => (Vec2::ZERO, iw, ih),
        };
        // ShareX's Zoom to Fit: the viewport less 24, never above 100% when opening.
        let margin = 12.0;
        let fit_zoom = (((canvas.width() - margin * 2.0) * ppp / fw).min((canvas.height() - margin * 2.0) * ppp / fh)).clamp(0.02, 1.0);
        if self.fit {
            self.zoom = fit_zoom;
            self.pan = Vec2::ZERO;
        }

        let resp = ui.interact(canvas, ui.scope_id().with("canvas"), Sense::click_and_drag());
        let hover = resp.hover_pos();
        // (The Canvas size tool takes its own right click.)
        if resp.secondary_clicked() && self.sizing.is_none() && self.pending_crop.is_none() {
            if let Some(at) = resp.interact_pointer_pos() {
                // RightClickDeletesShape: a shape of the current tool under the pointer is
                // deleted (as Delete, so it can be undone); elsewhere the menu opens.
                let under = (self.drag.is_none() && self.styles.general.right_click_deletes)
                    .then(|| self.view.map(|(xf, _)| xf.inv(at)))
                    .flatten()
                    .and_then(|p| {
                        let (tool, painter) = (self.tool, ui.painter().clone());
                        let measure = |item: &Item| text_size(&painter, item);
                        self.doc.hit_where(p, 10.0, &measure, |i| tool != Tool::Select && chrome::tool_of(&i.shape) == tool)
                    });
                if let Some(id) = under {
                    self.doc.checkpoint();
                    self.doc.remove(id);
                    if self.selected == Some(id) {
                        self.selected = None;
                    }
                } else if let Some(drag) = self.drag.take() {
                    // A right press while drawing cancels the shape (and its undo step).
                    match drag {
                        Drag::Create { id, .. } => {
                            self.doc.remove(id);
                            self.doc.undo();
                        }
                        Drag::Move { id, .. } => self.snap_picture(id),
                        Drag::Resize { id, .. } => self.redraw_emoji(id),
                        _ => {}
                    }
                } else if !self.chrome.press_blocked {
                    self.open_canvas_menu(ui, at);
                }
            }
        }

        // Zoom about the pointer; scroll pans.
        let (zoom_delta, scroll, cmd, fit_key, full_key, space, middle) = ui.input(|i| {
            (
                i.zoom_delta(),
                i.smooth_scroll_delta,
                i.modifiers.command,
                i.modifiers.command && i.key_pressed(Key::Num0),
                i.modifiers.command && i.key_pressed(Key::Num1),
                i.key_down(Key::Space),
                i.pointer.middle_down(),
            )
        });
        let scale_before = self.zoom / ppp;
        let size_before = vec2(fw, fh) * scale_before;
        let origin_before = canvas.center() - size_before / 2.0 + self.pan - f0 * scale_before;
        if resp.hovered() && zoom_delta != 1.0 {
            let anchor = hover.unwrap_or(canvas.center());
            let img = Xf { origin: origin_before, scale: scale_before }.inv(anchor);
            self.zoom = (self.zoom * zoom_delta).clamp(0.05, 32.0);
            self.fit = false;
            let s = self.zoom / ppp;
            let new_origin = pos2(anchor.x - img.x * s, anchor.y - img.y * s);
            self.pan = new_origin + f0 * s - (canvas.center() - vec2(fw, fh) * s / 2.0);
        } else if resp.hovered() && scroll != Vec2::ZERO && !cmd {
            self.pan += scroll;
            self.fit = false;
        }
        if fit_key {
            self.fit = true;
        }
        if full_key {
            self.zoom = 1.0;
            self.pan = Vec2::ZERO;
            self.fit = false;
        }

        let scale = self.zoom / ppp;
        let size = vec2(iw, ih) * scale;
        // Snap the image origin to physical pixels so 100% zoom is pixel-exact.
        let raw = canvas.center() - vec2(fw, fh) * scale / 2.0 + self.pan - f0 * scale;
        let origin = pos2((raw.x * ppp).round() / ppp, (raw.y * ppp).round() / ppp);
        let xf = Xf { origin, scale };
        self.view = Some((xf, canvas));
        let painter = ui.painter().with_clip_rect(canvas);
        let image_rect = ERect::from_min_size(origin, size);

        // ---- paint ----
        if let (Some(o), Some(l)) = (&bg, bg_layout) {
            self.paint_background(&painter, &xf, o, &l, out, f0, vec2(fw, fh));
        } else {
            // The checkered board shows through transparent pixels, with a 1 px border.
            checkerboard(&painter.with_clip_rect(image_rect.intersect(canvas)), image_rect, self.dark);
            painter.rect_stroke(image_rect.expand(1.0), 0.0, Stroke::new(1.0, crate::sx::Sx::of(self.dark).border), StrokeKind::Inside);
            if let Some([linear, nearest]) = self.base_tex {
                // Nearest sampling when magnified shows true pixels; linear when reduced avoids shimmer.
                let tex = if self.zoom >= 1.0 { nearest } else { linear };
                painter.image(tex, image_rect, ERect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
            }
        }
        // With the Background panel open, annotations show only on the card's image.
        let item_painter = match bg_layout {
            Some(l) => {
                let r = Rect::new(out.x + l.shown.x, out.y + l.shown.y, l.shown.w, l.shown.h);
                ui.painter().with_clip_rect(xf.rect(r).intersect(canvas))
            }
            None => painter.clone(),
        };
        if let Some([linear, nearest]) = self.base_tex {
            let tex = if self.zoom >= 1.0 { nearest } else { linear };
            paint_spotlights(&item_painter, self.doc.items(), &xf, tex, Rect::new(0, 0, self.base.width() as i32, self.base.height() as i32), self.spot_blur.map(|s| s.1));
        }
        let editing_id = self.text.as_ref().and_then(|t| t.id);
        for pass_effects in [true, false] {
            for item in self.doc.items() {
                if item.shape.is_effect() != pass_effects {
                    continue;
                }
                // A balloon being typed into shows its body under the text box.
                if Some(item.id) == editing_id {
                    if let Shape::Balloon { a, b, tail, .. } = &item.shape {
                        paint_balloon(&item_painter, &item.style, &xf, *a, *b, *tail, "", false);
                    }
                    continue;
                }
                let effect = match item.shape {
                    // Pixel for pixel when drawn at its own size and zoomed in, as the image.
                    Shape::Picture { key, a, b, .. } => self.pictures.get(&key).map(|[smooth, sharp]| {
                        let own = self.doc.picture(key).is_some_and(|p| at_own_size(p, a, b));
                        (if own && self.zoom >= 1.0 { *sharp } else { *smooth }, Rect::default())
                    }),
                    _ => self.effects.get(&item.id).map(|e| (e.tex, e.key.0)),
                };
                paint_item(&item_painter, item, &xf, effect);
            }
        }
        // Outside the crop is dimmed rather than hidden, so the crop can be reconsidered
        // (with the Background panel open the crop is the card, so nothing is dimmed).
        let crop = match &self.drag {
            Some(Drag::Crop { from, to }) => annotate::pixel_rect(*from, *to, self.base.width(), self.base.height()),
            _ if bg.is_some() => None,
            _ => self.doc.crop(),
        };
        // Clone: the box being taken (EIC:363-375).
        if let Some(Drag::Clone { from, to }) = &self.drag {
            let r = ERect::from_two_pos(xf.p(*from), xf.p(*to));
            painter.rect_filled(r, 0.0, Color32::from_rgba_unmultiplied(0, 120, 215, 40));
            let pts = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
            painter.extend(egui::Shape::dashed_line(&pts, Stroke::new(1.0, Color32::from_rgb(0x1E, 0x90, 0xFF)), 5.0, 3.0));
        }
        // Cut out: the strip to remove, or a small square until the direction is known.
        if let Some(Drag::CutOut { from, to }) = &self.drag {
            let (w, h) = (self.base.width() as f32, self.base.height() as f32);
            let r = match annotate::cut_out_strip(*from, *to, self.base.width(), self.base.height()) {
                Some((true, s, l)) => ERect::from_min_max(xf.p(Pt::new(s as f32, 0.0)), xf.p(Pt::new((s + l) as f32, h))),
                Some((false, s, l)) => ERect::from_min_max(xf.p(Pt::new(0.0, s as f32)), xf.p(Pt::new(w, (s + l) as f32))),
                None => ERect::from_center_size(xf.p(*from), vec2(30.0, 30.0) * xf.scale),
            };
            painter.rect_filled(r, 0.0, Color32::from_black_alpha(150));
            let pts = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
            painter.extend(egui::Shape::dashed_line(&pts, Stroke::new(1.0, Color32::WHITE), 5.0, 3.0));
        }
        if let Some(c) = crop {
            let r = xf.rect(c);
            let dim = Color32::from_black_alpha(140);
            painter.rect_filled(ERect::from_min_max(image_rect.min, pos2(image_rect.max.x, r.min.y)), 0.0, dim);
            painter.rect_filled(ERect::from_min_max(pos2(image_rect.min.x, r.max.y), image_rect.max), 0.0, dim);
            painter.rect_filled(ERect::from_min_max(pos2(image_rect.min.x, r.min.y), pos2(r.min.x, r.max.y)), 0.0, dim);
            painter.rect_filled(ERect::from_min_max(pos2(r.max.x, r.min.y), pos2(image_rect.max.x, r.max.y)), 0.0, dim);
            painter.rect_stroke(r, 0.0, Stroke::new(1.0, theme::ACCENT), StrokeKind::Outside);
        }

        // Hover and selection outline (a black and a white dashed line), then the handles.
        let measure = |item: &Item| text_size(&painter, item);
        let ctrl_held = ui.input(|i| i.modifiers.ctrl);
        let hovered = if self.drag.is_some() || matches!(self.tool, Tool::Crop | Tool::CutOut | Tool::Pen) || (ctrl_held && self.tool != Tool::Select) {
            None
        } else {
            hover.map(|h| xf.inv(h)).and_then(|at| match self.tool {
                Tool::Select => self.doc.hit(at, 10.0, &measure),
                tool => self.doc.hit_where(at, 10.0, &measure, |i| chrome::tool_of(&i.shape) == tool),
            })
        };
        for id in [hovered, self.selected].into_iter().flatten() {
            if let Some(item) = self.doc.get(id) {
                outline(&painter, item, &xf, measure(item));
            }
        }
        if let Some(item) = self.selected.and_then(|id| self.doc.get(id)) {
            let mut nodes: Vec<Pt> = match handles(item) {
                Handles::Ends(a, b) => vec![a, b],
                Handles::Box(mn, mx) => box_nodes(mn, mx).to_vec(),
                Handles::None => Vec::new(),
            };
            nodes.extend(balloon_tail_node(item));
            // 15 x 15 image pixels: the nodes grow and shrink with the zoom.
            let r = 7.5 * xf.scale;
            for n in nodes {
                let c = xf.p(n);
                let shadow = egui::epaint::Shadow { offset: [0, 0], blur: 8, spread: 0, color: Color32::from_black_alpha(0x64) };
                painter.add(shadow.as_shape(ERect::from_center_size(c, vec2(2.0 * r, 2.0 * r)), CornerRadius::same(255)));
                painter.circle_filled(c, r, Color32::WHITE);
            }
        }

        // ---- sensitive-information suggestions ----
        if !self.findings.is_empty() {
            let mut redact_one = None;
            for (n, f) in self.findings.iter().enumerate() {
                for r in &f.rects {
                    let sr = xf.rect(r.inflate(2));
                    painter.rect_filled(sr, CornerRadius::same(2), theme::ACCENT.gamma_multiply(0.22));
                    painter.rect_stroke(sr, CornerRadius::same(2), Stroke::new(1.5, theme::ACCENT), StrokeKind::Outside);
                    let hit = ui.interact(sr.intersect(canvas), ui.scope_id().with(("finding", n, r.x, r.y)), Sense::click());
                    if hit.clicked() {
                        redact_one = Some(n);
                    }
                    hit.on_hover_text(format!("{}: {}\nClick to redact", f.kind.label(), f.preview));
                }
            }
            if let Some(n) = redact_one {
                let f = self.findings.remove(n);
                self.doc.checkpoint();
                self.redact_finding(&f);
            }
            // One banner with the two decisions: cover them all, or leave them.
            let count = self.findings.len();
            if count > 0 {
                let text = if count == 1 { "1 sensitive item found".to_string() } else { format!("{count} sensitive items found") };
                let tg = painter.layout_no_wrap(text, theme::ui(12.5), Color32::WHITE);
                let bw = tg.size().x + 16.0 + 92.0 + 6.0 + 70.0 + 14.0;
                let banner = ERect::from_min_size(pos2(canvas.center().x - bw / 2.0, canvas.min.y + 12.0), vec2(bw, 38.0));
                painter.rect_filled(banner, CornerRadius::same(9), Color32::from_rgba_unmultiplied(14, 15, 17, 242));
                painter.rect_stroke(banner, CornerRadius::same(9), Stroke::new(1.0, theme::ACCENT.gamma_multiply(0.6)), StrokeKind::Inside);
                painter.galley(pos2(banner.min.x + 14.0, banner.center().y - tg.size().y / 2.0), tg, Color32::WHITE);
                let all = ERect::from_min_size(pos2(banner.max.x - 8.0 - 70.0 - 6.0 - 92.0, banner.min.y + 5.0), vec2(92.0, 28.0));
                let all_resp = ui.interact(all, ui.scope_id().with("redact-all"), Sense::click());
                painter.rect_filled(all, CornerRadius::same(theme::RADIUS), if all_resp.hovered() { theme::ACCENT.gamma_multiply(0.92) } else { theme::ACCENT });
                painter.text(all.center(), Align2::CENTER_CENTER, "Redact all", theme::semibold(12.5), Color32::from_rgb(0x17, 0x14, 0x08));
                let no = ERect::from_min_size(pos2(banner.max.x - 8.0 - 70.0, banner.min.y + 5.0), vec2(70.0, 28.0));
                let no_resp = ui.interact(no, ui.scope_id().with("redact-dismiss"), Sense::click());
                if no_resp.hovered() {
                    painter.rect_filled(no, CornerRadius::same(theme::RADIUS), Color32::from_white_alpha(24));
                }
                painter.text(no.center(), Align2::CENTER_CENTER, "Dismiss", theme::ui(12.5), Color32::from_rgb(0xC8, 0xCB, 0xD0));
                if all_resp.clicked() {
                    self.redact_all();
                } else if no_resp.clicked() {
                    self.findings.clear();
                }
            }
        }

        // ---- a balloon's text box: over the body, padding 12, wrapping, same font ----
        let mut fit = None;
        if let Some(t) = self.text.as_mut().filter(|t| t.balloon) {
            if let Some((a, b, st)) = t.id.and_then(|id| self.doc.get(id)).and_then(|i| match &i.shape {
                Shape::Balloon { a, b, .. } => Some((*a, *b, i.style)),
                _ => None,
            }) {
                let (mn, mx) = annotate::balloon_body(a, b);
                let body = ERect::from_min_max(xf.p(mn), xf.p(mx));
                // The fill, or a see-through dark or light one when the fill is nearly clear;
                // the text black or white when it would not stand out from the fill.
                let bg = if st.fill[3] < 20 {
                    if st.text[0] > 127 { Color32::from_black_alpha(0xAA) } else { Color32::from_white_alpha(0xAA) }
                } else {
                    rgba(st.fill)
                };
                let lum = |c: [u8; 4]| (0.299 * c[0] as f32 + 0.587 * c[1] as f32 + 0.114 * c[2] as f32) / 255.0;
                let ink = if st.fill[3] as f32 / 255.0 > 0.1 && (lum(st.text) - lum(st.fill)).abs() < 0.3 {
                    if lum(st.fill) > 0.5 { Color32::BLACK } else { Color32::WHITE }
                } else {
                    rgba(st.text)
                };
                painter.rect_filled(body, 0.0, bg);
                let pad = 12.0 * scale;
                let inner = body.shrink(pad);
                let edit = egui::TextEdit::multiline(&mut t.buf)
                    .frame(egui::Frame::NONE)
                    .margin(egui::Margin::ZERO)
                    .font(text_font_of(&st, scale))
                    .text_color(ink)
                    .align(egui::Align2::CENTER_CENTER)
                    .min_size(inner.size())
                    .desired_width(inner.width().max(1.0))
                    .desired_rows(1);
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner));
                child.set_clip_rect(body);
                let r = child.add(edit);
                if r.changed() {
                    fit = t.id.map(|id| (id, t.buf.clone()));
                }
                if !t.focused_once {
                    r.request_focus();
                    t.focused_once = true;
                } else if r.lost_focus() {
                    self.commit_text();
                }
            }
        }
        if let Some((id, text)) = fit {
            let measure = |st: &Style, text: &str| {
                let g = painter.layout_no_wrap(if text.is_empty() { " ".into() } else { text.to_string() }, text_font_of(st, 1.0), Color32::WHITE);
                (if text.is_empty() { 0.0 } else { g.size().x }, g.size().y)
            };
            self.fit_balloon(id, &text, measure);
        }

        // ---- text box ----
        if let Some(t) = self.text.as_mut().filter(|t| !t.balloon) {
            // Typed where and as it will be drawn: the text colour and font, inside the padding.
            let font = text_font_of(&self.style, scale);
            let pad = (8.0 + self.style.width) * scale;
            let pos = xf.p(t.at) + vec2(pad, pad);
            let rect = ERect::from_min_size(pos, vec2((canvas.max.x - pos.x).max(60.0), (canvas.max.y - pos.y).max(20.0)));
            let edit = egui::TextEdit::multiline(&mut t.buf)
                .frame(egui::Frame::NONE)
                .margin(egui::Margin::ZERO)
                .font(font)
                .text_color(rgba(self.style.text))
                .desired_width(rect.width())
                .desired_rows(1);
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
            let r = child.add(edit);
            // ShareX's text box: transparent, a 1 px white border, padding 4.
            painter.rect_stroke(r.rect.expand(4.0), 0.0, Stroke::new(1.0, Color32::WHITE), StrokeKind::Outside);
            if !t.focused_once {
                r.request_focus();
                t.focused_once = true;
            } else if r.lost_focus() {
                self.commit_text();
            }
        }

        // ---- the Canvas size tool takes the pointer ----
        if self.sizing.is_some() {
            self.sizing_ui(ui, &resp, canvas, xf);
            return;
        }
        // ---- so does a crop being adjusted ----
        if self.pending_crop.is_some() {
            self.crop_ui(ui, &resp, canvas, xf);
            return;
        }

        // ---- pointer ----
        let pos_img = hover.map(|h| xf.inv(h));
        // ShareX's hit tolerance is 10 image pixels.
        let tol = 10.0;
        let (ctrl, shift) = ui.input(|i| (i.modifiers.ctrl, i.modifiers.shift));
        let panning = space || middle;
        // A press that closed a menu or popup, or landed on a toolbar, does nothing else.
        if (resp.drag_started() || (resp.clicked() && self.drag.is_none())) && !self.chrome.press_blocked {
            // A drag is only recognised after the pointer has travelled a few pixels, so
            // the shape must start at the press position, not at the current one.
            let origin = ui.input(|i| i.pointer.press_origin()).or(resp.interact_pointer_pos());
            if let Some(start) = origin {
                let at = xf.inv(start);
                if panning {
                    // Only a real drag pans; a click would leave the pan stuck.
                    if !resp.clicked() {
                        self.drag = Some(Drag::Pan { last: start });
                    }
                } else {
                    self.begin(at, tol, &measure, resp.clicked(), ctrl);
                }
            }
        }
        if resp.dragged() {
            if let Some(cur) = resp.interact_pointer_pos() {
                self.drag_to(xf.inv(cur), cur, ctrl, shift);
            }
        }
        // Double-click a balloon (with Select or Speech balloon) to type into it (2.0.3).
        if resp.double_clicked() && self.text.is_none() && matches!(self.tool, Tool::Select | Tool::Balloon) && !self.chrome.press_blocked {
            if let Some(at) = pos_img {
                let id = self.doc.hit(at, tol, &measure).filter(|id| matches!(self.doc.get(*id).map(|i| &i.shape), Some(Shape::Balloon { .. })));
                if let Some(id) = id {
                    self.start_balloon_text(id, false);
                }
            }
        }
        if resp.drag_stopped() {
            self.end_drag();
        }
        ui.ctx().set_cursor_icon(if panning || matches!(self.drag, Some(Drag::Pan { .. })) {
            egui::CursorIcon::Grab
        } else {
            match self.tool {
                Tool::Select => match pos_img.and_then(|at| self.doc.hit(at, tol, &measure)) {
                    Some(_) => egui::CursorIcon::Move,
                    None => egui::CursorIcon::Default,
                },
                Tool::Text => egui::CursorIcon::Text,
                _ => egui::CursorIcon::Crosshair,
            }
        });
    }

    fn begin(&mut self, at: Pt, tol: f32, measure: &dyn Fn(&Item) -> Option<(f32, f32)>, click_only: bool, ctrl: bool) {
        if self.text.is_some() {
            self.commit_text();
            return;
        }
        // A press on a selection handle starts that handle's drag, with any tool (a click on
        // one does nothing).
        if let Some(item) = self.selected.and_then(|id| self.doc.get(id)) {
            let id = item.id;
            let reach = 7.5 + 2.0 * tol / 10.0;
            if let Some(tip) = balloon_tail_node(item) {
                if at.dist(tip) <= reach {
                    if !click_only {
                        self.doc.checkpoint();
                        self.drag = Some(Drag::Tail { id });
                    }
                    return;
                }
            }
            match handles(item) {
                Handles::Ends(a, b) => {
                    for (p, first) in [(a, true), (b, false)] {
                        if at.dist(p) <= reach {
                            if click_only {
                                return;
                            }
                            self.doc.checkpoint();
                            self.drag = Some(Drag::Handle { id, first });
                            return;
                        }
                    }
                }
                Handles::Box(mn, mx) => {
                    if let Some(node) = box_nodes(mn, mx).iter().position(|p| at.dist(*p) <= reach) {
                        if click_only {
                            return;
                        }
                        self.doc.checkpoint();
                        self.drag = Some(Drag::Resize { id, node: node as u8, start: (mn, mx), press: at });
                        return;
                    }
                }
                Handles::None => {}
            }
        }
        // Picking up: Select takes any shape; a drawing tool takes its own shapes (not with
        // Ctrl held, which draws over them); Freehand and Crop never pick up.
        let pick = match self.tool {
            Tool::Select => self.doc.hit(at, tol, measure),
            Tool::Pen | Tool::Crop | Tool::Text => None,
            tool if !ctrl => self.doc.hit_where(at, tol, measure, |i| chrome::tool_of(&i.shape) == tool),
            _ => None,
        };
        if let Some(id) = pick {
            self.selected = Some(id);
            if let Some(item) = self.doc.get(id) {
                self.style = item.style;
                // Picking a cursor makes its type the one remembered (MVM.TO:479-498).
                if let Shape::Picture { kind: annotate::PictureKind::Cursor(k), .. } = item.shape {
                    self.styles.set_cursor(k);
                }
            }
            if !click_only {
                self.doc.checkpoint();
                self.drag = Some(Drag::Move { id, last: at });
            }
            return;
        }
        self.selected = None;
        match self.tool {
            Tool::Select => {}
            Tool::Text => {
                // Clicking existing text edits it; elsewhere starts a new one.
                let existing = self.doc.hit(at, tol, measure).and_then(|id| self.doc.get(id)).and_then(|i| match &i.shape {
                    Shape::Text { at, text } => Some((i.id, *at, text.clone(), i.style)),
                    _ => None,
                });
                self.text = Some(match existing {
                    Some((id, pos, buf, style)) => {
                        self.style = style;
                        // Options changed while editing apply to this text.
                        self.selected = Some(id);
                        TextEditing { id: Some(id), at: pos, buf, focused_once: false, balloon: false }
                    }
                    None => TextEditing { id: None, at, buf: String::new(), focused_once: false, balloon: false },
                });
            }
            Tool::Step => {
                // Centred on the pointer; selected at once, no size check.
                self.doc.checkpoint();
                let number = self.doc.next_step();
                let id = self.doc.add(Shape::Step { at, number }, self.style);
                self.selected = Some(id);
                if !click_only {
                    self.drag = Some(Drag::Move { id, last: at });
                }
            }
            // A click without a drag never ends one: these only start on a press that may drag.
            Tool::Crop | Tool::CutOut | Tool::Clone if click_only => {}
            Tool::Crop => {
                self.drag = Some(Drag::Crop { from: at, to: at });
            }
            // Cursor (EIC:398-425): the picture's top-left at the pointer, its own size, selected;
            // dragging before release moves it.
            Tool::Cursor => {
                let at = Pt::new(at.x.round(), at.y.round());
                let kind = self.styles.cursor;
                if let Some(bmp) = cursor_picture(kind) {
                    self.doc.checkpoint();
                    let (w, h) = (bmp.width() as f32, bmp.height() as f32);
                    let key = self.doc.add_shared_picture(bmp);
                    let id = self.doc.add(Shape::Picture { a: at, b: Pt::new(at.x + w, at.y + h), key, kind: annotate::PictureKind::Cursor(kind) }, self.style);
                    self.selected = Some(id);
                    if !click_only {
                        self.drag = Some(Drag::Move { id, last: at });
                    }
                }
            }
            Tool::CutOut => {
                let at = Pt::new(at.x.clamp(0.0, self.base.width() as f32), at.y.clamp(0.0, self.base.height() as f32));
                self.drag = Some(Drag::CutOut { from: at, to: at });
            }
            Tool::Clone => {
                let at = Pt::new(at.x.clamp(0.0, self.base.width() as f32), at.y.clamp(0.0, self.base.height() as f32));
                self.drag = Some(Drag::Clone { from: at, to: at });
            }
            tool => {
                if click_only {
                    return;
                }
                let shape = match tool {
                    Tool::Arrow => Shape::Arrow { from: at, to: at },
                    Tool::Line => Shape::Line { from: at, to: at },
                    Tool::Rect => Shape::Rect { a: at, b: at },
                    Tool::Ellipse => Shape::Ellipse { a: at, b: at },
                    Tool::Pen => Shape::Pen { points: vec![at] },
                    Tool::Highlight => Shape::Highlight { a: at, b: at },
                    Tool::Blur => Shape::Blur { a: at, b: at },
                    Tool::Pixelate => Shape::Pixelate { a: at, b: at },
                    Tool::Redact => Shape::Redact { a: at, b: at },
                    Tool::Magnify => Shape::Magnify { a: at, b: at },
                    Tool::SmartEraser => Shape::SmartEraser { a: at, b: at },
                    Tool::Spotlight => Shape::Spotlight { a: at, b: at },
                    Tool::Balloon => Shape::Balloon { a: at, b: at, tail: None, placed: false, text: String::new() },
                    _ => return,
                };
                self.doc.checkpoint();
                // A smart eraser samples the colour where it starts, whatever happens after.
                let mut style = if tool == Tool::SmartEraser { Style { sample: Some(at), ..self.style } } else { self.style };
                // A balloon with no fill gets black or white, whichever stands out from the
                // border (EIC:464-479).
                // ("#00000000" only: the picker's Transparent is #00FFFFFF and stays clear.)
                if tool == Tool::Balloon && style.fill == [0, 0, 0, 0] {
                    let light = (0.299 * style.rgb[0] as f32 + 0.587 * style.rgb[1] as f32 + 0.114 * style.rgb[2] as f32) / 255.0 > 0.5;
                    style.fill = if light { [0, 0, 0, 255] } else { [255, 255, 255, 255] };
                }
                let id = self.doc.add(shape, style);
                self.drag = Some(Drag::Create { id, start: at, last: at, ctrl_was: ctrl, moving: false });
            }
        }
    }

    fn drag_to(&mut self, at: Pt, screen: Pos2, ctrl: bool, shift: bool) {
        match &mut self.drag {
            Some(Drag::Create { id, start, last, ctrl_was, moving }) => {
                let id = *id;
                // Ctrl moves the shape being drawn, once Ctrl went down after the press (or
                // was let go and pressed again); letting go goes back to resizing.
                if ctrl && (*moving || !*ctrl_was) {
                    *moving = true;
                    let (dx, dy) = (at.x - last.x, at.y - last.y);
                    *start = Pt::new(start.x + dx, start.y + dy);
                    *last = at;
                    *ctrl_was = ctrl;
                    self.doc.edit(id, |item| item.shape.translate(dx, dy));
                    return;
                }
                if !ctrl {
                    *moving = false;
                }
                *ctrl_was = ctrl;
                *last = at;
                let a = *start;
                self.doc.edit(id, |item| match &mut item.shape {
                    Shape::Pen { points } => {
                        // Skip points closer than half a pixel: smaller strokes, same look.
                        if points.last().map(|l| l.dist(at) >= 0.5).unwrap_or(true) {
                            points.push(at);
                        }
                    }
                    Shape::Arrow { .. } | Shape::Line { .. } if shift => {
                        // Shift snaps the end to the nearest 45 degrees, keeping the length.
                        let (dx, dy) = (at.x - a.x, at.y - a.y);
                        let len = (dx * dx + dy * dy).sqrt();
                        let angle = (dy.atan2(dx) / std::f32::consts::FRAC_PI_4).round() * std::f32::consts::FRAC_PI_4;
                        item.shape.set_ends(a, Pt::new(a.x + len * angle.cos(), a.y + len * angle.sin()));
                    }
                    shape if shift && shape.ends().is_some() => {
                        // Shift draws a square growing from the start towards the pointer.
                        let (dx, dy) = (at.x - a.x, at.y - a.y);
                        let side = dx.abs().max(dy.abs());
                        shape.set_ends(a, Pt::new(a.x + side * if dx < 0.0 { -1.0 } else { 1.0 }, a.y + side * if dy < 0.0 { -1.0 } else { 1.0 }));
                    }
                    shape => {
                        if shape.ends().is_some() {
                            shape.set_ends(a, at);
                        }
                    }
                });
            }
            Some(Drag::Resize { id, node, start, press }) => {
                let (id, node, (mn, mx)) = (*id, *node, *start);
                let (dx, dy) = (at.x - press.x, at.y - press.y);
                let (mut l, mut t, mut r, mut b) = (mn.x, mn.y, mx.x, mx.y);
                // Nodes: 0 top-left, 1 top, 2 top-right, 3 right, 4 bottom-right, 5 bottom,
                // 6 bottom-left, 7 left. Edges follow the pointer; at least 1 px.
                if matches!(node, 0 | 6 | 7) {
                    l = (l + dx).min(r - 1.0);
                }
                if matches!(node, 2..=4) {
                    r = (r + dx).max(l + 1.0);
                }
                if matches!(node, 0..=2) {
                    t = (t + dy).min(b - 1.0);
                }
                if matches!(node, 4..=6) {
                    b = (b + dy).max(t + 1.0);
                }
                // A balloon's body is at least 20 x 20 (ESC:772-862).
                if matches!(self.doc.get(id).map(|i| &i.shape), Some(Shape::Balloon { .. })) {
                    if matches!(node, 0 | 6 | 7) {
                        l = l.min(r - 20.0);
                    } else {
                        r = r.max(l + 20.0);
                    }
                    if matches!(node, 0..=2) {
                        t = t.min(b - 20.0);
                    } else {
                        b = b.max(t + 20.0);
                    }
                }
                // An emoji stays square, at least 16, whole pixels (2.14; EditorSelectionController
                // 815-860): a corner takes the larger side from the opposite corner; an edge
                // takes its own axis and keeps the other centred.
                if matches!(self.doc.get(id).map(|i| &i.shape), Some(Shape::Picture { kind: annotate::PictureKind::Emoji, .. })) {
                    let hd: f32 = match node { 0 | 6 | 7 => -1.0, 2..=4 => 1.0, _ => 0.0 };
                    let vd: f32 = match node { 0..=2 => -1.0, 4..=6 => 1.0, _ => 0.0 };
                    let (cx, cy) = ((mn.x + mx.x) / 2.0, (mn.y + mx.y) / 2.0);
                    let half = (mx.x - mn.x).max(mx.y - mn.y) / 2.0;
                    let (ax, ay) = (cx - hd * half, cy - vd * half);
                    let from_x = hd * (at.x - ax);
                    let from_y = vd * (at.y - ay);
                    let side = match (hd != 0.0, vd != 0.0) {
                        (true, true) => from_x.max(from_y),
                        (true, false) => from_x,
                        _ => from_y,
                    }
                    .max(16.0)
                    .round();
                    let ncx = if hd != 0.0 { ax + hd * side / 2.0 } else { cx };
                    let ncy = if vd != 0.0 { ay + vd * side / 2.0 } else { cy };
                    l = ncx - side / 2.0;
                    r = l + side;
                    t = ncy - side / 2.0;
                    b = t + side;
                }
                self.doc.edit(id, |item| item.shape.set_ends(Pt::new(l, t), Pt::new(r, b)));
            }
            Some(Drag::Move { id, last }) => {
                let (dx, dy) = (at.x - last.x, at.y - last.y);
                *last = at;
                let id = *id;
                self.doc.edit(id, |item| item.shape.translate(dx, dy));
            }
            Some(Drag::Handle { id, first }) => {
                let (id, first) = (*id, *first);
                self.doc.edit(id, |item| {
                    if let Some((a, b)) = item.shape.ends() {
                        if first {
                            item.shape.set_ends(at, b);
                        } else {
                            item.shape.set_ends(a, at);
                        }
                    }
                });
            }
            Some(Drag::Pan { last }) => {
                self.pan += screen - *last;
                *last = screen;
                self.fit = false;
            }
            Some(Drag::Crop { to, .. }) => *to = at,
            Some(Drag::Tail { id }) => {
                let id = *id;
                self.doc.edit(id, |i| {
                    if let Shape::Balloon { tail, placed, .. } = &mut i.shape {
                        *tail = Some(at);
                        *placed = true;
                    }
                });
            }
            Some(Drag::CutOut { to, .. }) | Some(Drag::Clone { to, .. }) => *to = Pt::new(at.x.clamp(0.0, self.base.width() as f32), at.y.clamp(0.0, self.base.height() as f32)),
            None => {}
        }
    }

    fn end_drag(&mut self) {
        match self.drag.take() {
            Some(Drag::Move { id, .. }) => {
                self.snap_picture(id);
                self.auto_expand(id);
            }
            Some(Drag::Resize { id, .. }) => {
                self.redraw_emoji(id);
                self.auto_expand(id);
            }
            Some(Drag::Handle { id, .. }) | Some(Drag::Tail { id }) => self.auto_expand(id),
            Some(Drag::Create { id, .. }) => {
                // ShareX throws a shape away when it is under 5 px both ways (a click is not a
                // shape; a 2 x 300 line is). Freehand keeps even one point.
                let (tiny, pen) = self.doc.get(id).map(|i| match &i.shape {
                    Shape::Pen { .. } => (false, true),
                    s => (s.ends().map(|(a, b)| (a.x - b.x).abs() < 5.0 && (a.y - b.y).abs() < 5.0).unwrap_or(false), false),
                }).unwrap_or((false, false));
                if tiny {
                    self.doc.remove(id);
                    self.doc.undo();
                } else if !pen {
                    // Selected after drawing (not freehand).
                    self.selected = Some(id);
                    self.start_balloon_text(id, true);
                    if self.text.is_none() {
                        self.auto_expand(id);
                    }
                } else {
                    self.auto_expand(id);
                }
            }
            Some(Drag::Crop { from, to }) => {
                if let Some(rect) = annotate::pixel_rect(from, to, self.base.width(), self.base.height()) {
                    if rect.w >= 4 && rect.h >= 4 {
                        if self.styles.general.quick_crop {
                            self.apply_crop(rect);
                        } else {
                            // Quick crop off: handles to adjust it, then confirm.
                            self.pending_crop = Some(PendingCrop { frame: rect, drag: None });
                        }
                    }
                }
            }
            Some(Drag::CutOut { from, to }) => {
                if let Some((vertical, start, len)) = annotate::cut_out_strip(from, to, self.base.width(), self.base.height()) {
                    self.cut_out(vertical, start, len);
                }
            }
            // Clone (EV.II:271-298): the image's pixels of the box (rounded out) become a
            // picture at the same spot, selected; the tool stays Clone to drag it away.
            Some(Drag::Clone { from, to }) if (from.x - to.x).abs() >= 5.0 && (from.y - to.y).abs() >= 5.0 => {
                if let Some((rect, bmp)) = annotate::clone_rect(&self.base, from, to) {
                    self.doc.checkpoint();
                    let key = self.doc.add_picture(bmp);
                    let id = self.doc.add(Shape::Picture { a: Pt::new(rect.x as f32, rect.y as f32), b: Pt::new(rect.right() as f32, rect.bottom() as f32), key, kind: annotate::PictureKind::Clone }, self.style);
                    self.selected = Some(id);
                }
            }
            _ => {}
        }
    }

    // ---- export ----

    /// Renders the document to a bitmap at one pixel per image pixel.
    /// The image and its annotations, without the Background panel's effect (rotate and
    /// flip take this).
    pub fn export_flat(&self, painter: &mut Painter, fonts: &theme::Fonts) -> Option<Bitmap> {
        let out = self.doc.output_rect();
        if out.is_empty() {
            return None;
        }
        // Out as straight alpha (the image is kept premultiplied).
        let straight = |mut b: Bitmap| {
            b.unpremultiply();
            b
        };
        if !self.doc.is_modified() {
            return Some(straight((*self.base).clone()));
        }
        if self.doc.items().is_empty() {
            return Some(straight(self.base.crop(out)));
        }
        let mut surface = painter.create_offscreen(out.w as u32, out.h as u32).ok()?;
        let cropped = self.base.crop(out);
        let base_tex = painter.upload_bgra(&mut surface, cropped.width(), cropped.height(), cropped.bgra(), true).ok()?;
        let mut effects: HashMap<u64, (TextureId, Rect)> = HashMap::new();
        // Pictures at their own size are copied pixel for pixel; stretched ones are smoothed.
        let mut pictures: HashMap<(u64, bool), TextureId> = HashMap::new();
        for item in self.doc.items() {
            if let Shape::Picture { key, a, b, .. } = item.shape {
                if let Some(p) = self.doc.picture(key) {
                    let own = at_own_size(p, a, b);
                    if let std::collections::hash_map::Entry::Vacant(e) = pictures.entry((key, own)) {
                        if let Ok(t) = painter.upload_bgra(&mut surface, p.width(), p.height(), p.bgra(), own) {
                            e.insert(t);
                        }
                    }
                }
            }
        }
        let blur = self.doc.items().iter().filter(|i| matches!(i.shape, Shape::Spotlight { .. })).map(|i| i.style.blur.max(0.0).round() as u32).max().unwrap_or(0);
        let spot_blur = if blur > 0 {
            let b = annotate::blur_sigma(&self.base, out, blur as f32).crop(Rect::new(0, 0, out.w, out.h));
            painter.upload_bgra(&mut surface, b.width(), b.height(), b.bgra(), true).ok()
        } else {
            None
        };
        for item in self.doc.items() {
            if let Some((rect, bmp)) = effect_bitmap(&self.base, item) {
                if let Ok(tex) = painter.upload_bgra(&mut surface, bmp.width(), bmp.height(), bmp.bgra(), true) {
                    effects.insert(item.id, (tex, rect));
                }
            }
        }
        // A private context at scale 1, so text is laid out for image pixels.
        let ctx = egui::Context::default();
        theme::install(&ctx, fonts, true);
        let screen = ERect::from_min_size(pos2(0.0, 0.0), vec2(out.w as f32, out.h as f32));
        let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
        let xf = Xf { origin: pos2(-(out.x as f32), -(out.y as f32)), scale: 1.0 };
        let mut output = ctx.run_ui(input, |ui| {
            let painter = ui.painter().with_clip_rect(screen);
            painter.image(base_tex, screen, ERect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
            paint_spotlights(&painter, self.doc.items(), &xf, base_tex, out, spot_blur);
            for pass_effects in [true, false] {
                for item in self.doc.items() {
                    if item.shape.is_effect() == pass_effects {
                        let effect = match item.shape {
                            Shape::Picture { key, a, b, .. } => self.doc.picture(key).and_then(|p| pictures.get(&(key, at_own_size(p, a, b)))).map(|t| (*t, Rect::default())),
                            _ => effects.get(&item.id).copied(),
                        };
                        paint_item(&painter, item, &xf, effect);
                    }
                }
            }
        });
        let prims = ctx.tessellate(std::mem::take(&mut output.shapes), 1.0);
        // Onto transparent, so a grown canvas stays transparent; out as straight alpha.
        let result = painter.paint(&mut surface, [0.0, 0.0, 0.0, 0.0], 1.0, &prims, &mut output.textures_delta);
        output.textures_delta.clear();
        result.ok()?;
        let mut out = painter.read_offscreen_alpha(&surface).ok()?;
        out.unpremultiply();
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    //! These tests run the real editor against a real Direct3D device, but with no
    //! window: input is synthetic and frames are rendered offscreen.
    use super::*;
    use lx_platform::os::Gfx;

    struct Rig {
        painter: Painter,
        surface: Surface,
        fonts: theme::Fonts,
        ctx: egui::Context,
        editor: Editor,
        size: Vec2,
        time: f64,
    }

    /// Image point to screen point for a 400x300 image in an 800x600 window at scale 1:
    /// the canvas is everything below the toolbar's zone.
    fn screen(x: f32, y: f32) -> Pos2 {
        // The 400 x 300 image is centred in the 800 x 600 window (the toolbars float over it).
        pos2(200.0 + x, 150.0 + y)
    }

    impl Rig {
        fn new(base: Bitmap) -> Option<Self> {
            let gfx = Gfx::new().ok()?;
            let d = gfx.device(0);
            let painter = Painter::new(&d.device, &d.ctx).ok()?;
            let surface = painter.create_offscreen(800, 600).ok()?;
            let fonts = theme::Fonts::load();
            let ctx = egui::Context::default();
            theme::install(&ctx, &fonts, true);
            let editor = Editor::new(Arc::new(base), "test".into(), true);
            let mut rig = Self { painter, surface, fonts, ctx, editor, size: vec2(800.0, 600.0), time: 0.0 };
            rig.frame(vec![]);
            Some(rig)
        }

        fn frame(&mut self, events: Vec<egui::Event>) {
            self.time += 1.0 / 60.0;
            let input = egui::RawInput { screen_rect: Some(ERect::from_min_size(pos2(0.0, 0.0), self.size)), time: Some(self.time), events, focused: true, ..Default::default() };
            let (painter, surface, editor) = (&self.painter, &mut self.surface, &mut self.editor);
            let mut out = self.ctx.run_ui(input, |ui| {
                let mut gpu = Gpu { painter, surface: &mut *surface };
                editor.ui(ui, &mut gpu);
            });
            let prims = self.ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
            self.painter.paint(&mut self.surface, [0.0, 0.0, 0.0, 1.0], out.pixels_per_point, &prims, &mut out.textures_delta).unwrap();
        }

        fn key(&mut self, key: Key) {
            let ev = |pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
            self.frame(vec![ev(true)]);
            self.frame(vec![ev(false)]);
        }

        fn drag(&mut self, from: Pos2, to: Pos2) {
            let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
            self.frame(vec![egui::Event::PointerMoved(from)]);
            self.frame(vec![button(from, true)]);
            for i in 1..=6 {
                let t = i as f32 / 6.0;
                self.frame(vec![egui::Event::PointerMoved(from + (to - from) * t)]);
            }
            self.frame(vec![button(to, false)]);
            self.frame(vec![]);
        }

        fn click(&mut self, at: Pos2) {
            let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
            self.frame(vec![egui::Event::PointerMoved(at)]);
            self.frame(vec![button(true)]);
            self.frame(vec![button(false)]);
            self.frame(vec![]);
        }

        fn right_click(&mut self, at: Pos2) {
            let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed, modifiers: egui::Modifiers::NONE };
            self.frame(vec![egui::Event::PointerMoved(at)]);
            self.frame(vec![button(true)]);
            self.frame(vec![button(false)]);
            self.frame(vec![]);
        }

        fn export(&mut self) -> Bitmap {
            self.editor.export(&mut self.painter, &self.fonts).expect("export")
        }

        fn screenshot(&mut self, name: &str) {
            self.frame(vec![]);
            let bmp = self.painter.read_offscreen(&self.surface).unwrap();
            if let Some(dir) = std::env::var_os("LAWYERX_TEST_OUT") {
                let path = std::path::Path::new(&dir).join(name);
                std::fs::write(path, lx_core::encode::png_bytes(&bmp, lx_core::encode::PngEffort::Fast).unwrap()).unwrap();
            }
        }
    }

    fn white() -> Bitmap {
        Bitmap::filled(400, 300, [255, 255, 255, 255])
    }

    fn is_red(px: [u8; 4]) -> bool {
        px[2] > 180 && px[1] < 110 && px[0] < 110
    }

    macro_rules! rig {
        ($base:expr) => {
            match Rig::new($base) {
                Some(r) => r,
                None => {
                    eprintln!("skipped: no Direct3D device available");
                    return;
                }
            }
        };
    }

    #[test]
    fn the_file_and_image_menus_resize_crop_and_start_afresh() {
        let mut rig = rig!(white());
        rig.editor.doc.add(Shape::Rect { a: Pt::new(10.0, 10.0), b: Pt::new(40.0, 40.0) }, Style::default());
        // Resize image: the image and the rectangle scale; one undo step.
        rig.editor.run_dialog(EditDialog::Resize { w: 200.0, h: 150.0, keep: true });
        assert_eq!((rig.editor.base.width(), rig.editor.base.height()), (200, 150));
        assert_eq!(rig.editor.doc.items()[0].shape, Shape::Rect { a: Pt::new(5.0, 5.0), b: Pt::new(20.0, 20.0) });
        rig.editor.undo();
        assert_eq!(rig.editor.base.width(), 400);
        // Resize canvas: 10 on top, 20 on the left; the rectangle moves with the image.
        rig.editor.run_dialog(EditDialog::Canvas { top: 10.0, right: 0.0, bottom: 0.0, left: 20.0 });
        assert_eq!((rig.editor.base.width(), rig.editor.base.height()), (420, 310));
        assert_eq!(rig.editor.doc.items()[0].shape, Shape::Rect { a: Pt::new(30.0, 20.0), b: Pt::new(60.0, 50.0) });
        rig.editor.undo();
        // Crop image.
        rig.editor.run_dialog(EditDialog::Crop { x: 5.0, y: 5.0, w: 100.0, h: 50.0 });
        assert_eq!((rig.editor.base.width(), rig.editor.base.height()), (100, 50));
        rig.editor.undo();
        // Auto crop: a white image with a dark square is cut to the square.
        let mut b = white();
        for y in 100..140 {
            for x in 50..90 {
                b.bgra_mut()[((y * 400 + x) * 4) as usize..][..4].copy_from_slice(&[0, 0, 0, 255]);
            }
        }
        rig.editor.load_image(b, "x.png".into());
        assert!(rig.editor.doc.items().is_empty() && !rig.editor.can_undo());
        rig.editor.auto_crop();
        assert_eq!((rig.editor.base.width(), rig.editor.base.height()), (40, 40));
        // New: a transparent 800 x 600.
        rig.editor.run_dialog(rig.editor.dialog_for(0));
        assert_eq!((rig.editor.base.width(), rig.editor.base.height(), rig.editor.base.pixel(5, 5)[3]), (800, 600, 0));
        // Ctrl+O and Ctrl+Shift+S go to the host.
        rig.editor.requests.clear();
        let ctrl = egui::Modifiers { ctrl: true, command: true, ..Default::default() };
        let ctrl_shift = egui::Modifiers { shift: true, ..ctrl };
        rig.frame(vec![egui::Event::ModifiersChanged(ctrl), egui::Event::Key { key: Key::O, physical_key: None, pressed: true, repeat: false, modifiers: ctrl }]);
        rig.frame(vec![egui::Event::ModifiersChanged(ctrl_shift), egui::Event::Key { key: Key::S, physical_key: None, pressed: true, repeat: false, modifiers: ctrl_shift }]);
        rig.frame(vec![egui::Event::ModifiersChanged(egui::Modifiers::NONE)]);
        assert!(rig.editor.requests.contains(&Request::Open) && rig.editor.requests.contains(&Request::SaveAs), "{:?}", rig.editor.requests);
    }

    #[test]
    fn with_quick_crop_off_the_crop_is_adjusted_then_confirmed() {
        assert_eq!(chrome::crop_frame(Rect::new(10, 10, 50, 50), 16, Pt::new(20.0, 20.0), Pt::new(500.0, 30.0), 400, 300), Rect::new(350, 20, 50, 50));
        assert_eq!(chrome::crop_frame(Rect::new(10, 10, 50, 50), 4 | 8, Pt::new(60.0, 60.0), Pt::new(70.0, 1000.0), 400, 300), Rect::new(10, 10, 60, 290));
        assert_eq!(chrome::crop_frame(Rect::new(10, 10, 50, 50), 32, Pt::new(100.0, 100.0), Pt::new(-5.0, 40.0), 400, 300), Rect::new(0, 40, 100, 60));
        let mut rig = rig!(white());
        rig.editor.load_options(&serde_json::json!({ "QuickCrop": false }));
        rig.editor.set_tool(Tool::Crop);
        rig.frame(vec![]);
        rig.drag(screen(50.0, 50.0), screen(250.0, 200.0));
        assert_eq!(rig.editor.doc.crop(), None, "not applied yet");
        assert_eq!(rig.editor.pending_crop.as_ref().unwrap().frame, Rect::new(50, 50, 200, 150));
        // The right edge moves, then the whole frame.
        rig.drag(screen(250.0, 120.0), screen(300.0, 120.0));
        rig.drag(screen(100.0, 100.0), screen(90.0, 110.0));
        assert_eq!(rig.editor.pending_crop.as_ref().unwrap().frame, Rect::new(40, 60, 250, 150));
        rig.key(Key::Enter);
        assert!(rig.editor.pending_crop.is_none());
        assert_eq!(rig.editor.doc.crop(), Some(Rect::new(40, 60, 250, 150)));
        rig.editor.undo();
        assert_eq!(rig.editor.doc.crop(), None);
        // Escape throws a waiting crop away.
        rig.frame(vec![]);
        rig.drag(screen(50.0, 50.0), screen(250.0, 200.0));
        assert!(rig.editor.pending_crop.is_some());
        rig.key(Key::Escape);
        assert!(rig.editor.pending_crop.is_none());
        assert_eq!(rig.editor.doc.crop(), None);
    }

    #[test]
    fn the_canvas_grows_when_a_shape_goes_past_the_edge() {
        assert_eq!(expand_sides(Pt::new(10.0, 10.0), Pt::new(400.4, 300.0), 400.0, 300.0), None);
        assert_eq!(expand_sides(Pt::new(-5.0, 10.0), Pt::new(450.0, 320.0), 400.0, 300.0), Some((21, 0, 66, 36)));
        let mut rig = rig!(white());
        rig.editor.load_options(&serde_json::json!({ "LastUsedAnnotationTool": "Rectangle", "CanvasFillColorHex": "#FF00FF00" }));
        rig.frame(vec![]);
        rig.drag(screen(300.0, 100.0), screen(450.0, 200.0));
        assert_eq!(rig.editor.doc.items().len(), 1);
        // 450 plus half the border, plus 16.
        let w = rig.editor.base.width();
        assert!((466..=470).contains(&w), "{w}");
        assert_eq!(rig.editor.base.height(), 300);
        assert_eq!(rig.editor.base.pixel(w - 1, 10), [0, 255, 0, 255], "the added space has the fill colour");
        assert!(rig.editor.selected.is_some());
        // One undo step takes the growth back, the next the rectangle.
        rig.editor.undo();
        assert_eq!(rig.editor.base.width(), 400);
        assert_eq!(rig.editor.doc.items().len(), 1);
        rig.editor.undo();
        assert!(rig.editor.doc.items().is_empty());
        // Off: nothing grows.
        rig.editor.load_options(&serde_json::json!({ "LastUsedAnnotationTool": "Rectangle", "AutoExpandCanvas": false }));
        rig.frame(vec![]);
        rig.drag(screen(300.0, 100.0), screen(450.0, 200.0));
        assert_eq!(rig.editor.base.width(), 400);
    }

    #[test]
    fn the_general_options_change_how_the_editor_behaves() {
        let Some(mut rig) = Rig::new(Bitmap::filled(400, 300, [255, 255, 255, 255])) else { return };
        rig.editor.load_options(&serde_json::json!({ "RightClickDeletesShape": true, "AutoCloseEditorOnTask": true, "AutoCopyImageToClipboard": true, "ShowNotifications": false, "LastUsedAnnotationTool": "Rectangle" }));
        rig.frame(vec![]);
        // Auto copy: once on open, again only after a change.
        assert_eq!(rig.editor.requests.iter().filter(|r| **r == Request::Copy { close: false }).count(), 1);
        rig.editor.requests.clear();
        assert!(!rig.editor.is_dirty());
        rig.drag(screen(50.0, 50.0), screen(150.0, 120.0));
        assert_eq!(rig.editor.doc.items().len(), 1);
        assert!(rig.editor.is_dirty());
        rig.frame(vec![]);
        assert!(rig.editor.requests.contains(&Request::Copy { close: false }), "copied again after the change");
        // Right click on the rectangle's edge deletes it, and it can be undone.
        rig.right_click(screen(50.0, 80.0));
        assert!(rig.editor.doc.items().is_empty(), "deleted by right click");
        assert!(rig.editor.doc.undo() && rig.editor.doc.items().len() == 1);
        // A task action closes the editor without asking, and shows no toast.
        rig.editor.requests.clear();
        rig.editor.output(Request::Pin);
        assert_eq!(rig.editor.requests, vec![Request::Pin, Request::CloseAfterTask]);
        assert!(rig.editor.chrome.toast.is_none());
        // Save clears the unsaved changes.
        rig.editor.output(Request::Save);
        assert!(!rig.editor.is_dirty());
    }

    #[test]
    fn clone_copies_the_box_as_a_picture_that_drags_away() {
        let mut base = white();
        for y in 20..60 {
            for x in 20..60 {
                base.set_pixel(x, y, [0, 0, 255, 255]);
            }
        }
        let mut rig = rig!(base);
        rig.editor.set_tool(Tool::Clone);
        rig.drag(screen(20.0, 20.0), screen(60.0, 60.0));
        assert_eq!(rig.editor.doc.items().len(), 1);
        assert!(matches!(rig.editor.doc.items()[0].shape, Shape::Picture { kind: annotate::PictureKind::Clone, .. }));
        assert_eq!(rig.editor.tool, Tool::Clone, "the tool stays Clone");
        // Dragging the clone moves it (and makes no second one).
        rig.drag(screen(40.0, 40.0), screen(240.0, 140.0));
        assert_eq!(rig.editor.doc.items().len(), 1);
        let out = rig.export();
        assert!(is_red(out.pixel(240, 140)), "the clone was moved there");
        assert!(is_red(out.pixel(40, 40)), "the image itself is unchanged");
        // A box too small makes nothing.
        rig.drag(screen(300.0, 200.0), screen(302.0, 260.0));
        assert_eq!(rig.editor.doc.items().len(), 1);
        rig.editor.undo();
        rig.editor.undo();
        assert!(rig.editor.doc.items().is_empty());
    }

    #[test]
    fn cursor_places_its_picture_at_the_pointer_and_swaps_type() {
        let mut rig = rig!(white());
        rig.editor.set_tool(Tool::Cursor);
        assert_eq!(rig.editor.styles.cursor, annotate::DEFAULT_CURSOR);
        rig.click(screen(100.0, 80.0));
        assert_eq!(rig.editor.doc.items().len(), 1);
        let Shape::Picture { a, b, kind, .. } = rig.editor.doc.items()[0].shape else { panic!("a picture") };
        assert_eq!(a, Pt::new(100.0, 80.0), "top-left at the pointer");
        assert_eq!(kind, annotate::PictureKind::Cursor(annotate::DEFAULT_CURSOR));
        assert!(b.x - a.x >= 16.0 && b.y - a.y >= 16.0, "its own size");
        assert!(rig.editor.selected.is_some());
        // The picker changes the selected cursor and is remembered.
        rig.editor.set_cursor_type(12);
        let Shape::Picture { a: a2, b: b2, kind, .. } = rig.editor.doc.items()[0].shape else { panic!() };
        assert_eq!((a2, kind), (a, annotate::PictureKind::Cursor(12)));
        assert_eq!((b2.x - a2.x, b2.y - a2.y), (32.0, 32.0), "Pan east is a 32 x 32 .cur");
        assert_eq!(rig.editor.styles.cursor, 12);
        let out = rig.export();
        let dark = (80..112).flat_map(|y| (100..132).map(move |x| (x, y))).filter(|&(x, y)| out.pixel(x, y)[0] < 60).count();
        assert!(dark > 10, "the cursor is in the export ({dark} dark pixels)");
        // Pressing elsewhere places another; dragging it moves it there.
        rig.drag(screen(250.0, 150.0), screen(300.0, 200.0));
        assert_eq!(rig.editor.doc.items().len(), 2);
        let Shape::Picture { a, .. } = rig.editor.doc.items()[1].shape else { panic!() };
        assert_eq!(a, Pt::new(300.0, 200.0));
        rig.editor.undo();
        assert_eq!(rig.editor.doc.items().len(), 1);
    }

    #[test]
    fn inserted_images_go_centre_below_or_right() {
        let mut rig = rig!(white());
        let red = || Bitmap::filled(100, 50, [0, 0, 255, 255]);
        rig.editor.insert_image(red(), Some(screen(150.0, 100.0)));
        assert!(rig.editor.insert_pending.is_some(), "the dialog asks first");
        // Centre: on the given point.
        let (img, centre) = rig.editor.insert_pending.take().unwrap();
        rig.editor.place_image(img, InsertAt::Centre, centre);
        assert_eq!(rig.editor.tool, Tool::Select);
        let Shape::Picture { a, b, kind, .. } = rig.editor.doc.items()[0].shape else { panic!() };
        assert_eq!((a, b, kind), (Pt::new(100.0, 75.0), Pt::new(200.0, 125.0), annotate::PictureKind::Image));
        assert!(is_red(rig.export().pixel(150, 100)));
        // Below: the canvas grows by its height (and its extra width, if wider).
        rig.editor.place_image(Bitmap::filled(500, 50, [0, 0, 255, 255]), InsertAt::Below, None);
        assert_eq!((rig.editor.base.width(), rig.editor.base.height()), (500, 350));
        assert_eq!(rig.editor.doc.items().len(), 2, "earlier annotations stay");
        let Shape::Picture { a, .. } = rig.editor.doc.items()[1].shape else { panic!() };
        assert_eq!(a, Pt::new(0.0, 300.0));
        // Right side.
        rig.frame(vec![]);
        rig.editor.place_image(red(), InsertAt::Right, None);
        assert_eq!((rig.editor.base.width(), rig.editor.base.height()), (600, 350));
        let out = rig.export();
        assert!(is_red(out.pixel(550, 20)));
        assert_eq!(out.pixel(450, 200)[3], 0, "the new canvas is transparent");
        // With a crop, the cropped image is the canvas that grows.
        let mut rig2 = rig!(white());
        rig2.editor.doc.set_crop(Some(Rect::new(100, 50, 200, 100)));
        rig2.editor.place_image(Bitmap::filled(50, 40, [0, 0, 255, 255]), InsertAt::Below, None);
        assert_eq!((rig2.editor.base.width(), rig2.editor.base.height()), (200, 140));
        let out2 = rig2.export();
        assert_eq!((out2.width(), out2.height()), (200, 140));
        assert!(is_red(out2.pixel(20, 120)));
        // Undo goes back through the canvas growth.
        for _ in 0..4 {
            rig.editor.undo();
        }
        assert_eq!((rig.editor.base.width(), rig.editor.base.height()), (400, 300));
    }

    #[test]
    fn emoji_goes_in_as_a_160_square_and_redraws_when_resized() {
        let mut rig = rig!(white());
        rig.editor.insert_emoji("1f600", Some(screen(200.0, 150.0)));
        if rig.editor.doc.items().is_empty() {
            eprintln!("skipped: no Direct2D");
            return;
        }
        let Shape::Picture { a, b, kind, key } = rig.editor.doc.items()[0].shape else { panic!() };
        assert_eq!((a, b, kind), (Pt::new(120.0, 70.0), Pt::new(280.0, 230.0), annotate::PictureKind::Emoji));
        assert_eq!(rig.editor.tool, Tool::Select);
        let out = rig.export();
        assert!((60..240).any(|y| (100..300).any(|x| {
            let p = out.pixel(x, y);
            p[2] > 200 && p[1] > 150 && p[0] < 100
        })), "a yellow face");
        // The bottom-right handle: it stays square and is drawn again at the new size.
        rig.frame(vec![]);
        rig.drag(screen(280.0, 230.0), screen(330.0, 250.0));
        let Shape::Picture { a, b, key: k2, .. } = rig.editor.doc.items()[0].shape else { panic!() };
        assert_eq!((a, b), (Pt::new(120.0, 70.0), Pt::new(330.0, 280.0)));
        assert_ne!(k2, key);
        assert_eq!(rig.editor.doc.picture(k2).unwrap().width(), 210);
        // The right edge handle shrinks it, keeping it centred up and down.
        rig.drag(screen(330.0, 175.0), screen(230.0, 175.0));
        let Shape::Picture { a, b, .. } = rig.editor.doc.items()[0].shape else { panic!() };
        assert_eq!((a, b), (Pt::new(120.0, 120.0), Pt::new(230.0, 230.0)));
    }

    #[test]
    fn speech_balloon_grows_takes_text_and_keeps_a_placed_tail() {
        let mut rig = rig!(white());
        rig.key(Key::O);
        assert_eq!(rig.editor.tool, Tool::Balloon);
        rig.drag(screen(50.0, 50.0), screen(80.0, 70.0));
        // Under 50 x 30: grown to 200 x 100 from its top-left, and the text box is open.
        let Shape::Balloon { a, b, .. } = rig.editor.doc.items()[0].shape.clone() else { panic!() };
        assert_eq!(annotate::balloon_body(a, b), (Pt::new(50.0, 50.0), Pt::new(250.0, 150.0)));
        assert!(rig.editor.text.as_ref().is_some_and(|t| t.balloon));
        rig.frame(vec![egui::Event::Text("Hi".into())]);
        rig.key(Key::Enter);
        assert!(rig.editor.text.is_none());
        let Shape::Balloon { text, .. } = &rig.editor.doc.items()[0].shape else { panic!() };
        assert_eq!(text, "Hi");
        let out = rig.export();
        assert!(is_red(out.pixel(60, 100)), "the red fill");
        assert!(is_red(out.pixel(150, 165)), "the tail below the body");
        // Drag the tail tip (150, 180) away: it is placed and stays when the body moves.
        rig.drag(screen(150.0, 180.0), screen(320.0, 260.0));
        rig.drag(screen(100.0, 70.0), screen(110.0, 90.0));
        let Shape::Balloon { a, tail, .. } = rig.editor.doc.items()[0].shape.clone() else { panic!() };
        assert_eq!(a, Pt::new(60.0, 70.0));
        assert_eq!(tail, Some(Pt::new(320.0, 260.0)));
        // A tip dragged into the body hides the tail, but its node stays to drag it out again.
        rig.drag(screen(320.0, 260.0), screen(100.0, 100.0));
        assert!(balloon_tail_node(&rig.editor.doc.items()[0]).is_some());
        rig.drag(screen(100.0, 100.0), screen(320.0, 260.0));
        // Auto size: the body fits the text, keeping its top-left.
        let id = rig.editor.doc.items()[0].id;
        rig.editor.doc.edit(id, |i| i.style.auto_size = true);
        rig.editor.fit_balloon(id, "Hi", |_, _| (30.0, 40.0));
        let Shape::Balloon { a, b, .. } = rig.editor.doc.items()[0].shape.clone() else { panic!() };
        assert_eq!((a, b), (Pt::new(60.0, 70.0), Pt::new(60.0 + 59.0, 70.0 + 68.0)));
    }

    #[test]
    fn canvas_size_adds_and_cuts_space_and_moves_annotations() {
        let mut rig = rig!(white());
        rig.editor.doc.add(Shape::Rect { a: Pt::new(10.0, 10.0), b: Pt::new(40.0, 40.0) }, Style::default());
        rig.key(Key::X);
        assert!(rig.editor.sizing.is_some());
        // Right edge out by 50, left edge out by 20, bottom edge in by 100.
        rig.drag(screen(400.0, 150.0), screen(450.0, 150.0));
        rig.drag(screen(0.0, 150.0), screen(-20.0, 150.0));
        rig.drag(screen(200.0, 300.0), screen(200.0, 200.0));
        assert_eq!(rig.editor.sizing.as_ref().unwrap().frame, Rect::new(-20, 0, 470, 200));
        // Enter applies; its repeats while held do not go on to Continue.
        let enter = |pressed, repeat| egui::Event::Key { key: Key::Enter, physical_key: None, pressed, repeat, modifiers: egui::Modifiers::NONE };
        rig.frame(vec![enter(true, false)]);
        rig.frame(vec![enter(true, true)]);
        rig.frame(vec![enter(false, false)]);
        assert!(rig.editor.sizing.is_none());
        assert!(rig.editor.requests.is_empty(), "{:?}", rig.editor.requests);
        assert_eq!((rig.editor.base.width(), rig.editor.base.height()), (470, 200));
        assert_eq!(rig.editor.doc.items()[0].shape, Shape::Rect { a: Pt::new(30.0, 10.0), b: Pt::new(60.0, 40.0) });
        let out = rig.export();
        assert_eq!(out.pixel(5, 100)[3], 0, "added space is the (transparent) fill");
        assert_eq!(out.pixel(100, 100), [255, 255, 255, 255]);
        rig.editor.undo();
        assert_eq!((rig.editor.base.width(), rig.editor.base.height()), (400, 300));
        // Escape cancels without a change.
        rig.key(Key::X);
        rig.drag(screen(400.0, 150.0), screen(450.0, 150.0));
        rig.frame(vec![egui::Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }]);
        assert!(rig.editor.sizing.is_none());
        rig.frame(vec![egui::Event::Key { key: Key::Escape, physical_key: None, pressed: false, repeat: false, modifiers: egui::Modifiers::NONE }]);
        assert!(rig.editor.requests.iter().all(|r| *r != Request::Close), "its Escape does not close the editor");
        assert_eq!(rig.editor.base.width(), 400);
    }

    #[test]
    fn background_panel_shapes_the_export_only_while_open() {
        let mut rig = rig!(white());
        rig.editor.styles.bg.kind = "Color".into();
        rig.editor.styles.bg.color = [0x22, 0x22, 0x22, 0xFF];
        rig.editor.styles.bg.smart = false;
        let plain = rig.export();
        assert_eq!((plain.width(), plain.height()), (400, 300));
        rig.editor.bg_open = true;
        rig.frame(vec![]);
        let out = rig.export();
        // Margin 80 and padding 40 on every side.
        assert_eq!((out.width(), out.height()), (400 + 240, 300 + 240));
        assert_eq!(out.pixel(2, 2), [0x22, 0x22, 0x22, 255]);
        assert_eq!(out.pixel(320, 270), [255, 255, 255, 255]);
        // Closing the panel takes it out again.
        rig.editor.bg_open = false;
        assert_eq!(rig.export().width(), 400);
    }

    #[test]
    fn a_click_with_clone_leaves_no_drag_and_still_picks() {
        let mut rig = rig!(white());
        rig.editor.set_tool(Tool::Clone);
        rig.click(screen(50.0, 50.0));
        assert!(rig.editor.drag.is_none());
        rig.drag(screen(20.0, 20.0), screen(60.0, 60.0));
        rig.editor.selected = None;
        rig.click(screen(40.0, 40.0));
        assert_eq!(rig.editor.selected, Some(rig.editor.doc.items()[0].id), "a click picks the clone");
    }

    #[test]
    fn cut_out_removes_the_strip_moves_annotations_and_undoes() {
        let mut rig = rig!(white());
        let (w, h) = (rig.editor.base.width(), rig.editor.base.height());
        let after = rig.editor.doc.add(Shape::Rect { a: Pt::new(100.0, 20.0), b: Pt::new(150.0, 60.0) }, Style::default());
        let inside = rig.editor.doc.add(Shape::Rect { a: Pt::new(20.0, 20.0), b: Pt::new(30.0, 30.0) }, Style::default());
        let _ = (after, inside);
        rig.editor.cut_out(true, 10, 40);
        assert_eq!((rig.editor.base.width(), rig.editor.base.height()), (w - 40, h));
        // The one inside the strip is gone; the other moved back by 40.
        assert_eq!(rig.editor.doc.items().len(), 1);
        assert_eq!(rig.editor.doc.items()[0].shape, Shape::Rect { a: Pt::new(60.0, 20.0), b: Pt::new(110.0, 60.0) });
        rig.editor.undo();
        assert_eq!(rig.editor.base.width(), w, "undo puts the strip back");
        assert_eq!(rig.editor.doc.items().len(), 2);
    }

    #[test]
    fn rotating_flattens_annotations_and_undo_goes_back_past_it() {
        let mut rig = rig!(white());
        // The editor opens on the last tool used (Rectangle at first, as ShareX).
        rig.key(Key::A);
        rig.drag(screen(50.0, 150.0), screen(250.0, 150.0));
        assert_eq!(rig.editor.doc.items().len(), 1);
        // What the host does for Request::Transform.
        let flat = rig.export();
        rig.editor.replace_base(Transform::RotateCw.apply(&flat));
        rig.frame(vec![]);
        assert_eq!((rig.editor.base.width(), rig.editor.base.height()), (300, 400));
        assert!(rig.editor.doc.items().is_empty(), "the arrow is part of the image now");
        assert!(is_red(rig.editor.base.pixel(150, 150)), "and turned with it");
        let ctrl = egui::Modifiers { ctrl: true, command: true, ..Default::default() };
        let z = |pressed| egui::Event::Key { key: Key::Z, physical_key: None, pressed, repeat: false, modifiers: ctrl };
        rig.frame(vec![egui::Event::ModifiersChanged(ctrl), z(true)]);
        rig.frame(vec![z(false), egui::Event::ModifiersChanged(egui::Modifiers::NONE)]);
        assert_eq!((rig.editor.base.width(), rig.editor.base.height()), (400, 300));
        assert_eq!(rig.editor.doc.items().len(), 1, "the arrow is editable again");
        let y = |pressed| egui::Event::Key { key: Key::Y, physical_key: None, pressed, repeat: false, modifiers: ctrl };
        rig.frame(vec![egui::Event::ModifiersChanged(ctrl), y(true)]);
        rig.frame(vec![y(false), egui::Event::ModifiersChanged(egui::Modifiers::NONE)]);
        assert_eq!((rig.editor.base.width(), rig.editor.base.height()), (300, 400), "redo turns it again");
    }

    #[test]
    fn the_tallest_scrolling_capture_still_opens() {
        let mut rig = rig!(Bitmap::filled(1000, 16_384, [255, 255, 255, 255]));
        rig.frame(vec![]);
        assert!(rig.editor.base_tex.is_some(), "a 16,384 px tall image must fit in one texture");
    }

    #[test]
    fn unmodified_export_is_the_original_pixels() {
        let mut base = white();
        base.set_pixel(7, 9, [1, 2, 3, 255]);
        let mut rig = rig!(base.clone());
        assert_eq!(rig.export(), base);
    }

    #[test]
    fn dragging_with_the_arrow_tool_draws_an_arrow() {
        let mut rig = rig!(white());
        // The editor opens on the last tool used (Rectangle at first, as ShareX).
        rig.key(Key::A);
        rig.drag(screen(50.0, 150.0), screen(250.0, 150.0));
        let items = rig.editor.doc.items();
        assert_eq!(items.len(), 1);
        match &items[0].shape {
            Shape::Arrow { from, to } => {
                assert!((from.x - 50.0).abs() < 1.0 && (from.y - 150.0).abs() < 1.0, "from {from:?}");
                assert!((to.x - 250.0).abs() < 1.0 && (to.y - 150.0).abs() < 1.0, "to {to:?}");
            }
            other => panic!("expected an arrow, got {other:?}"),
        }
        let out = rig.export();
        assert_eq!((out.width(), out.height()), (400, 300));
        assert!(is_red(out.pixel(150, 150)), "shaft should be red, got {:?}", out.pixel(150, 150));
        assert!(is_red(out.pixel(240, 150)), "head should be red, got {:?}", out.pixel(240, 150));
        assert_eq!(out.pixel(150, 100), [255, 255, 255, 255], "away from the arrow nothing changes");
        rig.screenshot("editor-arrow.png");
    }

    #[test]
    fn tool_keys_switch_tools_and_shapes_export() {
        let mut rig = rig!(white());
        rig.key(Key::R);
        rig.drag(screen(40.0, 40.0), screen(140.0, 100.0));
        // Redact is LawyerX's own tool, without a key.
        rig.editor.set_tool(Tool::Redact);
        rig.drag(screen(200.0, 40.0), screen(300.0, 80.0));
        rig.key(Key::H);
        rig.drag(screen(40.0, 150.0), screen(200.0, 180.0));
        rig.key(Key::N);
        rig.click(screen(300.0, 200.0));
        rig.click(screen(340.0, 200.0));
        let kinds: Vec<&'static str> = rig
            .editor
            .doc
            .items()
            .iter()
            .map(|i| match i.shape {
                Shape::Rect { .. } => "rect",
                Shape::Redact { .. } => "redact",
                Shape::Highlight { .. } => "highlight",
                Shape::Step { .. } => "step",
                _ => "other",
            })
            .collect();
        assert_eq!(kinds, ["rect", "redact", "highlight", "step", "step"]);
        let numbers: Vec<u32> = rig.editor.doc.items().iter().filter_map(|i| if let Shape::Step { number, .. } = i.shape { Some(number) } else { None }).collect();
        assert_eq!(numbers, [1, 2]);

        let out = rig.export();
        assert!(is_red(out.pixel(40, 70)), "rectangle edge, got {:?}", out.pixel(40, 70));
        assert_eq!(out.pixel(90, 70), [255, 255, 255, 255], "rectangle is an outline");
        let redacted = out.pixel(250, 60);
        assert!(redacted[0] < 30 && redacted[1] < 30 && redacted[2] < 30, "redaction must be opaque dark, got {redacted:?}");
        let hl = out.pixel(120, 165);
        assert!(hl[0] < 120 && hl[1] > 150 && hl[2] > 200, "highlight over white should be yellow (BGRA), got {hl:?}");
        rig.screenshot("editor-shapes.png");
    }

    #[test]
    fn undo_and_redo_keys() {
        let mut rig = rig!(white());
        rig.drag(screen(50.0, 50.0), screen(150.0, 50.0));
        rig.drag(screen(50.0, 100.0), screen(150.0, 100.0));
        assert_eq!(rig.editor.doc.items().len(), 2);
        let ctrl = egui::Modifiers { ctrl: true, command: true, ..Default::default() };
        let z = |pressed| egui::Event::Key { key: Key::Z, physical_key: None, pressed, repeat: false, modifiers: ctrl };
        rig.frame(vec![egui::Event::ModifiersChanged(ctrl), z(true)]);
        rig.frame(vec![z(false), egui::Event::ModifiersChanged(egui::Modifiers::NONE)]);
        assert_eq!(rig.editor.doc.items().len(), 1);
    }

    #[test]
    fn a_stray_click_with_a_drawing_tool_adds_nothing() {
        let mut rig = rig!(white());
        rig.click(screen(100.0, 100.0));
        assert!(rig.editor.doc.items().is_empty());
        assert!(!rig.editor.doc.can_undo(), "a slip must not leave an undo step behind");
    }

    #[test]
    fn crop_changes_the_exported_size() {
        let mut rig = rig!(white());
        rig.key(Key::C);
        rig.drag(screen(100.0, 50.0), screen(300.0, 200.0));
        assert_eq!(rig.editor.doc.crop(), Some(Rect::new(100, 50, 200, 150)));
        let out = rig.export();
        assert_eq!((out.width(), out.height()), (200, 150));
    }

    #[test]
    fn escape_that_closes_a_menu_does_not_close_the_editor() {
        let mut rig = rig!(white());
        let right = |down| egui::Event::PointerButton { pos: screen(100.0, 100.0), button: egui::PointerButton::Secondary, pressed: down, modifiers: egui::Modifiers::NONE };
        rig.frame(vec![egui::Event::PointerMoved(screen(100.0, 100.0))]);
        rig.frame(vec![right(true)]);
        rig.frame(vec![right(false)]);
        rig.frame(vec![]);
        rig.key(Key::Escape);
        assert!(!rig.editor.requests.contains(&Request::Close), "the menu closed, the editor stays");
        rig.key(Key::Escape);
        assert!(rig.editor.requests.contains(&Request::Close), "a second Escape closes it");
    }

    #[test]
    fn tab_does_not_switch_the_keys_off() {
        let mut rig = rig!(white());
        rig.key(Key::Tab);
        rig.key(Key::E);
        assert_eq!(rig.editor.tool, Tool::Ellipse);
    }

    #[test]
    fn a_huge_zoom_draws_only_what_is_visible() {
        let mut rig = rig!(white());
        rig.editor.fit = false;
        rig.editor.zoom = 32.0;
        let t = std::time::Instant::now();
        rig.frame(vec![]);
        // Drawing the whole 12800 x 9600 view takes many seconds; drawing only the visible part
        // takes well under one, even on a shared CI runner with the software (WARP) device.
        assert!(t.elapsed().as_millis() < 2000, "one frame at 3200% took {:?}", t.elapsed());
    }

    #[test]
    fn enter_asks_to_copy_and_close() {
        let mut rig = rig!(white());
        rig.key(Key::Enter);
        assert_eq!(rig.editor.requests, vec![Request::Copy { close: true }]);
    }

    #[test]
    fn sensitive_text_is_suggested_and_redacted_on_click() {
        use lx_core::ocr::{OcrLine, OcrResult, OcrWord};
        let mut rig = rig!(white());
        let ctrl = egui::Modifiers { ctrl: true, command: true, ..Default::default() };
        let r = |pressed| egui::Event::Key { key: Key::R, physical_key: None, pressed, repeat: false, modifiers: ctrl };
        rig.frame(vec![egui::Event::ModifiersChanged(ctrl), r(true)]);
        rig.frame(vec![r(false), egui::Event::ModifiersChanged(egui::Modifiers::NONE)]);
        assert!(rig.editor.requests.contains(&Request::Recognize), "Ctrl+R must ask for text: {:?}", rig.editor.requests);
        rig.editor.requests.clear();

        let word = |text: &str, x: i32, y: i32, w: i32| OcrWord { text: text.into(), rect: Rect::new(x, y, w, 18) };
        let ocr = OcrResult {
            language: "en-US".into(),
            lines: vec![
                OcrLine { words: vec![word("Contact", 40, 60, 60), word("jane.doe@example.com", 110, 60, 170)] },
                OcrLine { words: vec![word("Card", 40, 120, 40), word("4111", 90, 120, 40), word("1111", 136, 120, 40), word("1111", 182, 120, 40), word("1111", 228, 120, 40)] },
                OcrLine { words: vec![word("Meeting", 40, 180, 60), word("at", 106, 180, 16), word("noon", 128, 180, 40)] },
            ],
        };
        rig.editor.set_text_result(Ok(ocr));
        rig.frame(vec![]);
        assert_eq!(rig.editor.findings.len(), 2, "an email and a card number, nothing else");
        rig.screenshot("editor-findings.png");

        // Clicking a suggestion redacts just that one.
        rig.click(screen(190.0, 69.0));
        assert_eq!(rig.editor.findings.len(), 1);
        let redactions: Vec<_> = rig.editor.doc.items().iter().filter(|i| matches!(i.shape, Shape::Redact { .. })).collect();
        assert_eq!(redactions.len(), 1);
        let out = rig.export();
        let px = out.pixel(190, 69);
        assert!(px[0] < 30 && px[1] < 30 && px[2] < 30, "the email must be covered, got {px:?}");
        assert_eq!(out.pixel(60, 69), [255, 255, 255, 255], "the word before it is untouched");
        assert_eq!(out.pixel(150, 129), [255, 255, 255, 255], "the card is not covered until asked");
    }
    #[test]
    fn blur_and_pixelate_hide_detail_in_export() {
        // Fine black/white stripes: any working blur or mosaic turns them grey.
        let mut base = Bitmap::new(400, 300);
        for y in 0..300 {
            for x in 0..400 {
                let v = if x % 2 == 0 { 0 } else { 255 };
                base.set_pixel(x, y, [v, v, v, 255]);
            }
        }
        let mut rig = rig!(base);
        rig.key(Key::B);
        rig.drag(screen(20.0, 20.0), screen(180.0, 120.0));
        rig.key(Key::P);
        rig.drag(screen(220.0, 20.0), screen(380.0, 120.0));
        let out = rig.export();
        for (x, y, what) in [(100, 70, "blur"), (300, 70, "pixelate")] {
            let v = out.pixel(x, y)[0];
            assert!((90..=165).contains(&v), "{what} should give mid grey, got {v}");
        }
        let untouched = out.pixel(100, 200)[0];
        assert!(untouched == 0 || untouched == 255, "outside the effects the stripes remain");
    }
}
