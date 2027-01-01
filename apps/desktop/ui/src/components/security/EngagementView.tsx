import { workspaceKey } from "@/lib/workspace";
// The Security workbench's Engagement (view "engagement", the app's own; store/security.ts): the project's
// engagement.md as a page. Edit opens the file; the agent writes it too, and Leeway stops any of its tool calls that
// names a target the file lists as out of scope.
import { Pencil, Plus } from "lucide-react";
import { useEffect, type ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Empty } from "@/components/ui/misc";
import { Markdown } from "@/lib/markdown";
import { useApp } from "@/store/app";
import { createEngagement, loadEngagement, useSec } from "@/store/security";
import { toast } from "@/store/toast";
import { openFileTab } from "@/store/workbench";

export function EngagementView() {
  const e = useSec((s) => s.engagement);
  const error = useSec((s) => s.error);
  const project = useApp(workspaceKey);

  useEffect(() => {
    void loadEngagement();
  }, [project]);

  if (!project)
    return (
      <Pad>
        <Empty>An engagement belongs to a project. Open a chat in a security project to see its engagement.</Empty>
      </Pad>
    );
  if (error && !e)
    return (
      <Pad>
        <Empty>{error}</Empty>
      </Pad>
    );
  if (!e)
    return (
      <Pad>
        <Empty>Loading…</Empty>
      </Pad>
    );
  if (!e.text.trim())
    return (
      <Pad>
        <Empty>No engagement.md yet.</Empty>
        <Button
          variant="primary"
          size="sm"
          className="mt-3"
          onClick={async () => {
            try {
              const r = await createEngagement();
              await openFileTab(0, r.file);
            } catch (err) {
              toast(String(err));
            }
          }}
        >
          <Plus /> Create engagement.md
        </Button>
      </Pad>
    );
  return (
    <Pad>
      <div className="flex justify-end">
        <Button size="sm" onClick={() => void openFileTab(0, e.file)}>
          <Pencil /> Edit
        </Button>
      </div>
      <Markdown text={e.text} />
    </Pad>
  );
}

const Pad = ({ children }: { children: ReactNode }) => (
  <div className="h-full overflow-y-auto px-4 pb-4 pt-3">{children}</div>
);

// A host name, URL, range or repository that may wrap only after its dots, slashes and colons, not mid-word.
export function breakable(v: string): ReactNode[] {
  // Not a lookbehind split: older Safari (the oldest webview the app supports) can't parse one.
  const out: ReactNode[] = [];
  v.split(/([./:])/).forEach((part, i) => {
    out.push(part);
    if (i % 2) out.push(<wbr key={i} />);
  });
  return out;
}
