// Settings > Voice: the speech-to-speech model voice mode uses (from the providers added in Settings > Providers) and
// the voice it speaks in, the shortcut for the primary bot, and how the island looks and where it opens. Every change
// is saved at once. Labels and controls only.

import { useCallback, useEffect, useRef, useState } from "react";
import { Segmented } from "@/components/ui/misc";
import { Select } from "@/components/ui/select";
import { TALK_SHORTCUT, shortcutClash, shortcutFrom, shortcutKeys } from "@/lib/talkKeys";
import { invoke, IS_MAC, WEB } from "@/lib/transport";
import type { PanelPlace, PanelStyle, VoicePrefs, VoiceStatus } from "@/lib/types";
import { saveSettings, useApp } from "@/store/app";
import { toast } from "@/store/toast";
import { Setting } from "./parts";

const DEFAULT: Required<VoicePrefs> = {
  model: "",
  voice: "",
  talk_shortcut: TALK_SHORTCUT,
  panel_style: IS_MAC ? "notch" : "rounded",
  panel_place: "top-centre",
};

export function VoicePane() {
  const saved = useApp((s) => s.info?.settings.voice);
  const prefs: Required<VoicePrefs> = { ...DEFAULT, ...saved };
  const [status, setStatus] = useState<VoiceStatus | null>(null);
  const [busy, setBusy] = useState(false);

  const refresh = useCallback(async () => {
    try {
      setStatus(await invoke<VoiceStatus>("voice_status"));
    } catch {
      /* keep what shows */
    }
  }, []);
  useEffect(() => void refresh(), [refresh]);

  const save = async (next: Partial<VoicePrefs>) => {
    const s = useApp.getState().info?.settings;
    if (!s) return;
    setBusy(true);
    try {
      await saveSettings({ ...s, voice: { ...prefs, ...next } }, {});
    } catch (e) {
      toast(String(e), 8000);
    } finally {
      setBusy(false);
      void refresh();
    }
  };

  const models = status?.models || [];
  return (
    <div>
      <Setting label="Model">
        {models.length ? (
          <Select
            label="Model"
            className="max-w-[360px]"
            value={status?.model || ""}
            disabled={busy}
            onChange={(v) => void save({ model: v })}
            options={[
              ...(status?.model ? [] : [{ value: "", label: "Pick a model" }]),
              ...models.map((m) => ({ value: m.value, label: `${m.label} (${m.provider_label})` })),
            ]}
          />
        ) : (
          <span className="text-[13px] text-text-3">Add OpenAI or Google Gemini in Settings &gt; Providers</span>
        )}
      </Setting>
      {status?.model && (
        <Setting label="Voice">
          <Select
            label="Voice"
            className="max-w-[360px]"
            value={status.voice || ""}
            disabled={busy}
            onChange={(v) => void save({ voice: v })}
            options={status.voices.map((v) => ({ value: v, label: v[0].toUpperCase() + v.slice(1) }))}
          />
        </Setting>
      )}
      <Setting label="Talk to primary bot">
        <ShortcutBox
          value={prefs.talk_shortcut || TALK_SHORTCUT}
          onSet={async (shortcut) => {
            // The desktop app takes it from every app first: refused when another app holds it.
            if (!WEB) await invoke("talk_shortcut", { shortcut });
            await save({ talk_shortcut: shortcut });
          }}
        />
      </Setting>
      <Setting label="Panel style">
        <Segmented<PanelStyle>
          label="Panel style"
          value={prefs.panel_style}
          onChange={(v) => void save({ panel_style: v })}
          options={[
            { value: "notch", label: "Notch" },
            { value: "rounded", label: "Rounded" },
            { value: "dot", label: "Dot" },
          ]}
        />
      </Setting>
      <Setting label="Panel place">
        <Segmented<PanelPlace>
          label="Panel place"
          value={prefs.panel_place}
          onChange={(v) => void save({ panel_place: v })}
          options={[
            { value: "top-centre", label: "Top centre" },
            { value: "top-right", label: "Top right" },
            { value: "bottom-centre", label: "Bottom centre" },
          ]}
        />
      </Setting>
    </div>
  );
}

// A shortcut, and a box that records a new one: press it to listen, then press the keys (Escape gives up). A
// shortcut something else holds isn't kept, and a line under the box says what holds it.
function ShortcutBox({ value, onSet }: { value: string; onSet: (shortcut: string) => Promise<void> }) {
  const [recording, setRecording] = useState(false);
  const [taken, setTaken] = useState("");
  const box = useRef<HTMLButtonElement>(null);

  const key = (e: React.KeyboardEvent<HTMLButtonElement>) => {
    if (!recording) return;
    e.preventDefault();
    e.stopPropagation();
    if (e.key === "Escape") {
      setRecording(false);
      return;
    }
    const next = shortcutFrom(e.nativeEvent, IS_MAC);
    if (!next) return;
    setRecording(false);
    if (next === value) {
      setTaken("");
      return;
    }
    const clash = shortcutClash(next, IS_MAC);
    if (clash) {
      setTaken(clash);
      return;
    }
    onSet(next).then(
      () => setTaken(""),
      (err) => setTaken(String(err)),
    );
  };

  return (
    <div className="flex flex-col gap-1.5">
      <button
        ref={box}
        type="button"
        aria-label="Talk to primary bot shortcut"
        onClick={() => {
          setRecording((r) => !r);
          setTaken("");
        }}
        onKeyDown={key}
        onBlur={() => setRecording(false)}
        className={`flex h-9 w-[220px] items-center gap-1 rounded-md border bg-bg px-2 text-left ${recording ? "border-text" : "border-border-strong hover:border-text-3"}`}
      >
        {recording ? (
          <span className="px-1 text-[13px] text-text-3">Press keys</span>
        ) : (
          shortcutKeys(value, IS_MAC).map((k, i) => (
            <kbd key={i} className="grid h-6 min-w-6 place-items-center rounded-[5px] border border-border-strong bg-surface px-1.5 font-ui text-[12px] font-medium text-text">
              {k}
            </kbd>
          ))
        )}
      </button>
      {taken && <span className="text-[12.5px] text-text-2">{taken}</span>}
    </div>
  );
}
