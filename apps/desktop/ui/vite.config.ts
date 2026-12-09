// One front end for both the desktop app (Tauri loads dist/ from disk, or the dev server in `cargo tauri dev`) and
// the web app (`leeway serve` embeds dist/ in its binary; see crates/leeway-app/build.rs).
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";
import { fileURLToPath, URL } from "node:url";

export default defineConfig({
  plugins: [react(), tailwindcss()],
  resolve: { alias: { "@": fileURLToPath(new URL("./src", import.meta.url)) } },
  // Tauri expects a fixed port, and its CLI output stays readable.
  clearScreen: false,
  server: {
    port: 5173,
    strictPort: true,
    // For the web app in development: `leeway serve --port 4870` in another terminal (or set LEEWAY_PORT), and
    // Vite passes /api on to it. Host is rewritten and Origin dropped, so the server's DNS-rebinding checks pass.
    proxy: {
      "/api": {
        target: `http://127.0.0.1:${process.env.LEEWAY_PORT ?? "4870"}`,
        changeOrigin: true,
        configure: (proxy) => proxy.on("proxyReq", (req) => req.removeHeader("origin")),
      },
    },
  },
  build: {
    outDir: "dist",
    emptyOutDir: true,
    // WebKit on older macOS (11) is the oldest webview the desktop app supports.
    target: ["es2021", "safari15"],
    sourcemap: false,
    chunkSizeWarningLimit: 1500,
  },
});
