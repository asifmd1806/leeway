import { Ellipsis, ListChecks, Plus, Settings, Star, Trash2 } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Menu, MenuContent, MenuItem, MenuSep, MenuTrigger } from "@/components/ui/menu";
import { Tip } from "@/components/ui/tip";
import type { Bot } from "@/lib/types";
import { removeBot, setPrimaryBot, showPage, useApp } from "@/store/app";
import { PageHead, PageWrap } from "./common";
import { openBotTasks } from "@/store/workbench";
import { BotOverview } from "./RosterOverviews";

export const openBotDialog = () => useApp.setState({ botDialog: true });

export function BotsPage() {
  return (
    <PageWrap>
      <PageHead title="Bots">
        <Button variant="primary" onClick={openBotDialog}>
          <Plus />
          New bot
        </Button>
      </PageHead>
      <BotOverview />
    </PageWrap>
  );
}

export function BotMenu({ b }: { b: Bot }) {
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
          <MenuItem disabled={b.offline} onSelect={() => void openBotTasks(b.id).catch(() => {})}>
            <ListChecks />
            Tasks
          </MenuItem>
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
