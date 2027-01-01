import { ArrowLeft, ArrowRight, Bot, FolderKanban, MessagesSquare, Palette, Settings2 } from "lucide-react";
import { useEffect, useState } from "react";
import { Button } from "@/components/ui/button";
import { Dialog } from "@/components/ui/dialog";
import { GUIDE_STEPS, TEAM_TEMPLATES } from "@/lib/onboarding";
import { openBotDialog } from "@/components/pages/BotsPage";
import { openProjectDialog } from "@/components/pages/ProjectMenu";
import { openSettings, useApp } from "@/store/app";
import {
  finishGuide,
  hideGuide,
  moveGuide,
  openGuide,
  suspendGuide,
  useOnboarding,
} from "@/store/onboarding";

export function OnboardingDialog() {
  const { open, progress, waiting } = useOnboarding();
  const settings = useApp((s) => s.settings);
  const botDialog = useApp((s) => s.botDialog);
  const projectDialog = useApp((s) => s.projectDialog);
  const info = useApp((s) => s.info);
  const bots = useApp((s) => s.bots);
  const [template, setTemplate] = useState(0);
  const [role, setRole] = useState(0);
  const [roleDrafts, setRoleDrafts] = useState<Record<string, string>>({});
  const selected = TEAM_TEMPLATES[template] ?? TEAM_TEMPLATES[0];
  const roleKey = `${selected.id}:${role}`;
  const purpose = roleDrafts[roleKey] ?? selected.roles[role]?.[1] ?? "";
  const providerReady =
    info?.chatgpt?.signed_in ||
    info?.providers.some((p) => !p.media_only && ((p.key && p.key !== "missing") || !!p.key_command || p.added));
  const step = progress.step;

  // Existing dialogs own all settings and creation. Return here when the person closes them, including Cancel.
  useEffect(() => {
    if (
      (waiting === "settings" && !settings) ||
      (waiting === "bot" && !botDialog) ||
      (waiting === "project" && !projectDialog)
    )
      openGuide();
  }, [waiting, settings, botDialog, projectDialog]);

  const settingsFor = async (pane: "appearance" | "providers" | "model") => {
    // The existing settings entry refreshes AppInfo before opening. Hide the guide after that dialog is open.
    await openSettings(pane);
    suspendGuide("settings");
  };
  const choose = (i: number) => {
    const next = TEAM_TEMPLATES[i];
    if (!next) return;
    setTemplate(i);
    setRole(0);
  };
  return (
    <Dialog
      open={open && !settings && !botDialog && !projectDialog}
      onClose={hideGuide}
      title="Get started with Leeway"
      describe="Optional setup guide. Every step can be skipped. Resume from Commands."
      className="w-[min(640px,calc(100vw-32px))]"
      footer={
        <>
          <Button variant="ghost" onClick={finishGuide}>
            Skip setup
          </Button>
          <span className="flex-1" />
          <Button variant="ghost" disabled={step === 0} onClick={() => moveGuide(-1)}>
            <ArrowLeft /> Back
          </Button>
          {step < GUIDE_STEPS.length - 1 ? (
            <Button variant="primary" onClick={() => moveGuide(1)}>
              Next <ArrowRight />
            </Button>
          ) : (
            <Button variant="primary" onClick={finishGuide}>
              Finish
            </Button>
          )}
        </>
      }
    >
      <div className="flex flex-col gap-4">
        <ol aria-label="Setup progress" className="m-0 grid list-none grid-cols-5 gap-1.5 p-0">
          {GUIDE_STEPS.map((label, i) => (
            <li key={label} aria-current={i === step ? "step" : undefined} className="min-w-0 text-center">
              <span className={`mb-1.5 block h-1 rounded-full ${i <= step ? "bg-text" : "bg-border"}`} />
              <span className={`text-[11px] ${i === step ? "font-semibold text-text" : "text-text-3"}`}>{label}</span>
            </li>
          ))}
        </ol>
        <p className="m-0 text-xs text-text-3">
          Step {step + 1} of {GUIDE_STEPS.length} · Your choices are yours. Nothing is required.
        </p>
        {step === 0 && (
          <section className="grid gap-3">
            <Palette className="size-6 text-text-2" />
            <h2 className="m-0 text-page-title">Make it feel like yours</h2>
            <p className="m-0 text-sm text-text-2">
              Choose a light or dark theme, Classic or Glass, wallpaper and font. Keep the current appearance if you
              prefer.
            </p>
            <Button variant="outline" className="justify-self-start" onClick={() => void settingsFor("appearance")}>
              Open Appearance
            </Button>
          </section>
        )}
        {step === 1 && (
          <section className="grid gap-3">
            <Settings2 className="size-6 text-text-2" />
            <h2 className="m-0 text-page-title">Choose a model provider</h2>
            <p className="m-0 text-sm text-text-2">
              Connect a provider you already use, or add one in Settings. Select the model for new sessions after
              configuring access.
            </p>
            <div className="rounded-md border border-border bg-side p-3 text-sm text-text-2">
              {providerReady
                ? `Provider settings found · Current model: ${info?.effective.model || "not selected"}. Check the provider before use.`
                : "No chat provider configuration detected. You can explore Leeway without one."}
            </div>
            <div className="flex flex-wrap gap-2">
              <Button variant="outline" onClick={() => void settingsFor("providers")}>
                Configure providers
              </Button>
              <Button variant="outline" onClick={() => void settingsFor("model")}>
                Choose model
              </Button>
            </div>
          </section>
        )}
        {step === 2 && (
          <section className="grid gap-3">
            <h2 className="m-0 text-page-title">Three ways to work</h2>
            <div className="grid gap-2">
              {[
                [FolderKanban, "Spaces", "A workspace for related sessions, files, tools and instructions."],
                [
                  Bot,
                  "Bots",
                  "Standing assistants with a purpose, their own conversation, memory and background tasks.",
                ],
                [
                  MessagesSquare,
                  "Conversations",
                  "Ask questions, explore ideas and continue a conversation directly with the assistant.",
                ],
              ].map(([Icon, title, text]) => {
                const Glyph = Icon as typeof Bot;
                return (
                  <div key={String(title)} className="flex gap-3 rounded-md border border-border bg-side p-3">
                    <Glyph className="size-5 shrink-0 text-text-2" />
                    <div>
                      <strong className="text-sm">{String(title)}</strong>
                      <p className="m-0 text-sm text-text-2">{String(text)}</p>
                    </div>
                  </div>
                );
              })}
            </div>
            <Button
              variant="outline"
              className="justify-self-start"
              onClick={() => {
                openProjectDialog(null);
                suspendGuide("project");
              }}
            >
              Create a Space (optional)
            </Button>
          </section>
        )}
        {step === 3 && (
          <section className="grid gap-3">
            <Bot className="size-6 text-text-2" />
            <h2 className="m-0 text-page-title">Meet your first bot</h2>
            <p className="m-0 text-sm text-text-2">
              Give it a name and an editable purpose. Describe the outcome you want, its limits and when to escalate to
              you. You choose its model and permissions in the bot wizard.
            </p>
            {bots.length > 0 && (
              <p className="m-0 rounded-md border border-border bg-side p-3 text-sm">
                You already have {bots.length} bot{bots.length === 1 ? "" : "s"}. Reuse them instead of creating
                duplicates.
              </p>
            )}
            <Button
              variant="outline"
              className="justify-self-start"
              onClick={() => {
                openBotDialog();
                suspendGuide("bot");
              }}
            >
              Open bot wizard
            </Button>
          </section>
        )}
        {step === 4 && (
          <section className="grid gap-3">
            <h2 className="m-0 text-page-title">Explore bot roles (optional)</h2>
            <p className="m-0 text-sm text-text-2">
              Use a template as inspiration. Roles are suggestions, not bot identities or permissions. Create missing
              bots individually in the wizard and review their purposes.
            </p>
            <div role="group" aria-label="Team template" className="flex flex-wrap gap-2">
              {TEAM_TEMPLATES.map((t, i) => (
                <Button
                  key={t.id}
                  variant={template === i ? "primary" : "outline"}
                  aria-pressed={template === i}
                  onClick={() => choose(i)}
                >
                  {t.title}
                </Button>
              ))}
            </div>
            <div role="group" aria-label="Suggested role" className="flex flex-wrap gap-1.5">
              {selected.roles.map(([title], i) => (
                <Button
                  key={title}
                  size="sm"
                  variant={role === i ? "primary" : "outline"}
                  aria-pressed={role === i}
                  onClick={() => setRole(i)}
                >
                  {title}
                </Button>
              ))}
            </div>
            <label className="grid gap-1 text-sm font-medium">
              Role purpose draft
              <textarea
                className="control-field px-3 py-2"
                rows={3}
                value={purpose}
                onChange={(e) => setRoleDrafts((prev) => ({ ...prev, [roleKey]: e.target.value }))}
              />
            </label>
            <p className="m-0 text-xs text-text-3">
              Copy or edit this purpose in the bot wizard. The role draft does not change any existing bot.
            </p>
            <div className="flex flex-wrap gap-2">
              <Button
                variant="outline"
                onClick={() => {
                  openBotDialog();
                  suspendGuide("bot");
                }}
              >
                Create a missing bot
              </Button>
            </div>
          </section>
        )}
      </div>
    </Dialog>
  );
}
