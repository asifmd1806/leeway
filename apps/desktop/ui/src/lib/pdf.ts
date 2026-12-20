// PDF.js, loaded the first time a PDF opens so the rest of the app doesn't carry it. The legacy build runs on the
// oldest webview the desktop app supports (WebKit on macOS 11). Fonts a PDF names but doesn't carry, CJK character
// maps and image decoders come from /pdfjs/ (copied there at build time, see vite.config.ts).
import type { PDFDocumentProxy } from "pdfjs-dist/legacy/build/pdf.mjs";
import workerUrl from "pdfjs-dist/legacy/build/pdf.worker.min.mjs?url";
import { invoke } from "@/lib/transport";

export type { PDFDocumentProxy, PDFPageProxy } from "pdfjs-dist/legacy/build/pdf.mjs";
export type Pdfjs = typeof import("pdfjs-dist/legacy/build/pdf.mjs");

let lib: Promise<Pdfjs> | null = null;

export function pdfjs(): Promise<Pdfjs> {
  if (!lib) {
    lib = import("pdfjs-dist/legacy/build/pdf.mjs").then((m) => {
      m.GlobalWorkerOptions.workerSrc = workerUrl;
      return m;
    });
    lib.catch(() => (lib = null));
  }
  return lib;
}

// Where a PDF's bytes come from: an artifact of a session, a file in one of the open session's folders, or a paper in
// the library.
export type PdfSource =
  | { kind: "artifact"; session: string; id: string }
  | { kind: "file"; root: number; path: string }
  | { kind: "library"; id: string };

export const sourceKey = (s: PdfSource) =>
  s.kind === "artifact" ? `a:${s.session}:${s.id}` : s.kind === "file" ? `f:${s.root}:${s.path}` : `l:${s.id}`;

function fromBase64(b64: string): Uint8Array {
  const bin = atob(b64);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}

async function bytes(s: PdfSource): Promise<Uint8Array> {
  const r =
    s.kind === "artifact"
      ? await invoke<{ data: string }>("artifacts", { action: "pdf", args: { session: s.session, id: s.id } })
      : s.kind === "file"
        ? await invoke<{ data: string }>("files", { action: "pdf", args: { root: s.root, path: s.path } })
        : await invoke<{ data: string }>("library", { action: "pdf", args: { id: s.id } });
  return fromBase64(r.data);
}

const base = () => new URL("pdfjs/", document.baseURI).href;

export async function openPdf(s: PdfSource): Promise<PDFDocumentProxy> {
  const [m, data] = await Promise.all([pdfjs(), bytes(s)]);
  return m.getDocument({
    data,
    cMapUrl: `${base()}cmaps/`,
    cMapPacked: true,
    standardFontDataUrl: `${base()}standard_fonts/`,
    wasmUrl: `${base()}wasm/`,
  }).promise;
}
