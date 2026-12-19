use niblet_core::{
    ApiKeyScope, ColumnDef, Error, EventQuery, MAX_SQL_ROWS, MAX_SQL_TIMEOUT_MS,
    MAX_WAKEUP_RUNS_LIMIT, NewEvent, NewWakeup, ReadSqlOptions, Row, RowFilter, RowQuery, Store,
    TableDef, UpdateWakeup, clamp_sql_rows,
};
use serde::Deserialize;
use serde_json::{Value, json};

pub enum ToolCallOutcome {
    Ok(String),
    Error(String),
    UnknownTool(String),
}

pub fn tool_definitions() -> Vec<Value> {
    let column_def_schema = json!({
        "type": "object",
        "properties": {
            "name": { "type": "string" },
            "col_type": { "type": "string", "enum": ["TEXT", "INTEGER", "REAL", "BLOB"] },
            "not_null": { "type": "boolean" },
            "primary_key": { "type": "boolean" },
            "unique": { "type": "boolean" },
            "default": {}
        },
        "required": ["name", "col_type"]
    });

    vec![
        tool_spec(
            "list_docs",
            "List all smart docs in the store.",
            json!({ "type": "object", "properties": {} }),
        ),
        tool_spec(
            "create_doc",
            "Create a new smart doc with default Markdown/MDX files and SQLite base tables.",
            json!({
                "type": "object",
                "properties": {
                    "slug": { "type": "string", "description": "Unique lowercase slug (1-64 chars, [a-z0-9-])." },
                    "title": { "type": "string" },
                    "description": { "type": "string" }
                },
                "required": ["slug", "title"]
            }),
        ),
        tool_spec(
            "get_doc",
            "Get summary metadata for a smart doc.",
            json!({
                "type": "object",
                "properties": { "slug": { "type": "string" } },
                "required": ["slug"]
            }),
        ),
        tool_spec(
            "delete_doc",
            "Delete a smart doc and its directory from the store.",
            json!({
                "type": "object",
                "properties": { "slug": { "type": "string" } },
                "required": ["slug"]
            }),
        ),
        tool_spec(
            "list_files",
            "List all .md and .mdx files inside a smart doc.",
            json!({
                "type": "object",
                "properties": { "slug": { "type": "string" } },
                "required": ["slug"]
            }),
        ),
        tool_spec(
            "read_file",
            "Read a .md or .mdx file from a smart doc.",
            json!({
                "type": "object",
                "properties": {
                    "slug": { "type": "string" },
                    "path": { "type": "string" }
                },
                "required": ["slug", "path"]
            }),
        ),
        tool_spec(
            "write_file",
            "Write a .md or .mdx file inside a smart doc.",
            json!({
                "type": "object",
                "properties": {
                    "slug": { "type": "string" },
                    "path": { "type": "string" },
                    "content": { "type": "string" }
                },
                "required": ["slug", "path", "content"]
            }),
        ),
        tool_spec(
            "list_tables",
            "List relational tables in a smart doc's SQLite database.",
            json!({
                "type": "object",
                "properties": {
                    "slug": { "type": "string" },
                    "include_internal": { "type": "boolean" }
                },
                "required": ["slug"]
            }),
        ),
        tool_spec(
            "create_table",
            "Create a new user relational table in a smart doc.",
            json!({
                "type": "object",
                "properties": {
                    "slug": { "type": "string" },
                    "name": { "type": "string" },
                    "columns": { "type": "array", "items": column_def_schema }
                },
                "required": ["slug", "name", "columns"]
            }),
        ),
        tool_spec(
            "add_column",
            "Add a column to an existing user table in a smart doc.",
            json!({
                "type": "object",
                "properties": {
                    "slug": { "type": "string" },
                    "table": { "type": "string" },
                    "column": column_def_schema
                },
                "required": ["slug", "table", "column"]
            }),
        ),
        tool_spec(
            "drop_table",
            "Drop a user relational table from a smart doc.",
            json!({
                "type": "object",
                "properties": {
                    "slug": { "type": "string" },
                    "table": { "type": "string" }
                },
                "required": ["slug", "table"]
            }),
        ),
        tool_spec(
            "insert_row",
            "Insert a row into a user table.",
            json!({
                "type": "object",
                "properties": {
                    "slug": { "type": "string" },
                    "table": { "type": "string" },
                    "values": { "type": "object" }
                },
                "required": ["slug", "table", "values"]
            }),
        ),
        tool_spec(
            "query_rows",
            "Query rows from a user table with optional filters, ordering, and pagination.",
            json!({
                "type": "object",
                "properties": {
                    "slug": { "type": "string" },
                    "table": { "type": "string" },
                    "filters": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "column": { "type": "string" },
                                "op": { "type": "string", "enum": ["eq", "ne", "lt", "lte", "gt", "gte", "like", "is_null", "is_not_null"] },
                                "value": {}
                            },
                            "required": ["column", "op"]
                        }
                    },
                    "order_by": { "type": "string" },
                    "descending": { "type": "boolean" },
                    "limit": { "type": "integer", "minimum": 0, "maximum": MAX_SQL_ROWS },
                    "offset": { "type": "integer", "minimum": 0 }
                },
                "required": ["slug", "table"]
            }),
        ),
        tool_spec(
            "update_row",
            "Update a row by primary key in a user table.",
            json!({
                "type": "object",
                "properties": {
                    "slug": { "type": "string" },
                    "table": { "type": "string" },
                    "id": {},
                    "patch": { "type": "object" }
                },
                "required": ["slug", "table", "id", "patch"]
            }),
        ),
        tool_spec(
            "delete_row",
            "Delete a row by primary key from a user table.",
            json!({
                "type": "object",
                "properties": {
                    "slug": { "type": "string" },
                    "table": { "type": "string" },
                    "id": {}
                },
                "required": ["slug", "table", "id"]
            }),
        ),
        tool_spec(
            "read_sql",
            "Execute a read-only SELECT query against a smart doc's SQLite database.",
            json!({
                "type": "object",
                "properties": {
                    "slug": { "type": "string" },
                    "sql": { "type": "string" },
                    "params": { "type": "array" },
                    "max_rows": { "type": "integer", "minimum": 0, "maximum": MAX_SQL_ROWS },
                    "timeout_ms": { "type": "integer", "minimum": 1, "maximum": MAX_SQL_TIMEOUT_MS }
                },
                "required": ["slug", "sql"]
            }),
        ),
        tool_spec(
            "append_event",
            "Append an immutable event to _niblet_events.",
            json!({
                "type": "object",
                "properties": {
                    "slug": { "type": "string" },
                    "source": { "type": "string" },
                    "subject": { "type": "string" },
                    "raw_text": { "type": "string" },
                    "captured_at": { "type": "string" },
                    "effective_at": { "type": "string" },
                    "payload": {}
                },
                "required": ["slug", "source", "subject", "raw_text"]
            }),
        ),
        tool_spec(
            "list_events",
            "List events from _niblet_events with optional filters and pagination.",
            json!({
                "type": "object",
                "properties": {
                    "slug": { "type": "string" },
                    "subject": { "type": "string" },
                    "source": { "type": "string" },
                    "limit": { "type": "integer", "minimum": 0, "maximum": MAX_SQL_ROWS },
                    "offset": { "type": "integer", "minimum": 0 }
                },
                "required": ["slug"]
            }),
        ),
        tool_spec(
            "list_wakeups",
            "List recurring wake-ups configured for a smart doc.",
            json!({
                "type": "object",
                "properties": { "slug": { "type": "string" } },
                "required": ["slug"]
            }),
        ),
        tool_spec(
            "create_wakeup",
            "Create a cron or dynamic self-scheduled wake-up for a smart doc.",
            json!({
                "type": "object",
                "properties": {
                    "slug": { "type": "string" },
                    "name": { "type": "string" },
                    "schedule_kind": { "type": "string", "enum": ["cron", "dynamic"] },
                    "schedule": { "type": ["string", "null"] },
                    "directive_text": { "type": "string" },
                    "enabled": { "type": "boolean" },
                    "next_run_at": { "type": ["string", "null"] },
                    "max_retries": { "type": "integer", "minimum": 0 },
                    "metadata": {}
                },
                "required": ["slug", "name", "directive_text"]
            }),
        ),
        tool_spec(
            "update_wakeup",
            "Update an existing wake-up in a smart doc.",
            json!({
                "type": "object",
                "properties": {
                    "slug": { "type": "string" },
                    "id": { "type": "string" },
                    "name": { "type": "string" },
                    "schedule_kind": { "type": "string", "enum": ["cron", "dynamic"] },
                    "schedule": { "type": ["string", "null"] },
                    "directive_text": { "type": "string" },
                    "enabled": { "type": "boolean" },
                    "last_run_at": { "type": ["string", "null"] },
                    "next_run_at": { "type": ["string", "null"] },
                    "max_retries": { "type": "integer", "minimum": 0 },
                    "metadata": {}
                },
                "required": ["slug", "id"]
            }),
        ),
        tool_spec(
            "delete_wakeup",
            "Delete a wake-up from a smart doc.",
            json!({
                "type": "object",
                "properties": {
                    "slug": { "type": "string" },
                    "id": { "type": "string" }
                },
                "required": ["slug", "id"]
            }),
        ),
        tool_spec(
            "list_due_wakeups",
            "Reap expired leases and list enabled wake-ups due at or before now.",
            json!({
                "type": "object",
                "properties": {
                    "slug": { "type": "string" },
                    "now": { "type": "string" }
                },
                "required": ["slug"]
            }),
        ),
        tool_spec(
            "claim_wakeup_run",
            "Claim a lease on a wake-up and start a tracked run.",
            json!({
                "type": "object",
                "properties": {
                    "slug": { "type": "string" },
                    "wakeup_id": { "type": "string" },
                    "lease_seconds": { "type": "integer", "minimum": 1 },
                    "now": { "type": "string" }
                },
                "required": ["slug", "wakeup_id", "lease_seconds"]
            }),
        ),
        tool_spec(
            "complete_wakeup_run",
            "Mark a running wake-up run as succeeded and optionally set its next_run_at.",
            json!({
                "type": "object",
                "properties": {
                    "slug": { "type": "string" },
                    "run_id": { "type": "string" },
                    "next_run_at": { "type": ["string", "null"] },
                    "now": { "type": "string" }
                },
                "required": ["slug", "run_id"]
            }),
        ),
        tool_spec(
            "fail_wakeup_run",
            "Mark a running wake-up run as failed and schedule a retry if retries remain.",
            json!({
                "type": "object",
                "properties": {
                    "slug": { "type": "string" },
                    "run_id": { "type": "string" },
                    "error": { "type": "string" },
                    "retry_at": { "type": ["string", "null"] },
                    "now": { "type": "string" }
                },
                "required": ["slug", "run_id", "error"]
            }),
        ),
        tool_spec(
            "list_wakeup_runs",
            "List recent run history for a wake-up ordered newest first.",
            json!({
                "type": "object",
                "properties": {
                    "slug": { "type": "string" },
                    "wakeup_id": { "type": "string" },
                    "limit": { "type": "integer", "minimum": 0, "maximum": MAX_WAKEUP_RUNS_LIMIT }
                },
                "required": ["slug", "wakeup_id"]
            }),
        ),
        tool_spec(
            "mint_api_key",
            "Mint a per-smart-doc scoped API key. The plaintext token is returned once.",
            json!({
                "type": "object",
                "properties": {
                    "slug": { "type": "string" },
                    "name": { "type": "string" },
                    "scopes": {
                        "type": "array",
                        "items": { "type": "string", "enum": ["read", "write", "sql", "admin"] },
                        "minItems": 1
                    }
                },
                "required": ["slug", "name", "scopes"]
            }),
        ),
        tool_spec(
            "list_api_keys",
            "List API key metadata for a smart doc (never returns secrets or hashes).",
            json!({
                "type": "object",
                "properties": { "slug": { "type": "string" } },
                "required": ["slug"]
            }),
        ),
        tool_spec(
            "revoke_api_key",
            "Revoke a smart doc API key by ID.",
            json!({
                "type": "object",
                "properties": {
                    "slug": { "type": "string" },
                    "id": { "type": "string" }
                },
                "required": ["slug", "id"]
            }),
        ),
    ]
}

fn tool_spec(name: &str, description: &str, input_schema: Value) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": input_schema,
    })
}

pub fn call_tool(store: &Store, name: &str, args: Value) -> ToolCallOutcome {
    let result = match name {
        "list_docs" => handle_list_docs(store),
        "create_doc" => handle_create_doc(store, args),
        "get_doc" => handle_get_doc(store, args),
        "delete_doc" => handle_delete_doc(store, args),
        "list_files" => handle_list_files(store, args),
        "read_file" => handle_read_file(store, args),
        "write_file" => handle_write_file(store, args),
        "list_tables" => handle_list_tables(store, args),
        "create_table" => handle_create_table(store, args),
        "add_column" => handle_add_column(store, args),
        "drop_table" => handle_drop_table(store, args),
        "insert_row" => handle_insert_row(store, args),
        "query_rows" => handle_query_rows(store, args),
        "update_row" => handle_update_row(store, args),
        "delete_row" => handle_delete_row(store, args),
        "read_sql" => handle_read_sql(store, args),
        "append_event" => handle_append_event(store, args),
        "list_events" => handle_list_events(store, args),
        "list_wakeups" => handle_list_wakeups(store, args),
        "create_wakeup" => handle_create_wakeup(store, args),
        "update_wakeup" => handle_update_wakeup(store, args),
        "delete_wakeup" => handle_delete_wakeup(store, args),
        "list_due_wakeups" => handle_list_due_wakeups(store, args),
        "claim_wakeup_run" => handle_claim_wakeup_run(store, args),
        "complete_wakeup_run" => handle_complete_wakeup_run(store, args),
        "fail_wakeup_run" => handle_fail_wakeup_run(store, args),
        "list_wakeup_runs" => handle_list_wakeup_runs(store, args),
        "mint_api_key" => handle_mint_api_key(store, args),
        "list_api_keys" => handle_list_api_keys(store, args),
        "revoke_api_key" => handle_revoke_api_key(store, args),
        other => return ToolCallOutcome::UnknownTool(other.to_string()),
    };

    match result {
        Ok(text) => ToolCallOutcome::Ok(text),
        Err(msg) => ToolCallOutcome::Error(msg),
    }
}

fn parse_args<T: for<'de> Deserialize<'de>>(args: Value) -> Result<T, String> {
    serde_json::from_value(args).map_err(|e| format!("invalid arguments: {e}"))
}

fn to_json_text<T: serde::Serialize>(val: &T) -> Result<String, String> {
    serde_json::to_string(val).map_err(|e| format!("serialization error: {e}"))
}

fn format_core_error(err: Error) -> String {
    match err {
        Error::Sqlite(_) => "database error".to_string(),
        Error::Io(_) => "storage I/O error".to_string(),
        other => other.to_string(),
    }
}

fn handle_list_docs(store: &Store) -> Result<String, String> {
    let docs = store.list_docs().map_err(format_core_error)?;
    to_json_text(&json!({ "docs": docs }))
}

#[derive(Deserialize)]
struct CreateDocArgs {
    slug: String,
    title: String,
    #[serde(default)]
    description: String,
}

fn handle_create_doc(store: &Store, args: Value) -> Result<String, String> {
    let args: CreateDocArgs = parse_args(args)?;
    let doc = store
        .create_doc(&args.slug, &args.title, &args.description)
        .map_err(format_core_error)?;
    let summary = doc.metadata().map_err(format_core_error)?;
    to_json_text(&summary)
}

#[derive(Deserialize)]
struct SlugArgs {
    slug: String,
}

fn handle_get_doc(store: &Store, args: Value) -> Result<String, String> {
    let args: SlugArgs = parse_args(args)?;
    let doc = store.open_cached(&args.slug).map_err(format_core_error)?;
    let summary = doc.metadata().map_err(format_core_error)?;
    to_json_text(&summary)
}

fn handle_delete_doc(store: &Store, args: Value) -> Result<String, String> {
    let args: SlugArgs = parse_args(args)?;
    store.delete_doc(&args.slug).map_err(format_core_error)?;
    to_json_text(&json!({ "deleted": args.slug }))
}

fn handle_list_files(store: &Store, args: Value) -> Result<String, String> {
    let args: SlugArgs = parse_args(args)?;
    let doc = store.open_cached(&args.slug).map_err(format_core_error)?;
    let files = doc.list_files().map_err(format_core_error)?;
    to_json_text(&json!({ "files": files }))
}

#[derive(Deserialize)]
struct ReadFileArgs {
    slug: String,
    path: String,
}

fn handle_read_file(store: &Store, args: Value) -> Result<String, String> {
    let args: ReadFileArgs = parse_args(args)?;
    let doc = store.open_cached(&args.slug).map_err(format_core_error)?;
    let content = doc.read_file(&args.path).map_err(format_core_error)?;
    to_json_text(&json!({ "path": args.path, "content": content }))
}

#[derive(Deserialize)]
struct WriteFileArgs {
    slug: String,
    path: String,
    content: String,
}

fn handle_write_file(store: &Store, args: Value) -> Result<String, String> {
    let args: WriteFileArgs = parse_args(args)?;
    let doc = store.open_cached(&args.slug).map_err(format_core_error)?;
    doc.write_file(&args.path, &args.content)
        .map_err(format_core_error)?;
    to_json_text(&json!({ "path": args.path, "bytes": args.content.len() }))
}

#[derive(Deserialize)]
struct ListTablesArgs {
    slug: String,
    #[serde(default)]
    include_internal: bool,
}

fn handle_list_tables(store: &Store, args: Value) -> Result<String, String> {
    let args: ListTablesArgs = parse_args(args)?;
    let doc = store.open_cached(&args.slug).map_err(format_core_error)?;
    let tables = doc
        .list_tables(args.include_internal)
        .map_err(format_core_error)?;
    to_json_text(&json!({ "tables": tables }))
}

#[derive(Deserialize)]
struct CreateTableArgs {
    slug: String,
    name: String,
    columns: Vec<ColumnDef>,
}

fn handle_create_table(store: &Store, args: Value) -> Result<String, String> {
    let args: CreateTableArgs = parse_args(args)?;
    let doc = store.open_cached(&args.slug).map_err(format_core_error)?;
    let def = TableDef {
        name: args.name.clone(),
        columns: args.columns,
    };
    doc.create_table(&def).map_err(format_core_error)?;
    let table = doc
        .list_tables(false)
        .map_err(format_core_error)?
        .into_iter()
        .find(|t| t.name == args.name)
        .ok_or_else(|| format!("table '{}' not found", args.name))?;
    to_json_text(&table)
}

#[derive(Deserialize)]
struct AddColumnArgs {
    slug: String,
    table: String,
    column: ColumnDef,
}

fn handle_add_column(store: &Store, args: Value) -> Result<String, String> {
    let args: AddColumnArgs = parse_args(args)?;
    let doc = store.open_cached(&args.slug).map_err(format_core_error)?;
    doc.add_column(&args.table, &args.column)
        .map_err(format_core_error)?;
    let table = doc
        .list_tables(false)
        .map_err(format_core_error)?
        .into_iter()
        .find(|t| t.name == args.table)
        .ok_or_else(|| format!("table '{}' not found", args.table))?;
    to_json_text(&table)
}

#[derive(Deserialize)]
struct TableArgs {
    slug: String,
    table: String,
}

fn handle_drop_table(store: &Store, args: Value) -> Result<String, String> {
    let args: TableArgs = parse_args(args)?;
    let doc = store.open_cached(&args.slug).map_err(format_core_error)?;
    doc.drop_table(&args.table).map_err(format_core_error)?;
    to_json_text(&json!({ "dropped": args.table }))
}

#[derive(Deserialize)]
struct InsertRowArgs {
    slug: String,
    table: String,
    values: Row,
}

fn handle_insert_row(store: &Store, args: Value) -> Result<String, String> {
    let args: InsertRowArgs = parse_args(args)?;
    let doc = store.open_cached(&args.slug).map_err(format_core_error)?;
    let row = doc
        .insert_row(&args.table, &args.values)
        .map_err(format_core_error)?;
    to_json_text(&row)
}

#[derive(Deserialize)]
struct QueryRowsArgs {
    slug: String,
    table: String,
    #[serde(default)]
    filters: Vec<RowFilter>,
    order_by: Option<String>,
    #[serde(default)]
    descending: bool,
    limit: Option<usize>,
    offset: Option<usize>,
}

fn handle_query_rows(store: &Store, args: Value) -> Result<String, String> {
    let args: QueryRowsArgs = parse_args(args)?;
    let doc = store.open_cached(&args.slug).map_err(format_core_error)?;
    let query = RowQuery {
        filters: args.filters,
        order_by: args.order_by,
        descending: args.descending,
        limit: Some(clamp_sql_rows(args.limit)),
        offset: args.offset,
    };
    let rows = doc
        .query_rows(&args.table, &query)
        .map_err(format_core_error)?;
    to_json_text(&json!({ "rows": rows }))
}

#[derive(Deserialize)]
struct UpdateRowArgs {
    slug: String,
    table: String,
    id: Value,
    patch: Row,
}

fn handle_update_row(store: &Store, args: Value) -> Result<String, String> {
    let args: UpdateRowArgs = parse_args(args)?;
    let doc = store.open_cached(&args.slug).map_err(format_core_error)?;
    let row = doc
        .update_row(&args.table, args.id, &args.patch)
        .map_err(format_core_error)?;
    to_json_text(&row)
}

#[derive(Deserialize)]
struct DeleteRowArgs {
    slug: String,
    table: String,
    id: Value,
}

fn handle_delete_row(store: &Store, args: Value) -> Result<String, String> {
    let args: DeleteRowArgs = parse_args(args)?;
    let doc = store.open_cached(&args.slug).map_err(format_core_error)?;
    doc.delete_row(&args.table, args.id)
        .map_err(format_core_error)?;
    to_json_text(&json!({ "deleted": true }))
}

#[derive(Deserialize)]
struct ReadSqlArgs {
    slug: String,
    sql: String,
    #[serde(default)]
    params: Vec<Value>,
    max_rows: Option<usize>,
    timeout_ms: Option<u64>,
}

fn handle_read_sql(store: &Store, args: Value) -> Result<String, String> {
    let args: ReadSqlArgs = parse_args(args)?;
    let doc = store.open_cached(&args.slug).map_err(format_core_error)?;
    let options = ReadSqlOptions::from_request(args.max_rows, args.timeout_ms);
    let result = doc
        .read_sql_with_options(&args.sql, &args.params, options)
        .map_err(format_core_error)?;
    to_json_text(&result)
}

#[derive(Deserialize)]
struct AppendEventArgs {
    slug: String,
    #[serde(flatten)]
    event: NewEvent,
}

fn handle_append_event(store: &Store, args: Value) -> Result<String, String> {
    let args: AppendEventArgs = parse_args(args)?;
    let doc = store.open_cached(&args.slug).map_err(format_core_error)?;
    let event = doc.append_event(args.event).map_err(format_core_error)?;
    to_json_text(&event)
}

#[derive(Deserialize)]
struct ListEventsArgs {
    slug: String,
    subject: Option<String>,
    source: Option<String>,
    limit: Option<usize>,
    offset: Option<usize>,
}

fn handle_list_events(store: &Store, args: Value) -> Result<String, String> {
    let args: ListEventsArgs = parse_args(args)?;
    let doc = store.open_cached(&args.slug).map_err(format_core_error)?;
    let query = EventQuery {
        subject: args.subject,
        source: args.source,
        limit: Some(clamp_sql_rows(args.limit)),
        offset: args.offset,
        descending: false,
    };
    let events = doc.list_events(&query).map_err(format_core_error)?;
    to_json_text(&json!({ "events": events }))
}

fn handle_list_wakeups(store: &Store, args: Value) -> Result<String, String> {
    let args: SlugArgs = parse_args(args)?;
    let doc = store.open_cached(&args.slug).map_err(format_core_error)?;
    let wakeups = doc.list_wakeups().map_err(format_core_error)?;
    to_json_text(&json!({ "wakeups": wakeups }))
}

#[derive(Deserialize)]
struct CreateWakeupArgs {
    slug: String,
    #[serde(flatten)]
    wakeup: NewWakeup,
}

fn handle_create_wakeup(store: &Store, args: Value) -> Result<String, String> {
    let args: CreateWakeupArgs = parse_args(args)?;
    let doc = store.open_cached(&args.slug).map_err(format_core_error)?;
    let wakeup = doc.create_wakeup(args.wakeup).map_err(format_core_error)?;
    to_json_text(&wakeup)
}

#[derive(Deserialize)]
struct UpdateWakeupArgs {
    slug: String,
    id: String,
    #[serde(flatten)]
    patch: UpdateWakeup,
}

fn handle_update_wakeup(store: &Store, args: Value) -> Result<String, String> {
    let args: UpdateWakeupArgs = parse_args(args)?;
    let doc = store.open_cached(&args.slug).map_err(format_core_error)?;
    let wakeup = doc
        .update_wakeup(&args.id, args.patch)
        .map_err(format_core_error)?;
    to_json_text(&wakeup)
}

#[derive(Deserialize)]
struct DocIdArgs {
    slug: String,
    id: String,
}

fn handle_delete_wakeup(store: &Store, args: Value) -> Result<String, String> {
    let args: DocIdArgs = parse_args(args)?;
    let doc = store.open_cached(&args.slug).map_err(format_core_error)?;
    doc.delete_wakeup(&args.id).map_err(format_core_error)?;
    to_json_text(&json!({ "deleted": true }))
}

#[derive(Deserialize)]
struct ListDueWakeupsArgs {
    slug: String,
    now: Option<String>,
}

fn handle_list_due_wakeups(store: &Store, args: Value) -> Result<String, String> {
    let args: ListDueWakeupsArgs = parse_args(args)?;
    let doc = store.open_cached(&args.slug).map_err(format_core_error)?;
    let wakeups = doc
        .list_due_wakeups(args.now.as_deref())
        .map_err(format_core_error)?;
    to_json_text(&json!({ "wakeups": wakeups }))
}

#[derive(Deserialize)]
struct ClaimWakeupRunArgs {
    slug: String,
    wakeup_id: String,
    lease_seconds: i64,
    now: Option<String>,
}

fn handle_claim_wakeup_run(store: &Store, args: Value) -> Result<String, String> {
    let args: ClaimWakeupRunArgs = parse_args(args)?;
    let doc = store.open_cached(&args.slug).map_err(format_core_error)?;
    let run = doc
        .claim_wakeup_run(&args.wakeup_id, args.lease_seconds, args.now.as_deref())
        .map_err(format_core_error)?;
    to_json_text(&run)
}

#[derive(Deserialize)]
struct CompleteWakeupRunArgs {
    slug: String,
    run_id: String,
    next_run_at: Option<String>,
    now: Option<String>,
}

fn handle_complete_wakeup_run(store: &Store, args: Value) -> Result<String, String> {
    let args: CompleteWakeupRunArgs = parse_args(args)?;
    let doc = store.open_cached(&args.slug).map_err(format_core_error)?;
    let run = doc
        .complete_wakeup_run(
            &args.run_id,
            args.next_run_at.as_deref(),
            args.now.as_deref(),
        )
        .map_err(format_core_error)?;
    to_json_text(&run)
}

#[derive(Deserialize)]
struct FailWakeupRunArgs {
    slug: String,
    run_id: String,
    error: String,
    retry_at: Option<String>,
    now: Option<String>,
}

fn handle_fail_wakeup_run(store: &Store, args: Value) -> Result<String, String> {
    let args: FailWakeupRunArgs = parse_args(args)?;
    let doc = store.open_cached(&args.slug).map_err(format_core_error)?;
    let run = doc
        .fail_wakeup_run(
            &args.run_id,
            &args.error,
            args.retry_at.as_deref(),
            args.now.as_deref(),
        )
        .map_err(format_core_error)?;
    to_json_text(&run)
}

#[derive(Deserialize)]
struct ListWakeupRunsArgs {
    slug: String,
    wakeup_id: String,
    limit: Option<usize>,
}

fn handle_list_wakeup_runs(store: &Store, args: Value) -> Result<String, String> {
    let args: ListWakeupRunsArgs = parse_args(args)?;
    let doc = store.open_cached(&args.slug).map_err(format_core_error)?;
    let runs = doc
        .list_wakeup_runs(&args.wakeup_id, args.limit)
        .map_err(format_core_error)?;
    to_json_text(&json!({ "runs": runs }))
}

#[derive(Deserialize)]
struct MintApiKeyArgs {
    slug: String,
    name: String,
    scopes: Vec<ApiKeyScope>,
}

fn handle_mint_api_key(store: &Store, args: Value) -> Result<String, String> {
    let args: MintApiKeyArgs = parse_args(args)?;
    let doc = store.open_cached(&args.slug).map_err(format_core_error)?;
    let minted = doc
        .mint_api_key(&args.name, &args.scopes)
        .map_err(format_core_error)?;
    to_json_text(&minted)
}

fn handle_list_api_keys(store: &Store, args: Value) -> Result<String, String> {
    let args: SlugArgs = parse_args(args)?;
    let doc = store.open_cached(&args.slug).map_err(format_core_error)?;
    let keys = doc.list_api_keys().map_err(format_core_error)?;
    to_json_text(&json!({ "keys": keys }))
}

fn handle_revoke_api_key(store: &Store, args: Value) -> Result<String, String> {
    let args: DocIdArgs = parse_args(args)?;
    let doc = store.open_cached(&args.slug).map_err(format_core_error)?;
    let info = doc.revoke_api_key(&args.id).map_err(format_core_error)?;
    to_json_text(&info)
}
