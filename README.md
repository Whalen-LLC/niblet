# Niblet

Niblet is an open-source store for **smart docs**. A smart doc is a small,
self-contained "applet" made of a few predefined Markdown / `.mdx` files plus
its own SQLite database with a basic predefined structure (for example,
recurring wake-ups).

- **MCP for AI:** an AI agent fashions smart docs and defines their structure
  through Niblet's MCP server.
- **Per-doc API keys:** keys can be minted for a single smart doc, granting
  CRUD operations and read-only SQL over its relational tables.
- **Frontend:** a Solid 2.0 web UI for people.

The reference use case is **Coflect**: a stream of text, email, and voice notes
that an AI routes into smart docs, built on Niblet plus Grok Bot.

Status: early scaffolding (milestone M0). See [ROADMAP.md](ROADMAP.md).

## Development

Requires Rust (stable, with `rustfmt` and `clippy`), `pnpm`, `just`, and
optionally `hivemind` for `just dev`.

```sh
just dev     # run backend + frontend dev servers (hivemind, bound to 0.0.0.0)
just check   # formatting, lint, typecheck, lockfile guard
just test    # Rust + frontend tests
just build   # release build
```

## License

[AGPL-3.0](LICENSE).
