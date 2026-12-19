import { bindings, defineConfig } from "cf/config";

export default defineConfig({
  worker: {
    name: "kazix-app",
    compatibilityDate: "2025-10-01",
    entrypoint: "build/index.js",
    observability: {
      enabled: true,
      logs: {
        enabled: true,
        invocationLogs: true,
      },
    },
    env: {
      OIDC_AUDIENCE: bindings.text("kazix-app"),
    },
  },
});
