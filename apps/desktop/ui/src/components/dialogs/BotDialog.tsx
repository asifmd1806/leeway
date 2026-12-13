import { zodResolver } from "@hookform/resolvers/zod";
import { Folder, Laptop } from "lucide-react";
import { useEffect, useState } from "react";
import { useForm, type UseFormReturn } from "react-hook-form";
import { z } from "zod";
import { BOT_TONES, BotPicture } from "@/components/bots/BotPicture";
import { Button } from "@/components/ui/button";
import { Dialog } from "@/components/ui/dialog";
import { FormSelect } from "@/components/ui/select";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { useKept } from "@/lib/kept";
import { invoke } from "@/lib/transport";
import type { Bot, Catalog, ModelChoice } from "@/lib/types";
import { openBot, refreshProjects, useApp } from "@/store/app";
import { toast } from "@/store/toast";
import { pickFolder, Steps } from "./ProjectDialog";

// New bot, in three steps: the bot (its name, picture and what it's for), where it runs (this computer for now, and
// its home folder there, ~/leeway-bots/NAME unless another is chosen), then the one workbench its chats get and the
// model they start on. The computer and workbench stay as picked.

const schema = z.object({
  name: z.string().trim().min(1, "Give the bot a name."),
  tone: z.number(),
  purpose: z.string().trim().min(1, "Say what the bot is for."),
  workdir: z.string(),
  workbench: z.string(),
  model: z.string(),
});
type Form = z.infer<typeof schema>;

const STEPS = ["Bot", "Location", "Details"] as const;
const STEP_FIELDS: (keyof Form)[][] = [["name", "tone", "purpose"], ["workdir"], ["workbench", "model"]];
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
    defaultValues: { name: "", tone: 0, purpose: "", workdir: "", workbench: "", model: "" },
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
        workdir: dir ? { kind: "local", path: dir } : null,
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
    const dir = await pickFolder("", getValues("workdir"), "Home folder");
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
          <div className="flex flex-col gap-1.5">
            <span className="font-semibold">Computer</span>
            <div className="flex items-center gap-2.5 rounded-sm border border-text px-3 py-2.5 text-[13px]">
              <span aria-hidden className="grid size-4 place-items-center rounded-full border-[1.5px] border-text">
                <span className="size-2 rounded-full bg-text" />
              </span>
              <Laptop className="size-[15px] text-text-2" />
              This computer
            </div>
          </div>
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
