//! ShareX.Tools' Analyze image providers (OpenAIProvider, OpenAILegacyProvider,
//! GeminiProvider, OpenRouterProvider) and AnalyzeImageService: the requests they send and
//! how they read the replies. Everything here except [`send`] is pure, so it is tested on
//! canned JSON.
//!
//! API keys never appear in errors: Gemini puts its key in the URL, so a message that could
//! hold the URL is replaced, and the key is blanked out of anything a server sends back.

use std::time::Duration;

/// AIProvider, in ShareX's enum order. Json.NET writes the variant name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider {
    OpenAI,
    Gemini,
    OpenRouter,
    OpenAILegacy,
}

impl Provider {
    pub const ALL: [Provider; 4] = [Provider::OpenAI, Provider::Gemini, Provider::OpenRouter, Provider::OpenAILegacy];

    /// The name Json.NET writes.
    pub fn name(self) -> &'static str {
        match self {
            Provider::OpenAI => "OpenAI",
            Provider::Gemini => "Gemini",
            Provider::OpenRouter => "OpenRouter",
            Provider::OpenAILegacy => "OpenAILegacy",
        }
    }

    /// Unknown names fall back to OpenAI, like SafeStringEnumConverter.
    pub fn from_name(s: &str) -> Provider {
        Provider::ALL.into_iter().find(|p| p.name() == s).unwrap_or(Provider::OpenAI)
    }

    /// LocalizedDisplayConverter.
    pub fn label(self) -> &'static str {
        match self {
            Provider::OpenAI => "OpenAI",
            Provider::Gemini => "Gemini",
            Provider::OpenRouter => "OpenRouter",
            Provider::OpenAILegacy => "OpenAI (legacy)",
        }
    }

    pub fn is_openai(self) -> bool {
        matches!(self, Provider::OpenAI | Provider::OpenAILegacy)
    }

    /// AnalyzeImageOptionsViewModel.OpenAPIKeyPage.
    pub fn api_key_page(self) -> &'static str {
        match self {
            Provider::OpenAI | Provider::OpenAILegacy => "https://platform.openai.com/api-keys",
            Provider::Gemini => "https://aistudio.google.com/app/apikey",
            Provider::OpenRouter => "https://openrouter.ai/keys",
        }
    }
}

/// AIOptions. The keys here are plain text; the settings file holds them DPAPI-encrypted.
#[derive(Clone, PartialEq)]
pub struct Options {
    pub provider: Provider,
    pub openai_key: String,
    pub openai_model: String,
    pub openai_custom_url: String,
    pub openai_reasoning: String,
    pub openai_verbosity: String,
    pub gemini_key: String,
    pub gemini_model: String,
    pub openrouter_key: String,
    pub openrouter_model: String,
    pub input: String,
    pub auto_start_region: bool,
    pub auto_start_analyze: bool,
    pub auto_copy_result: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            provider: Provider::OpenAI,
            openai_key: String::new(),
            openai_model: "gpt-5-mini".into(),
            openai_custom_url: String::new(),
            openai_reasoning: "minimal".into(),
            openai_verbosity: "medium".into(),
            gemini_key: String::new(),
            gemini_model: "gemini-1.5-flash-latest".into(),
            openrouter_key: String::new(),
            openrouter_model: "google/gemini-flash-1.5".into(),
            input: WHAT_IS_IN_THIS_IMAGE.into(),
            auto_start_region: true,
            auto_start_analyze: true,
            auto_copy_result: false,
        }
    }
}

/// Debug output leaves the keys out.
impl std::fmt::Debug for Options {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Options")
            .field("provider", &self.provider)
            .field("openai_model", &self.openai_model)
            .field("gemini_model", &self.gemini_model)
            .field("openrouter_model", &self.openrouter_model)
            .field("has_api_key", &self.has_api_key())
            .finish_non_exhaustive()
    }
}

impl Options {
    /// AIOptions.HasAPIKey.
    pub fn has_api_key(&self) -> bool {
        !self.key().trim().is_empty()
    }

    /// The selected provider's key.
    pub fn key(&self) -> &str {
        match self.provider {
            Provider::OpenAI | Provider::OpenAILegacy => &self.openai_key,
            Provider::Gemini => &self.gemini_key,
            Provider::OpenRouter => &self.openrouter_key,
        }
    }
}

pub const WHAT_IS_IN_THIS_IMAGE: &str = "What is in this image?";

/// AnalyzeImageViewModel.PresetPrompts.
pub const PRESET_PROMPTS: [&str; 4] = [
    WHAT_IS_IN_THIS_IMAGE,
    "Thoroughly describe this image.",
    "Transcribe the image's text. Do not write anything else.",
    "Translate this text into English. Do not write anything else.",
];

/// AnalyzeImageOptionsViewModel's model lists, reasoning efforts and verbosity levels.
pub const OPENAI_MODELS: [&str; 5] = ["gpt-5.2", "gpt-5.1", "gpt-5", "gpt-5-mini", "gpt-5-nano"];
pub const GEMINI_MODELS: [&str; 4] = ["gemini-2.0-flash", "gemini-2.0-flash-lite", "gemini-1.5-flash", "gemini-1.5-pro"];
pub const OPENROUTER_MODELS: [&str; 3] = ["openai/gpt-4o", "anthropic/claude-3.5-sonnet", "google/gemini-pro-1.5"];
pub const REASONING_EFFORTS: [&str; 4] = ["minimal", "low", "medium", "high"];
pub const VERBOSITY_LEVELS: [&str; 3] = ["low", "medium", "high"];

/// LocalizedDisplayConverter for the effort and verbosity strings.
pub fn level_label(s: &str) -> &str {
    match s {
        "minimal" => "Minimal",
        "low" => "Low",
        "medium" => "Medium",
        "high" => "High",
        other => other,
    }
}

/// The image as the provider is sent it.
#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    /// Encoded bytes.
    pub bytes: Vec<u8>,
    /// The MIME type written next to the data (Gemini and OpenRouter always say image/png,
    /// even for a file that is not one, as ShareX does).
    pub mime: &'static str,
}

/// An HTTP request, ready to send.
#[derive(Clone, PartialEq)]
pub struct Request {
    pub get: bool,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<String>,
    /// The key to blank out of anything shown to the user.
    pub secret: String,
}

/// Debug output leaves out the URL and headers, which hold the key.
impl std::fmt::Debug for Request {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Request").field("get", &self.get).field("body_len", &self.body.as_ref().map(String::len)).finish_non_exhaustive()
    }
}

/// A server's reply.
#[derive(Clone, Debug, PartialEq)]
pub struct Reply {
    pub status: u16,
    pub reason: String,
    pub body: String,
}

impl Reply {
    fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }

    /// HttpResponseMessage.EnsureSuccessStatusCode's message.
    fn status_error(&self) -> String {
        if self.reason.is_empty() {
            format!("Response status code does not indicate success: {}.", self.status)
        } else {
            format!("Response status code does not indicate success: {} ({}).", self.status, self.reason)
        }
    }
}

/// URLHelpers.CombineURL.
pub fn combine_url(a: &str, b: &str) -> String {
    match (a.is_empty(), b.is_empty()) {
        (true, true) => String::new(),
        (true, false) => b.to_string(),
        (false, true) => a.to_string(),
        (false, false) => format!("{}/{}", a.strip_suffix('/').unwrap_or(a), b.strip_prefix('/').unwrap_or(b)),
    }
}

fn openai_url(custom: &str, path: &str) -> String {
    let url = if custom.is_empty() { "https://api.openai.com" } else { custom };
    if url.ends_with(path) {
        url.to_string()
    } else {
        combine_url(url, path)
    }
}

fn js(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into())
}

/// Standard base64 with padding (Convert.ToBase64String).
pub fn base64(bytes: &[u8]) -> String {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

/// Convert.FromBase64String (whitespace is skipped; anything else not base64 fails).
pub fn unbase64(s: &str) -> Option<Vec<u8>> {
    let mut vals = Vec::with_capacity(s.len());
    let mut pad = 0;
    for b in s.bytes() {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => {
                pad += 1;
                continue;
            }
            b' ' | b'\t' | b'\r' | b'\n' => continue,
            _ => return None,
        };
        if pad > 0 {
            return None;
        }
        vals.push(v);
    }
    if (vals.len() + pad) % 4 != 0 || pad > 2 || vals.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(vals.len() * 3 / 4);
    for c in vals.chunks(4) {
        let n = c.iter().enumerate().fold(0u32, |n, (i, &v)| n | (v as u32) << (18 - 6 * i));
        out.push((n >> 16) as u8);
        if c.len() > 2 {
            out.push((n >> 8) as u8);
        }
        if c.len() > 3 {
            out.push(n as u8);
        }
    }
    Some(out)
}

/// The request AnalyzeImageService.AnalyzeAsync sends for `o` (the prompt is `o.input`).
pub fn analyze_request(o: &Options, image: &Image) -> Request {
    let data = base64(&image.bytes);
    match o.provider {
        Provider::OpenAI => {
            let input = if o.input.is_empty() { WHAT_IS_IN_THIS_IMAGE } else { &o.input };
            let mut effort = o.openai_reasoning.as_str();
            if o.openai_model.to_ascii_lowercase().starts_with("gpt-5.") {
                if effort.is_empty() || effort.eq_ignore_ascii_case("minimal") {
                    effort = "none";
                }
            } else if effort.is_empty() {
                effort = "minimal";
            }
            let verbosity = if o.openai_verbosity.is_empty() { "medium" } else { &o.openai_verbosity };
            let body = format!(
                r#"{{"model":{},"reasoning":{{"effort":{}}},"input":[{{"role":"user","content":[{{"type":"input_text","text":{}}},{{"type":"input_image","image_url":{}}}]}}],"text":{{"verbosity":{}}},"store":false}}"#,
                js(&o.openai_model),
                js(effort),
                js(input),
                js(&format!("data:{};base64,{data}", image.mime)),
                js(verbosity)
            );
            bearer(openai_url(&o.openai_custom_url, "/v1/responses"), &o.openai_key, body)
        }
        Provider::OpenAILegacy => {
            let input = if o.input.is_empty() { WHAT_IS_IN_THIS_IMAGE } else { &o.input };
            let body = format!(
                r#"{{"model":{},"messages":[{{"role":"user","content":[{{"type":"text","text":{}}},{{"type":"image_url","image_url":{{"url":{}}}}}]}}]}}"#,
                js(&o.openai_model),
                js(input),
                js(&format!("data:{};base64,{data}", image.mime))
            );
            bearer(openai_url(&o.openai_custom_url, "/v1/chat/completions"), &o.openai_key, body)
        }
        Provider::Gemini => {
            let body = format!(
                r#"{{"contents":[{{"parts":[{{"text":{}}},{{"inline_data":{{"mime_type":"image/png","data":{}}}}}]}}]}}"#,
                js(&o.input),
                js(&data)
            );
            Request {
                get: false,
                url: format!("https://generativelanguage.googleapis.com/v1beta/models/{}:generateContent?key={}", o.gemini_model, o.gemini_key),
                headers: vec![("Content-Type".into(), "application/json; charset=utf-8".into())],
                body: Some(body),
                secret: o.gemini_key.clone(),
            }
        }
        Provider::OpenRouter => {
            let body = format!(
                r#"{{"model":{},"messages":[{{"role":"user","content":[{{"type":"text","text":{}}},{{"type":"image_url","image_url":{{"url":{}}}}}]}}],"max_tokens":1024}}"#,
                js(&o.openrouter_model),
                js(&o.input),
                js(&format!("data:image/png;base64,{data}"))
            );
            bearer("https://openrouter.ai/api/v1/chat/completions".into(), &o.openrouter_key, body)
        }
    }
}

fn bearer(url: String, key: &str, body: String) -> Request {
    Request {
        get: false,
        url,
        headers: vec![("Authorization".into(), format!("Bearer {key}")), ("Content-Type".into(), "application/json; charset=utf-8".into())],
        body: Some(body),
        secret: key.to_string(),
    }
}

/// Reads the text out of a provider's reply, or the error ShareX shows.
pub fn parse_analyze(provider: Provider, reply: &Reply) -> Result<String, String> {
    let json = || serde_json::from_str::<serde_json::Value>(&reply.body).map_err(|e| e.to_string());
    match provider {
        Provider::OpenAI => {
            if !reply.ok() {
                return Err(reply.status_error());
            }
            let v = json()?;
            // The first output item whose first content part has text.
            let text = v["output"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|o| o["content"].as_array()?.first()?["text"].as_str())
                .find(|t| !t.is_empty());
            Ok(text.unwrap_or("").to_string())
        }
        Provider::OpenAILegacy => {
            if !reply.ok() {
                return Err(reply.status_error());
            }
            let v = json()?;
            Ok(v["choices"][0]["message"]["content"].as_str().unwrap_or("").to_string())
        }
        Provider::Gemini => {
            if !reply.ok() {
                return Err(format!("Error from Gemini API: {}", reply.body));
            }
            let v = json()?;
            // A part without text is null (an empty result); no part at all throws.
            let part = &v["candidates"][0]["content"]["parts"][0];
            if !part.is_object() {
                return Err(UNEXPECTED.into());
            }
            Ok(part["text"].as_str().unwrap_or("").to_string())
        }
        Provider::OpenRouter => {
            if !reply.ok() {
                return Err(format!("Error from OpenRouter API: {}", reply.body));
            }
            let v = json()?;
            let message = &v["choices"][0]["message"];
            if !message.is_object() {
                return Err(UNEXPECTED.into());
            }
            Ok(message["content"].as_str().unwrap_or("").to_string())
        }
    }
}

const UNEXPECTED: &str = "The reply did not have the text in it.";

/// AnalyzeImageService.CreateModelsRequest: lists models, which also tests the key.
pub fn models_request(o: &Options) -> Result<Request, String> {
    match o.provider {
        Provider::OpenAI | Provider::OpenAILegacy => {
            let key = o.openai_key.trim();
            if key.is_empty() {
                return Err("Missing OpenAI API key.".into());
            }
            let base = if o.openai_custom_url.trim().is_empty() { "https://api.openai.com" } else { &o.openai_custom_url };
            Ok(Request {
                get: true,
                url: combine_url(base, "v1/models"),
                headers: vec![("Authorization".into(), format!("Bearer {key}"))],
                body: None,
                secret: key.to_string(),
            })
        }
        Provider::Gemini => {
            let key = o.gemini_key.trim();
            if key.is_empty() {
                return Err("Missing Gemini API key.".into());
            }
            Ok(Request {
                get: true,
                url: format!("https://generativelanguage.googleapis.com/v1beta/models?key={}", crate::ocr::url_encode(key)),
                headers: Vec::new(),
                body: None,
                secret: key.to_string(),
            })
        }
        Provider::OpenRouter => {
            let key = o.openrouter_key.trim();
            if key.is_empty() {
                return Err("Missing OpenRouter API key.".into());
            }
            Ok(Request {
                get: true,
                url: "https://openrouter.ai/api/v1/models".into(),
                headers: vec![("Authorization".into(), format!("Bearer {key}"))],
                body: None,
                secret: key.to_string(),
            })
        }
    }
}

/// TestConnectionAsync's result: success and the line shown under the options.
pub fn connection_result(reply: &Reply) -> (bool, String) {
    if reply.ok() {
        return (true, "Connection OK.".into());
    }
    let mut summary = if reply.reason.trim().is_empty() { reply.status.to_string() } else { reply.reason.clone() };
    if !reply.body.trim().is_empty() {
        summary.push_str(": ");
        // content[..200] counts UTF-16 units.
        let units: Vec<u16> = reply.body.encode_utf16().collect();
        if units.len() > 200 {
            summary.push_str(&String::from_utf16_lossy(&units[..200]));
            summary.push_str("...");
        } else {
            summary.push_str(&reply.body);
        }
    }
    (false, summary)
}

/// LoadModelsAsync: the `data[].id` list, ordered without regard to case.
pub fn parse_models(reply: &Reply) -> Result<Vec<String>, String> {
    if !reply.ok() {
        return Err(reply.status_error());
    }
    let v: serde_json::Value = serde_json::from_str(&reply.body).map_err(|e| e.to_string())?;
    let data = v.get("data").and_then(|d| d.as_array()).ok_or_else(|| "The reply has no model list.".to_string())?;
    let mut ids: Vec<String> = data.iter().filter_map(|m| m.get("id")?.as_str()).filter(|s| !s.trim().is_empty()).map(str::to_string).collect();
    ids.sort_by_key(|a| a.to_uppercase());
    Ok(ids)
}

/// The model kept after loading the list (AnalyzeImageOptionsViewModel.LoadModelsAsync).
pub fn model_after_load(current: &str, models: &[String]) -> Option<String> {
    let first = models.first()?;
    Some(if models.iter().any(|m| m == current) { current.to_string() } else { first.clone() })
}

/// "Time: 1,234 ms" ({0:N0} in en-US).
pub fn elapsed_text(ms: u128) -> String {
    let digits = ms.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    format!("Time: {out} ms")
}

/// Blanks the key out of text shown to the user.
pub fn redact(text: &str, secret: &str) -> String {
    let secret = secret.trim();
    if secret.len() < 4 {
        return text.to_string();
    }
    let mut t = text.replace(secret, "***");
    let enc = crate::ocr::url_encode(secret);
    if enc != secret {
        t = t.replace(&enc, "***");
    }
    t
}

/// Sends `req` (HttpClient's 100 second timeout). Its errors never hold the URL or the key; the
/// reply's body is as sent, so redact errors made from it.
pub fn send(req: &Request) -> Result<Reply, String> {
    let mut b = ureq::http::Request::builder().method(if req.get { "GET" } else { "POST" }).uri(req.url.as_str());
    for (k, v) in &req.headers {
        b = b.header(k.as_str(), v.as_str());
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .proxy(crate::net::proxy())
        .tls_config(crate::net::tls())
        .timeout_global(Some(Duration::from_secs(100)))
        .http_status_as_error(false)
        .user_agent(concat!("LawyerX/", env!("CARGO_PKG_VERSION")))
        .build()
        .into();
    let built = |_| "The request could not be made (check the base URL and the key).".to_string();
    let result = match &req.body {
        Some(body) => agent.run(b.body(body.as_bytes()).map_err(built)?),
        None => agent.run(b.body(()).map_err(built)?),
    };
    let mut response = result.map_err(|e| redact(&net_error(e), &req.secret))?;
    let status = response.status();
    let body = response.body_mut().with_config().limit(32 << 20).read_to_string().map_err(|e| redact(&net_error(e), &req.secret))?;
    // The body is kept as sent (a result may contain a short dummy key's text); errors built
    // from it are redacted by the caller.
    Ok(Reply { status: status.as_u16(), reason: status.canonical_reason().unwrap_or("").to_string(), body })
}

fn net_error(e: ureq::Error) -> String {
    match e {
        ureq::Error::Timeout(_) => "The request timed out.".into(),
        ureq::Error::Io(ref io) if io.kind() == std::io::ErrorKind::TimedOut => "The request timed out.".into(),
        // These can hold the URL, and Gemini's URL holds the key.
        ureq::Error::BadUri(_) | ureq::Error::Http(_) => "The request could not be made (check the base URL and the key).".into(),
        ureq::Error::HostNotFound => "The server could not be found.".into(),
        ureq::Error::ConnectionFailed => "Could not connect to the server.".into(),
        other => format!("The request failed: {other}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts(p: Provider) -> Options {
        Options {
            provider: p,
            openai_key: "sk-test".into(),
            gemini_key: "gem-key".into(),
            openrouter_key: "or-key".into(),
            ..Default::default()
        }
    }

    fn img() -> Image {
        Image { bytes: vec![1, 2, 3], mime: "image/jpeg" }
    }

    #[test]
    fn provider_names_round_trip() {
        for p in Provider::ALL {
            assert_eq!(Provider::from_name(p.name()), p);
        }
        assert_eq!(Provider::from_name("Nope"), Provider::OpenAI);
        assert_eq!(Provider::OpenAILegacy.label(), "OpenAI (legacy)");
    }

    #[test]
    fn has_api_key_follows_the_provider() {
        let mut o = Options::default();
        assert!(!o.has_api_key());
        o.openai_key = "  ".into();
        assert!(!o.has_api_key());
        o.openai_key = "k".into();
        assert!(o.has_api_key());
        o.provider = Provider::OpenAILegacy;
        assert!(o.has_api_key());
        o.provider = Provider::Gemini;
        assert!(!o.has_api_key());
    }

    #[test]
    fn base64_round_trips() {
        for n in 0..10 {
            let b: Vec<u8> = (0..n).map(|i: u8| i.wrapping_mul(37).wrapping_add(200)).collect();
            assert_eq!(unbase64(&base64(&b)).unwrap(), b);
        }
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(unbase64("TW E=\r\n").unwrap(), b"Ma");
        assert!(unbase64("T").is_none());
        assert!(unbase64("TW=E").is_none());
        assert!(unbase64("TWE*").is_none());
    }

    #[test]
    fn combine_url_like_sharex() {
        assert_eq!(combine_url("https://a.com/", "/v1/models"), "https://a.com/v1/models");
        assert_eq!(combine_url("https://a.com", "v1/models"), "https://a.com/v1/models");
        assert_eq!(combine_url("", "x"), "x");
        assert_eq!(combine_url("x", ""), "x");
        assert_eq!(openai_url("", "/v1/responses"), "https://api.openai.com/v1/responses");
        assert_eq!(openai_url("http://h/v1/responses", "/v1/responses"), "http://h/v1/responses");
        assert_eq!(openai_url("http://h/", "/v1/responses"), "http://h/v1/responses");
    }

    #[test]
    fn openai_request_body() {
        let r = analyze_request(&opts(Provider::OpenAI), &img());
        assert_eq!(r.url, "https://api.openai.com/v1/responses");
        assert!(r.headers.contains(&("Authorization".into(), "Bearer sk-test".into())));
        let v: serde_json::Value = serde_json::from_str(r.body.as_deref().unwrap()).unwrap();
        assert_eq!(v["model"], "gpt-5-mini");
        assert_eq!(v["reasoning"]["effort"], "minimal");
        assert_eq!(v["text"]["verbosity"], "medium");
        assert_eq!(v["store"], false);
        assert_eq!(v["input"][0]["role"], "user");
        assert_eq!(v["input"][0]["content"][0]["type"], "input_text");
        assert_eq!(v["input"][0]["content"][0]["text"], WHAT_IS_IN_THIS_IMAGE);
        assert!(v["input"][0]["content"][0].get("image_url").is_none());
        assert_eq!(v["input"][0]["content"][1]["image_url"], "data:image/jpeg;base64,AQID");
        assert!(r.body.as_deref().unwrap().starts_with(r#"{"model":"gpt-5-mini","reasoning""#));
    }

    #[test]
    fn openai_gpt5_point_models_use_none_for_minimal() {
        let mut o = opts(Provider::OpenAI);
        o.openai_model = "GPT-5.2".into();
        let v: serde_json::Value = serde_json::from_str(analyze_request(&o, &img()).body.as_deref().unwrap()).unwrap();
        assert_eq!(v["reasoning"]["effort"], "none");
        o.openai_reasoning = "high".into();
        let v: serde_json::Value = serde_json::from_str(analyze_request(&o, &img()).body.as_deref().unwrap()).unwrap();
        assert_eq!(v["reasoning"]["effort"], "high");
        o.openai_model = "gpt-5".into();
        o.openai_reasoning = String::new();
        let v: serde_json::Value = serde_json::from_str(analyze_request(&o, &img()).body.as_deref().unwrap()).unwrap();
        assert_eq!(v["reasoning"]["effort"], "minimal");
    }

    #[test]
    fn openai_empty_prompt_falls_back() {
        let mut o = opts(Provider::OpenAILegacy);
        o.input = String::new();
        o.openai_custom_url = "http://localhost:1234/".into();
        let r = analyze_request(&o, &img());
        assert_eq!(r.url, "http://localhost:1234/v1/chat/completions");
        let v: serde_json::Value = serde_json::from_str(r.body.as_deref().unwrap()).unwrap();
        assert_eq!(v["messages"][0]["content"][0]["text"], WHAT_IS_IN_THIS_IMAGE);
        assert_eq!(v["messages"][0]["content"][1]["type"], "image_url");
        assert_eq!(v["messages"][0]["content"][1]["image_url"]["url"], "data:image/jpeg;base64,AQID");
    }

    #[test]
    fn gemini_and_openrouter_requests() {
        let mut o = opts(Provider::Gemini);
        o.input = "Say \"hi\"".into();
        let r = analyze_request(&o, &Image { bytes: vec![1, 2, 3], mime: "image/png" });
        assert_eq!(r.url, "https://generativelanguage.googleapis.com/v1beta/models/gemini-1.5-flash-latest:generateContent?key=gem-key");
        assert_eq!(r.secret, "gem-key");
        let v: serde_json::Value = serde_json::from_str(r.body.as_deref().unwrap()).unwrap();
        assert_eq!(v["contents"][0]["parts"][0]["text"], "Say \"hi\"");
        assert_eq!(v["contents"][0]["parts"][1]["inline_data"]["mime_type"], "image/png");
        assert_eq!(v["contents"][0]["parts"][1]["inline_data"]["data"], "AQID");

        let r = analyze_request(&opts(Provider::OpenRouter), &img());
        assert_eq!(r.url, "https://openrouter.ai/api/v1/chat/completions");
        let v: serde_json::Value = serde_json::from_str(r.body.as_deref().unwrap()).unwrap();
        assert_eq!(v["model"], "google/gemini-flash-1.5");
        assert_eq!(v["max_tokens"], 1024);
        // OpenRouter always says PNG, as ShareX does.
        assert_eq!(v["messages"][0]["content"][1]["image_url"]["url"], "data:image/png;base64,AQID");
    }

    fn reply(status: u16, body: &str) -> Reply {
        Reply { status, reason: if status == 200 { "OK".into() } else { "Unauthorized".into() }, body: body.into() }
    }

    #[test]
    fn parses_openai_replies() {
        let body = r#"{"id":"r","output":[{"id":"rs","type":"reasoning","content":[]},{"id":"m","type":"message","content":[{"type":"output_text","text":"A cat."}]}]}"#;
        assert_eq!(parse_analyze(Provider::OpenAI, &reply(200, body)).unwrap(), "A cat.");
        assert_eq!(parse_analyze(Provider::OpenAI, &reply(200, r#"{"output":[]}"#)).unwrap(), "");
        assert_eq!(
            parse_analyze(Provider::OpenAI, &reply(401, "{}")).unwrap_err(),
            "Response status code does not indicate success: 401 (Unauthorized)."
        );
        let legacy = r#"{"choices":[{"message":{"role":"assistant","content":"A dog."}}]}"#;
        assert_eq!(parse_analyze(Provider::OpenAILegacy, &reply(200, legacy)).unwrap(), "A dog.");
        assert_eq!(parse_analyze(Provider::OpenAILegacy, &reply(200, r#"{"choices":[]}"#)).unwrap(), "");
    }

    #[test]
    fn parses_gemini_and_openrouter_replies() {
        let g = r#"{"candidates":[{"content":{"parts":[{"text":"Hello"}]}}]}"#;
        assert_eq!(parse_analyze(Provider::Gemini, &reply(200, g)).unwrap(), "Hello");
        assert_eq!(parse_analyze(Provider::Gemini, &reply(400, "bad")).unwrap_err(), "Error from Gemini API: bad");
        assert!(parse_analyze(Provider::Gemini, &reply(200, "{}")).is_err());
        assert_eq!(parse_analyze(Provider::Gemini, &reply(200, r#"{"candidates":[{"content":{"parts":[{}]}}]}"#)).unwrap(), "");
        assert_eq!(parse_analyze(Provider::OpenRouter, &reply(200, r#"{"choices":[{"message":{"content":null}}]}"#)).unwrap(), "");
        assert!(!format!("{:?}", opts(Provider::OpenAI)).contains("sk-test"), "Debug leaves keys out");
        let o = r#"{"choices":[{"message":{"content":"Hi"}}]}"#;
        assert_eq!(parse_analyze(Provider::OpenRouter, &reply(200, o)).unwrap(), "Hi");
        assert_eq!(parse_analyze(Provider::OpenRouter, &reply(402, "x")).unwrap_err(), "Error from OpenRouter API: x");
    }

    #[test]
    fn models_requests_need_a_key() {
        let mut o = Options::default();
        assert_eq!(models_request(&o).unwrap_err(), "Missing OpenAI API key.");
        o.provider = Provider::Gemini;
        assert_eq!(models_request(&o).unwrap_err(), "Missing Gemini API key.");
        o.provider = Provider::OpenRouter;
        assert_eq!(models_request(&o).unwrap_err(), "Missing OpenRouter API key.");
        let mut o = opts(Provider::OpenAI);
        o.openai_key = " sk-test ".into();
        o.openai_custom_url = "http://h/".into();
        let r = models_request(&o).unwrap();
        assert!(r.get);
        assert_eq!(r.url, "http://h/v1/models");
        assert_eq!(r.headers[0].1, "Bearer sk-test");
        let mut o = opts(Provider::Gemini);
        o.gemini_key = "a b".into();
        assert_eq!(models_request(&o).unwrap().url, "https://generativelanguage.googleapis.com/v1beta/models?key=a%20b");
    }

    #[test]
    fn connection_results() {
        assert_eq!(connection_result(&reply(200, "{}")), (true, "Connection OK.".into()));
        assert_eq!(connection_result(&reply(401, "")), (false, "Unauthorized".into()));
        let long = "x".repeat(250);
        let (ok, msg) = connection_result(&Reply { status: 500, reason: String::new(), body: long });
        assert!(!ok);
        assert_eq!(msg, format!("500: {}...", "x".repeat(200)));
    }

    #[test]
    fn models_are_sorted_ignoring_case() {
        let body = r#"{"data":[{"id":"gpt-b"},{"id":"GPT-a"},{"id":""},{"id":"dall-e"}]}"#;
        assert_eq!(parse_models(&reply(200, body)).unwrap(), vec!["dall-e", "GPT-a", "gpt-b"]);
        assert!(parse_models(&reply(200, "{}")).is_err());
        assert!(parse_models(&reply(401, "{}")).is_err());
        let m = vec!["a".to_string(), "b".to_string()];
        assert_eq!(model_after_load("b", &m).as_deref(), Some("b"));
        assert_eq!(model_after_load("z", &m).as_deref(), Some("a"));
        assert_eq!(model_after_load("z", &[]), None);
    }

    #[test]
    fn elapsed_and_redact() {
        assert_eq!(elapsed_text(0), "Time: 0 ms");
        assert_eq!(elapsed_text(1234), "Time: 1,234 ms");
        assert_eq!(elapsed_text(1234567), "Time: 1,234,567 ms");
        assert_eq!(redact("key=abcd1234&x", "abcd1234"), "key=***&x");
        assert_eq!(redact("key=a%20bcd", "a bcd"), "key=***");
        assert_eq!(redact("abc", "ab"), "abc");
        assert_eq!(level_label("minimal"), "Minimal");
    }
}
