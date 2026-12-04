//! What happens to a capture after the pixels exist.
//!
//! The capture type and file naming. The slow work that follows a capture (encoding,
//! saving, indexing, uploading) lives in `services`.

use lx_core::{Bitmap, Rect};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// A finished capture and what is known about where it came from.
#[derive(Clone, Debug)]
pub struct Capture {
    pub bitmap: Arc<Bitmap>,
    /// Source rectangle on the virtual desktop.
    pub rect: Rect,
    /// Application and window title that were in front when capture started.
    pub app: String,
    pub title: String,
}

/// `LawyerX 2026-12-03 14.22.05.png`, sorted naturally by time in any file manager.
pub fn file_name(now: crate::clock::Local) -> String {
    format!("LawyerX {}.png", now.format("%Y-%m-%d %H.%M.%S"))
}

/// The default naming pattern; gives the same names as before patterns existed.
pub const DEFAULT_PATTERN: &str = "LawyerX %y-%mo-%d %h.%mi.%s";

/// A sub folder from ShareX's sub folder pattern ("%y-%mo", "%y\%mo"): each part expanded as
/// a name is. `None` for an empty pattern (no sub folder).
pub fn folder_from_pattern(pattern: &str, now: crate::clock::Local, app: &str, title: &str) -> Option<std::path::PathBuf> {
    let parts: Vec<String> = pattern
        .split(['\\', '/'])
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(|p| expand_pattern(p, now, app, title))
        .filter(|p| !p.is_empty())
        .collect();
    (!parts.is_empty()).then(|| parts.iter().collect())
}

/// Expands a ShareX-style file name pattern and adds the extension:
/// `%y` year, `%yy` two-digit year, `%mo` month, `%d` day, `%h` hour, `%mi` minute,
/// `%s` second, `%ms` millisecond, `%pn` process name, `%t` window title, `%unix` seconds
/// since 1970, `%guid` a random GUID, `%%` a percent sign; and, as in ShareX, random
/// characters with an optional count: `%ra{10}` ten letters and digits, `%rx{8}` hex
/// digits, `%rn{6}` digits (`%rn` alone gives four). Characters Windows does not allow in
/// names are replaced, and the name is kept to 120 characters.
pub fn name_from_pattern(pattern: &str, now: crate::clock::Local, app: &str, title: &str, ext: &str) -> String {
    name_with(pattern, now, app, title, ext, &NameOpts::default())
}

/// NameParser's limits and time zone (AdvancedSettings.NamePatternMaxLength and
/// NamePatternMaxTitleLength, UploadSettings.CustomTimeZone); 0 / None for none.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NameOpts {
    pub max_name: usize,
    pub max_title: usize,
    /// Minutes east of UTC of the custom time zone, now.
    pub utc_offset: Option<i32>,
}

fn truncate_chars(s: &str, n: usize) -> String {
    if n == 0 { s.to_string() } else { s.chars().take(n).collect() }
}

/// `name_from_pattern` with a task's NameParser settings.
pub fn name_with(pattern: &str, now: crate::clock::Local, app: &str, title: &str, ext: &str, o: &NameOpts) -> String {
    let pattern = if pattern.trim().is_empty() { DEFAULT_PATTERN } else { pattern };
    // The time as it is in that zone, read as if it were local time.
    let now = o
        .utc_offset
        .filter(|m| m.abs() < 24 * 60)
        .map(|m| now.with_offset(m * 60))
        .unwrap_or(now);
    let title = truncate_chars(title, o.max_title);
    let mut name = truncate_chars(&expand_pattern(pattern, now, app, &title), o.max_name);
    if name.is_empty() {
        name = "LawyerX".into();
    }
    finish_name(name, ext)
}

/// ApplicationConfig.NameParserAutoIncrementNumber: the counter `%i` and its forms show, one
/// more for every name that uses it (shared by every task, saved with the settings).
pub static AUTO_INCREMENT: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

thread_local! {
    /// Naming for a preview: shows the next number without using it up.
    static PREVIEW: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// `name_from_pattern` for showing what a pattern makes, without counting `%i` up.
pub fn name_preview(pattern: &str, now: crate::clock::Local, app: &str, title: &str, ext: &str) -> String {
    PREVIEW.with(|p| p.set(true));
    let name = name_from_pattern(pattern, now, app, title, ext);
    PREVIEW.with(|p| p.set(false));
    name
}

const ALPHANUMERIC: &str = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
const ALPHANUMERIC_INVERSE: &str = "0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";

/// NumberExtensions.ToBase: no digits at all for 0, as ShareX.
fn to_base(value: i32, radix: u32, digits: &str) -> String {
    let d: Vec<char> = digits.chars().collect();
    if radix < 2 || radix as usize > d.len() {
        return String::new();
    }
    let mut q = value.unsigned_abs();
    let mut out = Vec::new();
    while q > 0 {
        out.push(d[(q % radix) as usize]);
        q /= radix;
    }
    out.iter().rev().collect()
}

fn pad(s: String, n: usize) -> String {
    format!("{s:0>n$}")
}

/// NameParser's auto increment tokens (NameParser.cs:155-231), in its order.
pub fn auto_increment(pattern: &str, n: i32) -> String {
    let mut s = pattern.to_string();
    // "%tok{a,b}" occurrences: the whole match and its numbers.
    let args = |s: &str, tok: &str| -> Vec<(String, Vec<i64>)> {
        let mut out = Vec::new();
        let open = format!("{tok}{{");
        let mut rest = s;
        while let Some(i) = rest.find(&open) {
            let after = &rest[i + open.len()..];
            let Some(j) = after.find('}') else { break };
            let nums = after[..j].split(',').map(|x| x.trim().parse().unwrap_or(0)).collect();
            out.push((format!("{open}{}}}", &after[..j]), nums));
            rest = &after[j..];
        }
        out
    };
    let one = |v: &[i64]| v.first().copied().unwrap_or(0).max(0) as usize;
    for (whole, v) in args(&s, "%ib") {
        s = s.replace(&whole, &pad(to_base(n, v.first().copied().unwrap_or(0) as u32, ALPHANUMERIC_INVERSE), v.get(1).copied().unwrap_or(0).max(0) as usize));
    }
    for (whole, v) in args(&s, "%iB") {
        s = s.replace(&whole, &pad(to_base(n, v.first().copied().unwrap_or(0) as u32, ALPHANUMERIC), v.get(1).copied().unwrap_or(0).max(0) as usize));
    }
    type Form<'a> = (&'a str, Box<dyn Fn(usize) -> String + 'a>);
    let forms: [Form; 7] = [
        ("%iAa", Box::new(|w| pad(to_base(n, 62, ALPHANUMERIC), w))),
        ("%iaA", Box::new(|w| pad(to_base(n, 62, ALPHANUMERIC_INVERSE), w))),
        ("%ia", Box::new(|w| pad(to_base(n, 36, ALPHANUMERIC), w).to_lowercase())),
        ("%iA", Box::new(|w| pad(to_base(n, 36, ALPHANUMERIC), w).to_uppercase())),
        ("%ix", Box::new(|w| format!("{n:0w$x}"))),
        ("%iX", Box::new(|w| format!("{n:0w$X}"))),
        ("%i", Box::new(|w| format!("{n:0w$}"))),
    ];
    for (tok, f) in forms.iter() {
        for (whole, v) in args(&s, tok) {
            s = s.replace(&whole, &f(one(&v)));
        }
        s = s.replace(tok, &f(0));
    }
    s
}

/// A pattern's tokens filled in and the characters Windows does not allow in names replaced;
/// empty when it expands to nothing.
pub(crate) fn expand_pattern(pattern: &str, now: crate::clock::Local, app: &str, title: &str) -> String {
    let counted;
    let pattern = if pattern.contains("%i") {
        let n = if PREVIEW.with(|p| p.get()) {
            AUTO_INCREMENT.load(std::sync::atomic::Ordering::SeqCst).wrapping_add(1)
        } else {
            AUTO_INCREMENT.fetch_add(1, std::sync::atomic::Ordering::SeqCst).wrapping_add(1)
        };
        counted = auto_increment(pattern, n);
        counted.as_str()
    } else {
        pattern
    };
    let process = app.rsplit(['\\', '/']).next().unwrap_or(app);
    let process = process.strip_suffix(".exe").or_else(|| process.strip_suffix(".EXE")).unwrap_or(process);
    let random = (now.timestamp_subsec_nanos() ^ std::process::id().wrapping_mul(2_654_435_761)) % 10_000;
    // Random characters for %ra, %rx, %rn{n} and %guid (xorshift; names, not secrets).
    let mut seed = (now.timestamp_nanos_opt().unwrap_or(0) as u64) ^ ((std::process::id() as u64) << 32) ^ 0x9E37_79B9_7F4A_7C15;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let mut random_chars = |set: &[u8], n: usize| -> String { (0..n).map(|_| set[(next() % set.len() as u64) as usize] as char).collect() };
    const ALNUM: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    const HEX: &[u8] = b"0123456789abcdef";
    const DIGITS: &[u8] = b"0123456789";
    // ShareX's random tokens with a count in braces first: %ra{10}.
    let mut expanded = String::new();
    let mut rest = pattern;
    while let Some(i) = rest.find('%') {
        expanded.push_str(&rest[..i]);
        let tail = &rest[i..];
        let random_token = [("%ra", ALNUM), ("%rx", HEX), ("%rn", DIGITS)].into_iter().find(|(t, _)| tail.starts_with(t));
        let counted = random_token.and_then(|(t, set)| {
            let after = &tail[t.len()..];
            let close = after.strip_prefix('{')?.find('}')?;
            let n: usize = after[1..1 + close].trim().parse().ok()?;
            Some((set, n.min(64), t.len() + close + 2))
        });
        match (random_token, counted) {
            (_, Some((set, n, used))) => {
                expanded.push_str(&random_chars(set, n));
                rest = &tail[used..];
            }
            (Some(("%ra", set)), None) | (Some(("%rx", set)), None) => {
                expanded.push_str(&random_chars(set, 1));
                rest = &tail[3..];
            }
            _ if tail.starts_with("%guid") => {
                let h = random_chars(HEX, 32);
                expanded.push_str(&format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..]));
                rest = &tail[5..];
            }
            _ if tail.starts_with("%unix") => {
                expanded.push_str(&now.timestamp().to_string());
                rest = &tail[5..];
            }
            _ if tail.starts_with("%%") => {
                expanded.push_str("%%");
                rest = &tail[2..];
            }
            _ => {
                expanded.push('%');
                rest = &tail[1..];
            }
        }
    }
    expanded.push_str(rest);
    let pattern = expanded.as_str();
    // Longest tokens first, so %ms is not read as %m + s, nor %yy as %y + y.
    let tokens: [(&str, String); 12] = [
        ("%%", "%".into()),
        ("%yy", now.format("%y").to_string()),
        ("%ms", format!("{:03}", now.timestamp_subsec_millis())),
        ("%mo", now.format("%m").to_string()),
        ("%mi", now.format("%M").to_string()),
        ("%pn", process.to_string()),
        ("%rn", format!("{random:04}")),
        ("%y", now.format("%Y").to_string()),
        ("%d", now.format("%d").to_string()),
        ("%h", now.format("%H").to_string()),
        ("%s", now.format("%S").to_string()),
        ("%t", title.to_string()),
    ];
    let mut out = String::new();
    let mut rest = pattern;
    'outer: while !rest.is_empty() {
        for (tok, val) in &tokens {
            if let Some(after) = rest.strip_prefix(tok) {
                out.push_str(val);
                rest = after;
                continue 'outer;
            }
        }
        let c = rest.chars().next().unwrap();
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    let mut name: String = out.chars().map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { '_' } else { c }).collect();
    name = name.trim().trim_end_matches('.').to_string();
    if name.chars().count() > 120 {
        name = name.chars().take(120).collect::<String>().trim_end().to_string();
    }
    name
}

/// A file name from an expanded name: device names Windows reserves get a "_", then the
/// extension.
fn finish_name(mut name: String, ext: &str) -> String {
    // Names Windows reserves for devices (CON, NUL, COM1...) would write nowhere.
    let stem = name.split('.').next().unwrap_or(&name).trim().to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") || ((stem.starts_with("COM") || stem.starts_with("LPT")) && stem.len() == 4 && stem.as_bytes()[3].is_ascii_digit());
    if reserved {
        name.insert(0, '_');
    }
    format!("{name}.{ext}")
}

/// Picks a path in `dir` that does not exist yet (two captures in one second get " (2)").
pub fn unique_path(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(name);
    if !first.exists() {
        return first;
    }
    let (stem, ext) = name.rsplit_once('.').unwrap_or((name, "png"));
    (2..).map(|n| dir.join(format!("{stem} ({n}).{ext}"))).find(|p| !p.exists()).unwrap()
}

#[cfg(test)]
mod auto_increment_tests {
    use super::auto_increment;

    #[test]
    fn counter_tokens_as_sharex() {
        assert_eq!(auto_increment("a%i", 7), "a7");
        assert_eq!(auto_increment("%i{3}", 7), "007");
        assert_eq!(auto_increment("%ix", 255), "ff");
        assert_eq!(auto_increment("%iX{4}", 255), "00FF");
        assert_eq!(auto_increment("%ia", 35), "z");
        assert_eq!(auto_increment("%iA{2}", 35), "0Z");
        assert_eq!(auto_increment("%iAa", 61), "z");
        assert_eq!(auto_increment("%iaA", 61), "Z");
        assert_eq!(auto_increment("%ib{2,8}", 5), "00000101");
        assert_eq!(auto_increment("%ia", 0), "", "ToBase writes no digit for 0");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sub_folders_follow_sharex_patterns() {
        let t = crate::clock::Local::from_ymd_hms(2026, 12, 3, 14, 2, 11).unwrap();
        assert_eq!(folder_from_pattern("%y-%mo", t, "", ""), Some(std::path::PathBuf::from("2026-12")));
        assert_eq!(folder_from_pattern("%y\\%mo", t, "", ""), Some(std::path::PathBuf::from("2026").join("12")));
        assert_eq!(folder_from_pattern("  ", t, "", ""), None);
        // A part that expands to nothing is left out, not named "LawyerX".
        assert_eq!(folder_from_pattern("%pn", t, "", ""), None);
        assert_eq!(folder_from_pattern("%pn\\%y", t, "", ""), Some(std::path::PathBuf::from("2026")));
    }

    #[test]
    fn file_names_sort_by_time() {
        let a = file_name(crate::clock::Local::from_ymd_hms(2026, 12, 3, 9, 5, 7).unwrap());
        let b = file_name(crate::clock::Local::from_ymd_hms(2026, 12, 3, 14, 22, 5).unwrap());
        assert_eq!(a, "LawyerX 2026-12-03 09.05.07.png");
        assert!(a < b);
    }

    #[test]
    fn patterns_expand_like_sharex() {
        let t = crate::clock::Local::from_ymd_hms(2026, 12, 3, 9, 5, 7).unwrap();
        assert_eq!(name_from_pattern(DEFAULT_PATTERN, t, "", "", "png"), file_name(t), "the default keeps the old names");
        assert_eq!(name_from_pattern("%y-%mo-%d_%h-%mi-%s", t, "", "", "jpg"), "2026-12-03_09-05-07.jpg");
        assert_eq!(name_from_pattern("%yy%mo%d %pn", t, r"C:\Apps\Code.exe", "", "png"), "261203 Code.png");
        assert_eq!(name_from_pattern("%t", t, "", "a/b: c?", "png"), "a_b_ c_.png", "unsafe characters are replaced");
        assert_eq!(name_from_pattern("100%% %ms", t, "", "", "png"), "100% 000.png");
        assert_eq!(name_from_pattern("   ", t, "", "", "png"), file_name(t));
        assert_eq!(name_from_pattern("%t", t, "", "", "png"), "LawyerX.png", "never an empty name");
        assert_eq!(name_from_pattern("%t", t, "", "nul", "png"), "_nul.png", "device names are avoided");
        // NamePatternMaxTitleLength cuts the title, NamePatternMaxLength the whole name.
        let o = NameOpts { max_name: 6, max_title: 3, utc_offset: None };
        assert_eq!(name_with("%t", t, "", "abcdef", "png", &o), "abc.png");
        assert_eq!(name_with("x%tx%t", t, "", "abcdef", "png", &o), "xabcxa.png");
        assert_eq!(name_from_pattern("COM3", t, "", "", "png"), "_COM3.png");
        assert_eq!(name_from_pattern("CONTRACT", t, "", "", "png"), "CONTRACT.png");
        let long = name_from_pattern(&"x".repeat(300), t, "", "", "png");
        assert_eq!(long.len(), 124);
        // ShareX's random tokens, with and without a count.
        let ra = name_from_pattern("%ra{10}", t, "", "", "png");
        assert!(ra.len() == 14 && ra[..10].chars().all(|c| c.is_ascii_alphanumeric()), "{ra}");
        let rx = name_from_pattern("x%rx{8}y", t, "", "", "png");
        assert!(rx.starts_with('x') && rx[1..9].chars().all(|c| c.is_ascii_hexdigit()) && &rx[9..] == "y.png", "{rx}");
        assert_eq!(name_from_pattern("%rn{6}", t, "", "", "png").len(), 10);
        assert_eq!(name_from_pattern("%rn", t, "", "", "png").len(), 8, "%rn alone stays four digits");
        assert_eq!(name_from_pattern("%unix", t, "", "", "png"), format!("{}.png", t.timestamp()));
        assert_eq!(name_from_pattern("%guid", t, "", "", "png").len(), 36 + 4);
        assert_eq!(name_from_pattern("50%% %ra{x}", t, "", "", "png").len(), "50% ".len() + 1 + "{x}".len() + 4, "a bad count leaves one random character and the text");
    }

    #[test]
    fn unique_path_avoids_collisions() {
        let dir = std::env::temp_dir().join(format!("lx-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p1 = unique_path(&dir, "a.png");
        std::fs::write(&p1, b"x").unwrap();
        let p2 = unique_path(&dir, "a.png");
        assert_eq!(p2.file_name().unwrap(), "a (2).png");
        std::fs::write(&p2, b"x").unwrap();
        assert_eq!(unique_path(&dir, "a.png").file_name().unwrap(), "a (3).png");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// One of ShareX's actions (ExternalProgram): a program run on the saved file after capture.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct ExternalProgram {
    pub active: bool,
    pub name: String,
    pub path: String,
    pub args: String,
    /// The output file's extension; empty means the program changes the file in place.
    pub output_ext: String,
    /// Only files with these extensions (any separators, "jpg png"); empty means all.
    pub extensions: String,
    pub hidden: bool,
    pub delete_input: bool,
}

impl ExternalProgram {
    /// From an entry of TaskSettings.ExternalPrograms.
    pub fn of(v: &serde_json::Value) -> Self {
        let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
        let b = |k: &str| v.get(k).and_then(|x| x.as_bool()).unwrap_or(false);
        Self { active: b("IsActive"), name: s("Name"), path: s("Path"), args: s("Args"), output_ext: s("OutputExtension"), extensions: s("Extensions"), hidden: b("HiddenWindow"), delete_input: b("DeleteInputFile") }
    }

    /// ExternalProgram.CheckExtension: the file ends in one of the listed extensions.
    pub fn takes(&self, path: &str) -> bool {
        if path.trim().is_empty() {
            return false;
        }
        if self.extensions.trim().is_empty() {
            return true;
        }
        let lower = path.to_lowercase();
        self.extensions.split(|c: char| !c.is_alphanumeric()).filter(|e| !e.is_empty()).any(|e| lower.ends_with(&format!(".{}", e.to_lowercase())))
    }

    /// The command line's arguments and the output path, as ExternalProgram.Run builds them.
    pub fn arguments(&self, input: &str) -> (String, String) {
        if self.args.is_empty() {
            return (format!("\"{input}\""), input.to_string());
        }
        let mut output = input.to_string();
        if !self.output_ext.trim().is_empty() {
            let p = Path::new(input);
            let stem = p.with_extension("");
            output = stem.to_string_lossy().into_owned();
            if !self.output_ext.starts_with('.') {
                output.push('.');
            }
            output.push_str(&self.output_ext);
        }
        // CodeMenuEntryActions.Parse: %input quoted first, then $input bare; the same for output.
        let a = self.args.replace("%input", &format!("\"{input}\"")).replace("$input", input);
        let a = a.replace("%output", &format!("\"{output}\"")).replace("$output", &output);
        (a, output)
    }

    /// Runs the program on `input` and waits for it. Returns the file it produced (the output
    /// file, or the input changed in place), or None when it did not run. Also returns the
    /// input to delete afterwards, when "Delete input file" applies.
    pub fn run(&self, input: &Path) -> Option<(PathBuf, Option<PathBuf>)> {
        let program = expand_folder_vars(&self.path);
        let input_s = input.to_string_lossy().trim_matches('"').to_string();
        if program.is_empty() || !Path::new(&program).is_file() || !self.takes(&input_s) {
            return None;
        }
        let (args, output) = self.arguments(&input_s);
        log::info!("action {:?}: \"{program}\" {args}", self.name);
        let mut cmd = std::process::Command::new(&program);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.raw_arg(&args);
            if self.hidden {
                const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                cmd.creation_flags(CREATE_NO_WINDOW);
            }
        }
        if let Err(e) = cmd.status() {
            log::warn!("action {:?} could not run: {e}", self.name);
            return None;
        }
        let out = PathBuf::from(&output);
        if out.is_file() {
            let delete = (self.delete_input && !input_s.eq_ignore_ascii_case(&output)).then(|| PathBuf::from(&input_s));
            return Some((out, delete));
        }
        Some((PathBuf::from(input_s), None))
    }
}

/// FileHelpers.ExpandFolderVariables: %SpecialFolder% names and environment variables.
pub fn expand_folder_vars(path: &str) -> String {
    let env = |k: &str| std::env::var(k).unwrap_or_default();
    let profile = env("USERPROFILE");
    let windir = env("windir");
    let special: [(&str, String); 14] = [
        ("ProgramFilesX86", env("ProgramFiles(x86)")),
        ("CommonProgramFilesX86", env("CommonProgramFiles(x86)")),
        ("MyDocuments", format!("{profile}\\Documents")),
        ("Personal", format!("{profile}\\Documents")),
        ("MyPictures", format!("{profile}\\Pictures")),
        ("MyVideos", format!("{profile}\\Videos")),
        ("MyMusic", format!("{profile}\\Music")),
        ("Desktop", format!("{profile}\\Desktop")),
        ("DesktopDirectory", format!("{profile}\\Desktop")),
        ("ApplicationData", env("APPDATA")),
        ("LocalApplicationData", env("LOCALAPPDATA")),
        ("CommonApplicationData", env("ProgramData")),
        ("Windows", windir.clone()),
        ("System", format!("{windir}\\System32")),
    ];
    let mut out = path.to_string();
    for (name, value) in special {
        let pat = format!("%{name}%");
        while let Some(i) = out.to_ascii_lowercase().find(&pat.to_ascii_lowercase()) {
            out.replace_range(i..i + pat.len(), &value);
        }
    }
    // Environment variables (%ProgramFiles%, %UserProfile%, ...), ignoring case as Windows does.
    let mut result = String::new();
    let mut rest = out.as_str();
    while let Some(a) = rest.find('%') {
        let Some(b) = rest[a + 1..].find('%') else { break };
        let name = &rest[a + 1..a + 1 + b];
        result.push_str(&rest[..a]);
        match std::env::vars_os().find(|(k, _)| k.to_string_lossy().eq_ignore_ascii_case(name)) {
            Some((_, v)) => {
                result.push_str(&v.to_string_lossy());
                rest = &rest[a + 2 + b..];
            }
            None => {
                result.push('%');
                rest = &rest[a + 1..];
            }
        }
    }
    result.push_str(rest);
    result
}

#[cfg(test)]
mod action_tests {
    use super::*;

    #[test]
    fn actions_build_their_command_line_as_sharex() {
        let mut a = ExternalProgram { args: "\"$input\"".into(), ..Default::default() };
        assert_eq!(a.arguments(r"C:\a b\x.png"), (r#""C:\a b\x.png""#.into(), r"C:\a b\x.png".into()));
        a.args = "-i %input -o $output".into();
        a.output_ext = "webp".into();
        assert_eq!(a.arguments(r"C:\s\x.png"), (r#"-i "C:\s\x.png" -o C:\s\x.webp"#.into(), r"C:\s\x.webp".into()));
        a.args.clear();
        assert_eq!(a.arguments("y.png").0, "\"y.png\"");
        a.extensions = "jpg, PNG".into();
        assert!(a.takes("shot.png") && !a.takes("shot.gif") && !a.takes(""));
        std::env::set_var("LX_TEST_DIR", r"D:\tools");
        assert_eq!(expand_folder_vars(r"%lx_test_dir%\p.exe %nope%"), r"D:\tools\p.exe %nope%");
    }
}
