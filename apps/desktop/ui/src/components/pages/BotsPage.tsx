import { Ellipsis, Laptop, Plus, Server, Settings, Star, Trash2 } from "lucide-react";
import { useEffect, useState } from "react";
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
import "./bot-gallery.css";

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
  const q = query.trim().toLowerCase();
  // The primary bot comes first.
  const shown = bots
    .filter((b) => !q || b.name.toLowerCase().includes(q) || b.purpose.toLowerCase().includes(q))
    .sort((a, b) => Number(!!b.primary) - Number(!!a.primary));
  return (
    <PageWrap>
      <PageHead
        title="Bots"
        sub={<p className="m-0 text-[12.5px] text-text-3">{plural(bots.length, "bot", "bots")}</p>}
      >
        <Button variant="primary" onClick={openBotDialog}>
          <Plus />
          New bot
        </Button>
      </PageHead>
      {!!bots.length && <SearchBox value={query} onChange={setQuery} label="Search bots" />}
      {q && !shown.length ? (
        <p className="m-0 p-1.5 text-text-3">No bots match.</p>
      ) : (
        <div className="grid grid-cols-[repeat(auto-fill,minmax(min(100%,260px),1fr))] gap-3">
          {shown.map((b) => (
            <BotCard key={b.id} b={b} workbench={b.workbench ? titles[b.workbench] || b.workbench : "None"} />
          ))}
          {!q && (
            <button
              type="button"
              onClick={openBotDialog}
              className="flex min-h-[150px] flex-col items-center justify-center gap-2 rounded-md border border-dashed border-border-strong bg-transparent text-[13px] text-text-2 transition-colors hover:border-text-3 hover:text-text"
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
      className="bot-gallery-card relative flex min-w-0 cursor-pointer flex-col gap-2.5 rounded-xl border border-border bg-bg p-3.5 transition-colors hover:border-border-strong hover:bg-side focus-visible:outline focus-visible:outline-text"
    >
      <div className="absolute right-3 top-3">
        <BotMenu b={b} />
      </div>
      <div className="flex min-w-0 items-center gap-3">
        <BotPicture name={b.name} picture={b.picture} dim={b.paused || b.offline} size="card" />
        <div className="min-w-0 flex-1">
          <div className="flex min-w-0 items-center gap-1.5 pr-5">
            <span className="truncate text-card-title" title={b.name}>
              {b.name}
            </span>
            {b.primary && (
              <Tip label="Primary bot">
                <Star role="img" aria-label="Primary bot" className="size-[13px] shrink-0 fill-current text-text-2" />
              </Tip>
            )}
          </div>
          <p className="mb-0 mt-1 line-clamp-3 text-[13px] leading-[1.4] text-text-2" title={b.purpose}>
            {b.purpose}
          </p>
        </div>
      </div>
      <dl className="m-0 mt-auto grid grid-cols-[82px_minmax(0,1fr)] gap-x-2 gap-y-1 text-[12px]">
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
      <div className="flex min-w-0 items-center gap-1.5 border-t border-border pt-2 text-[11.5px] text-text-3">
        <span className="min-w-0 flex-1 truncate">Last active {ago(b.last_active)}</span>
        {b.offline && <Tag>offline</Tag>}
        {b.paused && <Tag>paused</Tag>}
      </div>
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
