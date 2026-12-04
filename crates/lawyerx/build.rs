//! Gives the Windows executable its icon, version information and manifest.
//! The icon is rasterised from the same code that draws the tray icon, so there is no
//! image file to keep in sync.

#[allow(dead_code)]
mod logo {
    include!("src/logo.rs");
}

fn ico(sizes: &[u32]) -> Vec<u8> {
    // ICO with 32-bit BMP entries: readable by every Windows version, no image library needed.
    let mut images: Vec<Vec<u8>> = Vec::new();
    for &s in sizes {
        let rgba = logo::rgba(s);
        let mut bmp = Vec::new();
        bmp.extend_from_slice(&40u32.to_le_bytes());
        bmp.extend_from_slice(&(s as i32).to_le_bytes());
        bmp.extend_from_slice(&((s * 2) as i32).to_le_bytes()); // colour + mask
        bmp.extend_from_slice(&1u16.to_le_bytes());
        bmp.extend_from_slice(&32u16.to_le_bytes());
        bmp.extend_from_slice(&[0u8; 24]);
        for y in (0..s).rev() {
            for x in 0..s {
                let i = ((y * s + x) * 4) as usize;
                bmp.extend_from_slice(&[rgba[i + 2], rgba[i + 1], rgba[i], rgba[i + 3]]);
            }
        }
        let mask_row = s.div_ceil(32) * 4;
        bmp.extend(std::iter::repeat_n(0u8, (mask_row * s) as usize));
        images.push(bmp);
    }
    let mut out = Vec::new();
    out.extend_from_slice(&[0, 0, 1, 0]);
    out.extend_from_slice(&(sizes.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * sizes.len() as u32;
    for (s, img) in sizes.iter().zip(&images) {
        let dim = if *s >= 256 { 0 } else { *s as u8 };
        out.extend_from_slice(&[dim, dim, 0, 0]);
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&(img.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += img.len() as u32;
    }
    for img in images {
        out.extend_from_slice(&img);
    }
    out
}

/// Generates a table of every icon in res/icons (as ICONS) and res/modern (as MODERN, ShareX
/// 22.5's line-art pack, drawn in currentColor), embedded in the program.
fn icons_table(out: &std::path::Path) {
    let mut src = icon_list("res/icons", "ICONS");
    src.push_str(&icon_list("res/modern", "MODERN"));
    // ShareX 22.5's Legacy pack: full-colour icons by the same keys, some with a "-white"
    // version for dark backgrounds.
    src.push_str(&icon_list("res/legacy", "LEGACY"));
    std::fs::write(out.join("icons.rs"), src).unwrap();
}

fn icon_list(folder: &str, name: &str) -> String {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(folder);
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut names: Vec<String> = std::fs::read_dir(&dir).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.ends_with(".svg")).map(|n| n.trim_end_matches(".svg").to_string()).collect();
    names.sort();
    let mut src = format!("/// (name, SVG source), sorted by name.\npub static {name}: &[(&str, &[u8])] = &[\n");
    for n in names {
        let path = dir.join(format!("{n}.svg")).display().to_string().replace('\\', "/");
        src.push_str(&format!("    ({:?}, include_bytes!({:?})),\n", n, path));
    }
    src.push_str("];\n");
    src
}

fn main() {
    icons_table(&std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap()));
    println!("cargo:rerun-if-changed=src/logo.rs");
    println!("cargo:rerun-if-changed=res/lawyerx.manifest");
    println!("cargo:rerun-if-changed=build.rs");
    // Set by CI for development builds: the commit, so the updater knows which build runs.
    println!("cargo:rerun-if-env-changed=LAWYERX_COMMIT");
    println!("cargo:rerun-if-env-changed=LAWYERX_DEV_BUILD");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    std::fs::write(out.join("lawyerx.ico"), ico(&[16, 20, 24, 32, 40, 48, 64, 256])).unwrap();
    let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("res/lawyerx.manifest");
    let version = env!("CARGO_PKG_VERSION");
    let parts: Vec<&str> = version.split('.').collect();
    let comma = format!("{},{},{},0", parts[0], parts.get(1).unwrap_or(&"0"), parts.get(2).unwrap_or(&"0"));
    let esc = |p: &std::path::Path| p.display().to_string().replace('\\', "\\\\");
    let rc = format!(
        r#"1 ICON "{ico}"
1 24 "{manifest}"
1 VERSIONINFO
FILEVERSION {comma}
PRODUCTVERSION {comma}
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "LawyerX"
      VALUE "FileDescription", "LawyerX"
      VALUE "FileVersion", "{version}"
      VALUE "InternalName", "lawyerx"
      VALUE "LegalCopyright", "GPL-3.0-or-later"
      VALUE "OriginalFilename", "lawyerx.exe"
      VALUE "ProductName", "LawyerX"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#,
        ico = esc(&out.join("lawyerx.ico")),
        manifest = esc(&manifest),
    );
    let rc_path = out.join("lawyerx.rc");
    std::fs::write(&rc_path, rc).unwrap();
    embed_resource::compile(&rc_path, embed_resource::NONE).manifest_optional().unwrap();
}
