import { useEffect, useState } from "react";
import { Segmented } from "@/components/ui/misc";
import { cn } from "@/lib/cn";
import { plural } from "@/lib/format";
import { showPage } from "@/store/app";
import { workspacePage } from "@/store/projectPage";

// A project's or bot's Usage tab (Backend::project_page "usage"): what its sessions spent over a time, split into its
// chats and each schedule's runs, a bar a day (a month for all of it) and the models it went on.

type Period = "7" | "30" | "all";

interface Usage {
  total: number;
  chats: { sessions: number; usd: number };
  schedules: { id: string; name: string; sessions: number; usd: number }[];
  bars: { when: string; usd: number }[];
  models: { name: string; usd: number }[];
  unpriced: boolean;
}

export const usd = (n: number) => (n > 0 && n < 0.01 ? "<$0.01" : `$${n.toFixed(2)}`);

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
// "2026-12-07" -> "Dec 7"; "2026-12" -> "Dec 2026".
function when(key: string) {
  const [y, m, d] = key.split("-");
  const month = MONTHS[Number(m) - 1] ?? m;
  return d ? `${month} ${Number(d)}` : `${month} ${y}`;
}

export function ProjectUsage({ project, who }: { project: string; who: "project" | "bot" | "space" }) {
  const [period, setPeriod] = useState<Period>("30");
  const [u, setU] = useState<Usage | null>(null);
  const [error, setError] = useState("");
  useEffect(() => {
    let live = true;
    setError("");
    workspacePage<Usage>(
      who === "space" ? { space: project } : { project },
      "usage",
      period === "all" ? {} : { days: Number(period) },
    ).then(
      (r) => live && setU(r),
      (e) => live && setError(String(e)),
    );
    return () => void (live = false);
  }, [project, period, who]);

  const scheduled = u?.schedules.reduce((a, s) => a + s.usd, 0) ?? 0;
  const runs = u?.schedules.reduce((a, s) => a + s.sessions, 0) ?? 0;
  const plus = u?.unpriced ? "+" : "";
  const rows = u
    ? [
        ...(u.chats.usd > 0
          ? [
              {
                id: "",
                name: "Chats",
                note: plural(u.chats.sessions, "chat", "chats"),
                usd: u.chats.usd,
              },
            ]
          : []),
        ...u.schedules.map((s) => ({
          id: s.id,
          name: s.name,
          note: plural(s.sessions, "run", "runs"),
          usd: s.usd,
        })),
      ]
    : [];

  return (
    <section aria-label="Usage" className="flex min-w-0 flex-col gap-4">
      <Segmented<Period>
        label="Over"
        value={period}
        onChange={setPeriod}
        options={[
          { value: "7", label: "7 days" },
          { value: "30", label: "30 days" },
          { value: "all", label: "All time" },
        ]}
      />
      {error ? (
        <p className="m-0 text-[13px] text-text-3">{error}</p>
      ) : !u ? null : (
        <>
          <div className="grid grid-cols-3 gap-3 max-[700px]:grid-cols-1">
            <Figure
              label={who === "bot" ? "This bot" : who === "space" ? "This Space" : "This project"}
              value={usd(u.total) + plus}
              strong
            />
            <Figure label="Chats" value={usd(u.chats.usd)} />
            <Figure label={runs ? `Scheduled · ${plural(runs, "run", "runs")}` : "Scheduled"} value={usd(scheduled)} />
          </div>
          <Bars bars={u.bars} months={period === "all"} />
          {!!rows.length && (
            <ul className="m-0 list-none overflow-hidden rounded-md border border-border p-0 [&>li+li]:border-t [&>li+li]:border-border">
              {rows.map((r) => (
                <li key={r.id || "chats"}>
                  <button
                    type="button"
                    disabled={!r.id}
                    onClick={() => r.id && showPage({ kind: "schedule", id: r.id })}
                    className="flex w-full items-center gap-4 px-3.5 py-3 text-left enabled:hover:bg-side"
                  >
                    <span className="flex w-[220px] min-w-0 flex-col gap-0.5 max-[700px]:w-[140px]">
                      <span className="truncate font-medium">{r.name}</span>
                      <span className="text-[11.5px] text-text-3">{r.note}</span>
                    </span>
                    <span className="h-1.5 flex-1 overflow-hidden rounded-full bg-surface-2">
                      <span
                        className="block h-full rounded-full bg-text-2"
                        style={{
                          width: `${u.total ? (r.usd / u.total) * 100 : 0}%`,
                        }}
                      />
                    </span>
                    <span className="w-[72px] text-right font-medium tabular-nums">{usd(r.usd)}</span>
                  </button>
                </li>
              ))}
            </ul>
          )}
          {!!u.models.length && (
            <div className="flex flex-col gap-2 rounded-md border border-border px-4 py-3.5">
              <span className="text-[11px] font-semibold uppercase tracking-[.07em] text-text-3">Models</span>
              {u.models.map((m) => (
                <div key={m.name} className="flex items-baseline gap-2">
                  <span className="min-w-0 flex-1 truncate">{m.name}</span>
                  <span className="tabular-nums text-text-2">{usd(m.usd)}</span>
                </div>
              ))}
            </div>
          )}
        </>
      )}
    </section>
  );
}

function Figure({ label, value, strong }: { label: string; value: string; strong?: boolean }) {
  return (
    <div className="flex flex-col gap-1 rounded-md border border-border px-4 py-3.5">
      <span className="text-[12px] text-text-3">{label}</span>
      <span className={cn("text-[22px] font-semibold tabular-nums tracking-[-.01em]", !strong && "text-text-2")}>
        {value}
      </span>
    </div>
  );
}

function Bars({ bars, months }: { bars: Usage["bars"]; months: boolean }) {
  if (!bars.length) return null;
  const max = Math.max(...bars.map((b) => b.usd)) || 1;
  const first = bars[0].when;
  const last = bars[bars.length - 1].when;
  const mid = bars[Math.floor(bars.length / 2)].when;
  return (
    <div className="flex flex-col gap-1.5 rounded-md border border-border px-4 pb-3 pt-4">
      <div className="flex h-[90px] items-end justify-between gap-[3px]">
        {bars.map((b, i) => (
          <div
            key={b.when}
            title={`${when(b.when)}: ${usd(b.usd)}`}
            className={cn(
              "max-w-[48px] flex-1 rounded-t-[3px]",
              b.usd > 0 ? (i === bars.length - 1 ? "bg-text" : "bg-text-3/45") : "bg-surface-2",
            )}
            style={{
              height: b.usd > 0 ? `${Math.max((b.usd / max) * 100, 3)}%` : "2px",
            }}
          />
        ))}
      </div>
      <div className="flex justify-between text-[11px] text-text-3">
        <span>{when(first)}</span>
        {bars.length > 2 && <span>{when(mid)}</span>}
        {bars.length > 1 && <span>{months ? when(last) : "Today"}</span>}
      </div>
    </div>
  );
}
