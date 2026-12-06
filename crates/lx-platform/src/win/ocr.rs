//! Windows OCR through `Windows.Media.Ocr`. Runs entirely on this machine: the engine
//! and its language packs ship with Windows, nothing is sent anywhere.
//!
//! Caller-visible limits: images larger than `OcrEngine::MaxImageDimension` on a side
//! are tiled, and lines are then returned tile by tile (row-major), so text in a later
//! tile follows all text of an earlier one; a token wider than the tile overlap
//! (512 px) that sits on a seam can come back as two pieces. Words of a line joined
//! across a seam are ordered left to right.
//!
//! The engine uses one core, so `recognize` reads large images in up to four horizontal
//! bands on separate threads (a full 2560x1440 screen: 100 ms against 240-257 ms) and puts
//! the lines back in the order one pass gives (`reading_order`, checked against one pass
//! on several layouts). A line taller than the band overlap (200 px) that sits on a band
//! seam can come back as two pieces.

use std::cell::Cell;
use std::fmt;

use lx_core::ocr::{OcrLine, OcrResult, OcrWord};
use lx_core::{Bitmap, Rect};
use windows::core::{Interface, HSTRING};
use windows::Globalization::Language;
use windows::Graphics::Imaging::{
    BitmapAlphaMode, BitmapBufferAccessMode, BitmapPixelFormat, SoftwareBitmap,
};
use windows::Media::Ocr::OcrEngine;
use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
use windows::Win32::System::WinRT::{IMemoryBufferByteAccess, RoInitialize, RO_INIT_MULTITHREADED};

#[derive(Debug)]
pub enum OcrError {
    /// No OCR language pack is installed, or the requested language has none.
    NoLanguage,
    /// The bitmap has no pixels.
    Empty,
    Engine(String),
}

impl fmt::Display for OcrError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OcrError::NoLanguage => {
                write!(f, "no OCR language is installed for the requested language")
            }
            OcrError::Empty => write!(f, "the image is empty"),
            OcrError::Engine(e) => write!(f, "OCR engine error: {e}"),
        }
    }
}

impl std::error::Error for OcrError {}

impl From<windows::core::Error> for OcrError {
    fn from(e: windows::core::Error) -> Self {
        OcrError::Engine(e.to_string())
    }
}

/// BCP-47 tags of the OCR languages installed on this machine, e.g. ["en-US", "nl-NL"].
#[cfg(test)]
pub fn available_languages() -> Vec<String> {
    ensure_apartment();
    let Ok(list) = OcrEngine::AvailableRecognizerLanguages() else {
        return Vec::new();
    };
    let n = list.Size().unwrap_or(0);
    (0..n)
        .filter_map(|i| list.GetAt(i).ok())
        .filter_map(|l| l.LanguageTag().ok())
        .map(|t| t.to_string())
        .collect()
}

/// Recognises text. `language` is a BCP-47 tag; `None` means the user's profile languages
/// (falling back to the first installed OCR language when none of those has a pack).
/// Blocking; call it from a worker thread, never the UI thread.
/// Large images are read in bands on up to four cores, for someone waiting on the text.
pub fn recognize(bitmap: &Bitmap, language: Option<&str>) -> Result<OcrResult, OcrError> {
    recognize_on(bitmap, language, true)
}

/// The same result on one core: for work nobody waits on (indexing history), where the
/// bands' extra work (about 60% more CPU in all for a full screen) buys nothing.
pub fn recognize_in_background(bitmap: &Bitmap, language: Option<&str>) -> Result<OcrResult, OcrError> {
    recognize_on(bitmap, language, false)
}

fn recognize_on(bitmap: &Bitmap, language: Option<&str>, parallel: bool) -> Result<OcrResult, OcrError> {
    if bitmap.width() == 0 || bitmap.height() == 0 {
        return Err(OcrError::Empty);
    }
    ensure_apartment();
    let engine = create_engine(language)?;
    let max = OcrEngine::MaxImageDimension()?;
    let upscale = choose_upscale(bitmap);
    let bands = if parallel { parallel_bands(bitmap.width(), bitmap.height(), upscale.factor()) } else { 1 };
    recognize_tiles(&engine, bitmap, max, upscale, bands)
}

/// Whether the pixels are enlarged before recognition.
///
/// Measured with ClearType Segoe UI, share of words recognised (`upscale_measurement`):
///
/// | font px | 1x   | 2x nearest | 2x bilinear |
/// |---------|------|------------|-------------|
/// | 9       | 10%  | 45%        | 78%         |
/// | 10      | 18%  | 62%        | 92%         |
/// | 11-14   | 98-100% | 92-100% | 100%        |
///
/// Below about 11 px the engine misses most words, and 2x bilinear recovers them while
/// never doing worse at larger sizes. Nearest is worse because it turns ClearType
/// colour fringes and stair-stepped edges into 2 px blocks the engine reads as noise;
/// bilinear looks like the same text rendered larger.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Upscale {
    None,
    Bilinear2x,
}

impl Upscale {
    fn factor(self) -> u32 {
        match self {
            Upscale::None => 1,
            Upscale::Bilinear2x => 2,
        }
    }
}

/// Images up to this many pixels are always recognised at 2x. Covers a full 1920x1080
/// screen and any region selection that size or smaller.
///
/// The decision cannot come from the text itself: at 9-10 px a 1x pass finds so few
/// words, with box heights overlapping those of 12 px text, that "small text present"
/// cannot be told apart from "little text present". 2x costs about 2.2x the time
/// (2560x1440 dense text, release build: about 220 ms vs 480 ms), affordable for the
/// regions people copy text from; larger captures (full multi-monitor shots, scrolling
/// captures) stay at 1x so history indexing does not double.
const UPSCALE_MAX_PIXELS: u64 = 2_100_000;

fn choose_upscale(bitmap: &Bitmap) -> Upscale {
    if bitmap.width() as u64 * bitmap.height() as u64 <= UPSCALE_MAX_PIXELS {
        Upscale::Bilinear2x
    } else {
        Upscale::None
    }
}

thread_local! {
    static APARTMENT: Cell<bool> = const { Cell::new(false) };
}

/// Callers are worker threads that never touched WinRT. Joining the MTA is what WinRT
/// objects need there. A thread that already is an STA (RPC_E_CHANGED_MODE) can still
/// use the engine, because OcrEngine is agile. There is deliberately no matching
/// RoUninitialize: it would have to run after every WinRT object on the thread is
/// released, and a thread exiting with the MTA joined is harmless.
fn ensure_apartment() {
    APARTMENT.with(|done| {
        if done.get() {
            return;
        }
        match unsafe { RoInitialize(RO_INIT_MULTITHREADED) } {
            Ok(()) => {}
            Err(e) if e.code() == RPC_E_CHANGED_MODE => {}
            Err(e) => log::warn!("RoInitialize failed: {e}"),
        }
        done.set(true);
    });
}

fn create_engine(language: Option<&str>) -> Result<OcrEngine, OcrError> {
    match language {
        Some(tag) => {
            let lang =
                Language::CreateLanguage(&HSTRING::from(tag)).map_err(|_| OcrError::NoLanguage)?;
            if !OcrEngine::IsLanguageSupported(&lang).unwrap_or(false) {
                return Err(OcrError::NoLanguage);
            }
            // A null engine comes back as an error with no code, which also means
            // "no pack for this language".
            OcrEngine::TryCreateFromLanguage(&lang).map_err(|_| OcrError::NoLanguage)
        }
        None => {
            if let Ok(engine) = OcrEngine::TryCreateFromUserProfileLanguages() {
                return Ok(engine);
            }
            // Profile languages without a pack (say, nl-NL only, with en-US installed)
            // should still get text out rather than an error.
            let list = OcrEngine::AvailableRecognizerLanguages()?;
            if list.Size()? == 0 {
                return Err(OcrError::NoLanguage);
            }
            OcrEngine::TryCreateFromLanguage(&list.GetAt(0)?).map_err(|_| OcrError::NoLanguage)
        }
    }
}

/// One piece of the image recognised on its own. `src` is in input pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Tile {
    src: Rect,
    /// Index of the tile's row and column, used to tell interior edges from image edges.
    col: usize,
    row: usize,
}

/// Overlap between neighbouring tiles, in input pixels. A word survives a seam intact
/// only if it fits inside the overlap, so this has to exceed the widest normal word and
/// the tallest line: 512 px covers a 40-character word at 20 px text or a 300 px
/// heading line. Longer tokens (long URLs) may come back in two pieces.
const OVERLAP: u32 = 512;

/// Splits `len` pixels into spans of at most `max` pixels that overlap by at least
/// `overlap`, spread evenly so no tile is a thin sliver.
fn plan_spans(len: u32, max: u32, overlap: u32) -> Vec<(u32, u32)> {
    if len <= max {
        return vec![(0, len)];
    }
    let overlap = overlap.min(max / 4);
    let step = max - overlap;
    let n = (len - overlap).div_ceil(step);
    let span = (len + (n - 1) * overlap).div_ceil(n).min(max);
    (0..n)
        .map(|i| {
            let start = ((len - span) as u64 * i as u64 / (n - 1) as u64) as u32;
            (start, span)
        })
        .collect()
}

/// Overlap between bands that exist only to spread the work over cores. Only lines cross
/// these seams sideways, so it has to exceed the tallest line, not the widest word: 200
/// input pixels covers headings up to about 150 px text.
const BAND_OVERLAP: u32 = 200;

/// How many horizontal bands to recognise on separate threads. The engine uses one core
/// (`ocr_parallel_probe`: CPU time equals wall time), and four bands of a 2560x1440
/// screen take 100 ms against 232 ms in one pass; more bands gained little. Each band
/// gets at least ~0.9 MP of engine pixels and is at least twice the overlap tall, so
/// small selections stay in one pass.
fn parallel_bands(width: u32, height: u32, scale: u32) -> u32 {
    let engine_px = width as u64 * height as u64 * (scale * scale) as u64;
    let by_work = (engine_px / 900_000) as u32;
    let by_height = height.saturating_sub(BAND_OVERLAP) / BAND_OVERLAP;
    let cores = std::thread::available_parallelism().map(|n| n.get() as u32).unwrap_or(4);
    by_work.min(by_height).min(cores).clamp(1, 4)
}

/// `n` spans of equal length covering `len` and overlapping by `overlap`.
fn even_spans(len: u32, n: u32, overlap: u32) -> Vec<(u32, u32)> {
    if n <= 1 {
        return vec![(0, len)];
    }
    let span = (len + (n - 1) * overlap).div_ceil(n).min(len);
    (0..n).map(|i| (((len - span) as u64 * i as u64 / (n - 1) as u64) as u32, span)).collect()
}

fn plan_tiles(width: u32, height: u32, max_side: u32, bands: u32) -> Vec<Tile> {
    let cols = plan_spans(width, max_side, OVERLAP);
    let rows = if bands > 1 {
        // At least as many rows as the size limit needs; with the smaller overlap each
        // is then no taller than a size-limited row would be.
        let n = bands.max(plan_spans(height, max_side, OVERLAP).len() as u32);
        even_spans(height, n, BAND_OVERLAP)
    } else {
        plan_spans(height, max_side, OVERLAP)
    };
    let mut tiles = Vec::with_capacity(cols.len() * rows.len());
    for (row, &(y, h)) in rows.iter().enumerate() {
        for (col, &(x, w)) in cols.iter().enumerate() {
            tiles.push(Tile {
                src: Rect::new(x as i32, y as i32, w as i32, h as i32),
                col,
                row,
            });
        }
    }
    tiles
}

/// A word as one tile reported it, already in input-image pixels.
struct TileWord {
    text: String,
    rect: Rect,
    tile: usize,
    line: usize,
}

/// `recognize` on a given engine, as the tests and benchmarks use it.
#[cfg(test)]
fn recognize_with(
    engine: &OcrEngine,
    bitmap: &Bitmap,
    max_dim: u32,
    upscale: Upscale,
) -> Result<OcrResult, OcrError> {
    let s = upscale.factor();
    let bands = parallel_bands(bitmap.width(), bitmap.height(), s);
    recognize_tiles(engine, bitmap, max_dim, upscale, bands)
}

fn recognize_tiles(
    engine: &OcrEngine,
    bitmap: &Bitmap,
    max_dim: u32,
    upscale: Upscale,
    bands: u32,
) -> Result<OcrResult, OcrError> {
    let s = upscale.factor();
    let tiles = plan_tiles(bitmap.width(), bitmap.height(), max_dim / s, bands);
    let read = |engine: &OcrEngine, ti: usize| -> Result<Vec<TileWord>, OcrError> {
        let tile = &tiles[ti];
        let sb = fill_software_bitmap(bitmap, tile.src, upscale)?;
        let result = engine.RecognizeAsync(&sb)?.get()?;
        let lines = result.Lines()?;
        let mut words = Vec::new();
        for li in 0..lines.Size()? {
            let line = lines.GetAt(li)?;
            let ws = line.Words()?;
            for wi in 0..ws.Size()? {
                let w = ws.GetAt(wi)?;
                let r = w.BoundingRect()?;
                let Some(rect) = to_source_rect(r, tile.src, s, bitmap.bounds()) else {
                    continue;
                };
                words.push(TileWord {
                    text: w.Text()?.to_string(),
                    rect,
                    tile: ti,
                    line: li as usize,
                });
            }
        }
        Ok(words)
    };
    type Read = Result<Vec<TileWord>, OcrError>;
    let language_of = engine.RecognizerLanguage()?;
    let workers = (bands as usize).min(tiles.len());
    let per_tile: Vec<Read> = if workers <= 1 {
        (0..tiles.len()).map(|ti| read(engine, ti)).collect()
    } else {
        // One engine per thread (creating one costs about 0.4 ms); tiles are handed out
        // in order and results put back in tile order, which `stitch` relies on.
        let tag = language_of.LanguageTag()?;
        let next = std::sync::atomic::AtomicUsize::new(0);
        let count = tiles.len();
        let mut slots: Vec<Option<Read>> = (0..count).map(|_| None).collect();
        let done: Vec<Vec<(usize, Read)>> = std::thread::scope(|sc| {
            let handles: Vec<_> = (0..workers)
                .map(|_| {
                    let (tag, next, read) = (tag.clone(), &next, &read);
                    sc.spawn(move || {
                        ensure_apartment();
                        let mut out = Vec::new();
                        let engine = Language::CreateLanguage(&tag).and_then(|l| OcrEngine::TryCreateFromLanguage(&l));
                        loop {
                            let ti = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            if ti >= count {
                                break;
                            }
                            out.push((ti, engine.as_ref().map_err(|e| OcrError::Engine(e.to_string())).and_then(|e| read(e, ti))));
                        }
                        out
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().expect("OCR worker panicked")).collect()
        });
        for (ti, r) in done.into_iter().flatten() {
            slots[ti] = Some(r);
        }
        slots.into_iter().map(|r| r.expect("every tile read")).collect()
    };
    let mut words = Vec::new();
    for r in per_tile {
        words.extend(r?);
    }
    let language = language_of.LanguageTag()?.to_string();
    let lines = if tiles.len() == 1 {
        single_tile_lines(words)
    } else if bands > 1 && tiles.iter().all(|t| t.col == 0) {
        reading_order(&tiles, stitch(&tiles, words))
    } else {
        stitch(&tiles, words)
    };
    Ok(OcrResult { lines, language })
}

/// Puts lines read in horizontal bands back into the order one pass over the whole image
/// gives. The engine reads a page block by block (a column, a paragraph), each top to
/// bottom; bands cut every block at each seam, so band-by-band order would interleave
/// columns. Within a band the engine's order is kept and split into blocks (runs of lines
/// that follow one another down the page); a block that reaches the seam is chained to the
/// block that continues it in the next band; chains are then read in the order they first
/// appear.
fn reading_order(tiles: &[Tile], lines: Vec<OcrLine>) -> Vec<OcrLine> {
    let rect = |l: &OcrLine| l.words.iter().fold(Rect::default(), |a, w| a.union(&w.rect));
    let n = tiles.len();
    // The core of band k (the half of each overlap nearest to it) decides which band a
    // line belongs to. `stitch` keeps lines in band, then engine, order.
    let core_top = |k: usize| if k == 0 { i32::MIN } else { (tiles[k - 1].src.bottom() + tiles[k].src.y) / 2 };
    let band_of = |r: &Rect| (0..n).rev().find(|&k| r.center().y >= core_top(k)).unwrap_or(0);
    let x_overlap = |a: &Rect, b: &Rect| a.right().min(b.right()) - a.x.max(b.x);

    // Blocks: (band, rect of the block, first line rect, last line rect, line indices).
    struct Block {
        band: usize,
        span: Rect,
        first: Rect,
        last: Rect,
        lines: Vec<usize>,
    }
    let mut blocks: Vec<Block> = Vec::new();
    for (i, l) in lines.iter().enumerate() {
        let r = rect(l);
        let band = band_of(&r);
        // The engine's next line in the same band, further down, in the same column.
        let follows = blocks.last().is_some_and(|b| b.band == band && r.y >= b.last.y && x_overlap(&b.span, &r) > 0);
        if follows {
            let b = blocks.last_mut().unwrap();
            b.span = b.span.union(&r);
            b.last = r;
            b.lines.push(i);
        } else {
            blocks.push(Block { band, span: r, first: r, last: r, lines: vec![i] });
        }
    }
    // Each block continues the most recent earlier block that is still open, lies above it
    // and overlaps it sideways: the same column, cut by a seam or interrupted by a line
    // of another column.
    let mut next: Vec<Option<usize>> = vec![None; blocks.len()];
    let mut has_prev = vec![false; blocks.len()];
    for b in 0..blocks.len() {
        let continues = (0..b).rev().find(|&a| next[a].is_none() && blocks[a].last.y <= blocks[b].first.y && x_overlap(&blocks[a].span, &blocks[b].span) > 0);
        if let Some(a) = continues {
            next[a] = Some(b);
            has_prev[b] = true;
        }
    }
    let mut slots: Vec<Option<OcrLine>> = lines.into_iter().map(Some).collect();
    let mut out = Vec::with_capacity(slots.len());
    for (start, _) in has_prev.iter().enumerate().filter(|(_, &p)| !p) {
        let mut at = Some(start);
        while let Some(b) = at {
            out.extend(blocks[b].lines.iter().filter_map(|&i| slots[i].take()));
            at = next[b];
        }
    }
    out
}

/// Rounds outward so the rectangle covers every pixel the engine's box touches, then
/// clamps to the image. Rotated text still has an axis-aligned box here, which is all
/// callers use; the reported text angle is ignored.
fn to_source_rect(
    r: windows::Foundation::Rect,
    tile: Rect,
    scale: u32,
    bounds: Rect,
) -> Option<Rect> {
    let s = scale as f32;
    let l = (r.X / s).floor() as i32 + tile.x;
    let t = (r.Y / s).floor() as i32 + tile.y;
    let rr = ((r.X + r.Width) / s).ceil() as i32 + tile.x;
    let b = ((r.Y + r.Height) / s).ceil() as i32 + tile.y;
    Rect::from_ltrb(l, t, rr, b).intersect(&bounds)
}

/// Copies `src` (optionally enlarged 2x) into a new Bgra8 SoftwareBitmap.
///
/// This is the one copy that cannot be avoided: SoftwareBitmap owns its pixel memory
/// and there is no way to wrap a caller's buffer. Writing straight into its locked
/// buffer folds cropping to the tile and upscaling into that same pass, so there is no
/// intermediate IBuffer or temporary Vec. Alpha is left as captured (often 0): with
/// `BitmapAlphaMode::Ignore` the engine does not look at it.
fn fill_software_bitmap(
    bitmap: &Bitmap,
    src: Rect,
    upscale: Upscale,
) -> windows::core::Result<SoftwareBitmap> {
    let s = upscale.factor() as i32;
    let (ow, oh) = (src.w * s, src.h * s);
    let sb =
        SoftwareBitmap::CreateWithAlpha(BitmapPixelFormat::Bgra8, ow, oh, BitmapAlphaMode::Ignore)?;
    {
        let buffer = sb.LockBuffer(BitmapBufferAccessMode::Write)?;
        let plane = buffer.GetPlaneDescription(0)?;
        let reference = buffer.CreateReference()?;
        let access: IMemoryBufferByteAccess = reference.cast()?;
        let mut ptr = std::ptr::null_mut();
        let mut cap = 0u32;
        unsafe { access.GetBuffer(&mut ptr, &mut cap)? };
        let dst = unsafe { std::slice::from_raw_parts_mut(ptr, cap as usize) };
        let dst = &mut dst[plane.StartIndex as usize..];
        let stride = plane.Stride as usize;
        match upscale {
            Upscale::None => copy_rows(bitmap, src, dst, stride),
            Upscale::Bilinear2x => bilinear_2x(bitmap, src, dst, stride),
        }
        // The engine refuses a bitmap whose buffer is still locked.
        drop(access);
        reference.Close()?;
        buffer.Close()?;
    }
    Ok(sb)
}

fn copy_rows(bitmap: &Bitmap, src: Rect, dst: &mut [u8], stride: usize) {
    let n = src.w as usize * 4;
    let x0 = src.x as usize * 4;
    for y in 0..src.h as usize {
        let row = bitmap.row(src.y as u32 + y as u32);
        dst[y * stride..y * stride + n].copy_from_slice(&row[x0..x0 + n]);
    }
}

/// Bilinear at exactly 2x: each output pixel sits a quarter pixel from its nearest
/// source pixel, so the weights are the fixed 9/3/3/1 sixteenths. Neighbours outside
/// the tile are read from the full image where they exist, so tiles join without a seam.
fn bilinear_2x(bitmap: &Bitmap, src: Rect, dst: &mut [u8], stride: usize) {
    let (iw, ih) = (bitmap.width() as i32, bitmap.height() as i32);
    let data = bitmap.bgra();
    let bs = bitmap.stride();
    let at = |x: i32, y: i32| -> usize {
        y.clamp(0, ih - 1) as usize * bs + x.clamp(0, iw - 1) as usize * 4
    };
    for oy in 0..(src.h * 2) {
        let sy = src.y + oy / 2;
        let ny = if oy % 2 == 0 { sy - 1 } else { sy + 1 };
        let out = &mut dst[oy as usize * stride..];
        for ox in 0..(src.w * 2) {
            let sx = src.x + ox / 2;
            let nx = if ox % 2 == 0 { sx - 1 } else { sx + 1 };
            let (a, b, c, d) = (at(sx, sy), at(nx, sy), at(sx, ny), at(nx, ny));
            let o = ox as usize * 4;
            for ch in 0..4 {
                let v = 9 * data[a + ch] as u32
                    + 3 * data[b + ch] as u32
                    + 3 * data[c + ch] as u32
                    + data[d + ch] as u32;
                out[o + ch] = ((v + 8) / 16) as u8;
            }
        }
    }
}

/// Two boxes are copies of one word when they share at least a third of the smaller
/// one. Plain intersection would also catch neighbouring words whose outward-rounded
/// boxes touch across a narrow space.
fn same_place(a: &Rect, b: &Rect) -> bool {
    a.intersect(b)
        .is_some_and(|i| i.area() * 3 >= a.area().min(b.area()))
}

fn single_tile_lines(words: Vec<TileWord>) -> Vec<OcrLine> {
    let mut lines: Vec<OcrLine> = Vec::new();
    let mut current = usize::MAX;
    for w in words {
        if w.line != current {
            lines.push(OcrLine::default());
            current = w.line;
        }
        lines.last_mut().unwrap().words.push(OcrWord {
            text: w.text,
            rect: w.rect,
        });
    }
    lines.retain(|l| !l.words.is_empty());
    lines
}

/// Joins the results of several tiles into one set of lines in input coordinates.
///
/// Each word in an overlap is seen by two tiles, and a word crossing a tile's inner
/// edge comes back truncated. Text cannot decide which copy to keep (the same word
/// legitimately repeats), so this is geometric. Every copy gets a rank: whole before
/// truncated, then inside its tile's core (the tile minus half the overlap on each
/// inner side) before outside, then earlier tile first. Copies are accepted best rank
/// first unless they overlap an accepted copy from another tile. Ranking, rather than
/// a hard "centre in core" rule, means a word that two tiles box a pixel apart on the
/// core line is neither duplicated nor lost, and a fragment with no whole copy (a
/// token wider than the overlap) is still kept.
///
/// Across horizontal seams the vertical tests use the engine's line box instead of
/// each word's: words of one line have different heights (ascenders, descenders), and
/// judging them one by one would split a line lying on the core line between tiles.
fn stitch(tiles: &[Tile], words: Vec<TileWord>) -> Vec<OcrLine> {
    let cols = tiles.iter().map(|t| t.col).max().unwrap_or(0) + 1;
    let rows = tiles.iter().map(|t| t.row).max().unwrap_or(0) + 1;
    let col_x: Vec<(i32, i32)> = (0..cols)
        .map(|c| (tiles[c].src.x, tiles[c].src.right()))
        .collect();
    let row_y: Vec<(i32, i32)> = (0..rows)
        .map(|r| (tiles[r * cols].src.y, tiles[r * cols].src.bottom()))
        .collect();

    let mut line_box: std::collections::HashMap<(usize, usize), Rect> = Default::default();
    for w in &words {
        let r = line_box.entry((w.tile, w.line)).or_default();
        *r = r.union(&w.rect);
    }
    // Horizontal extent from the word, vertical extent from its line.
    let judged = |w: &TileWord| -> Rect {
        let l = line_box[&(w.tile, w.line)];
        Rect::new(w.rect.x, l.y, w.rect.w, l.h)
    };

    // Core boundaries sit halfway through each overlap; outer image edges are open.
    let in_core = |t: &Tile, r: &Rect| -> bool {
        let p = r.center();
        (t.col == 0 || p.x >= (col_x[t.col - 1].1 + t.src.x) / 2)
            && (t.col + 1 == cols || p.x < (t.src.right() + col_x[t.col + 1].0) / 2)
            && (t.row == 0 || p.y >= (row_y[t.row - 1].1 + t.src.y) / 2)
            && (t.row + 1 == rows || p.y < (t.src.bottom() + row_y[t.row + 1].0) / 2)
    };
    // Engines leave a pixel or two of margin, so "touching" allows a little slack.
    const EDGE: i32 = 2;
    let cut = |t: &Tile, r: &Rect| -> bool {
        (t.col > 0 && r.x <= t.src.x + EDGE)
            || (t.col + 1 < cols && r.right() >= t.src.right() - EDGE)
            || (t.row > 0 && r.y <= t.src.y + EDGE)
            || (t.row + 1 < rows && r.bottom() >= t.src.bottom() - EDGE)
    };
    // Only copies touching an overlap band can have a twin in another tile.
    let in_band = |r: &Rect| -> bool {
        col_x.windows(2).any(|c| r.right() > c[1].0 && r.x < c[0].1)
            || row_y
                .windows(2)
                .any(|w| r.bottom() > w[1].0 && r.y < w[0].1)
    };

    let mut keep = vec![true; words.len()];
    let mut contested: Vec<(bool, bool, usize, usize)> = Vec::new();
    for (i, w) in words.iter().enumerate() {
        let t = &tiles[w.tile];
        let r = judged(w);
        if in_band(&r) {
            contested.push((cut(t, &r), !in_core(t, &r), w.tile, i));
        }
    }
    contested.sort_unstable();
    let mut accepted: Vec<usize> = Vec::new();
    for &(_, _, tile, i) in &contested {
        let clash = accepted
            .iter()
            .any(|&j| words[j].tile != tile && same_place(&words[j].rect, &words[i].rect));
        if clash {
            keep[i] = false;
        } else {
            accepted.push(i);
        }
    }

    // Group surviving words by the line the engine put them in, per tile.
    let mut groups: Vec<((usize, usize), Vec<OcrWord>)> = Vec::new();
    for (i, w) in words.into_iter().enumerate() {
        if !keep[i] {
            continue;
        }
        let key = (w.tile, w.line);
        match groups.last_mut() {
            Some((k, ws)) if *k == key => ws.push(OcrWord {
                text: w.text,
                rect: w.rect,
            }),
            _ => groups.push((
                key,
                vec![OcrWord {
                    text: w.text,
                    rect: w.rect,
                }],
            )),
        }
    }

    // A line crossing a vertical seam arrives as two groups from side-by-side tiles.
    // Join groups from different tiles that share most of a text band and nearly touch.
    let rects: Vec<Rect> = groups
        .iter()
        .map(|(_, ws)| ws.iter().fold(Rect::default(), |a, w| a.union(&w.rect)))
        .collect();
    let mut parent: Vec<usize> = (0..groups.len()).collect();
    fn root(p: &mut [usize], mut i: usize) -> usize {
        while p[i] != i {
            p[i] = p[p[i]];
            i = p[i];
        }
        i
    }
    for a in 0..groups.len() {
        for b in a + 1..groups.len() {
            let (ta, tb) = (&tiles[groups[a].0 .0], &tiles[groups[b].0 .0]);
            if ta.row != tb.row || ta.col.abs_diff(tb.col) != 1 {
                continue;
            }
            let (ra, rb) = (rects[a], rects[b]);
            let v = ra.bottom().min(rb.bottom()) - ra.y.max(rb.y);
            let h = ra.h.min(rb.h).max(1);
            let gap = ra.x.max(rb.x) - ra.right().min(rb.right());
            if v * 2 >= h && gap <= 2 * ra.h.max(rb.h) {
                let (x, y) = (root(&mut parent, a), root(&mut parent, b));
                parent[y.max(x)] = y.min(x);
            }
        }
    }
    let mut merged: Vec<Option<OcrLine>> = vec![None; groups.len()];
    let mut multi = vec![false; groups.len()];
    for (i, (_, ws)) in groups.into_iter().enumerate() {
        let r = root(&mut parent, i);
        multi[r] |= r != i;
        merged[r]
            .get_or_insert_with(OcrLine::default)
            .words
            .extend(ws);
    }
    // Groups are already in tile-then-engine order, and a merged line takes the slot of
    // its first piece, so reading order is kept.
    merged
        .into_iter()
        .enumerate()
        .filter_map(|(i, l)| {
            let mut l = l?;
            if multi[i] {
                l.words.sort_by_key(|w| w.rect.x);
            }
            Some(l)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;
    use windows::Win32::Foundation::{COLORREF, SIZE};
    use windows::Win32::Graphics::Gdi::*;

    /// Text to draw: top-left corner, font height in pixels, string.
    struct Item<'a> {
        x: i32,
        y: i32,
        px: i32,
        text: &'a str,
    }

    /// Draws black ClearType text on white into a memory DIB, the way text on a real
    /// screen is rendered, and returns the image plus each item's drawn extent.
    fn render(width: u32, height: u32, items: &[Item]) -> (Bitmap, Vec<Rect>) {
        unsafe {
            let dc = CreateCompatibleDC(None);
            let mut info = BITMAPINFO::default();
            info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = width as i32;
            info.bmiHeader.biHeight = -(height as i32);
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            info.bmiHeader.biCompression = BI_RGB.0;
            let mut bits = std::ptr::null_mut();
            let dib =
                CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
            let old_bmp = SelectObject(dc, dib.into());
            let len = width as usize * height as usize * 4;
            std::ptr::write_bytes(bits as *mut u8, 0xFF, len);
            SetTextColor(dc, COLORREF(0));
            SetBkMode(dc, TRANSPARENT);
            let mut rects = Vec::new();
            for it in items {
                let font = CreateFontW(
                    -it.px,
                    0,
                    0,
                    0,
                    FW_NORMAL.0 as i32,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET,
                    OUT_DEFAULT_PRECIS,
                    CLIP_DEFAULT_PRECIS,
                    CLEARTYPE_QUALITY,
                    DEFAULT_PITCH.0 as u32,
                    &HSTRING::from("Segoe UI"),
                );
                let old_font = SelectObject(dc, font.into());
                let w: Vec<u16> = it.text.encode_utf16().collect();
                let _ = TextOutW(dc, it.x, it.y, &w);
                let mut size = SIZE::default();
                let _ = GetTextExtentPoint32W(dc, &w, &mut size);
                rects.push(Rect::new(it.x, it.y, size.cx, size.cy));
                SelectObject(dc, old_font);
                let _ = DeleteObject(font.into());
            }
            let _ = GdiFlush();
            let data = std::slice::from_raw_parts(bits as *const u8, len).to_vec();
            SelectObject(dc, old_bmp);
            let _ = DeleteObject(dib.into());
            let _ = DeleteDC(dc);
            (Bitmap::from_bgra(width, height, data).unwrap(), rects)
        }
    }

    /// An English engine when one is installed, since the test text is English.
    fn test_language() -> Option<String> {
        let langs = available_languages();
        if langs.is_empty() {
            eprintln!("SKIP: no Windows OCR language is installed on this machine");
            return None;
        }
        Some(
            langs
                .iter()
                .find(|l| l.starts_with("en"))
                .unwrap_or(&langs[0])
                .clone(),
        )
    }

    fn norm(s: &str) -> String {
        s.chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(|c| c.to_lowercase())
            .collect()
    }

    /// Fraction of expected words found, each recognised word used at most once.
    fn recall(expected: &[&str], result: &OcrResult) -> f32 {
        let mut got: Vec<String> = result
            .lines
            .iter()
            .flat_map(|l| &l.words)
            .map(|w| norm(&w.text))
            .collect();
        let mut hit = 0;
        for e in expected {
            if let Some(i) = got.iter().position(|g| *g == norm(e)) {
                got.swap_remove(i);
                hit += 1;
            }
        }
        hit as f32 / expected.len() as f32
    }

    const SENTENCES: [&str; 6] = [
        "The quick brown fox jumps over the lazy dog",
        "Invoice number 48213 was paid on Monday",
        "Settings General Privacy Updates Network",
        "Please restart the application to continue",
        "Download complete open folder or cancel",
        "Search history and recent captures appear here",
    ];

    fn page(px: i32, width: u32) -> (Bitmap, Vec<Rect>, Vec<&'static str>) {
        let gap = px * 2;
        let items: Vec<Item> = SENTENCES
            .iter()
            .enumerate()
            .map(|(i, s)| Item {
                x: 16,
                y: 16 + i as i32 * gap,
                px,
                text: s,
            })
            .collect();
        let height = (32 + SENTENCES.len() as i32 * gap) as u32;
        let (bmp, rects) = render(width, height, &items);
        (bmp, rects, SENTENCES.to_vec())
    }

    /// Every recognised word that matches an expected word must lie inside the drawn
    /// extent of a line containing that word. 2 px of slack covers the engine's margin.
    fn assert_inside(result: &OcrResult, lines: &[&str], rects: &[Rect]) {
        for w in result.lines.iter().flat_map(|l| &l.words) {
            let n = norm(&w.text);
            let homes: Vec<Rect> = lines
                .iter()
                .zip(rects)
                .filter(|(l, _)| l.split(' ').any(|e| norm(e) == n))
                .map(|(_, r)| r.inflate(2))
                .collect();
            if homes.is_empty() {
                continue; // a misread; recall covers it
            }
            assert!(
                homes.iter().any(|h| h.contains_rect(&w.rect)),
                "word {:?} at {:?} lies outside its drawn line {:?}",
                w.text,
                w.rect,
                homes
            );
        }
    }

    fn words_of<'a>(lines: &[&'a str]) -> Vec<&'a str> {
        lines.iter().flat_map(|s| s.split(' ')).collect()
    }

    // Tolerance: at least 90% of expected words recognised exactly (case-insensitive,
    // punctuation ignored). That allows two or three misreads in a 40-word page without
    // letting a broken pipeline pass.
    const MIN_RECALL: f32 = 0.9;

    fn check_page(px: i32) {
        let Some(lang) = test_language() else { return };
        let (bmp, rects, lines) = page(px, 720);
        let r = recognize(&bmp, Some(&lang)).unwrap();
        let rec = recall(&words_of(&lines), &r);
        eprintln!(
            "{px} px text: recall {:.0}%, language {}",
            rec * 100.0,
            r.language
        );
        assert!(
            rec >= MIN_RECALL,
            "recall {rec} at {px} px; got:\n{}",
            r.text()
        );
        assert_eq!(r.language, lang);
        assert_inside(&r, &lines, &rects);
        for w in r.lines.iter().flat_map(|l| &l.words) {
            assert!(bmp.bounds().contains_rect(&w.rect) && !w.rect.is_empty());
        }
    }

    #[test]
    fn recognizes_normal_text() {
        check_page(20);
    }

    #[test]
    fn recognizes_small_text() {
        check_page(11);
        // 10 px only works because of the automatic 2x.
        check_page(10);
    }

    #[test]
    fn upscale_measurement() {
        let Some(lang) = test_language() else { return };
        ensure_apartment();
        let engine = create_engine(Some(&lang)).unwrap();
        let max = OcrEngine::MaxImageDimension().unwrap();
        for px in [8, 9, 10, 11, 12, 14] {
            let (bmp, _, lines) = page(px, 640);
            let expected = words_of(&lines);
            let mut out = format!("{px:>2} px:");
            for up in [Upscale::None, Upscale::Bilinear2x] {
                let t = Instant::now();
                let r = recognize_with(&engine, &bmp, max, up).unwrap();
                out += &format!(
                    "  {up:?} {:>3.0}% ({:.1} ms)",
                    recall(&expected, &r) * 100.0,
                    t.elapsed().as_secs_f64() * 1000.0
                );
            }
            eprintln!("{out}");
        }
    }

    /// Draws words around the first vertical tile seam of an image `width` wide and
    /// checks each is recognised once, inside its drawn extent, and that a sentence
    /// crossing the seam comes back as one line in order.
    fn column_seam_case(width: u32, expect: Upscale) {
        let Some(lang) = test_language() else { return };
        ensure_apartment();
        let max = OcrEngine::MaxImageDimension().unwrap();
        let height = 220;
        let probe = Bitmap::new(width, height);
        assert_eq!(
            choose_upscale(&probe),
            expect,
            "fixture takes the wrong path"
        );
        let spans = plan_spans(width, max / expect.factor(), OVERLAP);
        assert!(spans.len() >= 2);
        // The overlap between the first two tiles and its midpoint (the core line).
        let (b_left, a_right) = (spans[1].0 as i32, (spans[0].0 + spans[0].1) as i32);
        let mid = (b_left + a_right) / 2;
        // Every word is distinct so a duplicate shows up as a second match.
        let lines = [
            "alpha bravo charlie delta echo foxtrot golf hotel india juliet kilo lima",
            "mango",
            "papaya",
            "quince",
            "harbor window",
            "violet",
        ];
        let at = |x: i32, y: i32, text| Item { x, y, px: 20, text };
        let items = [
            at(b_left - 150, 10, lines[0]), // spans both tile edges and the core line
            at(a_right - 25, 50, lines[1]), // crosses the left tile's right edge
            at(b_left - 25, 90, lines[2]),  // crosses the right tile's left edge
            at(mid - 30, 130, lines[3]),    // centred on the core line
            at(40, 170, lines[4]),          // far inside the left tile
            at(width as i32 - 200, 170, lines[5]), // far inside the last tile
        ];
        let (bmp, rects) = render(width, height, &items);
        let t = Instant::now();
        let r = recognize(&bmp, Some(&lang)).unwrap();
        eprintln!(
            "seam image {width}x{height}, {expect:?}, {} tiles: {:.0} ms\n{}",
            spans.len(),
            t.elapsed().as_secs_f64() * 1000.0,
            r.text()
        );
        let all: Vec<String> = r
            .lines
            .iter()
            .flat_map(|l| &l.words)
            .map(|w| norm(&w.text))
            .collect();
        let expected = words_of(&lines);
        for e in &expected {
            let n = all.iter().filter(|g| **g == norm(e)).count();
            assert!(n <= 1, "{e:?} recognised {n} times: {all:?}");
        }
        let rec = recall(&expected, &r);
        assert!(rec >= MIN_RECALL, "recall {rec}: {all:?}");
        assert_inside(&r, &lines, &rects);
        let sentence = r
            .lines
            .iter()
            .find(|l| l.words.iter().any(|w| norm(&w.text) == "alpha"))
            .expect("sentence line missing");
        let got: Vec<String> = sentence.words.iter().map(|w| norm(&w.text)).collect();
        let want: Vec<String> = lines[0].split(' ').map(norm).collect();
        let same = got.iter().zip(&want).filter(|(a, b)| a == b).count();
        assert!(
            same as f32 >= want.len() as f32 * MIN_RECALL,
            "line split or reordered: {got:?}"
        );
    }

    #[test]
    fn words_on_tile_seams_appear_once() {
        let max = OcrEngine::MaxImageDimension().unwrap_or(10000);
        column_seam_case(max + 2000, Upscale::None);
    }

    /// Small enough to be upscaled, wide enough that the 2x image needs tiles.
    #[test]
    fn words_on_upscaled_tile_seams_appear_once() {
        let max = OcrEngine::MaxImageDimension().unwrap_or(10000);
        column_seam_case(max / 2 + 1000, Upscale::Bilinear2x);
    }

    /// A tall (scrolling) capture: dense lines run through a horizontal seam at several
    /// offsets, so some line always sits on the core line itself.
    #[test]
    fn lines_on_horizontal_seams_appear_once() {
        let Some(lang) = test_language() else { return };
        ensure_apartment();
        let max = OcrEngine::MaxImageDimension().unwrap();
        let (width, height) = (520, max + 2000);
        assert_eq!(choose_upscale(&Bitmap::new(1, 1)), Upscale::Bilinear2x);
        assert!(width as u64 * height as u64 > UPSCALE_MAX_PIXELS);
        let spans = plan_spans(height, max, OVERLAP);
        let (b_top, a_bottom) = (spans[1].0 as i32, (spans[0].0 + spans[0].1) as i32);
        const PITCH: i32 = 26;
        for offset in (0..PITCH).step_by(5) {
            let texts: Vec<String> = (0..((a_bottom - b_top + 300) / PITCH))
                .map(|i| format!("Row {} quick gypsy tall hop", 100 + i))
                .collect();
            let items: Vec<Item> = texts
                .iter()
                .enumerate()
                .map(|(i, t)| Item {
                    x: 12,
                    y: b_top - 150 + offset + i as i32 * PITCH,
                    px: 20,
                    text: t,
                })
                .collect();
            let (bmp, rects) = render(width, height, &items);
            let r = recognize(&bmp, Some(&lang)).unwrap();
            let refs: Vec<&str> = texts.iter().map(|s| s.as_str()).collect();
            assert_inside(&r, &refs, &rects);
            let mut found = 0;
            for t in &texts {
                let want: Vec<String> = t.split(' ').map(norm).collect();
                let hits: Vec<&OcrLine> = r
                    .lines
                    .iter()
                    .filter(|l| l.words.iter().any(|w| norm(&w.text) == want[1]))
                    .collect();
                assert!(
                    hits.len() <= 1,
                    "line {t:?} recognised {} times",
                    hits.len()
                );
                if let Some(l) = hits.first() {
                    let got: Vec<String> = l.words.iter().map(|w| norm(&w.text)).collect();
                    assert_eq!(got.len(), want.len(), "line {t:?} came back as {got:?}");
                    found += 1;
                }
            }
            assert!(
                found as f32 >= texts.len() as f32 * MIN_RECALL,
                "offset {offset}: only {found} of {} lines:\n{}",
                texts.len(),
                r.text()
            );
        }
    }

    /// Captures leave alpha undefined, usually 0. The engine must not treat that as
    /// transparent.
    #[test]
    fn ignores_alpha() {
        let Some(lang) = test_language() else { return };
        let (bmp, _, lines) = page(14, 720);
        let (w, h) = (bmp.width(), bmp.height());
        let mut data = bmp.into_bgra();
        for px in data.as_chunks_mut::<4>().0 {
            px[3] = 0;
        }
        let bmp = Bitmap::from_bgra(w, h, data).unwrap();
        let r = recognize(&bmp, Some(&lang)).unwrap();
        let rec = recall(&words_of(&lines), &r);
        assert!(rec >= MIN_RECALL, "recall {rec} with alpha 0");
    }

    /// A caller that already made its thread a single-threaded apartment must still
    /// get a result, not an error or a hang.
    #[test]
    fn works_on_a_single_threaded_apartment() {
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
        let Some(lang) = test_language() else { return };
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap() };
            let (bmp, _, lines) = page(18, 720);
            let r = recognize(&bmp, Some(&lang)).map(|r| recall(&words_of(&lines), &r));
            let _ = tx.send(r);
        });
        let r = rx
            .recv_timeout(std::time::Duration::from_secs(20))
            .expect("recognize hung on an STA thread");
        let rec = r.unwrap();
        assert!(rec >= MIN_RECALL, "recall {rec}");
    }

    #[test]
    fn empty_bitmap_is_an_error() {
        assert!(matches!(
            recognize(&Bitmap::new(0, 10), None),
            Err(OcrError::Empty)
        ));
        assert!(matches!(
            recognize(&Bitmap::new(10, 0), None),
            Err(OcrError::Empty)
        ));
    }

    #[test]
    fn missing_language_is_an_error() {
        if test_language().is_none() {
            return;
        }
        let r = recognize(&Bitmap::filled(32, 32, [255; 4]), Some("tlh-Latn"));
        assert!(matches!(r, Err(OcrError::NoLanguage)), "{r:?}");
    }

    #[test]
    fn blank_image_gives_empty_result() {
        if test_language().is_none() {
            return;
        }
        let r = recognize(&Bitmap::filled(300, 200, [255; 4]), None).unwrap();
        assert!(r.is_empty());
        assert!(!r.language.is_empty());
    }

    #[test]
    fn works_from_two_fresh_threads_at_once() {
        let Some(lang) = test_language() else { return };
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let handles: Vec<_> = (0..2)
            .map(|i| {
                let (lang, barrier) = (lang.clone(), barrier.clone());
                std::thread::spawn(move || {
                    let (bmp, _, lines) = page(18 + i, 720);
                    barrier.wait();
                    let r = recognize(&bmp, Some(&lang)).unwrap();
                    recall(&words_of(&lines), &r)
                })
            })
            .collect();
        for h in handles {
            let rec = h.join().unwrap();
            assert!(rec >= MIN_RECALL, "recall {rec}");
        }
    }

    #[test]
    fn timing_full_screen() {
        let Some(lang) = test_language() else { return };
        ensure_apartment();
        let t = Instant::now();
        let _ = create_engine(Some(&lang)).unwrap();
        eprintln!(
            "engine creation: {:.2} ms",
            t.elapsed().as_secs_f64() * 1000.0
        );
        let mut items = Vec::new();
        for row in 0..58 {
            for col in 0..4 {
                let text = SENTENCES[(row + col) % SENTENCES.len()];
                items.push(Item {
                    x: 10 + col as i32 * 640,
                    y: 6 + row as i32 * 24,
                    px: 14,
                    text,
                });
            }
        }
        let (bmp, _) = render(2560, 1440, &items);
        for _ in 0..2 {
            let t = Instant::now();
            let r = recognize(&bmp, Some(&lang)).unwrap();
            let n: usize = r.lines.iter().map(|l| l.words.len()).sum();
            eprintln!(
                "2560x1440, {n} words: {:.0} ms (1x, automatic)",
                t.elapsed().as_secs_f64() * 1000.0
            );
        }
        let engine = create_engine(Some(&lang)).unwrap();
        let max = OcrEngine::MaxImageDimension().unwrap();
        let t = Instant::now();
        let _ = recognize_with(&engine, &bmp, max, Upscale::Bilinear2x).unwrap();
        eprintln!(
            "2560x1440 forced 2x: {:.0} ms",
            t.elapsed().as_secs_f64() * 1000.0
        );
        eprintln!(
            "installed OCR languages: {:?}, MaxImageDimension {max}",
            available_languages()
        );
    }

    #[test]
    fn spans_cover_and_overlap() {
        assert_eq!(plan_spans(800, 10000, 512), vec![(0, 800)]);
        for (len, max) in [(12000, 10000), (30000, 10000), (10001, 10000), (7000, 5000)] {
            let s = plan_spans(len, max, 512);
            assert_eq!(s[0].0, 0);
            assert_eq!(s.last().map(|&(a, b)| a + b), Some(len));
            for w in s.windows(2) {
                assert!(w[0].1 <= max && w[0].0 + w[0].1 >= w[1].0 + 512, "{s:?}");
            }
        }
    }

    #[test]
    fn bands_on_threads_read_the_same_text_as_one_pass() {
        let Some(lang) = test_language() else { return };
        ensure_apartment();
        let mut items = Vec::new();
        for row in 0..58 {
            for col in 0..4 {
                let y = 6 + row as i32 * 24;
                // Room for the heading below.
                if col == 0 && (290..520).contains(&y) {
                    continue;
                }
                items.push(Item { x: 10 + col as i32 * 640, y, px: 14, text: SENTENCES[(row + col) % SENTENCES.len()] });
            }
        }
        // A heading far taller than ordinary lines, across where the first band seam falls
        // (bands start at 0, 310, 620, 930; the first overlap is 310-510).
        items.push(Item { x: 40, y: 340, px: 96, text: "Quarterly" });
        let (bmp, _) = render(2560, 1440, &items);
        // Four bands where there are four cores to read them on (fewer on a small CI runner).
        let cores = std::thread::available_parallelism().map(|n| n.get() as u32).unwrap_or(4);
        assert_eq!(parallel_bands(2560, 1440, 1), cores.clamp(1, 4));
        let engine = create_engine(Some(&lang)).unwrap();
        let max = OcrEngine::MaxImageDimension().unwrap();
        let words = |r: &OcrResult| r.lines.iter().flat_map(|l| l.words.iter().map(|w| w.text.clone())).collect::<Vec<_>>();
        let one = words(&recognize_tiles(&engine, &bmp, max, Upscale::None, 1).unwrap());
        let four = words(&recognize_tiles(&engine, &bmp, max, Upscale::None, 4).unwrap());
        assert!(one.len() > 1000, "{} words", one.len());
        let near = |v: &[String]| v.iter().filter(|w| w.to_lowercase().contains("quart")).cloned().collect::<Vec<_>>();
        assert!(one.contains(&"Quarterly".to_string()), "one pass did not read the heading: {:?}", near(&one));
        assert!(four.contains(&"Quarterly".to_string()), "heading on a seam was lost: {:?}", near(&four));
        let mut a = one.clone();
        let mut b = four.clone();
        a.sort();
        b.sort();
        assert_eq!(a, b, "same words");
        assert_eq!(one, four, "same order");
    }

    #[test]
    fn bands_keep_reading_order_on_other_layouts() {
        let Some(lang) = test_language() else { return };
        ensure_apartment();
        let leak = |s: String| -> &'static str { Box::leak(s.into_boxed_str()) };
        // One column of full-width lines.
        let mut single = Vec::new();
        for row in 0..58 {
            let text = leak(format!("{} {} {}", SENTENCES[row % SENTENCES.len()], SENTENCES[(row + 3) % SENTENCES.len()], SENTENCES[(row + 5) % SENTENCES.len()]));
            single.push(Item { x: 12, y: 6 + row as i32 * 24, px: 14, text });
        }
        // A sidebar of short entries beside headed paragraphs.
        let mut app = Vec::new();
        for (i, entry) in ["General", "Privacy", "Updates", "Network", "Display", "Sound", "Storage", "Accounts", "Language", "Gaming"].iter().enumerate() {
            app.push(Item { x: 20, y: 30 + i as i32 * 44, px: 16, text: entry });
        }
        let mut y = 20;
        for section in 0..5 {
            app.push(Item { x: 420, y, px: 30, text: leak(format!("Section {} overview", section + 1)) });
            y += 50;
            for row in 0..9 {
                app.push(Item { x: 420, y, px: 14, text: SENTENCES[(section * 3 + row) % SENTENCES.len()] });
                y += 22;
            }
            y += 30;
        }
        // A long column, a short one beside it, and a full-width footer under both.
        let mut footer = Vec::new();
        for row in 0..50 {
            footer.push(Item { x: 20, y: 10 + row * 22, px: 14, text: SENTENCES[row as usize % SENTENCES.len()] });
            if row < 12 {
                footer.push(Item { x: 1300, y: 10 + row * 22, px: 14, text: SENTENCES[(row as usize + 4) % SENTENCES.len()] });
            }
        }
        for row in 0..6usize {
            footer.push(Item { x: 20, y: 1150 + row as i32 * 24, px: 15, text: leak(format!("{} {} {}", SENTENCES[row % SENTENCES.len()], SENTENCES[(row + 2) % SENTENCES.len()], SENTENCES[(row + 6) % SENTENCES.len()])) });
        }
        let engine = create_engine(Some(&lang)).unwrap();
        let max = OcrEngine::MaxImageDimension().unwrap();
        let words = |r: &OcrResult| r.lines.iter().flat_map(|l| l.words.iter().map(|w| w.text.clone())).collect::<Vec<_>>();
        for (name, w, h, items, up) in [
            ("one column", 2560, 1440, &single, Upscale::None),
            ("sidebar and sections", 2560, 1440, &app, Upscale::None),
            ("1280x720 selection at 2x", 1280, 720, &app, Upscale::Bilinear2x),
            ("two columns and a footer", 2560, 1440, &footer, Upscale::None),
        ] {
            let (bmp, _) = render(w, h, items);
            let bands = parallel_bands(w, h, up.factor());
            assert!(bands > 1, "{name}: {bands} bands");
            let one = words(&recognize_tiles(&engine, &bmp, max, up, 1).unwrap());
            let split = words(&recognize_tiles(&engine, &bmp, max, up, bands).unwrap());
            assert!(one.len() > 100, "{name}: {} words", one.len());
            assert_eq!(one, split, "{name}, {bands} bands");
        }
    }

    /// Does the engine already use several cores? Wall time against process CPU time for
    /// one full-screen recognition, then the same image in bands on parallel threads.
    /// `cargo test -p lx-platform --release ocr_parallel_probe -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn ocr_parallel_probe() {
        use windows::Win32::Foundation::FILETIME;
        use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
        let Some(lang) = test_language() else { return };
        ensure_apartment();
        let cpu = || {
            let (mut a, mut b, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
            unsafe { GetProcessTimes(GetCurrentProcess(), &mut a, &mut b, &mut k, &mut u).unwrap() };
            let t = |f: FILETIME| ((f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64) as f64 / 10_000.0;
            t(k) + t(u)
        };
        let mut items = Vec::new();
        for row in 0..58 {
            for col in 0..4 {
                items.push(Item { x: 10 + col as i32 * 640, y: 6 + row as i32 * 24, px: 14, text: SENTENCES[(row + col) % SENTENCES.len()] });
            }
        }
        let (bmp, _) = render(2560, 1440, &items);
        let engine = create_engine(Some(&lang)).unwrap();
        let max = OcrEngine::MaxImageDimension().unwrap();
        let _ = recognize_with(&engine, &bmp, max, Upscale::None).unwrap();
        for _ in 0..3 {
            let (t, c) = (Instant::now(), cpu());
            let r = recognize_with(&engine, &bmp, max, Upscale::None).unwrap();
            let n: usize = r.lines.iter().map(|l| l.words.len()).sum();
            eprintln!("one pass: wall {:.0} ms, CPU {:.0} ms, {n} words", t.elapsed().as_secs_f64() * 1000.0, cpu() - c);
        }
        for bands in [2u32, 4, 6, 8] {
            let h = bmp.height();
            let overlap = 160;
            let band = (h + (bands - 1) * overlap).div_ceil(bands);
            let (t, c) = (Instant::now(), cpu());
            let counts: Vec<usize> = std::thread::scope(|s| {
                let hs: Vec<_> = (0..bands)
                    .map(|i| {
                        let (lang, bmp) = (lang.clone(), &bmp);
                        s.spawn(move || {
                            ensure_apartment();
                            let y = ((h - band) as u64 * i as u64 / (bands - 1) as u64) as i32;
                            let e = create_engine(Some(&lang)).unwrap();
                            let sb = fill_software_bitmap(bmp, Rect::new(0, y, bmp.width() as i32, band as i32), Upscale::None).unwrap();
                            let r = e.RecognizeAsync(&sb).unwrap().get().unwrap();
                            let lines = r.Lines().unwrap();
                            (0..lines.Size().unwrap()).map(|i| lines.GetAt(i).unwrap().Words().unwrap().Size().unwrap() as usize).sum::<usize>()
                        })
                    })
                    .collect();
                hs.into_iter().map(|h| h.join().unwrap()).collect()
            });
            eprintln!("{bands} bands of {band} px on threads: wall {:.0} ms, CPU {:.0} ms, {} words (with overlap copies)", t.elapsed().as_secs_f64() * 1000.0, cpu() - c, counts.iter().sum::<usize>());
        }
    }

    /// Engine creation against recognition, for a typical OCR selection.
    /// `cargo test -p lx-platform --release ocr_timing -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn ocr_timing() {
        ensure_apartment();
        let (bmp, _, _) = page(14, 900);
        let mut create = Vec::new();
        for _ in 0..10 {
            let t = std::time::Instant::now();
            let _ = create_engine(None).unwrap();
            create.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        let engine = create_engine(None).unwrap();
        let max = OcrEngine::MaxImageDimension().unwrap();
        let mut rec = Vec::new();
        for _ in 0..10 {
            let t = std::time::Instant::now();
            let _ = recognize_with(&engine, &bmp, max, choose_upscale(&bmp)).unwrap();
            rec.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        create.sort_by(|a, b| a.partial_cmp(b).unwrap());
        rec.sort_by(|a, b| a.partial_cmp(b).unwrap());
        println!("{}x{} text: create engine median {:.1} ms (first {:.1}); recognise median {:.1} ms", bmp.width(), bmp.height(), create[5], create[0].max(create[9]), rec[5]);
    }
}