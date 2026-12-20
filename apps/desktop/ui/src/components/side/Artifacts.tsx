// The Artifacts view (view "artifacts", the app's own): the images, videos, recordings, PDFs, pages and other files
// the agent made or kept in this chat, newest first, then those of the project's other chats and threads
// (store/artifacts.ts). Each opens in a tab of its own, in a viewer for its kind (ArtifactView below), which the
// project page's Artifacts tab uses too. The window plays what its engine can; when a file won't play, the viewer offers
// the computer's own app for it.

import { ContextMenu } from "radix-ui";
import {
  AppWindow,
  ArrowUp,
  AudioLines,
  Download,
  File,
  FileText,
  Film,
  FolderOpen,
  ImageIcon,
  LayoutTemplate,
  Loader2,
  Maximize2,
  MessageSquare,
  Minimize2,
  Plus,
  Search,
  SquareArrowOutUpRight,
  Trash2,
  X,
} from "lucide-react";
import { useEffect, useState, type FormEvent, type ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { CAN_OPEN_FOLDERS, mediaUrl } from "@/lib/transport";
import type { Artifact, ArtifactKind, MediaJob, ProjectArtifact } from "@/lib/types";
import { call, resume, useApp } from "@/store/app";
import { toast } from "@/store/toast";
import {
  artifactLine,
  artifactText,
  downloadArtifact,
  isTextArtifact,
  jobMakes,
  openArtifactOutside,
  refreshOthers,
  removeArtifact,
  stopJob,
  useArt,
  useChatHost,
  watchJobs,
} from "@/store/artifacts";
import { addToEdit, startCarry } from "@/store/studio";
import { Markdown, MarkdownFiles } from "@/lib/markdown";
import { parentDir } from "@/lib/format";
import { openArtifactTab, openMediaTab } from "@/store/workbench";
import { PdfView } from "@/components/pdf/PdfView";
import { CanvasBody } from "./Canvas";
import { Item } from "@/components/studio/EditView";

export function kindIcon(kind: ArtifactKind): ReactNode {
  switch (kind) {
    case "image":
      return <ImageIcon />;
    case "video":
      return <Film />;
    case "audio":
      return <AudioLines />;
    case "pdf":
      return <FileText />;
    case "html":
      return <AppWindow />;
    case "canvas":
      return <LayoutTemplate />;
    default:
      return <File />;
  }
}

const Note = ({ children, className }: { children: ReactNode; className?: string }) => (
  <p className={cn("m-0 px-3 py-2 text-[12.5px] text-text-3", className)}>{children}</p>
);

export const KINDS: { id: ArtifactKind | ""; label: string }[] = [
  { id: "", label: "All kinds" },
  { id: "canvas", label: "Canvases" },
  { id: "image", label: "Images" },
  { id: "video", label: "Videos" },
  { id: "audio", label: "Audio" },
  { id: "pdf", label: "PDFs" },
  { id: "html", label: "Pages" },
  { id: "file", label: "Other files" },
];

export function ArtifactsView() {
  const list = useArt((s) => s.list);
  const others = useArt((s) => s.others);
  const missing = useArt((s) => s.missing);
  const loaded = useArt((s) => s.loaded);
  const session = useArt((s) => s.session);
  const hasSession = useApp((s) => !!s.sessionId);
  const jobs = useArt((s) => s.jobs);
  const [query, setQuery] = useState("");
  const [kind, setKind] = useState<ArtifactKind | "">("");
  // Other chats keep making artifacts while this one is open: look again each time the view shows.
  useEffect(() => void refreshOthers(), []);
  useEffect(() => watchJobs(), []);
  const q = query.trim().toLowerCase();
  const fits = (a: Artifact) => (!kind || a.kind === kind) && (!q || a.title.toLowerCase().includes(q));
  const shown = list.filter(fits);
  const theirs = others.filter(fits);
  const kindsHere = KINDS.filter((k) => !k.id || [...list, ...others].some((a) => a.kind === k.id));
  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="flex items-center gap-1 border-b border-border px-2 py-1.5">
        <label className="flex min-w-0 flex-1 items-center gap-1.5 rounded-sm border border-border bg-bg px-2 py-1 focus-within:border-border-strong">
          <Search className="size-3.5 shrink-0 text-text-3" />
          <input
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={(e) => e.key === "Escape" && setQuery("")}
            placeholder="Search artifacts"
            aria-label="Search artifacts"
            className="min-w-0 flex-1 bg-transparent text-[12.5px] outline-none placeholder:text-text-3"
          />
          {query && (
            <button
              type="button"
              aria-label="Clear"
              className="text-text-3 hover:text-text"
              onClick={() => setQuery("")}
            >
              <X className="size-3.5" />
            </button>
          )}
        </label>
        <select
          value={kind}
          onChange={(e) => setKind(e.target.value as ArtifactKind | "")}
          aria-label="Kind"
          className="h-[26px] rounded-sm border border-border bg-bg px-1.5 text-[12px] text-text-2 outline-none focus:border-border-strong"
        >
          {kindsHere.map((k) => (
            <option key={k.id} value={k.id}>
              {k.label}
            </option>
          ))}
        </select>
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto py-1">
        {!!jobs.length && (
          <>
            <Group>Being made</Group>
            <ul className="m-0 list-none p-0 px-1.5">
              {jobs.map((j) => (
                <JobRow key={j.id} j={j} />
              ))}
            </ul>
          </>
        )}
        {!hasSession && !others.length ? (
          <Note>Artifacts show here once the chat is saved.</Note>
        ) : hasSession && !loaded ? (
          <Note>Loading…</Note>
        ) : !list.length && !others.length ? (
          !jobs.length && (
            <Note>Images, videos, recordings and other files the agent makes in this chat show here.</Note>
          )
        ) : !shown.length && !theirs.length ? (
          <Note>No artifacts match.</Note>
        ) : (
          <>
            {!!shown.length && (
              <>
                <Group>This chat</Group>
                <ul className="m-0 list-none p-0 px-1.5">
                  {shown.map((a) => (
                    <ArtifactRow key={a.id} a={a} session={session || ""} gone={missing.includes(a.id)} />
                  ))}
                </ul>
              </>
            )}
            {!!theirs.length && (
              <>
                <Group>Other chats in this project</Group>
                <ul className="m-0 list-none p-0 px-1.5">
                  {theirs.map((a) => (
                    <ArtifactRow
                      key={`${a.made_by.session}:${a.id}`}
                      a={a}
                      session={a.made_by.session}
                      gone={a.gone}
                      chat={a.chat}
                    />
                  ))}
                </ul>
              </>
            )}
          </>
        )}
      </div>
    </div>
  );
}

const Group = ({ children }: { children: ReactNode }) => (
  <h3 className="m-0 px-3 pb-1 pt-2 text-[11px] font-semibold uppercase tracking-[.07em] text-text-3">{children}</h3>
);

export function ArtifactRow({
  a,
  session,
  gone,
  chat,
}: {
  a: Artifact;
  session: string;
  gone: boolean;
  chat?: string;
}) {
  const editable = useAddsToEdit(a, gone);
  const row = (
    <button
      type="button"
      onClick={() => openArtifactTab(a.id)}
      onPointerDown={(e) => editable && startCarry(e, a.source, a.title)}
      title={a.made_with?.prompt}
      className="flex w-full items-center gap-2.5 rounded-sm px-1.5 py-1.5 text-left hover:bg-surface-2"
    >
      <Thumb a={a} session={session} gone={gone} />
      <span className="flex min-w-0 flex-1 flex-col">
        <span className={cn("truncate text-[13px] text-text", gone && "text-text-3 line-through decoration-text-3/60")}>
          {a.title}
        </span>
        <span className="truncate text-[11.5px] text-text-3">
          {gone ? "The file is gone" : `${chat || artifactLine(a)} · ${timeText(a.created)}`}
        </span>
      </span>
    </button>
  );
  if (!editable) return <li>{row}</li>;
  return (
    <li>
      <ContextMenu.Root>
        <ContextMenu.Trigger asChild>{row}</ContextMenu.Trigger>
        <ContextMenu.Portal>
          <ContextMenu.Content
            collisionPadding={8}
            className="float z-40 flex min-w-[180px] flex-col rounded-md border border-border-strong bg-bg p-[5px] shadow-pop"
          >
            <Item onSelect={() => void addToEdit(a.source)}>
              <Plus /> Add to edit
            </Item>
          </ContextMenu.Content>
        </ContextMenu.Portal>
      </ContextMenu.Root>
    </li>
  );
}

// A picture, video or recording of the open Studio project's chats, which the Edit panel can take.
function useAddsToEdit(a: Artifact, gone: boolean): boolean {
  const studio = useApp((s) => s.projects.find((p) => p.id === s.projectId)?.workbench === "studio");
  const ours = useArt((s) => s.list.some((x) => x.id === a.id) || s.others.some((x) => x.id === a.id));
  return studio && ours && !gone && (a.kind === "video" || a.kind === "image" || a.kind === "audio");
}

// A media job of the open chat that is still being made: what it makes, with which model, for how long, and Cancel.
function JobRow({ j }: { j: MediaJob }) {
  const skew = useArt((s) => s.skew);
  const secs = Math.max(0, Date.now() / 1000 + skew - j.started);
  const took = secs < 90 ? `${Math.round(secs)} s` : `${Math.floor(secs / 60)} min`;
  return (
    <li className="flex items-center gap-2.5 rounded-sm px-1.5 py-1.5" title={j.prompt}>
      <span className="grid h-[30px] w-10 shrink-0 place-items-center rounded-[3px] border border-border bg-surface text-text-3 [&>svg]:size-4">
        <Loader2 className="animate-spin" />
      </span>
      <span className="flex min-w-0 flex-1 flex-col">
        <span className="truncate text-[13px] text-text">{j.prompt}</span>
        <span className="truncate text-[11.5px] text-text-3">{`${jobMakes(j.kind)} · ${j.model} with ${j.provider} · ${took}`}</span>
      </span>
      <Tip label="Cancel">
        <Button variant="ghost" size="act" aria-label={`Cancel ${j.prompt}`} onClick={() => void stopJob(j.id)}>
          <X />
        </Button>
      </Tip>
    </li>
  );
}

function Thumb({ a, session, gone }: { a: Artifact; session: string; gone: boolean }) {
  const [broken, setBroken] = useState(false);
  const box =
    "grid h-[30px] w-10 shrink-0 place-items-center overflow-hidden rounded-[3px] border border-border bg-surface text-text-3 [&>svg]:size-4";
  if (a.kind === "image" && !gone && !broken)
    return (
      <span className={box}>
        <img
          src={mediaUrl(session, a.id)}
          alt=""
          loading="lazy"
          onError={() => setBroken(true)}
          className="size-full object-cover"
        />
      </span>
    );
  if (a.kind === "video" && !gone && !broken)
    return (
      <span className={cn(box, "bg-black")}>
        <video
          src={`${mediaUrl(session, a.id)}#t=0.5`}
          muted
          preload="metadata"
          onError={() => setBroken(true)}
          className="size-full object-cover"
        />
      </span>
    );
  return <span className={box}>{kindIcon(a.kind)}</span>;
}

export function timeText(secs: number): string {
  const d = new Date(secs * 1000);
  const now = new Date();
  if (d.toDateString() === now.toDateString()) return d.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  return d.toLocaleDateString([], { month: "short", day: "numeric" });
}

// ---- one artifact in a tab ----------------------------------------------------------------------------------------

// `a` is the open chat's own artifact, or another chat's (a ProjectArtifact), which can be looked at but not removed.
// A box over the foot of the preview sends the changes the person wants to the conversation that made it (`ask`; off
// where that conversation shows beside it).
export function ArtifactView({ a, ask = true }: { a: Artifact | ProjectArtifact; ask?: boolean }) {
  const mine = useArt((s) => s.list.some((x) => x.id === a.id));
  const ownSession = useArt((s) => s.session);
  const session = mine && ownSession ? ownSession : a.made_by.session;
  const chat = "chat" in a && !mine ? a.chat : null;
  const missing = useArt((s) => s.missing.includes(a.id));
  const gone = mine ? missing : "gone" in a && a.gone;
  const open = useApp((s) => s.sessionId === a.made_by.session);
  const [failed, setFailed] = useState(false);
  const [fit, setFit] = useState(true);
  const src = mediaUrl(session, a.id);
  const text = a.kind === "file" && isTextArtifact(a);
  const canvas = a.kind === "canvas";
  const outside = (a.kind === "file" && !text) || failed || gone;
  const host = useChatHost();
  const editable = useAddsToEdit(a, gone);
  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="flex items-center gap-2 border-b border-border px-3 py-1.5">
        <span className="flex min-w-0 flex-1 flex-col" title={a.made_with?.prompt}>
          <span className="truncate text-[13px] font-medium text-text">{a.title}</span>
          <span className="truncate text-[11.5px] text-text-3">
            {chat ? `${chat} · ${artifactLine(a)}` : artifactLine(a)}
          </span>
        </span>
        {!open && (
          <Tip label="Go to chat">
            <Button
              variant="ghost"
              size="act"
              aria-label="Go to the chat that made it"
              onClick={() => void resume(a.made_by.session).then(() => openArtifactTab(a.id))}
            >
              <MessageSquare />
            </Button>
          </Tip>
        )}
        {editable && (
          <Tip label="Add to edit">
            <Button
              variant="ghost"
              size="act"
              aria-label="Add to the end of the edit"
              onClick={() => void addToEdit(a.source)}
            >
              <Plus />
            </Button>
          </Tip>
        )}
        {a.kind === "image" && !outside && (
          <Tip label={fit ? "Actual size" : "Fit"}>
            <Button
              variant="ghost"
              size="act"
              aria-label={fit ? "Show at actual size" : "Fit to the panel"}
              onClick={() => setFit(!fit)}
            >
              {fit ? <Maximize2 /> : <Minimize2 />}
            </Button>
          </Tip>
        )}
        {CAN_OPEN_FOLDERS && !canvas && host && !gone && (
          <Tip label="Download">
            <Button
              variant="ghost"
              size="act"
              aria-label="Download to this computer"
              onClick={() => void downloadArtifact(a.id, a.title, session)}
            >
              <Download />
            </Button>
          </Tip>
        )}
        {CAN_OPEN_FOLDERS && !canvas && !host && (
          <>
            <Tip label="Open in default app">
              <Button
                variant="ghost"
                size="act"
                aria-label="Open in default app"
                onClick={() => void openArtifactOutside(a.id, false, session)}
              >
                <SquareArrowOutUpRight />
              </Button>
            </Tip>
            <Tip label="Show in folder">
              <Button
                variant="ghost"
                size="act"
                aria-label="Show in folder"
                onClick={() => void openArtifactOutside(a.id, true, session)}
              >
                <FolderOpen />
              </Button>
            </Tip>
          </>
        )}
        {mine && (
          <Tip label="Remove from artifacts">
            <Button
              variant="ghost"
              size="act"
              aria-label="Remove from artifacts"
              onClick={() => void removeArtifact(a.id)}
            >
              <Trash2 />
            </Button>
          </Tip>
        )}
      </div>
      <div className="relative flex min-h-0 flex-1 flex-col">
        <div
          className={cn(
            "min-h-0 flex-1 bg-surface",
            a.kind === "pdf" && !outside ? "overflow-hidden" : "overflow-auto",
          )}
        >
          {outside ? (
            <Outside a={a} session={session} gone={gone} failed={failed} />
          ) : canvas ? (
            <CanvasBody a={a} session={session} onFail={() => setFailed(true)} />
          ) : text ? (
            <TextBody a={a} session={session} onFail={() => setFailed(true)} />
          ) : a.kind === "image" ? (
            <div
              className={cn("flex min-h-full p-4", fit ? "items-center justify-center" : "items-start justify-start")}
            >
              <img
                src={src}
                alt={a.title}
                onError={() => setFailed(true)}
                className={cn(
                  "block rounded-[3px] border border-border bg-bg",
                  fit && "max-h-full max-w-full object-contain",
                )}
              />
            </div>
          ) : a.kind === "video" ? (
            <div className="flex h-full items-center justify-center p-4">
              <video
                src={src}
                controls
                preload="metadata"
                onError={() => setFailed(true)}
                className="max-h-full max-w-full rounded-[3px] bg-black"
              />
            </div>
          ) : a.kind === "audio" ? (
            <div className="flex h-full flex-col items-center justify-center gap-3 p-6">
              <span className="grid size-12 place-items-center rounded-full border border-border bg-bg text-text-3 [&>svg]:size-5">
                <AudioLines />
              </span>
              <audio
                src={src}
                controls
                preload="metadata"
                onError={() => setFailed(true)}
                className="w-full max-w-[420px]"
              />
            </div>
          ) : a.kind === "pdf" ? (
            <PdfView source={{ kind: "artifact", session, id: a.id }} title={a.title} onFail={() => setFailed(true)} />
          ) : (
            // A page the agent made: no scripts, no forms, nothing from the network (the server's policy says the same).
            <iframe
              src={src}
              title={a.title}
              sandbox=""
              referrerPolicy="no-referrer"
              className="block size-full border-0 bg-white"
            />
          )}
        </div>
        {ask && !gone && <AskChanges a={a} session={session} />}
      </div>
    </div>
  );
}

// The box over the foot of an artifact's preview: Enter sends the changes typed in it to the conversation that made the
// artifact, as the person's message, starting with the artifact's title and id so the agent knows which file is meant.
function AskChanges({ a, session }: { a: Artifact; session: string }) {
  const [text, setText] = useState("");
  const [busy, setBusy] = useState(false);
  const send = async (e: FormEvent) => {
    e.preventDefault();
    const said = text.trim();
    if (!said || busy) return;
    setBusy(true);
    try {
      await call("send_to_session", { id: session, text: `About “${a.title}” (artifact ${a.id}): ${said}` });
      setText("");
      toast("Sent to the chat that made it.");
    } catch (err) {
      toast(String(err), 7000);
    } finally {
      setBusy(false);
    }
  };
  return (
    <form
      onSubmit={(e) => void send(e)}
      className="pointer-events-none absolute inset-x-0 bottom-4 flex justify-center px-4"
    >
      <div className="pointer-events-auto flex w-full max-w-[560px] items-center gap-1.5 rounded-[22px] border border-border-strong bg-bg py-1 pl-4 pr-1 shadow-pop focus-within:border-text-3">
        <input
          value={text}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={(e) => e.key === "Escape" && setText("")}
          placeholder="Describe the changes you want"
          aria-label={`Changes to ${a.title}`}
          disabled={busy}
          className="min-w-0 flex-1 bg-transparent py-1.5 text-[13.5px] text-text outline-none placeholder:text-text-3"
        />
        <Button
          type="submit"
          variant="primary"
          aria-label="Send"
          disabled={!text.trim() || busy}
          className="size-8 rounded-full p-0 [&_svg]:size-4"
        >
          <ArrowUp />
        </Button>
      </div>
    </form>
  );
}

// A text artifact: Markdown rendered like a reply, other text (CSV, JSON, logs) as it is.
function TextBody({ a, session, onFail }: { a: Artifact; session: string; onFail: () => void }) {
  const [got, setGot] = useState<{ text: string; cut: boolean } | null>(null);
  useEffect(() => {
    let live = true;
    setGot(null);
    artifactText(session, a.id).then(
      (r) => live && setGot(r),
      () => live && onFail(),
    );
    return () => {
      live = false;
    };
  }, [session, a.id]);
  if (!got) return <p className="m-0 px-5 py-4 text-[13px] text-text-3">Loading…</p>;
  const md = a.mime.startsWith("text/markdown");
  const sep = a.mime.startsWith("text/csv") ? "," : a.mime.startsWith("text/tab-separated-values") ? "\t" : null;
  const rows = sep ? parseTable(got.text, sep) : null;
  return (
    <div className="min-h-full bg-bg px-5 py-4">
      {!got.text.trim() ? (
        <p className="m-0 text-[13px] text-text-3">This file is empty.</p>
      ) : rows && rows.length > 0 ? (
        <div className="md overflow-x-auto text-[13px]">
          <table>
            <thead>
              <tr>
                {rows[0].map((c, i) => (
                  <th key={i}>{c}</th>
                ))}
              </tr>
            </thead>
            <tbody>
              {rows.slice(1, TABLE_ROWS + 1).map((r, i) => (
                <tr key={i}>
                  {r.map((c, j) => (
                    <td key={j}>{c}</td>
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
          {rows.length > TABLE_ROWS + 1 && (
            <p className="m-0 mt-2 text-[12px] text-text-3">
              Showing the first {TABLE_ROWS} rows of {rows.length - 1}.
            </p>
          )}
        </div>
      ) : md ? (
        <div className="mx-auto max-w-[760px] font-chat text-[14px] leading-[1.6]">
          <MarkdownFiles.Provider
            value={{ root: 0, dir: parentDir(a.source), open: (root, path) => void openMediaTab(root, path) }}
          >
            <Markdown text={got.text} />
          </MarkdownFiles.Provider>
        </div>
      ) : (
        <pre className="m-0 whitespace-pre-wrap font-code text-[12.5px] leading-[1.55] text-text [overflow-wrap:anywhere]">
          {got.text}
        </pre>
      )}
      {got.cut && (
        <p className="m-0 mt-3 text-[12px] text-text-3">Showing the first 1 MB. Open it in its app for the rest.</p>
      )}
    </div>
  );
}

const TABLE_ROWS = 1000;

// CSV or TSV rows, with quoted fields ("a, b" and "" for a quote). Blank lines are skipped.
export function parseTable(text: string, sep: string): string[][] {
  const rows: string[][] = [];
  let row: string[] = [];
  let cell = "";
  let quoted = false;
  for (let i = 0; i < text.length; i++) {
    const ch = text[i];
    if (quoted) {
      if (ch === '"' && text[i + 1] === '"') {
        cell += '"';
        i++;
      } else if (ch === '"') quoted = false;
      else cell += ch;
    } else if (ch === '"' && cell === "") quoted = true;
    else if (ch === sep) {
      row.push(cell);
      cell = "";
    } else if (ch === "\n" || ch === "\r") {
      if (ch === "\r" && text[i + 1] === "\n") i++;
      row.push(cell);
      if (row.some((c) => c !== "")) rows.push(row);
      row = [];
      cell = "";
    } else cell += ch;
  }
  row.push(cell);
  if (row.some((c) => c !== "")) rows.push(row);
  return rows;
}

// A file the window can't show: what it is, and the computer's own app for it.
function Outside({ a, session, gone, failed }: { a: Artifact; session: string; gone: boolean; failed: boolean }) {
  const host = useChatHost();
  const why = gone
    ? "The file is gone from where it was."
    : failed
      ? a.kind === "pdf"
        ? "This PDF couldn't be opened here."
        : "This window can't play this file."
      : null;
  return (
    <div className="flex h-full flex-col items-center justify-center gap-3 p-6 text-center">
      <span className="grid size-12 place-items-center rounded-[6px] border border-border bg-bg text-text-3 [&>svg]:size-5">
        {kindIcon(a.kind)}
      </span>
      <div className="flex flex-col gap-0.5">
        <span className="text-[13px] font-medium text-text [overflow-wrap:anywhere]">{a.title}</span>
        <span className="text-[12px] text-text-3 [overflow-wrap:anywhere]">{a.source}</span>
        {why && <span className="mt-1 text-[12px] text-text-2">{why}</span>}
      </div>
      {CAN_OPEN_FOLDERS && host && !gone && a.kind !== "canvas" && (
        <Button size="sm" variant="outline" onClick={() => void downloadArtifact(a.id, a.title, session)}>
          <Download />
          Download
        </Button>
      )}
      {CAN_OPEN_FOLDERS && !host && !gone && a.kind !== "canvas" && (
        <div className="flex gap-1.5">
          <Button size="sm" variant="outline" onClick={() => void openArtifactOutside(a.id, false, session)}>
            <SquareArrowOutUpRight />
            Open in default app
          </Button>
          <Button size="sm" variant="outline" onClick={() => void openArtifactOutside(a.id, true, session)}>
            <FolderOpen />
            Show in folder
          </Button>
        </div>
      )}
      {!CAN_OPEN_FOLDERS && !gone && a.kind !== "canvas" && (
        <a
          href={mediaUrl(session, a.id)}
          download={a.title}
          className="text-[12.5px] text-text underline underline-offset-2"
        >
          Download
        </a>
      )}
    </div>
  );
}
