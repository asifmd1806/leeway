import { Folder, Plus, Trash2 } from "lucide-react";
import { useEffect, useMemo, useState, type ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Dialog } from "@/components/ui/dialog";
import { Segmented } from "@/components/ui/misc";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import type { Recurrence, Schedule, SchedulePermissions } from "@/lib/types";
import { call, showPage, useApp } from "@/store/app";
import { refreshSchedules, sched, useSched } from "@/store/schedules";
import { toast } from "@/store/toast";

// A scheduled session: its name, what it is for and the message each run starts with; where it runs (a project or a
// folder) and on which model; when (a repeat and times of day, in a time zone, with a preview of the next runs); and
// its permission set (every tool, only the tools and commands ticked, or none), with limits on cost and model calls.

type Repeat = "daily" | "weekdays" | "weekly" | "monthly" | "interval";
const DAYS: [string, string][] = [
  ["mon", "Mon"],
  ["tue", "Tue"],
  ["wed", "Wed"],
  ["thu", "Thu"],
  ["fri", "Fri"],
  ["sat", "Sat"],
  ["sun", "Sun"],
];
const WEEKDAYS = ["mon", "tue", "wed", "thu", "fri"];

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
  timezone: string;
  mode: SchedulePermissions["mode"];
  tools: string[];
  commands: string;
  maxCost: string;
  maxTurns: string;
  missed: "run_once" | "skip";
}

function formOf(s: Schedule | null, project: string | null | undefined, fallbackFolder: string, tz: string): Form {
  const w = s?.when;
  const repeat: Repeat = !w
    ? "daily"
    : w.every === "weekly" && w.days.length === 5 && WEEKDAYS.every((d) => w.days.includes(d))
      ? "weekdays"
      : w.every;
  const minutes = w?.every === "interval" ? w.minutes : 60;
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
    timezone: s?.timezone || tz,
    mode: s?.permissions.mode || "auto",
    tools: s?.permissions.tools || [],
    commands: (s?.permissions.commands || []).join("\n"),
    maxCost: s?.permissions.max_cost_usd ? String(s.permissions.max_cost_usd) : "",
    maxTurns: s?.permissions.max_turns ? String(s.permissions.max_turns) : "",
    missed: s?.missed || "run_once",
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

const ZONES: string[] = (() => {
  try {
    return (Intl as unknown as { supportedValuesOf?: (k: string) => string[] }).supportedValuesOf?.("timeZone") || [];
  } catch {
    return [];
  }
})();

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
  const zone = useSched((st) => st.timezone) || Intl.DateTimeFormat().resolvedOptions().timeZone || "UTC";
  const [f, setF] = useState<Form>(() => formOf(s, project, lastFolder, zone));
  const put = <K extends keyof Form>(k: K, v: Form[K]) => setF((x) => ({ ...x, [k]: v }));
  const [error, setError] = useState<string | null>(null);
  const [preview, setPreview] = useState<{ describe: string; next: string[] } | null>(null);
  const [previewError, setPreviewError] = useState<string | null>(null);
  const [tools, setTools] = useState<{ name: string; description: string }[]>([]);
  const when = useMemo(() => whenOf(f, s?.when), [f, s]);

  // The next three runs, as the schedule is edited.
  useEffect(() => {
    const t = setTimeout(() => {
      sched<{ describe: string; next: string[] }>("preview", { when, timezone: f.timezone })
        .then((p) => {
          setPreview(p);
          setPreviewError(null);
        })
        .catch((e) => {
          setPreview(null);
          setPreviewError(String(e));
        });
    }, 200);
    return () => clearTimeout(t);
  }, [when, f.timezone]);

  useEffect(() => {
    if (f.mode === "allow" && !tools.length)
      void sched<{ tools: { name: string; description: string }[] }>("tools")
        .then((r) => setTools(r.tools))
        .catch(() => setTools([]));
  }, [f.mode, tools.length]);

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
      timezone: f.timezone.trim(),
      permissions: {
        mode: f.mode,
        tools: f.mode === "allow" ? f.tools : [],
        commands: f.mode === "allow" ? f.commands.split("\n").map((c) => c.trim()).filter(Boolean) : [],
        max_cost_usd: cost,
        max_turns: turns,
      },
      missed: f.missed,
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

  const timed = f.repeat !== "interval";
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

      <fieldset className="flex flex-col gap-2.5 rounded-md border border-border p-3.5">
        <legend className="px-1 font-semibold">When</legend>
        <div className="flex flex-wrap items-center gap-2">
          <select className="field" aria-label="Repeat" value={f.repeat} onChange={(e) => put("repeat", e.target.value as Repeat)}>
            <option value="daily">Every day</option>
            <option value="weekdays">Weekdays</option>
            <option value="weekly">On days of the week</option>
            <option value="monthly">Once a month</option>
            <option value="interval">Every few minutes or hours</option>
          </select>
          {f.repeat === "monthly" && (
            <label className="flex items-center gap-1.5 text-text-2">
              on day
              <input
                type="number"
                min={1}
                max={31}
                className="field w-[70px]"
                aria-label="Day of the month"
                value={f.day}
                onChange={(e) => put("day", Math.max(1, Math.min(31, Number(e.target.value) || 1)))}
              />
            </label>
          )}
          {f.repeat === "interval" && (
            <label className="flex items-center gap-1.5 text-text-2">
              every
              <input type="number" min={1} className="field w-[80px]" aria-label="How often" value={f.every} onChange={(e) => put("every", Number(e.target.value) || 1)} />
              <select className="field" aria-label="Unit" value={f.unit} onChange={(e) => put("unit", e.target.value as Form["unit"])}>
                <option value="minutes">minutes</option>
                <option value="hours">hours</option>
              </select>
            </label>
          )}
        </div>
        {f.repeat === "weekly" && (
          <div role="group" aria-label="Days of the week" className="flex flex-wrap gap-1">
            {DAYS.map(([d, label]) => {
              const on = f.days.includes(d);
              return (
                <button
                  key={d}
                  type="button"
                  aria-pressed={on}
                  onClick={() => put("days", on ? f.days.filter((x) => x !== d) : [...f.days, d])}
                  className={cn("rounded-sm border px-2.5 py-1 text-[12.5px] font-medium", on ? "border-invert bg-invert text-invert-text" : "border-border-strong text-text-2 hover:bg-surface")}
                >
                  {label}
                </button>
              );
            })}
          </div>
        )}
        {timed && (
          <div className="flex flex-wrap items-center gap-1.5">
            <span className="text-text-2">at</span>
            {f.times.map((t, i) => (
              <span key={i} className="flex items-center">
                <input
                  type="time"
                  className="field"
                  aria-label={`Time ${i + 1}`}
                  value={t}
                  onChange={(e) => put("times", f.times.map((x, j) => (j === i ? e.target.value : x)))}
                />
                {f.times.length > 1 && (
                  <Button variant="ghost" size="icon" aria-label={`Remove time ${t}`} className="p-1" onClick={() => put("times", f.times.filter((_, j) => j !== i))}>
                    <Trash2 />
                  </Button>
                )}
              </span>
            ))}
            <Button variant="ghost" size="sm" onClick={() => put("times", [...f.times, "17:00"])}>
              <Plus />
              Add a time
            </Button>
          </div>
        )}
        <div className="flex flex-wrap items-center gap-1.5">
          <label htmlFor="sch-tz" className="text-text-2">
            Time zone
          </label>
          <input id="sch-tz" className="field min-w-[220px] flex-1" list="sch-zones" spellCheck={false} value={f.timezone} onChange={(e) => put("timezone", e.target.value)} />
          <datalist id="sch-zones">
            {ZONES.map((z) => (
              <option key={z} value={z} />
            ))}
          </datalist>
        </div>
        <p className="m-0 text-[12.5px] text-text-2" aria-live="polite">
          {previewError ? previewError : preview ? `Runs ${preview.describe}. Next: ${preview.next.join(" · ") || "never"}.` : " "}
        </p>
      </fieldset>

      <fieldset className="flex flex-col gap-2.5 rounded-md border border-border p-3.5">
        <legend className="px-1 font-semibold">Permission set</legend>
        <span className="text-[12.5px] text-text-2">Nobody is there to approve tool calls, so a run may make only the ones its permission set allows.</span>
        <Segmented<SchedulePermissions["mode"]>
          label="Which tool calls"
          value={f.mode}
          onChange={(v) => put("mode", v)}
          options={[
            { value: "auto", label: "Every tool" },
            { value: "allow", label: "Only these" },
            { value: "none", label: "No tools" },
          ]}
        />
        {f.mode === "allow" && (
          <>
            <div role="group" aria-label="Tools it may use" className="grid max-h-[180px] grid-cols-2 gap-x-3 gap-y-1 overflow-y-auto rounded-sm border border-border p-2 max-[560px]:grid-cols-1">
              {!tools.length && <span className="text-[12.5px] text-text-3">Reading the tools…</span>}
              {tools.map((t) => (
                <label key={t.name} title={t.description} className="flex min-w-0 items-center gap-1.5 text-[12.5px]">
                  <input
                    type="checkbox"
                    checked={f.tools.includes(t.name)}
                    onChange={(e) => put("tools", e.target.checked ? [...f.tools, t.name] : f.tools.filter((x) => x !== t.name))}
                  />
                  <span className="truncate font-code">{t.name}</span>
                </label>
              ))}
            </div>
            {!f.tools.includes("bash") && (
              <Field label="Commands it may run" htmlFor="sch-cmds" hint="One per line, by how the command starts, like git status. A command joined to another with ; && | or > never matches.">
                <textarea id="sch-cmds" className="field min-h-[64px] resize-y font-code text-[12.5px]" placeholder={"git status\ncargo test"} value={f.commands} onChange={(e) => put("commands", e.target.value)} />
              </Field>
            )}
          </>
        )}
        <div className="flex flex-wrap gap-3">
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
      </fieldset>

      <Field label="When Leeway wasn't running" htmlFor="sch-missed" hint="Schedules run while the app or leeway serve is open, or always with leeway scheduler install.">
        <select id="sch-missed" className="field" value={f.missed} onChange={(e) => put("missed", e.target.value as Form["missed"])}>
          <option value="run_once">Run once when it's back, for all the times missed</option>
          <option value="skip">Skip the times missed</option>
        </select>
      </Field>
      {error && <p className="m-0 rounded-sm border border-border-strong px-2.5 py-2 text-[12.5px]">{error}</p>}
    </form>
  );
}
