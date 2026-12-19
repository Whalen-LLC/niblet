import { For, Show, createMemo, createSignal } from "solid-js";
import type { CreateDocInput, DocSummary } from "../types";
import { slugifyTitle } from "../utils";

export function Sidebar(props: {
  docs: DocSummary[];
  selectedSlug: string | null;
  loading: boolean;
  onSelect: (slug: string) => void;
  onRefresh: () => void;
  onCreateDoc: (input: CreateDocInput) => Promise<void>;
  onDeleteDoc: (slug: string) => Promise<void>;
}) {
  const [search, setSearch] = createSignal("");
  const [showCreateModal, setShowCreateModal] = createSignal(false);
  const [title, setTitle] = createSignal("");
  const [slug, setSlug] = createSignal("");
  const [slugTouched, setSlugTouched] = createSignal(false);
  const [description, setDescription] = createSignal("");
  const [createError, setCreateError] = createSignal<string | null>(null);
  const [creating, setCreating] = createSignal(false);

  const [pendingDelete, setPendingDelete] = createSignal<DocSummary | null>(null);
  const [deleting, setDeleting] = createSignal(false);
  const [deleteError, setDeleteError] = createSignal<string | null>(null);

  const filteredDocs = createMemo(() => {
    const query = search().trim().toLowerCase();
    if (!query) {
      return props.docs;
    }
    return props.docs.filter(
      (doc) =>
        doc.title.toLowerCase().includes(query) ||
        doc.slug.toLowerCase().includes(query) ||
        doc.description.toLowerCase().includes(query),
    );
  });

  const openCreateModal = () => {
    setTitle("");
    setSlug("");
    setSlugTouched(false);
    setDescription("");
    setCreateError(null);
    setShowCreateModal(true);
  };

  const closeCreateModal = () => {
    if (creating()) {
      return;
    }
    setShowCreateModal(false);
  };

  const handleTitleInput = (value: string) => {
    setTitle(value);
    if (!slugTouched()) {
      setSlug(slugifyTitle(value));
    }
  };

  const handleCreateSubmit = async (event: SubmitEvent) => {
    event.preventDefault();
    const cleanTitle = title().trim();
    const cleanSlug = slug().trim();
    if (!cleanTitle) {
      setCreateError("Title is required.");
      return;
    }
    if (!cleanSlug) {
      setCreateError("Slug is required (lowercase letters, digits, hyphens).");
      return;
    }

    setCreating(true);
    setCreateError(null);
    try {
      await props.onCreateDoc({
        slug: cleanSlug,
        title: cleanTitle,
        description: description().trim(),
      });
      setShowCreateModal(false);
    } catch (err) {
      setCreateError(err instanceof Error ? err.message : "Failed to create smart doc");
    } finally {
      setCreating(false);
    }
  };

  const confirmDelete = async () => {
    const target = pendingDelete();
    if (!target || deleting()) {
      return;
    }
    setDeleting(true);
    setDeleteError(null);
    try {
      await props.onDeleteDoc(target.slug);
      setPendingDelete(null);
    } catch (err) {
      setDeleteError(err instanceof Error ? err.message : "Failed to delete smart doc");
    } finally {
      setDeleting(false);
    }
  };

  return (
    <aside class="sidebar">
      <div class="sidebar-header">
        <div class="sidebar-title-row">
          <h2>Smart Docs</h2>
          <span class="count-pill">{props.docs.length}</span>
        </div>
        <div class="sidebar-actions">
          <button
            type="button"
            class="btn btn-primary btn-sm flex-1"
            onClick={openCreateModal}
          >
            + New Smart Doc
          </button>
          <button
            type="button"
            class="btn btn-ghost btn-sm"
            onClick={() => props.onRefresh()}
            disabled={props.loading}
            title="Refresh smart docs"
          >
            Refresh
          </button>
        </div>
        <input
          type="search"
          class="input input-sm"
          placeholder="Filter by title or slug…"
          value={search()}
          onInput={(e) => setSearch(e.currentTarget.value)}
        />
      </div>

      <div class="sidebar-list">
        <Show
          when={filteredDocs().length > 0}
          fallback={
            <div class="empty-state compact">
              <Show
                when={props.docs.length === 0}
                fallback={<p class="muted">No smart docs match "{search()}".</p>}
              >
                <p class="muted">
                  {props.loading ? "Loading smart docs…" : "No smart docs yet."}
                </p>
              </Show>
            </div>
          }
        >
          <ul class="doc-list">
            <For each={filteredDocs()}>
              {(doc) => (
                <li
                  class={[
                    "doc-item",
                    { active: props.selectedSlug === doc.slug },
                  ]}
                >
                  <button
                    type="button"
                    class="doc-item-btn"
                    onClick={() => props.onSelect(doc.slug)}
                  >
                    <span class="doc-item-title">{doc.title}</span>
                    <span class="doc-item-slug mono">{doc.slug}</span>
                    <Show when={doc.description}>
                      <span class="doc-item-desc">{doc.description}</span>
                    </Show>
                  </button>
                  <button
                    type="button"
                    class="doc-delete-btn"
                    title={`Delete ${doc.slug}`}
                    aria-label={`Delete ${doc.slug}`}
                    onClick={(e) => {
                      e.stopPropagation();
                      setDeleteError(null);
                      setPendingDelete(doc);
                    }}
                  >
                    ×
                  </button>
                </li>
              )}
            </For>
          </ul>
        </Show>
      </div>

      <Show when={showCreateModal()}>
        <div class="modal-backdrop" onClick={closeCreateModal}>
          <div
            class="modal-card"
            role="dialog"
            aria-modal="true"
            aria-labelledby="create-doc-title"
            onClick={(e) => e.stopPropagation()}
          >
            <div class="modal-header">
              <h3 id="create-doc-title">New Smart Doc</h3>
              <button
                type="button"
                class="btn btn-ghost btn-sm"
                onClick={closeCreateModal}
                disabled={creating()}
              >
                Close
              </button>
            </div>

            <Show when={createError()}>
              {(err) => (
                <div class="alert alert-error" role="alert">
                  {err()}
                </div>
              )}
            </Show>

            <form class="stack-md" onSubmit={handleCreateSubmit}>
              <label class="field">
                <span class="field-label">Title</span>
                <input
                  type="text"
                  class="input"
                  value={title()}
                  onInput={(e) => handleTitleInput(e.currentTarget.value)}
                  placeholder="Project Hub"
                  disabled={creating()}
                  required
                />
              </label>

              <label class="field">
                <span class="field-label">Slug</span>
                <input
                  type="text"
                  class="input mono"
                  value={slug()}
                  onInput={(e) => {
                    setSlugTouched(true);
                    setSlug(e.currentTarget.value);
                  }}
                  placeholder="project-hub"
                  disabled={creating()}
                  required
                />
                <span class="field-hint">
                  Lowercase letters, digits, and single hyphens (1–64 chars).
                </span>
              </label>

              <label class="field">
                <span class="field-label">Description (optional)</span>
                <textarea
                  class="input textarea-sm"
                  value={description()}
                  onInput={(e) => setDescription(e.currentTarget.value)}
                  placeholder="What this smart doc tracks or summarizes…"
                  disabled={creating()}
                />
              </label>

              <div class="modal-footer">
                <button
                  type="button"
                  class="btn btn-secondary"
                  onClick={closeCreateModal}
                  disabled={creating()}
                >
                  Cancel
                </button>
                <button
                  type="submit"
                  class="btn btn-primary"
                  disabled={creating()}
                >
                  {creating() ? "Creating…" : "Create Smart Doc"}
                </button>
              </div>
            </form>
          </div>
        </div>
      </Show>

      <Show when={pendingDelete()}>
        {(target) => (
          <div
            class="modal-backdrop"
            onClick={() => {
              if (!deleting()) setPendingDelete(null);
            }}
          >
            <div
              class="modal-card"
              role="dialog"
              aria-modal="true"
              aria-labelledby="delete-doc-title"
              onClick={(e) => e.stopPropagation()}
            >
              <div class="modal-header">
                <h3 id="delete-doc-title">Delete Smart Doc</h3>
              </div>

              <Show when={deleteError()}>
                {(err) => (
                  <div class="alert alert-error" role="alert">
                    {err()}
                  </div>
                )}
              </Show>

              <p>
                Permanently delete <strong>{target().title}</strong> (
                <code class="mono">{target().slug}</code>)? This removes all Markdown
                files, SQLite tables, wake-ups, events, and API keys for this doc.
              </p>

              <div class="modal-footer">
                <button
                  type="button"
                  class="btn btn-secondary"
                  onClick={() => setPendingDelete(null)}
                  disabled={deleting()}
                >
                  Cancel
                </button>
                <button
                  type="button"
                  class="btn btn-danger"
                  onClick={confirmDelete}
                  disabled={deleting()}
                >
                  {deleting() ? "Deleting…" : "Delete Permanently"}
                </button>
              </div>
            </div>
          </div>
        )}
      </Show>
    </aside>
  );
}
