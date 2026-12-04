//! ShareX's recent tasks (RecentTaskManager, RecentTask): each finished task's file and links,
//! kept in ApplicationConfig.RecentTasks (when "Save recent tasks" is on) for the tray's
//! Recent items menu.

use crate::appsettings::AppDoc;
use serde_json::{json, Value};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RecentTask {
    pub file_path: String,
    pub url: String,
    pub thumbnail_url: String,
    pub deletion_url: String,
    pub shortened_url: String,
    /// "HH:mm:ss" of when it finished.
    pub time: String,
}

fn s(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or("").to_string()
}

impl RecentTask {
    fn of(v: &Value) -> Self {
        let time = s(v, "Time");
        // "2026-12-04T03:12:05.123+01:00" -> "03:12:05".
        let time = time.split('T').nth(1).map(|t| t.chars().take(8).collect()).unwrap_or_default();
        Self { file_path: s(v, "FilePath"), url: s(v, "URL"), thumbnail_url: s(v, "ThumbnailURL"), deletion_url: s(v, "DeletionURL"), shortened_url: s(v, "ShortenedURL"), time }
    }

    /// ToString: the short link, else the link, else the file.
    pub fn text(&self) -> &str {
        [&self.shortened_url, &self.url, &self.file_path].into_iter().find(|x| !x.is_empty()).map(String::as_str).unwrap_or("")
    }

    /// TrayMenuText: "[HH:mm:ss] " and the text cut to 50 characters.
    pub fn tray_text(&self) -> String {
        let t = self.text();
        let cut: String = if t.chars().count() > 50 { t.chars().take(47).collect::<String>() + "..." } else { t.to_string() };
        format!("[{}] {cut}", self.time)
    }

    /// GetRecentTaskIcon.
    pub fn icon(&self) -> &'static str {
        if !self.shortened_url.is_empty() || !self.url.is_empty() {
            return "link";
        }
        let ext = std::path::Path::new(&self.file_path).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        match ext.as_str() {
            "mp4" | "webm" | "mkv" | "avi" | "mov" | "wmv" | "flv" | "m4v" => "file-video",
            "txt" | "log" | "md" | "json" | "xml" | "html" | "htm" | "css" | "js" | "cs" | "ini" => "file-text",
            "png" | "jpg" | "jpeg" | "gif" | "bmp" | "ico" | "tif" | "tiff" | "webp" => "file-image",
            _ => "file",
        }
    }

    /// RecentTask.Open's target: the short link, the link, or the file.
    pub fn open_target(&self) -> &str {
        self.text()
    }
}

/// The kept recent tasks, oldest first.
pub fn list(app: &AppDoc) -> Vec<RecentTask> {
    app.get("RecentTasks").and_then(Value::as_array).map(|a| a.iter().map(RecentTask::of).collect()).unwrap_or_default()
}

/// RecentTaskManager.Add: a finished task, keeping at most RecentTasksMaxCount; true if kept.
/// A task already listed with the same file gets its links added instead (the upload of a
/// capture finishes after its save).
pub fn add(app: &mut AppDoc, file_path: Option<&str>, url: Option<&str>) -> bool {
    if !app.bool("RecentTasksSave") {
        if app.get("RecentTasks").is_some_and(|v| !v.is_null()) {
            app.set("RecentTasks", Value::Null);
        }
        return false;
    }
    let (file, url) = (file_path.unwrap_or(""), url.unwrap_or(""));
    if file.is_empty() && url.is_empty() {
        return false;
    }
    let mut items: Vec<Value> = app.get("RecentTasks").and_then(Value::as_array).cloned().unwrap_or_default();
    if let Some(last) = items.last_mut().filter(|l| !file.is_empty() && s(l, "FilePath") == file && s(l, "URL").is_empty()) {
        last["URL"] = Value::from(url);
    } else {
        let now = crate::clock::Local::now().rfc3339_millis();
        items.push(json!({ "FilePath": file, "URL": url, "ThumbnailURL": null, "DeletionURL": null, "ShortenedURL": null, "Time": now }));
    }
    let max = app.num("RecentTasksMaxCount").max(1.0) as usize;
    if items.len() > max {
        items.drain(..items.len() - max);
    }
    app.set("RecentTasks", Value::Array(items));
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc() -> AppDoc {
        let mut d = AppDoc::default();
        d.set("RecentTasksSave", true);
        d.set("RecentTasksMaxCount", 2);
        d
    }

    #[test]
    fn tasks_are_kept_up_to_the_limit_and_an_upload_joins_its_save() {
        let mut d = doc();
        assert!(add(&mut d, Some(r"C:\a.png"), None));
        assert!(add(&mut d, Some(r"C:\a.png"), Some("https://x/a")));
        assert_eq!(list(&d).len(), 1);
        assert_eq!(list(&d)[0].text(), "https://x/a");
        assert_eq!(list(&d)[0].icon(), "link");
        add(&mut d, Some(r"C:\b.mp4"), None);
        add(&mut d, None, Some("https://x/c"));
        let l = list(&d);
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].icon(), "file-video");
        assert!(l[1].tray_text().starts_with('[') && l[1].tray_text().ends_with("] https://x/c"));
    }

    #[test]
    fn nothing_is_kept_when_saving_is_off() {
        let mut d = doc();
        add(&mut d, Some("a"), None);
        d.set("RecentTasksSave", false);
        assert!(!add(&mut d, Some("b"), None));
        assert!(list(&d).is_empty());
    }

    #[test]
    fn long_text_is_cut_to_fifty() {
        let t = RecentTask { url: "x".repeat(80), time: "01:02:03".into(), ..Default::default() };
        assert_eq!(t.tray_text().len(), "[01:02:03] ".len() + 50);
    }
}
