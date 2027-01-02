import { ArrowDownToLine, RefreshCw } from "lucide-react";
import { Popover } from "radix-ui";
import { Button } from "@/components/ui/button";
import { canInstall, isInstalling, useUpdate } from "@/store/update";

export function UpdateIndicator() {
  const { available, offered, step, check, install } = useUpdate();
  if (!offered || !available) return null;
  const busy = isInstalling(step);
  const label =
    step.kind === "downloading"
      ? "Downloading update"
      : step.kind === "installing"
        ? "Installing update"
        : "Update available";
  const pending = step.kind === "checking" || busy;
  return (
    <Popover.Root>
      <Popover.Trigger asChild>
        <button
          type="button"
          aria-label={`${label}: Leeway ${available.version}`}
          title={`${label}: Leeway ${available.version}`}
          className="appearance-pane flex h-7 shrink-0 items-center gap-1.5 rounded-full border border-border bg-bg px-2.5 text-[12px] font-semibold text-text hover:bg-surface-2 max-[900px]:size-7 max-[900px]:justify-center max-[900px]:p-0"
        >
          {pending ? (
            <RefreshCw className="size-3.5 animate-spin motion-reduce:animate-none" />
          ) : (
            <ArrowDownToLine className="size-3.5" />
          )}
          <span className="max-[900px]:hidden">{label}</span>
        </button>
      </Popover.Trigger>
      <Popover.Portal>
        <Popover.Content
          aria-label="App update"
          align="end"
          sideOffset={6}
          collisionPadding={8}
          className="float z-40 flex w-[min(436px,calc(100vw-24px))] flex-col gap-3 rounded-lg border border-border-strong bg-bg p-4 shadow-pop"
        >
          <div className="flex flex-col gap-1 border-b border-border pb-3">
            <h2 className="m-0 text-[16px] font-semibold">Leeway {available.version}</h2>
            <span className="text-[12px] text-text-3" role="status">
              {step.kind === "checking"
                ? "Checking for updates…"
                : step.kind === "downloading"
                  ? `Downloading…${step.percent === null ? "" : ` ${step.percent}%`}`
                  : step.kind === "installing"
                    ? "Installing…"
                    : step.kind === "failed"
                      ? "Update needs attention"
                      : "Available to install"}
            </span>
          </div>
          {step.kind === "downloading" && (
            <div
              role="progressbar"
              aria-label="Update download"
              aria-valuemin={0}
              aria-valuemax={100}
              aria-valuenow={step.percent ?? undefined}
              className="h-1.5 overflow-hidden rounded-full bg-border"
            >
              <div
                className={
                  step.percent === null
                    ? "h-full w-1/3 animate-pulse motion-reduce:animate-none rounded-full bg-text-2"
                    : "h-full rounded-full bg-text-2"
                }
                style={step.percent === null ? undefined : { width: `${step.percent}%` }}
              />
            </div>
          )}
          {step.kind === "failed" && (
            <p
              role="alert"
              className="m-0 max-h-[112px] overflow-auto break-words rounded-md border border-border px-3 py-2 text-[12px] text-text-2"
            >
              {step.error}
            </p>
          )}
          <section aria-label="Release notes" className="flex flex-col gap-1.5">
            <h3 className="m-0 text-[13px] font-semibold">What's new</h3>
            <p className="m-0 max-h-[220px] overflow-auto whitespace-pre-wrap break-words text-[12px] leading-relaxed text-text-2">
              {available.notes ?? "Release notes are not included with this update."}
            </p>
          </section>
          <div className="flex flex-col gap-2 border-t border-border pt-3">
            <p className="m-0 text-[11.5px] text-text-3">Installing restarts Leeway.</p>
            <div className="flex items-center justify-between gap-2">
              <Popover.Close asChild>
                <Button>Later</Button>
              </Popover.Close>
              {!pending && step.kind === "failed" && step.during === "install" && (
                <Button variant="ghost" size="sm" onClick={() => void check()}>
                  Check again
                </Button>
              )}
              {!pending &&
                (canInstall(step) ? (
                  <Button variant="primary" onClick={() => void install()}>
                    {step.kind === "failed" ? "Retry install" : "Install update"}
                  </Button>
                ) : (
                  step.kind === "failed" && (
                    <Button variant="primary" onClick={() => void check()}>
                      Retry check
                    </Button>
                  )
                ))}
            </div>
          </div>
        </Popover.Content>
      </Popover.Portal>
    </Popover.Root>
  );
}
