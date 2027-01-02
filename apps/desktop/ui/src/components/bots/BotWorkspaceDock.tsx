import { Brain, CalendarClock, ChartNoAxesColumn, Package, Settings, X } from "lucide-react";
import { useEffect, useId, useRef, useState } from "react";
import { BotMemory } from "@/components/bots/BotMemory";
import { BotRoutines } from "@/components/bots/BotViews";
import { BotSettings } from "@/components/bots/BotSettings";
import { ProjectArtifacts } from "@/components/pages/ProjectArtifacts";
import { ProjectUsage } from "@/components/pages/ProjectUsage";
import { SpaceToolIcon } from "@/components/spaces/SpaceToolIcon";
import { useWorkspaceDockPosition } from "@/components/spaces/useWorkspaceDockPosition";
import { Button } from "@/components/ui/button";
import { Dialog } from "@/components/ui/dialog";
import { Tip } from "@/components/ui/tip";
import type { Bot } from "@/lib/types";
import { useApp } from "@/store/app";
import { toast } from "@/store/toast";
import "@/components/spaces/space-workspace-dock.css";

function CanvasIcon({ className }: { className?: string }) {
  return <SpaceToolIcon name="canvas" className={`${className || ""} bot-canvas-icon`} />;
}

const tools = [
  { id: "routines", label: "Routines", icon: CalendarClock, color: "skills" },
  { id: "memory", label: "Memory", icon: Brain, color: "memory" },
  { id: "canvas", label: "Canvas", icon: CanvasIcon, color: "canvas" },
  { id: "artifacts", label: "Artifacts", icon: Package, color: "artifacts" },
  { id: "usage", label: "Usage", icon: ChartNoAxesColumn, color: "canvas" },
  { id: "settings", label: "Settings", icon: Settings, color: "settings" },
] as const;
type Tool = (typeof tools)[number]["id"];
const modalTool = (tool: Tool | null) => tool === "settings";

// Only the bot's durable main conversation mounts these scoped tools. The
// existing resource components own all reads/writes; the dock never grants
// permissions, changes the worker, or replaces the conversation.
export function BotWorkspaceDock({ bot }: { bot: Bot }) {
  const [open, setOpen] = useState<Tool | null>(null);
  const [dirty, setDirty] = useState(false);
  const activity = useApp((s) => s.activityOpen);
  const root = useRef<HTMLDivElement>(null);
  const panel = useRef<HTMLElement>(null);
  const { grip } = useWorkspaceDockPosition(root, panel, open);
  const triggers = useRef<Partial<Record<Tool, HTMLButtonElement | null>>>({});
  const titleId = useId();
  const panelId = useId();
  const current = tools.find((t) => t.id === open);
  const isModal = modalTool(open);
  // A host change can retain the bot ID. Remount its resource view so no old host rows or pending requests survive.
  const resourceKey = JSON.stringify([bot.id, bot.workdir.kind, bot.workdir.host, bot.workdir.path]);
  const close = () => {
    if (open === "memory" && dirty) {
      toast("Save or cancel the memory edit before closing.");
      return;
    }
    const tool = open;
    setOpen(null);
    if (tool) requestAnimationFrame(() => triggers.current[tool]?.focus());
  };
  useEffect(() => {
    if (open && !isModal) panel.current?.focus();
  }, [open, isModal]);
  return (
    <div
      ref={root}
      className="space-workspace-tools bot-workspace-tools"
      style={activity ? { display: "none" } : undefined}
      onKeyDown={(e) => {
        if (open === "memory" && dirty && (e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") {
          e.preventDefault();
          e.stopPropagation();
          return;
        }
        if (!isModal && open && e.key === "Escape" && !e.defaultPrevented && !e.nativeEvent.isComposing) {
          e.preventDefault();
          e.stopPropagation();
          close();
        }
      }}
    >
      <div className="space-workspace-dock" role="group" aria-label={`${bot.name} tools`}>
        {grip}
        {tools.map(({ id, label, icon: Icon, color }) => (
          <Tip key={id} label={label} side="left" delay={250}>
            <button
              type="button"
              className="space-workspace-dock-button"
              ref={(el) => {
                triggers.current[id] = el;
              }}
              aria-label={label}
              aria-expanded={open === id}
              aria-controls={open === id && !isModal ? panelId : undefined}
              aria-haspopup={modalTool(id) ? "dialog" : undefined}
              onClick={() => {
                if (open === id) close();
                else if (open === "memory" && dirty) toast("Save or cancel the memory edit before switching tools.");
                else setOpen(id);
              }}
            >
              <Icon className={`space-tool-icon space-tool-icon--${color}`} aria-hidden />
            </button>
          </Tip>
        ))}
      </div>
      {current && !isModal && (
        <section
          ref={panel}
          role="dialog"
          aria-modal={false}
          tabIndex={-1}
          id={panelId}
          aria-labelledby={titleId}
          className={`space-workspace-panel bot-workspace-panel ${open === "memory" || open === "artifacts" || open === "canvas" ? "bot-workspace-panel--wide" : ""}`}
        >
          <header className="flex shrink-0 items-center gap-2.5">
            <span className="space-workspace-heading-icon">
              <current.icon className={`space-tool-icon space-tool-icon--${current.color}`} aria-hidden />
            </span>
            <div className="min-w-0 flex-1">
              {open !== "canvas" && (
                <div className="truncate text-[10px] uppercase tracking-[0.07em] text-text-3">{bot.name}</div>
              )}
              <h2 id={titleId} className="m-0 text-[20px] font-[650] leading-tight tracking-[-.03em]">
                {current.label}
              </h2>
            </div>
            <Button
              variant="outline"
              size="act"
              className="w-8 shrink-0"
              aria-label={`Close ${current.label}`}
              onClick={close}
            >
              <X />
            </Button>
          </header>
          <div className="space-workspace-panel-content">
            {bot.offline && !(open === "memory" && dirty) ? (
              <p className="m-0 text-[12px] text-text-3">This bot's machine is offline.</p>
            ) : open === "routines" ? (
              <BotRoutines b={bot} />
            ) : open === "memory" ? (
              <>
                {bot.offline && (
                  <p className="text-[12px] text-text-3">
                    Reconnect the bot's machine before saving. Your edit has been kept.
                  </p>
                )}
                <BotMemory b={bot} onEditingChange={setDirty} compact />
              </>
            ) : open === "canvas" || open === "artifacts" ? (
              <ProjectArtifacts
                key={`${resourceKey}:${open}`}
                p={bot}
                scope={{ project: bot.id }}
                compact
                collection={open === "canvas" ? "canvas" : "files"}
              />
            ) : (
              <ProjectUsage project={bot.id} who="bot" />
            )}
          </div>
        </section>
      )}
      {current && isModal && (
        <Dialog
          open
          onClose={close}
          title={`${bot.name} · ${current.label}`}
          className="h-[min(88dvh,780px)] max-h-[calc(100dvh-32px)] w-[min(940px,calc(100vw-32px))]"
        >
          {bot.offline ? (
            <p className="m-0 text-[13px] text-text-3">Connect this bot's machine to view its resources.</p>
          ) : (
            <BotSettings b={bot} />
          )}
        </Dialog>
      )}
    </div>
  );
}
