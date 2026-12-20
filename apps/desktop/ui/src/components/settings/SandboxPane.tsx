import { useFormContext } from "react-hook-form";
import { useApp } from "@/store/app";
import { presetFiles, presetNet, type Form } from "./form";
import { Check, Help, SegmentedField, Setting } from "./parts";

// The three lists, as the policy names them.
const LISTS: { name: "sb_write" | "sb_deny_write" | "sb_deny_read"; label: string }[] = [
  { name: "sb_write", label: "Can change" },
  { name: "sb_deny_write", label: "Kept read-only" },
  { name: "sb_deny_read", label: "Hidden" },
];

// Settings > Sandbox: whether the model's commands run in a sandbox, and which files and network it lets them reach.
// A preset is all most people need, so the file lists and network show only for Custom.
export function SandboxPane() {
  const info = useApp((s) => s.info?.sandbox);
  const { watch, setValue, register } = useFormContext<Form>();
  const preset = watch("sb_preset");
  const net = watch("sb_net");
  const status = info?.status;

  // Picking a preset fills in its lists and network; Custom starts from whatever was there.
  const pick = (p: Form["sb_preset"]) => {
    const files = presetFiles(info, p);
    if (files) {
      setValue("sb_write", files.write.join("\n"), { shouldDirty: true });
      setValue("sb_deny_write", files.deny_write.join("\n"), { shouldDirty: true });
      setValue("sb_deny_read", files.deny_read.join("\n"), { shouldDirty: true });
    }
    const net = presetNet(p);
    if (net) setValue("sb_net", net, { shouldDirty: true });
  };
  const presetField = register("sb_preset", { onChange: (e) => pick(e.target.value as Form["sb_preset"]) });

  return (
    <div>
      {status && !status.available && (
        <div className="mb-1 flex flex-col gap-1 rounded-md border border-border bg-surface px-3.5 py-3">
          <span className="font-semibold">The sandbox can't start on this computer.</span>
          <Help>
            {status.label}.{status.fix ? ` ${status.fix}` : ""}
          </Help>
        </div>
      )}
      <Setting>
        <Check name="sb_on">Run the model's commands in a sandbox</Check>
      </Setting>
      <Setting label="Preset">
        <div
          role="radiogroup"
          aria-label="Preset"
          className="inline-flex gap-0.5 self-start rounded-sm border border-border-strong bg-surface p-0.5"
        >
          {PRESETS.map((o) => (
            <label key={o.value} className="cursor-pointer">
              <input type="radio" value={o.value} {...presetField} className="peer sr-only" />
              <span className="block rounded-[4px] px-3.5 py-[5px] font-medium text-text-2 peer-checked:bg-bg peer-checked:font-semibold peer-checked:text-text peer-checked:shadow-[0_0_0_1px_var(--border-strong)] peer-focus-visible:outline peer-focus-visible:outline-2 peer-focus-visible:outline-text">
                {o.label}
              </span>
            </label>
          ))}
        </div>
      </Setting>
      {preset === "custom" && (
        <>
          <Setting label="Files">
            <div className="grid grid-cols-3 gap-3 max-[860px]:grid-cols-1">
              {LISTS.map((l) => (
                <label key={l.name} className="flex min-w-0 flex-col gap-1 text-[12.5px] font-medium text-text-2">
                  <span className="text-text">{l.label}</span>
                  <textarea
                    rows={8}
                    spellCheck={false}
                    className="field min-h-[150px] resize-y whitespace-pre font-code text-[12px] leading-[1.55] text-text"
                    {...register(l.name)}
                  />
                </label>
              ))}
            </div>
          </Setting>
          <Setting label="Network">
            <SegmentedField
              name="sb_net"
              label="Network"
              options={[
                { value: "off", label: "Off" },
                { value: "allowlist", label: "Allowed sites" },
                { value: "all", label: "On" },
              ]}
            />
          </Setting>
          {net === "allowlist" && (
            <Setting label="Sites" htmlFor="sb-sites">
              <textarea
                id="sb-sites"
                rows={8}
                spellCheck={false}
                className="field min-h-[150px] max-w-[420px] resize-y whitespace-pre font-code text-[12px] leading-[1.55] text-text"
                {...register("sb_sites")}
              />
            </Setting>
          )}
        </>
      )}
      <Setting label="Leaving the sandbox">
        <SegmentedField
          name="sb_escape"
          label="Leaving the sandbox"
          options={[
            { value: "ask", label: "Ask me" },
            { value: "never", label: "Never" },
          ]}
        />
      </Setting>
      <Setting label="If it can't start">
        <SegmentedField
          name="sb_unavailable"
          label="If the sandbox can't start"
          options={[
            { value: "ask", label: "Ask me once per session" },
            { value: "refuse", label: "Don't run commands" },
          ]}
        />
      </Setting>
    </div>
  );
}

const PRESETS: { value: Form["sb_preset"]; label: string }[] = [
  { value: "workspace", label: "Workspace" },
  { value: "read-only", label: "Read-only" },
  { value: "custom", label: "Custom" },
];
