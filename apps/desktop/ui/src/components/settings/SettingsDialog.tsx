import { zodResolver } from "@hookform/resolvers/zod";
import { LayoutPanelLeft, X } from "lucide-react";
import { Dialog as D } from "radix-ui";
import { useEffect, useRef, useState } from "react";
import { FormProvider, useForm } from "react-hook-form";
import { Mark } from "@/components/shell/Mark";
import { Button } from "@/components/ui/button";
import { applyAppearance, applyWidth } from "@/lib/appearance";
import { cn } from "@/lib/cn";
import { navigationIconClass } from "@/lib/navigationIcons";
import { useKept } from "@/lib/kept";
import type { AppInfo } from "@/lib/types";
import { saveSettings, useApp, type SettingsPane } from "@/store/app";
import { useHosts } from "@/store/hosts";
import { toast } from "@/store/toast";
import { applyUi, setUi, useUi } from "@/store/ui";
import { AppearancePane } from "./AppearancePane";
import { fromInfo, lookFrom, schema, toSettings, uiFrom, viewFrom, type Form } from "./form";
import { HostsPane } from "./HostsPane";
import { WebPane } from "./WebPane";
import { ModelPane } from "./ModelPane";
import { PluginsPane } from "./PluginsPane";
import { ProvidersPane } from "./ProvidersPane";
import {
  ALL_SECTIONS,
  SECTIONS,
  paneWorkbench,
  refreshWorkbenchSections,
  resetProviderPage,
  useProviderPage,
  useWorkbenchSections,
  workbenchPane,
  type SectionInfo,
} from "./sections";
import { SandboxPane } from "./SandboxPane";
import { NotificationsPane } from "./NotificationsPane";
import { SessionPane } from "./SessionPane";
import { SkillsPane } from "./SkillsPane";
import { VoicePane } from "./VoicePane";
import { Version } from "./Version";
import { WorkbenchesPane } from "./WorkbenchesPane";
import { WorkbenchSettingsPane } from "./WorkbenchSettingsPane";

// Closing without saving puts the saved look and transcript width back.
function restore() {
  useUi.setState({ preview: null });
  applyUi();
}

const go = (pane: SettingsPane) => {
  if (pane === "providers") resetProviderPage();
  useApp.setState({ settings: pane });
};

// Settings: the sections listed down the left, the chosen section's settings on the right, and Save at the foot.
// Fields from every section are one form, saved together; installs, keys and sign-ins happen at once.
export function SettingsDialog() {
  const live = useApp((s) => s.settings);
  const info = useApp((s) => s.info);
  const open = !!live && !!info;
  // While the dialog fades out it keeps the section it showed. Each opening starts a fresh form.
  const pane = useKept(live);
  const opens = useRef(0);
  const wasOpen = useRef(false);
  if (open && !wasOpen.current) opens.current++;
  wasOpen.current = open;
  useEffect(() => {
    if (open) void refreshWorkbenchSections();
  }, [open]);
  const close = () => {
    useApp.setState({ settings: null });
    resetProviderPage();
    restore();
  };
  return (
    <D.Root open={open} onOpenChange={(o) => !o && close()}>
      <D.Portal>
        <D.Overlay className="backdrop fixed inset-0 z-30 bg-[var(--backdrop)]" />
        <D.Content
          className="fixed left-1/2 top-1/2 z-30 flex h-[min(760px,calc(100vh-32px))] w-[min(1040px,calc(100vw-32px))] -translate-x-1/2 -translate-y-1/2 overflow-hidden rounded-lg border border-border-strong bg-bg shadow-pop modal outline-none"
          onEscapeKeyDown={(e) => {
            // Escape in a field leaves the field first.
            if (
              document.activeElement instanceof HTMLInputElement &&
              document.activeElement.value &&
              document.activeElement.type === "search"
            )
              e.preventDefault();
          }}
        >
          <D.Description className="sr-only">Leeway's settings</D.Description>
          {pane && info && <SettingsForm key={opens.current} info={info} pane={pane} onClose={close} />}
        </D.Content>
      </D.Portal>
    </D.Root>
  );
}

// The sections down the left, with each installed workbench's own section after Workbenches.
function useSections(): { group: string; items: SectionInfo[] }[] {
  const benches = useWorkbenchSections((s) => s.items);
  return SECTIONS.map((g) =>
    g.group === "Extensions"
      ? {
          ...g,
          items: [
            ...g.items,
            ...benches.map(
              (b): SectionInfo => ({
                id: workbenchPane(b.name),
                title: b.title,
                icon: LayoutPanelLeft,
                tone: "slate",
              }),
            ),
          ],
        }
      : g,
  );
}

function Nav({ pane }: { pane: SettingsPane }) {
  const version = useApp((s) => s.info?.version);
  const sections = useSections();
  return (
    <nav
      aria-label="Settings sections"
      className="flex w-[232px] shrink-0 flex-col border-r border-border bg-side max-[720px]:w-[64px]"
    >
      <div className="flex items-center gap-2.5 px-5 pb-3 pt-5 max-[720px]:justify-center max-[720px]:px-0">
        <Mark />
        <D.Title className="m-0 text-[15px] font-semibold max-[720px]:sr-only">Settings</D.Title>
      </div>
      <div className="flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto px-3 pb-4 max-[720px]:px-2">
        {sections.map((g) => (
          <div key={g.group} className="flex flex-col gap-px">
            <div className="px-2.5 pb-1 text-[11px] font-semibold uppercase tracking-[.07em] text-text-3 max-[720px]:sr-only">
              {g.group}
            </div>
            {g.items.map((s) => {
              const Icon = s.icon;
              const on = s.id === pane;
              return (
                <button
                  key={s.id}
                  type="button"
                  aria-current={on ? "page" : undefined}
                  title={s.title}
                  onClick={() => go(s.id)}
                  className={cn(
                    "flex items-center gap-2.5 rounded-sm px-2.5 py-[7px] text-left text-[13.5px] text-text-2 hover:bg-surface-2 hover:text-text max-[720px]:justify-center",
                    on && "bg-surface-2 font-semibold text-text",
                  )}
                >
                  <Icon className={cn("size-4 shrink-0", navigationIconClass(s.tone))} />
                  <span className="truncate max-[720px]:sr-only">{s.title}</span>
                </button>
              );
            })}
          </div>
        ))}
      </div>
      {version && <Version version={version} />}
    </nav>
  );
}

function SettingsForm({ info, pane, onClose }: { info: AppInfo; pane: SettingsPane; onClose: () => void }) {
  // The fields start from the settings as they were when the dialog opened; a sign-in that lands meanwhile only
  // changes the account lines, which read `info` directly.
  const [initial] = useState(() => fromInfo(info, useUi.getState()));
  const form = useForm<Form>({ resolver: zodResolver(schema), defaultValues: initial });
  const [error, setError] = useState<string | null>(null);
  const [wallpaperBusy, setWallpaperBusy] = useState(false);
  const saved = useRef(info.settings);
  const body = useRef<HTMLDivElement>(null);
  const bench = paneWorkbench(pane);
  const benchTitle = useWorkbenchSections((s) => s.items.find((b) => b.name === bench)?.title);
  const section: SectionInfo = bench
    ? { id: pane, title: benchTitle || bench, icon: LayoutPanelLeft, tone: "slate" }
    : ALL_SECTIONS.find((s) => s.id === pane) || ALL_SECTIONS[0];

  // Changes show straight away: the look on the whole window, the transcript view and width behind the dialog.
  useEffect(() => {
    const sub = form.watch((v) => {
      applyAppearance(lookFrom(v as Partial<Form>));
      const view = viewFrom(v as Partial<Form>);
      useUi.setState({ preview: view });
      applyWidth(view);
    });
    return () => sub.unsubscribe();
  }, [form]);

  useEffect(() => {
    body.current?.scrollTo({ top: 0 });
  }, [pane]);

  const onSubmit = form.handleSubmit(
    async (f) => {
      if (wallpaperBusy) return setError("Wait for the wallpaper image to finish preparing.");
      try {
        // Leeway's own plugins (Settings > Plugins) and voice (Settings > Voice) are saved at once, so the latest
        // saved choices stand.
        const latest = useApp.getState().info?.settings;
        const plugins = latest?.plugins ?? saved.current.plugins;
        const voice = latest?.voice ?? saved.current.voice;
        await saveSettings(toSettings({ ...saved.current, plugins, voice }, f), {});
        const ui = uiFrom(f);
        setUi(ui, !!(ui.look.glass_light.image || ui.look.glass_dark.image));
        useApp.setState({ settings: null });
        resetProviderPage();
        toast("Settings saved. New sessions use them.");
      } catch (e) {
        setError(String(e));
      }
    },
    (errs) =>
      setError(
        Object.values(errs)
          .map((e) => e?.message)
          .filter(Boolean)
          .join(" ") || "Some settings aren't valid.",
      ),
  );

  const dirty = form.formState.isDirty;
  // Adding or changing a provider puts that form's own buttons in the footer (see ProvidersPane).
  const providerForm = useProviderPage((s) => s.adding || !!s.form);
  // So does the SSH host form (see HostsPane).
  const hostForm = useHosts((s) => !!s.form);
  const own = (providerForm && pane === "providers") || (hostForm && pane === "hosts");
  return (
    <FormProvider {...form}>
      <Nav pane={pane} />
      <form className="flex min-w-0 flex-1 flex-col" onSubmit={(e) => void onSubmit(e)} noValidate>
        <header className="flex items-start gap-3 border-b border-border px-8 pb-4 pt-5">
          <div className="flex min-w-0 flex-1 flex-col gap-1">
            <h2 className="m-0 text-[18px] font-semibold tracking-[-.01em]">{section.title}</h2>
            {section.help && <p className="m-0 text-[12.5px] text-text-2">{section.help}</p>}
          </div>
          <D.Close asChild>
            <Button variant="ghost" size="icon" aria-label="Close settings" className="-mr-3 -mt-1">
              <X />
            </Button>
          </D.Close>
        </header>
        <div ref={body} className="min-h-0 flex-1 overflow-y-auto px-8 py-5">
          <div
            key={pane}
            className={cn("enter-fade mx-auto", pane === "appearance" ? "max-w-[1000px]" : "max-w-[760px]")}
          >
            {pane === "model" && <ModelPane />}
            {pane === "session" && <SessionPane />}
            {pane === "notifications" && <NotificationsPane />}
            {pane === "sandbox" && <SandboxPane />}
            {pane === "appearance" && <AppearancePane onWallpaperBusy={setWallpaperBusy} />}
            {pane === "providers" && <ProvidersPane />}
            {pane === "voice" && <VoicePane />}
            {pane === "plugins" && <PluginsPane />}
            {pane === "skills" && <SkillsPane />}
            {pane === "workbenches" && <WorkbenchesPane />}
            {pane === "hosts" && <HostsPane />}
            {pane === "web" && <WebPane />}
            {bench && <WorkbenchSettingsPane key={bench} name={bench} />}
          </div>
        </div>
        {/* Settings > Web app acts at once, so it has nothing to save. */}
        {pane !== "web" && (
          <footer id="settings-footer" className="flex items-center gap-2 border-t border-border px-8 py-3">
            {!own && (
              <>
                <span className="min-w-0 flex-1 truncate text-[12.5px] text-text-3">
                  {error ? (
                    <span className="text-text">{error}</span>
                  ) : dirty ? (
                    "You have changes that aren't saved."
                  ) : null}
                </span>
                <Button onClick={onClose}>Cancel</Button>
                <Button variant="primary" type="submit" disabled={wallpaperBusy}>
                  Save
                </Button>
              </>
            )}
          </footer>
        )}
      </form>
    </FormProvider>
  );
}
