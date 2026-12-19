import { Show, createSignal } from "solid-js";

export function AuthGate(props: {
  error: string | null;
  busy: boolean;
  onUnlock: (token: string) => void;
}) {
  const [tokenInput, setTokenInput] = createSignal("");
  const [reveal, setReveal] = createSignal(false);

  const handleSubmit = (event: SubmitEvent) => {
    event.preventDefault();
    const trimmed = tokenInput().trim();
    if (!trimmed || props.busy) {
      return;
    }
    props.onUnlock(trimmed);
  };

  return (
    <main class="auth-gate">
      <section class="auth-card">
        <div class="auth-card-head">
          <div class="auth-icon" aria-hidden="true">
            N
          </div>
          <div>
            <h1>Operator Unlock</h1>
            <p class="muted">
              Enter the configured <code>NIBLET_ADMIN_TOKEN</code> to manage Smart Docs.
            </p>
          </div>
        </div>

        <Show when={props.error}>
          {(err) => (
            <div class="alert alert-error" role="alert">
              {err()}
            </div>
          )}
        </Show>

        <form class="stack-md" onSubmit={handleSubmit}>
          <label class="field">
            <span class="field-label">Operator Token</span>
            <div class="input-with-action">
              <input
                type={reveal() ? "text" : "password"}
                class="input mono"
                value={tokenInput()}
                onInput={(e) => setTokenInput(e.currentTarget.value)}
                placeholder="Paste operator bearer token"
                autocomplete="current-password"
                disabled={props.busy}
                required
              />
              <button
                type="button"
                class="btn btn-ghost btn-sm"
                onClick={() => setReveal((prev) => !prev)}
              >
                {reveal() ? "Hide" : "Show"}
              </button>
            </div>
          </label>

          <button
            type="submit"
            class="btn btn-primary btn-block"
            disabled={props.busy || tokenInput().trim().length === 0}
          >
            {props.busy ? "Verifying…" : "Unlock Workbench"}
          </button>
        </form>

        <p class="auth-footnote">
          Stored in <code>sessionStorage</code> for this browser tab only. For local
          development without a token, start the server with{" "}
          <code>NIBLET_DEV_INSECURE_ADMIN=1</code>.
        </p>
      </section>
    </main>
  );
}
