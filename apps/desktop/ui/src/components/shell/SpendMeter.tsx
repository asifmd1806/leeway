import { CircleStop, TriangleAlert } from "lucide-react";
import { Popover } from "radix-ui";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/cn";
import type { SpendReport } from "@/lib/types";
import { openSettings, useApp } from "@/store/app";

// What the open session has cost, in the session's bar, while spend limits are on (Settings › Session). With a
// session limit it reads "$0.42 / $5.00" over a thin bar; near a limit it says so, and at one it turns solid. A click
// opens what the money went on, today's spend across all sessions, and where the figures come from.
export function SpendMeter() {
  const spend = useApp((s) => s.spend);
  if (!spend?.enabled) return null;
  const cap = spend.session_cap ?? null;
  const reached = !!spend.reached;
  const share = cap ? Math.min(1, spend.session_usd / cap) : null;
  const label = cap ? `${usd(spend.session_usd)} / ${usd(cap)}` : usd(spend.session_usd);
  const state = reached ? (spend.reached === "daily" ? "Today's limit reached" : "Limit reached") : spend.warning ? "Near limit" : null;
  return (
    <Popover.Root>
      <Popover.Trigger asChild>
        <button
          type="button"
          aria-label={`Session cost ${label}${state ? `. ${state}` : ""}. Show details`}
          className={cn(
            "flex h-7 items-center gap-1.5 rounded-sm px-2 text-[12.5px] font-medium tabular-nums outline-none focus-visible:ring-2 focus-visible:ring-text",
            reached ? "bg-invert text-invert-text hover:opacity-90" : "text-text-2 hover:bg-surface-2 hover:text-text",
            spend.warning && "text-text",
          )}
        >
          {reached ? <CircleStop className="size-3.5" /> : spend.warning ? <TriangleAlert className="size-3.5" /> : null}
          <span className="flex flex-col items-stretch gap-[3px]">
            <span className="leading-none">{label}</span>
            {share != null && !reached && (
              <span className="block h-[2px] w-full overflow-hidden rounded-full bg-border-strong">
                <span className={cn("block h-full rounded-full", spend.warning ? "bg-text" : "bg-text-2")} style={{ width: `${Math.max(2, share * 100)}%` }} />
              </span>
            )}
          </span>
          {state && <span className="max-md:hidden">{state}</span>}
        </button>
      </Popover.Trigger>
      <Popover.Portal>
        <Popover.Content align="end" sideOffset={6} collisionPadding={8} className="z-40 w-[320px] rounded-md border border-border-strong bg-bg p-3.5 shadow-pop">
          <Details spend={spend} />
        </Popover.Content>
      </Popover.Portal>
    </Popover.Root>
  );
}

const PARTS: [string, string][] = [
  ["turns", "Model turns"],
  ["subagents", "Subagents"],
  ["suggestions", "Prompt suggestions"],
  ["titles", "Session title"],
  ["checks", "Auto-approve checks"],
  ["compaction", "Compaction"],
];

function Details({ spend }: { spend: SpendReport }) {
  const cap = spend.session_cap ?? null;
  const daily = spend.daily_cap ?? null;
  const parts = PARTS.filter(([k]) => (spend.parts[k] || 0) > 0);
  const estimated = Math.max(0, spend.session_usd - spend.reported_usd);
  return (
    <div className="flex flex-col gap-3 text-[12.5px]">
      <div className="flex flex-col gap-1.5">
        <span className="text-[11px] font-semibold uppercase tracking-[.07em] text-text-3">This session</span>
        <div className="flex items-baseline gap-1.5">
          <span className="text-[20px] font-semibold tabular-nums tracking-[-.01em]">{usd(spend.session_usd)}</span>
          <span className="text-text-2">{cap ? `of ${usd(cap)} (${Math.round((spend.session_usd / cap) * 100)}%)` : "no session limit"}</span>
        </div>
        {cap ? <Bar share={spend.session_usd / cap} strong={spend.warning || spend.reached === "session"} /> : null}
        {spend.reached === "session" && <p className="m-0 text-text">The session stopped at its limit. Raise or turn off the limit to go on.</p>}
      </div>
      {parts.length > 0 && (
        <dl className="m-0 grid grid-cols-[1fr_auto] gap-x-3 gap-y-1">
          {parts.map(([k, name]) => (
            <Row key={k} name={name} value={usd(spend.parts[k])} />
          ))}
        </dl>
      )}
      {daily ? (
        <div className="flex flex-col gap-1.5 border-t border-border pt-3">
          <span className="text-[11px] font-semibold uppercase tracking-[.07em] text-text-3">Today, all sessions</span>
          <span>
            <strong className="tabular-nums">{usd(spend.today_usd)}</strong> <span className="text-text-2">of {usd(daily)}</span>
          </span>
          <Bar share={spend.today_usd / daily} strong={spend.warning || spend.reached === "daily"} />
          {spend.reached === "daily" && <p className="m-0 text-text">Today’s limit is reached, so sessions stop until tomorrow unless you raise it.</p>}
        </div>
      ) : null}
      <dl className="m-0 grid grid-cols-[1fr_auto] gap-x-3 gap-y-1 border-t border-border pt-3 text-text-2">
        <Row name="Input tokens" value={n(spend.input_tokens)} />
        <Row name="Read from cache" value={n(spend.cached_tokens)} />
        <Row name="Written to cache" value={n(spend.cache_write_tokens)} />
        <Row name="Output tokens" value={n(spend.output_tokens)} />
      </dl>
      <p className="m-0 text-[12px] leading-snug text-text-2">
        {source(spend.reported_calls, spend.reported_usd, estimated)}
        {spend.unpriced_calls > 0 &&
          ` ${spend.unpriced_calls} ${spend.unpriced_calls === 1 ? "call" : "calls"} went to a model with no known price and ${spend.unpriced_calls === 1 ? "isn't" : "aren't"} counted.`}
      </p>
      <Button size="sm" className="self-start" onClick={() => void openSettings("session")}>
        Change limits
      </Button>
    </div>
  );
}

function source(calls: number, reported: number, estimated: number) {
  if (calls > 0 && estimated > 0.000_05) return `${usd(reported)} is what the provider reported; ${usd(estimated)} is worked out from the model’s prices.`;
  if (calls > 0) return "All of it is what the provider reported.";
  return "Worked out from the model’s prices: providers other than OpenRouter and xAI report tokens, not cost.";
}

const Row = ({ name, value }: { name: string; value: string }) => (
  <>
    <dt className="text-text-2">{name}</dt>
    <dd className="m-0 text-right tabular-nums">{value}</dd>
  </>
);

const Bar = ({ share, strong }: { share: number; strong: boolean }) => (
  <span className="block h-1 w-full overflow-hidden rounded-full bg-surface-2">
    <span className={cn("block h-full rounded-full", strong ? "bg-text" : "bg-text-3")} style={{ width: `${Math.min(100, Math.max(1, share * 100))}%` }} />
  </span>
);

// $0.42, or $0.0042 below a cent so a small spend doesn't read as nothing.
// Under a cent, two significant digits without trailing zeros ($0.003), so small parts read plainly.
export const usd = (v: number) => (v > 0 && v < 0.01 ? `$${Number(v.toPrecision(2))}` : `$${v.toFixed(2)}`);
const n = (v: number) => v.toLocaleString("en-US");
