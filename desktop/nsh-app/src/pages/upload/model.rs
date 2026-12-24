//! The Upload page's model, UI-free: one row per file and the stage it is
//! in, plus the blocking work each stage does (run off the UI thread by
//! the page).
//!
//! ```text
//! queued -> parsing -> parsed -> uploading -> done (saved / same content / failed)
//!                  \-> unsupported            \-> done (already on the server: not sent)
//!                  \-> unmatched (a CSV / spreadsheet no format reads)
//!                  \-> error
//! ```
//!
//! Parsing is local: anser-engine's own source detection and parsers, and
//! its real ingest run against a private in-memory copy of the replica, so
//! "new" is exactly what ingest on the server would add. Nothing here writes
//! to the replica.
//!
//! Where the GPUI app's model (desktop/app/src/upload.rs) differs: no batch
//! numbers (a drop's held state lives in the page's flow), the replica and the server are picked in one place so the demo can
//! never reach a real one ([`replica`], [`server`]), and a dropped
//! `file:` URL is decoded here ([`path_of_uri`]).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use anser_core::upload::{self, Outcome};
use anser_engine::preview::{self, ParsedFile};
use anser_engine::sources::{BalanceMethod, Kind};
use rusqlite::Connection;

/// What a parsed file holds, and what ingest would make of it.
#[derive(Debug, Clone, PartialEq)]
pub struct Preview {
    /// source key ('n26', 'hsbc_card', ...) and its label
    pub source: String,
    pub label: String,
    /// "bank", "card", "crypto" or "fund units"
    pub kind: &'static str,
    pub rows: usize,
    /// rows ingest would add
    pub new: usize,
    pub near_dupes: usize,
    /// a list of names for payments: how many are tied to a payment the
    /// account already has, and how many wait for its file
    pub names: Option<(usize, usize)>,
    pub range: Option<(String, String)>,
}

impl Preview {
    /// Rows ingest already has.
    pub fn known(&self) -> usize {
        self.rows.saturating_sub(self.new)
    }
}

/// What the server made of the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sent {
    /// written to transactions/ under this name
    Saved(String),
    /// the server had a file of this name with the same content
    SameContent,
    /// the content hash was known: never sent
    AlreadyOnServer,
    /// refused, or unreachable
    Failed(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Stage {
    Queued,
    Parsing,
    Parsed(Preview),
    Unsupported(String),
    /// a CSV or spreadsheet no source or format reads: the column mapper
    /// can describe it
    Unmatched(String),
    Error(String),
    Uploading(Preview),
    Done(Preview, Sent),
}

impl Stage {
    /// Short label for the status chip.
    pub fn label(&self) -> &'static str {
        match self {
            Stage::Queued => "queued",
            Stage::Parsing => "parsing",
            Stage::Parsed(_) => "parsed",
            Stage::Unsupported(_) => "unsupported",
            Stage::Unmatched(_) => "unknown format",
            Stage::Error(_) => "error",
            Stage::Uploading(_) => "uploading",
            Stage::Done(_, Sent::Saved(_)) => "uploaded",
            Stage::Done(_, Sent::SameContent) => "already there",
            Stage::Done(_, Sent::AlreadyOnServer) => "on the server",
            Stage::Done(_, Sent::Failed(_)) => "upload failed",
        }
    }

    /// Still moving (a spinner, not a verdict).
    pub fn busy(&self) -> bool {
        matches!(self, Stage::Queued | Stage::Parsing | Stage::Parsed(_) | Stage::Uploading(_))
    }

    pub fn preview(&self) -> Option<&Preview> {
        match self {
            Stage::Parsed(p) | Stage::Uploading(p) | Stage::Done(p, _) => Some(p),
            _ => None,
        }
    }

    pub fn failed(&self) -> bool {
        matches!(self, Stage::Unsupported(_) | Stage::Unmatched(_) | Stage::Error(_) | Stage::Done(_, Sent::Failed(_)))
    }
}

#[derive(Debug, Clone)]
pub struct FileRow {
    pub id: usize,
    pub path: PathBuf,
    pub name: String,
    pub bytes: u64,
    pub md5: Option<String>,
    pub stage: Stage,
}

/// Totals over the rows on the page.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Summary {
    pub files: usize,
    pub busy: usize,
    pub rows: usize,
    pub new: usize,
    pub uploaded: usize,
    pub failed: usize,
}

#[derive(Debug, Default, Clone)]
pub struct Queue {
    pub rows: Vec<FileRow>,
    next_id: usize,
}

/// Files of `paths`, a directory standing for its files (not recursive),
/// hidden files skipped, in name order per directory.
pub fn expand(paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for p in paths {
        if p.is_dir() {
            let mut inner: Vec<PathBuf> = std::fs::read_dir(p)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path())
                .filter(|f| f.is_file() && !f.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')))
                .collect();
            inner.sort();
            out.extend(inner);
        } else {
            out.push(p.clone());
        }
    }
    out
}

/// The local path a dropped `file:` URL names (percent-decoded), `None` for
/// anything else (a web link, a path the platform didn't make a URL of).
pub fn path_of_uri(uri: &str) -> Option<PathBuf> {
    nsh_core::access::file_url_path(uri)
}

impl Queue {
    /// Add files; a file already on the page and still moving is not added
    /// twice. Returns the new rows' ids.
    pub fn enqueue(&mut self, paths: &[PathBuf]) -> Vec<usize> {
        let mut ids = Vec::new();
        for path in expand(paths) {
            if self.rows.iter().any(|r| r.path == path && r.stage.busy()) {
                continue;
            }
            let id = self.next_id;
            self.next_id += 1;
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string());
            let bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            self.rows.push(FileRow { id, path, name, bytes, md5: None, stage: Stage::Queued });
            ids.push(id);
        }
        ids
    }

    pub fn get(&self, id: usize) -> Option<&FileRow> {
        self.rows.iter().find(|r| r.id == id)
    }

    pub fn set(&mut self, id: usize, stage: Stage) {
        if let Some(r) = self.rows.iter_mut().find(|r| r.id == id) {
            r.stage = stage;
        }
    }

    pub fn set_md5(&mut self, id: usize, md5: Option<String>) {
        if let Some(r) = self.rows.iter_mut().find(|r| r.id == id) {
            r.md5 = md5;
        }
    }

    /// Take a row off the page.
    pub fn remove(&mut self, id: usize) {
        self.rows.retain(|r| r.id != id);
    }

    /// Drop the rows that are finished (done, unsupported, error).
    pub fn clear_finished(&mut self) {
        self.rows.retain(|r| r.stage.busy());
    }

    pub fn summary(&self) -> Summary {
        let mut s = Summary { files: self.rows.len(), ..Summary::default() };
        for r in &self.rows {
            if r.stage.busy() {
                s.busy += 1;
            }
            if r.stage.failed() {
                s.failed += 1;
            }
            if let Some(p) = r.stage.preview() {
                s.rows += p.rows;
                s.new += p.new;
            }
            if matches!(r.stage, Stage::Done(_, Sent::Saved(_))) {
                s.uploaded += 1;
            }
        }
        s
    }
}

/// "bank" / "card" / "crypto" / "fund units" for a source.
pub fn kind_label(spec: &anser_engine::sources::SourceSpec) -> &'static str {
    match (spec.kind, spec.balance_method) {
        (Kind::Bank, BalanceMethod::None) => "card",
        (Kind::Bank, _) => "bank",
        (Kind::CryptoWallet, _) => "crypto",
        (Kind::FundUnits, _) => "fund units",
        (Kind::Details, _) => "names",
    }
}

/// Dev aid: ANSER_DESKTOP_UPLOAD_STEP_MS slows every stage down, so a
/// screenshot can catch the page mid-flow.
pub fn step_pause() {
    if let Some(ms) = std::env::var("ANSER_DESKTOP_UPLOAD_STEP_MS").ok().and_then(|v| v.parse::<u64>().ok()) {
        std::thread::sleep(Duration::from_millis(ms));
    }
}

/// The server uploads go to. The demo has none: its URL is not one, and
/// every call that takes it refuses (`anser_core::demo::refuse`), whatever
/// the environment says. (The active profile is not the demo's in this app,
/// so `cache::server_url()` must not be asked in the demo.)
pub fn server(demo: bool) -> String {
    if demo { anser_core::demo::URL.to_owned() } else { anser_core::cache::server_url() }
}

/// The replica a drop is previewed against: the demo's own copy in the demo.
pub fn replica(demo: bool) -> PathBuf {
    if demo {
        anser_core::profiles::dir_of(anser_core::demo::ID).join(anser_core::cache::DB_FILE)
    } else {
        anser_core::cache::db_path()
    }
}

/// A private in-memory copy of the replica: the plain file, or the
/// encrypted one decrypted in memory (anser_core::replica).
fn replica_copy(replica: &Path) -> anyhow::Result<Connection> {
    if anser_core::replica::stored_path(replica) == replica {
        return preview::replica_copy(replica);
    }
    preview::replica_copy_from(&anser_core::replica::open_db(replica)?)
}

/// A drop's private copy of the replica, made by the first file that
/// needs it. Files are applied to it in turn, so overlap between dropped
/// files counts as known too.
pub type Scratch = Mutex<Option<Result<Connection, String>>>;

/// Parse one file and preview its dedupe against the drop's scratch copy.
/// Blocking. Returns the md5 (when the file could be read) and the stage.
pub fn parse_one(path: &Path, replica: &Path, scratch: &Scratch) -> (Option<String>, Stage) {
    step_pause();
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) => return (None, Stage::Error(format!("can't read it: {e}"))),
    };
    let md5 = Some(upload::md5_hex(&bytes));
    let pf: ParsedFile = match preview::parse_file(path) {
        Ok(Ok(pf)) => pf,
        Ok(Err(why @ preview::Unsupported::Unknown)) if preview::mappable(path) => {
            return (md5, Stage::Unmatched(format!("{why}: its columns need mapping first")));
        }
        Ok(Err(why)) => return (md5, Stage::Unsupported(why.to_string())),
        Err(e) => return (md5, Stage::Error(format!("{e:#}"))),
    };
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut guard = scratch.lock().unwrap_or_else(|p| p.into_inner());
    let conn = match guard.get_or_insert_with(|| replica_copy(replica).map_err(|e| format!("{e:#}"))) {
        Ok(c) => c,
        Err(e) => return (md5, Stage::Error(format!("no copy of the local replica: {e}"))),
    };
    match preview::dedupe(conn, &pf, &upload::upload_name(&name)) {
        Ok(load) => (
            md5,
            Stage::Parsed(Preview {
                source: pf.source.key.to_string(),
                label: pf.source.label.to_string(),
                kind: kind_label(&pf.source),
                rows: load.rows,
                new: load.added,
                near_dupes: load.near_dupes,
                names: (pf.source.kind == Kind::Details).then_some((load.matched, load.waiting)),
                range: pf.range,
            }),
        ),
        Err(e) => (md5, Stage::Error(format!("dedupe preview: {e:#}"))),
    }
}

/// The content hashes the server already holds: `GET /api/files` when it
/// serves it (Rust), always merged with the replica's ingested_files.
pub fn known_hashes(server: &str, replica: &Path) -> BTreeSet<String> {
    let mut known = upload::replica_hashes(replica);
    if let Ok(Some(h)) = upload::server_hashes(&upload::agent(Duration::from_secs(8)), server) {
        known.extend(h);
    }
    known
}

/// Send one file (blocking). Saved names come back as the server wrote them.
pub fn send_one(server: &str, path: &Path) -> Sent {
    step_pause();
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) => return Sent::Failed(format!("can't read it: {e}")),
    };
    if !upload::fits(bytes.len()) {
        return Sent::Failed(format!("too large ({} MB): the server takes 20 MB", bytes.len() >> 20));
    }
    let name = upload::upload_name(&path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
    match upload::post_files(&upload::agent(Duration::from_secs(120)), server, &[(name, bytes)]) {
        Ok(out) => sent_from(out),
        Err(e) => Sent::Failed(format!("{e:#}")),
    }
}

/// One file's verdict from the server's redirect.
pub fn sent_from(out: Outcome) -> Sent {
    if let Some(name) = out.saved.into_iter().next() {
        Sent::Saved(name)
    } else if !out.skipped.is_empty() {
        Sent::SameContent
    } else {
        Sent::Failed(out.errors.join("; "))
    }
}

/// "3 Mar 2025 – 20 May 2025", or one day.
pub fn range_label(range: &Option<(String, String)>) -> Option<String> {
    let day = |d: &str| {
        chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").map(|d| d.format("%-d %b %Y").to_string()).unwrap_or_else(|_| d.to_string())
    };
    let (a, b) = range.as_ref()?;
    Some(if a == b { day(a) } else { format!("{} – {}", day(a), day(b)) })
}

/// "12 B", "340 KB", "1.2 MB".
pub fn size(bytes: u64) -> String {
    match bytes {
        0..=1023 => format!("{bytes} B"),
        1024..=1_048_575 => format!("{:.0} KB", bytes as f64 / 1024.),
        _ => format!("{:.1} MB", bytes as f64 / 1_048_576.),
    }
}

/// "1 file", "3 files", with thousands separated.
pub fn plural(n: usize, one: &str) -> String {
    format!("{} {one}{}", crate::fmt::count(n as f64), if n == 1 { "" } else { "s" })
}

/// How many files parse at once: one per core, 2 to 8.
pub fn parallel() -> usize {
    std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(2, 8)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn preview(rows: usize, new: usize) -> Preview {
        Preview { source: "n26".into(), label: "N26".into(), kind: "bank", rows, new, near_dupes: 0, names: None, range: None }
    }

    fn scratch_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("anser-nsh-upload-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn stages_move_forward() {
        let dir = scratch_dir("stages");
        std::fs::create_dir_all(dir.join("folder")).unwrap();
        for f in ["a.csv", "folder/b.csv", "folder/c.pdf", "folder/.hidden"] {
            std::fs::write(dir.join(f), b"x").unwrap();
        }
        let mut q = Queue::default();
        let ids = q.enqueue(&[dir.join("a.csv"), dir.join("folder")]);
        assert_eq!(ids, vec![0, 1, 2], "the folder stands for its two visible files");
        assert_eq!(q.get(1).unwrap().name, "b.csv");
        assert!(q.rows.iter().all(|r| r.stage == Stage::Queued && r.bytes == 1));
        // dropping a file that is still moving doesn't add it twice
        assert!(q.enqueue(&[dir.join("a.csv")]).is_empty());

        q.set(0, Stage::Parsing);
        q.set(1, Stage::Parsed(preview(10, 3)));
        q.set(0, Stage::Parsed(preview(5, 0)));
        q.set(2, Stage::Unsupported("no known export format matches its header".into()));
        q.set(0, Stage::Done(preview(5, 0), Sent::AlreadyOnServer));
        q.set(1, Stage::Uploading(preview(10, 3)));
        assert_eq!(q.summary(), Summary { files: 3, busy: 1, rows: 15, new: 3, uploaded: 0, failed: 1 });
        q.set(1, Stage::Done(preview(10, 3), Sent::Saved("b.csv".into())));
        assert_eq!(q.summary().uploaded, 1);
        assert_eq!(q.get(1).unwrap().stage.label(), "uploaded");
        assert_eq!(q.get(0).unwrap().stage.preview().unwrap().known(), 5);

        // once finished, the same file can come again
        assert_eq!(q.enqueue(&[dir.join("a.csv")]), vec![3]);
        q.clear_finished();
        assert_eq!(q.rows.iter().map(|r| r.id).collect::<Vec<_>>(), vec![3]);
        q.remove(3);
        assert!(q.rows.is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn verdicts() {
        let o = |s: &[&str], k: &[&str], e: &[&str]| Outcome {
            saved: s.iter().map(|x| x.to_string()).collect(),
            skipped: k.iter().map(|x| x.to_string()).collect(),
            errors: e.iter().map(|x| x.to_string()).collect(),
        };
        assert_eq!(sent_from(o(&["a (2).csv"], &[], &[])), Sent::Saved("a (2).csv".into()));
        assert_eq!(sent_from(o(&[], &["a.csv"], &[])), Sent::SameContent);
        assert_eq!(sent_from(o(&[], &[], &["a.txt: only .csv / .xml / .pdf accepted"])), Sent::Failed("a.txt: only .csv / .xml / .pdf accepted".into()));
        assert!(Stage::Done(preview(1, 1), Sent::Failed("x".into())).failed());
        assert!(!Stage::Done(preview(1, 1), Sent::SameContent).busy());
    }

    #[test]
    fn labels() {
        assert_eq!(range_label(&Some(("2025-03-03".into(), "2025-05-20".into()))).unwrap(), "3 Mar 2025 – 20 May 2025");
        assert_eq!(range_label(&Some(("2025-03-03".into(), "2025-03-03".into()))).unwrap(), "3 Mar 2025");
        assert_eq!(range_label(&None), None);
        let spec = anser_engine::sources::spec("hsbc_card").unwrap();
        assert_eq!(kind_label(&spec), "card");
        assert_eq!(kind_label(&anser_engine::sources::spec("trezor").unwrap()), "crypto");
        assert_eq!(kind_label(&anser_engine::sources::spec("hsbc").unwrap()), "bank");
        assert_eq!(size(12), "12 B");
        assert_eq!(size(2048), "2 KB");
        assert_eq!(size(3 << 20), "3.0 MB");
        assert_eq!(plural(1, "file"), "1 file");
        assert_eq!(plural(2, "row"), "2 rows");
    }

    #[test]
    fn dropped_urls_become_paths() {
        assert_eq!(path_of_uri("file:///tmp/my%20export.csv"), Some(PathBuf::from("/tmp/my export.csv")));
        assert_eq!(path_of_uri("https://example.com/a.csv"), None);
        assert_eq!(path_of_uri("not a url"), None);
    }

    #[test]
    fn the_demo_never_gets_a_real_server_or_replica() {
        assert_eq!(server(true), anser_core::demo::URL);
        assert!(anser_core::demo::refuse(&server(true)).is_err());
        assert!(replica(true).to_string_lossy().contains(anser_core::demo::ID));
    }

    /// A made-up CSV no source reads is offered the column mapper; a text
    /// file is simply unsupported.
    #[test]
    fn unknown_files_get_a_verdict() {
        let dir = scratch_dir("unknown");
        std::fs::write(dir.join("odd.csv"), "Foo;Bar;Baz\n1;2;3\n").unwrap();
        std::fs::write(dir.join("note.txt"), "hello").unwrap();
        let replica = dir.join("missing.db");
        let scratch: Scratch = Mutex::new(None);
        let (md5, st) = parse_one(&dir.join("odd.csv"), &replica, &scratch);
        assert!(md5.is_some());
        assert!(matches!(st, Stage::Unmatched(_)), "{st:?}");
        let (_, st) = parse_one(&dir.join("note.txt"), &replica, &scratch);
        assert!(matches!(st, Stage::Unsupported(_)), "{st:?}");
        let (md5, st) = parse_one(&dir.join("gone.csv"), &replica, &scratch);
        assert!(md5.is_none() && matches!(st, Stage::Error(_)));
        let _ = std::fs::remove_dir_all(dir);
    }
}
