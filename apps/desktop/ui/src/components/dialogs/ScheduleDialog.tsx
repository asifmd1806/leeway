import { useEffect, useMemo, useState, type ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Dialog } from "@/components/ui/dialog";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { runTime } from "@/lib/format";
import { SCHEDULE_PERMS } from "@/lib/permissions";
import type { Recurrence, Schedule, SchedulePermissions } from "@/lib/types";
import { showPage, useApp } from "@/store/app";
import { describeWhen, nextLabel, refreshSchedules, sched, useSched } from "@/store/schedules";
import { toast } from "@/store/toast";

// A scheduled session: its name, what it is for and the message each run starts with; its project (or none, to run in
// the home folder) and model; when it runs (how often, then the days, then the time, on this computer's clock); and
// its permissions: Auto-approve or Bypass all permissions.

type Repeat = "hourly" | "daily" | "weekly" | "monthly";
const DAYS: [string, string, string][] = [
  ["mon", "M", "Monday"],
  ["tue", "T", "Tuesday"],
  ["wed", "W", "Wednesday"],
  ["thu", "T", "Thursday"],
  ["fri", "F", "Friday"],
  ["sat", "S", "Saturday"],
  ["sun", "S", "Sunday"],
];
const WEEKDAYS = ["mon", "tue", "wed", "thu", "fri"];
const INTERVALS = [15, 30, 60, 120, 180, 240, 360, 480, 720];
const intervalWords = (m: number) => (m < 60 ? `${m} minutes` : m === 60 ? "1 hour" : `${m / 60} hours`);
const ordinal = (n: number) => `${n}${n % 10 === 1 && n !== 11 ? "st" : n % 10 === 2 && n !== 12 ? "nd" : n % 10 === 3 && n !== 13 ? "rd" : "th"}`;

interface Form {
  name: string;
  description: string;
  instructions: string;
  project: string;
  model: string;
  repeat: Repeat;
  /** Hourly: every this many minutes. */
  minutes: number;
  /** The times of day; the form edits the first (the CLI can set more, which stay). */
  times: string[];
  days: string[];
  day: number;
  mode: SchedulePermissions["mode"];
}

function formOf(s: Schedule | null, project: string | null | undefined): Form {
  const w = s?.when;
  return {
    name: s?.name || "",
    description: s?.description || "",
    instructions: s?.instructions || "",
    project: (s ? s.project : project) || "",
    model: s?.model || "",
    repeat: !w ? "daily" : w.every === "interval" ? "hourly" : w.every,
    minutes: w?.every === "interval" ? w.minutes : 60,
    times: w && "times" in w && w.times.length ? w.times : ["09:00"],
    days: w?.every === "weekly" ? w.days : WEEKDAYS,
    day: w?.every === "monthly" ? w.day : 1,
    mode: s?.permissions.mode === "bypass" ? "bypass" : "auto",
  };
}

function whenOf(f: Form, old: Recurrence | undefined): Recurrence {
  switch (f.repeat) {
    case "hourly": {
      // An unchanged interval keeps counting from when it started.
      const from = old?.every === "interval" && old.minutes === f.minutes ? old.from : 0;
      return { every: "interval", minutes: f.minutes, from: from || 0 };
    }
    case "daily":
      return { every: "daily", times: f.times };
    case "weekly":
      return { every: "weekly", days: f.days, times: f.times };
    case "monthly":
      return { every: "monthly", day: f.day, times: f.times };
  }
}

export function ScheduleDialog() {
  const dlg = useSched((s) => s.dialog);
  const close = () => useSched.setState({ dialog: null });
  const s = dlg?.schedule || null;
  return (
    <Dialog
      open={!!dlg}
      onClose={close}
      title={s ? `Edit ${s.name}` : "New scheduled session"}
      className="w-[min(640px,calc(100vw-32px))]"
      footer={
        <>
          <Button onClick={close}>Cancel</Button>
          <Button variant="primary" type="submit" form="schedule-form">
            {s ? "Save" : "Create schedule"}
          </Button>
        </>
      }
    >
      {dlg && <ScheduleForm schedule={s} project={dlg.project} onDone={close} />}
    </Dialog>
  );
}

const Field = ({ label, hint, children, htmlFor }: { label: string; hint?: ReactNode; children: ReactNode; htmlFor?: string }) => (
  <div className="flex flex-col gap-1.5">
    <label htmlFor={htmlFor} className="font-semibold">
      {label}
    </label>
    {hint && <span className="text-[12.5px] text-text-2">{hint}</span>}
    {children}
  </div>
);

function ScheduleForm({ schedule: s, project, onDone }: { schedule: Schedule | null; project?: string | null; onDone: () => void }) {
  const projects = useApp((st) => st.projects).filter((p) => !p.archived && p.workdir.kind === "local");
  const tz = useSched((st) => st.timezone) || undefined;
  const [f, setF] = useState<Form>(() => formOf(s, project));
  const put = <K extends keyof Form>(k: K, v: Form[K]) => setF((x) => ({ ...x, [k]: v }));
  const [error, setError] = useState<string | null>(null);
  const [next, setNext] = useState<number[] | null>(null);
  const [previewError, setPreviewError] = useState<string | null>(null);
  const when = useMemo(() => whenOf(f, s?.when), [f, s]);

  // The next runs, as the schedule is edited.
  useEffect(() => {
    const t = setTimeout(() => {
      sched<{ next: number[] }>("preview", { when })
        .then((p) => {
          setNext(p.next);
          setPreviewError(null);
        })
        .catch((e) => {
          setNext(null);
          setPreviewError(String(e).replace(/^Error: /, ""));
        });
    }, 200);
    return () => clearTimeout(t);
  }, [when]);

  const save = async () => {
    setError(null);
    const draft = {
      name: f.name,
      description: f.description,
      instructions: f.instructions,
      project: f.project,
      model: f.model.trim(),
      when,
      permissions: { mode: f.mode },
    };
    try {
      const row = s ? await sched<Schedule>("edit", { key: s.id, draft }) : await sched<Schedule>("create", { draft });
      onDone();
      await refreshSchedules();
      const first = nextLabel(row);
      toast(s ? `Saved ${row.name}.` : `Created ${row.name}${first ? `. Its first run is ${first}` : ""}.`);
      showPage({ kind: "schedule", id: row.id });
    } catch (e) {
      setError(String(e));
    }
  };

  const perm = SCHEDULE_PERMS.find((p) => p.value === f.mode)!;
  const setTime = (v: string) => put("times", [v, ...f.times.slice(1)]);
  return (
    <form
      id="schedule-form"
      noValidate
      onSubmit={(e) => {
        e.preventDefault();
        void save();
      }}
      className="flex flex-col gap-4"
    >
      <Field label="Name" htmlFor="sch-name">
        <input id="sch-name" className="field" maxLength={100} placeholder="Morning triage" autoComplete="off" autoFocus value={f.name} onChange={(e) => put("name", e.target.value)} />
      </Field>
      <Field label="Description" htmlFor="sch-desc" hint="A line on what it's for, shown in the list.">
        <input id="sch-desc" className="field" maxLength={300} placeholder="Sorts new issues and flags the urgent ones" value={f.description} onChange={(e) => put("description", e.target.value)} />
      </Field>
      <Field label="Instructions" htmlFor="sch-ins" hint="The message each run starts with.">
        <textarea
          id="sch-ins"
          className="field min-h-[110px] resize-y font-code text-[12.5px]"
          placeholder="Look at the issues opened since yesterday, label each one, and list the urgent ones."
          value={f.instructions}
          onChange={(e) => put("instructions", e.target.value)}
        />
      </Field>

      <div className="grid grid-cols-2 gap-3 max-[560px]:grid-cols-1">
        <Field label="Project" htmlFor="sch-project">
          <select id="sch-project" className="field" value={f.project} onChange={(e) => put("project", e.target.value)}>
            <option value="">No project (your home folder)</option>
            {projects.map((p) => (
              <option key={p.id} value={p.id}>
                {p.name}
              </option>
            ))}
          </select>
        </Field>
        <Field label="Model" htmlFor="sch-model">
          <input id="sch-model" className="field font-code text-[12.5px]" placeholder="The one new sessions use" spellCheck={false} value={f.model} onChange={(e) => put("model", e.target.value)} />
        </Field>
      </div>

      <fieldset className="m-0 flex flex-col gap-2.5 rounded-md border border-border p-3.5">
        <legend className="px-1 font-semibold">Schedule</legend>
        <Row label="Repeats" htmlFor="sch-repeat">
          <select id="sch-repeat" className="field w-[160px]" value={f.repeat} onChange={(e) => put("repeat", e.target.value as Repeat)}>
            <option value="hourly">Hourly</option>
            <option value="daily">Daily</option>
            <option value="weekly">Weekly</option>
            <option value="monthly">Monthly</option>
          </select>
        </Row>
        {f.repeat === "hourly" && (
          <Row label="Every" htmlFor="sch-every">
            <select id="sch-every" className="field w-[160px]" value={f.minutes} onChange={(e) => put("minutes", Number(e.target.value))}>
              {(INTERVALS.includes(f.minutes) ? INTERVALS : [...INTERVALS, f.minutes].sort((a, b) => a - b)).map((m) => (
                <option key={m} value={m}>
                  {intervalWords(m)}
                </option>
              ))}
            </select>
          </Row>
        )}
        {f.repeat === "weekly" && (
          <Row label="On">
            <div role="group" aria-label="Days of the week" className="flex gap-1">
              {DAYS.map(([d, letter, name]) => {
                const on = f.days.includes(d);
                return (
                  <Tip key={d} label={name}>
                    <button
                      type="button"
                      aria-pressed={on}
                      aria-label={name}
                      onClick={() => put("days", on ? f.days.filter((x) => x !== d) : [...f.days, d])}
                      className={cn(
                        "size-8 rounded-full text-[12.5px] font-semibold",
                        on ? "bg-invert text-invert-text" : "text-text-2 shadow-[inset_0_0_0_1px_var(--border-strong)] hover:bg-surface-2",
                      )}
                    >
                      {letter}
                    </button>
                  </Tip>
                );
              })}
            </div>
          </Row>
        )}
        {f.repeat === "monthly" && (
          <Row label="On the" htmlFor="sch-day">
            <select id="sch-day" className="field w-[160px]" value={f.day} onChange={(e) => put("day", Number(e.target.value))}>
              {Array.from({ length: 31 }, (_, i) => i + 1).map((n) => (
                <option key={n} value={n}>
                  {ordinal(n)}
                  {n >= 29 ? " (or the last day)" : ""}
                </option>
              ))}
            </select>
          </Row>
        )}
        {f.repeat !== "hourly" && (
          <Row label="At" htmlFor="sch-time">
            <input id="sch-time" type="time" required className="field w-[160px] tabular-nums" value={f.times[0]} onChange={(e) => e.target.value && setTime(e.target.value)} />
          </Row>
        )}
        <p className="m-0 text-[12.5px] text-text-2" aria-live="polite">
          {previewError
            ? previewError
            : next
              ? next.length
                ? `${describeWhen(when)}. Next: ${next.map((n) => runTime(n, tz)).join(" · ")}.`
                : "It won't run again."
              : "\u00a0"}
        </p>
      </fieldset>

      <Field label="Permissions" htmlFor="sch-perm" hint={perm.scheduled}>
        <select id="sch-perm" className="field w-[260px]" value={f.mode} onChange={(e) => put("mode", e.target.value as SchedulePermissions["mode"])}>
          {SCHEDULE_PERMS.map((p) => (
            <option key={p.value} value={p.value}>
              {p.title}
            </option>
          ))}
        </select>
      </Field>

      <p className="m-0 text-[12.5px] text-text-3">
        Schedules run only while Leeway is open (or with <code className="font-code">leeway scheduler install</code>). Times it misses are skipped.
      </p>
      {error && <p className="m-0 rounded-sm border border-border-strong px-2.5 py-2 text-[12.5px]">{error}</p>}
    </form>
  );
}

// One line of the schedule: a short label, then its control.
const Row = ({ label, htmlFor, children }: { label: string; htmlFor?: string; children: ReactNode }) => (
  <div className="grid grid-cols-[72px_minmax(0,1fr)] items-center gap-3">
    <label htmlFor={htmlFor} className="text-text-2">
      {label}
    </label>
    <div>{children}</div>
  </div>
);
