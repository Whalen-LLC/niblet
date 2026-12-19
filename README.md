# Niblet

Niblet is an open-source store for **smart docs**. A smart doc is a small,
self-contained "applet" made of a few predefined Markdown / `.mdx` files plus
its own SQLite database with a basic predefined structure (for example,
recurring wake-ups).

- **MCP for AI:** an AI agent fashions smart docs and defines their structure
  through Niblet's MCP server.
- **Dynamic wake-ups & retries:** wake-ups support both fixed `cron` schedules
  and `dynamic` self-scheduling (where the AI sets `next_run_at` on each
  completion), with lease claiming, missed-run reaping, retry budgets, and run
  history in `_niblet_wakeup_runs`.
- **Per-doc API keys:** keys can be minted for a single smart doc, granting
  CRUD operations and read-only SQL over its relational tables.
- **Frontend:** a Solid 2.0 web UI for people.

The reference use case is **Coflect**: a stream of text, email, and voice notes
that an AI routes into smart docs, built on Niblet plus Grok Bot. See
[examples/coflect/README.md](examples/coflect/README.md) to run the demo.

Status: milestones M0–M4 complete (storage engine, MCP server, scoped HTTP API,
Solid 2.0 workbench, and Coflect reference example). See [ROADMAP.md](ROADMAP.md).

## Development

Requires Rust (stable, with `rustfmt` and `clippy`), Node.js (22+), `pnpm`,
`just`, and optionally `hivemind` (for `just dev`) and `ansible-playbook` (for
deploy recipes).

```sh
pnpm --dir web install --frozen-lockfile
just seed-coflect  # seed the Coflect reference example into ./data
just dev           # run backend (:8787) + frontend (:5173) via hivemind on 127.0.0.1
just check         # lockfile guard, formatting, lint, frontend typecheck
just test          # Rust workspace tests (including Coflect end-to-end tests)
just build         # release backend + production frontend build
```

Local dev binds loopback (`127.0.0.1`) by default; for remote access, configure
`NIBLET_ADMIN_TOKEN` instead of exposing insecure dev mode over the network.

For deployments, copy `deploy/ansible/inventory.example.yml` to
`deploy/ansible/inventory.yml` (gitignored) and use `just deploy-test [ref]` or
`just deploy-prod <tag>`.

## License

[AGPL-3.0](LICENSE).
