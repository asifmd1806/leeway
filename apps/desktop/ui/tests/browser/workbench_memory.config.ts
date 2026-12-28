// Compile actual UI components as a standalone browser fixture, not part of the production app.
import { defineConfig } from "vite";
import { fileURLToPath, URL } from "node:url";
import base from "../../vite.config.ts";
export default defineConfig({
  ...base,
  build: {
    ...base.build,
    target: "esnext",
    outDir: process.env.LEEWAY_FIXTURE_OUT || "/tmp/leeway-workbench-memory-fixture",
    rollupOptions: { input: fileURLToPath(new URL("./workbench_memory.html", import.meta.url)) },
  },
});
