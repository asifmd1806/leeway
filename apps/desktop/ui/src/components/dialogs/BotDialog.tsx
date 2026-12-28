import { zodResolver } from "@hookform/resolvers/zod";
import { Folder, Laptop, Server } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { useForm, type UseFormReturn } from "react-hook-form";
import { z } from "zod";
import { BotPicture } from "@/components/bots/BotPicture";
import { PicturePicker } from "@/components/bots/PicturePicker";
import { Button } from "@/components/ui/button";
import { Dialog } from "@/components/ui/dialog";
import { FormSelect } from "@/components/ui/select";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { useKept } from "@/lib/kept";
import { invoke } from "@/lib/transport";
import type { Bot, BotPictureValue, Catalog, ModelChoice } from "@/lib/types";
import { openBot, refreshProjects, useApp } from "@/store/app";
import { refreshHosts, useHosts } from "@/store/hosts";
import { toast } from "@/store/toast";
import { hostState, pickFolder, Steps } from "./ProjectDialog";

// New bot, in four steps: name and purpose, icon, where it runs (this computer or an SSH host
// from Settings > SSH hosts, and its home folder there, ~/leeway-bots/NAME unless another is chosen), then the one
// workbench its chats get and the model they start on. The computer and workbench stay as picked.

const schema = z.object({
  name: z.string().trim().min(1, "Give the bot a name."),
  picture: z.custom<BotPictureValue>(),
  purpose: z.string().trim().min(1, "Say what the bot is for."),
  computer: z.string(),
  workdir: z.string(),
  workbench: z.string(),
  model: z.string(),
});
type Form = z.infer<typeof schema>;

export const BOT_STEPS = ["Bot", "Icon", "Location", "Details"] as const;
const STEP_FIELDS: (keyof Form)[][] = [
  ["name", "purpose"],
  ["picture"],
  ["computer", "workdir"],
  ["workbench", "model"],
];
const LAST = BOT_STEPS.length - 1;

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
      describe="Set up a bot in four steps. Your choices are retained as you navigate."
      preventOutsideDismiss
      className="h-[min(82dvh,720px)] max-h-[calc(100dvh-20px)] w-[min(920px,calc(100vw-20px))]"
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
    defaultValues: {
      name: "",
      picture: { kind: "letter", tone: 0 },
      purpose: "",
      computer: "",
      workdir: "",
      workbench: "",
      model: "",
    },
  });
  const { register, handleSubmit, formState, watch, setValue, getValues } = form;
  const [error, setError] = useState<string | null>(null);
  const firstError = formState.errors.name?.message || formState.errors.purpose?.message;
  const name = watch("name") || "";
  const purpose = watch("purpose") || "";
  const [own, setOwn] = useState<BotPictureValue | null>(null);
  const heading = useRef<HTMLHeadingElement>(null);
  useEffect(() => {
    if (step > 0) heading.current?.focus();
  }, [step]);

  const save = handleSubmit(async (f) => {
    try {
      const dir = f.workdir.trim();
      const bot = await invoke<Bot>("create_bot", {
        name: f.name,
        purpose: f.purpose,
        picture: f.picture,
        workdir: f.computer ? { kind: "ssh", host: f.computer, path: dir } : dir ? { kind: "local", path: dir } : null,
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
        if (
          e.key === "Enter" &&
          (e.target as HTMLElement).tagName === "INPUT" &&
          (e.target as HTMLInputElement).type === "text" &&
          step !== 1
        ) {
          e.preventDefault();
          void submit();
        }
      }}
      className="flex flex-col gap-4"
    >
      <Steps step={step} onStep={onStep} labels={BOT_STEPS} />
      <div key={step} className="bot-wizard-step flex min-w-0 flex-col gap-4">
        <div>
          <h2 ref={heading} tabIndex={-1} className="m-0 text-[22px] font-semibold tracking-tight outline-none">
            {
              ["Tell us about your bot", "Choose your bot’s icon", "Where will it work?", "Configure its workspace"][
                step
              ]
            }
          </h2>
          <p className="m-0 mt-1 text-[13px] text-text-2">
            {
              [
                "Give it a name and describe the work it should own.",
                "Choose a character, use a simple icon or upload your own image.",
                "Choose a computer and home folder for its work.",
                "Choose the workbench and model it will use.",
              ][step]
            }
          </p>
        </div>
        <div className={cn(step !== 1 && "grid gap-6 md:grid-cols-[minmax(0,1fr)_260px]")}>
          <div className="flex min-w-0 flex-col gap-4">
            {step === 0 && (
              <>
                <label className="flex flex-col gap-1.5">
                  <span className="font-semibold">Name</span>
                  <input
                    className="field"
                    maxLength={100}
                    placeholder="Scout"
                    spellCheck={false}
                    autoComplete="off"
                    autoFocus
                    {...register("name")}
                  />
                </label>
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
              <PicturePicker
                name={name}
                value={form.watch("picture")}
                own={own}
                onChange={(picture) => {
                  if (picture.kind === "image") setOwn(picture);
                  form.setValue("picture", picture);
                }}
              />
            )}
            {step === 2 && (
              <>
                <Computers form={form} />
                <div className="flex flex-col gap-1.5">
                  <span className="font-semibold">Home folder</span>
                  <div className="flex gap-1.5">
                    <input
                      className="field flex-1 font-code text-[12.5px]"
                      placeholder={defaultHome(name)}
                      spellCheck={false}
                      aria-label="Home folder"
                      {...register("workdir")}
                    />
                    <Tip label="Choose a folder">
                      <Button size="icon" aria-label="Choose the home folder" onClick={() => void pickHome()}>
                        <Folder />
                      </Button>
                    </Tip>
                  </div>
                </div>
              </>
            )}
            {step === 3 && (
              <>
                <WorkbenchChoice form={form} />
                <ModelChoiceField form={form} />
              </>
            )}
          </div>
          {step !== 1 && (
            <aside className="hidden self-start rounded-xl border border-border bg-surface-2 p-5 md:block">
              <div className="text-[11px] font-semibold uppercase tracking-wide text-text-3">Your bot</div>
              <div className="mt-4 flex flex-col items-center text-center">
                <BotPicture name={name} picture={form.watch("picture")} size="lg" />
                <strong className="mt-2 w-full break-words text-[17px]">{name.trim() || "New bot"}</strong>
                <p className="m-0 mt-2 line-clamp-6 text-[12px] text-text-2">
                  {purpose.trim() || "Its purpose will appear here."}
                </p>
              </div>
              <div className="mt-5 border-t border-border pt-3 text-[12px] text-text-2">
                Step {step + 1} of {BOT_STEPS.length} · {BOT_STEPS[step]}
              </div>
            </aside>
          )}
        </div>
      </div>
      {(error || firstError) && (
        <p className="m-0 rounded-sm border border-border-strong px-2.5 py-2 text-[12.5px]">{error || firstError}</p>
      )}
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
  };
  const rows = [
    { name: "", state: "" },
    ...(list?.hosts || []).map((h) => ({ name: h.name, state: hostState(h.status) })),
  ];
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
              <span
                aria-hidden
                className={cn(
                  "grid size-4 shrink-0 place-items-center rounded-full border-[1.5px]",
                  on ? "border-text" : "border-border-strong",
                )}
              >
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

function WorkbenchChoice({ form }: { form: UseFormReturn<Form> }) {
  const [rows, setRows] = useState<{ name: string; title: string }[] | null>(null);
  useEffect(() => {
    invoke<Catalog>("list_workbenches")
      .then((c) =>
        setRows(c.workbenches.filter((r) => r.installed).map((r) => ({ name: r.name, title: r.title || r.name }))),
      )
      .catch(() => setRows([]));
  }, []);
  return (
    <label className="flex flex-col gap-1.5">
      <span className="font-semibold">Workbench</span>
      {rows === null ? (
        <span className="text-[12.5px] text-text-2">Loading…</span>
      ) : (
        <FormSelect<Form>
          name="workbench"
          control={form.control}
          label="Workbench"
          options={[{ value: "", label: "None" }, ...rows.map((r) => ({ value: r.name, label: r.title }))]}
        />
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
  const options = [
    { value: "", label: "Default" },
    ...(models || [])
      .filter((m) => m.value)
      .map((m) => ({ value: m.value, label: m.name ? `${m.name} (${m.value})` : m.value })),
  ];
  return (
    <label className="flex flex-col gap-1.5">
      <span className="font-semibold">Model</span>
      {models === null ? (
        <span className="text-[12.5px] text-text-2">Loading…</span>
      ) : (
        <FormSelect<Form> name="model" control={form.control} label="Model" options={options} />
      )}
    </label>
  );
}
