// Leeway's version, at the foot of Settings' list of sections, and in release builds of the desktop app the way to
// update it: check for a newer release, then install it, which starts Leeway again (see store/update.ts).

import { Button } from "@/components/ui/button";
import { canInstall, isInstalling, useUpdate } from "@/store/update";

export function Version({ version }: { version: string }) {
  const { offered, available, step, check, install } = useUpdate();
  return (
    <div className="flex flex-col items-start gap-1 px-5 pb-4 text-[11.5px] text-text-3 max-[720px]:hidden">
      <div>Leeway {version}</div>
      {offered && (
        <>
          {step.kind === "checking" && <div>Checking…</div>}
          {step.kind === "latest" && <div>Up to date</div>}
          {step.kind === "failed" && (
            <div className="break-words" title={step.error}>
              {step.error}
            </div>
          )}
          {step.kind !== "checking" && !isInstalling(step) && (
            <Button variant="link" className="text-[11.5px]" onClick={() => void check()}>
              Check for updates
            </Button>
          )}
          {available && canInstall(step) && (
            <Button size="sm" variant="primary" onClick={() => void install()}>
              {step.kind === "failed" ? "Retry install" : "Install"} {available.version}
            </Button>
          )}
          {available && canInstall(step) && <div>Installing restarts Leeway.</div>}
          {step.kind === "downloading" && (
            <div>
              Downloading {step.version}
              {step.percent !== null && ` · ${step.percent}%`}
            </div>
          )}
          {step.kind === "installing" && <div>Installing {step.version}…</div>}
        </>
      )}
    </div>
  );
}
