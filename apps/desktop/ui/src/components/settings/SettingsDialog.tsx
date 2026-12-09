import { zodResolver } from "@hookform/resolvers/zod";
import { Tabs } from "radix-ui";
import { useEffect, useRef, useState } from "react";
import { FormProvider, useForm } from "react-hook-form";
import { Dialog } from "@/components/ui/dialog";
import { Button } from "@/components/ui/button";
import { applyAppearance, applyWidth } from "@/lib/appearance";
import type { AppInfo } from "@/lib/types";
import { saveSettings, useApp, type SettingsPane } from "@/store/app";
import { toast } from "@/store/toast";
import { AppearancePane } from "./AppearancePane";
import { fromInfo, keyEnvFor, lookFrom, schema, sessionFrom, toSettings, type Form } from "./form";
import { ModelPane } from "./ModelPane";
import { ProvidersPane } from "./ProvidersPane";
import { SessionPane } from "./SessionPane";
import { ToolsPane } from "./ToolsPane";
import { PluginsPane } from "./PluginsPane";
import { WorkbenchesPane } from "./WorkbenchesPane";

const PANES: { id: SettingsPane; title: string }[] = [
  { id: "model", title: "Model" },
  { id: "providers", title: "Providers" },
  { id: "session", title: "Session" },
  { id: "appearance", title: "Appearance" },
  { id: "tools", title: "Tools & plugins" },
  { id: "workbenches", title: "Workbenches" },
  { id: "plugins", title: "Plugins" },
];

// Closing without saving puts the saved look and transcript width back.
function restore() {
  const info = useApp.getState().info;
  useApp.setState({ sessionPreview: null });
  applyAppearance(info?.settings?.appearance);
  applyWidth(info?.settings?.session);
}

export function SettingsDialog() {
  const pane = useApp((s) => s.settings);
  const info = useApp((s) => s.info);
  const close = () => {
    useApp.setState({ settings: null });
    restore();
  };
  const formId = "settings-form";
  return (
    <Dialog
      open={!!pane && !!info}
      onClose={close}
      title="Settings"
      className="w-[min(720px,calc(100vw-32px))]"
      footer={
        <>
          <Button onClick={close}>Cancel</Button>
          <Button variant="primary" type="submit" form={formId}>
            Save
          </Button>
        </>
      }
    >
      {pane && info && <SettingsForm id={formId} info={info} pane={pane} />}
    </Dialog>
  );
}

function SettingsForm({ id, info, pane }: { id: string; info: AppInfo; pane: SettingsPane }) {
  // The fields start from the settings as they were when the dialog opened; a sign-in that lands meanwhile only
  // changes the account lines, which read `info` directly.
  const [initial] = useState(() => fromInfo(info));
  const form = useForm<Form>({ resolver: zodResolver(schema), defaultValues: initial });
  const [error, setError] = useState<string | null>(null);
  const saved = useRef(info.settings);

  // Changes show straight away: the look on the whole window, the transcript view and width behind the dialog.
  useEffect(() => {
    const sub = form.watch((v) => {
      applyAppearance(lookFrom(v as Partial<Form>));
      const session = sessionFrom(v as Partial<Form>);
      useApp.setState({ sessionPreview: session });
      applyWidth(session);
    });
    return () => sub.unsubscribe();
  }, [form]);

  const save = async (f: Form, keys: Record<string, string>) => {
    try {
      await saveSettings(toSettings(saved.current, f), keys);
      useApp.setState({ settings: null });
      toast("Settings saved. New sessions use them.");
    } catch (e) {
      setError(String(e));
    }
  };

  const onSubmit = form.handleSubmit(
    (f) => {
      const key = f.key.trim();
      return save(f, key ? { [keyEnvFor(info, f.provider, f.api_key_env)]: key } : {});
    },
    (errs) => setError(Object.values(errs).map((e) => e?.message).filter(Boolean).join(" ") || "Some settings aren't valid."),
  );

  const clearKey = () => {
    const f = form.getValues();
    void save(f, { [keyEnvFor(info, f.provider, f.api_key_env)]: "" });
  };

  return (
    <FormProvider {...form}>
      <form id={id} onSubmit={(e) => void onSubmit(e)} noValidate>
        <Tabs.Root value={pane} onValueChange={(v) => useApp.setState({ settings: v as SettingsPane })}>
          <Tabs.List aria-label="Settings" className="-mx-5 -mt-4 mb-4 flex gap-0.5 overflow-x-auto border-b border-border px-4">
            {PANES.map((p) => (
              <Tabs.Trigger
                key={p.id}
                value={p.id}
                className="-mb-px whitespace-nowrap border-b-2 border-transparent px-3 py-2.5 text-[13px] font-medium text-text-2 hover:text-text data-[state=active]:border-text data-[state=active]:font-semibold data-[state=active]:text-text"
              >
                {p.title}
              </Tabs.Trigger>
            ))}
          </Tabs.List>
          <Tabs.Content value="model" className="outline-none">
            <ModelPane onClearKey={clearKey} />
          </Tabs.Content>
          <Tabs.Content value="providers" className="outline-none">
            <ProvidersPane />
          </Tabs.Content>
          <Tabs.Content value="session" className="outline-none">
            <SessionPane />
          </Tabs.Content>
          <Tabs.Content value="appearance" className="outline-none">
            <AppearancePane />
          </Tabs.Content>
          <Tabs.Content value="tools" className="outline-none">
            <ToolsPane />
          </Tabs.Content>
          <Tabs.Content value="workbenches" className="outline-none">
            <WorkbenchesPane />
          </Tabs.Content>
          <Tabs.Content value="plugins" className="outline-none">
            <PluginsPane />
          </Tabs.Content>
        </Tabs.Root>
        {error && <p className="mb-0 mt-3 rounded-sm border border-border-strong px-2.5 py-2 text-[12.5px]">{error}</p>}
      </form>
    </FormProvider>
  );
}
