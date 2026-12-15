import { Controller, useFormContext } from "react-hook-form";
import { BotPicture } from "@/components/bots/BotPicture";
import { Segmented } from "@/components/ui/misc";
import type { BotNotify } from "@/lib/types";
import { useApp } from "@/store/app";
import type { Form } from "./form";
import { PaneHead, SegmentedField, Setting } from "./parts";

const BOT_CHOICES: { value: BotNotify; label: string }[] = [
  { value: "all", label: "All" },
  { value: "urgent", label: "Urgent only" },
  { value: "off", label: "Off" },
];

// Settings > Notifications: how bots' notifications are grouped and limited, and each bot's own setting. Labels and
// controls only.
export function NotificationsPane() {
  const bots = useApp((s) => s.bots);
  const { control } = useFormContext<Form>();
  return (
    <div>
      <Setting label="Digest every">
        <SegmentedField
          name="nt_digest"
          label="Digest every"
          options={[
            { value: "15", label: "15 min" },
            { value: "30", label: "30 min" },
            { value: "60", label: "1 hour" },
          ]}
        />
      </Setting>
      <Setting label="At most per hour">
        <SegmentedField
          name="nt_hour"
          label="At most per hour"
          options={[
            { value: "3", label: "3" },
            { value: "6", label: "6" },
            { value: "12", label: "12" },
          ]}
        />
      </Setting>
      {!!bots.length && (
        <>
          <PaneHead>Bots</PaneHead>
          <Controller
            control={control}
            name="nt_bots"
            render={({ field }) => (
              <div>
                {bots.map((b) => (
                  <div key={b.id} className="flex items-center gap-2.5 border-b border-border py-2.5 last:border-b-0">
                    <BotPicture name={b.name} picture={b.picture} size="sm" />
                    <span className="min-w-0 flex-1 truncate text-[13.5px] font-medium">{b.name}</span>
                    <Segmented<BotNotify>
                      label={`Notifications from ${b.name}`}
                      value={field.value[b.id] || "all"}
                      onChange={(v) => field.onChange({ ...field.value, [b.id]: v })}
                      options={BOT_CHOICES}
                    />
                  </div>
                ))}
              </div>
            )}
          />
        </>
      )}
    </div>
  );
}
