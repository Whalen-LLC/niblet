use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, RwLock};
use std::time::Duration;

use rusqlite::{Connection, ErrorCode, OpenFlags, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::api_keys::{self, ApiKeyInfo, ApiKeyScope, MintedApiKey};
use crate::error::{Error, Result};
use crate::events::{self, Event, EventQuery, NewEvent};
use crate::now_rfc3339;
use crate::query::{self, QueryResult, ReadSqlOptions};
use crate::rows::{self, Row, RowQuery};
use crate::schema::{
    self, CURRENT_SCHEMA_VERSION, ColumnDef, DB_FILE, TableDef, TableInfo, open_rw_connection,
    read_user_version,
};
use crate::templates::{
    README_FILE, SOUL_FILE, VIEW_FILE, render_readme, render_soul, render_view,
};
use crate::validate::{resolve_read_path, resolve_write_path, validate_slug};
use crate::wakeups::{self, NewWakeup, UpdateWakeup, Wakeup, WakeupRun};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocSummary {
    pub id: String,
    pub slug: String,
    pub title: String,
    pub description: String,
    pub schema_version: u32,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DbFileIdentity {
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
    #[cfg(not(unix))]
    len: u64,
}

impl DbFileIdentity {
    fn from_metadata(meta: &fs::Metadata) -> Self {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            Self {
                dev: meta.dev(),
                ino: meta.ino(),
            }
        }
        #[cfg(not(unix))]
        {
            Self { len: meta.len() }
        }
    }
}

struct CachedDoc {
    doc: Arc<SmartDoc>,
    identity: DbFileIdentity,
}

#[derive(Clone)]
pub struct Store {
    root: PathBuf,
    cache: Arc<RwLock<HashMap<String, CachedDoc>>>,
}

impl fmt::Debug for Store {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Store").field("root", &self.root).finish()
    }
}

impl Store {
    pub fn open(root: impl AsRef<Path>) -> Result<Self> {
        let root = root.as_ref().to_path_buf();
        fs::create_dir_all(&root)?;
        Ok(Self {
            root,
            cache: Arc::new(RwLock::new(HashMap::new())),
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn create_doc(&self, slug: &str, title: &str, description: &str) -> Result<SmartDoc> {
        validate_slug(slug)?;
        fs::create_dir_all(&self.root)?;

        let doc_dir = self.root.join(slug);
        match fs::create_dir(&doc_dir) {
            Ok(()) => {}
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                return Err(Error::DocAlreadyExists(slug.to_string()));
            }
            Err(e) => return Err(Error::Io(e)),
        }

        match init_doc_dir(&doc_dir, slug, title, description) {
            Ok(doc) => Ok(doc),
            Err(err) => {
                let _ = fs::remove_dir_all(&doc_dir);
                Err(err)
            }
        }
    }

    pub fn open_doc(&self, slug: &str) -> Result<SmartDoc> {
        validate_slug(slug)?;
        let (doc_dir, db_path, _) = self.stat_doc_db(slug)?;
        open_doc_at(slug, doc_dir, db_path)
    }

    pub fn open_cached(&self, slug: &str) -> Result<Arc<SmartDoc>> {
        validate_slug(slug)?;
        let (doc_dir, db_path, identity) = match self.stat_doc_db(slug) {
            Ok(found) => found,
            Err(Error::DocNotFound(missing)) => {
                let mut cache = self.cache.write().unwrap_or_else(|e| e.into_inner());
                cache.remove(slug);
                return Err(Error::DocNotFound(missing));
            }
            Err(err) => return Err(err),
        };

        {
            let cache = self.cache.read().unwrap_or_else(|e| e.into_inner());
            if let Some(entry) = cache.get(slug)
                && entry.identity == identity
            {
                return Ok(Arc::clone(&entry.doc));
            }
        }

        let mut cache = self.cache.write().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = cache.get(slug)
            && entry.identity == identity
        {
            return Ok(Arc::clone(&entry.doc));
        }

        let doc = Arc::new(open_doc_at(slug, doc_dir, db_path)?);
        cache.insert(
            slug.to_string(),
            CachedDoc {
                doc: Arc::clone(&doc),
                identity,
            },
        );
        Ok(doc)
    }

    pub fn list_docs(&self) -> Result<Vec<DocSummary>> {
        let entries = match fs::read_dir(&self.root) {
            Ok(rd) => rd,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(Error::Io(e)),
        };

        let mut summaries = Vec::new();
        for entry in entries {
            let entry = entry?;
            let file_type = entry.file_type()?;
            if file_type.is_symlink() || !file_type.is_dir() {
                continue;
            }
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if validate_slug(&name).is_err() {
                continue;
            }
            if let Some(summary) = inspect_doc_summary_ro(&entry.path(), &name)? {
                summaries.push(summary);
            }
        }

        summaries.sort_by(|a, b| a.slug.cmp(&b.slug));
        Ok(summaries)
    }

    pub fn delete_doc(&self, slug: &str) -> Result<()> {
        validate_slug(slug)?;
        let mut cache = self.cache.write().unwrap_or_else(|e| e.into_inner());
        drop(cache.remove(slug));

        let doc_dir = self.root.join(slug);
        let meta = match fs::symlink_metadata(&doc_dir) {
            Ok(m) => m,
            Err(e) if e.kind() == ErrorKind::NotFound => {
                return Err(Error::DocNotFound(slug.to_string()));
            }
            Err(e) => return Err(Error::Io(e)),
        };
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err(Error::DocNotFound(slug.to_string()));
        }
        fs::remove_dir_all(&doc_dir)?;
        Ok(())
    }

    fn stat_doc_db(&self, slug: &str) -> Result<(PathBuf, PathBuf, DbFileIdentity)> {
        let doc_dir = self.root.join(slug);
        let dir_meta = match fs::symlink_metadata(&doc_dir) {
            Ok(m) => m,
            Err(e) if e.kind() == ErrorKind::NotFound => {
                return Err(Error::DocNotFound(slug.to_string()));
            }
            Err(e) => return Err(Error::Io(e)),
        };
        if dir_meta.file_type().is_symlink() || !dir_meta.is_dir() {
            return Err(Error::DocNotFound(slug.to_string()));
        }

        let db_path = doc_dir.join(DB_FILE);
        let db_meta = match fs::symlink_metadata(&db_path) {
            Ok(m) => m,
            Err(e) if e.kind() == ErrorKind::NotFound => {
                return Err(Error::DocNotFound(slug.to_string()));
            }
            Err(e) => return Err(Error::Io(e)),
        };
        if db_meta.file_type().is_symlink() || !db_meta.is_file() {
            return Err(Error::DocNotFound(slug.to_string()));
        }

        Ok((doc_dir, db_path, DbFileIdentity::from_metadata(&db_meta)))
    }
}

pub struct SmartDoc {
    slug: String,
    dir: PathBuf,
    db_path: PathBuf,
    conn: Mutex<Connection>,
}

impl SmartDoc {
    pub fn slug(&self) -> &str {
        &self.slug
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn db_path(&self) -> &Path {
        &self.db_path
    }

    fn lock_conn(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn metadata(&self) -> Result<DocSummary> {
        let conn = self.lock_conn();
        query_doc_summary(&conn, &self.slug)?.ok_or_else(|| Error::DocNotFound(self.slug.clone()))
    }

    pub fn schema_version(&self) -> Result<u32> {
        let conn = self.lock_conn();
        read_user_version(&conn)
    }

    pub fn list_files(&self) -> Result<Vec<String>> {
        let mut files = Vec::new();
        collect_markdown_files(&self.dir, &self.dir, &mut files)?;
        files.sort();
        Ok(files)
    }

    pub fn read_file(&self, rel_path: &str) -> Result<String> {
        let target = resolve_read_path(&self.dir, rel_path)?;
        Ok(fs::read_to_string(target)?)
    }

    fn prepare_write_target(&self, rel_path: &str) -> Result<(PathBuf, PathBuf)> {
        let target = resolve_write_path(&self.dir, rel_path)?;
        let root = fs::canonicalize(&self.dir)?;

        let parent = target
            .parent()
            .ok_or_else(|| {
                Error::InvalidPath(
                    rel_path.to_string(),
                    "path has no parent directory".to_string(),
                )
            })?
            .to_path_buf();
        fs::create_dir_all(&parent)?;
        if !fs::canonicalize(&parent)?.starts_with(&root) {
            return Err(Error::InvalidPath(
                rel_path.to_string(),
                "parent directory escapes smart doc directory".to_string(),
            ));
        }
        Ok((target, parent))
    }

    pub fn write_file(&self, rel_path: &str, content: &str) -> Result<()> {
        let (target, parent) = self.prepare_write_target(rel_path)?;

        let tmp_name = format!(".niblet-tmp-{}", Uuid::new_v4());
        let tmp_path = parent.join(tmp_name);
        if let Err(err) = fs::write(&tmp_path, content) {
            let _ = fs::remove_file(&tmp_path);
            return Err(Error::Io(err));
        }
        if let Err(err) = fs::rename(&tmp_path, &target) {
            let _ = fs::remove_file(&tmp_path);
            return Err(Error::Io(err));
        }
        Ok(())
    }

    pub fn create_file(&self, rel_path: &str, content: &str) -> Result<()> {
        let (target, _) = self.prepare_write_target(rel_path)?;
        let mut file = match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)
        {
            Ok(file) => file,
            Err(err) if err.kind() == ErrorKind::AlreadyExists => {
                return Err(Error::FileAlreadyExists(rel_path.to_string()));
            }
            Err(err) => return Err(Error::Io(err)),
        };
        if let Err(err) = file.write_all(content.as_bytes()) {
            let _ = fs::remove_file(&target);
            return Err(Error::Io(err));
        }
        Ok(())
    }

    pub fn list_tables(&self, include_internal: bool) -> Result<Vec<TableInfo>> {
        let conn = self.lock_conn();
        schema::list_tables(&conn, include_internal)
    }

    pub fn create_table(&self, def: &TableDef) -> Result<()> {
        let conn = self.lock_conn();
        schema::create_table(&conn, def)
    }

    pub fn add_column(&self, table: &str, col: &ColumnDef) -> Result<()> {
        let conn = self.lock_conn();
        schema::add_column(&conn, table, col)
    }

    pub fn drop_table(&self, table: &str) -> Result<()> {
        let conn = self.lock_conn();
        schema::drop_table(&conn, table)
    }

    pub fn append_event(&self, event: NewEvent) -> Result<Event> {
        let conn = self.lock_conn();
        events::append_event(&conn, event)
    }

    pub fn list_events(&self, query: &EventQuery) -> Result<Vec<Event>> {
        let conn = self.lock_conn();
        events::list_events(&conn, query)
    }

    pub fn create_wakeup(&self, wakeup: NewWakeup) -> Result<Wakeup> {
        let conn = self.lock_conn();
        wakeups::create_wakeup(&conn, wakeup)
    }

    pub fn list_wakeups(&self) -> Result<Vec<Wakeup>> {
        let conn = self.lock_conn();
        wakeups::list_wakeups(&conn)
    }

    pub fn get_wakeup(&self, id: &str) -> Result<Wakeup> {
        let conn = self.lock_conn();
        wakeups::get_wakeup(&conn, id)
    }

    pub fn update_wakeup(&self, id: &str, patch: UpdateWakeup) -> Result<Wakeup> {
        let mut conn = self.lock_conn();
        wakeups::update_wakeup(&mut conn, id, patch)
    }

    pub fn delete_wakeup(&self, id: &str) -> Result<()> {
        let conn = self.lock_conn();
        wakeups::delete_wakeup(&conn, id)
    }

    pub fn list_due_wakeups(&self, now: Option<&str>) -> Result<Vec<Wakeup>> {
        let mut conn = self.lock_conn();
        wakeups::list_due_wakeups(&mut conn, now)
    }

    pub fn claim_wakeup_run(
        &self,
        wakeup_id: &str,
        lease_seconds: i64,
        now: Option<&str>,
    ) -> Result<WakeupRun> {
        let mut conn = self.lock_conn();
        wakeups::claim_wakeup_run(&mut conn, wakeup_id, lease_seconds, now)
    }

    pub fn complete_wakeup_run(
        &self,
        run_id: &str,
        next_run_at: Option<&str>,
        now: Option<&str>,
    ) -> Result<WakeupRun> {
        let mut conn = self.lock_conn();
        wakeups::complete_wakeup_run(&mut conn, run_id, next_run_at, now)
    }

    pub fn fail_wakeup_run(
        &self,
        run_id: &str,
        error: &str,
        retry_at: Option<&str>,
        now: Option<&str>,
    ) -> Result<WakeupRun> {
        let mut conn = self.lock_conn();
        wakeups::fail_wakeup_run(&mut conn, run_id, error, retry_at, now)
    }

    pub fn list_wakeup_runs(
        &self,
        wakeup_id: &str,
        limit: Option<usize>,
    ) -> Result<Vec<WakeupRun>> {
        let conn = self.lock_conn();
        wakeups::list_wakeup_runs(&conn, wakeup_id, limit)
    }

    pub fn insert_row(&self, table: &str, values: &Row) -> Result<Row> {
        let conn = self.lock_conn();
        rows::insert_row(&conn, table, values)
    }

    pub fn query_rows(&self, table: &str, query: &RowQuery) -> Result<Vec<Row>> {
        let conn = self.lock_conn();
        rows::query_rows(&conn, table, query)
    }

    pub fn get_row(&self, table: &str, id: impl Into<Value>) -> Result<Row> {
        let conn = self.lock_conn();
        let id = id.into();
        rows::get_row(&conn, table, &id)
    }

    pub fn update_row(&self, table: &str, id: impl Into<Value>, patch: &Row) -> Result<Row> {
        let conn = self.lock_conn();
        let id = id.into();
        rows::update_row(&conn, table, &id, patch)
    }

    pub fn delete_row(&self, table: &str, id: impl Into<Value>) -> Result<()> {
        let conn = self.lock_conn();
        let id = id.into();
        rows::delete_row(&conn, table, &id)
    }

    pub fn read_sql(&self, sql: &str, max_rows: Option<usize>) -> Result<QueryResult> {
        query::read_sql(&self.db_path, sql, max_rows)
    }

    pub fn read_sql_with_timeout(
        &self,
        sql: &str,
        max_rows: Option<usize>,
        timeout: Duration,
    ) -> Result<QueryResult> {
        query::read_sql_with_timeout(&self.db_path, sql, max_rows, timeout)
    }

    pub fn read_sql_with_params(
        &self,
        sql: &str,
        params: &[Value],
        max_rows: Option<usize>,
        timeout: Duration,
    ) -> Result<QueryResult> {
        query::read_sql_with_params(&self.db_path, sql, params, max_rows, timeout)
    }

    pub fn read_sql_with_options(
        &self,
        sql: &str,
        params: &[Value],
        options: ReadSqlOptions,
    ) -> Result<QueryResult> {
        query::read_sql_with_options(&self.db_path, sql, params, options)
    }

    pub fn mint_api_key(&self, name: &str, scopes: &[ApiKeyScope]) -> Result<MintedApiKey> {
        let conn = self.lock_conn();
        api_keys::mint_api_key(&conn, name, scopes)
    }

    pub fn list_api_keys(&self) -> Result<Vec<ApiKeyInfo>> {
        let conn = self.lock_conn();
        api_keys::list_api_keys(&conn)
    }

    pub fn revoke_api_key(&self, id: &str) -> Result<ApiKeyInfo> {
        let conn = self.lock_conn();
        api_keys::revoke_api_key(&conn, id)
    }

    pub fn verify_api_key(&self, token: &str) -> Result<ApiKeyInfo> {
        let conn = self.lock_conn();
        api_keys::verify_api_key(&conn, token)
    }
}

fn open_doc_at(slug: &str, doc_dir: PathBuf, db_path: PathBuf) -> Result<SmartDoc> {
    let conn = open_rw_connection(&db_path)?;
    let doc = SmartDoc {
        slug: slug.to_string(),
        dir: doc_dir,
        db_path,
        conn: Mutex::new(conn),
    };
    doc.metadata()?;
    Ok(doc)
}

fn query_doc_summary(conn: &Connection, slug: &str) -> rusqlite::Result<Option<DocSummary>> {
    conn.query_row(
        "SELECT id, slug, title, description, schema_version, created_at, updated_at \
         FROM _niblet_meta WHERE slug = ?1",
        [slug],
        |row| {
            Ok(DocSummary {
                id: row.get(0)?,
                slug: row.get(1)?,
                title: row.get(2)?,
                description: row.get(3)?,
                schema_version: row.get(4)?,
                created_at: row.get(5)?,
                updated_at: row.get(6)?,
            })
        },
    )
    .optional()
}

fn inspect_doc_summary_ro(doc_dir: &Path, expected_slug: &str) -> Result<Option<DocSummary>> {
    let db_path = doc_dir.join(DB_FILE);
    let db_meta = match fs::symlink_metadata(&db_path) {
        Ok(m) => m,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(Error::Io(e)),
    };
    if db_meta.file_type().is_symlink() || !db_meta.is_file() {
        return Ok(None);
    }

    match fs::File::open(&db_path) {
        Ok(_) => {}
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(Error::Io(e)),
    }

    let conn = match Connection::open_with_flags(
        &db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    ) {
        Ok(c) => c,
        Err(e) if is_skippable_inspect_error(&e) => return Ok(None),
        Err(e) => return Err(Error::Sqlite(e)),
    };

    if let Err(e) = conn.execute_batch("PRAGMA busy_timeout = 5000; PRAGMA query_only = ON;") {
        if is_skippable_inspect_error(&e) {
            return Ok(None);
        }
        return Err(Error::Sqlite(e));
    }

    match query_doc_summary(&conn, expected_slug) {
        Ok(summary) => Ok(summary),
        Err(e) if is_skippable_inspect_error(&e) => Ok(None),
        Err(e) => Err(Error::Sqlite(e)),
    }
}

fn is_skippable_inspect_error(err: &rusqlite::Error) -> bool {
    let is_missing_schema = |m: &str| {
        m.contains("no such table")
            || m.contains("no such column")
            || m.contains("file is not a database")
            || m.contains("malformed")
    };
    match err {
        rusqlite::Error::SqliteFailure(sqlite_err, msg) => match sqlite_err.code {
            ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt | ErrorCode::SchemaChanged => true,
            ErrorCode::Unknown => msg.as_deref().is_some_and(is_missing_schema),
            _ => false,
        },
        rusqlite::Error::SqlInputError { error, msg, .. } => {
            matches!(
                error.code,
                ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt | ErrorCode::SchemaChanged
            ) || is_missing_schema(msg)
        }
        rusqlite::Error::InvalidColumnType(..) | rusqlite::Error::QueryReturnedNoRows => true,
        _ => false,
    }
}

fn init_doc_dir(doc_dir: &Path, slug: &str, title: &str, description: &str) -> Result<SmartDoc> {
    fs::write(
        doc_dir.join(SOUL_FILE),
        render_soul(slug, title, description),
    )?;
    fs::write(
        doc_dir.join(README_FILE),
        render_readme(slug, title, description),
    )?;
    fs::write(
        doc_dir.join(VIEW_FILE),
        render_view(slug, title, description),
    )?;

    let db_path = doc_dir.join(DB_FILE);
    let conn = open_rw_connection(&db_path)?;

    let id = Uuid::now_v7().to_string();
    let now = now_rfc3339();
    conn.execute(
        "INSERT INTO _niblet_meta \
         (id, slug, title, description, schema_version, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            id,
            slug,
            title,
            description,
            CURRENT_SCHEMA_VERSION,
            now,
            now
        ],
    )?;

    Ok(SmartDoc {
        slug: slug.to_string(),
        dir: doc_dir.to_path_buf(),
        db_path,
        conn: Mutex::new(conn),
    })
}

fn collect_markdown_files(root: &Path, current: &Path, out: &mut Vec<String>) -> Result<()> {
    for entry in fs::read_dir(current)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            continue;
        }
        let path = entry.path();
        if file_type.is_dir() {
            collect_markdown_files(root, &path, out)?;
        } else if file_type.is_file()
            && matches!(
                path.extension().and_then(|e| e.to_str()),
                Some("md" | "mdx")
            )
            && let Ok(rel) = path.strip_prefix(root)
        {
            let parts: Vec<&str> = rel
                .components()
                .filter_map(|c| c.as_os_str().to_str())
                .collect();
            if !parts.is_empty() {
                out.push(parts.join("/"));
            }
        }
    }
    Ok(())
}
