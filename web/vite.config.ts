import solidPlugin from "@solidjs/vite-plugin";
import { defineConfig, loadEnv } from "vite";

export default defineConfig(({ mode }) => {
  const env = loadEnv(mode, ".", "");
  const apiTarget = env.NIBLET_API_TARGET || "http://127.0.0.1:8787";

  return {
    plugins: [solidPlugin()],
    server: {
      host: env.NIBLET_WEB_HOST || "127.0.0.1",
      port: 5173,
      proxy: {
        "/api": {
          target: apiTarget,
          changeOrigin: true,
        },
        "/healthz": {
          target: apiTarget,
          changeOrigin: true,
        },
      },
    },
  };
});
