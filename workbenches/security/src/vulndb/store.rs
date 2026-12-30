//! Authoritative local vulnerability catalog. SQLite owns record identity, publication,
//! lookup indexes and import state. JSON payload columns preserve the structured metadata
//! (ranges, references and provenance) exactly.
use super::*;
use rusqlite::{params, params_from_iter, Connection, FileControl, OpenFlags, OptionalExtension, TransactionBehavior};
use serde::de::DeserializeOwned;
use std::fs;
use std::time::{Duration, Instant};

const VERSION: i32 = 1;
const CHUNK: usize = 256;
const SCHEMA: &str = r#"
CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE records(
    source TEXT NOT NULL CHECK(source IN ('nvd','github','mine')),
    record_id TEXT NOT NULL,
    canonical_id TEXT NOT NULL,
    year INTEGER NOT NULL,
    has_affected INTEGER NOT NULL,
    payload TEXT NOT NULL,
    PRIMARY KEY(source, record_id)
);
CREATE INDEX records_canonical ON records(source, canonical_id);
CREATE INDEX records_year ON records(source, year);
CREATE TABLE product_map(
    source TEXT NOT NULL,
    record_id TEXT NOT NULL,
    canonical_id TEXT NOT NULL,
    key TEXT NOT NULL,
    PRIMARY KEY(source, record_id, key),
    FOREIGN KEY(source, record_id) REFERENCES records(source, record_id) ON DELETE CASCADE
);
CREATE INDEX product_key ON product_map(key, canonical_id, source);
CREATE TABLE product_names(
    key TEXT PRIMARY KEY,
    product_norm TEXT NOT NULL,
    words_norm TEXT NOT NULL,
    word_count INTEGER NOT NULL
);
CREATE TABLE kev(cve TEXT PRIMARY KEY, payload TEXT NOT NULL, seq INTEGER NOT NULL);
CREATE INDEX kev_seq ON kev(seq);
CREATE TABLE edb(id TEXT PRIMARY KEY, payload TEXT NOT NULL, seq INTEGER NOT NULL);
CREATE INDEX edb_seq ON edb(seq);
CREATE TABLE edb_cve(
    id TEXT NOT NULL REFERENCES edb(id) ON DELETE CASCADE,
    cve TEXT NOT NULL,
    PRIMARY KEY(id,cve)
);
CREATE INDEX edb_by_cve ON edb_cve(cve,id);
CREATE TABLE words(kind TEXT NOT NULL, owner TEXT NOT NULL, term TEXT NOT NULL,
    PRIMARY KEY(kind, owner, term));
CREATE INDEX words_prefix ON words(kind,term,owner);
CREATE VIEW product_index AS
SELECT m.key AS raw_key,
       CASE WHEN substr(m.key,1,1)=':' AND EXISTS(
           SELECT 1 FROM product_map n WHERE n.source='nvd'
             AND n.key=substr(m.key,2)||':'||substr(m.key,2)
       ) THEN substr(m.key,2)||':'||substr(m.key,2) ELSE m.key END AS key,
       m.canonical_id
FROM product_map m;
"#;

fn sql(e: rusqlite::Error) -> String {
    format!("vulnerability catalog SQLite: {e}")
}

fn encode<T: Serialize>(v: &T) -> Result<String, String> {
    serde_json::to_string(v).map_err(|e| format!("catalog metadata: {e}"))
}

fn decode<T: DeserializeOwned>(s: String) -> Result<T, String> {
    serde_json::from_str(&s).map_err(|e| format!("catalog metadata: {e}"))
}

/// Concurrent first-open connections can race the journal-mode transition, for
/// which SQLite may return BUSY immediately instead of invoking its busy handler.
/// Retry only transient lock errors, with the same bounded startup budget.
fn enable_wal(db: &Connection) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let result = db.pragma_query_value(None, "journal_mode", |r| r.get::<_, String>(0)).and_then(|mode| {
            if mode == "wal" {
                Ok(mode)
            } else {
                db.query_row("PRAGMA journal_mode=WAL", [], |r| r.get::<_, String>(0))
            }
        });
        match result {
            Ok(mode) if mode == "wal" => return Ok(()),
            Ok(mode) if Instant::now() >= deadline => {
                return Err(format!("catalog could not enable WAL (journal mode {mode})"));
            }
            Err(e)
                if !matches!(
                    e.sqlite_error_code(),
                    Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
                ) || Instant::now() >= deadline =>
            {
                return Err(sql(e))
            }
            _ => std::thread::sleep(Duration::from_millis(20)),
        }
    }
}

pub(super) fn open(home: &Path) -> Result<Connection, String> {
    let root = dir(home);
    fs::create_dir_all(&root).map_err(|e| format!("can't create catalog directory: {e}"))?;
    let path = root.join("catalog.sqlite3");
    if !file_exists(&path)? && any_sidecar(&root)? && !file_exists(&path)? {
        return Err(ORPHANED_SIDECARS.into());
    }
    // Local edits can contain private notes. Do not broaden restrictive permissions.
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    match options.open(&path) {
        Ok(_) => (),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
        Err(e) => return Err(format!("cannot create catalog: {e}")),
    }
    if !fs::symlink_metadata(&path).map_err(|e| e.to_string())?.is_file() {
        return Err("catalog path is not a regular file".into());
    }
    let mut db = Connection::open(path).map_err(sql)?;
    db.busy_timeout(Duration::from_secs(15)).map_err(sql)?;
    db.pragma_update(None, "foreign_keys", "ON").map_err(sql)?;
    // WAL allows readers to keep a consistent snapshot while an update publishes a batch.
    enable_wal(&db)?;
    // Readers under the agent filesystem policy cannot create WAL/SHM files.
    // SQLite's supported persistent-WAL control keeps both after the writer closes,
    // while allowing the usual checkpoint and subsequent concurrent snapshots.
    let mut persist = 1;
    db.file_control(Some("main"), FileControl::PersistWal(&mut persist)).map_err(sql)?;
    let version: i32 = db.pragma_query_value(None, "user_version", |r| r.get(0)).map_err(sql)?;
    if version == VERSION {
        return Ok(db);
    }
    if version != 0 {
        return Err(format!("unsupported vulnerability catalog schema {version}"));
    }
    // Recheck after obtaining the write lock: a second process may have initialized the schema.
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate).map_err(sql)?;
    let version: i32 = tx.pragma_query_value(None, "user_version", |r| r.get(0)).map_err(sql)?;
    if version == 0 {
        tx.execute_batch(SCHEMA).map_err(sql)?;
        tx.pragma_update(None, "user_version", VERSION).map_err(sql)?;
    } else if version != VERSION {
        return Err(format!("unsupported vulnerability catalog schema {version}"));
    }
    tx.commit().map_err(sql)?;
    Ok(db)
}

const PREPARE_REQUIRED: &str =
    "vulnerability catalog needs initialization or repair; open the Security panel or explicitly run the authorized catalog update";
const ORPHANED_SIDECARS: &str =
    "vulnerability catalog database is missing while SQLite sidecars exist; restore the complete catalog before continuing";

fn file_exists(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => Ok(true),
        Ok(_) => Err(format!("catalog path is not a regular file: {}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!("cannot read catalog path {}: {e}", path.display())),
    }
}

fn any_sidecar(root: &Path) -> Result<bool, String> {
    Ok(file_exists(&root.join("catalog.sqlite3-wal"))? || file_exists(&root.join("catalog.sqlite3-shm"))?)
}

fn open_read_only(home: &Path) -> Result<Connection, String> {
    let root = dir(home);
    let path = root.join("catalog.sqlite3");
    let db = if !file_exists(&path)? {
        if any_sidecar(&root)? {
            return Err(ORPHANED_SIDECARS.into());
        }
        // A virgin home is logically empty. Never create a database, directory,
        // or sidecar just to answer a read-only query.
        let db = Connection::open_in_memory().map_err(sql)?;
        db.execute_batch(SCHEMA).map_err(sql)?;
        db
    } else {
        // Existing WAL/SHM files are required for a read-only WAL database.
        // Do not let SQLite create them implicitly, even when the caller
        // happens to have writable filesystem permissions.
        if !file_exists(&root.join("catalog.sqlite3-wal"))? || !file_exists(&root.join("catalog.sqlite3-shm"))? {
            return Err(PREPARE_REQUIRED.into());
        }
        let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)
            .map_err(|e| format!("cannot open catalog read-only: {e}; {PREPARE_REQUIRED}"))?;
        db.busy_timeout(Duration::from_secs(15)).map_err(sql)?;
        let version: i32 = db
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .map_err(|e| format!("cannot read catalog schema: {e}; {PREPARE_REQUIRED}"))?;
        if version == 0 {
            return Err(PREPARE_REQUIRED.into());
        }
        if version != VERSION {
            return Err(format!("unsupported vulnerability catalog schema {version}"));
        }
        db
    };
    // Keep transient sorting/intersection tables in memory, so an ordinary
    // read doesn't require a writable SQLite temporary directory either.
    db.pragma_update(None, "temp_store", "MEMORY").map_err(sql)?;
    db.pragma_update(None, "query_only", "ON").map_err(sql)?;
    Ok(db)
}

/// Explicit preparation for a trusted desktop entry point, or an authorized write.
/// Normal catalog reads do not perform this operation.
pub(super) fn prepare(home: &Path) -> Result<(), String> {
    // The panel polls status. Do not reopen a healthy catalog read/write on
    // every poll. This trusted entry point may repair an incomplete
    // catalog (ordinary read-only consumers never fall back to a writer).
    if open_read_only(home).is_ok() {
        Ok(())
    } else {
        open(home).map(drop)
    }
}

pub(super) fn read<T>(home: &Path, f: impl FnOnce(&Connection) -> Result<T, String>) -> Result<T, String> {
    let mut db = open_read_only(home)?;
    let tx = db.transaction().map_err(sql)?;
    let result = f(&tx)?;
    tx.commit().map_err(sql)?;
    Ok(result)
}

pub(super) fn write<T>(home: &Path, f: impl FnOnce(&Connection) -> Result<T, String>) -> Result<T, String> {
    let mut db = open(home)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate).map_err(sql)?;
    let result = f(&tx)?;
    tx.commit().map_err(sql)?;
    Ok(result)
}

pub(super) fn meta<T: DeserializeOwned + Default>(db: &Connection, key: &str) -> Result<T, String> {
    let payload: Option<String> =
        db.query_row("SELECT value FROM meta WHERE key=?1", [key], |r| r.get(0)).optional().map_err(sql)?;
    payload.map(decode).transpose().map(|v| v.unwrap_or_default())
}

pub(super) fn put_meta<T: Serialize>(db: &Connection, key: &str, value: &T) -> Result<(), String> {
    db.execute(
        "INSERT INTO meta(key,value) VALUES (?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        params![key, encode(value)?],
    )
    .map_err(sql)?;
    Ok(())
}

fn insert_words(db: &Connection, kind: &str, owner: &str, terms: Vec<String>) -> Result<(), String> {
    let mut stmt = db.prepare_cached("INSERT OR IGNORE INTO words(kind,owner,term) VALUES (?1,?2,?3)").map_err(sql)?;
    for term in terms {
        stmt.execute(params![kind, owner, term]).map_err(sql)?;
    }
    Ok(())
}

fn insert_product(db: &Connection, source: &str, record_id: &str, canonical_id: &str, key: &str) -> Result<(), String> {
    let terms = key_words(key);
    let product = key.split(':').nth(1).unwrap_or("").replace('_', " ");
    db.execute(
        "INSERT OR IGNORE INTO product_names VALUES (?1,?2,?3,?4)",
        params![key, product, terms.join(" "), terms.len() as i64],
    )
    .map_err(sql)?;
    insert_words(db, "product", key, terms)?;
    db.execute("INSERT OR IGNORE INTO product_map VALUES (?1,?2,?3,?4)", params![source, record_id, canonical_id, key])
        .map_err(sql)?;
    Ok(())
}

fn insert_record(db: &Connection, source: &str, record_id: &str, v: &Vuln) -> Result<(), String> {
    db.execute(
        "INSERT INTO records(source,record_id,canonical_id,year,has_affected,payload) VALUES (?1,?2,?3,?4,?5,?6)",
        params![source, record_id, v.id, feed_year(&v.id), !v.affected.is_empty(), encode(v)?],
    )
    .map_err(sql)?;
    if source != "mine" {
        for a in &v.affected {
            insert_product(db, source, record_id, &v.id, &a.key())?;
        }
    }
    Ok(())
}

fn replace_record(db: &Connection, source: &str, record_id: &str, v: &Vuln) -> Result<(), String> {
    db.execute("DELETE FROM records WHERE source=?1 AND record_id=?2", params![source, record_id]).map_err(sql)?;
    insert_record(db, source, record_id, v)
}

fn clean_products(db: &Connection) -> Result<(), String> {
    db.execute_batch(
        "DELETE FROM product_names WHERE NOT EXISTS (SELECT 1 FROM product_map WHERE key=product_names.key);
DELETE FROM words WHERE kind='product' AND NOT EXISTS (SELECT 1 FROM product_names WHERE key=words.owner);",
    )
    .map_err(sql)
}

pub(super) fn has_nvd(db: &Connection) -> Result<bool, String> {
    db.query_row("SELECT EXISTS(SELECT 1 FROM records WHERE source='nvd')", [], |r| r.get(0)).map_err(sql)
}
pub(super) fn nvd_count(db: &Connection) -> Result<usize, String> {
    db.query_row("SELECT COUNT(*) FROM records WHERE source='nvd' AND has_affected=1", [], |r| r.get::<_, i64>(0))
        .map(|n| n as usize)
        .map_err(sql)
}
pub(super) fn github_count(db: &Connection) -> Result<usize, String> {
    db.query_row("SELECT COUNT(*) FROM records WHERE source='github'", [], |r| r.get::<_, i64>(0))
        .map(|n| n as usize)
        .map_err(sql)
}
pub(super) fn nvd_year(db: &Connection, year: i32, values: &[Vuln]) -> Result<(), String> {
    db.execute("DELETE FROM records WHERE source='nvd' AND year=?1", [year]).map_err(sql)?;
    for v in values {
        if feed_year(&v.id) != year {
            return Err(format!("NVD entry {} outside feed year {year}", v.id));
        }
        insert_record(db, "nvd", &v.id, v)?;
    }
    clean_products(db)
}
pub(super) fn nvd_changes(db: &Connection, values: &[Vuln]) -> Result<(), String> {
    for v in values {
        replace_record(db, "nvd", &v.id, v)?;
    }
    clean_products(db)
}
pub(super) fn github_batch(db: &Connection, batch: &BTreeMap<String, Option<Vuln>>) -> Result<(), String> {
    for (id, v) in batch {
        db.execute("DELETE FROM records WHERE source='github' AND record_id=?1", [&id]).map_err(sql)?;
        if let Some(v) = v {
            insert_record(db, "github", &id, &v)?;
        }
    }
    clean_products(db)
}
pub(super) fn alias(db: &Connection, id: &str) -> Result<Option<String>, String> {
    db.query_row("SELECT canonical_id FROM records WHERE source='github' AND record_id=?1", [id], |r| r.get(0))
        .optional()
        .map_err(sql)
}
pub(super) fn mine_write(db: &Connection, v: &Vuln) -> Result<(), String> {
    replace_record(db, "mine", &v.id, v)
}
pub(super) fn record(db: &Connection, source: &str, id: &str) -> Result<Option<Vuln>, String> {
    let p: Option<String> = db
        .query_row("SELECT payload FROM records WHERE source=?1 AND record_id=?2", params![source, id], |r| r.get(0))
        .optional()
        .map_err(sql)?;
    p.map(decode).transpose()
}
fn payloads<T: DeserializeOwned>(db: &Connection, query: &str, args: impl rusqlite::Params) -> Result<Vec<T>, String> {
    let mut stmt = db.prepare(query).map_err(sql)?;
    let mut rows = stmt.query(args).map_err(sql)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().map_err(sql)? {
        out.push(decode(row.get(0).map_err(sql)?)?);
    }
    Ok(out)
}
fn placeholders(n: usize) -> String {
    vec!["?"; n].join(",")
}

pub(super) fn records(db: &Connection, source: &str, ids: &[String]) -> Result<Vec<Vuln>, String> {
    let mut out = vec![];
    for chunk in ids.chunks(CHUNK) {
        let query = format!(
            "SELECT payload FROM records WHERE source=? AND canonical_id IN ({}) ORDER BY canonical_id, record_id",
            placeholders(chunk.len())
        );
        let args = std::iter::once(source).chain(chunk.iter().map(String::as_str));
        out.extend(payloads::<Vuln>(db, &query, params_from_iter(args))?);
    }
    Ok(out)
}
pub(super) fn has_mine(db: &Connection) -> Result<bool, String> {
    db.query_row("SELECT EXISTS(SELECT 1 FROM records WHERE source='mine')", [], |r| r.get(0)).map_err(sql)
}

fn insert_kev(db: &Connection, k: &Kev, seq: usize) -> Result<(), String> {
    db.execute("INSERT INTO kev VALUES (?1,?2,?3)", params![k.cve, encode(k)?, seq as i64]).map_err(sql)?;
    insert_words(db, "kev", &k.cve, words(&format!("{} {}", k.vendor, k.product)))
}
pub(super) fn replace_kev(db: &Connection, values: &[Kev]) -> Result<(), String> {
    db.execute_batch("DELETE FROM kev; DELETE FROM words WHERE kind='kev'").map_err(sql)?;
    for (i, k) in values.iter().enumerate() {
        insert_kev(db, k, i)?;
    }
    Ok(())
}
fn insert_edb(db: &Connection, e: &Edb, seq: usize) -> Result<(), String> {
    db.execute("INSERT INTO edb VALUES (?1,?2,?3)", params![e.id, encode(e)?, seq as i64]).map_err(sql)?;
    for c in &e.cves {
        db.execute("INSERT OR IGNORE INTO edb_cve VALUES (?1,?2)", params![e.id, c]).map_err(sql)?;
    }
    insert_words(db, "edb", &e.id, words(&e.title))
}
pub(super) fn replace_edb(db: &Connection, values: &[Edb]) -> Result<(), String> {
    db.execute_batch("DELETE FROM edb; DELETE FROM words WHERE kind='edb'").map_err(sql)?;
    for (i, e) in values.iter().enumerate() {
        insert_edb(db, e, i)?;
    }
    Ok(())
}
pub(super) fn kev_for(db: &Connection, ids: &[String]) -> Result<Vec<Kev>, String> {
    let mut out = vec![];
    for ids in ids.chunks(CHUNK) {
        let q = format!("SELECT payload FROM kev WHERE cve IN ({}) ORDER BY seq", placeholders(ids.len()));
        out.extend(payloads::<Kev>(db, &q, params_from_iter(ids))?);
    }
    Ok(out)
}
pub(super) fn edb_for(db: &Connection, ids: &[String]) -> Result<Vec<Edb>, String> {
    let mut out = vec![];
    let mut seen = HashSet::new();
    for ids in ids.chunks(CHUNK) {
        let q=format!("SELECT e.seq,e.payload FROM edb e JOIN (SELECT DISTINCT id FROM edb_cve WHERE cve IN ({})) c ON c.id=e.id ORDER BY e.seq",placeholders(ids.len()));
        let mut stmt = db.prepare(&q).map_err(sql)?;
        let mut rows = stmt.query(params_from_iter(ids)).map_err(sql)?;
        while let Some(row) = rows.next().map_err(sql)? {
            let e: Edb = decode(row.get(1).map_err(sql)?)?;
            if seen.insert(e.id.clone()) {
                out.push((row.get::<_, i64>(0).map_err(sql)?, e));
            }
        }
    }
    out.sort_by_key(|(seq, _)| *seq);
    Ok(out.into_iter().map(|(_, e)| e).collect())
}
pub(super) fn edb_one(db: &Connection, id: &str) -> Result<Option<Edb>, String> {
    let p: Option<String> =
        db.query_row("SELECT payload FROM edb WHERE id=?1", [id], |r| r.get(0)).optional().map_err(sql)?;
    p.map(decode).transpose()
}
pub(super) fn kev_ids(db: &Connection) -> Result<Vec<String>, String> {
    let mut stmt = db.prepare("SELECT cve FROM kev ORDER BY seq DESC").map_err(sql)?;
    let result = stmt.query_map([], |r| r.get(0)).map_err(sql)?.collect::<rusqlite::Result<Vec<_>>>().map_err(sql);
    result
}
pub(super) fn exploit_ids(db: &Connection) -> Result<Vec<String>, String> {
    let mut stmt = db
        .prepare(
            "SELECT c.cve FROM edb_cve c JOIN edb e ON e.id=c.id GROUP BY c.cve ORDER BY MAX(e.seq) DESC LIMIT 500",
        )
        .map_err(sql)?;
    let result = stmt.query_map([], |r| r.get(0)).map_err(sql)?.collect::<rusqlite::Result<Vec<_>>>().map_err(sql);
    result
}

// Prefix intersection uses the (kind, term, owner) index. Values are parameters, not SQL syntax.
fn word_query(kind: &str, qw: &[String]) -> Result<(String, Vec<String>), String> {
    if qw.is_empty() || qw.len() > 32 || qw.iter().any(|w| w.len() > 256) {
        return Err("catalog product query is too long or empty".into());
    }
    let mut args = vec![];
    let mut clauses = vec![];
    for w in qw {
        clauses.push("SELECT owner FROM words WHERE kind=? AND term>=? AND term<?");
        args.extend([kind.to_owned(), w.clone(), format!("{w}\u{10ffff}")]);
    }
    Ok((clauses.join(" INTERSECT "), args))
}
pub(super) fn matching_products(db: &Connection, qw: &[String]) -> Result<Vec<String>, String> {
    let (q, mut args) = word_query("product", qw)?;
    let joined = qw.join(" ");
    args.extend([joined.clone(), joined]);
    let sqlq=format!("WITH hits(owner) AS ({q}), grouped AS (SELECT p.key, COUNT(DISTINCT p.canonical_id) AS n FROM product_index p JOIN hits h ON p.raw_key=h.owner GROUP BY p.key) SELECT g.key FROM grouped g JOIN product_names n ON n.key=g.key ORDER BY (n.product_norm<>?), (n.words_norm<>?), n.word_count, g.n DESC, g.key LIMIT {MAX_KEYS}");
    let mut stmt = db.prepare(&sqlq).map_err(sql)?;
    let result = stmt
        .query_map(params_from_iter(args), |r| r.get(0))
        .map_err(sql)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sql);
    result
}
pub(super) fn product_pages(
    db: &Connection,
    keys: &[String],
    mut visit: impl FnMut(&[String]) -> Result<(), String>,
) -> Result<(), String> {
    if keys.is_empty() {
        return Ok(());
    }
    // Match the view's namespace-free alias rule, then use the indexed raw product keys
    // for pagination instead of rescanning a CASE expression over the whole catalog.
    let mut raw: BTreeSet<String> = keys.iter().cloned().collect();
    for key in keys {
        if let Some((vendor, product)) = key.split_once(':') {
            if vendor == product
                && db
                    .query_row("SELECT EXISTS(SELECT 1 FROM product_map WHERE key=?1 AND source='nvd')", [key], |r| {
                        r.get::<_, bool>(0)
                    })
                    .map_err(sql)?
            {
                raw.insert(format!(":{product}"));
            }
        }
    }
    // Stream one SQL result cursor, reusing the indexed candidate set instead of
    // reconstructing and sorting the DISTINCT matches for each output chunk.
    let q = format!(
        "SELECT DISTINCT canonical_id FROM product_map WHERE key IN ({}) ORDER BY canonical_id",
        placeholders(raw.len())
    );
    let mut stmt = db.prepare(&q).map_err(sql)?;
    let mut rows = stmt.query(params_from_iter(raw.iter())).map_err(sql)?;
    let mut page = Vec::with_capacity(CHUNK);
    while let Some(row) = rows.next().map_err(sql)? {
        page.push(row.get::<_, String>(0).map_err(sql)?);
        if page.len() == CHUNK {
            visit(&page)?;
            page.clear();
        }
    }
    if !page.is_empty() {
        visit(&page)?;
    }
    Ok(())
}
pub(super) fn products(db: &Connection, n: usize) -> Result<Vec<(String, usize)>, String> {
    let mut stmt = db
        .prepare(
            "SELECT key,COUNT(DISTINCT canonical_id) AS n FROM product_index GROUP BY key ORDER BY n DESC,key LIMIT ?1",
        )
        .map_err(sql)?;
    let result = stmt
        .query_map([n.min(500) as i64], |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as usize)))
        .map_err(sql)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sql);
    result
}
fn matching_rows<T: DeserializeOwned>(
    db: &Connection,
    qw: &[String],
    kind: &str,
    table: &str,
    key: &str,
    mut visit: impl FnMut(T) -> Result<(), String>,
) -> Result<(), String> {
    let (q, args) = word_query(kind, qw)?;
    // Execute the indexed prefix intersection and sort once. Streaming a single
    // cursor keeps decoded memory bounded even when many titles match, while
    // visitors may issue nested reads against the same snapshot.
    let query = format!("SELECT payload FROM {table} WHERE {key} IN ({q}) ORDER BY seq");
    let mut stmt = db.prepare(&query).map_err(sql)?;
    let mut rows = stmt.query(params_from_iter(args)).map_err(sql)?;
    while let Some(row) = rows.next().map_err(sql)? {
        visit(decode::<T>(row.get(0).map_err(sql)?)?)?;
    }
    Ok(())
}
pub(super) fn matching_kev(
    db: &Connection,
    qw: &[String],
    visit: impl FnMut(Kev) -> Result<(), String>,
) -> Result<(), String> {
    matching_rows(db, qw, "kev", "kev", "cve", visit)
}
pub(super) fn matching_edb(
    db: &Connection,
    qw: &[String],
    visit: impl FnMut(Edb) -> Result<(), String>,
) -> Result<(), String> {
    matching_rows(db, qw, "edb", "edb", "id", visit)
}

pub(super) fn mine_pages(db: &Connection, mut visit: impl FnMut(Vuln) -> Result<(), String>) -> Result<(), String> {
    let mut after = String::new();
    loop {
        let q =
            format!("SELECT payload FROM records WHERE source='mine' AND record_id>? ORDER BY record_id LIMIT {CHUNK}");
        let page = payloads::<Vuln>(db, &q, [&after])?;
        let len = page.len();
        for v in page {
            after = v.id.clone();
            visit(v)?;
        }
        if len < CHUNK {
            break;
        }
    }
    Ok(())
}

pub(super) fn next_own_id(db: &Connection) -> Result<String, String> {
    let n:Option<i64>=db.query_row(
        "SELECT MAX(CAST(substr(record_id,3) AS INTEGER)) FROM records WHERE source='mine' AND record_id GLOB 'V-[0-9]*' AND substr(record_id,3) NOT GLOB '*[^0-9]*'",
        [],|r|r.get(0)).map_err(sql)?;
    let n = u32::try_from(n.unwrap_or(0))
        .ok()
        .and_then(|n| n.checked_add(1))
        .ok_or("local vulnerability id limit reached")?;
    Ok(format!("V-{n:04}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pretend(id: &str, product: &str) -> Vuln {
        Vuln {
            id: id.into(),
            title: format!("Synthetic catalog entry {product}"),
            source: "nvd".into(),
            affected: vec![Affected {
                vendor: "example".into(),
                product: product.into(),
                start: "1.0".into(),
                end: "2.0".into(),
                end_excl: true,
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    #[test]
    fn virgin_reads_create_no_files_and_existing_catalog_uses_read_only_connection() {
        let tmp = tempfile::tempdir().unwrap();
        let h = tmp.path();
        let root = dir(h);
        assert_eq!(super::super::status(h).unwrap().sources.len(), SOURCES.len());
        assert!(super::super::is_empty(h).unwrap());
        assert_eq!(super::super::search(h, &Query::default()).unwrap().total, 0);
        assert!(!root.exists());
        // Other files in the home are not part of the catalog and must be ignored.
        fs::create_dir_all(&root).unwrap();
        let unrelated = root.join("unrelated.fixture");
        fs::write(&unrelated, b"leave unchanged").unwrap();
        assert!(super::super::is_empty(h).unwrap());
        assert!(!root.join("catalog.sqlite3").exists());
        let v = pretend("CVE-2099-0008", "specific");
        write(h, |db| nvd_year(db, 2099, std::slice::from_ref(&v))).unwrap();
        assert_eq!(fs::read(&unrelated).unwrap(), b"leave unchanged");
        let db_path = root.join("catalog.sqlite3");
        let wal = root.join("catalog.sqlite3-wal");
        let shm = root.join("catalog.sqlite3-shm");
        assert!(wal.is_file() && shm.is_file(), "writer must retain both sidecars");
        let bytes = fs::read(&db_path).unwrap();
        read(h, |db| {
            assert!(db.is_readonly("main").map_err(sql)?);
            assert!(db.execute("DELETE FROM records", []).is_err());
            assert_eq!(record(db, "nvd", &v.id)?.unwrap(), v);
            Ok(())
        })
        .unwrap();
        assert_eq!(fs::read(&db_path).unwrap(), bytes);

        // If sidecars were manually removed, fail explicitly rather than let a
        // read-only operation recreate them or treat the catalog as empty.
        fs::remove_file(&wal).unwrap();
        fs::remove_file(&shm).unwrap();
        assert!(super::super::status(h).unwrap_err().contains("initialization or repair"));
        assert!(!wal.exists() && !shm.exists());
        prepare(h).unwrap();
        assert_eq!(super::super::get(h, &v.id).unwrap(), v);
    }

    #[cfg(unix)]
    #[test]
    fn initialized_catalog_reads_work_without_filesystem_write_permission() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let h = tmp.path();
        let root = dir(h);
        let v = pretend("CVE-2099-0009", "readonly");
        write(h, |db| nvd_year(db, 2099, std::slice::from_ref(&v))).unwrap();
        let paths = ["catalog.sqlite3", "catalog.sqlite3-wal", "catalog.sqlite3-shm"].map(|f| root.join(f));
        for path in &paths {
            fs::set_permissions(path, fs::Permissions::from_mode(0o400)).unwrap();
        }
        fs::set_permissions(&root, fs::Permissions::from_mode(0o500)).unwrap();
        let result = super::super::search(h, &Query { query: "readonly".into(), ..Default::default() });
        let got = super::super::get(h, &v.id);
        let status = super::super::status(h);
        // Restore test fixture permissions even if the read failed.
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
        for path in &paths {
            fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
        }
        assert_eq!(result.unwrap().entries, [v.clone()]);
        assert_eq!(got.unwrap(), v);
        assert_eq!(status.unwrap().sources.len(), SOURCES.len());
    }

    #[test]
    fn catalog_preserves_sources_aliases_ranges_and_local_edits() {
        let tmp = tempfile::tempdir().unwrap();
        let h = tmp.path();
        let root = dir(h);
        let id = "CVE-2099-0001";
        let nvd = pretend(id, "widget");
        let ghsa = "GHSA-aaaa-bbbb-cccc";
        let gh = Vuln { ghsa: vec![ghsa.into()], source: "github".into(), ..pretend(id, "widget") };
        let overlay =
            Vuln { id: id.into(), notes: "person's synthetic note".into(), by: YOU.into(), ..Default::default() };
        let own = Vuln { id: "V-0007".into(), source: YOU.into(), ..pretend("V-0007", "local") };
        let kev = Kev { cve: id.into(), vendor: "example".into(), product: "widget".into(), ..Default::default() };
        let edb = Edb {
            id: "synthetic-pointer".into(),
            title: "Example widget catalogue pointer".into(),
            cves: vec![id.into()],
            ..Default::default()
        };
        write(h, |db| {
            nvd_year(db, 2099, std::slice::from_ref(&nvd))?;
            github_batch(db, &BTreeMap::from([(ghsa.to_string(), Some(gh))]))?;
            mine_write(db, &overlay)?;
            mine_write(db, &own)?;
            replace_kev(db, &[kev])?;
            replace_edb(db, &[edb])?;
            put_meta(db, "github_state", &serde_json::json!({"since":"2099-01-01","complete":true}))?;
            put_meta(
                db,
                "status",
                &Status {
                    sources: vec![SourceStatus { name: "nvd".into(), updated: 1.0, count: 1, ..Default::default() }],
                    ..Default::default()
                },
            )?;
            assert!(!db.prepare("PRAGMA foreign_key_check").map_err(sql)?.exists([]).map_err(sql)?);
            let check: String = db.query_row("PRAGMA quick_check", [], |r| r.get(0)).map_err(sql)?;
            assert_eq!(check, "ok");
            Ok(())
        })
        .unwrap();
        let v = super::super::get(h, ghsa).unwrap();
        assert_eq!(v.id, id);
        assert_eq!(v.source, "nvd");
        assert_eq!(v.ghsa, [ghsa]);
        assert_eq!(v.notes, "person's synthetic note");
        assert!(v.known_exploited.is_some());
        assert_eq!(v.exploits[0].id, "synthetic-pointer");
        assert_eq!(super::super::get(h, "V-0007").unwrap(), own);
        assert_eq!(
            super::super::search(h, &Query { query: "widget 1.5".into(), ..Default::default() }).unwrap().total,
            1
        );
        assert_eq!(
            super::super::search(h, &Query { query: "widget 2.0".into(), ..Default::default() }).unwrap().total,
            0
        );
        assert_eq!(super::super::status(h).unwrap().source("nvd").updated, 1.0);
        assert_eq!(read(h, |db| meta::<serde_json::Value>(db, "github_state")).unwrap()["since"], "2099-01-01");
        assert!(root.join("catalog.sqlite3").is_file());
        let changed = super::super::write(
            h,
            Change { id: id.into(), notes: "updated only in SQLite".into(), ..Default::default() },
            YOU,
            false,
        )
        .unwrap();
        assert_eq!(changed.notes, "updated only in SQLite");
        // Reopening reads the committed edit and its source records.
        assert_eq!(super::super::get(h, id).unwrap().notes, "updated only in SQLite");
    }

    #[test]
    fn orphaned_sidecars_and_unsupported_schema_are_not_replaced() {
        let tmp = tempfile::tempdir().unwrap();
        let h = tmp.path();
        let root = dir(h);
        fs::create_dir_all(&root).unwrap();
        let wal = root.join("catalog.sqlite3-wal");
        let path = root.join("catalog.sqlite3");
        let marker = b"synthetic orphaned sidecar";
        fs::write(&wal, marker).unwrap();
        assert!(super::super::status(h).unwrap_err().contains("database is missing"));
        assert!(prepare(h).unwrap_err().contains("database is missing"));
        assert!(write(h, |_| Ok(())).unwrap_err().contains("database is missing"));
        assert!(!path.exists());
        assert_eq!(fs::read(&wal).unwrap(), marker);
        fs::remove_file(&wal).unwrap();

        // A newer schema is never silently reinitialized or queried as empty.
        write(h, |db| db.pragma_update(None, "user_version", VERSION + 1).map_err(sql)).unwrap();
        assert!(super::super::status(h).unwrap_err().contains("unsupported vulnerability catalog schema"));
        assert!(prepare(h).unwrap_err().contains("unsupported vulnerability catalog schema"));
        assert!(write(h, |_| Ok(())).unwrap_err().contains("unsupported vulnerability catalog schema"));
        let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let version: i32 = db.pragma_query_value(None, "user_version", |r| r.get(0)).unwrap();
        assert_eq!(version, VERSION + 1);
    }

    #[test]
    fn replacing_a_year_is_atomic_with_products_and_reader_snapshots() {
        let tmp = tempfile::tempdir().unwrap();
        let h = tmp.path();
        let old = pretend("CVE-2099-0003", "old");
        let new = pretend("CVE-2099-0004", "new");
        write(h, |db| nvd_year(db, 2099, std::slice::from_ref(&old))).unwrap();
        let wrong_year = pretend("CVE-2098-0005", "wrong");
        assert!(write(h, |db| nvd_year(db, 2099, &[new.clone(), wrong_year])).is_err());
        assert_eq!(super::super::products(h, 12).unwrap(), [("example:old".into(), 1)]);
        read(h, |db| {
            assert!(record(db, "nvd", &old.id)?.is_some());
            write(h, |writer| nvd_year(writer, 2099, std::slice::from_ref(&new)))?;
            assert!(record(db, "nvd", &old.id)?.is_some());
            assert!(record(db, "nvd", &new.id)?.is_none());
            Ok(())
        })
        .unwrap();
        assert_eq!(super::super::products(h, 12).unwrap(), [("example:new".into(), 1)]);
        assert!(super::super::get(h, &old.id).is_err());
        assert_eq!(super::super::get(h, &new.id).unwrap(), new);
    }

    #[test]
    fn broad_matches_stream_every_record_once_with_bounded_product_batches() {
        let tmp = tempfile::tempdir().unwrap();
        let h = tmp.path();
        let count = CHUNK * 2 + 17;
        let values: Vec<_> = (0..count).map(|i| pretend(&format!("CVE-2099-{:04}", i + 1), "widget")).collect();
        let pointers: Vec<_> = (0..count)
            .map(|i| Edb {
                id: format!("synthetic-{i:04}"),
                title: "Example widget synthetic pointer".into(),
                cves: vec![values[i].id.clone()],
                ..Default::default()
            })
            .collect();
        write(h, |db| {
            nvd_year(db, 2099, &values)?;
            replace_edb(db, &pointers)
        })
        .unwrap();
        read(h, |db| {
            let matched = matching_products(db, &words("widget"))?;
            let mut ids = vec![];
            product_pages(db, &matched, |page| {
                assert!(page.len() <= CHUNK);
                ids.extend_from_slice(page);
                Ok(())
            })?;
            assert_eq!(ids, values.iter().map(|v| v.id.clone()).collect::<Vec<_>>());
            let mut seen = vec![];
            matching_edb(db, &words("widget"), |e| {
                // Nested read on the same transaction while the streaming cursor is open.
                assert!(record(db, "nvd", &e.cves[0])?.is_some());
                seen.push(e.id);
                Ok(())
            })?;
            assert_eq!(seen, pointers.iter().map(|e| e.id.clone()).collect::<Vec<_>>());
            Ok(())
        })
        .unwrap();
        let found = super::super::search(h, &Query { query: "widget".into(), limit: 3, ..Default::default() }).unwrap();
        assert_eq!(found.total, count);
        assert_eq!(found.entries.len(), 3);
    }

    #[test]
    fn concurrent_local_ids_and_expired_refresh_leases_are_safe() {
        let tmp = tempfile::tempdir().unwrap();
        let h = tmp.path().to_path_buf();
        let workers: Vec<_> = (0..2)
            .map(|i| {
                let h = h.clone();
                std::thread::spawn(move || {
                    super::super::write(
                        &h,
                        Change {
                            title: format!("Synthetic local entry {i}"),
                            affected: vec![Affected {
                                vendor: "example".into(),
                                product: "local".into(),
                                ..Default::default()
                            }],
                            ..Default::default()
                        },
                        YOU,
                        true,
                    )
                    .unwrap()
                    .id
                })
            })
            .collect();
        let mut ids: Vec<_> = workers.into_iter().map(|w| w.join().unwrap()).collect();
        ids.sort();
        assert_eq!(ids, ["V-0001", "V-0002"]);
        let (first, _) = begin_update(&h).unwrap().unwrap();
        assert!(begin_update(&h).unwrap().is_none());
        write(&h, |db| {
            put_meta(db, "refresh_lease", &RefreshLease { token: first.clone(), heartbeat: now() - 7201.0 })
        })
        .unwrap();
        let (second, _) = begin_update(&h).unwrap().unwrap();
        assert_ne!(first, second);
        assert!(publish(&h, &first, |db| put_meta(db, "synthetic", &1)).is_err());
        publish(&h, &second, |db| put_meta(db, "synthetic", &2)).unwrap();
        assert_eq!(read(&h, |db| meta::<i32>(db, "synthetic")).unwrap(), 2);
    }
}
