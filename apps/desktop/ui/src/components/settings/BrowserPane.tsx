// Settings > Browser: which sites the browser may open, whether each project keeps its own sign-ins, and which Chrome
// runs it (Leeway's own, downloaded and kept up to date, or the one installed on this computer).

import { Download, X } from "lucide-react";
import { useState } from "react";
import { Controller, useFormContext } from "react-hook-form";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";
import { downloadChrome, useBrowser } from "@/store/browser";
import type { Form } from "./form";
import { SegmentedField, Setting } from "./parts";

export function BrowserPane() {
  const { watch, control } = useFormContext<Form>();
  const mode = watch("br_mode");
  const list = mode === "allow_all" ? "br_blocked" : "br_allowed";
  return (
    <div>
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
        <SegmentedField
          name="br_profiles"
          label="Profiles"
          options={[
            { value: "project", label: "One per project" },
            { value: "shared", label: "One for everything" },
          ]}
        />
      </Setting>
      <Setting label="Chrome">
        <SegmentedField
          name="br_chrome"
          label="Chrome"
          options={[
            { value: "leeway", label: "Leeway's Chrome" },
            { value: "installed", label: "Installed Chrome" },
          ]}
        />
        <ChromeStatus />
      </Setting>
    </div>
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

function ChromeStatus() {
  const install = useBrowser((s) => s.install);
  const installed = useBrowser((s) => s.installed);
  const override = useBrowser((s) => s.override);
  const { watch } = useFormContext<Form>();
  if (override) return <span className="text-[12.5px] text-text-3">Set by LEEWAY_CHROME</span>;
  if (watch("br_chrome") === "installed") {
    return <span className="text-[12.5px] text-text-3">{installed ? "Found on this computer" : "Not found on this computer"}</span>;
  }
  const line =
    install.state === "ready"
      ? `Chrome for Testing ${install.version}`
      : install.state === "downloading"
        ? `Downloading ${install.total ? `${mb(install.done)} of ${mb(install.total)}` : mb(install.done)}`
        : install.state === "failed"
          ? `Couldn't download: ${install.message}`
          : install.state === "unsupported"
            ? "Not available for this computer"
            : "Not downloaded";
  return (
    <div className="flex items-center gap-3">
      <span className="text-[12.5px] text-text-3">{line}</span>
      {(install.state === "missing" || install.state === "failed") && (
        <Button type="button" size="sm" onClick={downloadChrome}>
          <Download />
          Download now
        </Button>
      )}
    </div>
  );
}
