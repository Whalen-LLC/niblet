import { For, Show, createEffect, createMemo, createSignal, onSettled } from "solid-js";
import { ApiError, listFiles, readFile, writeFile } from "../api";
import { MarkdownPreview } from "../markdown";

type ViewMode = "split" | "edit" | "preview";

interface SelectedDocFile {
  slug: string;
  path: string;
}

export function FilesTab(props: {
  slug: string;
  token: string | null;
  onDirtyChange?: (dirty: boolean) => void;
  onUnauthorized: () => void;
}) {
  const slug = createMemo(() => props.slug);
  const token = createMemo(() => props.token);

  const [files, setFiles] = createSignal<string[]>([]);
  const [loadingList, setLoadingList] = createSignal(false);
  const [selected, setSelected] = createSignal<SelectedDocFile | null>(null);
  const [pendingSwitch, setPendingSwitch] = createSignal<string | null>(null);

  const [savedContent, setSavedContent] = createSignal("");
  const [draftContent, setDraftContent] = createSignal("");
  const [loadingFile, setLoadingFile] = createSignal(false);
  const [fileLoadFailed, setFileLoadFailed] = createSignal(false);
  const [saving, setSaving] = createSignal(false);
  const [viewMode, setViewMode] = createSignal<ViewMode>("split");
  const [statusMsg, setStatusMsg] = createSignal<string | null>(null);
  const [error, setError] = createSignal<string | null>(null);

  const [showNewForm, setShowNewForm] = createSignal(false);
  const [newPath, setNewPath] = createSignal("");
  const [creatingFile, setCreatingFile] = createSignal(false);

  const isDirty = createMemo(
    () =>
      selected() !== null &&
      !loadingFile() &&
      !fileLoadFailed() &&
      draftContent() !== savedContent(),
  );

  const selectedPath = createMemo(() => {
    const cur = selected();
    return cur && cur.slug === slug() ? cur.path : null;
  });

  createEffect(
    () => isDirty(),
    (dirty) => {
      props.onDirtyChange?.(dirty);
      return () => {
        props.onDirtyChange?.(false);
      };
    },
  );

  const handleApiError = (err: unknown, fallback: string) => {
    if (err instanceof ApiError && err.status === 401) {
      props.onUnauthorized();
      return;
    }
    setError(err instanceof Error ? err.message : fallback);
  };

  createEffect(
    () => ({ slug: slug(), token: token() }),
    ({ slug: activeSlug, token: activeToken }) => {
      const controller = new AbortController();
      setLoadingList(true);
      setError(null);
      setStatusMsg(null);
      setPendingSwitch(null);
      setShowNewForm(false);
      setNewPath("");
      setSelected(null);
      setFileLoadFailed(false);
      setSavedContent("");
      setDraftContent("");

      listFiles(activeToken, activeSlug, controller.signal)
        .then((list) => {
          if (controller.signal.aborted) {
            return;
          }
          setFiles(list);
          const preferred =
            list.find((f) => f === "VIEW.mdx") ??
            list.find((f) => f === "README.md") ??
            list[0] ??
            null;
          if (preferred) {
            setSelected({ slug: activeSlug, path: preferred });
          }
        })
        .catch((err) => {
          if (!controller.signal.aborted) {
            handleApiError(err, "Failed to load files");
          }
        })
        .finally(() => {
          if (!controller.signal.aborted) {
            setLoadingList(false);
          }
        });

      return () => controller.abort();
    },
  );

  createEffect(
    () => ({ sel: selected(), token: token() }),
    ({ sel, token: activeToken }) => {
      if (!sel) {
        setSavedContent("");
        setDraftContent("");
        setFileLoadFailed(false);
        setLoadingFile(false);
        return;
      }
      const controller = new AbortController();
      setLoadingFile(true);
      setFileLoadFailed(false);
      setSavedContent("");
      setDraftContent("");
      setError(null);
      setStatusMsg(null);

      readFile(activeToken, sel.slug, sel.path, controller.signal)
        .then((res) => {
          if (controller.signal.aborted) {
            return;
          }
          setSavedContent(res.content);
          setDraftContent(res.content);
        })
        .catch((err) => {
          if (!controller.signal.aborted) {
            setFileLoadFailed(true);
            handleApiError(err, "Failed to load file");
          }
        })
        .finally(() => {
          if (!controller.signal.aborted) {
            setLoadingFile(false);
          }
        });

      return () => controller.abort();
    },
  );

  const saveCurrentFile = async () => {
    const cur = selected();
    const activeSlug = slug();
    const activeToken = token();
    if (
      !cur ||
      !isDirty() ||
      saving() ||
      creatingFile() ||
      loadingFile() ||
      fileLoadFailed()
    ) {
      return;
    }
    const content = draftContent();
    setSaving(true);
    setError(null);
    setStatusMsg(null);
    try {
      const res = await writeFile(activeToken, cur.slug, cur.path, content);
      if (selected() === cur && slug() === activeSlug) {
        setSavedContent(content);
        setPendingSwitch(null);
        setStatusMsg(`Saved ${res.path} (${res.bytes} bytes)`);
      }
    } catch (err) {
      if (selected() === cur && slug() === activeSlug) {
        handleApiError(err, "Failed to save file");
      } else if (err instanceof ApiError && err.status === 401) {
        props.onUnauthorized();
      }
    } finally {
      setSaving(false);
    }
  };

  onSettled(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "s") {
        event.preventDefault();
        void saveCurrentFile();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  });

  const requestSelectFile = (path: string) => {
    if (selectedPath() === path) {
      return;
    }
    if (isDirty()) {
      setPendingSwitch(path);
      return;
    }
    setPendingSwitch(null);
    setSelected({ slug: slug(), path });
  };

  const confirmDiscardAndSwitch = () => {
    const nextPath = pendingSwitch();
    if (!nextPath) {
      return;
    }
    setPendingSwitch(null);
    setSelected({ slug: slug(), path: nextPath });
  };

  const handleCreateFile = async (event: SubmitEvent) => {
    event.preventDefault();
    const raw = newPath().trim();
    if (!raw || creatingFile()) {
      return;
    }
    if (raw.includes("\\")) {
      setError("File path must use forward slashes (/)");
      return;
    }
    const segments = raw.split("/").filter((s) => s.length > 0);
    if (segments.length === 0 || segments.some((s) => s === "." || s === "..")) {
      setError("Invalid file path: '.' and '..' segments are not allowed");
      return;
    }
    const rel = segments.join("/");
    if (!rel.endsWith(".md") && !rel.endsWith(".mdx")) {
      setError("File path must end with .md or .mdx");
      return;
    }
    if (files().includes(rel)) {
      setError(`File "${rel}" already exists`);
      return;
    }
    if (
      isDirty() &&
      !window.confirm(
        `Discard unsaved changes in "${selectedPath()}" and create "${rel}"?`,
      )
    ) {
      return;
    }

    const activeSlug = slug();
    const activeToken = token();
    setCreatingFile(true);
    setError(null);
    setStatusMsg(null);
    const stem =
      segments[segments.length - 1]?.replace(/\.(md|mdx)$/, "") ?? "Untitled";
    const initialContent = `# ${stem}\n\n`;

    try {
      await writeFile(activeToken, activeSlug, rel, initialContent, {
        createOnly: true,
      });
      const updated = await listFiles(activeToken, activeSlug);
      if (slug() !== activeSlug) {
        return;
      }
      setFiles(updated);
      setShowNewForm(false);
      setNewPath("");
      setPendingSwitch(null);
      setSelected({ slug: activeSlug, path: rel });
    } catch (err) {
      handleApiError(err, "Failed to create file");
    } finally {
      setCreatingFile(false);
    }
  };

  return (
    <div class="files-layout">
      <div class="files-sidebar">
        <div class="pane-head">
          <span class="pane-title">Files</span>
          <button
            type="button"
            class="btn btn-secondary btn-xs"
            onClick={() => {
              setShowNewForm((prev) => !prev);
              setError(null);
            }}
          >
            {showNewForm() ? "Cancel" : "+ New file"}
          </button>
        </div>

        <Show when={showNewForm()}>
          <form class="new-file-form" onSubmit={handleCreateFile}>
            <input
              type="text"
              class="input input-sm mono"
              value={newPath()}
              onInput={(e) => setNewPath(e.currentTarget.value)}
              placeholder="notes/summary.md"
              disabled={creatingFile()}
              required
            />
            <button
              type="submit"
              class="btn btn-primary btn-xs"
              disabled={creatingFile()}
            >
              {creatingFile() ? "Creating…" : "Create"}
            </button>
          </form>
        </Show>

        <Show
          when={files().length > 0}
          fallback={
            <div class="empty-state compact">
              <p class="muted">
                {loadingList() ? "Loading files…" : "No markdown files."}
              </p>
            </div>
          }
        >
          <ul class="file-list">
            <For each={files()}>
              {(file) => (
                <li>
                  <button
                    type="button"
                    class={[
                      "file-item",
                      "mono",
                      { active: selectedPath() === file },
                    ]}
                    onClick={() => requestSelectFile(file)}
                  >
                    <span>{file}</span>
                    <Show when={selectedPath() === file && isDirty()}>
                      <span class="dirty-dot" title="Unsaved changes" />
                    </Show>
                  </button>
                </li>
              )}
            </For>
          </ul>
        </Show>
      </div>

      <div class="files-main">
        <Show when={error()}>
          {(err) => (
            <div class="alert alert-error" role="alert">
              {err()}
            </div>
          )}
        </Show>

        <Show
          when={selectedPath()}
          fallback={
            <div class="empty-state">
              <p class="muted">Select a file to view or edit.</p>
            </div>
          }
        >
          {(path) => (
            <>
              <div class="editor-toolbar">
                <div class="editor-toolbar-left">
                  <span class="mono file-active-name">{path()}</span>
                  <Show when={isDirty()}>
                    <span class="badge badge-warn">Unsaved changes</span>
                  </Show>
                  <Show when={statusMsg()}>
                    {(msg) => <span class="status-note">{msg()}</span>}
                  </Show>
                </div>

                <div class="editor-toolbar-right">
                  <div class="segmented" role="group" aria-label="Editor view mode">
                    <button
                      type="button"
                      class={["seg-btn", { active: viewMode() === "split" }]}
                      onClick={() => setViewMode("split")}
                    >
                      Split
                    </button>
                    <button
                      type="button"
                      class={["seg-btn", { active: viewMode() === "edit" }]}
                      onClick={() => setViewMode("edit")}
                    >
                      Edit
                    </button>
                    <button
                      type="button"
                      class={["seg-btn", { active: viewMode() === "preview" }]}
                      onClick={() => setViewMode("preview")}
                    >
                      Preview
                    </button>
                  </div>

                  <button
                    type="button"
                    class="btn btn-primary btn-sm"
                    disabled={
                      !isDirty() ||
                      saving() ||
                      creatingFile() ||
                      loadingFile() ||
                      fileLoadFailed()
                    }
                    onClick={() => void saveCurrentFile()}
                    title="Save file (Cmd/Ctrl+S)"
                  >
                    {saving() ? "Saving…" : "Save"}
                  </button>
                </div>
              </div>

              <Show when={pendingSwitch()}>
                {(nextPath) => (
                  <div class="alert alert-warn inline-confirm">
                    <span>
                      Discard unsaved changes in <code class="mono">{path()}</code>{" "}
                      and open <code class="mono">{nextPath()}</code>?
                    </span>
                    <div class="inline-confirm-actions">
                      <button
                        type="button"
                        class="btn btn-secondary btn-xs"
                        onClick={() => setPendingSwitch(null)}
                      >
                        Keep Editing
                      </button>
                      <button
                        type="button"
                        class="btn btn-danger btn-xs"
                        onClick={confirmDiscardAndSwitch}
                      >
                        Discard &amp; Switch
                      </button>
                    </div>
                  </div>
                )}
              </Show>

              <div
                class={[
                  "editor-panes",
                  {
                    "mode-split": viewMode() === "split",
                    "mode-single": viewMode() !== "split",
                  },
                ]}
              >
                <Show when={viewMode() === "split" || viewMode() === "edit"}>
                  <div class="editor-pane">
                    <textarea
                      class="code-editor mono"
                      value={draftContent()}
                      onInput={(e) => {
                        setDraftContent(e.currentTarget.value);
                        setStatusMsg(null);
                      }}
                      disabled={loadingFile() || fileLoadFailed() || creatingFile()}
                      spellcheck={false}
                      placeholder={
                        loadingFile()
                          ? "Loading…"
                          : fileLoadFailed()
                            ? "Unable to load file."
                            : "Write Markdown or MDX…"
                      }
                    />
                  </div>
                </Show>

                <Show when={viewMode() === "split" || viewMode() === "preview"}>
                  <div class="preview-pane">
                    <Show
                      when={!loadingFile() && !fileLoadFailed()}
                      fallback={
                        <p class="muted">
                          {loadingFile()
                            ? "Loading preview…"
                            : "Preview unavailable until file loads."}
                        </p>
                      }
                    >
                      <MarkdownPreview content={draftContent()} />
                    </Show>
                  </div>
                </Show>
              </div>
            </>
          )}
        </Show>
      </div>
    </div>
  );
}
