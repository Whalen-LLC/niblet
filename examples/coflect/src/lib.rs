use std::collections::{HashMap, HashSet};
use std::io::Cursor;
use std::path::Path;
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use niblet_core::Store;
use niblet_core::templates::{SOUL_FILE, VIEW_FILE, render_soul, render_view};
use niblet_mcp::McpServer;
use serde_json::{Value, json};
use tower::ServiceExt;

pub const BLOOD_PRESSURE_SLUG: &str = "blood-pressure";
pub const MEDICATIONS_SLUG: &str = "medications";
pub const INBOX_TRIAGE_SLUG: &str = "inbox-triage";
pub const DEMO_KEY_NAME: &str = "coflect-demo";

pub const BP_SUMMARY_SQL: &str = "\
SELECT COUNT(*) AS reading_count, \
       ROUND(AVG(systolic), 1) AS avg_systolic, \
       ROUND(AVG(diastolic), 1) AS avg_diastolic, \
       ROUND(AVG(pulse), 1) AS avg_pulse \
FROM readings";

pub const MEDS_SUMMARY_SQL: &str = "\
SELECT taken_at, medication, dosage, notes \
FROM doses \
ORDER BY taken_at DESC, id DESC \
LIMIT 10";

pub const TRIAGE_SUMMARY_SQL: &str = "\
SELECT target_doc, \
       COUNT(*) AS routed_count, \
       ROUND(AVG(confidence), 2) AS avg_confidence \
FROM routes \
GROUP BY target_doc \
ORDER BY target_doc ASC";

const BP_SOUL: &str = include_str!("../blood-pressure/SOUL.md");
const BP_VIEW: &str = include_str!("../blood-pressure/VIEW.mdx");
const MEDS_SOUL: &str = include_str!("../medications/SOUL.md");
const MEDS_VIEW: &str = include_str!("../medications/VIEW.mdx");
const TRIAGE_SOUL: &str = include_str!("../inbox-triage/SOUL.md");
const TRIAGE_VIEW: &str = include_str!("../inbox-triage/VIEW.mdx");

#[derive(Debug, Clone, Default)]
pub struct SeedOptions {
    pub mint_keys: bool,
}

#[derive(Debug, Clone)]
pub struct DocSeedStatus {
    pub slug: String,
    pub created: bool,
    pub table: String,
    pub events_appended: usize,
    pub rows_inserted: usize,
    pub minted_token: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CoflectSummaries {
    pub blood_pressure: Value,
    pub medications: Value,
    pub inbox_triage: Value,
}

#[derive(Debug, Clone)]
pub struct SeedReport {
    pub docs: Vec<DocSeedStatus>,
    pub summaries: CoflectSummaries,
}

impl SeedReport {
    pub fn token_for(&self, slug: &str) -> Option<&str> {
        self.docs
            .iter()
            .find(|doc| doc.slug == slug)
            .and_then(|doc| doc.minted_token.as_deref())
    }
}

struct DocSpec {
    slug: &'static str,
    title: &'static str,
    description: &'static str,
    soul: &'static str,
    view: &'static str,
    table: &'static str,
    row_key_columns: &'static [&'static str],
    columns: Value,
    wakeup_name: &'static str,
    wakeup_schedule: &'static str,
    wakeup_directive: &'static str,
}

struct SampleDatum {
    source: &'static str,
    captured_at: &'static str,
    raw_text: &'static str,
    target_doc: &'static str,
    subject: &'static str,
    confidence: f64,
    rows: Vec<Value>,
}

struct DocIngest {
    slug: &'static str,
    event: Value,
    rows: Vec<Value>,
}

struct McpClient {
    server: McpServer,
    next_id: i64,
}

impl McpClient {
    fn new(store: Store) -> Self {
        Self {
            server: McpServer::new(store),
            next_id: 1,
        }
    }

    fn send_batch(&self, messages: &[Value]) -> Result<Vec<Value>, String> {
        let input = messages
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n")
            + "\n";
        let mut output = Vec::new();
        self.server
            .serve(Cursor::new(input.as_bytes()), &mut output)
            .map_err(|e| format!("MCP serve I/O error: {e}"))?;

        let text =
            String::from_utf8(output).map_err(|e| format!("invalid UTF-8 from MCP server: {e}"))?;
        text.lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| {
                serde_json::from_str(line).map_err(|e| format!("invalid JSON from MCP server: {e}"))
            })
            .collect()
    }

    fn initialize(&mut self) -> Result<(), String> {
        let id = self.next_id;
        self.next_id += 1;
        let responses = self.send_batch(&[
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": "initialize",
                "params": {
                    "protocolVersion": "2024-11-05",
                    "clientInfo": { "name": "coflect-seed", "version": env!("CARGO_PKG_VERSION") },
                    "capabilities": {}
                }
            }),
            json!({
                "jsonrpc": "2.0",
                "method": "notifications/initialized"
            }),
        ])?;

        let resp = responses
            .into_iter()
            .next()
            .ok_or_else(|| "missing initialize response from MCP server".to_string())?;
        if let Some(err) = resp.get("error") {
            return Err(format!("MCP initialize failed: {err}"));
        }
        Ok(())
    }

    fn call_tool(&mut self, name: &str, arguments: Value) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        let responses = self.send_batch(&[json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "tools/call",
            "params": {
                "name": name,
                "arguments": arguments
            }
        })])?;

        let resp = responses
            .into_iter()
            .next()
            .ok_or_else(|| format!("missing MCP response for tool '{name}'"))?;
        if let Some(err) = resp.get("error") {
            return Err(format!("MCP RPC error for '{name}': {err}"));
        }
        let result = resp
            .get("result")
            .ok_or_else(|| format!("missing result field for tool '{name}'"))?;
        let text = result["content"][0]["text"]
            .as_str()
            .ok_or_else(|| format!("missing text payload for tool '{name}'"))?;
        if result.get("isError").and_then(Value::as_bool) == Some(true) {
            return Err(format!("MCP tool '{name}' returned error: {text}"));
        }
        serde_json::from_str(text)
            .map_err(|e| format!("invalid JSON payload from tool '{name}': {e}"))
    }
}

pub async fn send_http(
    app: &Router,
    method: Method,
    uri: &str,
    token: Option<&str>,
    body: Option<Value>,
) -> Result<(StatusCode, Value), String> {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(tok) = token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {tok}"));
    }
    let req = match body {
        Some(val) => {
            let bytes =
                serde_json::to_vec(&val).map_err(|e| format!("failed to encode HTTP body: {e}"))?;
            builder
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(bytes))
                .map_err(|e| format!("failed to build HTTP request: {e}"))?
        }
        None => builder
            .body(Body::empty())
            .map_err(|e| format!("failed to build HTTP request: {e}"))?,
    };

    let resp = app
        .clone()
        .oneshot(req)
        .await
        .map_err(|e| format!("HTTP dispatch error: {e}"))?;
    let status = resp.status();
    let bytes = resp
        .into_body()
        .collect()
        .await
        .map_err(|e| format!("HTTP body read error: {e}"))?
        .to_bytes();
    let parsed = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()))
    };
    Ok((status, parsed))
}

fn doc_specs() -> Vec<DocSpec> {
    vec![
        DocSpec {
            slug: BLOOD_PRESSURE_SLUG,
            title: "Blood Pressure",
            description: "Blood pressure readings routed from Coflect text and voice notes",
            soul: BP_SOUL,
            view: BP_VIEW,
            table: "readings",
            row_key_columns: &["recorded_at", "systolic", "diastolic"],
            columns: json!([
                { "name": "id", "col_type": "INTEGER", "primary_key": true },
                { "name": "recorded_at", "col_type": "TEXT", "not_null": true },
                { "name": "systolic", "col_type": "INTEGER", "not_null": true },
                { "name": "diastolic", "col_type": "INTEGER", "not_null": true },
                { "name": "pulse", "col_type": "INTEGER" },
                { "name": "notes", "col_type": "TEXT" }
            ]),
            wakeup_name: "weekly-bp-check",
            wakeup_schedule: "0 9 * * 1",
            wakeup_directive: "Check readings logged in the past 7 days via read_sql; ping if no blood pressure reading has been recorded.",
        },
        DocSpec {
            slug: MEDICATIONS_SLUG,
            title: "Medications",
            description: "Medication and supplement doses routed from Coflect notes",
            soul: MEDS_SOUL,
            view: MEDS_VIEW,
            table: "doses",
            row_key_columns: &["taken_at", "medication", "dosage"],
            columns: json!([
                { "name": "id", "col_type": "INTEGER", "primary_key": true },
                { "name": "taken_at", "col_type": "TEXT", "not_null": true },
                { "name": "medication", "col_type": "TEXT", "not_null": true },
                { "name": "dosage", "col_type": "TEXT", "not_null": true },
                { "name": "notes", "col_type": "TEXT" }
            ]),
            wakeup_name: "daily-med-review",
            wakeup_schedule: "0 21 * * *",
            wakeup_directive: "Query today's doses via read_sql, summarize adherence, and refresh VIEW.mdx.",
        },
        DocSpec {
            slug: INBOX_TRIAGE_SLUG,
            title: "Inbox Triage",
            description: "Coflect router ledger classifying inbound text, voice, and email datums",
            soul: TRIAGE_SOUL,
            view: TRIAGE_VIEW,
            table: "routes",
            row_key_columns: &["routed_at", "source", "raw_text", "target_doc"],
            columns: json!([
                { "name": "id", "col_type": "INTEGER", "primary_key": true },
                { "name": "routed_at", "col_type": "TEXT", "not_null": true },
                { "name": "source", "col_type": "TEXT", "not_null": true },
                { "name": "raw_text", "col_type": "TEXT", "not_null": true },
                { "name": "target_doc", "col_type": "TEXT", "not_null": true },
                { "name": "confidence", "col_type": "REAL", "not_null": true }
            ]),
            wakeup_name: "daily-triage-audit",
            wakeup_schedule: "0 20 * * *",
            wakeup_directive: "Inspect routes with confidence below 0.8 via read_sql and flag any unrouted datums.",
        },
    ]
}

fn sample_datums() -> Vec<SampleDatum> {
    vec![
        SampleDatum {
            source: "text",
            captured_at: "2026-12-18T14:10:00Z",
            raw_text: "blood pressure 133 over 76",
            target_doc: BLOOD_PRESSURE_SLUG,
            subject: "reading",
            confidence: 0.97,
            rows: vec![json!({
                "recorded_at": "2026-12-18T14:10:00Z",
                "systolic": 133,
                "diastolic": 76,
                "pulse": null,
                "notes": "text note"
            })],
        },
        SampleDatum {
            source: "voice",
            captured_at: "2026-12-19T08:05:00Z",
            raw_text: "bp 128/82 pulse 70",
            target_doc: BLOOD_PRESSURE_SLUG,
            subject: "reading",
            confidence: 0.99,
            rows: vec![json!({
                "recorded_at": "2026-12-19T08:05:00Z",
                "systolic": 128,
                "diastolic": 82,
                "pulse": 70,
                "notes": "morning voice memo"
            })],
        },
        SampleDatum {
            source: "text",
            captured_at: "2026-12-19T08:15:00Z",
            raw_text: "took Adderall 10mg and lisinopril 10mg",
            target_doc: MEDICATIONS_SLUG,
            subject: "dose",
            confidence: 0.97,
            rows: vec![
                json!({
                    "taken_at": "2026-12-19T08:15:00Z",
                    "medication": "Adderall",
                    "dosage": "10mg",
                    "notes": "morning dose"
                }),
                json!({
                    "taken_at": "2026-12-19T08:15:00Z",
                    "medication": "lisinopril",
                    "dosage": "10mg",
                    "notes": "morning dose"
                }),
            ],
        },
        SampleDatum {
            source: "email",
            captured_at: "2026-12-19T18:30:00Z",
            raw_text: "evening vitamin D 2000 IU with dinner",
            target_doc: MEDICATIONS_SLUG,
            subject: "dose",
            confidence: 0.93,
            rows: vec![json!({
                "taken_at": "2026-12-19T18:30:00Z",
                "medication": "Vitamin D3",
                "dosage": "2000 IU",
                "notes": "with dinner"
            })],
        },
    ]
}

fn sample_ingests() -> Vec<DocIngest> {
    let mut ingests = Vec::new();
    for datum in sample_datums() {
        ingests.push(DocIngest {
            slug: datum.target_doc,
            event: json!({
                "captured_at": datum.captured_at,
                "source": datum.source,
                "subject": datum.subject,
                "raw_text": datum.raw_text,
                "payload": {
                    "routed_by": "coflect-router",
                    "confidence": datum.confidence
                }
            }),
            rows: datum.rows,
        });
        ingests.push(DocIngest {
            slug: INBOX_TRIAGE_SLUG,
            event: json!({
                "captured_at": datum.captured_at,
                "source": datum.source,
                "subject": "route",
                "raw_text": datum.raw_text,
                "payload": {
                    "target_doc": datum.target_doc,
                    "confidence": datum.confidence
                }
            }),
            rows: vec![json!({
                "routed_at": datum.captured_at,
                "source": datum.source,
                "raw_text": datum.raw_text,
                "target_doc": datum.target_doc,
                "confidence": datum.confidence
            })],
        });
    }
    ingests
}

fn ensure_template_file(
    mcp: &mut McpClient,
    slug: &str,
    path: &str,
    existing_files: Option<&HashSet<String>>,
    default_content: &str,
    template_content: &str,
) -> Result<(), String> {
    let should_write = match existing_files {
        None => true,
        Some(files) if !files.contains(path) => true,
        Some(_) => {
            let file_val = mcp.call_tool("read_file", json!({ "slug": slug, "path": path }))?;
            let current = file_val["content"]
                .as_str()
                .ok_or_else(|| format!("read_file for '{slug}/{path}' did not return content"))?;
            current == default_content && current != template_content
        }
    };

    if should_write {
        mcp.call_tool(
            "write_file",
            json!({
                "slug": slug,
                "path": path,
                "content": template_content
            }),
        )?;
    }
    Ok(())
}

fn event_exists(mcp: &mut McpClient, slug: &str, event: &Value) -> Result<bool, String> {
    let res = mcp.call_tool(
        "read_sql",
        json!({
            "slug": slug,
            "sql": "SELECT 1 FROM _niblet_events WHERE captured_at = ?1 AND source = ?2 AND subject = ?3 AND raw_text = ?4 LIMIT 1",
            "params": [
                event["captured_at"],
                event["source"],
                event["subject"],
                event["raw_text"],
            ]
        }),
    )?;
    let rows = res["rows"]
        .as_array()
        .ok_or_else(|| format!("unexpected _niblet_events query result for '{slug}'"))?;
    Ok(!rows.is_empty())
}

fn row_exists(
    mcp: &mut McpClient,
    slug: &str,
    table: &str,
    key_columns: &[&str],
    row: &Value,
) -> Result<bool, String> {
    let filters: Vec<Value> = key_columns
        .iter()
        .map(|col| match &row[*col] {
            Value::Null => json!({ "column": col, "op": "is_null" }),
            val => json!({ "column": col, "op": "eq", "value": val }),
        })
        .collect();
    let res = mcp.call_tool(
        "query_rows",
        json!({
            "slug": slug,
            "table": table,
            "filters": filters,
            "limit": 1
        }),
    )?;
    let rows = res["rows"]
        .as_array()
        .ok_or_else(|| format!("unexpected query_rows result for '{slug}.{table}'"))?;
    Ok(!rows.is_empty())
}

async fn run_summary_sql(
    app: &Router,
    mcp: &mut McpClient,
    slug: &str,
    token: Option<&str>,
    sql: &str,
) -> Result<Value, String> {
    if let Some(tok) = token {
        let uri = format!("/api/v1/docs/{slug}/sql");
        let (status, body) = send_http(
            app,
            Method::POST,
            &uri,
            Some(tok),
            Some(json!({ "sql": sql })),
        )
        .await?;
        if status != StatusCode::OK {
            return Err(format!("SQL query on '{slug}' failed ({status}): {body}"));
        }
        Ok(body)
    } else {
        mcp.call_tool("read_sql", json!({ "slug": slug, "sql": sql }))
    }
}

pub async fn seed_coflect(data_dir: &Path, options: SeedOptions) -> Result<SeedReport, String> {
    let store = Store::open(data_dir)
        .map_err(|e| format!("failed to open store at {}: {e}", data_dir.display()))?;
    let mut mcp = McpClient::new(store.clone());
    mcp.initialize()?;
    let app = niblet_server::router_with_store(Arc::new(store));

    let existing_docs_val = mcp.call_tool("list_docs", json!({}))?;
    let existing_docs: HashMap<String, (String, String)> = existing_docs_val["docs"]
        .as_array()
        .ok_or_else(|| "list_docs did not return a docs array".to_string())?
        .iter()
        .filter_map(|doc| {
            let slug = doc["slug"].as_str()?.to_string();
            let title = doc["title"].as_str().unwrap_or_default().to_string();
            let description = doc["description"].as_str().unwrap_or_default().to_string();
            Some((slug, (title, description)))
        })
        .collect();

    let specs = doc_specs();
    let ingests = sample_ingests();
    let mut statuses: Vec<DocSeedStatus> = Vec::with_capacity(specs.len());

    for spec in &specs {
        let existing_meta = existing_docs.get(spec.slug);
        let created = existing_meta.is_none();
        if created {
            mcp.call_tool(
                "create_doc",
                json!({
                    "slug": spec.slug,
                    "title": spec.title,
                    "description": spec.description
                }),
            )?;
        }

        let (title, description) = existing_meta
            .map(|(t, d)| (t.as_str(), d.as_str()))
            .unwrap_or((spec.title, spec.description));
        let existing_files = if created {
            None
        } else {
            let files_val = mcp.call_tool("list_files", json!({ "slug": spec.slug }))?;
            let files: HashSet<String> = files_val["files"]
                .as_array()
                .ok_or_else(|| format!("list_files for '{}' did not return an array", spec.slug))?
                .iter()
                .filter_map(|f| f.as_str().map(str::to_string))
                .collect();
            Some(files)
        };
        ensure_template_file(
            &mut mcp,
            spec.slug,
            SOUL_FILE,
            existing_files.as_ref(),
            &render_soul(spec.slug, title, description),
            spec.soul,
        )?;
        ensure_template_file(
            &mut mcp,
            spec.slug,
            VIEW_FILE,
            existing_files.as_ref(),
            &render_view(spec.slug, title, description),
            spec.view,
        )?;

        let tables_val = mcp.call_tool(
            "list_tables",
            json!({ "slug": spec.slug, "include_internal": false }),
        )?;
        let table_exists = tables_val["tables"]
            .as_array()
            .ok_or_else(|| format!("list_tables for '{}' did not return an array", spec.slug))?
            .iter()
            .any(|t| t["name"].as_str() == Some(spec.table));
        if !table_exists {
            mcp.call_tool(
                "create_table",
                json!({
                    "slug": spec.slug,
                    "name": spec.table,
                    "columns": spec.columns
                }),
            )?;
        }

        let wakeups_val = mcp.call_tool("list_wakeups", json!({ "slug": spec.slug }))?;
        let wakeup_exists = wakeups_val["wakeups"]
            .as_array()
            .ok_or_else(|| format!("list_wakeups for '{}' did not return an array", spec.slug))?
            .iter()
            .any(|w| w["name"].as_str() == Some(spec.wakeup_name));
        if !wakeup_exists {
            mcp.call_tool(
                "create_wakeup",
                json!({
                    "slug": spec.slug,
                    "name": spec.wakeup_name,
                    "schedule": spec.wakeup_schedule,
                    "directive_text": spec.wakeup_directive,
                    "enabled": true
                }),
            )?;
        }

        let mut pending: Vec<(Option<Value>, Vec<Value>)> = Vec::new();
        for ingest in ingests.iter().filter(|i| i.slug == spec.slug) {
            let missing_event = if event_exists(&mut mcp, spec.slug, &ingest.event)? {
                None
            } else {
                Some(ingest.event.clone())
            };
            let mut missing_rows = Vec::new();
            for row in &ingest.rows {
                if !row_exists(&mut mcp, spec.slug, spec.table, spec.row_key_columns, row)? {
                    missing_rows.push(row.clone());
                }
            }
            if missing_event.is_some() || !missing_rows.is_empty() {
                pending.push((missing_event, missing_rows));
            }
        }
        let doc_needs_ingest = !pending.is_empty();

        let keys_val = mcp.call_tool("list_api_keys", json!({ "slug": spec.slug }))?;
        let active_demo_key_ids: Vec<String> = keys_val["keys"]
            .as_array()
            .ok_or_else(|| format!("list_api_keys for '{}' did not return an array", spec.slug))?
            .iter()
            .filter(|k| k["name"].as_str() == Some(DEMO_KEY_NAME) && k["revoked_at"].is_null())
            .filter_map(|k| k["id"].as_str().map(str::to_string))
            .collect();

        let minted_token = if options.mint_keys
            || active_demo_key_ids.is_empty()
            || doc_needs_ingest
        {
            for key_id in &active_demo_key_ids {
                mcp.call_tool("revoke_api_key", json!({ "slug": spec.slug, "id": key_id }))?;
            }
            let minted = mcp.call_tool(
                "mint_api_key",
                json!({
                    "slug": spec.slug,
                    "name": DEMO_KEY_NAME,
                    "scopes": ["read", "write", "sql"]
                }),
            )?;
            let tok = minted["token"]
                .as_str()
                .ok_or_else(|| format!("mint_api_key for '{}' did not return a token", spec.slug))?
                .to_string();
            Some(tok)
        } else {
            None
        };

        let mut events_appended = 0;
        let mut rows_inserted = 0;
        if doc_needs_ingest {
            let tok = minted_token
                .as_deref()
                .ok_or_else(|| format!("missing minted token for '{}'", spec.slug))?;
            let event_uri = format!("/api/v1/docs/{}/events", spec.slug);
            let rows_uri = format!("/api/v1/docs/{}/tables/{}/rows", spec.slug, spec.table);

            for (missing_event, missing_rows) in pending {
                if let Some(event) = missing_event {
                    let (status, body) =
                        send_http(&app, Method::POST, &event_uri, Some(tok), Some(event)).await?;
                    if status != StatusCode::CREATED {
                        return Err(format!(
                            "event append on '{}' failed ({status}): {body}",
                            spec.slug
                        ));
                    }
                    events_appended += 1;
                }
                for row in missing_rows {
                    let (status, body) =
                        send_http(&app, Method::POST, &rows_uri, Some(tok), Some(row)).await?;
                    if status != StatusCode::CREATED {
                        return Err(format!(
                            "row insert on '{}.{}' failed ({status}): {body}",
                            spec.slug, spec.table
                        ));
                    }
                    rows_inserted += 1;
                }
            }
        }

        statuses.push(DocSeedStatus {
            slug: spec.slug.to_string(),
            created,
            table: spec.table.to_string(),
            events_appended,
            rows_inserted,
            minted_token,
        });
    }

    let token_for = |slug: &str| {
        statuses
            .iter()
            .find(|doc| doc.slug == slug)
            .and_then(|doc| doc.minted_token.as_deref())
    };
    let blood_pressure = run_summary_sql(
        &app,
        &mut mcp,
        BLOOD_PRESSURE_SLUG,
        token_for(BLOOD_PRESSURE_SLUG),
        BP_SUMMARY_SQL,
    )
    .await?;
    let medications = run_summary_sql(
        &app,
        &mut mcp,
        MEDICATIONS_SLUG,
        token_for(MEDICATIONS_SLUG),
        MEDS_SUMMARY_SQL,
    )
    .await?;
    let inbox_triage = run_summary_sql(
        &app,
        &mut mcp,
        INBOX_TRIAGE_SLUG,
        token_for(INBOX_TRIAGE_SLUG),
        TRIAGE_SUMMARY_SQL,
    )
    .await?;

    Ok(SeedReport {
        docs: statuses,
        summaries: CoflectSummaries {
            blood_pressure,
            medications,
            inbox_triage,
        },
    })
}
