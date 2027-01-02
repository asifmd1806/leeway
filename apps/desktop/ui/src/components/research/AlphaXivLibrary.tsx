// Browse the user's saved alphaXiv folders or look up a named paper, using the existing
// Research settings on the backend that owns this Library. No automatic account writes.
import { BookOpen, ExternalLink, LoaderCircle, Plus, RefreshCw, Search, X } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { Empty } from "@/components/ui/misc";
import { Tip } from "@/components/ui/tip";
import { openLink } from "@/lib/links";
import { workspaceKey, workspaceScope } from "@/lib/workspace";
import { openSettings, useApp } from "@/store/app";
import { lib, loadLibrary, useLib, type Paper } from "@/store/library";
import { toast } from "@/store/toast";
import { openPaperTab } from "@/store/workbench";

interface RemotePaper {
  id: string;
  title: string;
  url: string;
  arxiv?: string | null;
  year?: number | null;
}

interface Folder {
  id: string;
  name: string;
  paper_count: number;
  papers_truncated: boolean;
  papers: RemotePaper[];
}

const reason = (e: unknown) => (e instanceof Error ? e.message : String(e));
const isConnectionError = (s: string) => s.includes("Settings > Research");

function safePaperUrl(p: RemotePaper): string | null {
  // The backend emits a URL on this one known origin, from a validated paper ID.
  // Defense in depth: only the fixed alphaXiv paper route is navigable here.
  if (!/^(?:[A-Za-z0-9][A-Za-z0-9._-]{0,179}|[a-z.-]+\/\d{7})$/.test(p.id) || p.id.includes("..")) return null;
  return p.url === `https://www.alphaxiv.org/abs/${p.id}` ? p.url : null;
}

export function AlphaXivLibrary() {
  const scopeKey = useApp(workspaceKey);
  const worker = useApp((s) => s.worker);
  const local = useLib((s) => s.papers);
  const [folders, setFolders] = useState<Folder[] | null>(null);
  const [folder, setFolder] = useState("");
  const [error, setError] = useState("");
  const [loading, setLoading] = useState(false);
  const [query, setQuery] = useState("");
  const [search, setSearch] = useState<{
    query: string;
    papers: RemotePaper[] | null;
    error?: string;
  } | null>(null);
  const [importing, setImporting] = useState<string | null>(null);
  const [importError, setImportError] = useState<{
    id: string;
    message: string;
  } | null>(null);
  // Refreshes, searches, and imports can finish after the user changes workspace or
  // closes the panel. Ignore obsolete UI results rather than opening the wrong paper.
  const generation = useRef(0);
  const searchGeneration = useRef(0);
  const alive = useRef(true);
  const fetching = useRef(false);
  const adding = useRef(false);
  const seenScope = useRef({ scopeKey, worker });
  seenScope.current = { scopeKey, worker };

  const fetchFolders = useCallback(async () => {
    if (fetching.current) return;
    fetching.current = true;
    const current = ++generation.current;
    const context = { scopeKey, worker };
    setLoading(true);
    setFolders(null);
    setError("");
    try {
      const r = await lib<{ folders: Folder[] }>("alphaxiv_folders");
      if (
        !alive.current ||
        current !== generation.current ||
        context.scopeKey !== seenScope.current.scopeKey ||
        context.worker !== seenScope.current.worker
      )
        return;
      setFolders(r.folders);
      setFolder((old) =>
        r.folders.some((f) => f.id === old)
          ? old
          : (r.folders.find((f) => f.papers.length)?.id ?? r.folders[0]?.id ?? ""),
      );
    } catch (e) {
      if (alive.current && current === generation.current) setError(reason(e));
    } finally {
      if (alive.current && current === generation.current) {
        fetching.current = false;
        setLoading(false);
      }
    }
  }, [scopeKey, worker]);

  useEffect(() => {
    alive.current = true;
    fetching.current = false;
    adding.current = false;
    setImporting(null);
    setImportError(null);
    setSearch(null);
    setQuery("");
    setFolder("");
    setLoading(true);
    // React's development replay does not need two service requests. Start only
    // once this effect is still mounted at the end of the current tick.
    const mounted = ++generation.current;
    queueMicrotask(() => {
      if (alive.current && generation.current === mounted) void fetchFolders();
    });
    return () => {
      alive.current = false;
      ++generation.current;
      ++searchGeneration.current;
    };
  }, [fetchFolders]);

  const find = async (value = query) => {
    const q = value.trim();
    if (!q) return;
    const current = ++searchGeneration.current;
    const context = seenScope.current;
    const currentSearch = () =>
      alive.current &&
      current === searchGeneration.current &&
      context.scopeKey === seenScope.current.scopeKey &&
      context.worker === seenScope.current.worker;
    setSearch({ query: q, papers: null });
    setImportError(null);
    try {
      const r = await lib<{ papers: RemotePaper[] }>("alphaxiv_search", {
        query: q,
      });
      if (currentSearch()) setSearch({ query: q, papers: r.papers });
    } catch (e) {
      if (currentSearch()) setSearch({ query: q, papers: null, error: reason(e) });
    }
  };

  const importPaper = async (p: RemotePaper) => {
    if (!p.arxiv || adding.current) return;
    adding.current = true;
    const current = generation.current;
    const context = seenScope.current;
    const sameContext = () => {
      const active = useApp.getState();
      return context.scopeKey === workspaceKey(active) && context.worker === active.worker;
    };
    const stillHere = () => alive.current && current === generation.current && sameContext();
    setImporting(p.id);
    setImportError(null);
    try {
      const r = await lib<{ paper: Paper; added: boolean }>("alphaxiv_import", {
        id: p.arxiv,
        ...(workspaceScope(useApp.getState()) ?? {}),
      });
      // Refresh a same-context local list even if the remote source was closed
      // while the import was running. Never steal focus or open another tab then.
      if (!sameContext()) return;
      await loadLibrary();
      if (!stillHere()) return;
      toast(
        r.added
          ? r.paper.pdf
            ? "Added to the library."
            : "Added to the library. PDF unavailable."
          : "Already in the library.",
      );
      openPaperTab(r.paper.id);
    } catch (e) {
      if (stillHere()) setImportError({ id: p.id, message: reason(e) });
    } finally {
      if (stillHere()) {
        setImporting(null);
        adding.current = false;
      }
    }
  };

  const selected = folders?.find((f) => f.id === folder);
  const papers = search ? search.papers : selected?.papers;
  const issue = search?.error || (!search ? error : "");
  const waiting = search ? !search.papers && !search.error : loading;
  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <form
        className="flex items-center gap-2 px-3 pb-2 pt-2"
        onSubmit={(e) => {
          e.preventDefault();
          void find();
        }}
      >
        <label className="relative min-w-0 flex-1">
          <Search className="pointer-events-none absolute left-2.5 top-1/2 size-4 -translate-y-1/2 text-text-3" />
          <input
            className="field w-full pl-8"
            type="search"
            aria-label="Find a paper on alphaXiv"
            placeholder="Find a paper by title"
            maxLength={200}
            value={query}
            onChange={(e) => setQuery(e.target.value)}
          />
        </label>
        <Button type="submit" size="sm" disabled={!query.trim() || !!(search && waiting)}>
          Find
        </Button>
      </form>
      {!search ? (
        <div className="flex items-center gap-1.5 px-3 pb-2">
          <select
            aria-label="alphaXiv folder"
            className="field min-w-0 flex-1"
            value={folder}
            disabled={!folders?.length || loading}
            onChange={(e) => {
              setFolder(e.target.value);
              setImportError(null);
            }}
          >
            {!folders?.length && <option value="">Saved folders</option>}
            {folders?.map((f) => (
              <option key={f.id} value={f.id}>
                {f.name}
              </option>
            ))}
          </select>
          <Tip label="Refresh alphaXiv library">
            <Button
              variant="ghost"
              size="icon"
              aria-label="Refresh alphaXiv library"
              disabled={loading || importing !== null}
              onClick={() => void fetchFolders()}
            >
              <RefreshCw className={loading ? "animate-spin" : undefined} />
            </Button>
          </Tip>
        </div>
      ) : (
        <div className="flex min-w-0 items-center gap-1 px-3 pb-2">
          <span className="min-w-0 flex-1 truncate text-xs text-text-3" title={search.query}>
            Results for “{search.query}”
          </span>
          <Button
            variant="ghost"
            size="act"
            aria-label="Back to saved papers"
            onClick={() => {
              ++searchGeneration.current;
              setSearch(null);
              setQuery("");
              setImportError(null);
            }}
          >
            <X />
          </Button>
        </div>
      )}
      <div className="min-h-0 flex-1 overflow-y-auto px-3 pb-3">
        {waiting ? (
          <Empty>
            <LoaderCircle className="mx-auto mb-2 size-4 animate-spin" />
            {search ? "Finding papers…" : "Loading saved papers…"}
          </Empty>
        ) : issue ? (
          <div
            role="alert"
            className="flex flex-col items-start gap-2 rounded-md border border-border bg-surface/50 p-3 text-[13px]"
          >
            <span className="text-text-2">{issue}</span>
            <div className="flex flex-wrap gap-2">
              <Button size="sm" onClick={() => (search ? void find(search.query) : void fetchFolders())}>
                Retry
              </Button>
              {isConnectionError(issue) && (
                <Button variant="ghost" size="sm" onClick={() => void openSettings("wb:research")}>
                  Research settings
                </Button>
              )}
            </div>
          </div>
        ) : !papers?.length ? (
          <Empty>
            {search ? "No paper matches." : selected ? "No papers in this folder." : "No saved folders on alphaXiv."}
          </Empty>
        ) : (
          <>
            {!search && selected?.papers_truncated && (
              <div className="px-1.5 pb-1 text-xs text-text-3">
                Showing {papers.length} of {selected.paper_count} papers
              </div>
            )}
            <ul className="m-0 flex list-none flex-col p-0">
              {papers.map((p) => {
                const existing = p.arxiv && local?.some((d) => d.arxiv === p.arxiv);
                const link = safePaperUrl(p);
                return (
                  <li key={p.id} className="border-b border-border last:border-b-0">
                    <div className="flex items-start gap-1.5 py-2.5">
                      <div className="min-w-0 flex-1 px-1.5">
                        <span className="block text-[13.5px] font-medium leading-snug text-text [overflow-wrap:anywhere]">
                          {p.title}
                        </span>
                        <span className="mt-0.5 block truncate text-[12px] text-text-3">
                          {[p.year, p.arxiv ? `arXiv ${p.arxiv}` : "alphaXiv"].filter(Boolean).join(" · ")}
                        </span>
                      </div>
                      {p.arxiv && (
                        <Tip label={existing ? "Open in Library" : "Import into Library"}>
                          <Button
                            variant="ghost"
                            size="act"
                            disabled={importing !== null}
                            aria-label={`${existing ? "Open" : "Import"} ${p.title}`}
                            onClick={() => void importPaper(p)}
                          >
                            {importing === p.id ? (
                              <LoaderCircle className="animate-spin" />
                            ) : existing ? (
                              <BookOpen />
                            ) : (
                              <Plus />
                            )}
                          </Button>
                        </Tip>
                      )}
                      {link && (
                        <Tip label="Open on alphaXiv">
                          <Button
                            variant="ghost"
                            size="act"
                            aria-label={`Open ${p.title} on alphaXiv`}
                            onClick={() => void openLink(link)}
                          >
                            <ExternalLink />
                          </Button>
                        </Tip>
                      )}
                    </div>
                    {importError?.id === p.id && (
                      <p role="alert" className="px-1.5 pb-2 text-[12px] text-danger">
                        {importError.message}
                      </p>
                    )}
                  </li>
                );
              })}
            </ul>
          </>
        )}
      </div>
    </div>
  );
}
