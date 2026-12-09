import { Dialog as D } from "radix-ui";
import { X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { CopyButton, OpenFolderButton, Segmented, TailPath } from "@/components/ui/misc";
import { Tip } from "@/components/ui/tip";
import { parentDir } from "@/lib/format";
import { Markdown } from "@/lib/markdown";
import { invoke } from "@/lib/transport";

// A file the activity panel opens: an instruction file as it was sent, or a memory file, read in full from the
// memory folder when it opens (the activity report only carries short files' text).
export interface OpenFile {
  name: string;
  path: string; // the full path, shown under the name
  facts?: string; // a short line: kind, size, what this session did to it
  text?: string | null; // the text the report carried
  memory?: string; // the file's path inside the memory folder: read it whole
}

const isMarkdown = (name: string) => /\.(md|markdown|mdx)$/i.test(name);

// The whole file in a dialog, as formatted Markdown or as plain text, with its path and buttons to copy the text or
// the path and to open its folder.
export function FileDialog({ file, onClose }: { file: OpenFile | null; onClose: () => void }) {
  return (
    <D.Root open={!!file} onOpenChange={(o) => !o && onClose()}>
      <D.Portal>
        <D.Overlay className="fixed inset-0 z-30 bg-[var(--backdrop)] data-[state=open]:animate-[fade-in_.12s_ease-out]" />
        {file && <Body key={`${file.path}`} file={file} />}
      </D.Portal>
    </D.Root>
  );
}

function Body({ file }: { file: OpenFile }) {
  const [text, setText] = useState<string | null>(file.memory ? null : file.text ?? null);
  const [error, setError] = useState("");
  const [view, setView] = useState<"formatted" | "plain">(isMarkdown(file.name) ? "formatted" : "plain");
  useEffect(() => {
    if (!file.memory) return;
    let live = true;
    invoke<string>("memory_file", { path: file.memory })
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
  const lines = text == null ? 0 : text.split("\n").length;
  // Focus the text, not the first button, so the arrow keys scroll it and no button's tip pops up.
  const scroller = useRef<HTMLDivElement>(null);
  return (
    <D.Content
      onOpenAutoFocus={(e) => {
        e.preventDefault();
        scroller.current?.focus();
      }}
      className="fixed left-1/2 top-1/2 z-[31] flex h-[min(86vh,820px)] w-[min(860px,calc(100vw-32px))] -translate-x-1/2 -translate-y-1/2 flex-col rounded-lg border border-border-strong bg-bg shadow-pop outline-none data-[state=open]:animate-[pop-in_.14s_ease-out]">
      <div className="flex items-start gap-3 border-b border-border px-5 pb-3 pt-3.5">
        <div className="min-w-0 flex-1">
          <D.Title className="m-0 truncate text-[15px] font-semibold">{file.name}</D.Title>
          <D.Description asChild>
            <div className="mt-0.5 flex min-w-0 items-center gap-1.5 text-[12px] text-text-3">
              <TailPath path={file.path} className="min-w-0 font-code text-[11.5px]" />
            </div>
          </D.Description>
          {(file.facts || text != null) && (
            <div className="mt-0.5 text-[12px] text-text-3">
              {[file.facts, text != null ? `${lines.toLocaleString()} ${lines === 1 ? "line" : "lines"}` : null].filter(Boolean).join(" · ")}
            </div>
          )}
        </div>
        <div className="flex shrink-0 items-center gap-0.5">
          {text != null && <CopyButton value={text} what="text" className="opacity-100" />}
          <CopyButton value={file.path} className="opacity-100" />
          <OpenFolderButton path={parentDir(file.path)} label="Open the folder it's in" className="opacity-100" />
          <Tip label="Close">
            <D.Close asChild>
              <Button variant="ghost" size="icon" aria-label="Close">
                <X />
              </Button>
            </D.Close>
          </Tip>
        </div>
      </div>
      {isMarkdown(file.name) && text != null && (
        <div className="border-b border-border px-5 py-2">
          <Segmented
            label="Show as"
            value={view}
            onChange={setView}
            options={[
              { value: "formatted", label: "Formatted" },
              { value: "plain", label: "Plain text" },
            ]}
          />
        </div>
      )}
      <div ref={scroller} tabIndex={-1} className="min-h-0 flex-1 overflow-y-auto px-5 py-4 outline-none">
        {error && <p className="m-0 mb-3 rounded-sm bg-surface px-2.5 py-2 text-[12.5px] text-text-2">{error}{text != null ? " Showing the start the panel already had." : ""}</p>}
        {text == null ? (
          !error && <p className="m-0 text-[13px] text-text-3">Loading…</p>
        ) : !text.trim() ? (
          <p className="m-0 text-[13px] text-text-3">This file is empty.</p>
        ) : view === "formatted" ? (
          <div className="font-chat text-[14px] leading-[1.6]">
            <Markdown text={text} />
          </div>
        ) : (
          <pre className="m-0 whitespace-pre-wrap font-code text-[12.5px] leading-[1.55] text-text [overflow-wrap:anywhere]">{text}</pre>
        )}
      </div>
    </D.Content>
  );
}
