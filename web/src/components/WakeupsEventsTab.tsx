import { For, Show, createEffect, createMemo, createSignal } from "solid-js";
import {
  ApiError,
  createWakeup,
  deleteWakeup,
  listEvents,
  listWakeupRuns,
  listWakeups,
  updateWakeup,
} from "../api";
import type {
  EventRecord,
  ScheduleKind,
  UpdateWakeupInput,
  Wakeup,
  WakeupRun,
  WakeupRunStatus,
} from "../types";
import { formatJsonPretty, formatTimestamp } from "../utils";

interface RunHistoryState {
  runs: WakeupRun[];
  loading: boolean;
  error: string | null;
  loaded: boolean;
}

function statusBadgeClass(status: WakeupRunStatus): string {
  switch (status) {
    case "running":
      return "badge-accent";
    case "succeeded":
      return "badge-ok";
    case "failed":
      return "badge-danger";
    case "missed":
      return "badge-warn";
  }
}

export function WakeupsEventsTab(props: {
  slug: string;
  token: string | null;
  onUnauthorized: () => void;
}) {
  const slug = createMemo(() => props.slug);
  const token = createMemo(() => props.token);

  const [wakeups, setWakeups] = createSignal<Wakeup[]>([]);
  const [loadingWakeups, setLoadingWakeups] = createSignal(false);
  const [wakeupError, setWakeupError] = createSignal<string | null>(null);
  const [wakeupTick, setWakeupTick] = createSignal(0);

  const [formMode, setFormMode] = createSignal<"closed" | "create" | "edit">("closed");
  const [editingId, setEditingId] = createSignal<string | null>(null);
  const [editingInitialNextRun, setEditingInitialNextRun] = createSignal("");
  const [name, setName] = createSignal("");
  const [scheduleKind, setScheduleKind] = createSignal<ScheduleKind>("cron");
  const [schedule, setSchedule] = createSignal("");
  const [directiveText, setDirectiveText] = createSignal("");
  const [nextRunAt, setNextRunAt] = createSignal("");
  const [maxRetries, setMaxRetries] = createSignal("3");
  const [enabled, setEnabled] = createSignal(true);
  const [submittingWakeup, setSubmittingWakeup] = createSignal(false);

  const [togglingId, setTogglingId] = createSignal<string | null>(null);
  const [confirmDeleteId, setConfirmDeleteId] = createSignal<string | null>(null);
  const [deletingId, setDeletingId] = createSignal<string | null>(null);

  const [expandedRuns, setExpandedRuns] = createSignal<Record<string, boolean>>({});
  const [runHistory, setRunHistory] = createSignal<Record<string, RunHistoryState>>({});

  const [events, setEvents] = createSignal<EventRecord[]>([]);
  const [eventsLimit, setEventsLimit] = createSignal(50);
  const [loadingEvents, setLoadingEvents] = createSignal(false);
  const [eventsError, setEventsError] = createSignal<string | null>(null);
  const [eventsTick, setEventsTick] = createSignal(0);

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
      setWakeups([]);
      setFormMode("closed");
      setEditingId(null);
      setEditingInitialNextRun("");
      setConfirmDeleteId(null);
      setExpandedRuns({});
      setRunHistory({});
    },
  );

  createEffect(
    () => ({ slug: slug(), token: token(), rev: wakeupTick() }),
    ({ slug: activeSlug, token: activeToken }) => {
      const controller = new AbortController();
      setLoadingWakeups(true);
      setWakeupError(null);

      listWakeups(activeToken, activeSlug, controller.signal)
        .then((list) => {
          if (!controller.signal.aborted) {
            setWakeups(list);
          }
        })
        .catch((err) => {
          if (!controller.signal.aborted && !handleUnauthorized(err)) {
            setWakeupError(err instanceof Error ? err.message : "Failed to load wake-ups");
          }
        })
        .finally(() => {
          if (!controller.signal.aborted) {
            setLoadingWakeups(false);
          }
        });

      return () => controller.abort();
    },
  );

  createEffect(
    () => ({
      slug: slug(),
      token: token(),
      limit: eventsLimit(),
      rev: eventsTick(),
    }),
    ({ slug: activeSlug, token: activeToken, limit }) => {
      const controller = new AbortController();
      setLoadingEvents(true);
      setEventsError(null);

      listEvents(activeToken, activeSlug, { limit, descending: true }, controller.signal)
        .then((list) => {
          if (!controller.signal.aborted) {
            setEvents(list);
          }
        })
        .catch((err) => {
          if (!controller.signal.aborted && !handleUnauthorized(err)) {
            setEventsError(err instanceof Error ? err.message : "Failed to load events");
          }
        })
        .finally(() => {
          if (!controller.signal.aborted) {
            setLoadingEvents(false);
          }
        });

      return () => controller.abort();
    },
  );

  const loadRunsForWakeup = async (wakeupId: string) => {
    const activeSlug = slug();
    const activeToken = token();
    setRunHistory((prev) => ({
      ...prev,
      [wakeupId]: {
        runs: prev[wakeupId]?.runs ?? [],
        loading: true,
        error: null,
        loaded: prev[wakeupId]?.loaded ?? false,
      },
    }));

    try {
      const runs = await listWakeupRuns(activeToken, activeSlug, wakeupId, { limit: 25 });
      if (slug() !== activeSlug || token() !== activeToken) {
        return;
      }
      setRunHistory((prev) => ({
        ...prev,
        [wakeupId]: { runs, loading: false, error: null, loaded: true },
      }));
    } catch (err) {
      if (slug() !== activeSlug || token() !== activeToken) {
        return;
      }
      if (!handleUnauthorized(err)) {
        setRunHistory((prev) => ({
          ...prev,
          [wakeupId]: {
            runs: prev[wakeupId]?.runs ?? [],
            loading: false,
            error: err instanceof Error ? err.message : "Failed to load run history",
            loaded: true,
          },
        }));
      }
    }
  };

  const toggleRunHistory = (wakeupId: string) => {
    const isExpanded = Boolean(expandedRuns()[wakeupId]);
    const nextExpanded = !isExpanded;
    setExpandedRuns((prev) => ({ ...prev, [wakeupId]: nextExpanded }));
    if (nextExpanded && !runHistory()[wakeupId]?.loaded && !runHistory()[wakeupId]?.loading) {
      void loadRunsForWakeup(wakeupId);
    }
  };

  const openCreateForm = () => {
    setEditingId(null);
    setEditingInitialNextRun("");
    setName("");
    setScheduleKind("cron");
    setSchedule("0 9 * * *");
    setDirectiveText("");
    setNextRunAt("");
    setMaxRetries("3");
    setEnabled(true);
    setWakeupError(null);
    setFormMode("create");
  };

  const openEditForm = (wakeup: Wakeup) => {
    setEditingId(wakeup.id);
    setEditingInitialNextRun(wakeup.next_run_at ?? "");
    setName(wakeup.name);
    setScheduleKind(wakeup.schedule_kind);
    setSchedule(wakeup.schedule ?? "");
    setDirectiveText(wakeup.directive_text);
    setNextRunAt(wakeup.next_run_at ?? "");
    setMaxRetries(String(wakeup.max_retries));
    setEnabled(wakeup.enabled);
    setWakeupError(null);
    setFormMode("edit");
  };

  const handleSaveWakeup = async (event: SubmitEvent) => {
    event.preventDefault();
    const cleanName = name().trim();
    const kind = scheduleKind();
    const cleanSchedule = schedule().trim();
    const cleanDirective = directiveText().trim();
    const cleanNextRun = nextRunAt().trim();
    const rawMaxRetries = maxRetries().trim();
    const parsedMaxRetries = rawMaxRetries.length > 0 ? Number(rawMaxRetries) : 3;

    if (!cleanName || !cleanDirective || submittingWakeup()) {
      return;
    }
    if (kind === "cron" && !cleanSchedule) {
      setWakeupError("Cron wake-ups require a schedule expression.");
      return;
    }
    if (!Number.isInteger(parsedMaxRetries) || parsedMaxRetries < 0) {
      setWakeupError("Max retries must be a non-negative integer.");
      return;
    }

    setSubmittingWakeup(true);
    setWakeupError(null);
    try {
      if (formMode() === "create") {
        await createWakeup(token(), slug(), {
          name: cleanName,
          schedule_kind: kind,
          schedule: kind === "cron" ? cleanSchedule : null,
          directive_text: cleanDirective,
          enabled: enabled(),
          next_run_at: cleanNextRun.length > 0 ? cleanNextRun : null,
          max_retries: parsedMaxRetries,
        });
      } else {
        const id = editingId();
        if (id) {
          const patch: UpdateWakeupInput = {
            name: cleanName,
            schedule_kind: kind,
            schedule: kind === "cron" ? cleanSchedule : null,
            directive_text: cleanDirective,
            enabled: enabled(),
            max_retries: parsedMaxRetries,
          };
          if (cleanNextRun !== editingInitialNextRun().trim()) {
            patch.next_run_at = cleanNextRun.length > 0 ? cleanNextRun : null;
          }
          await updateWakeup(token(), slug(), id, patch);
        }
      }
      setFormMode("closed");
      setEditingId(null);
      setWakeupTick((n) => n + 1);
    } catch (err) {
      if (!handleUnauthorized(err)) {
        setWakeupError(err instanceof Error ? err.message : "Failed to save wake-up");
      }
    } finally {
      setSubmittingWakeup(false);
    }
  };

  const handleToggleEnabled = async (wakeup: Wakeup) => {
    if (togglingId()) {
      return;
    }
    setTogglingId(wakeup.id);
    setWakeupError(null);
    try {
      await updateWakeup(token(), slug(), wakeup.id, {
        enabled: !wakeup.enabled,
      });
      setWakeupTick((n) => n + 1);
    } catch (err) {
      if (!handleUnauthorized(err)) {
        setWakeupError(err instanceof Error ? err.message : "Failed to update wake-up");
      }
    } finally {
      setTogglingId(null);
    }
  };

  const handleDeleteWakeup = async (id: string) => {
    if (deletingId()) {
      return;
    }
    setDeletingId(id);
    setWakeupError(null);
    try {
      await deleteWakeup(token(), slug(), id);
      setConfirmDeleteId(null);
      if (editingId() === id) {
        setFormMode("closed");
        setEditingId(null);
      }
      setWakeupTick((n) => n + 1);
    } catch (err) {
      if (!handleUnauthorized(err)) {
        setWakeupError(err instanceof Error ? err.message : "Failed to delete wake-up");
      }
    } finally {
      setDeletingId(null);
    }
  };

  return (
    <div class="panel-stack">
      <section class="stack-md">
        <div class="section-head">
          <div>
            <h3>Wake-ups</h3>
            <p class="muted small-note">
              Cron and dynamic self-scheduled directives stored in{" "}
              <code class="mono">_niblet_wakeups</code> with run tracking in{" "}
              <code class="mono">_niblet_wakeup_runs</code>.
            </p>
          </div>
          <div class="row-actions">
            <button
              type="button"
              class="btn btn-ghost btn-sm"
              onClick={() => setWakeupTick((n) => n + 1)}
              disabled={loadingWakeups()}
            >
              Refresh
            </button>
            <button
              type="button"
              class="btn btn-primary btn-sm"
              onClick={() => {
                if (formMode() === "closed") {
                  openCreateForm();
                } else {
                  setFormMode("closed");
                }
              }}
            >
              {formMode() === "closed" ? "+ New Wake-up" : "Close Form"}
            </button>
          </div>
        </div>

        <Show when={wakeupError()}>
          {(err) => (
            <div class="alert alert-error" role="alert">
              {err()}
            </div>
          )}
        </Show>

        <Show when={formMode() !== "closed"}>
          <form class="card-form stack-md" onSubmit={handleSaveWakeup}>
            <h4>{formMode() === "create" ? "Create Wake-up" : "Edit Wake-up"}</h4>

            <div class="form-grid-2">
              <label class="field">
                <span class="field-label">Name</span>
                <input
                  type="text"
                  class="input"
                  value={name()}
                  onInput={(e) => setName(e.currentTarget.value)}
                  placeholder="morning-digest"
                  disabled={submittingWakeup()}
                  required
                />
              </label>

              <label class="field">
                <span class="field-label">Schedule Mode</span>
                <select
                  class="select"
                  value={scheduleKind()}
                  onChange={(e) => {
                    const nextKind = e.currentTarget.value as ScheduleKind;
                    setScheduleKind(nextKind);
                    if (nextKind === "dynamic") {
                      setSchedule("");
                    } else if (!schedule().trim()) {
                      setSchedule("0 9 * * *");
                    }
                  }}
                  disabled={submittingWakeup()}
                >
                  <option value="cron">Cron (fixed schedule)</option>
                  <option value="dynamic">Dynamic (AI sets next_run_at)</option>
                </select>
              </label>
            </div>

            <Show
              when={scheduleKind() === "cron"}
              fallback={
                <p class="field-hint">
                  Dynamic wake-ups do not use a cron expression; the AI sets{" "}
                  <code class="mono">next_run_at</code> on each run completion.
                </p>
              }
            >
              <label class="field">
                <span class="field-label">Cron Schedule</span>
                <input
                  type="text"
                  class="input mono"
                  value={schedule()}
                  onInput={(e) => setSchedule(e.currentTarget.value)}
                  placeholder="0 9 * * *"
                  disabled={submittingWakeup()}
                  required
                />
              </label>
            </Show>

            <label class="field">
              <span class="field-label">Directive</span>
              <textarea
                class="input textarea-sm"
                value={directiveText()}
                onInput={(e) => setDirectiveText(e.currentTarget.value)}
                placeholder="Summarize new events and refresh VIEW.mdx"
                disabled={submittingWakeup()}
                required
              />
            </label>

            <div class="form-grid-3">
              <label class="field">
                <span class="field-label">Next Run At (optional RFC 3339)</span>
                <input
                  type="text"
                  class="input mono"
                  value={nextRunAt()}
                  onInput={(e) => setNextRunAt(e.currentTarget.value)}
                  placeholder="2026-12-20T09:00:00Z"
                  disabled={submittingWakeup()}
                />
              </label>

              <label class="field">
                <span class="field-label">Max Retries</span>
                <input
                  type="number"
                  min="0"
                  step="1"
                  class="input mono"
                  value={maxRetries()}
                  onInput={(e) => setMaxRetries(e.currentTarget.value)}
                  disabled={submittingWakeup()}
                  required
                />
              </label>

              <label class="checkbox-field">
                <input
                  type="checkbox"
                  checked={enabled()}
                  onChange={(e) => setEnabled(e.currentTarget.checked)}
                  disabled={submittingWakeup()}
                />
                <span>Enabled</span>
              </label>
            </div>

            <div class="row-actions">
              <button
                type="submit"
                class="btn btn-primary btn-sm"
                disabled={submittingWakeup()}
              >
                {submittingWakeup()
                  ? "Saving…"
                  : formMode() === "create"
                    ? "Create Wake-up"
                    : "Save Changes"}
              </button>
              <button
                type="button"
                class="btn btn-secondary btn-sm"
                onClick={() => setFormMode("closed")}
                disabled={submittingWakeup()}
              >
                Cancel
              </button>
            </div>
          </form>
        </Show>

        <Show
          when={!loadingWakeups() || wakeups().length > 0}
          fallback={<p class="muted">Loading wake-ups…</p>}
        >
          <Show
            when={wakeups().length > 0}
            fallback={
              <div class="empty-state compact">
                <p class="muted">No wake-ups configured.</p>
              </div>
            }
          >
            <div class="wakeup-grid">
              <For each={wakeups()}>
                {(wakeup) => {
                  const isExpanded = () => Boolean(expandedRuns()[wakeup.id]);
                  const history = () => runHistory()[wakeup.id];
                  const retriesExhausted = () =>
                    wakeup.consecutive_failures > wakeup.max_retries;

                  return (
                    <article
                      class={[
                        "wakeup-card",
                        { "wakeup-card-expanded": isExpanded() },
                      ]}
                    >
                      <div class="wakeup-card-head">
                        <div class="wakeup-title-group">
                          <strong>{wakeup.name}</strong>
                          <span
                            class={[
                              "badge",
                              wakeup.enabled ? "badge-ok" : "badge-muted",
                            ]}
                          >
                            {wakeup.enabled ? "Enabled" : "Disabled"}
                          </span>
                          <span
                            class={[
                              "badge",
                              wakeup.schedule_kind === "dynamic"
                                ? "badge-accent"
                                : "badge-muted",
                            ]}
                          >
                            {wakeup.schedule_kind}
                          </span>
                          <Show when={wakeup.last_status}>
                            {(status) => (
                              <span
                                class={["badge", statusBadgeClass(status())]}
                              >
                                {status()}
                              </span>
                            )}
                          </Show>
                        </div>
                        <Show when={wakeup.schedule}>
                          {(sched) => (
                            <code class="mono schedule-pill">{sched()}</code>
                          )}
                        </Show>
                      </div>

                      <p class="wakeup-directive">{wakeup.directive_text}</p>

                      <div class="wakeup-meta">
                        <span>Last run: {formatTimestamp(wakeup.last_run_at)}</span>
                        <span>Next run: {formatTimestamp(wakeup.next_run_at)}</span>
                        <span
                          class={[
                            {
                              "wakeup-meta-danger": retriesExhausted(),
                              "wakeup-meta-warn":
                                !retriesExhausted() && wakeup.consecutive_failures > 0,
                            },
                          ]}
                        >
                          Failures: {wakeup.consecutive_failures} / {wakeup.max_retries}
                          {retriesExhausted() ? " (exhausted)" : ""}
                        </span>
                        <Show when={wakeup.lease_until}>
                          {(lease) => (
                            <span>Lease until: {formatTimestamp(lease())}</span>
                          )}
                        </Show>
                      </div>

                      <Show when={wakeup.last_error}>
                        {(err) => (
                          <div class="wakeup-error mono" role="status">
                            Last error: {err()}
                          </div>
                        )}
                      </Show>

                      <div class="wakeup-actions">
                        <button
                          type="button"
                          class="btn btn-secondary btn-xs"
                          disabled={togglingId() === wakeup.id}
                          onClick={() => void handleToggleEnabled(wakeup)}
                        >
                          {togglingId() === wakeup.id
                            ? "Updating…"
                            : wakeup.enabled
                              ? "Disable"
                              : "Enable"}
                        </button>
                        <button
                          type="button"
                          class="btn btn-ghost btn-xs"
                          onClick={() => openEditForm(wakeup)}
                        >
                          Edit
                        </button>
                        <button
                          type="button"
                          class="btn btn-ghost btn-xs"
                          onClick={() => toggleRunHistory(wakeup.id)}
                        >
                          {isExpanded() ? "Hide Runs" : "Run History"}
                        </button>
                        <Show
                          when={confirmDeleteId() === wakeup.id}
                          fallback={
                            <button
                              type="button"
                              class="btn btn-danger-ghost btn-xs"
                              onClick={() => setConfirmDeleteId(wakeup.id)}
                            >
                              Delete
                            </button>
                          }
                        >
                          <button
                            type="button"
                            class="btn btn-danger btn-xs"
                            disabled={deletingId() === wakeup.id}
                            onClick={() => void handleDeleteWakeup(wakeup.id)}
                          >
                            {deletingId() === wakeup.id ? "Deleting…" : "Confirm Delete"}
                          </button>
                          <button
                            type="button"
                            class="btn btn-secondary btn-xs"
                            disabled={deletingId() === wakeup.id}
                            onClick={() => setConfirmDeleteId(null)}
                          >
                            Cancel
                          </button>
                        </Show>
                      </div>

                      <Show when={isExpanded()}>
                        <div class="wakeup-runs stack-sm">
                          <div class="wakeup-runs-head">
                            <span class="small-note muted">Recent Runs</span>
                            <button
                              type="button"
                              class="btn btn-ghost btn-xs"
                              disabled={history()?.loading}
                              onClick={() => void loadRunsForWakeup(wakeup.id)}
                            >
                              {history()?.loading ? "Refreshing…" : "Refresh"}
                            </button>
                          </div>

                          <Show when={history()?.error}>
                            {(err) => (
                              <div class="alert alert-error" role="alert">
                                {err()}
                              </div>
                            )}
                          </Show>

                          <Show
                            when={!history()?.loading || (history()?.runs.length ?? 0) > 0}
                            fallback={<p class="muted small-note">Loading runs…</p>}
                          >
                            <Show
                              when={(history()?.runs.length ?? 0) > 0}
                              fallback={
                                <p class="muted small-note">No runs recorded yet.</p>
                              }
                            >
                              <div class="table-scroll">
                                <table class="data-table compact">
                                  <thead>
                                    <tr>
                                      <th>Attempt</th>
                                      <th>Status</th>
                                      <th>Started</th>
                                      <th>Finished</th>
                                      <th>Next Run Set</th>
                                      <th>Error</th>
                                    </tr>
                                  </thead>
                                  <tbody>
                                    <For each={history()?.runs ?? []}>
                                      {(run) => (
                                        <tr>
                                          <td class="mono">#{run.attempt}</td>
                                          <td>
                                            <span
                                              class={[
                                                "badge",
                                                statusBadgeClass(run.status),
                                              ]}
                                            >
                                              {run.status}
                                            </span>
                                          </td>
                                          <td class="nowrap">
                                            {formatTimestamp(run.started_at)}
                                          </td>
                                          <td class="nowrap">
                                            {formatTimestamp(run.finished_at)}
                                          </td>
                                          <td class="nowrap">
                                            {formatTimestamp(run.next_run_at_set)}
                                          </td>
                                          <td class="mono wakeup-run-error">
                                            {run.error ?? "—"}
                                          </td>
                                        </tr>
                                      )}
                                    </For>
                                  </tbody>
                                </table>
                              </div>
                            </Show>
                          </Show>
                        </div>
                      </Show>
                    </article>
                  );
                }}
              </For>
            </div>
          </Show>
        </Show>
      </section>

      <section class="stack-md">
        <div class="section-head">
          <div>
            <h3>Recent Events</h3>
            <p class="muted small-note">
              Append-only log from <code class="mono">_niblet_events</code>.
            </p>
          </div>
          <div class="row-actions">
            <label class="inline-field">
              <span>Limit</span>
              <select
                class="select select-xs"
                value={String(eventsLimit())}
                onChange={(e) => setEventsLimit(Number(e.currentTarget.value))}
              >
                <option value="25">25</option>
                <option value="50">50</option>
                <option value="100">100</option>
                <option value="250">250</option>
              </select>
            </label>
            <button
              type="button"
              class="btn btn-ghost btn-sm"
              onClick={() => setEventsTick((n) => n + 1)}
              disabled={loadingEvents()}
            >
              Refresh
            </button>
          </div>
        </div>

        <Show when={eventsError()}>
          {(err) => (
            <div class="alert alert-error" role="alert">
              {err()}
            </div>
          )}
        </Show>

        <Show
          when={!loadingEvents() || events().length > 0}
          fallback={<p class="muted">Loading events…</p>}
        >
          <Show
            when={events().length > 0}
            fallback={
              <div class="empty-state compact">
                <p class="muted">No events recorded yet.</p>
              </div>
            }
          >
            <div class="table-scroll">
              <table class="data-table">
                <thead>
                  <tr>
                    <th>Captured</th>
                    <th>Source</th>
                    <th>Subject</th>
                    <th>Raw Text</th>
                    <th>Payload</th>
                  </tr>
                </thead>
                <tbody>
                  <For each={events()}>
                    {(ev) => (
                      <tr>
                        <td class="nowrap">{formatTimestamp(ev.captured_at)}</td>
                        <td>
                          <span class="badge badge-muted mono">{ev.source}</span>
                        </td>
                        <td class="mono">{ev.subject}</td>
                        <td class="event-text">{ev.raw_text}</td>
                        <td>
                          <pre class="payload-pre mono">
                            {formatJsonPretty(ev.payload)}
                          </pre>
                        </td>
                      </tr>
                    )}
                  </For>
                </tbody>
              </table>
            </div>
          </Show>
        </Show>
      </section>
    </div>
  );
}
