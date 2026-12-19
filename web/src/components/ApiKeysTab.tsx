import { For, Show, createEffect, createMemo, createSignal } from "solid-js";
import { ApiError, listApiKeys, mintApiKey, revokeApiKey } from "../api";
import type { ApiKeyInfo, ApiKeyScope, MintedApiKey } from "../types";
import { formatTimestamp } from "../utils";

const ALL_SCOPES: { id: ApiKeyScope; label: string; hint: string }[] = [
  { id: "read", label: "read", hint: "Read doc, files, rows, events, wake-ups" },
  { id: "write", label: "write", hint: "Edit files, rows, events, wake-ups" },
  { id: "sql", label: "sql", hint: "Run bounded read-only SQL" },
  { id: "admin", label: "admin", hint: "Schema changes, API keys, implies all scopes" },
];

export function ApiKeysTab(props: {
  slug: string;
  token: string | null;
  onUnauthorized: () => void;
}) {
  const slug = createMemo(() => props.slug);
  const token = createMemo(() => props.token);

  const [keys, setKeys] = createSignal<ApiKeyInfo[]>([]);
  const [loading, setLoading] = createSignal(false);
  const [error, setError] = createSignal<string | null>(null);
  const [reloadTick, setReloadTick] = createSignal(0);

  const [showMintForm, setShowMintForm] = createSignal(false);
  const [keyName, setKeyName] = createSignal("");
  const [scopes, setScopes] = createSignal<ApiKeyScope[]>(["read"]);
  const [minting, setMinting] = createSignal(false);
  const [minted, setMinted] = createSignal<MintedApiKey | null>(null);
  const [copied, setCopied] = createSignal(false);

  const [confirmRevokeId, setConfirmRevokeId] = createSignal<string | null>(null);
  const [revokingId, setRevokingId] = createSignal<string | null>(null);

  const handleApiError = (err: unknown, fallback: string) => {
    if (err instanceof ApiError && err.status === 401) {
      props.onUnauthorized();
      return;
    }
    setError(err instanceof Error ? err.message : fallback);
  };

  createEffect(
    () => ({ slug: slug(), token: token() }),
    () => {
      setMinted(null);
      setCopied(false);
      setShowMintForm(false);
      setConfirmRevokeId(null);
    },
  );

  createEffect(
    () => ({ slug: slug(), token: token(), rev: reloadTick() }),
    ({ slug: activeSlug, token: activeToken }) => {
      const controller = new AbortController();
      setLoading(true);
      setError(null);

      listApiKeys(activeToken, activeSlug, controller.signal)
        .then((list) => {
          if (!controller.signal.aborted) {
            setKeys(list);
          }
        })
        .catch((err) => {
          if (!controller.signal.aborted) {
            handleApiError(err, "Failed to load API keys");
          }
        })
        .finally(() => {
          if (!controller.signal.aborted) {
            setLoading(false);
          }
        });

      return () => controller.abort();
    },
  );

  const toggleScope = (scope: ApiKeyScope) => {
    setScopes((prev) =>
      prev.includes(scope) ? prev.filter((s) => s !== scope) : [...prev, scope],
    );
  };

  const handleMint = async (event: SubmitEvent) => {
    event.preventDefault();
    const name = keyName().trim();
    const selectedScopes = scopes();
    if (!name || selectedScopes.length === 0 || minting()) {
      return;
    }

    setMinting(true);
    setError(null);
    try {
      const result = await mintApiKey(token(), slug(), name, selectedScopes);
      setMinted(result);
      setCopied(false);
      setKeyName("");
      setScopes(["read"]);
      setShowMintForm(false);
      setReloadTick((n) => n + 1);
    } catch (err) {
      handleApiError(err, "Failed to mint API key");
    } finally {
      setMinting(false);
    }
  };

  const handleCopyToken = async (token: string) => {
    try {
      await navigator.clipboard.writeText(token);
      setCopied(true);
    } catch {
      setError("Clipboard access unavailable; select and copy the token manually.");
    }
  };

  const handleRevoke = async (id: string) => {
    if (revokingId()) {
      return;
    }
    setRevokingId(id);
    setError(null);
    try {
      await revokeApiKey(token(), slug(), id);
      setConfirmRevokeId(null);
      setReloadTick((n) => n + 1);
    } catch (err) {
      handleApiError(err, "Failed to revoke API key");
    } finally {
      setRevokingId(null);
    }
  };

  return (
    <div class="panel-stack">
      <div class="section-head">
        <div>
          <h3>Scoped API Keys</h3>
          <p class="muted small-note">
            Per-doc bearer tokens scoped strictly to <code class="mono">{slug()}</code>.
          </p>
        </div>
        <div class="row-actions">
          <button
            type="button"
            class="btn btn-ghost btn-sm"
            onClick={() => setReloadTick((n) => n + 1)}
            disabled={loading()}
          >
            Refresh
          </button>
          <button
            type="button"
            class="btn btn-primary btn-sm"
            onClick={() => setShowMintForm((prev) => !prev)}
          >
            {showMintForm() ? "Cancel" : "+ Mint API Key"}
          </button>
        </div>
      </div>

      <Show when={error()}>
        {(err) => (
          <div class="alert alert-error" role="alert">
            {err()}
          </div>
        )}
      </Show>

      <Show when={minted()}>
        {(created) => (
          <div class="token-callout" role="status">
            <div class="token-callout-head">
              <div>
                <strong>API Key Minted: {created().key.name}</strong>
                <p class="small-note">
                  Copy this plaintext token now. It is never stored in plaintext and
                  cannot be viewed again.
                </p>
              </div>
              <button
                type="button"
                class="btn btn-ghost btn-xs"
                onClick={() => {
                  setMinted(null);
                  setCopied(false);
                }}
              >
                Dismiss
              </button>
            </div>
            <div class="token-callout-box">
              <code class="mono token-value">{created().token}</code>
              <button
                type="button"
                class="btn btn-primary btn-sm"
                onClick={() => void handleCopyToken(created().token)}
              >
                {copied() ? "Copied!" : "Copy Token"}
              </button>
            </div>
          </div>
        )}
      </Show>

      <Show when={showMintForm()}>
        <form class="card-form stack-md" onSubmit={handleMint}>
          <h4>Mint New API Key</h4>
          <label class="field">
            <span class="field-label">Key Name</span>
            <input
              type="text"
              class="input"
              value={keyName()}
              onInput={(e) => setKeyName(e.currentTarget.value)}
              placeholder="e.g. grok-bot-ingestor"
              disabled={minting()}
              required
            />
          </label>

          <fieldset class="scope-fieldset">
            <legend class="field-label">Scopes</legend>
            <div class="scope-grid">
              <For each={ALL_SCOPES}>
                {(item) => (
                  <label class="scope-option">
                    <input
                      type="checkbox"
                      checked={scopes().includes(item.id)}
                      onChange={() => toggleScope(item.id)}
                      disabled={minting()}
                    />
                    <div>
                      <span class="mono scope-name">{item.label}</span>
                      <span class="scope-hint">{item.hint}</span>
                    </div>
                  </label>
                )}
              </For>
            </div>
          </fieldset>

          <div class="row-actions">
            <button
              type="submit"
              class="btn btn-primary btn-sm"
              disabled={minting() || keyName().trim().length === 0 || scopes().length === 0}
            >
              {minting() ? "Minting…" : "Mint Key"}
            </button>
            <button
              type="button"
              class="btn btn-secondary btn-sm"
              onClick={() => setShowMintForm(false)}
              disabled={minting()}
            >
              Cancel
            </button>
          </div>
        </form>
      </Show>

      <Show
        when={!loading() || keys().length > 0}
        fallback={<p class="muted">Loading API keys…</p>}
      >
        <Show
          when={keys().length > 0}
          fallback={
            <div class="empty-state">
              <p class="muted">No API keys minted for this smart doc yet.</p>
            </div>
          }
        >
          <div class="table-scroll">
            <table class="data-table">
              <thead>
                <tr>
                  <th>Name</th>
                  <th>Prefix</th>
                  <th>Scopes</th>
                  <th>Created</th>
                  <th>Last Used</th>
                  <th>Status</th>
                  <th>Actions</th>
                </tr>
              </thead>
              <tbody>
                <For each={keys()}>
                  {(key) => (
                    <tr class={{ "row-revoked": key.revoked_at !== null }}>
                      <td>{key.name}</td>
                      <td class="mono">{key.key_prefix}…</td>
                      <td>
                        <div class="badge-row">
                          <For each={key.scopes}>
                            {(scope) => (
                              <span class="badge badge-muted mono">{scope}</span>
                            )}
                          </For>
                        </div>
                      </td>
                      <td class="nowrap">{formatTimestamp(key.created_at)}</td>
                      <td class="nowrap">{formatTimestamp(key.last_used_at)}</td>
                      <td>
                        <Show
                          when={key.revoked_at === null}
                          fallback={
                            <span
                              class="badge badge-danger"
                              title={`Revoked ${formatTimestamp(key.revoked_at)}`}
                            >
                              Revoked
                            </span>
                          }
                        >
                          <span class="badge badge-ok">Active</span>
                        </Show>
                      </td>
                      <td class="nowrap">
                        <Show when={key.revoked_at === null} fallback="—">
                          <Show
                            when={confirmRevokeId() === key.id}
                            fallback={
                              <button
                                type="button"
                                class="btn btn-danger-ghost btn-xs"
                                onClick={() => setConfirmRevokeId(key.id)}
                              >
                                Revoke
                              </button>
                            }
                          >
                            <div class="row-actions">
                              <button
                                type="button"
                                class="btn btn-danger btn-xs"
                                disabled={revokingId() === key.id}
                                onClick={() => void handleRevoke(key.id)}
                              >
                                {revokingId() === key.id ? "Revoking…" : "Confirm"}
                              </button>
                              <button
                                type="button"
                                class="btn btn-secondary btn-xs"
                                disabled={revokingId() === key.id}
                                onClick={() => setConfirmRevokeId(null)}
                              >
                                Cancel
                              </button>
                            </div>
                          </Show>
                        </Show>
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
  );
}
