// The line above a diff view's files: how many review threads are open, Show resolved, and Send to agent, which sends
// the open threads with something new from the person to the session as one message. Given the files the view shows,
// it also lists the threads on other files (a file whose changes were undone or committed), so none goes missing.

import { Send } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Tip } from "@/components/ui/tip";
import { plural } from "@/lib/format";
import { useApp } from "@/store/app";
import { sendToAgent, setShowResolved, useReview, useReviewThreads, type DiffSpec } from "@/store/review";
import { OutdatedThread, Thread } from "./Thread";

export function ReviewBar({ diff, files }: { diff: DiffSpec; files?: string[] }) {
  const view = useReviewThreads(diff);
  const showResolved = useReview((s) => s.showResolved);
  const sending = useReview((s) => s.sending);
  const busy = useApp((s) => s.busy);
  if (view.error) return <p className="m-0 text-[12px] text-text-3">Review comments can't be shown: {view.error}</p>;
  const others = files
    ? view.all.filter((p) => !files.includes(p.thread.anchor.path) && !files.includes(p.thread.anchor.old_path || ""))
    : [];
  const why = busy
    ? "Wait for the agent to finish its turn"
    : !view.unsent
      ? "Nothing new to send"
      : "Send the comments to the agent as one message";
  return (
    <div className="flex min-w-0 flex-wrap items-center gap-x-2.5 gap-y-1 text-[12px] text-text-2">
      <span>{view.open ? plural(view.open, "open comment thread", "open comment threads") : "No open comments"}</span>
      <label className="flex items-center gap-1 text-text-3">
        <input type="checkbox" checked={showResolved} onChange={(e) => setShowResolved(e.target.checked)} />
        Show resolved
      </label>
      <Tip label={why}>
        <span className="ml-auto">
          <Button
            size="sm"
            variant={view.unsent ? "primary" : "outline"}
            disabled={!view.unsent || busy || sending}
            onClick={() => void sendToAgent(diff)}
          >
            <Send />
            {view.unsent ? `Send ${view.unsent} to agent` : "Send to agent"}
          </Button>
        </span>
      </Tip>
      {others.length > 0 && (
        <div className="flex w-full flex-col gap-2 pt-1">
          <div className="text-[11px] font-semibold uppercase tracking-[.07em] text-text-3">
            On files not in this diff
          </div>
          {others.map((p) =>
            p.place.state === "outdated" ? (
              <OutdatedThread key={p.thread.id} p={p} />
            ) : (
              <div key={p.thread.id} className="flex flex-col gap-1">
                <div className="text-[11.5px] text-text-3">
                  <span className="font-code text-text-2">{p.thread.anchor.path}</span>, line{" "}
                  {p.place.start === p.place.end ? p.place.start : `${p.place.start}–${p.place.end}`} (
                  {p.thread.anchor.side})
                </div>
                <Thread p={p} />
              </div>
            ),
          )}
        </div>
      )}
    </div>
  );
}
