import { Folder, Plus, X } from "lucide-react";
import { useEffect, useMemo, useState, type ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Dialog } from "@/components/ui/dialog";
import { Segmented } from "@/components/ui/misc";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { PERMS } from "@/lib/permissions";
import type { Recurrence, Schedule, SchedulePermissions } from "@/lib/types";
import { call, showPage, useApp } from "@/store/app";
import { refreshSchedules, sched, useSched } from "@/store/schedules";
import { toast } from "@/store/toast";

// A scheduled session: its name, what it is for and the message each run starts with; where it runs (a project or a
// folder) and on which model; when (one row: how it repeats, the days, the times of day on this computer's clock, with
// the next run under it); and its permission mode (Auto, Bypass or Ask, as for any session), with limits on cost and
// model calls.

type Repeat = "daily" | "weekdays" | "weekly" | "monthly" | "interval";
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
const MAX_TIMES = 4;

interface Form {
  name: string;
  description: string;
  instructions: string;
  where: "project" | "folder";
  project: string;
  folder: string;
  model: string;
  repeat: Repeat;
  times: string[];
  days: string[];
  day: number;
  every: number;
  unit: "minutes" | "hours";
  mode: SchedulePermissions["mode"];
  maxCost: string;
  maxTurns: string;
}

function formOf(s: Schedule | null, project: string | null | undefined, fallbackFolder: string): Form {
  const w = s?.when;
  const repeat: Repeat = !w
    ? "daily"
    : w.every === "weekly" && w.days.length === 5 && WEEKDAYS.every((d) => w.days.includes(d))
      ? "weekdays"
      : w.every;
  const minutes = w?.every === "interval" ? w.minutes : 60;
  const mode = s?.permissions.mode;
  return {
    name: s?.name || "",
    description: s?.description || "",
    instructions: s?.instructions || "",
    where: (s ? s.project : project) ? "project" : "folder",
    project: (s ? s.project : project) || "",
    folder: s?.workdir || fallbackFolder,
    model: s?.model || "",
    repeat,
    times: w && "times" in w ? w.times : ["09:00"],
    days: w?.every === "weekly" ? w.days : ["mon"],
    day: w?.every === "monthly" ? w.day : 1,
    every: minutes % 60 === 0 ? minutes / 60 : minutes,
    unit: minutes % 60 === 0 ? "hours" : "minutes",
    mode: mode === "bypass" || mode === "ask" ? mode : "auto",
    maxCost: s?.permissions.max_cost_usd ? String(s.permissions.max_cost_usd) : "",
    maxTurns: s?.permissions.max_turns ? String(s.permissions.max_turns) : "",
  };
}

function whenOf(f: Form, old: Recurrence | undefined): Recurrence {
  switch (f.repeat) {
    case "daily":
      return { every: "daily", times: f.times };
    case "weekdays":
      return { every: "weekly", days: WEEKDAYS, times: f.times };
    case "weekly":
      return { every: "weekly", days: f.days, times: f.times };
    case "monthly":
      return { every: "monthly", day: f.day, times: f.times };
    case "interval": {
      const minutes = Math.round(f.every * (f.unit === "hours" ? 60 : 1));
      // An unchanged interval keeps counting from when it started.
      const from = old?.every === "interval" && old.minutes === minutes ? old.from : 0;
      return { every: "interval", minutes, from: from || 0 };
    }
  }
}

const ordinal = (n: number) => `${n}${n % 10 === 1 && n !== 11 ? "st" : n % 10 === 2 && n !== 12 ? "nd" : n % 10 === 3 && n !== 13 ? "rd" : "th"}`;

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
  const lastFolder = useApp.getState().workdirInput.trim() || useApp.getState().info?.settings?.last_workdir || "";
  const [f, setF] = useState<Form>(() => formOf(s, project, lastFolder));
  const put = <K extends keyof Form>(k: K, v: Form[K]) => setF((x) => ({ ...x, [k]: v }));
  const [error, setError] = useState<string | null>(null);
  const [preview, setPreview] = useState<{ describe: string; next: string[] } | null>(null);
  const [previewError, setPreviewError] = useState<string | null>(null);
  const when = useMemo(() => whenOf(f, s?.when), [f, s]);

  // The next runs, as the schedule is edited.
  useEffect(() => {
    const t = setTimeout(() => {
      sched<{ describe: string; next: string[] }>("preview", { when })
        .then((p) => {
          setPreview(p);
          setPreviewError(null);
        })
        .catch((e) => {
          setPreview(null);
          setPreviewError(String(e).replace(/^Error: /, ""));
        });
    }, 200);
    return () => clearTimeout(t);
  }, [when]);

  const save = async () => {
    setError(null);
    const cost = f.maxCost.trim() ? Number(f.maxCost) : null;
    const turns = f.maxTurns.trim() ? Number(f.maxTurns) : null;
    if (cost !== null && !(cost > 0)) return setError("The cost limit is an amount in dollars, more than 0.");
    if (turns !== null && !(Number.isInteger(turns) && turns > 0)) return setError("The model-call limit is a whole number, 1 or more.");
    if (f.where === "project" && !f.project) return setError("Choose the project its runs start in.");
    const draft = {
      name: f.name,
      description: f.description,
      instructions: f.instructions,
      project: f.where === "project" ? f.project : "",
      workdir: f.where === "folder" ? f.folder : null,
      model: f.model.trim(),
      when,
      permissions: { mode: f.mode, max_cost_usd: cost, max_turns: turns },
    };
    try {
      const row = s ? await sched<Schedule>("edit", { key: s.id, draft }) : await sched<Schedule>("create", { draft });
      onDone();
      await refreshSchedules();
      toast(s ? `Saved ${row.name}.` : `Created ${row.name}${row.next_label ? `. Its first run is ${row.next_label}` : ""}.`);
      showPage({ kind: "schedule", id: row.id });
    } catch (e) {
      setError(String(e));
    }
  };

  const pickFolder = async () => {
    const dir = await call<string | null>("pick_folder", { start: f.folder.trim() || null, title: "Folder its runs start in" }).catch(() => null);
    if (dir) put("folder", dir);
  };

  const perm = PERMS.find((p) => p.value === f.mode)!;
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
      <Field label="Instructions" htmlFor="sch-ins" hint="The message each run starts with. Nobody is there to answer questions, so say everything it needs.">
        <textarea
          id="sch-ins"
          className="field min-h-[110px] resize-y font-code text-[12.5px]"
          placeholder="Look at the issues opened since yesterday, label each one, and list the urgent ones."
          value={f.instructions}
          onChange={(e) => put("instructions", e.target.value)}
        />
      </Field>

      <Field label="Runs in">
        <Segmented<"project" | "folder">
          label="Where it runs"
          value={f.where}
          onChange={(v) => put("where", v)}
          options={[
            { value: "project", label: "A project" },
            { value: "folder", label: "A folder" },
          ]}
        />
        {f.where === "project" ? (
          <select className="field" aria-label="Project" value={f.project} onChange={(e) => put("project", e.target.value)}>
            <option value="">Choose a project…</option>
            {projects.map((p) => (
              <option key={p.id} value={p.id}>
                {p.name}
              </option>
            ))}
          </select>
        ) : (
          <div className="flex gap-1.5">
            <input className="field flex-1" aria-label="Folder" placeholder="/path/to/folder" spellCheck={false} value={f.folder} onChange={(e) => put("folder", e.target.value)} />
            <Tip label="Choose a folder">
              <Button size="icon" aria-label="Choose the folder" onClick={() => void pickFolder()}>
                <Folder />
              </Button>
            </Tip>
          </div>
        )}
      </Field>

      <Field label="Model" htmlFor="sch-model" hint="As provider/model. Leave it empty for the model new sessions use.">
        <input id="sch-model" className="field font-code text-[12.5px]" placeholder="provider/model" spellCheck={false} value={f.model} onChange={(e) => put("model", e.target.value)} />
      </Field>

      <Field label="Schedule">
        <WhenRow f={f} put={put} />
        <p className="m-0 truncate text-[12.5px] text-text-2" aria-live="polite" title={preview ? preview.next.join(" · ") : undefined}>
          {previewError ? previewError : preview ? (preview.next.length ? `Next run ${preview.next[0]}, then ${preview.next.slice(1).join(" and ") || "none"}.` : "It won't run again.") : "\u00a0"}
        </p>
      </Field>

      <Field label="Permissions" hint="Nobody is watching a scheduled run, so a tool call that would need you stops it. Open its session to carry on.">
        <Segmented<SchedulePermissions["mode"]>
          label="Permission mode"
          value={f.mode}
          onChange={(v) => put("mode", v)}
          options={PERMS.map((p) => ({
            value: p.value,
            label: (
              <span className="inline-flex items-center gap-1.5 [&_svg]:size-3.5">
                <p.icon />
                {p.label}
              </span>
            ),
          }))}
        />
        <span className="text-[12.5px] text-text-2">{perm.scheduled}</span>
        <div className="flex flex-wrap gap-3 pt-0.5">
          <label className="flex items-center gap-1.5 text-text-2">
            Stop at $
            <input className="field w-[90px]" inputMode="decimal" placeholder="no limit" aria-label="Cost limit in dollars" value={f.maxCost} onChange={(e) => put("maxCost", e.target.value)} />
          </label>
          <label className="flex items-center gap-1.5 text-text-2">
            At most
            <input className="field w-[90px]" inputMode="numeric" placeholder="no limit" aria-label="Most model calls" value={f.maxTurns} onChange={(e) => put("maxTurns", e.target.value)} />
            model calls
          </label>
        </div>
      </Field>

      <p className="m-0 text-[12.5px] text-text-3">
        Runs happen only while Leeway is open (or with <code className="font-code">leeway scheduler install</code>). Times it misses are skipped, not made up later.
      </p>
      {error && <p className="m-0 rounded-sm border border-border-strong px-2.5 py-2 text-[12.5px]">{error}</p>}
    </form>
  );
}

// How the schedule repeats, on one row: the repeat, then the days (weekly), the day (monthly) or the interval, then
// the times of day. Everything keeps a fixed width so the row doesn't wrap.
function WhenRow({ f, put }: { f: Form; put: <K extends keyof Form>(k: K, v: Form[K]) => void }) {
  const timed = f.repeat !== "interval";
  return (
    <div className="flex min-h-[38px] flex-nowrap items-center gap-2 overflow-x-auto rounded-md border border-border-strong bg-surface px-2 py-1.5 [scrollbar-width:thin]">
      <select className="field w-[118px] shrink-0 py-1" aria-label="Repeat" value={f.repeat} onChange={(e) => put("repeat", e.target.value as Repeat)}>
        <option value="daily">Every day</option>
        <option value="weekdays">Weekdays</option>
        <option value="weekly">Weekly</option>
        <option value="monthly">Monthly</option>
        <option value="interval">Every…</option>
      </select>
      {f.repeat === "weekly" && (
        <div role="group" aria-label="Days of the week" className="flex shrink-0 gap-0.5">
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
                    "size-[26px] rounded-full text-[12px] font-semibold",
                    on ? "bg-invert text-invert-text" : "text-text-2 shadow-[inset_0_0_0_1px_var(--border-strong)] hover:bg-bg",
                  )}
                >
                  {letter}
                </button>
              </Tip>
            );
          })}
        </div>
      )}
      {f.repeat === "monthly" && (
        <label className="flex shrink-0 items-center gap-1.5 text-text-2">
          on the
          <select className="field w-[72px] py-1" aria-label="Day of the month" value={f.day} onChange={(e) => put("day", Number(e.target.value))}>
            {Array.from({ length: 31 }, (_, i) => i + 1).map((n) => (
              <option key={n} value={n}>
                {ordinal(n)}
              </option>
            ))}
          </select>
        </label>
      )}
      {f.repeat === "interval" && (
        <span className="flex shrink-0 items-center gap-1.5">
          <input type="number" min={1} className="field w-[64px] py-1" aria-label="How often" value={f.every} onChange={(e) => put("every", Math.max(1, Number(e.target.value) || 1))} />
          <select className="field w-[96px] py-1" aria-label="Unit" value={f.unit} onChange={(e) => put("unit", e.target.value as Form["unit"])}>
            <option value="minutes">minutes</option>
            <option value="hours">hours</option>
          </select>
        </span>
      )}
      {timed && (
        <span className="flex shrink-0 items-center gap-1">
          <span className="px-0.5 text-text-2">at</span>
          {f.times.map((t, i) => (
            <span key={i} className="flex items-center rounded-sm bg-bg shadow-[inset_0_0_0_1px_var(--border-strong)]">
              <input
                type="time"
                className="w-[86px] bg-transparent py-1 pl-2 pr-0.5 text-[13px] tabular-nums text-text outline-none"
                aria-label={`Time ${i + 1}`}
                value={t}
                onChange={(e) => put("times", f.times.map((x, j) => (j === i ? e.target.value : x)))}
              />
              {f.times.length > 1 && (
                <button type="button" aria-label={`Remove ${t}`} className="grid size-5 place-items-center rounded-sm text-text-3 hover:text-text [&_svg]:size-3" onClick={() => put("times", f.times.filter((_, j) => j !== i))}>
                  <X />
                </button>
              )}
            </span>
          ))}
          {f.times.length < MAX_TIMES && (
            <Tip label="Add a time">
              <button type="button" aria-label="Add a time" className="grid size-[26px] place-items-center rounded-sm text-text-2 hover:bg-bg hover:text-text [&_svg]:size-3.5" onClick={() => put("times", [...f.times, "17:00"])}>
                <Plus />
              </button>
            </Tip>
          )}
        </span>
      )}
    </div>
  );
}
