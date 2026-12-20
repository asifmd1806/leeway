// The PDF viewer: every PDF the app shows (an artifact, a file in the session's folders, later a paper in the
// Library and a paper's built preview) opens here, drawn by PDF.js, so it looks the same on every system, Linux
// included. Pages draw as they scroll into view. Text can be selected, copied, quoted into the chat or searched.
import {
  ChevronDown,
  ChevronUp,
  Copy,
  Highlighter,
  MessageSquareQuote,
  Minus,
  NotebookPen,
  PanelLeft,
  Plus,
  Search,
  StickyNote,
  Trash2,
  X,
} from "lucide-react";
import { memo, useCallback, useEffect, useMemo, useRef, useState, type RefObject } from "react";
import { Button } from "@/components/ui/button";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { copyText } from "@/lib/format";
import { openPdf, pdfjs, sourceKey, type PdfSource, type PDFDocumentProxy } from "@/lib/pdf";
import { fillInput, useApp } from "@/store/app";
import { toast } from "@/store/toast";

// The page's size at scale 1, in CSS pixels.
interface Size {
  w: number;
  h: number;
}

const ZOOMS = [0.5, 0.75, 1, 1.25, 1.5, 2, 3];
const GAP = 12; // between pages
const PAD = 16; // around them

// The PDF's pages' text, for search, read once per document.
type Texts = (string | null)[];

// A paper's notes and highlights (a Library paper's; store/library.ts), when the PDF has them.
export interface PdfNote {
  id: string;
  page: number;
  quote?: string;
  text?: string;
  created: number;
}
export interface PdfNotes {
  list: PdfNote[];
  add: (page: number, quote: string, text: string) => void;
  edit: (id: string, text: string) => void;
  remove: (id: string) => void;
}

const squash = (t: string) => t.replace(/\s+/g, " ").trim().toLowerCase();

// `onFail`, when given, takes over when the PDF can't be opened (the artifact viewer then offers the computer's own app).
export function PdfView({
  source,
  title,
  onFail,
  notes,
}: {
  source: PdfSource;
  title: string;
  onFail?: () => void;
  notes?: PdfNotes;
}) {
  const key = sourceKey(source);
  const [doc, setDoc] = useState<PDFDocumentProxy | null>(null);
  const [sizes, setSizes] = useState<Size[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [zoom, setZoom] = useState<number | "fit">("fit");
  const [width, setWidth] = useState(0);
  const [page, setPage] = useState(1);
  const [thumbs, setThumbs] = useState(false);
  const [showNotes, setShowNotes] = useState(false);
  const [finding, setFinding] = useState(false);
  const [query, setQuery] = useState("");
  const [hits, setHits] = useState<number[]>([]); // the pages with a match, a page once per match
  const [hit, setHit] = useState(0);
  const texts = useRef<Texts>([]);
  const scroller = useRef<HTMLDivElement>(null);
  const findBox = useRef<HTMLInputElement>(null);

  // Open the document, and every page's size, so the whole scroll is laid out before any page is drawn.
  useEffect(() => {
    let live = true;
    let opened: PDFDocumentProxy | null = null;
    setDoc(null);
    setSizes(null);
    setError(null);
    setPage(1);
    openPdf(source)
      .then(async (d) => {
        opened = d;
        if (!live) return void d.loadingTask.destroy();
        const out: Size[] = [];
        for (let i = 1; i <= d.numPages; i++) {
          const p = await d.getPage(i);
          const v = p.getViewport({ scale: 1 });
          out.push({ w: v.width, h: v.height });
          if (!live) return;
        }
        texts.current = new Array(d.numPages).fill(null);
        setDoc(d);
        setSizes(out);
      })
      .catch((e) => {
        if (!live) return;
        if (onFail) onFail();
        else setError(String(e?.message || e));
      });
    return () => {
      live = false;
      void opened?.loadingTask.destroy();
    };
  }, [key]);

  // Fit width follows the panel's width.
  useEffect(() => {
    const el = scroller.current;
    if (!el || typeof ResizeObserver !== "function") return;
    const ro = new ResizeObserver(() => setWidth(el.clientWidth));
    ro.observe(el);
    setWidth(el.clientWidth);
    return () => ro.disconnect();
  }, [doc]);

  const widest = useMemo(() => Math.max(1, ...(sizes || []).map((s) => s.w)), [sizes]);
  const scale = zoom === "fit" ? Math.max(0.2, Math.min(4, (width - PAD * 2) / widest)) : zoom;

  // The page whose top is nearest above the middle of the view is the current one.
  const onScroll = useCallback(() => {
    const el = scroller.current;
    if (!el || !sizes) return;
    const mid = el.scrollTop + el.clientHeight / 3;
    let y = PAD;
    for (let i = 0; i < sizes.length; i++) {
      const h = sizes[i].h * scale;
      if (mid < y + h + GAP) return setPage(i + 1);
      y += h + GAP;
    }
    setPage(sizes.length);
  }, [sizes, scale]);

  const goTo = useCallback(
    (n: number) => {
      const el = scroller.current;
      if (!el || !sizes) return;
      const p = Math.max(1, Math.min(sizes.length, n));
      let y = PAD;
      for (let i = 0; i < p - 1; i++) y += sizes[i].h * scale + GAP;
      el.scrollTo({ top: y - PAD / 2 });
      setPage(p);
    },
    [sizes, scale],
  );

  // Keep the same page in view when the zoom changes.
  const keep = useRef(page);
  keep.current = page;
  useEffect(() => {
    goTo(keep.current);
  }, [scale]);

  const step = (dir: 1 | -1) => {
    const now = zoom === "fit" ? scale : zoom;
    const next = dir > 0 ? ZOOMS.find((z) => z > now + 0.01) : [...ZOOMS].reverse().find((z) => z < now - 0.01);
    if (next) setZoom(next);
  };

  // Search: each page's text is read once, then every match counts.
  useEffect(() => {
    const q = query.trim().toLowerCase();
    if (!doc || !q) {
      setHits([]);
      setHit(0);
      return;
    }
    let live = true;
    const t = setTimeout(async () => {
      const found: number[] = [];
      for (let i = 0; i < doc.numPages; i++) {
        let text = texts.current[i];
        if (text == null) {
          const c = await (await doc.getPage(i + 1)).getTextContent();
          text = c.items.map((it) => ("str" in it ? it.str + (it.hasEOL ? "\n" : "") : "")).join("");
          texts.current[i] = text;
        }
        if (!live) return;
        const low = text.toLowerCase();
        for (let at = low.indexOf(q); at >= 0; at = low.indexOf(q, at + q.length)) found.push(i + 1);
      }
      if (!live) return;
      setHits(found);
      setHit(0);
      if (found.length) goTo(found[0]);
    }, 200);
    return () => {
      live = false;
      clearTimeout(t);
    };
  }, [query, doc]);

  const moveHit = (dir: 1 | -1) => {
    if (!hits.length) return;
    const n = (hit + dir + hits.length) % hits.length;
    setHit(n);
    goTo(hits[n]);
  };

  const onKey = (e: React.KeyboardEvent) => {
    const mod = e.metaKey || e.ctrlKey;
    if (mod && e.key.toLowerCase() === "f") {
      e.preventDefault();
      setFinding(true);
      requestAnimationFrame(() => findBox.current?.select());
    } else if (mod && (e.key === "=" || e.key === "+")) {
      e.preventDefault();
      step(1);
    } else if (mod && e.key === "-") {
      e.preventDefault();
      step(-1);
    } else if (mod && e.key === "0") {
      e.preventDefault();
      setZoom("fit");
    }
  };

  const total = sizes?.length || 0;
  // The quotes highlighted on each page.
  const marks = useMemo(() => {
    const out: Record<number, string[]> = {};
    for (const n of notes?.list || []) if (n.page > 0 && n.quote) (out[n.page] ||= []).push(n.quote);
    return out;
  }, [notes?.list]);
  return (
    <div className="flex h-full min-h-0 flex-col" onKeyDown={onKey}>
      <div className="@container/bar flex min-h-[38px] items-center gap-1 border-b border-border px-2 py-1 text-[12.5px]">
        <Tip label={thumbs ? "Hide pages" : "Show pages"}>
          <Button
            variant="ghost"
            size="icon"
            aria-label={thumbs ? "Hide pages" : "Show pages"}
            aria-pressed={thumbs}
            disabled={!doc}
            onClick={() => setThumbs(!thumbs)}
          >
            <PanelLeft />
          </Button>
        </Tip>
        <PageBox page={page} total={total} onGo={goTo} />
        <span className="flex-1" />
        <Tip label="Zoom out">
          <Button
            variant="ghost"
            size="icon"
            className="hidden @[400px]/bar:inline-flex"
            aria-label="Zoom out"
            disabled={!doc}
            onClick={() => step(-1)}
          >
            <Minus />
          </Button>
        </Tip>
        <select
          aria-label="Zoom"
          className="field h-7 w-[106px] shrink-0 py-0 text-[12.5px] text-text"
          value={zoom === "fit" ? "fit" : String(zoom)}
          disabled={!doc}
          onChange={(e) => setZoom(e.target.value === "fit" ? "fit" : Number(e.target.value))}
        >
          <option value="fit">Fit width</option>
          {ZOOMS.map((z) => (
            <option key={z} value={String(z)}>
              {Math.round(z * 100)}%
            </option>
          ))}
          {zoom !== "fit" && !ZOOMS.includes(zoom) && <option value={String(zoom)}>{Math.round(zoom * 100)}%</option>}
        </select>
        <Tip label="Zoom in">
          <Button
            variant="ghost"
            size="icon"
            className="hidden @[400px]/bar:inline-flex"
            aria-label="Zoom in"
            disabled={!doc}
            onClick={() => step(1)}
          >
            <Plus />
          </Button>
        </Tip>
        {notes && (
          <Tip label={showNotes ? "Hide notes" : "Notes"}>
            <Button
              variant="ghost"
              size="icon"
              aria-label={showNotes ? "Hide notes" : "Show notes"}
              aria-pressed={showNotes}
              onClick={() => setShowNotes(!showNotes)}
            >
              <StickyNote />
              {!!notes.list.length && <span className="text-[11.5px] tabular-nums">{notes.list.length}</span>}
            </Button>
          </Tip>
        )}
        <Tip label="Find in the PDF">
          <Button
            variant="ghost"
            size="icon"
            aria-label="Find in the PDF"
            aria-pressed={finding}
            disabled={!doc}
            onClick={() => {
              setFinding(!finding);
              if (!finding) requestAnimationFrame(() => findBox.current?.focus());
              else setQuery("");
            }}
          >
            <Search />
          </Button>
        </Tip>
      </div>
      {finding && (
        <div className="flex items-center gap-1 border-b border-border px-2 py-1 text-[12.5px]">
          <input
            ref={findBox}
            type="search"
            aria-label="Find in the PDF"
            className="field min-w-0 flex-1 py-[4px] text-[12.5px] text-text"
            value={query}
            spellCheck={false}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                e.preventDefault();
                moveHit(e.shiftKey ? -1 : 1);
              } else if (e.key === "Escape") {
                e.stopPropagation();
                setQuery("");
                setFinding(false);
              }
            }}
          />
          <span className="w-[70px] shrink-0 text-center text-text-3" aria-live="polite">
            {query.trim() ? (hits.length ? `${hit + 1} of ${hits.length}` : "No matches") : ""}
          </span>
          <Button
            variant="ghost"
            size="icon"
            aria-label="Previous match"
            disabled={!hits.length}
            onClick={() => moveHit(-1)}
          >
            <ChevronUp />
          </Button>
          <Button
            variant="ghost"
            size="icon"
            aria-label="Next match"
            disabled={!hits.length}
            onClick={() => moveHit(1)}
          >
            <ChevronDown />
          </Button>
          <Button
            variant="ghost"
            size="icon"
            aria-label="Close find"
            onClick={() => {
              setQuery("");
              setFinding(false);
            }}
          >
            <X />
          </Button>
        </div>
      )}
      <div className="flex min-h-0 flex-1">
        {thumbs && doc && sizes && <Thumbs doc={doc} sizes={sizes} page={page} onGo={goTo} />}
        <div
          ref={scroller}
          tabIndex={-1}
          onScroll={onScroll}
          className="relative min-w-0 flex-1 overflow-auto bg-surface outline-none"
          data-pdf-scroller=""
        >
          {error ? (
            <p className="m-0 px-5 py-4 text-[13px] text-text-2">This PDF couldn't be opened: {error}</p>
          ) : !doc || !sizes ? (
            <p className="m-0 px-5 py-4 text-[13px] text-text-3">Loading…</p>
          ) : (
            <div
              className="flex flex-col items-center"
              style={{ padding: PAD, gap: GAP, minWidth: widest * scale + PAD * 2 }}
            >
              {sizes.map((s, i) => (
                <Page
                  key={i}
                  doc={doc}
                  n={i + 1}
                  size={s}
                  scale={scale}
                  root={scroller}
                  query={query.trim()}
                  marks={marks[i + 1]}
                />
              ))}
            </div>
          )}
          {doc && <Selection scroller={scroller} title={title} notes={notes} />}
        </div>
        {notes && showNotes && <NotesList notes={notes} onGo={goTo} />}
      </div>
    </div>
  );
}

function PageBox({ page, total, onGo }: { page: number; total: number; onGo: (n: number) => void }) {
  const [text, setText] = useState(String(page));
  useEffect(() => setText(String(page)), [page]);
  return (
    <span className="flex shrink-0 items-center gap-1.5 whitespace-nowrap text-text-2">
      <input
        aria-label="Page"
        inputMode="numeric"
        className="field h-7 w-[46px] px-1.5 py-0 text-center text-[12.5px] text-text"
        value={text}
        disabled={!total}
        onChange={(e) => setText(e.target.value.replace(/\D/g, ""))}
        onKeyDown={(e) => {
          if (e.key === "Enter") onGo(Number(text) || 1);
        }}
        onBlur={() => setText(String(page))}
      />
      <span>/ {total || "–"}</span>
    </span>
  );
}

// One page: a box of the page's size at once, drawn (canvas, then selectable text over it) once it comes near the
// view, and again when the zoom changes.
const Page = memo(function Page({
  doc,
  n,
  size,
  scale,
  root,
  query,
  marks,
}: {
  doc: PDFDocumentProxy;
  n: number;
  size: Size;
  scale: number;
  root: RefObject<HTMLDivElement | null>;
  query: string;
  marks?: string[];
}) {
  const box = useRef<HTMLDivElement>(null);
  const canvas = useRef<HTMLCanvasElement>(null);
  const textBox = useRef<HTMLDivElement>(null);
  const [near, setNear] = useState(false);
  const [drawn, setDrawn] = useState(0); // bumps each time the text layer is laid out

  useEffect(() => {
    const el = box.current;
    if (!el) return;
    if (typeof IntersectionObserver !== "function") return setNear(true);
    const io = new IntersectionObserver((es) => setNear(es.some((e) => e.isIntersecting)), {
      root: root.current,
      rootMargin: "800px 0px",
    });
    io.observe(el);
    return () => io.disconnect();
  }, [root]);

  useEffect(() => {
    if (!near) return;
    let live = true;
    let task: { cancel: () => void; promise: Promise<void> } | null = null;
    let layer: { cancel: () => void } | null = null;
    void (async () => {
      const m = await pdfjs();
      const p = await doc.getPage(n);
      if (!live || !canvas.current || !textBox.current) return;
      const v = p.getViewport({ scale });
      const ratio = window.devicePixelRatio || 1;
      const c = canvas.current;
      c.width = Math.floor(v.width * ratio);
      c.height = Math.floor(v.height * ratio);
      c.style.width = `${Math.floor(v.width)}px`;
      c.style.height = `${Math.floor(v.height)}px`;
      task = p.render({ canvas: c, viewport: v, transform: ratio !== 1 ? [ratio, 0, 0, ratio, 0, 0] : undefined });
      try {
        await task.promise;
      } catch {
        return; // cancelled by a newer zoom
      }
      if (!live) return;
      const t = textBox.current;
      t.replaceChildren();
      t.style.setProperty("--total-scale-factor", String(scale));
      const tl = new m.TextLayer({ textContentSource: p.streamTextContent(), container: t, viewport: v });
      layer = tl;
      await tl.render().catch(() => undefined);
      if (live) setDrawn((d) => d + 1);
    })();
    return () => {
      live = false;
      task?.cancel();
      layer?.cancel();
    };
  }, [near, scale, doc, n]);

  // Mark the search words: each match inside a text piece gets a <mark>, so only the words are highlighted, not the
  // whole line the piece is. A piece goes back to its plain text when the search changes.
  useEffect(() => {
    const t = textBox.current;
    if (!t) return;
    const q = query.toLowerCase();
    for (const s of t.querySelectorAll<HTMLElement>("span")) {
      if (s.querySelector("span")) continue;
      const text = s.dataset.text ?? s.textContent ?? "";
      const low = text.toLowerCase();
      if (!q || !low.includes(q)) {
        if (s.dataset.text != null) {
          s.textContent = text;
          delete s.dataset.text;
        }
        continue;
      }
      s.dataset.text = text;
      const parts: Node[] = [];
      let at = 0;
      for (let i = low.indexOf(q); i >= 0; i = low.indexOf(q, i + q.length)) {
        if (i > at) parts.push(document.createTextNode(text.slice(at, i)));
        const m = document.createElement("mark");
        m.className = "pdf-hit";
        m.textContent = text.slice(i, i + q.length);
        parts.push(m);
        at = i + q.length;
      }
      if (at < text.length) parts.push(document.createTextNode(text.slice(at)));
      s.replaceChildren(...parts);
    }
  }, [query, drawn]);

  // Mark the text pieces a highlight or note was made on: the page's text is joined, the quote found in it, and
  // every piece that overlaps it marked.
  useEffect(() => {
    const t = textBox.current;
    if (!t) return;
    const spans = [...t.querySelectorAll<HTMLElement>("span")].filter((s) => !s.querySelector("span"));
    for (const s of spans) s.classList.remove("pdf-mark");
    if (!marks?.length) return;
    let joined = "";
    const at: { s: HTMLElement; from: number; to: number }[] = [];
    for (const s of spans) {
      const piece = squash(s.textContent || "");
      if (!piece) continue;
      if (joined) joined += " ";
      at.push({ s, from: joined.length, to: joined.length + piece.length });
      joined += piece;
    }
    for (const m of marks) {
      const q = squash(m);
      if (!q) continue;
      const i = joined.indexOf(q);
      if (i < 0) continue;
      for (const a of at) if (a.to > i && a.from < i + q.length) a.s.classList.add("pdf-mark");
    }
  }, [marks, drawn]);

  return (
    <div
      ref={box}
      data-page={n}
      className="relative shrink-0 bg-white shadow-[0_0_0_1px_var(--border),0_1px_3px_var(--backdrop)]"
      style={{ width: Math.floor(size.w * scale), height: Math.floor(size.h * scale) }}
    >
      <canvas ref={canvas} className="absolute left-0 top-0" aria-label={`Page ${n}`} />
      <div ref={textBox} className="textLayer" />
    </div>
  );
});

// The pages down the left, small, to jump between.
function Thumbs({
  doc,
  sizes,
  page,
  onGo,
}: {
  doc: PDFDocumentProxy;
  sizes: Size[];
  page: number;
  onGo: (n: number) => void;
}) {
  const list = useRef<HTMLDivElement>(null);
  useEffect(() => {
    list.current?.querySelector<HTMLElement>(`[data-thumb="${page}"]`)?.scrollIntoView({ block: "nearest" });
  }, [page]);
  return (
    <nav
      ref={list}
      aria-label="Pages"
      className="flex w-[124px] shrink-0 flex-col items-center gap-3 overflow-y-auto border-r border-border bg-side px-3 py-3"
    >
      {sizes.map((s, i) => (
        <button
          key={i}
          type="button"
          data-thumb={i + 1}
          aria-current={page === i + 1 ? "page" : undefined}
          aria-label={`Page ${i + 1}`}
          onClick={() => onGo(i + 1)}
          className="flex flex-col items-center gap-1 text-[11px] text-text-3"
        >
          <Thumb doc={doc} n={i + 1} size={s} on={page === i + 1} root={list} />
          <span className={cn(page === i + 1 && "font-semibold text-text")}>{i + 1}</span>
        </button>
      ))}
    </nav>
  );
}

function Thumb({
  doc,
  n,
  size,
  on,
  root,
}: {
  doc: PDFDocumentProxy;
  n: number;
  size: Size;
  on: boolean;
  root: RefObject<HTMLDivElement | null>;
}) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const [near, setNear] = useState(false);
  const scale = 96 / size.w;
  useEffect(() => {
    const el = canvas.current;
    if (!el) return;
    if (typeof IntersectionObserver !== "function") return setNear(true);
    const io = new IntersectionObserver((es) => es.some((e) => e.isIntersecting) && setNear(true), {
      root: root.current,
      rootMargin: "400px 0px",
    });
    io.observe(el);
    return () => io.disconnect();
  }, [root]);
  useEffect(() => {
    if (!near) return;
    let live = true;
    let task: { cancel: () => void } | null = null;
    void doc.getPage(n).then((p) => {
      if (!live || !canvas.current) return;
      const v = p.getViewport({ scale });
      const ratio = window.devicePixelRatio || 1;
      canvas.current.width = Math.floor(v.width * ratio);
      canvas.current.height = Math.floor(v.height * ratio);
      const t = p.render({
        canvas: canvas.current,
        viewport: v,
        transform: ratio !== 1 ? [ratio, 0, 0, ratio, 0, 0] : undefined,
      });
      task = t;
      t.promise.catch(() => undefined);
    });
    return () => {
      live = false;
      task?.cancel();
    };
  }, [near, doc, n, scale]);
  return (
    <canvas
      ref={canvas}
      className={cn("block bg-white shadow-[0_0_0_1px_var(--border)]", on && "shadow-[0_0_0_2px_var(--text)]")}
      style={{ width: 96, height: Math.round(size.h * scale) }}
    />
  );
}

// Text selected on a page: a small bar over it to quote it into the chat or copy it.
function Selection({
  scroller,
  title,
  notes,
}: {
  scroller: RefObject<HTMLDivElement | null>;
  title: string;
  notes?: PdfNotes;
}) {
  const [sel, setSel] = useState<{ text: string; page: number; x: number; y: number } | null>(null);
  const [writing, setWriting] = useState<{ text: string; page: number; x: number; y: number } | null>(null);
  const chat = useApp((s) => !!s.worker);
  useEffect(() => {
    const el = scroller.current;
    if (!el) return;
    const read = () => {
      const s = window.getSelection();
      const text = s?.toString().replace(/\s+/g, " ").trim() || "";
      if (!s || !text || s.rangeCount === 0) return setSel(null);
      const range = s.getRangeAt(0);
      const start = (
        range.startContainer instanceof Element ? range.startContainer : range.startContainer.parentElement
      )?.closest<HTMLElement>("[data-page]");
      if (!start || !el.contains(start)) return setSel(null);
      const r = range.getBoundingClientRect();
      const o = el.getBoundingClientRect();
      setSel({
        text,
        page: Number(start.dataset.page),
        x: r.left - o.left + el.scrollLeft + r.width / 2,
        y: r.top - o.top + el.scrollTop,
      });
    };
    const up = () => setTimeout(read, 0);
    el.addEventListener("mouseup", up);
    el.addEventListener("keyup", up);
    const clear = () => {
      if (!window.getSelection()?.toString()) setSel(null);
    };
    document.addEventListener("selectionchange", clear);
    return () => {
      el.removeEventListener("mouseup", up);
      el.removeEventListener("keyup", up);
      document.removeEventListener("selectionchange", clear);
    };
  }, [scroller]);
  if (writing && notes)
    return (
      <NoteBox
        x={writing.x}
        y={writing.y}
        onCancel={() => setWriting(null)}
        onSave={(text) => {
          notes.add(writing.page, writing.text, text);
          setWriting(null);
        }}
      />
    );
  if (!sel) return null;
  const quote = () => {
    const lines = sel.text
      .split("\n")
      .map((l) => `> ${l}`)
      .join("\n");
    fillInput(`${lines}\n\n(${title}, page ${sel.page})\n\n`);
    window.getSelection()?.removeAllRanges();
    setSel(null);
  };
  return (
    <div
      role="toolbar"
      aria-label="Selected text"
      className="absolute z-10 flex -translate-x-1/2 -translate-y-[calc(100%+6px)] items-center gap-0.5 rounded-md border border-border-strong bg-bg p-0.5 shadow-pop"
      style={{ left: sel.x, top: sel.y }}
      onMouseDown={(e) => e.preventDefault()}
    >
      {notes && (
        <>
          <Button
            variant="ghost"
            size="sm"
            onClick={() => {
              notes.add(sel.page, sel.text, "");
              window.getSelection()?.removeAllRanges();
              setSel(null);
            }}
          >
            <Highlighter />
            Highlight
          </Button>
          <Button
            variant="ghost"
            size="sm"
            onClick={() => {
              setWriting(sel);
              window.getSelection()?.removeAllRanges();
              setSel(null);
            }}
          >
            <NotebookPen />
            Add note
          </Button>
        </>
      )}
      {chat && (
        <Button variant="ghost" size="sm" onClick={quote}>
          <MessageSquareQuote />
          Ask in chat
        </Button>
      )}
      <Button
        variant="ghost"
        size="sm"
        onClick={() => {
          void copyText(sel.text).then(() => toast("Copied."));
          setSel(null);
        }}
      >
        <Copy />
        Copy
      </Button>
    </div>
  );
}

// The box a note is written in, over the text it is made on.
function NoteBox({
  x,
  y,
  onSave,
  onCancel,
}: {
  x: number;
  y: number;
  onSave: (text: string) => void;
  onCancel: () => void;
}) {
  const [text, setText] = useState("");
  return (
    <div
      role="dialog"
      aria-label="Add a note"
      className="absolute z-10 flex w-[280px] -translate-x-1/2 -translate-y-[calc(100%+6px)] flex-col gap-2 rounded-md border border-border-strong bg-bg p-2 shadow-pop"
      style={{ left: x, top: y }}
    >
      <textarea
        autoFocus
        aria-label="Note"
        className="field min-h-[72px] resize-y text-[13px]"
        value={text}
        onChange={(e) => setText(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            e.stopPropagation();
            onCancel();
          } else if (e.key === "Enter" && (e.metaKey || e.ctrlKey) && text.trim()) onSave(text);
        }}
      />
      <div className="flex justify-end gap-1.5">
        <Button size="sm" onClick={onCancel}>
          Cancel
        </Button>
        <Button size="sm" variant="primary" disabled={!text.trim()} onClick={() => onSave(text)}>
          Save
        </Button>
      </div>
    </div>
  );
}

// The paper's notes and highlights down the right, by page; a click goes to the page.
function NotesList({ notes, onGo }: { notes: PdfNotes; onGo: (page: number) => void }) {
  const [draft, setDraft] = useState("");
  const [editing, setEditing] = useState<{ id: string; text: string } | null>(null);
  const list = [...notes.list].sort((a, b) => a.page - b.page || a.created - b.created);
  return (
    <aside aria-label="Notes" className="flex w-[260px] shrink-0 flex-col border-l border-border bg-side">
      <div className="min-h-0 flex-1 overflow-y-auto px-3 py-3">
        {!list.length ? (
          <p className="m-0 text-[12.5px] text-text-3">Select text on a page to highlight it or add a note.</p>
        ) : (
          <ul className="m-0 flex list-none flex-col gap-3 p-0">
            {list.map((n) => (
              <li key={n.id} className="group flex flex-col gap-1">
                <div className="flex items-center gap-2 text-[11.5px] text-text-3">
                  {n.page > 0 ? (
                    <button
                      type="button"
                      className="font-medium text-text-2 underline-offset-2 hover:underline"
                      onClick={() => onGo(n.page)}
                    >
                      Page {n.page}
                    </button>
                  ) : (
                    <span className="font-medium text-text-2">On the paper</span>
                  )}
                  <span>{new Date(n.created * 1000).toLocaleDateString([], { month: "short", day: "numeric" })}</span>
                  <span className="flex-1" />
                  <Button
                    variant="ghost"
                    size="act"
                    aria-label="Remove this note"
                    className="opacity-0 focus-visible:opacity-100 group-hover:opacity-100"
                    onClick={() => notes.remove(n.id)}
                  >
                    <Trash2 />
                  </Button>
                </div>
                {n.quote && (
                  <blockquote className="m-0 line-clamp-4 border-l-2 border-[rgba(255,196,0,.8)] pl-2 text-[12.5px] text-text-2">
                    {n.quote}
                  </blockquote>
                )}
                {editing?.id === n.id ? (
                  <textarea
                    autoFocus
                    aria-label="Note"
                    className="field min-h-[60px] resize-y text-[12.5px]"
                    value={editing.text}
                    onChange={(e) => setEditing({ id: n.id, text: e.target.value })}
                    onBlur={() => {
                      if (editing.text.trim() !== (n.text || "")) notes.edit(n.id, editing.text);
                      setEditing(null);
                    }}
                    onKeyDown={(e) => e.key === "Escape" && setEditing(null)}
                  />
                ) : (
                  <button
                    type="button"
                    className="whitespace-pre-wrap text-left text-[13px] text-text [overflow-wrap:anywhere]"
                    onClick={() => setEditing({ id: n.id, text: n.text || "" })}
                  >
                    {n.text || <span className="text-text-3">Add a note</span>}
                  </button>
                )}
              </li>
            ))}
          </ul>
        )}
      </div>
      <form
        className="border-t border-border p-2"
        onSubmit={(e) => {
          e.preventDefault();
          if (!draft.trim()) return;
          notes.add(0, "", draft);
          setDraft("");
        }}
      >
        <textarea
          aria-label="A note on the paper"
          placeholder="A note on the paper"
          className="field min-h-[56px] w-full resize-y text-[12.5px]"
          value={draft}
          onChange={(e) => setDraft(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) e.currentTarget.form?.requestSubmit();
          }}
        />
      </form>
    </aside>
  );
}
