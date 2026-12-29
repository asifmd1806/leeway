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
import { COORDINATOR_PURPOSE, identityForPortrait, portraitPersona, type IdentityEdits } from "@/lib/botPersonas";
import { cn } from "@/lib/cn";
import { useKept } from "@/lib/kept";
import { useInstalledWorkbenchChoices } from "@/lib/workbenchChoices";
import { invoke } from "@/lib/transport";
import type { Bot, BotPictureValue, ModelChoice } from "@/lib/types";
import { openBot, refreshProjects, useApp } from "@/store/app";
import { refreshHosts, useHosts } from "@/store/hosts";
import { toast } from "@/store/toast";
import { hostState, pickFolder, Steps } from "./ProjectDialog";

// New bot, in four steps: portrait, name and purpose, where it runs (this computer or an SSH host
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

export const BOT_STEPS = ["Portrait", "Bot", "Location", "Details"] as const;
const STEP_FIELDS: (keyof Form)[][] = [
  ["picture"],
  ["name", "purpose"],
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
      describe="Choose a portrait, make the bot your own, then pick its computer and details. Your choices are retained as you navigate."
      preventOutsideDismiss
      className={cn(
        "max-h-[calc(100dvh-20px)] transition-[width,height] duration-150 motion-reduce:transition-none",
        step === 0 ? "h-[min(82dvh,660px)] w-[min(880px,calc(100vw-20px))]" : "w-[min(620px,calc(100vw-20px))]",
      )}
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
  const firstError = step === 1 && (formState.errors.name?.message || formState.errors.purpose?.message);
  const name = watch("name") || "";
  const purpose = watch("purpose") || "";
  const picture = watch("picture");
  const suggestion = portraitPersona(picture);
  // Only actual input events mark a field as edited. Navigation and programmatic suggestions do not.
  const edited = useRef<IdentityEdits>({ name: false, purpose: false });
  const [own, setOwn] = useState<BotPictureValue | null>(null);
  const choosePicture = (next: BotPictureValue) => {
    if (next.kind === "image") setOwn(next);
    const identity = identityForPortrait(
      { name: getValues("name"), purpose: getValues("purpose") },
      edited.current,
      next,
    );
    setValue("picture", next);
    if (!edited.current.name) setValue("name", identity.name);
    if (!edited.current.purpose) setValue("purpose", identity.purpose);
  };

  const heading = useRef<HTMLHeadingElement>(null);
  const previousStep = useRef(step);
  useEffect(() => {
    // Leave initial modal autofocus to Dialog; announce every subsequent step, including Portrait.
    if (step !== previousStep.current) heading.current?.focus();
    previousStep.current = step;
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
          step !== 0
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
              ["Choose your bot’s portrait", "Make the bot your own", "Where will it work?", "Configure its workspace"][
                step
              ]
            }
          </h2>
          <p className="m-0 mt-1 text-[13px] text-text-2">
            {
              [
                "Choose a character to suggest a role, use a simple icon or upload your own image.",
                "You can change the suggested name and purpose, or write your own.",
                "Choose a computer and home folder for its work.",
                "Choose the workbench and model it will use.",
              ][step]
            }
          </p>
        </div>
        <div className="flex min-w-0 flex-col gap-4">
          {step === 0 && (
            <>
              <div className="flex flex-wrap items-center justify-between gap-2">
                <span className="text-[12px] text-text-2">Portraits are optional.</span>
                <Button
                  type="button"
                  onClick={() => {
                    choosePicture({ kind: "letter", tone: 0 });
                    onStep(1);
                  }}
                >
                  Skip portrait
                </Button>
              </div>
              <PicturePicker name={name} value={picture} own={own} onChange={choosePicture} />
            </>
          )}
          {step === 1 && (
            <div className="grid grid-cols-[27%_minmax(0,1fr)] items-start gap-4">
              <div className="flex min-w-0 flex-col items-center gap-2 pt-1">
                <BotPicture name={name} picture={picture} size="wizard" />
                {suggestion && (
                  <span className="w-full break-words text-center text-[11px] text-text-2">{suggestion.name}</span>
                )}
                <button
                  type="button"
                  onClick={() => onStep(0)}
                  className="rounded-sm text-[12px] text-text-2 underline underline-offset-2 hover:text-text"
                >
                  Change portrait
                </button>
              </div>
              <div className="flex min-w-0 flex-col gap-4">
                <label className="flex flex-col gap-1.5">
                  <span className="font-semibold">Name</span>
                  <input
                    className="field"
                    maxLength={100}
                    placeholder="Scout"
                    spellCheck={false}
                    autoComplete="off"
                    {...register("name", {
                      onChange: () => {
                        edited.current.name = true;
                      },
                    })}
                  />
                </label>
                {suggestion && edited.current.name && name !== suggestion.name && (
                  <button
                    type="button"
                    className="self-start rounded-sm text-[12px] text-text-2 underline hover:text-text"
                    onClick={() => setValue("name", suggestion.name, { shouldValidate: true })}
                  >
                    Use suggested name
                  </button>
                )}
                <label className="flex flex-col gap-1.5">
                  <span className="font-semibold">Purpose</span>
                  <textarea
                    className="field min-h-[104px] resize-y"
                    maxLength={1000}
                    rows={5}
                    placeholder="Keeps an eye on our competitors' pricing pages and writes me a summary every Monday."
                    {...register("purpose", {
                      onChange: () => {
                        edited.current.purpose = true;
                      },
                    })}
                  />
                </label>
                {suggestion && edited.current.purpose && purpose !== suggestion.purpose && (
                  <button
                    type="button"
                    className="self-start rounded-sm text-[12px] text-text-2 underline hover:text-text"
                    onClick={() => setValue("purpose", suggestion.purpose, { shouldValidate: true })}
                  >
                    Use suggested purpose
                  </button>
                )}
                <div className="flex flex-col items-start gap-1.5 rounded-md border border-border p-3">
                  <span className="text-[12px] font-semibold">Suggested role · Coordinator</span>
                  <p className="m-0 text-[12px] text-text-2">
                    Coordinate work across bots, track dependencies, and bring verified results together.
                  </p>
                  <Button
                    type="button"
                    size="sm"
                    variant="outline"
                    onClick={() => {
                      edited.current.purpose = true;
                      setValue("purpose", COORDINATOR_PURPOSE, { shouldValidate: true });
                    }}
                  >
                    Use Coordinator purpose
                  </Button>
                </div>
                <p className="m-0 text-[12px] text-text-2">
                  A portrait or role suggests a focus, not tools, permissions or primary-bot status. Your edits stay
                  when you change portraits.
                </p>
              </div>
            </div>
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
  const { rows, options } = useInstalledWorkbenchChoices();
  return (
    <label className="flex flex-col gap-1.5">
      <span className="font-semibold">Workbench</span>
      {rows === null ? (
        <span className="text-[12.5px] text-text-2">Loading…</span>
      ) : (
        <FormSelect<Form> name="workbench" control={form.control} label="Workbench" options={options} />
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
