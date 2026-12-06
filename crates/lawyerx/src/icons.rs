//! Icons: the ShareX icon set (CC BY 3.0, see res/icons/NOTICE.md), embedded as SVG and
//! rasterised on demand at the exact pixel size each window needs, so they stay sharp at
//! every scale factor. Rasterised textures are cached per interface context.

use egui::{Color32, ColorImage, Context, Rect, TextureHandle, TextureOptions};
use std::collections::HashMap;

/// An icon pack as build.rs embeds it: SVG sources in raw-deflated blocks of about 32 KB
/// (1.56 MB of SVG in 0.2 MB). Knowing whether an icon exists reads only the names; getting
/// one inflates its block for that moment, and the rasterised result is what gets cached.
pub struct Pack {
    /// Sorted, for binary search.
    names: &'static [&'static str],
    /// For each name: its block, and its offset and length in that block once inflated.
    items: &'static [(u16, u32, u32)],
    /// Each block's start and end in `data`.
    blocks: &'static [(u32, u32)],
    data: &'static [u8],
}

impl Pack {
    fn find(&self, name: &str) -> Option<usize> {
        self.names.binary_search(&name).ok()
    }

    pub fn contains(&self, name: &str) -> bool {
        self.find(name).is_some()
    }

    /// The icon's SVG source.
    pub fn get(&self, name: &str) -> Option<Vec<u8>> {
        let (block, off, len) = self.items[self.find(name)?];
        let (a, b) = self.blocks[block as usize];
        let raw = miniz_oxide::inflate::decompress_to_vec(&self.data[a as usize..b as usize]).ok()?;
        raw.get(off as usize..(off + len) as usize).map(<[u8]>::to_vec)
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.names.len()
    }
}

include!(concat!(env!("OUT_DIR"), "/icons.rs"));

#[derive(Clone, Default)]
struct Cache(HashMap<(&'static str, u32), Option<TextureHandle>>);

/// Rasterises an icon to straight RGBA at `px` x `px`.
pub fn rasterize(name: &str, px: u32) -> Option<ColorImage> {
    let svg = ICONS.get(name)?;
    let tree = resvg::usvg::Tree::from_data(&svg, &resvg::usvg::Options::default()).ok()?;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(px, px)?;
    let size = tree.size();
    let scale = px as f32 / size.width().max(size.height());
    resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
    // tiny-skia stores premultiplied RGBA, which is what egui textures expect.
    Some(ColorImage::from_rgba_premultiplied([px as usize, px as usize], pixmap.data()))
}

/// The texture for `name` at `size_pt` points in this context, or None if there is no such icon.
pub fn texture(ctx: &Context, name: &'static str, size_pt: f32) -> Option<TextureHandle> {
    let px = (size_pt * ctx.pixels_per_point()).round().max(1.0) as u32;
    let id = egui::Id::NULL.with("lx-icon-cache");
    if let Some(hit) = ctx.data(|d| d.get_temp::<Cache>(id).and_then(|c| c.0.get(&(name, px)).cloned())) {
        return hit;
    }
    let tex = rasterize(name, px).map(|img| crate::gfx::load_texture(ctx, format!("icon-{name}-{px}"), img, TextureOptions::LINEAR));
    ctx.data_mut(|d| {
        d.get_temp_mut_or_default::<Cache>(id).0.insert((name, px), tex.clone());
    });
    tex
}

/// Paints an icon centred in `rect` at `size_pt`. Dimmed icons are drawn at reduced alpha.
pub fn paint(painter: &egui::Painter, name: &'static str, rect: Rect, size_pt: f32, dimmed: bool) {
    if let Some(tex) = texture(painter.ctx(), name, size_pt) {
        let r = Rect::from_center_size(rect.center(), egui::vec2(size_pt, size_pt));
        // Snap to the pixel grid: icons are drawn 1:1 and must not be resampled.
        let ppp = painter.ctx().pixels_per_point();
        let snapped = Rect::from_min_size(egui::pos2((r.min.x * ppp).round() / ppp, (r.min.y * ppp).round() / ppp), r.size());
        let tint = if dimmed { Color32::from_white_alpha(110) } else { Color32::WHITE };
        painter.image(tex.id(), snapped, Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), tint);
    }
}

/// The Modern pack's name for a key: "app.camera" (or just "camera" for the app.* icons).
fn modern_name(key: &str) -> std::borrow::Cow<'_, str> {
    if key.contains('.') {
        key.into()
    } else {
        format!("app.{key}").into()
    }
}

/// ShareX 22.5's Modern pack has this key. Drawn in `currentColor` in ShareX; here rasterised
/// once in white and tinted.
pub(crate) fn modern_has(key: &str) -> bool {
    MODERN.contains(&modern_name(key))
}

fn rasterize_modern(key: &str, px: u32) -> Option<ColorImage> {
    let svg = String::from_utf8_lossy(&MODERN.get(&modern_name(key))?).replace("currentColor", "#ffffff");
    rasterize_svg(svg.as_bytes(), px)
}

fn rasterize_svg(svg: &[u8], px: u32) -> Option<ColorImage> {
    let tree = resvg::usvg::Tree::from_data(svg, &resvg::usvg::Options::default()).ok()?;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(px, px)?;
    let size = tree.size();
    let scale = px as f32 / size.width().max(size.height());
    resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
    Some(ColorImage::from_rgba_premultiplied([px as usize, px as usize], pixmap.data()))
}

/// The icon pack in use (ThemeOptions.IconPack): false for Modern, true for Legacy.
static LEGACY_PACK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Switches the icon pack; true if it changed.
pub fn set_legacy(on: bool) -> bool {
    LEGACY_PACK.swap(on, std::sync::atomic::Ordering::Relaxed) != on
}

/// The Legacy icon for `key` (LegacyIcons.Find): none for the title bar buttons, which keep
/// their Modern look; the "-white" version in the dark theme (LegacyIcon.Draw), or drawn in a
/// near-white ink on a surface that is dark in both themes (the toast, the recorder bar).
fn legacy_name(key: &str, dark: bool, ink: Color32) -> Option<String> {
    let name = if key.contains('.') { key.to_string() } else { format!("app.{key}") };
    // The title bar buttons are Modern in both packs; so are the check mark and the chevrons,
    // which LawyerX draws for check boxes, drop-downs, spinners and sub-menus where ShareX uses
    // its controls' own glyphs.
    if name.starts_with("app.caption-") || name == "app.check" || name.starts_with("app.chevron") {
        return None;
    }
    let [r, g, b, _] = ink.to_srgba_unmultiplied();
    let near_white = (0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32) / 255.0 > 0.85;
    if dark || near_white {
        let white = format!("{name}-white");
        if LEGACY.contains(&white) {
            return Some(white);
        }
    }
    LEGACY.contains(&name).then_some(name)
}

/// Paints a Modern icon if the pack has `key`; returns whether it did.
pub fn modern_try(painter: &egui::Painter, key: &str, rect: Rect, size_pt: f32, color: Color32) -> bool {
    if !modern_has(key) {
        return false;
    }
    modern(painter, key, rect, size_pt, color);
    true
}

#[derive(Clone, Default)]
struct ModernCache(HashMap<(String, u32), Option<TextureHandle>>);

/// Paints a Modern icon (ShareX 22.5) centred in `rect`, `size_pt` square, in `color`, as
/// ShareX's IconPresenter does with its FontSize and Foreground; in the Legacy pack when that
/// is the one chosen and it has the icon.
pub fn modern(painter: &egui::Painter, key: &str, rect: Rect, size_pt: f32, color: Color32) {
    modern_in(painter, key, rect, size_pt, color, LEGACY_PACK.load(std::sync::atomic::Ordering::Relaxed));
}

/// `modern`, in the pack given (the icon pack prompt shows both).
pub fn modern_in(painter: &egui::Painter, key: &str, rect: Rect, size_pt: f32, color: Color32, legacy: bool) {
    let ctx = painter.ctx();
    let px = (size_pt * ctx.pixels_per_point()).round().max(1.0) as u32;
    if let Some(name) = legacy.then(|| legacy_name(key, ctx.global_style().visuals.dark_mode, color)).flatten() {
        // Full colour: drawn as it is, only faded with the colour's alpha. The few drawn in
        // currentColor take the colour itself, so they are cached per colour.
        let [r, g, b, a] = color.to_srgba_unmultiplied();
        let id = egui::Id::NULL.with("lx-legacy-icon-cache");
        let tinted = format!("L{name}#{r:02x}{g:02x}{b:02x}");
        let plain = format!("L{name}");
        let cached = ctx.data(|d| d.get_temp::<ModernCache>(id).and_then(|c| c.0.get(&(plain.clone(), px)).or_else(|| c.0.get(&(tinted.clone(), px))).cloned()));
        let tex = match cached {
            Some(t) => t,
            None => {
                let svg = LEGACY.get(&name).unwrap_or_default();
                let current = svg.windows(12).any(|w| w == b"currentColor");
                let cache_key = if current { tinted } else { plain };
                let text = String::from_utf8_lossy(&svg).replace("currentColor", &format!("#{r:02x}{g:02x}{b:02x}"));
                let t = rasterize_svg(text.as_bytes(), px).map(|img| crate::gfx::load_texture(ctx, format!("legacy-{cache_key}-{px}"), img, TextureOptions::LINEAR));
                ctx.data_mut(|d| {
                    d.get_temp_mut_or_default::<ModernCache>(id).0.insert((cache_key, px), t.clone());
                });
                t
            }
        };
        if let Some(tex) = tex {
            let r = Rect::from_center_size(rect.center(), egui::vec2(size_pt, size_pt));
            let ppp = ctx.pixels_per_point();
            let snapped = Rect::from_min_size(egui::pos2((r.min.x * ppp).round() / ppp, (r.min.y * ppp).round() / ppp), r.size());
            painter.image(tex.id(), snapped, Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::from_white_alpha(a));
            return;
        }
    }
    let id = egui::Id::NULL.with("lx-modern-icon-cache");
    let cached = ctx.data(|d| d.get_temp::<ModernCache>(id).and_then(|c| c.0.get(&(key.to_string(), px)).cloned()));
    let tex = match cached {
        Some(t) => t,
        None => {
            let t = rasterize_modern(key, px).map(|img| crate::gfx::load_texture(ctx, format!("modern-{key}-{px}"), img, TextureOptions::LINEAR));
            ctx.data_mut(|d| {
                d.get_temp_mut_or_default::<ModernCache>(id).0.insert((key.to_string(), px), t.clone());
            });
            t
        }
    };
    if let Some(tex) = tex {
        let r = Rect::from_center_size(rect.center(), egui::vec2(size_pt, size_pt));
        let ppp = ctx.pixels_per_point();
        let snapped = Rect::from_min_size(egui::pos2((r.min.x * ppp).round() / ppp, (r.min.y * ppp).round() / ppp), r.size());
        painter.image(tex.id(), snapped, Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), color);
    }
}

/// A saved icon key that this build has (toast buttons keep ShareX's icon names).
pub fn modern_known(key: &str) -> bool {
    modern_has(key)
}

#[cfg(test)]
pub fn modern_exists(key: &str) -> bool {
    modern_has(key)
}

#[cfg(test)]
pub fn exists(name: &str) -> bool {
    ICONS.contains(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_are_embedded_sorted_and_render() {
        assert!(ICONS.len() > 500);
        assert!(ICONS.names.windows(2).all(|w| w[0] < w[1]), "binary search needs sorted names");
        for name in ["camera", "capture-region", "after-capture-tasks", "workflows", "settings", "history"] {
            let img = rasterize(name, 20).unwrap_or_else(|| panic!("{name} should render"));
            assert_eq!([img.width(), img.height()], [20, 20]);
            assert!(img.pixels().iter().any(|p| p.a() > 200), "{name} has visible pixels");
        }
        assert!(rasterize("no-such-icon", 16).is_none());
    }

    #[test]
    fn sharex_modern_icons_are_embedded_and_render_in_white() {
        assert_eq!(MODERN.len(), 604, "ShareX 22.5's Modern pack");
        assert!(MODERN.names.windows(2).all(|w| w[0] < w[1]), "binary search needs sorted names");
        for key in ["camera", "app.keyboard", "caption-close", "circle-check", "wrench"] {
            let img = rasterize_modern(key, 24).unwrap_or_else(|| panic!("{key} should render"));
            let lit: Vec<_> = img.pixels().iter().filter(|p| p.a() > 200).collect();
            assert!(!lit.is_empty(), "{key} has visible pixels");
            assert!(lit.iter().all(|p| p.r() == p.a() && p.g() == p.a()), "{key} is drawn in white, to be tinted");
        }
        assert!(!modern_has("no-such-icon"));
    }

    /// Every Modern icon key written in the source next to `icons::modern(` must exist.
    #[test]
    fn every_modern_icon_named_in_the_source_exists() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut missing = Vec::new();
        let mut checked = 0;
        for entry in std::fs::read_dir(&dir).unwrap().flatten() {
            let text = std::fs::read_to_string(entry.path()).unwrap_or_default();
            for line in text.lines() {
                for (i, _) in line.match_indices("sx_icon: \"").chain(line.match_indices("icons::modern(")) {
                    let rest = &line[i..];
                    let Some(open) = rest.find('"') else { continue };
                    let after = &rest[open + 1..];
                    let Some(close) = after.find('"') else { continue };
                    let key = &after[..close];
                    if open < 60 && !key.is_empty() && key.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '.') {
                        checked += 1;
                        if !modern_exists(key) {
                            missing.push(key.to_string());
                        }
                    }
                }
            }
        }
        let _ = checked;
        assert!(missing.is_empty(), "Modern icons missing: {missing:?}");
    }
}

#[cfg(test)]
mod sheet {
    /// Writes a contact sheet of named icons for checking by eye:
    /// `LAWYERX_TEST_OUT=dir cargo test -p lawyerx icon_sheet -- --ignored`
    #[test]
    #[ignore = "writes an image for review"]
    fn icon_sheet() {
        let names: Vec<&str> = std::env::var("LAWYERX_ICON_NAMES").ok().map(|v| v.split(',').map(|s| -> &'static str { Box::leak(s.trim().to_string().into_boxed_str()) }).collect()).unwrap_or_else(|| vec!["capture-screen", "capture-region", "window", "monitor", "region", "last-region", "screen-recording", "animated-gif-maker", "scrolling-capture", "text-recognition", "auto-capture", "upload", "file-upload", "upload-clipboard", "workflows", "wrench", "after-capture-tasks", "after-upload-tasks", "destinations", "settings", "keyboard", "screenshots-folder", "history", "image-history", "bug", "heart", "info", "image-editor", "pin", "screen-color-picker", "ruler", "qr-code", "clipboard-copy", "save", "folder-open", "trash", "camera", "exit"]);
        let px = 32u32;
        let cols = 8;
        let rows = names.len().div_ceil(cols);
        let (w, h) = (cols as u32 * (px + 16), rows as u32 * (px + 16));
        let mut out = lx_core::Bitmap::filled(w, h, [0x2b, 0x2b, 0x2b, 255]);
        for (i, n) in names.iter().enumerate() {
            let Some(img) = super::rasterize(n, px) else { panic!("missing {n}") };
            let (x0, y0) = ((i % cols) as u32 * (px + 16) + 8, (i / cols) as u32 * (px + 16) + 8);
            for (j, p) in img.pixels().iter().enumerate() {
                let (x, y) = (x0 + j as u32 % px, y0 + j as u32 / px);
                let a = p.a() as u32;
                let bg = out.pixel(x, y);
                // premultiplied over
                let mix = |c: u8, b: u8| (c as u32 + b as u32 * (255 - a) / 255).min(255) as u8;
                out.set_pixel(x, y, [mix(p.b(), bg[0]), mix(p.g(), bg[1]), mix(p.r(), bg[2]), 255]);
            }
        }
        if let Some(dir) = std::env::var_os("LAWYERX_TEST_OUT") {
            std::fs::write(std::path::Path::new(&dir).join("icon-sheet.png"), lx_core::encode::png_bytes(&out, lx_core::encode::PngEffort::Fast).unwrap()).unwrap();
        }
    }

    /// Every icon name written in the source next to an icon-taking call must exist, so a
    /// typo or a name ShareX's set does not have shows up here, not as a blank in a menu.
    #[test]
    fn every_icon_named_in_the_source_exists() {
        let calls = ["icons::paint(", "M::item(", "M::sub(", "Entry::item(", "Entry::sub(", "self.item(", "self.keyed(", "B::Act(", "icon: \"", "tray_icon_image(", "paint(ui.painter(), \""];
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut checked = 0;
        let mut missing = Vec::new();
        for entry in std::fs::read_dir(&dir).unwrap().flatten() {
            let path = entry.path();
            if path.extension().is_none_or(|e| e != "rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            for line in text.lines() {
                for call in calls {
                    let mut rest = line;
                    while let Some(at) = rest.find(call) {
                        rest = &rest[at + call.len()..];
                        // The first string literal after the call is the icon name.
                        let Some(open) = rest.find('"') else { break };
                        let after = &rest[open + 1..];
                        let Some(close) = after.find('"') else { break };
                        let name = &after[..close];
                        let looks_like_icon = !name.is_empty() && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') && name.chars().any(|c| c.is_ascii_lowercase());
                        if looks_like_icon && open < 40 {
                            checked += 1;
                            if !super::exists(name) {
                                missing.push(format!("{}: {name}", path.file_name().unwrap().to_string_lossy()));
                            }
                        }
                    }
                }
            }
        }
        assert!(checked > 40, "the scan found only {checked} icon names; the patterns are stale");
        assert!(missing.is_empty(), "icons missing from the set: {missing:?}");
        // The Modern (ShareX 22.5) icons named in modern( calls.
        let mut modern = 0;
        for entry in std::fs::read_dir(&dir).unwrap().flatten() {
            let path = entry.path();
            if path.extension().is_none_or(|e| e != "rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            for line in text.lines() {
                let mut rest = line;
                while let Some(at) = rest.find("icons::modern(") {
                    rest = &rest[at + "icons::modern(".len()..];
                    let Some(open) = rest.find('"') else { break };
                    let after = &rest[open + 1..];
                    let Some(close) = after.find('"') else { break };
                    let name = &after[..close];
                    if open < 40 && !name.is_empty() && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '.') {
                        modern += 1;
                        if !super::modern_exists(name) {
                            missing.push(format!("{}: {name}", path.file_name().unwrap().to_string_lossy()));
                        }
                    }
                }
            }
        }
        assert!(modern > 20, "the scan found only {modern} Modern icon names");
        assert!(missing.is_empty(), "Modern icons missing from the set: {missing:?}");
    }
}
