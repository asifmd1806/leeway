import { Activity, Ellipsis, LayoutGrid, Laptop, Plus, Server, Settings, Star, Trash2 } from "lucide-react";
import { useEffect, useState } from "react";
import { MissionControl } from "@/components/bots/MissionControl";
import { BotPicture } from "@/components/bots/BotPicture";
import { Button } from "@/components/ui/button";
import { Menu, MenuContent, MenuItem, MenuSep, MenuTrigger } from "@/components/ui/menu";
import { Tag } from "@/components/ui/misc";
import { Tip } from "@/components/ui/tip";
import { ago, folderLabel, plural } from "@/lib/format";
import { invoke } from "@/lib/transport";
import type { Bot, Catalog } from "@/lib/types";
import { openBot, removeBot, setPrimaryBot, showPage, useApp } from "@/store/app";
import { PageHead, PageWrap, SearchBox } from "./common";

export const openBotDialog = () => useApp.setState({ botDialog: true });

// The installed workbenches' titles, by name.
function useWorkbenchTitles() {
  const [titles, setTitles] = useState<Record<string, string>>({});
  useEffect(() => {
    invoke<Catalog>("list_workbenches")
      .then((c) => setTitles(Object.fromEntries(c.workbenches.map((w) => [w.name, w.title || w.name]))))
      .catch(() => setTitles({}));
  }, []);
  return titles;
}

// Every bot, as cards: what it's for, where it runs and its workbench. A card opens the bot's chat; its ⋯ menu opens
// its settings, makes it the primary bot (the bot the shortcut talks to) or removes it.
export function BotsPage() {
  const bots = useApp((s) => s.bots);
  const titles = useWorkbenchTitles();
  const [query, setQuery] = useState("");
  const [overview, setOverview] = useState(false);
  const q = query.trim().toLowerCase();
  // The primary bot comes first.
  const shown = bots
    .filter((b) => !q || b.name.toLowerCase().includes(q) || b.purpose.toLowerCase().includes(q))
    .sort((a, b) => Number(!!b.primary) - Number(!!a.primary));
  return (
    <PageWrap wide={overview}>
      <PageHead
        title={overview ? "Mission Control" : "Bots"}
        sub={<p className="m-0 text-[12.5px] text-text-3">{plural(bots.length, "bot", "bots")}</p>}
      >
        <Button variant="ghost" aria-pressed={overview} onClick={() => setOverview(!overview)}>
          {overview ? <LayoutGrid /> : <Activity />}
          {overview ? "Bot gallery" : "Mission Control"}
        </Button>
        <Button variant="primary" onClick={openBotDialog}>
          <Plus />
          New bot
        </Button>
      </PageHead>
      {!overview && !!bots.length && <SearchBox value={query} onChange={setQuery} label="Search bots" />}
      {overview ? (
        <MissionControl bots={bots} />
      ) : q && !shown.length ? (
        <p className="m-0 p-1.5 text-text-3">No bots match.</p>
      ) : (
        <div className="grid grid-cols-[repeat(auto-fill,minmax(260px,1fr))] gap-3">
          {shown.map((b) => (
            <BotCard key={b.id} b={b} workbench={b.workbench ? titles[b.workbench] || b.workbench : "None"} />
          ))}
          {!q && (
            <button
              type="button"
              onClick={openBotDialog}
              className="flex min-h-[150px] flex-col items-center justify-center gap-1.5 rounded-md border border-dashed border-border-strong bg-transparent text-[13px] text-text-2 transition-colors hover:border-text-3 hover:text-text"
            >
              <Plus className="size-4" />
              New bot
            </button>
          )}
        </div>
      )}
    </PageWrap>
  );
}

function BotCard({ b, workbench }: { b: Bot; workbench: string }) {
  const open = () => void openBot(b.id);
  return (
    <div
      role="link"
      tabIndex={0}
      onClick={open}
      onKeyDown={(e) => {
        if (e.key === "Enter" && e.target === e.currentTarget) open();
      }}
      className="flex min-w-0 cursor-pointer flex-col gap-3 rounded-md border border-border bg-bg px-4 pb-3 pt-4 transition-colors hover:border-border-strong hover:bg-side"
    >
      <div className="flex min-w-0 items-center gap-3">
        <BotPicture name={b.name} picture={b.picture} dim={b.paused || b.offline} />
        <span className="flex min-w-0 flex-1 items-center gap-1.5">
          <span className="truncate text-[14.5px] font-semibold">{b.name}</span>
          {b.primary && (
            <Tip label="Primary bot">
              <Star role="img" aria-label="Primary bot" className="size-[13px] shrink-0 fill-current text-text-2" />
            </Tip>
          )}
        </span>
        {b.offline && <Tag>offline</Tag>}
        {b.paused && <Tag>paused</Tag>}
        <BotMenu b={b} />
      </div>
      <p className="m-0 line-clamp-3 text-[13px] leading-[1.5] text-text-2">{b.purpose}</p>
      <dl className="m-0 grid grid-cols-[96px_1fr] gap-x-2 gap-y-1.5 text-[12.5px]">
        <dt className="text-text-3">Runs on</dt>
        <dd className="m-0 flex min-w-0 items-center gap-1.5" title={folderLabel(b.workdir)}>
          {b.workdir.kind === "ssh" ? (
            <Server className="size-[13px] shrink-0 text-text-3" />
          ) : (
            <Laptop className="size-[13px] shrink-0 text-text-3" />
          )}
          <span className="truncate">{b.workdir.kind === "ssh" ? b.workdir.host : "This computer"}</span>
        </dd>
        <dt className="text-text-3">Workbench</dt>
        <dd className="m-0 truncate">{workbench}</dd>
      </dl>
      <div className="border-t border-border pt-2.5 text-[12px] text-text-3">Active {ago(b.last_active)}</div>
    </div>
  );
}

// A bot's ⋯ menu on its card. Clicks in it stop here, so they don't also open the bot's chat (React passes a menu
// item's click up through its portal to the card).
function BotMenu({ b }: { b: Bot }) {
  return (
    <span className="contents" onClick={(e) => e.stopPropagation()}>
      <Menu>
        <Tip label="More">
          <MenuTrigger asChild>
            <Button
              variant="ghost"
              size="icon"
              aria-label={`More for ${b.name}`}
              className="-my-1 -mr-1.5 p-1"
              onKeyDown={(e) => e.stopPropagation()}
            >
              <Ellipsis />
            </Button>
          </MenuTrigger>
        </Tip>
        <MenuContent>
          <MenuItem onSelect={() => showPage({ kind: "bot", id: b.id, tab: "Settings" })}>
            <Settings />
            Settings
          </MenuItem>
          {!b.primary && (
            <MenuItem onSelect={() => void setPrimaryBot(b.id)}>
              <Star />
              Make primary
            </MenuItem>
          )}
          <MenuSep />
          <MenuItem onSelect={() => void removeBot(b)}>
            <Trash2 />
            Remove
          </MenuItem>
        </MenuContent>
      </Menu>
    </span>
  );
}
