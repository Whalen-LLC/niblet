import { createEffect, createSignal } from "solid-js";

type HealthState =
  | { status: "checking" }
  | { status: "ok"; service: string; version: string }
  | { status: "unreachable" };

interface HealthPayload {
  status: string;
  service: string;
  version: string;
}

export function App() {
  const [health, setHealth] = createSignal<HealthState>({ status: "checking" });

  createEffect(
    () => undefined,
    () => {
      const controller = new AbortController();

      fetch("/healthz", { signal: controller.signal })
        .then(async (response) => {
          if (!response.ok) {
            throw new Error(`HTTP ${response.status}`);
          }
          const payload = (await response.json()) as HealthPayload;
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

      return () => controller.abort();
    },
  );

  const summary = () => {
    const current = health();
    switch (current.status) {
      case "checking":
        return "checking...";
      case "ok":
        return `ok (${current.service} ${current.version})`;
      case "unreachable":
        return "unreachable";
    }
  };

  return (
    <main>
      <h1>Niblet</h1>
      <p>Backend health: {summary()}</p>
    </main>
  );
}
