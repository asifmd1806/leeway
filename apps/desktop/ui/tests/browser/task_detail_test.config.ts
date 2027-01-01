// Compile the production App as a synthetic browser fixture, not part of the shipping bundle.
import { defineConfig } from "vite";
import { fileURLToPath, URL } from "node:url";
import base from "../../vite.config.ts";
export default defineConfig({
  ...base,
  build: {
    ...base.build,
    target: "esnext",
    outDir: process.env.LEEWAY_FIXTURE_OUT || "/tmp/leeway-task-detail-fixture",
    rollupOptions: { input: fileURLToPath(new URL("./task_detail_test.html", import.meta.url)) },
  },
});
