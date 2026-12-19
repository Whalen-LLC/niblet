# Niblet Roadmap

Milestones M0–M4. Each milestone lands through reviewed pull requests.

## M0: Repo & Toolchain Scaffold (Done)

- Rust Cargo workspace (`crates/niblet-core`, `crates/niblet-server`, `crates/niblet-mcp`).
- Solid 2.0 frontend in `web/` (`pnpm`) with dev, build, and typecheck.
- Root `justfile`, `Procfile.dev` (`hivemind` on `127.0.0.1`), `deploy/ansible/` skeleton, and GitHub Actions CI on `ubuntu-latest`.

## M1: Smart Doc Storage Engine (Done)

- Predefined Markdown / `.mdx` files plus a per-doc SQLite database.
- Base tables for events, metadata, and recurring wake-ups.
- Schema migration and definition layer.

## M2: MCP Server + Scoped API Keys (Done)

- MCP tools to create and fashion smart docs, define relational tables, edit `.mdx` files, and mint or revoke per-doc API keys.
- Scoped HTTP API for CRUD operations and read-only SQL.

## M3: Solid 2.0 User Frontend (Done)

- Operator HTTP API (`/api/v1/admin/*`) with fail-closed constant-time bearer auth and opt-in local dev mode.
- Solid 2.0 workbench for browsing/creating/deleting smart docs and editing `.md`/`.mdx` files with safe JSX preview.
- Table schema & row inspector, bounded read-only SQL console, scoped API key management, and wake-ups/events panels.

## M4: Coflect Reference Example (Done)

- Three Smart Doc templates in `examples/coflect/` (`blood-pressure`, `medications`, `inbox-triage`) with `SOUL.md`, `VIEW.mdx`, relational schemas, and recurring wake-ups.
- Idempotent seed CLI (`just seed-coflect`) driving `niblet-mcp` JSON-RPC and `niblet-server` scoped HTTP end-to-end, plus CI-verified integration tests and guide (`examples/coflect/README.md`).
