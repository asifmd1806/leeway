import { workspaceKey } from "@/lib/workspace";
// The Research workbench's Library (view "library", the app's own; store/library.ts): every paper the person or the
// agent added, one library for all projects. Papers pinned in this project come first, then the rest, newest first.
// A click opens the paper in a tab of its own; the pin pins it here; + adds one.
import { Pin, Plus, Search } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { Dialog } from "@/components/ui/dialog";
import { Empty } from "@/components/ui/misc";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { useApp } from "@/store/app";
import {
  addPaper,
  fileBase64,
  isPinned,
  lib,
  loadLibrary,
  paperLine,
  togglePin,
  useLib,
  type Paper,
  type PaperDetails,
} from "@/store/library";
import { openPaperTab } from "@/store/workbench";
import { AlphaXivLibrary } from "./AlphaXivLibrary";

export function LibraryView() {
  const papers = useLib((s) => s.papers);
  const error = useLib((s) => s.error);
  const project = useApp(workspaceKey);
  const [query, setQuery] = useState("");
  const [adding, setAdding] = useState(false);
  const [source, setSource] = useState<"local" | "alphaxiv">("local");

  useEffect(() => {
    void loadLibrary();
  }, [project, source]);

  const shown = useMemo(() => {
    const words = query.toLowerCase().split(/\s+/).filter(Boolean);
    const list = (papers || []).filter((p) => {
      if (!words.length) return true;
      const hay =
        `${p.title} ${p.authors.join(" ")} ${p.venue || ""} ${p.year || ""} ${p.arxiv || ""} ${p.doi || ""} ${p.key}`.toLowerCase();
      return words.every((w) => hay.includes(w));
    });
    return {
      pinned: list.filter((p) => isPinned(p, project || "")),
      rest: list.filter((p) => !isPinned(p, project || "")),
    };
  }, [papers, query, project]);

  const total = papers?.length ?? 0;
  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="flex shrink-0 items-center gap-1 border-b border-border px-3 pt-2">
        {(["local", "alphaxiv"] as const).map((v) => (
          <button
            type="button"
            key={v}
            aria-pressed={source === v}
            className={cn(
              "border-b-2 px-2.5 py-1.5 text-[12.5px] font-medium",
              source === v ? "border-text text-text" : "border-transparent text-text-3 hover:text-text",
            )}
            onClick={() => setSource(v)}
          >
            {v === "local" ? "My Library" : "alphaXiv"}
          </button>
        ))}
      </div>
      {source === "alphaxiv" ? (
        <AlphaXivLibrary />
      ) : (
        <>
          <div className="flex items-center gap-2 px-3 pb-2 pt-2">
            <label className="relative min-w-0 flex-1">
              <Search className="pointer-events-none absolute left-2.5 top-1/2 size-4 -translate-y-1/2 text-text-3" />
              <input
                type="search"
                aria-label="Search the library"
                className="field w-full pl-8"
                placeholder={total ? `Search ${total} ${total === 1 ? "paper" : "papers"}` : "Search papers"}
                value={query}
                spellCheck={false}
                onChange={(e) => setQuery(e.target.value)}
              />
            </label>
            <Tip label="Add a paper">
              <Button variant="outline" size="icon" aria-label="Add a paper" onClick={() => setAdding(true)}>
                <Plus />
              </Button>
            </Tip>
          </div>
          <div className="min-h-0 flex-1 overflow-y-auto px-3 pb-3">
            {error && !papers ? (
              <Empty>{error}</Empty>
            ) : !papers ? (
              <Empty>Loading…</Empty>
            ) : !total ? (
              <Empty>Papers you or the agent add show here.</Empty>
            ) : !shown.pinned.length && !shown.rest.length ? (
              <Empty>No paper matches.</Empty>
            ) : (
              <ul className="m-0 flex list-none flex-col p-0">
                {shown.pinned.map((p) => (
                  <Row key={p.id} p={p} pinned />
                ))}
                {!!shown.pinned.length && !!shown.rest.length && (
                  <li aria-hidden className="my-1.5 border-t border-border" />
                )}
                {shown.rest.map((p) => (
                  <Row key={p.id} p={p} pinned={false} />
                ))}
              </ul>
            )}
          </div>
        </>
      )}
      {adding && <AddPaperDialog onClose={() => setAdding(false)} />}
    </div>
  );
}

function Row({ p, pinned }: { p: Paper; pinned: boolean }) {
  const project = useApp(workspaceKey);
  return (
    <li className="group flex items-start gap-2 border-b border-border last:border-b-0">
      <button
        type="button"
        className="min-w-0 flex-1 rounded-sm px-1.5 py-2.5 text-left hover:bg-surface"
        onClick={() => openPaperTab(p.id)}
      >
        <span className="block text-[13.5px] font-medium leading-snug text-text [overflow-wrap:anywhere]">
          {p.title}
        </span>
        <span className="mt-0.5 block truncate text-[12px] text-text-3">{paperLine(p)}</span>
      </button>
      {project && (
        <Tip label={pinned ? "Unpin from this project" : "Pin in this project"} side="left">
          <Button
            variant="ghost"
            size="act"
            aria-label={pinned ? `Unpin ${p.title}` : `Pin ${p.title}`}
            aria-pressed={pinned}
            className={cn(
              "mt-2.5",
              pinned
                ? "text-text [&_svg]:fill-current"
                : "text-text-3 opacity-60 hover:opacity-100 group-hover:opacity-100",
            )}
            onClick={() => void togglePin(p)}
          >
            <Pin />
          </Button>
        </Tip>
      )}
    </li>
  );
}

// The details form shared by Add a paper and Edit details. Authors are written as a list: "Ada Lovelace, Alan Turing".
export function splitAuthors(s: string): string[] {
  return s
    .split(/\s*(?:;|,(?!\s*[A-Z]\.?(?:\s|,|$))|\band\b)\s*/)
    .map((a) => a.trim())
    .filter(Boolean);
}

export interface Form {
  title: string;
  authors: string;
  year: string;
  venue: string;
}

export const toDetails = (f: Form): PaperDetails => ({
  title: f.title.trim(),
  authors: splitAuthors(f.authors),
  year: /^\d{4}$/.test(f.year.trim()) ? Number(f.year.trim()) : null,
  venue: f.venue.trim(),
});

export function DetailsFields({ form, set }: { form: Form; set: (f: Form) => void }) {
  return (
    <>
      <label className="flex flex-col gap-1.5">
        <span className="font-semibold">Title</span>
        <input
          className="field"
          value={form.title}
          maxLength={500}
          onChange={(e) => set({ ...form, title: e.target.value })}
        />
      </label>
      <label className="flex flex-col gap-1.5">
        <span className="font-semibold">Authors</span>
        <input
          className="field"
          value={form.authors}
          placeholder="Ada Lovelace, Alan Turing"
          onChange={(e) => set({ ...form, authors: e.target.value })}
        />
      </label>
      <div className="grid grid-cols-2 gap-3">
        <label className="flex flex-col gap-1.5">
          <span className="font-semibold">Year</span>
          <input
            className="field"
            value={form.year}
            inputMode="numeric"
            maxLength={4}
            onChange={(e) => set({ ...form, year: e.target.value.replace(/\D/g, "") })}
          />
        </label>
        <label className="flex flex-col gap-1.5">
          <span className="font-semibold">Journal</span>
          <input className="field" value={form.venue} onChange={(e) => set({ ...form, venue: e.target.value })} />
        </label>
      </div>
    </>
  );
}

function AddPaperDialog({ onClose }: { onClose: () => void }) {
  const [ref, setRef] = useState("");
  const [found, setFound] = useState<PaperDetails | null>(null); // what the link looked up
  const [looking, setLooking] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [form, setForm] = useState<Form>({
    title: "",
    authors: "",
    year: "",
    venue: "",
  });
  const [pdf, setPdf] = useState<{ name: string; data: string } | null>(null);
  const [busy, setBusy] = useState(false);
  const refBox = useRef<HTMLInputElement>(null);
  const picker = useRef<HTMLInputElement>(null);

  const lookup = async () => {
    const r = ref.trim();
    if (!r || r === looking) return;
    setLooking(r);
    setNote("Looking it up…");
    try {
      const d = await lib<PaperDetails>("lookup", { ref: r });
      setFound(d);
      setForm({
        title: d.title,
        authors: d.authors.join(", "),
        year: d.year ? String(d.year) : "",
        venue: d.venue || "",
      });
      setNote(null);
    } catch (e) {
      setFound(null);
      setNote(String(e));
    }
  };

  const add = async () => {
    setBusy(true);
    const d = {
      ...toDetails(form),
      arxiv: found?.arxiv,
      doi: found?.doi,
      url: found?.url,
    };
    const p = await addPaper(d, pdf?.data || null);
    setBusy(false);
    if (p) onClose();
  };

  return (
    <Dialog
      open
      onClose={onClose}
      title="Add a paper"
      initialFocus={refBox}
      footer={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" disabled={!form.title.trim() || busy} onClick={() => void add()}>
            {busy ? "Adding…" : "Add"}
          </Button>
        </>
      }
    >
      <form
        className="flex flex-col gap-4"
        onSubmit={(e) => {
          e.preventDefault();
          if (document.activeElement === refBox.current) void lookup();
          else if (form.title.trim()) void add();
        }}
      >
        <label className="flex flex-col gap-1.5">
          <span className="font-semibold">arXiv link or DOI</span>
          <input
            ref={refBox}
            className="field"
            value={ref}
            spellCheck={false}
            autoComplete="off"
            onChange={(e) => {
              setRef(e.target.value);
              setLooking(null);
            }}
            onBlur={() => void lookup()}
          />
          {note && <span className="text-[12px] text-text-2">{note}</span>}
        </label>
        <DetailsFields form={form} set={setForm} />
        <div className="flex flex-col gap-1.5">
          <span className="font-semibold">PDF</span>
          <div className="flex items-center gap-3">
            <Button size="sm" onClick={() => picker.current?.click()}>
              Choose a PDF
            </Button>
            <span className="min-w-0 truncate text-[12.5px] text-text-3">
              {pdf ? pdf.name : found?.arxiv ? "Fetched from the link" : ""}
            </span>
          </div>
          <input
            ref={picker}
            type="file"
            accept="application/pdf,.pdf"
            className="hidden"
            onChange={async (e) => {
              const f = e.target.files?.[0];
              e.target.value = "";
              if (!f) return;
              setPdf({ name: f.name, data: await fileBase64(f) });
              if (!form.title.trim())
                setForm({
                  ...form,
                  title: f.name.replace(/\.pdf$/i, "").replace(/[_-]+/g, " "),
                });
            }}
          />
        </div>
        <button type="submit" hidden />
      </form>
    </Dialog>
  );
}
