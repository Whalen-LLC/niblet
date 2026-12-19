import { Match, Show, Switch, createSignal } from "solid-js";
import type { DocSummary } from "../types";
import { formatTimestamp } from "../utils";
import { ApiKeysTab } from "./ApiKeysTab";
import { FilesTab } from "./FilesTab";
import { TablesSqlTab } from "./TablesSqlTab";
import { WakeupsEventsTab } from "./WakeupsEventsTab";

type WorkspaceTab = "files" | "tables" | "keys" | "wakeups";

export function DocWorkspace(props: {
  doc: DocSummary;
  token: string | null;
  onDirtyChange?: (dirty: boolean) => void;
  onUnauthorized: () => void;
}) {
  const [activeTab, setActiveTab] = createSignal<WorkspaceTab>("files");
  const [filesDirty, setFilesDirty] = createSignal(false);

  const handleFilesDirtyChange = (dirty: boolean) => {
    setFilesDirty(dirty);
    props.onDirtyChange?.(dirty);
  };

  const selectTab = (next: WorkspaceTab) => {
    if (activeTab() === next) {
      return;
    }
    if (
      filesDirty() &&
      !window.confirm("You have unsaved file changes. Discard them and switch tabs?")
    ) {
      return;
    }
    setActiveTab(next);
  };

  return (
    <section class="workspace">
      <div class="workspace-header">
        <div class="workspace-title-block">
          <div class="workspace-title-row">
            <h1>{props.doc.title}</h1>
            <code class="mono slug-pill">{props.doc.slug}</code>
            <span class="badge badge-muted">v{props.doc.schema_version}</span>
          </div>
          <Show when={props.doc.description}>
            <p class="workspace-desc">{props.doc.description}</p>
          </Show>
        </div>
        <div class="workspace-meta">
          <span>Updated {formatTimestamp(props.doc.updated_at)}</span>
        </div>
      </div>

      <nav class="tab-bar" role="tablist" aria-label="Smart Doc sections">
        <button
          type="button"
          role="tab"
          aria-selected={activeTab() === "files" ? "true" : "false"}
          class={["tab-btn", { active: activeTab() === "files" }]}
          onClick={() => selectTab("files")}
        >
          Files
        </button>
        <button
          type="button"
          role="tab"
          aria-selected={activeTab() === "tables" ? "true" : "false"}
          class={["tab-btn", { active: activeTab() === "tables" }]}
          onClick={() => selectTab("tables")}
        >
          Tables &amp; SQL
        </button>
        <button
          type="button"
          role="tab"
          aria-selected={activeTab() === "keys" ? "true" : "false"}
          class={["tab-btn", { active: activeTab() === "keys" }]}
          onClick={() => selectTab("keys")}
        >
          API Keys
        </button>
        <button
          type="button"
          role="tab"
          aria-selected={activeTab() === "wakeups" ? "true" : "false"}
          class={["tab-btn", { active: activeTab() === "wakeups" }]}
          onClick={() => selectTab("wakeups")}
        >
          Wake-ups &amp; Events
        </button>
      </nav>

      <div class="workspace-body">
        <Switch>
          <Match when={activeTab() === "files"}>
            <FilesTab
              slug={props.doc.slug}
              token={props.token}
              onDirtyChange={handleFilesDirtyChange}
              onUnauthorized={props.onUnauthorized}
            />
          </Match>
          <Match when={activeTab() === "tables"}>
            <TablesSqlTab
              slug={props.doc.slug}
              token={props.token}
              onUnauthorized={props.onUnauthorized}
            />
          </Match>
          <Match when={activeTab() === "keys"}>
            <ApiKeysTab
              slug={props.doc.slug}
              token={props.token}
              onUnauthorized={props.onUnauthorized}
            />
          </Match>
          <Match when={activeTab() === "wakeups"}>
            <WakeupsEventsTab
              slug={props.doc.slug}
              token={props.token}
              onUnauthorized={props.onUnauthorized}
            />
          </Match>
        </Switch>
      </div>
    </section>
  );
}
