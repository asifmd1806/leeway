import { Check } from "lucide-react";
import { useEffect, useMemo, useRef, useState, type CSSProperties, type ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Dialog } from "@/components/ui/dialog";
import { Segmented } from "@/components/ui/misc";
import { Select, type Option } from "@/components/ui/select";
import { cn } from "@/lib/cn";
import { runTime } from "@/lib/format";
import { SCHEDULE_PERMS } from "@/lib/permissions";
import type { Recurrence, Schedule, SchedulePermissions } from "@/lib/types";
import { showPage, useApp } from "@/store/app";
import { describeWhen, nextLabel, refreshSchedules, sched, useSched, type ScheduleDraft } from "@/store/schedules";
import { toast } from "@/store/toast";
import { useKept } from "@/lib/kept";

// A scheduled session, in two steps. The task: its title, what it is for, the message each run starts with, its
// project (none runs it in the home folder), its model (none takes the one in Settings) and its permissions. Then the
// cadence: hourly at a minute past the hour, daily at a time, weekly on some days at a time, or monthly on some dates
// at a time, all on this computer's clock, and optionally an end after which it stops.

type Repeat = "hourly" | "daily" | "weekly" | "monthly";
type Step = 1 | 2;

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
const pad = (n: number) => String(n).padStart(2, "0");
// Hour and minute lists stay short enough to open inside the dialog.
const TIME_LIST = "max-h-[min(232px,var(--radix-select-content-available-height))]";

interface Form {
  name: string;
  description: string;
  instructions: string;
  workspace: string;
  model: string;
  repeat: Repeat;
  /** Hourly: the minute past each hour. */
  minute: number;
  /** The times of day; the form edits the first (the CLI can set more, which stay). */
  times: string[];
  days: string[];
  dates: number[];
  mode: SchedulePermissions["mode"];
  /** It stops at endDate (YYYY-MM-DD) and endTime (HH:MM), on this computer's clock. */
  endsOn: boolean;
  endDate: string;
  endTime: string;
}

const dateOf = (d: Date) => `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
const timeOf = (d: Date) => `${pad(d.getHours())}:${pad(d.getMinutes())}`;
// The end as the backend takes it: YYYY-MM-DDTHH:MM, or "" for none.
const endsText = (f: Form) => (f.endsOn && f.endDate ? `${f.endDate}T${f.endTime}` : "");

function formOf(
  s: Schedule | null,
  project: string | null | undefined,
  space: string | null | undefined,
  draft?: ScheduleDraft,
): Form {
  const w = s?.when || draft?.when;
  return {
    name: s?.name || draft?.name || "",
    description: s?.description || draft?.description || "",
    instructions: s?.instructions || draft?.instructions || "",
    workspace: (s ? s.space : space)
      ? `space:${s ? s.space : space}`
      : (s ? s.project : project)
        ? `project:${s ? s.project : project}`
        : "",
    model: s?.model || "",
    // An older "every N minutes" schedule opens as hourly, at the minute it was counting from.
    repeat: !w ? "daily" : w.every === "interval" ? "hourly" : w.every,
    minute:
      w?.every === "hourly" ? w.minute : w?.every === "interval" && w.from ? new Date(w.from * 1000).getMinutes() : 0,
    times: w && "times" in w && w.times.length ? w.times : ["09:00"],
    days: w?.every === "weekly" ? w.days : WEEKDAYS,
    dates: w?.every === "monthly" ? w.days : [1],
    mode: s?.permissions.mode === "bypass" ? "bypass" : "auto",
    ...endOf(s, w && "times" in w && w.times.length ? w.times[0] : "09:00"),
  };
}

// The form's end: the schedule's, or a week from today at its time, ready for when "On" is picked.
function endOf(s: Schedule | null, time: string): Pick<Form, "endsOn" | "endDate" | "endTime"> {
  if (s?.ends_at) {
    const d = new Date(s.ends_at * 1000);
    return { endsOn: true, endDate: dateOf(d), endTime: timeOf(d) };
  }
  return { endsOn: false, endDate: dateOf(new Date(Date.now() + 7 * 86400_000)), endTime: time };
}

function whenOf(f: Form): Recurrence {
  switch (f.repeat) {
    case "hourly":
      return { every: "hourly", minute: f.minute };
    case "daily":
      return { every: "daily", times: f.times };
    case "weekly":
      return { every: "weekly", days: f.days, times: f.times };
    case "monthly":
      return { every: "monthly", days: f.dates, times: f.times };
  }
}

// What stops each step from going on, if anything.
const taskProblem = (f: Form) =>
  !f.name.trim()
    ? "Give the schedule a title."
    : !f.instructions.trim()
      ? "Write the instructions each run starts with."
      : null;
const cadenceProblem = (f: Form, keptEnd: string) =>
  f.repeat === "weekly" && !f.days.length
    ? "Pick at least one day of the week."
    : f.repeat === "monthly" && !f.dates.length
      ? "Pick at least one date."
      : f.endsOn && !f.endDate
        ? "Pick the date it ends."
        : endsText(f) && endsText(f) !== keptEnd && new Date(endsText(f)).getTime() <= Date.now()
          ? "That end has passed. Pick a later one."
          : null;

export function ScheduleDialog() {
  const live = useSched((s) => s.dialog);
  const dlg = useKept(live);
  const close = () => useSched.setState({ dialog: null });
  const s = dlg?.schedule || null;
  const bot = dlg?.bot || null;
  const [step, setStep] = useState<Step>(1);
  useEffect(() => setStep(1), [dlg]);
  return (
    <Dialog
      open={!!live}
      onClose={close}
      title={s ? `Edit ${s.name}` : bot ? "New routine" : dlg?.draft ? "Recommended schedule" : "New scheduled session"}
      className="w-[min(600px,calc(100vw-32px))]"
      footer={
        step === 1 ? (
          <>
            <Button onClick={close}>Cancel</Button>
            <Button variant="primary" type="submit" form="schedule-form">
              Next: cadence
            </Button>
          </>
        ) : (
          <>
            <Button className="mr-auto" onClick={() => setStep(1)}>
              Back
            </Button>
            <Button onClick={close}>Cancel</Button>
            <Button variant="primary" type="submit" form="schedule-form">
              {s ? "Save" : bot ? "Add routine" : "Create schedule"}
            </Button>
          </>
        )
      }
    >
      {dlg && (
        <ScheduleForm
          key={s?.id || (dlg.draft ? `rec:${dlg.draft.name}` : "new")}
          schedule={s}
          project={dlg.project}
          space={dlg.space}
          suggested={dlg.draft}
          bot={bot}
          step={step}
          setStep={setStep}
          onDone={close}
        />
      )}
    </Dialog>
  );
}

// The two steps along the top: a number (a tick once done) and a name. Either can be clicked to go there.
function Stepper({ step, onPick }: { step: Step; onPick: (s: Step) => void }) {
  const one = (n: Step, label: string, sub: string) => {
    const done = step > n;
    const on = step === n;
    return (
      <button
        type="button"
        onClick={() => onPick(n)}
        aria-current={on ? "step" : undefined}
        className="flex min-w-0 items-center gap-2.5 text-left"
      >
        <span
          className={cn(
            "grid size-7 shrink-0 place-items-center rounded-full text-[12.5px] font-semibold",
            on || done ? "bg-accent text-accent-text" : "text-text-3 shadow-[inset_0_0_0_1px_var(--border-strong)]",
          )}
        >
          {done ? <Check className="size-3.5" /> : n}
        </span>
        <span className="flex min-w-0 flex-col">
          <span className={cn("font-semibold", !on && "text-text-2")}>{label}</span>
          <span className="truncate text-[12px] text-text-3">{sub}</span>
        </span>
      </button>
    );
  };
  return (
    <nav aria-label="Steps" className="flex items-center gap-3">
      {one(1, "Task", "What it does")}
      <span className={cn("h-px min-w-6 flex-1", step > 1 ? "bg-text" : "bg-border-strong")} />
      {one(2, "Cadence", "When it runs")}
    </nav>
  );
}

const Field = ({
  label,
  hint,
  children,
  htmlFor,
}: {
  label: string;
  hint?: ReactNode;
  children: ReactNode;
  htmlFor?: string;
}) => (
  <div className="flex min-w-0 flex-col gap-1.5">
    <label htmlFor={htmlFor} className="font-semibold">
      {label}
    </label>
    {children}
    {hint && <span className="text-[12.5px] text-text-3">{hint}</span>}
  </div>
);

function ScheduleForm({
  schedule: s,
  project,
  space,
  suggested,
  bot,
  step,
  setStep,
  onDone,
}: {
  schedule: Schedule | null;
  project?: string | null;
  space?: string | null;
  /** What a new schedule starts filled in with (a recommendation). */
  suggested?: ScheduleDraft;
  /** A routine of this bot: only its title, instructions and cadence; it runs in the bot, as the bot allows. */
  bot: string | null;
  step: Step;
  setStep: (s: Step) => void;
  onDone: () => void;
}) {
  // Bots get their own routines later; a schedule runs in a project.
  const projects = useApp((st) => st.projects).filter((p) => !p.archived && p.kind !== "bot");
  const spaces = useApp((st) => st.spaces).filter((p) => !p.archived && !p.offline);
  const models = useApp((st) => st.models);
  const info = useApp((st) => st.info);
  const tz = useSched((st) => st.timezone) || undefined;
  const [f, setF] = useState<Form>(() => formOf(s, project, space, suggested));
  // The end it opened with: sent again only if it changed, so an ended schedule can still be renamed.
  const [keptEnd] = useState(() => endsText(formOf(s, project, space, suggested)));
  const put = <K extends keyof Form>(k: K, v: Form[K]) => setF((x) => ({ ...x, [k]: v }));
  const [error, setError] = useState<string | null>(null);
  const [next, setNext] = useState<number[] | null>(null);
  const [previewError, setPreviewError] = useState<string | null>(null);
  const when = useMemo(() => whenOf(f), [f]);
  const problem = cadenceProblem(f, keptEnd);
  const ends = endsText(f);

  // The next runs, as the cadence is edited.
  useEffect(() => {
    if (step !== 2 || problem) return;
    const t = setTimeout(() => {
      sched<{ next: number[] }>("preview", { when, ends })
        .then((p) => {
          setNext(p.next);
          setPreviewError(null);
        })
        .catch((e) => {
          setNext(null);
          setPreviewError(String(e).replace(/^Error: /, ""));
        });
    }, 150);
    return () => clearTimeout(t);
  }, [when, ends, step, problem]);

  const go = (to: Step) => {
    const stop = to === 2 ? taskProblem(f) : null;
    setError(stop);
    if (!stop) setStep(to);
  };
  // Once the person moves between the steps (Next, Back or the stepper), the step slides in from the side it lies on.
  const shown = useRef(step);
  const moved = useRef(false);
  if (shown.current !== step) {
    shown.current = step;
    moved.current = true;
  }
  const slide = moved.current
    ? { className: "enter-side", style: { "--slide": step === 2 ? "16px" : "-16px" } as CSSProperties }
    : {};

  const save = async () => {
    const stop = taskProblem(f) || problem;
    if (stop) {
      setError(stop);
      if (taskProblem(f)) setStep(1);
      return;
    }
    setError(null);
    const end = ends !== keptEnd ? { ends } : {};
    const draft = bot
      ? { name: f.name, instructions: f.instructions, when, ...end, ...(s ? {} : { bot }) }
      : {
          ...end,
          name: f.name,
          description: f.description,
          instructions: f.instructions,
          project: f.workspace.startsWith("project:") ? f.workspace.slice(8) : "",
          space: f.workspace.startsWith("space:") ? f.workspace.slice(6) : "",
          model: f.model,
          when,
          permissions: { mode: f.mode },
        };
    try {
      const row = s ? await sched<Schedule>("edit", { key: s.id, draft }) : await sched<Schedule>("create", { draft });
      onDone();
      await refreshSchedules();
      const first = nextLabel(row);
      toast(
        s
          ? `Saved ${row.name}.`
          : `${bot ? "Added" : "Created"} ${row.name}${first ? `. Its first run is ${first}` : ""}.`,
      );
      if (!bot) showPage({ kind: "schedule", id: row.id });
    } catch (e) {
      setError(String(e).replace(/^Error: /, ""));
    }
  };

  // The model in Settings, which an empty model follows.
  const settingsModel = info
    ? [info.settings.provider || info.effective.provider, info.settings.model || info.effective.model]
        .filter(Boolean)
        .join("/")
    : "";
  const modelOptions: Option[] = [
    {
      value: "",
      label: "Default",
      hint: settingsModel ? `The model in Settings: ${settingsModel}` : "The model in Settings",
    },
    ...models.map((m) => ({ value: m.value, label: m.value })),
  ];
  if (f.model && !models.some((m) => m.value === f.model)) modelOptions.push({ value: f.model, label: f.model });

  return (
    <form
      id="schedule-form"
      noValidate
      onSubmit={(e) => {
        e.preventDefault();
        if (step === 1) go(2);
        else void save();
      }}
      className="flex flex-col gap-5"
    >
      <Stepper step={step} onPick={go} />

      {step === 1 ? (
        <div key="task" style={slide.style} className={cn("flex min-h-[544px] flex-col gap-4", slide.className)}>
          <Field label="Title" htmlFor="sch-name">
            <input
              id="sch-name"
              className="field"
              maxLength={100}
              placeholder={bot ? "Monday competitor summary" : "Morning triage"}
              autoComplete="off"
              autoFocus
              value={f.name}
              onChange={(e) => put("name", e.target.value)}
            />
          </Field>
          {!bot && (
            <Field label="Description" htmlFor="sch-desc" hint="A line on what it's for, shown in the list.">
              <input
                id="sch-desc"
                className="field"
                maxLength={300}
                placeholder="Sorts new issues and flags the urgent ones"
                value={f.description}
                onChange={(e) => put("description", e.target.value)}
              />
            </Field>
          )}
          <Field label="Instructions" htmlFor="sch-ins" hint="The message each run starts with.">
            <textarea
              id="sch-ins"
              className={cn("field resize-y font-code text-[12.5px]", bot ? "min-h-[200px]" : "min-h-[104px]")}
              placeholder="Look at the issues opened since yesterday, label each one, and list the urgent ones."
              value={f.instructions}
              onChange={(e) => put("instructions", e.target.value)}
            />
          </Field>
          {!bot && (
            <>
              <div className="grid grid-cols-2 gap-x-3 gap-y-4 max-[560px]:grid-cols-1">
                <Field label="Workspace" htmlFor="sch-project">
                  <Select
                    id="sch-project"
                    value={f.workspace}
                    onChange={(v) => put("workspace", v)}
                    options={[
                      { value: "", label: "No workspace", hint: "Runs in your home folder" },
                      ...spaces.map((p) => ({ value: `space:${p.id}`, label: p.name, hint: "Space" })),
                      ...projects.map((p) => ({
                        value: `project:${p.id}`,
                        label: p.name,
                        hint: p.workdir.kind === "ssh" ? `Runs on ${p.workdir.host}` : undefined,
                      })),
                    ]}
                  />
                </Field>
                <Field label="Model" htmlFor="sch-model">
                  <Select id="sch-model" value={f.model} onChange={(v) => put("model", v)} options={modelOptions} />
                </Field>
              </div>
              <Field
                label="Permissions"
                htmlFor="sch-perm"
                hint={SCHEDULE_PERMS.find((p) => p.value === f.mode)!.scheduled}
              >
                <Select
                  id="sch-perm"
                  value={f.mode}
                  onChange={(v) => put("mode", v)}
                  options={SCHEDULE_PERMS.map((p) => ({
                    value: p.value as SchedulePermissions["mode"],
                    label: p.title,
                  }))}
                />
              </Field>
            </>
          )}
        </div>
      ) : (
        // As tall as the task step, so the dialog keeps its size and an open list has room above the buttons.
        <div key="cadence" style={slide.style} className={cn("flex min-h-[544px] flex-col gap-4", slide.className)}>
          <Field label="Repeats">
            <Segmented<Repeat>
              label="Repeats"
              value={f.repeat}
              onChange={(v) => put("repeat", v)}
              options={[
                { value: "hourly", label: "Hourly" },
                { value: "daily", label: "Daily" },
                { value: "weekly", label: "Weekly" },
                { value: "monthly", label: "Monthly" },
              ]}
            />
          </Field>

          {f.repeat === "hourly" && (
            <Field label="Minute past the hour" htmlFor="sch-minute">
              <Select
                id="sch-minute"
                className="w-[200px]"
                listClassName={TIME_LIST}
                value={String(f.minute)}
                onChange={(v) => put("minute", Number(v))}
                options={Array.from({ length: 60 }, (_, m) => ({
                  value: String(m),
                  label: m ? `:${pad(m)}` : ":00 (on the hour)",
                }))}
              />
            </Field>
          )}

          {f.repeat === "weekly" && (
            <Field label="Days">
              <div role="group" aria-label="Days of the week" className="flex flex-wrap gap-1.5">
                {DAYS.map(([d, name]) => {
                  const on = f.days.includes(d);
                  return (
                    <Chip
                      key={d}
                      on={on}
                      onClick={() => put("days", on ? f.days.filter((x) => x !== d) : [...f.days, d])}
                    >
                      {name}
                    </Chip>
                  );
                })}
              </div>
            </Field>
          )}

          {f.repeat === "monthly" && (
            <Field label="Dates" hint="A month without the date runs on its last day.">
              <div role="group" aria-label="Dates of the month" className="grid w-fit grid-cols-7 gap-1">
                {Array.from({ length: 31 }, (_, i) => i + 1).map((n) => {
                  const on = f.dates.includes(n);
                  return (
                    <button
                      key={n}
                      type="button"
                      aria-pressed={on}
                      onClick={() =>
                        put("dates", on ? f.dates.filter((x) => x !== n) : [...f.dates, n].sort((a, b) => a - b))
                      }
                      className={cn(
                        "size-9 rounded-sm text-[12.5px] font-medium tabular-nums",
                        on ? "bg-invert font-semibold text-invert-text" : "text-text-2 hover:bg-surface-2",
                      )}
                    >
                      {n}
                    </button>
                  );
                })}
              </div>
            </Field>
          )}

          {f.repeat !== "hourly" && (
            <Field label="Time">
              <TimePicker value={f.times[0]} onChange={(v) => put("times", [v, ...f.times.slice(1)])} />
            </Field>
          )}

          <Field label="Ends">
            <div className="flex flex-wrap items-center gap-3">
              <Segmented<"never" | "on">
                label="Ends"
                value={f.endsOn ? "on" : "never"}
                onChange={(v) => put("endsOn", v === "on")}
                options={[
                  { value: "never", label: "Never" },
                  { value: "on", label: "On" },
                ]}
              />
              {f.endsOn && (
                <div className="flex items-center gap-1.5">
                  <input
                    type="date"
                    aria-label="End date"
                    className="field w-[160px] tabular-nums"
                    value={f.endDate}
                    min={dateOf(new Date())}
                    onChange={(e) => put("endDate", e.target.value)}
                  />
                  <TimePicker value={f.endTime} onChange={(v) => put("endTime", v)} />
                </div>
              )}
            </div>
          </Field>

          <div className="rounded-md bg-surface px-3.5 py-3 text-[12.5px]" aria-live="polite">
            {problem || previewError ? (
              <span className="text-text-2">{problem || previewError}</span>
            ) : (
              <>
                <div className="font-semibold">
                  {describeWhen(when)}
                  {ends ? ` until ${runTime(new Date(ends).getTime() / 1000)}` : ""}
                </div>
                <div className="mt-0.5 text-text-2">
                  {next
                    ? next.length
                      ? `Next: ${next.map((n) => runTime(n, tz)).join(", ")}`
                      : "It won't run again."
                    : " "}
                </div>
              </>
            )}
          </div>
          <p className="m-0 mt-auto text-[12.5px] text-text-3">
            Times it misses, such as while the computer is off, are skipped.
          </p>
        </div>
      )}
      {error && <p className="m-0 rounded-sm border border-border-strong px-2.5 py-2 text-[12.5px]">{error}</p>}
    </form>
  );
}

const Chip = ({ on, onClick, children }: { on: boolean; onClick: () => void; children: ReactNode }) => (
  <button
    type="button"
    aria-pressed={on}
    onClick={onClick}
    className={cn(
      "h-8 min-w-[52px] rounded-full px-3 text-[12.5px] font-semibold",
      on
        ? "bg-invert text-invert-text"
        : "text-text-2 shadow-[inset_0_0_0_1px_var(--border-strong)] hover:bg-surface-2",
    )}
  >
    {children}
  </button>
);

// An hour as this computer's clock shows it: "9 AM" on a 12-hour clock, "09" on a 24-hour one.
const hourLabel = (n: number) => new Date(2000, 0, 1, n).toLocaleTimeString([], { hour: "numeric" });

// A time of day as an hour and a minute, each a dropdown. The hours read the way the computer's clock does; the
// schedule stores them on the 24-hour clock.
function TimePicker({ value, onChange }: { value: string; onChange: (v: string) => void }) {
  const [h, m] = (value || "09:00").split(":").map((x) => Number(x) || 0);
  const hours = useMemo(() => Array.from({ length: 24 }, (_, n) => ({ value: String(n), label: hourLabel(n) })), []);
  const minutes = useMemo(() => Array.from({ length: 60 }, (_, n) => ({ value: String(n), label: pad(n) })), []);
  return (
    <div className="flex items-center gap-1.5">
      <Select
        label="Hour"
        className="w-[100px] tabular-nums"
        listClassName={TIME_LIST}
        value={String(h)}
        onChange={(v) => onChange(`${pad(Number(v))}:${pad(m)}`)}
        options={hours}
      />
      <span className="font-semibold text-text-3">:</span>
      <Select
        label="Minute"
        className="w-[84px] tabular-nums"
        listClassName={TIME_LIST}
        value={String(m)}
        onChange={(v) => onChange(`${pad(h)}:${pad(Number(v))}`)}
        options={minutes}
      />
    </div>
  );
}
