// Settings > Plugins: the plugins every session gets. Every switch here takes effect at once, the plugins built into
// Leeway too (saved straight away, like those from marketplaces). A project's own plugins are in that project's settings.
import { useMemo, useState } from "react";
import { PluginBrowser, type BuiltIn } from "@/components/plugins/PluginBrowser";
import { saveSettings, useApp } from "@/store/app";
import { toast } from "@/store/toast";

export function PluginsPane() {
  const info = useApp((s) => s.info);
  // Saved at once, so the saved settings say which are on.
  const on = useMemo(() => info?.settings.plugins || [], [info]);
  const [busy, setBusy] = useState(false);
  const builtIns = useMemo<BuiltIn[]>(
    () =>
      (info?.plugins || []).map((p) => ({
        name: p.name,
        description: p.description,
        on: on.includes(p.name),
        busy,
        toggle: async () => {
          const s = useApp.getState().info?.settings;
          if (!s) return;
          const next = on.includes(p.name) ? on.filter((x) => x !== p.name) : [...on, p.name];
          setBusy(true);
          try {
            await saveSettings({ ...s, plugins: next }, {});
            toast(`${p.name} is ${next.includes(p.name) ? "on" : "off"} for new sessions.`);
          } catch (e) {
            toast(String(e), 8000);
          } finally {
            setBusy(false);
          }
        },
      })),
    [info, on, busy],
  );
  return <PluginBrowser builtIns={builtIns} />;
}
