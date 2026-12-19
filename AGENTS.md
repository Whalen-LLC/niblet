# AGENTS.md

## Architecture

Niblet is an open-source store for **smart docs**.

- **Smart doc:** a self-contained applet composed of predefined Markdown / `.mdx`
  files plus a per-doc SQLite database with a predefined basic schema (including
  recurring wake-ups).
- **MCP server (`niblet-mcp`):** lets an AI agent fashion smart docs, define or
  evolve their relational structure, and read/write content and tables.
- **HTTP server (`niblet-server`):** serves the API and mints per-smart-doc API
  keys scoped to a single smart doc for CRUD operations and read-only SQL over
  its relational tables.
- **Frontend (`web/`):** Solid 2.0 web UI (`solid-js` 2.x, `@solidjs/web` 2.x,
  `@solidjs/vite-plugin` 3.x, Vite, pnpm).
- **Reference example:** **Coflect**, a stream of text, email, and voice notes
  routed by an AI into smart docs, built on Niblet + Grok Bot.

## Repository layout

- `Cargo.toml` — Rust Cargo workspace (`AGPL-3.0-only`).
- `crates/niblet-core` — shared core domain library.
- `crates/niblet-server` — HTTP server binary (`NIBLET_BIND`, default `127.0.0.1:8787`, `/healthz`).
- `crates/niblet-mcp` — MCP server crate (placeholder in M0, implemented in M2).
- `examples/coflect` — Coflect reference example crate (`coflect-seed`), Smart Doc templates, and end-to-end tests.
- `web/` — Solid 2.0 + TypeScript + Vite frontend managed with `pnpm`.
- `justfile` — single command surface (`dev`, `seed-coflect`, `check`, `test`, `build`, `release`, `deploy-test`, `deploy-prod`).
- `Procfile.dev` — `hivemind` dev processes bound to loopback (`127.0.0.1`) by default (backend `:8787`, web `:5173`); remote access uses `NIBLET_ADMIN_TOKEN`.
- `deploy/ansible/` — Ansible deployment playbook and `inventory.example.yml`.
- `.github/workflows/ci.yml` — CI workflow on GitHub-hosted `ubuntu-latest` (self-hosted `ci-mac` optional later).

## Workflow and control-agent conventions

- **Worktrees only:** never work directly in the main checkout
  `/Users/uther/Whalen/niblet`. Always create and use git worktrees under
  `/Users/uther/Whalen/wt/`.
- **Agent split:** development is performed by Google Antigravity (`agy`);
  independent code review is performed by Claude Code.
- **Single command surface:** use `just` for local dev, checks, tests, builds,
  releases, and deploys. Pin exact versions in `web/package.json` and commit
  `Cargo.lock` and `web/pnpm-lock.yaml`.
- **Deployment:** Ansible playbooks live under `deploy/ansible/`. Always use full
  Tailscale MagicDNS hostnames (e.g. `pylon.tail9cb9ed.ts.net`,
  `niblet-prod.tail9cb9ed.ts.net`), never bare short hostnames. `deploy-prod`
  requires an explicit git release tag.
- **CI:** currently runs on GitHub-hosted `ubuntu-latest` executing `just check` and `just test`; a self-hosted `ci-mac` runner is optional later.

## Code style and review rules

- Keep comments minimal; do not add needless comments that restate the code.
- Review loop: up to 3 rounds to resolve P0 issues; address lower-priority
  findings only when clearly worth it.
- Evaluate every change against three questions:
  1. Does this leave the repo in a better state?
  2. Could this have been done more simply?
  3. Did it add needless comments?
