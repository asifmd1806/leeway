import { workspaceKey } from "@/lib/workspace";
// The Studio workbench's Edit panel (view "edit", the app's own; store/studio.ts): the shown edit's frame, played with
// its sound or scrubbed, and its timeline. On the timeline a click picks a clip (Shift or Cmd/Ctrl adds), a drag
// moves the picked clips (up or down to another lane of their kind), a drag at a clip's edge trims it and Alt+drag
// slips its media under it. S splits at the playhead, Delete takes clips off (Shift+Delete closes the gap), E turns
// them off or on, and Cmd/Ctrl+Z undoes, the agent's changes as well as the person's. Right-click has the same, names
// a clip in the message box for the agent, and adds, changes or removes the transition after a main-lane clip; a
// transition's bar is dragged by its ends to make it longer or shorter. A file dragged from the Media or Artifacts
// panel lands where it is dropped, and Add title puts words at the playhead.
import { ContextMenu } from "radix-ui";
import {
  AtSign,
  Blend,
  ChevronRight,
  Eye,
  EyeOff,
  Magnet,
  Redo2,
  Scissors,
  Trash2,
  Type,
  Undo2,
  X,
} from "lucide-react";
import { useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Empty } from "@/components/ui/misc";
import { Select } from "@/components/ui/select";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { IS_MAC } from "@/lib/transport";
import { shortcutLabel } from "@/lib/shortcuts";
import { clock, fit, moved, shape, snap, snapSpan, tickStep, US } from "@/lib/timeline";
import { useApp } from "@/store/app";
import {
  change,
  loadEdits,
  looksAt,
  nameInChat,
  onCarryDrop,
  showEdit,
  transitionOffers,
  useCarry,
  useStudio,
  type Clip,
  type ClipLook,
  type EditState,
  type Lane,
  type TransitionOffer,
} from "@/store/studio";
import { frameSize, Transport, useFrame, useHeight, usePlayer } from "./play";

const LANE_H = 34;
const RULER_H = 20;
const LABEL_W = 34;
const EDGE = 6; // pixels at a clip's ends that trim it
const INNER_H = LANE_H - 8; // a clip's height inside its border

export function EditView() {
  const project = useApp(workspaceKey);
  const edits = useStudio((s) => s.edits);
  const edit = useStudio((s) => s.edit);
  const error = useStudio((s) => s.error);

  useEffect(() => {
    void loadEdits();
  }, [project]);

  if (!project) return <Pad>An edit belongs to a project. Open a chat in a Studio project to see its edits.</Pad>;
  if (error && !edit) return <Pad>{error}</Pad>;
  if (!edits) return <Pad>Loading…</Pad>;
  if (!edits.length) return <Pad>No edits yet. Ask the agent to make one.</Pad>;
  if (!edit) return <Pad>Loading…</Pad>;
  return <Editor edit={edit} />;
}

const Pad = ({ children }: { children: ReactNode }) => (
  <div className="h-full overflow-y-auto px-4 pb-4 pt-3">
    <Empty>{children}</Empty>
  </div>
);

// ---- the panel ----------------------------------------------------------------------------------------------------

function Editor({ edit }: { edit: EditState }) {
  const folder = useStudio((s) => s.folder);
  const edits = useStudio((s) => s.edits) || [];
  const busy = useStudio((s) => s.busy);
  const player = usePlayer({ edit: folder }, edit.duration);
  const [picked, setPicked] = useState<string[]>([]);
  const [snapping, setSnapping] = useState(true);
  const [title, setTitle] = useState<string | null>(null); // the words of a title being typed
  const [offers, setOffers] = useState<TransitionOffer[]>([]);
  useEffect(() => void transitionOffers().then(setOffers, () => {}), []);
  const [viewer, viewH] = useHeight();
  const frame = useFrame(
    { edit: folder },
    edit.revision,
    Math.round(player.time),
    frameSize(viewH, edit.width, edit.height),
  );

  const clips = useMemo(() => edit.lanes.flatMap((l) => l.clips.map((c) => ({ ...c, lane: l.id }))), [edit]);
  // Picked clips the agent has since taken away are dropped.
  useEffect(() => setPicked((p) => p.filter((id) => clips.some((c) => c.id === id))), [clips]);
  const frameUs = US / Math.max(1, edit.fps || 30);

  const act = {
    split: () => {
      const under = clips.filter((c) => c.start < player.time && player.time < c.start + c.duration);
      const ids = picked.length ? picked : under.map((c) => c.id);
      void change({ kind: "split", clips: ids, at: Math.round(player.time) });
    },
    remove: (ripple: boolean) =>
      picked.length && void change({ kind: "delete", clips: picked, ripple }).then((ok) => ok && setPicked([])),
    toggle: () => {
      if (!picked.length) return;
      const on = !clips.filter((c) => picked.includes(c.id)).every((c) => c.on);
      void change({ kind: "enable", clips: picked, on });
    },
    undo: () => edit.can_undo && void change({ kind: "undo" }),
    redo: () => edit.can_redo && void change({ kind: "redo" }),
    title: (text: string) =>
      text.trim() &&
      void change({ kind: "title", text, at: Math.round(player.time) }).then((ok) => ok && setTitle(null)),
  };
  // The right-clicked main-lane clip that has a clip right after it, and the transition on that cut.
  const one = picked.length === 1 ? clips.find((c) => c.id === picked[0]) : undefined;
  const mainLane = edit.lanes.find((l) => l.main);
  const cutAfter =
    one &&
    one.lane === mainLane?.id &&
    mainLane.clips.some((c) => c.id !== one.id && c.start === one.start + one.duration)
      ? one.id
      : null;
  const blend = cutAfter ? edit.transitions.find((t) => t.clip === cutAfter) : undefined;

  const onKey = (e: React.KeyboardEvent) => {
    const t = e.target as HTMLElement;
    if (t.closest("input, textarea, [contenteditable=true], [role=listbox], [role=menu]")) return;
    const mod = e.metaKey || e.ctrlKey;
    const k = e.key.toLowerCase();
    const done = () => (e.preventDefault(), e.stopPropagation());
    if (mod && k === "z") return (done(), e.shiftKey ? act.redo() : act.undo());
    if (mod && k === "y") return (done(), act.redo());
    if (mod || e.altKey) return;
    if (k === " ") return (done(), player.toggle());
    if (k === "s") return (done(), act.split());
    if (k === "e") return (done(), act.toggle());
    if (k === "delete" || k === "backspace") return (done(), act.remove(e.shiftKey));
    if (k === "arrowleft") return (done(), player.seek(player.time - frameUs));
    if (k === "arrowright") return (done(), player.seek(player.time + frameUs));
    if (k === "escape") return (done(), setPicked([]));
  };

  const anyOn = picked.length > 0 && clips.filter((c) => picked.includes(c.id)).every((c) => c.on);
  return (
    <div className="flex h-full min-h-0 flex-col outline-none" tabIndex={-1} onKeyDown={onKey}>
      <div className="flex shrink-0 items-center gap-1 border-b border-border px-2 py-1.5">
        {edits.length > 1 ? (
          <Select
            size="sm"
            label="Edit"
            value={folder}
            onChange={showEdit}
            options={edits.map((e) => ({ value: e.folder, label: e.name }))}
            className="max-w-[45%]"
          />
        ) : (
          <span className="max-w-[60%] shrink-0 truncate px-1 text-[13px] font-medium">{edit.name}</span>
        )}
        <span className="ml-1 min-w-0 shrink-[8] truncate whitespace-nowrap text-[12px] text-text-3">
          {shape(edit.width, edit.height)} · {clock(edit.duration)}
        </span>
        <span className="flex-1" />
        {title !== null && (
          <span className="flex min-w-0 shrink items-center gap-0.5">
            <input
              autoFocus
              value={title}
              onChange={(e) => setTitle(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter") act.title(title);
                if (e.key === "Escape") setTitle(null);
              }}
              placeholder="Title"
              aria-label="Title words"
              className="h-[26px] w-[150px] min-w-0 rounded-sm border border-border bg-bg px-2 text-[12.5px] outline-none focus:border-border-strong"
            />
            <Tool label="Cancel" onClick={() => setTitle(null)}>
              <X />
            </Tool>
          </span>
        )}
        <Tool
          label="Add title at the playhead"
          disabled={busy}
          pressed={title !== null}
          onClick={() => setTitle(title === null ? "" : null)}
        >
          <Type />
        </Tool>
        <Sep />
        <Tool label="Undo" keys={shortcutLabel("undo", IS_MAC)} disabled={!edit.can_undo || busy} onClick={act.undo}>
          <Undo2 />
        </Tool>
        <Tool label="Redo" keys={shortcutLabel("redo", IS_MAC)} disabled={!edit.can_redo || busy} onClick={act.redo}>
          <Redo2 />
        </Tool>
        <Sep />
        <Tool label="Split at the playhead" keys="S" disabled={busy} onClick={act.split}>
          <Scissors />
        </Tool>
        <Tool label="Delete" keys="Delete" disabled={!picked.length || busy} onClick={() => act.remove(false)}>
          <Trash2 />
        </Tool>
        <Sep />
        <Tool
          label={snapping ? "Snapping on" : "Snapping off"}
          pressed={snapping}
          onClick={() => setSnapping((s) => !s)}
        >
          <Magnet />
        </Tool>
      </div>

      <div ref={viewer} className="relative min-h-[120px] flex-[1_1_45%] bg-black">
        {frame && (
          <img src={frame.picture} alt="" draggable={false} className="absolute inset-0 size-full object-contain" />
        )}
        {frame?.missing && (
          <div className="absolute bottom-1.5 left-2 right-2 truncate text-[11px] text-white/70">{frame.missing}</div>
        )}
      </div>

      <Transport player={player} duration={edit.duration} />
      <CarryGhost />

      <ContextMenu.Root>
        <ContextMenu.Trigger asChild>
          <div className="flex min-h-[110px] flex-[1_1_40%] flex-col">
            <Timeline
              edit={edit}
              time={player.time}
              seek={player.seek}
              picked={picked}
              setPicked={setPicked}
              snapping={snapping}
            />
          </div>
        </ContextMenu.Trigger>
        <ContextMenu.Portal>
          <ContextMenu.Content
            collisionPadding={8}
            className="float z-40 flex min-w-[200px] flex-col rounded-md border border-border-strong bg-bg p-[5px] shadow-pop"
          >
            <Item onSelect={act.split}>
              <Scissors /> Split at the playhead
            </Item>
            <Item disabled={!picked.length} onSelect={act.toggle}>
              {anyOn ? <EyeOff /> : <Eye />} {anyOn ? "Turn off" : "Turn on"}
            </Item>
            <Item disabled={picked.length !== 1} onSelect={() => nameInChat(picked[0])}>
              <AtSign /> Name in the chat
            </Item>
            {cutAfter && offers.length > 0 && (
              <>
                <ContextMenu.Separator className="mx-0.5 my-1 h-px bg-border" />
                <Transitions
                  label={blend ? "Change transition" : "Add transition"}
                  offers={offers}
                  current={blend?.name}
                  pick={(name) => void change({ kind: "transition", clip: cutAfter, name })}
                />
                {blend && (
                  <Item onSelect={() => void change({ kind: "remove_transition", clip: cutAfter })}>
                    <X /> Remove transition
                  </Item>
                )}
              </>
            )}
            <ContextMenu.Separator className="mx-0.5 my-1 h-px bg-border" />
            <Item disabled={!picked.length} onSelect={() => act.remove(false)}>
              <Trash2 /> Delete
            </Item>
            <Item disabled={!picked.length} onSelect={() => act.remove(true)}>
              <Trash2 /> Delete and close the gap
            </Item>
          </ContextMenu.Content>
        </ContextMenu.Portal>
      </ContextMenu.Root>
    </div>
  );
}

// The name of a file being dragged onto the timeline, beside the pointer.
function CarryGhost() {
  const carry = useCarry((s) => s.carry);
  if (!carry) return null;
  return (
    <div
      className="pointer-events-none fixed z-50 max-w-[220px] truncate rounded-sm border border-border-strong bg-bg px-2 py-1 text-[12px] shadow-pop"
      style={{ left: carry.x + 12, top: carry.y + 8 }}
    >
      {carry.name}
    </div>
  );
}

export const Sep = () => <span className="mx-0.5 h-4 w-px bg-border" />;

export function Tool({
  label,
  keys,
  children,
  onClick,
  disabled,
  pressed,
}: {
  label: string;
  keys?: string;
  children: ReactNode;
  onClick: () => void;
  disabled?: boolean;
  pressed?: boolean;
}) {
  return (
    <Tip label={keys ? `${label} (${keys})` : label}>
      <Button
        variant="ghost"
        size="icon"
        aria-label={label}
        aria-pressed={pressed}
        disabled={disabled}
        onClick={onClick}
        className={cn("p-[5px]", pressed && "bg-surface-2 text-text")}
      >
        {children}
      </Button>
    </Tip>
  );
}

export function Item({
  children,
  onSelect,
  disabled,
}: {
  children: ReactNode;
  onSelect: () => void;
  disabled?: boolean;
}) {
  return (
    <ContextMenu.Item
      disabled={disabled}
      onSelect={onSelect}
      className="flex cursor-pointer select-none items-center gap-2 rounded-sm px-2.5 py-[7px] font-[450] outline-none data-[disabled]:cursor-default data-[disabled]:opacity-40 data-[highlighted]:bg-surface-2 [&_svg]:size-4"
    >
      {children}
    </ContextMenu.Item>
  );
}

// The transitions a cut can take, by their group; `current` is the one there now.
function Transitions({
  label,
  offers,
  current,
  pick,
}: {
  label: string;
  offers: TransitionOffer[];
  current?: string;
  pick: (id: string) => void;
}) {
  const groups = [...new Set(offers.map((o) => o.group || "Other"))];
  const menu =
    "float z-40 flex max-h-[60vh] min-w-[170px] flex-col overflow-y-auto rounded-md border border-border-strong bg-bg p-[5px] shadow-pop";
  const row =
    "flex cursor-pointer select-none items-center gap-2 rounded-sm px-2.5 py-[7px] font-[450] outline-none data-[highlighted]:bg-surface-2 data-[state=open]:bg-surface-2 [&_svg]:size-4";
  return (
    <ContextMenu.Sub>
      <ContextMenu.SubTrigger className={row}>
        <Blend /> {label}
        <ChevronRight className="ml-auto" />
      </ContextMenu.SubTrigger>
      <ContextMenu.Portal>
        <ContextMenu.SubContent collisionPadding={8} className={menu}>
          {groups.map((g) => (
            <ContextMenu.Sub key={g}>
              <ContextMenu.SubTrigger className={row}>
                {g}
                <ChevronRight className="ml-auto" />
              </ContextMenu.SubTrigger>
              <ContextMenu.Portal>
                <ContextMenu.SubContent collisionPadding={8} className={menu}>
                  {offers
                    .filter((o) => (o.group || "Other") === g)
                    .map((o) => (
                      <ContextMenu.Item
                        key={o.id}
                        onSelect={() => pick(o.id)}
                        className={cn(row, o.name === current && "font-semibold")}
                      >
                        {o.name}
                      </ContextMenu.Item>
                    ))}
                </ContextMenu.SubContent>
              </ContextMenu.Portal>
            </ContextMenu.Sub>
          ))}
        </ContextMenu.SubContent>
      </ContextMenu.Portal>
    </ContextMenu.Sub>
  );
}

// ---- the timeline -------------------------------------------------------------------------------------------------

type Drag =
  | { kind: "move"; x: number; y: number; dragged: string; dt: number; dl: number; went: boolean }
  | { kind: "trim"; x: number; clip: string; edge: "start" | "end"; dt: number; went: boolean }
  | { kind: "slip"; x: number; clip: string; dt: number; went: boolean }
  | {
      kind: "blend";
      x: number;
      clip: string;
      cut: number;
      overlap: boolean;
      edge: "start" | "end";
      length: number;
      went: boolean;
    }
  | { kind: "scrub" };

// "V1", "A1", "T1"…: video lanes counted up from the lowest, the others down from the highest.
function laneLabels(lanes: Lane[]): string[] {
  const letter: Record<string, string> = {
    video: "V",
    audio: "A",
    text: "T",
    sticker: "S",
    effect: "FX",
    camera: "C",
    other: "O",
  };
  const out: string[] = [];
  const count: Record<string, number> = {};
  const videos = lanes.filter((l) => l.kind === "video").length;
  for (const l of lanes) {
    count[l.kind] = (count[l.kind] || 0) + 1;
    const n = l.kind === "video" ? videos - count[l.kind] + 1 : count[l.kind];
    out.push(`${letter[l.kind]}${n}`);
  }
  return out;
}

function Timeline({
  edit,
  time,
  seek,
  picked,
  setPicked,
  snapping,
}: {
  edit: EditState;
  time: number;
  seek: (t: number, sound?: boolean) => void;
  picked: string[];
  setPicked: (p: string[]) => void;
  snapping: boolean;
}) {
  const scroller = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(0);
  const [perUs, setPerUs] = useState(0);
  const [drag, setDrag] = useState<Drag | null>(null);
  const [left, setLeft] = useState(0);
  const folder = useStudio((s) => s.folder);
  useLayoutEffect(() => {
    const el = scroller.current;
    if (!el) return;
    const ro = new ResizeObserver(() => setWidth(el.clientWidth));
    ro.observe(el);
    let frame = 0;
    const scrolled = () => {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => setLeft(el.scrollLeft));
    };
    el.addEventListener("scroll", scrolled, { passive: true });
    return () => {
      ro.disconnect();
      el.removeEventListener("scroll", scrolled);
      cancelAnimationFrame(frame);
    };
  }, []);
  // The edit fits the width until the person zooms; a new edit fits again.
  useEffect(() => setPerUs(0), [folder]);
  const scale = perUs || fit(edit.duration * 1.05, Math.max(width - 8, 120));
  const labels = useMemo(() => laneLabels(edit.lanes), [edit.lanes]);
  const all = useMemo(() => edit.lanes.flatMap((l) => l.clips.map((c) => ({ ...c, lane: l.id }))), [edit.lanes]);
  const span = Math.max(edit.duration * 1.25, width / scale);
  const looks = useLooks(folder, edit, scale, left, width, !drag || drag.kind === "scrub" || !drag.went);

  // Cmd/Ctrl+wheel zooms around the pointer.
  useEffect(() => {
    const el = scroller.current;
    if (!el) return;
    const wheel = (e: WheelEvent) => {
      if (!e.ctrlKey && !e.metaKey) return;
      e.preventDefault();
      const r = el.getBoundingClientRect();
      const x = e.clientX - r.left;
      const t = (el.scrollLeft + x) / scale;
      const next = Math.min(Math.max(scale * Math.exp(-e.deltaY * 0.002), fit(3600 * US, width)), 400 / US);
      setPerUs(next);
      requestAnimationFrame(() => (el.scrollLeft = t * next - x));
    };
    el.addEventListener("wheel", wheel, { passive: false });
    return () => el.removeEventListener("wheel", wheel);
  }, [scale, width]);

  const timeAt = (clientX: number) => {
    const el = scroller.current!;
    return (clientX - el.getBoundingClientRect().left + el.scrollLeft) / scale;
  };
  // Places a drag can snap to: the playhead and every clip edge, but the dragged clips' own.
  const marks = (skip: string[]) =>
    snapping
      ? [time, 0, ...all.filter((c) => !skip.includes(c.id)).flatMap((c) => [c.start, c.start + c.duration])]
      : [];
  const carry = useCarry((s) => s.carry);
  // Where a carried file would land: the lane under the pointer and the time, snapped to clip edges.
  const landing = (x: number, y: number) => {
    const el = scroller.current;
    if (!el) return null;
    const r = el.getBoundingClientRect();
    if (x < r.left || x > r.right || y < r.top || y > r.bottom) return null;
    const lane = edit.lanes[Math.floor((y - r.top + el.scrollTop - RULER_H) / LANE_H)];
    return { at: Math.max(0, Math.round(snap(timeAt(x), marks([]), scale))), lane: lane?.id };
  };
  const dropping = carry ? landing(carry.x, carry.y) : null;
  useEffect(() =>
    onCarryDrop((c) => {
      const at = landing(c.x, c.y);
      if (!at) return false;
      void change({ kind: "add", path: c.path, at: at.at, ...(at.lane ? { lane: at.lane } : {}) });
      return true;
    }),
  );

  const onClipDown = (e: React.PointerEvent, c: Clip & { lane: string }, lane: Lane) => {
    if (e.button !== 0) {
      if (!picked.includes(c.id)) setPicked([c.id]);
      return;
    }
    e.stopPropagation();
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
    const many = e.shiftKey || e.metaKey || e.ctrlKey;
    if (many) setPicked(picked.includes(c.id) ? picked.filter((p) => p !== c.id) : [...picked, c.id]);
    else if (!picked.includes(c.id)) setPicked([c.id]);
    if (lane.locked || many) return;
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    const x = e.clientX - r.left;
    if (e.altKey && c.slips) setDrag({ kind: "slip", x: e.clientX, clip: c.id, dt: 0, went: false });
    else if (x <= EDGE && r.width > EDGE * 3)
      setDrag({ kind: "trim", x: e.clientX, clip: c.id, edge: "start", dt: 0, went: false });
    else if (x >= r.width - EDGE && r.width > EDGE * 3)
      setDrag({ kind: "trim", x: e.clientX, clip: c.id, edge: "end", dt: 0, went: false });
    else setDrag({ kind: "move", x: e.clientX, y: e.clientY, dragged: c.id, dt: 0, dl: 0, went: false });
  };

  const onMove = (e: React.PointerEvent) => {
    if (!drag) return;
    if (drag.kind === "scrub") return seek(timeAt(e.clientX), true);
    if (drag.kind === "blend") {
      const t = timeAt(e.clientX);
      const length = drag.overlap ? 2 * Math.abs(t - drag.cut) : Math.max(0, drag.cut - t);
      return setDrag({ ...drag, length, went: drag.went || Math.abs(e.clientX - drag.x) > 3 });
    }
    const went =
      drag.went || Math.abs(e.clientX - drag.x) > 3 || (drag.kind === "move" && Math.abs(e.clientY - drag.y) > 6);
    if (!went) return;
    let dt = (e.clientX - drag.x) / scale;
    if (drag.kind === "move") {
      const ids = picked.includes(drag.dragged) ? picked : [drag.dragged];
      const c = all.find((x) => x.id === drag.dragged)!;
      dt += snapSpan(c.start + dt, c.duration, marks(ids), scale);
      setDrag({ ...drag, dt, dl: Math.round((e.clientY - drag.y) / LANE_H), went });
    } else if (drag.kind === "trim") {
      const c = all.find((x) => x.id === drag.clip)!;
      const edge = drag.edge === "start" ? c.start : c.start + c.duration;
      dt = snap(edge + dt, marks([c.id]), scale) - edge;
      setDrag({ ...drag, dt, went });
    } else setDrag({ ...drag, dt, went });
  };

  const onUp = () => {
    const d = drag;
    setDrag(null);
    if (!d || d.kind === "scrub" || !d.went) return;
    if (d.kind === "blend") {
      void change({ kind: "transition_length", clip: d.clip, duration: Math.round(d.length) });
      return;
    }
    if (d.kind === "move") {
      const ids = picked.includes(d.dragged) ? picked : [d.dragged];
      const spans = all.filter((c) => ids.includes(c.id));
      if (d.dt || d.dl) void change({ kind: "move", moves: moved(spans, d.dt, d.dl, edit.lanes) });
    } else if (d.kind === "trim") {
      const c = all.find((x) => x.id === d.clip)!;
      const min = US / Math.max(1, edit.fps || 30);
      const t =
        d.edge === "start"
          ? Math.max(0, Math.min(c.start + d.dt, c.start + c.duration - min))
          : Math.max(c.start + min, c.start + c.duration + d.dt);
      if (d.dt) void change({ kind: "trim", clip: c.id, edge: d.edge, time: Math.round(t) });
    } else if (d.dt) void change({ kind: "slip", clip: d.clip, by: Math.round(d.dt) });
  };

  // Where each clip is drawn now: moved or trimmed while a drag is on.
  const shown = (
    c: Clip & { lane: string },
    laneIndex: number,
  ): { start: number; duration: number; laneIndex: number } => {
    if (!drag || drag.kind === "scrub" || drag.kind === "blend" || !drag.went)
      return { start: c.start, duration: c.duration, laneIndex };
    if (drag.kind === "move" && (picked.includes(drag.dragged) ? picked.includes(c.id) : drag.dragged === c.id)) {
      const ids = picked.includes(drag.dragged) ? picked : [drag.dragged];
      const m = moved(
        all.filter((x) => ids.includes(x.id)),
        drag.dt,
        drag.dl,
        edit.lanes,
      ).find((x) => x.clip === c.id)!;
      return { start: m.start, duration: c.duration, laneIndex: edit.lanes.findIndex((l) => l.id === m.lane) };
    }
    if (drag.kind === "trim" && drag.clip === c.id) {
      return drag.edge === "start"
        ? { start: c.start + drag.dt, duration: c.duration - drag.dt, laneIndex }
        : { start: c.start, duration: c.duration + drag.dt, laneIndex };
    }
    return { start: c.start, duration: c.duration, laneIndex };
  };

  const step = tickStep(scale);
  const ticks: number[] = [];
  for (let t = 0; t <= span; t += step) ticks.push(t);
  const height = RULER_H + edit.lanes.length * LANE_H;

  return (
    <div className="flex min-h-0 flex-1 select-none">
      <div className="shrink-0 border-r border-border bg-side" style={{ width: LABEL_W }}>
        <div style={{ height: RULER_H }} />
        {edit.lanes.map((l, i) => (
          <div
            key={l.id}
            title={l.name || undefined}
            className={cn(
              "flex items-center justify-center border-b border-border text-[11px] font-medium text-text-3",
              (l.muted || l.hidden) && "line-through",
            )}
            style={{ height: LANE_H }}
          >
            {labels[i]}
          </div>
        ))}
      </div>
      <div
        ref={scroller}
        className="relative min-w-0 flex-1 overflow-auto"
        onPointerMove={onMove}
        onPointerUp={onUp}
        onPointerCancel={() => setDrag(null)}
      >
        <div className="relative" style={{ width: span * scale, height }}>
          <div
            className="sticky top-0 z-10 h-5 cursor-pointer border-b border-border bg-bg"
            onPointerDown={(e) => {
              e.currentTarget.parentElement!.parentElement!.setPointerCapture(e.pointerId);
              setDrag({ kind: "scrub" });
              seek(timeAt(e.clientX), true);
            }}
          >
            {ticks.map((t) => (
              <div
                key={t}
                className="absolute top-0 h-full border-l border-border pl-1 text-[10px] leading-5 text-text-3"
                style={{ left: t * scale }}
              >
                {clock(t)}
              </div>
            ))}
          </div>
          {edit.lanes.map((l, i) => (
            <div
              key={l.id}
              className={cn("absolute inset-x-0 border-b border-border", l.locked && "bg-surface/60")}
              style={{ top: RULER_H + i * LANE_H, height: LANE_H }}
              onPointerDown={(e) => {
                if (e.button !== 0) return;
                setPicked([]);
                seek(timeAt(e.clientX));
              }}
            />
          ))}
          {edit.lanes.flatMap((l, i) =>
            l.clips.map((c0) => {
              const c = { ...c0, lane: l.id };
              const at = shown(c, i);
              const on = picked.includes(c.id);
              const w = Math.max(2, at.duration * scale);
              const look = looks.get(c.id);
              const pictured = !!look?.tiles.length;
              const waved = !pictured && !!look?.wave;
              return (
                <div
                  key={c.id}
                  role="button"
                  aria-label={c.name}
                  aria-pressed={on}
                  title={c.effects.length ? `${c.name} · ${c.effects.join(", ")}` : c.name}
                  onPointerDown={(e) => onClipDown(e, c, l)}
                  onDoubleClick={() => seek(c.start)}
                  className={cn(
                    "absolute flex items-center overflow-hidden rounded-[3px] border bg-surface-2 px-1.5 text-[11px] text-text",
                    on ? "z-[2] border-invert ring-1 ring-invert" : "border-border-strong",
                    !c.on &&
                      "opacity-45 [background-image:repeating-linear-gradient(135deg,transparent_0_5px,var(--color-border)_5px_6px)]",
                    l.locked ? "cursor-default" : "cursor-grab",
                  )}
                  style={{
                    left: at.start * scale,
                    width: w,
                    top: RULER_H + at.laneIndex * LANE_H + 3,
                    height: LANE_H - 6,
                  }}
                >
                  {!l.locked && w > EDGE * 3 && (
                    <>
                      <span className="absolute inset-y-0 left-0 cursor-ew-resize" style={{ width: EDGE }} />
                      <span className="absolute inset-y-0 right-0 cursor-ew-resize" style={{ width: EDGE }} />
                    </>
                  )}
                  {look && <Looked look={look} />}
                  {w > 24 && (
                    <span
                      className={cn(
                        "relative truncate",
                        pictured && "rounded-[2px] bg-black/55 px-1 leading-4 text-white",
                        waved && "-ml-1 rounded-[2px] bg-surface-2/85 px-1 leading-4",
                      )}
                    >
                      {c.name}
                    </span>
                  )}
                  {w > 60 && c.effects.length > 0 && (
                    <span
                      className={cn("relative ml-auto pl-1 text-[10px]", pictured ? "text-white/80" : "text-text-3")}
                    >
                      fx
                    </span>
                  )}
                </div>
              );
            }),
          )}
          {edit.transitions.map((t) => {
            const i = edit.lanes.findIndex((l) => l.id === t.lane);
            const c = all.find((x) => x.id === t.clip);
            if (i < 0 || !c) return null;
            const cut = c.start + c.duration;
            const overlap = t.start < cut && t.end > cut;
            const dragging = drag?.kind === "blend" && drag.clip === t.clip && drag.went ? drag.length : null;
            const [from, to] =
              dragging === null
                ? [t.start, t.end]
                : overlap
                  ? [cut - dragging / 2, cut + dragging / 2]
                  : [cut - dragging, cut];
            const grab = (edge: "start" | "end") => (e: React.PointerEvent) => {
              if (e.button !== 0) return;
              e.stopPropagation();
              scroller.current?.setPointerCapture(e.pointerId);
              setDrag({
                kind: "blend",
                x: e.clientX,
                clip: t.clip,
                cut,
                overlap,
                edge,
                length: t.end - t.start,
                went: false,
              });
            };
            return (
              <div
                key={`${t.clip}-${t.start}`}
                title={t.name}
                onPointerDown={(e) => e.button !== 0 && setPicked([t.clip])}
                className="absolute z-[3] rounded-full bg-text-2"
                style={{
                  left: from * scale,
                  width: Math.max(8, (to - from) * scale),
                  top: RULER_H + i * LANE_H,
                  height: 7,
                }}
              >
                <span className="absolute inset-y-0 left-0 w-1.5 cursor-ew-resize" onPointerDown={grab("start")} />
                {overlap && (
                  <span className="absolute inset-y-0 right-0 w-1.5 cursor-ew-resize" onPointerDown={grab("end")} />
                )}
              </div>
            );
          })}
          {dropping && (
            <div
              className="pointer-events-none absolute z-20 w-0.5 bg-invert"
              style={{
                left: dropping.at * scale,
                top:
                  RULER_H +
                  Math.max(
                    0,
                    edit.lanes.findIndex((l) => l.id === dropping.lane),
                  ) *
                    LANE_H,
                height: dropping.lane ? LANE_H : height - RULER_H,
              }}
            />
          )}
          {drag?.kind === "slip" && drag.went && (
            <div
              className="pointer-events-none absolute z-20 rounded-sm bg-invert px-1.5 py-0.5 text-[10.5px] text-invert-text"
              style={{ left: (all.find((c) => c.id === drag.clip)?.start || 0) * scale, top: 2 }}
            >
              Slip {drag.dt >= 0 ? "+" : "−"}
              {(Math.abs(drag.dt) / US).toFixed(2)}s
            </div>
          )}
          <div
            className="pointer-events-none absolute top-0 z-[15] w-px bg-text"
            style={{ left: time * scale, height }}
          >
            <div className="absolute -left-[4px] top-0 size-0 border-x-[4.5px] border-t-[6px] border-x-transparent border-t-text" />
          </div>
        </div>
      </div>
    </div>
  );
}

// ---- clip pictures and sound waves ------------------------------------------------------------------------------

interface Shown {
  tiles: { left: number; width: number; src: string }[];
  wave: ClipLook["wave"];
}

const KEPT_PICTURES = 600;

// The pictures and sound waves of the video and sound clips in view (and half a view either side), read by the
// engine on threads of its own: asked again while it is still reading, and not while a clip is being dragged.
// Pictures already here are named in the ask, so only new ones come back.
function useLooks(folder: string, edit: EditState, scale: number, left: number, width: number, still: boolean) {
  const pictures = useRef(new Map<string, string>());
  const [looks, setLooks] = useState<Map<string, Shown>>(() => new Map());
  useEffect(() => {
    pictures.current = new Map();
    setLooks(new Map());
  }, [folder]);
  useEffect(() => {
    if (!still || !width || !scale) return;
    const margin = width / 2;
    const clips = edit.lanes
      .filter((l) => l.kind === "video" || l.kind === "audio")
      .flatMap((l) => l.clips)
      .flatMap((c) => {
        const x = c.start * scale;
        const w = c.duration * scale;
        const from = Math.max(0, left - margin - x);
        const to = Math.min(w, left + width + margin - x);
        return to > from && w >= 4 ? [{ id: c.id, width: w, from, to }] : [];
      });
    if (!clips.length) return setLooks(new Map());
    let stop = false;
    let timer = 0;
    let tries = 0;
    const ask = async () => {
      try {
        const r = await looksAt(folder, clips, scale, INNER_H, [...pictures.current.keys()]);
        if (stop) return;
        const kept = pictures.current;
        const next = new Map<string, Shown>();
        for (const c of r.clips) {
          const tiles = c.tiles.flatMap((t) => {
            if (t.key && t.picture) kept.set(t.key, t.picture);
            const src = t.picture || (t.key ? kept.get(t.key) : undefined);
            return src ? [{ left: t.left, width: t.width, src }] : [];
          });
          next.set(c.id, { tiles, wave: c.wave });
        }
        for (const k of kept.keys()) {
          if (kept.size <= KEPT_PICTURES) break;
          kept.delete(k);
        }
        setLooks(next);
        if (r.pending && ++tries < 60) timer = window.setTimeout(ask, 500);
      } catch {
        // The timeline works without them.
      }
    };
    timer = window.setTimeout(ask, 120);
    return () => {
      stop = true;
      clearTimeout(timer);
    };
  }, [folder, edit.revision, edit.lanes, scale, left, width, still]);
  return looks;
}

// A clip's pictures side by side, and its sound wave: across the clip for sound, in a band along the bottom for a
// video's own sound.
function Looked({ look }: { look: Shown }) {
  const wave = look.wave?.levels.length ? look.wave : null;
  return (
    <>
      {look.tiles.map((t) => (
        <img
          key={t.left}
          src={t.src}
          alt=""
          draggable={false}
          className="pointer-events-none absolute top-0 h-full object-cover"
          style={{ left: t.left, width: t.width }}
        />
      ))}
      {wave &&
        (wave.under ? (
          <div className="pointer-events-none absolute inset-x-0 bottom-0 h-2 bg-black/45 text-white/85">
            <Wave wave={wave} height={8} />
          </div>
        ) : (
          <div className="pointer-events-none absolute inset-0 text-text-3">
            <Wave wave={wave} height={INNER_H} />
          </div>
        ))}
    </>
  );
}

function Wave({ wave, height }: { wave: NonNullable<ClipLook["wave"]>; height: number }) {
  const mid = height / 2;
  let d = "";
  wave.levels.forEach((l, i) => {
    const h = Math.max(0.5, (l / 100) * mid);
    d += `M${i + 0.5} ${(mid - h).toFixed(1)}V${(mid + h).toFixed(1)}`;
  });
  return (
    <svg
      className={cn("absolute top-0", wave.muted && "opacity-40")}
      style={{ left: wave.first }}
      width={wave.levels.length}
      height={height}
      aria-hidden
    >
      <path d={d} stroke="currentColor" strokeWidth={1} fill="none" />
    </svg>
  );
}
