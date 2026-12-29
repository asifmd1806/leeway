import { defineConfig } from "vite";
import { fileURLToPath, URL } from "node:url";
import base from "../../vite.config.ts";
export default defineConfig({
  ...base,
  build: {
    ...base.build,
    target: "esnext",
    outDir: process.env.LEEWAY_FIXTURE_OUT || "/tmp/leeway-voice-profile-fixture",
    rollupOptions: { input: fileURLToPath(new URL("./voice_profile.html", import.meta.url)) },
  },
});
