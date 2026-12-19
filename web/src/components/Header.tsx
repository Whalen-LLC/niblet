import { Show } from "solid-js";

export type HealthState =
  | { status: "checking" }
  | { status: "ok"; service: string; version: string }
  | { status: "unreachable" };

export type AuthMode = "checking" | "locked" | "token" | "dev";

export function Header(props: {
  health: HealthState;
  authMode: AuthMode;
  onLock: () => void;
}) {
  const healthLabel = () => {
    const h = props.health;
    switch (h.status) {
      case "checking":
        return "Checking server…";
      case "ok":
        return `${h.service} v${h.version}`;
      case "unreachable":
        return "Server unreachable";
    }
  };

  return (
    <header class="topbar">
      <div class="topbar-brand">
        <span class="brand-mark" aria-hidden="true">
          N
        </span>
        <div class="brand-copy">
          <span class="brand-name">Niblet</span>
          <span class="brand-sub">Smart Doc Workbench</span>
        </div>
      </div>

      <div class="topbar-actions">
        <div
          class={[
            "health-pill",
            {
              "health-ok": props.health.status === "ok",
              "health-checking": props.health.status === "checking",
              "health-error": props.health.status === "unreachable",
            },
          ]}
          title="Backend /healthz status"
        >
          <span class="status-dot" />
          <span>{healthLabel()}</span>
        </div>

        <Show when={props.authMode === "dev"}>
          <span class="badge badge-warn" title="NIBLET_DEV_INSECURE_ADMIN is enabled">
            Dev Mode
          </span>
        </Show>

        <Show when={props.authMode === "token"}>
          <button
            type="button"
            class="btn btn-secondary btn-sm"
            onClick={() => props.onLock()}
          >
            Lock
          </button>
        </Show>
      </div>
    </header>
  );
}
