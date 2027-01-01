import { Bell } from "lucide-react";
import { DropdownMenu } from "radix-ui";
import { BotPicture } from "@/components/bots/BotPicture";
import { Button } from "@/components/ui/button";
import { Menu, MenuHeading, MenuTrigger } from "@/components/ui/menu";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { navigationIconClass } from "@/lib/navigationIcons";
import { ago } from "@/lib/format";
import { useApp } from "@/store/app";
import { markRead, openNotification, useNotes } from "@/store/notifications";
import { RAIL_TIP_DELAY, railButtonClass, RailName, railTip } from "./railParts";
import { Badge } from "./Threads";

const oneLine = (t: string) => t.replace(/\s+/g, " ").trim();

// The rail's bell: what bots told the person, newest first, with the unread count. An item opens the chat, task or
// routine run it came from.
export function NotificationsRailButton({ expanded }: { expanded: boolean }) {
  const { items, unread } = useNotes();
  const bots = useApp((s) => s.bots);
  const label = unread ? `Notifications, ${unread} unread` : "Notifications";
  return (
    <Menu>
      <Tip
        label={expanded ? null : railTip("Notifications", unread ? String(unread) : undefined)}
        side="right"
        delay={RAIL_TIP_DELAY}
      >
        <MenuTrigger asChild>
          <Button variant="ghost" size="rail" aria-label={label} className={cn("relative", railButtonClass(expanded))}>
            <Bell className={navigationIconClass("rose")} />
            {expanded && <RailName name="Notifications" />}
            <Badge n={unread} inline={expanded} />
          </Button>
        </MenuTrigger>
      </Tip>
      <DropdownMenu.Portal>
        <DropdownMenu.Content
          side="right"
          align="start"
          sideOffset={6}
          collisionPadding={8}
          className="float z-40 flex w-[min(380px,calc(100vw-24px))] max-h-[var(--radix-dropdown-menu-content-available-height)] flex-col overflow-y-auto rounded-md border border-border-strong bg-bg p-[5px] shadow-pop"
        >
          <div className="flex items-center">
            <MenuHeading>Notifications</MenuHeading>
            {!!unread && (
              <button
                type="button"
                onClick={() => void markRead()}
                className="ml-auto mr-1.5 rounded-sm px-1.5 py-0.5 text-[12px] text-text-2 hover:bg-surface-2 hover:text-text"
              >
                Mark all read
              </button>
            )}
          </div>
          {!items.length && <p className="m-0 px-2.5 pb-2 pt-0.5 text-[12.5px] text-text-3">No notifications.</p>}
          {items.map((n) => {
            const bot = bots.find((b) => b.id === n.bot);
            return (
              <DropdownMenu.Item
                key={n.id}
                onSelect={() => openNotification(n)}
                className="flex cursor-pointer select-none gap-2.5 rounded-sm px-2.5 py-[7px] outline-none data-[highlighted]:bg-surface-2"
              >
                <span className="pt-px">
                  <BotPicture name={bot?.name || n.bot_name} picture={bot?.picture} size="sm" />
                </span>
                <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                  <span className="flex items-baseline gap-2">
                    <span className={cn("truncate text-[13px]", n.read ? "text-text-2" : "font-semibold")}>
                      {n.title}
                    </span>
                    {!n.read && (
                      <span aria-label="Unread" className="size-1.5 shrink-0 self-center rounded-full bg-text" />
                    )}
                  </span>
                  {n.body && <span className="truncate text-[12px] text-text-2">{oneLine(n.body)}</span>}
                  <span className="text-[11.5px] text-text-3">
                    {n.priority === "urgent" && <span className="font-semibold text-text-2">Urgent · </span>}
                    {bot?.name || n.bot_name} · {ago(n.at)}
                  </span>
                </span>
              </DropdownMenu.Item>
            );
          })}
        </DropdownMenu.Content>
      </DropdownMenu.Portal>
    </Menu>
  );
}
