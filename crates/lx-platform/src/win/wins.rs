//! Top-level window enumeration, for snapping the selection to windows and for
//! labelling captures with the app and title they came from.

use crate::types::WindowInfo;
use lx_core::Rect;
use std::collections::HashMap;
use std::os::windows::process::CommandExt;
use windows::core::{BOOL, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::*;

struct Ctx {
    own_pid: u32,
    out: Vec<WindowInfo>,
    names: HashMap<u32, String>,
}

fn process_name(pid: u32) -> String {
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };
        let mut buf = [0u16; 520];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(h);
        if !ok {
            return String::new();
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        path.rsplit(['\\', '/']).next().unwrap_or("").to_string()
    }
}

fn frame_bounds(hwnd: HWND) -> Option<Rect> {
    let mut r = RECT::default();
    unsafe {
        // The extended frame bounds exclude the invisible resize border that
        // GetWindowRect includes, so a snapped capture has no stray margin.
        if DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as *mut _, std::mem::size_of::<RECT>() as u32).is_err()
            && GetWindowRect(hwnd, &mut r).is_err()
        {
            return None;
        }
    }
    let rect = Rect::from_ltrb(r.left, r.top, r.right, r.bottom);
    (!rect.is_empty()).then_some(rect)
}

unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = &mut *(lparam.0 as *mut Ctx);
    if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
        return true.into();
    }
    let mut cloaked = 0u32;
    let _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4);
    if cloaked != 0 {
        return true.into();
    }
    let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
    // Click-through overlays (GPU overlays, screen dimmers) would swallow every snap.
    if ex & WS_EX_TRANSPARENT.0 != 0 {
        return true.into();
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid == ctx.own_pid {
        return true.into();
    }
    let mut class = [0u16; 64];
    let n = GetClassNameW(hwnd, &mut class) as usize;
    let class = String::from_utf16_lossy(&class[..n]);
    // The desktop itself is covered by monitor snapping.
    if class == "Progman" || class == "WorkerW" {
        return true.into();
    }
    let Some(rect) = frame_bounds(hwnd) else {
        return true.into();
    };
    let mut title = [0u16; 256];
    let n = GetWindowTextW(hwnd, &mut title) as usize;
    let title = String::from_utf16_lossy(&title[..n]);
    let app = ctx.names.entry(pid).or_insert_with(|| process_name(pid)).clone();
    ctx.out.push(WindowInfo { id: hwnd.0 as usize as u64, rect, title, app, pid });
    true.into()
}

/// One thing region capture can snap to: a window, one of its controls, or its client area.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SnapRect {
    pub rect: Rect,
    pub hwnd: u64,
    /// A top-level window (not a control or a client area).
    pub window: bool,
}

struct SnapCtx {
    out: Vec<SnapRect>,
    parents: std::collections::HashSet<isize>,
    ignore: Vec<isize>,
    children: bool,
    deadline: std::time::Instant,
}

struct ChildCtx<'a> {
    ctx: &'a mut SnapCtx,
    clip: Rect,
}

fn window_rect(hwnd: HWND) -> Option<Rect> {
    let mut r = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut r) }.ok()?;
    Some(Rect::from_ltrb(r.left, r.top, r.right, r.bottom))
}

/// ShareX's WindowsRectangleList.CheckHandle. Returns false to stop (time is up).
unsafe fn check_handle(ctx: &mut SnapCtx, hwnd: HWND, clip: Option<Rect>) -> bool {
    if std::time::Instant::now() >= ctx.deadline {
        return false;
    }
    if ctx.ignore.contains(&(hwnd.0 as isize)) || !IsWindowVisible(hwnd).as_bool() {
        return true;
    }
    let top = clip.is_none();
    if top {
        if IsIconic(hwnd).as_bool() {
            return true;
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4);
        if cloaked != 0 {
            return true;
        }
        let mut class = [0u16; 64];
        let n = GetClassNameW(hwnd, &mut class) as usize;
        let class = String::from_utf16_lossy(&class[..n]);
        // ShareX ignores NVIDIA's overlay. LawyerX also leaves out the desktop (monitor
        // snapping covers it, per monitor rather than across all of them).
        if class.eq_ignore_ascii_case("CEF-OSC-WIDGET") || class == "Progman" || class == "WorkerW" {
            return true;
        }
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if ex & WS_EX_TOOLWINDOW.0 != 0 && ex & WS_EX_NOACTIVATE.0 != 0 {
            return true;
        }
        // Click-through overlays (GPU overlays, screen dimmers) would swallow every snap,
        // and windows hidden from capture are not in the frozen image.
        if ex & WS_EX_TRANSPARENT.0 != 0 {
            return true;
        }
        let mut affinity = 0u32;
        if GetWindowDisplayAffinity(hwnd, &mut affinity).is_ok() && affinity != 0 {
            return true;
        }
    }
    let rect = match clip {
        None => frame_bounds(hwnd),
        Some(c) => window_rect(hwnd).and_then(|r| r.intersect(&c)),
    };
    let Some(rect) = rect.filter(|r| !r.is_empty()) else { return true };
    if ctx.children && ctx.parents.insert(hwnd.0 as isize) {
        unsafe extern "system" fn child_proc(h: HWND, lparam: LPARAM) -> BOOL {
            let c = &mut *(lparam.0 as *mut ChildCtx);
            check_handle(c.ctx, h, Some(c.clip)).into()
        }
        let mut child = ChildCtx { ctx: &mut *ctx, clip: rect };
        let _ = EnumChildWindows(Some(hwnd), Some(child_proc), LPARAM(&mut child as *mut _ as isize));
    }
    if top {
        let mut cr = RECT::default();
        let mut origin = windows::Win32::Foundation::POINT::default();
        if GetClientRect(hwnd, &mut cr).is_ok() && windows::Win32::Graphics::Gdi::ClientToScreen(hwnd, &mut origin).as_bool() {
            let client = Rect::new(origin.x, origin.y, cr.right - cr.left, cr.bottom - cr.top);
            if !client.is_empty() && !same_as_window(&client, &rect) {
                ctx.out.push(SnapRect { rect: client, hwnd: hwnd.0 as usize as u64, window: false });
            }
        }
    }
    ctx.out.push(SnapRect { rect, hwnd: hwnd.0 as usize as u64, window: top });
    true
}

/// A client area that covers its window but for a thin border is not offered separately
/// (ShareX's IsSameAsWindowRectangle, 8 px).
fn same_as_window(client: &Rect, window: &Rect) -> bool {
    const T: i32 = 8;
    client.intersect(window).is_some_and(|v| v.x - window.x <= T && v.y - window.y <= T && window.right() - v.right() <= T && window.bottom() - v.bottom() <= T)
}

/// Drops controls and client areas that an earlier entry already covers (ShareX's filter).
fn filter_snaps(raw: Vec<SnapRect>) -> Vec<SnapRect> {
    let mut out: Vec<SnapRect> = Vec::with_capacity(raw.len());
    for s in raw {
        if s.window || !out.iter().any(|o| o.rect.contains_rect(&s.rect)) {
            out.push(s);
        }
    }
    out
}

/// Everything region capture can snap to, in ShareX's order: per window (topmost first) its
/// controls (innermost first), then its client area, then the window itself. `ignore`
/// holds windows to leave out (the overlay's own). Stops at `timeout`, keeping what it has.
pub fn snap_rects(children: bool, ignore: &[isize], timeout: std::time::Duration) -> Vec<SnapRect> {
    let mut ctx = SnapCtx { out: Vec::with_capacity(256), parents: Default::default(), ignore: ignore.to_vec(), children, deadline: std::time::Instant::now() + timeout };
    unsafe extern "system" fn top_proc(h: HWND, lparam: LPARAM) -> BOOL {
        let c = &mut *(lparam.0 as *mut SnapCtx);
        check_handle(c, h, None).into()
    }
    unsafe {
        let _ = EnumWindows(Some(top_proc), LPARAM(&mut ctx as *mut _ as isize));
    }
    filter_snaps(ctx.out)
}

/// A window's title and program, for naming a capture.
pub fn window_info(id: u64) -> Option<WindowInfo> {
    let hwnd = HWND(id as usize as *mut _);
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool() {
            return None;
        }
        let rect = frame_bounds(hwnd)?;
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let mut title = [0u16; 256];
        let n = GetWindowTextW(hwnd, &mut title) as usize;
        Some(WindowInfo { id, rect, title: String::from_utf16_lossy(&title[..n]), app: process_name(pid), pid })
    }
}

#[cfg(test)]
mod snap_tests {
    use super::*;

    #[test]
    fn covered_controls_are_dropped_but_windows_kept() {
        let s = |x, y, w, h, window| SnapRect { rect: Rect::new(x, y, w, h), hwnd: 0, window };
        let raw = vec![s(10, 10, 50, 50, false), s(10, 10, 50, 50, false), s(0, 0, 100, 100, false), s(0, 0, 100, 100, true), s(20, 20, 10, 10, false), s(20, 20, 10, 10, true)];
        let out = filter_snaps(raw);
        assert_eq!(out, vec![s(10, 10, 50, 50, false), s(0, 0, 100, 100, false), s(0, 0, 100, 100, true), s(20, 20, 10, 10, true)]);
    }

    #[test]
    fn a_client_area_inside_a_thin_border_is_the_window() {
        let w = Rect::new(0, 0, 800, 600);
        assert!(same_as_window(&Rect::new(1, 1, 798, 598), &w));
        assert!(!same_as_window(&Rect::new(1, 31, 798, 568), &w), "a real title bar");
    }

    #[test]
    fn listing_is_quick_and_well_formed() {
        let t = std::time::Instant::now();
        let all = snap_rects(true, &[], std::time::Duration::from_secs(5));
        eprintln!("{} snap rects in {:.2} ms", all.len(), t.elapsed().as_secs_f64() * 1000.0);
        assert!(all.iter().all(|s| !s.rect.is_empty()));
    }
}

/// Whether a process with this executable name (say "ShareX.exe", any case) is running.
pub fn process_running(exe: &str) -> bool {
    use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return false };
        let mut entry = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut found = false;
        let mut ok = Process32FirstW(snap, &mut entry).is_ok();
        while ok {
            if super::from_wide(&entry.szExeFile).eq_ignore_ascii_case(exe) {
                found = true;
                break;
            }
            ok = Process32NextW(snap, &mut entry).is_ok();
        }
        let _ = CloseHandle(snap);
        found
    }
}

/// Visible top-level windows, topmost first. LawyerX's own windows are left out.
pub fn list_windows() -> Vec<WindowInfo> {
    let mut ctx = Ctx { own_pid: unsafe { GetCurrentProcessId() }, out: Vec::with_capacity(48), names: HashMap::new() };
    unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM(&mut ctx as *mut _ as isize));
    }
    ctx.out
}

/// The window the user was working in when capture started.
pub fn foreground_window() -> Option<WindowInfo> {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_invalid() {
            return None;
        }
        let rect = frame_bounds(hwnd)?;
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let mut title = [0u16; 256];
        let n = GetWindowTextW(hwnd, &mut title) as usize;
        Some(WindowInfo {
            id: hwnd.0 as usize as u64,
            rect,
            title: String::from_utf16_lossy(&title[..n]),
            app: process_name(pid),
            pid,
        })
    }
}

/// Cursor position in physical virtual-desktop pixels.
pub fn cursor_pos() -> lx_core::Point {
    let mut p = windows::Win32::Foundation::POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    lx_core::Point::new(p.x, p.y)
}

/// Puts the active window above all others, or back among them (ShareX's
/// MakeActiveWindowTopMost).
pub fn toggle_topmost_foreground() {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_invalid() {
            return;
        }
        let on = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0;
        let after = if on { HWND_NOTOPMOST } else { HWND_TOPMOST };
        let _ = SetWindowPos(hwnd, Some(after), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
}

/// Keeps the pointer inside `rect` (None lets it go again).
pub fn clip_cursor(rect: Option<Rect>) {
    let r = rect.map(|r| RECT { left: r.x, top: r.y, right: r.right(), bottom: r.bottom() });
    unsafe {
        let _ = ClipCursor(r.as_ref().map(|r| r as *const RECT));
    }
}

/// Moves the OS cursor. Used for single-pixel keyboard nudging in the overlay.
pub fn set_cursor_pos(p: lx_core::Point) {
    unsafe {
        let _ = SetCursorPos(p.x, p.y);
    }
}

/// The pointer as it was at one moment: a copy of its shape, where it was, and its hotspot.
pub struct CursorShot {
    icon: windows::Win32::UI::WindowsAndMessaging::HICON,
    /// Top-left corner of the cursor image, in screen pixels.
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Drop for CursorShot {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyIcon(self.icon);
        }
    }
}

impl CursorShot {
    /// A snapshot of `cursor` with its hotspot at (`x`, `y`). Takes a copy of the shape.
    pub fn of(cursor: HCURSOR, x: i32, y: i32) -> Option<Self> {
        use windows::Win32::Graphics::Gdi::{DeleteObject, GetObjectW, BITMAP};
        unsafe {
            let icon = CopyIcon(HICON(cursor.0)).ok()?;
            let mut info = ICONINFO::default();
            if GetIconInfo(icon, &mut info).is_err() {
                let _ = DestroyIcon(icon);
                return None;
            }
            // Size from the colour bitmap, or the mask (twice as tall for monochrome cursors).
            let mut bm = BITMAP::default();
            let (w, h) = if !info.hbmColor.is_invalid() && GetObjectW(info.hbmColor.into(), std::mem::size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as *mut _)) != 0 {
                (bm.bmWidth, bm.bmHeight)
            } else if GetObjectW(info.hbmMask.into(), std::mem::size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as *mut _)) != 0 {
                (bm.bmWidth, bm.bmHeight / 2)
            } else {
                (32, 32)
            };
            if !info.hbmColor.is_invalid() {
                let _ = DeleteObject(info.hbmColor.into());
            }
            if !info.hbmMask.is_invalid() {
                let _ = DeleteObject(info.hbmMask.into());
            }
            Some(Self { icon, x: x - info.xHotspot as i32, y: y - info.yHotspot as i32, w, h })
        }
    }
}

/// The pointer now, if it is shown.
pub fn cursor_shot() -> Option<CursorShot> {
    unsafe {
        let mut ci = CURSORINFO { cbSize: std::mem::size_of::<CURSORINFO>() as u32, ..Default::default() };
        GetCursorInfo(&mut ci).ok()?;
        if ci.flags.0 & CURSOR_SHOWING.0 == 0 || ci.hCursor.is_invalid() {
            return None;
        }
        CursorShot::of(ci.hCursor, ci.ptScreenPos.x, ci.ptScreenPos.y)
    }
}

/// Draws the pointer onto a captured image whose top-left is at (`ox`, `oy`) on screen.
/// The pixels under the cursor are drawn on with the system's own cursor drawing, so
/// inverting cursors (the text I-beam) look as they did on screen.
pub fn draw_cursor(bitmap: &mut lx_core::Bitmap, ox: i32, oy: i32, c: &CursorShot) {
    use windows::Win32::Graphics::Gdi::*;
    let (bx, by) = (c.x - ox, c.y - oy);
    let (bw, bh) = (bitmap.width() as i32, bitmap.height() as i32);
    if bx + c.w <= 0 || by + c.h <= 0 || bx >= bw || by >= bh || c.w <= 0 || c.h <= 0 {
        return;
    }
    unsafe {
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        ReleaseDC(None, screen);
        let mut bi = BITMAPINFO::default();
        bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = c.w;
        bi.bmiHeader.biHeight = -c.h;
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        let mut bits = std::ptr::null_mut();
        let Ok(dib) = CreateDIBSection(Some(dc), &bi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(dc);
            return;
        };
        let old = SelectObject(dc, dib.into());
        let cells = std::slice::from_raw_parts_mut(bits as *mut u8, (c.w * c.h * 4) as usize);
        // Copy the captured pixels under the cursor in, draw, copy them back out.
        let stride = bw as usize * 4;
        for y in 0..c.h {
            for x in 0..c.w {
                let (px, py) = (bx + x, by + y);
                if px >= 0 && py >= 0 && px < bw && py < bh {
                    let s = py as usize * stride + px as usize * 4;
                    let d = (y * c.w + x) as usize * 4;
                    cells[d..d + 4].copy_from_slice(&bitmap.bgra()[s..s + 4]);
                }
            }
        }
        let _ = DrawIconEx(dc, 0, 0, c.icon, c.w, c.h, 0, None, DI_NORMAL);
        let _ = GdiFlush();
        let dst = bitmap.bgra_mut();
        for y in 0..c.h {
            for x in 0..c.w {
                let (px, py) = (bx + x, by + y);
                if px >= 0 && py >= 0 && px < bw && py < bh {
                    let s = (y * c.w + x) as usize * 4;
                    let d = py as usize * stride + px as usize * 4;
                    dst[d..d + 3].copy_from_slice(&cells[s..s + 3]);
                    dst[d + 3] = 255;
                }
            }
        }
        SelectObject(dc, old);
        let _ = DeleteObject(dib.into());
        let _ = DeleteDC(dc);
    }
}

/// A Windows system cursor (a `LoadCursor` id such as 32512 for the arrow) drawn into a
/// bitmap of its own size (32 x 32 if unknown), premultiplied BGRA. Monochrome cursors, which
/// leave the alpha empty, are drawn on black and on white to recover their mask
/// (ShareX's WindowsCursorBitmapRenderer).
pub fn system_cursor_bitmap(id: u16) -> Option<lx_core::Bitmap> {
    use windows::core::PCWSTR;
    use windows::Win32::Graphics::Gdi::*;
    let cursor = unsafe { LoadCursorW(None, PCWSTR(id as usize as *const u16)) }.ok()?;
    let (w, h) = CursorShot::of(cursor, 0, 0).map(|s| (s.w, s.h)).filter(|(w, h)| *w > 0 && *h > 0).unwrap_or((32, 32));
    unsafe {
        let dc = CreateCompatibleDC(None);
        let mut bi = BITMAPINFO::default();
        bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = w;
        bi.bmiHeader.biHeight = -h;
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        let mut bits = std::ptr::null_mut();
        let Ok(dib) = CreateDIBSection(Some(dc), &bi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(dc);
            return None;
        };
        let old = SelectObject(dc, dib.into());
        let n = (w * h * 4) as usize;
        let cells = std::slice::from_raw_parts_mut(bits as *mut u8, n);
        let draw = |fill: u8, cells: &mut [u8]| {
            cells.fill(fill);
            let ok = DrawIconEx(dc, 0, 0, HICON(cursor.0), w, h, 0, None, DI_NORMAL).is_ok();
            let _ = GdiFlush();
            ok
        };
        let mut out = None;
        if draw(0, cells) {
            let dark = cells.to_vec();
            if dark.chunks_exact(4).any(|p| p[3] != 0) {
                out = Some(dark);
            } else if draw(255, cells) {
                let mut px = vec![0u8; n];
                for (i, (d, l)) in dark.chunks_exact(4).zip(cells.chunks_exact(4)).enumerate() {
                    let diff = (0..3).map(|c| l[c] as i32 - d[c] as i32).max().unwrap_or(0).clamp(0, 255);
                    let a = 255 - diff;
                    if a > 0 {
                        // Premultiplied: the colour on black is already colour x alpha.
                        px[i * 4..i * 4 + 3].copy_from_slice(&[d[0].min(a as u8), d[1].min(a as u8), d[2].min(a as u8)]);
                        px[i * 4 + 3] = a as u8;
                    }
                }
                out = Some(px);
            }
        }
        SelectObject(dc, old);
        let _ = DeleteObject(dib.into());
        let _ = DeleteDC(dc);
        lx_core::Bitmap::from_bgra(w as u32, h as u32, out?)
    }
}

#[cfg(test)]
mod cursor_tests {
    use super::*;

    #[test]
    fn system_cursors_draw_with_a_mask() {
        for id in [32512u16, 32513, 32514, 32515, 32516, 32642, 32643, 32644, 32645, 32646, 32648, 32649, 32650, 32651] {
            let b = system_cursor_bitmap(id).unwrap_or_else(|| panic!("cursor {id}"));
            let opaque = (0..b.height()).flat_map(|y| (0..b.width()).map(move |x| (x, y))).filter(|&(x, y)| b.pixel(x, y)[3] > 0).count();
            assert!(opaque > 10 && opaque < (b.width() * b.height()) as usize, "cursor {id}: {opaque} visible pixels");
        }
    }

    #[test]
    fn the_arrow_cursor_is_drawn_where_it_was() {
        let arrow = unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap();
        // Hotspot at (100, 60) in screen pixels; the image covers (50, 50)-(250, 150).
        let shot = CursorShot::of(arrow, 100, 60).unwrap();
        let mut b = lx_core::Bitmap::filled(200, 100, [255, 255, 255, 255]);
        draw_cursor(&mut b, 50, 50, &shot);
        // The arrow's tip is black-outlined right at the hotspot; far away nothing changed.
        let near: Vec<[u8; 4]> = (0..6).flat_map(|d| [b.pixel(50 + d, 10 + d), b.pixel(51 + d, 12 + d)]).collect();
        assert!(near.iter().any(|p| p[0] < 100), "cursor pixels near the hotspot: {near:?}");
        assert_eq!(b.pixel(5, 90), [255, 255, 255, 255]);
        // Off the image: nothing happens and nothing breaks.
        draw_cursor(&mut b, 5000, 5000, &shot);
    }
}

/// Puts the calling thread into (or out of) Windows' background mode: lowest CPU priority,
/// and low I/O and memory priority, so work nobody is waiting for never slows the
/// foreground app. Calling it twice with the same value is harmless.
pub fn set_background_mode(on: bool) {
    use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN, THREAD_MODE_BACKGROUND_END};
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), if on { THREAD_MODE_BACKGROUND_BEGIN } else { THREAD_MODE_BACKGROUND_END });
    }
}

/// Presses and releases one key (a virtual-key code), as ShareX's InputHelpers.SendKeyPress.
/// Used by scrolling capture (Home, Down, Page Down).
pub fn key_press(vk: u16) -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, VIRTUAL_KEY};
    let key = |flags: KEYBD_EVENT_FLAGS| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk), wScan: 0, dwFlags: flags, time: 0, dwExtraInfo: 0 } } };
    let inputs = [key(KEYBD_EVENT_FLAGS(0)), key(KEYEVENTF_KEYUP)];
    unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) == 2 }
}

/// Sends WM_VSCROLL with a scroll bar command (SB_LINEDOWN 1, SB_TOP 6) to a window.
pub fn send_vscroll(hwnd: isize, command: usize) {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_VSCROLL};
    unsafe {
        SendMessageW(HWND(hwnd as *mut _), WM_VSCROLL, Some(WPARAM(command)), Some(LPARAM(0)));
    }
}

/// The top-level window under a screen point (not LawyerX's own overlay, which is gone by then).
pub fn top_level_at(p: lx_core::Point) -> Option<isize> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::WindowsAndMessaging::{GetAncestor, WindowFromPoint, GA_ROOT};
    let h = unsafe { WindowFromPoint(POINT { x: p.x, y: p.y }) };
    if h.0.is_null() {
        return None;
    }
    let root = unsafe { GetAncestor(h, GA_ROOT) };
    Some(if root.0.is_null() { h.0 as isize } else { root.0 as isize })
}

/// Turns the mouse wheel by `notches` (positive scrolls down) over the window at the
/// pointer. Used by scrolling capture, which moves the pointer there first.
pub fn scroll_wheel(notches: i32) -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_WHEEL, MOUSEINPUT};
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 { mi: MOUSEINPUT { dx: 0, dy: 0, mouseData: (-120 * notches) as u32, dwFlags: MOUSEEVENTF_WHEEL, time: 0, dwExtraInfo: 0 } },
    };
    unsafe { SendInput(&[input], std::mem::size_of::<INPUT>() as i32) == 1 }
}

/// Opens a folder or file with the shell's default handler.
/// Application settings > Advanced > Browser path (HelpersOptions.BrowserPath): web links
/// open with this program instead of the default browser. Empty for the default.
static BROWSER_PATH: std::sync::RwLock<String> = std::sync::RwLock::new(String::new());

pub fn set_browser_path(path: &str) {
    if let Ok(mut b) = BROWSER_PATH.write() {
        *b = path.trim().to_string();
    }
}

pub fn shell_open(path: &std::path::Path) {
    use windows::Win32::UI::Shell::ShellExecuteW;
    let text = path.to_string_lossy();
    let browser = BROWSER_PATH.read().map(|b| b.clone()).unwrap_or_default();
    let lower = text.to_ascii_lowercase();
    if !browser.is_empty() && (lower.starts_with("http://") || lower.starts_with("https://")) {
        // URLHelpers.OpenURL: the browser with the link as its argument.
        let (exe, arg) = (super::wide(&browser), super::wide(&format!("\"{text}\"")));
        unsafe {
            ShellExecuteW(None, windows::core::w!("open"), windows::core::PCWSTR(exe.as_ptr()), windows::core::PCWSTR(arg.as_ptr()), None, SW_SHOWNORMAL);
        }
        return;
    }
    let wide = super::wide(&text);
    unsafe {
        ShellExecuteW(None, windows::core::w!("open"), windows::core::PCWSTR(wide.as_ptr()), None, None, SW_SHOWNORMAL);
    }
}

/// Starts `exe` elevated ("runas": Windows asks the user first); false when it did not start.
pub fn run_as_admin(exe: &std::path::Path, args: &str) -> bool {
    use windows::Win32::UI::Shell::ShellExecuteW;
    let (file, params) = (super::wide(&exe.to_string_lossy()), super::wide(args));
    let r = unsafe { ShellExecuteW(None, windows::core::w!("runas"), windows::core::PCWSTR(file.as_ptr()), windows::core::PCWSTR(params.as_ptr()), None, SW_SHOWNORMAL) };
    r.0 as isize > 32
}

/// Tunes a capture-overlay window: no show/hide animation, so it appears in one frame.
pub fn prepare_overlay_window(hwnd: isize) {
    use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_TRANSITIONS_FORCEDISABLED};
    let on: i32 = 1;
    unsafe {
        let _ = DwmSetWindowAttribute(HWND(hwnd as *mut _), DWMWA_TRANSITIONS_FORCEDISABLED, &on as *const _ as *const _, 4);
    }
}

/// Shows a capture overlay window with one `SetWindowPos`, without activating it, or hides it.
///
/// winit's `set_visible` activates every show after a window's first (so with several
/// monitors the overlay windows took focus in turn, each time deactivating the app in front),
/// and on every show and hide rewrites the window styles and sends a frame recalculation. That
/// cost 5-12 ms per window on the hotkey path, and the next monitor waited for it. Overlay
/// windows are shown and hidden only through here; winit's own visibility flag for them stays
/// "hidden", which it only reads when its own `set_visible` is called.
pub fn show_overlay_window(hwnd: isize, show: bool) {
    let hwnd = HWND(hwnd as *mut _);
    unsafe {
        if show {
            // The swap chain supplies every pixel and the compositor keeps what is underneath, so
            // no painting, erasing or bit copying is asked for (measured: show 3-4 -> about 2 ms).
            let quiet = SWP_NOREDRAW | SWP_DEFERERASE | SWP_NOSENDCHANGING | SWP_NOCOPYBITS;
            let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, quiet | SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW);
        } else {
            // ShowWindow, not SetWindowPos: hiding the focused overlay must hand the focus back
            // to the window that had it, which only ShowWindow does.
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    }
}

/// Makes a window a floating card: it never takes keyboard focus when clicked, stays
/// out of Alt+Tab, and (optionally) is invisible to every screen-capture API, so it
/// cannot end up in the user's next screenshot.
pub fn make_floating(hwnd: isize, hide_from_capture: bool) {
    let hwnd = HWND(hwnd as *mut _);
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | (WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0) as isize);
        if hide_from_capture {
            let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
        }
    }
}

/// Shows a window without activating it.
pub fn show_no_activate(hwnd: isize) {
    unsafe {
        let _ = ShowWindow(HWND(hwnd as *mut _), SW_SHOWNOACTIVATE);
    }
}

/// The desktop wallpaper's file, if there is one.
pub fn wallpaper_path() -> Option<String> {
    let mut buf = [0u16; 1024];
    unsafe { SystemParametersInfoW(SPI_GETDESKWALLPAPER, buf.len() as u32, Some(buf.as_mut_ptr() as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) }.ok()?;
    let s = crate::win::from_wide(&buf);
    (!s.is_empty()).then_some(s)
}

/// The whole monitor (taskbar included) containing `p`, or nearest to it.
pub fn monitor_rect_at(p: lx_core::Point) -> Option<Rect> {
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST};
    unsafe {
        let mon = MonitorFromPoint(windows::Win32::Foundation::POINT { x: p.x, y: p.y }, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(mon, &mut info).as_bool() {
            return None;
        }
        let r = info.rcMonitor;
        Some(Rect::from_ltrb(r.left, r.top, r.right, r.bottom))
    }
}

/// The usable area (monitor minus taskbar) of the monitor containing `p`.
pub fn work_area_at(p: lx_core::Point) -> Option<Rect> {
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST};
    unsafe {
        let mon = MonitorFromPoint(windows::Win32::Foundation::POINT { x: p.x, y: p.y }, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(mon, &mut info).as_bool() {
            return None;
        }
        let r = info.rcWork;
        Some(Rect::from_ltrb(r.left, r.top, r.right, r.bottom))
    }
}

/// Opens the file manager with the given file selected.
pub fn reveal_in_folder(path: &std::path::Path) {
    let arg = format!("/select,\"{}\"", path.display());
    let _ = std::process::Command::new("explorer.exe").raw_arg(arg).spawn();
}

const RUN_KEY: windows::core::PCWSTR = windows::core::w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_VALUE: windows::core::PCWSTR = windows::core::w!("LawyerX");

/// Is LawyerX registered to start when the user signs in?
pub fn autostart_enabled() -> bool {
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
    unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE, RRF_RT_REG_SZ, None, None, None).is_ok() }
}

/// Adds or removes the per-user "run at sign-in" entry for this executable.
pub fn set_autostart(enabled: bool) -> bool {
    use windows::Win32::System::Registry::{RegDeleteKeyValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ};
    unsafe {
        if !enabled {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE);
            return true;
        }
        let Ok(exe) = std::env::current_exe() else { return false };
        // StartupOptions.SilentRun: started by Windows, the main window stays closed.
        let value = super::wide(&format!("\"{}\" -silent", exe.display()));
        RegSetKeyValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE, REG_SZ.0, Some(value.as_ptr() as *const _), (value.len() * 2) as u32).is_ok()
    }
}

/// Shows the system "open file" dialog. `spec` is a pattern list such as `*.sxcu;*.json`.
/// Blocks until the user picks a file or cancels.
pub fn pick_file(owner: isize, title: &str, filter_name: &str, spec: &str) -> Option<std::path::PathBuf> {
    use windows::core::PCWSTR;
    use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::{FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH};
    let (title, name, spec) = (super::wide(title), super::wide(filter_name), super::wide(spec));
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let _ = dialog.SetTitle(PCWSTR(title.as_ptr()));
        let _ = dialog.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: PCWSTR(name.as_ptr()), pszSpec: PCWSTR(spec.as_ptr()) }]);
        dialog.Show(Some(HWND(owner as *mut _))).ok()?;
        let item = dialog.GetResult().ok()?;
        let raw = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = raw.to_string().ok().map(std::path::PathBuf::from);
        CoTaskMemFree(Some(raw.0 as *const _));
        path
    }
}

/// Shows the system "open file" dialog allowing several files. Blocks; empty if cancelled.
pub fn pick_files(owner: isize, title: &str, filter_name: &str, spec: &str) -> Vec<std::path::PathBuf> {
    use windows::core::PCWSTR;
    use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::{FileOpenDialog, IFileOpenDialog, FOS_ALLOWMULTISELECT, SIGDN_FILESYSPATH};
    let (title, name, spec) = (super::wide(title), super::wide(filter_name), super::wide(spec));
    let mut out = Vec::new();
    unsafe {
        let Ok(dialog) = CoCreateInstance::<_, IFileOpenDialog>(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) else { return out };
        if let Ok(options) = dialog.GetOptions() {
            let _ = dialog.SetOptions(options | FOS_ALLOWMULTISELECT);
        }
        let _ = dialog.SetTitle(PCWSTR(title.as_ptr()));
        let _ = dialog.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: PCWSTR(name.as_ptr()), pszSpec: PCWSTR(spec.as_ptr()) }]);
        if dialog.Show(Some(HWND(owner as *mut _))).is_err() {
            return out;
        }
        let Ok(items) = dialog.GetResults() else { return out };
        for i in 0..items.GetCount().unwrap_or(0) {
            let Ok(item) = items.GetItemAt(i) else { continue };
            let Ok(raw) = item.GetDisplayName(SIGDN_FILESYSPATH) else { continue };
            if let Ok(s) = raw.to_string() {
                out.push(std::path::PathBuf::from(s));
            }
            CoTaskMemFree(Some(raw.0 as *const _));
        }
    }
    out
}

/// Shows the system "save file" dialog. `filters` are (name, pattern) pairs; `index` picks
/// the one selected first (0-based). Blocks; initialises COM on the calling thread if needed.
pub fn save_file(owner: isize, title: &str, name: &str, dir: Option<&std::path::Path>, filters: &[(&str, &str)], index: usize, ext: &str) -> Option<std::path::PathBuf> {
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::{FileSaveDialog, IFileSaveDialog, IShellItem, SHCreateItemFromParsingName, SIGDN_FILESYSPATH};
    let wide: Vec<(Vec<u16>, Vec<u16>)> = filters.iter().map(|(n, p)| (super::wide(n), super::wide(p))).collect();
    let specs: Vec<COMDLG_FILTERSPEC> = wide.iter().map(|(n, p)| COMDLG_FILTERSPEC { pszName: PCWSTR(n.as_ptr()), pszSpec: PCWSTR(p.as_ptr()) }).collect();
    let (title, name, ext) = (super::wide(title), super::wide(name), super::wide(ext));
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let dialog: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let _ = dialog.SetTitle(PCWSTR(title.as_ptr()));
        let _ = dialog.SetFileTypes(&specs);
        let _ = dialog.SetFileTypeIndex(index as u32 + 1);
        let _ = dialog.SetDefaultExtension(PCWSTR(ext.as_ptr()));
        let _ = dialog.SetFileName(PCWSTR(name.as_ptr()));
        if let Some(d) = dir.filter(|d| d.is_dir()) {
            if let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(d.as_os_str()), None) {
                let _ = dialog.SetFolder(&item);
            }
        }
        dialog.Show((owner != 0).then_some(HWND(owner as *mut _))).ok()?;
        let item = dialog.GetResult().ok()?;
        let raw = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = raw.to_string().ok().map(std::path::PathBuf::from);
        CoTaskMemFree(Some(raw.0 as *const _));
        path
    }
}

/// Asks for a folder with Windows' own folder picker, starting in `start` if given.
pub fn pick_folder(owner: isize, title: &str, start: Option<&std::path::Path>) -> Option<std::path::PathBuf> {
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Shell::{FileOpenDialog, IFileOpenDialog, IShellItem, SHCreateItemFromParsingName, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, SIGDN_FILESYSPATH};
    let title = super::wide(title);
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let options = dialog.GetOptions().ok()?;
        let _ = dialog.SetOptions(options | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM);
        let _ = dialog.SetTitle(PCWSTR(title.as_ptr()));
        if let Some(dir) = start.filter(|d| d.is_dir()) {
            if let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(dir.as_os_str()), None) {
                let _ = dialog.SetFolder(&item);
            }
        }
        dialog.Show(Some(HWND(owner as *mut _))).ok()?;
        let item = dialog.GetResult().ok()?;
        let raw = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = raw.to_string().ok().map(std::path::PathBuf::from);
        CoTaskMemFree(Some(raw.0 as *const _));
        path
    }
}

/// Hides a window. Pairs with `show_no_activate`: a window shown behind the windowing
/// library's back must also be hidden that way, because the library still believes it
/// is hidden and would do nothing.
pub fn hide_window(hwnd: isize) {
    unsafe {
        let _ = ShowWindow(HWND(hwnd as *mut _), SW_HIDE);
    }
}

/// Whether Windows itself takes the Print Screen key (to open Snipping Tool). On
/// Windows 11 this is on by default, and while it is on no app receives the key.
pub fn print_screen_taken_by_windows() -> bool {
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let mut value = 0u32;
    let mut size = 4u32;
    let read = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            windows::core::w!("Control Panel\\Keyboard"),
            windows::core::w!("PrintScreenKeyForSnippingEnabled"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut u32 as *mut _),
            Some(&mut size),
        )
    };
    if read.is_ok() {
        return value != 0;
    }
    // Not set: Windows 11 22H2 and later default to on, earlier versions to off.
    windows_build() >= 22621
}

fn windows_build() -> u32 {
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
    let mut buf = [0u16; 16];
    let mut size = (buf.len() * 2) as u32;
    let ok = unsafe {
        RegGetValueW(HKEY_LOCAL_MACHINE, windows::core::w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion"), windows::core::w!("CurrentBuildNumber"), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as *mut _), Some(&mut size))
    };
    if ok.is_err() {
        return 0;
    }
    super::from_wide(&buf).parse().unwrap_or(0)
}

/// Brings a window to the front and gives it the keyboard, the legitimate way: it works
/// when this thread has foreground rights (a hotkey was just pressed, or the process
/// that sent us a command passed its rights on with AllowSetForegroundWindow). It never
/// fakes input to get those rights. Returns false if Windows refused.
pub fn bring_to_front(hwnd: isize) -> bool {
    unsafe { SetForegroundWindow(HWND(hwnd as *mut _)).as_bool() }
}

/// Explorer's right-click entries, as ShareX's IntegrationHelpers: "Upload with LawyerX" on
/// every file and folder, and "Edit with LawyerX" on images. Under the current user only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellEntry {
    Upload,
    Edit,
}

impl ShellEntry {
    fn keys(self) -> &'static [&'static str] {
        match self {
            ShellEntry::Upload => &[r"Software\Classes\*\shell\LawyerX", r"Software\Classes\Directory\shell\LawyerX"],
            ShellEntry::Edit => &[r"Software\Classes\SystemFileAssociations\image\shell\LawyerXImageEditor"],
        }
    }

    fn label(self) -> &'static str {
        match self {
            ShellEntry::Upload => "Upload with LawyerX",
            ShellEntry::Edit => "Edit with LawyerX",
        }
    }

    fn flag(self) -> &'static str {
        match self {
            ShellEntry::Upload => "",
            ShellEntry::Edit => "-ImageEditor",
        }
    }
}

/// The entries earlier LawyerX versions made (one menu of three verbs on images).
const OLD_EXPLORER_VERBS: [&str; 3] = [
    r"Software\Classes\SystemFileAssociations\image\shell\LawyerX.Edit",
    r"Software\Classes\SystemFileAssociations\image\shell\LawyerX.Upload",
    r"Software\Classes\SystemFileAssociations\image\shell\LawyerX.Pin",
];

/// The command line Explorer runs for an entry (ShellExtPath, ShellExtEditPath).
pub fn explorer_command(exe: &std::path::Path, flag: &str) -> String {
    if flag.is_empty() {
        format!("\"{}\" \"%1\"", exe.display())
    } else {
        format!("\"{}\" {flag} \"%1\"", exe.display())
    }
}

fn reg_default(path: &str) -> Option<String> {
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
    let p = super::wide(path);
    let mut buf = vec![0u16; 1024];
    let mut size = (buf.len() * 2) as u32;
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, windows::core::PCWSTR(p.as_ptr()), windows::core::PCWSTR::null(), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as *mut _), Some(&mut size)) };
    r.is_ok().then(|| super::from_wide(&buf))
}

fn reg_exists(path: &str) -> bool {
    use windows::Win32::System::Registry::{RegCloseKey, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, KEY_READ};
    let p = super::wide(path);
    let mut key = HKEY::default();
    unsafe {
        let ok = RegOpenKeyExW(HKEY_CURRENT_USER, windows::core::PCWSTR(p.as_ptr()), Some(0), KEY_READ, &mut key).is_ok();
        if ok {
            let _ = RegCloseKey(key);
        }
        ok
    }
}

fn reg_delete_tree(path: &str) -> bool {
    use windows::Win32::System::Registry::{RegDeleteTreeW, HKEY_CURRENT_USER};
    let p = super::wide(path);
    let r = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, windows::core::PCWSTR(p.as_ptr())) };
    // Already absent counts as done.
    r.is_ok() || r == windows::Win32::Foundation::ERROR_FILE_NOT_FOUND
}

fn reg_set(path: &str, name: Option<&str>, value: &str) -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{RegCloseKey, RegCreateKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ};
    let p = super::wide(path);
    let mut key = HKEY::default();
    unsafe {
        if RegCreateKeyExW(HKEY_CURRENT_USER, PCWSTR(p.as_ptr()), Some(0), PCWSTR::null(), REG_OPTION_NON_VOLATILE, KEY_WRITE, None, &mut key, None).is_err() {
            return false;
        }
        let v = super::wide(value);
        let bytes = std::slice::from_raw_parts(v.as_ptr() as *const u8, v.len() * 2);
        let n = name.map(super::wide);
        let ok = RegSetValueExW(key, n.as_ref().map(|n| PCWSTR(n.as_ptr())).unwrap_or(PCWSTR::null()), Some(0), REG_SZ, Some(bytes)).is_ok();
        let _ = RegCloseKey(key);
        ok
    }
}

/// CheckShellContextMenuButton / CheckEditShellContextMenuButton: the entry is there (for any
/// copy of LawyerX).
pub fn shell_entry_enabled(e: ShellEntry) -> bool {
    reg_exists(&format!(r"{}\command", e.keys()[0]))
}

/// Adds or removes an entry; true if every change was made.
pub fn set_shell_entry(e: ShellEntry, enabled: bool) -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    let mut all = true;
    for old in OLD_EXPLORER_VERBS {
        all &= reg_delete_tree(old);
    }
    for key in e.keys() {
        all &= reg_delete_tree(key);
        if enabled {
            all &= reg_set(key, None, e.label());
            all &= reg_set(key, Some("Icon"), &format!("\"{}\",0", exe.display()));
            all &= reg_set(&format!(r"{key}\command"), None, &explorer_command(&exe, e.flag()));
        }
    }
    all
}

/// "Upload with LawyerX" (kept under its old name for the callers).
pub fn explorer_menu_enabled() -> bool {
    shell_entry_enabled(ShellEntry::Upload)
}

pub fn set_explorer_menu(enabled: bool) -> bool {
    set_shell_entry(ShellEntry::Upload, enabled)
}

/// After start: the entries of an earlier LawyerX become ShareX's two, and entries whose
/// program no longer exists (LawyerX was moved) point at this copy. Another copy that still
/// exists (an installed one, while a development build runs) is left alone.
pub fn refresh_explorer_menu() {
    if OLD_EXPLORER_VERBS.iter().any(|k| reg_exists(k)) {
        log::info!("Explorer entries from an earlier LawyerX; replacing them with Upload and Edit");
        let _ = set_shell_entry(ShellEntry::Upload, true);
        let _ = set_shell_entry(ShellEntry::Edit, true);
        return;
    }
    for e in [ShellEntry::Upload, ShellEntry::Edit] {
        let Some(stored) = reg_default(&format!(r"{}\command", e.keys()[0])) else { continue };
        let program = stored.strip_prefix('"').and_then(|s| s.split('"').next()).map(std::path::PathBuf::from);
        if !program.as_deref().is_some_and(|p| p.exists()) {
            log::info!("Explorer entry pointed at a missing copy of LawyerX; updating it");
            let _ = set_shell_entry(e, true);
        }
    }
}

/// The Send to folder's shortcut (ShortcutHelpers with SpecialFolder.SendTo, named after the app).
fn send_to_link() -> Option<std::path::PathBuf> {
    std::env::var_os("APPDATA").map(|a| std::path::PathBuf::from(a).join(r"Microsoft\Windows\SendTo\LawyerX.lnk"))
}

/// CheckSendToMenuButton: the shortcut exists and points at this program.
pub fn send_to_enabled() -> bool {
    let (Some(link), Ok(exe)) = (send_to_link(), std::env::current_exe()) else { return false };
    super::install::shortcut_target(&link).is_some_and(|t| t.eq_ignore_ascii_case(&exe.to_string_lossy()))
}

/// CreateSendToMenuButton.
pub fn set_send_to(enabled: bool) -> bool {
    let Some(link) = send_to_link() else { return false };
    if enabled {
        let Ok(exe) = std::env::current_exe() else { return false };
        super::install::create_shortcut(&link, &exe).is_ok()
    } else {
        std::fs::remove_file(&link).is_ok() || !link.exists()
    }
}

#[cfg(test)]
mod explorer_tests {
    #[test]
    fn the_explorer_command_quotes_the_program_and_the_file() {
        let c = super::explorer_command(std::path::Path::new(r"C:\Program Files\LawyerX\lawyerx.exe"), "-ImageEditor");
        assert_eq!(c, r#""C:\Program Files\LawyerX\lawyerx.exe" -ImageEditor "%1""#);
        let c = super::explorer_command(std::path::Path::new(r"C:\LawyerX\lawyerx.exe"), "");
        assert_eq!(c, r#""C:\LawyerX\lawyerx.exe" "%1""#);
    }
}

/// The modules (EXE and DLLs) this process has loaded from `dir`, by file name: ShareX's
/// "Loaded assemblies" for a native program.
pub fn loaded_modules_in(dir: &std::path::Path) -> Vec<String> {
    use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Module32FirstW, Module32NextW, MODULEENTRY32W, TH32CS_SNAPMODULE};
    let mut out = Vec::new();
    // SAFETY: a snapshot of our own process, walked with a correctly sized entry, then closed.
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPMODULE, std::process::id()) else { return out };
        let mut e = MODULEENTRY32W { dwSize: std::mem::size_of::<MODULEENTRY32W>() as u32, ..Default::default() };
        let mut ok = Module32FirstW(snap, &mut e).is_ok();
        while ok {
            let len = e.szExePath.iter().position(|&c| c == 0).unwrap_or(e.szExePath.len());
            let path = std::path::PathBuf::from(String::from_utf16_lossy(&e.szExePath[..len]));
            if path.parent().is_some_and(|p| p.as_os_str().eq_ignore_ascii_case(dir.as_os_str())) {
                if let Some(n) = path.file_name() {
                    out.push(n.to_string_lossy().into_owned());
                }
            }
            ok = Module32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    out
}

/// Whole-window opacity (the toast's fade). Below 1 the window becomes layered; at 1 the
/// layered style comes off again so it draws as normal.
pub fn set_window_alpha(hwnd: isize, alpha: f32) {
    use windows::Win32::Foundation::COLORREF;
    let hwnd = HWND(hwnd as *mut _);
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        if alpha >= 1.0 {
            if ex & WS_EX_LAYERED.0 as isize != 0 {
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex & !(WS_EX_LAYERED.0 as isize));
            }
            return;
        }
        if ex & WS_EX_LAYERED.0 as isize == 0 {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | WS_EX_LAYERED.0 as isize);
        }
        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), (alpha.clamp(0.0, 1.0) * 255.0).round() as u8, LWA_ALPHA);
    }
}

/// Moves a file to the Recycle Bin (never deletes it for good). False if it could not.
pub fn recycle(path: &std::path::Path) -> bool {
    use windows::Win32::UI::Shell::{SHFileOperationW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FOF_WANTNUKEWARNING, FO_DELETE, SHFILEOPSTRUCTW};
    // The Recycle Bin needs a full path. A double-NUL-terminated list of one path.
    let Ok(path) = std::path::absolute(path) else { return false };
    let mut from: Vec<u16> = path.as_os_str().encode_wide_lossy();
    from.push(0);
    from.push(0);
    let mut op = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: windows::core::PCWSTR(from.as_ptr()),
        // WANTNUKEWARNING: where the file cannot go to the Recycle Bin (a network share, a
        // drive without one), Windows asks before deleting it for good.
        fFlags: (FOF_ALLOWUNDO.0 | FOF_NOCONFIRMATION.0 | FOF_WANTNUKEWARNING.0 | FOF_NOERRORUI.0 | FOF_SILENT.0) as u16,
        ..Default::default()
    };
    // SAFETY: `from` outlives the call and is double-NUL terminated as SHFileOperation needs.
    unsafe { SHFileOperationW(&mut op) == 0 && !op.fAnyOperationsAborted.as_bool() }
}

/// The first day of the week in the user's regional format (Control Panel\International
/// iFirstDayOfWeek): 0 is Monday ... 6 is Sunday. Read only.
pub fn first_day_of_week() -> Option<u32> {
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
    let mut buf = [0u16; 8];
    let mut len = (buf.len() * 2) as u32;
    // SAFETY: the buffer and its length in bytes are passed together.
    unsafe { RegGetValueW(HKEY_CURRENT_USER, windows::core::w!("Control Panel\\International"), windows::core::w!("iFirstDayOfWeek"), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as *mut _), Some(&mut len)).ok().ok()? };
    let text = String::from_utf16_lossy(&buf[..(len as usize / 2).saturating_sub(1)]);
    text.trim().parse::<u32>().ok().filter(|d| *d < 7)
}

/// A Yes/No question in a system message box; true for Yes.
pub fn ask_yes_no(title: &str, text: &str) -> bool {
    let t: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    let m: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe { MessageBoxW(None, windows::core::PCWSTR(m.as_ptr()), windows::core::PCWSTR(t.as_ptr()), MB_YESNO | MB_ICONQUESTION | MB_TOPMOST | MB_SETFOREGROUND) == IDYES }
}

/// The foreground window covers its whole monitor (a game or video), and is not the desktop.
pub fn foreground_is_fullscreen() -> bool {
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_invalid() || hwnd == GetDesktopWindow() || hwnd == GetShellWindow() {
            return false;
        }
        let mut class = [0u16; 64];
        let n = GetClassNameW(hwnd, &mut class) as usize;
        let class = String::from_utf16_lossy(&class[..n]);
        if class == "WorkerW" || class == "Progman" {
            return false;
        }
        // The visible frame (DWM), not the window rect with its invisible resize borders, or
        // a maximised window would count as full screen.
        let Some(f) = frame_bounds(hwnd) else { return false };
        let r = RECT { left: f.x, top: f.y, right: f.right(), bottom: f.bottom() };
        let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(mon, &mut info).as_bool() {
            return false;
        }
        let m = info.rcMonitor;
        r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom
    }
}

trait EncodeWide {
    fn encode_wide_lossy(&self) -> Vec<u16>;
}

impl EncodeWide for std::ffi::OsStr {
    fn encode_wide_lossy(&self) -> Vec<u16> {
        use std::os::windows::ffi::OsStrExt;
        self.encode_wide().collect()
    }
}

/// A tool window (out of Alt+Tab and the taskbar) that still takes focus, optionally hidden
/// from screen capture.
pub fn make_tool_window(hwnd: isize, hide_from_capture: bool) {
    let hwnd = HWND(hwnd as *mut _);
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | WS_EX_TOOLWINDOW.0 as isize);
        if hide_from_capture {
            let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
        }
    }
}

/// NativeMethods.SearchWindow: a top-level window with exactly this title, else a visible
/// one whose title contains it (any case). Minimised windows count.
pub fn search_window(title: &str) -> Option<u64> {
    if title.is_empty() {
        return None;
    }
    let wide: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    let exact = unsafe { FindWindowW(windows::core::PCWSTR::null(), windows::core::PCWSTR(wide.as_ptr())) };
    if let Ok(h) = exact {
        if !h.is_invalid() {
            return Some(h.0 as usize as u64);
        }
    }
    let lower = title.to_lowercase();
    // Process main windows, as ShareX: visible, unowned top-level windows with a title.
    struct Find {
        lower: String,
        own_pid: u32,
        found: Option<u64>,
    }
    unsafe extern "system" fn each(hwnd: HWND, lp: LPARAM) -> BOOL {
        let f = &mut *(lp.0 as *mut Find);
        if !IsWindowVisible(hwnd).as_bool() || GetWindow(hwnd, GW_OWNER).is_ok_and(|o| !o.is_invalid()) {
            return true.into();
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == f.own_pid {
            return true.into();
        }
        let mut buf = [0u16; 512];
        let n = GetWindowTextW(hwnd, &mut buf) as usize;
        if n > 0 && String::from_utf16_lossy(&buf[..n]).to_lowercase().contains(&f.lower) {
            f.found = Some(hwnd.0 as usize as u64);
            return false.into();
        }
        true.into()
    }
    let mut f = Find { lower, own_pid: unsafe { GetCurrentProcessId() }, found: None };
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut f as *mut _ as isize));
    }
    f.found
}

/// Restores a minimised window (CaptureWindow: restore, then wait 250 ms).
pub fn restore_if_minimized(hwnd: u64) -> bool {
    let h = HWND(hwnd as usize as *mut _);
    unsafe {
        if IsIconic(h).as_bool() {
            let _ = ShowWindow(h, SW_RESTORE);
            return true;
        }
    }
    false
}

/// Windows' accent colour (Settings > Personalization > Colors), as [r, g, b]: the DWM's
/// AccentColor value, stored as 0xAABBGGRR. Read only.
pub fn system_accent() -> Option<[u8; 3]> {
    use windows::Win32::System::Registry::HKEY_CURRENT_USER;
    let v = super::display::reg_dword(HKEY_CURRENT_USER, r"Software\Microsoft\Windows\DWM", "AccentColor")?;
    Some([v as u8, (v >> 8) as u8, (v >> 16) as u8])
}

/// Windows' proxy (Settings > Network > Proxy, manual setup) as "host:port", when one is on:
/// ShareX's Automatic proxy (WebRequest.GetSystemWebProxy). Read only.
pub fn system_proxy() -> Option<String> {
    use windows::Win32::System::Registry::HKEY_CURRENT_USER;
    const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Internet Settings";
    if super::display::reg_dword(HKEY_CURRENT_USER, KEY, "ProxyEnable")? == 0 {
        return None;
    }
    let server = super::display::reg_string(HKEY_CURRENT_USER, KEY, "ProxyServer")?;
    parse_proxy_server(&server)
}

/// "host:port", or "http=host:port;https=host:port;..." (the https one first).
pub fn parse_proxy_server(s: &str) -> Option<String> {
    let s = s.trim();
    if !s.contains('=') {
        return (!s.is_empty()).then(|| s.to_string());
    }
    let parts: Vec<(&str, &str)> = s.split(';').filter_map(|p| p.split_once('=')).map(|(k, v)| (k.trim(), v.trim())).collect();
    ["https", "http"].iter().find_map(|want| parts.iter().find(|(k, v)| k.eq_ignore_ascii_case(want) && !v.is_empty()).map(|(_, v)| v.to_string()))
}

#[cfg(test)]
mod proxy_tests {
    #[test]
    fn proxy_server_values_are_read() {
        assert_eq!(super::parse_proxy_server("10.0.0.1:3128").as_deref(), Some("10.0.0.1:3128"));
        assert_eq!(super::parse_proxy_server("http=a:80;https=b:443;ftp=c:21").as_deref(), Some("b:443"));
        assert_eq!(super::parse_proxy_server("http=a:80").as_deref(), Some("a:80"));
        assert_eq!(super::parse_proxy_server("socks=s:1080"), None);
    }
}

/// A window's client area on screen (CaptureClientArea), physical pixels.
pub fn client_rect(hwnd: isize) -> Option<Rect> {
    let hwnd = HWND(hwnd as *mut _);
    let mut cr = RECT::default();
    let mut origin = windows::Win32::Foundation::POINT::default();
    unsafe {
        if GetClientRect(hwnd, &mut cr).is_err() || !windows::Win32::Graphics::Gdi::ClientToScreen(hwnd, &mut origin).as_bool() {
            return None;
        }
    }
    let r = Rect::new(origin.x, origin.y, cr.right - cr.left, cr.bottom - cr.top);
    (!r.is_empty()).then_some(r)
}

fn taskbar() -> Option<HWND> {
    unsafe { FindWindowW(windows::core::w!("Shell_TrayWnd"), windows::core::PCWSTR::null()).ok().filter(|h| !h.is_invalid()) }
}

/// NativeMethods.SetTaskbarVisibilityIfIntersect(false, rect): hides the taskbar when it
/// overlaps `rect`; true if it did (show it again with `show_taskbar`).
pub fn hide_taskbar_if_over(rect: Rect) -> bool {
    let Some(h) = taskbar() else { return false };
    let mut r = RECT::default();
    unsafe {
        if GetWindowRect(h, &mut r).is_err() || !IsWindowVisible(h).as_bool() {
            return false;
        }
        let tb = Rect::new(r.left, r.top, r.right - r.left, r.bottom - r.top);
        if tb.intersect(&rect).is_none() {
            return false;
        }
        let _ = ShowWindow(h, SW_HIDE);
    }
    true
}

pub fn show_taskbar() {
    if let Some(h) = taskbar() {
        unsafe {
            let _ = ShowWindow(h, SW_SHOW);
        }
    }
}

/// DesktopIconManager.GetDesktopListViewHandle: the desktop's icon view.
fn desktop_icons() -> Option<HWND> {
    use windows::core::{w, PCWSTR};
    unsafe {
        let progman = FindWindowW(w!("Progman"), PCWSTR::null()).ok();
        let mut def = progman.and_then(|p| FindWindowExW(Some(p), None, w!("SHELLDLL_DefView"), PCWSTR::null()).ok()).filter(|h| !h.is_invalid());
        if def.is_none() {
            let mut worker: Option<HWND> = None;
            while let Ok(wk) = FindWindowExW(None, worker, w!("WorkerW"), PCWSTR::null()) {
                if wk.is_invalid() {
                    break;
                }
                if let Ok(d) = FindWindowExW(Some(wk), None, w!("SHELLDLL_DefView"), PCWSTR::null()) {
                    if !d.is_invalid() {
                        def = Some(d);
                        break;
                    }
                }
                worker = Some(wk);
            }
        }
        def.and_then(|d| FindWindowExW(Some(d), None, w!("SysListView32"), w!("FolderView")).ok()).filter(|h| !h.is_invalid())
    }
}

pub fn desktop_icons_visible() -> bool {
    desktop_icons().is_some_and(|h| unsafe { IsWindowVisible(h).as_bool() })
}

/// Shows or hides the desktop icons (CaptureAutoHideDesktopIcons).
pub fn set_desktop_icons(visible: bool) {
    if let Some(h) = desktop_icons() {
        unsafe {
            let _ = ShowWindow(h, if visible { SW_SHOW } else { SW_HIDE });
        }
    }
}

/// The window is maximised (NativeMethods.IsZoomed).
pub fn is_maximized(hwnd: isize) -> bool {
    unsafe { IsZoomed(HWND(hwnd as *mut _)).as_bool() }
}
