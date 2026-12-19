use std::io::{self, BufRead, Write};

use niblet_core::Store;
use serde_json::{Value, json};

use crate::tools::{ToolCallOutcome, call_tool, tool_definitions};
use crate::{server_name, server_version};

pub const SUPPORTED_PROTOCOL_VERSIONS: &[&str] = &["2024-11-05"];
const DEFAULT_PROTOCOL_VERSION: &str = "2024-11-05";

const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;

pub struct McpServer {
    store: Store,
}

impl McpServer {
    pub fn new(store: Store) -> Self {
        Self { store }
    }

    pub fn run_stdio(&self) -> io::Result<()> {
        let stdin = io::stdin();
        let stdout = io::stdout();
        self.serve(stdin.lock(), stdout.lock())
    }

    pub fn serve<R: BufRead, W: Write>(&self, mut reader: R, mut writer: W) -> io::Result<()> {
        let mut line = String::new();
        loop {
            line.clear();
            let bytes = reader.read_line(&mut line)?;
            if bytes == 0 {
                break;
            }
            if let Some(response) = self.handle_line(&line) {
                writeln!(writer, "{response}")?;
                writer.flush()?;
            }
        }
        Ok(())
    }

    pub fn handle_line(&self, line: &str) -> Option<String> {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return None;
        }

        let msg: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(_) => return Some(error_response(Value::Null, PARSE_ERROR, "parse error")),
        };

        let Some(obj) = msg.as_object() else {
            return Some(error_response(
                Value::Null,
                INVALID_REQUEST,
                "invalid request",
            ));
        };

        let id = obj.get("id").cloned();

        if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
            return Some(error_response(
                id.unwrap_or(Value::Null),
                INVALID_REQUEST,
                "jsonrpc must be '2.0'",
            ));
        }

        let Some(method) = obj.get("method").and_then(Value::as_str) else {
            return Some(error_response(
                id.unwrap_or(Value::Null),
                INVALID_REQUEST,
                "missing method",
            ));
        };

        let params = obj.get("params").cloned().unwrap_or_else(|| json!({}));

        let id = id?;

        let resp = match method {
            "initialize" => self.handle_initialize(id, &params),
            "ping" => ok_response(id, json!({})),
            "tools/list" => ok_response(id, json!({ "tools": tool_definitions() })),
            "tools/call" => self.handle_tools_call(id, params),
            other => error_response(id, METHOD_NOT_FOUND, &format!("method not found: {other}")),
        };

        Some(resp)
    }

    fn handle_initialize(&self, id: Value, params: &Value) -> String {
        let requested = params
            .get("protocolVersion")
            .and_then(Value::as_str)
            .unwrap_or(DEFAULT_PROTOCOL_VERSION);

        let protocol_version = if SUPPORTED_PROTOCOL_VERSIONS.contains(&requested) {
            requested
        } else {
            DEFAULT_PROTOCOL_VERSION
        };

        ok_response(
            id,
            json!({
                "protocolVersion": protocol_version,
                "capabilities": {
                    "tools": {}
                },
                "serverInfo": {
                    "name": server_name(),
                    "version": server_version()
                }
            }),
        )
    }

    fn handle_tools_call(&self, id: Value, params: Value) -> String {
        let Some(obj) = params.as_object() else {
            return error_response(id, INVALID_PARAMS, "params must be an object");
        };
        let Some(name) = obj.get("name").and_then(Value::as_str) else {
            return error_response(id, INVALID_PARAMS, "missing tool name");
        };
        let arguments = obj.get("arguments").cloned().unwrap_or_else(|| json!({}));

        match call_tool(&self.store, name, arguments) {
            ToolCallOutcome::Ok(text) => ok_response(
                id,
                json!({
                    "content": [{ "type": "text", "text": text }]
                }),
            ),
            ToolCallOutcome::Error(message) => ok_response(
                id,
                json!({
                    "content": [{ "type": "text", "text": message }],
                    "isError": true
                }),
            ),
            ToolCallOutcome::UnknownTool(tool) => {
                error_response(id, INVALID_PARAMS, &format!("unknown tool: {tool}"))
            }
        }
    }
}

fn ok_response(id: Value, result: Value) -> String {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result
    })
    .to_string()
}

fn error_response(id: Value, code: i64, message: &str) -> String {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message
        }
    })
    .to_string()
}
