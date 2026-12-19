use chrono::{DateTime, Duration, SecondsFormat, SubsecRound, Utc};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::error::{Error, Result};
use crate::now_rfc3339;

pub const DEFAULT_MAX_RETRIES: i64 = 3;
pub const DEFAULT_WAKEUP_RUNS_LIMIT: usize = 50;
pub const MAX_WAKEUP_RUNS_LIMIT: usize = 500;
pub const MAX_LEASE_SECONDS: i64 = 86_400 * 30;

const LEASE_EXPIRED_ERROR: &str = "lease expired before completion";

const WAKEUP_SELECT_COLS: &str = "\
    id, name, schedule_kind, schedule, directive_text, enabled, \
    last_run_at, next_run_at, max_retries, consecutive_failures, \
    last_status, last_error, lease_until, metadata_json, created_at, updated_at";

const WAKEUP_RUN_SELECT_COLS: &str = "\
    id, wakeup_id, scheduled_for, attempt, status, started_at, finished_at, error, next_run_at_set";

fn default_true() -> bool {
    true
}

fn deserialize_double_option<'de, T, D>(
    deserializer: D,
) -> std::result::Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: Deserializer<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScheduleKind {
    #[default]
    Cron,
    Dynamic,
}

impl ScheduleKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Cron => "cron",
            Self::Dynamic => "dynamic",
        }
    }

    fn parse(raw: &str) -> Result<Self> {
        match raw {
            "cron" => Ok(Self::Cron),
            "dynamic" => Ok(Self::Dynamic),
            other => Err(Error::InvalidSchema(format!(
                "unknown wakeup schedule_kind '{other}'"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WakeupRunStatus {
    Running,
    Succeeded,
    Failed,
    Missed,
}

impl WakeupRunStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Missed => "missed",
        }
    }

    fn parse(raw: &str) -> Result<Self> {
        match raw {
            "running" => Ok(Self::Running),
            "succeeded" => Ok(Self::Succeeded),
            "failed" => Ok(Self::Failed),
            "missed" => Ok(Self::Missed),
            other => Err(Error::InvalidSchema(format!(
                "unknown wakeup run status '{other}'"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Wakeup {
    pub id: String,
    pub name: String,
    pub schedule_kind: ScheduleKind,
    pub schedule: Option<String>,
    pub directive_text: String,
    pub enabled: bool,
    pub last_run_at: Option<String>,
    pub next_run_at: Option<String>,
    pub max_retries: i64,
    pub consecutive_failures: i64,
    pub last_status: Option<WakeupRunStatus>,
    pub last_error: Option<String>,
    pub lease_until: Option<String>,
    pub metadata: Value,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewWakeup {
    pub name: String,
    #[serde(default)]
    pub schedule_kind: ScheduleKind,
    #[serde(default)]
    pub schedule: Option<String>,
    pub directive_text: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub next_run_at: Option<String>,
    #[serde(default)]
    pub max_retries: Option<i64>,
    #[serde(default)]
    pub metadata: Option<Value>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UpdateWakeup {
    pub name: Option<String>,
    pub schedule_kind: Option<ScheduleKind>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub schedule: Option<Option<String>>,
    pub directive_text: Option<String>,
    pub enabled: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub last_run_at: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub next_run_at: Option<Option<String>>,
    pub max_retries: Option<i64>,
    pub metadata: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WakeupRun {
    pub id: String,
    pub wakeup_id: String,
    pub scheduled_for: Option<String>,
    pub attempt: i64,
    pub status: WakeupRunStatus,
    pub started_at: String,
    pub finished_at: Option<String>,
    pub error: Option<String>,
    pub next_run_at_set: Option<String>,
}

fn format_utc_rfc3339(dt: DateTime<Utc>) -> String {
    dt.to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn parse_rfc3339_utc(raw: &str, field: &str) -> Result<DateTime<Utc>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(Error::InvalidInput(format!("{field} must not be empty")));
    }
    DateTime::parse_from_rfc3339(trimmed)
        .map(|dt| dt.with_timezone(&Utc).trunc_subsecs(3))
        .map_err(|_| {
            Error::InvalidInput(format!(
                "{field} must be a valid RFC 3339 timestamp (got '{raw}')"
            ))
        })
}

fn normalize_timestamp(raw: &str, field: &str) -> Result<String> {
    Ok(format_utc_rfc3339(parse_rfc3339_utc(raw, field)?))
}

fn resolve_now(now: Option<&str>) -> Result<(DateTime<Utc>, String)> {
    let dt = match now {
        Some(raw) => parse_rfc3339_utc(raw, "now")?,
        None => Utc::now().trunc_subsecs(3),
    };
    let formatted = format_utc_rfc3339(dt);
    Ok((dt, formatted))
}

fn parse_stored_utc(raw: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw.trim())
        .ok()
        .map(|dt| dt.with_timezone(&Utc))
}

fn is_at_or_before(raw: &str, now_dt: DateTime<Utc>, now_str: &str) -> bool {
    match parse_stored_utc(raw) {
        Some(dt) => dt <= now_dt,
        None => raw <= now_str,
    }
}

fn is_after(raw: &str, now_dt: DateTime<Utc>, now_str: &str) -> bool {
    match parse_stored_utc(raw) {
        Some(dt) => dt > now_dt,
        None => raw > now_str,
    }
}

fn validate_schedule(kind: ScheduleKind, schedule: Option<String>) -> Result<Option<String>> {
    match kind {
        ScheduleKind::Cron => match schedule {
            Some(s) if !s.trim().is_empty() => Ok(Some(s.trim().to_string())),
            _ => Err(Error::InvalidInput(
                "cron wakeup requires a non-empty schedule".to_string(),
            )),
        },
        ScheduleKind::Dynamic => match schedule {
            None => Ok(None),
            Some(s) if s.trim().is_empty() => Ok(None),
            Some(_) => Err(Error::InvalidInput(
                "dynamic wakeup must not specify a cron schedule".to_string(),
            )),
        },
    }
}

fn validate_max_retries(max_retries: i64) -> Result<i64> {
    if max_retries < 0 {
        return Err(Error::InvalidInput("max_retries must be >= 0".to_string()));
    }
    Ok(max_retries)
}

fn map_wakeup_write_err(err: rusqlite::Error, name: &str) -> Error {
    if let rusqlite::Error::SqliteFailure(sqlite_err, _) = &err
        && sqlite_err.code == rusqlite::ErrorCode::ConstraintViolation
        && sqlite_err.extended_code.get() == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE
    {
        return Error::Conflict(format!("wakeup '{name}' already exists"));
    }
    Error::Sqlite(err)
}

pub(crate) fn create_wakeup(conn: &Connection, new: NewWakeup) -> Result<Wakeup> {
    let name = new.name.trim().to_string();
    if name.is_empty() {
        return Err(Error::InvalidInput(
            "wakeup name must not be empty".to_string(),
        ));
    }
    if new.directive_text.trim().is_empty() {
        return Err(Error::InvalidInput(
            "directive_text must not be empty".to_string(),
        ));
    }

    let schedule_kind = new.schedule_kind;
    let schedule = validate_schedule(schedule_kind, new.schedule)?;
    let max_retries = validate_max_retries(new.max_retries.unwrap_or(DEFAULT_MAX_RETRIES))?;
    let next_run_at = match new.next_run_at {
        Some(ts) => Some(normalize_timestamp(&ts, "next_run_at")?),
        None => None,
    };

    let id = Uuid::now_v7().to_string();
    let now = now_rfc3339();
    let metadata = new.metadata.unwrap_or_else(|| serde_json::json!({}));
    let metadata_json = serde_json::to_string(&metadata)?;
    let enabled_int: i64 = if new.enabled { 1 } else { 0 };

    conn.execute(
        "INSERT INTO _niblet_wakeups \
         (id, name, schedule_kind, schedule, directive_text, enabled, last_run_at, next_run_at, \
          max_retries, consecutive_failures, last_status, last_error, lease_until, \
          metadata_json, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, ?7, ?8, 0, NULL, NULL, NULL, ?9, ?10, ?11)",
        params![
            id,
            name,
            schedule_kind.as_str(),
            schedule,
            new.directive_text,
            enabled_int,
            next_run_at,
            max_retries,
            metadata_json,
            now,
            now
        ],
    )
    .map_err(|err| map_wakeup_write_err(err, &name))?;

    Ok(Wakeup {
        id,
        name,
        schedule_kind,
        schedule,
        directive_text: new.directive_text,
        enabled: new.enabled,
        last_run_at: None,
        next_run_at,
        max_retries,
        consecutive_failures: 0,
        last_status: None,
        last_error: None,
        lease_until: None,
        metadata,
        created_at: now.clone(),
        updated_at: now,
    })
}

pub(crate) fn get_wakeup(conn: &Connection, id: &str) -> Result<Wakeup> {
    let sql = format!("SELECT {WAKEUP_SELECT_COLS} FROM _niblet_wakeups WHERE id = ?1");
    let row = conn
        .query_row(&sql, [id], extract_wakeup_tuple)
        .optional()?;

    match row {
        Some(tuple) => decode_wakeup(tuple),
        None => Err(Error::NotFound),
    }
}

pub(crate) fn list_wakeups(conn: &Connection) -> Result<Vec<Wakeup>> {
    let sql = format!("SELECT {WAKEUP_SELECT_COLS} FROM _niblet_wakeups ORDER BY name ASC, id ASC");
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], extract_wakeup_tuple)?;

    let mut wakeups = Vec::new();
    for row in rows {
        wakeups.push(decode_wakeup(row?)?);
    }
    Ok(wakeups)
}

pub(crate) fn update_wakeup(
    conn: &mut Connection,
    id: &str,
    patch: UpdateWakeup,
) -> Result<Wakeup> {
    let (now_dt, now_str) = resolve_now(None)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut current = get_wakeup(&tx, id)?;

    let normalized_next_run_at = match patch.next_run_at {
        Some(Some(ts)) => Some(Some(normalize_timestamp(&ts, "next_run_at")?)),
        Some(None) => Some(None),
        None => None,
    };

    let lease_active = current
        .lease_until
        .as_deref()
        .is_some_and(|lease| is_after(lease, now_dt, &now_str));
    let schedule_kind_changed = patch
        .schedule_kind
        .is_some_and(|kind| kind != current.schedule_kind);
    let next_run_at_changed = normalized_next_run_at
        .as_ref()
        .is_some_and(|next| next != &current.next_run_at);
    if lease_active && (schedule_kind_changed || next_run_at_changed) {
        return Err(Error::Conflict(format!(
            "cannot modify next_run_at or schedule_kind while wakeup '{}' has an active lease",
            current.name
        )));
    }

    if let Some(name) = patch.name {
        let trimmed = name.trim().to_string();
        if trimmed.is_empty() {
            return Err(Error::InvalidInput(
                "wakeup name must not be empty".to_string(),
            ));
        }
        current.name = trimmed;
    }

    if let Some(kind) = patch.schedule_kind {
        current.schedule_kind = kind;
        if kind == ScheduleKind::Dynamic && patch.schedule.is_none() {
            current.schedule = None;
        }
    }

    if let Some(schedule) = patch.schedule {
        current.schedule = schedule;
    }
    current.schedule = validate_schedule(current.schedule_kind, current.schedule)?;

    if let Some(directive_text) = patch.directive_text {
        if directive_text.trim().is_empty() {
            return Err(Error::InvalidInput(
                "directive_text must not be empty".to_string(),
            ));
        }
        current.directive_text = directive_text;
    }
    if let Some(enabled) = patch.enabled {
        current.enabled = enabled;
    }
    if let Some(last_run_at) = patch.last_run_at {
        current.last_run_at = match last_run_at {
            Some(ts) => Some(normalize_timestamp(&ts, "last_run_at")?),
            None => None,
        };
    }
    if let Some(next_run_at) = normalized_next_run_at
        && next_run_at_changed
    {
        if next_run_at.is_some() {
            current.consecutive_failures = 0;
        }
        current.next_run_at = next_run_at;
    }
    if let Some(max_retries) = patch.max_retries {
        current.max_retries = validate_max_retries(max_retries)?;
    }
    if let Some(metadata) = patch.metadata {
        current.metadata = metadata;
    }

    current.updated_at = now_str;
    let metadata_json = serde_json::to_string(&current.metadata)?;
    let enabled_int: i64 = if current.enabled { 1 } else { 0 };

    let affected = tx
        .execute(
            "UPDATE _niblet_wakeups \
             SET name = ?1, schedule_kind = ?2, schedule = ?3, directive_text = ?4, enabled = ?5, \
                 last_run_at = ?6, next_run_at = ?7, max_retries = ?8, consecutive_failures = ?9, \
                 metadata_json = ?10, updated_at = ?11 \
             WHERE id = ?12",
            params![
                current.name,
                current.schedule_kind.as_str(),
                current.schedule,
                current.directive_text,
                enabled_int,
                current.last_run_at,
                current.next_run_at,
                current.max_retries,
                current.consecutive_failures,
                metadata_json,
                current.updated_at,
                id
            ],
        )
        .map_err(|err| map_wakeup_write_err(err, &current.name))?;

    if affected == 0 {
        return Err(Error::NotFound);
    }
    tx.commit()?;
    Ok(current)
}

pub(crate) fn delete_wakeup(conn: &Connection, id: &str) -> Result<()> {
    let affected = conn.execute("DELETE FROM _niblet_wakeups WHERE id = ?1", [id])?;
    if affected == 0 {
        return Err(Error::NotFound);
    }
    Ok(())
}

fn reap_expired_leases_tx(
    tx: &Transaction<'_>,
    wakeup_id: Option<&str>,
    now_dt: DateTime<Utc>,
    now_str: &str,
) -> Result<()> {
    let leased: Vec<Wakeup> = match wakeup_id {
        Some(id) => {
            let sql = format!(
                "SELECT {WAKEUP_SELECT_COLS} FROM _niblet_wakeups \
                 WHERE id = ?1 AND lease_until IS NOT NULL"
            );
            let row = tx.query_row(&sql, [id], extract_wakeup_tuple).optional()?;
            match row {
                Some(tuple) => vec![decode_wakeup(tuple)?],
                None => Vec::new(),
            }
        }
        None => {
            let sql = format!(
                "SELECT {WAKEUP_SELECT_COLS} FROM _niblet_wakeups WHERE lease_until IS NOT NULL"
            );
            let mut stmt = tx.prepare(&sql)?;
            let rows = stmt.query_map([], extract_wakeup_tuple)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(decode_wakeup(row?)?);
            }
            out
        }
    };

    for wakeup in leased {
        let Some(lease_until) = wakeup.lease_until.as_deref() else {
            continue;
        };
        if !is_at_or_before(lease_until, now_dt, now_str) {
            continue;
        }

        tx.execute(
            "UPDATE _niblet_wakeup_runs \
             SET status = 'missed', finished_at = ?1, error = ?2 \
             WHERE wakeup_id = ?3 AND status = 'running'",
            params![now_str, LEASE_EXPIRED_ERROR, wakeup.id],
        )?;

        let new_failures = wakeup.consecutive_failures + 1;
        let next_run_at = if new_failures <= wakeup.max_retries {
            match wakeup.next_run_at.as_deref() {
                None => Some(now_str.to_string()),
                Some(ts) if is_after(ts, now_dt, now_str) => Some(now_str.to_string()),
                Some(_) => wakeup.next_run_at.clone(),
            }
        } else {
            wakeup.next_run_at.clone()
        };

        tx.execute(
            "UPDATE _niblet_wakeups \
             SET consecutive_failures = ?1, last_status = 'missed', last_error = ?2, \
                 lease_until = NULL, next_run_at = ?3, updated_at = ?4 \
             WHERE id = ?5",
            params![
                new_failures,
                LEASE_EXPIRED_ERROR,
                next_run_at,
                now_str,
                wakeup.id
            ],
        )?;
    }

    Ok(())
}

pub(crate) fn list_due_wakeups(conn: &mut Connection, now: Option<&str>) -> Result<Vec<Wakeup>> {
    let (now_dt, now_str) = resolve_now(now)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    reap_expired_leases_tx(&tx, None, now_dt, &now_str)?;

    let sql = format!(
        "SELECT {WAKEUP_SELECT_COLS} FROM _niblet_wakeups \
         WHERE enabled = 1 AND next_run_at IS NOT NULL AND lease_until IS NULL \
           AND consecutive_failures <= max_retries \
         ORDER BY next_run_at ASC, id ASC"
    );
    let mut due = {
        let mut stmt = tx.prepare(&sql)?;
        let rows = stmt.query_map([], extract_wakeup_tuple)?;
        let mut out = Vec::new();
        for row in rows {
            let wakeup = decode_wakeup(row?)?;
            if let Some(next) = wakeup.next_run_at.as_deref()
                && is_at_or_before(next, now_dt, &now_str)
            {
                out.push(wakeup);
            }
        }
        out
    };

    due.sort_by(|a, b| {
        let a_dt = a.next_run_at.as_deref().and_then(parse_stored_utc);
        let b_dt = b.next_run_at.as_deref().and_then(parse_stored_utc);
        a_dt.cmp(&b_dt)
            .then_with(|| a.next_run_at.cmp(&b.next_run_at))
            .then_with(|| a.id.cmp(&b.id))
    });

    tx.commit()?;
    Ok(due)
}

pub(crate) fn claim_wakeup_run(
    conn: &mut Connection,
    wakeup_id: &str,
    lease_seconds: i64,
    now: Option<&str>,
) -> Result<WakeupRun> {
    if lease_seconds <= 0 || lease_seconds > MAX_LEASE_SECONDS {
        return Err(Error::InvalidInput(format!(
            "lease_seconds must be between 1 and {MAX_LEASE_SECONDS}"
        )));
    }

    let (now_dt, now_str) = resolve_now(now)?;
    let lease_duration = Duration::try_seconds(lease_seconds)
        .ok_or_else(|| Error::InvalidInput("lease_seconds is out of range".to_string()))?;
    let lease_until_dt = now_dt
        .checked_add_signed(lease_duration)
        .ok_or_else(|| Error::InvalidInput("lease_seconds is out of range".to_string()))?;
    let lease_until_str = format_utc_rfc3339(lease_until_dt);

    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    reap_expired_leases_tx(&tx, Some(wakeup_id), now_dt, &now_str)?;

    let wakeup = get_wakeup(&tx, wakeup_id)?;
    if !wakeup.enabled {
        return Err(Error::Conflict(format!(
            "wakeup '{}' is disabled",
            wakeup.name
        )));
    }
    if let Some(lease) = &wakeup.lease_until {
        return Err(Error::Conflict(format!(
            "wakeup '{}' is already leased until {lease}",
            wakeup.name
        )));
    }
    if wakeup.consecutive_failures > wakeup.max_retries {
        return Err(Error::Conflict(format!(
            "wakeup '{}' has exhausted its retry budget ({}/{})",
            wakeup.name, wakeup.consecutive_failures, wakeup.max_retries
        )));
    }
    match wakeup.next_run_at.as_deref() {
        Some(next_run_at) if is_at_or_before(next_run_at, now_dt, &now_str) => {}
        Some(next_run_at) => {
            return Err(Error::Conflict(format!(
                "wakeup '{}' is not due until {next_run_at}",
                wakeup.name
            )));
        }
        None => {
            return Err(Error::Conflict(format!(
                "wakeup '{}' has no scheduled next_run_at",
                wakeup.name
            )));
        }
    }

    let run = WakeupRun {
        id: Uuid::now_v7().to_string(),
        wakeup_id: wakeup.id.clone(),
        scheduled_for: wakeup.next_run_at.clone(),
        attempt: wakeup.consecutive_failures + 1,
        status: WakeupRunStatus::Running,
        started_at: now_str.clone(),
        finished_at: None,
        error: None,
        next_run_at_set: None,
    };

    tx.execute(
        "INSERT INTO _niblet_wakeup_runs \
         (id, wakeup_id, scheduled_for, attempt, status, started_at, finished_at, error, next_run_at_set) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, NULL, NULL)",
        params![
            run.id,
            run.wakeup_id,
            run.scheduled_for,
            run.attempt,
            run.status.as_str(),
            run.started_at
        ],
    )?;

    tx.execute(
        "UPDATE _niblet_wakeups \
         SET lease_until = ?1, last_status = 'running', updated_at = ?2 \
         WHERE id = ?3",
        params![lease_until_str, now_str, wakeup.id],
    )?;

    tx.commit()?;
    Ok(run)
}

pub(crate) fn complete_wakeup_run(
    conn: &mut Connection,
    run_id: &str,
    next_run_at: Option<&str>,
    now: Option<&str>,
) -> Result<WakeupRun> {
    let (_, now_str) = resolve_now(now)?;
    let normalized_next = match next_run_at {
        Some(ts) => Some(normalize_timestamp(ts, "next_run_at")?),
        None => None,
    };

    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut run = get_wakeup_run(&tx, run_id)?;
    if run.status != WakeupRunStatus::Running {
        return Err(Error::Conflict(format!(
            "wakeup run '{}' is not running (status: {})",
            run.id,
            run.status.as_str()
        )));
    }

    let wakeup = get_wakeup(&tx, &run.wakeup_id)?;
    if wakeup.schedule_kind == ScheduleKind::Cron && normalized_next.is_none() {
        return Err(Error::InvalidInput(
            "next_run_at is required when completing a cron wakeup".to_string(),
        ));
    }

    run.status = WakeupRunStatus::Succeeded;
    run.finished_at = Some(now_str.clone());
    run.next_run_at_set = normalized_next.clone();

    tx.execute(
        "UPDATE _niblet_wakeup_runs \
         SET status = 'succeeded', finished_at = ?1, next_run_at_set = ?2 \
         WHERE id = ?3",
        params![now_str, normalized_next, run.id],
    )?;

    tx.execute(
        "UPDATE _niblet_wakeups \
         SET last_run_at = ?1, next_run_at = ?2, consecutive_failures = 0, \
             last_status = 'succeeded', last_error = NULL, lease_until = NULL, updated_at = ?1 \
         WHERE id = ?3",
        params![now_str, normalized_next, run.wakeup_id],
    )?;

    tx.commit()?;
    Ok(run)
}

pub(crate) fn fail_wakeup_run(
    conn: &mut Connection,
    run_id: &str,
    error: &str,
    retry_at: Option<&str>,
    now: Option<&str>,
) -> Result<WakeupRun> {
    let trimmed_error = error.trim();
    if trimmed_error.is_empty() {
        return Err(Error::InvalidInput(
            "error message must not be empty".to_string(),
        ));
    }

    let (_, now_str) = resolve_now(now)?;
    let normalized_retry = match retry_at {
        Some(ts) => Some(normalize_timestamp(ts, "retry_at")?),
        None => None,
    };

    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut run = get_wakeup_run(&tx, run_id)?;
    if run.status != WakeupRunStatus::Running {
        return Err(Error::Conflict(format!(
            "wakeup run '{}' is not running (status: {})",
            run.id,
            run.status.as_str()
        )));
    }

    let wakeup = get_wakeup(&tx, &run.wakeup_id)?;
    let new_failures = wakeup.consecutive_failures + 1;
    let scheduled_retry = if new_failures <= wakeup.max_retries {
        Some(normalized_retry.unwrap_or_else(|| now_str.clone()))
    } else {
        None
    };

    run.status = WakeupRunStatus::Failed;
    run.finished_at = Some(now_str.clone());
    run.error = Some(trimmed_error.to_string());
    run.next_run_at_set = scheduled_retry.clone();

    tx.execute(
        "UPDATE _niblet_wakeup_runs \
         SET status = 'failed', finished_at = ?1, error = ?2, next_run_at_set = ?3 \
         WHERE id = ?4",
        params![now_str, trimmed_error, scheduled_retry, run.id],
    )?;

    tx.execute(
        "UPDATE _niblet_wakeups \
         SET consecutive_failures = ?1, last_status = 'failed', last_error = ?2, \
             lease_until = NULL, next_run_at = ?3, updated_at = ?4 \
         WHERE id = ?5",
        params![
            new_failures,
            trimmed_error,
            scheduled_retry,
            now_str,
            wakeup.id
        ],
    )?;

    tx.commit()?;
    Ok(run)
}

pub(crate) fn list_wakeup_runs(
    conn: &Connection,
    wakeup_id: &str,
    limit: Option<usize>,
) -> Result<Vec<WakeupRun>> {
    let _ = get_wakeup(conn, wakeup_id)?;
    let effective_limit = limit
        .unwrap_or(DEFAULT_WAKEUP_RUNS_LIMIT)
        .min(MAX_WAKEUP_RUNS_LIMIT);

    let sql = format!(
        "SELECT {WAKEUP_RUN_SELECT_COLS} FROM _niblet_wakeup_runs \
         WHERE wakeup_id = ?1 \
         ORDER BY started_at DESC, id DESC \
         LIMIT ?2"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(
        params![wakeup_id, effective_limit as i64],
        extract_wakeup_run_tuple,
    )?;

    let mut runs = Vec::new();
    for row in rows {
        runs.push(decode_wakeup_run(row?)?);
    }
    Ok(runs)
}

fn get_wakeup_run(conn: &Connection, run_id: &str) -> Result<WakeupRun> {
    let sql = format!("SELECT {WAKEUP_RUN_SELECT_COLS} FROM _niblet_wakeup_runs WHERE id = ?1");
    let row = conn
        .query_row(&sql, [run_id], extract_wakeup_run_tuple)
        .optional()?;
    match row {
        Some(tuple) => decode_wakeup_run(tuple),
        None => Err(Error::NotFound),
    }
}

type WakeupTuple = (
    String,
    String,
    String,
    Option<String>,
    String,
    i64,
    Option<String>,
    Option<String>,
    i64,
    i64,
    Option<String>,
    Option<String>,
    Option<String>,
    String,
    String,
    String,
);

fn extract_wakeup_tuple(row: &rusqlite::Row<'_>) -> rusqlite::Result<WakeupTuple> {
    Ok((
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
        row.get(5)?,
        row.get(6)?,
        row.get(7)?,
        row.get(8)?,
        row.get(9)?,
        row.get(10)?,
        row.get(11)?,
        row.get(12)?,
        row.get(13)?,
        row.get(14)?,
        row.get(15)?,
    ))
}

fn decode_wakeup(tuple: WakeupTuple) -> Result<Wakeup> {
    let (
        id,
        name,
        schedule_kind_raw,
        schedule,
        directive_text,
        enabled,
        last_run_at,
        next_run_at,
        max_retries,
        consecutive_failures,
        last_status_raw,
        last_error,
        lease_until,
        metadata_json,
        created_at,
        updated_at,
    ) = tuple;
    let schedule_kind = ScheduleKind::parse(&schedule_kind_raw)?;
    let last_status = match last_status_raw {
        Some(raw) => Some(WakeupRunStatus::parse(&raw)?),
        None => None,
    };
    let metadata: Value = serde_json::from_str(&metadata_json)?;
    Ok(Wakeup {
        id,
        name,
        schedule_kind,
        schedule,
        directive_text,
        enabled: enabled != 0,
        last_run_at,
        next_run_at,
        max_retries,
        consecutive_failures,
        last_status,
        last_error,
        lease_until,
        metadata,
        created_at,
        updated_at,
    })
}

type WakeupRunTuple = (
    String,
    String,
    Option<String>,
    i64,
    String,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
);

fn extract_wakeup_run_tuple(row: &rusqlite::Row<'_>) -> rusqlite::Result<WakeupRunTuple> {
    Ok((
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
        row.get(5)?,
        row.get(6)?,
        row.get(7)?,
        row.get(8)?,
    ))
}

fn decode_wakeup_run(tuple: WakeupRunTuple) -> Result<WakeupRun> {
    let (
        id,
        wakeup_id,
        scheduled_for,
        attempt,
        status_raw,
        started_at,
        finished_at,
        error,
        next_run_at_set,
    ) = tuple;
    let status = WakeupRunStatus::parse(&status_raw)?;
    Ok(WakeupRun {
        id,
        wakeup_id,
        scheduled_for,
        attempt,
        status,
        started_at,
        finished_at,
        error,
        next_run_at_set,
    })
}
