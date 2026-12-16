// A bot's Memory tab: its own memory folder (the bot project's, never shared with other bots), MEMORY.md first, beside
// the open file shown as Markdown, with Edit to correct it by hand. The bot keeps and removes notes from its chat.
// `compact` is the side panel's Memory view in the bot's chat: the files in a pick list over the open one.

import { FileText, Pencil } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { Button } from "@/components/ui/button";
import { Select } from "@/components/ui/select";
import { cn } from "@/lib/cn";
import { bytes } from "@/lib/format";
import { Markdown } from "@/lib/markdown";
import type { Bot } from "@/lib/types";
import { projectPage, type ProjectMemory } from "@/store/projectPage";
import { toast } from "@/store/toast";

export function BotMemory({ b, compact }: { b: Bot; compact?: boolean }) {
  const [mem, setMem] = useState<ProjectMemory | null>(null);
  const [error, setError] = useState("");
  const [path, setPath] = useState<string | null>(null);
  const [text, setText] = useState<string | null>(null);
  const [draft, setDraft] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);

  const load = useCallback(
    () =>
      projectPage<ProjectMemory>(b.id, "memory")
        .then((m) => (setMem(m), setError("")))
        .catch((e) => setError(String(e))),
    [b.id],
  );
  useEffect(() => {
    setMem(null);
    setPath(null);
    void load();
  }, [load]);

  const files = mem?.files || [];
  const current = path && files.some((f) => f.path === path) ? path : files[0]?.path || null;
  useEffect(() => {
    setText(null);
    setDraft(null);
    if (!current) return;
    let live = true;
    projectPage<string>(b.id, "memory_read", { path: current })
      .then((t) => live && setText(t))
      .catch((e) => live && setText(`Couldn't read ${current}: ${e}`));
    return () => {
      live = false;
    };
  }, [b.id, current]);

  const save = () => {
    if (!current || draft === null) return;
    setSaving(true);
    projectPage(b.id, "memory_save", { path: current, text: draft })
      .then(() => (setText(draft), setDraft(null), void load()))
      .catch((e) => toast(String(e)))
      .finally(() => setSaving(false));
  };

  const note = (text: string) => <p className={cn("m-0 text-text-3", compact && "px-3 py-6 text-center text-[12.5px]")}>{text}</p>;
  if (error) return note(error);
  if (!mem) return null;
  if (!mem.enabled) return note("Memory is off in Settings.");
  if (!files.length)
    return compact ? (
      note("Nothing kept yet.")
    ) : (
      <p className="m-0 rounded-md border border-dashed border-border-strong px-4 py-5 text-text-3">
        Nothing kept yet. Rules you give {b.name} in its chat are kept here.
      </p>
    );

  const tools =
    draft === null ? (
      <Button size={compact ? "sm" : undefined} disabled={text === null} onClick={() => setDraft(text || "")}>
        <Pencil />
        Edit
      </Button>
    ) : (
      <>
        <Button size={compact ? "sm" : undefined} variant="ghost" onClick={() => setDraft(null)}>
          Cancel
        </Button>
        <Button size={compact ? "sm" : undefined} variant="primary" disabled={saving} onClick={save}>
          Save
        </Button>
      </>
    );
  const body =
    draft !== null ? (
      <textarea
        autoFocus
        aria-label={`Edit ${current}`}
        value={draft}
        spellCheck={false}
        onChange={(e) => setDraft(e.target.value)}
        className={cn(
          "flex-1 resize-y rounded-sm border border-border-strong bg-bg p-3 font-code text-[12.5px] leading-[1.55] text-text outline-none focus:border-text",
          compact ? "min-h-[240px]" : "min-h-[360px]",
        )}
      />
    ) : text !== null && /\.(md|markdown)$/i.test(current || "") ? (
      <Markdown text={text} />
    ) : (
      <pre className="m-0 whitespace-pre-wrap font-code text-[12.5px]">{text ?? ""}</pre>
    );

  if (compact)
    return (
      <div className="flex h-full min-h-0 flex-col">
        <div className="flex items-center gap-2 border-b border-border px-3 py-2">
          {files.length > 1 ? (
            <Select
              size="sm"
              label="Memory file"
              value={current || ""}
              onChange={setPath}
              options={files.map((f) => ({ value: f.path, label: f.path }))}
              className="min-w-0 flex-1"
            />
          ) : (
            <span className="min-w-0 flex-1 truncate font-code text-[12px] text-text-2">{current}</span>
          )}
          {tools}
        </div>
        <section aria-label={current || "Memory file"} className="flex min-h-0 flex-1 flex-col overflow-y-auto px-3 py-3">
          {body}
        </section>
      </div>
    );

  return (
    <div className="grid min-h-[420px] grid-cols-[240px_minmax(0,1fr)] overflow-hidden rounded-md border border-border max-[700px]:grid-cols-1">
      <ul aria-label={`${b.name}'s memory`} className="m-0 flex list-none flex-col gap-0.5 border-r border-border bg-surface p-2 max-[700px]:border-b max-[700px]:border-r-0">
        {files.map((f) => (
          <li key={f.path}>
            <button
              type="button"
              aria-current={f.path === current}
              onClick={() => setPath(f.path)}
              className={cn(
                "flex w-full items-center gap-2 rounded-sm px-2 py-1.5 text-left hover:bg-side",
                f.path === current && "bg-side font-medium",
              )}
            >
              <FileText className="size-[15px] shrink-0 text-text-2" />
              <span className="min-w-0 flex-1 truncate">{f.path}</span>
              <span className="shrink-0 text-[12px] font-normal text-text-3">{bytes(f.bytes)}</span>
            </button>
          </li>
        ))}
      </ul>
      <section aria-label={current || "Memory file"} className="flex min-w-0 flex-col gap-3 px-6 py-4">
        <div className="flex items-center gap-2">
          <span className="min-w-0 flex-1 truncate font-code text-[12.5px] text-text-3">{current}</span>
          {tools}
        </div>
        {body}
      </section>
    </div>
  );
}
