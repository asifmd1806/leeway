import { CircleStop, TriangleAlert } from "lucide-react";
import { Popover } from "radix-ui";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/cn";
import type { ModelSpend, SpendReport } from "@/lib/types";
import { openSettings, useApp } from "@/store/app";

// What the open session has cost (its threads and subagents included), in the session's bar. It reads "$0.42", and
// with the spend limit on (Settings › Session) "$0.42 / $5.00" over a thin bar; near the limit it says so, and at it
// it turns solid. Nothing shows while the session has cost nothing and no limit is on (a new session, or a sign-in
// such as ChatGPT's that costs nothing). A click opens what the money went on, by model, and where the figures come
// from.
export function SpendMeter() {
  const spend = useApp((s) => s.spend);
  if (!spend || (!spend.enabled && !(spend.session_usd > 0))) return null;
  const cap = spend.enabled ? (spend.session_cap ?? null) : null;
  const reached = spend.reached;
  const share = cap ? Math.min(1, spend.session_usd / cap) : null;
  const label = cap ? `${usd(spend.session_usd)} / ${usd(cap)}` : usd(spend.session_usd);
  const state = reached ? "Limit reached" : spend.warning ? "Near limit" : null;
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
          {reached ? (
            <CircleStop className="size-3.5" />
          ) : spend.warning ? (
            <TriangleAlert className="size-3.5" />
          ) : null}
          <span className="flex flex-col items-stretch gap-[3px]">
            <span className="leading-none">{label}</span>
            {share != null && !reached && (
              <span className="block h-[2px] w-full overflow-hidden rounded-full bg-border-strong">
                <span
                  className={cn("block h-full rounded-full", spend.warning ? "bg-text" : "bg-text-2")}
                  style={{ width: `${Math.max(2, share * 100)}%` }}
                />
              </span>
            )}
          </span>
          {state && <span className="max-md:hidden">{state}</span>}
        </button>
      </Popover.Trigger>
      <Popover.Portal>
        <Popover.Content
          align="end"
          sideOffset={6}
          collisionPadding={8}
          className="float z-40 w-[320px] rounded-md border border-border-strong bg-bg p-3.5 shadow-pop"
        >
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
  const cap = spend.enabled ? (spend.session_cap ?? null) : null;
  const models = spend.models || [];
  const estimated = Math.max(0, spend.session_usd - spend.reported_usd);
  return (
    <div className="flex flex-col gap-3 text-[12.5px]">
      <div className="flex flex-col gap-1.5">
        <span className="text-[11px] font-semibold uppercase tracking-[.07em] text-text-3">This session</span>
        <div className="flex items-baseline gap-1.5">
          <span className="text-[20px] font-semibold tabular-nums tracking-[-.01em]">{usd(spend.session_usd)}</span>
          <span className="text-text-2">
            {cap ? `of ${usd(cap)} (${Math.round((spend.session_usd / cap) * 100)}%)` : "no session limit"}
          </span>
        </div>
        {cap ? <Bar share={spend.session_usd / cap} strong={spend.warning || spend.reached} /> : null}
        {spend.reached && (
          <p className="m-0 text-text">The session stopped at its limit. Raise or turn off the limit to go on.</p>
        )}
      </div>
      {models.length ? (
        models.map((m) => <ModelPart key={m.model} m={m} />)
      ) : (
        <ModelPart
          m={{
            model: "",
            calls: 0,
            input_tokens: spend.input_tokens,
            cached_tokens: spend.cached_tokens,
            cache_write_tokens: spend.cache_write_tokens,
            output_tokens: spend.output_tokens,
            cost_usd: spend.session_usd,
            parts: spend.parts,
          }}
        />
      )}
      <p className="m-0 text-[12px] leading-snug text-text-2">
        {source(spend.reported_calls, spend.reported_usd, estimated)}
        {spend.unpriced_calls > 0 &&
          ` ${spend.unpriced_calls} ${spend.unpriced_calls === 1 ? "call" : "calls"} went to a model with no known price and ${spend.unpriced_calls === 1 ? "isn't" : "aren't"} counted.`}
      </p>
      <Button size="sm" className="self-start" onClick={() => void openSettings("session")}>
        {spend.enabled ? "Change limit" : "Set a limit"}
      </Button>
    </div>
  );
}

// One model's share: its name and cost, what the cost went on, and its tokens. (A session saved before spending was
// kept by model has one share with no name.)
function ModelPart({ m }: { m: ModelSpend }) {
  const parts = PARTS.filter(([k]) => (m.parts?.[k] || 0) > 0);
  return (
    <section aria-label={m.model || "All models"} className="flex flex-col gap-1.5 border-t border-border pt-3">
      {m.model && (
        <div className="flex items-baseline gap-3">
          <span className="min-w-0 flex-1 truncate font-code text-[12px] font-semibold" title={m.model}>
            {m.model}
          </span>
          <span className="tabular-nums">{usd(m.cost_usd)}</span>
        </div>
      )}
      {parts.length > 0 && (
        <dl className="m-0 grid grid-cols-[1fr_auto] gap-x-3 gap-y-1">
          {parts.map(([k, name]) => (
            <Row key={k} name={name} value={usd(m.parts?.[k] || 0)} />
          ))}
        </dl>
      )}
      <dl className="m-0 grid grid-cols-[1fr_auto] gap-x-3 gap-y-1 text-text-2">
        <Row name="Input tokens" value={n(m.input_tokens)} />
        <Row name="Read from cache" value={n(m.cached_tokens)} />
        <Row name="Written to cache" value={n(m.cache_write_tokens)} />
        <Row name="Output tokens" value={n(m.output_tokens)} />
      </dl>
    </section>
  );
}

function source(calls: number, reported: number, estimated: number) {
  if (calls > 0 && estimated > 0.000_05)
    return `${usd(reported)} is what the provider reported; ${usd(estimated)} is worked out from the model’s prices.`;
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
    <span
      className={cn("block h-full rounded-full", strong ? "bg-text" : "bg-text-3")}
      style={{ width: `${Math.min(100, Math.max(1, share * 100))}%` }}
    />
  </span>
);

// $0.42, or $0.0042 below a cent so a small spend doesn't read as nothing.
// Under a cent, two significant digits without trailing zeros ($0.003), so small parts read plainly.
export const usd = (v: number) => (v > 0 && v < 0.01 ? `$${Number(v.toPrecision(2))}` : `$${v.toFixed(2)}`);
const n = (v: number) => v.toLocaleString("en-US");
