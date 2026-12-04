//! `lx`: LawyerX from the command line.
//!
//! A console program (unlike `lawyerx.exe`, which has no console) for scripts,
//! automation and people who live in a terminal. Captures and text recognition run
//! in this process with no window at all; other commands go to the running app.
// Byte-wise pixel loops read better as chunks_exact(4) than as_chunks; and a few worker
// entry points genuinely take many independent values.
#![allow(clippy::chunks_exact_to_as_chunks, clippy::too_many_arguments)]

use lx_core::{encode, Bitmap, Rect};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

const HELP: &str = "lx - LawyerX on the command line

USAGE
  lx capture <what> [-o FILE] [--time] [--gpu]
                                         capture straight to a PNG file, no window
                                         (--gpu: desktop duplication, as the app captures;
                                         slower to start, but reads some full-screen games
                                         that the default GDI capture shows black)
  lx ocr <FILE.png | what>              print the text in an image or on screen
  lx monitors                            list monitors and their coordinates
  lx <command>                           ask the running LawyerX to do something

WHAT
  screen                every monitor
  monitor N             one monitor (numbered left to right from 1, see `lx monitors`)
  window                the window in front
  region X,Y,W,H        a rectangle in screen pixels (may be negative left of the main monitor)

COMMANDS FOR THE RUNNING APP
  region  window  fullscreen  record  gif  palette  edit  pin  show  settings  quit

Without -o, the file is written to the current folder as `LawyerX <date> <time>.png`.";

fn fail(msg: impl std::fmt::Display) -> ExitCode {
    eprintln!("lx: {msg}");
    ExitCode::from(1)
}

/// Same rule as the app: LAWYERX_HOME, else a `data` folder next to the program, else
/// the per-user config folder. Needed to find the right running instance.
fn home() -> PathBuf {
    if let Some(p) = std::env::var_os("LAWYERX_HOME") {
        return PathBuf::from(p);
    }
    if let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("data"))) {
        if dir.is_dir() {
            return dir;
        }
    }
    dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("LawyerX")
}

#[cfg(windows)]
mod imp {
    use super::*;
    use lx_platform::os;

    /// Listed without a graphics device, which would cost 50-100 ms in a new process.
    pub fn monitors() -> Result<Vec<lx_platform::MonitorInfo>, String> {
        os::list_monitors().map_err(|e| e.to_string())
    }

    /// Resolves what to capture into a screen rectangle (None = every monitor).
    pub fn target(args: &[String]) -> Result<Option<Rect>, String> {
        match args.first().map(|s| s.as_str()) {
            None | Some("screen") | Some("all") => Ok(None),
            Some("window") => os::wins::foreground_window().map(|w| Some(w.rect)).ok_or_else(|| "no window is in front".to_string()),
            Some("monitor") => {
                let n: usize = args.get(1).and_then(|v| v.parse().ok()).ok_or("monitor needs a number, e.g. `monitor 1`")?;
                let list = monitors()?;
                list.get(n.wrapping_sub(1)).map(|m| Some(m.rect)).ok_or_else(|| format!("there are {} monitors", list.len()))
            }
            Some("region") => {
                let spec = args.get(1).ok_or("region needs X,Y,W,H")?;
                let n: Vec<i32> = spec.split(',').map(|v| v.trim().parse().map_err(|_| format!("not a number: {v}"))).collect::<Result<_, _>>()?;
                if n.len() != 4 || n[2] <= 0 || n[3] <= 0 {
                    return Err("region needs X,Y,W,H with a positive width and height".into());
                }
                Ok(Some(Rect::new(n[0], n[1], n[2], n[3])))
            }
            Some(other) => Err(format!("cannot capture {other:?}; use screen, monitor N, window or region X,Y,W,H")),
        }
    }

    /// Captured with GDI, one thread per monitor. The app uses desktop duplication on a
    /// device it keeps; a one-shot process would spend longer creating that device than
    /// GDI takes for the whole capture (docs/benchmarks.md).
    pub fn capture(area: Option<Rect>, gpu: bool) -> Result<(Bitmap, f64), String> {
        let t = Instant::now();
        if gpu {
            // Desktop duplication, as the app captures: slower here (it needs a device), but
            // it reads what GDI cannot, such as some full-screen games.
            let mut gfx = os::Gfx::new().map_err(|e| e.to_string())?;
            let frames = os::capture_area(&mut gfx, area);
            let desktop = gfx.virtual_desktop();
            let area = match area {
                Some(r) => r.intersect(&desktop).ok_or("that area is not on any monitor")?,
                None => desktop,
            };
            let refs: Vec<&os::Frame> = frames.iter().collect();
            let bitmap = os::compose(&gfx, &refs, area).map_err(|e| e.to_string())?;
            return Ok((bitmap, t.elapsed().as_secs_f64() * 1000.0));
        }
        let list = monitors()?;
        let desktop = list.iter().fold(Rect::default(), |acc, m| acc.union(&m.rect));
        let area = match area {
            Some(r) => r.intersect(&desktop).ok_or("that area is not on any monitor")?,
            None => desktop,
        };
        let bitmap = os::gdi_compose(&list, area).ok_or("the screen could not be read")?;
        Ok((bitmap, t.elapsed().as_secs_f64() * 1000.0))
    }

    pub fn ocr(bitmap: &Bitmap) -> Result<String, String> {
        os::ocr::recognize(bitmap, None).map(|r| r.text()).map_err(|e| e.to_string())
    }

    pub fn forward(command: u32) -> Result<(), String> {
        os::ipc::set_scope(&home().to_string_lossy());
        if os::ipc::send(command) {
            Ok(())
        } else {
            Err("LawyerX is not running (start lawyerx.exe first)".into())
        }
    }

    pub fn init() {
        os::init_process();
    }
}

fn command_code(name: &str) -> Option<u32> {
    // Must match `app::command` in the app.
    Some(match name {
        "region" => 1,
        "fullscreen" | "screen" => 2,
        "window" => 3,
        "cancel" => 4,
        "quit" | "exit" => 5,
        "edit" => 6,
        "show" | "history" => 7,
        "settings" => 8,
        "palette" => 9,
        "record" => 10,
        "gif" => 11,
        "pin" => 12,
        "update" => 17,
        "update-dev" => 18,
        _ => return None,
    })
}

#[cfg(windows)]
fn main() -> ExitCode {
    imp::init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(cmd) = args.first().map(|s| s.as_str()) else {
        println!("{HELP}");
        return ExitCode::SUCCESS;
    };
    match cmd {
        "-h" | "--help" | "help" => {
            println!("{HELP}");
            ExitCode::SUCCESS
        }
        "monitors" => match imp::monitors() {
            Ok(list) => {
                for (i, m) in list.iter().enumerate() {
                    println!("{}  {}x{} at {},{}  scale {:.0}%{}{}", i + 1, m.rect.w, m.rect.h, m.rect.x, m.rect.y, m.scale * 100.0, if m.primary { "  main" } else { "" }, if m.hdr { "  HDR" } else { "" });
                }
                ExitCode::SUCCESS
            }
            Err(e) => fail(e),
        },
        "capture" => {
            let rest = &args[1..];
            let out_at = rest.iter().position(|a| a == "-o" || a == "--out");
            let time = rest.iter().any(|a| a == "--time");
            let gpu = rest.iter().any(|a| a == "--gpu");
            let what: Vec<String> = rest.iter().enumerate().filter(|(i, a)| Some(*i) != out_at && Some(i.wrapping_sub(1)) != out_at && *a != "--time" && *a != "--gpu").map(|(_, a)| a.clone()).collect();
            let t0 = Instant::now();
            let area = match imp::target(&what) {
                Ok(a) => a,
                Err(e) => return fail(e),
            };
            let (bitmap, capture_ms) = match imp::capture(area, gpu) {
                Ok(b) => b,
                Err(e) => return fail(e),
            };
            let t1 = Instant::now();
            let png = match encode::png_bytes(&bitmap, encode::PngEffort::Fast) {
                Ok(p) => p,
                Err(e) => return fail(e),
            };
            let encode_ms = t1.elapsed().as_secs_f64() * 1000.0;
            let path = match out_at.and_then(|i| rest.get(i + 1)) {
                Some(p) => PathBuf::from(p),
                None => PathBuf::from(format!("LawyerX {}.png", jiff::ZonedDateTime::now().strftime("%Y-%m-%d %H.%M.%S"))),
            };
            if let Err(e) = std::fs::write(&path, &png) {
                return fail(format!("{}: {e}", path.display()));
            }
            println!("{}", path.display());
            if time {
                eprintln!("{}x{}  capture {capture_ms:.1} ms  encode {encode_ms:.1} ms  total {:.1} ms  {} KB", bitmap.width(), bitmap.height(), t0.elapsed().as_secs_f64() * 1000.0, png.len() / 1024);
            }
            ExitCode::SUCCESS
        }
        "ocr" => {
            let rest = &args[1..];
            let bitmap = match rest.first() {
                Some(p) if p.to_lowercase().ends_with(".png") => match std::fs::read(p).map_err(|e| e.to_string()).and_then(|b| encode::decode_png(&b)) {
                    Ok(b) => b,
                    Err(e) => return fail(format!("{p}: {e}")),
                },
                _ => match imp::target(rest).and_then(|a| imp::capture(a, false)) {
                    Ok((b, _)) => b,
                    Err(e) => return fail(e),
                },
            };
            match imp::ocr(&bitmap) {
                Ok(text) => {
                    println!("{text}");
                    ExitCode::SUCCESS
                }
                Err(e) => fail(e),
            }
        }
        other => match command_code(other) {
            Some(code) => match imp::forward(code) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => fail(e),
            },
            None => fail(format!("unknown command {other:?}; see `lx --help`")),
        },
    }
}

#[cfg(not(windows))]
fn main() -> ExitCode {
    let _ = (home, command_code, HELP);
    fail("this build has no capture backend for this operating system yet")
}
