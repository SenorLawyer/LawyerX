//! Stitching for scrolling capture: frames of the same area, taken after each scroll, are
//! joined into one tall image.
//!
//! Each row is reduced to a 64-bit hash. Rows that are identical at the same place in two
//! consecutive frames at the top and bottom are the fixed parts of the page (a sticky
//! header, a toolbar, a status bar): they are kept once and never used for matching.
//! Between them, the scroll distance is the shift that lines up the most rows of the
//! previous frame with the new one; only the rows that shift reveals are appended.

use crate::bitmap::Bitmap;

/// Columns at the right edge left out of matching: a window's scrollbar sits there and does
/// not move with the content (its thumb does, a little, every step).
fn ignored_right(width: u32) -> usize {
    (width / 10).min(40) as usize
}

fn row_hashes(b: &Bitmap) -> Vec<u64> {
    let used = (b.width() as usize - ignored_right(b.width())) * 4;
    (0..b.height())
        .map(|y| {
            // FNV-1a over the row, 8 bytes at a time.
            let mut h = 0xcbf2_9ce4_8422_2325u64;
            for c in b.row(y)[..used].chunks(8) {
                let mut v = [0u8; 8];
                v[..c.len()].copy_from_slice(c);
                h = (h ^ u64::from_le_bytes(v)).wrapping_mul(0x0000_0100_0000_01b3);
            }
            h
        })
        .collect()
}

/// How a new frame relates to the previous one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Match {
    /// Rows fixed at the top (same place in both frames).
    pub header: u32,
    /// Rows fixed at the bottom.
    pub footer: u32,
    /// How far the content between them moved up, in rows. 0: nothing moved (the end).
    pub scrolled: u32,
}

/// Finds the scroll between two frames of the same size. `None` when they cannot be lined
/// up (the content jumped, or the frames are unrelated).
pub fn find_scroll(prev: &Bitmap, next: &Bitmap) -> Option<Match> {
    if prev.width() != next.width() || prev.height() != next.height() || prev.height() < 8 {
        return None;
    }
    let (a, b) = (row_hashes(prev), row_hashes(next));
    let h = a.len();
    if a == b {
        return Some(Match { header: 0, footer: 0, scrolled: 0 });
    }
    let header = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let footer = a.iter().rev().zip(b.iter().rev()).take(h - header).take_while(|(x, y)| x == y).count();
    let (top, bottom) = (header, h - footer);
    let body = bottom - top;
    if body < 4 {
        return None;
    }
    // Rows that repeat a lot (blank lines) say nothing about position; weigh by rarity.
    let mut counts = std::collections::HashMap::<u64, u32>::new();
    for &r in &a[top..bottom] {
        *counts.entry(r).or_default() += 1;
    }
    let weight = |r: u64| -> u32 {
        match counts.get(&r) {
            Some(1) => 4,
            Some(n) if *n <= 3 => 2,
            Some(_) => 0,
            None => 0,
        }
    };
    // Enough overlap to be sure, without refusing big scrolls on tall frames.
    let min_overlap = (body / 8).clamp(3, 16);
    let mut best: Option<(u32, usize)> = None;
    for shift in 1..=(body - min_overlap) {
        // prev[top + shift + i] should equal next[top + i].
        let overlap = body - shift;
        let mut score = 0u32;
        let mut mismatches = 0usize;
        for i in 0..overlap {
            let (p, n) = (a[top + shift + i], b[top + i]);
            if p == n {
                score += weight(p);
            } else {
                mismatches += 1;
                // Allow a few changed rows (a blinking caret, a hover highlight).
                if mismatches * 20 > overlap {
                    score = 0;
                    break;
                }
            }
        }
        if score > 0 && best.is_none_or(|(s, _)| score > s) {
            best = Some((score, shift));
        }
    }
    best.map(|(_, shift)| Match { header: header as u32, footer: footer as u32, scrolled: shift as u32 })
}

/// Builds the tall image as frames arrive.
pub struct Stitcher {
    width: u32,
    height: u32,
    /// Rows of the result so far, without the footer.
    rows: Vec<u8>,
    last: Bitmap,
    footer: u32,
    pub frames: u32,
}

impl Stitcher {
    pub fn new(first: Bitmap) -> Self {
        let (w, h) = (first.width(), first.height());
        Self { width: w, height: h, rows: first.bgra().to_vec(), last: first, footer: 0, frames: 1 }
    }

    /// Adds the frame taken after the next scroll. Returns what was matched; `scrolled == 0`
    /// means the page did not move, which is how the end of a page shows itself.
    pub fn push(&mut self, next: Bitmap) -> Option<Match> {
        let m = find_scroll(&self.last, &next)?;
        if m.scrolled > 0 {
            let stride = self.width as usize * 4;
            let h = self.height;
            // `rows` ends at the previous frame's row `h - self.footer`. Make it end at row
            // `h - m.footer` of that frame instead: drop rows that turn out to be fixed, or
            // add back rows that were fixed before and are content now. (Rows that only
            // looked fixed, like blank lines that happened to line up, come out right
            // either way.)
            if m.footer > self.footer {
                self.rows.truncate(self.rows.len() - (m.footer - self.footer) as usize * stride);
            } else {
                for y in h - self.footer..h - m.footer {
                    self.rows.extend_from_slice(self.last.row(y));
                }
            }
            // Then the rows the scroll revealed, above the new frame's fixed bottom.
            for y in h - m.footer - m.scrolled..h - m.footer {
                self.rows.extend_from_slice(next.row(y));
            }
            self.footer = m.footer;
            self.frames += 1;
        }
        self.last = next;
        Some(m)
    }

    /// Height of the image so far, fixed bottom part included.
    pub fn height(&self) -> u32 {
        (self.rows.len() / (self.width as usize * 4)) as u32 + self.footer
    }

    /// The finished image, at most `max` rows: the top of the page, then the fixed bottom
    /// part (which a plain crop would cut off).
    #[cfg(test)]
    pub fn finish_within(self, max: u32) -> Bitmap {
        let footer = self.footer.min(max);
        let full = self.finish();
        if full.height() <= max {
            return full;
        }
        let w = full.width() as i32;
        let mut out = full.crop(crate::geom::Rect::new(0, 0, w, (max - footer) as i32));
        if footer > 0 {
            let bottom = full.crop(crate::geom::Rect::new(0, (full.height() - footer) as i32, w, footer as i32));
            let mut joined = Bitmap::new(full.width(), max);
            joined.blit(&out, 0, 0);
            joined.blit(&bottom, 0, (max - footer) as i32);
            out = joined;
        }
        out
    }

    /// The finished image: everything stitched, with the fixed bottom part once at the end.
    pub fn finish(mut self) -> Bitmap {
        for y in self.height - self.footer..self.height {
            self.rows.extend_from_slice(self.last.row(y));
        }
        let h = (self.rows.len() / (self.width as usize * 4)) as u32;
        Bitmap::from_bgra(self.width, h, self.rows).expect("rows are whole")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A long page: varied rows (like lines of text) so every position is distinct.
    fn page(w: u32, h: u32) -> Bitmap {
        let mut b = Bitmap::filled(w, h, [250, 250, 250, 255]);
        let mut seed = 7u32;
        for y in 0..h {
            if y % 18 < 12 {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                let len = 40 + (seed >> 16) % (w - 60);
                for x in 10..10 + len {
                    let ink = ((x * 7 + y * 3 + (seed >> 8)) % 200) as u8;
                    b.set_pixel(x, y, [ink, ink, ink, 255]);
                }
            }
        }
        b
    }

    /// What a viewport `vh` tall shows at scroll position `top`, with fixed bars.
    fn view(p: &Bitmap, top: u32, vh: u32, header: u32, footer: u32) -> Bitmap {
        let mut v = p.crop(crate::geom::Rect::new(0, top as i32, p.width() as i32, vh as i32));
        for y in 0..header {
            for x in 0..v.width() {
                v.set_pixel(x, y, [40, 90, 200, 255]);
            }
        }
        for y in vh - footer..vh {
            for x in 0..v.width() {
                v.set_pixel(x, y, [60, 60, 60, 255]);
            }
        }
        v
    }

    #[test]
    fn finds_the_scroll_distance() {
        let p = page(300, 2000);
        let m = find_scroll(&view(&p, 0, 400, 0, 0), &view(&p, 137, 400, 0, 0)).unwrap();
        assert_eq!(m, Match { header: 0, footer: 0, scrolled: 137 });
        let same = view(&p, 50, 400, 0, 0);
        assert_eq!(find_scroll(&same, &same).unwrap().scrolled, 0, "no movement is the end");
    }

    #[test]
    fn stitches_a_page_exactly_without_bars() {
        let p = page(320, 1500);
        let vh = 500;
        let mut s = Stitcher::new(view(&p, 0, vh, 0, 0));
        let mut top = 0;
        for step in [180, 180, 220, 200, 180] {
            top += step;
            s.push(view(&p, top, vh, 0, 0)).unwrap();
        }
        let out = s.finish();
        assert_eq!(out.height(), top + vh);
        assert_eq!(out, p.crop(crate::geom::Rect::new(0, 0, 320, (top + vh) as i32)));
    }

    #[test]
    fn keeps_a_sticky_header_and_footer_once() {
        let p = page(320, 1800);
        let (vh, hd, ft) = (500, 40, 30);
        let mut s = Stitcher::new(view(&p, 0, vh, hd, ft));
        let mut top = 0;
        for _ in 0..4 {
            top += 210;
            let m = s.push(view(&p, top, vh, hd, ft)).unwrap();
            assert_eq!((m.header, m.footer, m.scrolled), (hd, ft, 210));
        }
        // The end: the same view again.
        assert_eq!(s.push(view(&p, top, vh, hd, ft)).unwrap().scrolled, 0);
        let out = s.finish();
        // Header once, the page body under it, footer once.
        assert_eq!(out.height(), hd + (top + vh - hd - ft) + ft);
        let body = p.crop(crate::geom::Rect::new(0, hd as i32, 320, (top + vh - hd - ft) as i32));
        assert_eq!(out.crop(crate::geom::Rect::new(0, hd as i32, 320, body.height() as i32)), body);
        assert_eq!(out.pixel(5, 0), [40, 90, 200, 255]);
        assert_eq!(out.pixel(5, out.height() - 1), [60, 60, 60, 255]);
    }

    #[test]
    fn unrelated_frames_are_refused() {
        let (a, b) = (page(300, 400), Bitmap::filled(300, 400, [10, 200, 30, 255]));
        assert_eq!(find_scroll(&a, &b), None);
    }

    #[test]
    fn random_scrolls_and_bars_rebuild_the_page() {
        let mut seed = 99u32;
        let mut next = |n: u32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) % n
        };
        for _ in 0..20 {
            let p = page(240, 2400);
            let vh = 300 + next(300);
            let (hd, ft) = if next(2) == 0 { (0, 0) } else { (10 + next(40), 10 + next(40)) };
            let mut s = Stitcher::new(view(&p, 0, vh, hd, ft));
            let mut top = 0;
            while top + vh < p.height() {
                let step = (40 + next(vh - hd - ft - 60)).min(p.height() - vh - top);
                top += step;
                let m = s.push(view(&p, top, vh, hd, ft)).expect("frames line up");
                assert_eq!(m.scrolled, step, "vh {vh} bars {hd}/{ft}");
            }
            let out = s.finish();
            assert_eq!(out.height(), top + vh, "vh {vh} bars {hd}/{ft}");
            let body = p.crop(crate::geom::Rect::new(0, hd as i32, 240, (top + vh - hd - ft) as i32));
            assert_eq!(out.crop(crate::geom::Rect::new(0, hd as i32, 240, body.height() as i32)), body, "vh {vh} bars {hd}/{ft}");
        }
    }

    #[test]
    fn a_moving_scrollbar_thumb_does_not_break_matching() {
        let p = page(400, 1600);
        let vh = 400;
        let with_bar = |top: u32| {
            let mut v = view(&p, top, vh, 0, 0);
            // A 16 px scrollbar at the right; the thumb moves with the scroll position.
            let thumb = top * vh / p.height();
            for y in 0..vh {
                let on = y >= thumb && y < thumb + vh * vh / p.height();
                for x in 384..400 {
                    v.set_pixel(x, y, if on { [120, 120, 120, 255] } else { [230, 230, 230, 255] });
                }
            }
            v
        };
        let mut s = Stitcher::new(with_bar(0));
        let mut top = 0;
        for _ in 0..4 {
            top += 230;
            assert_eq!(s.push(with_bar(top)).expect("lines up despite the thumb").scrolled, 230);
        }
        assert_eq!(s.finish().height(), top + vh);
    }

    #[test]
    fn capping_the_height_keeps_the_footer() {
        let p = page(240, 2000);
        let (vh, ft) = (300, 20);
        let mut s = Stitcher::new(view(&p, 0, vh, 0, ft));
        for k in 1..6 {
            s.push(view(&p, k * 200, vh, 0, ft)).unwrap();
        }
        let out = s.finish_within(700);
        assert_eq!(out.height(), 700);
        assert_eq!(out.pixel(5, 699), [60, 60, 60, 255], "footer at the bottom");
        assert_eq!(out.crop(crate::geom::Rect::new(0, 0, 240, 680)), p.crop(crate::geom::Rect::new(0, 0, 240, 680)));
    }
}