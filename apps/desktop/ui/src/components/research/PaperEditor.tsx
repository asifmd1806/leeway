// The Research workbench's paper editor (store/paper.ts): a LaTeX file opened in a Research session. The bar's
// Source, Split and Preview, the build line and Build sit in a row under the file's header (PaperBar); the body is the source
// with the build's errors and warnings under it, and the built PDF beside it (PaperBody).
import { useEffect, useState } from "react";
import { PdfView } from "@/components/pdf/PdfView";
import { CodeEditor, type Completion } from "@/components/side/files/CodeEditor";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/cn";
import { edit, openFile, save, type Doc } from "@/store/files";
import {
  buildLine,
  buildPaper,
  citeAt,
  findExisting,
  loadCites,
  loadTectonic,
  modeOf,
  setMode,
  usePaper,
  type BuildIssue,
  type PaperMode,
} from "@/store/paper";

const MODES: [PaperMode, string][] = [
  ["source", "Source"],
  ["split", "Split"],
  ["preview", "Preview"],
];

// "Built 3 s ago · 1 warning", kept up to date.
function useNow(every = 5000) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const t = setInterval(() => setNow(Date.now()), every);
    return () => clearInterval(t);
  }, [every]);
  return now;
}

export function PaperBar({ doc }: { doc: Doc }) {
  const mode = usePaper((s) => s.mode[doc.key] || "split");
  const b = usePaper((s) => s.builds[doc.key]);
  const building = usePaper((s) => !!s.building[doc.key]);
  const error = usePaper((s) => s.errors[doc.key]);
  const tectonic = usePaper((s) => s.tectonic);
  const now = useNow();
  useEffect(() => void loadTectonic(), []);
  const line = building
    ? tectonic === false
      ? "Building (first build downloads Tectonic)…"
      : "Building…"
    : error
      ? "Couldn't build"
      : b
        ? buildLine(b, now)
        : null;
  const bad = !building && (!!error || (b && !b.ok));
  return (
    <>
      <div role="radiogroup" aria-label="Show" className="flex shrink-0 rounded-md border border-border p-[2px]">
        {MODES.map(([m, label]) => (
          <button
            type="button"
            key={m}
            role="radio"
            aria-checked={mode === m}
            className={cn(
              "rounded-[5px] px-2 py-[2px] text-[11.5px] font-medium",
              mode === m ? "bg-surface-2 text-text" : "text-text-3 hover:text-text",
            )}
            onClick={() => setMode(doc.key, m)}
          >
            {label}
          </button>
        ))}
      </div>
      <span
        className={cn("min-w-0 flex-1 truncate text-[11.5px]", bad ? "font-medium text-text" : "text-text-3")}
        title={line || undefined}
      >
        {line}
      </span>
      <Button
        size="sm"
        variant="outline"
        className="shrink-0"
        disabled={building}
        onClick={async () => {
          await save(doc.key);
          void buildPaper(doc.key, doc.root, doc.path);
        }}
      >
        Build
      </Button>
    </>
  );
}

// Saves, then builds when the PDF shows (Split or Preview).
export async function saveAndBuild(doc: Doc) {
  await save(doc.key);
  if (modeOf(doc.key) !== "source") void buildPaper(doc.key, doc.root, doc.path);
}

const dirOf = (p: string) => (p.includes("/") ? p.slice(0, p.lastIndexOf("/")) : "");

export function PaperBody({ doc }: { doc: Doc }) {
  const mode = usePaper((s) => s.mode[doc.key] || "split");
  const b = usePaper((s) => s.builds[doc.key]);
  const error = usePaper((s) => s.errors[doc.key]);
  const existing = usePaper((s) => s.existing[doc.key]);
  const cites = usePaper((s) => s.cites);
  const tectonic = usePaper((s) => s.tectonic);
  const [jump, setJump] = useState<{ line: number; n: number } | undefined>();
  const name = doc.path.split("/").pop() || doc.path;

  useEffect(() => {
    void loadCites(true);
    void findExisting(doc.key, doc.root, doc.path);
  }, [doc.key, doc.root, doc.path]);

  const complete = (text: string, caret: number): Completion | null => {
    const at = citeAt(text, caret);
    if (!at || !cites?.length) return null;
    const q = at.typed.toLowerCase();
    const items = cites
      .filter(
        (c) =>
          !q ||
          c.key.toLowerCase().includes(q) ||
          c.title.toLowerCase().includes(q) ||
          c.authors.toLowerCase().includes(q),
      )
      .slice(0, 8)
      .map((c) => ({
        value: c.key,
        label: c.key,
        detail: [c.title, [c.authors, c.year].filter(Boolean).join(" ")].filter(Boolean).join(" · "),
      }));
    return items.length ? { from: at.from, title: "From your library", items } : null;
  };

  // An issue in this file goes to its line; one in another file of the paper opens that file.
  const go = (i: BuildIssue) => {
    if (!i.file) return;
    const base = dirOf(b?.root || doc.path);
    const path = [base, i.file].filter(Boolean).join("/");
    if (path === doc.path) {
      if (i.line) setJump((j) => ({ line: i.line!, n: (j?.n || 0) + 1 }));
    } else void openFile(doc.root, path);
  };

  const pdf = b?.pdf || (b ? null : existing);
  const issues = b?.issues || [];
  const showSource = mode !== "preview";
  const showPdf = mode !== "source";

  return (
    <div className="@container h-full min-h-0">
      <div className="flex h-full min-h-0 flex-col @2xl:flex-row">
        {showSource && (
          <div className="flex min-h-0 min-w-0 flex-1 flex-col">
            <div className="min-h-0 flex-1">
              <CodeEditor
                path={doc.path}
                value={doc.draft}
                onChange={(v) => edit(doc.key, v)}
                onSave={() => void saveAndBuild(doc)}
                label={`Editing ${doc.path}`}
                complete={complete}
                jump={jump}
              />
            </div>
            {(issues.length > 0 || error) && (
              <div
                aria-label="Build problems"
                className="max-h-[30%] shrink-0 overflow-auto border-t border-border py-1 text-[12px]"
              >
                {error && <div className="px-3 py-1 text-text">{error}</div>}
                {issues.map((i, n) => (
                  <button
                    type="button"
                    key={n}
                    disabled={!i.file}
                    onClick={() => go(i)}
                    className="flex w-full items-baseline gap-2 px-3 py-[3px] text-left enabled:hover:bg-surface-2 disabled:cursor-default"
                  >
                    <span className={cn("shrink-0 font-semibold", i.kind === "error" ? "text-text" : "text-text-2")}>
                      {i.kind === "error" ? "Error" : "Warning"}
                    </span>
                    {i.line != null && (
                      <span className="shrink-0 text-text-3">
                        {i.file && i.file !== name ? `${i.file}, line ${i.line}` : `Line ${i.line}`}
                      </span>
                    )}
                    <span className="min-w-0 flex-1 truncate text-text-2">{i.message}</span>
                  </button>
                ))}
              </div>
            )}
          </div>
        )}
        {showPdf && (
          <div
            className={cn(
              "min-h-0 min-w-0 flex-1",
              showSource && "border-t border-border @2xl:border-t-0 @2xl:border-l",
            )}
          >
            {pdf ? (
              <PdfView
                key={`${pdf}:${b?.at || 0}`}
                source={{ kind: "file", root: doc.root, path: pdf }}
                title={pdf.split("/").pop() || pdf}
              />
            ) : (
              <p className="m-0 p-4 text-[12.5px] text-text-3">
                {b && !b.ok
                  ? "The last build failed, so there's no PDF to show. Its errors are under the source."
                  : tectonic === false
                    ? "Build to see the PDF. The first build downloads Tectonic and the TeX files the paper needs, so it takes a minute or two."
                    : "Build to see the PDF."}
              </p>
            )}
          </div>
        )}
      </div>
    </div>
  );
}
