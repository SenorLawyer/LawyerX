//! User-defined HTTP upload destinations and the engine that sends a capture to one.
//!
//! The model mirrors what ShareX custom uploader files (`.sxcu`) can express, so people
//! switching can import the uploaders they already have. It was written from the published
//! file-format documentation and example files only; no ShareX code (GPL-3.0) was read.
//! Later additions do follow ShareX 22.5's source, which LawyerX's windows are now ported from:
//! the `{select:}` chooser (CustomUploaderFunctionSelect.cs), the response headers and URL kept
//! for the Response window, and `download` for Upload from URL (WorkerTask.DownloadFromURL).
//!
//! Template syntax, shared by request and response fields:
//! - `{name}` or `{name:arg1|arg2}`; arguments may nest other functions.
//! - `\{`, `\}`, `\|` and `\\` are literal characters. Any other backslash stays as written,
//!   so regex escapes such as `\d` survive.
//! - A brace that does not start a known function is literal text. JSON request bodies are
//!   full of unescaped braces, and real uploader files rely on this.
//! - Request fields also expand ShareX name-pattern tokens such as `%y` and `%mo`.

use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::fmt;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// A question a custom uploader asks while it runs; ShareX shows a window and waits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Question<'q> {
    /// `{select:a|b}`: pick one of these (CustomUploaderFunctionSelect).
    Select(&'q [String]),
    /// `{inputbox:title|default}`: type a text (CustomUploaderFunctionInputBox).
    Input { title: &'q str, text: &'q str },
    /// `{outputbox:title|text}`: read this until the window is closed
    /// (CustomUploaderFunctionOutputBox).
    Output { title: &'q str, text: &'q str },
}

/// Answers a custom uploader's questions. `None` when nobody can be asked.
pub type Ask<'a> = &'a (dyn Fn(Question<'_>) -> Option<String> + Send + Sync);

/// Responses larger than this are refused: a link never needs more, and an uploader pointed
/// at the wrong endpoint must not be able to fill memory.
pub const MAX_RESPONSE_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Body {
    /// multipart/form-data with the file in the named field, plus `arguments` as text fields.
    /// An empty field name sends only the arguments (text and URL destinations).
    Multipart {
        file_field: String,
    },
    /// application/x-www-form-urlencoded built from `arguments` (no file; for text/URL targets).
    FormUrlEncoded,
    /// The raw file bytes as the request body.
    Binary,
    /// A JSON or other text body given verbatim (after placeholder substitution).
    Text {
        content_type: String,
        data: String,
    },
    None,
}

/// Hosts that need no account or key, offered as one-click presets (ShareX ships Catbox too).
/// Nothing is uploaded unless the user adds one and chooses it.
pub fn presets() -> Vec<Destination> {
    let base = |name: &str, url: &str, args: &[(&str, &str)]| Destination {
        name: name.into(),
        url: url.into(),
        arguments: args.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
        body: Body::Multipart { file_field: "fileToUpload".into() },
        destination_types: vec!["ImageUploader".into(), "TextUploader".into(), "FileUploader".into()],
        ..Default::default()
    };
    vec![
        base("Catbox (permanent)", "https://catbox.moe/user/api.php", &[("reqtype", "fileupload")]),
        base("Litterbox (deleted after 24 hours)", "https://litterbox.catbox.moe/resources/internals/api.php", &[("reqtype", "fileupload"), ("time", "24h")]),
    ]
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Destination {
    pub name: String,
    pub method: String,
    pub url: String,
    pub query: Vec<(String, String)>,
    pub headers: Vec<(String, String)>,
    pub arguments: Vec<(String, String)>,
    pub body: Body,
    /// Templates evaluated against the response. An empty `result_url` means the whole
    /// response body (trimmed) is the link.
    pub result_url: String,
    pub thumbnail_url: String,
    pub deletion_url: String,
    pub error_message: String,
    /// What the destination accepts, in the .sxcu vocabulary: `ImageUploader`,
    /// `TextUploader`, `FileUploader`, `URLShortener`, `URLSharingService`.
    pub destination_types: Vec<String>,
}

impl Default for Destination {
    fn default() -> Self {
        Destination {
            name: String::new(),
            method: "POST".into(),
            url: String::new(),
            query: Vec::new(),
            headers: Vec::new(),
            arguments: Vec::new(),
            body: Body::Multipart {
                file_field: "file".into(),
            },
            result_url: String::new(),
            thumbnail_url: String::new(),
            deletion_url: String::new(),
            error_message: String::new(),
            destination_types: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Uploaded {
    pub url: String,
    pub thumbnail_url: Option<String>,
    pub deletion_url: Option<String>,
    pub status: u16,
    pub body: String,
    /// The response headers and the URL that finally answered (for ShareX's Response window).
    pub headers: Vec<(String, String)>,
    pub response_url: String,
}

/// What response templates can see.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ResponseView {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
    /// The URL that finally answered, after redirects.
    pub url: String,
}

#[derive(Debug)]
pub enum UploadError {
    /// The destination cannot be turned into a request (bad URL, method or header).
    InvalidDestination(String),
    /// A .sxcu file or a response body could not be parsed.
    Parse(String),
    /// A template could not be evaluated (missing JSON path, regex without a match, ...).
    Template(String),
    /// The template uses a function LawyerX does not implement.
    Unsupported(String),
    Network(String),
    Timeout,
    /// The server answered outside 2xx. `message` is the evaluated `error_message`.
    Status {
        status: u16,
        message: Option<String>,
        body: String,
    },
    ResponseTooLarge(u64),
    /// The server accepted the upload but the result template produced no link.
    NoUrl {
        status: u16,
        body: String,
    },
}

impl fmt::Display for UploadError {
    // Bodies are never printed: an error line may end up in the log.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            UploadError::InvalidDestination(m) => write!(f, "invalid destination: {m}"),
            UploadError::Parse(m) => write!(f, "parse error: {m}"),
            UploadError::Template(m) => write!(f, "template error: {m}"),
            UploadError::Unsupported(m) => write!(f, "not supported: {m}"),
            UploadError::Network(m) => write!(f, "network error: {m}"),
            UploadError::Timeout => write!(f, "the upload timed out"),
            UploadError::Status {
                status,
                message: Some(m),
                ..
            } => write!(f, "server returned HTTP {status}: {m}"),
            UploadError::Status { status, .. } => write!(f, "server returned HTTP {status}"),
            UploadError::ResponseTooLarge(n) => {
                write!(f, "the response is larger than {n} bytes")
            }
            UploadError::NoUrl { status, .. } => {
                write!(
                    f,
                    "HTTP {status} but no link could be read from the response"
                )
            }
        }
    }
}

impl std::error::Error for UploadError {}

pub struct File<'a> {
    pub name: &'a str,
    pub mime: &'a str,
    pub bytes: &'a [u8],
}

/// Answers `{select}`, `{inputbox}` and `{outputbox}` (ShareX asks in a window). `None` when
/// nobody can be asked: the first option, the default text, nothing shown.
pub type Chooser = std::sync::Arc<dyn Fn(Question<'_>) -> Option<String> + Send + Sync>;

/// Things the engine cannot know by itself, because lx-core makes no OS calls.
#[derive(Clone)]
pub struct UploadOptions {
    /// Local time offset for `%y`, `%h`, ... tokens. Zero means UTC.
    pub utc_offset_seconds: i32,
    /// Text for `{input}` (text uploaders, URL shorteners). When absent, the file's bytes
    /// are read as UTF-8.
    pub input: Option<String>,
    pub max_response_bytes: u64,
    /// Answers `{select}`, `{inputbox}` and `{outputbox}`. Without one: the first option, the
    /// default text, nothing shown.
    pub ask: Option<Chooser>,
}

impl fmt::Debug for UploadOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UploadOptions")
            .field("utc_offset_seconds", &self.utc_offset_seconds)
            .field("input", &self.input)
            .field("max_response_bytes", &self.max_response_bytes)
            .field("ask", &self.ask.is_some())
            .finish()
    }
}

impl Default for UploadOptions {
    fn default() -> Self {
        UploadOptions {
            utc_offset_seconds: 0,
            input: None,
            max_response_bytes: MAX_RESPONSE_BYTES,
            ask: None,
        }
    }
}

// ---------------------------------------------------------------------------------------
// Templates

const FUNCTIONS: &[&str] = &[
    "input",
    "filename",
    "random",
    "select",
    "inputbox",
    "outputbox",
    "base64",
    "response",
    "responseurl",
    "header",
    "json",
    "xml",
    "regex",
];

#[derive(Clone, Debug, PartialEq)]
enum Node {
    Text(String),
    /// `args` is `None` for `{name}` and `Some` for `{name:...}`, split on top-level `|`.
    Func {
        name: String,
        args: Option<Vec<Vec<Node>>>,
    },
}

fn parse(template: &str) -> Vec<Node> {
    let chars: Vec<char> = template.chars().collect();
    Parser { c: &chars, i: 0 }.sequence(false)
}

struct Parser<'a> {
    c: &'a [char],
    i: usize,
}

impl Parser<'_> {
    fn sequence(&mut self, in_arg: bool) -> Vec<Node> {
        let mut out = Vec::new();
        let mut text = String::new();
        // Literal braces inside an argument (`\d{2,}`, a JSON fragment) must not close the
        // enclosing function, so they are balanced.
        let mut depth = 0usize;
        while self.i < self.c.len() {
            let ch = self.c[self.i];
            if ch == '\\' {
                if let Some(&next) = self.c.get(self.i + 1) {
                    if matches!(next, '{' | '}' | '|' | '\\') {
                        text.push(next);
                        self.i += 2;
                        continue;
                    }
                }
            }
            if in_arg && depth == 0 && (ch == '|' || ch == '}') {
                break;
            }
            if ch == '{' {
                if let Some(node) = self.function() {
                    if !text.is_empty() {
                        out.push(Node::Text(std::mem::take(&mut text)));
                    }
                    out.push(node);
                    continue;
                }
                depth += 1;
            } else if ch == '}' && depth > 0 {
                depth -= 1;
            }
            text.push(ch);
            self.i += 1;
        }
        if !text.is_empty() {
            out.push(Node::Text(text));
        }
        out
    }

    /// At a `{`: parses a known function, or returns `None` with the position unchanged.
    fn function(&mut self) -> Option<Node> {
        let start = self.i;
        let mut j = start + 1;
        while j < self.c.len() && (self.c[j].is_ascii_alphanumeric() || self.c[j] == '_') {
            j += 1;
        }
        let name: String = self.c[start + 1..j]
            .iter()
            .collect::<String>()
            .to_ascii_lowercase();
        // CustomUploaderFunctionInputBox.Aliases.
        let name = if name == "prompt" { "inputbox".to_string() } else { name };
        if j >= self.c.len() || !FUNCTIONS.contains(&name.as_str()) {
            return None;
        }
        match self.c[j] {
            '}' => {
                self.i = j + 1;
                Some(Node::Func { name, args: None })
            }
            ':' => {
                self.i = j + 1;
                let mut args = Vec::new();
                loop {
                    args.push(self.sequence(true));
                    let Some(&ch) = self.c.get(self.i) else {
                        self.i = start;
                        return None;
                    };
                    self.i += 1;
                    if ch == '}' {
                        break;
                    }
                }
                Some(Node::Func {
                    name,
                    args: Some(args),
                })
            }
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Civil {
    year: i64,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    second: u32,
    millis: u32,
    unix: i64,
}

impl Civil {
    fn now(utc_offset_seconds: i32) -> Civil {
        let since = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        Civil::from_unix(
            since.as_secs() as i64,
            since.subsec_millis(),
            utc_offset_seconds,
        )
    }

    fn from_unix(unix: i64, millis: u32, offset: i32) -> Civil {
        let local = unix + offset as i64;
        let days = local.div_euclid(86_400);
        let secs = local.rem_euclid(86_400) as u32;
        // Days-to-civil conversion from Howard Hinnant's public-domain date algorithms.
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z.rem_euclid(146_097);
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
        let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
        let year = yoe + era * 400 + if month <= 2 { 1 } else { 0 };
        Civil {
            year,
            month,
            day,
            hour: secs / 3600,
            minute: secs / 60 % 60,
            second: secs % 60,
            millis,
            unix,
        }
    }
}

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// splitmix64. Upload names and multipart boundaries need unpredictability between runs,
/// not cryptographic strength.
struct Rng(u64);

impl Rng {
    fn new() -> Rng {
        use std::collections::hash_map::RandomState;
        use std::hash::{BuildHasher, Hasher};
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let mut h = RandomState::new().build_hasher();
        h.write_u64(COUNTER.fetch_add(1, Ordering::Relaxed));
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        h.write_u128(nanos);
        Rng(h.finish())
    }

    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn pick(&mut self, alphabet: &[u8]) -> char {
        alphabet[self.below(alphabet.len())] as char
    }
}

const ALNUM: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
const HEX: &[u8] = b"0123456789abcdef";

struct Ctx<'a> {
    file_name: Option<&'a str>,
    input: Option<&'a str>,
    response: Option<&'a ResponseView>,
    /// Set while evaluating a field where name-pattern tokens are expanded in literal text:
    /// URL, parameters, arguments and body. Headers, function arguments and response
    /// templates are left alone, because a key or password containing `%d` or `%s` would
    /// otherwise be silently rewritten.
    now: Option<Civil>,
    rng: Rng,
    json: Option<Result<serde_json::Value, String>>,
    ask: Option<Ask<'a>>,
}

fn template_error(m: impl Into<String>) -> UploadError {
    UploadError::Template(m.into())
}

impl<'a> Ctx<'a> {
    fn new() -> Ctx<'a> {
        Ctx {
            file_name: None,
            input: None,
            response: None,
            now: None,
            rng: Rng::new(),
            json: None,
            ask: None,
        }
    }

    fn eval_str(&mut self, template: &str, json_escape: bool) -> Result<String, UploadError> {
        let nodes = parse(template);
        self.eval(&nodes, json_escape)
    }

    fn eval(&mut self, nodes: &[Node], json_escape: bool) -> Result<String, UploadError> {
        let mut out = String::new();
        for node in nodes {
            match node {
                Node::Text(t) => match self.now {
                    Some(now) => out.push_str(&self.name_pattern(t, &now)),
                    None => out.push_str(t),
                },
                Node::Func { name, args } => {
                    let now = self.now.take();
                    let values = match args {
                        Some(parts) => parts
                            .iter()
                            .map(|p| self.eval(p, false))
                            .collect::<Result<Vec<_>, _>>()
                            .map(Some),
                        None => Ok(None),
                    };
                    self.now = now;
                    let values = values?;
                    let v = self.call(name, values.as_deref())?;
                    if json_escape {
                        out.push_str(&json_escape_str(&v));
                    } else {
                        out.push_str(&v);
                    }
                }
            }
        }
        Ok(out)
    }

    fn response(&self, function: &str) -> Result<&'a ResponseView, UploadError> {
        self.response.ok_or_else(|| {
            template_error(format!(
                "{{{function}}} reads the response and cannot be used in a request field"
            ))
        })
    }

    fn call(&mut self, name: &str, args: Option<&[String]>) -> Result<String, UploadError> {
        let a = args.unwrap_or(&[]);
        match name {
            "input" => Ok(self.input.unwrap_or("").to_string()),
            "filename" => Ok(self.file_name.unwrap_or("").to_string()),
            "random" => {
                if a.is_empty() {
                    Err(template_error("{random} needs options, e.g. {random:a|b}"))
                } else {
                    Ok(a[self.rng.below(a.len())].clone())
                }
            }
            // ShareX asks in a window (CustomUploaderFunctionSelect: the non-empty options).
            // With nobody to ask, the first choice.
            "select" => {
                let options: Vec<String> = a.iter().filter(|o| !o.is_empty()).cloned().collect();
                let first = options.first().cloned().ok_or_else(|| template_error("{select} needs options"))?;
                Ok(self.ask.and_then(|f| f(Question::Select(&options))).unwrap_or(first))
            }
            // The text typed, nothing after Cancel; with nobody to ask, the default text.
            "inputbox" => {
                let title = a.first().map(String::as_str).unwrap_or("Input");
                let text = a.get(1).map(String::as_str).unwrap_or("");
                Ok(match self.ask {
                    Some(f) => f(Question::Input { title, text }).unwrap_or_else(|| text.to_string()),
                    None => text.to_string(),
                })
            }
            // Shows the text (when there is any) and waits; it adds nothing to the result.
            "outputbox" => {
                let (title, text) = match a {
                    [text] => ("", text.as_str()),
                    [title, text, ..] => (title.as_str(), text.as_str()),
                    [] => return Err(template_error("{outputbox} needs a text")),
                };
                if let (Some(f), false) = (self.ask, text.is_empty()) {
                    f(Question::Output { title: if title.is_empty() { "Output" } else { title }, text });
                }
                Ok(String::new())
            }
            // Base64 takes one argument; a `|` in it was a separator only to the parser.
            "base64" => Ok(base64(a.join("|").as_bytes())),
            "response" => Ok(self.response("response")?.body.clone()),
            "responseurl" => Ok(self.response("responseurl")?.url.clone()),
            "header" => {
                let want = a.join("|");
                let want = want.trim();
                self.response("header")?
                    .headers
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case(want))
                    .map(|(_, v)| v.clone())
                    .ok_or_else(|| template_error(format!("the response has no {want} header")))
            }
            "json" => match a {
                [path] => {
                    let r = self.response("json")?;
                    if self.json.is_none() {
                        self.json = Some(serde_json::from_str(&r.body).map_err(|e| e.to_string()));
                    }
                    match self.json.as_ref() {
                        Some(Ok(root)) => json_lookup(root, path),
                        Some(Err(e)) => Err(UploadError::Parse(format!(
                            "the response is not JSON ({e})"
                        ))),
                        None => unreachable!(),
                    }
                }
                [input, path] => {
                    let root: serde_json::Value = serde_json::from_str(input).map_err(|e| {
                        UploadError::Parse(format!("{{json}} input is not JSON ({e})"))
                    })?;
                    json_lookup(&root, path)
                }
                _ => Err(template_error(
                    "{json} takes a path, or input|path, e.g. {json:data.url}",
                )),
            },
            "xml" => Err(UploadError::Unsupported(
                "{xml:...} (XPath) is not implemented; use {regex:...} on the response".into(),
            )),
            "regex" => match a {
                [pattern] => regex_extract(&self.response("regex")?.body, pattern, None),
                [pattern, group] => {
                    regex_extract(&self.response("regex")?.body, pattern, Some(group))
                }
                [input, pattern, group] => regex_extract(input, pattern, Some(group)),
                _ => Err(template_error(
                    "{regex} takes pattern, pattern|group or input|pattern|group",
                )),
            },
            other => Err(template_error(format!("unknown function {{{other}}}"))),
        }
    }

    /// ShareX name-pattern tokens (`%y`, `%mo`, `%ra`, ...), longest match first.
    fn name_pattern(&mut self, text: &str, now: &Civil) -> String {
        if !text.contains('%') {
            return text.to_string();
        }
        const TOKENS: &[&str] = &[
            "mon2", "mon", "mo", "mi", "ms", "unix", "guid", "yy", "y", "pm", "rn", "ra", "rx",
            "d", "h", "s",
        ];
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(pos) = rest.find('%') {
            out.push_str(&rest[..pos]);
            let after = &rest[pos + 1..];
            let Some(token) = TOKENS.iter().find(|t| after.starts_with(**t)) else {
                out.push('%');
                rest = after;
                continue;
            };
            let mut tail = &after[token.len()..];
            let random = |rng: &mut Rng, alphabet: &[u8], tail: &mut &str, out: &mut String| {
                // `%ra{8}` repeats; without a count the token is one character.
                let mut count = 1;
                if let Some(inner) = tail.strip_prefix('{') {
                    if let Some(end) = inner.find('}') {
                        if let Ok(n) = inner[..end].parse::<usize>() {
                            if (1..=256).contains(&n) {
                                count = n;
                                *tail = &inner[end + 1..];
                            }
                        }
                    }
                }
                for _ in 0..count {
                    out.push(rng.pick(alphabet));
                }
            };
            match *token {
                "y" => out.push_str(&format!("{:04}", now.year)),
                "yy" => out.push_str(&format!("{:02}", now.year.rem_euclid(100))),
                "mo" => out.push_str(&format!("{:02}", now.month)),
                "mon" => out.push_str(MONTHS[now.month as usize - 1]),
                "mon2" => out.push_str(&MONTHS[now.month as usize - 1][..3]),
                "d" => out.push_str(&format!("{:02}", now.day)),
                "h" => out.push_str(&format!("{:02}", now.hour)),
                "mi" => out.push_str(&format!("{:02}", now.minute)),
                "s" => out.push_str(&format!("{:02}", now.second)),
                "ms" => out.push_str(&format!("{:03}", now.millis)),
                "pm" => out.push_str(if now.hour < 12 { "AM" } else { "PM" }),
                "unix" => out.push_str(&now.unix.to_string()),
                "guid" => out.push_str(&self.guid()),
                "rn" => random(&mut self.rng, b"0123456789", &mut tail, &mut out),
                "ra" => random(&mut self.rng, ALNUM, &mut tail, &mut out),
                "rx" => random(&mut self.rng, HEX, &mut tail, &mut out),
                _ => unreachable!(),
            }
            rest = tail;
        }
        out.push_str(rest);
        out
    }

    fn guid(&mut self) -> String {
        let (a, b) = (self.rng.next(), self.rng.next());
        // Version 4, RFC 4122 variant.
        let a = (a & !0xF000) | 0x4000;
        let b = (b & !(0xC000 << 48)) | (0x8000 << 48);
        format!(
            "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
            a >> 32,
            (a >> 16) & 0xFFFF,
            a & 0xFFFF,
            b >> 48,
            b & 0xFFFF_FFFF_FFFF
        )
    }
}

/// Evaluates a response template. Public so the settings UI can preview it.
pub fn evaluate(template: &str, response: &ResponseView) -> Result<String, UploadError> {
    let mut ctx = Ctx::new();
    ctx.response = Some(response);
    ctx.eval_str(template, false)
}

/// JSON paths as the .sxcu documentation writes them: `data.files[0].url`, optionally with
/// a leading `$` and `['quoted keys']`. Wildcards and recursive descent are not supported.
fn json_lookup(root: &serde_json::Value, path: &str) -> Result<String, UploadError> {
    use serde_json::Value;
    let missing = || template_error(format!("JSON path {path} not found in the response"));
    let p = path.trim();
    let mut s = p.strip_prefix('$').unwrap_or(p);
    let mut cur = root;
    while !s.is_empty() {
        if s.starts_with("..") {
            return Err(UploadError::Unsupported(format!(
                "recursive JSON path {path} (..) is not supported"
            )));
        }
        if let Some(r) = s.strip_prefix('.') {
            s = r;
            continue;
        }
        if let Some(r) = s.strip_prefix('[') {
            let end = r
                .find(']')
                .ok_or_else(|| template_error(format!("unclosed [ in JSON path {path}")))?;
            let inner = r[..end].trim();
            s = &r[end + 1..];
            let quoted = inner.len() >= 2
                && ((inner.starts_with('\'') && inner.ends_with('\''))
                    || (inner.starts_with('"') && inner.ends_with('"')));
            if quoted {
                cur = cur.get(&inner[1..inner.len() - 1]).ok_or_else(missing)?;
            } else if let Ok(i) = inner.parse::<usize>() {
                cur = cur.get(i).ok_or_else(missing)?;
            } else {
                return Err(UploadError::Unsupported(format!(
                    "JSON path selector [{inner}] is not supported"
                )));
            }
            continue;
        }
        let end = s.find(['.', '[']).unwrap_or(s.len());
        let key = &s[..end];
        s = &s[end..];
        if key == "*" {
            return Err(UploadError::Unsupported(format!(
                "wildcard in JSON path {path} is not supported"
            )));
        }
        cur = match cur {
            Value::Object(m) => m.get(key).ok_or_else(missing)?,
            // Some hand-written uploaders say `files.0.url`.
            Value::Array(v) => key
                .parse::<usize>()
                .ok()
                .and_then(|i| v.get(i))
                .ok_or_else(missing)?,
            _ => return Err(missing()),
        };
    }
    Ok(match cur {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    })
}

fn regex_extract(input: &str, pattern: &str, group: Option<&str>) -> Result<String, UploadError> {
    if ["(?=", "(?!", "(?<=", "(?<!"]
        .iter()
        .any(|l| pattern.contains(l))
    {
        return Err(UploadError::Unsupported(
            "regex look-around ((?=, (?!, (?<=, (?<!) is not supported; use a capture group \
             and {regex:pattern|1} instead"
                .into(),
        ));
    }
    let re = regex_lite::Regex::new(pattern)
        .map_err(|e| template_error(format!("invalid regex: {e}")))?;
    let caps = re
        .captures(input)
        .ok_or_else(|| template_error("the regex did not match the response"))?;
    let group = group.map(str::trim).unwrap_or("");
    let m = if group.is_empty() {
        caps.get(0)
    } else if let Ok(i) = group.parse::<usize>() {
        caps.get(i)
    } else {
        caps.name(group)
    };
    m.map(|m| m.as_str().to_string())
        .ok_or_else(|| template_error(format!("regex group {group} did not participate")))
}

fn json_escape_str(s: &str) -> String {
    let quoted = serde_json::to_string(s).unwrap_or_default();
    quoted[1..quoted.len() - 1].to_string()
}

fn base64(bytes: &[u8]) -> String {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (chunk[0] as u32) << 16
            | (*chunk.get(1).unwrap_or(&0) as u32) << 8
            | *chunk.get(2).unwrap_or(&0) as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            T[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            T[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

/// `form` selects application/x-www-form-urlencoded rules (space as `+`).
fn percent_encode(s: &str, form: bool) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' => out.push(b as char),
            b'~' if !form => out.push('~'),
            b'*' if form => out.push('*'),
            b' ' if form => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Encodes only what cannot appear in a URI, so a `{filename}` with spaces or accents in
/// the path still makes a valid request while existing escapes and reserved characters stay.
fn sanitize_url(url: &str) -> String {
    let mut out = String::with_capacity(url.len());
    for b in url.bytes() {
        let keep = b.is_ascii_alphanumeric() || b"-._~:/?#[]@!$&'()*+,;=%".contains(&b);
        if keep {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

// ---------------------------------------------------------------------------------------
// Request building

struct Built<'f> {
    method: String,
    url: String,
    headers: Vec<(String, String)>,
    /// `None` sends no body at all, not an empty one.
    body: Option<Cow<'f, [u8]>>,
}

fn build_request<'f>(
    dest: &Destination,
    file: &File<'f>,
    ctx: &mut Ctx,
) -> Result<Built<'f>, UploadError> {
    let method = dest.method.trim().to_ascii_uppercase();
    let method = if method.is_empty() {
        "POST".to_string()
    } else {
        method
    };
    if !method
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(UploadError::InvalidDestination(
            "the request method is not valid".into(),
        ));
    }

    let mut url = ctx.eval_str(dest.url.trim(), false)?;
    let lower = url.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return Err(UploadError::InvalidDestination(
            "the URL must start with http:// or https://".into(),
        ));
    }
    let fragment = url.find('#').map(|i| url.split_off(i));
    let mut sep = if url.contains('?') { '&' } else { '?' };
    if url.ends_with('?') || url.ends_with('&') {
        sep = '\0';
    }
    for (k, v) in &dest.query {
        if k.trim().is_empty() {
            continue;
        }
        let v = ctx.eval_str(v, false)?;
        if sep != '\0' {
            url.push(sep);
        }
        sep = '&';
        url.push_str(&percent_encode(k.trim(), false));
        url.push('=');
        url.push_str(&percent_encode(&v, false));
    }
    if let Some(f) = fragment {
        url.push_str(&f);
    }
    let url = sanitize_url(&url);

    let mut headers = Vec::new();
    for (k, v) in &dest.headers {
        let k = k.trim();
        // The engine owns framing; a stale Content-Length from a hand-written uploader
        // would corrupt the request.
        if k.is_empty()
            || ["content-length", "transfer-encoding", "host"]
                .iter()
                .any(|h| k.eq_ignore_ascii_case(h))
        {
            continue;
        }
        let now = ctx.now.take();
        let value = ctx.eval_str(v, false);
        ctx.now = now;
        headers.push((k.to_string(), value?));
    }
    let has_content_type = |h: &[(String, String)]| {
        h.iter()
            .any(|(k, _)| k.eq_ignore_ascii_case("content-type"))
    };

    let mut arguments = Vec::new();
    for (k, v) in &dest.arguments {
        if !k.trim().is_empty() {
            arguments.push((k.trim().to_string(), ctx.eval_str(v, false)?));
        }
    }

    let (body, content_type): (Option<Cow<'f, [u8]>>, Option<String>) = match &dest.body {
        Body::Multipart { file_field } => {
            let field = file_field.trim();
            let file_part = (!field.is_empty()).then_some((field, file));
            let (bytes, boundary) = multipart(&arguments, file_part, &mut ctx.rng);
            // The boundary is ours; a user Content-Type here would break the body.
            headers.retain(|(k, _)| !k.eq_ignore_ascii_case("content-type"));
            (
                Some(Cow::Owned(bytes)),
                Some(format!("multipart/form-data; boundary={boundary}")),
            )
        }
        Body::FormUrlEncoded => {
            let encoded = arguments
                .iter()
                .map(|(k, v)| format!("{}={}", percent_encode(k, true), percent_encode(v, true)))
                .collect::<Vec<_>>()
                .join("&");
            (
                Some(Cow::Owned(encoded.into_bytes())),
                Some("application/x-www-form-urlencoded".into()),
            )
        }
        Body::Binary => {
            let mime = if file.mime.trim().is_empty() {
                "application/octet-stream"
            } else {
                file.mime.trim()
            };
            (Some(Cow::Borrowed(file.bytes)), Some(mime.to_string()))
        }
        Body::Text { content_type, data } => {
            let json = content_type.to_ascii_lowercase().contains("json");
            // Substituted values go inside JSON strings, so they are escaped there; the
            // template text itself is the user's JSON and stays as written.
            let text = ctx.eval_str(data, json)?;
            let ct = content_type.trim();
            (
                Some(Cow::Owned(text.into_bytes())),
                (!ct.is_empty()).then(|| ct.to_string()),
            )
        }
        Body::None => (None, None),
    };
    if let Some(ct) = content_type {
        if !has_content_type(&headers) {
            headers.push(("Content-Type".into(), ct));
        }
    }
    Ok(Built {
        method,
        url,
        headers,
        body,
    })
}

/// WHATWG form encoding of names in Content-Disposition, which is what browsers send and
/// therefore what upload servers parse: raw UTF-8 with `"`, CR and LF percent-escaped.
fn disposition_value(s: &str) -> String {
    s.replace('"', "%22")
        .replace('\r', "%0D")
        .replace('\n', "%0A")
}

fn multipart(
    arguments: &[(String, String)],
    file: Option<(&str, &File)>,
    rng: &mut Rng,
) -> (Vec<u8>, String) {
    let occurs = |needle: &[u8]| {
        let in_bytes = |hay: &[u8]| hay.windows(needle.len()).any(|w| w == needle);
        file.is_some_and(|(_, f)| in_bytes(f.bytes))
            || arguments
                .iter()
                .any(|(k, v)| in_bytes(k.as_bytes()) || in_bytes(v.as_bytes()))
    };
    let boundary = loop {
        let mut b = String::from("----LawyerXBoundary");
        for _ in 0..24 {
            b.push(rng.pick(ALNUM));
        }
        if !occurs(b.as_bytes()) {
            break b;
        }
    };
    let size = file.map_or(0, |(_, f)| f.bytes.len()) + 256 * (arguments.len() + 1);
    let mut out = Vec::with_capacity(size);
    for (k, v) in arguments {
        out.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        out.extend_from_slice(
            format!(
                "Content-Disposition: form-data; name=\"{}\"\r\n\r\n",
                disposition_value(k)
            )
            .as_bytes(),
        );
        out.extend_from_slice(v.as_bytes());
        out.extend_from_slice(b"\r\n");
    }
    if let Some((field, f)) = file {
        let mime = if f.mime.trim().is_empty() {
            "application/octet-stream"
        } else {
            f.mime.trim()
        };
        out.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        out.extend_from_slice(
            format!(
                "Content-Disposition: form-data; name=\"{}\"; filename=\"{}\"\r\nContent-Type: {}\r\n\r\n",
                disposition_value(field),
                disposition_value(f.name),
                mime.replace(['\r', '\n'], "")
            )
            .as_bytes(),
        );
        out.extend_from_slice(f.bytes);
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    (out, boundary)
}

// ---------------------------------------------------------------------------------------
// Upload

/// Blocking. Called from a worker thread. `timeout` covers the whole request.
pub fn upload(dest: &Destination, file: &File, timeout: Duration) -> Result<Uploaded, UploadError> {
    upload_with(dest, file, timeout, &UploadOptions::default())
}

/// `upload` with the local time offset, `{input}` text and response cap supplied.
pub fn upload_with(
    dest: &Destination,
    file: &File,
    timeout: Duration,
    options: &UploadOptions,
) -> Result<Uploaded, UploadError> {
    let file_text;
    let input = match &options.input {
        Some(s) => s.as_str(),
        None => {
            file_text = String::from_utf8_lossy(file.bytes);
            &*file_text
        }
    };
    let mut ctx = Ctx::new();
    ctx.file_name = Some(file.name);
    ctx.input = Some(input);
    ctx.now = Some(Civil::now(options.utc_offset_seconds));
    ctx.ask = options.ask.as_deref();
    let built = build_request(dest, file, &mut ctx)?;

    let mut builder = ureq::http::Request::builder()
        .method(built.method.as_str())
        .uri(built.url.as_str());
    for (k, v) in &built.headers {
        let name = ureq::http::HeaderName::from_bytes(k.as_bytes()).map_err(|_| {
            UploadError::InvalidDestination(format!("header name {k:?} is not valid"))
        })?;
        // The value is never echoed: headers usually carry the credentials.
        let value = ureq::http::HeaderValue::from_str(v).map_err(|_| {
            UploadError::InvalidDestination(format!("the value of header {k} is not valid"))
        })?;
        builder = builder.header(name, value);
    }

    let agent: ureq::Agent = ureq::Agent::config_builder()
        .proxy(crate::net::proxy())
        .tls_config(crate::net::tls())
        .timeout_global(Some(timeout))
        .http_status_as_error(false)
        .max_redirects(10)
        .allow_non_standard_methods(true)
        .user_agent(concat!("LawyerX/", env!("CARGO_PKG_VERSION")))
        .build()
        .into();
    let invalid = |_| UploadError::InvalidDestination("the request could not be built".into());
    let result = match &built.body {
        Some(bytes) => agent.run(builder.body(&bytes[..]).map_err(invalid)?),
        None => agent.run(builder.body(()).map_err(invalid)?),
    };
    let mut response = result.map_err(map_ureq_error)?;

    use ureq::ResponseExt;
    let status = response.status().as_u16();
    let final_url = response.get_uri().to_string();
    let headers = response
        .headers()
        .iter()
        .map(|(k, v)| {
            (
                k.as_str().to_string(),
                String::from_utf8_lossy(v.as_bytes()).into_owned(),
            )
        })
        .collect();
    let bytes = response
        .body_mut()
        .with_config()
        .limit(options.max_response_bytes)
        .read_to_vec()
        .map_err(map_ureq_error)?;
    let view = ResponseView {
        status,
        headers,
        body: String::from_utf8_lossy(&bytes).into_owned(),
        url: final_url,
    };
    finish_with(dest, file, view, options.ask.as_deref())
}

fn finish_with(dest: &Destination, file: &File, view: ResponseView, ask: Option<Ask<'_>>) -> Result<Uploaded, UploadError> {
    let mut ctx = Ctx::new();
    ctx.ask = ask;
    ctx.file_name = Some(file.name);
    ctx.response = Some(&view);

    if !(200..300).contains(&view.status) {
        // A broken error template must not hide the status the server sent.
        let message = if dest.error_message.trim().is_empty() {
            None
        } else {
            ctx.eval_str(&dest.error_message, false)
                .ok()
                .map(|m| m.trim().to_string())
                .filter(|m| !m.is_empty())
        };
        return Err(UploadError::Status {
            status: view.status,
            message,
            body: view.body.clone(),
        });
    }

    let url = if dest.result_url.trim().is_empty() {
        view.body.trim().to_string()
    } else {
        ctx.eval_str(&dest.result_url, false)?.trim().to_string()
    };
    if url.is_empty() {
        return Err(UploadError::NoUrl {
            status: view.status,
            body: view.body.clone(),
        });
    }
    // The link is what matters; a thumbnail or deletion template that misses must not
    // turn a successful upload into a failure.
    let mut optional = |t: &str| -> Option<String> {
        if t.trim().is_empty() {
            return None;
        }
        ctx.eval_str(t, false)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    let thumbnail_url = optional(&dest.thumbnail_url);
    let deletion_url = optional(&dest.deletion_url);
    Ok(Uploaded {
        url,
        thumbnail_url,
        deletion_url,
        status: view.status,
        headers: view.headers.clone(),
        response_url: view.url.clone(),
        body: view.body,
    })
}

fn map_ureq_error(e: ureq::Error) -> UploadError {
    match e {
        ureq::Error::Timeout(_) => UploadError::Timeout,
        ureq::Error::Io(ref io) if io.kind() == std::io::ErrorKind::TimedOut => {
            UploadError::Timeout
        }
        ureq::Error::BodyExceedsLimit(n) => UploadError::ResponseTooLarge(n),
        // These can echo the URL, which may hold an API key.
        ureq::Error::BadUri(_) => UploadError::InvalidDestination("the URL is not valid".into()),
        ureq::Error::Http(_) => {
            UploadError::InvalidDestination("the request could not be built".into())
        }
        other => UploadError::Network(other.to_string()),
    }
}

// ---------------------------------------------------------------------------------------
// Download (Upload from URL)

/// A file fetched for "Upload from URL".
#[derive(Clone, Debug, PartialEq)]
pub struct Downloaded {
    pub bytes: Vec<u8>,
    /// The URL that finally answered, after redirects.
    pub url: String,
    pub content_type: Option<String>,
    /// The name the server gave in Content-Disposition, if any.
    pub file_name: Option<String>,
}

/// Blocking GET of an http or https URL, at most `max_bytes`. Called from a worker thread.
pub fn download(url: &str, timeout: Duration, max_bytes: u64) -> Result<Downloaded, UploadError> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .proxy(crate::net::proxy())
        .tls_config(crate::net::tls())
        .timeout_global(Some(timeout))
        .http_status_as_error(false)
        .max_redirects(10)
        .user_agent(concat!("LawyerX/", env!("CARGO_PKG_VERSION")))
        .build()
        .into();
    let mut response = agent.get(url).call().map_err(map_ureq_error)?;
    use ureq::ResponseExt;
    let status = response.status().as_u16();
    let final_url = response.get_uri().to_string();
    let header = |name: &str| response.headers().get(name).and_then(|v| v.to_str().ok()).map(str::to_string);
    let content_type = header("content-type");
    let file_name = header("content-disposition").and_then(|d| disposition_name(&d));
    if !(200..300).contains(&status) {
        return Err(UploadError::Status { status, message: None, body: String::new() });
    }
    let bytes = response.body_mut().with_config().limit(max_bytes).read_to_vec().map_err(map_ureq_error)?;
    Ok(Downloaded { bytes, url: final_url, content_type, file_name })
}

/// `attachment; filename="a b.png"` -> `a b.png` (also `filename*=UTF-8''a%20b.png`).
pub fn disposition_name(header: &str) -> Option<String> {
    let mut plain = None;
    for part in header.split(';').map(str::trim) {
        let Some((key, value)) = part.split_once('=') else { continue };
        let value = value.trim().trim_matches('"');
        match key.trim().to_ascii_lowercase().as_str() {
            "filename*" => {
                let encoded = value.splitn(3, '\'').nth(2).unwrap_or(value);
                let decoded = percent_decode(encoded);
                if !decoded.is_empty() {
                    return Some(decoded);
                }
            }
            "filename" if !value.is_empty() => plain = Some(value.to_string()),
            _ => {}
        }
    }
    plain
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let hex = |c: u8| (c as char).to_digit(16);
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

// ---------------------------------------------------------------------------------------
// .sxcu import

/// JSON value that keeps object keys in file order. `serde_json::Map` sorts them (the
/// `preserve_order` feature is off), and argument and header order is the user's intent.
#[derive(Debug)]
enum J {
    Null,
    Bool(bool),
    Num(String),
    Str(String),
    Arr(Vec<J>),
    Obj(Vec<(String, J)>),
}

impl<'de> Deserialize<'de> for J {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<J, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = J;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_unit<E>(self) -> Result<J, E> {
                Ok(J::Null)
            }
            fn visit_none<E>(self) -> Result<J, E> {
                Ok(J::Null)
            }
            fn visit_bool<E>(self, v: bool) -> Result<J, E> {
                Ok(J::Bool(v))
            }
            fn visit_i64<E>(self, v: i64) -> Result<J, E> {
                Ok(J::Num(v.to_string()))
            }
            fn visit_u64<E>(self, v: u64) -> Result<J, E> {
                Ok(J::Num(v.to_string()))
            }
            fn visit_f64<E>(self, v: f64) -> Result<J, E> {
                Ok(J::Num(v.to_string()))
            }
            fn visit_str<E>(self, v: &str) -> Result<J, E> {
                Ok(J::Str(v.to_string()))
            }
            fn visit_string<E>(self, v: String) -> Result<J, E> {
                Ok(J::Str(v))
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut a: A) -> Result<J, A::Error> {
                let mut v = Vec::new();
                while let Some(x) = a.next_element()? {
                    v.push(x);
                }
                Ok(J::Arr(v))
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(self, mut a: A) -> Result<J, A::Error> {
                let mut v = Vec::new();
                while let Some((k, x)) = a.next_entry::<String, J>()? {
                    v.push((k, x));
                }
                Ok(J::Obj(v))
            }
        }
        d.deserialize_any(V)
    }
}

impl J {
    fn text(&self) -> Option<String> {
        match self {
            J::Str(s) => Some(s.clone()),
            J::Num(n) => Some(n.clone()),
            J::Bool(b) => Some(b.to_string()),
            _ => None,
        }
    }
}

const LEGACY_NAMES: &[&str] = &[
    "json",
    "xml",
    "regex",
    "response",
    "responseurl",
    "header",
    "filename",
    "random",
    "input",
    "base64",
    "select",
    "inputbox",
];

fn escape_template(s: &str, keep_pipes: bool) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        if matches!(ch, '{' | '}' | '\\') || (ch == '|' && !keep_pipes) {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

/// Rewrites the pre-v14 `$name:arg$` syntax into the brace syntax. `$regex:N,G$` refers to
/// entry N (1-based) of the file's `RegexList`, group G.
fn convert_legacy(t: &str, regex_list: &[String], warnings: &mut Vec<String>) -> String {
    if !t.contains('$') {
        return t.to_string();
    }
    let mut out = String::with_capacity(t.len());
    let mut rest = t;
    while let Some(pos) = rest.find('$') {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + 1..];
        let name_len = after
            .find(|c: char| !c.is_ascii_alphanumeric())
            .unwrap_or(after.len());
        let name = after[..name_len].to_ascii_lowercase();
        let tail = &after[name_len..];
        let parsed = if LEGACY_NAMES.contains(&name.as_str()) {
            if let Some(r) = tail.strip_prefix('$') {
                Some((None, r))
            } else if let Some(r) = tail.strip_prefix(':') {
                r.find('$').map(|end| (Some(&r[..end]), &r[end + 1..]))
            } else {
                None
            }
        } else {
            None
        };
        let Some((arg, remaining)) = parsed else {
            out.push('$');
            rest = after;
            continue;
        };
        let replacement = match (name.as_str(), arg) {
            ("regex", Some(arg)) => {
                let mut it = arg.splitn(2, ',');
                let index = it.next().unwrap_or("").trim().parse::<usize>().ok();
                let group = it.next().map(str::trim).unwrap_or("");
                match index
                    .and_then(|i| i.checked_sub(1))
                    .and_then(|i| regex_list.get(i))
                {
                    Some(pattern) if group.is_empty() => {
                        Some(format!("{{regex:{}}}", escape_template(pattern, false)))
                    }
                    Some(pattern) => Some(format!(
                        "{{regex:{}|{}}}",
                        escape_template(pattern, false),
                        escape_template(group, false)
                    )),
                    None => {
                        warnings.push(format!(
                            "${name}:{arg}$ refers to a RegexList entry that does not exist"
                        ));
                        None
                    }
                }
            }
            (_, None) => Some(format!("{{{name}}}")),
            (_, Some(arg)) => {
                let keep_pipes = matches!(name.as_str(), "random" | "select" | "inputbox");
                Some(format!("{{{name}:{}}}", escape_template(arg, keep_pipes)))
            }
        };
        match replacement {
            Some(r) => {
                out.push_str(&r);
                rest = remaining;
            }
            None => {
                out.push('$');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

fn scan_template(field: &str, template: &str, warnings: &mut Vec<String>) {
    fn walk(field: &str, nodes: &[Node], warnings: &mut Vec<String>) {
        for node in nodes {
            let Node::Func { name, args } = node else {
                continue;
            };
            let note = match name.as_str() {
                "xml" => Some(format!(
                    "{field}: {{xml}} (XPath) is not supported; this field will fail"
                )),
                "regex" => {
                    let parts = args.as_deref().unwrap_or(&[]);
                    let pattern = if parts.len() == 3 {
                        parts.get(1)
                    } else {
                        parts.first()
                    };
                    match pattern.map(|p| p.as_slice()) {
                        Some([Node::Text(p)]) => regex_extract("", p, None).err().and_then(|e| {
                            // Only compile failures matter here, not the empty-input miss.
                            matches!(e, UploadError::Unsupported(_))
                                .then(|| format!("{field}: {e}"))
                                .or_else(|| {
                                    regex_lite::Regex::new(p).err().map(|e| {
                                        format!("{field}: regex not supported by LawyerX: {e}")
                                    })
                                })
                        }),
                        _ => None,
                    }
                }
                _ => None,
            };
            if let Some(n) = note {
                if !warnings.contains(&n) {
                    warnings.push(n);
                }
            }
            for part in args.iter().flatten() {
                walk(field, part, warnings);
            }
        }
    }
    walk(field, &parse(template), warnings);
}

/// Parses a ShareX custom uploader file. Unknown fields are ignored; unsupported features are returned as warnings, not errors.
pub fn import_sxcu(json: &str) -> Result<(Destination, Vec<String>), UploadError> {
    let json = json.trim_start_matches('\u{feff}');
    let root: J = serde_json::from_str(json)
        .map_err(|e| UploadError::Parse(format!("not a valid .sxcu file: {e}")))?;
    let J::Obj(fields) = root else {
        return Err(UploadError::Parse(
            "not a valid .sxcu file: expected a JSON object".into(),
        ));
    };
    // Keys are matched case-insensitively because the files are often hand-edited.
    let get = |key: &str| {
        fields
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v)
    };
    let text = |key: &str| get(key).and_then(J::text).unwrap_or_default();
    let mut warnings = Vec::new();
    let mut pairs = |key: &str| -> Vec<(String, String)> {
        match get(key) {
            Some(J::Obj(items)) => items
                .iter()
                .filter_map(|(k, v)| match v.text() {
                    Some(t) => Some((k.clone(), t)),
                    None if matches!(v, J::Null) => Some((k.clone(), String::new())),
                    None => {
                        warnings.push(format!("{key}.{k}: value is not text and was skipped"));
                        None
                    }
                })
                .collect(),
            _ => Vec::new(),
        }
    };
    let mut query = pairs("Parameters");
    let mut headers = pairs("Headers");
    let mut arguments = pairs("Arguments");

    let url = text("RequestURL").trim().to_string();
    if url.is_empty() {
        return Err(UploadError::InvalidDestination(
            "the file has no RequestURL".into(),
        ));
    }
    let mut method = text("RequestMethod");
    if method.trim().is_empty() {
        method = text("RequestType");
    }
    let method = match method.trim().to_ascii_uppercase() {
        m if m.is_empty() => "POST".to_string(),
        m => m,
    };
    let file_form = text("FileFormName").trim().to_string();
    let data = text("Data");

    let body_name = match get("Body") {
        Some(J::Num(n)) => match n.as_str() {
            // The documentation lists the values in this order; numeric files are rare.
            "0" => "none".to_string(),
            "1" => "multipartformdata".to_string(),
            "2" => "formurlencoded".to_string(),
            "3" => "json".to_string(),
            "4" => "xml".to_string(),
            "5" => "binary".to_string(),
            other => other.to_string(),
        },
        Some(v) => v.text().unwrap_or_default().trim().to_ascii_lowercase(),
        None => String::new(),
    };
    let body = match body_name.as_str() {
        "multipartformdata" => Body::Multipart {
            file_field: file_form.clone(),
        },
        "formurlencoded" => Body::FormUrlEncoded,
        "json" => Body::Text {
            content_type: "application/json".into(),
            data: data.clone(),
        },
        "xml" => Body::Text {
            content_type: "application/xml".into(),
            data: data.clone(),
        },
        "binary" => Body::Binary,
        "none" => Body::None,
        other => {
            if !other.is_empty() {
                warnings.push(format!(
                    "Body \"{other}\" is unknown; the body type was guessed"
                ));
            }
            // Files from before the Body field existed: a file field meant multipart,
            // arguments on GET went into the URL, otherwise into a form body.
            if !file_form.is_empty() {
                Body::Multipart {
                    file_field: file_form.clone(),
                }
            } else if method == "GET" {
                query.append(&mut arguments);
                Body::None
            } else if !arguments.is_empty() {
                Body::FormUrlEncoded
            } else {
                Body::None
            }
        }
    };

    let types: Vec<String> = text("DestinationType")
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("None"))
        .collect();
    let sends_files = types.is_empty()
        || types.iter().any(|t| {
            t.eq_ignore_ascii_case("ImageUploader") || t.eq_ignore_ascii_case("FileUploader")
        });
    if sends_files {
        match &body {
            Body::Multipart { file_field } if file_field.is_empty() => warnings.push(
                "FileFormName is empty, so images and files will not be included in the request"
                    .into(),
            ),
            Body::FormUrlEncoded => {
                warnings.push("Body is FormURLEncoded, which cannot carry an image or file".into())
            }
            _ => {}
        }
    }

    let mut result_url = text("URL");
    let thumbnail_url = text("ThumbnailURL");
    let deletion_url = text("DeletionURL");
    let error_message = text("ErrorMessage");
    match get("ResponseType")
        .and_then(J::text)
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "" | "text" => {}
        "redirectionurl" if result_url.trim().is_empty() => result_url = "{responseurl}".into(),
        "locationheader" if result_url.trim().is_empty() => result_url = "{header:Location}".into(),
        "redirectionurl" | "locationheader" => {}
        other => warnings.push(format!("ResponseType \"{other}\" is not supported")),
    }
    let regex_list: Vec<String> = match get("RegexList") {
        Some(J::Arr(items)) => items.iter().filter_map(J::text).collect(),
        _ => Vec::new(),
    };

    let mut convert = |s: &str| convert_legacy(s, &regex_list, &mut warnings);
    let url = convert(&url);
    for (_, v) in query.iter_mut().chain(&mut headers).chain(&mut arguments) {
        *v = convert(v);
    }
    let body = match body {
        Body::Text { content_type, data } => Body::Text {
            content_type,
            data: convert(&data),
        },
        other => other,
    };
    let result_url = convert(&result_url);
    let thumbnail_url = convert(&thumbnail_url);
    let deletion_url = convert(&deletion_url);
    let error_message = convert(&error_message);

    let mut name = text("Name").trim().to_string();
    if name.is_empty() {
        // ShareX names a nameless uploader after the request host.
        let after_scheme = url.split("://").nth(1).unwrap_or(&url);
        name = after_scheme
            .split(['/', '?', '#'])
            .next()
            .unwrap_or("")
            .to_string();
    }

    scan_template("RequestURL", &url, &mut warnings);
    for (k, v) in &query {
        scan_template(&format!("Parameters.{k}"), v, &mut warnings);
    }
    for (k, v) in &headers {
        scan_template(&format!("Headers.{k}"), v, &mut warnings);
    }
    for (k, v) in &arguments {
        scan_template(&format!("Arguments.{k}"), v, &mut warnings);
    }
    if let Body::Text { data, .. } = &body {
        scan_template("Data", data, &mut warnings);
    }
    scan_template("URL", &result_url, &mut warnings);
    scan_template("ThumbnailURL", &thumbnail_url, &mut warnings);
    scan_template("DeletionURL", &deletion_url, &mut warnings);
    scan_template("ErrorMessage", &error_message, &mut warnings);

    Ok((
        Destination {
            name,
            method,
            url,
            query,
            headers,
            arguments,
            body,
            result_url,
            thumbnail_url,
            deletion_url,
            error_message,
            destination_types: types,
        },
        warnings,
    ))
}

// ---------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{Shutdown, TcpListener};
    use std::sync::mpsc;
    use std::time::Instant;

    #[derive(Debug, Clone)]
    struct Req {
        method: String,
        target: String,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    }

    impl Req {
        fn header(&self, name: &str) -> Option<&str> {
            self.headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.as_str())
        }
    }

    fn reply(status: &str, headers: &[(&str, &str)], body: &str) -> Vec<u8> {
        let mut s = format!("HTTP/1.1 {status}\r\n");
        for (k, v) in headers {
            s.push_str(&format!("{k}: {v}\r\n"));
        }
        s.push_str(&format!(
            "Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        ));
        s.into_bytes()
    }

    /// A one-thread HTTP/1.1 server on loopback. Each connection carries one request, which
    /// is read completely before replying: closing a socket with unread data makes Windows
    /// send a reset, and the client would see that instead of the reply.
    fn serve<F>(handler: F) -> (String, mpsc::Receiver<Req>)
    where
        F: Fn(&Req, &str) -> Vec<u8> + Send + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let (tx, rx) = mpsc::channel();
        let base2 = base.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 {
                    continue;
                }
                let mut parts = line.trim_end().splitn(3, ' ');
                let method = parts.next().unwrap_or("").to_string();
                let target = parts.next().unwrap_or("").to_string();
                let mut headers = Vec::new();
                loop {
                    let mut h = String::new();
                    reader.read_line(&mut h).unwrap();
                    let h = h.trim_end_matches(['\r', '\n']);
                    if h.is_empty() {
                        break;
                    }
                    let (k, v) = h.split_once(':').unwrap();
                    headers.push((k.trim().to_string(), v.trim().to_string()));
                }
                let len = headers
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
                    .map(|(_, v)| v.parse::<usize>().unwrap())
                    .unwrap_or(0);
                let mut body = vec![0; len];
                reader.read_exact(&mut body).unwrap();
                let req = Req {
                    method,
                    target,
                    headers,
                    body,
                };
                let response = handler(&req, &base2);
                if tx.send(req).is_err() {
                    break;
                }
                let _ = stream.write_all(&response);
                let _ = stream.flush();
                let _ = stream.shutdown(Shutdown::Write);
            }
        });
        (base, rx)
    }

    fn recv(rx: &mpsc::Receiver<Req>) -> Req {
        rx.recv_timeout(Duration::from_secs(5)).unwrap()
    }

    const T: Duration = Duration::from_secs(10);

    fn png() -> Vec<u8> {
        let mut v = b"\x89PNG\r\n\x1a\n".to_vec();
        v.extend((0..=255u8).cycle().take(300));
        v
    }

    fn multipart_boundary(req: &Req) -> String {
        let ct = req.header("content-type").unwrap();
        ct.strip_prefix("multipart/form-data; boundary=")
            .unwrap()
            .to_string()
    }

    const IMAGE_HOST: &str = r#"{
  "Version": "17.0.0",
  "Name": "PixelDrop",
  "DestinationType": "ImageUploader, FileUploader",
  "RequestMethod": "POST",
  "RequestURL": "BASE/api/v1/upload",
  "Parameters": { "visibility": "unlisted", "expires": "7 days" },
  "Headers": { "X-Api-Key": "pd_test_123" },
  "Body": "MultipartFormData",
  "Arguments": { "title": "{filename}", "album": "screens" },
  "FileFormName": "image",
  "URL": "{json:data.files[0].url}",
  "ThumbnailURL": "{json:data.files[0].thumb.url}",
  "DeletionURL": "{json:data.files[0]['delete-url']}",
  "ErrorMessage": "{json:error.message}"
}"#;

    const BUCKET_PUT: &str = r#"{
  "Version": "16.1.0",
  "Name": "BucketPut",
  "DestinationType": "ImageUploader, FileUploader",
  "RequestMethod": "PUT",
  "RequestURL": "BASE/bucket/{filename}",
  "Headers": { "Authorization": "Basic {base64:alice:s3cret}" },
  "Body": "Binary",
  "URL": "{header:Location}",
  "DeletionURL": "{header:location}?delete=1"
}"#;

    const PASTE_API: &str = r#"{
  "Version": "15.0.0",
  "Name": "PasteAPI",
  "DestinationType": "TextUploader",
  "RequestMethod": "POST",
  "RequestURL": "BASE/v2/pastes",
  "Headers": { "Authorization": "Bearer tok_test" },
  "Body": "JSON",
  "Data": "{\n  \"title\": \"{filename}\",\n  \"content\": \"{input}\",\n  \"expiry\": 3600\n}",
  "URL": "https://paste.example/{json:result.id}",
  "ErrorMessage": "{json:errors[0].detail}"
}"#;

    fn import_at(doc: &str, base: &str) -> Destination {
        let (d, warnings) = import_sxcu(&doc.replace("BASE", base)).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        d
    }

    #[test]
    fn imports_multipart_image_host() {
        let (d, w) = import_sxcu(IMAGE_HOST).unwrap();
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(d.name, "PixelDrop");
        assert_eq!(d.method, "POST");
        assert_eq!(d.destination_types, ["ImageUploader", "FileUploader"]);
        assert_eq!(
            d.query,
            [
                ("visibility".to_string(), "unlisted".to_string()),
                ("expires".to_string(), "7 days".to_string())
            ]
        );
        // File order, not alphabetical.
        assert_eq!(d.arguments[0].0, "title");
        assert_eq!(
            d.body,
            Body::Multipart {
                file_field: "image".into()
            }
        );
        assert_eq!(d.result_url, "{json:data.files[0].url}");
    }

    #[test]
    fn multipart_upload_with_arguments() {
        let (base, rx) = serve(|_, _| {
            reply(
                "200 OK",
                &[("Content-Type", "application/json")],
                r#"{"data":{"files":[{"url":"https://px.example/a1","thumb":{"url":"https://px.example/t/a1"},"delete-url":"https://px.example/d/a1"}]}}"#,
            )
        });
        let d = import_at(IMAGE_HOST, &base);
        let bytes = png();
        let file = File {
            name: "shot.png",
            mime: "image/png",
            bytes: &bytes,
        };
        let up = upload(&d, &file, T).unwrap();
        assert_eq!(up.url, "https://px.example/a1");
        assert_eq!(up.thumbnail_url.as_deref(), Some("https://px.example/t/a1"));
        assert_eq!(up.deletion_url.as_deref(), Some("https://px.example/d/a1"));
        assert_eq!(up.status, 200);

        let req = recv(&rx);
        assert_eq!(req.method, "POST");
        assert_eq!(
            req.target,
            "/api/v1/upload?visibility=unlisted&expires=7%20days"
        );
        assert_eq!(req.header("x-api-key"), Some("pd_test_123"));
        assert_eq!(
            req.header("content-length").unwrap(),
            req.body.len().to_string()
        );
        let b = multipart_boundary(&req);
        let mut expected = Vec::new();
        expected.extend_from_slice(
            format!(
                "--{b}\r\nContent-Disposition: form-data; name=\"title\"\r\n\r\nshot.png\r\n\
                 --{b}\r\nContent-Disposition: form-data; name=\"album\"\r\n\r\nscreens\r\n\
                 --{b}\r\nContent-Disposition: form-data; name=\"image\"; filename=\"shot.png\"\r\n\
                 Content-Type: image/png\r\n\r\n"
            )
            .as_bytes(),
        );
        expected.extend_from_slice(&bytes);
        expected.extend_from_slice(format!("\r\n--{b}--\r\n").as_bytes());
        assert_eq!(req.body, expected);
    }

    #[test]
    fn binary_put_with_location_header() {
        let (base, rx) = serve(|_, _| {
            reply(
                "201 Created",
                &[("Location", "https://cdn.example/b/my%20shot.png")],
                "",
            )
        });
        let d = import_at(BUCKET_PUT, &base);
        let file = File {
            name: "my shot.png",
            mime: "image/png",
            bytes: b"\x89PNG-bytes",
        };
        let up = upload(&d, &file, T).unwrap();
        assert_eq!(up.url, "https://cdn.example/b/my%20shot.png");
        assert_eq!(
            up.deletion_url.as_deref(),
            Some("https://cdn.example/b/my%20shot.png?delete=1")
        );
        let req = recv(&rx);
        assert_eq!(req.method, "PUT");
        assert_eq!(req.target, "/bucket/my%20shot.png");
        assert_eq!(
            req.header("authorization"),
            Some(format!("Basic {}", base64(b"alice:s3cret")).as_str())
        );
        assert_eq!(req.header("authorization"), Some("Basic YWxpY2U6czNjcmV0"));
        assert_eq!(req.header("content-type"), Some("image/png"));
        assert_eq!(req.body, b"\x89PNG-bytes");
    }

    #[test]
    fn json_body_escapes_substituted_values() {
        let (base, rx) = serve(|_, _| {
            reply(
                "200 OK",
                &[("Content-Type", "application/json")],
                r#"{"result":{"id":"Zx81"}}"#,
            )
        });
        let d = import_at(PASTE_API, &base);
        let text = "line 1\n\"quoted\" \\ end";
        let file = File {
            name: "my \"notes\".txt",
            mime: "text/plain",
            bytes: text.as_bytes(),
        };
        let up = upload(&d, &file, T).unwrap();
        assert_eq!(up.url, "https://paste.example/Zx81");
        let req = recv(&rx);
        assert_eq!(req.header("content-type"), Some("application/json"));
        assert_eq!(req.header("authorization"), Some("Bearer tok_test"));
        let v: serde_json::Value = serde_json::from_slice(&req.body).unwrap();
        assert_eq!(v["title"], "my \"notes\".txt");
        assert_eq!(v["content"], text);
        assert_eq!(v["expiry"], 3600);
    }

    #[test]
    fn form_urlencoded_body() {
        let (base, rx) = serve(|_, _| reply("200 OK", &[], "https://sho.rt/xY\n"));
        let d = Destination {
            name: "short".into(),
            url: format!("{base}/shorten"),
            arguments: vec![
                ("url".into(), "{input}".into()),
                ("note".into(), "a b&c=d/é".into()),
            ],
            body: Body::FormUrlEncoded,
            ..Destination::default()
        };
        let options = UploadOptions {
            input: Some("https://example.com/?q=1&r=2".into()),
            ..UploadOptions::default()
        };
        let file = File {
            name: "",
            mime: "",
            bytes: b"",
        };
        let up = upload_with(&d, &file, T, &options).unwrap();
        // Empty result template: the trimmed body is the link.
        assert_eq!(up.url, "https://sho.rt/xY");
        let req = recv(&rx);
        assert_eq!(
            req.header("content-type"),
            Some("application/x-www-form-urlencoded")
        );
        assert_eq!(
            String::from_utf8(req.body).unwrap(),
            "url=https%3A%2F%2Fexample.com%2F%3Fq%3D1%26r%3D2&note=a+b%26c%3Dd%2F%C3%A9"
        );
    }

    #[test]
    fn request_placeholders_are_substituted() {
        let (base, rx) = serve(|_, _| reply("200 OK", &[], "ok-link"));
        let d = Destination {
            url: format!("{base}/u/%y/{{random:a|b}}"),
            query: vec![
                ("name".into(), "{filename}".into()),
                ("id".into(), "%ra{12}".into()),
                ("pct".into(), "100%".into()),
            ],
            headers: vec![
                ("X-Auth".into(), "{base64:user:pa|ss}".into()),
                ("X-Lit".into(), "\\{filename\\} {unknown}".into()),
                ("X-Key".into(), "k%d%s%y".into()),
                ("X-Arg".into(), "{base64:p%y}".into()),
            ],
            body: Body::None,
            method: "get".into(),
            ..Destination::default()
        };
        let file = File {
            name: "a&b.png",
            mime: "image/png",
            bytes: b"x",
        };
        upload(&d, &file, T).unwrap();
        let req = recv(&rx);
        assert_eq!(req.method, "GET");
        assert_eq!(req.header("content-length"), None);
        let year = Civil::now(0).year.to_string();
        let (path, query) = req.target.split_once('?').unwrap();
        assert!(
            path == format!("/u/{year}/a") || path == format!("/u/{year}/b"),
            "{path}"
        );
        let q: Vec<&str> = query.split('&').collect();
        assert_eq!(q[0], "name=a%26b.png");
        let id = q[1].strip_prefix("id=").unwrap();
        assert_eq!(id.len(), 12);
        assert!(id.bytes().all(|b| b.is_ascii_alphanumeric()));
        assert_eq!(q[2], "pct=100%25");
        assert_eq!(req.header("x-auth"), Some(base64(b"user:pa|ss").as_str()));
        assert_eq!(req.header("x-lit"), Some("{filename} {unknown}"));
        // Credentials must reach the server exactly as typed.
        assert_eq!(req.header("x-key"), Some("k%d%s%y"));
        assert_eq!(req.header("x-arg"), Some(base64(b"p%y").as_str()));
    }

    #[test]
    fn name_pattern_tokens() {
        let mut ctx = Ctx::new();
        // 2024-02-29 13:05:09.042 UTC, shown at UTC+2.
        let now = Civil::from_unix(1_709_211_909, 42, 2 * 3600);
        assert_eq!((now.year, now.month, now.day), (2024, 2, 29));
        let out = ctx.name_pattern("%y-%mo-%d %h:%mi:%s.%ms %yy %mon %mon2 %pm %unix", &now);
        assert_eq!(out, "2024-02-29 15:05:09.042 24 February Feb PM 1709211909");
        assert_eq!(ctx.name_pattern("%rn%rx", &now).len(), 2);
        let g = ctx.name_pattern("%guid", &now);
        assert_eq!(g.len(), 36);
        assert_eq!(&g[14..15], "4");
        assert_eq!(ctx.name_pattern("50% off %zz", &now), "50% off %zz");
        assert_eq!(
            Civil::from_unix(-1, 0, 0),
            Civil {
                year: 1969,
                month: 12,
                day: 31,
                hour: 23,
                minute: 59,
                second: 59,
                millis: 0,
                unix: -1
            }
        );
    }

    fn view(body: &str) -> ResponseView {
        ResponseView {
            status: 200,
            headers: vec![
                ("Location".into(), "https://h.example/loc".into()),
                ("X-Id".into(), "77".into()),
            ],
            body: body.into(),
            url: "https://h.example/final".into(),
        }
    }

    #[test]
    fn response_functions() {
        let v = view(
            r#"{"status":200,"data":{"link":"https://i.example/a.png","n":5,"ok":true,"none":null,
                "files":[{"url":"u0"},{"url":"u1","a.b":"dotted"}]},"raw":"{\"inner\":{\"x\":\"nested\"}}"}"#,
        );
        let e = |t: &str| evaluate(t, &v).unwrap();
        assert_eq!(e("{json:data.link}"), "https://i.example/a.png");
        assert_eq!(e("{json:$.data.files[1].url}"), "u1");
        assert_eq!(e("{json:data.files[1]['a.b']}"), "dotted");
        assert_eq!(e("{json:data[\"files\"][0].url}"), "u0");
        assert_eq!(e("{json:data.files.0.url}"), "u0");
        assert_eq!(
            e("{json:data.n}/{json:data.ok}/{json:data.none}"),
            "5/true/"
        );
        assert_eq!(e("{json:{json:raw}|inner.x}"), "nested");
        assert_eq!(e("https://{json:data.n}.cdn/x"), "https://5.cdn/x");
        assert_eq!(e("{responseurl}"), "https://h.example/final");
        assert_eq!(
            e("{header:location}|{header:X-ID}"),
            "https://h.example/loc|77"
        );
        assert_eq!(e("{response}"), v.body);
        assert!(matches!(
            evaluate("{json:data.missing}", &v),
            Err(UploadError::Template(_))
        ));
        assert!(matches!(
            evaluate("{json:data.files[*].url}", &v),
            Err(UploadError::Unsupported(_))
        ));
        assert!(matches!(
            evaluate("{header:Nope}", &v),
            Err(UploadError::Template(_))
        ));
        assert!(matches!(
            evaluate("{json:x}", &view("not json")),
            Err(UploadError::Parse(_))
        ));
        let r = |t: &str| {
            evaluate(
                t,
                &view("<a href=\"https://x.example/f/abc\">x</a> id=4521"),
            )
        };
        assert_eq!(
            r(r#"{regex:href="(.+?)"|1}"#).unwrap(),
            "https://x.example/f/abc"
        );
        assert_eq!(
            r(r#"{regex:href="(?<url>.+?)"|url}"#).unwrap(),
            "https://x.example/f/abc"
        );
        assert_eq!(r(r"{regex:id=\d+}").unwrap(), "id=4521");
        assert_eq!(r(r"{regex:id=(\d{2,})|1}").unwrap(), "4521");
        // An escaped pipe is part of the pattern: `x|y=(\d)` matches the bare `x` first.
        assert!(r(r"{regex:x\|y=(\d)|1}").is_err());
        assert_eq!(r("{regex:abc-def|(\\w+)-|1}").unwrap(), "abc");
        assert!(matches!(
            r(r#"{regex:(?<=href=").+(?=")}"#),
            Err(UploadError::Unsupported(_))
        ));
        assert!(matches!(
            evaluate("{xml:/files/file[1]/url}", &v),
            Err(UploadError::Unsupported(_))
        ));
        // Escapes, unknown names and unbalanced braces are literal text.
        assert_eq!(
            e(r"\{json:data.n\} \| \\ {nope} {json:data.n"),
            r"{json:data.n} | \ {nope} {json:data.n"
        );
        assert_eq!(e("{outputbox:Result|{json:data.n}}"), "", "shown, not added (it returns null)");
        assert_eq!(e("{random:only}"), "only");
        assert_eq!(e("{base64:hi}"), "aGk=");
        assert_eq!(e(""), "");
    }

    #[test]
    fn http_error_carries_server_message() {
        let (base, _rx) = serve(|_, _| {
            reply(
                "401 Unauthorized",
                &[("Content-Type", "application/json")],
                r#"{"error":{"message":"API key is invalid"}}"#,
            )
        });
        let d = import_at(IMAGE_HOST, &base);
        let file = File {
            name: "a.png",
            mime: "image/png",
            bytes: b"x",
        };
        match upload(&d, &file, T) {
            Err(UploadError::Status {
                status: 401,
                message: Some(m),
                body,
            }) => {
                assert_eq!(m, "API key is invalid");
                assert!(body.contains("invalid"));
            }
            other => panic!("{other:?}"),
        }

        // A server message that does not match the template still reports the status.
        let (base, _rx) = serve(|_, _| reply("500 Internal Server Error", &[], "oops"));
        let d = import_at(IMAGE_HOST, &base);
        match upload(&d, &file, T) {
            Err(
                e @ UploadError::Status {
                    status: 500,
                    message: None,
                    ..
                },
            ) => assert_eq!(e.to_string(), "server returned HTTP 500"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn timeout_against_silent_server() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let held: Vec<_> = listener.incoming().take(1).collect();
            std::thread::sleep(Duration::from_secs(5));
            drop(held);
        });
        let d = Destination {
            url: format!("{base}/slow"),
            body: Body::Binary,
            ..Destination::default()
        };
        let file = File {
            name: "a",
            mime: "",
            bytes: b"x",
        };
        let start = Instant::now();
        let r = upload(&d, &file, Duration::from_millis(300));
        assert!(matches!(r, Err(UploadError::Timeout)), "{r:?}");
        assert!(start.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn follows_redirect() {
        let (base, rx) = serve(|req, _| {
            if req.target.starts_with("/up") {
                reply("302 Found", &[("Location", "/final?id=7")], "")
            } else {
                reply("200 OK", &[], "done")
            }
        });
        let d = Destination {
            url: format!("{base}/up"),
            body: Body::Binary,
            result_url: "{responseurl}".into(),
            ..Destination::default()
        };
        let file = File {
            name: "a",
            mime: "",
            bytes: b"payload",
        };
        let up = upload(&d, &file, T).unwrap();
        assert_eq!(up.url, format!("{base}/final?id=7"));
        assert_eq!(up.body, "done");
        let first = recv(&rx);
        assert_eq!(
            (first.method.as_str(), first.body.as_slice()),
            ("POST", &b"payload"[..])
        );
        let second = recv(&rx);
        assert_eq!(second.target, "/final?id=7");
        assert_eq!(second.method, "GET");
    }

    #[test]
    fn file_name_with_quotes_and_non_ascii() {
        let (base, rx) = serve(|_, _| reply("200 OK", &[], "https://x.example/1"));
        let d = Destination {
            url: format!("{base}/up"),
            ..Destination::default()
        };
        let name = "Schermafbeelding \"café\"\r\n日本.png";
        let file = File {
            name,
            mime: "image/png",
            bytes: b"img",
        };
        upload(&d, &file, T).unwrap();
        let req = recv(&rx);
        let body = String::from_utf8(req.body.clone()).unwrap();
        assert!(
            body.contains(
                "Content-Disposition: form-data; name=\"file\"; filename=\"Schermafbeelding %22café%22%0D%0A日本.png\"\r\n"
            ),
            "{body}"
        );
    }

    #[test]
    fn large_binary_arrives_intact() {
        let (base, rx) = serve(|_, _| reply("200 OK", &[], "https://x.example/big"));
        let data: Vec<u8> = (0..1024 * 1024u32)
            .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
            .collect();
        let d = Destination {
            url: format!("{base}/big"),
            method: "PUT".into(),
            body: Body::Binary,
            ..Destination::default()
        };
        let file = File {
            name: "big.bin",
            mime: "application/octet-stream",
            bytes: &data,
        };
        upload(&d, &file, T).unwrap();
        let req = recv(&rx);
        assert_eq!(req.header("content-length"), Some("1048576"));
        assert!(req.body == data);
    }

    #[test]
    fn response_too_large_is_refused() {
        let (base, _rx) = serve(|_, _| reply("200 OK", &[], &"x".repeat(5000)));
        let d = Destination {
            url: format!("{base}/x"),
            body: Body::None,
            ..Destination::default()
        };
        let options = UploadOptions {
            max_response_bytes: 1000,
            ..UploadOptions::default()
        };
        let file = File {
            name: "a",
            mime: "",
            bytes: b"",
        };
        let r = upload_with(&d, &file, T, &options);
        assert!(matches!(r, Err(UploadError::ResponseTooLarge(_))), "{r:?}");
    }

    #[test]
    fn multipart_boundary_never_occurs_in_data() {
        let mut rng = Rng(1);
        let mut probe = Rng(1);
        // Plant the first boundary the generator will produce inside the file.
        let mut planted = String::from("----LawyerXBoundary");
        for _ in 0..24 {
            planted.push(probe.pick(ALNUM));
        }
        let bytes = format!("xx{planted}yy").into_bytes();
        let file = File {
            name: "f",
            mime: "",
            bytes: &bytes,
        };
        let (_, boundary) = multipart(&[], Some(("file", &file)), &mut rng);
        assert_ne!(boundary, planted);
    }

    #[test]
    fn destination_round_trips_through_serde() {
        let (base_dest, _) = import_sxcu(IMAGE_HOST).unwrap();
        for d in [
            base_dest.clone(),
            import_sxcu(PASTE_API).unwrap().0,
            Destination {
                body: Body::FormUrlEncoded,
                ..base_dest.clone()
            },
            Destination {
                body: Body::None,
                ..base_dest
            },
        ] {
            let s = serde_json::to_string(&d).unwrap();
            let back: Destination = serde_json::from_str(&s).unwrap();
            assert_eq!(back, d);
        }
        // Settings written by an older build may lack newer fields.
        let partial: Destination =
            serde_json::from_str(r#"{"name":"x","url":"https://a.example"}"#).unwrap();
        assert_eq!(partial.method, "POST");
    }

    #[test]
    fn imports_legacy_syntax() {
        let doc = r#"{
  "Name": "OldHost",
  "RequestType": "POST",
  "RequestURL": "https://old.example/upload.php",
  "FileFormName": "Filedata",
  "Arguments": { "key": "k1", "name": "$filename$" },
  "ResponseType": "Text",
  "RegexList": [ "id=(\\w+)", "del=(?<d>\\w+)" ],
  "URL": "https://old.example/$json:data.hash$",
  "ThumbnailURL": "https://old.example/t/$regex:1,1$",
  "DeletionURL": "https://old.example/d/$regex:2,d$",
  "Price": "$5"
}"#;
        let (d, w) = import_sxcu(doc).unwrap();
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(d.method, "POST");
        assert_eq!(
            d.body,
            Body::Multipart {
                file_field: "Filedata".into()
            }
        );
        assert_eq!(d.arguments[1].1, "{filename}");
        assert_eq!(d.result_url, "https://old.example/{json:data.hash}");
        assert_eq!(
            d.thumbnail_url,
            r"https://old.example/t/{regex:id=(\\w+)|1}"
        );
        let v = view("id=abc del=zz9");
        assert_eq!(
            evaluate(&d.thumbnail_url, &v).unwrap(),
            "https://old.example/t/abc"
        );
        assert_eq!(
            evaluate(&d.deletion_url, &v).unwrap(),
            "https://old.example/d/zz9"
        );

        let (d, _) = import_sxcu(
            r#"{"RequestURL":"https://h.example/u","Body":"Binary","ResponseType":"LocationHeader"}"#,
        )
        .unwrap();
        assert_eq!(d.result_url, "{header:Location}");
        assert_eq!(d.name, "h.example");
        let (d, _) = import_sxcu(
            r#"{"RequestURL":"https://h.example/s","RequestType":"GET","Arguments":{"u":"$input$"}}"#,
        )
        .unwrap();
        assert_eq!(d.body, Body::None);
        assert_eq!(d.query, [("u".to_string(), "{input}".to_string())]);
    }

    #[test]
    fn import_reports_unsupported_features() {
        let doc = "\u{feff}{\"requesturl\":\"https://{inputbox:Subdomain|i}.example.com/up\",\
                   \"Body\":\"MultipartFormData\",\"FileFormName\":\"f\",\
                   \"Arguments\":{\"host\":\"{select:a.com|b.com}\",\"n\":3,\"o\":{\"x\":1}},\
                   \"URL\":\"{xml:/r/url}\",\"ThumbnailURL\":\"{regex:(?<=t=)\\\\w+}\"}";
        let (d, w) = import_sxcu(doc).unwrap();
        assert_eq!(d.url, "https://{inputbox:Subdomain|i}.example.com/up");
        assert_eq!(d.arguments[1], ("n".to_string(), "3".to_string()));
        let all = w.join("\n");
        assert!(!all.contains("{inputbox}") && !all.contains("{select}"), "asked in their windows: {all}");
        for needle in [
            "Arguments.o",
            "{xml}",
            "look-around",
        ] {
            assert!(all.contains(needle), "missing {needle} in {all}");
        }
        assert!(matches!(import_sxcu("[1,2]"), Err(UploadError::Parse(_))));
        assert!(matches!(
            import_sxcu("{\"Name\":\"x\"}"),
            Err(UploadError::InvalidDestination(_))
        ));
        assert!(matches!(import_sxcu("{oops"), Err(UploadError::Parse(_))));
    }

    #[test]
    fn inputbox_uses_default_text_with_nobody_to_ask() {
        let mut ctx = Ctx::new();
        assert_eq!(
            ctx.eval_str("https://{inputbox:Subdomain|i}.x.com/{inputbox}{prompt:A|b}", false)
                .unwrap(),
            "https://i.x.com/b"
        );
        assert!(ctx.eval_str("{response}", false).is_err());
    }

    #[test]
    fn input_and_output_boxes_ask_and_wait() {
        let seen = std::sync::Mutex::new(Vec::new());
        let ask = |q: Question<'_>| -> Option<String> {
            seen.lock().unwrap().push(format!("{q:?}"));
            match q {
                Question::Input { title: "Cancel", .. } => Some(String::new()),
                Question::Input { .. } => Some("typed".into()),
                _ => None,
            }
        };
        let mut ctx = Ctx::new();
        ctx.ask = Some(&ask);
        let got = ctx.eval_str("{inputbox}/{prompt:Sub|d}/{inputbox:Cancel|x}/{outputbox:Done|ok}{outputbox:shown}{outputbox:T|}", false).unwrap();
        assert_eq!(got, "typed/typed//", "Cancel gives nothing, as ShareX's null");
        assert_eq!(
            *seen.lock().unwrap(),
            [
                r#"Input { title: "Input", text: "" }"#,
                r#"Input { title: "Sub", text: "d" }"#,
                r#"Input { title: "Cancel", text: "x" }"#,
                r#"Output { title: "Done", text: "ok" }"#,
                r#"Output { title: "Output", text: "shown" }"#,
            ],
            "an empty output is not shown"
        );
    }

    #[test]
    fn presets_are_complete_multipart_uploaders() {
        let p = presets();
        assert_eq!(p.len(), 2);
        for d in &p {
            assert!(d.url.starts_with("https://"));
            assert!(matches!(&d.body, Body::Multipart { file_field } if file_field == "fileToUpload"));
            assert!(d.arguments.iter().any(|(k, v)| k == "reqtype" && v == "fileupload"));
            assert!(d.result_url.is_empty(), "the response body is the link");
        }
    }

    #[test]
    fn content_disposition_names() {
        assert_eq!(disposition_name("attachment; filename=\"a b.png\"").as_deref(), Some("a b.png"));
        assert_eq!(disposition_name("attachment; filename*=UTF-8''caf%C3%A9.txt; filename=x.txt").as_deref(), Some("café.txt"));
        assert_eq!(disposition_name("inline").as_deref(), None);
    }

    #[test]
    fn select_asks_the_chooser_with_the_non_empty_options() {
        let dest = Destination { url: "http://127.0.0.1:9/{select:a||b}".into(), ..Default::default() };
        let file = File { name: "x.txt", mime: "text/plain", bytes: b"x" };
        let mut ctx = Ctx::new();
        let seen = std::sync::Mutex::new(Vec::new());
        let chooser = |q: Question<'_>| -> Option<String> {
            if let Question::Select(o) = q {
                seen.lock().unwrap().extend(o.iter().cloned());
            }
            Some("b".into())
        };
        ctx.ask = Some(&chooser);
        assert_eq!(ctx.eval_str(&dest.url, false).unwrap(), "http://127.0.0.1:9/b");
        assert_eq!(*seen.lock().unwrap(), vec!["a".to_string(), "b".to_string()]);
        let mut plain = Ctx::new();
        assert_eq!(plain.eval_str("{select:a|b}", false).unwrap(), "a", "no chooser: the first");
        let _ = file;
    }

    #[test]
    fn download_reads_a_local_server() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut buf = [0u8; 2048];
            let _ = s.read(&mut buf);
            let body = b"hello";
            let head = "HTTP/1.1 200 OK|Content-Type: text/plain|Content-Disposition: attachment; filename=\"greeting.txt\"|Content-Length: 5|Connection: close||";
            s.write_all(head.replace('|', "\r\n").as_bytes()).unwrap();
            s.write_all(body).unwrap();
        });
        let d = download(&format!("http://127.0.0.1:{port}/files/a"), Duration::from_secs(5), 1024).unwrap();
        server.join().unwrap();
        assert_eq!(d.bytes, b"hello");
        assert_eq!(d.file_name.as_deref(), Some("greeting.txt"));
        assert_eq!(d.content_type.as_deref(), Some("text/plain"));
    }

}

/// Regex.Replace for UploadSettings.URLRegexReplace: None when the pattern is not valid.
pub fn regex_replace(text: &str, pattern: &str, replacement: &str) -> Option<String> {
    let re = regex_lite::Regex::new(pattern).ok()?;
    Some(re.replace_all(text, replacement).into_owned())
}

/// UploadResult.ForceHTTPS.
pub fn force_https(url: &str) -> String {
    match url.get(..7) {
        Some(p) if p.eq_ignore_ascii_case("http://") => format!("https://{}", &url[7..]),
        _ => url.to_string(),
    }
}

#[cfg(test)]
mod result_tests {
    #[test]
    fn urls_are_rewritten_as_sharex_does() {
        assert_eq!(super::regex_replace("https://a.com/x.png", r"a\.com", "b.org").as_deref(), Some("https://b.org/x.png"));
        assert_eq!(super::regex_replace("https://a.com/i/123", r"/i/(\d+)", "/v/$1").as_deref(), Some("https://a.com/v/123"));
        assert!(super::regex_replace("x", "(", "y").is_none());
        assert_eq!(super::force_https("HTTP://a.com"), "https://a.com");
        assert_eq!(super::force_https("https://a.com"), "https://a.com");
    }
}
