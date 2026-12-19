use std::io::Cursor;

use niblet_core::{MAX_SQL_RESPONSE_BYTES, Store};
use niblet_mcp::{McpServer, SUPPORTED_PROTOCOL_VERSIONS};
use serde_json::{Value, json};
use tempfile::tempdir;

fn run_messages(server: &McpServer, messages: &[Value]) -> Vec<Value> {
    let input = messages
        .iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    let mut output = Vec::new();
    server
        .serve(Cursor::new(input.as_bytes()), &mut output)
        .unwrap();

    let text = String::from_utf8(output).unwrap();
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn call_tool(server: &McpServer, id: i64, name: &str, arguments: Value) -> Value {
    let responses = run_messages(
        server,
        &[json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "tools/call",
            "params": { "name": name, "arguments": arguments }
        })],
    );
    assert_eq!(responses.len(), 1);
    responses.into_iter().next().unwrap()
}

fn parse_tool_ok(resp: &Value) -> Value {
    assert!(resp.get("error").is_none(), "unexpected rpc error: {resp}");
    let result = &resp["result"];
    assert_ne!(
        result.get("isError").and_then(Value::as_bool),
        Some(true),
        "unexpected tool error: {result}"
    );
    let text = result["content"][0]["text"].as_str().unwrap();
    serde_json::from_str(text).unwrap()
}

#[test]
fn mcp_lifecycle_initialize_notification_ping_and_tools_list() {
    let dir = tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let server = McpServer::new(store);

    assert_eq!(SUPPORTED_PROTOCOL_VERSIONS, &["2024-11-05"]);

    let responses = run_messages(
        &server,
        &[
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": { "protocolVersion": "2025-03-26" }
            }),
            json!({
                "jsonrpc": "2.0",
                "method": "notifications/initialized"
            }),
            json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "ping"
            }),
            json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/list"
            }),
        ],
    );

    assert_eq!(responses.len(), 3);

    assert_eq!(responses[0]["id"], 1);
    assert_eq!(responses[0]["result"]["protocolVersion"], "2024-11-05");
    assert_eq!(responses[0]["result"]["serverInfo"]["name"], "niblet-mcp");
    assert!(responses[0]["result"]["capabilities"]["tools"].is_object());

    assert_eq!(responses[1]["id"], 2);
    assert_eq!(responses[1]["result"], json!({}));

    assert_eq!(responses[2]["id"], 3);
    let tools = responses[2]["result"]["tools"].as_array().unwrap();
    let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    for expected in [
        "list_docs",
        "create_doc",
        "get_doc",
        "delete_doc",
        "list_files",
        "read_file",
        "write_file",
        "list_tables",
        "create_table",
        "add_column",
        "drop_table",
        "insert_row",
        "query_rows",
        "update_row",
        "delete_row",
        "read_sql",
        "append_event",
        "list_events",
        "list_wakeups",
        "create_wakeup",
        "update_wakeup",
        "delete_wakeup",
        "list_due_wakeups",
        "claim_wakeup_run",
        "complete_wakeup_run",
        "fail_wakeup_run",
        "list_wakeup_runs",
        "mint_api_key",
        "list_api_keys",
        "revoke_api_key",
    ] {
        assert!(names.contains(&expected), "missing MCP tool: {expected}");
    }
    assert!(tools.iter().all(|t| t["inputSchema"].is_object()));
}

#[test]
fn mcp_full_tool_round_trip() {
    let dir = tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let server = McpServer::new(store.clone());

    let created = parse_tool_ok(&call_tool(
        &server,
        1,
        "create_doc",
        json!({ "slug": "coflect", "title": "Coflect", "description": "Notes" }),
    ));
    assert_eq!(created["slug"], "coflect");

    let docs = parse_tool_ok(&call_tool(&server, 2, "list_docs", json!({})));
    assert_eq!(docs["docs"].as_array().unwrap().len(), 1);

    let fetched = parse_tool_ok(&call_tool(
        &server,
        3,
        "get_doc",
        json!({ "slug": "coflect" }),
    ));
    assert_eq!(fetched["title"], "Coflect");

    let files = parse_tool_ok(&call_tool(
        &server,
        4,
        "list_files",
        json!({ "slug": "coflect" }),
    ));
    assert_eq!(files["files"], json!(["README.md", "SOUL.md", "VIEW.mdx"]));

    let wrote = parse_tool_ok(&call_tool(
        &server,
        5,
        "write_file",
        json!({ "slug": "coflect", "path": "VIEW.mdx", "content": "# Live View\n" }),
    ));
    assert_eq!(wrote["bytes"], 12);

    let read = parse_tool_ok(&call_tool(
        &server,
        6,
        "read_file",
        json!({ "slug": "coflect", "path": "VIEW.mdx" }),
    ));
    assert_eq!(read["content"], "# Live View\n");

    let table = parse_tool_ok(&call_tool(
        &server,
        7,
        "create_table",
        json!({
            "slug": "coflect",
            "name": "bookmarks",
            "columns": [
                { "name": "id", "col_type": "INTEGER", "primary_key": true },
                { "name": "url", "col_type": "TEXT", "not_null": true }
            ]
        }),
    ));
    assert_eq!(table["name"], "bookmarks");

    let table_with_col = parse_tool_ok(&call_tool(
        &server,
        8,
        "add_column",
        json!({
            "slug": "coflect",
            "table": "bookmarks",
            "column": { "name": "tag", "col_type": "TEXT", "default": "inbox" }
        }),
    ));
    assert_eq!(table_with_col["columns"].as_array().unwrap().len(), 3);

    let tables = parse_tool_ok(&call_tool(
        &server,
        9,
        "list_tables",
        json!({ "slug": "coflect", "include_internal": false }),
    ));
    assert_eq!(tables["tables"].as_array().unwrap().len(), 1);

    let inserted = parse_tool_ok(&call_tool(
        &server,
        10,
        "insert_row",
        json!({
            "slug": "coflect",
            "table": "bookmarks",
            "values": { "url": "https://example.com" }
        }),
    ));
    let row_id = inserted["id"].clone();
    assert_eq!(inserted["tag"], "inbox");

    let queried = parse_tool_ok(&call_tool(
        &server,
        11,
        "query_rows",
        json!({
            "slug": "coflect",
            "table": "bookmarks",
            "filters": [{ "column": "tag", "op": "eq", "value": "inbox" }]
        }),
    ));
    assert_eq!(queried["rows"].as_array().unwrap().len(), 1);

    let updated = parse_tool_ok(&call_tool(
        &server,
        12,
        "update_row",
        json!({
            "slug": "coflect",
            "table": "bookmarks",
            "id": row_id,
            "patch": { "tag": "reading" }
        }),
    ));
    assert_eq!(updated["tag"], "reading");

    let sql_res = parse_tool_ok(&call_tool(
        &server,
        13,
        "read_sql",
        json!({
            "slug": "coflect",
            "sql": "SELECT url, tag FROM bookmarks WHERE tag = ?1",
            "params": ["reading"],
            "max_rows": 50
        }),
    ));
    assert_eq!(sql_res["rows"], json!([["https://example.com", "reading"]]));

    let blocked_sql = call_tool(
        &server,
        14,
        "read_sql",
        json!({ "slug": "coflect", "sql": "SELECT * FROM _niblet_api_keys" }),
    );
    assert_eq!(blocked_sql["result"]["isError"], true);

    let oversized_sql = call_tool(
        &server,
        140,
        "read_sql",
        json!({
            "slug": "coflect",
            "sql": "WITH RECURSIVE r(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r WHERE n < 200) SELECT hex(zeroblob(5000)) FROM r",
            "max_rows": 200
        }),
    );
    assert_eq!(oversized_sql["result"]["isError"], true);
    assert!(
        oversized_sql["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains(&MAX_SQL_RESPONSE_BYTES.to_string())
    );

    let deleted_row = parse_tool_ok(&call_tool(
        &server,
        15,
        "delete_row",
        json!({ "slug": "coflect", "table": "bookmarks", "id": row_id }),
    ));
    assert_eq!(deleted_row["deleted"], true);

    let dropped = parse_tool_ok(&call_tool(
        &server,
        16,
        "drop_table",
        json!({ "slug": "coflect", "table": "bookmarks" }),
    ));
    assert_eq!(dropped["dropped"], "bookmarks");

    let ev = parse_tool_ok(&call_tool(
        &server,
        17,
        "append_event",
        json!({
            "slug": "coflect",
            "source": "voice",
            "subject": "idea",
            "raw_text": "Add MCP support"
        }),
    ));
    assert_eq!(ev["subject"], "idea");

    let events = parse_tool_ok(&call_tool(
        &server,
        18,
        "list_events",
        json!({ "slug": "coflect", "source": "voice" }),
    ));
    assert_eq!(events["events"].as_array().unwrap().len(), 1);

    let wu = parse_tool_ok(&call_tool(
        &server,
        19,
        "create_wakeup",
        json!({
            "slug": "coflect",
            "name": "nightly",
            "schedule": "0 22 * * *",
            "directive_text": "Summarize events",
            "next_run_at": "2026-12-20T22:00:00Z"
        }),
    ));
    let wu_id = wu["id"].as_str().unwrap().to_string();

    let wu_updated = parse_tool_ok(&call_tool(
        &server,
        20,
        "update_wakeup",
        json!({
            "slug": "coflect",
            "id": wu_id,
            "enabled": false,
            "next_run_at": null
        }),
    ));
    assert_eq!(wu_updated["enabled"], false);
    assert!(wu_updated["next_run_at"].is_null());

    let wakeups = parse_tool_ok(&call_tool(
        &server,
        21,
        "list_wakeups",
        json!({ "slug": "coflect" }),
    ));
    assert_eq!(wakeups["wakeups"].as_array().unwrap().len(), 1);

    let wu_del = parse_tool_ok(&call_tool(
        &server,
        22,
        "delete_wakeup",
        json!({ "slug": "coflect", "id": wu_id }),
    ));
    assert_eq!(wu_del["deleted"], true);

    let minted = parse_tool_ok(&call_tool(
        &server,
        23,
        "mint_api_key",
        json!({ "slug": "coflect", "name": "agent", "scopes": ["read", "sql"] }),
    ));
    let key_id = minted["key"]["id"].as_str().unwrap().to_string();
    let token = minted["token"].as_str().unwrap().to_string();
    assert!(token.starts_with("nbl_"));

    let keys = parse_tool_ok(&call_tool(
        &server,
        24,
        "list_api_keys",
        json!({ "slug": "coflect" }),
    ));
    assert_eq!(keys["keys"].as_array().unwrap().len(), 1);
    assert!(!keys.to_string().contains(&token));

    let revoked = parse_tool_ok(&call_tool(
        &server,
        25,
        "revoke_api_key",
        json!({ "slug": "coflect", "id": key_id }),
    ));
    assert!(revoked["revoked_at"].is_string());

    let deleted_doc = parse_tool_ok(&call_tool(
        &server,
        26,
        "delete_doc",
        json!({ "slug": "coflect" }),
    ));
    assert_eq!(deleted_doc["deleted"], "coflect");
    assert!(store.list_docs().unwrap().is_empty());
}

#[test]
fn mcp_error_handling_for_unknown_tools_invalid_params_and_malformed_json() {
    let dir = tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let server = McpServer::new(store);

    let parse_err: Value = serde_json::from_str(&server.handle_line("{bad json").unwrap()).unwrap();
    assert_eq!(parse_err["error"]["code"], -32700);
    assert!(parse_err["id"].is_null());

    let bad_version: Value = serde_json::from_str(
        &server
            .handle_line(&json!({"jsonrpc": "1.0", "id": 1, "method": "ping"}).to_string())
            .unwrap(),
    )
    .unwrap();
    assert_eq!(bad_version["error"]["code"], -32600);

    let unknown_method = run_messages(
        &server,
        &[json!({ "jsonrpc": "2.0", "id": 2, "method": "no/such/method" })],
    );
    assert_eq!(unknown_method[0]["error"]["code"], -32601);

    let missing_name = run_messages(
        &server,
        &[json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {} })],
    );
    assert_eq!(missing_name[0]["error"]["code"], -32602);

    let unknown_tool = call_tool(&server, 4, "does_not_exist", json!({}));
    assert_eq!(unknown_tool["error"]["code"], -32602);

    let missing_arg = call_tool(&server, 5, "get_doc", json!({}));
    assert_eq!(missing_arg["result"]["isError"], true);
}

#[test]
fn mcp_dynamic_wakeup_lifecycle_and_retry_tools() {
    let dir = tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let server = McpServer::new(store);

    let tools_resp = run_messages(
        &server,
        &[json!({ "jsonrpc": "2.0", "id": 0, "method": "tools/list", "params": {} })],
    );
    let tools = tools_resp[0]["result"]["tools"].as_array().unwrap();
    for name in [
        "list_due_wakeups",
        "claim_wakeup_run",
        "complete_wakeup_run",
        "fail_wakeup_run",
    ] {
        let spec = tools.iter().find(|t| t["name"] == name).unwrap();
        assert!(
            spec["inputSchema"]["properties"].get("now").is_none(),
            "tool {name} must not expose caller-supplied now"
        );
    }
    let complete_spec = tools
        .iter()
        .find(|t| t["name"] == "complete_wakeup_run")
        .unwrap();
    assert!(
        complete_spec["description"]
            .as_str()
            .unwrap()
            .contains("cron")
    );

    let _ = parse_tool_ok(&call_tool(
        &server,
        1,
        "create_doc",
        json!({ "slug": "scheduler", "title": "Scheduler" }),
    ));

    let bad_dynamic = call_tool(
        &server,
        2,
        "create_wakeup",
        json!({
            "slug": "scheduler",
            "name": "bad",
            "schedule_kind": "dynamic",
            "schedule": "0 9 * * *",
            "directive_text": "Should fail"
        }),
    );
    assert_eq!(bad_dynamic["result"]["isError"], true);

    let created = parse_tool_ok(&call_tool(
        &server,
        3,
        "create_wakeup",
        json!({
            "slug": "scheduler",
            "name": "adaptive-check",
            "schedule_kind": "dynamic",
            "directive_text": "Check status and set next_run_at",
            "next_run_at": "2020-01-01T10:00:00Z",
            "max_retries": 2
        }),
    ));
    let wakeup_id = created["id"].as_str().unwrap().to_string();
    assert_eq!(created["schedule_kind"], "dynamic");
    assert!(created["schedule"].is_null());
    assert_eq!(created["max_retries"], 2);

    let due = parse_tool_ok(&call_tool(
        &server,
        4,
        "list_due_wakeups",
        json!({ "slug": "scheduler" }),
    ));
    assert_eq!(due["wakeups"].as_array().unwrap().len(), 1);
    assert_eq!(due["wakeups"][0]["id"], wakeup_id);

    let run1 = parse_tool_ok(&call_tool(
        &server,
        5,
        "claim_wakeup_run",
        json!({
            "slug": "scheduler",
            "wakeup_id": wakeup_id,
            "lease_seconds": 60
        }),
    ));
    let run1_id = run1["id"].as_str().unwrap().to_string();
    assert_eq!(run1["status"], "running");
    assert_eq!(run1["attempt"], 1);

    let double_claim = call_tool(
        &server,
        6,
        "claim_wakeup_run",
        json!({
            "slug": "scheduler",
            "wakeup_id": wakeup_id,
            "lease_seconds": 60
        }),
    );
    assert_eq!(double_claim["result"]["isError"], true);

    let failed = parse_tool_ok(&call_tool(
        &server,
        7,
        "fail_wakeup_run",
        json!({
            "slug": "scheduler",
            "run_id": run1_id,
            "error": "rate limited",
            "retry_at": "2020-01-01T10:05:00Z"
        }),
    ));
    assert_eq!(failed["status"], "failed");
    assert_eq!(failed["next_run_at_set"], "2020-01-01T10:05:00.000Z");

    let run2 = parse_tool_ok(&call_tool(
        &server,
        8,
        "claim_wakeup_run",
        json!({
            "slug": "scheduler",
            "wakeup_id": wakeup_id,
            "lease_seconds": 60
        }),
    ));
    let run2_id = run2["id"].as_str().unwrap().to_string();
    assert_eq!(run2["attempt"], 2);

    let completed = parse_tool_ok(&call_tool(
        &server,
        9,
        "complete_wakeup_run",
        json!({
            "slug": "scheduler",
            "run_id": run2_id,
            "next_run_at": "2099-01-01T08:00:00Z"
        }),
    ));
    assert_eq!(completed["status"], "succeeded");
    assert_eq!(completed["next_run_at_set"], "2099-01-01T08:00:00.000Z");

    let claim_future = call_tool(
        &server,
        10,
        "claim_wakeup_run",
        json!({
            "slug": "scheduler",
            "wakeup_id": wakeup_id,
            "lease_seconds": 60
        }),
    );
    assert_eq!(claim_future["result"]["isError"], true);

    let runs = parse_tool_ok(&call_tool(
        &server,
        11,
        "list_wakeup_runs",
        json!({ "slug": "scheduler", "wakeup_id": wakeup_id, "limit": 10 }),
    ));
    let run_list = runs["runs"].as_array().unwrap();
    assert_eq!(run_list.len(), 2);
    assert_eq!(run_list[0]["id"], run2_id);
    assert_eq!(run_list[0]["status"], "succeeded");
    assert_eq!(run_list[1]["id"], run1_id);
    assert_eq!(run_list[1]["status"], "failed");

    let cron = parse_tool_ok(&call_tool(
        &server,
        12,
        "create_wakeup",
        json!({
            "slug": "scheduler",
            "name": "daily-cron",
            "schedule_kind": "cron",
            "schedule": "0 9 * * *",
            "directive_text": "Daily check",
            "next_run_at": "2020-01-01T09:00:00Z"
        }),
    ));
    let cron_id = cron["id"].as_str().unwrap().to_string();
    let cron_run = parse_tool_ok(&call_tool(
        &server,
        13,
        "claim_wakeup_run",
        json!({
            "slug": "scheduler",
            "wakeup_id": cron_id,
            "lease_seconds": 60
        }),
    ));
    let cron_run_id = cron_run["id"].as_str().unwrap().to_string();

    let missing_next = call_tool(
        &server,
        14,
        "complete_wakeup_run",
        json!({
            "slug": "scheduler",
            "run_id": cron_run_id
        }),
    );
    assert_eq!(missing_next["result"]["isError"], true);

    let cron_done = parse_tool_ok(&call_tool(
        &server,
        15,
        "complete_wakeup_run",
        json!({
            "slug": "scheduler",
            "run_id": cron_run_id,
            "next_run_at": "2099-01-02T09:00:00Z"
        }),
    ));
    assert_eq!(cron_done["status"], "succeeded");
}
