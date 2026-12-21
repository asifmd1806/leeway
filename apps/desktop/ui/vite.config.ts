// One front end for both the desktop app (Tauri loads dist/ from disk, or the dev server in `cargo tauri dev`) and
// the web app (`leeway serve` embeds dist/ in its binary; see crates/leeway-app/build.rs).
import { cpSync, existsSync, readFileSync } from "node:fs";
import { defineConfig, type Plugin, type ProxyOptions } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";
import { fileURLToPath, URL } from "node:url";

// The PDF viewer (PDF.js) loads the fonts PDFs name but don't carry, the character maps of CJK text and its image
// decoders at run time, from /pdfjs/ (see src/lib/pdf.ts). They are copied there from the package as they are.
const PDFJS_DATA = ["standard_fonts", "cmaps", "wasm"];
function pdfjsData(): Plugin {
  const from = (d: string) => fileURLToPath(new URL(`./node_modules/pdfjs-dist/${d}`, import.meta.url));
  return {
    name: "leeway-pdfjs-data",
    configureServer(server) {
      server.middlewares.use((req, res, next) => {
        const m = req.url?.match(/^\/pdfjs\/([a-z_]+)\/([\w.-]+)$/);
        if (!m || !PDFJS_DATA.includes(m[1])) return next();
        const file = `${from(m[1])}/${m[2]}`;
        if (!existsSync(file)) return next();
        res.setHeader("Content-Type", m[2].endsWith(".wasm") ? "application/wasm" : "application/octet-stream");
        res.end(readFileSync(file));
      });
    },
    writeBundle(opts) {
      for (const d of PDFJS_DATA) cpSync(from(d), `${opts.dir}/pdfjs/${d}`, { recursive: true });
    },
  };
}

// `leeway serve`, for the web app in development (see server.proxy below).
const toServe: ProxyOptions = {
  target: `http://127.0.0.1:${process.env.LEEWAY_PORT ?? "4870"}`,
  changeOrigin: true,
  configure: (proxy) => proxy.on("proxyReq", (req) => req.removeHeader("origin")),
};

export default defineConfig({
  plugins: [react(), tailwindcss(), pdfjsData()],
  resolve: { alias: { "@": fileURLToPath(new URL("./src", import.meta.url)) } },
  // Tauri expects a fixed port, and its CLI output stays readable.
  clearScreen: false,
  server: {
    port: 5173,
    strictPort: true,
    // For the web app in development: `leeway serve --port 4870` in another terminal (or set LEEWAY_PORT), and
    // Vite passes /api, /auth and /media on to it. Host is rewritten and Origin dropped, so the server's
    // DNS-rebinding checks pass.
    proxy: { "/api": toServe, "/auth": toServe, "/media": toServe },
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
