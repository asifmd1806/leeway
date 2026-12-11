import { useFormContext } from "react-hook-form";
import { useApp } from "@/store/app";
import { presetFiles, presetNet, type Form } from "./form";
import { Check, Choices, Help, SegmentedField, Setting } from "./parts";

// The three lists, as the policy names them, and what each means for a command.
const LISTS: { name: "sb_write" | "sb_deny_write" | "sb_deny_read"; label: string; help: string }[] = [
  { name: "sb_write", label: "Can change", help: "Folders commands may create, change and delete files in. Everything else they can read but not change." },
  { name: "sb_deny_write", label: "Kept read-only", help: "Read-only even inside the folders above, such as git hooks and Leeway's own settings." },
  { name: "sb_deny_read", label: "Hidden", help: "Secrets commands can't read at all: they look empty or missing." },
];

// Settings > Sandbox: whether the model's commands run in a sandbox, and which files and network it lets them reach.
export function SandboxPane() {
  const info = useApp((s) => s.info?.sandbox);
  const { watch, setValue, register } = useFormContext<Form>();
  const on = watch("sb_on");
  const preset = watch("sb_preset");
  const wasSet = watch("sb_was_set");
  const status = info?.status;

  // Picking a preset fills in its lists and network; changing a list or the network makes the policy custom.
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
  const custom = () => {
    if (preset !== "custom") setValue("sb_preset", "custom", { shouldDirty: true });
  };
  const presetField = register("sb_preset", { onChange: (e) => pick(e.target.value as Form["sb_preset"]) });
  const netField = register("sb_net", { onChange: custom });

  return (
    <div>
      {status && (
        <div className="mb-1 flex flex-col gap-1 rounded-md border border-border bg-surface px-3.5 py-3">
          <span className="font-semibold">{status.available ? `${label(status.backend)} works on this computer.` : "The sandbox can't start on this computer."}</span>
          {!status.available && (
            <Help>
              {status.label}.{status.fix ? ` ${status.fix}` : ""}
            </Help>
          )}
          {status.available && !wasSet && !on && (
            <Help>Commands run with your permissions, as before. Turn the sandbox on to keep them to this session's folders.</Help>
          )}
        </div>
      )}
      <Setting label="Sandbox">
        <Check name="sb_on">Run the model's commands in a sandbox</Check>
        <Help>
          Covers the bash tool, plugin command tools and the Dev workbench's test runner. It doesn't cover MCP servers, hooks, or what you run in the terminal
          yourself. Running sessions use the change from their next command.
        </Help>
      </Setting>
      <Setting label="Preset">
        <div role="radiogroup" aria-label="Preset" className="grid grid-cols-3 gap-2 max-sm:grid-cols-1">
          {PRESETS.map((o) => (
            <label key={o.value} className="cursor-pointer">
              <input type="radio" value={o.value} {...presetField} className="peer sr-only" />
              <span className="flex h-full flex-col gap-1 rounded-md border border-border-strong p-2.5 peer-checked:border-text peer-checked:shadow-[0_0_0_1px_var(--text)] peer-focus-visible:outline peer-focus-visible:outline-2 peer-focus-visible:outline-offset-2 peer-focus-visible:outline-text hover:bg-surface">
                <strong className="text-[13px]">{o.title}</strong>
                <span className="text-[12px] leading-snug text-text-2">{o.help}</span>
              </span>
            </label>
          ))}
        </div>
      </Setting>
      <Setting label="Files">
        <div className="grid grid-cols-3 gap-3 max-[860px]:grid-cols-1">
          {LISTS.map((l) => (
            <label key={l.name} className="flex min-w-0 flex-col gap-1 text-[12.5px] font-medium text-text-2">
              <span className="text-text">{l.label}</span>
              <textarea
                rows={8}
                spellCheck={false}
                className="field min-h-[150px] resize-y whitespace-pre font-code text-[12px] leading-[1.55] text-text"
                {...register(l.name, { onChange: custom })}
              />
              <span className="font-normal">{l.help}</span>
            </label>
          ))}
        </div>
        <Help className="mt-1">
          One path per line. {"{workdir}"} is the session's working folder, {"{source_dirs}"} the project's other source folders, {"{session_tmp}"} the
          session's own temporary folder (commands get it as TMPDIR), {"{memory}"} the memory folder, {"{tmp}"} the system's temporary folder, {"{leeway}"} Leeway's
          folder and ~ your home folder. A path deeper in one list wins over a shorter one in another. Editing a list makes the policy Custom.
        </Help>
      </Setting>
      <Setting label="Network">
        <div role="radiogroup" aria-label="Network" className="inline-flex gap-0.5 self-start rounded-sm border border-border-strong bg-surface p-0.5">
          {NETS.map((o) => (
            <label key={o.value} className="cursor-pointer">
              <input type="radio" value={o.value} {...netField} className="peer sr-only" />
              <span className="block rounded-[4px] px-3.5 py-[5px] font-medium text-text-2 peer-checked:bg-bg peer-checked:font-semibold peer-checked:text-text peer-checked:shadow-[0_0_0_1px_var(--border-strong)] peer-focus-visible:outline peer-focus-visible:outline-2 peer-focus-visible:outline-text">
                {o.label}
              </span>
            </label>
          ))}
        </div>
        <Help>
          Off cuts commands off from the internet and your local network. On Linux, MCP code mode's mcp command can't reach Leeway with it off yet. Changing it
          makes the policy Custom.
        </Help>
      </Setting>
      <Setting label="Leaving the sandbox">
        <Choices
          name="sb_escape"
          label="Leaving the sandbox"
          cols={2}
          options={[
            { value: "ask", title: "Ask me", help: "When the sandbox blocks something a task needs, the model can ask to run that one command outside it. You decide each time." },
            { value: "never", title: "Never", help: "Commands always run in the sandbox. A blocked command stays blocked." },
          ]}
        />
        <Help>Bypass permissions never lets a command leave the sandbox, and nor do scheduled runs with nobody to ask.</Help>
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
        <Help>
          What happens when the sandbox is on but can't start here. Asking lets you run a session's commands without it; Bypass and scheduled runs don't run them.
        </Help>
      </Setting>
      <Setting label="Environment">
        <Help>
          In the sandbox, commands don't get environment variables whose names hold KEY, SECRET, TOKEN or PASSWORD, unless config.json sets shell_environment_policy.
          API keys you saved in Leeway are never passed to commands.
        </Help>
      </Setting>
    </div>
  );
}

const PRESETS: { value: Form["sb_preset"]; title: string; help: string }[] = [
  { value: "workspace", title: "Workspace", help: "Change the project's folders, temporary folders, package caches and memory. Network on." },
  { value: "read-only", title: "Read-only", help: "Read everything but secrets; change only the session's temporary folder. Network off." },
  { value: "custom", title: "Custom", help: "Your own lists of folders and network setting." },
];

const NETS: { value: Form["sb_net"]; label: string }[] = [
  { value: "all", label: "On" },
  { value: "off", label: "Off" },
];

const label = (backend: string) => (backend === "seatbelt" ? "macOS Seatbelt" : backend === "bubblewrap" ? "Bubblewrap" : "The sandbox");
