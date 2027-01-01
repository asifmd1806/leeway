import { Controller, useFormContext } from "react-hook-form";
import { BotPicture } from "@/components/bots/BotPicture";
import { Segmented } from "@/components/ui/misc";
import type { BotNotify } from "@/lib/types";
import { useApp } from "@/store/app";
import type { Form } from "./form";
import { PaneHead } from "./parts";

const BOT_CHOICES: { value: BotNotify; label: string }[] = [
  { value: "all", label: "On" },
  { value: "off", label: "Off" },
];

// Settings > Notifications: one independent delivery choice per bot.
export function NotificationsPane() {
  const bots = useApp((s) => s.bots);
  const { control } = useFormContext<Form>();
  return (
    <div>
      <PaneHead>Bots</PaneHead>
      <p className="mb-3 mt-0 text-[12px] text-text-3">
        On delivers every notification. Off keeps updates quietly in history.
      </p>
      {!bots.length && <p className="py-3 text-[13px] text-text-3">No bots yet.</p>}
      {!!bots.length && (
        <>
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
