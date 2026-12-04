//! latency: an app-agnostic stopwatch for screenshot tools.
//!
//! It knows nothing about LawyerX. It presses a hotkey the way a keyboard would
//! (SendInput) and then watches the screen and the clipboard from outside:
//!
//! * "overlay visible" is the compositor's own timestamp (`LastPresentTime` from DXGI
//!   Desktop Duplication) of the first desktop frame, after the key press, in which
//!   most of a monitor changed *and* the window at that monitor's centre belongs to the
//!   app under test (`--process`, or the launched program). Another app redrawing a whole
//!   monitor (a video, a game, an IDE) is not mistaken for the overlay.
//! * "on clipboard" is the arrival of WM_CLIPBOARDUPDATE after the selection is released.
//!
//! Because both signals come from Windows rather than from the app under test, the same
//! run is a fair comparison between LawyerX, ShareX and anything else.
//!
//! Usage:
//!   latency overlay <hotkey> --process NAME [--runs N] [--dismiss <key>] [--label text] [--cold]
//!   latency overlay --exe PATH [--arg A]... [--cold] ...
//!   latency clipboard <hotkey> --process NAME [--runs N] [--label text]
//!   latency snap <file.png> [--scale N]
//!   latency key <hotkey>
//!   latency proc <process-name>
// Byte-wise pixel loops read better as chunks_exact(4) than as_chunks; and a few worker
// entry points genuinely take many independent values.
#![allow(clippy::chunks_exact_to_as_chunks, clippy::too_many_arguments)]

#[cfg(not(windows))]
fn main() {
    eprintln!("the latency harness currently drives Windows only");
}

#[cfg(windows)]
fn main() {
    if let Err(e) = win::run() {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

#[cfg(windows)]
mod win {
    use lx_core::{encode, Bitmap};
    use std::time::{Duration, Instant};
    use windows::core::{w, Interface, PCWSTR};
    use windows::Win32::Foundation::*;
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
    use windows::Win32::Graphics::Direct3D11::*;
    use windows::Win32::Graphics::Dxgi::*;
    use windows::Win32::System::DataExchange::{AddClipboardFormatListener, GetClipboardSequenceNumber};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
    use windows::Win32::UI::HiDpi::*;
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    use windows::Win32::UI::WindowsAndMessaging::*;

    type Res<T> = std::result::Result<T, String>;

    /// Starts a program that may stay running (ShareX's first launch) without handing it any
    /// of this process's handles. `std::process::Command` lets the child inherit every
    /// inheritable handle, the caller's output pipe included, and a script reading that pipe
    /// then waits for as long as the program runs.
    fn launch_detached(exe: &str, args: &[String]) -> Res<()> {
        use windows::Win32::System::Threading::{CreateProcessW, DETACHED_PROCESS, PROCESS_INFORMATION, STARTF_USESTDHANDLES, STARTUPINFOW};
        let quote = |s: &str| format!("\"{}\"", s.replace('"', "\\\""));
        let mut line: Vec<u16> = std::iter::once(quote(exe)).chain(args.iter().map(|a| quote(a))).collect::<Vec<_>>().join(" ").encode_utf16().chain(Some(0)).collect();
        // Empty standard handles, so Windows does not copy ours into the child either.
        let si = STARTUPINFOW { cb: std::mem::size_of::<STARTUPINFOW>() as u32, dwFlags: STARTF_USESTDHANDLES, ..Default::default() };
        let mut pi = PROCESS_INFORMATION::default();
        unsafe {
            CreateProcessW(None, Some(windows::core::PWSTR(line.as_mut_ptr())), None, None, false, DETACHED_PROCESS, None, None, &si, &mut pi).map_err(|e| format!("{exe}: {e}"))?;
            let _ = CloseHandle(pi.hThread);
            let _ = CloseHandle(pi.hProcess);
        }
        Ok(())
    }

    fn qpc() -> i64 {
        let mut v = 0;
        unsafe {
            let _ = QueryPerformanceCounter(&mut v);
        }
        v
    }

    fn qpf() -> f64 {
        let mut v = 0;
        unsafe {
            let _ = QueryPerformanceFrequency(&mut v);
        }
        v as f64
    }

    // ---- key injection ----

    fn vk_of(name: &str) -> Option<VIRTUAL_KEY> {
        let n = name.to_ascii_lowercase();
        Some(match n.as_str() {
            "ctrl" | "control" => VK_CONTROL,
            "shift" => VK_SHIFT,
            "alt" => VK_MENU,
            "win" | "super" => VK_LWIN,
            "printscreen" | "prtsc" => VK_SNAPSHOT,
            "escape" | "esc" => VK_ESCAPE,
            "enter" | "return" => VK_RETURN,
            "space" => VK_SPACE,
            _ => {
                if let Some(num) = n.strip_prefix('f').and_then(|d| d.parse::<u16>().ok()) {
                    if (1..=24).contains(&num) {
                        return Some(VIRTUAL_KEY(VK_F1.0 + num - 1));
                    }
                }
                let key = n.strip_prefix("key").unwrap_or(&n);
                if key.len() == 1 {
                    let c = key.chars().next().unwrap().to_ascii_uppercase();
                    if c.is_ascii_alphanumeric() {
                        return Some(VIRTUAL_KEY(c as u16));
                    }
                }
                return None;
            }
        })
    }

    fn parse_combo(combo: &str) -> Res<Vec<VIRTUAL_KEY>> {
        combo.split('+').map(|p| vk_of(p.trim()).ok_or_else(|| format!("unknown key {p:?} in {combo:?}"))).collect()
    }

    fn key_input(vk: VIRTUAL_KEY, up: bool) -> INPUT {
        let mut flags = KEYBD_EVENT_FLAGS(0);
        if up {
            flags |= KEYEVENTF_KEYUP;
        }
        if vk == VK_SNAPSHOT || vk == VK_LWIN {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: 0, dwFlags: flags, time: 0, dwExtraInfo: 0 } } }
    }

    /// Presses the combination. Returns the QPC time just before the final key went down.
    fn press(keys: &[VIRTUAL_KEY]) -> i64 {
        let (mods, last) = keys.split_at(keys.len() - 1);
        unsafe {
            let downs: Vec<INPUT> = mods.iter().map(|k| key_input(*k, false)).collect();
            if !downs.is_empty() {
                SendInput(&downs, std::mem::size_of::<INPUT>() as i32);
            }
            let t = qpc();
            SendInput(&[key_input(last[0], false)], std::mem::size_of::<INPUT>() as i32);
            let mut ups = vec![key_input(last[0], true)];
            ups.extend(mods.iter().rev().map(|k| key_input(*k, true)));
            SendInput(&ups, std::mem::size_of::<INPUT>() as i32);
            t
        }
    }

    fn mouse(flags: MOUSE_EVENT_FLAGS, x: i32, y: i32) {
        unsafe {
            // Absolute coordinates are normalised to 0..65535 over the virtual desktop.
            let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
            let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
            let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
            let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN);
            let nx = ((x - vx) as f64 * 65535.0 / (vw - 1) as f64).round() as i32;
            let ny = ((y - vy) as f64 * 65535.0 / (vh - 1) as f64).round() as i32;
            let input = INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 {
                    mi: MOUSEINPUT { dx: nx, dy: ny, mouseData: 0, dwFlags: flags | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK, time: 0, dwExtraInfo: 0 },
                },
            };
            SendInput(&[input], std::mem::size_of::<INPUT>() as i32);
        }
    }

    /// The file name of the program that owns the top-level window at the centre of `r`.
    fn owner_at(r: &RECT) -> Option<String> {
        unsafe {
            let pt = POINT { x: (r.left + r.right) / 2, y: (r.top + r.bottom) / 2 };
            let hwnd = WindowFromPoint(pt);
            if hwnd.0.is_null() {
                return None;
            }
            let root = GetAncestor(hwnd, GA_ROOT);
            let mut pid = 0u32;
            GetWindowThreadProcessId(if root.0.is_null() { hwnd } else { root }, Some(&mut pid));
            let h = windows::Win32::System::Threading::OpenProcess(windows::Win32::System::Threading::PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let mut buf = [0u16; 1024];
            let mut len = buf.len() as u32;
            let ok = windows::Win32::System::Threading::QueryFullProcessImageNameW(h, windows::Win32::System::Threading::PROCESS_NAME_WIN32, windows::core::PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
            let _ = CloseHandle(h);
            ok.then(|| {
                let path = String::from_utf16_lossy(&buf[..len as usize]);
                path.rsplit(['\\', '/']).next().unwrap_or("").to_string()
            })
        }
    }

    /// True when the app under test owns what is shown at the monitor's centre.
    fn shown_by(w: &Watch, process: &str) -> bool {
        owner_at(&w.rect).is_some_and(|o| o.eq_ignore_ascii_case(process))
    }

    /// Ends every process with this file name and waits until they are gone (cold runs).
    fn kill_all(process: &str) {
        let _ = std::process::Command::new("taskkill").args(["/F", "/IM", process]).output();
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            let out = std::process::Command::new("tasklist").args(["/FI", &format!("IMAGENAME eq {process}"), "/NH"]).output();
            if out.map(|o| !String::from_utf8_lossy(&o.stdout).to_ascii_lowercase().contains(&process.to_ascii_lowercase())).unwrap_or(true) {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        // Let the desktop settle after the windows went away.
        std::thread::sleep(Duration::from_millis(1500));
    }

    /// The process the overlay must belong to: `--process`, else the launched program.
    fn target_process(args: &[String], trigger: &Trigger) -> Res<String> {
        if let Some(p) = arg_value(args, "--process") {
            return Ok(p);
        }
        match trigger {
            Trigger::Launch { exe, .. } => Ok(std::path::Path::new(exe).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()),
            Trigger::Keys(_) => Err("a hotkey trigger needs --process NAME (the app whose overlay to wait for)".into()),
        }
    }

    // ---- screen watching ----

    struct Watch {
        name: String,
        rect: RECT,
        device: ID3D11Device,
        ctx: ID3D11DeviceContext,
        dup: IDXGIOutputDuplication,
    }

    fn watches() -> Res<Vec<Watch>> {
        let mut out = Vec::new();
        unsafe {
            let factory: IDXGIFactory1 = CreateDXGIFactory1().map_err(|e| e.to_string())?;
            let mut ai = 0;
            while let Ok(adapter) = factory.EnumAdapters1(ai) {
                ai += 1;
                let mut oi = 0;
                let mut dev: Option<(ID3D11Device, ID3D11DeviceContext)> = None;
                while let Ok(output) = adapter.EnumOutputs(oi) {
                    oi += 1;
                    let od = output.GetDesc().map_err(|e| e.to_string())?;
                    if !od.AttachedToDesktop.as_bool() {
                        continue;
                    }
                    if dev.is_none() {
                        let mut d = None;
                        let mut c = None;
                        D3D11CreateDevice(&adapter, D3D_DRIVER_TYPE_UNKNOWN, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut d), None, Some(&mut c))
                            .map_err(|e| e.to_string())?;
                        dev = Some((d.unwrap(), c.unwrap()));
                    }
                    let (device, ctx) = dev.clone().unwrap();
                    let o1: IDXGIOutput1 = output.cast().map_err(|e| e.to_string())?;
                    let dup = o1.DuplicateOutput(&device).map_err(|e| format!("DuplicateOutput: {e}"))?;
                    let end = od.DeviceName.iter().position(|&c| c == 0).unwrap_or(od.DeviceName.len());
                    out.push(Watch { name: String::from_utf16_lossy(&od.DeviceName[..end]), rect: od.DesktopCoordinates, device, ctx, dup });
                }
            }
        }
        out.sort_by_key(|w| w.rect.left);
        Ok(out)
    }

    impl Watch {
        fn area(&self) -> i64 {
            (self.rect.right - self.rect.left) as i64 * (self.rect.bottom - self.rect.top) as i64
        }

        /// Polls once. Returns (present time in QPC ticks, changed area in pixels) when a
        /// new desktop image was composited since the last call.
        fn poll(&self) -> Option<(i64, i64)> {
            unsafe {
                let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
                let mut res = None;
                if self.dup.AcquireNextFrame(0, &mut info, &mut res).is_err() {
                    return None;
                }
                let mut changed = 0i64;
                if info.LastPresentTime != 0 && info.TotalMetadataBufferSize > 0 {
                    let mut buf = vec![0u8; info.TotalMetadataBufferSize as usize];
                    let mut needed = 0u32;
                    if self.dup.GetFrameDirtyRects(buf.len() as u32, buf.as_mut_ptr() as *mut RECT, &mut needed).is_ok() {
                        let n = needed as usize / std::mem::size_of::<RECT>();
                        let rects = std::slice::from_raw_parts(buf.as_ptr() as *const RECT, n);
                        changed = rects.iter().map(|r| (r.right - r.left) as i64 * (r.bottom - r.top) as i64).sum();
                    }
                }
                let _ = self.dup.ReleaseFrame();
                (info.LastPresentTime != 0).then_some((info.LastPresentTime, changed))
            }
        }

        fn drain(&self) {
            while self.poll().is_some() {}
        }
    }

    /// Returns true once no monitor has seen a large change for `quiet`.
    fn wait_quiet(ws: &[Watch], quiet: Duration, max: Duration) {
        let start = Instant::now();
        let mut last_big = Instant::now();
        while last_big.elapsed() < quiet && start.elapsed() < max {
            for w in ws {
                if let Some((_, changed)) = w.poll() {
                    if changed * 4 >= w.area() {
                        last_big = Instant::now();
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    struct Stats(Vec<f64>);
    impl Stats {
        fn line(&mut self, label: &str) -> String {
            if self.0.is_empty() {
                return format!("  {label:<34} no samples");
            }
            self.0.sort_by(|a, b| a.partial_cmp(b).unwrap());
            let n = self.0.len();
            format!(
                "  {label:<34} min {:>7.1}  median {:>7.1}  p95 {:>7.1}  max {:>7.1} ms  (n={n})",
                self.0[0],
                self.0[n / 2],
                self.0[((n as f64 * 0.95) as usize).min(n - 1)],
                self.0[n - 1]
            )
        }
    }

    /// How a test starts a capture: a hotkey, or launching a program (`--exe P --arg A ...`),
    /// which is how both LawyerX (`lawyerx region`) and ShareX (`-RectangleRegion`) can be
    /// driven identically.
    enum Trigger {
        Keys(Vec<VIRTUAL_KEY>),
        Launch { exe: String, args: Vec<String> },
    }

    impl Trigger {
        fn parse(args: &[String]) -> Res<(Trigger, String)> {
            if let Some(exe) = arg_value(args, "--exe") {
                let extra: Vec<String> = args.iter().enumerate().filter(|(i, a)| *a == "--arg" && *i + 1 < args.len()).map(|(i, _)| args[i + 1].clone()).collect();
                let label = format!("{} {}", std::path::Path::new(&exe).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), extra.join(" "));
                return Ok((Trigger::Launch { exe, args: extra }, label));
            }
            let combo = args.first().ok_or("give a hotkey or --exe PATH [--arg A]...")?;
            Ok((Trigger::Keys(parse_combo(combo)?), combo.clone()))
        }

        /// Fires the trigger; returns the QPC time just before it took effect.
        fn fire(&self) -> Res<i64> {
            match self {
                Trigger::Keys(k) => Ok(press(k)),
                Trigger::Launch { exe, args } => {
                    let t = qpc();
                    launch_detached(exe, args)?;
                    Ok(t)
                }
            }
        }
    }

    fn arg_value(args: &[String], name: &str) -> Option<String> {
        args.iter().position(|a| a == name).and_then(|i| args.get(i + 1).cloned())
    }

    fn cmd_overlay(args: &[String]) -> Res<()> {
        let (trigger, default_label) = Trigger::parse(args)?;
        let runs: usize = arg_value(args, "--runs").and_then(|v| v.parse().ok()).unwrap_or(15);
        let timeout = Duration::from_millis(arg_value(args, "--timeout").and_then(|v| v.parse().ok()).unwrap_or(4000));
        // Close the overlay with a key, or (better, it needs no keyboard focus) a command.
        let dismiss = match arg_value(args, "--dismiss-exe") {
            Some(exe) => {
                let extra: Vec<String> = args.iter().enumerate().filter(|(i, a)| *a == "--dismiss-arg" && *i + 1 < args.len()).map(|(i, _)| args[i + 1].clone()).collect();
                Trigger::Launch { exe, args: extra }
            }
            None => Trigger::Keys(parse_combo(&arg_value(args, "--dismiss").unwrap_or_else(|| "Escape".into()))?),
        };
        let label = arg_value(args, "--label").unwrap_or(default_label);
        let process = target_process(args, &trigger)?;
        // Cold: the app is ended before every run, so each run includes its start; no
        // warm-up run is set apart.
        let cold = args.iter().any(|a| a == "--cold");
        let ws = watches()?;
        let freq = qpf();
        let mut first = Stats(Vec::new());
        let mut all = Stats(Vec::new());
        let mut misses = 0;
        println!("overlay latency: {label} ({} monitors, {runs} runs{})", ws.len(), if cold { ", cold start each run" } else { "" });
        for run in 0..runs + usize::from(!cold) {
            if cold {
                kill_all(&process);
            }
            wait_quiet(&ws, Duration::from_millis(250), Duration::from_secs(3));
            ws.iter().for_each(|w| w.drain());
            let t0 = trigger.fire()?;
            let mut seen: Vec<Option<i64>> = vec![None; ws.len()];
            let deadline = Instant::now() + timeout;
            while seen.iter().any(|s| s.is_none()) && Instant::now() < deadline {
                for (i, w) in ws.iter().enumerate() {
                    if seen[i].is_some() {
                        continue;
                    }
                    if let Some((present, changed)) = w.poll() {
                        // Most of the monitor changed after the key press, and the app's own
                        // window is what is now shown there: the overlay is up.
                        if present >= t0 && changed * 2 >= w.area() && shown_by(w, &process) {
                            seen[i] = Some(present);
                        }
                    }
                }
                std::thread::yield_now();
            }
            let times: Vec<f64> = seen.iter().flatten().map(|p| (*p - t0) as f64 * 1000.0 / freq).collect();
            std::thread::sleep(Duration::from_millis(150));
            dismiss.fire()?;
            if times.is_empty() {
                misses += 1;
                println!("  run {run}: nothing appeared within {} s", timeout.as_secs_f32());
                continue;
            }
            // The first run includes one-time costs (page faults, caches); report it apart.
            if run == 0 && !cold {
                println!("  first press after idle: {:.1} ms (first monitor)", times.iter().cloned().fold(f64::MAX, f64::min));
                continue;
            }
            first.0.push(times.iter().cloned().fold(f64::MAX, f64::min));
            if times.len() == ws.len() {
                all.0.push(times.iter().cloned().fold(0.0, f64::max));
            }
        }
        println!("{}", first.line(if cold { "launch -> first monitor" } else { "key press -> first monitor" }));
        println!("{}", all.line(if cold { "launch -> every monitor" } else { "key press -> every monitor" }));
        if misses > 0 {
            println!("  {misses} run(s) showed no overlay");
        }
        Ok(())
    }

    unsafe extern "system" fn clip_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }

    fn cmd_clipboard(args: &[String]) -> Res<()> {
        let (trigger, default_label) = Trigger::parse(args)?;
        let runs: usize = arg_value(args, "--runs").and_then(|v| v.parse().ok()).unwrap_or(10);
        let label = arg_value(args, "--label").unwrap_or(default_label);
        let process = target_process(args, &trigger)?;
        let ws = watches()?;
        let freq = qpf();
        let hwnd = unsafe {
            let hinst: HINSTANCE = GetModuleHandleW(PCWSTR::null()).map_err(|e| e.to_string())?.into();
            let class = w!("LatencyClipWatch");
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(clip_proc), hInstance: hinst, lpszClassName: class, ..Default::default() });
            let h = CreateWindowExW(WINDOW_EX_STYLE(0), class, w!(""), WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, Some(hinst), None).map_err(|e| e.to_string())?;
            AddClipboardFormatListener(h).map_err(|e| e.to_string())?;
            h
        };
        let _ = hwnd;
        // Drag a 900x600 region on the primary monitor.
        let (ax, ay, bx, by) = (300, 250, 1200, 850);
        let mut original = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut original);
        }
        let mut stats = Stats(Vec::new());
        println!("selection release -> clipboard: {label} ({runs} runs, 901x601 region)");
        for run in 0..runs + 1 {
            wait_quiet(&ws, Duration::from_millis(250), Duration::from_secs(3));
            ws.iter().for_each(|w| w.drain());
            mouse(MOUSEEVENTF_MOVE, ax, ay);
            let t0 = trigger.fire()?;
            // Wait for the overlay before interacting with it.
            let deadline = Instant::now() + Duration::from_millis(4000);
            let mut up = false;
            while !up && Instant::now() < deadline {
                for w in &ws {
                    if let Some((present, changed)) = w.poll() {
                        if present >= t0 && changed * 2 >= w.area() && shown_by(w, &process) {
                            up = true;
                        }
                    }
                }
                std::thread::yield_now();
            }
            if !up {
                println!("  run {run}: overlay did not appear");
                continue;
            }
            // Some overlays are composited before they take input (ShareX's needed more than
            // 200 ms: half its drags were lost). The wait is outside what is measured.
            std::thread::sleep(Duration::from_millis(700));
            mouse(MOUSEEVENTF_LEFTDOWN, ax, ay);
            std::thread::sleep(Duration::from_millis(30));
            for step in 1..=10 {
                mouse(MOUSEEVENTF_MOVE, ax + (bx - ax) * step / 10, ay + (by - ay) * step / 10);
                std::thread::sleep(Duration::from_millis(8));
            }
            std::thread::sleep(Duration::from_millis(60));
            let seq = unsafe { GetClipboardSequenceNumber() };
            let t_release = qpc();
            mouse(MOUSEEVENTF_LEFTUP, bx, by);
            let mut got = None;
            let deadline = Instant::now() + Duration::from_millis(5000);
            while got.is_none() && Instant::now() < deadline {
                if unsafe { GetClipboardSequenceNumber() } != seq {
                    got = Some(qpc());
                }
                std::hint::spin_loop();
            }
            match got {
                Some(t) => {
                    let ms = (t - t_release) as f64 * 1000.0 / freq;
                    if run == 0 {
                        println!("  first after idle: {ms:.1} ms");
                    } else {
                        stats.0.push(ms);
                    }
                }
                None => println!("  run {run}: clipboard did not change within 5 s"),
            }
            // Let the app finish its after-capture work (saving, the notification).
            std::thread::sleep(Duration::from_millis(1200));
            // Close anything the app may have left open (an editor, a menu).
            press(&[VK_ESCAPE]);
        }
        mouse(MOUSEEVENTF_MOVE, original.x, original.y);
        println!("{}", stats.line("release -> clipboard changed"));
        Ok(())
    }

    /// Saves what is on screen right now, for checking the app's UI by eye.
    fn cmd_snap(args: &[String]) -> Res<()> {
        let path = args.first().ok_or("usage: latency snap <file.png> [--scale N] [--monitor N]")?;
        let scale: u32 = arg_value(args, "--scale").and_then(|v| v.parse().ok()).unwrap_or(2);
        let only: Option<usize> = arg_value(args, "--monitor").and_then(|v| v.parse().ok());
        let ws = watches()?;
        let picked: Vec<&Watch> = ws.iter().enumerate().filter(|(i, _)| only.is_none_or(|o| o == *i)).map(|(_, w)| w).collect();
        let left = picked.iter().map(|w| w.rect.left).min().ok_or("no monitor")?;
        let top = picked.iter().map(|w| w.rect.top).min().unwrap();
        let right = picked.iter().map(|w| w.rect.right).max().unwrap();
        let bottom = picked.iter().map(|w| w.rect.bottom).max().unwrap();
        let mut full = Bitmap::new((right - left) as u32, (bottom - top) as u32);
        for w in picked {
            unsafe {
                let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
                let mut res = None;
                let mut ok = false;
                // A new duplication's first frame is empty; wait for one with an image.
                for _ in 0..40 {
                    if w.dup.AcquireNextFrame(50, &mut info, &mut res).is_ok() {
                        if info.LastPresentTime != 0 {
                            ok = true;
                            break;
                        }
                        res = None;
                        let _ = w.dup.ReleaseFrame();
                    }
                }
                if !ok {
                    return Err(format!("{}: no frame", w.name));
                }
                let tex: ID3D11Texture2D = res.unwrap().cast().map_err(|e| e.to_string())?;
                let mut desc = D3D11_TEXTURE2D_DESC::default();
                tex.GetDesc(&mut desc);
                let sd = D3D11_TEXTURE2D_DESC { Usage: D3D11_USAGE_STAGING, BindFlags: 0, CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, MiscFlags: 0, ..desc };
                let mut staging = None;
                w.device.CreateTexture2D(&sd, None, Some(&mut staging)).map_err(|e| e.to_string())?;
                let staging = staging.unwrap();
                w.ctx.CopyResource(&staging, &tex);
                let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                w.ctx.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped)).map_err(|e| e.to_string())?;
                let mut piece = Bitmap::new(desc.Width, desc.Height);
                let row = desc.Width as usize * 4;
                for y in 0..desc.Height as usize {
                    std::ptr::copy_nonoverlapping((mapped.pData as *const u8).add(y * mapped.RowPitch as usize), piece.bgra_mut().as_mut_ptr().add(y * row), row);
                }
                w.ctx.Unmap(&staging, 0);
                let _ = w.dup.ReleaseFrame();
                piece.make_opaque();
                full.blit(&piece, w.rect.left - left, w.rect.top - top);
            }
        }
        let out = if scale > 1 { full.thumbnail(full.width() / scale, full.height() / scale) } else { full };
        let bytes = encode::png_bytes(&out, encode::PngEffort::Fast).map_err(|e| e.to_string())?;
        std::fs::write(path, bytes).map_err(|e| e.to_string())?;
        println!("saved {path} ({}x{})", out.width(), out.height());
        Ok(())
    }

    /// Memory and CPU of a running process by name: `latency proc NAME [--idle SECONDS]`.
    fn cmd_proc(args: &[String]) -> Res<()> {
        let name = args.first().ok_or("usage: latency proc NAME [--idle SECONDS]")?.to_lowercase();
        let idle: u64 = arg_value(args, "--idle").and_then(|v| v.parse().ok()).unwrap_or(10);
        let sample = || -> Res<(u64, u64, f64)> {
            let out = std::process::Command::new("powershell").args(["-NoProfile", "-Command", &format!("$p = Get-Process -Name '{}' -ErrorAction Stop | Sort-Object WorkingSet64 -Descending | Select-Object -First 1; \"$($p.WorkingSet64) $($p.PrivateMemorySize64) $($p.TotalProcessorTime.TotalMilliseconds)\"", name.trim_end_matches(".exe"))]).output().map_err(|e| e.to_string())?;
            let s = String::from_utf8_lossy(&out.stdout);
            let v: Vec<f64> = s.split_whitespace().filter_map(|x| x.replace(',', ".").parse().ok()).collect();
            if v.len() != 3 {
                return Err(format!("process {name} not found"));
            }
            Ok((v[0] as u64, v[1] as u64, v[2]))
        };
        let (_, _, cpu0) = sample()?;
        std::thread::sleep(Duration::from_secs(idle));
        let (ws, private, cpu1) = sample()?;
        println!("{name}: working set {:.1} MB, private {:.1} MB, CPU used in {idle} s idle: {:.0} ms", ws as f64 / 1048576.0, private as f64 / 1048576.0, cpu1 - cpu0);
        Ok(())
    }

    pub fn run() -> Res<()> {
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
        let args: Vec<String> = std::env::args().skip(1).collect();
        let rest = if args.len() > 1 { &args[1..] } else { &[] };
        match args.first().map(|s| s.as_str()) {
            Some("overlay") => cmd_overlay(rest),
            Some("clipboard") => cmd_clipboard(rest),
            Some("snap") => cmd_snap(rest),
            Some("key") => {
                let keys = parse_combo(rest.first().ok_or("usage: latency key <hotkey>")?)?;
                press(&keys);
                Ok(())
            }
            Some("click") => {
                let x: i32 = rest.first().and_then(|v| v.parse().ok()).ok_or("usage: latency click <x> <y>")?;
                let y: i32 = rest.get(1).and_then(|v| v.parse().ok()).ok_or("usage: latency click <x> <y>")?;
                mouse(MOUSEEVENTF_MOVE, x, y);
                std::thread::sleep(Duration::from_millis(40));
                mouse(MOUSEEVENTF_LEFTDOWN, x, y);
                mouse(MOUSEEVENTF_LEFTUP, x, y);
                Ok(())
            }
            Some("proc") => cmd_proc(rest),
            // Which program is shown at each monitor's centre (what overlay detection checks).
            Some("owners") => {
                for w in watches()? {
                    println!("{}: {}", w.name, owner_at(&w.rect).unwrap_or_else(|| "(none)".into()));
                }
                Ok(())
            }
            Some("move") => {
                let x: i32 = rest.first().and_then(|v| v.parse().ok()).ok_or("usage: latency move <x> <y>")?;
                let y: i32 = rest.get(1).and_then(|v| v.parse().ok()).ok_or("usage: latency move <x> <y>")?;
                mouse(MOUSEEVENTF_MOVE, x, y);
                Ok(())
            }
            _ => Err("commands: overlay, clipboard, snap, proc, owners, key, click, move".into()),
        }
    }
}
