//! ShareX's variable menus (CodeMenuEntryFilename, and the clipboard format editor's
//! "Upload result" tokens): the right-click menu that inserts a variable into a text box.

use crate::menus::Entry;

/// CodeMenuEntryFilename: (name, description, category). `%` + name is the variable.
pub const FILENAME: [(&str, &str, &str); 37] = [
    ("t", "Title of window", "Window"),
    ("pn", "Process name of window", "Window"),
    ("y", "Year", "Date and time"),
    ("yy", "Year (2 digits)", "Date and time"),
    ("mo", "Month", "Date and time"),
    ("mon", "Month name (Local language)", "Date and time"),
    ("mon2", "Month name (English)", "Date and time"),
    ("w", "Week name (Local language)", "Date and time"),
    ("w2", "Week name (English)", "Date and time"),
    ("wy", "Week of year", "Date and time"),
    ("d", "Day", "Date and time"),
    ("h", "Hour", "Date and time"),
    ("mi", "Minute", "Date and time"),
    ("s", "Second", "Date and time"),
    ("ms", "Millisecond", "Date and time"),
    ("pm", "AM/PM", "Date and time"),
    ("unix", "Unix timestamp", "Date and time"),
    ("i", "Auto increment number (0 pad left using {n})", "Incremental"),
    ("ia", "Auto increment alphanumeric case-insensitive (0 pad left using {n})", "Incremental"),
    ("iAa", "Auto increment alphanumeric case-sensitive (0 pad left using {n})", "Incremental"),
    ("ib", "Auto increment by base {n} using alphanumeric (1 < n < 63)", "Incremental"),
    ("ix", "Auto increment hexadecimal (0 pad left using {n})", "Incremental"),
    ("rn", "Random number 0 to 9 (Repeat using {n})", "Random"),
    ("ra", "Random alphanumeric char (Repeat using {n})", "Random"),
    ("rna", "Random non ambiguous alphanumeric char (Repeat using {n})", "Random"),
    ("rx", "Random hexadecimal char (Repeat using {n})", "Random"),
    ("guid", "Random GUID", "Random"),
    ("radjective", "Random adjective", "Random"),
    ("ranimal", "Random animal", "Random"),
    ("remoji", "Random emoji (Repeat using {n})", "Random"),
    ("rf", "Random line from a file (Use {filepath} to determine the file)", "Random"),
    ("width", "Image width", "Image"),
    ("height", "Image height", "Image"),
    ("un", "User name", "Computer"),
    ("uln", "User login name", "Computer"),
    ("cn", "Computer name", "Computer"),
    ("n", "New line", ""),
];

/// ApplicationSettingsWindow.ClipboardResultTokens.
pub const CLIPBOARD_RESULT: [&str; 13] = [
    "$result", "$url", "$shorturl", "$thumbnailurl", "$deletionurl", "$filepath", "$filename", "$filenamenoext", "$thumbnailfilename", "$thumbnailfilenamenoext", "$folderpath", "$foldername", "$uploadtime",
];

/// A variable menu: the entries, and the text each action inserts (action = index).
pub struct VarMenu {
    pub entries: Vec<Entry>,
    pub tokens: Vec<String>,
}

impl VarMenu {
    fn add(&mut self, token: String) -> Entry {
        self.tokens.push(token.clone());
        Entry::plain(token, (self.tokens.len() - 1) as u32)
    }

    /// The filename entries, grouped by category in ShareX's order (no category: at the top
    /// level), leaving out `skip`.
    fn filename(&mut self, skip: &[&str]) -> Vec<Entry> {
        let mut out: Vec<Entry> = Vec::new();
        let mut groups: Vec<(&str, Vec<Entry>)> = Vec::new();
        for (name, _, cat) in FILENAME.iter().filter(|(n, ..)| !skip.contains(n)) {
            let e = self.add(format!("%{name}"));
            if cat.is_empty() {
                out.push(Entry::Sep);
                out.push(e);
            } else if let Some(g) = groups.iter_mut().find(|g| g.0 == *cat) {
                g.1.push(e);
            } else {
                groups.push((cat, vec![e]));
            }
        }
        let mut subs: Vec<Entry> = groups.into_iter().map(|(cat, entries)| Entry::Sub { icon: None, label: cat.to_string(), entries }).collect();
        subs.extend(out.into_iter().skip_while(|e| matches!(e, Entry::Sep)));
        subs
    }

    /// AttachClipboardFormatMenu: "Upload result" first, then the filename variables.
    pub fn clipboard() -> Self {
        let mut m = VarMenu { entries: Vec::new(), tokens: Vec::new() };
        let result: Vec<Entry> = CLIPBOARD_RESULT.iter().map(|t| m.add(t.to_string())).collect();
        let mut entries = vec![Entry::Sub { icon: None, label: "Upload result".into(), entries: result }];
        entries.extend(m.filename(&[]));
        m.entries = entries;
        m
    }
}

/// Puts `token` in place of the selected chars `start..end` of `text`; returns the caret (a
/// char index) after it.
pub fn insert(text: &mut String, start: usize, end: usize, token: &str) -> usize {
    let len = text.chars().count();
    let (s, e) = (start.min(len), end.min(len).max(start.min(len)));
    let byte = |i: usize| text.char_indices().nth(i).map(|(b, _)| b).unwrap_or(text.len());
    let (bs, be) = (byte(s), byte(e));
    text.replace_range(bs..be, token);
    s + token.chars().count()
}

/// ApplicationSettingsWindow's ClipboardFormatSupportedVariablesText.
pub fn clipboard_supported_text() -> String {
    format!("Supported variables: {} and other variables such as {} etc.", CLIPBOARD_RESULT.join(", "), "%y, %mo, %d")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clipboard_menu_has_upload_results_then_filename_groups() {
        let m = VarMenu::clipboard();
        let labels: Vec<String> = m.entries.iter().map(|e| match e {
            Entry::Sub { label, .. } => label.clone(),
            Entry::Item { label, .. } => label.clone(),
            Entry::Sep => "-".into(),
        }).collect();
        assert_eq!(labels, ["Upload result", "Window", "Date and time", "Incremental", "Random", "Image", "Computer", "%n"]);
        assert_eq!(m.tokens.len(), 13 + 37);
        assert_eq!(m.tokens[0], "$result");
        assert_eq!(m.tokens.last().unwrap(), "%n");
    }

    #[test]
    fn a_token_replaces_the_selection() {
        let mut t = "aé|b".to_string();
        assert_eq!(insert(&mut t, 2, 3, "$url"), 6);
        assert_eq!(t, "aé$urlb");
        assert_eq!(insert(&mut t, 99, 99, "%y"), 9);
        assert_eq!(t, "aé$urlb%y");
    }
}
