// A bot's Memory tab: its own memory folder (the bot project's, never shared with other bots), MEMORY.md first, beside
// the open file shown as Markdown, with Edit to correct it by hand. The bot keeps and removes notes from its chat.

import { FileText, Pencil } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/cn";
import { bytes } from "@/lib/format";
import { Markdown } from "@/lib/markdown";
import type { Bot } from "@/lib/types";
import { projectPage, type ProjectMemory } from "@/store/projectPage";
import { toast } from "@/store/toast";

// Keep only unsaved edits in this window's memory, keyed by the bot's own
// project and file. Navigation or a host reconnect must not discard an edit.
type MemoryEdit = { path: string; text: string };
const edits = new Map<string, MemoryEdit>();
type Props = { b: Bot; onEditingChange?: (editing: boolean) => void; compact?: boolean };

export function BotMemory(props: Props) {
  return <MemoryEditor key={props.b.id} {...props} />;
}

function MemoryEditor({ b, onEditingChange, compact }: Props) {
  const [mem, setMem] = useState<ProjectMemory | null>(null);
  const [error, setError] = useState("");
  const [path, setPath] = useState<string | null>(() => edits.get(b.id)?.path ?? null);
  const [text, setText] = useState<string | null>(null);
  const [edit, setEdit] = useState<MemoryEdit | null>(() => edits.get(b.id) ?? null);
  const draft = edit?.text ?? null;
  const changeEdit = (next: MemoryEdit | null) => {
    if (next) edits.set(b.id, next);
    else edits.delete(b.id);
    setEdit(next);
  };
  const [saving, setSaving] = useState(false);
  const editing = edit !== null;
  const editButton = useRef<HTMLButtonElement>(null);
  const wasEditing = useRef(editing);
  useEffect(() => {
    if (compact && wasEditing.current && !editing && document.activeElement === document.body)
      editButton.current?.focus();
    wasEditing.current = editing;
  }, [compact, editing]);
  useEffect(() => {
    onEditingChange?.(editing);
    return () => onEditingChange?.(false);
  }, [editing, onEditingChange]);

  const load = useCallback(
    () =>
      projectPage<ProjectMemory>(b.id, "memory")
        .then((m) => (setMem(m), setError("")))
        .catch((e) => setError(String(e))),
    [b.id],
  );
  useEffect(() => {
    setMem(null);
    void load();
  }, [load]);

  const files = mem?.files || [];
  const current = edit?.path ?? (path && files.some((f) => f.path === path) ? path : files[0]?.path || null);
  const present = !!current && files.some((f) => f.path === current);
  useEffect(() => {
    setText(null);
    if (!current || !present) return;
    let live = true;
    projectPage<string>(b.id, "memory_read", { path: current })
      .then((t) => live && setText(t))
      .catch((e) => live && setText(`Couldn't read ${current}: ${e}`));
    return () => {
      live = false;
    };
  }, [b.id, current, present]);

  const save = () => {
    if (!current || !edit || !present) return;
    if (b.offline) {
      toast("Reconnect the bot's machine before saving your edit.");
      return;
    }
    setSaving(true);
    const submitted = edit;
    projectPage(b.id, "memory_save", { path: current, text: submitted.text })
      .then(() => {
        setText(submitted.text);
        if (edits.get(b.id) === submitted) edits.delete(b.id);
        setEdit((previous) => (previous === submitted ? null : previous));
        void load();
      })
      .catch((e) => toast(String(e)))
      .finally(() => setSaving(false));
  };

  if (error) return <p className="m-0 text-text-3">{error}</p>;
  if (!mem) return null;
  if (!mem.enabled && !edit) return <p className="m-0 text-text-3">Memory is off in Settings.</p>;
  if (!files.length && !edit)
    return (
      <p className="m-0 rounded-md border border-dashed border-border-strong px-4 py-5 text-text-3">
        Nothing kept yet. Rules you give {b.name} in its chat are kept here.
      </p>
    );

  return (
    <div
      className={cn(
        "grid overflow-hidden rounded-md border border-border",
        compact ? "grid-cols-1" : "min-h-[420px] grid-cols-[240px_minmax(0,1fr)] max-[700px]:grid-cols-1",
      )}
    >
      <ul
        aria-label={`${b.name}'s memory`}
        className={cn(
          "m-0 flex list-none flex-col gap-0.5 border-border bg-surface p-2",
          compact ? "max-h-[144px] overflow-y-auto border-b" : "border-r max-[700px]:border-b max-[700px]:border-r-0",
        )}
      >
        {files.map((f) => (
          <li key={f.path}>
            <button
              type="button"
              aria-current={f.path === current}
              onClick={() => {
                if (edit) {
                  toast("Save or cancel the memory edit first.");
                  return;
                }
                setPath(f.path);
              }}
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
      <section
        aria-label={current || "Memory file"}
        className={cn("flex min-w-0 flex-col gap-3", compact ? "px-3 py-3" : "px-6 py-4")}
      >
        <div className="flex items-center gap-2">
          <span className="min-w-0 flex-1 truncate font-code text-[12.5px] text-text-3">{current}</span>
          {draft === null ? (
            <Button
              ref={editButton}
              disabled={text === null || !current}
              onClick={() => current && changeEdit({ path: current, text: text || "" })}
            >
              <Pencil />
              Edit
            </Button>
          ) : (
            <>
              <Button variant="ghost" disabled={saving} onClick={() => changeEdit(null)}>
                Cancel
              </Button>
              <Button variant="primary" disabled={saving || !mem.enabled || !present} onClick={save}>
                Save
              </Button>
            </>
          )}
        </div>
        {edit && (!mem.enabled || !present) && (
          <p className="m-0 text-[12px] text-text-3">
            This memory file is unavailable. Your unsaved text is kept so you can copy it; saving is disabled.
          </p>
        )}
        {draft !== null ? (
          <textarea
            autoFocus
            aria-label={`Edit ${current}`}
            value={draft}
            spellCheck={false}
            disabled={saving}
            onChange={(e) => edit && changeEdit({ ...edit, text: e.target.value })}
            className={cn(
              "flex-1 resize-y rounded-sm border border-border-strong bg-bg p-3 font-code text-[12.5px] leading-[1.55] text-text outline-none focus:border-text",
              compact ? "min-h-[200px]" : "min-h-[360px]",
            )}
          />
        ) : text !== null && /\.(md|markdown)$/i.test(current || "") ? (
          <Markdown text={text} />
        ) : (
          <pre className="m-0 whitespace-pre-wrap font-code text-[12.5px]">{text ?? ""}</pre>
        )}
      </section>
    </div>
  );
}
