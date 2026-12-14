import { Download, Monitor } from "lucide-react";
import type { ReactNode } from "react";
import { Dialog } from "@/components/ui/dialog";
import { dismissChrome, pickChrome, useBrowser } from "@/store/browser";

// Which Chrome the browser runs, asked the first time it's needed (a new tab, or the agent's first browser tool): the
// one on this computer, or a download. Settings > Browser > Chrome changes it later.
export function ChromeDialog() {
  const open = useBrowser((s) => s.choosing);
  const system = useBrowser((s) => s.system);
  const usable = !!system && !system.problem;
  const line = !system ? "Not found" : system.problem || (system.version ? `Chrome ${system.version}` : "");
  return (
    <Dialog open={open} onClose={dismissChrome} title="Which Chrome should the browser use?" className="w-[min(440px,calc(100vw-32px))]">
      <div className="flex flex-col gap-2">
        <Option icon={<Monitor />} label="Chrome on this computer" detail={line} disabled={!usable} onPick={() => void pickChrome("system")} />
        <Option icon={<Download />} label="Download Chrome" onPick={() => void pickChrome("download")} />
      </div>
    </Dialog>
  );
}

function Option({ icon, label, detail, disabled, onPick }: { icon: ReactNode; label: string; detail?: string; disabled?: boolean; onPick: () => void }) {
  return (
    <button
      type="button"
      disabled={disabled}
      onClick={onPick}
      className="flex items-center gap-3 rounded-md border border-border-strong bg-bg px-3.5 py-3 text-left transition-colors duration-100 hover:enabled:bg-surface disabled:opacity-50 [&_svg]:size-[18px] [&_svg]:shrink-0 [&_svg]:text-text-2"
    >
      {icon}
      <span className="flex-1 text-[13.5px] font-medium">{label}</span>
      {detail && <span className="text-[12.5px] text-text-3">{detail}</span>}
    </button>
  );
}
