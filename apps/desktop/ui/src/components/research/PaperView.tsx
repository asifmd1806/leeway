import { workspaceKey } from "@/lib/workspace";
// A paper from the Library, in a tab of its own: its PDF in the viewer, with the person's notes and highlights, or its
// details and a way to add the PDF when it has none. The ⋯ menu edits its details, replaces its PDF or takes it out of
// the library.
import { BookmarkPlus, Copy, FileUp, MessageSquare, MoreHorizontal, Pencil, Pin, Trash2 } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { PdfView, type PdfNotes } from "@/components/pdf/PdfView";
import { Button } from "@/components/ui/button";
import { Dialog } from "@/components/ui/dialog";
import { Menu, MenuContent, MenuItem, MenuSep, MenuTrigger } from "@/components/ui/menu";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { copyText } from "@/lib/format";
import { ask, fillInput, useApp } from "@/store/app";
import {
  addNote,
  editNote,
  editPaper,
  fileBase64,
  isPinned,
  lib,
  loadNotes,
  paperLine,
  removeNote,
  removePaper,
  setPaperPdf,
  togglePin,
  useLib,
  type Paper,
} from "@/store/library";
import { toast } from "@/store/toast";
import { closeTab } from "@/store/workbench";
import { DetailsFields, toDetails, type Form } from "./LibraryView";

export function PaperView({ paper: p }: { paper: Paper }) {
  const list = useLib((s) => s.notes[p.id]);
  const project = useApp(workspaceKey);
  const chat = useApp((s) => !!s.worker);
  const [editing, setEditing] = useState(false);
  const [version, setVersion] = useState(0); // a new PDF draws afresh
  const picker = useRef<HTMLInputElement>(null);
  const pinned = isPinned(p, project || "");

  useEffect(() => {
    void loadNotes(p.id);
  }, [p.id]);

  const notes: PdfNotes = {
    list: list || [],
    add: (page, quote, text) => void addNote(p.id, page, quote, text),
    edit: (id, text) => void editNote(p.id, id, text),
    remove: (id) => void removeNote(p.id, id),
  };
  const choosePdf = () => picker.current?.click();
  const ref = p.arxiv ? `arXiv ${p.arxiv}` : p.doi ? `DOI ${p.doi}` : "";

  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="flex items-center gap-1 border-b border-border px-3 py-1.5">
        <span className="flex min-w-0 flex-1 flex-col">
          <span className="truncate text-[13px] font-medium text-text" title={p.title}>
            {p.title}
          </span>
          <span className="truncate text-[11.5px] text-text-3">{paperLine(p)}</span>
        </span>
        {chat && (
          <Tip label="Ask about this paper">
            <Button
              variant="ghost"
              size="act"
              aria-label="Ask about this paper"
              onClick={() => fillInput(`About "${p.title}" (library paper ${p.id}${ref ? `, ${ref}` : ""}): `)}
            >
              <MessageSquare />
            </Button>
          </Tip>
        )}
        {project && (
          <Tip label={pinned ? "Unpin from this project" : "Pin in this project"}>
            <Button
              variant="ghost"
              size="act"
              aria-label={pinned ? "Unpin from this project" : "Pin in this project"}
              aria-pressed={pinned}
              className={cn(pinned && "text-text [&_svg]:fill-current")}
              onClick={() => void togglePin(p)}
            >
              <Pin />
            </Button>
          </Tip>
        )}
        <Menu>
          <Tip label="More">
            <MenuTrigger asChild>
              <Button variant="ghost" size="act" aria-label="More">
                <MoreHorizontal />
              </Button>
            </MenuTrigger>
          </Tip>
          <MenuContent>
            <MenuItem
              onSelect={() =>
                void lib<{ text: string }>("bibtex", { id: p.id })
                  .then((r) => copyText(r.text))
                  .then(
                    () => toast("BibTeX copied."),
                    (e) => toast(String(e)),
                  )
              }
            >
              <Copy /> Copy BibTeX
            </MenuItem>
            <MenuItem onSelect={() => void copyText(`\\cite{${p.key}}`).then(() => toast(`Copied \\cite{${p.key}}.`))}>
              <BookmarkPlus /> Copy citation
            </MenuItem>
            <MenuSep />
            <MenuItem onSelect={() => setEditing(true)}>
              <Pencil /> Edit details
            </MenuItem>
            <MenuItem onSelect={choosePdf}>
              <FileUp /> {p.pdf ? "Replace the PDF" : "Add a PDF"}
            </MenuItem>
            <MenuSep />
            <MenuItem
              danger
              onSelect={async () => {
                if (
                  !(await ask(
                    `Remove ${p.title}?`,
                    "It leaves the library in every project, with its PDF and your notes.",
                    "Remove",
                  ))
                )
                  return;
                await closeTab(`l:${p.id}`);
                await removePaper(p.id);
              }}
            >
              <Trash2 /> Remove from library
            </MenuItem>
          </MenuContent>
        </Menu>
      </div>
      <div className="min-h-0 flex-1 bg-surface">
        {p.pdf ? (
          <PdfView key={version} source={{ kind: "library", id: p.id }} title={p.title} notes={notes} />
        ) : (
          <div className="flex h-full flex-col items-center justify-center gap-3 p-6 text-center">
            <span className="max-w-[420px] text-[13px] text-text-2">This paper has no PDF yet.</span>
            <Button size="sm" onClick={choosePdf}>
              <FileUp /> Add a PDF
            </Button>
            {!!list?.length && (
              <span className="text-[12px] text-text-3">
                {list.length} {list.length === 1 ? "note" : "notes"} show beside the PDF once it is added.
              </span>
            )}
          </div>
        )}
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
          await setPaperPdf(p.id, await fileBase64(f));
          setVersion((v) => v + 1);
        }}
      />
      {editing && <EditDialog p={p} onClose={() => setEditing(false)} />}
    </div>
  );
}

function EditDialog({ p, onClose }: { p: Paper; onClose: () => void }) {
  const [form, setForm] = useState<Form>({
    title: p.title,
    authors: p.authors.join(", "),
    year: p.year ? String(p.year) : "",
    venue: p.venue || "",
  });
  const [busy, setBusy] = useState(false);
  const save = async () => {
    setBusy(true);
    const ok = await editPaper(p.id, toDetails(form));
    setBusy(false);
    if (ok) onClose();
  };
  return (
    <Dialog
      open
      onClose={onClose}
      title="Edit details"
      footer={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" disabled={!form.title.trim() || busy} onClick={() => void save()}>
            Save
          </Button>
        </>
      }
    >
      <form
        className="flex flex-col gap-4"
        onSubmit={(e) => {
          e.preventDefault();
          if (form.title.trim()) void save();
        }}
      >
        <DetailsFields form={form} set={setForm} />
        <button type="submit" hidden />
      </form>
    </Dialog>
  );
}
