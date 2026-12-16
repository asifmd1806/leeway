// Settings > Voice models: voice input on or off, its models' download (progress, then their size and, once voice is
// off, Delete), where they run, how long talking mode waits after you stop before it sends, which model does each
// job, and the voice talking mode's replies are said in. Every change is saved at once, like Settings > Plugins:
// on starts the download, off stops it and nothing is loaded. Labels and controls only.

import { useCallback, useEffect, useState } from "react";
import { Button } from "@/components/ui/button";
import { Segmented } from "@/components/ui/misc";
import { Select } from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import { bytes } from "@/lib/format";
import { invoke } from "@/lib/transport";
import type { VoiceJob, VoicePrefs, VoiceStatus } from "@/lib/types";
import { ask, saveSettings, useApp } from "@/store/app";
import { toast } from "@/store/toast";
import { Setting } from "./parts";

const DEFAULT: VoicePrefs = { enabled: false, run_on: "cpu", voice_activity: "silero-vad-5", transcription: "parakeet-tdt-0.6b-v3", end_of_turn: "smart-turn-v3.2", voice_output: "kokoro-82m", voice: "af_heart", wait_secs: 2 };

const JOBS: { job: VoiceJob; label: string }[] = [
  { job: "voice_activity", label: "Voice activity" },
  { job: "transcription", label: "Transcription" },
  { job: "end_of_turn", label: "End of turn" },
  { job: "voice_output", label: "Voice output" },
];

export function VoicePane() {
  const saved = useApp((s) => s.info?.settings.voice);
  const prefs: VoicePrefs = { ...DEFAULT, ...saved };
  const [status, setStatus] = useState<VoiceStatus | null>(null);
  const [busy, setBusy] = useState(false);

  const refresh = useCallback(async () => {
    try {
      setStatus(await invoke<VoiceStatus>("voice_status"));
    } catch {
      /* keep what shows */
    }
  }, []);

  // While the models download, their progress is read twice a second.
  const running = !!status?.download.running;
  useEffect(() => {
    void refresh();
    if (!running) return;
    const t = setInterval(() => void refresh(), 500);
    return () => clearInterval(t);
  }, [refresh, running]);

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

  const remove = async () => {
    if (!(await ask("Delete the voice models?", `This frees ${bytes(status?.on_disk_bytes || 0)}. Turning voice on downloads them again.`, "Delete"))) return;
    try {
      setStatus(await invoke<VoiceStatus>("voice_delete"));
    } catch (e) {
      toast(String(e), 8000);
    }
  };

  const retry = async () => {
    try {
      setStatus(await invoke<VoiceStatus>("voice_download"));
    } catch (e) {
      toast(String(e), 8000);
    }
  };

  return (
    <div>
      <Setting>
        <div className="flex items-center justify-between gap-3">
          <span className="font-semibold">Voice</span>
          <Switch on={prefs.enabled} disabled={busy} onChange={() => void save({ enabled: !prefs.enabled })} label="Voice" tip={prefs.enabled ? "On" : "Off"} />
        </div>
      </Setting>
      {status && (prefs.enabled || status.on_disk_bytes > 0) && (
        <Setting label="Models">
          <Models status={status} on={prefs.enabled} onDelete={() => void remove()} onRetry={() => void retry()} />
        </Setting>
      )}
      {prefs.enabled && (
        <>
          <Setting label="Run on">
            <Segmented<VoicePrefs["run_on"]>
              label="Run on"
              value={prefs.run_on}
              onChange={(v) => void save({ run_on: v })}
              options={[
                { value: "cpu", label: "CPU" },
                { value: "gpu", label: "GPU" },
              ]}
            />
          </Setting>
          <Setting label="Wait before sending">
            <Segmented<string>
              label="Wait before sending"
              value={String(prefs.wait_secs)}
              onChange={(v) => void save({ wait_secs: Number(v) })}
              options={[1, 2, 3].map((n) => ({ value: String(n), label: `${n} s` }))}
            />
          </Setting>
          {JOBS.map(({ job, label }) => {
            const row = status?.jobs.find((j) => j.job === job);
            return (
              <Setting key={job} label={label}>
                <Select
                  label={label}
                  className="max-w-[360px]"
                  value={prefs[job]}
                  disabled={busy}
                  onChange={(v) => void save({ [job]: v })}
                  options={(row?.choices || []).map((c) => ({ value: c.id, label: c.name }))}
                />
              </Setting>
            );
          })}
          <Setting label="Voice">
            <Select
              label="Voice"
              className="max-w-[360px]"
              value={prefs.voice}
              disabled={busy}
              onChange={(v) => void save({ voice: v })}
              options={(status?.voices || []).map((v) => ({ value: v.id, label: v.name }))}
            />
          </Setting>
        </>
      )}
    </div>
  );
}

// The models' download: how far it has got, what went wrong, or what they take on disk.
function Models({ status, on, onDelete, onRetry }: { status: VoiceStatus; on: boolean; onDelete: () => void; onRetry: () => void }) {
  const d = status.download;
  if (on && d.running) {
    const done = Math.round(d.fraction * status.download_bytes);
    return (
      <div className="flex max-w-[360px] flex-col gap-1.5">
        <div role="progressbar" aria-label="Downloading the voice models" aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(d.fraction * 100)} className="h-1.5 overflow-hidden rounded-full bg-surface-2">
          <div className="h-full rounded-full bg-invert transition-[width]" style={{ width: `${Math.max(1, d.fraction * 100)}%` }} />
        </div>
        <span className="text-[12.5px] text-text-3">
          Downloading {bytes(done)} of {bytes(status.download_bytes)}
        </span>
      </div>
    );
  }
  if (on && d.error) {
    return (
      <div className="flex flex-wrap items-center gap-3">
        <Button type="button" size="sm" onClick={onRetry}>
          Try again
        </Button>
        <span className="text-[12.5px] text-text-3">{d.error}</span>
      </div>
    );
  }
  if (on) return <span className="text-[12.5px] text-text-3">{status.ready ? bytes(status.on_disk_bytes) : "Waiting to download"}</span>;
  return (
    <div className="flex flex-wrap items-center gap-3">
      <span className="text-[12.5px] text-text-3">{bytes(status.on_disk_bytes)} on disk</span>
      <Button type="button" size="sm" variant="danger" onClick={onDelete}>
        Delete voice models
      </Button>
    </div>
  );
}
