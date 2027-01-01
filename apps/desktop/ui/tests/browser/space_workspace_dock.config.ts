// Render the production dock without launching a native app or reading real Space data.
import { defineConfig } from "vite";
import { fileURLToPath, URL } from "node:url";
import base from "../../vite.config.ts";

export default defineConfig({
  ...base,
  build: {
    ...base.build,
    target: "esnext",
    outDir: process.env.LEEWAY_FIXTURE_OUT || "/tmp/leeway-space-workspace-dock-fixture",
    rollupOptions: { input: fileURLToPath(new URL("./space_workspace_dock.html", import.meta.url)) },
  },
});
