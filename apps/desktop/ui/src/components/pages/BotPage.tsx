import { MessageSquare, Pause, Play, Trash2 } from "lucide-react";
import { useState } from "react";
import { BotMemory } from "@/components/bots/BotMemory";
import { BotPicture } from "@/components/bots/BotPicture";
import { BotSettings } from "@/components/bots/BotSettings";
import { Button } from "@/components/ui/button";
import { Tag } from "@/components/ui/misc";
import { cn } from "@/lib/cn";
import type { Bot } from "@/lib/types";
import { call, openBot, refreshProjects, removeBot, showPage } from "@/store/app";
import { BackButton } from "./common";
import { ProjectArtifacts } from "./ProjectArtifacts";
import { ProjectUsage } from "./ProjectUsage";

const TABS = ["Memory", "Library", "Usage", "Settings"] as const;
type BotTab = (typeof TABS)[number];

// One bot: its picture, name and purpose, then its own memory, its library (the artifacts its chat, tasks and routine
// runs kept) and its settings. Its tasks and routines show in its chat's side panel (see BotTasks).
export function BotPage({ b, tab: start }: { b: Bot; tab?: BotTab }) {
  const [tab, setTab] = useState<BotTab>(start ?? "Memory");
  return (
    <div className="min-w-0 flex-1 overflow-y-auto px-8 pb-10 pt-6 max-[700px]:px-4" aria-live="polite">
      <div className="mx-auto flex max-w-[1080px] flex-col gap-4">
        <BackButton onClick={() => showPage({ kind: "bots" })}>All bots</BackButton>
        <header className="flex flex-wrap items-center gap-3">
          <BotPicture name={b.name} picture={b.picture} dim={b.paused || b.offline} />
          <div className="flex min-w-0 flex-1 flex-col gap-1">
            <div className="flex min-w-0 items-center gap-2">
              <h1 className="m-0 truncate text-page-title">{b.name}</h1>
              {b.primary && <Tag>primary</Tag>}
              {b.offline && <Tag>offline</Tag>}
              {b.paused && <Tag>paused</Tag>}
            </div>
            <p className="m-0 line-clamp-2 text-[14px] text-text-2">{b.purpose}</p>
          </div>
          <Button
            onClick={() =>
              void call("update_bot", { id: b.id, paused: !b.paused }).finally(() => void refreshProjects())
            }
          >
            {b.paused ? <Play /> : <Pause />}
            {b.paused ? "Resume" : "Pause"}
          </Button>
          <Button variant="danger" onClick={() => void removeBot(b)}>
            <Trash2 />
            Delete
          </Button>
          <Button onClick={() => void openBot(b.id)}>
            <MessageSquare />
            Open chat
          </Button>
        </header>
        <div role="tablist" aria-label={`${b.name}'s pages`} className="flex gap-1 border-b border-border">
          {TABS.map((t) => (
            <button
              key={t}
              type="button"
              role="tab"
              aria-selected={tab === t}
              onClick={() => setTab(t)}
              className={cn(
                "-mb-px border-b-2 px-3 pb-2 pt-1",
                tab === t ? "border-text font-medium" : "border-transparent text-text-2 hover:text-text",
              )}
            >
              {t}
            </button>
          ))}
        </div>
        {tab === "Memory" && <BotMemory b={b} />}
        {tab === "Library" && <ProjectArtifacts p={b} scope={{ project: b.id }} />}
        {tab === "Usage" && <ProjectUsage project={b.id} who="bot" />}
        {tab === "Settings" && <BotSettings b={b} />}
      </div>
    </div>
  );
}
