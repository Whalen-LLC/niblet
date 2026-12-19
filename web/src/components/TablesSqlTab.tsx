import { For, Show, createEffect, createMemo, createSignal } from "solid-js";
import { ApiError, listTables, queryTableRows, runSql } from "../api";
import type { QueryResult, RowRecord, TableInfo } from "../types";
import { formatCellValue } from "../utils";

interface SelectedTable {
  slug: string;
  name: string;
}

const DEFAULT_SQL =
  "SELECT name, type FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name;";

export function TablesSqlTab(props: {
  slug: string;
  token: string | null;
  onUnauthorized: () => void;
}) {
  const slug = createMemo(() => props.slug);
  const token = createMemo(() => props.token);

  const [tables, setTables] = createSignal<TableInfo[]>([]);
  const [loadingTables, setLoadingTables] = createSignal(false);
  const [tablesError, setTablesError] = createSignal<string | null>(null);
  const [tablesTick, setTablesTick] = createSignal(0);

  const [selected, setSelected] = createSignal<SelectedTable | null>(null);
  const [rows, setRows] = createSignal<RowRecord[]>([]);
  const [loadingRows, setLoadingRows] = createSignal(false);
  const [rowsError, setRowsError] = createSignal<string | null>(null);
  const [limit, setLimit] = createSignal(50);
  const [offset, setOffset] = createSignal(0);
  const [rowsTick, setRowsTick] = createSignal(0);

  const [sqlInput, setSqlInput] = createSignal(DEFAULT_SQL);
  const [sqlResult, setSqlResult] = createSignal<QueryResult | null>(null);
  const [sqlDurationMs, setSqlDurationMs] = createSignal<number | null>(null);
  const [sqlRunning, setSqlRunning] = createSignal(false);
  const [sqlError, setSqlError] = createSignal<string | null>(null);

  const customTables = createMemo(() => tables().filter((t) => !t.internal));
  const internalTables = createMemo(() => tables().filter((t) => t.internal));

  const selectedTableInfo = createMemo(() => {
    const cur = selected();
    if (!cur || cur.slug !== slug()) {
      return null;
    }
    return tables().find((t) => t.name === cur.name) ?? null;
  });

  const handleUnauthorized = (err: unknown): boolean => {
    if (err instanceof ApiError && err.status === 401) {
      props.onUnauthorized();
      return true;
    }
    return false;
  };

  createEffect(
    () => ({ slug: slug(), token: token() }),
    () => {
      setTables([]);
      setTablesError(null);
      setSelected(null);
      setRows([]);
      setRowsError(null);
      setSqlResult(null);
      setSqlError(null);
      setSqlDurationMs(null);
      setOffset(0);
    },
  );

  createEffect(
    () => ({ slug: slug(), token: token(), rev: tablesTick() }),
    ({ slug: activeSlug, token: activeToken }) => {
      const controller = new AbortController();
      setLoadingTables(true);
      setTablesError(null);

      listTables(activeToken, activeSlug, controller.signal)
        .then((list) => {
          if (controller.signal.aborted) {
            return;
          }
          setTables(list);
          const cur = selected();
          if (cur && cur.slug === activeSlug && list.some((t) => t.name === cur.name)) {
            return;
          }
          const first = list.find((t) => !t.internal) ?? list[0] ?? null;
          setSelected(first ? { slug: activeSlug, name: first.name } : null);
        })
        .catch((err) => {
          if (!controller.signal.aborted && !handleUnauthorized(err)) {
            setTablesError(err instanceof Error ? err.message : "Failed to load tables");
          }
        })
        .finally(() => {
          if (!controller.signal.aborted) {
            setLoadingTables(false);
          }
        });

      return () => controller.abort();
    },
  );

  createEffect(
    () => ({
      sel: selected(),
      token: token(),
      limit: limit(),
      offset: offset(),
      rev: rowsTick(),
    }),
    ({ sel, token: activeToken, limit: rowLimit, offset: rowOffset }) => {
      if (!sel || sel.name === "_niblet_api_keys") {
        setRows([]);
        setRowsError(null);
        setLoadingRows(false);
        return;
      }

      const controller = new AbortController();
      setLoadingRows(true);
      setRowsError(null);

      queryTableRows(
        activeToken,
        sel.slug,
        sel.name,
        { limit: rowLimit, offset: rowOffset },
        controller.signal,
      )
        .then((list) => {
          if (!controller.signal.aborted) {
            setRows(list);
          }
        })
        .catch((err) => {
          if (!controller.signal.aborted && !handleUnauthorized(err)) {
            setRowsError(err instanceof Error ? err.message : "Failed to query rows");
          }
        })
        .finally(() => {
          if (!controller.signal.aborted) {
            setLoadingRows(false);
          }
        });

      return () => controller.abort();
    },
  );

  const selectTable = (name: string) => {
    setOffset(0);
    setSelected({ slug: slug(), name });
  };

  const executeSql = async () => {
    const query = sqlInput().trim();
    if (!query || sqlRunning()) {
      return;
    }
    const activeSlug = slug();
    const activeToken = token();
    setSqlRunning(true);
    setSqlError(null);
    const started = performance.now();
    try {
      const result = await runSql(activeToken, activeSlug, query);
      if (slug() === activeSlug) {
        setSqlResult(result);
        setSqlDurationMs(Math.round(performance.now() - started));
      }
    } catch (err) {
      if (!handleUnauthorized(err) && slug() === activeSlug) {
        setSqlError(err instanceof Error ? err.message : "SQL query failed");
        setSqlResult(null);
        setSqlDurationMs(null);
      }
    } finally {
      setSqlRunning(false);
    }
  };

  const populateQueryForTable = (name: string) => {
    const safeName = name.replace(/"/g, '""');
    setSqlInput(`SELECT * FROM "${safeName}" LIMIT 50;`);
  };

  return (
    <div class="tables-sql-layout">
      <div class="tables-browser">
        <div class="tables-sidebar">
          <div class="pane-head">
            <span class="pane-title">Tables</span>
            <button
              type="button"
              class="btn btn-ghost btn-xs"
              onClick={() => setTablesTick((n) => n + 1)}
              disabled={loadingTables()}
            >
              Refresh
            </button>
          </div>

          <Show when={tablesError()}>
            {(err) => <div class="alert alert-error">{err()}</div>}
          </Show>

          <div class="table-group">
            <div class="table-group-label">
              Custom ({customTables().length})
            </div>
            <Show
              when={customTables().length > 0}
              fallback={<p class="muted small-note">No custom tables defined.</p>}
            >
              <ul class="file-list">
                <For each={customTables()}>
                  {(table) => (
                    <li>
                      <button
                        type="button"
                        class={[
                          "file-item",
                          "mono",
                          { active: selectedTableInfo()?.name === table.name },
                        ]}
                        onClick={() => selectTable(table.name)}
                      >
                        <span>{table.name}</span>
                        <span class="count-pill">{table.columns.length}</span>
                      </button>
                    </li>
                  )}
                </For>
              </ul>
            </Show>
          </div>

          <div class="table-group">
            <div class="table-group-label">
              Base ({internalTables().length})
            </div>
            <ul class="file-list">
              <For each={internalTables()}>
                {(table) => (
                  <li>
                    <button
                      type="button"
                      class={[
                        "file-item",
                        "mono",
                        { active: selectedTableInfo()?.name === table.name },
                      ]}
                      onClick={() => selectTable(table.name)}
                    >
                      <span>{table.name}</span>
                      <span class="count-pill">{table.columns.length}</span>
                    </button>
                  </li>
                )}
              </For>
            </ul>
          </div>
        </div>

        <div class="table-inspector">
          <Show
            when={selectedTableInfo()}
            fallback={
              <div class="empty-state">
                <p class="muted">
                  {loadingTables()
                    ? "Loading tables…"
                    : "Select a table to inspect its schema and rows."}
                </p>
              </div>
            }
          >
            {(table) => (
              <div class="stack-md">
                <div class="section-head">
                  <div class="section-head-title">
                    <h3 class="mono">{table().name}</h3>
                    <span
                      class={[
                        "badge",
                        table().internal ? "badge-muted" : "badge-accent",
                      ]}
                    >
                      {table().internal ? "Base table" : "Custom table"}
                    </span>
                  </div>
                  <div class="row-actions">
                    <Show when={table().name !== "_niblet_api_keys"}>
                      <button
                        type="button"
                        class="btn btn-secondary btn-xs"
                        onClick={() => populateQueryForTable(table().name)}
                      >
                        Load in SQL Console
                      </button>
                    </Show>
                    <button
                      type="button"
                      class="btn btn-ghost btn-xs"
                      onClick={() => setRowsTick((n) => n + 1)}
                      disabled={loadingRows()}
                    >
                      Refresh Rows
                    </button>
                  </div>
                </div>

                <div class="schema-strip">
                  <table class="data-table compact">
                    <thead>
                      <tr>
                        <th>Column</th>
                        <th>Type</th>
                        <th>Nullable</th>
                        <th>PK</th>
                        <th>Default</th>
                      </tr>
                    </thead>
                    <tbody>
                      <For each={table().columns}>
                        {(col) => (
                          <tr>
                            <td class="mono">{col.name}</td>
                            <td class="mono">{col.col_type || "ANY"}</td>
                            <td>{col.nullable ? "YES" : "NOT NULL"}</td>
                            <td>
                              <Show when={col.primary_key} fallback="—">
                                <span class="badge badge-accent">PK</span>
                              </Show>
                            </td>
                            <td class="mono muted">
                              {col.default_value ?? "—"}
                            </td>
                          </tr>
                        )}
                      </For>
                    </tbody>
                  </table>
                </div>

                <Show
                  when={table().name !== "_niblet_api_keys"}
                  fallback={
                    <div class="alert alert-info">
                      <code>_niblet_api_keys</code> stores salted/hashed credentials and
                      cannot be read directly. Manage keys in the{" "}
                      <strong>API Keys</strong> tab.
                    </div>
                  }
                >
                  <div class="rows-toolbar">
                    <span class="muted small-note">
                      Showing {rows().length} row{rows().length === 1 ? "" : "s"}
                      {offset() > 0 ? ` (offset ${offset()})` : ""}
                    </span>
                    <div class="row-actions">
                      <label class="inline-field">
                        <span>Limit</span>
                        <select
                          class="select select-xs"
                          value={String(limit())}
                          onChange={(e) => {
                            setOffset(0);
                            setLimit(Number(e.currentTarget.value));
                          }}
                        >
                          <option value="25">25</option>
                          <option value="50">50</option>
                          <option value="100">100</option>
                        </select>
                      </label>
                      <button
                        type="button"
                        class="btn btn-secondary btn-xs"
                        disabled={offset() === 0 || loadingRows()}
                        onClick={() => setOffset((o) => Math.max(0, o - limit()))}
                      >
                        Prev
                      </button>
                      <button
                        type="button"
                        class="btn btn-secondary btn-xs"
                        disabled={rows().length < limit() || loadingRows()}
                        onClick={() => setOffset((o) => o + limit())}
                      >
                        Next
                      </button>
                    </div>
                  </div>

                  <Show when={rowsError()}>
                    {(err) => <div class="alert alert-error">{err()}</div>}
                  </Show>

                  <Show
                    when={!loadingRows()}
                    fallback={<p class="muted">Loading rows…</p>}
                  >
                    <Show
                      when={rows().length > 0}
                      fallback={
                        <div class="empty-state compact">
                          <p class="muted">No rows in this table.</p>
                        </div>
                      }
                    >
                      <div class="table-scroll">
                        <table class="data-table">
                          <thead>
                            <tr>
                              <For each={table().columns}>
                                {(col) => <th class="mono">{col.name}</th>}
                              </For>
                            </tr>
                          </thead>
                          <tbody>
                            <For each={rows()}>
                              {(row) => (
                                <tr>
                                  <For each={table().columns}>
                                    {(col) => {
                                      const cell = formatCellValue(row[col.name]);
                                      return (
                                        <td
                                          class={[
                                            {
                                              mono: cell.isMono,
                                              "cell-null": cell.isNull,
                                            },
                                          ]}
                                          title={cell.text}
                                        >
                                          <div class="cell-truncate">{cell.text}</div>
                                        </td>
                                      );
                                    }}
                                  </For>
                                </tr>
                              )}
                            </For>
                          </tbody>
                        </table>
                      </div>
                    </Show>
                  </Show>
                </Show>
              </div>
            )}
          </Show>
        </div>
      </div>

      <section class="sql-console">
        <div class="section-head">
          <div class="section-head-title">
            <h3>Read-Only SQL Console</h3>
            <span class="badge badge-muted">SELECT only · bounded</span>
          </div>
          <div class="row-actions">
            <button
              type="button"
              class="btn btn-ghost btn-sm"
              onClick={() => {
                setSqlInput("");
                setSqlResult(null);
                setSqlError(null);
                setSqlDurationMs(null);
              }}
            >
              Clear
            </button>
            <button
              type="button"
              class="btn btn-primary btn-sm"
              onClick={() => void executeSql()}
              disabled={sqlRunning() || sqlInput().trim().length === 0}
              title="Run query (Cmd/Ctrl+Enter)"
            >
              {sqlRunning() ? "Running…" : "Run SQL"}
            </button>
          </div>
        </div>

        <textarea
          class="sql-editor mono"
          value={sqlInput()}
          onInput={(e) => setSqlInput(e.currentTarget.value)}
          onKeyDown={(e) => {
            if ((e.metaKey || e.ctrlKey) && e.key === "Enter") {
              e.preventDefault();
              void executeSql();
            }
          }}
          spellcheck={false}
          placeholder="SELECT * FROM ..."
        />

        <Show when={sqlError()}>
          {(err) => (
            <div class="alert alert-error" role="alert">
              {err()}
            </div>
          )}
        </Show>

        <Show when={sqlResult()}>
          {(res) => (
            <div class="stack-sm">
              <div class="sql-meta">
                <span>
                  <strong>{res().rows.length}</strong> row
                  {res().rows.length === 1 ? "" : "s"} ·{" "}
                  <strong>{res().columns.length}</strong> column
                  {res().columns.length === 1 ? "" : "s"}
                  <Show when={sqlDurationMs() !== null}>
                    {" "}
                    · {sqlDurationMs()} ms
                  </Show>
                </span>
                <Show when={res().truncated}>
                  <span class="badge badge-warn">Truncated at row limit</span>
                </Show>
              </div>

              <Show
                when={res().columns.length > 0}
                fallback={<p class="muted">Query returned no columns.</p>}
              >
                <div class="table-scroll">
                  <table class="data-table">
                    <thead>
                      <tr>
                        <For each={res().columns}>
                          {(col) => <th class="mono">{col}</th>}
                        </For>
                      </tr>
                    </thead>
                    <tbody>
                      <Show
                        when={res().rows.length > 0}
                        fallback={
                          <tr>
                            <td colspan={res().columns.length} class="muted">
                              0 rows returned.
                            </td>
                          </tr>
                        }
                      >
                        <For each={res().rows}>
                          {(row) => (
                            <tr>
                              <For each={row}>
                                {(val) => {
                                  const cell = formatCellValue(val);
                                  return (
                                    <td
                                      class={[
                                        {
                                          mono: cell.isMono,
                                          "cell-null": cell.isNull,
                                        },
                                      ]}
                                      title={cell.text}
                                    >
                                      <div class="cell-truncate">{cell.text}</div>
                                    </td>
                                  );
                                }}
                              </For>
                            </tr>
                          )}
                        </For>
                      </Show>
                    </tbody>
                  </table>
                </div>
              </Show>
            </div>
          )}
        </Show>
      </section>
    </div>
  );
}
