// Settings > Browser: whether there is a browser at all (off, the agent has no browser tools, the side panel offers no
// browser tab and no Chrome downloads; the rest of the pane hides), which sites the browser may open, whether the agent may run scripts, whether each project keeps
// its own sign-ins (with one profile for everything, its size and Clear browser data are here, since no project page
// clears it), and which Chrome runs: the person's own (through Leeway's extension), the one on this computer, or a
// download kept up to date.

import { Copy, Download, X } from "lucide-react";
import { useEffect, useState } from "react";
import { Controller, useFormContext } from "react-hook-form";
import { Button } from "@/components/ui/button";
import { Segmented } from "@/components/ui/misc";
import { Switch } from "@/components/ui/switch";
import { bytes } from "@/lib/format";
import { ask } from "@/store/app";
import { browserData, checkExtension, chromeInUse, clearBrowserData, downloadChrome, useBrowser, type BrowserData } from "@/store/browser";
import { toast } from "@/store/toast";
import type { Form } from "./form";
import { SegmentedField, Setting } from "./parts";

export function BrowserPane() {
  const { watch, control } = useFormContext<Form>();
  const on = watch("br_on");
  return (
    <div>
      <Setting>
        <Controller
          control={control}
          name="br_on"
          render={({ field }) => (
            <div className="flex items-center justify-between gap-3">
              <span className="font-semibold">Use the browser</span>
              <Switch on={!!field.value} onChange={() => field.onChange(!field.value)} label="Use the browser" tip={field.value ? "On" : "Off"} />
            </div>
          )}
        />
      </Setting>
      {on && <BrowserSettings />}
    </div>
  );
}

function BrowserSettings() {
  const { watch, control } = useFormContext<Form>();
  const mode = watch("br_mode");
  const inUse = useBrowser((s) => chromeInUse(s));
  const list = mode === "allow_all" ? "br_blocked" : "br_allowed";
  return (
    <>
      <Setting label="Sites">
        <SegmentedField
          name="br_mode"
          label="Sites"
          options={[
            { value: "allow_all", label: "Allow all except blocked" },
            { value: "block_all", label: "Block all except allowed" },
          ]}
        />
        <span className="mt-2.5 font-semibold">{mode === "allow_all" ? "Blocked sites" : "Allowed sites"}</span>
        <Controller key={list} control={control} name={list} render={({ field }) => <SiteList value={field.value as string[]} onChange={field.onChange} label={mode === "allow_all" ? "Blocked sites" : "Allowed sites"} />} />
        <Controller
          control={control}
          name="br_local"
          render={({ field }) => (
            <div className="mt-1 flex items-center justify-between gap-3">
              <span>Allow local network</span>
              <Switch on={!!field.value} onChange={() => field.onChange(!field.value)} label="Allow local network" tip={field.value ? "On" : "Off"} />
            </div>
          )}
        />
      </Setting>
      <Setting label="JavaScript">
        <Controller
          control={control}
          name="br_js"
          render={({ field }) => (
            <div className="flex items-center justify-between gap-3">
              <span>Agent can run JavaScript in pages</span>
              <Switch on={!!field.value} onChange={() => field.onChange(!field.value)} label="Agent can run JavaScript in pages" tip={field.value ? "On" : "Off"} />
            </div>
          )}
        />
      </Setting>
      <Setting label="Profiles">
        <div className="flex flex-wrap items-center gap-3">
          <SegmentedField
            name="br_profiles"
            label="Profiles"
            options={[
              { value: "project", label: "One per project" },
              { value: "shared", label: "One for everything" },
            ]}
          />
          <span className="flex-1" />
          {watch("br_profiles") === "shared" && <SharedData />}
        </div>
      </Setting>
      <Setting label="Chrome">
        <div className="flex flex-wrap items-center gap-3">
          {/* Until the person picks, the switch shows the Chrome the browser runs anyway, and saving sends no pick. */}
          <Controller
            control={control}
            name="br_chrome"
            render={({ field }) => (
              <Segmented<"extension" | "system" | "download">
                label="Chrome"
                value={field.value || inUse}
                onChange={field.onChange}
                options={[
                  { value: "extension", label: "Your Chrome" },
                  { value: "system", label: "This computer" },
                  { value: "download", label: "Download" },
                ]}
              />
            )}
          />
          <span className="flex-1" />
          <ChromeStatus choice={watch("br_chrome") || inUse} />
        </div>
        {watch("br_chrome") === "extension" && <ExtensionStatus />}
      </Setting>
    </>
  );
}

// The shared profile's size and its Clear, once one profile for everything is saved.
function SharedData() {
  const [data, setData] = useState<BrowserData | null>(null);
  useEffect(() => {
    let live = true;
    browserData()
      .then((d) => live && setData(d))
      .catch(() => undefined);
    return () => {
      live = false;
    };
  }, []);
  if (!data?.shared) return null;
  const clear = async () => {
    if (!(await ask("Clear browser data?", "Closes every browser tab and signs out of every site.", "Clear"))) return;
    clearBrowserData()
      .then(setData)
      .catch((e) => toast(String(e), 6000));
  };
  return (
    <span className="flex items-center gap-3">
      <span className="text-[12.5px] text-text-3">{bytes(data.bytes)}</span>
      <Button size="sm" onClick={() => void clear()}>
        Clear browser data
      </Button>
    </span>
  );
}

// Sites as the list shows them: lower case, with no scheme or trailing slash.
function clean(site: string): string {
  return site
    .trim()
    .toLowerCase()
    .replace(/^[a-z]+:\/\//, "")
    .replace(/\/+$/, "");
}

function SiteList({ value, onChange, label }: { value: string[]; onChange: (v: string[]) => void; label: string }) {
  const [text, setText] = useState("");
  const add = () => {
    const site = clean(text);
    if (!site) return;
    if (!value.includes(site)) onChange([...value, site]);
    setText("");
  };
  return (
    <div className="flex flex-col gap-2">
      <div className="flex gap-2">
        <input
          aria-label={`Add to ${label.toLowerCase()}`}
          className="field min-w-0 flex-1 font-code text-[12.5px]"
          placeholder="example.com or *.example.com"
          spellCheck={false}
          value={text}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter") {
              e.preventDefault();
              add();
            }
          }}
        />
        <Button type="button" onClick={add} disabled={!clean(text)}>
          Add
        </Button>
      </div>
      {value.length > 0 && (
        <ul aria-label={label} className="m-0 flex list-none flex-col rounded-sm border border-border p-0">
          {value.map((site) => (
            <li key={site} className="flex items-center justify-between gap-2 border-b border-border px-3 py-1.5 last:border-b-0">
              <span className="min-w-0 truncate font-code text-[12.5px]">{site}</span>
              <Button type="button" variant="ghost" size="act" aria-label={`Remove ${site}`} onClick={() => onChange(value.filter((s) => s !== site))}>
                <X />
              </Button>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

const mb = (n: number) => `${Math.round(n / 1e6)} MB`;

// Your Chrome: the extension's folder, for Load unpacked in chrome://extensions, while no Chrome has it connected.
// Picking it writes the folder; the line above says once a Chrome connects.
function ExtensionStatus() {
  const extension = useBrowser((s) => s.extension);
  useEffect(() => {
    checkExtension();
    const t = window.setInterval(checkExtension, 3000);
    return () => window.clearInterval(t);
  }, []);
  if (!extension || extension.connected) return null;
  const copy = () => {
    void navigator.clipboard.writeText(extension.folder).then(() => toast("Copied", 1500));
  };
  return (
    <div className="mt-2.5 flex items-center gap-2">
      <span className="shrink-0 text-[12.5px] text-text-3">Load unpacked</span>
      <span className="field min-w-0 flex-1 truncate font-code text-[12.5px]" title={extension.folder}>
        {extension.folder}
      </span>
      <Button type="button" variant="ghost" size="act" aria-label="Copy the extension's folder" onClick={copy}>
        <Copy />
      </Button>
    </div>
  );
}

function ChromeStatus({ choice }: { choice: string }) {
  const install = useBrowser((s) => s.install);
  const override = useBrowser((s) => s.override);
  const system = useBrowser((s) => s.system);
  const extension = useBrowser((s) => s.extension);
  if (override) return <span className="text-[12.5px] text-text-3">Set by LEEWAY_CHROME</span>;
  if (choice === "extension") {
    const line = extension?.connected ? (extension.browser ? `Connected, ${extension.browser.replace("/", " ")}` : "Connected") : "Not connected";
    return <span className="text-[12.5px] text-text-3">{line}</span>;
  }
  if (choice === "system") {
    // Missing or too old: a downloaded Chrome that's already here stands in.
    const found = !!system && !system.problem;
    const line = found ? (system.version ? `Chrome ${system.version}` : "Found") : system?.problem || "Not found";
    const stand = !found && install.state === "ready" ? `, using Chrome ${install.version}` : "";
    return (
      <span className="text-[12.5px] text-text-3" title={system?.path}>
        {line + stand}
      </span>
    );
  }
  if (install.state === "missing" || install.state === "failed") {
    return (
      <div className="flex items-center gap-3">
        <Button type="button" size="sm" onClick={downloadChrome}>
          <Download />
          Download
        </Button>
        {install.state === "failed" && <span className="text-[12.5px] text-text-3">Couldn't download: {install.message}</span>}
      </div>
    );
  }
  const line =
    install.state === "ready"
      ? `Chrome ${install.version}`
      : install.state === "downloading"
        ? `Downloading ${install.total ? `${mb(install.done)} of ${mb(install.total)}` : mb(install.done)}`
        : "Not available for this computer";
  return <span className="text-[12.5px] text-text-3">{line}</span>;
}
