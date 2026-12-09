import { Archive, ArchiveRestore, Ellipsis, PanelRight, Pencil, Pin, PinOff, Trash2 } from "lucide-react";
import { useEffect, useRef } from "react";
import { Button } from "@/components/ui/button";
import { Menu, MenuCheck, MenuContent, MenuHeading, MenuItem, MenuSep, MenuTrigger } from "@/components/ui/menu";
import { Tip } from "@/components/ui/tip";
import { DETAILS, sessionOf } from "@/lib/appearance";
import { cap } from "@/lib/format";
import {
  chooseSessionView,
  deleteOpenSession,
  rename,
  toggleActivity,
  toggleArchive,
  togglePin,
  useApp,
  useDetail,
} from "@/store/app";

const mod = /Mac|iPhone|iPad/.test(navigator.platform) ? "⌘" : "Ctrl+";

// The open session's title and its ⋯ menu: rename, pin, this session's transcript view, archive and delete.
export function Header() {
  const worker = useApp((s) => s.worker);
  const title = useApp((s) => s.title);
  const pinned = useApp((s) => s.pinned);
  const renaming = useApp((s) => s.renaming);
  const activityOpen = useApp((s) => s.activityOpen);
  const activityLabel = `${activityOpen ? "Hide" : "Show"} the activity panel (${mod}Alt+B)`;
  return (
    <header className="flex min-h-[58px] items-center justify-between gap-4 border-b border-border px-6 py-3">
      <div className="min-w-0">
        <div className="flex min-w-0 items-center gap-1.5">
          {worker && pinned ? <Pin aria-label="Pinned" className="size-[13px] shrink-0 text-text-2" /> : null}
          {renaming ? (
            <TitleEdit initial={title || ""} />
          ) : (
            <h1
              className="m-0 cursor-default truncate text-[14.5px] font-semibold"
              title={worker ? `${title || ""}\nDouble-click to rename` : undefined}
              onDoubleClick={() => worker && useApp.getState().sessionId && useApp.setState({ renaming: true })}
            >
              {worker ? title : "No session open"}
            </h1>
          )}
        </div>
        {!worker && <div className="mt-px truncate text-[12px] text-text-3">Open a project or a session from the sidebar, or start a new one.</div>}
      </div>
      <div className="flex shrink-0 items-center gap-1">
        {worker ? <SessionMenu /> : null}
        <Tip label={activityLabel}>
          <Button variant="ghost" size="icon" aria-label="Activity panel" aria-expanded={activityOpen} onClick={toggleActivity}>
            <PanelRight />
          </Button>
        </Tip>
      </div>
    </header>
  );
}

function TitleEdit({ initial }: { initial: string }) {
  const ref = useRef<HTMLInputElement>(null);
  const done = useRef(false);
  useEffect(() => {
    ref.current?.focus();
    ref.current?.select();
  }, []);
  const finish = (save: boolean) => {
    if (done.current) return;
    done.current = true;
    if (save) void rename(ref.current?.value || "");
    else useApp.setState({ renaming: false });
  };
  return (
    <input
      ref={ref}
      defaultValue={initial}
      maxLength={80}
      aria-label="Session title"
      spellCheck={false}
      className="field -my-[3px] -ml-[7px] w-[min(520px,60vw)] px-1.5 py-0.5 text-[14.5px] font-semibold"
      onKeyDown={(e) => {
        if (e.key === "Enter") finish(true);
        else if (e.key === "Escape") finish(false);
      }}
      onBlur={() => finish(true)}
    />
  );
}

function SessionMenu() {
  const saved = useApp((s) => !!s.sessionId);
  const pinned = useApp((s) => s.pinned);
  const archived = useApp((s) => s.archived);
  const def = sessionOf(useApp((s) => s.info?.settings?.session)).transcript;
  const detail = useDetail();
  return (
    <Menu>
      <Tip label="Session actions">
        <MenuTrigger asChild>
          <Button variant="ghost" size="icon" aria-label="Session actions">
            <Ellipsis />
          </Button>
        </MenuTrigger>
      </Tip>
      <MenuContent>
        <MenuItem disabled={!saved} onSelect={() => setTimeout(() => useApp.setState({ renaming: true }), 0)}>
          <Pencil />
          Rename
        </MenuItem>
        <MenuItem disabled={!saved} onSelect={() => void togglePin()}>
          {pinned ? <PinOff /> : <Pin />}
          {pinned ? "Unpin" : "Pin"}
        </MenuItem>
        <MenuSep />
        <MenuHeading>Transcript view</MenuHeading>
        {DETAILS.map((d) => (
          <MenuCheck key={d} checked={detail === d} onSelect={() => void chooseSessionView(d)}>
            {d === def ? `${cap(d)} (default)` : cap(d)}
          </MenuCheck>
        ))}
        <MenuSep />
        <MenuItem disabled={!saved} onSelect={() => void toggleArchive()}>
          {archived ? <ArchiveRestore /> : <Archive />}
          {archived ? "Bring back" : "Archive"}
        </MenuItem>
        <MenuItem danger disabled={!saved} onSelect={() => void deleteOpenSession()}>
          <Trash2 />
          Delete…
        </MenuItem>
      </MenuContent>
    </Menu>
  );
}
