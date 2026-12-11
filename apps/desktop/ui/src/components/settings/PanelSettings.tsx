import { Controller, useFormContext } from "react-hook-form";
import { Segmented } from "@/components/ui/misc";
import type { Form } from "./form";
import { PaneHead, Setting } from "./parts";

// Settings > Workbenches, below the workbenches: where a Markdown file's preview shows.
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
