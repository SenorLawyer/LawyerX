//! Gives the Windows executable its icon, version information and manifest, and packs the
//! embedded resources (icons, sounds, the emoji catalog) compressed.
//! The icon is rasterised from the same code that draws the tray icon, so there is no
//! image file to keep in sync.

#[allow(dead_code)]
mod logo {
    include!("src/logo.rs");
}

/// A PNG of straight RGBA, for the icon's 256 px image (as a BMP it would be 270 KB).
fn png(rgba: &[u8], s: u32) -> Vec<u8> {
    fn crc(bytes: &[u8]) -> u32 {
        let mut c = !0u32;
        for &b in bytes {
            c ^= b as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 };
            }
        }
        !c
    }
    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        let c = crc(&out[start..]);
        out.extend_from_slice(&c.to_be_bytes());
    }
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&s.to_be_bytes());
    ihdr.extend_from_slice(&s.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    let mut rows = Vec::new();
    for row in rgba.chunks(s as usize * 4) {
        rows.push(0);
        rows.extend_from_slice(row);
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &miniz_oxide::deflate::compress_to_vec_zlib(&rows, 10));
    chunk(&mut out, b"IEND", &[]);
    out
}

fn ico(sizes: &[u32]) -> Vec<u8> {
    // ICO with 32-bit BMP entries (readable by every Windows version), and PNG for 256 px, which
    // Windows has read since Vista.
    let mut images: Vec<Vec<u8>> = Vec::new();
    for &s in sizes {
        let rgba = logo::rgba(s);
        if s >= 256 {
            images.push(png(&rgba, s));
            continue;
        }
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

/// Generates the icon packs: res/icons (as ICONS), res/modern (as MODERN, ShareX 22.5's
/// line-art pack, drawn in currentColor) and res/legacy (as LEGACY, ShareX 22.5's full-colour
/// pack by the same keys, some with a "-white" version for dark backgrounds).
fn icons_table(out: &std::path::Path) {
    let mut src = String::new();
    for (folder, name) in [("res/icons", "ICONS"), ("res/modern", "MODERN"), ("res/legacy", "LEGACY")] {
        src.push_str(&icon_pack(out, folder, name));
    }
    std::fs::write(out.join("icons.rs"), src).unwrap();
}

/// Raw bytes per compressed block of a pack. SVG compresses about 8:1 in blocks of this
/// size against 3:1 one file at a time, and a lookup inflates only one block.
const BLOCK: usize = 32 * 1024;

/// One pack: names sorted for binary search, each with its block and place in that block once
/// inflated; the blocks, raw-deflated, in one file.
fn icon_pack(out: &std::path::Path, folder: &str, name: &str) -> String {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(folder);
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut names: Vec<String> = std::fs::read_dir(&dir).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.ends_with(".svg")).map(|n| n.trim_end_matches(".svg").to_string()).collect();
    names.sort();
    let (mut blob, mut blocks, mut block, mut entries) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let flush = |block: &mut Vec<u8>, blob: &mut Vec<u8>, blocks: &mut Vec<(u32, u32)>| {
        let packed = miniz_oxide::deflate::compress_to_vec(block, 10);
        blocks.push((blob.len() as u32, (blob.len() + packed.len()) as u32));
        blob.extend_from_slice(&packed);
        block.clear();
    };
    for n in &names {
        let svg = std::fs::read(dir.join(format!("{n}.svg"))).unwrap();
        if !block.is_empty() && block.len() + svg.len() > BLOCK {
            flush(&mut block, &mut blob, &mut blocks);
        }
        entries.push((blocks.len(), block.len(), svg.len()));
        block.extend_from_slice(&svg);
    }
    if !block.is_empty() {
        flush(&mut block, &mut blob, &mut blocks);
    }
    let file = format!("{}.bin", name.to_lowercase());
    std::fs::write(out.join(&file), &blob).unwrap();
    let mut src = format!("/// {folder}, packed by build.rs.
pub static {name}: Pack = Pack {{
    names: &[
");
    for n in &names {
        src.push_str(&format!("        {n:?},
"));
    }
    src.push_str("    ],
    items: &[
");
    for (b, off, len) in &entries {
        src.push_str(&format!("        ({b}, {off}, {len}),
"));
    }
    src.push_str("    ],
    blocks: &[
");
    for (a, b) in &blocks {
        src.push_str(&format!("        ({a}, {b}),
"));
    }
    src.push_str(&format!("    ],
    data: include_bytes!(concat!(env!(\"OUT_DIR\"), \"/{file}\")),
}};
"));
    src
}

/// Raw-deflates a resource into OUT_DIR, to be inflated when it is first needed.
fn deflated(out: &std::path::Path, file: &str) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("res").join(file);
    println!("cargo:rerun-if-changed={}", path.display());
    let raw = std::fs::read(&path).unwrap();
    std::fs::write(out.join(format!("{file}.deflate")), miniz_oxide::deflate::compress_to_vec(&raw, 10)).unwrap();
}

/// A 16-bit PCM WAV, losslessly packed (436 KB of ShareX's sounds in 170 KB): each sample as
/// its difference from a straight line through the two before it, zigzagged so small differences
/// of either sign are small numbers, in planes of low, middle and high bytes, deflated.
/// Unpacked by `sounds::unpack` in the program.
fn pack_wav(out: &std::path::Path, file: &str) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("res/sounds").join(file);
    println!("cargo:rerun-if-changed={}", path.display());
    let wav = std::fs::read(&path).unwrap();
    let find = |tag: &[u8]| wav.windows(4).position(|w| w == tag).unwrap();
    let fmt = find(b"fmt ");
    let u16_at = |i: usize| u16::from_le_bytes([wav[i], wav[i + 1]]);
    let (format, channels, bits) = (u16_at(fmt + 8), u16_at(fmt + 10) as usize, u16_at(fmt + 22));
    assert_eq!((format, bits), (1, 16), "{file}: 16-bit PCM");
    let data = find(b"data");
    let n = u32::from_le_bytes(wav[data + 4..data + 8].try_into().unwrap()) as usize;
    let (head, pcm, tail) = (&wav[..data + 8], &wav[data + 8..data + 8 + n], &wav[data + 8 + n..]);
    assert_eq!(n % (2 * channels), 0, "{file}: whole frames");
    let samples: Vec<i32> = pcm.chunks(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as i32).collect();
    let frames = samples.len() / channels;
    let mut body = Vec::new();
    for c in 0..channels {
        let x = |i: usize| samples[i * channels + c];
        let mut planes = [Vec::with_capacity(frames), Vec::with_capacity(frames), Vec::with_capacity(frames)];
        for i in 0..frames {
            let guess = match i {
                0 => 0,
                1 => x(0),
                _ => 2 * x(i - 1) - x(i - 2),
            };
            let e = x(i) - guess;
            let z = ((e << 1) ^ (e >> 31)) as u32;
            planes[0].push(z as u8);
            planes[1].push((z >> 8) as u8);
            planes[2].push((z >> 16) as u8);
        }
        for p in planes {
            body.extend(p);
        }
    }
    let mut packed = Vec::new();
    packed.extend_from_slice(&(head.len() as u32).to_le_bytes());
    packed.extend_from_slice(&(tail.len() as u32).to_le_bytes());
    packed.extend_from_slice(&(channels as u32).to_le_bytes());
    packed.extend_from_slice(&(frames as u32).to_le_bytes());
    let mut raw = head.to_vec();
    raw.extend_from_slice(tail);
    raw.extend(body);
    packed.extend(miniz_oxide::deflate::compress_to_vec(&raw, 10));
    std::fs::write(out.join(format!("{file}.packed")), packed).unwrap();
}

fn main() {
    let out_dir = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    icons_table(&out_dir);
    deflated(&out_dir, "emoji-catalog.json");
    for wav in ["CaptureSound.wav", "TaskCompletedSound.wav", "ActionCompletedSound.wav", "ErrorSound.wav"] {
        pack_wav(&out_dir, wav);
    }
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
