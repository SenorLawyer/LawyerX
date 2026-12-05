//! Annotation document model: what the editor edits.
//!
//! Annotations stay vector objects in image-pixel coordinates until export, so anything
//! can be moved, restyled or deleted at any time, and a history entry can be reopened and
//! changed later. Pixel effects (blur, pixelate, highlight) are computed from the
//! untouched base image for exactly the rectangle they cover.

use crate::bitmap::Bitmap;
use crate::geom::Rect;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct Pt {
    pub x: f32,
    pub y: f32,
}

impl Pt {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    pub fn dist(self, o: Pt) -> f32 {
        ((self.x - o.x).powi(2) + (self.y - o.y).powi(2)).sqrt()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Shape {
    Arrow { from: Pt, to: Pt },
    Line { from: Pt, to: Pt },
    Rect { a: Pt, b: Pt },
    Ellipse { a: Pt, b: Pt },
    Pen { points: Vec<Pt> },
    Text { at: Pt, text: String },
    /// A numbered marker for step-by-step instructions.
    Step { at: Pt, number: u32 },
    /// Highlighter: multiplies the image by the colour, so dark text stays dark.
    Highlight { a: Pt, b: Pt },
    Blur { a: Pt, b: Pt },
    Pixelate { a: Pt, b: Pt },
    /// Opaque box. The only effect that cannot be reversed; used for secrets.
    Redact { a: Pt, b: Pt },
    /// ShareX's Magnify: the middle of the box, zoomed by `Style::strength`.
    Magnify { a: Pt, b: Pt },
    /// ShareX's Smart eraser: the box filled from its own edges.
    SmartEraser { a: Pt, b: Pt },
    /// ShareX's Spotlight: everything else is darkened (one overlay for all of them).
    Spotlight { a: Pt, b: Pt },
    /// A picture stretched over its box: an inserted image, a clone of part of the image, a
    /// cursor or an emoji. `key` names its pixels in the document's picture store.
    Picture { a: Pt, b: Pt, key: u64, kind: PictureKind },
    /// ShareX's Speech balloon: a rounded box with a tail and wrapped text. `tail` is the tip
    /// once set (None: 30 below the box, following it); `placed` once its node was dragged,
    /// after which it stays put when the box moves (a tail only set moves with the box).
    Balloon {
        a: Pt,
        b: Pt,
        tail: Option<Pt>,
        #[serde(default)]
        placed: bool,
        text: String,
    },
}

/// What a picture annotation is (ShareX's ImageAnnotation tool types).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PictureKind {
    Image,
    Clone,
    /// The cursor type, as `CURSOR_TYPES` lists them.
    Cursor(u8),
    Emoji,
}

/// ShareX's border styles (BorderStyleDashHelper): dash lengths in stroke widths.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Dash {
    #[default]
    Solid,
    Dash,
    Dot,
    DashDot,
    DashDotDot,
}

impl Dash {
    /// On, off, on, off... lengths in stroke widths; empty for solid.
    pub fn pattern(self) -> &'static [f32] {
        match self {
            Dash::Solid => &[],
            Dash::Dash => &[3.0, 1.0],
            Dash::Dot => &[1.0, 1.0],
            Dash::DashDot => &[3.0, 1.0, 1.0, 1.0],
            Dash::DashDotDot => &[3.0, 1.0, 1.0, 1.0, 1.0, 1.0],
        }
    }

    pub const ALL: [Dash; 5] = [Dash::Solid, Dash::Dash, Dash::Dot, Dash::DashDot, Dash::DashDotDot];

    pub fn name(self) -> &'static str {
        match self {
            Dash::Solid => "Solid",
            Dash::Dash => "Dash",
            Dash::Dot => "Dot",
            Dash::DashDot => "DashDot",
            Dash::DashDotDot => "DashDotDot",
        }
    }
}

/// ShareX's arrow styles.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ArrowHead {
    #[default]
    Classic,
    Double,
    Modern,
    Basic,
    Line,
}

impl ArrowHead {
    pub const ALL: [ArrowHead; 5] = [ArrowHead::Classic, ArrowHead::Double, ArrowHead::Modern, ArrowHead::Basic, ArrowHead::Line];

    pub fn name(self) -> &'static str {
        match self {
            ArrowHead::Classic => "Classic",
            ArrowHead::Double => "Double",
            ArrowHead::Modern => "Modern",
            ArrowHead::Basic => "Basic",
            ArrowHead::Line => "Line",
        }
    }
}

fn yes() -> bool {
    true
}

/// How an annotation looks (ShareX's annotation fields; colours are RGBA).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Style {
    /// The border (stroke) colour.
    pub rgb: [u8; 3],
    /// Stroke width (ShareX's thickness) in image pixels.
    pub width: f32,
    /// Font size in image pixels.
    pub size: f32,
    /// Fill colour; alpha 0 is no fill. A highlight's colour.
    #[serde(default)]
    pub fill: [u8; 4],
    /// Text colour (text, steps).
    #[serde(default = "white_text")]
    pub text: [u8; 4],
    /// The border colour's alpha (0 hides the border).
    #[serde(default = "opaque")]
    pub alpha: u8,
    #[serde(default)]
    pub radius: f32,
    #[serde(default)]
    pub dash: Dash,
    #[serde(default)]
    pub arrow: ArrowHead,
    #[serde(default = "yes")]
    pub rounded: bool,
    #[serde(default)]
    pub bold: bool,
    #[serde(default)]
    pub italic: bool,
    #[serde(default)]
    pub shadow: bool,
    #[serde(default)]
    pub freehand_arrow: bool,
    /// Magnify: the zoom (1..10). Spotlight: the darkness (1..100).
    #[serde(default)]
    pub strength: f32,
    /// Spotlight: blur of the rest of the image (0..200).
    #[serde(default)]
    pub blur: f32,
    /// Magnify and Spotlight: an ellipse rather than a rectangle.
    #[serde(default)]
    pub ellipse: bool,
    /// Smart eraser: where it was started (the colour sampled), kept through resizes.
    #[serde(default)]
    pub sample: Option<Pt>,
    /// Speech balloon: the tail is drawn.
    #[serde(default = "yes")]
    pub tail: bool,
    /// Speech balloon: the box fits the text.
    #[serde(default)]
    pub auto_size: bool,
}

fn white_text() -> [u8; 4] {
    [0xFA, 0xFA, 0xFA, 0xFF]
}

fn opaque() -> u8 {
    255
}

impl Default for Style {
    /// ShareX's rectangle defaults: border #F23C3C, thickness 4, corner radius 4.
    fn default() -> Self {
        Self { rgb: [0xF2, 0x3C, 0x3C], width: 4.0, size: 48.0, fill: [0, 0, 0, 0], text: white_text(), alpha: 255, radius: 4.0, dash: Dash::Solid, arrow: ArrowHead::Classic, rounded: true, bold: true, italic: false, shadow: false, freehand_arrow: false, strength: 0.0, blur: 0.0, ellipse: false, sample: None, tail: true, auto_size: false }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub id: u64,
    pub shape: Shape,
    pub style: Style,
}

/// Axis-aligned bounds as (min, max).
pub type Bounds = (Pt, Pt);

fn norm(a: Pt, b: Pt) -> Bounds {
    (Pt::new(a.x.min(b.x), a.y.min(b.y)), Pt::new(a.x.max(b.x), a.y.max(b.y)))
}

fn seg_dist(p: Pt, a: Pt, b: Pt) -> f32 {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let len2 = dx * dx + dy * dy;
    if len2 <= f32::EPSILON {
        return p.dist(a);
    }
    let t = (((p.x - a.x) * dx + (p.y - a.y) * dy) / len2).clamp(0.0, 1.0);
    p.dist(Pt::new(a.x + t * dx, a.y + t * dy))
}

/// Radius of a step marker (NumberAnnotation): at least 12 and 0.7 x the font size, and
/// big enough for its label, measured at 0.6 x the font size (`label` = its width and height).
pub fn step_radius_for(size: f32, label: (f32, f32)) -> f32 {
    (12.0f32).max(0.7 * size).max(label.0.max(label.1) / 2.0 + (6.0f32).max(0.35 * size))
}

/// An estimate of a step label's size at 0.6 x the font size (Skia's default typeface), the
/// same for drawing and hit tests.
pub fn step_label_size(n: u32, size: f32) -> (f32, f32) {
    let f = 0.6 * size;
    (step_label(n).chars().count() as f32 * f * 0.58, f)
}

/// A step's label for its number (StepType Numeric).
pub fn step_label(n: u32) -> String {
    n.to_string()
}

/// ShareX's arrow head geometry (ArrowAnnotation): head size `hs` = thickness x k. Returns
/// the shaft (when drawn as a line), the filled head polygons, and an open "V" for Line.
pub struct ArrowShape {
    pub shaft: Option<(Pt, Pt)>,
    pub filled: Vec<Vec<Pt>>,
    pub open: Option<[Pt; 3]>,
}

pub fn arrow_shape(from: Pt, to: Pt, width: f32, style: ArrowHead) -> ArrowShape {
    let (dx, dy) = (to.x - from.x, to.y - from.y);
    let len = (dx * dx + dy * dy).sqrt();
    if len < 0.01 {
        // Zero length: a dot of radius 2 at the start.
        let c: Vec<Pt> = (0..12).map(|k| { let a = k as f32 / 12.0 * std::f32::consts::TAU; Pt::new(from.x + 2.0 * a.cos(), from.y + 2.0 * a.sin()) }).collect();
        return ArrowShape { shaft: None, filled: vec![c], open: None };
    }
    let k = match style {
        ArrowHead::Classic | ArrowHead::Double => 2.0,
        ArrowHead::Modern => 3.0,
        ArrowHead::Basic | ArrowHead::Line => 1.75,
    };
    let hs = width * k;
    let head = |tip: Pt, ux: f32, uy: f32| -> Vec<Pt> {
        // Classic: tip, L = B + p*hs, a curve with control tip - 2*hs*u, R = B - p*hs.
        let (px, py) = (-uy, ux);
        let b = Pt::new(tip.x - 3.0 * hs * ux, tip.y - 3.0 * hs * uy);
        let l = Pt::new(b.x + px * hs, b.y + py * hs);
        let r = Pt::new(b.x - px * hs, b.y - py * hs);
        let c = Pt::new(tip.x - 2.0 * hs * ux, tip.y - 2.0 * hs * uy);
        let mut out = vec![tip, l];
        // The concave back: a quadratic curve from L through the control to R.
        for i in 1..8 {
            let t = i as f32 / 8.0;
            let (u, v, w) = ((1.0 - t) * (1.0 - t), 2.0 * (1.0 - t) * t, t * t);
            out.push(Pt::new(u * l.x + v * c.x + w * r.x, u * l.y + v * c.y + w * r.y));
        }
        out.push(r);
        out
    };
    let (ux, uy) = (dx / len, dy / len);
    match style {
        ArrowHead::Classic => ArrowShape { shaft: Some((from, to)), filled: vec![head(to, ux, uy)], open: None },
        ArrowHead::Double => ArrowShape { shaft: Some((from, to)), filled: vec![head(to, ux, uy), head(from, -ux, -uy)], open: None },
        ArrowHead::Basic => {
            let (px, py) = (-uy, ux);
            let b = Pt::new(to.x - 3.0 * hs * ux, to.y - 3.0 * hs * uy);
            ArrowShape { shaft: Some((from, to)), filled: vec![vec![to, Pt::new(b.x + px * hs, b.y + py * hs), Pt::new(b.x - px * hs, b.y - py * hs)]], open: None }
        }
        ArrowHead::Line => {
            let (px, py) = (-uy, ux);
            let b = Pt::new(to.x - 3.0 * hs * ux, to.y - 3.0 * hs * uy);
            ArrowShape { shaft: Some((from, to)), filled: Vec::new(), open: Some([Pt::new(b.x + px * hs, b.y + py * hs), to, Pt::new(b.x - px * hs, b.y - py * hs)]) }
        }
        ArrowHead::Modern => {
            // One tapering polygon: start, S+, W+, tip, W-, S-.
            let (px, py) = (-uy, ux);
            let b = Pt::new(to.x - 2.5 * hs * ux, to.y - 2.5 * hs * uy);
            let wing = 1.5 * hs * (std::f32::consts::PI / 5.14).tan();
            let shaft = 0.375 * hs;
            let at = |o: f32| Pt::new(b.x + px * o, b.y + py * o);
            // Listed from the tip, so a fan from the first point stays inside.
            ArrowShape { shaft: None, filled: vec![vec![to, at(-wing), at(-shaft), from, at(shaft), at(wing)]], open: None }
        }
    }
}

impl Shape {
    pub fn is_effect(&self) -> bool {
        matches!(self, Shape::Highlight { .. } | Shape::Blur { .. } | Shape::Pixelate { .. } | Shape::Redact { .. } | Shape::Magnify { .. } | Shape::SmartEraser { .. } | Shape::Spotlight { .. })
    }

    /// The two defining points, for shapes that have exactly two.
    pub fn ends(&self) -> Option<(Pt, Pt)> {
        match self {
            Shape::Arrow { from, to } | Shape::Line { from, to } => Some((*from, *to)),
            Shape::Rect { a, b } | Shape::Ellipse { a, b } | Shape::Highlight { a, b } | Shape::Blur { a, b } | Shape::Pixelate { a, b } | Shape::Redact { a, b } | Shape::Magnify { a, b } | Shape::SmartEraser { a, b } | Shape::Spotlight { a, b } | Shape::Picture { a, b, .. } | Shape::Balloon { a, b, .. } => Some((*a, *b)),
            _ => None,
        }
    }

    pub fn set_ends(&mut self, p: Pt, q: Pt) {
        match self {
            Shape::Arrow { from, to } | Shape::Line { from, to } => {
                *from = p;
                *to = q;
            }
            Shape::Rect { a, b } | Shape::Ellipse { a, b } | Shape::Highlight { a, b } | Shape::Blur { a, b } | Shape::Pixelate { a, b } | Shape::Redact { a, b } | Shape::Magnify { a, b } | Shape::SmartEraser { a, b } | Shape::Spotlight { a, b } | Shape::Picture { a, b, .. } | Shape::Balloon { a, b, .. } => {
                *a = p;
                *b = q;
            }
            _ => {}
        }
    }

    pub fn translate(&mut self, dx: f32, dy: f32) {
        let mv = |p: &mut Pt| {
            p.x += dx;
            p.y += dy;
        };
        match self {
            Shape::Arrow { from, to } | Shape::Line { from, to } => {
                mv(from);
                mv(to);
            }
            Shape::Rect { a, b } | Shape::Ellipse { a, b } | Shape::Highlight { a, b } | Shape::Blur { a, b } | Shape::Pixelate { a, b } | Shape::Redact { a, b } | Shape::Magnify { a, b } | Shape::SmartEraser { a, b } | Shape::Spotlight { a, b } | Shape::Picture { a, b, .. } => {
                mv(a);
                mv(b);
            }
            Shape::Pen { points } => points.iter_mut().for_each(mv),
            Shape::Text { at, .. } | Shape::Step { at, .. } => mv(at),
            // A placed tail stays where it points (SpeechBalloonAnnotation 342-416).
            Shape::Balloon { a, b, tail, placed, .. } => {
                mv(a);
                mv(b);
                if !*placed {
                    if let Some(t) = tail {
                        mv(t);
                    }
                }
            }
        }
    }
}

impl Shape {
    /// Moves every point of the shape through `f`.
    pub fn map_points(&mut self, f: impl Fn(Pt) -> Pt) {
        match self {
            Shape::Arrow { from, to } | Shape::Line { from, to } => {
                *from = f(*from);
                *to = f(*to);
            }
            Shape::Rect { a, b } | Shape::Ellipse { a, b } | Shape::Highlight { a, b } | Shape::Blur { a, b } | Shape::Pixelate { a, b } | Shape::Redact { a, b } | Shape::Magnify { a, b } | Shape::SmartEraser { a, b } | Shape::Spotlight { a, b } | Shape::Picture { a, b, .. } => {
                *a = f(*a);
                *b = f(*b);
            }
            Shape::Pen { points } => points.iter_mut().for_each(|p| *p = f(*p)),
            Shape::Text { at, .. } | Shape::Step { at, .. } => *at = f(*at),
            Shape::Balloon { a, b, tail, .. } => {
                *a = f(*a);
                *b = f(*b);
                if let Some(t) = tail {
                    *t = f(*t);
                }
            }
        }
    }
}

/// A speech balloon's body: normalised, at least 20 x 20 from its top-left.
pub fn balloon_body(a: Pt, b: Pt) -> Bounds {
    let (mn, mx) = norm(a, b);
    (mn, Pt::new(mx.x.max(mn.x + 20.0), mx.y.max(mn.y + 20.0)))
}

/// The tail tip: the placed one, else 30 below the middle of the bottom edge.
pub fn balloon_tip(a: Pt, b: Pt, tail: Option<Pt>) -> Pt {
    tail.unwrap_or_else(|| {
        let (mn, mx) = norm(a, b);
        Pt::new((mn.x + mx.x) / 2.0, mx.y + 30.0)
    })
}

/// The tail triangle (base, tip, base), or None when the tip is inside the body
/// (SpeechBalloonAnnotation.TryGetTailPolygon).
pub fn balloon_tail(mn: Pt, mx: Pt, tip: Pt) -> Option<[Pt; 3]> {
    let (w, h) = (mx.x - mn.x, mx.y - mn.y);
    if w <= 0.0 || h <= 0.0 || (tip.x >= mn.x && tip.x <= mx.x && tip.y >= mn.y && tip.y <= mx.y) {
        return None;
    }
    let c = Pt::new(mn.x + w / 2.0, mn.y + h / 2.0);
    let (dx, dy) = (tip.x - c.x, tip.y - c.y);
    let len = (dx * dx + dy * dy).sqrt();
    if len <= 1e-4 {
        return None;
    }
    let tw = (0.3 * (w + h) / 2.0).min(w.min(h));
    if tw <= 1e-4 {
        return None;
    }
    let (px, py) = (-dy / len * tw / 2.0, dx / len * tw / 2.0);
    let b1 = segment_exit(mn, mx, Pt::new(c.x + px, c.y + py), tip)?;
    let b2 = segment_exit(mn, mx, Pt::new(c.x - px, c.y - py), tip)?;
    Some([b1, tip, b2])
}

/// Where the segment from `from` (inside the box) to `to` (outside) leaves the box.
fn segment_exit(mn: Pt, mx: Pt, from: Pt, to: Pt) -> Option<Pt> {
    let (dx, dy) = (to.x - from.x, to.y - from.y);
    let mut t_exit = f32::MAX;
    for (d, lo, hi, s) in [(dx, mn.x, mx.x, from.x), (dy, mn.y, mx.y, from.y)] {
        if d.abs() > 1e-6 {
            let t = if d > 0.0 { (hi - s) / d } else { (lo - s) / d };
            if t >= 0.0 {
                t_exit = t_exit.min(t);
            }
        }
    }
    (t_exit <= 1.0).then(|| Pt::new(from.x + dx * t_exit, from.y + dy * t_exit))
}

fn in_triangle(p: Pt, a: Pt, b: Pt, c: Pt) -> bool {
    let s = |p1: Pt, p2: Pt, p3: Pt| (p1.x - p3.x) * (p2.y - p3.y) - (p2.x - p3.x) * (p1.y - p3.y);
    let (d1, d2, d3) = (s(p, a, b), s(p, b, c), s(p, c, a));
    !((d1 < 0.0 || d2 < 0.0 || d3 < 0.0) && (d1 > 0.0 || d2 > 0.0 || d3 > 0.0))
}

/// A rounded rectangle as a closed polygon (clockwise on screen), arcs in 8 steps.
pub fn rounded_rect_points(mn: Pt, mx: Pt, radius: f32) -> Vec<Pt> {
    let r = radius.clamp(0.0, ((mx.x - mn.x).min(mx.y - mn.y) / 2.0).floor());
    if r <= 0.0 {
        return vec![mn, Pt::new(mx.x, mn.y), mx, Pt::new(mn.x, mx.y)];
    }
    let mut out = Vec::with_capacity(36);
    // Corner centres and their start angles: top-right, bottom-right, bottom-left, top-left.
    let corners = [(Pt::new(mx.x - r, mn.y + r), -90.0f32), (Pt::new(mx.x - r, mx.y - r), 0.0), (Pt::new(mn.x + r, mx.y - r), 90.0), (Pt::new(mn.x + r, mn.y + r), 180.0)];
    for (c, start) in corners {
        for k in 0..=8 {
            let a = (start + 90.0 * k as f32 / 8.0).to_radians();
            out.push(Pt::new(c.x + r * a.cos(), c.y + r * a.sin()));
        }
    }
    out
}

/// A speech balloon's outline: the rounded body and the tail joined into one closed
/// polygon, and a point inside it that sees every point of it (to fill it as a fan).
pub fn balloon_outline(mn: Pt, mx: Pt, radius: f32, tail: Option<[Pt; 3]>) -> (Vec<Pt>, Pt) {
    let body = rounded_rect_points(mn, mx, radius);
    let centre = Pt::new((mn.x + mx.x) / 2.0, (mn.y + mx.y) / 2.0);
    let Some([b1, tip, b2]) = tail else { return (body, centre) };
    // Where tip -> base leaves through the body outline, walking from the tip.
    let n = body.len();
    // (edge, point, along the edge) of the first crossing.
    let crossing = |from: Pt, to: Pt| -> Option<(usize, Pt, f32)> {
        let mut best: Option<(usize, Pt, f32, f32)> = None;
        for i in 0..n {
            let (p, q) = (body[i], body[(i + 1) % n]);
            if let Some((t, u, x)) = seg_intersect(from, to, p, q) {
                if best.is_none_or(|b| t < b.2) {
                    best = Some((i, x, t, u));
                }
            }
        }
        best.map(|(i, x, _, u)| (i, x, u))
    };
    // Each side runs past its base point into the body, so it always meets the outline.
    // The radius as drawn (clamped to half the shorter side).
    let radius = radius.clamp(0.0, ((mx.x - mn.x).min(mx.y - mn.y) / 2.0).floor());
    let reach = |base: Pt| {
        let (dx, dy) = (base.x - tip.x, base.y - tip.y);
        let l = (dx * dx + dy * dy).sqrt().max(1e-3);
        let k = radius.max(1.0) + 2.0;
        Pt::new(base.x + dx / l * k, base.y + dy / l * k)
    };
    let (r1, r2) = (reach(b1), reach(b2));
    let (Some((i1, x1, u1)), Some((i2, x2, u2))) = (crossing(tip, r1), crossing(tip, r2)) else { return (body, centre) };
    // Inside both the body and the tail's wedge, so it sees the whole union.
    let star = Pt::new((r1.x + r2.x + x1.x + x2.x) / 4.0, (r1.y + r2.y + x1.y + x2.y) / 4.0);
    if i1 == i2 {
        // Both sides leave through one edge: the whole body goes round from the later crossing
        // to the earlier one, and nothing of the body is inside the tail.
        let (start, end, from) = if u1 < u2 { (x2, x1, i2) } else { (x1, x2, i1) };
        let mut outline = vec![tip, start];
        outline.extend((1..=n).map(|k| body[(from + k) % n]));
        outline.push(end);
        return (outline, star);
    }
    // The body between the crossings, both ways round; the union keeps the longer way.
    let walk = |from_edge: usize, to_edge: usize| -> Vec<Pt> {
        let mut v = Vec::new();
        let mut i = (from_edge + 1) % n;
        loop {
            v.push(body[i]);
            if i == to_edge {
                break;
            }
            i = (i + 1) % n;
        }
        v
    };
    let a = walk(i2, i1);
    let b = walk(i1, i2);
    let (outer, start, end) = if a.len() >= b.len() { (a, x2, x1) } else { (b, x1, x2) };
    let mut outline = vec![tip, start];
    outline.extend(outer);
    outline.push(end);
    (outline, star)
}

/// Where segments p1-p2 and q1-q2 cross: the parameters along p and q, and the point.
fn seg_intersect(p1: Pt, p2: Pt, q1: Pt, q2: Pt) -> Option<(f32, f32, Pt)> {
    let (rx, ry) = (p2.x - p1.x, p2.y - p1.y);
    let (sx, sy) = (q2.x - q1.x, q2.y - q1.y);
    let den = rx * sy - ry * sx;
    if den.abs() < 1e-9 {
        return None;
    }
    let (qx, qy) = (q1.x - p1.x, q1.y - p1.y);
    let t = (qx * sy - qy * sx) / den;
    let u = (qx * ry - qy * rx) / den;
    ((0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u)).then(|| (t, u, Pt::new(p1.x + rx * t, p1.y + ry * t)))
}

/// ShareX's CursorType in its picker order: the setting name and the name shown.
pub const CURSOR_TYPES: [(&str, &str); 28] = [
    ("AppStarting", "App starting"),
    ("Arrow", "Arrow"),
    ("Cross", "Cross"),
    ("Default", "Default"),
    ("Hand", "Hand"),
    ("Help", "Help"),
    ("HSplit", "H split"),
    ("IBeam", "I-beam"),
    ("No", "No"),
    ("NoMove2D", "No move 2D"),
    ("NoMoveHoriz", "No move horiz"),
    ("NoMoveVert", "No move vert"),
    ("PanEast", "Pan east"),
    ("PanNE", "Pan NE"),
    ("PanNorth", "Pan north"),
    ("PanNW", "Pan NW"),
    ("PanSE", "Pan SE"),
    ("PanSouth", "Pan south"),
    ("PanSW", "Pan SW"),
    ("PanWest", "Pan west"),
    ("SizeAll", "Size all"),
    ("SizeNESW", "Size NESW"),
    ("SizeNS", "Size NS"),
    ("SizeNWSE", "Size NWSE"),
    ("SizeWE", "Size WE"),
    ("UpArrow", "Up arrow"),
    ("VSplit", "V split"),
    ("WaitCursor", "Wait cursor"),
];

/// `CursorType.Default`.
pub const DEFAULT_CURSOR: u8 = 3;

/// The first image of a 1-bit `.cur` file, premultiplied BGRA: the AND mask makes a pixel
/// transparent, else it takes its palette colour (as Skia decodes ShareX's bundled cursors).
pub fn mono_cur(data: &[u8]) -> Option<Bitmap> {
    let u16_at = |i: usize| data.get(i..i + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    let u32_at = |i: usize| data.get(i..i + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    if u16_at(2)? != 2 || u16_at(4)? == 0 {
        return None;
    }
    let off = u32_at(18)? as usize;
    let w = u32_at(off + 4)? as i32;
    let h2 = u32_at(off + 8)? as i32;
    if u16_at(off + 14)? != 1 || w <= 0 || h2 <= 0 || w > 256 || h2 > 512 {
        return None;
    }
    let h = h2 / 2;
    let header = u32_at(off)? as usize;
    let palette = off + header;
    let colour = |k: usize| data.get(palette + k * 4..palette + k * 4 + 3).map(|c| [c[0], c[1], c[2]]);
    let (c0, c1) = (colour(0)?, colour(1)?);
    let stride = (w as usize).div_ceil(32) * 4;
    let xor = palette + 8;
    let and = xor + stride * h as usize;
    data.get(and..and + stride * h as usize)?;
    let bit = |base: usize, x: i32, row: i32| {
        // Rows are stored bottom-up.
        let byte = data[base + (h - 1 - row) as usize * stride + x as usize / 8];
        byte >> (7 - x % 8) & 1 == 1
    };
    let mut out = Bitmap::new(w as u32, h as u32);
    for y in 0..h {
        for x in 0..w {
            if !bit(and, x, y) {
                let c = if bit(xor, x, y) { c1 } else { c0 };
                out.set_pixel(x as u32, y as u32, [c[0], c[1], c[2], 255]);
            }
        }
    }
    Some(out)
}

/// The pixels of `rect` (rounded out: floor left/top, ceil right/bottom), for Clone.
pub fn clone_rect(base: &Bitmap, a: Pt, b: Pt) -> Option<(Rect, Bitmap)> {
    let (l, t) = (a.x.min(b.x).floor() as i32, a.y.min(b.y).floor() as i32);
    let (r, bt) = (a.x.max(b.x).ceil() as i32, a.y.max(b.y).ceil() as i32);
    let rect = Rect::new(l, t, r - l, bt - t).intersect(&base.bounds())?;
    Some((rect, base.crop(rect)))
}

/// ShareX's Cut out (EIC:687-749): from the press and the pointer, the strip to remove:
/// (vertical, start, length) in image pixels. A vertical strip removes columns. None while
/// both moves are under 15, or when the strip is empty or the whole image.
pub fn cut_out_strip(from: Pt, to: Pt, width: u32, height: u32) -> Option<(bool, i32, i32)> {
    let (dx, dy) = ((to.x - from.x).abs(), (to.y - from.y).abs());
    if dx < 15.0 && dy < 15.0 {
        return None;
    }
    let vertical = dx >= dy;
    let (a, b, size) = if vertical { (from.x, to.x, width as i32) } else { (from.y, to.y, height as i32) };
    let lo = a.min(b).max(0.0);
    let hi = a.max(b).min(size as f32);
    let start = lo.round() as i32;
    let end = hi.round() as i32;
    let len = end - start;
    (len > 0 && len < size).then_some((vertical, start, len))
}

/// Where a coordinate lands once a strip [start, start + len) is cut out: before it stays,
/// inside it goes to its start, after it moves back by its length.
pub fn cut_map(v: f32, start: i32, len: i32) -> f32 {
    let (s, e) = (start as f32, (start + len) as f32);
    if v < s {
        v
    } else if v < e {
        s
    } else {
        v - len as f32
    }
}

/// The image without the strip, the two parts joined.
pub fn cut_strip(base: &Bitmap, vertical: bool, start: i32, len: i32) -> Bitmap {
    let (w, h) = (base.width() as i32, base.height() as i32);
    let (nw, nh) = if vertical { (w - len, h) } else { (w, h - len) };
    let mut out = Bitmap::new(nw.max(1) as u32, nh.max(1) as u32);
    let src = base.bgra();
    let dst = out.bgra_mut();
    for y in 0..nh {
        let sy = if !vertical && y >= start { y + len } else { y };
        if vertical {
            let row = (sy * w * 4) as usize;
            let orow = (y * nw * 4) as usize;
            dst[orow..orow + (start * 4) as usize].copy_from_slice(&src[row..row + (start * 4) as usize]);
            let rest = (nw - start) * 4;
            dst[orow + (start * 4) as usize..orow + (start * 4 + rest) as usize].copy_from_slice(&src[row + ((start + len) * 4) as usize..row + ((start + len) * 4 + rest) as usize]);
        } else {
            let row = (sy * w * 4) as usize;
            let orow = (y * nw * 4) as usize;
            dst[orow..orow + (w * 4) as usize].copy_from_slice(&src[row..row + (w * 4) as usize]);
        }
    }
    out
}

impl Item {
    /// Bounds of the drawn shape. `text_size` gives the laid-out size of a text item
    /// (only the UI can measure text); pass `None` for an estimate.
    pub fn bounds(&self, text_size: Option<(f32, f32)>) -> Bounds {
        let half = self.style.width / 2.0;
        let grow = |(mn, mx): Bounds, d: f32| (Pt::new(mn.x - d, mn.y - d), Pt::new(mx.x + d, mx.y + d));
        match &self.shape {
            // The head is up to about 3.2 x the thickness wide.
            Shape::Arrow { from, to } => grow(norm(*from, *to), self.style.width * 3.3),
            Shape::Line { from, to } => grow(norm(*from, *to), half),
            Shape::Rect { a, b } | Shape::Ellipse { a, b } => grow(norm(*a, *b), half),
            Shape::Highlight { a, b } | Shape::Blur { a, b } | Shape::Pixelate { a, b } | Shape::Redact { a, b } | Shape::Magnify { a, b } | Shape::SmartEraser { a, b } | Shape::Spotlight { a, b } | Shape::Picture { a, b, .. } => norm(*a, *b),
            Shape::Pen { points } => {
                let mut mn = Pt::new(f32::MAX, f32::MAX);
                let mut mx = Pt::new(f32::MIN, f32::MIN);
                for p in points {
                    mn = Pt::new(mn.x.min(p.x), mn.y.min(p.y));
                    mx = Pt::new(mx.x.max(p.x), mx.y.max(p.y));
                }
                if points.is_empty() {
                    (Pt::default(), Pt::default())
                } else {
                    grow((mn, mx), half)
                }
            }
            Shape::Text { at, text } => {
                let (w, h) = text_size.unwrap_or_else(|| {
                    let lines = text.lines().count().max(1) as f32;
                    let longest = text.lines().map(|l| l.chars().count()).max().unwrap_or(1).max(1) as f32;
                    (longest * self.style.size * 0.55, lines * self.style.size * 1.3)
                });
                // OutlinedTextControl's padding of 8 + thickness on each side.
                let pad = 2.0 * (8.0 + self.style.width);
                (*at, Pt::new(at.x + w + pad, at.y + h + pad))
            }
            Shape::Step { at, number } => {
                let r = step_radius_for(self.style.size, step_label_size(*number, self.style.size)) + if self.style.alpha > 0 { half } else { 0.0 };
                (Pt::new(at.x - r, at.y - r), Pt::new(at.x + r, at.y + r))
            }
            // The body and the tail (the interaction bounds), grown by half the stroke.
            Shape::Balloon { a, b, tail, .. } => {
                let (mn, mx) = balloon_body(*a, *b);
                let (mut mn, mut mx) = (mn, mx);
                if let Some(t) = self.style.tail.then(|| balloon_tail(mn, mx, balloon_tip(*a, *b, *tail))).flatten() {
                    for p in t {
                        mn = Pt::new(mn.x.min(p.x), mn.y.min(p.y));
                        mx = Pt::new(mx.x.max(p.x), mx.y.max(p.y));
                    }
                }
                grow((mn, mx), half)
            }
        }
    }

    /// Is `p` on the item? `tol` is the grab tolerance in image pixels.
    pub fn hit(&self, p: Pt, tol: f32, text_size: Option<(f32, f32)>) -> bool {
        let half = self.style.width / 2.0 + tol;
        let inside = |(mn, mx): Bounds, d: f32| p.x >= mn.x - d && p.x <= mx.x + d && p.y >= mn.y - d && p.y <= mx.y + d;
        match &self.shape {
            Shape::Arrow { from, to } => {
                // The shaft, or near the tip within the head's width.
                let d = seg_dist(p, *from, *to);
                d <= half || (p.dist(*to) <= self.style.width * 7.0 + tol && d <= self.style.width * 3.3 + tol)
            }
            Shape::Line { from, to } => seg_dist(p, *from, *to) <= half,
            // ShareX: inside the bounds counts, even with a transparent fill.
            Shape::Rect { a, b } => inside(norm(*a, *b), 0.0),
            Shape::Ellipse { a, b } => {
                let (mn, mx) = norm(*a, *b);
                let (rx, ry) = ((mx.x - mn.x) / 2.0, (mx.y - mn.y) / 2.0);
                if rx < 1.0 || ry < 1.0 {
                    return inside((mn, mx), half);
                }
                let (cx, cy) = (mn.x + rx, mn.y + ry);
                // Distance from the ellipse outline, approximated in normalised space.
                let d = (((p.x - cx) / rx).powi(2) + ((p.y - cy) / ry).powi(2)).sqrt();
                ((d - 1.0) * rx.min(ry)).abs() <= half
            }
            Shape::Pen { points } => match points.len() {
                0 => false,
                1 => p.dist(points[0]) <= half,
                _ => points.windows(2).any(|w| seg_dist(p, w[0], w[1]) <= half),
            },
            // Inside the body grown by 10, or within 10 of the tail.
            Shape::Balloon { a, b, tail, .. } => {
                let (mn, mx) = balloon_body(*a, *b);
                if inside((mn, mx), 10.0_f32.max(tol)) {
                    return true;
                }
                match self.style.tail.then(|| balloon_tail(mn, mx, balloon_tip(*a, *b, *tail))).flatten() {
                    Some([b1, t, b2]) => in_triangle(p, b1, t, b2) || seg_dist(p, b1, t) <= 10.0_f32.max(tol) || seg_dist(p, t, b2) <= 10.0_f32.max(tol),
                    None => false,
                }
            }
            Shape::Text { .. } | Shape::Step { .. } | Shape::Highlight { .. } | Shape::Blur { .. } | Shape::Pixelate { .. } | Shape::Redact { .. } | Shape::Magnify { .. } | Shape::SmartEraser { .. } | Shape::Spotlight { .. } | Shape::Picture { .. } => inside(self.bounds(text_size), tol),
        }
    }
}

/// Outline of an arrow as a closed polygon: a shaft that widens slightly towards a
/// solid head. One polygon reads better than a line with a triangle stuck on it.
#[cfg(test)]
pub fn arrow_polygon(from: Pt, to: Pt, width: f32) -> Vec<Pt> {
    let (dx, dy) = (to.x - from.x, to.y - from.y);
    let len = (dx * dx + dy * dy).sqrt();
    if len < 0.5 {
        return Vec::new();
    }
    let (ux, uy) = (dx / len, dy / len);
    let (nx, ny) = (-uy, ux);
    let head_len = (width * 4.2).min(len * 0.6);
    let head_half = width * 1.9;
    let shaft_tail = width * 0.28;
    let shaft_neck = width * 0.62;
    let neck = Pt::new(to.x - ux * head_len, to.y - uy * head_len);
    let at = |base: Pt, off: f32| Pt::new(base.x + nx * off, base.y + ny * off);
    vec![at(from, shaft_tail), at(neck, shaft_neck), at(neck, head_half), to, at(neck, -head_half), at(neck, -shaft_neck), at(from, -shaft_tail)]
}

// ---------------------------------------------------------------------------------
// Document with undo
// ---------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
struct State {
    items: Vec<Item>,
    crop: Option<Rect>,
}

#[derive(Clone, Debug)]
pub struct Document {
    width: u32,
    height: u32,
    state: State,
    undo: Vec<State>,
    redo: Vec<State>,
    next_id: u64,
    /// Changes whenever anything visible changes; lets caches know to refresh.
    revision: u64,
    /// The pixels of picture annotations, by key. Kept for the document's life, so undo and
    /// redo can bring a picture back.
    pictures: std::collections::HashMap<u64, std::sync::Arc<Bitmap>>,
    next_picture: u64,
}

const UNDO_LIMIT: usize = 200;

impl Document {
    pub fn new(width: u32, height: u32) -> Self {
        Self { width, height, state: State::default(), undo: Vec::new(), redo: Vec::new(), next_id: 1, revision: 0, pictures: Default::default(), next_picture: 1 }
    }

    /// Keeps a picture's pixels; the key goes in its `Shape::Picture`.
    pub fn add_picture(&mut self, bitmap: Bitmap) -> u64 {
        let key = self.next_picture;
        self.next_picture += 1;
        self.pictures.insert(key, std::sync::Arc::new(bitmap));
        key
    }

    /// Keeps a shared picture (a cursor), once however many times it is placed.
    pub fn add_shared_picture(&mut self, bitmap: std::sync::Arc<Bitmap>) -> u64 {
        if let Some((key, _)) = self.pictures.iter().find(|(_, b)| std::sync::Arc::ptr_eq(b, &bitmap)) {
            return *key;
        }
        let key = self.next_picture;
        self.next_picture += 1;
        self.pictures.insert(key, bitmap);
        key
    }

    pub fn picture(&self, key: u64) -> Option<&std::sync::Arc<Bitmap>> {
        self.pictures.get(&key)
    }

    /// Carries pictures over to a new document (after a canvas change).
    pub fn copy_pictures_from(&mut self, other: &Document) {
        self.pictures = other.pictures.clone();
        self.next_picture = other.next_picture;
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn items(&self) -> &[Item] {
        &self.state.items
    }

    pub fn crop(&self) -> Option<Rect> {
        self.state.crop
    }

    /// The part of the image that will be exported.
    pub fn output_rect(&self) -> Rect {
        let full = Rect::new(0, 0, self.width as i32, self.height as i32);
        self.state.crop.and_then(|c| c.intersect(&full)).unwrap_or(full)
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn is_modified(&self) -> bool {
        !self.state.items.is_empty() || self.state.crop.is_some()
    }

    pub fn get(&self, id: u64) -> Option<&Item> {
        self.state.items.iter().find(|i| i.id == id)
    }

    /// Records the current state as an undo step. Call once before a user action
    /// (a drag, a delete), not on every mouse move.
    pub fn checkpoint(&mut self) {
        if self.undo.last() != Some(&self.state) {
            self.undo.push(self.state.clone());
            if self.undo.len() > UNDO_LIMIT {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
    }

    pub fn add(&mut self, shape: Shape, style: Style) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.state.items.push(Item { id, shape, style });
        self.revision += 1;
        id
    }

    /// Mutates an item without creating an undo step (the caller checkpoints first).
    pub fn edit(&mut self, id: u64, f: impl FnOnce(&mut Item)) {
        if let Some(item) = self.state.items.iter_mut().find(|i| i.id == id) {
            f(item);
            self.revision += 1;
        }
    }

    pub fn remove(&mut self, id: u64) {
        let before = self.state.items.len();
        self.state.items.retain(|i| i.id != id);
        if self.state.items.len() != before {
            self.revision += 1;
        }
    }

    pub fn set_crop(&mut self, crop: Option<Rect>) {
        self.state.crop = crop.filter(|c| !c.is_empty());
        self.revision += 1;
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        match self.undo.pop() {
            Some(prev) => {
                self.redo.push(std::mem::replace(&mut self.state, prev));
                self.revision += 1;
                true
            }
            None => false,
        }
    }

    pub fn redo(&mut self) -> bool {
        match self.redo.pop() {
            Some(next) => {
                self.undo.push(std::mem::replace(&mut self.state, next));
                self.revision += 1;
                true
            }
            None => false,
        }
    }

    /// Topmost item under `p`. Effects sit below drawings, so drawings win.
    pub fn hit(&self, p: Pt, tol: f32, text_size: &dyn Fn(&Item) -> Option<(f32, f32)>) -> Option<u64> {
        let found = |effects: bool| self.state.items.iter().rev().find(|i| i.shape.is_effect() == effects && i.hit(p, tol, text_size(i))).map(|i| i.id);
        found(false).or_else(|| found(true))
    }

    /// The topmost item for which `pred` holds that `p` hits.
    pub fn hit_where(&self, p: Pt, tol: f32, text_size: &dyn Fn(&Item) -> Option<(f32, f32)>, pred: impl Fn(&Item) -> bool) -> Option<u64> {
        self.state.items.iter().rev().find(|i| pred(i) && i.hit(p, tol, text_size(i))).map(|i| i.id)
    }

    /// The number the next step marker should carry.
    pub fn next_step(&self) -> u32 {
        self.state.items.iter().filter_map(|i| if let Shape::Step { number, .. } = i.shape { Some(number) } else { None }).max().unwrap_or(0) + 1
    }
}

// ---------------------------------------------------------------------------------
// Pixel effects
// ---------------------------------------------------------------------------------

/// Integer pixel rectangle covered by two corner points, clipped to the image.
pub fn pixel_rect(a: Pt, b: Pt, width: u32, height: u32) -> Option<Rect> {
    let (mn, mx) = norm(a, b);
    Rect::from_ltrb(mn.x.floor() as i32, mn.y.floor() as i32, mx.x.ceil() as i32, mx.y.ceil() as i32).intersect(&Rect::new(0, 0, width as i32, height as i32))
}

/// Mosaic: each `block` x `block` cell becomes its average colour.
pub fn pixelate(base: &Bitmap, rect: Rect, block: u32) -> Bitmap {
    let Some(rect) = rect.intersect(&base.bounds()) else { return Bitmap::new(0, 0) };
    let block = block.max(2) as i32;
    let mut out = base.crop(rect);
    let (w, h) = (rect.w, rect.h);
    let mut y = 0;
    while y < h {
        let mut x = 0;
        let bh = block.min(h - y);
        while x < w {
            let bw = block.min(w - x);
            let mut acc = [0u32; 3];
            for yy in y..y + bh {
                let row = out.row(yy as u32);
                for xx in x..x + bw {
                    let i = xx as usize * 4;
                    acc[0] += row[i] as u32;
                    acc[1] += row[i + 1] as u32;
                    acc[2] += row[i + 2] as u32;
                }
            }
            let n = (bw * bh) as u32;
            let px = [(acc[0] / n) as u8, (acc[1] / n) as u8, (acc[2] / n) as u8, 255];
            for yy in y..y + bh {
                let row = out.row_mut(yy as u32);
                for xx in x..x + bw {
                    row[xx as usize * 4..xx as usize * 4 + 4].copy_from_slice(&px);
                }
            }
            x += block;
        }
        y += block;
    }
    out
}

/// ShareX's Pixelate (PixelateAnnotation): the whole image shrunk to (W / n, H / n) with
/// bilinear sampling, then grown back with nearest neighbour, so the cells start at the
/// image's top-left and do not move with the box. The part in `rect`.
pub fn pixelate_cells(base: &Bitmap, rect: Rect, n: u32) -> Bitmap {
    let Some(rect) = rect.intersect(&base.bounds()) else { return Bitmap::new(0, 0) };
    let (w, h) = (base.width(), base.height());
    let n = n.max(1);
    let (sw, sh) = ((w / n).max(1), (h / n).max(1));
    let (fx, fy) = (w as f32 / sw as f32, h as f32 / sh as f32);
    // One small-image pixel, sampled bilinearly at its centre.
    let sample = |i: u32, j: u32| -> [u8; 4] {
        let (u, v) = ((i as f32 + 0.5) * fx - 0.5, (j as f32 + 0.5) * fy - 0.5);
        let (x0, y0) = (u.floor().clamp(0.0, (w - 1) as f32) as u32, v.floor().clamp(0.0, (h - 1) as f32) as u32);
        let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
        let (tx, ty) = ((u - u.floor()).clamp(0.0, 1.0), (v - v.floor()).clamp(0.0, 1.0));
        let (p00, p10, p01, p11) = (base.pixel(x0, y0), base.pixel(x1, y0), base.pixel(x0, y1), base.pixel(x1, y1));
        std::array::from_fn(|c| {
            let top = p00[c] as f32 * (1.0 - tx) + p10[c] as f32 * tx;
            let bottom = p01[c] as f32 * (1.0 - tx) + p11[c] as f32 * tx;
            (top * (1.0 - ty) + bottom * ty).round() as u8
        })
    };
    // Nearest neighbour back up, sampling at pixel centres (as Skia does).
    let cell = |p: u32, small: u32, big: u32| (((2 * p as u64 + 1) * small as u64) / (2 * big as u64)) as u32;
    let cols: Vec<u32> = (0..rect.w as u32).map(|x| cell(rect.x as u32 + x, sw, w)).collect();
    let mut out = Bitmap::new(rect.w as u32, rect.h as u32);
    let mut row_j = u32::MAX;
    let mut row: Vec<[u8; 4]> = Vec::new();
    for y in 0..rect.h as u32 {
        let j = cell(rect.y as u32 + y, sh, h);
        if j != row_j {
            // The cells of this row, sampled once.
            row_j = j;
            let (first, last) = (cols[0], *cols.last().unwrap_or(&cols[0]));
            row = (first..=last).map(|i| sample(i, j)).collect();
        }
        for (x, i) in cols.iter().enumerate() {
            out.set_pixel(x as u32, y, row[(i - cols[0]) as usize]);
        }
    }
    out
}

/// A Gaussian blur of standard deviation `sigma` (ShareX's Blur strength), made from three
/// box passes.
pub fn blur_sigma(base: &Bitmap, rect: Rect, sigma: f32) -> Bitmap {
    let r = (((4.0 * sigma * sigma + 1.0).sqrt() - 1.0) / 2.0).round().max(1.0) as u32;
    blur(base, rect, r)
}

fn box_blur_pass(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize, horizontal: bool) {
    let (outer, inner) = if horizontal { (h, w) } else { (w, h) };
    let idx = |o: usize, i: usize| if horizontal { (o * w + i) * 4 } else { (i * w + o) * 4 };
    let window = (2 * r + 1) as u32;
    for o in 0..outer {
        let mut acc = [0u32; 3];
        // Edges repeat the border pixel, so the blur does not darken towards the rim.
        for k in 0..window as usize {
            let i = (k as isize - r as isize).clamp(0, inner as isize - 1) as usize;
            let s = idx(o, i);
            acc[0] += src[s] as u32;
            acc[1] += src[s + 1] as u32;
            acc[2] += src[s + 2] as u32;
        }
        for i in 0..inner {
            let d = idx(o, i);
            dst[d] = (acc[0] / window) as u8;
            dst[d + 1] = (acc[1] / window) as u8;
            dst[d + 2] = (acc[2] / window) as u8;
            dst[d + 3] = 255;
            let add = idx(o, (i + r + 1).min(inner - 1));
            let sub = idx(o, (i as isize - r as isize).max(0) as usize);
            for c in 0..3 {
                acc[c] = acc[c] + src[add + c] as u32 - src[sub + c] as u32;
            }
        }
    }
}

/// Gaussian-like blur (three box passes) of `rect`. Pixels just outside the rectangle
/// take part in the blur, so the result has no hard seam of unblurred colour inside it.
pub fn blur(base: &Bitmap, rect: Rect, radius: u32) -> Bitmap {
    let Some(rect) = rect.intersect(&base.bounds()) else { return Bitmap::new(0, 0) };
    let r = radius.max(1) as i32;
    let pad = r * 3;
    let padded = rect.inflate(pad).intersect(&base.bounds()).unwrap_or(rect);
    let work = base.crop(padded);
    let (w, h) = (work.width() as usize, work.height() as usize);
    let mut a = work.into_bgra();
    let mut b = vec![0u8; a.len()];
    for _ in 0..3 {
        box_blur_pass(&a, &mut b, w, h, r as usize, true);
        box_blur_pass(&b, &mut a, w, h, r as usize, false);
    }
    Bitmap::from_bgra(w as u32, h as u32, a).map(|bmp| bmp.crop(rect.translate(-padded.x, -padded.y))).unwrap_or_else(|| Bitmap::new(0, 0))
}

/// Highlighter: multiplies each pixel by the colour, like ink on paper. White becomes
/// the colour, black stays black, so highlighted text remains fully legible.
pub fn highlight(base: &Bitmap, rect: Rect, rgb: [u8; 3]) -> Bitmap {
    let Some(rect) = rect.intersect(&base.bounds()) else { return Bitmap::new(0, 0) };
    let mut out = base.crop(rect);
    let mul = [rgb[2] as u32, rgb[1] as u32, rgb[0] as u32];
    for px in out.bgra_mut().chunks_exact_mut(4) {
        for c in 0..3 {
            px[c] = ((px[c] as u32 * mul[c] + 127) / 255) as u8;
        }
    }
    out
}

/// MagnifyAnnotation.cs:67-175: the middle `1/zoom` of the box drawn over the whole box.
pub fn magnify(base: &Bitmap, rect: Rect, zoom: f32) -> Bitmap {
    let zoom = zoom.max(1.0);
    let (w, h) = (rect.w.max(1) as u32, rect.h.max(1) as u32);
    let mut out = Bitmap::new(w, h);
    let sw = rect.w as f32 / zoom;
    let sh = rect.h as f32 / zoom;
    let sx0 = rect.x as f32 + (rect.w as f32 - sw) / 2.0;
    let sy0 = rect.y as f32 + (rect.h as f32 - sh) / 2.0;
    let (bw, bh) = (base.width() as i32, base.height() as i32);
    let src = base.bgra();
    let px = |x: i32, y: i32| -> [f32; 4] {
        let i = ((y.clamp(0, bh - 1) * bw + x.clamp(0, bw - 1)) * 4) as usize;
        [src[i] as f32, src[i + 1] as f32, src[i + 2] as f32, src[i + 3] as f32]
    };
    let dst = out.bgra_mut();
    for y in 0..h {
        for x in 0..w {
            // Bilinear from the source rectangle, centre-aligned samples.
            let fx = sx0 + (x as f32 + 0.5) / zoom - 0.5;
            let fy = sy0 + (y as f32 + 0.5) / zoom - 0.5;
            let (x0, y0) = (fx.floor() as i32, fy.floor() as i32);
            let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
            let (a, b, c, d) = (px(x0, y0), px(x0 + 1, y0), px(x0, y0 + 1), px(x0 + 1, y0 + 1));
            let i = ((y * w + x) * 4) as usize;
            for k in 0..4 {
                let top = a[k] + (b[k] - a[k]) * tx;
                let bot = c[k] + (d[k] - c[k]) * tx;
                dst[i + k] = (top + (bot - top) * ty).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    out
}

/// SmartEraserAnnotation.cs:67-125: when the left and right edge columns match, the left
/// column stretched across; else when the top and bottom rows match, the top row stretched
/// down; else the colour at `sample` (opaque).
pub fn smart_erase(base: &Bitmap, rect: Rect, sample: Pt) -> Bitmap {
    let (w, h) = (rect.w.max(1) as u32, rect.h.max(1) as u32);
    let (bw, bh) = (base.width() as i32, base.height() as i32);
    let src = base.bgra();
    let at = |x: i32, y: i32| -> [u8; 4] {
        let i = ((y.clamp(0, bh - 1) * bw + x.clamp(0, bw - 1)) * 4) as usize;
        [src[i], src[i + 1], src[i + 2], src[i + 3]]
    };
    let (l, t) = (rect.x, rect.y);
    let (r, b) = (rect.x + rect.w - 1, rect.y + rect.h - 1);
    let cols_match = (t..=b).all(|y| at(l, y) == at(r, y));
    let rows_match = !cols_match && (l..=r).all(|x| at(x, t) == at(x, b));
    let (sx, sy) = (sample.x.round() as i32, sample.y.round() as i32);
    let mut colour = if sx >= 0 && sy >= 0 && sx < bw && sy < bh { at(sx, sy) } else { at(0, 0) };
    colour[3] = 255;
    let mut out = Bitmap::new(w, h);
    let dst = out.bgra_mut();
    for y in 0..h as i32 {
        for x in 0..w as i32 {
            let c = if cols_match { at(l, t + y) } else if rows_match { at(l + x, t) } else { colour };
            let i = ((y as u32 * w + x as u32) * 4) as usize;
            dst[i..i + 4].copy_from_slice(&c);
        }
    }
    out
}

/// Block size and blur radius scale with the region, so a small box over one word and
/// a large box over a paragraph both end up unreadable.
pub fn effect_strength(rect: Rect) -> u32 {
    ((rect.w.min(rect.h) as f32 / 9.0).round() as u32).clamp(6, 28)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(poly: &[Pt]) -> f32 {
        (0..poly.len()).map(|i| {
            let (p, q) = (poly[i], poly[(i + 1) % poly.len()]);
            p.x * q.y - q.x * p.y
        }).sum::<f32>().abs() / 2.0
    }

    #[test]
    fn balloon_tail_and_outline_as_sharex() {
        let (a, b) = (Pt::new(100.0, 100.0), Pt::new(300.0, 200.0));
        let tip = balloon_tip(a, b, None);
        assert_eq!(tip, Pt::new(200.0, 230.0), "30 below the bottom middle");
        let (mn, mx) = balloon_body(a, b);
        let [b1, t, b2] = balloon_tail(mn, mx, tip).unwrap();
        assert_eq!(t, tip);
        // Tail width min(0.3 * 150, 100) = 45 at the centre, narrowing to the tip: 45 x 30/80
        // where it leaves the bottom edge.
        assert!((b1.y - 200.0).abs() < 1e-3 && (b2.y - 200.0).abs() < 1e-3);
        assert!(((b1.x - b2.x).abs() - 16.875).abs() < 1e-3);
        assert!(balloon_tail(mn, mx, Pt::new(150.0, 150.0)).is_none(), "a tip inside draws no tail");
        let body = rounded_rect_points(mn, mx, 4.0);
        let (outline, star) = balloon_outline(mn, mx, 4.0, Some([b1, t, b2]));
        assert!(outline.contains(&tip));
        // The union is the body plus the tail triangle below it (16.875 x 30 / 2).
        assert!((area(&outline) - (area(&body) + 253.125)).abs() < 1.0, "{} vs {}", area(&outline), area(&body) + 253.125);
        // The fan from the star point covers the outline exactly once.
        let fan: f32 = (0..outline.len()).map(|i| area(&[star, outline[i], outline[(i + 1) % outline.len()]])).sum();
        assert!((fan - area(&outline)).abs() < 1.0);
        // A tail out of a corner, across two edges, with a big radius.
        let corner = Pt::new(360.0, 260.0);
        let tri = balloon_tail(mn, mx, corner).unwrap();
        let (outline, star) = balloon_outline(mn, mx, 30.0, Some(tri));
        let body = rounded_rect_points(mn, mx, 30.0);
        assert!(area(&outline) > area(&body) + 100.0);
        let fan: f32 = (0..outline.len()).map(|i| area(&[star, outline[i], outline[(i + 1) % outline.len()]])).sum();
        assert!((fan - area(&outline)).abs() < 1.0, "{fan} vs {}", area(&outline));
        let item = Item { id: 1, shape: Shape::Balloon { a, b, tail: None, placed: false, text: String::new() }, style: Style::default() };
        assert!(item.hit(Pt::new(200.0, 225.0), 0.0, None), "on the tail");
        assert!(!item.hit(Pt::new(120.0, 228.0), 0.0, None));
        assert_eq!(item.bounds(None).1.y, 232.0, "the tip, grown by half the stroke");
    }

    #[test]
    fn pixelate_cells_start_at_the_image_corner() {
        let mut b = Bitmap::filled(100, 60, [0, 0, 0, 255]);
        for y in 0..60 {
            for x in 0..100 {
                b.set_pixel(x, y, [(x * 2) as u8, 0, 0, 255]);
            }
        }
        // Cells of 20: columns 0-19, 20-39, ...; the box's own position does not shift them.
        let p = pixelate_cells(&b, Rect::new(15, 10, 30, 20), 20);
        assert_eq!(p.pixel(0, 0), p.pixel(4, 0), "15..19 are one cell");
        assert_ne!(p.pixel(4, 0), p.pixel(5, 0), "20 starts the next");
        assert_eq!(p.pixel(5, 0), p.pixel(24, 0));
        assert_eq!((p.width(), p.height()), (30, 20));
    }

    #[test]
    fn bundled_cursor_files_decode() {
        let east = mono_cur(include_bytes!("../../lawyerx/res/cursors/east.cur")).unwrap();
        assert_eq!((east.width(), east.height()), (32, 32));
        let px: Vec<[u8; 4]> = (0..32).flat_map(|y| (0..32).map(move |x| (x, y))).map(|(x, y)| east.pixel(x, y)).collect();
        assert!(px.iter().any(|p| p[3] == 0), "has transparent pixels");
        assert!(px.iter().any(|p| p[3] == 255 && p[0] < 40), "has black pixels");
        assert!(px.iter().any(|p| p[3] == 255 && p[0] > 215), "has white pixels");
        assert!(mono_cur(b"not a cursor").is_none());
        assert_eq!(CURSOR_TYPES[DEFAULT_CURSOR as usize].0, "Default");
    }

    fn style() -> Style {
        Style::default()
    }

    #[test]
    fn undo_redo_restores_items_and_crop() {
        let mut d = Document::new(100, 100);
        d.checkpoint();
        let a = d.add(Shape::Line { from: Pt::new(0.0, 0.0), to: Pt::new(10.0, 10.0) }, style());
        d.checkpoint();
        d.set_crop(Some(Rect::new(10, 10, 50, 50)));
        d.checkpoint();
        d.remove(a);
        assert!(d.items().is_empty());
        assert!(d.undo());
        assert_eq!(d.items().len(), 1);
        assert_eq!(d.crop(), Some(Rect::new(10, 10, 50, 50)));
        assert!(d.undo());
        assert_eq!(d.crop(), None);
        assert!(d.undo());
        assert!(d.items().is_empty());
        assert!(!d.undo());
        assert!(d.redo() && d.redo() && d.redo());
        assert!(d.items().is_empty());
        assert!(!d.redo());
    }

    #[test]
    fn new_action_clears_redo() {
        let mut d = Document::new(10, 10);
        d.checkpoint();
        d.add(Shape::Step { at: Pt::new(1.0, 1.0), number: 1 }, style());
        d.undo();
        assert!(d.can_redo());
        d.checkpoint();
        d.add(Shape::Step { at: Pt::new(2.0, 2.0), number: 1 }, style());
        assert!(!d.can_redo());
    }

    #[test]
    fn a_rectangle_is_hit_anywhere_inside_as_in_sharex() {
        let item = Item { id: 1, shape: Shape::Rect { a: Pt::new(10.0, 10.0), b: Pt::new(110.0, 110.0) }, style: style() };
        assert!(item.hit(Pt::new(10.0, 60.0), 3.0, None));
        assert!(item.hit(Pt::new(60.0, 60.0), 3.0, None), "inside counts, even with no fill");
        assert!(!item.hit(Pt::new(120.0, 60.0), 3.0, None));
    }

    #[test]
    fn drawings_win_over_effects_when_overlapping() {
        let mut d = Document::new(200, 200);
        let line = d.add(Shape::Line { from: Pt::new(0.0, 50.0), to: Pt::new(200.0, 50.0) }, style());
        let blur = d.add(Shape::Blur { a: Pt::new(0.0, 0.0), b: Pt::new(200.0, 200.0) }, style());
        assert_eq!(d.hit(Pt::new(100.0, 50.0), 3.0, &|_| None), Some(line));
        assert_eq!(d.hit(Pt::new(100.0, 150.0), 3.0, &|_| None), Some(blur));
    }

    #[test]
    fn step_numbers_continue() {
        let mut d = Document::new(10, 10);
        assert_eq!(d.next_step(), 1);
        d.add(Shape::Step { at: Pt::default(), number: 1 }, style());
        d.add(Shape::Step { at: Pt::default(), number: 2 }, style());
        assert_eq!(d.next_step(), 3);
    }

    #[test]
    fn output_rect_respects_crop_and_bounds() {
        let mut d = Document::new(100, 80);
        assert_eq!(d.output_rect(), Rect::new(0, 0, 100, 80));
        d.set_crop(Some(Rect::new(50, 40, 200, 200)));
        assert_eq!(d.output_rect(), Rect::new(50, 40, 50, 40));
    }

    fn checker(w: u32, h: u32) -> Bitmap {
        let mut b = Bitmap::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let v = if (x + y) % 2 == 0 { 255 } else { 0 };
                b.set_pixel(x, y, [v, v, v, 255]);
            }
        }
        b
    }

    #[test]
    fn pixelate_flattens_blocks() {
        let p = pixelate(&checker(64, 64), Rect::new(8, 8, 32, 32), 8);
        assert_eq!((p.width(), p.height()), (32, 32));
        let first = p.pixel(0, 0);
        assert!(first[0] > 100 && first[0] < 155, "block should be the average grey, got {first:?}");
        assert_eq!(p.pixel(7, 7), first);
    }

    #[test]
    fn blur_removes_fine_detail() {
        let b = blur(&checker(64, 64), Rect::new(16, 16, 32, 32), 4);
        assert_eq!((b.width(), b.height()), (32, 32));
        for (x, y) in [(0, 0), (10, 10), (31, 31)] {
            let v = b.pixel(x, y)[0];
            assert!((100..=155).contains(&v), "expected mid grey at {x},{y}, got {v}");
        }
    }

    #[test]
    fn highlight_keeps_black_and_tints_white() {
        let mut base = Bitmap::filled(4, 1, [255, 255, 255, 255]);
        base.set_pixel(0, 0, [0, 0, 0, 255]);
        let h = highlight(&base, base.bounds(), [255, 230, 0]);
        assert_eq!(h.pixel(0, 0), [0, 0, 0, 255]);
        assert_eq!(h.pixel(1, 0), [0, 230, 255, 255]);
    }

    #[test]
    fn effects_clip_to_the_image() {
        let base = checker(20, 20);
        assert_eq!(pixelate(&base, Rect::new(15, 15, 50, 50), 4).width(), 5);
        assert_eq!(blur(&base, Rect::new(-10, -10, 15, 15), 3).width(), 5);
        assert_eq!(highlight(&base, Rect::new(100, 100, 5, 5), [1, 2, 3]).width(), 0);
    }

    #[test]
    fn arrow_polygon_points_at_the_target() {
        let poly = arrow_polygon(Pt::new(0.0, 0.0), Pt::new(100.0, 0.0), 4.0);
        assert_eq!(poly.len(), 7);
        assert_eq!(poly[3], Pt::new(100.0, 0.0));
        assert!(arrow_polygon(Pt::new(5.0, 5.0), Pt::new(5.0, 5.0), 4.0).is_empty());
    }

    #[test]
    fn magnify_and_smart_eraser_as_sharex() {
        // A 4 x 4 image: left half black, right half white.
        let mut b = Bitmap::filled(4, 4, [255, 255, 255, 255]);
        for y in 0..4 {
            for x in 0..2 {
                b.set_pixel(x, y, [0, 0, 0, 255]);
            }
        }
        let m = magnify(&b, Rect::new(0, 0, 4, 4), 2.0);
        assert_eq!((m.width(), m.height()), (4, 4));
        // The middle half (columns 1..3) fills the box: the outer columns keep their colours.
        assert_eq!(&m.bgra()[0..4], &[0, 0, 0, 255]);
        assert_eq!(&m.bgra()[12..16], &[255, 255, 255, 255]);
        // Top and bottom rows match: the top row is stretched down.
        let e = smart_erase(&b, Rect::new(0, 0, 4, 4), Pt::new(3.0, 3.0));
        assert_eq!(&e.bgra()[(3 * 4) * 4..(3 * 4) * 4 + 4], &[0, 0, 0, 255]);
        assert_eq!(&e.bgra()[(3 * 4 + 3) * 4..(3 * 4 + 3) * 4 + 4], &[255, 255, 255, 255]);
        // Nothing matches: the sampled colour.
        let mut c = b.clone();
        c.set_pixel(0, 0, [9, 9, 9, 255]);
        c.set_pixel(3, 3, [7, 7, 7, 255]);
        let f = smart_erase(&c, Rect::new(0, 0, 4, 4), Pt::new(3.0, 3.0));
        assert_eq!(&f.bgra()[0..4], &[7, 7, 7, 255]);
    }

    #[test]
    fn cut_out_as_sharex() {
        // Mostly sideways: columns 10..40 of a 100 x 50 image.
        assert_eq!(cut_out_strip(Pt::new(10.0, 20.0), Pt::new(40.0, 30.0), 100, 50), Some((true, 10, 30)));
        // Mostly down: rows.
        assert_eq!(cut_out_strip(Pt::new(10.0, 5.0), Pt::new(12.0, 30.0), 100, 50), Some((false, 5, 25)));
        // Too small, or the whole image.
        assert_eq!(cut_out_strip(Pt::new(10.0, 5.0), Pt::new(20.0, 15.0), 100, 50), None);
        assert_eq!(cut_out_strip(Pt::new(0.0, 5.0), Pt::new(100.0, 6.0), 100, 50), None);
        assert_eq!((cut_map(5.0, 10, 30), cut_map(20.0, 10, 30), cut_map(60.0, 10, 30)), (5.0, 10.0, 30.0));
        let mut b = Bitmap::filled(6, 2, [0, 0, 0, 255]);
        b.set_pixel(4, 0, [9, 9, 9, 255]);
        let c = cut_strip(&b, true, 1, 2);
        assert_eq!((c.width(), c.height()), (4, 2));
        assert_eq!(c.pixel(2, 0), [9, 9, 9, 255]);
        let r = cut_strip(&b, false, 0, 1);
        assert_eq!((r.width(), r.height()), (6, 1));
    }
}

