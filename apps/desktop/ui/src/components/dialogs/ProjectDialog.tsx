import {
  closestCenter,
  DndContext,
  KeyboardSensor,
  PointerSensor,
  useSensor,
  useSensors,
  type DragEndEvent,
} from "@dnd-kit/core";
import {
  SortableContext,
  sortableKeyboardCoordinates,
  useSortable,
  verticalListSortingStrategy,
} from "@dnd-kit/sortable";
import { CSS } from "@dnd-kit/utilities";
import { zodResolver } from "@hookform/resolvers/zod";
import { CircleCheck, Folder, GripVertical, MessageSquare, Network, Plus, Trash2 } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { useFieldArray, useForm, type UseFormReturn } from "react-hook-form";
import { z } from "zod";
import { Button } from "@/components/ui/button";
import { Dialog } from "@/components/ui/dialog";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { folderLabel } from "@/lib/format";
import { canCreateSpace, effectiveSpaceMode, SPACE_MODES } from "@/lib/spaceMode";
import { invoke, WEB } from "@/lib/transport";
import type { Folder as FolderSpec, Project, SpaceMode } from "@/lib/types";
import { call, refreshProjects, showPage, useApp } from "@/store/app";
import { toast } from "@/store/toast";
import { FormSelect } from "@/components/ui/select";
import { useKept } from "@/lib/kept";
import { useInstalledWorkbenchChoices } from "@/lib/workbenchChoices";
import { refreshHosts, useHosts, type HostStatus } from "@/store/hosts";
import { chooseFolder } from "./FolderBrowser";

// A project: a name and a few words on it, the computer it lives on (this one or an SSH host, picked when it is
// created), the working folder its sessions start in and the source folders the agent is told about (all on that
// computer, in the order given; drag to reorder), then the one workbench its new sessions get, or none, and its section.
// The workbench is picked when the project is created and stays: editing shows it and doesn't send it. A new project is
// made in steps; editing shows every field at once.

const schema = z.object({
  space_mode: z.enum(["", "collaborative", "managed"]).refine((v): boolean => v !== "", "Choose a space mode."),
  name: z.string().trim().min(1, "Give the project a name."),
  description: z.string(),
  computer: z.string(),
  workdir: z.string().trim().min(1, "Choose the working folder."),
  sources: z.array(z.object({ path: z.string() })),
  workbench: z.string(),
  section: z.string(),
});
type Form = z.infer<typeof schema>;

// A folder as typed, on the project's computer (`computer` empty: this one). `host:/path`, `user@host:~/path` or
// `ssh://user@host:2222/path` names a folder on another computer: an older project's source folders may be elsewhere
// and are kept, but a new one must be on the project's computer. A one-letter host is a Windows drive (C:/src).
const SSH_URL = /^ssh:\/\/([^/\s]+)(\/.*)$/;
const SSH_SCP = /^([A-Za-z0-9._%@[\]-]{2,}):(\/.*|~(?:\/.*)?)$/;
export function toFolder(text: string, computer = "") {
  const t = text.trim();
  const url = SSH_URL.exec(t);
  if (url) return { kind: "ssh", host: `ssh://${url[1]}`, path: url[2] };
  const scp = SSH_SCP.exec(t);
  if (scp) return { kind: "ssh", host: scp[1], path: scp[2] };
  return computer ? { kind: "ssh", host: computer, path: t } : { kind: "local", path: t };
}

// The computer a folder is on: "" for this one, else its SSH host as the project names it.
const computerOf = (f: FolderSpec | null | undefined) => (f && f.kind === "ssh" ? f.host || "" : "");
// A folder as shown in a field: its path, or host:path when it's on another computer than the project's.
const shownIn = (f: FolderSpec, computer: string) => (computerOf(f) === computer ? f.path : folderLabel(f));

// How a host's connection reads in the computer list.
export function hostState(s: HostStatus | undefined) {
  if (!s) return "Not connected";
  if (s.connection === "connected") return s.relay === "running" ? "Connected" : "Connecting";
  if (s.connection === "connecting") return "Connecting";
  if (s.connection === "offline") return "Offline";
  return "Not connected";
}

// The project a folder already has: this computer's own, or one only the SSH host has (its name, description and
// workbench).
type Taken = {
  here?: Project;
  there?: { name: string; description?: string; workbench?: string | null; space_mode?: SpaceMode };
};

// A new project's steps, and the fields each one checks before the next.
const STEPS = ["Mode", "Space", "Location", "Details"] as const;
const STEP_FIELDS: (keyof Form)[][] = [
  ["space_mode"],
  ["name", "description"],
  ["computer", "workdir", "sources"],
  ["workbench", "section"],
];
const LAST = STEPS.length - 1;

export function ProjectDialog() {
  const live = useApp((s) => s.projectDialog);
  const dlg = useKept(live);
  const close = () => useApp.setState({ projectDialog: null });
  const p = dlg?.project || null;
  const [step, setStep] = useState(0);
  useEffect(() => {
    if (live) setStep(0);
  }, [live]);
  return (
    <Dialog
      open={!!live}
      onClose={close}
      title={p ? `Edit ${p.name}` : "New space"}
      className={!p && step === 0 ? "w-[min(780px,calc(100vw-32px))]" : undefined}
      footer={
        <>
          <Button onClick={close}>Cancel</Button>
          {!p && step > 0 && <Button onClick={() => setStep(step - 1)}>Back</Button>}
          <Button variant="primary" type="submit" form="project-form">
            {p ? "Save" : step < LAST ? "Next" : "Create space"}
          </Button>
        </>
      }
    >
      {dlg && (
        <ProjectForm
          key={dlg.project?.id || "new"}
          project={p}
          section={dlg.section || null}
          step={p ? null : step}
          onStep={setStep}
          onDone={close}
        />
      )}
    </Dialog>
  );
}

// Which steps are done, which is open, and a way back to a done one. New bot uses it too.
export function Steps({
  step,
  onStep,
  labels = STEPS,
}: {
  step: number;
  onStep: (n: number) => void;
  labels?: readonly string[];
}) {
  return (
    <ol className="m-0 flex list-none flex-wrap items-center gap-x-2 gap-y-2 p-0 text-[12.5px]" aria-label="Steps">
      {labels.map((label, i) => (
        <li key={label} className="flex items-center gap-2">
          {i > 0 && <span className="h-px w-2 bg-border-strong sm:w-5" aria-hidden />}
          <button
            type="button"
            disabled={i >= step}
            aria-current={i === step ? "step" : undefined}
            onClick={() => onStep(i)}
            className={cn(
              "flex items-center gap-1.5 rounded-sm border-0 bg-transparent p-0 disabled:cursor-default",
              i === step
                ? "font-semibold text-text"
                : i < step
                  ? "cursor-pointer text-text-2 hover:text-text"
                  : "text-text-3",
            )}
          >
            <span
              className={cn(
                "grid size-5 place-items-center rounded-full border text-[11px]",
                i === step ? "border-text bg-text text-bg" : i < step ? "border-text-2" : "border-border-strong",
              )}
            >
              {i + 1}
            </span>
            {label}
          </button>
        </li>
      ))}
    </ol>
  );
}

function ProjectForm({
  project: p,
  section,
  step,
  onStep,
  onDone,
}: {
  project: Project | null;
  section: string | null;
  // The new project's step; null: editing, every field at once.
  step: number | null;
  onStep: (n: number) => void;
  onDone: () => void;
}) {
  const s = useApp.getState();
  const sections = useApp((st) => st.sections);
  const computer0 = p ? computerOf(p.workdir) : "";
  const form = useForm<Form>({
    resolver: zodResolver(schema),
    defaultValues: {
      space_mode: p ? (effectiveSpaceMode(p) ?? "collaborative") : "",
      name: p ? p.name : "",
      description: p?.description || "",
      computer: computer0,
      workdir: p ? p.workdir.path : s.workdirInput.trim() || s.info?.settings?.last_workdir || "",
      sources: (p ? p.sources : []).map((f) => ({ path: shownIn(f, computer0) })),
      workbench: p?.workbench || "",
      section: (p ? p.section : section) || "",
    },
  });
  const { register, handleSubmit, control, setValue, getValues, formState } = form;
  const [error, setError] = useState<string | null>(null);
  // The project already in the chosen working folder: this computer's, or one only its host has.
  const [taken, setTaken] = useState<Taken | null>(null);
  const [where, folder] = [form.watch("computer"), form.watch("workdir")];
  useEffect(() => setTaken(null), [where, folder]);
  const firstError =
    formState.errors.space_mode?.message || formState.errors.name?.message || formState.errors.workdir?.message;
  const shows = (n: number) => step === null || step === n;

  const workdirOf = (f: Pick<Form, "computer" | "workdir">) =>
    f.computer ? { kind: "ssh", host: f.computer, path: f.workdir.trim() } : { kind: "local", path: f.workdir.trim() };

  const save = handleSubmit(async (f) => {
    const sources = f.sources
      .map((x) => x.path.trim())
      .filter(Boolean)
      .map((x) => toFolder(x, f.computer));
    const workdir = workdirOf(f);
    // null: no workbench.
    const workbench = f.workbench || null;
    const section = f.section || null;
    try {
      if (!p && !canCreateSpace(f.space_mode)) {
        setError("Choose an available space mode before creating a space.");
        return;
      }
      const description = f.description.trim();
      const row = p
        ? await invoke<Project>("update_project", {
            id: p.id,
            edit: { name: f.name, description, workdir, sources, section },
          })
        : await invoke<Project>("create_space", {
            name: f.name,
            description,
            workdir,
            sources,
            workbench,
            section,
            space_mode: f.space_mode,
          });
      onDone();
      toast(p ? `Saved ${row.name}.` : `Created ${row.name}.`);
      await refreshProjects();
      showPage({ kind: "project", id: row.id });
    } catch (e) {
      setError(String(e));
    }
  });

  // Next checks this step's fields, and that the working folder has no project yet; the last step (or editing) saves.
  const submit = async () => {
    if (step !== null && step < LAST) {
      setError(null);
      setTaken(null);
      if (!(await form.trigger(STEP_FIELDS[step]))) return;
      if (step === 0 && !canCreateSpace(getValues("space_mode"))) {
        setError("Choose an available space mode.");
        return;
      }
      if (step === 2) {
        const found = await invoke<Taken | null>("project_at", { workdir: workdirOf(getValues()) }).catch(() => null);
        if (found) return setTaken(found);
      }
      onStep(step + 1);
      return;
    }
    await save();
  };

  // Open the project already in the folder. One only the host has becomes this computer's too, as the host has it.
  const openTaken = async () => {
    if (!taken) return;
    try {
      let id = taken.here?.id;
      if (!id && taken.there) {
        const f = getValues();
        const there = taken.there;
        const spaceMode = there.space_mode ?? "collaborative";
        if (!canCreateSpace(spaceMode)) throw new Error("This host's Managed space is not available in this version.");
        const draft = {
          space_mode: spaceMode,
          description: there.description || "",
          workdir: workdirOf(f),
          sources: [],
          workbench: there.workbench || null,
          section: f.section || null,
        };
        const row = await invoke<Project>("create_space", { ...draft, name: there.name }).catch(() =>
          invoke<Project>("create_space", { ...draft, name: f.name }),
        );
        id = row.id;
        await refreshProjects();
      }
      onDone();
      if (id) showPage({ kind: "project", id });
    } catch (e) {
      setTaken(null);
      setError(String(e));
    }
  };

  const pickWorkdir = async () => {
    const dir = await pickFolder(getValues("computer"), getValues("workdir"), "Working folder");
    if (dir) setValue("workdir", dir, { shouldValidate: formState.isSubmitted });
  };

  return (
    <form
      id="project-form"
      noValidate
      onSubmit={(e) => {
        e.preventDefault();
        void submit();
      }}
      onKeyDown={(e) => {
        // Enter in a text field goes on (next step, or save) rather than pressing the first button.
        if (
          e.key === "Enter" &&
          (e.target as HTMLElement).tagName === "INPUT" &&
          (e.target as HTMLInputElement).type === "text"
        ) {
          e.preventDefault();
          void submit();
        }
      }}
      className="flex flex-col gap-4"
    >
      {step !== null && <Steps step={step} onStep={onStep} />}
      {p && effectiveSpaceMode(p) && (
        <div className="rounded-md border border-border bg-side p-3">
          <div className="flex items-center gap-2 text-sm font-semibold">
            Space mode · {effectiveSpaceMode(p) === "managed" ? "Managed" : "Collaborative"}
          </div>
          <p className="m-0 mt-1 text-xs text-text-2">The mode is fixed when the space is created.</p>
        </div>
      )}
      {!p && step === 0 && (
        <SpaceModeChoice
          value={form.watch("space_mode")}
          onChange={(mode) => setValue("space_mode", mode, { shouldValidate: true })}
        />
      )}
      {shows(1) && (
        <>
          <label className="flex flex-col gap-1.5">
            <span className="font-semibold">Name</span>
            <input
              className="field"
              maxLength={100}
              placeholder="Billing"
              spellCheck={false}
              autoComplete="off"
              autoFocus
              {...register("name")}
            />
          </label>
          <label className="flex flex-col gap-1.5">
            <span className="font-semibold">Description</span>
            <textarea
              className="field min-h-[72px] resize-y"
              maxLength={500}
              rows={3}
              placeholder="Optional"
              {...register("description")}
            />
          </label>
        </>
      )}
      {shows(2) && (
        <>
          <Computer form={form} locked={!!p} />
          <div className="flex flex-col gap-1.5">
            <span className="font-semibold">Working folder</span>
            <div className="flex gap-1.5">
              <input
                className="field flex-1"
                placeholder={form.watch("computer") ? "~/src/app" : "/path/to/working/folder"}
                spellCheck={false}
                aria-label="Working folder"
                {...register("workdir")}
              />
              <Tip label="Choose a folder">
                <Button size="icon" aria-label="Choose the working folder" onClick={() => void pickWorkdir()}>
                  <Folder />
                </Button>
              </Tip>
            </div>
          </div>
          <Sources form={form} />
        </>
      )}
      {shows(3) && (
        <>
          <WorkbenchChoice form={form} control={control} locked={!!p} />
          {!!sections.length && (
            <label className="flex flex-col gap-1.5">
              <span className="font-semibold">Section</span>
              <FormSelect<Form>
                name="section"
                control={control}
                label="Section"
                options={[{ value: "", label: "No section" }, ...sections.map((x) => ({ value: x.id, label: x.name }))]}
              />
            </label>
          )}
        </>
      )}
      {taken && (
        <div className="flex items-center gap-3 rounded-sm border border-border-strong px-2.5 py-2 text-[12.5px]">
          <span className="min-w-0 flex-1">
            This folder already has a project,{" "}
            <span className="font-semibold">{taken.here?.name || taken.there?.name}</span>.
          </span>
          <Button size="sm" onClick={() => void openTaken()}>
            Open project
          </Button>
        </div>
      )}
      {(error || firstError) && (
        <p role="alert" className="m-0 rounded-sm border border-border-strong px-2.5 py-2 text-[12.5px]">
          {error || firstError}
        </p>
      )}
    </form>
  );
}

// The mode is an explicit creation-time choice, never inferred from a workbench or the person's settings.
function SpaceModeChoice({ value, onChange }: { value: SpaceMode | ""; onChange: (mode: SpaceMode) => void }) {
  return (
    <fieldset className="m-0 flex min-w-0 flex-col gap-4 border-0 p-0">
      <legend className="text-[22px] font-semibold tracking-tight">How do you want to work?</legend>
      <p className="m-0 text-sm text-text-2">
        Choose how this space operates. This is a one-time choice and cannot be changed later.
      </p>
      <div className="grid grid-cols-2 gap-3 max-sm:grid-cols-1">
        {SPACE_MODES.map((mode) => {
          const selected = value === mode.id;
          const Icon = mode.id === "managed" ? Network : MessageSquare;
          return (
            <label
              key={mode.id}
              className={cn(
                "relative flex min-w-0 flex-col gap-3 rounded-lg border bg-side p-4",
                selected ? "border-text ring-1 ring-text" : "border-border",
                mode.available
                  ? "cursor-pointer hover:border-text-2 focus-within:ring-2 focus-within:ring-text"
                  : "cursor-not-allowed",
              )}
            >
              <div className="flex items-center justify-between gap-2">
                <span className="grid size-11 shrink-0 place-items-center rounded-md border border-border bg-bg">
                  <Icon className="size-5 text-text-2" />
                </span>
                <input
                  type="radio"
                  name="space-mode-choice"
                  aria-label={mode.title}
                  value={mode.id}
                  checked={selected}
                  disabled={!mode.available}
                  onChange={() => onChange(mode.id)}
                />
              </div>
              <div>
                <div className="flex flex-wrap items-center gap-2">
                  <strong className="text-[17px]">{mode.title}</strong>
                  {!mode.available && (
                    <span className="rounded-full border border-border px-2 py-0.5 text-[11px] text-text-2">
                      Planned
                    </span>
                  )}
                </div>
                <p className="m-0 mt-1 text-sm font-medium">{mode.summary}</p>
                <p className="m-0 mt-2 text-[13px] leading-relaxed text-text-2">{mode.detail}</p>
              </div>
              <ul className="m-0 flex list-none flex-col gap-2 border-t border-border p-0 pt-3 text-[12.5px] text-text-2">
                {mode.points.map((point) => (
                  <li key={point} className="flex items-start gap-2">
                    <CircleCheck className="mt-0.5 size-3.5 shrink-0" />
                    <span>{point}</span>
                  </li>
                ))}
              </ul>
              {!mode.available && (
                <p className="m-0 text-xs text-text-3">
                  Orchestration is not available yet. Managed creation is disabled.
                </p>
              )}
            </label>
          );
        })}
      </div>
    </fieldset>
  );
}

// A folder on the project's computer: this computer's own folder picker in the desktop app, else Leeway's folder browser
// (an SSH host's folders, or this computer's from the web app, which can't show the server's picker).
export async function pickFolder(computer: string, start: string, title: string) {
  if (!computer && !WEB)
    return call<string | null>("pick_folder", { start: start.trim() || null, title }).catch(() => null);
  return chooseFolder({ host: computer || null, start, title });
}

// Where the project lives: this computer or one of the SSH hosts (Settings > SSH hosts). Picked when it's created; a
// project's sessions, commands and files are on its computer.
function Computer({ form, locked }: { form: UseFormReturn<Form>; locked: boolean }) {
  const list = useHosts((s) => s.list);
  useEffect(() => {
    void refreshHosts();
  }, []);
  const current = form.watch("computer");
  // Another computer: the folders typed were for the last one.
  const last = useRef(current);
  useEffect(() => {
    if (last.current === current) return;
    last.current = current;
    form.setValue("workdir", "");
    form.setValue("sources", []);
  }, [current, form]);
  const rows = list?.hosts || [];
  const options = [
    { value: "", label: "This computer" },
    ...rows.map((h) => ({ value: h.name, label: h.name, hint: hostState(h.status) })),
  ];
  if (current && !rows.some((h) => h.name === current))
    options.push({ value: current, label: current, hint: "Not in SSH hosts" });
  return (
    <label className="flex flex-col gap-1.5">
      <span className="font-semibold">Computer</span>
      <FormSelect<Form> name="computer" control={form.control} label="Computer" disabled={locked} options={options} />
    </label>
  );
}

function Sources({ form }: { form: UseFormReturn<Form> }) {
  const { control, register, getValues, setValue, setFocus } = form;
  const { fields, append, remove, move } = useFieldArray({ control, name: "sources" });
  const sensors = useSensors(
    useSensor(PointerSensor, { activationConstraint: { distance: 4 } }),
    useSensor(KeyboardSensor, { coordinateGetter: sortableKeyboardCoordinates }),
  );
  const onDragEnd = (e: DragEndEvent) => {
    if (!e.over || e.active.id === e.over.id) return;
    const from = fields.findIndex((f) => f.id === e.active.id);
    const to = fields.findIndex((f) => f.id === e.over!.id);
    if (from >= 0 && to >= 0) move(from, to);
  };
  const pick = async (i: number) => {
    const start = getValues(`sources.${i}.path`).trim() || getValues("workdir").trim();
    const dir = await pickFolder(getValues("computer"), start, "Source folder");
    if (dir) setValue(`sources.${i}.path`, dir);
  };
  return (
    <div className="flex flex-col gap-1.5">
      <span className="font-semibold">Source folders</span>
      <DndContext sensors={sensors} collisionDetection={closestCenter} onDragEnd={onDragEnd}>
        <SortableContext items={fields.map((f) => f.id)} strategy={verticalListSortingStrategy}>
          <div className="flex flex-col gap-1.5">
            {fields.map((f, i) => (
              <SourceRow key={f.id} id={f.id} many={fields.length > 1}>
                <input
                  className="field min-w-0 flex-1"
                  placeholder="/path/to/source/folder"
                  spellCheck={false}
                  aria-label="Source folder"
                  {...register(`sources.${i}.path`)}
                />
                <Tip label="Choose a folder">
                  <Button size="icon" aria-label="Choose a source folder" onClick={() => void pick(i)}>
                    <Folder />
                  </Button>
                </Tip>
                <Tip label="Remove">
                  <Button variant="ghost" size="icon" aria-label="Remove this source folder" onClick={() => remove(i)}>
                    <Trash2 />
                  </Button>
                </Tip>
              </SourceRow>
            ))}
          </div>
        </SortableContext>
      </DndContext>
      <Button
        variant="ghost"
        className="self-start"
        onClick={() => {
          append({ path: "" });
          setTimeout(() => setFocus(`sources.${fields.length}.path`), 0);
        }}
      >
        <Plus />
        Add a source folder
      </Button>
    </div>
  );
}

function SourceRow({ id, many, children }: { id: string; many: boolean; children: React.ReactNode }) {
  const { attributes, listeners, setNodeRef, setActivatorNodeRef, transform, transition, isDragging } = useSortable({
    id,
  });
  return (
    <div
      ref={setNodeRef}
      style={{ transform: CSS.Transform.toString(transform), transition }}
      className={cn("flex items-center gap-1.5 rounded-sm bg-bg", isDragging && "relative z-10 shadow-pop")}
    >
      {many && (
        <button
          type="button"
          ref={setActivatorNodeRef}
          aria-label="Drag to reorder"
          title="Drag to reorder"
          className="cursor-grab touch-none rounded-sm p-1 text-text-3 hover:text-text active:cursor-grabbing [&_svg]:size-4"
          {...attributes}
          {...listeners}
        >
          <GripVertical />
        </button>
      )}
      {children}
    </div>
  );
}

// The one workbench the project's sessions get, or none, picked when the project is created. A project's workbench
// brings its tools, skills, instructions and panels; with none, its sessions have the app's files and terminals only,
// as a chat with no project does. Editing a project shows the one it has.
function WorkbenchChoice({
  form,
  control,
  locked,
}: {
  form: UseFormReturn<Form>;
  control: UseFormReturn<Form>["control"];
  locked: boolean;
}) {
  const { rows, options } = useInstalledWorkbenchChoices();
  const current = form.getValues("workbench");
  if (locked) {
    const title = !current
      ? "None"
      : rows?.find((r) => r.name === current)?.title || (rows ? `${current} (not installed)` : current);
    return (
      <div className="flex flex-col gap-1.5">
        <span className="font-semibold">Workbench</span>
        <span className="text-[13px]">{title}</span>
      </div>
    );
  }
  return (
    <label className="flex flex-col gap-1.5">
      <span className="font-semibold">Workbench</span>
      {rows === null ? (
        <span className="text-[12.5px] text-text-2">Loading…</span>
      ) : (
        <FormSelect<Form> name="workbench" control={control} label="Workbench" options={options} />
      )}
    </label>
  );
}
