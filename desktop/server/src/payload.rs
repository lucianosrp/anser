//! A SQLite data_version is comparable only on the same connection.
//! Keep a bounded set of read-only observers. Never hold the global lock
//! during SQLite or compression work. Replacing the file retires its observer.
use super::{config, db, webapp, Reply};
use anyhow::Result;
use rusqlite::Connection;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

#[derive(Default)]
struct Payload {
    ledger: Option<webapp::Served>,
    tag: Option<String>,
}

struct Observer {
    conn: Connection,
    version: i64,
    payload: Payload,
}

#[cfg(unix)]
fn observer(path: &std::path::Path) -> Option<Arc<Mutex<Observer>>> {
    use std::os::unix::fs::MetadataExt;
    type Entry = (PathBuf, (u64, u64), Arc<Mutex<Observer>>);
    static CACHE: Mutex<Vec<Entry>> = Mutex::new(Vec::new());
    let identity = || {
        let m = path.metadata().ok()?;
        Some((m.dev(), m.ino()))
    };
    let id = identity()?;
    {
        let cache = CACHE.lock().ok()?;
        if let Some((_, _, hit)) = cache.iter().find(|(p, i, _)| p == path && *i == id) {
            return Some(hit.clone());
        }
    }
    let conn =
        Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
    if identity()? != id {
        return None;
    }
    let item = Arc::new(Mutex::new(Observer {
        conn,
        version: -1,
        payload: Payload::default(),
    }));
    let mut cache = CACHE.lock().ok()?;
    cache.retain(|(p, _, _)| p != path);
    if cache.len() >= 4 {
        cache.remove(0);
    }
    cache.push((path.to_owned(), id, item.clone()));
    Some(item)
}

fn cached<T>(path: PathBuf, build: impl FnOnce(&mut Payload) -> Result<T>) -> Result<T> {
    #[cfg(unix)]
    if let Some(slot) = observer(&path) {
        if let Ok(mut item) = slot.lock() {
            if let Ok(v) = item
                .conn
                .query_row("PRAGMA data_version", [], |r| r.get::<_, i64>(0))
            {
                if item.version != v {
                    item.version = v;
                    item.payload = Payload::default();
                }
                // A concurrent commit invalidates this result on the next access.
                return build(&mut item.payload);
            }
        }
    }
    build(&mut Payload::default())
}

pub(super) fn ledger(accept: Option<&str>) -> Result<webapp::Served> {
    if !webapp::accepts_gzip(accept) {
        return Ok(webapp::json_bytes(webapp::ledger_json()?, accept));
    }
    cached(config::db_path(), |p| {
        if let Some(hit) = &p.ledger {
            return Ok(hit.clone());
        }
        let body = webapp::json_bytes(webapp::ledger_json()?, accept);
        p.ledger = Some(body.clone());
        Ok(body)
    })
}

pub(super) fn snapshot(request: Option<&str>) -> Result<Reply> {
    cached(config::db_path(), |p| {
        let mut bytes = Vec::new();
        if request.is_none() || p.tag.as_deref() != request {
            bytes = db::snapshot_bytes()?;
            p.tag = Some(anser_core::sync::snapshot_tag(&bytes));
        }
        let tag = p.tag.as_deref().unwrap();
        let same = request == Some(tag);
        let mut reply = Reply::new(
            if same { 304 } else { 200 },
            "application/vnd.sqlite3",
            if same { Vec::new() } else { bytes },
        );
        reply.headers.push(("ETag", tag.to_owned()));
        Ok(reply)
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use anser_engine::{demo, tenant::Tenant};
    use std::time::Instant;

    #[test]
    fn demo_payloads() -> Result<()> {
        let home = std::env::temp_dir().join(format!("anser-payload-{}", std::process::id()));
        std::fs::create_dir(&home)?;
        let t = Tenant::user_at(42, &home);
        let result = t.enter(|| -> Result<()> {
            std::fs::create_dir_all(&t.data_dir)?;
            let conn = db::connect(&t.db)?;
            demo::build(&conn, chrono::NaiveDate::from_ymd_opt(2026, 9, 30).unwrap())?;
            let start = Instant::now();
            let first = ledger(Some("gzip"))?;
            let cold = start.elapsed();
            let start = Instant::now();
            let next = ledger(Some("gzip"))?;
            let warm = start.elapsed();
            assert_eq!(first.body, next.body);
            let plain = ledger(None)?;
            assert!(plain.body.len() > first.body.len());
            let start = Instant::now();
            let full = snapshot(None)?;
            let full_time = start.elapsed();
            let tag = anser_core::sync::snapshot_tag(&full.body);
            let start = Instant::now();
            let hit = snapshot(Some(&tag))?;
            let hit_time = start.elapsed();
            assert_eq!(hit.status, 304);
            assert!(hit.body.is_empty());
            eprintln!("demo ledger cold {cold:?}, warm {warm:?}, {} -> {} bytes; snapshot {full_time:?}, revalidate {hit_time:?}, {} -> 0 bytes",
                plain.body.len(), first.body.len(), full.body.len());
            // A description edit leaves aggregate view counts unchanged.
            conn.execute("UPDATE bank_transactions SET description='demo change'", [])?;
            assert_ne!(ledger(Some("gzip"))?.body, first.body);
            assert_eq!(snapshot(Some(&tag))?.status, 200);
            Ok(())
        });
        std::fs::remove_dir_all(home)?;
        result
    }
}
