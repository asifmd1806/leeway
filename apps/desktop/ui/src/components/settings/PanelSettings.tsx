import { Controller, useFormContext } from "react-hook-form";
import { Segmented } from "@/components/ui/misc";
import type { CatalogRow } from "@/lib/types";
import type { Form } from "./form";
import { PaneHead, Setting } from "./parts";

type Side = "left" | "right";
const SIDES: { value: Side; label: string }[] = [
  { value: "left", label: "Left" },
  { value: "right", label: "Right" },
];

// Settings > Workbenches, above the workbenches: where a Markdown file's preview shows.
export function PreviewSetting() {
  const { control } = useFormContext<Form>();
  return (
    <>
      <PaneHead>Side panel</PaneHead>
      <Setting label="Markdown preview">
        <Controller
          control={control}
          name="preview"
          render={({ field }) => (
            <Segmented<Form["preview"]>
              label="Markdown preview"
              value={field.value}
              onChange={field.onChange}
              options={[
                { value: "side", label: "Beside the editor" },
                { value: "tab", label: "In a new tab" },
              ]}
            />
          )}
        />
      </Setting>
    </>
  );
}

// An installed workbench's own settings: which side each of its panels shows on. Files, Artifacts and Terminal are
// the app's and always on the right, so they aren't listed.
export function PanelSides({ r }: { r: CatalogRow }) {
  const { control } = useFormContext<Form>();
  const panels = (r.panels || []).filter((p) => p.id);
  if (!r.installed || !panels.length) return null;
  return (
    <Controller
      control={control}
      name="panel_sides"
      render={({ field }) => {
        const mine = field.value[r.name] || {};
        const set = (id: string, side: Side, own: Side) => {
          const next = { ...mine, [id]: side };
          if (side === own) delete next[id];
          const all = { ...field.value, [r.name]: next };
          if (!Object.keys(next).length) delete all[r.name];
          field.onChange(all);
        };
        return (
          <div role="group" aria-label={`${r.title || r.name} panels`} className="grid grid-cols-[minmax(0,1fr)_auto] items-center gap-x-3 gap-y-1.5 border-t border-border pt-2.5">
            {panels.map((p) => {
              const own: Side = p.side === "left" ? "left" : "right";
              return (
                <div key={p.id} className="contents">
                  <span className="truncate text-[13px]">{p.title}</span>
                  <Segmented<Side> label={`${p.title} shows on the`} value={mine[p.id] || own} onChange={(v) => set(p.id, v, own)} options={SIDES} />
                </div>
              );
            })}
          </div>
        );
      }}
    />
  );
}
