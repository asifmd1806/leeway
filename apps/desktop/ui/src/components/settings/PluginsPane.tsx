// Settings > Plugins: the plugins every session gets. Plugins from marketplaces take effect at once; the ones built
// into Leeway are form fields, saved with Save. A project's own plugins are in that project's settings.
import { useMemo } from "react";
import { useFormContext } from "react-hook-form";
import { PluginBrowser, type BuiltIn } from "@/components/plugins/PluginBrowser";
import { useApp } from "@/store/app";
import type { Form } from "./form";

export function PluginsPane() {
  const info = useApp((s) => s.info);
  const { watch, setValue } = useFormContext<Form>();
  const on = watch("plugins");
  const builtIns = useMemo<BuiltIn[]>(
    () =>
      (info?.plugins || []).map((p) => ({
        name: p.name,
        description: p.description,
        on: on.includes(p.name),
        toggle: () => setValue("plugins", on.includes(p.name) ? on.filter((x) => x !== p.name) : [...on, p.name], { shouldDirty: true }),
      })),
    [info, on, setValue],
  );
  return <PluginBrowser builtIns={builtIns} />;
}
