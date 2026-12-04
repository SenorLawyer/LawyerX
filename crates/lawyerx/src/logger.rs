//! Minimal logger: one line per event, to a file, to memory (the Debug log window) and (when
//! attached) the console. Lines are ShareX's: `yyyy-MM-dd HH:mm:ss.fff - message`.
//! LawyerX collects no telemetry; this log never leaves the machine unless the user uploads it.

use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

/// What the Debug log window shows. ShareX keeps everything; this keeps the newest 1 MB so the
/// window stays quick to lay out after days of running.
const MEMORY_CAP: usize = 1 << 20;

static MEMORY: Mutex<String> = Mutex::new(String::new());
/// Bumped on every line, so the window knows when to read again.
static GENERATION: AtomicU64 = AtomicU64::new(0);
static FILE_PATH: OnceLock<PathBuf> = OnceLock::new();

struct Logger {
    file: Mutex<Option<File>>,
}

/// One log line as ShareX writes it (Logger.cs:104-130).
fn line(level: log::Level, message: &std::fmt::Arguments) -> String {
    let when = crate::clock::Local::now().format("%Y-%m-%d %H:%M:%S%.3f");
    match level {
        log::Level::Error => format!("{when} - Error: {message}\n"),
        log::Level::Warn => format!("{when} - Warning: {message}\n"),
        _ => format!("{when} - {message}\n"),
    }
}

fn remember(text: &str) {
    let mut m = MEMORY.lock().unwrap_or_else(|e| e.into_inner());
    m.push_str(text);
    if m.len() > MEMORY_CAP {
        // Drop whole lines from the front.
        let mut over = m.len() - MEMORY_CAP / 2;
        while !m.is_char_boundary(over) {
            over += 1;
        }
        let cut = m[over..].find('\n').map(|i| over + i + 1).unwrap_or(over);
        m.drain(..cut);
    }
    GENERATION.fetch_add(1, Ordering::Release);
}

impl log::Log for Logger {
    fn enabled(&self, m: &log::Metadata) -> bool {
        // Dependencies are chatty at info level; keep their warnings and our own info.
        m.level() <= log::Level::Warn || m.target().starts_with("lawyerx") || m.target().starts_with("lx_")
    }

    fn log(&self, record: &log::Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let line = line(record.level(), record.args());
        if let Some(f) = self.file.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            let _ = f.write_all(line.as_bytes());
        }
        remember(&line);
        let _ = std::io::stderr().write_all(line.as_bytes());
    }

    fn flush(&self) {}
}

pub fn init(dir: &Path) {
    let _ = std::fs::create_dir_all(dir);
    let path = dir.join("lawyerx.log");
    // Keep one previous session for diagnosing "it broke last time".
    let _ = std::fs::rename(&path, dir.join("lawyerx.previous.log"));
    let file = File::create(&path).ok();
    if file.is_some() {
        let _ = FILE_PATH.set(path);
    }
    let logger = Logger { file: Mutex::new(file) };
    if log::set_boxed_logger(Box::new(logger)).is_ok() {
        log::set_max_level(log::LevelFilter::Info);
    }
    // A windowed app has no console, so a panic would otherwise vanish without a trace.
    std::panic::set_hook(Box::new(|info| {
        log::error!("panic: {info}");
        // ShareX's ErrorWindow for an unhandled exception, shown at the next start. Only where
        // a panic ends the program (release builds); a debug build's caught panics are no crash.
        if let Some(dir) = self::file().and_then(|f| f.parent().map(Path::to_path_buf)).filter(|_| cfg!(panic = "abort")) {
            let message = info.payload().downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| info.payload().downcast_ref::<String>().cloned()).unwrap_or_else(|| "Unexpected error".into());
            let backtrace = std::backtrace::Backtrace::force_capture();
            crate::errorwin::save_crash(&dir, &message, &format!("{info}\r\n\r\n{backtrace}"));
        }
    }));
}

/// The lines kept since startup, and their generation.
pub fn text() -> (String, u64) {
    let m = MEMORY.lock().unwrap_or_else(|e| e.into_inner());
    (m.clone(), GENERATION.load(Ordering::Acquire))
}

pub fn generation() -> u64 {
    GENERATION.load(Ordering::Acquire)
}

/// The log file, when one is being written.
pub fn file() -> Option<PathBuf> {
    FILE_PATH.get().cloned()
}

/// Writes a line as the app's own logger would (for "Loaded assemblies").
pub fn write(message: &str) {
    log::info!(target: "lawyerx", "{message}");
}

#[cfg(test)]
pub(crate) fn push_for_test(message: &str) {
    remember(&line(log::Level::Info, &format_args!("{message}")));
}

#[cfg(test)]
mod tests {
    #[test]
    fn lines_look_like_sharex() {
        let l = super::line(log::Level::Info, &format_args!("Hello"));
        assert!(l.ends_with(" - Hello\n"), "{l}");
        assert_eq!(l.len(), "2026-12-03 10:11:12.123 - Hello\n".len());
        assert!(super::line(log::Level::Warn, &format_args!("x")).contains(" - Warning: x"));
    }
}
