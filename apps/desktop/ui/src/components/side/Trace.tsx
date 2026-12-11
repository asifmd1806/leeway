// The Trace view (view "trace", the app's own): the open session's trace as a waterfall, one turn at a time. Each
// row is a model call, a tool call, a subagent, a hook or a wait for the person, placed on the turn's timeline, with
// its time, tokens and cost; failures are red. Clicking a row shows what it holds. The trace is kept only while
// traces are on (Settings > Session > Logs and telemetry); the backend reads it from the session's log/trace.jsonl.

import { RefreshCw } from "lucide-react";
import { useCallback, useEffect, useMemo, useState } from "react";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/cn";
import { invoke } from "@/lib/transport";
import { openSettings, useApp } from "@/store/app";

export interface TraceSpan {
  id: string;
  parent: string | null;
  name: string;
  start: number;
  end: number;
  attrs: Record<string, unknown>;
  error: string | null;
  events: { name: string; time: number; attrs: Record<string, unknown> }[];
}

interface TraceInfo {
  on: boolean;
  spans: TraceSpan[];
}

const Note = ({ children }: { children: React.ReactNode }) => <p className="m-0 px-3 py-3 text-[12.5px] text-text-3">{children}</p>;

export function TraceView() {
  const sessionId = useApp((s) => s.sessionId);
  const busy = useApp((s) => s.busy);
  const [info, setInfo] = useState<TraceInfo | null>(null);
  const [picked, setPicked] = useState<string | null>(null);
  const [open, setOpen] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      setInfo(await invoke<TraceInfo>("session_trace"));
    } catch {
      setInfo(null);
    }
  }, []);
  // Read again when the session changes, when a turn ends, and every few seconds while one runs.
  useEffect(() => {
    void load();
  }, [load, sessionId, busy]);
  useEffect(() => {
    if (!busy) return;
    const t = setInterval(() => void load(), 3000);
    return () => clearInterval(t);
  }, [busy, load]);

  const spans = info?.spans ?? [];
  const session = spans.find((s) => s.name === "session");
  const runs = useMemo(() => spans.filter((s) => s.name.startsWith("invoke_agent") && (!session || s.parent === session.id)), [spans, session]);
  const run = runs.find((r) => r.id === picked) ?? runs[runs.length - 1];

  if (!sessionId) return <Note>Open a chat to see its trace.</Note>;
  if (!info) return <Note>Reading the trace…</Note>;
  if (!runs.length) {
    return info.on ? (
      <Note>The trace starts with the next message.</Note>
    ) : (
      <div className="flex items-center gap-3 px-3 py-3">
        <span className="flex-1 text-[12.5px] text-text-3">Traces are off.</span>
        <Button size="sm" onClick={() => void openSettings("session")}>
          Turn on
        </Button>
      </div>
    );
  }
  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="flex shrink-0 items-center gap-2 border-b border-border px-3 py-2">
        <select
          aria-label="Turn"
          className="field h-7 min-w-0 py-0 text-[12.5px]"
          value={run.id}
          onChange={(e) => {
            setPicked(e.target.value);
            setOpen(null);
          }}
        >
          {runs.map((r, i) => (
            <option key={r.id} value={r.id}>
              Turn {i + 1}
            </option>
          ))}
        </select>
        <span className="min-w-0 flex-1 text-[12px] leading-snug text-text-3">{totals(run, spans)}</span>
        <Button variant="ghost" size="icon" aria-label="Read the trace again" onClick={() => void load()}>
          <RefreshCw />
        </Button>
      </div>
      <Waterfall spans={spans} run={run} open={open} setOpen={setOpen} />
    </div>
  );
}

function Waterfall({ spans, run, open, setOpen }: { spans: TraceSpan[]; run: TraceSpan; open: string | null; setOpen: (id: string | null) => void }) {
  const rows = useMemo(() => {
    const kids = new Map<string, TraceSpan[]>();
    for (const s of spans) {
      if (!s.parent) continue;
      const list = kids.get(s.parent) ?? [];
      list.push(s);
      kids.set(s.parent, list);
    }
    const out: { s: TraceSpan; depth: number }[] = [];
    const walk = (id: string, depth: number) => {
      for (const s of (kids.get(id) ?? []).sort((a, b) => a.start - b.start)) {
        out.push({ s, depth });
        walk(s.id, depth + 1);
      }
    };
    walk(run.id, 0);
    return out;
  }, [spans, run]);
  const t0 = run.start;
  const span = Math.max(run.end - run.start, 0.001);
  const chosen = rows.find((r) => r.s.id === open)?.s;
  return (
    <>
      <div className="min-h-0 flex-1 overflow-auto py-1" role="list" aria-label="Trace">
        {rows.map(({ s, depth }) => {
          const left = ((s.start - t0) / span) * 100;
          const width = Math.max(((s.end - s.start) / span) * 100, 0.6);
          const look = label(s);
          return (
            <button
              key={s.id}
              role="listitem"
              type="button"
              onClick={() => setOpen(open === s.id ? null : s.id)}
              className={cn("block w-full px-3 py-1 text-left hover:bg-surface", open === s.id && "bg-surface-2")}
              style={{ paddingLeft: 12 + depth * 12 }}
            >
              <span className="flex min-w-0 items-baseline gap-1.5">
                <span className={cn("shrink-0 text-[12.5px]", s.error ? "text-[var(--change-del)]" : "text-text")}>{look.name}</span>
                <span className="min-w-0 flex-1 truncate text-[11.5px] text-text-3">{look.detail}</span>
                <span className="shrink-0 font-code text-[11.5px] text-text-3">{secs(s.end - s.start)}</span>
              </span>
              <span className="relative mt-1 block h-1.5 rounded-sm bg-surface">
                <span
                  className={cn("absolute top-0 h-full rounded-sm", s.error ? "bg-[var(--change-del)]" : look.kind === "model" ? "bg-text-2" : "bg-border-strong")}
                  style={{ left: `${Math.min(left, 99.4)}%`, width: `${Math.min(width, 100 - Math.min(left, 99.4))}%` }}
                />
              </span>
            </button>
          );
        })}
      </div>
      {chosen && <Details s={chosen} />}
    </>
  );
}

function Details({ s }: { s: TraceSpan }) {
  const a = s.attrs;
  const rows: [string, string][] = [];
  const num = (k: string) => (typeof a[k] === "number" ? (a[k] as number) : undefined);
  rows.push(["Time", secs(s.end - s.start)]);
  if (num("gen_ai.usage.input_tokens") !== undefined) rows.push(["Tokens", `${group(num("gen_ai.usage.input_tokens")!)} in, ${group(num("gen_ai.usage.output_tokens") ?? 0)} out`]);
  if (num("leeway.cached_tokens")) rows.push(["Cached", group(num("leeway.cached_tokens")!)]);
  if (num("leeway.cost_usd")) rows.push(["Cost", money(num("leeway.cost_usd")!)]);
  const finish = a["gen_ai.response.finish_reasons"];
  if (Array.isArray(finish) && finish.length) rows.push(["Finished", String(finish[0]).replace("_", " ")]);
  const retries = s.events.filter((e) => e.name === "retry").length;
  if (retries) rows.push(["Retries", String(retries)]);
  if (typeof a["leeway.output_chars"] === "number") rows.push(["Output", `${group(a["leeway.output_chars"] as number)} characters`]);
  if (typeof a["leeway.output_path"] === "string") rows.push(["Saved in", a["leeway.output_path"] as string]);
  if (s.error) rows.push([String(a["error.type"] ?? "Error").replace("_", " "), s.error]);
  const args = typeof a["gen_ai.tool.call.arguments"] === "string" ? (a["gen_ai.tool.call.arguments"] as string) : null;
  return (
    <div className="max-h-[45%] shrink-0 overflow-auto border-t border-border px-3 py-2.5">
      <div className="mb-1.5 text-[12.5px] font-medium text-text">{label(s).name}</div>
      <dl className="m-0 grid grid-cols-[76px_1fr] gap-x-2 gap-y-1 text-[12px]">
        {rows.map(([k, v]) => (
          <div key={k} className="contents">
            <dt className="text-text-3 first-letter:uppercase">{k}</dt>
            <dd className={cn("m-0 min-w-0 break-words text-text-2", k === "Saved in" && "truncate font-code text-[11.5px]")} title={k === "Saved in" ? v : undefined}>
              {k === "Saved in" ? `…/${v.split(/[\\/]/).slice(-2).join("/")}` : v}
            </dd>
          </div>
        ))}
      </dl>
      {args && <pre className="m-0 mt-2 max-h-40 overflow-auto whitespace-pre-wrap break-all rounded-sm bg-surface px-2 py-1.5 font-code text-[11.5px] text-text-2">{pretty(args)}</pre>}
    </div>
  );
}

// What a row says: "Model call · big", "bash · ls -la", "Subagent", "Hook · lint", "Waiting for you".
function label(s: TraceSpan): { name: string; detail?: string; kind: "model" | "tool" | "other" } {
  const a = s.attrs;
  if (s.name.startsWith("chat ")) {
    const tokens = typeof a["gen_ai.usage.output_tokens"] === "number" ? `${group(a["gen_ai.usage.output_tokens"] as number)} out` : undefined;
    return { name: "Model call", detail: [s.name.slice(5), tokens].filter(Boolean).join(" · "), kind: "model" };
  }
  if (s.name.startsWith("execute_tool ")) {
    const tool = s.name.slice(13);
    return { name: tool, detail: argLine(a["gen_ai.tool.call.arguments"]), kind: "tool" };
  }
  if (s.name.startsWith("invoke_agent")) return { name: "Subagent", detail: typeof a["gen_ai.request.model"] === "string" ? (a["gen_ai.request.model"] as string) : undefined, kind: "other" };
  if (s.name.startsWith("hook ")) return { name: "Hook", detail: s.name.slice(5), kind: "other" };
  if (s.name === "permission.wait") return { name: "Waiting for you", detail: a["leeway.allowed"] === false ? "declined" : undefined, kind: "other" };
  if (s.name === "compaction") return { name: "Compaction", kind: "other" };
  return { name: s.name, kind: "other" };
}

// A tool call's arguments in a few words: the command, the path or the first value.
function argLine(raw: unknown): string | undefined {
  if (typeof raw !== "string") return undefined;
  try {
    const v = JSON.parse(raw) as Record<string, unknown>;
    const first = v.command ?? v.path ?? v.file_path ?? v.pattern ?? v.query ?? v.task ?? Object.values(v)[0];
    return typeof first === "string" ? first.split("\n")[0].slice(0, 120) : undefined;
  } catch {
    return raw.slice(0, 120);
  }
}

function pretty(raw: string): string {
  try {
    return JSON.stringify(JSON.parse(raw), null, 2);
  } catch {
    return raw;
  }
}

// The turn's time, its model calls (subagents' included), tokens and cost.
function totals(run: TraceSpan, spans: TraceSpan[]): string {
  const a = run.attrs;
  const parts = [secs(run.end - run.start)];
  const under = new Set([run.id]);
  let calls = 0;
  for (const s of spans) {
    if (s.parent && under.has(s.parent)) {
      under.add(s.id);
      if (s.name.startsWith("chat ")) calls++;
    }
  }
  if (calls > 0) parts.push(`${calls} model call${calls === 1 ? "" : "s"}`);
  if (typeof a["gen_ai.usage.input_tokens"] === "number") parts.push(`${group(a["gen_ai.usage.input_tokens"] as number)} in, ${group((a["gen_ai.usage.output_tokens"] as number) ?? 0)} out`);
  if (typeof a["leeway.cost_usd"] === "number") parts.push(money(a["leeway.cost_usd"] as number));
  return parts.join(" · ");
}

function secs(s: number): string {
  if (s < 1) return `${Math.round(s * 1000)}ms`;
  if (s < 60) return `${s.toFixed(1)}s`;
  return `${Math.floor(s / 60)}m ${Math.round(s % 60)}s`;
}

const group = (n: number) => n.toLocaleString("en-US");
const money = (c: number) => (c < 0.01 ? `$${c.toFixed(4)}` : `$${c.toFixed(2)}`);
