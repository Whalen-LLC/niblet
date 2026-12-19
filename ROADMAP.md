# Niblet roadmap

Milestones M0–M4. Each milestone lands through reviewed pull requests.

## M0 — Scaffold

- Rust Cargo workspace (`crates/niblet-core`, `crates/niblet-server`, `crates/niblet-mcp`).
- Solid 2.0 frontend in `web/` (pnpm) with dev, build, and typecheck.
- Root `justfile` (`dev`, `check`, `test`, `build`, `release`, `deploy-test`, `deploy-prod`).
- `Procfile.dev` for hivemind, services bound to `0.0.0.0`.
- `deploy/ansible/` skeleton using full Tailscale MagicDNS hostnames.
- CI on the self-hosted `ci-mac` runner running `just check` and `just test`.
- `AGENTS.md` with architecture and workflow conventions.

## M1 — Smart doc storage

- Smart doc on disk: predefined Markdown / `.mdx` files plus a per-doc SQLite
  database with a basic predefined schema (including recurring wake-ups).
- Create, list, open, and delete smart docs.

## M2 — MCP server

- MCP tools for an AI to create smart docs, define or alter their structure,
  and read and write their content and tables.

## M3 — Per-doc API keys and HTTP API

- Mint, list, and revoke API keys scoped to one smart doc.
- CRUD operations and read-only SQL over that doc's relational tables.

## M4 — Frontend and Coflect reference

- Solid 2.0 UI to browse smart docs, view content, and manage keys.
- Coflect built on Niblet plus Grok Bot as the reference example.
