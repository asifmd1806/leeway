import { cn } from "@/lib/cn";
import { Dialog as D } from "radix-ui";
import { Pencil, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { CopyButton, OpenFolderButton } from "@/components/ui/misc";
import { Tip } from "@/components/ui/tip";
import { parentDir } from "@/lib/format";
import { Markdown, MarkdownFiles } from "@/lib/markdown";
import { shortcutLabel } from "@/lib/shortcuts";
import { invoke, IS_MAC } from "@/lib/transport";
import { refreshActivity } from "@/store/app";
import { toast } from "@/store/toast";
import { useKept } from "@/lib/kept";

// A file the activity panel opens: an instruction file as it was sent, or a memory file, read in full from the
// memory folder when it opens (the activity report only carries short files' text).
export interface OpenFile {
  name: string;
  path: string; // the full path: for opening its folder and saving, not shown
  facts?: string; // a short line: kind, size, what this session did to it
  text?: string | null; // the text the report carried
  memory?: string; // the file's path inside the memory folder: read it whole
  // A file another page shows (the project page's memory and instruction files): read and saved through these
  // instead of the open session's activity report.
  read?: () => Promise<string>;
  write?: (text: string) => Promise<void>;
  editNow?: boolean; // open with the text being edited (a new file)
}

// The panel's small copy and open buttons, at the size of the dialog's other buttons.
const BIG = "p-[7px] opacity-100 [&_svg]:size-4";
const isMarkdown = (name: string) => /\.(md|markdown|mdx)$/i.test(name);

// The whole file in a dialog, as a Markdown preview (other files as plain text), with buttons to edit it, copy its
// text and open the folder it's in. Editing swaps the preview for the file's text; saving writes the file.
export function FileDialog({ file: live, onClose }: { file: OpenFile | null; onClose: () => void }) {
  const file = useKept(live);
  return (
    <D.Root open={!!live} onOpenChange={(o) => !o && onClose()}>
      <D.Portal>
        <D.Overlay className="backdrop fixed inset-0 z-30 bg-[var(--backdrop)]" />
        {file && <Body key={`${file.path}`} file={file} />}
      </D.Portal>
    </D.Root>
  );
}

function Body({ file }: { file: OpenFile }) {
  const [text, setText] = useState<string | null>(file.memory || file.read ? null : (file.text ?? null));
  const [error, setError] = useState("");
  // The text being edited, or null while the preview shows.
  const [draft, setDraft] = useState<string | null>(file.editNow ? (file.text ?? "") : null);
  const [saving, setSaving] = useState(false);
  useEffect(() => {
    if (!file.memory && !file.read) return;
    let live = true;
    (file.read ? file.read() : invoke<string>("memory_file", { path: file.memory }))
      .then((t) => live && setText(t))
      .catch((e) => {
        if (!live) return;
        setError(String(e));
        setText(file.text ?? null);
      });
    return () => {
      live = false;
    };
  }, [file]);
  const editing = draft != null;
  const dirty = editing && draft !== text;
  // Focus the text, not the first button, so the arrow keys scroll it and no button's tip pops up.
  const scroller = useRef<HTMLDivElement>(null);
  const area = useRef<HTMLTextAreaElement>(null);
  useEffect(() => {
    if (editing) area.current?.focus();
    else scroller.current?.focus();
  }, [editing]);

  const save = async () => {
    if (draft == null || saving) return;
    setSaving(true);
    try {
      if (file.write) await file.write(draft);
      else
        await invoke(
          "save_activity_file",
          file.memory ? { memory: file.memory, text: draft } : { path: file.path, text: draft },
        );
      setText(draft);
      setDraft(null);
      setError("");
      if (file.write) {
        toast("Saved.", 1800);
      } else if (file.memory) {
        void refreshActivity();
        toast("Saved.", 1800);
      } else {
        toast("Saved. New sessions get the new text; this one keeps what it was sent.", 4000);
      }
    } catch (e) {
      toast(String(e), 6000);
    } finally {
      setSaving(false);
    }
  };

  return (
    <D.Content
      onOpenAutoFocus={(e) => {
        e.preventDefault();
        scroller.current?.focus();
      }}
      // While editing, Escape and a click outside never throw away a change: Escape leaves an unchanged edit, and
      // a changed one waits for Save or Cancel.
      onEscapeKeyDown={(e) => {
        if (!editing) return;
        e.preventDefault();
        if (!dirty) setDraft(null);
      }}
      onInteractOutside={(e) => dirty && e.preventDefault()}
      onKeyDown={(e) => {
        if (editing && (e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "s") {
          e.preventDefault();
          void save();
        }
      }}
      className={cn(
        "fixed left-1/2 top-1/2 z-[31] flex w-[min(860px,calc(100vw-32px))] -translate-x-1/2 -translate-y-1/2 flex-col rounded-lg border border-border-strong bg-bg shadow-pop modal outline-none",
        // A short file gets a short window; editing gets the whole height.
        editing ? "h-[min(86vh,820px)]" : "max-h-[min(86vh,820px)]",
      )}
    >
      <div className="flex items-start gap-3 border-b border-border px-5 pb-3 pt-3.5">
        <div className="min-w-0 flex-1">
          <D.Title className="m-0 truncate text-[15px] font-semibold">{file.name}</D.Title>
          <D.Description className="m-0 mt-0.5 text-[12px] text-text-3">
            {file.facts || "A file this session uses"}
          </D.Description>
        </div>
        <div className="flex shrink-0 items-center gap-0.5">
          {editing ? (
            <>
              <Button variant="ghost" size="sm" onClick={() => setDraft(null)} disabled={saving}>
                Cancel
              </Button>
              <Tip label={`Save (${shortcutLabel("save", IS_MAC)})`}>
                <Button variant="primary" size="sm" onClick={() => void save()} disabled={saving || !dirty}>
                  {saving ? "Saving…" : "Save"}
                </Button>
              </Tip>
            </>
          ) : (
            <>
              {text != null && !error && (
                <Tip label="Edit">
                  <Button variant="ghost" size="icon" aria-label="Edit" onClick={() => setDraft(text)}>
                    <Pencil />
                  </Button>
                </Tip>
              )}
              {text != null && <CopyButton value={text} what="text" className={BIG} />}
              <OpenFolderButton path={parentDir(file.path)} label="Open the folder it's in" className={BIG} />
            </>
          )}
          <Tip label="Close">
            <D.Close asChild>
              <Button variant="ghost" size="icon" aria-label="Close" disabled={dirty}>
                <X />
              </Button>
            </D.Close>
          </Tip>
        </div>
      </div>
      {editing ? (
        <textarea
          ref={area}
          value={draft}
          onChange={(e) => setDraft(e.target.value)}
          spellCheck={false}
          aria-label={`Text of ${file.name}`}
          className="min-h-0 flex-1 resize-none bg-bg px-5 py-4 font-code text-[12.5px] leading-[1.55] text-text outline-none"
        />
      ) : (
        <div ref={scroller} tabIndex={-1} className="min-h-0 flex-auto overflow-y-auto px-5 py-4 outline-none">
          {error && (
            <p className="m-0 mb-3 rounded-sm bg-surface px-2.5 py-2 text-[12.5px] text-text-2">
              {error}
              {text != null ? " Showing the start the panel already had." : ""}
            </p>
          )}
          {text == null ? (
            !error && <p className="m-0 text-[13px] text-text-3">Loading…</p>
          ) : !text.trim() ? (
            <p className="m-0 text-[13px] text-text-3">This file is empty.</p>
          ) : isMarkdown(file.name) || isMarkdown(file.path) ? (
            <div className="font-chat text-chat leading-[var(--leading)]">
              <MarkdownFiles.Provider value={{ root: 0, dir: parentDir(file.path) }}>
                <Markdown text={text} />
              </MarkdownFiles.Provider>
            </div>
          ) : (
            <pre className="m-0 whitespace-pre-wrap font-code text-[12.5px] leading-[1.55] text-text [overflow-wrap:anywhere]">
              {text}
            </pre>
          )}
        </div>
      )}
    </D.Content>
  );
}
