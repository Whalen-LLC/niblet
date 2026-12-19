import { Match, Show, Switch, createEffect, createMemo, createSignal, onSettled } from "solid-js";
import { ApiError, createDoc, deleteDoc, fetchHealth, listDocs } from "./api";
import { AuthGate } from "./components/AuthGate";
import { DocWorkspace } from "./components/DocWorkspace";
import { Header, type AuthMode, type HealthState } from "./components/Header";
import { Sidebar } from "./components/Sidebar";
import type { CreateDocInput, DocSummary } from "./types";

const TOKEN_STORAGE_KEY = "niblet_admin_token";

function readStoredToken(): string | null {
  try {
    const raw = window.sessionStorage.getItem(TOKEN_STORAGE_KEY);
    return raw && raw.trim().length > 0 ? raw.trim() : null;
  } catch {
    return null;
  }
}

function writeStoredToken(token: string | null): void {
  try {
    if (token) {
      window.sessionStorage.setItem(TOKEN_STORAGE_KEY, token);
    } else {
      window.sessionStorage.removeItem(TOKEN_STORAGE_KEY);
    }
  } catch {
    // Ignore storage errors in restricted contexts.
  }
}

export function App() {
  const [health, setHealth] = createSignal<HealthState>({ status: "checking" });
  const [authMode, setAuthMode] = createSignal<AuthMode>("checking");
  const [token, setToken] = createSignal<string | null>(null);
  const [authBusy, setAuthBusy] = createSignal(false);
  const [authError, setAuthError] = createSignal<string | null>(null);

  const [docs, setDocs] = createSignal<DocSummary[]>([]);
  const [docsLoading, setDocsLoading] = createSignal(false);
  const [docsError, setDocsError] = createSignal<string | null>(null);
  const [selectedSlug, setSelectedSlug] = createSignal<string | null>(null);
  const [hasUnsavedChanges, setHasUnsavedChanges] = createSignal(false);

  const selectedDoc = createMemo(() => {
    const slug = selectedSlug();
    if (!slug) {
      return null;
    }
    return docs().find((doc) => doc.slug === slug) ?? null;
  });

  createEffect(
    () => hasUnsavedChanges(),
    (dirty) => {
      if (!dirty) {
        return;
      }
      const onBeforeUnload = (event: BeforeUnloadEvent) => {
        event.preventDefault();
        event.returnValue = "";
      };
      window.addEventListener("beforeunload", onBeforeUnload);
      return () => window.removeEventListener("beforeunload", onBeforeUnload);
    },
  );

  const confirmDiscardUnsaved = (action: string): boolean => {
    if (!hasUnsavedChanges()) {
      return true;
    }
    return window.confirm(
      `You have unsaved file changes. Discard them and ${action}?`,
    );
  };

  const lockSession = (message: string | null) => {
    writeStoredToken(null);
    setToken(null);
    setDocs([]);
    setSelectedSlug(null);
    setHasUnsavedChanges(false);
    setDocsError(null);
    setAuthError(message);
    setAuthMode("locked");
  };

  const loadInitialSession = async (signal?: AbortSignal) => {
    const stored = readStoredToken();
    setDocsLoading(true);
    setDocsError(null);
    try {
      const list = await listDocs(stored, signal);
      if (signal?.aborted) {
        return;
      }
      setToken(stored);
      setAuthMode(stored ? "token" : "dev");
      setAuthError(null);
      setDocs(list);
      setSelectedSlug((prev) =>
        prev && list.some((d) => d.slug === prev) ? prev : (list[0]?.slug ?? null),
      );
    } catch (err) {
      if (signal?.aborted) {
        return;
      }
      if (err instanceof ApiError && err.status === 401) {
        if (stored) {
          writeStoredToken(null);
          setAuthError("Stored operator token was rejected. Please unlock again.");
        } else {
          setAuthError(null);
        }
        setToken(null);
        setAuthMode("locked");
      } else {
        setAuthMode("locked");
        setAuthError(
          err instanceof Error ? err.message : "Unable to reach Niblet server.",
        );
      }
    } finally {
      if (!signal?.aborted) {
        setDocsLoading(false);
      }
    }
  };

  onSettled(() => {
    const controller = new AbortController();

    const checkHealth = () => {
      fetchHealth(controller.signal)
        .then((payload) => {
          if (controller.signal.aborted) {
            return;
          }
          if (payload.status === "ok") {
            setHealth({
              status: "ok",
              service: payload.service,
              version: payload.version,
            });
          } else {
            setHealth({ status: "unreachable" });
          }
        })
        .catch(() => {
          if (!controller.signal.aborted) {
            setHealth({ status: "unreachable" });
          }
        });
    };

    checkHealth();
    const intervalId = window.setInterval(checkHealth, 30_000);
    void loadInitialSession(controller.signal);

    return () => {
      controller.abort();
      window.clearInterval(intervalId);
    };
  });

  const handleUnlock = async (candidate: string) => {
    setAuthBusy(true);
    setAuthError(null);
    try {
      const list = await listDocs(candidate);
      writeStoredToken(candidate);
      setToken(candidate);
      setAuthMode("token");
      setDocs(list);
      setSelectedSlug(list[0]?.slug ?? null);
    } catch (err) {
      if (err instanceof ApiError && err.status === 401) {
        setAuthError("Invalid operator token.");
      } else {
        setAuthError(err instanceof Error ? err.message : "Failed to unlock");
      }
    } finally {
      setAuthBusy(false);
    }
  };

  const refreshDocs = async () => {
    setDocsLoading(true);
    setDocsError(null);
    try {
      const list = await listDocs(token());
      setDocs(list);
      setSelectedSlug((prev) =>
        prev && list.some((d) => d.slug === prev) ? prev : (list[0]?.slug ?? null),
      );
    } catch (err) {
      if (err instanceof ApiError && err.status === 401) {
        lockSession("Session unauthorized. Please enter the operator token.");
      } else {
        setDocsError(err instanceof Error ? err.message : "Failed to load docs");
      }
    } finally {
      setDocsLoading(false);
    }
  };

  const handleSelectDoc = (slug: string) => {
    if (selectedSlug() === slug) {
      return;
    }
    if (!confirmDiscardUnsaved("switch smart docs")) {
      return;
    }
    setSelectedSlug(slug);
  };

  const handleCreateDoc = async (input: CreateDocInput) => {
    try {
      const created = await createDoc(token(), input);
      const list = await listDocs(token());
      setDocs(list);
      if (confirmDiscardUnsaved(`open "${created.slug}"`)) {
        setSelectedSlug(created.slug);
      }
    } catch (err) {
      if (err instanceof ApiError && err.status === 401) {
        lockSession("Session unauthorized. Please enter the operator token.");
      }
      throw err;
    }
  };

  const handleDeleteDoc = async (slug: string) => {
    try {
      await deleteDoc(token(), slug);
      const list = await listDocs(token());
      setDocs(list);
      setSelectedSlug((prev) =>
        prev === slug ? (list[0]?.slug ?? null) : prev,
      );
    } catch (err) {
      if (err instanceof ApiError && err.status === 401) {
        lockSession("Session unauthorized. Please enter the operator token.");
      }
      throw err;
    }
  };

  return (
    <div class="app-shell">
      <Header
        health={health()}
        authMode={authMode()}
        onLock={() => {
          if (confirmDiscardUnsaved("lock the session")) {
            lockSession(null);
          }
        }}
      />

      <Switch>
        <Match when={authMode() === "checking"}>
          <main class="center-loading">
            <p class="muted">Connecting to Niblet…</p>
          </main>
        </Match>

        <Match when={authMode() === "locked"}>
          <AuthGate
            error={authError()}
            busy={authBusy()}
            onUnlock={(candidate) => void handleUnlock(candidate)}
          />
        </Match>

        <Match when={authMode() === "token" || authMode() === "dev"}>
          <div class="workbench">
            <Sidebar
              docs={docs()}
              selectedSlug={selectedSlug()}
              loading={docsLoading()}
              onSelect={handleSelectDoc}
              onRefresh={() => void refreshDocs()}
              onCreateDoc={handleCreateDoc}
              onDeleteDoc={handleDeleteDoc}
            />

            <main class="main-stage">
              <Show when={docsError()}>
                {(err) => (
                  <div class="stage-banner alert alert-error" role="alert">
                    {err()}
                  </div>
                )}
              </Show>

              <Show
                when={selectedDoc()}
                fallback={
                  <div class="empty-stage">
                    <div class="empty-stage-card">
                      <h2>Welcome to Niblet</h2>
                      <p class="muted">
                        Select a Smart Doc from the sidebar or create a new one to
                        edit Markdown / MDX files, inspect SQLite tables, mint scoped
                        API keys, and manage recurring wake-ups.
                      </p>
                    </div>
                  </div>
                }
              >
                {(doc) => (
                  <DocWorkspace
                    doc={doc()}
                    token={token()}
                    onDirtyChange={setHasUnsavedChanges}
                    onUnauthorized={() =>
                      lockSession("Operator token required to continue.")
                    }
                  />
                )}
              </Show>
            </main>
          </div>
        </Match>
      </Switch>
    </div>
  );
}
