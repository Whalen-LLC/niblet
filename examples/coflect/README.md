# Coflect Reference Example

**Coflect** is Niblet's reference example: a stream of text, email, and voice notes that an AI router (such as Grok Bot) classifies and routes into self-contained **Smart Docs**.

## Architecture

```text
Inbound stream (text / voice / email)
  -> Router / Grok Bot
       ├── Fashion docs & mint keys via niblet-mcp (stdio JSON-RPC)
       │     create_doc, write_file, create_table, create_wakeup, mint_api_key
       └── Ingest datums & query summaries via niblet-server (per-doc scoped HTTP)
             POST /api/v1/docs/{slug}/events
             POST /api/v1/docs/{slug}/tables/{table}/rows
             POST /api/v1/docs/{slug}/sql
  -> Human inspection via Solid 2.0 workbench (http://127.0.0.1:5173 -> /api/v1/admin/*)
```

Each Smart Doc owns its own `SOUL.md`, `VIEW.mdx`, and SQLite database, and receives an isolated per-doc API key scoped to `["read", "write", "sql"]`:

- **`blood-pressure`** — table `readings` (`id`, `recorded_at`, `systolic`, `diastolic`, `pulse`, `notes`), wake-up `weekly-bp-check` (`0 9 * * 1`).
- **`medications`** — table `doses` (`id`, `taken_at`, `medication`, `dosage`, `notes`), wake-up `daily-med-review` (`0 21 * * *`).
- **`inbox-triage`** — table `routes` (`id`, `routed_at`, `source`, `raw_text`, `target_doc`, `confidence`), wake-up `daily-triage-audit` (`0 20 * * *`).

## One-Command Local Demo

Seed the three Smart Docs and sample datums into `./data` (honors `NIBLET_DATA_DIR` or `--data-dir <path>`):

```sh
just seed-coflect
```

`just seed-coflect` drives the real `niblet-mcp` JSON-RPC server in-process to create the docs, templates, tables, wake-ups, and scoped keys, then ingests sample text, voice, and email datums and runs read-only SQL analytics through the real `niblet-server` router.

It is idempotent and resumable: re-running against the same data directory repairs missing or unmodified default templates, tables, wake-ups, sample events, and sample rows without duplicating data or overwriting user-edited `SOUL.md`/`VIEW.mdx` files. Existing active `coflect-demo` keys are preserved when no ingestion is needed (plaintext tokens cannot be recovered after minting). When ingestion is required for a doc or `--mint-keys` is passed, prior active `coflect-demo` keys for that doc are revoked before minting fresh local dev keys:

```sh
just seed-coflect --mint-keys
```

Then start the backend (`:8787`) and Solid 2.0 workbench (`:5173`):

```sh
just dev
```

Open `http://127.0.0.1:5173` to inspect the Smart Docs, edit `SOUL.md` / `VIEW.mdx`, browse tables and events, and run read-only SQL.

## Scoped HTTP `curl` Examples

Copy the local demo key printed for `blood-pressure` by `just seed-coflect` into `BP_KEY` while `just dev` (or `niblet-server`) is running on `http://127.0.0.1:8787`:

```sh
export BP_KEY="nbl_..."
```

1. **Append a raw event to `_niblet_events`:**

```sh
curl -sS -X POST "http://127.0.0.1:8787/api/v1/docs/blood-pressure/events" \
  -H "Authorization: Bearer $BP_KEY" \
  -H "Content-Type: application/json" \
  -d '{
    "source": "text",
    "subject": "reading",
    "raw_text": "blood pressure 124 over 78 pulse 66",
    "payload": { "routed_by": "coflect-router", "confidence": 0.99 }
  }'
```

2. **Insert a parsed row into `readings` (`id` is auto-assigned):**

```sh
curl -sS -X POST "http://127.0.0.1:8787/api/v1/docs/blood-pressure/tables/readings/rows" \
  -H "Authorization: Bearer $BP_KEY" \
  -H "Content-Type: application/json" \
  -d '{
    "recorded_at": "2026-12-19T19:00:00Z",
    "systolic": 124,
    "diastolic": 78,
    "pulse": 66,
    "notes": "evening check"
  }'
```

3. **Run a read-only SQL summary:**

```sh
curl -sS -X POST "http://127.0.0.1:8787/api/v1/docs/blood-pressure/sql" \
  -H "Authorization: Bearer $BP_KEY" \
  -H "Content-Type: application/json" \
  -d '{
    "sql": "SELECT COUNT(*) AS reading_count, ROUND(AVG(systolic), 1) AS avg_systolic, ROUND(AVG(diastolic), 1) AS avg_diastolic FROM readings"
  }'
```

Using `BP_KEY` against another doc (for example `/api/v1/docs/medications`) returns `401 Unauthorized`.

## MCP Client Configuration (`niblet-mcp`)

Configure your AI agent or MCP client to launch `niblet-mcp` over stdio pointing at the same data directory as `niblet-server`:

```json
{
  "mcpServers": {
    "niblet": {
      "command": "./target/release/niblet-mcp",
      "args": ["--data-dir", "./data"]
    }
  }
}
```

During development without a release build, replace `"command"` / `"args"` with `"command": "cargo"` and `"args": ["run", "--quiet", "-p", "niblet-mcp", "--", "--data-dir", "./data"]`.

## Router / Grok Bot Prompt Snippet

```text
You are the Coflect router for Niblet. For each inbound datum (text, voice transcript, or email):
1. Classify the datum into a target Smart Doc slug:
   - blood-pressure: blood pressure or pulse readings
   - medications: medications or supplements taken
   - inbox-triage: anything ambiguous (confidence < 0.75)
2. Record the routing decision in inbox-triage using its scoped API key:
   - POST /api/v1/docs/inbox-triage/events (subject: "route", raw_text: original message)
   - POST /api/v1/docs/inbox-triage/tables/routes/rows (routed_at, source, raw_text, target_doc, confidence)
3. If routed to blood-pressure or medications, follow that doc's SOUL.md using only that doc's scoped API key:
   - Always append the raw datum to POST /api/v1/docs/{slug}/events first.
   - Parse structured rows (splitting multi-item notes into multiple rows when needed) and POST them to /api/v1/docs/{slug}/tables/{table}/rows.
4. When a new topic recurs without a dedicated doc, use niblet-mcp (create_doc, write_file, create_table, create_wakeup, mint_api_key) to fashion a new Smart Doc.
```
