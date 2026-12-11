import { closestCenter, DndContext, KeyboardSensor, PointerSensor, useSensor, useSensors, type DragEndEvent } from "@dnd-kit/core";
import { SortableContext, sortableKeyboardCoordinates, useSortable, verticalListSortingStrategy } from "@dnd-kit/sortable";
import { CSS } from "@dnd-kit/utilities";
import { zodResolver } from "@hookform/resolvers/zod";
import { Folder, GripVertical, Plus, Trash2 } from "lucide-react";
import { useEffect, useState } from "react";
import { Controller, useFieldArray, useForm, type UseFormReturn } from "react-hook-form";
import { z } from "zod";
import { Button } from "@/components/ui/button";
import { Dialog } from "@/components/ui/dialog";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { folderLabel } from "@/lib/format";
import { invoke } from "@/lib/transport";
import type { Catalog, Project } from "@/lib/types";
import { call, refreshProjects, showPage, useApp } from "@/store/app";
import { toast } from "@/store/toast";
import { FormSelect } from "@/components/ui/select";
import { useKept } from "@/lib/kept";

// A project: a name, the working folder its sessions start in, the source folders the agent is told about (in the
// order given; drag to reorder) and which workbenches its new sessions get.

const schema = z.object({
  name: z.string().trim().min(1, "Give the project a name."),
  workdir: z.string().trim().min(1, "Choose the working folder."),
  sources: z.array(z.object({ path: z.string() })),
  allWorkbenches: z.boolean(),
  workbenches: z.array(z.string()),
  section: z.string(),
});
type Form = z.infer<typeof schema>;

// A folder as typed: `host:/path` or `user@host:~/path` (or `ssh://user@host:2222/path`) is a folder on another
// computer, reached over SSH; anything else is a path on this one. A one-letter host is a Windows drive (C:/src).
const SSH_URL = /^ssh:\/\/([^/\s]+)(\/.*)$/;
const SSH_SCP = /^([A-Za-z0-9._%@[\]-]{2,}):(\/.*|~(?:\/.*)?)$/;
export function toFolder(text: string) {
  const t = text.trim();
  const url = SSH_URL.exec(t);
  if (url) return { kind: "ssh", host: `ssh://${url[1]}`, path: url[2] };
  const scp = SSH_SCP.exec(t);
  if (scp) return { kind: "ssh", host: scp[1], path: scp[2] };
  return { kind: "local", path: t };
}

export function ProjectDialog() {
  const live = useApp((s) => s.projectDialog);
  const dlg = useKept(live);
  const close = () => useApp.setState({ projectDialog: null });
  const p = dlg?.project || null;
  return (
    <Dialog
      open={!!live}
      onClose={close}
      title={p ? `Edit ${p.name}` : "New project"}
      footer={
        <>
          <Button onClick={close}>Cancel</Button>
          <Button variant="primary" type="submit" form="project-form">
            {p ? "Save" : "Create project"}
          </Button>
        </>
      }
    >
      {dlg && <ProjectForm project={p} section={dlg.section || null} onDone={close} />}
    </Dialog>
  );
}

function ProjectForm({ project: p, section, onDone }: { project: Project | null; section: string | null; onDone: () => void }) {
  const s = useApp.getState();
  const sections = useApp((st) => st.sections);
  const form = useForm<Form>({
    resolver: zodResolver(schema),
    defaultValues: {
      name: p ? p.name : "",
      workdir: p ? folderLabel(p.workdir) : s.workdirInput.trim() || s.info?.settings?.last_workdir || "",
      sources: (p ? p.sources : []).map((f) => ({ path: folderLabel(f) })),
      allWorkbenches: !(p && Array.isArray(p.workbenches)),
      workbenches: p && Array.isArray(p.workbenches) ? p.workbenches : [],
      section: (p ? p.section : section) || "",
    },
  });
  const { register, handleSubmit, control, setValue, getValues, formState } = form;
  const [error, setError] = useState<string | null>(null);
  const firstError = formState.errors.name?.message || formState.errors.workdir?.message;

  const save = handleSubmit(async (f) => {
    const sources = f.sources.map((x) => x.path.trim()).filter(Boolean).map(toFolder);
    // null: every installed workbench; otherwise the ticked names.
    const workbenches = f.allWorkbenches ? null : f.workbenches;
    const section = f.section || null;
    try {
      const row = p
        ? await invoke<Project>("update_project", { id: p.id, edit: { name: f.name, workdir: toFolder(f.workdir), sources, workbenches, section } })
        : await invoke<Project>("create_project", { name: f.name, workdir: toFolder(f.workdir), sources, workbenches, section });
      onDone();
      toast(p ? `Saved ${row.name}.` : `Created ${row.name}.`);
      await refreshProjects();
      showPage({ kind: "project", id: row.id });
    } catch (e) {
      setError(String(e));
    }
  });

  const pickWorkdir = async () => {
    const dir = await call<string | null>("pick_folder", { start: getValues("workdir").trim() || null, title: "Working folder for the project" }).catch(() => null);
    if (dir) setValue("workdir", dir);
  };

  return (
    <form
      id="project-form"
      noValidate
      onSubmit={(e) => void save(e)}
      onKeyDown={(e) => {
        // Enter in a text field saves, as the old dialog did, rather than pressing the first button.
        if (e.key === "Enter" && (e.target as HTMLElement).tagName === "INPUT" && (e.target as HTMLInputElement).type === "text") {
          e.preventDefault();
          void save();
        }
      }}
      className="flex flex-col gap-4"
    >
      <label className="flex flex-col gap-1.5">
        <span className="font-semibold">Name</span>
        <input className="field" maxLength={100} placeholder="Billing" spellCheck={false} autoComplete="off" autoFocus {...register("name")} />
      </label>
      <div className="flex flex-col gap-1.5">
        <span className="font-semibold">Working folder</span>
        <span className="text-[12.5px] text-text-2">
          Where the project's sessions start: the agent's working directory. For a folder on another computer, write
          <code className="mx-1">host:/path</code>: its terminals run there over SSH (sessions there aren't supported yet).
        </span>
        <div className="flex gap-1.5">
          <input className="field flex-1" placeholder="/path/to/working/folder" spellCheck={false} aria-label="Working folder" {...register("workdir")} />
          <Tip label="Choose a folder">
            <Button size="icon" aria-label="Choose the working folder" onClick={() => void pickWorkdir()}>
              <Folder />
            </Button>
          </Tip>
        </div>
      </div>
      {!!sections.length && (
        <label className="flex flex-col gap-1.5">
          <span className="font-semibold">Section</span>
          <span className="text-[12.5px] text-text-2">Where the project is listed in the sidebar.</span>
          <FormSelect<Form> name="section" control={control} label="Section" options={[{ value: "", label: "No section" }, ...sections.map((x) => ({ value: x.id, label: x.name }))]} />
        </label>
      )}
      <Sources form={form} />
      <Workbenches form={form} control={control} />
      {(error || firstError) && <p className="m-0 rounded-sm border border-border-strong px-2.5 py-2 text-[12.5px]">{error || firstError}</p>}
    </form>
  );
}

function Sources({ form }: { form: UseFormReturn<Form> }) {
  const { control, register, getValues, setValue, setFocus } = form;
  const { fields, append, remove, move } = useFieldArray({ control, name: "sources" });
  const sensors = useSensors(useSensor(PointerSensor, { activationConstraint: { distance: 4 } }), useSensor(KeyboardSensor, { coordinateGetter: sortableKeyboardCoordinates }));
  const onDragEnd = (e: DragEndEvent) => {
    if (!e.over || e.active.id === e.over.id) return;
    const from = fields.findIndex((f) => f.id === e.active.id);
    const to = fields.findIndex((f) => f.id === e.over!.id);
    if (from >= 0 && to >= 0) move(from, to);
  };
  const pick = async (i: number) => {
    const start = getValues(`sources.${i}.path`).trim() || getValues("workdir").trim() || null;
    const dir = await call<string | null>("pick_folder", { start, title: "Source folder" }).catch(() => null);
    if (dir) setValue(`sources.${i}.path`, dir);
  };
  return (
    <div className="flex flex-col gap-1.5">
      <span className="font-semibold">Source folders</span>
      <span className="text-[12.5px] text-text-2">Where the project's code lives. The agent is told about each one, and reads its AGENTS.md.</span>
      <DndContext sensors={sensors} collisionDetection={closestCenter} onDragEnd={onDragEnd}>
        <SortableContext items={fields.map((f) => f.id)} strategy={verticalListSortingStrategy}>
          <div className="flex flex-col gap-1.5">
            {fields.map((f, i) => (
              <SourceRow key={f.id} id={f.id} many={fields.length > 1}>
                <input className="field min-w-0 flex-1" placeholder="/path/to/source/folder" spellCheck={false} aria-label="Source folder" {...register(`sources.${i}.path`)} />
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
  const { attributes, listeners, setNodeRef, setActivatorNodeRef, transform, transition, isDragging } = useSortable({ id });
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

// "Every installed workbench" (the project keeps no list) or the ticked ones.
function Workbenches({ form, control }: { form: UseFormReturn<Form>; control: UseFormReturn<Form>["control"] }) {
  const [rows, setRows] = useState<{ name: string; title: string }[] | null>(null);
  const all = form.watch("allWorkbenches");
  const chosen = form.watch("workbenches");
  useEffect(() => {
    invoke<Catalog>("list_workbenches")
      .then((c) => setRows(c.workbenches.filter((r) => r.installed).map((r) => ({ name: r.name, title: r.title || r.name }))))
      .catch(() => setRows([]));
  }, []);
  // One the project names that is no longer installed stays listed and ticked, so saving keeps it.
  const names = new Set((rows || []).map((r) => r.name));
  const gone = (form.getValues("workbenches") || []).filter((n) => rows && !names.has(n)).map((n) => ({ name: n, title: `${n} (not installed)` }));
  const list = [...(rows || []), ...gone];
  return (
    <div className="flex flex-col gap-1.5">
      <span className="font-semibold">Workbenches</span>
      <span className="text-[12.5px] text-text-2">The tools and side panels this project's new sessions get.</span>
      <Controller
        control={control}
        name="allWorkbenches"
        render={({ field }) => (
          <label className="flex cursor-pointer items-center gap-2">
            <input
              type="checkbox"
              checked={field.value}
              onChange={(e) => {
                field.onChange(e.target.checked);
                // Untick "every": start from all of them ticked, as the old dialog did.
                if (!e.target.checked && !form.getValues("workbenches").length) form.setValue("workbenches", (rows || []).map((r) => r.name));
              }}
            />
            Every installed workbench, including ones installed later
          </label>
        )}
      />
      <div className={cn("flex flex-col gap-1 pl-6", all && "opacity-55")}>
        {rows === null ? (
          <span className="text-[12.5px] text-text-2">Loading…</span>
        ) : !rows.length ? (
          <span className="text-[12.5px] text-text-2">None installed yet. Settings &gt; Workbenches installs them.</span>
        ) : null}
        {list.map((r) => (
          <label key={r.name} className="flex cursor-pointer items-center gap-2">
            <input
              type="checkbox"
              disabled={all}
              checked={all || chosen.includes(r.name)}
              onChange={(e) =>
                form.setValue("workbenches", e.target.checked ? [...chosen, r.name] : chosen.filter((n) => n !== r.name))
              }
            />
            {r.title}
          </label>
        ))}
      </div>
    </div>
  );
}
