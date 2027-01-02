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
import { Box, Code2, Folder, GripVertical, Plus, Trash2 } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { useFieldArray, useForm, type UseFormReturn } from "react-hook-form";
import { z } from "zod";
import { Button } from "@/components/ui/button";
import { Dialog } from "@/components/ui/dialog";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { folderLabel } from "@/lib/format";
import { invoke, WEB } from "@/lib/transport";
import type { Folder as FolderSpec, Project, SpaceRow, WorkspaceRow } from "@/lib/types";
import { call, openSpacePrimary, refreshProjects, showPage, useApp } from "@/store/app";
import { toast } from "@/store/toast";
import { FormSelect } from "@/components/ui/select";
import { useKept } from "@/lib/kept";
import { useInstalledWorkbenchChoices } from "@/lib/workbenchChoices";
import { refreshHosts, useHosts, type HostStatus } from "@/store/hosts";
import { chooseFolder } from "./FolderBrowser";
import { SpaceResources } from "./SpaceResources";

// A project: a name and a few words on it, the computer it lives on (this one or an SSH host, picked when it is
// created), the working folder its sessions start in and the source folders the agent is told about (all on that
// computer, in the order given; drag to reorder), then the one workbench its new sessions get, or none, and its section.
// A Space keeps its machine and workbench. Creation now has four steps; editing keeps the existing fields.
// Additional installed resources can be selected for this Space without modifying machine defaults.

const schema = z.object({
  name: z.string().trim().min(1, "Give the Space a name."),
  description: z.string(),
  computer: z.string(),
  workdir: z.string().trim().min(1, "Choose the working folder."),
  sources: z.array(z.object({ path: z.string() })),
  workbench: z.string(),
  section: z.string(),
  plugins: z.array(z.string()),
  skills: z.array(z.object({ name: z.string(), origin: z.string(), path: z.string() })),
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
type Taken = { here: SpaceRow };

// A new project's steps, and the fields each one checks before the next.
const STEPS = ["Space", "Location", "Workbench", "Tools"] as const;
const STEP_FIELDS: (keyof Form)[][] = [
  ["name", "description"],
  ["computer", "workdir", "sources"],
  ["workbench"],
  ["plugins", "skills"],
];
const LAST = STEPS.length - 1;

export function ProjectDialog() {
  const live = useApp((s) => s.projectDialog);
  const dlg = useKept(live);
  const p = dlg?.space || dlg?.project || null;
  const legacy = dlg?.project ?? null;
  const [step, setStep] = useState(0);
  const [submitting, setSubmitting] = useState(false);
  const done = () => useApp.setState({ projectDialog: null });
  const close = () => {
    if (!submitting) done();
  };
  useEffect(() => {
    if (live) {
      setStep(0);
      setSubmitting(false);
    }
  }, [live]);
  return (
    <Dialog
      open={!!live}
      onClose={close}
      title={p ? `Edit ${p.name}` : "Create a Space"}
      className={p ? undefined : "w-[min(760px,calc(100vw-32px))]"}
      preventOutsideDismiss={submitting}
      footer={
        <>
          <Button disabled={submitting} onClick={close}>
            Cancel
          </Button>
          {!p && step > 0 && (
            <Button disabled={submitting} onClick={() => setStep(step - 1)}>
              Back
            </Button>
          )}
          <Button disabled={submitting} variant="primary" type="submit" form="project-form">
            {submitting ? "Working…" : p ? "Save" : step < LAST ? "Next" : "Create Space"}
          </Button>
        </>
      }
    >
      {dlg && (
        <ProjectForm
          key={dlg.space?.id || dlg.project?.id || "new"}
          project={p}
          legacy={legacy}
          step={p ? null : step}
          onStep={setStep}
          onDone={done}
          onBusy={setSubmitting}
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
  legacy,
  step,
  onStep,
  onDone,
  onBusy,
}: {
  project: WorkspaceRow | null;
  legacy: Project | null;
  // The new project's step; null: editing, every field at once.
  step: number | null;
  onStep: (n: number) => void;
  onDone: () => void;
  onBusy: (busy: boolean) => void;
}) {
  const sections = useApp((st) => st.sections);
  const computer0 = p ? computerOf(p.workdir) : "";
  const form = useForm<Form>({
    resolver: zodResolver(schema),
    defaultValues: {
      name: p ? p.name : "",
      description: p?.description || "",
      computer: computer0,
      // A Space owns its working folder. Never inherit an unrelated chat or machine's last path.
      workdir: p?.workdir.path || "",
      sources: (p ? p.sources : []).map((f) => ({ path: shownIn(f, computer0) })),
      workbench: p?.workbench || "",
      section: legacy?.section || "",
      plugins: [],
      skills: [],
    },
  });
  const { register, handleSubmit, control, setValue, getValues, formState } = form;
  const [error, setError] = useState<string | null>(null);
  // The project already in the chosen working folder: this computer's, or one only its host has.
  const [taken, setTaken] = useState<Taken | null>(null);
  const [where, folder] = [form.watch("computer"), form.watch("workdir")];
  const pending = useRef(false);
  const folderPickVersion = useRef(0);
  useEffect(
    () => () => {
      folderPickVersion.current += 1;
    },
    [],
  );
  const location = useRef({ where, folder });
  useEffect(() => {
    setTaken(null);
    if (p) return;
    if (location.current.where !== where) {
      folderPickVersion.current += 1;
      setError(null);
      setValue("workbench", "");
    }
    if (location.current.where !== where || location.current.folder !== folder) {
      setValue("plugins", []);
      setValue("skills", []);
    }
    location.current = { where, folder };
  }, [where, folder, setValue, p]);
  const firstError = formState.errors.name?.message || formState.errors.workdir?.message;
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
      const description = f.description.trim();
      const draft = { name: f.name, description, workdir, sources, workbench };
      if (legacy) {
        const row = await invoke<Project>("update_project", {
          id: legacy.id,
          edit: { name: f.name, description, workdir, sources, section },
        });
        onDone();
        toast(`Saved ${row.name}.`);
        showPage({ kind: "project", id: row.id });
        await refreshProjects();
        return;
      }
      if (f.computer) throw new Error("Remote Space creation is not available yet. Choose this computer.");
      const row = p
        ? await invoke<SpaceRow>("update_space", { id: p.id, edit: { name: f.name, description, sources } })
        : await invoke<SpaceRow>("create_space_with_resources", { draft, plugins: f.plugins, skills: f.skills });
      onDone();
      toast(p ? `Saved ${row.name}.` : `Created ${row.name}.`);
      showPage({ kind: "space", id: row.id });
      await refreshProjects().catch(() => undefined);
      if (!p && !row.offline)
        await openSpacePrimary(row.id).catch(() => {
          toast("Space created. Open its Primary conversation when ready.");
        });
    } catch (e) {
      setError(String(e));
    }
  });

  // Next checks this step's fields, and that the working folder has no project yet; the last step (or editing) saves.
  const submit = async () => {
    if (pending.current) return;
    pending.current = true;
    onBusy(true);
    try {
      if (step !== null && step < LAST) {
        setError(null);
        setTaken(null);
        if (!(await form.trigger(STEP_FIELDS[step]))) return;
        if (step === 1) {
          // The duplicate check is useful, but the backend performs the authoritative folder validation.
          if (getValues("computer")) {
            setError("Remote Space creation is not available yet. Choose this computer.");
            return;
          }
          const found = await invoke<Taken | null>("space_at", { workdir: workdirOf(getValues()) }).catch((e) => {
            setError(String(e));
            throw e;
          });
          if (found) return setTaken(found);
        }
        onStep(step + 1);
        return;
      }
      await save();
    } catch (e) {
      setError(String(e));
    } finally {
      pending.current = false;
      onBusy(false);
    }
  };

  const openTaken = async () => {
    if (!taken) return;
    onDone();
    showPage({ kind: "space", id: taken.here.id });
    if (!taken.here.offline) await openSpacePrimary(taken.here.id).catch(() => {});
  };

  const pickWorkdir = async () => {
    const computer = getValues("computer");
    const start = getValues("workdir");
    const version = ++folderPickVersion.current;
    const dir = await pickFolder(computer, start, "Working folder");
    // A native picker can answer after the machine, draft or typed path changes.
    if (
      dir &&
      version === folderPickVersion.current &&
      getValues("computer") === computer &&
      getValues("workdir") === start
    ) {
      setValue("workdir", dir, { shouldValidate: true });
    }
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
      {step !== null && (
        <>
          <Steps step={step} onStep={onStep} />
          <header className="flex flex-col gap-1 border-b border-border pb-3">
            <span className="text-[17px] font-semibold">
              {
                [
                  "What are you working on?",
                  "Where does this Space live?",
                  "Choose an installed workbench",
                  "Choose tools",
                ][step]
              }
            </span>
            <span className="text-[12.5px] text-text-3">
              {
                [
                  "Give your work a clear name and describe what you want to achieve.",
                  "Choose one machine and its working folder. The machine stays with this Space.",
                  "The selected workbench stays with this Space and adds its tools, skills and panels.",
                  "Choose the skills and plugins for this Space.",
                ][step]
              }
            </span>
          </header>
        </>
      )}
      {shows(0) && (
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
            <span className="font-semibold">{p ? "Description" : "Objective or nature of work"}</span>
            <textarea
              className="field min-h-[72px] resize-y"
              maxLength={500}
              rows={3}
              placeholder={p ? "Optional" : "What should this Space help you accomplish?"}
              {...register("description")}
            />
          </label>
        </>
      )}
      {shows(1) && (
        <>
          <Computer form={form} locked={!!p} />
          {!p && where && (
            <p className="m-0 text-[12px] text-text-3">
              Remote Space creation is not supported yet. No local Space will be substituted.
            </p>
          )}
          <div className="flex flex-col gap-1.5">
            <span className="font-semibold">Working folder</span>
            <div className="flex gap-1.5">
              <input
                className="field flex-1"
                placeholder="Enter an absolute folder path"
                spellCheck={false}
                aria-label="Working folder"
                aria-describedby={!p ? "space-workdir-help" : undefined}
                readOnly={!!p && !legacy}
                {...register("workdir")}
              />
              <Tip label="Choose a folder">
                <Button
                  size="icon"
                  aria-label="Choose the working folder"
                  disabled={!!p && !legacy}
                  onClick={() => void pickWorkdir()}
                >
                  <Folder />
                </Button>
              </Tip>
            </div>
            {!p && (
              <p id="space-workdir-help" className="m-0 text-[12px] text-text-3">
                Choose an existing folder on {where || "this computer"}. New conversations in this Space start there.
              </p>
            )}
          </div>
          <Sources form={form} />
        </>
      )}
      {shows(2) && (
        <>
          {where ? (
            <div className="flex flex-col gap-1.5 rounded-md border border-border px-3 py-2.5">
              <span className="font-semibold">Workbench</span>
              <span className="text-[13px]">{p ? p.workbench || "None" : "None selected"}</span>
              <span className="text-[12px] text-text-3">
                Workbench inventory for this host is not available here.{" "}
                {p ? "The existing choice is retained." : "No local workbench will be substituted."}
              </span>
            </div>
          ) : (
            <WorkbenchChoice form={form} locked={!!p} />
          )}
          {legacy && !!sections.length && (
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
      {step === LAST && !p && (
        <SpaceResources
          computer={where}
          folder={folder.trim()}
          skills={form.watch("skills")}
          plugins={form.watch("plugins")}
          onSkills={(skills) => setValue("skills", skills)}
          onPlugins={(plugins) => setValue("plugins", plugins)}
        />
      )}
      {taken && (
        <div className="flex items-center gap-3 rounded-sm border border-border-strong px-2.5 py-2 text-[12.5px]">
          <span className="min-w-0 flex-1">
            This folder already has a Space, <span className="font-semibold">{taken.here.name}</span>.
          </span>
          <Button size="sm" onClick={() => void openTaken()}>
            Open Space
          </Button>
        </div>
      )}
      {(error || firstError) && (
        <p className="m-0 rounded-sm border border-border-strong px-2.5 py-2 text-[12.5px]">{error || firstError}</p>
      )}
    </form>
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
function WorkbenchChoice({ form, locked }: { form: UseFormReturn<Form>; locked: boolean }) {
  const { rows, options } = useInstalledWorkbenchChoices();
  const current = form.watch("workbench");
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
    <div className="flex flex-col gap-1.5">
      <span className="font-semibold">Workbench</span>
      {rows === null ? (
        <span className="text-[12.5px] text-text-2">Loading…</span>
      ) : (
        <div role="radiogroup" aria-label="Workbench" className="flex flex-col gap-2">
          {options.map((option) => {
            const row = rows.find((r) => r.name === option.value);
            const Icon = !option.value ? Plus : /dev|code/i.test(option.value) ? Code2 : Box;
            return (
              <label
                key={option.value}
                className={cn(
                  "flex min-h-[60px] cursor-pointer items-center gap-3 rounded-md border px-3 py-2.5",
                  current === option.value ? "border-border-strong bg-surface-2" : "border-border hover:bg-surface-2",
                )}
              >
                <input
                  type="radio"
                  name="space-workbench"
                  aria-label={option.label}
                  checked={current === option.value}
                  onChange={() => form.setValue("workbench", option.value)}
                />
                <span className="grid size-9 shrink-0 place-items-center rounded-md bg-surface-2 text-text-2">
                  <Icon className="size-5" />
                </span>
                <span className="min-w-0 flex-1">
                  <span className="block font-semibold">{option.label}</span>
                  {row?.summary && <span className="block text-[12px] text-text-3">{row.summary}</span>}
                  {!option.value && <span className="block text-[12px] text-text-3">Standard Leeway tools</span>}
                </span>
                {current === option.value && <span className="text-[12px] font-medium text-text-2">Selected</span>}
              </label>
            );
          })}
        </div>
      )}
    </div>
  );
}
