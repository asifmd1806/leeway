// Compile the real components as a separate browser test entry; never shipped in the production build.
import { defineConfig } from "vite";
import { fileURLToPath, URL } from "node:url";
import base from "../../vite.config.ts";
export default defineConfig({
  ...base,
  build: {
    ...base.build,
    target: "esnext",
    outDir: process.env.LEEWAY_FIXTURE_OUT || "/tmp/leeway-session-task-fixture",
    rollupOptions: { input: fileURLToPath(new URL("./session_tasks.html", import.meta.url)) },
  },
});
