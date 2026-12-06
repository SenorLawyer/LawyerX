//! Capture history: one row per capture in a single SQLite file, searchable by the text inside
//! the capture (OCR), the window title, the application, the file name and tags.
//!
//! Search uses an FTS5 index kept in sync by triggers, so every write is one atomic statement and
//! the index can never drift from the rows. Results are always newest first: people look for
//! "that screenshot from yesterday", and relevance ranking would shuffle a timeline they remember.

use rusqlite::types::Value;
use rusqlite::{params, params_from_iter, Connection, OptionalExtension, Row, TransactionBehavior};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::Path;
use std::time::Duration;

/// Bumped whenever a migration step is appended to `MIGRATIONS`.
const SCHEMA_VERSION: i64 = MIGRATIONS.len() as i64;

/// "LXH1". Lets `open` refuse a SQLite file that belongs to some other program instead of adding
/// tables to it.
const APPLICATION_ID: i64 = 0x4C58_4831;

/// User input is free text; capping it keeps a pasted log file from becoming a query with
/// thousands of terms.
pub const MAX_QUERY_TERMS: usize = 16;
pub const MAX_TERM_CHARS: usize = 64;

/// Each step runs once, in order, inside the same transaction that records its version. Steps are
/// only ever appended so older databases upgrade and newer ones are refused by `open`.
const MIGRATIONS: &[&str] = &[r#"
CREATE TABLE entries (
    id         INTEGER PRIMARY KEY,
    created_ms INTEGER NOT NULL,
    kind       INTEGER NOT NULL,
    path       TEXT,
    name       TEXT NOT NULL DEFAULT '',
    width      INTEGER NOT NULL,
    height     INTEGER NOT NULL,
    bytes      INTEGER NOT NULL,
    app        TEXT NOT NULL,
    title      TEXT NOT NULL,
    text       TEXT NOT NULL DEFAULT '',
    url        TEXT,
    tags       TEXT NOT NULL DEFAULT '',
    pinned     INTEGER NOT NULL DEFAULT 0
);
-- Both indexes are walked newest first by `search`. `kind` rides along so a kind filter is
-- decided from the index; otherwise a rare kind fetches thousands of large OCR rows (~20 ms).
CREATE INDEX entries_created ON entries(created_ms, id, kind);
CREATE INDEX entries_app ON entries(app, created_ms, id, kind);

-- Blobs live apart so listing and searching entries never pages thumbnail data in.
CREATE TABLE thumbnails (
    id  INTEGER PRIMARY KEY REFERENCES entries(id) ON DELETE CASCADE,
    png BLOB NOT NULL
);

-- External content: the text is stored once, in entries. `name` is the file name only, so a
-- search for "pictures" does not match every capture saved under the Pictures folder.
-- Prefix indexes make the first keystrokes of search-as-you-type cheap: without them "ka*"
-- merges every distinct token starting with ka (22 ms at 20k entries, 3.5 ms with).
CREATE VIRTUAL TABLE entries_fts USING fts5(
    app, title, name, text, tags,
    content = 'entries', content_rowid = 'id',
    tokenize = 'unicode61 remove_diacritics 2',
    prefix = '1 2 3 4'
);

CREATE TRIGGER entries_ai AFTER INSERT ON entries BEGIN
    INSERT INTO entries_fts(rowid, app, title, name, text, tags)
    VALUES (new.id, new.app, new.title, new.name, new.text, new.tags);
END;
CREATE TRIGGER entries_ad AFTER DELETE ON entries BEGIN
    INSERT INTO entries_fts(entries_fts, rowid, app, title, name, text, tags)
    VALUES ('delete', old.id, old.app, old.title, old.name, old.text, old.tags);
END;
-- Pinning or uploading does not touch indexed columns, so it skips the reindex.
CREATE TRIGGER entries_au AFTER UPDATE OF app, title, name, text, tags ON entries BEGIN
    INSERT INTO entries_fts(entries_fts, rowid, app, title, name, text, tags)
    VALUES ('delete', old.id, old.app, old.title, old.name, old.text, old.tags);
    INSERT INTO entries_fts(rowid, app, title, name, text, tags)
    VALUES (new.id, new.app, new.title, new.name, new.text, new.tags);
END;
"#];

const COLS: &str = "e.id, e.created_ms, e.kind, e.path, e.width, e.height, e.bytes, e.app, \
                    e.title, e.text, e.url, e.tags, e.pinned";

#[derive(Debug)]
pub enum HistoryError {
    Sqlite(rusqlite::Error),
    /// The file was written by a newer LawyerX. It is left untouched.
    TooNew {
        found: i64,
        supported: i64,
    },
    /// The file is a SQLite database that belongs to another program.
    NotHistory {
        application_id: i64,
    },
    /// No entry has this id.
    NotFound(i64),
}

impl fmt::Display for HistoryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HistoryError::Sqlite(e) => write!(f, "history database error: {e}"),
            HistoryError::TooNew { found, supported } => write!(
                f,
                "history database has schema version {found}, this build supports up to \
                 {supported}; it was written by a newer LawyerX and was not modified"
            ),
            HistoryError::NotHistory { application_id } => write!(
                f,
                "file is not a LawyerX history database (application id {application_id:#x})"
            ),
            HistoryError::NotFound(id) => write!(f, "history entry {id} does not exist"),
        }
    }
}

impl std::error::Error for HistoryError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            HistoryError::Sqlite(e) => Some(e),
            _ => None,
        }
    }
}

impl From<rusqlite::Error> for HistoryError {
    fn from(e: rusqlite::Error) -> Self {
        HistoryError::Sqlite(e)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MediaKind {
    Image,
    Video,
    Gif,
}

impl MediaKind {
    /// Stored codes are part of the file format; never renumber.
    fn code(self) -> i64 {
        match self {
            MediaKind::Image => 0,
            MediaKind::Video => 1,
            MediaKind::Gif => 2,
        }
    }

    fn from_code(code: i64) -> Option<Self> {
        match code {
            0 => Some(MediaKind::Image),
            1 => Some(MediaKind::Video),
            2 => Some(MediaKind::Gif),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct NewEntry {
    pub created_ms: i64,
    pub kind: MediaKind,
    pub path: Option<String>,
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
    pub app: String,
    pub title: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub id: i64,
    pub created_ms: i64,
    pub kind: MediaKind,
    pub path: Option<String>,
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
    pub app: String,
    pub title: String,
    pub text: String,
    pub url: Option<String>,
    pub tags: Vec<String>,
    pub pinned: bool,
}

/// `since_ms` is inclusive and `until_ms` exclusive, so consecutive day ranges never overlap.
/// `limit == 0` means no limit.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Query {
    pub text: String,
    pub app: Option<String>,
    pub kind: Option<MediaKind>,
    pub since_ms: Option<i64>,
    pub until_ms: Option<i64>,
    pub limit: u32,
    pub offset: u32,
}

/// The capture history. Meant to live on one worker thread: it is `Send` but not `Sync`.
pub struct History {
    conn: Connection,
}

impl History {
    pub fn open(path: &Path) -> Result<Self, HistoryError> {
        Self::setup(Connection::open(path)?)
    }

    /// A consistent copy of the whole database at `path` (for a backup), made while it stays
    /// open. An existing file there is replaced.
    pub fn copy_to(&self, path: &Path) -> Result<(), HistoryError> {
        let _ = std::fs::remove_file(path);
        self.conn.execute("VACUUM INTO ?1", [path.to_string_lossy()])?;
        Ok(())
    }

    pub fn open_in_memory() -> Result<Self, HistoryError> {
        Self::setup(Connection::open_in_memory()?)
    }

    fn setup(mut conn: Connection) -> Result<Self, HistoryError> {
        // A second LawyerX process (the command messenger, or a crash-restarted instance) may
        // hold the file briefly; waiting beats failing a capture.
        conn.busy_timeout(Duration::from_secs(5))?;

        // Checked before any pragma that writes, so a newer file is never touched.
        check_compatible(&conn)?;

        // In-memory databases answer "memory" here, which is fine.
        let _mode: String = conn.query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))?;
        conn.execute_batch("PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = ON;")?;
        // Every filter combination of `search` and `count` is its own cached statement.
        conn.set_prepared_statement_cache_capacity(96);

        migrate(&mut conn)?;
        Ok(History { conn })
    }

    pub fn insert(&self, e: &NewEntry) -> Result<i64, HistoryError> {
        let mut st = self.conn.prepare_cached(
            "INSERT INTO entries (created_ms, kind, path, name, width, height, bytes, app, title)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        )?;
        st.execute(params![
            e.created_ms,
            e.kind.code(),
            e.path,
            file_name(e.path.as_deref()),
            e.width,
            e.height,
            to_i64(e.bytes),
            e.app,
            e.title,
        ])?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Adds many entries in one transaction (tens of thousands in about a second), each with
    /// an optional link, skipping any whose file is already listed. Returns how many were
    /// added. For importing another program's history.
    pub fn import(&self, items: &[(NewEntry, Option<String>)]) -> Result<usize, HistoryError> {
        let tx = self.conn.unchecked_transaction()?;
        let mut known: std::collections::HashSet<String> = std::collections::HashSet::new();
        {
            let mut st = tx.prepare("SELECT path FROM entries WHERE path IS NOT NULL")?;
            for p in st.query_map([], |r| r.get::<_, String>(0))?.flatten() {
                known.insert(p.to_ascii_lowercase());
            }
        }
        let mut added = 0;
        for (e, url) in items {
            if let Some(p) = &e.path {
                if !known.insert(p.to_ascii_lowercase()) {
                    continue;
                }
            }
            let id = self.insert(e)?;
            if url.is_some() {
                self.set_url(id, url.as_deref())?;
            }
            added += 1;
        }
        tx.commit()?;
        Ok(added)
    }

    pub fn get(&self, id: i64) -> Result<Option<Entry>, HistoryError> {
        let mut st = self
            .conn
            .prepare_cached(&format!("SELECT {COLS} FROM entries e WHERE e.id = ?1"))?;
        Ok(st.query_row([id], entry_from_row).optional()?)
    }

    pub fn set_text(&self, id: i64, text: &str) -> Result<(), HistoryError> {
        self.update(
            id,
            "UPDATE entries SET text = ?2 WHERE id = ?1",
            params![id, text],
        )
    }

    pub fn set_path(&self, id: i64, path: Option<&str>, bytes: u64) -> Result<(), HistoryError> {
        self.update(
            id,
            "UPDATE entries SET path = ?2, name = ?3, bytes = ?4 WHERE id = ?1",
            params![id, path, file_name(path), to_i64(bytes)],
        )
    }

    pub fn set_url(&self, id: i64, url: Option<&str>) -> Result<(), HistoryError> {
        self.update(
            id,
            "UPDATE entries SET url = ?2 WHERE id = ?1",
            params![id, url],
        )
    }

    /// Tags are trimmed, emptied ones dropped and duplicates removed (first spelling wins,
    /// compared case-insensitively). Newlines inside a tag become spaces because the stored form
    /// is newline-separated.
    pub fn set_tags(&self, id: i64, tags: &[String]) -> Result<(), HistoryError> {
        let joined = normalize_tags(tags).join("\n");
        self.update(
            id,
            "UPDATE entries SET tags = ?2 WHERE id = ?1",
            params![id, joined],
        )
    }

    #[cfg(test)]
    pub fn set_pinned(&self, id: i64, pinned: bool) -> Result<(), HistoryError> {
        self.update(
            id,
            "UPDATE entries SET pinned = ?2 WHERE id = ?1",
            params![id, pinned],
        )
    }

    /// Removes the row, its search index entry and its thumbnail. The capture file on disk is the
    /// caller's to delete. Deleting a missing id is not an error, so retries are harmless.
    pub fn delete(&self, id: i64) -> Result<(), HistoryError> {
        let mut st = self
            .conn
            .prepare_cached("DELETE FROM entries WHERE id = ?1")?;
        st.execute([id])?;
        Ok(())
    }

    /// Newest first; pinned entries keep their place in time. Words in `q.text` are ANDed and
    /// each matches as a case- and accent-insensitive prefix in the app, title, file name, OCR
    /// text or tags. Text with no letters or digits in it searches nothing and behaves like an
    /// empty query.
    pub fn search(&self, q: &Query) -> Result<Vec<Entry>, HistoryError> {
        let (filter, mut values) = filter_clause(q);
        let sql = format!(
            "SELECT {COLS} FROM entries e{filter} ORDER BY e.created_ms DESC, e.id DESC \
             LIMIT ? OFFSET ?"
        );
        values.push(Value::Integer(if q.limit == 0 {
            -1
        } else {
            q.limit as i64
        }));
        values.push(Value::Integer(q.offset as i64));
        let mut st = self.conn.prepare_cached(&sql)?;
        let rows = st.query_map(params_from_iter(values), entry_from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Number of entries `search` would return without `limit` and `offset`.
    pub fn count(&self, q: &Query) -> Result<u64, HistoryError> {
        let (filter, values) = filter_clause(q);
        let sql = format!("SELECT COUNT(*) FROM entries e{filter}");
        let mut st = self.conn.prepare_cached(&sql)?;
        let n: i64 = st.query_row(params_from_iter(values), |r| r.get(0))?;
        Ok(n.max(0) as u64)
    }

    /// Distinct non-empty app names with their capture counts, most used first.
    pub fn apps(&self) -> Result<Vec<(String, u64)>, HistoryError> {
        let mut st = self.conn.prepare_cached(
            "SELECT app, COUNT(*) AS n FROM entries WHERE app <> ''
             GROUP BY app ORDER BY n DESC, app ASC",
        )?;
        let rows = st.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?.max(0) as u64))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn set_thumbnail(&self, id: i64, png: &[u8]) -> Result<(), HistoryError> {
        // The EXISTS guard turns a missing entry into NotFound instead of a foreign-key error.
        let mut st = self.conn.prepare_cached(
            "INSERT INTO thumbnails (id, png)
             SELECT ?1, ?2 WHERE EXISTS (SELECT 1 FROM entries WHERE id = ?1)
             ON CONFLICT(id) DO UPDATE SET png = excluded.png",
        )?;
        if st.execute(params![id, png])? == 0 {
            return Err(HistoryError::NotFound(id));
        }
        Ok(())
    }

    pub fn thumbnail(&self, id: i64) -> Result<Option<Vec<u8>>, HistoryError> {
        let mut st = self
            .conn
            .prepare_cached("SELECT png FROM thumbnails WHERE id = ?1")?;
        Ok(st.query_row([id], |r| r.get(0)).optional()?)
    }

    /// Keeps the newest `keep_newest` unpinned entries plus every pinned one, removes the rest in
    /// one transaction and returns what was removed so the caller can delete the files.
    pub fn prune(&self, keep_newest: u64) -> Result<Vec<Entry>, HistoryError> {
        let tx = self.conn.unchecked_transaction()?;
        let victims: Vec<Entry> = {
            let mut st = tx.prepare_cached(&format!(
                "SELECT {COLS} FROM entries e WHERE e.pinned = 0
                 ORDER BY e.created_ms DESC, e.id DESC LIMIT -1 OFFSET ?1"
            ))?;
            let rows = st.query_map([to_i64(keep_newest)], entry_from_row)?;
            rows.collect::<Result<_, _>>()?
        };
        {
            let mut del = tx.prepare_cached("DELETE FROM entries WHERE id = ?1")?;
            for v in &victims {
                del.execute([v.id])?;
            }
        }
        tx.commit()?;
        Ok(victims)
    }

    fn update(&self, id: i64, sql: &str, p: impl rusqlite::Params) -> Result<(), HistoryError> {
        let mut st = self.conn.prepare_cached(sql)?;
        if st.execute(p)? == 0 {
            return Err(HistoryError::NotFound(id));
        }
        Ok(())
    }
}

fn check_compatible(conn: &Connection) -> Result<(), HistoryError> {
    let app_id: i64 = conn.query_row("PRAGMA application_id", [], |r| r.get(0))?;
    if app_id != 0 && app_id != APPLICATION_ID {
        return Err(HistoryError::NotHistory {
            application_id: app_id,
        });
    }
    let found: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if found > SCHEMA_VERSION {
        return Err(HistoryError::TooNew {
            found,
            supported: SCHEMA_VERSION,
        });
    }
    Ok(())
}

fn migrate(conn: &mut Connection) -> Result<(), HistoryError> {
    // IMMEDIATE takes the write lock up front, so two processes opening the same old file cannot
    // both run a step; the version is re-read under the lock.
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    check_compatible(&tx)?;
    let mut version: i64 = tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version >= SCHEMA_VERSION {
        return Ok(());
    }
    if version == 0 {
        tx.execute_batch(&format!("PRAGMA application_id = {APPLICATION_ID}"))?;
    }
    while version < SCHEMA_VERSION {
        tx.execute_batch(MIGRATIONS[version as usize])?;
        version += 1;
        tx.execute_batch(&format!("PRAGMA user_version = {version}"))?;
    }
    tx.commit()?;
    Ok(())
}

/// Builds the text after `FROM entries e` shared by `search` and `count`, so both paths (with and
/// without full-text terms) apply identical filters.
fn filter_clause(q: &Query) -> (String, Vec<Value>) {
    let mut conds: Vec<&str> = Vec::new();
    let mut values = Vec::new();
    let mut index_hint = "";
    if let Some(m) = fts_match(&q.text) {
        conds.push("e.id IN (SELECT rowid FROM entries_fts WHERE entries_fts MATCH ?)");
        values.push(Value::Text(m));
        // Left alone, SQLite fetches every matching row by id to sort it, which reads the large
        // OCR rows: ~15-25 ms for 4,000 matches out of 20,000. Walking a small index that is
        // already in created_ms order and probing the match set (built once) touches only index
        // pages and stops after `limit` hits. With an app filter, (app, created_ms) is that
        // index and also skips other apps' rows.
        index_hint = if q.app.is_some() {
            " INDEXED BY entries_app"
        } else {
            " INDEXED BY entries_created"
        };
    }
    if let Some(app) = &q.app {
        conds.push("e.app = ?");
        values.push(Value::Text(app.clone()));
    }
    if let Some(kind) = q.kind {
        conds.push("e.kind = ?");
        values.push(Value::Integer(kind.code()));
    }
    if let Some(since) = q.since_ms {
        conds.push("e.created_ms >= ?");
        values.push(Value::Integer(since));
    }
    if let Some(until) = q.until_ms {
        conds.push("e.created_ms < ?");
        values.push(Value::Integer(until));
    }
    if conds.is_empty() {
        (String::new(), values)
    } else {
        (
            format!("{index_hint} WHERE {}", conds.join(" AND ")),
            values,
        )
    }
}

/// Turns free user input into an FTS5 expression that cannot be a syntax error: the input is cut
/// into runs of letters and digits, and each run becomes a quoted prefix term (`"err"*`).
/// Quoting means FTS5 operators typed by the user (`AND`, `NEAR`, `-`, `:`, `^`) are plain words,
/// and since the runs contain no quote characters, nothing needs escaping. Adjacent terms are
/// ANDed by FTS5. Returns None when nothing searchable is left.
fn fts_match(text: &str) -> Option<String> {
    let mut out = String::new();
    let mut terms = 0;
    let runs = text
        .split(|c: char| !is_word_char(c))
        .filter(|t| t.chars().any(char::is_alphanumeric));
    for run in runs {
        if terms == MAX_QUERY_TERMS {
            break;
        }
        if terms > 0 {
            out.push(' ');
        }
        out.push('"');
        out.extend(run.chars().take(MAX_TERM_CHARS));
        out.push_str("\"*");
        terms += 1;
    }
    (terms > 0).then_some(out)
}

/// Combining diacritics count as part of a word so decomposed input ("e" + U+0301) stays one
/// term; the tokenizer then strips the accent the same way it did when indexing.
fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || ('\u{0300}'..='\u{036F}').contains(&c)
}

/// Last path segment, splitting on both separators because lx-core does not know which OS wrote
/// the path.
fn file_name(path: Option<&str>) -> String {
    path.and_then(|p| p.rsplit(['/', '\\']).next())
        .unwrap_or("")
        .to_string()
}

fn normalize_tags(tags: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for t in tags {
        let t = t.replace(['\n', '\r'], " ");
        let t = t.trim();
        if t.is_empty() || out.iter().any(|o| o.to_lowercase() == t.to_lowercase()) {
            continue;
        }
        out.push(t.to_string());
    }
    out
}

fn to_i64(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

fn entry_from_row(r: &Row) -> rusqlite::Result<Entry> {
    let kind_code: i64 = r.get(2)?;
    let kind = MediaKind::from_code(kind_code)
        .ok_or(rusqlite::Error::IntegralValueOutOfRange(2, kind_code))?;
    let tags: String = r.get(11)?;
    Ok(Entry {
        id: r.get(0)?,
        created_ms: r.get(1)?,
        kind,
        path: r.get(3)?,
        width: r.get(4)?,
        height: r.get(5)?,
        bytes: r.get::<_, i64>(6)?.max(0) as u64,
        app: r.get(7)?,
        title: r.get(8)?,
        text: r.get(9)?,
        url: r.get(10)?,
        tags: if tags.is_empty() {
            Vec::new()
        } else {
            tags.split('\n').map(str::to_string).collect()
        },
        pinned: r.get(12)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::Instant;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            static N: AtomicU32 = AtomicU32::new(0);
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let dir = std::env::temp_dir().join(format!(
                "lx-history-test-{}-{nanos}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&dir).unwrap();
            TempDir(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn entry(created_ms: i64, app: &str, title: &str) -> NewEntry {
        NewEntry {
            created_ms,
            kind: MediaKind::Image,
            path: None,
            width: 800,
            height: 600,
            bytes: 0,
            app: app.into(),
            title: title.into(),
        }
    }

    fn ids(h: &History, text: &str) -> Vec<i64> {
        let q = Query {
            text: text.into(),
            ..Default::default()
        };
        h.search(&q).unwrap().into_iter().map(|e| e.id).collect()
    }

    #[test]
    fn history_fts5_is_compiled_in() {
        let conn = Connection::open_in_memory().unwrap();
        let used: i64 = conn
            .query_row("SELECT sqlite_compileoption_used('ENABLE_FTS5')", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(used, 1, "bundled SQLite was built without FTS5");
        conn.execute_batch("CREATE VIRTUAL TABLE t USING fts5(x)")
            .unwrap();
    }

    #[test]
    fn a_copy_of_an_open_history_opens_with_the_same_entries() {
        let dir = TempDir::new();
        let h = History::open(&dir.0.join("history.db")).unwrap();
        h.insert(&entry(1, "a.exe", "first")).unwrap();
        h.insert(&entry(2, "b.exe", "second")).unwrap();
        let copy = dir.0.join("copy.db");
        std::fs::write(&copy, b"old").unwrap();
        h.copy_to(&copy).unwrap();
        let c = History::open(&copy).unwrap();
        assert_eq!(c.count(&Query::default()).unwrap(), 2);
        assert_eq!(ids(&c, "second").len(), 1);
    }

    #[test]
    fn history_is_send() {
        fn assert_send<T: Send>() {}
        assert_send::<History>();
    }

    #[test]
    fn history_insert_get_round_trip() {
        let h = History::open_in_memory().unwrap();
        let new = NewEntry {
            created_ms: 1_700_000_000_123,
            kind: MediaKind::Gif,
            path: Some("C:\\Users\\me\\Pictures\\LawyerX\\2026-12\\shot.gif".into()),
            width: 1920,
            height: 1080,
            bytes: 123_456,
            app: "chrome.exe".into(),
            title: "Inbox - Mail".into(),
        };
        let id = h.insert(&new).unwrap();
        let e = h.get(id).unwrap().unwrap();
        assert_eq!(
            e,
            Entry {
                id,
                created_ms: new.created_ms,
                kind: new.kind,
                path: new.path.clone(),
                width: 1920,
                height: 1080,
                bytes: 123_456,
                app: new.app.clone(),
                title: new.title.clone(),
                text: String::new(),
                url: None,
                tags: vec![],
                pinned: false,
            }
        );
        assert_eq!(h.get(id + 1).unwrap(), None);
    }

    #[test]
    fn history_setters() {
        let h = History::open_in_memory().unwrap();
        let id = h.insert(&entry(1, "a.exe", "t")).unwrap();

        h.set_text(id, "hello world").unwrap();
        h.set_path(id, Some("/home/x/capture.png"), 42).unwrap();
        h.set_url(id, Some("https://example.com/i/1")).unwrap();
        h.set_tags(
            id,
            &[
                " bug ".into(),
                "".into(),
                "Bug".into(),
                "two\nlines".into(),
                "release 1.2".into(),
            ],
        )
        .unwrap();
        h.set_pinned(id, true).unwrap();

        let e = h.get(id).unwrap().unwrap();
        assert_eq!(e.text, "hello world");
        assert_eq!(e.path.as_deref(), Some("/home/x/capture.png"));
        assert_eq!(e.bytes, 42);
        assert_eq!(e.url.as_deref(), Some("https://example.com/i/1"));
        assert_eq!(e.tags, vec!["bug", "two lines", "release 1.2"]);
        assert!(e.pinned);

        h.set_path(id, None, 0).unwrap();
        h.set_url(id, None).unwrap();
        h.set_tags(id, &[]).unwrap();
        h.set_pinned(id, false).unwrap();
        let e = h.get(id).unwrap().unwrap();
        assert_eq!(
            (e.path, e.bytes, e.url, e.tags, e.pinned),
            (None, 0, None, vec![], false)
        );
        assert_eq!(
            ids(&h, "capture"),
            Vec::<i64>::new(),
            "old file name left in index"
        );

        let missing = id + 100;
        assert!(matches!(h.set_text(missing, "x"), Err(HistoryError::NotFound(m)) if m == missing));
        assert!(matches!(
            h.set_path(missing, None, 0),
            Err(HistoryError::NotFound(_))
        ));
        assert!(matches!(
            h.set_url(missing, None),
            Err(HistoryError::NotFound(_))
        ));
        assert!(matches!(
            h.set_tags(missing, &[]),
            Err(HistoryError::NotFound(_))
        ));
        assert!(matches!(
            h.set_pinned(missing, true),
            Err(HistoryError::NotFound(_))
        ));
    }

    #[test]
    fn history_search_each_field() {
        let h = History::open_in_memory().unwrap();
        let ocr = h.insert(&entry(1, "code.exe", "main.rs")).unwrap();
        h.set_text(ocr, "Error: connection refused (os error 10061)")
            .unwrap();
        let title = h
            .insert(&entry(2, "notepad.exe", "Quarterly budget.txt"))
            .unwrap();
        let app = h.insert(&entry(3, "chrome.exe", "New Tab")).unwrap();
        let file = h.insert(&entry(4, "x.exe", "y")).unwrap();
        h.set_path(file, Some("C:\\Users\\me\\Pictures\\invoice_march.png"), 10)
            .unwrap();
        let tag = h.insert(&entry(5, "x.exe", "y")).unwrap();
        h.set_tags(tag, &["receipts".into()]).unwrap();

        assert_eq!(ids(&h, "refused"), vec![ocr]);
        assert_eq!(ids(&h, "quarterly"), vec![title]);
        assert_eq!(ids(&h, "chrome"), vec![app]);
        assert_eq!(ids(&h, "invoice"), vec![file]);
        assert_eq!(ids(&h, "march"), vec![file]);
        assert_eq!(ids(&h, "receipts"), vec![tag]);
        // Only the file name is indexed, not the folders above it.
        assert_eq!(ids(&h, "pictures"), Vec::<i64>::new());
        // Changed text replaces the old index entry.
        h.set_text(ocr, "all good now").unwrap();
        assert_eq!(ids(&h, "refused"), Vec::<i64>::new());
        assert_eq!(ids(&h, "good"), vec![ocr]);
    }

    #[test]
    fn history_prefix_and_multiword() {
        let h = History::open_in_memory().unwrap();
        let a = h.insert(&entry(1, "app.exe", "t")).unwrap();
        h.set_text(a, "Error: connection refused").unwrap();
        let b = h.insert(&entry(2, "app.exe", "t")).unwrap();
        h.set_text(b, "Error: disk full").unwrap();
        let c = h.insert(&entry(3, "app.exe", "t")).unwrap();
        h.set_text(c, "Café menu, crème brûlée").unwrap();

        assert_eq!(ids(&h, "err conn"), vec![a]);
        assert_eq!(ids(&h, "ERR"), vec![b, a]);
        assert_eq!(ids(&h, "err nothinglikethis"), Vec::<i64>::new());
        assert_eq!(ids(&h, "  conn   err  "), vec![a]);
        assert_eq!(ids(&h, "cafe creme brulee"), vec![c]);
        assert_eq!(ids(&h, "CAFÉ"), vec![c]);
        assert_eq!(ids(&h, "cafe\u{301}"), vec![c]);
        // Word order in the text does not matter, and terms may sit in different columns.
        assert_eq!(ids(&h, "refused app"), vec![a]);
    }

    #[test]
    fn history_hostile_queries_never_error() {
        let h = History::open_in_memory().unwrap();
        let id = h.insert(&entry(1, "app.exe", "t")).unwrap();
        h.set_text(id, "Error: connection refused near the end")
            .unwrap();

        let long = "x".repeat(100_000);
        let many = "word ".repeat(10_000);
        let hostile = [
            "\"",
            "\"\"",
            "\"error",
            "*",
            "err*",
            "NEAR(",
            "NEAR(error connection, 2)",
            "a:b",
            "text:error",
            "-",
            "-error",
            "^error",
            "AND",
            "error OR",
            "NOT error",
            "(",
            ")",
            "{app title}: error",
            "'; DROP TABLE entries; --",
            "\u{1F600}",
            "error \u{1F600} conn",
            "\u{301}",
            "\0",
            "\u{200B}",
            // Spacing marks: alphanumeric to Rust, possibly not a token to unicode61.
            "\u{093E}",
            "err \u{093E}",
            "\u{0915}\u{093E}",
            long.as_str(),
            many.as_str(),
        ];
        for q in hostile {
            let query = Query {
                text: q.into(),
                ..Default::default()
            };
            h.search(&query)
                .unwrap_or_else(|e| panic!("search {q:?} failed: {e}"));
            h.count(&query)
                .unwrap_or_else(|e| panic!("count {q:?} failed: {e}"));
        }
        // Operators are just words: "near" matches the text, and "2" is a term the text lacks.
        assert_eq!(ids(&h, "NEAR(error connection)"), vec![id]);
        assert_eq!(ids(&h, "NEAR(error connection, 2)"), Vec::<i64>::new());
        assert_eq!(ids(&h, "-error"), vec![id]);
        assert_eq!(ids(&h, "text:error"), Vec::<i64>::new());
        assert_eq!(ids(&h, "error \u{1F600} conn"), vec![id]);
        // Nothing searchable means no text filter.
        assert_eq!(ids(&h, "\u{1F600} -- *"), vec![id]);
        assert_eq!(
            h.get(id).unwrap().unwrap().text,
            "Error: connection refused near the end"
        );
    }

    #[test]
    fn history_filters_and_pagination() {
        let h = History::open_in_memory().unwrap();
        let mut all = Vec::new();
        for i in 0..10i64 {
            let mut e = entry(
                1000 + i * 10,
                if i % 2 == 0 { "even.exe" } else { "odd.exe" },
                "w",
            );
            e.kind = if i < 7 {
                MediaKind::Image
            } else {
                MediaKind::Video
            };
            let id = h.insert(&e).unwrap();
            h.set_text(id, &format!("shared item{i}")).unwrap();
            all.push(id);
        }
        // Pinned entries keep their place in time.
        h.set_pinned(all[2], true).unwrap();
        let newest_first: Vec<i64> = all.iter().rev().copied().collect();

        let everything = Query::default();
        assert_eq!(
            h.search(&everything)
                .unwrap()
                .iter()
                .map(|e| e.id)
                .collect::<Vec<_>>(),
            newest_first
        );
        assert_eq!(h.count(&everything).unwrap(), 10);
        assert_eq!(ids(&h, "shared"), newest_first);

        for text in ["", "shared"] {
            let q = Query {
                text: text.into(),
                app: Some("odd.exe".into()),
                ..Default::default()
            };
            let got: Vec<i64> = h.search(&q).unwrap().iter().map(|e| e.id).collect();
            assert_eq!(
                got,
                vec![all[9], all[7], all[5], all[3], all[1]],
                "text {text:?}"
            );
            assert_eq!(h.count(&q).unwrap(), 5);

            let q = Query {
                text: text.into(),
                kind: Some(MediaKind::Video),
                ..Default::default()
            };
            assert_eq!(h.count(&q).unwrap(), 3);

            let q = Query {
                text: text.into(),
                since_ms: Some(1020),
                until_ms: Some(1050),
                ..Default::default()
            };
            let got: Vec<i64> = h.search(&q).unwrap().iter().map(|e| e.id).collect();
            assert_eq!(got, vec![all[4], all[3], all[2]], "text {text:?}");

            let page = |offset| Query {
                text: text.into(),
                limit: 4,
                offset,
                ..Default::default()
            };
            let p: Vec<Vec<i64>> = (0..3)
                .map(|n| {
                    h.search(&page(n * 4))
                        .unwrap()
                        .iter()
                        .map(|e| e.id)
                        .collect()
                })
                .collect();
            assert_eq!(p.concat(), newest_first);
            assert_eq!(p[2].len(), 2);
            assert_eq!(h.count(&page(4)).unwrap(), 10, "count ignores pagination");
        }

        let q = Query {
            text: "item3".into(),
            app: Some("even.exe".into()),
            ..Default::default()
        };
        assert_eq!(h.count(&q).unwrap(), 0);
    }

    #[test]
    fn history_apps_counts() {
        let h = History::open_in_memory().unwrap();
        for app in ["b.exe", "a.exe", "b.exe", "", "c.exe", "b.exe", "a.exe"] {
            h.insert(&entry(1, app, "t")).unwrap();
        }
        assert_eq!(
            h.apps().unwrap(),
            vec![
                ("b.exe".into(), 3),
                ("a.exe".into(), 2),
                ("c.exe".into(), 1)
            ]
        );
    }

    #[test]
    fn history_delete_removes_everything() {
        let h = History::open_in_memory().unwrap();
        let id = h.insert(&entry(1, "app.exe", "t")).unwrap();
        let other = h.insert(&entry(2, "app.exe", "t")).unwrap();
        h.set_text(id, "secret token").unwrap();
        h.set_thumbnail(id, b"png").unwrap();
        h.delete(id).unwrap();
        assert_eq!(h.get(id).unwrap(), None);
        assert_eq!(ids(&h, "secret"), Vec::<i64>::new());
        assert_eq!(h.thumbnail(id).unwrap(), None);
        let n: i64 = h
            .conn
            .query_row("SELECT COUNT(*) FROM thumbnails", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0);
        h.delete(id).unwrap();
        assert_eq!(ids(&h, ""), vec![other]);
    }

    #[test]
    fn history_prune_keeps_pinned() {
        let h = History::open_in_memory().unwrap();
        let ids_in: Vec<i64> = (0..6)
            .map(|i| h.insert(&entry(i, "app.exe", "t")).unwrap())
            .collect();
        h.set_pinned(ids_in[0], true).unwrap();
        h.set_pinned(ids_in[1], true).unwrap();
        h.set_thumbnail(ids_in[2], b"x").unwrap();

        let removed: Vec<i64> = h.prune(2).unwrap().iter().map(|e| e.id).collect();
        assert_eq!(removed, vec![ids_in[3], ids_in[2]]);
        assert_eq!(
            ids(&h, ""),
            vec![ids_in[5], ids_in[4], ids_in[1], ids_in[0]]
        );
        assert_eq!(h.thumbnail(ids_in[2]).unwrap(), None);
        assert!(h.prune(2).unwrap().is_empty());
        assert_eq!(h.prune(0).unwrap().len(), 2);
        assert_eq!(h.count(&Query::default()).unwrap(), 2);
    }

    #[test]
    fn history_import_skips_files_already_listed() {
        let h = History::open_in_memory().unwrap();
        let mut a = entry(1, "chrome.exe", "Docs");
        a.path = Some(r"C:\shots\A.png".into());
        h.insert(&a).unwrap();
        let mut b = entry(2, "code.exe", "Build");
        b.path = Some(r"C:\shots\b.png".into());
        let mut dup = entry(3, "chrome.exe", "Docs again");
        dup.path = Some(r"c:\shots\a.png".into());
        let added = h.import(&[(b.clone(), Some("https://x/b".into())), (dup, None), (b, None)]).unwrap();
        assert_eq!(added, 1, "a.png was listed already (any case), and b.png came twice");
        let all = h.search(&Query::default()).unwrap();
        assert_eq!(all.len(), 2);
        assert!(all.iter().any(|e| e.title == "Build" && e.url.as_deref() == Some("https://x/b")));
        // Imported titles are searchable like any other.
        assert_eq!(h.search(&Query { text: "build".into(), ..Default::default() }).unwrap().len(), 1);
    }

    #[test]
    fn history_thumbnails() {
        let h = History::open_in_memory().unwrap();
        let id = h.insert(&entry(1, "app.exe", "t")).unwrap();
        assert_eq!(h.thumbnail(id).unwrap(), None);
        h.set_thumbnail(id, &[1, 2, 3]).unwrap();
        assert_eq!(h.thumbnail(id).unwrap(), Some(vec![1, 2, 3]));
        h.set_thumbnail(id, &[9]).unwrap();
        assert_eq!(h.thumbnail(id).unwrap(), Some(vec![9]));
        assert!(matches!(
            h.set_thumbnail(id + 1, &[1]),
            Err(HistoryError::NotFound(_))
        ));
    }

    #[test]
    fn history_reopen_keeps_data() {
        let dir = TempDir::new();
        let path = dir.0.join("history.sqlite");
        let id = {
            let h = History::open(&path).unwrap();
            let id = h.insert(&entry(5, "chrome.exe", "Docs")).unwrap();
            h.set_text(id, "persisted words").unwrap();
            h.set_thumbnail(id, b"thumb").unwrap();
            let mode: String = h
                .conn
                .query_row("PRAGMA journal_mode", [], |r| r.get(0))
                .unwrap();
            assert_eq!(mode, "wal");
            id
        };
        let h = History::open(&path).unwrap();
        assert_eq!(h.get(id).unwrap().unwrap().text, "persisted words");
        assert_eq!(ids(&h, "persist"), vec![id]);
        assert_eq!(h.thumbnail(id).unwrap(), Some(b"thumb".to_vec()));
        let version: i64 = h
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);
    }

    #[test]
    fn history_refuses_newer_or_foreign_database() {
        let dir = TempDir::new();
        let path = dir.0.join("future.sqlite");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(&format!(
                "CREATE TABLE future (x); INSERT INTO future VALUES (1);
                 PRAGMA application_id = {APPLICATION_ID}; PRAGMA user_version = 99;"
            ))
            .unwrap();
        }
        let before = std::fs::read(&path).unwrap();
        match History::open(&path) {
            Err(HistoryError::TooNew {
                found: 99,
                supported,
            }) => {
                assert_eq!(supported, SCHEMA_VERSION)
            }
            Err(e) => panic!("wrong error: {e}"),
            Ok(_) => panic!("opened a newer database"),
        }
        assert_eq!(
            std::fs::read(&path).unwrap(),
            before,
            "newer file was modified"
        );

        let foreign = dir.0.join("foreign.sqlite");
        {
            let conn = Connection::open(&foreign).unwrap();
            conn.execute_batch("PRAGMA application_id = 1234;").unwrap();
        }
        assert!(matches!(
            History::open(&foreign),
            Err(HistoryError::NotHistory {
                application_id: 1234
            })
        ));
    }

    /// Generated text in the shape of OCR output: real words that collide on prefixes plus
    /// filler, about 600 characters per entry.
    fn generated_text(seed: &mut u64) -> String {
        const WORDS: &[&str] = &[
            "error",
            "connection",
            "refused",
            "timeout",
            "server",
            "client",
            "request",
            "response",
            "invoice",
            "payment",
            "settings",
            "account",
            "password",
            "download",
            "upload",
            "warning",
            "failed",
            "success",
            "network",
            "database",
            "window",
            "message",
            "chrome",
            "terminal",
            "build",
            "compile",
            "release",
            "deploy",
            "monday",
            "tuesday",
            "report",
            "budget",
            "meeting",
            "calendar",
            "project",
            "button",
            "submit",
            "cancel",
            "profile",
            "search",
            "results",
            "update",
        ];
        const SYL: &[&str] = &[
            "ka", "lo", "mi", "ten", "ra", "vo", "xe", "pul", "dor", "sin", "qua", "bre",
        ];
        let mut next = || {
            *seed ^= *seed << 13;
            *seed ^= *seed >> 7;
            *seed ^= *seed << 17;
            *seed
        };
        let mut s = String::with_capacity(640);
        while s.len() < 600 {
            let r = next();
            if r % 3 == 0 {
                s.push_str(WORDS[(r >> 8) as usize % WORDS.len()]);
            } else {
                for k in 0..(2 + (r >> 4) % 3) {
                    s.push_str(SYL[((r >> (12 + k * 5)) as usize) % SYL.len()]);
                }
            }
            s.push(if r % 11 == 0 { '.' } else { ' ' });
        }
        s
    }

    /// Run with `cargo test -p lx-core --release history_timing -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn history_timing() {
        const N: usize = 20_000;
        let dir = TempDir::new();
        let h = History::open(&dir.0.join("timing.sqlite")).unwrap();
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let texts: Vec<String> = (0..N).map(|_| generated_text(&mut seed)).collect();

        let mut insert_time = Duration::ZERO;
        let mut text_time = Duration::ZERO;
        for (i, text) in texts.iter().enumerate() {
            let mut e = entry(
                1_700_000_000_000 + i as i64 * 1000,
                ["chrome.exe", "code.exe", "explorer.exe"][i % 3],
                "Some window title",
            );
            e.path = Some(format!(
                "C:\\Users\\me\\Pictures\\LawyerX\\2026-12\\capture_{i}.png"
            ));
            e.bytes = 200_000;
            // A rare kind, so a common word plus this filter rejects most index hits.
            if i % 500 == 0 {
                e.kind = MediaKind::Gif;
            }
            let t = Instant::now();
            let id = h.insert(&e).unwrap();
            insert_time += t.elapsed();
            // A rare word, so the "few matches" case walks the whole index.
            let text = if i % 1000 == 0 {
                format!("{text} stacktrace needle")
            } else {
                text.clone()
            };
            let t = Instant::now();
            h.set_text(id, &text).unwrap();
            text_time += t.elapsed();
        }
        eprintln!(
            "insert: {:.1} us avg, set_text (OCR, reindex): {:.1} us avg over {N} entries",
            insert_time.as_secs_f64() * 1e6 / N as f64,
            text_time.as_secs_f64() * 1e6 / N as f64
        );

        let gif = Some(MediaKind::Gif);
        let cases = [
            ("err conn", None, None),
            ("invoice pay", None, None),
            ("ka lo", None, None),
            ("chrome err", None, None),
            ("dor sin", None, None),
            ("stack need", None, None),
            ("e", None, None),
            ("zzz qqq", None, None),
            ("", None, None),
            ("err conn", Some("code.exe"), None),
            ("", Some("code.exe"), None),
            ("err", None, gif),
            ("", None, gif),
        ];
        let mut worst = Duration::ZERO;
        for (text, app, kind) in cases {
            let q = Query {
                text: text.into(),
                app: app.map(str::to_string),
                kind,
                limit: 60,
                ..Default::default()
            };
            h.search(&q).unwrap();
            const RUNS: u32 = 20;
            let t = Instant::now();
            let mut got = 0;
            for _ in 0..RUNS {
                got = h.search(&q).unwrap().len();
            }
            let per = t.elapsed() / RUNS;
            let t = Instant::now();
            let total = h.count(&q).unwrap();
            let count_time = t.elapsed();
            worst = worst.max(per);
            eprintln!(
                "search {text:?} app {app:?} kind {kind:?}:{:.2} ms ({got} rows of {total}), count {:.2} ms",
                per.as_secs_f64() * 1e3,
                count_time.as_secs_f64() * 1e3
            );
        }
        if !cfg!(debug_assertions) {
            assert!(
                worst < Duration::from_millis(10),
                "slowest search {worst:?}"
            );
            assert!(insert_time / (N as u32) < Duration::from_millis(1));
        }
    }
}
