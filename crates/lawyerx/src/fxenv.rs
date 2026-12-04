//! What ShareX's image effects need from the system, for `lx_core::effects`: fonts by family
//! (the file Windows matches), image files and folders behind ShareX's path safety checks
//! (ImageEffectPathHelpers.cs), and the name parser for text (`%width`, `%height`, dates).

use lx_core::effects::Env;
use lx_core::Bitmap;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

type FontKey = (String, bool, bool);
type FontFile = Option<(Arc<Vec<u8>>, u32)>;

#[derive(Default)]
pub struct HostEnv {
    fonts: Mutex<HashMap<FontKey, FontFile>>,
}

/// The one host the effects share (fonts are read once).
pub fn env() -> Arc<HostEnv> {
    static E: OnceLock<Arc<HostEnv>> = OnceLock::new();
    E.get_or_init(|| Arc::new(HostEnv::default())).clone()
}

/// ShareX's image effects folder (AppPaths.ImageEffectsFolder): `<home>/ImageEffects`.
pub fn effects_folder() -> PathBuf {
    crate::settings::home().join("ImageEffects")
}

/// A UNC or device path (`\\server\share`, `\\?\`, `//x`).
fn remote_or_device(p: &str) -> bool {
    let p = p.trim();
    p.is_empty() || p.starts_with(r"\\") || p.starts_with("//")
}

/// FILE_ATTRIBUTE_REPARSE_POINT: symbolic links, junctions, cloud placeholders.
fn is_reparse(p: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    std::fs::symlink_metadata(p).is_ok_and(|m| m.file_attributes() & 0x400 != 0)
}

/// A folder on the way (or the file itself) is a reparse point.
fn has_reparse_point(p: &Path, folder: bool) -> bool {
    let mut at = if folder { Some(p) } else { p.parent() };
    while let Some(d) = at {
        if d.is_dir() && is_reparse(d) {
            return true;
        }
        at = d.parent();
    }
    !folder && p.is_file() && is_reparse(p)
}

/// `%20` and friends in a file URI.
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() && s.is_char_boundary(i + 3) {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// ImageEffectPathHelpers.TryGetSafeLocalPath: environment variables expanded, `file://`
/// URIs made local, UNC and device paths refused, relative paths from the program's folder,
/// and no symbolic links or junctions on the way.
pub fn safe_path(path: &str, folder: bool) -> Option<PathBuf> {
    if path.trim().is_empty() {
        return None;
    }
    let mut p = expand_vars(path.trim());
    if p.len() >= 8 && p.is_char_boundary(8) && p[..8].eq_ignore_ascii_case("file:///") {
        p = percent_decode(&p[8..]).replace('/', "\\");
    } else if p.contains("://") {
        // Other URIs (file://server/..., http://...) are not local files.
        return None;
    }
    if remote_or_device(&p) {
        return None;
    }
    let mut pb = PathBuf::from(&p);
    if !pb.is_absolute() {
        let base = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)).unwrap_or_default();
        pb = base.join(pb);
    }
    let full = std::path::absolute(&pb).ok()?;
    if remote_or_device(&full.to_string_lossy()) || has_reparse_point(&full, folder) {
        return None;
    }
    Some(full)
}

/// `text` with every `from` (any case) replaced by `to`.
fn replace_ci(text: &str, from: &str, to: &str) -> String {
    let lower = text.to_lowercase();
    let f = from.to_lowercase();
    if lower.len() != text.len() || !lower.contains(&f) {
        return text.to_string();
    }
    let mut out = String::new();
    let mut at = 0;
    while let Some(i) = lower[at..].find(&f) {
        out.push_str(&text[at..at + i]);
        out.push_str(to);
        at += i + f.len();
    }
    out.push_str(&text[at..]);
    out
}

/// FileHelpers.ExpandFolderVariables(path, true): `%ShareXImageEffects%`, the special folders
/// (`%MyPictures%`, `%Desktop%`, ...), then environment variables.
fn expand_vars(s: &str) -> String {
    let mut s = replace_ci(s, "%ShareXImageEffects%", &effects_folder().to_string_lossy());
    let env = |k: &str| std::env::var(k).map(PathBuf::from).ok();
    let special: [(&str, Option<PathBuf>); 18] = [
        ("Desktop", dirs::desktop_dir()),
        ("DesktopDirectory", dirs::desktop_dir()),
        ("MyDocuments", dirs::document_dir()),
        ("Personal", dirs::document_dir()),
        ("MyPictures", dirs::picture_dir()),
        ("MyMusic", dirs::audio_dir()),
        ("MyVideos", dirs::video_dir()),
        ("UserProfile", dirs::home_dir()),
        ("ApplicationData", dirs::config_dir()),
        ("LocalApplicationData", dirs::data_local_dir()),
        ("CommonApplicationData", env("ProgramData")),
        ("Templates", dirs::template_dir()),
        ("Windows", env("WINDIR")),
        ("System", env("WINDIR").map(|w| w.join("System32"))),
        ("ProgramFiles", env("ProgramFiles")),
        ("ProgramFilesX86", env("ProgramFiles(x86)")),
        ("Fonts", env("WINDIR").map(|w| w.join("Fonts"))),
        ("CommonDocuments", env("PUBLIC").map(|p| p.join("Documents"))),
    ];
    for (name, dir) in special {
        if let Some(d) = dir {
            s = replace_ci(&s, &format!("%{name}%"), &d.to_string_lossy());
        }
    }
    let s = s.as_str();
    let mut out = String::new();
    let mut rest = s;
    while let Some(a) = rest.find('%') {
        out.push_str(&rest[..a]);
        let after = &rest[a + 1..];
        match after.find('%') {
            Some(b) => {
                let name = &after[..b];
                match std::env::var(name) {
                    Ok(v) if !name.is_empty() => out.push_str(&v),
                    _ => {
                        out.push('%');
                        out.push_str(name);
                        out.push('%');
                    }
                }
                rest = &after[b + 1..];
            }
            None => {
                out.push_str(&rest[a..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// ImageEffectPathHelpers.IsPathInFolder.
pub fn is_in_folder(path: &str, folder: &Path) -> bool {
    let (Some(p), Some(f)) = (safe_path(path, false), safe_path(&folder.to_string_lossy(), true)) else { return false };
    let (p, f) = (p.to_string_lossy().trim_end_matches('\\').to_lowercase(), f.to_string_lossy().trim_end_matches('\\').to_lowercase());
    p == f || p.starts_with(&format!("{f}\\"))
}

impl Env for HostEnv {
    fn font(&self, family: &str, bold: bool, italic: bool) -> Option<(Arc<Vec<u8>>, u32)> {
        let key = (family.to_lowercase(), bold, italic);
        if let Some(v) = self.fonts.lock().ok()?.get(&key) {
            return v.clone();
        }
        let found = lx_platform::os::fonts::font_file(family, bold, italic).map(|(d, i)| (Arc::new(d), i));
        if let Ok(mut m) = self.fonts.lock() {
            m.insert(key, found.clone());
        }
        found
    }

    fn load_image(&self, path: &str) -> Option<Bitmap> {
        let p = safe_path(path, false)?;
        if !p.is_file() {
            return None;
        }
        lx_platform::os::image::load(&p).ok()
    }

    fn image_files(&self, folder: &str) -> Vec<String> {
        let Some(dir) = safe_path(folder, true).filter(|d| d.is_dir()) else { return Vec::new() };
        let Ok(rd) = std::fs::read_dir(&dir) else { return Vec::new() };
        let mut out: Vec<String> = rd
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.is_file() && p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("png") || e.eq_ignore_ascii_case("jpg")))
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        out.sort();
        out
    }

    fn expand_text(&self, text: &str, width: u32, height: u32) -> String {
        let t = text.replace("%width", &width.to_string()).replace("%height", &height.to_string());
        crate::pipeline::expand_pattern(&t, crate::clock::Local::now(), "", "")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsafe_paths_are_refused() {
        assert!(safe_path(r"\\server\share\a.png", false).is_none());
        assert!(safe_path(r"\\?\C:\a.png", false).is_none());
        assert!(safe_path("https://example.com/a.png", false).is_none());
        assert!(safe_path("file://server/a.png", false).is_none());
        assert_eq!(safe_path("file:///C:/x/a.png", false).unwrap(), PathBuf::from(r"C:\x\a.png"));
        assert!(safe_path("", false).is_none());
        let f = Path::new(r"C:\fx");
        assert!(is_in_folder(r"C:\fx\set\a.png", f));
        assert!(is_in_folder(r"C:\FX\a.png", f));
        assert!(!is_in_folder(r"C:\fxother\a.png", f));
        assert!(!is_in_folder(r"C:\fx\..\a.png", f));
        assert_eq!(safe_path("FILE:///C:/My%20Pictures/a.png", false).unwrap(), PathBuf::from(r"C:\My Pictures\a.png"));
        // ShareX's folder variables.
        let fx = effects_folder();
        assert_eq!(expand_vars(r"%sharexImageEffects%\Neon\a.png"), format!(r"{}\Neon\a.png", fx.display()));
        if let Some(p) = dirs::picture_dir() {
            assert_eq!(expand_vars(r"%MyPictures%\x.png"), format!(r"{}\x.png", p.display()));
        }
        assert_eq!(replace_ci("a%X%b%x%", "%x%", "1"), "a1b1");
    }

    #[test]
    fn fonts_come_from_windows() {
        let e = HostEnv::default();
        let Some((data, _)) = e.font("Arial", false, false) else { return };
        assert!(data.len() > 10_000);
        assert!(e.font("Arial", true, false).is_some());
        // A collection face (Cambria Math lives in cambria.ttc) is found by its index.
        if let Some((d, i)) = e.font("Cambria Math", false, false) {
            assert!(&d[..4] == b"ttcf" && i < 4, "face {i}");
        }
    }
}
