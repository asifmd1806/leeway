// A task's artifact in a dialog: the artifact's viewer on the left, the task's conversation on the right with its
// message box at the foot, so the person can talk about the file and ask for changes to it. Opened from a picture in a
// task's row or head (TaskArtifacts).

import { X } from "lucide-react";
import { Dialog as D } from "radix-ui";
import { ArtifactView } from "@/components/side/Artifacts";
import { ChatTab } from "@/components/side/ChatTab";
import { Button } from "@/components/ui/button";
import { openTaskArtifact, useTaskArtifact } from "./TaskArtifacts";

export function TaskArtifactDialog() {
  const art = useTaskArtifact((s) => s.art);
  return (
    <D.Root open={!!art} onOpenChange={(o) => !o && openTaskArtifact(null)}>
      <D.Portal>
        <D.Overlay className="backdrop fixed inset-0 z-30 bg-[var(--backdrop)]" />
        {art && (
          <D.Content className="modal fixed left-1/2 top-1/2 z-30 flex h-[min(88vh,900px)] w-[min(1280px,calc(100vw-48px))] -translate-x-1/2 -translate-y-1/2 overflow-hidden rounded-lg border border-border-strong bg-bg shadow-pop outline-none">
            <D.Title className="sr-only">{art.title}</D.Title>
            <D.Description className="sr-only">{art.title}, beside the task's conversation</D.Description>
            <div className="flex min-w-0 flex-1 flex-col">
              <ArtifactView a={art} ask={false} />
            </div>
            <div className="flex w-[min(440px,42%)] shrink-0 flex-col border-l border-border">
              <div className="flex shrink-0 justify-end px-2 py-1.5">
                <D.Close asChild>
                  <Button variant="ghost" size="icon" aria-label="Close">
                    <X />
                  </Button>
                </D.Close>
              </div>
              <div className="min-h-0 flex-1">
                <ChatTab key={art.made_by.session} id={art.made_by.session} bare about={art} />
              </div>
            </div>
          </D.Content>
        )}
      </D.Portal>
    </D.Root>
  );
}
