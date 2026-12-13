import { zodResolver } from "@hookform/resolvers/zod";
import { Folder, Laptop, Server } from "lucide-react";
import { useEffect, useState } from "react";
import { useForm, type UseFormReturn } from "react-hook-form";
import { z } from "zod";
import { BOT_TONES, BotPicture } from "@/components/bots/BotPicture";
import { Button } from "@/components/ui/button";
import { Dialog } from "@/components/ui/dialog";
import { FormSelect } from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { useKept } from "@/lib/kept";
import { invoke } from "@/lib/transport";
import type { Bot, Catalog, ModelChoice } from "@/lib/types";
import { openBot, refreshProjects, useApp } from "@/store/app";
import { refreshHosts, useHosts } from "@/store/hosts";
import { toast } from "@/store/toast";
import { hostState, pickFolder, Steps } from "./ProjectDialog";

// New bot, in three steps: the bot (its name, picture and what it's for), where it runs (this computer or an SSH host
// from Settings > SSH hosts, its home folder there, ~/leeway-bots/NAME unless another is chosen, and, on a host,
// whether it keeps running while this computer is off), then the one workbench its chats get and the model they start
// on. The computer and workbench stay as picked.

const schema = z.object({
  name: z.string().trim().min(1, "Give the bot a name."),
  tone: z.number(),
  purpose: z.string().trim().min(1, "Say what the bot is for."),
  computer: z.string(),
  workdir: z.string(),
  keep: z.boolean(),
  workbench: z.string(),
  model: z.string(),
});
type Form = z.infer<typeof schema>;

const STEPS = ["Bot", "Location", "Details"] as const;
const STEP_FIELDS: (keyof Form)[][] = [["name", "tone", "purpose"], ["computer", "workdir", "keep"], ["workbench", "model"]];
const LAST = STEPS.length - 1;

// The home folder a bot gets when none is chosen, as the backend makes it.
export function defaultHome(name: string) {
  const slug = name
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "");
  return `~/leeway-bots/${slug || "bot"}`;
}

export function BotDialog() {
  const live = useApp((s) => s.botDialog);
  const kept = useKept(live || null);
  const close = () => useApp.setState({ botDialog: false });
  const [step, setStep] = useState(0);
  // Each opening starts a blank form.
  const [opened, setOpened] = useState(0);
  useEffect(() => {
    if (!live) return;
    setStep(0);
    setOpened((n) => n + 1);
  }, [live]);
  return (
    <Dialog
      open={live}
      onClose={close}
      title="New bot"
      footer={
        <>
          <Button onClick={close}>Cancel</Button>
          {step > 0 && <Button onClick={() => setStep(step - 1)}>Back</Button>}
          <Button variant="primary" type="submit" form="bot-form">
            {step < LAST ? "Next" : "Create bot"}
          </Button>
        </>
      }
    >
      {kept && <BotForm key={opened} step={step} onStep={setStep} onDone={close} />}
    </Dialog>
  );
}

function BotForm({ step, onStep, onDone }: { step: number; onStep: (n: number) => void; onDone: () => void }) {
  const form = useForm<Form>({
    resolver: zodResolver(schema),
    defaultValues: { name: "", tone: 0, purpose: "", computer: "", workdir: "", keep: false, workbench: "", model: "" },
  });
  const { register, handleSubmit, formState, watch, setValue, getValues } = form;
  const [error, setError] = useState<string | null>(null);
  const firstError = formState.errors.name?.message || formState.errors.purpose?.message;
  const name = watch("name");

  const save = handleSubmit(async (f) => {
    try {
      const dir = f.workdir.trim();
      const bot = await invoke<Bot>("create_bot", {
        name: f.name,
        purpose: f.purpose,
        picture: { kind: "letter", tone: f.tone },
        workdir: f.computer ? { kind: "ssh", host: f.computer, path: dir } : dir ? { kind: "local", path: dir } : null,
        keep_running: !!f.computer && f.keep,
        workbench: f.workbench || null,
        model: f.model || null,
      });
      onDone();
      toast(`Created ${bot.name}.`);
      await refreshProjects();
      await openBot(bot.id);
    } catch (e) {
      setError(String(e));
    }
  });

  const submit = async () => {
    if (step < LAST) {
      setError(null);
      if (await form.trigger(STEP_FIELDS[step])) onStep(step + 1);
      return;
    }
    await save();
  };

  const pickHome = async () => {
    const dir = await pickFolder(getValues("computer"), getValues("workdir"), "Home folder");
    if (dir) setValue("workdir", dir);
  };

  return (
    <form
      id="bot-form"
      noValidate
      onSubmit={(e) => {
        e.preventDefault();
        void submit();
      }}
      onKeyDown={(e) => {
        if (e.key === "Enter" && (e.target as HTMLElement).tagName === "INPUT" && (e.target as HTMLInputElement).type === "text") {
          e.preventDefault();
          void submit();
        }
      }}
      className="flex flex-col gap-4"
    >
      <Steps step={step} onStep={onStep} labels={STEPS} />
      {step === 0 && (
        <>
          <label className="flex flex-col gap-1.5">
            <span className="font-semibold">Name</span>
            <input className="field" maxLength={100} placeholder="Scout" spellCheck={false} autoComplete="off" autoFocus {...register("name")} />
          </label>
          <Tones form={form} name={name} />
          <label className="flex flex-col gap-1.5">
            <span className="font-semibold">Purpose</span>
            <textarea
              className="field min-h-[88px] resize-y"
              maxLength={1000}
              rows={4}
              placeholder="Keeps an eye on our competitors' pricing pages and writes me a summary every Monday."
              {...register("purpose")}
            />
          </label>
        </>
      )}
      {step === 1 && (
        <>
          <Computers form={form} />
          <div className="flex flex-col gap-1.5">
            <span className="font-semibold">Home folder</span>
            <div className="flex gap-1.5">
              <input className="field flex-1 font-code text-[12.5px]" placeholder={defaultHome(name)} spellCheck={false} aria-label="Home folder" {...register("workdir")} />
              <Tip label="Choose a folder">
                <Button size="icon" aria-label="Choose the home folder" onClick={() => void pickHome()}>
                  <Folder />
                </Button>
              </Tip>
            </div>
          </div>
          {watch("computer") && (
            <label className="flex items-center gap-2.5">
              <Switch on={watch("keep")} onChange={() => setValue("keep", !getValues("keep"))} label="Keep running when this computer is off" tip="" />
              <span>Keep running when this computer is off</span>
            </label>
          )}
        </>
      )}
      {step === 2 && (
        <>
          <WorkbenchChoice form={form} />
          <ModelChoiceField form={form} />
        </>
      )}
      {(error || firstError) && <p className="m-0 rounded-sm border border-border-strong px-2.5 py-2 text-[12.5px]">{error || firstError}</p>}
    </form>
  );
}

// Where the bot runs: this computer or one of the SSH hosts, each with how its connection stands. A bot is made on a
// host while it is connected.
function Computers({ form }: { form: UseFormReturn<Form> }) {
  const list = useHosts((s) => s.list);
  useEffect(() => {
    void refreshHosts();
  }, []);
  const current = form.watch("computer");
  const pick = (c: string) => {
    if (c === current) return;
    form.setValue("computer", c);
    // The folder typed was for the other computer.
    form.setValue("workdir", "");
    if (!c) form.setValue("keep", false);
  };
  const rows = [{ name: "", state: "" }, ...(list?.hosts || []).map((h) => ({ name: h.name, state: hostState(h.status) }))];
  return (
    <div className="flex flex-col gap-1.5">
      <span className="font-semibold">Computer</span>
      <div role="radiogroup" aria-label="Computer" className="flex flex-col gap-2">
        {rows.map((r) => {
          const on = r.name === current;
          const away = !!r.name && r.state !== "Connected";
          return (
            <button
              key={r.name || "here"}
              type="button"
              role="radio"
              aria-checked={on}
              onClick={() => pick(r.name)}
              className={cn(
                "flex items-center gap-2.5 rounded-sm border px-3 py-2.5 text-left text-[13px]",
                on ? "border-text" : "border-border-strong",
                away && !on && "text-text-3",
              )}
            >
              <span aria-hidden className={cn("grid size-4 shrink-0 place-items-center rounded-full border-[1.5px]", on ? "border-text" : "border-border-strong")}>
                {on && <span className="size-2 rounded-full bg-text" />}
              </span>
              {r.name ? <Server className="size-[15px] text-text-2" /> : <Laptop className="size-[15px] text-text-2" />}
              <span className="min-w-0 flex-1 truncate">{r.name || "This computer"}</span>
              {r.name && (
                <span className="flex items-center gap-1.5 text-[12px] text-text-2">
                  {r.state === "Connected" && <span aria-hidden className="size-1.5 rounded-full bg-text" />}
                  {r.state}
                </span>
              )}
            </button>
          );
        })}
      </div>
    </div>
  );
}

// The picture: the bot's first letter on one of the tones.
function Tones({ form, name }: { form: UseFormReturn<Form>; name: string }) {
  const tone = form.watch("tone");
  return (
    <div className="flex flex-col gap-1.5">
      <span className="font-semibold">Picture</span>
      <div role="radiogroup" aria-label="Picture" className="flex gap-2">
        {Array.from({ length: BOT_TONES }, (_, i) => (
          <button
            key={i}
            type="button"
            role="radio"
            aria-checked={tone === i}
            aria-label={`Tone ${i + 1}`}
            onClick={() => form.setValue("tone", i)}
            className={cn("rounded-full p-[3px] outline-offset-2", tone === i ? "ring-[1.5px] ring-text" : "ring-0")}
          >
            <BotPicture name={name || "?"} tone={i} />
          </button>
        ))}
      </div>
    </div>
  );
}

function WorkbenchChoice({ form }: { form: UseFormReturn<Form> }) {
  const [rows, setRows] = useState<{ name: string; title: string }[] | null>(null);
  useEffect(() => {
    invoke<Catalog>("list_workbenches")
      .then((c) => setRows(c.workbenches.filter((r) => r.installed).map((r) => ({ name: r.name, title: r.title || r.name }))))
      .catch(() => setRows([]));
  }, []);
  return (
    <label className="flex flex-col gap-1.5">
      <span className="font-semibold">Workbench</span>
      {rows === null ? (
        <span className="text-[12.5px] text-text-2">Loading…</span>
      ) : (
        <FormSelect<Form> name="workbench" control={form.control} label="Workbench" options={[{ value: "", label: "None" }, ...rows.map((r) => ({ value: r.name, label: r.title }))]} />
      )}
    </label>
  );
}

function ModelChoiceField({ form }: { form: UseFormReturn<Form> }) {
  const [models, setModels] = useState<ModelChoice[] | null>(null);
  useEffect(() => {
    invoke<ModelChoice[]>("configured_models")
      .then(setModels)
      .catch(() => setModels([]));
  }, []);
  const options = [{ value: "", label: "Default" }, ...(models || []).filter((m) => m.value).map((m) => ({ value: m.value, label: m.name ? `${m.name} (${m.value})` : m.value }))];
  return (
    <label className="flex flex-col gap-1.5">
      <span className="font-semibold">Model</span>
      {models === null ? <span className="text-[12.5px] text-text-2">Loading…</span> : <FormSelect<Form> name="model" control={form.control} label="Model" options={options} />}
    </label>
  );
}
