//! ShareX's effects as data: the 51 effect kinds, the properties each has (its schema: name,
//! type, default, setter clamp, tooltip, whether it is in pixels), and the values an effect
//! holds. The schema drives the JSON, the options panel and the preview's scaling.
//! Spec: docs/port/image-effects-spec.md §3-§5.

use serde_json::{Map, Value};

/// A colour as System.Drawing keeps it. `name` is the known colour name it was read as (Json.NET
/// writes a named colour by name), dropped once the colour is changed.
#[derive(Clone, Debug, PartialEq)]
pub struct Color {
    pub a: u8,
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub name: Option<String>,
}

impl Color {
    pub const fn argb(a: u8, r: u8, g: u8, b: u8) -> Self {
        Color { a, r, g, b, name: None }
    }

    pub fn named(name: &str) -> Self {
        super::names::by_name(name).unwrap_or_else(|| Color::argb(255, 0, 0, 0))
    }

    /// Straight BGRA.
    pub fn bgra(&self) -> [u8; 4] {
        [self.b, self.g, self.r, self.a]
    }

    /// `#RRGGBB`, or `#AARRGGBB` when not opaque (the options panel's colour button).
    pub fn hex(&self) -> String {
        if self.a == 255 {
            format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
        } else {
            format!("#{:02X}{:02X}{:02X}{:02X}", self.a, self.r, self.g, self.b)
        }
    }
}

/// ImageFont: family, size, unit and style flags (Bold 1, Italic 2, Underline 4, Strikeout 8).
#[derive(Clone, Debug, PartialEq)]
pub struct Font {
    pub name: String,
    pub size: f32,
    pub unit: FontUnit,
    pub style: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontUnit {
    World,
    Display,
    Pixel,
    Point,
    Inch,
    Document,
    Millimeter,
}

impl FontUnit {
    pub const ALL: [FontUnit; 7] = [FontUnit::World, FontUnit::Display, FontUnit::Pixel, FontUnit::Point, FontUnit::Inch, FontUnit::Document, FontUnit::Millimeter];

    pub fn suffix(self) -> &'static str {
        match self {
            FontUnit::World => "world",
            FontUnit::Display => "display",
            FontUnit::Pixel => "px",
            FontUnit::Inch => "in",
            FontUnit::Document => "doc",
            FontUnit::Millimeter => "mm",
            FontUnit::Point => "pt",
        }
    }
}

pub const BOLD: u8 = 1;
pub const ITALIC: u8 = 2;
pub const UNDERLINE: u8 = 4;
pub const STRIKEOUT: u8 = 8;

impl Font {
    /// ImageFont.PixelSize (`ImageFont.cs:48-56`).
    pub fn pixel_size(&self) -> f32 {
        match self.unit {
            FontUnit::Point => self.size * 96.0 / 72.0,
            FontUnit::Inch => self.size * 96.0,
            FontUnit::Document => self.size * 96.0 / 300.0,
            FontUnit::Millimeter => self.size * 96.0 / 25.4,
            _ => self.size,
        }
    }

    /// ImageFontConverter's text: `Arial, 11.25pt[, style=Bold, Italic]`.
    pub fn text(&self) -> String {
        let mut s = format!("{}, {}{}", self.name, num_text(self.size as f64, true), self.unit.suffix());
        if self.style != 0 {
            s.push_str(", style=");
            s.push_str(&flags_text(&FONT_STYLE, self.style as u32));
        }
        s
    }

    /// ImageFontConverter.ConvertFrom (`ImageFont.cs:83-100`).
    pub fn parse(text: &str) -> Option<Font> {
        let pieces: Vec<&str> = text.split(',').collect();
        let name = pieces.first()?.trim().to_string();
        let mut size_text = pieces.get(1).map(|s| s.trim()).unwrap_or("8.25pt").to_string();
        let mut unit = FontUnit::Point;
        for u in FontUnit::ALL {
            let suffix = u.suffix();
            let cut = size_text.len().wrapping_sub(suffix.len());
            if size_text.len() >= suffix.len() && size_text.is_char_boundary(cut) && size_text[cut..].eq_ignore_ascii_case(suffix) {
                unit = u;
                size_text = size_text[..size_text.len() - suffix.len()].trim_end().to_string();
                break;
            }
        }
        let size: f32 = size_text.parse().ok()?;
        let mut style = 0u8;
        if pieces.len() > 2 {
            let rest = pieces[2..].join(",").replace("style=", "");
            style = parse_flags(&FONT_STYLE, rest.trim()).unwrap_or(0) as u8;
        }
        Some(Font { name, size, unit, style })
    }
}

/// GradientInfo: a direction (ImageGradientMode) and colour stops at 0..100.
#[derive(Clone, Debug, PartialEq)]
pub struct Gradient {
    pub mode: u32,
    pub stops: Vec<(Color, f32)>,
}

impl Gradient {
    pub fn is_valid(&self) -> bool {
        !self.stops.is_empty()
    }

    pub fn is_visible(&self) -> bool {
        self.stops.iter().any(|(c, _)| c.a > 0)
    }

    /// GradientInfo.Sort: stable, by location.
    pub fn sort(&mut self) {
        self.stops.sort_by(|a, b| a.1.total_cmp(&b.1));
    }
}

/// One enum type: its values as (JSON name, label, number), in `Enum.GetValues` order.
pub struct EnumDef {
    pub items: &'static [(&'static str, &'static str, u32)],
}

impl EnumDef {
    pub fn index_of(&self, v: u32) -> Option<usize> {
        self.items.iter().position(|i| i.2 == v)
    }

    pub fn name_of(&self, v: u32) -> &'static str {
        self.items.iter().find(|i| i.2 == v).map(|i| i.0).unwrap_or("")
    }

    /// Json.NET's text for a value: its name, or the number when it has none.
    pub fn text_of(&self, v: u32) -> String {
        match self.items.iter().find(|i| i.2 == v) {
            Some(i) => i.0.to_string(),
            None => v.to_string(),
        }
    }

    pub fn label_of(&self, v: u32) -> &'static str {
        self.items.iter().find(|i| i.2 == v).map(|i| i.1).unwrap_or("")
    }

    pub fn parse(&self, s: &str) -> Option<u32> {
        let s = s.trim();
        self.items.iter().find(|i| i.0.eq_ignore_ascii_case(s)).map(|i| i.2).or_else(|| s.parse().ok())
    }
}

/// Flags as .NET's Enum.ToString writes them: set bits by ascending value, ", " between.
pub fn flags_text(def: &EnumDef, v: u32) -> String {
    if v == 0 {
        return def.items.iter().find(|i| i.2 == 0).map(|i| i.0.to_string()).unwrap_or_else(|| "0".into());
    }
    let known = def.items.iter().fold(0, |a, i| a | i.2);
    if v & !known != 0 {
        return v.to_string();
    }
    let mut out: Vec<&str> = Vec::new();
    let mut items: Vec<_> = def.items.iter().filter(|i| i.2 != 0 && i.2.is_power_of_two()).collect();
    items.sort_by_key(|i| i.2);
    for i in items {
        if v & i.2 != 0 {
            out.push(i.0);
        }
    }
    out.join(", ")
}

pub fn parse_flags(def: &EnumDef, s: &str) -> Option<u32> {
    if let Ok(n) = s.trim().parse::<u32>() {
        return Some(n);
    }
    let mut v = 0;
    for part in s.split(',') {
        v |= def.parse(part)?;
    }
    Some(v)
}

/// A number as Json.NET writes it: floats keep a `.0`; .NET's shortest round trip for floats.
pub fn num_text(v: f64, float32: bool) -> String {
    if float32 {
        format!("{}", v as f32)
    } else {
        format!("{v}")
    }
}

pub static ALIGN: EnumDef = EnumDef {
    items: &[
        ("TopLeft", "Top left", 1),
        ("TopCenter", "Top center", 2),
        ("TopRight", "Top right", 4),
        ("MiddleLeft", "Middle left", 16),
        ("MiddleCenter", "Middle center", 32),
        ("MiddleRight", "Middle right", 64),
        ("BottomLeft", "Bottom left", 256),
        ("BottomCenter", "Bottom center", 512),
        ("BottomRight", "Bottom right", 1024),
    ],
};
pub static SIDES: EnumDef = EnumDef { items: &[("None", "None", 0), ("Top", "Top", 1), ("Bottom", "Bottom", 2), ("Left", "Left", 4), ("Right", "Right", 8)] };
pub static DASH: EnumDef = EnumDef {
    items: &[("Solid", "Solid", 0), ("Dash", "Dash", 1), ("Dot", "Dot", 2), ("DashDot", "Dash dot", 3), ("DashDotDot", "Dash dot dot", 4), ("Custom", "Custom", 5)],
};
pub static GRADIENT_MODE: EnumDef = EnumDef {
    items: &[("Horizontal", "Horizontal", 0), ("Vertical", "Vertical", 1), ("ForwardDiagonal", "Forward diagonal", 2), ("BackwardDiagonal", "Backward diagonal", 3)],
};
pub static BORDER_TYPE: EnumDef = EnumDef { items: &[("Outside", "Outside", 0), ("Inside", "Inside", 1)] };
pub static MARGIN_MODE: EnumDef = EnumDef { items: &[("AbsoluteSize", "Absolute size", 0), ("PercentageOfCanvas", "Percentage of canvas", 1)] };
pub static FP_METHOD: EnumDef = EnumDef { items: &[("Grow", "Grow", 0), ("Crop", "Crop", 1)] };
pub static RESIZE_MODE: EnumDef = EnumDef {
    items: &[
        ("ResizeAll", "Resizes all images to the specified size.", 0),
        ("ResizeIfBigger", "Only resize image if it is bigger than specified size.", 1),
        ("ResizeIfSmaller", "Only resize image if it is smaller than specified size.", 2),
    ],
};
pub static SIZE_MODE: EnumDef = EnumDef {
    items: &[("DontResize", "Dont resize", 0), ("AbsoluteSize", "Absolute size", 1), ("PercentageOfWatermark", "Percentage of watermark", 2), ("PercentageOfCanvas", "Percentage of canvas", 3)],
};
pub static ROTATE_FLIP: EnumDef = EnumDef {
    items: &[
        ("None", "None", 0),
        ("Rotate90", "Rotate 90", 1),
        ("Rotate180", "Rotate 180", 2),
        ("Rotate270", "Rotate 270", 3),
        ("FlipX", "Flip x", 4),
        ("Rotate90FlipX", "Rotate 90 flip x", 5),
        ("FlipY", "Flip y", 6),
        ("Rotate90FlipY", "Rotate 90 flip y", 7),
    ],
};
pub static INTERPOLATION: EnumDef = EnumDef {
    items: &[
        ("HighQualityBicubic", "High quality bicubic", 0),
        ("Bicubic", "Bicubic", 1),
        ("HighQualityBilinear", "High quality bilinear", 2),
        ("Bilinear", "Bilinear", 3),
        ("NearestNeighbor", "Nearest neighbor", 4),
    ],
};
pub static COMPOSITING: EnumDef = EnumDef { items: &[("SourceOver", "Source over", 0), ("SourceCopy", "Source copy", 1)] };
pub static TEXT_RENDERING: EnumDef = EnumDef {
    items: &[
        ("SystemDefault", "System default", 0),
        ("SingleBitPerPixelGridFit", "Single bit per pixel grid fit", 1),
        ("SingleBitPerPixel", "Single bit per pixel", 2),
        ("AntiAliasGridFit", "Anti alias grid fit", 3),
        ("AntiAlias", "Anti alias", 4),
        ("ClearTypeGridFit", "Clear type grid fit", 5),
    ],
};
pub static FONT_STYLE: EnumDef = EnumDef { items: &[("Regular", "Regular", 0), ("Bold", "Bold", 1), ("Italic", "Italic", 2), ("Underline", "Underline", 4), ("Strikeout", "Strikeout", 8)] };

/// A property's type.
#[derive(Clone, Copy)]
pub enum Ty {
    Bool,
    Int,
    /// float (single).
    Float,
    /// double.
    Double,
    Byte,
    Color,
    Point,
    Size,
    Margins,
    Font,
    Text,
    Enum(&'static EnumDef),
    Flags(&'static EnumDef),
    Gradient,
}

impl Ty {
    pub fn is_number(self) -> bool {
        matches!(self, Ty::Int | Ty::Float | Ty::Double | Ty::Byte)
    }

    pub fn is_floating(self) -> bool {
        matches!(self, Ty::Float | Ty::Double)
    }
}

/// The default gradients effects make (`DrawBackground.AddDefaultGradient` and friends).
#[derive(Clone, Copy)]
pub enum GradDef {
    /// Vertical: (68,120,194)@0, (13,58,122)@50, (6,36,78)@50, (23,89,174)@100.
    Blue,
    /// One of three two-stop gradients, picked at random, in this direction.
    Random(u32),
}

#[derive(Clone, Copy)]
pub enum Def {
    Bool(bool),
    Num(f64),
    /// ARGB, and the known colour name it is written as.
    Color(u32, Option<&'static str>),
    Pair(i32, i32),
    Margins(i32, i32, i32, i32),
    Font(&'static str, f32),
    Text(&'static str),
    Enum(u32),
    Gradient(GradDef),
}

/// What a property's setter does with a new value.
#[derive(Clone, Copy, PartialEq)]
pub enum Clamp {
    None,
    Min(f64),
    Range(f64, f64),
    /// Blur.Radius: at least 3, even numbers go up by one.
    OddMin3,
    /// Crop.Margin: a value with a negative side is ignored.
    NonNegative,
}

#[derive(Clone, Copy)]
pub struct Field {
    pub name: &'static str,
    pub ty: Ty,
    pub def: Def,
    pub clamp: Clamp,
    /// Pixel units: scaled with a downscaled preview.
    pub px: bool,
    /// The property description (the label's tooltip).
    pub tip: &'static str,
}

impl Field {
    const fn new(name: &'static str, ty: Ty, def: Def) -> Self {
        Field { name, ty, def, clamp: Clamp::None, px: false, tip: "" }
    }
    const fn px(mut self) -> Self {
        self.px = true;
        self
    }
    const fn clamp(mut self, c: Clamp) -> Self {
        self.clamp = c;
        self
    }
    const fn tip(mut self, t: &'static str) -> Self {
        self.tip = t;
        self
    }

    /// The label: `ImageEffectProperty_<Name>`, which is `Helpers.GetProperName(name)`.
    pub fn label(&self) -> String {
        proper_name(self.name)
    }
}

/// Helpers.GetProperName: a space before each capital or digit run, later words lower case.
pub fn proper_name(name: &str) -> String {
    let mut out = String::new();
    let mut prev: Option<char> = None;
    for c in name.chars() {
        if let Some(p) = prev {
            let split = (c.is_uppercase() && !p.is_uppercase()) || (c.is_ascii_digit() && !p.is_ascii_digit()) || (c.is_alphabetic() && p.is_ascii_digit());
            if split {
                out.push(' ');
                out.extend(c.to_lowercase());
            } else {
                out.push(c);
            }
        } else {
            out.push(c);
        }
        prev = Some(c);
    }
    out
}

macro_rules! kinds {
    ($($k:ident = $class:literal, $label:literal, $cat:ident;)*) => {
        /// The 51 effects, in the Add effect menu's order.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Kind { $($k,)* }
        impl Kind {
            pub const ALL: &'static [Kind] = &[$(Kind::$k,)*];
            /// The class name ("$type": "ShareX.ImageEffectsLib.<class>, ShareX.ImageEffectsLib").
            pub fn class(self) -> &'static str { match self { $(Kind::$k => $class,)* } }
            /// The localized name (`ImageEffect_<class>`).
            pub fn label(self) -> &'static str { match self { $(Kind::$k => $label,)* } }
            pub fn category(self) -> Category { match self { $(Kind::$k => Category::$cat,)* } }
        }
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    Drawings,
    Manipulations,
    Adjustments,
    Filters,
}

impl Category {
    pub const ALL: [Category; 4] = [Category::Drawings, Category::Manipulations, Category::Adjustments, Category::Filters];
    pub fn label(self) -> &'static str {
        match self {
            Category::Drawings => "Drawings",
            Category::Manipulations => "Manipulations",
            Category::Adjustments => "Adjustments",
            Category::Filters => "Filters",
        }
    }
}

kinds! {
    Background = "DrawBackground", "Background", Drawings;
    BackgroundImage = "DrawBackgroundImage", "Background image", Drawings;
    Border = "DrawBorder", "Border", Drawings;
    Checkerboard = "DrawCheckerboard", "Checkerboard", Drawings;
    Image = "DrawImage", "Image", Drawings;
    Particles = "DrawParticles", "Particles", Drawings;
    Text = "DrawTextEx", "Text", Drawings;
    TextWatermark = "DrawText", "Text watermark", Drawings;
    AutoCrop = "AutoCrop", "Auto crop", Manipulations;
    Canvas = "Canvas", "Canvas", Manipulations;
    Crop = "Crop", "Crop", Manipulations;
    Flip = "Flip", "Flip", Manipulations;
    ForceProportions = "ForceProportions", "Force proportions", Manipulations;
    Resize = "Resize", "Resize", Manipulations;
    Rotate = "Rotate", "Rotate", Manipulations;
    RoundedCorners = "RoundedCorners", "Rounded corners", Manipulations;
    Scale = "Scale", "Scale", Manipulations;
    Skew = "Skew", "Skew", Manipulations;
    Alpha = "Alpha", "Alpha", Adjustments;
    BlackWhite = "BlackWhite", "Black & white", Adjustments;
    Brightness = "Brightness", "Brightness", Adjustments;
    ColorMatrix = "MatrixColor", "Color matrix", Adjustments;
    Colorize = "Colorize", "Colorize", Adjustments;
    Contrast = "Contrast", "Contrast", Adjustments;
    Gamma = "Gamma", "Gamma", Adjustments;
    Grayscale = "Grayscale", "Grayscale", Adjustments;
    Hue = "Hue", "Hue", Adjustments;
    Inverse = "Inverse", "Inverse", Adjustments;
    Polaroid = "Polaroid", "Polaroid", Adjustments;
    ReplaceColor = "ReplaceColor", "Replace color", Adjustments;
    Saturation = "Saturation", "Saturation", Adjustments;
    SelectiveColor = "SelectiveColor", "Selective color", Adjustments;
    Sepia = "Sepia", "Sepia", Adjustments;
    Blur = "Blur", "Blur", Filters;
    ColorDepth = "ColorDepth", "Color depth", Filters;
    ConvolutionMatrix = "MatrixConvolution", "Convolution matrix", Filters;
    EdgeDetect = "EdgeDetect", "Edge detect", Filters;
    Emboss = "Emboss", "Emboss", Filters;
    GaussianBlur = "GaussianBlur", "Gaussian blur", Filters;
    Glow = "Glow", "Glow", Filters;
    MeanRemoval = "MeanRemoval", "Mean removal", Filters;
    Outline = "Outline", "Outline", Filters;
    Pixelate = "Pixelate", "Pixelate", Filters;
    Reflection = "Reflection", "Reflection", Filters;
    RgbSplit = "RGBSplit", "RGB split", Filters;
    Shadow = "Shadow", "Shadow", Filters;
    Sharpen = "Sharpen", "Sharpen", Filters;
    Slice = "Slice", "Slice", Filters;
    Smooth = "Smooth", "Smooth", Filters;
    TornEdge = "TornEdge", "Torn edge", Filters;
    WaveEdge = "WaveEdge", "Wave edge", Filters;
}

impl Kind {
    pub fn by_class(class: &str) -> Option<Kind> {
        Kind::ALL.iter().copied().find(|k| k.class() == class)
    }

    /// The JSON `$type`.
    pub fn type_name(self) -> String {
        format!("ShareX.ImageEffectsLib.{}, ShareX.ImageEffectsLib", self.class())
    }

    pub fn fields(self) -> &'static [Field] {
        schema(self)
    }

    /// An icon from `res/modern` for menus and lists (LawyerX's choice; ShareX has none).
    pub fn icon(self) -> &'static str {
        use Kind::*;
        match self {
            Background => "image-effect.paint-bucket",
            BackgroundImage => "image-effect.frame",
            Border => "image-effect.square-dashed",
            Checkerboard => "image-effect.checkerboard",
            Image => "image-effect.sticker",
            Particles => "image-effect.sparkle",
            Text | TextWatermark => "image-effect.text-cursor",
            AutoCrop | Crop => "image-effect.scan-face",
            Canvas => "image-effect.frame",
            Flip => "image-effect.flip-horizontal",
            ForceProportions | Resize | Scale => "image-effect.move-diagonal",
            Rotate => "image-effect.rotate-clockwise",
            RoundedCorners => "image-effect.rounded-corner",
            Skew => "image-effect.rotate3d",
            Alpha => "image-effect.droplet",
            BlackWhite => "photo-editor.adjustment-black-and-white",
            Brightness | Contrast => "photo-editor.adjustment-brightness-contrast",
            ColorMatrix => "photo-editor.adjustment-channel-mixer",
            Colorize => "photo-editor.adjustment-photo-filter",
            Gamma => "photo-editor.adjustment-curves",
            Grayscale => "photo-editor.adjustment-desaturate",
            Hue | Saturation => "photo-editor.adjustment-hue-saturation",
            Inverse => "photo-editor.adjustment-invert",
            Polaroid | Sepia => "photo-editor.adjustment-color-lookup",
            ReplaceColor => "image-effect.replace",
            SelectiveColor => "photo-editor.adjustment-selective-color",
            Blur | GaussianBlur | Smooth => "image-effect.fog",
            ColorDepth => "photo-editor.adjustment-posterize",
            ConvolutionMatrix | MeanRemoval | Sharpen => "image-effect.sigma",
            EdgeDetect | Emboss => "image-effect.contours",
            Glow => "image-effect.soft-glow",
            Outline => "image-effect.shapes",
            Pixelate => "image-effect.checkerboard",
            Reflection => "image-effect.glass",
            RgbSplit => "image-effect.rgb-split",
            Shadow => "image-effect.eclipse",
            Slice => "image-effect.slice",
            TornEdge => "image-effect.torn-edge",
            WaveEdge => "image-effect.waves",
        }
    }
}

const RED: Def = Def::Color(0xFFFF0000, Some("Red"));
const WHITE: Def = Def::Color(0xFFFFFFFF, Some("White"));
const BLACK: Def = Def::Color(0xFF000000, Some("Black"));
const TRANSPARENT: Def = Def::Color(0x00FFFFFF, Some("Transparent"));
const fn rgb(r: u32, g: u32, b: u32) -> Def {
    Def::Color(0xFF000000 | (r << 16) | (g << 8) | b, None)
}
const ALL_SIDES: Def = Def::Enum(15);
const fn f(name: &'static str, ty: Ty, def: Def) -> Field {
    Field::new(name, ty, def)
}
const fn num(v: f64) -> Def {
    Def::Num(v)
}

static MATRIX_COLOR: [Field; 20] = {
    const M: [(&str, f64); 20] = [
        ("Rr", 1.0), ("Rg", 0.0), ("Rb", 0.0), ("Ra", 0.0), ("Ro", 0.0),
        ("Gr", 0.0), ("Gg", 1.0), ("Gb", 0.0), ("Ga", 0.0), ("Go", 0.0),
        ("Br", 0.0), ("Bg", 0.0), ("Bb", 1.0), ("Ba", 0.0), ("Bo", 0.0),
        ("Ar", 0.0), ("Ag", 0.0), ("Ab", 0.0), ("Aa", 1.0), ("Ao", 0.0),
    ];
    let mut out = [Field::new("", Ty::Float, Def::Num(0.0)); 20];
    let mut i = 0;
    while i < 20 {
        out[i] = Field::new(M[i].0, Ty::Float, Def::Num(M[i].1));
        i += 1;
    }
    out[0] = out[0].tip("Red = (Red * Rr) + (Green * Rg) + (Blue * Rb) + (Alpha * Ra) + Ro");
    out
};

fn schema(k: Kind) -> &'static [Field] {
    use Ty::*;
    match k {
        Kind::Background => const { &[f("Color", Color, BLACK), f("UseGradient", Bool, Def::Bool(false)), f("Gradient", Gradient, Def::Gradient(GradDef::Blue))] },
        Kind::BackgroundImage => const { &[f("ImageFilePath", Text, Def::Text("")), f("Center", Bool, Def::Bool(true)), f("Tile", Bool, Def::Bool(false))] },
        Kind::Border => const { &[
            f("Type", Enum(&BORDER_TYPE), Def::Enum(0)),
            f("Size", Int, num(1.0)).clamp(Clamp::Min(1.0)).px(),
            f("DashStyle", Enum(&DASH), Def::Enum(0)),
            f("Color", Color, BLACK),
            f("UseGradient", Bool, Def::Bool(false)),
            f("Gradient", Gradient, Def::Gradient(GradDef::Blue)),
        ] },
        Kind::Checkerboard => const { &[f("Size", Int, num(10.0)).clamp(Clamp::Min(1.0)).px(), f("Color", Color, Def::Color(0xFFD3D3D3, Some("LightGray"))), f("Color2", Color, WHITE)] },
        Kind::Image => const { &[
            f("ImageLocation", Text, Def::Text("")),
            f("Placement", Enum(&ALIGN), Def::Enum(1)),
            f("Offset", Point, Def::Pair(0, 0)).px(),
            f("SizeMode", Enum(&SIZE_MODE), Def::Enum(0)).tip("How the image watermark should be rescaled, if at all."),
            f("Size", Size, Def::Pair(0, 0)).px(),
            f("RotateFlip", Enum(&ROTATE_FLIP), Def::Enum(0)),
            f("Tile", Bool, Def::Bool(false)),
            f("AutoHide", Bool, Def::Bool(false)).tip("If image watermark size bigger than source image then don't draw it."),
            f("InterpolationMode", Enum(&INTERPOLATION), Def::Enum(0)),
            f("CompositingMode", Enum(&COMPOSITING), Def::Enum(0)),
            f("Opacity", Int, num(100.0)).clamp(Clamp::Range(0.0, 100.0)),
        ] },
        Kind::Particles => const { &[
            f("ImageFolder", Text, Def::Text("")),
            f("ImageCount", Int, num(1.0)).clamp(Clamp::Range(1.0, 1000.0)),
            f("Background", Bool, Def::Bool(false)),
            f("RandomSize", Bool, Def::Bool(false)),
            f("RandomSizeMin", Int, num(64.0)).px(),
            f("RandomSizeMax", Int, num(128.0)).px(),
            f("RandomAngle", Bool, Def::Bool(false)),
            f("RandomAngleMin", Int, num(0.0)),
            f("RandomAngleMax", Int, num(360.0)),
            f("RandomOpacity", Bool, Def::Bool(false)),
            f("RandomOpacityMin", Int, num(0.0)),
            f("RandomOpacityMax", Int, num(100.0)),
            f("NoOverlap", Bool, Def::Bool(false)),
            f("NoOverlapOffset", Int, num(0.0)).px(),
            f("EdgeOverlap", Bool, Def::Bool(false)),
        ] },
        Kind::Text => const { &[
            f("Text", Text, Def::Text("Text")),
            f("Placement", Enum(&ALIGN), Def::Enum(1)),
            f("Offset", Point, Def::Pair(0, 0)).px(),
            f("Angle", Int, num(0.0)),
            f("AutoHide", Bool, Def::Bool(false)).tip("If text size bigger than source image then don't draw it."),
            f("Font", Font, Def::Font("Arial", 36.0)).px(),
            f("Color", Color, rgb(235, 235, 235)),
            f("UseGradient", Bool, Def::Bool(false)),
            f("Gradient", Gradient, Def::Gradient(GradDef::Random(0))),
            f("Outline", Bool, Def::Bool(false)),
            f("OutlineSize", Int, num(5.0)).px(),
            f("OutlineColor", Color, rgb(235, 0, 0)),
            f("OutlineUseGradient", Bool, Def::Bool(false)),
            f("OutlineGradient", Gradient, Def::Gradient(GradDef::Random(0))),
            f("Shadow", Bool, Def::Bool(false)),
            f("ShadowOffset", Point, Def::Pair(0, 5)).px(),
            f("ShadowColor", Color, Def::Color(0x7D000000, None)),
            f("ShadowUseGradient", Bool, Def::Bool(false)),
            f("ShadowGradient", Gradient, Def::Gradient(GradDef::Random(0))),
        ] },
        Kind::TextWatermark => const { &[
            f("Text", Text, Def::Text("Text watermark")),
            f("Placement", Enum(&ALIGN), Def::Enum(1024)),
            f("Offset", Point, Def::Pair(5, 5)).px(),
            f("AutoHide", Bool, Def::Bool(false)).tip("If text watermark size bigger than source image then don't draw it."),
            f("TextFont", Font, Def::Font("Arial", 11.25)).px(),
            f("TextRenderingMode", Enum(&TEXT_RENDERING), Def::Enum(0)),
            f("TextColor", Color, rgb(235, 235, 235)),
            f("DrawTextShadow", Bool, Def::Bool(true)),
            f("TextShadowColor", Color, BLACK),
            f("TextShadowOffset", Point, Def::Pair(-1, -1)).px(),
            f("CornerRadius", Int, num(4.0)).clamp(Clamp::Min(0.0)).px(),
            f("Padding", Margins, Def::Margins(5, 5, 5, 5)).px(),
            f("DrawBorder", Bool, Def::Bool(true)),
            f("BorderColor", Color, BLACK),
            f("BorderSize", Int, num(1.0)).px(),
            f("DrawBackground", Bool, Def::Bool(true)),
            f("BackgroundColor", Color, rgb(42, 47, 56)),
            f("UseGradient", Bool, Def::Bool(false)),
            f("Gradient", Gradient, Def::Gradient(GradDef::Blue)),
        ] },
        Kind::AutoCrop => const { &[f("Sides", Flags(&SIDES), ALL_SIDES), f("Padding", Int, num(0.0)).px()] },
        Kind::Canvas => const { &[
            f("Margin", Margins, Def::Margins(0, 0, 0, 0)).px(),
            f("MarginMode", Enum(&MARGIN_MODE), Def::Enum(0)).tip("How the margin around the canvas will be calculated."),
            f("Color", Color, TRANSPARENT),
        ] },
        Kind::Crop => const { &[f("Margin", Margins, Def::Margins(0, 0, 0, 0)).clamp(Clamp::NonNegative).px()] },
        Kind::Flip => const { &[f("Horizontally", Bool, Def::Bool(false)), f("Vertically", Bool, Def::Bool(false))] },
        Kind::ForceProportions => const { &[
            f("ProportionalWidth", Int, num(1.0)).clamp(Clamp::Min(1.0)),
            f("ProportionalHeight", Int, num(1.0)).clamp(Clamp::Min(1.0)),
            f("Method", Enum(&FP_METHOD), Def::Enum(0)),
            f("GrowFillColor", Color, TRANSPARENT),
        ] },
        Kind::Resize => const { &[
            f("Width", Int, num(250.0)).px().tip("Use width as 0 to automatically adjust width to maintain aspect ratio."),
            f("Height", Int, num(0.0)).px().tip("Use height as 0 to automatically adjust height to maintain aspect ratio."),
            f("Mode", Enum(&RESIZE_MODE), Def::Enum(0)),
        ] },
        Kind::Rotate => const { &[
            f("Angle", Float, num(0.0)).tip("Choose a value between -360 and 360."),
            f("Upsize", Bool, Def::Bool(true)).tip("If true, output image will be larger than the input and no clipping will occur."),
            f("Clip", Bool, Def::Bool(false)).tip("Upsize must be false for this setting to work. If true, clipping will occur or else image size will be reduced."),
        ] },
        Kind::RoundedCorners => const { &[f("CornerRadius", Int, num(20.0)).clamp(Clamp::Min(0.0)).px()] },
        Kind::Scale => const { &[
            f("WidthPercentage", Float, num(100.0)).tip("Use width percentage as 0 to maintain aspect ratio by automatically adjusting width."),
            f("HeightPercentage", Float, num(0.0)).tip("Use height percentage as 0 to maintain aspect ratio by automatically adjusting height."),
        ] },
        Kind::Skew => const { &[
            f("Horizontally", Int, num(0.0)).px().tip("How much pixel skew left to right."),
            f("Vertically", Int, num(0.0)).px().tip("How much pixel skew top to bottom."),
        ] },
        Kind::Alpha => const { &[
            f("Value", Float, num(1.0)).tip("Pixel alpha = Pixel alpha * Value\nExample 0.5 will decrease alpha of pixel 50%"),
            f("Addition", Float, num(0.0)).tip("Pixel alpha = Pixel alpha + Addition\nExample 0.5 will increase alpha of pixel 127.5"),
        ] },
        Kind::BlackWhite | Kind::Inverse | Kind::Polaroid | Kind::EdgeDetect | Kind::Emboss | Kind::MeanRemoval | Kind::Sharpen | Kind::Smooth => const { &[] },
        Kind::Brightness => const { &[f("Value", Float, num(0.0)).tip("Pixel color = Pixel color + Value\nExample 0.5 will increase color of pixel 127.5")] },
        Kind::ColorMatrix => &MATRIX_COLOR,
        Kind::Colorize => const { &[f("Color", Color, RED), f("Value", Float, num(0.0))] },
        Kind::Contrast => const { &[f("Value", Float, num(1.0)).tip("Pixel color = Pixel color * Value\nExample 1.5 will increase color of pixel 50%")] },
        Kind::Gamma => const { &[f("Value", Float, num(1.0)).tip("Min 0.1, Max 5.0")] },
        Kind::Grayscale | Kind::Saturation | Kind::Sepia => const { &[f("Value", Float, num(1.0))] },
        Kind::Hue => const { &[f("Angle", Float, num(0.0)).tip("From 0 to 360")] },
        Kind::ReplaceColor => const { &[
            f("SourceColor", Color, WHITE),
            f("AutoSourceColor", Bool, Def::Bool(false)),
            f("TargetColor", Color, TRANSPARENT),
            f("Threshold", Int, num(0.0)),
        ] },
        Kind::SelectiveColor => const { &[f("LightColor", Color, WHITE), f("DarkColor", Color, BLACK), f("PaletteSize", Int, num(10.0))] },
        Kind::Blur => const { &[f("Radius", Int, num(15.0)).clamp(Clamp::OddMin3).px()] },
        Kind::ColorDepth => const { &[f("BitsPerChannel", Int, num(4.0)).clamp(Clamp::Range(1.0, 8.0))] },
        Kind::ConvolutionMatrix => const { &[
            f("X0Y0", Int, num(0.0)),
            f("X1Y0", Int, num(0.0)),
            f("X2Y0", Int, num(0.0)),
            f("X0Y1", Int, num(0.0)),
            f("X1Y1", Int, num(1.0)),
            f("X2Y1", Int, num(0.0)),
            f("X0Y2", Int, num(0.0)),
            f("X1Y2", Int, num(0.0)),
            f("X2Y2", Int, num(0.0)),
            f("Factor", Double, num(1.0)),
            f("Offset", Byte, num(0.0)),
        ] },
        Kind::GaussianBlur => const { &[f("Radius", Int, num(15.0)).clamp(Clamp::Min(1.0)).px()] },
        Kind::Glow => const { &[
            f("Size", Int, num(20.0)).clamp(Clamp::Min(0.0)).px(),
            f("Strength", Float, num(1.0)).clamp(Clamp::Min(0.1)),
            f("Color", Color, WHITE),
            f("UseGradient", Bool, Def::Bool(false)),
            f("Gradient", Gradient, Def::Gradient(GradDef::Random(2))),
            f("Offset", Point, Def::Pair(0, 0)).px(),
        ] },
        Kind::Outline => const { &[
            f("Size", Int, num(1.0)).clamp(Clamp::Min(1.0)).px(),
            f("Padding", Int, num(0.0)).clamp(Clamp::Min(0.0)).px(),
            f("Color", Color, BLACK),
            f("OutlineOnly", Bool, Def::Bool(false)),
        ] },
        Kind::Pixelate => const { &[
            f("Size", Int, num(10.0)).clamp(Clamp::Min(2.0)).px(),
            f("BorderSize", Int, num(0.0)).clamp(Clamp::Min(0.0)).px(),
            f("BorderColor", Color, BLACK),
        ] },
        Kind::Reflection => const { &[
            f("Percentage", Int, num(20.0)).clamp(Clamp::Range(1.0, 100.0)).tip("Reflection height size relative to screenshot height.\nValue need to be between 1 to 100."),
            f("MaxAlpha", Int, num(255.0)).clamp(Clamp::Range(0.0, 255.0)).tip("Reflection transparency start from this value to MinAlpha.\nValue need to be between 0 to 255."),
            f("MinAlpha", Int, num(0.0)).clamp(Clamp::Range(0.0, 255.0)).tip("Reflection transparency start from MaxAlpha to this value.\nValue need to be between 0 to 255."),
            f("Offset", Int, num(0.0)).px().tip("Reflection start position will be: Screenshot height + Offset"),
            f("Skew", Bool, Def::Bool(false)).tip("Adding skew to reflection from bottom left to bottom right."),
            f("SkewSize", Int, num(25.0)).px().tip("How much pixel skew left to right."),
        ] },
        Kind::RgbSplit => const { &[f("OffsetRed", Point, Def::Pair(-5, 0)).px(), f("OffsetGreen", Point, Def::Pair(0, 0)).px(), f("OffsetBlue", Point, Def::Pair(5, 0)).px()] },
        Kind::Shadow => const { &[
            f("Opacity", Float, num(0.6)).clamp(Clamp::Range(0.1, 1.0)).tip("Choose a value between 0.1 and 1.0"),
            f("Size", Int, num(10.0)).clamp(Clamp::Min(0.0)).px(),
            f("Darkness", Float, num(0.0)),
            f("Color", Color, BLACK),
            f("Offset", Point, Def::Pair(0, 0)).px(),
            f("AutoResize", Bool, Def::Bool(true)),
        ] },
        Kind::Slice => const { &[
            f("MinSliceHeight", Int, num(10.0)).clamp(Clamp::Min(1.0)).px(),
            f("MaxSliceHeight", Int, num(100.0)).clamp(Clamp::Min(1.0)).px(),
            f("MinSliceShift", Int, num(0.0)).px(),
            f("MaxSliceShift", Int, num(10.0)).px(),
        ] },
        Kind::TornEdge => const { &[f("Depth", Int, num(15.0)).px(), f("Range", Int, num(20.0)).px(), f("Sides", Flags(&SIDES), ALL_SIDES), f("CurvedEdges", Bool, Def::Bool(true))] },
        Kind::WaveEdge => const { &[f("Depth", Int, num(15.0)).px(), f("Range", Int, num(20.0)).px(), f("Sides", Flags(&SIDES), ALL_SIDES)] },
    }
}

/// A property value.
#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    Bool(bool),
    Num(f64),
    Color(Color),
    /// Point or Size.
    Pair(i32, i32),
    /// Left, top, right, bottom.
    Margins([i32; 4]),
    Font(Font),
    Text(String),
    /// An enum's or a flags enum's number.
    Enum(u32),
    Gradient(Gradient),
}

/// The three two-stop gradients Glow and Text pick from (`Glow.cs`, `DrawTextEx.cs`).
pub fn random_gradient(mode: u32, pick: u32) -> Gradient {
    let (a, b) = match pick {
        0 => ((0, 187, 138), (0, 105, 163)),
        1 => ((255, 3, 135), (255, 143, 3)),
        _ => ((184, 11, 195), (98, 54, 255)),
    };
    Gradient { mode, stops: vec![(Color::argb(255, a.0, a.1, a.2), 0.0), (Color::argb(255, b.0, b.1, b.2), 100.0)] }
}

pub fn blue_gradient() -> Gradient {
    Gradient {
        mode: 1,
        stops: vec![
            (Color::argb(255, 68, 120, 194), 0.0),
            (Color::argb(255, 13, 58, 122), 50.0),
            (Color::argb(255, 6, 36, 78), 50.0),
            (Color::argb(255, 23, 89, 174), 100.0),
        ],
    }
}

impl Def {
    /// The default value. `pick` chooses the random gradient (`RandomFast.Next(0, 2)`).
    pub fn value(&self, pick: u32) -> Val {
        match *self {
            Def::Bool(b) => Val::Bool(b),
            Def::Num(n) => Val::Num(n),
            Def::Color(argb, name) => Val::Color(Color { a: (argb >> 24) as u8, r: (argb >> 16) as u8, g: (argb >> 8) as u8, b: argb as u8, name: name.map(str::to_string) }),
            Def::Pair(a, b) => Val::Pair(a, b),
            Def::Margins(l, t, r, b) => Val::Margins([l, t, r, b]),
            Def::Font(name, size) => Val::Font(Font { name: name.into(), size, unit: FontUnit::Point, style: 0 }),
            Def::Text(t) => Val::Text(t.into()),
            Def::Enum(v) => Val::Enum(v),
            Def::Gradient(GradDef::Blue) => Val::Gradient(blue_gradient()),
            Def::Gradient(GradDef::Random(mode)) => Val::Gradient(random_gradient(mode, pick)),
        }
    }
}

impl Field {
    /// The setter: `v` as the property would store it, or None when the setter ignores it.
    pub fn clamped(&self, v: Val) -> Option<Val> {
        match (&self.clamp, v) {
            (Clamp::None, v) => Some(v),
            (Clamp::Min(m), Val::Num(n)) => Some(Val::Num(n.max(*m))),
            (Clamp::Range(a, b), Val::Num(n)) => Some(Val::Num(n.clamp(*a, *b))),
            (Clamp::OddMin3, Val::Num(n)) => {
                let r = (n as i64).max(3);
                Some(Val::Num(if r % 2 == 0 { r + 1 } else { r } as f64))
            }
            (Clamp::NonNegative, Val::Margins(m)) => m.iter().all(|&x| x >= 0).then_some(Val::Margins(m)),
            (_, v) => Some(v),
        }
    }
}

/// One effect of a preset.
#[derive(Clone, Debug, PartialEq)]
pub struct Effect {
    /// None for a `$type` LawyerX does not know; it is kept as read and skipped when applied.
    pub kind: Option<Kind>,
    pub enabled: bool,
    /// The custom name (ImageEffect.Name); empty = none.
    pub name: String,
    /// One value per schema field.
    pub vals: Vec<Val>,
    /// The `$type` as read.
    pub type_name: String,
    /// Fields LawyerX does not know, kept as read (for an unknown kind: the whole object).
    pub extra: Map<String, Value>,
}

impl Effect {
    /// A new effect with its defaults (ShareX's constructor). `pick` = 0..=2 for the random
    /// default gradients.
    pub fn new(kind: Kind, seed: u32) -> Self {
        // Each random default gradient draws its own RandomFast.Next(0, 2); seed 0 picks the
        // first everywhere (tests).
        let pick = |i: usize| if seed == 0 { 0 } else { (seed.wrapping_add(i as u32).wrapping_mul(0x9E37_79B9) >> 16) % 3 };
        Effect { kind: Some(kind), enabled: true, name: String::new(), vals: kind.fields().iter().enumerate().map(|(i, f)| f.def.value(pick(i))).collect(), type_name: kind.type_name(), extra: Map::new() }
    }

    pub fn fields(&self) -> &'static [Field] {
        self.kind.map(Kind::fields).unwrap_or(&[])
    }

    fn idx(&self, name: &str) -> usize {
        self.fields().iter().position(|f| f.name == name).unwrap_or_else(|| panic!("{:?} has no {name}", self.kind))
    }

    pub fn val(&self, name: &str) -> &Val {
        &self.vals[self.idx(name)]
    }

    /// Sets a property through its setter (clamps apply).
    pub fn set(&mut self, name: &str, v: Val) {
        let i = self.idx(name);
        self.set_at(i, v);
    }

    pub fn set_at(&mut self, i: usize, v: Val) {
        let f = &self.fields()[i];
        let v = match (f.ty, v) {
            (Ty::Int | Ty::Byte, Val::Num(n)) => Val::Num(if matches!(f.ty, Ty::Byte) { n.clamp(0.0, 255.0).trunc() } else { n.trunc() }),
            (Ty::Float, Val::Num(n)) => Val::Num(n as f32 as f64),
            (_, v) => v,
        };
        if let Some(v) = f.clamped(v) {
            self.vals[i] = v;
        }
    }

    pub fn num(&self, name: &str) -> f64 {
        match self.val(name) {
            Val::Num(n) => *n,
            Val::Enum(v) => *v as f64,
            _ => 0.0,
        }
    }

    pub fn int(&self, name: &str) -> i32 {
        self.num(name).clamp(i32::MIN as f64, i32::MAX as f64) as i32
    }

    pub fn f32(&self, name: &str) -> f32 {
        self.num(name) as f32
    }

    pub fn flag(&self, name: &str) -> bool {
        matches!(self.val(name), Val::Bool(true))
    }

    pub fn color(&self, name: &str) -> Color {
        match self.val(name) {
            Val::Color(c) => c.clone(),
            _ => Color::argb(0, 0, 0, 0),
        }
    }

    pub fn pair(&self, name: &str) -> (i32, i32) {
        match self.val(name) {
            Val::Pair(a, b) => (*a, *b),
            _ => (0, 0),
        }
    }

    pub fn margins(&self, name: &str) -> [i32; 4] {
        match self.val(name) {
            Val::Margins(m) => *m,
            _ => [0; 4],
        }
    }

    pub fn text(&self, name: &str) -> &str {
        match self.val(name) {
            Val::Text(t) => t,
            _ => "",
        }
    }

    pub fn font(&self, name: &str) -> Font {
        match self.val(name) {
            Val::Font(f) => f.clone(),
            _ => Font { name: "Arial".into(), size: 0.0, unit: FontUnit::Point, style: 0 },
        }
    }

    pub fn enumv(&self, name: &str) -> u32 {
        match self.val(name) {
            Val::Enum(v) => *v,
            _ => 0,
        }
    }

    pub fn gradient(&self, name: &str) -> Gradient {
        match self.val(name) {
            Val::Gradient(g) => g.clone(),
            _ => Gradient { mode: 1, stops: Vec::new() },
        }
    }

    /// ImageEffect.ToString (`ImageEffect.cs:51-67`): the custom name, else the effect's name
    /// with its summary.
    pub fn display_name(&self) -> String {
        if !self.name.is_empty() {
            return self.name.clone();
        }
        let Some(kind) = self.kind else {
            return self.type_name.split(',').next().unwrap_or("").rsplit('.').next().unwrap_or("").to_string();
        };
        match self.summary() {
            Some(s) if !s.is_empty() => format!("{}: {s}", kind.label()),
            _ => kind.label().to_string(),
        }
    }

    /// GetSummary of each effect.
    pub fn summary(&self) -> Option<String> {
        use Kind::*;
        let kind = self.kind?;
        let n = |name: &str| num_text(self.num(name), self.fields().iter().find(|f| f.name == name).is_some_and(|f| matches!(f.ty, Ty::Float)));
        let rgb = |name: &str| {
            let c = self.color(name);
            format!("{}, {}, {}", c.r, c.g, c.b)
        };
        let margins = |name: &str| {
            let m = self.margins(name);
            if m.iter().all(|&x| x == m[0]) {
                m[0].to_string()
            } else {
                format!("{}, {}, {}, {}", m[0], m[1], m[2], m[3])
            }
        };
        let file_name = |name: &str| {
            let p = self.text(name);
            (!p.is_empty()).then(|| p.rsplit(['\\', '/']).next().unwrap_or(p).to_string())
        };
        let truncated = |name: &str| {
            let t = self.text(name);
            if t.is_empty() {
                return None;
            }
            let chars: Vec<char> = t.chars().collect();
            Some(if chars.len() > 20 { chars[..17].iter().collect::<String>() + "..." } else { t.to_string() })
        };
        let pct = |name: &str, unit: &str| {
            let v = self.num(name);
            format!("{}{}", n(name), if v > 0.0 { unit } else { "" })
        };
        Some(match kind {
            Alpha => format!("{}, {}", n("Value"), n("Addition")),
            Brightness | Contrast | Gamma | Grayscale | Saturation | Sepia => n("Value"),
            Colorize => rgb("Color"),
            Hue => format!("{}°", n("Angle")),
            Blur | GaussianBlur => n("Radius"),
            ColorDepth => {
                let b = self.int("BitsPerChannel");
                format!("{b} bit{}", if b > 1 { "s" } else { "" })
            }
            Glow | Outline | Pixelate | Shadow => n("Size"),
            Reflection => n("Percentage"),
            Slice => format!("{}, {}", n("MinSliceHeight"), n("MaxSliceHeight")),
            TornEdge | WaveEdge => format!("{}, {}", n("Depth"), n("Range")),
            AutoCrop => return (self.int("Padding") > 0).then(|| n("Padding")),
            Canvas | Crop => margins("Margin"),
            Flip => format!("{}, {}", if self.flag("Horizontally") { "True" } else { "False" }, if self.flag("Vertically") { "True" } else { "False" }),
            ForceProportions => format!("{}, {}", n("ProportionalWidth"), n("ProportionalHeight")),
            Resize => format!("{}, {}", pct("Width", "px"), pct("Height", "px")),
            Scale => format!("{}, {}", pct("WidthPercentage", "%"), pct("HeightPercentage", "%")),
            Rotate => format!("{}°", n("Angle")),
            RoundedCorners => n("CornerRadius"),
            Skew => format!("{}px, {}px", n("Horizontally"), n("Vertically")),
            Background => return (!self.flag("UseGradient")).then(|| rgb("Color")),
            BackgroundImage => return file_name("ImageFilePath"),
            Image => return file_name("ImageLocation"),
            Particles => return file_name("ImageFolder"),
            Border => format!("{}px", n("Size")),
            Checkerboard => format!("{0}x{0}", n("Size")),
            Text | TextWatermark => return truncated("Text"),
            _ => return None,
        })
    }

    /// A copy for a preview drawn `s` times the real size: pixel values scaled.
    pub fn scaled(&self, s: f64) -> Effect {
        let mut e = self.clone();
        if (s - 1.0).abs() < 1e-9 {
            return e;
        }
        let Some(kind) = self.kind else { return e };
        let sc = |v: i32| -> i32 { (v as f64 * s).round() as i32 };
        for (i, f) in kind.fields().iter().enumerate() {
            if !f.px {
                continue;
            }
            // Margins in percent, and sizes that are percentages, stay as they are.
            if (kind == Kind::Canvas && f.name == "Margin" && self.enumv("MarginMode") == 1) || (kind == Kind::Image && f.name == "Size" && self.enumv("SizeMode") != 1) {
                continue;
            }
            let v = match &e.vals[i] {
                Val::Num(n) => Val::Num((n * s).round()),
                Val::Pair(a, b) if kind == Kind::Image => Val::Pair(if *a == -1 { -1 } else { sc(*a) }, if *b == -1 { -1 } else { sc(*b) }),
                Val::Pair(a, b) => Val::Pair(sc(*a), sc(*b)),
                Val::Margins(m) => Val::Margins(m.map(sc)),
                Val::Font(fo) => Val::Font(Font { size: fo.size * s as f32, ..fo.clone() }),
                v => v.clone(),
            };
            // The setters' minimums still apply (Blur stays odd and >= 3).
            if let Some(v) = f.clamped(v) {
                e.vals[i] = v;
            }
        }
        e
    }
}

/// An ImageEffectPreset.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Preset {
    pub name: String,
    pub effects: Vec<Effect>,
    pub extra: Map<String, Value>,
}

impl Preset {
    /// The name shown in the presets list ("Unnamed preset" when empty).
    pub fn list_name(&self) -> String {
        if self.name.trim().is_empty() {
            "Unnamed preset".into()
        } else {
            self.name.clone()
        }
    }

    /// ImageEffectPreset.ToString: the name, or "Name" (the After capture tasks submenu).
    pub fn menu_name(&self) -> String {
        if self.name.is_empty() {
            "Name".into()
        } else {
            self.name.clone()
        }
    }

    /// ImageEffectPreset.GetDefaultPreset.
    pub fn sharex_default() -> Preset {
        let mut canvas = Effect::new(Kind::Canvas, 0);
        canvas.set("Margin", Val::Margins([0, 0, 0, 30]));
        let mut text = Effect::new(Kind::TextWatermark, 0);
        text.set("Offset", Val::Pair(0, 0));
        text.set("UseGradient", Val::Bool(true));
        Preset { name: String::new(), effects: vec![canvas, text], extra: Map::new() }
    }
}
