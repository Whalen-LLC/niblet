import { For, Show, createEffect, createMemo, createSignal } from "solid-js";
import {
  ApiError,
  createWakeup,
  deleteWakeup,
  listEvents,
  listWakeups,
  updateWakeup,
} from "../api";
import type { EventRecord, Wakeup } from "../types";
import { formatJsonPretty, formatTimestamp } from "../utils";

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
  const [name, setName] = createSignal("");
  const [schedule, setSchedule] = createSignal("");
  const [directiveText, setDirectiveText] = createSignal("");
  const [nextRunAt, setNextRunAt] = createSignal("");
  const [enabled, setEnabled] = createSignal(true);
  const [submittingWakeup, setSubmittingWakeup] = createSignal(false);

  const [togglingId, setTogglingId] = createSignal<string | null>(null);
  const [confirmDeleteId, setConfirmDeleteId] = createSignal<string | null>(null);
  const [deletingId, setDeletingId] = createSignal<string | null>(null);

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
      setFormMode("closed");
      setEditingId(null);
      setConfirmDeleteId(null);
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

  const openCreateForm = () => {
    setEditingId(null);
    setName("");
    setSchedule("0 9 * * *");
    setDirectiveText("");
    setNextRunAt("");
    setEnabled(true);
    setWakeupError(null);
    setFormMode("create");
  };

  const openEditForm = (wakeup: Wakeup) => {
    setEditingId(wakeup.id);
    setName(wakeup.name);
    setSchedule(wakeup.schedule);
    setDirectiveText(wakeup.directive_text);
    setNextRunAt(wakeup.next_run_at ?? "");
    setEnabled(wakeup.enabled);
    setWakeupError(null);
    setFormMode("edit");
  };

  const handleSaveWakeup = async (event: SubmitEvent) => {
    event.preventDefault();
    const cleanName = name().trim();
    const cleanSchedule = schedule().trim();
    const cleanDirective = directiveText().trim();
    const cleanNextRun = nextRunAt().trim();
    if (!cleanName || !cleanSchedule || !cleanDirective || submittingWakeup()) {
      return;
    }

    setSubmittingWakeup(true);
    setWakeupError(null);
    try {
      if (formMode() === "create") {
        await createWakeup(token(), slug(), {
          name: cleanName,
          schedule: cleanSchedule,
          directive_text: cleanDirective,
          enabled: enabled(),
          next_run_at: cleanNextRun.length > 0 ? cleanNextRun : null,
        });
      } else {
        const id = editingId();
        if (id) {
          await updateWakeup(token(), slug(), id, {
            name: cleanName,
            schedule: cleanSchedule,
            directive_text: cleanDirective,
            enabled: enabled(),
            next_run_at: cleanNextRun.length > 0 ? cleanNextRun : null,
          });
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
            <h3>Recurring Wake-ups</h3>
            <p class="muted small-note">
              Scheduled directives stored in <code class="mono">_niblet_wakeups</code>.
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
                <span class="field-label">Schedule</span>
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
            </div>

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

            <div class="form-grid-2">
              <label class="field">
                <span class="field-label">Next Run At (optional RFC3339)</span>
                <input
                  type="text"
                  class="input mono"
                  value={nextRunAt()}
                  onInput={(e) => setNextRunAt(e.currentTarget.value)}
                  placeholder="2026-12-20T09:00:00Z"
                  disabled={submittingWakeup()}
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
                <p class="muted">No recurring wake-ups configured.</p>
              </div>
            }
          >
            <div class="wakeup-grid">
              <For each={wakeups()}>
                {(wakeup) => (
                  <article class="wakeup-card">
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
                      </div>
                      <code class="mono schedule-pill">{wakeup.schedule}</code>
                    </div>

                    <p class="wakeup-directive">{wakeup.directive_text}</p>

                    <div class="wakeup-meta">
                      <span>Last run: {formatTimestamp(wakeup.last_run_at)}</span>
                      <span>Next run: {formatTimestamp(wakeup.next_run_at)}</span>
                    </div>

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
                  </article>
                )}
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
