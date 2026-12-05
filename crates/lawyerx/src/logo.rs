// (Plain comments, not //!: build.rs includes this file to make the executable's icon.)
// The LawyerX mark, rasterised in code so it is exact at every size (tray 16 px to
// 256 px) and the app ships no image assets.
// 
// The mark is a capture frame reduced to two corners: a heavy yellow "L" at the
// bottom-left and a light corner at the top-right, on a graphite tile.

/// Returns straight (non-premultiplied) RGBA pixels, `size` x `size`.
pub fn rgba(size: u32) -> Vec<u8> {
    mark(size, false)
}

/// The mark alone in white, without its tile (ShareX's white tray icon, UseWhiteShareXIcon).
pub fn rgba_white(size: u32) -> Vec<u8> {
    mark(size, true)
}

fn mark(size: u32, white_only: bool) -> Vec<u8> {
    const SS: u32 = 4; // supersampling per axis
    let mut out = vec![0u8; (size * size * 4) as usize];
    let tile = [0x16u8, 0x18, 0x1B];
    let yellow = [0xF2u8, 0xC2, 0x30];
    let white = [0xEC, 0xED, 0xEE];

    // Geometry in a unit square.
    let radius = 0.22f32;
    let in_tile = |x: f32, y: f32| -> bool {
        let cx = x.clamp(radius, 1.0 - radius);
        let cy = y.clamp(radius, 1.0 - radius);
        (x - cx).powi(2) + (y - cy).powi(2) <= radius * radius
    };
    let rect = |x: f32, y: f32, l: f32, t: f32, r: f32, b: f32| x >= l && x < r && y >= t && y < b;
    let in_l = |x: f32, y: f32| rect(x, y, 0.24, 0.22, 0.38, 0.76) || rect(x, y, 0.24, 0.62, 0.70, 0.76);
    let in_corner = |x: f32, y: f32| rect(x, y, 0.52, 0.24, 0.76, 0.32) || rect(x, y, 0.68, 0.24, 0.76, 0.48);

    for py in 0..size {
        for px in 0..size {
            let mut acc = [0f32; 4];
            for sy in 0..SS {
                for sx in 0..SS {
                    let x = (px as f32 + (sx as f32 + 0.5) / SS as f32) / size as f32;
                    let y = (py as f32 + (sy as f32 + 0.5) / SS as f32) / size as f32;
                    if !in_tile(x, y) {
                        continue;
                    }
                    let c = if white_only {
                        if !in_l(x, y) && !in_corner(x, y) {
                            continue;
                        }
                        [0xFF, 0xFF, 0xFF]
                    } else if in_l(x, y) {
                        yellow
                    } else if in_corner(x, y) {
                        white
                    } else {
                        tile
                    };
                    acc[0] += c[0] as f32;
                    acc[1] += c[1] as f32;
                    acc[2] += c[2] as f32;
                    acc[3] += 1.0;
                }
            }
            let i = ((py * size + px) * 4) as usize;
            if acc[3] > 0.0 {
                out[i] = (acc[0] / acc[3]) as u8;
                out[i + 1] = (acc[1] / acc[3]) as u8;
                out[i + 2] = (acc[2] / acc[3]) as u8;
                out[i + 3] = (acc[3] / (SS * SS) as f32 * 255.0).round() as u8;
            }
        }
    }
    out
}
