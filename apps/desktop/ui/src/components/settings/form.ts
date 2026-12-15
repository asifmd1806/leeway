// Settings as a form: React Hook Form keeps the fields, Zod checks and shapes them, and `toSettings` turns them back
// into what save_settings takes (starting from the saved settings, so fields this window doesn't show are kept).

import { z } from "zod";
import { settingsPerm } from "@/store/app";
import { cleanFontName, cleanLook, DEFAULT_LOOK, isKnownFont, motionOf, OTHER, viewOf } from "@/lib/appearance";
import type { UiPrefs } from "@/store/ui";
import type { AppInfo, Appearance, ArtifactPrefs, BrowserSettings, PanelPrefs, SandboxFiles, SandboxInfo, SandboxPolicy, SessionPrefs, Settings, SpendLimits, TierName, TierSetting, ViewPrefs } from "@/lib/types";

export const schema = z.object({
  provider: z.string(),
  model: z.string(),
  api_base: z.string(),
  api_key_env: z.string(),
  reasoning_effort: z.enum(["", "low", "medium", "high"]),
  spend_on: z.boolean(),
  spend_session: z.string().refine((v) => v.trim() === "" || (Number.isFinite(Number(v)) && Number(v) > 0), "Enter an amount in US dollars, or leave it empty for no limit."),
  spend_warn: z.enum(["50", "75", "80", "90"]),
  key: z.string(),
  transcript: z.enum(["focused", "normal", "thinking", "verbose"]),
  width: z.enum(["narrow", "medium", "wide"]),
  titles: z.boolean(),
  suggestions: z.boolean(),
  perm: z.enum(["auto", "bypass", "ask"]),
  archive: z.enum(["0", "7", "30", "90"]),
  theme: z.enum(["system", "light", "dark"]),
  light_theme: z.string(),
  dark_theme: z.string(),
  chat_font: z.string(),
  chat_custom: z.string(),
  chat_size: z.string(),
  code_font: z.string(),
  code_custom: z.string(),
  code_size: z.string(),
  code_light: z.string(),
  code_dark: z.string(),
  line_spacing: z.enum(["compact", "normal", "relaxed"]),
  high_contrast: z.boolean(),
  reduce_motion: z.enum(["system", "on", "off"]),
  terminal_scrollback: z.string(),
  terminal_charset: z.string(),
  terminal_font: z.string(),
  terminal_custom: z.string(),
  terminal_size: z.string(),
  tier_fast: z.string(),
  tier_fast_effort: z.enum(["", "low", "medium", "high"]),
  tier_standard: z.string(),
  tier_standard_effort: z.enum(["", "low", "medium", "high"]),
  tier_deep: z.string(),
  tier_deep_effort: z.enum(["", "low", "medium", "high"]),
  // Whether a tier was set when the dialog opened (so clearing them all is saved, not ignored).
  tiers_were_set: z.boolean(),
  // Settings > Sandbox. The lists are one path per line.
  sb_on: z.boolean(),
  sb_preset: z.enum(["workspace", "read-only", "custom"]),
  sb_write: z.string(),
  sb_deny_write: z.string(),
  sb_deny_read: z.string(),
  sb_net: z.enum(["off", "allowlist", "all"]),
  // The allowed sites, one per line.
  sb_sites: z.string(),
  sb_escape: z.enum(["ask", "never"]),
  sb_unavailable: z.enum(["ask", "refuse"]),
  // config.json had a sandbox setting when the dialog opened (if not, and it stays off, none is written).
  sb_was_set: z.boolean(),
  // Settings > Browser.
  br_on: z.boolean(),
  br_mode: z.enum(["allow_all", "block_all"]),
  br_blocked: z.array(z.string()),
  br_allowed: z.array(z.string()),
  br_local: z.boolean(),
  br_profiles: z.enum(["project", "shared"]),
  br_js: z.boolean(),
  // Which Chrome runs; "" until the person picks in Settings (then nothing is sent, and the browser takes this
  // computer's Chrome when it can use it, else a download).
  br_chrome: z.enum(["system", "download", ""]),
  // Settings > Session > Artifacts.
  art_auto: z.boolean(),
  art_copy: z.string().refine((v) => /^\d+$/.test(v.trim()) && Number(v) >= 0 && Number(v) <= 10000, "Enter a size from 0 to 10000 MB."),
  art_images: z.boolean(),
  // Settings > Workbenches: where a Markdown file's preview shows.
  preview: z.enum(["side", "tab"]),
  canvas_open: z.boolean(),
  // Settings > Session > Logs and telemetry.
  log_keep: z.enum(["3", "7", "14", "30", "90"]),
  traces: z.boolean(),
  // Settings > Notifications.
  nt_digest: z.enum(["15", "30", "60"]),
  nt_hour: z.enum(["3", "6", "12"]),
  nt_bots: z.record(z.string(), z.enum(["all", "urgent", "off"])),
});

export const TIERS: { id: TierName; label: string; help: string }[] = [
  { id: "fast", label: "Fast", help: "Small, quick jobs: searching, reading, summing up." },
  { id: "standard", label: "Standard", help: "Everyday work the main agent hands off." },
  { id: "deep", label: "Deep thinking", help: "Hard problems that need careful reasoning." },
];

type Effort = Form["tier_fast_effort"];
const effortOf = (v: unknown): Effort => (["low", "medium", "high"].includes(String(v)) ? (v as Effort) : "");

function tierParts(t: TierSetting | undefined): [string, Effort] {
  if (!t) return ["", ""];
  if (typeof t === "string") return [t.trim(), ""];
  return [(t.model || "").trim(), effortOf(t.reasoning_effort)];
}

export type Form = z.infer<typeof schema>;

const warnOf = (n: number | undefined): Form["spend_warn"] => (["50", "75", "90"].includes(String(n)) ? (String(n) as Form["spend_warn"]) : "80");

const amount = (v: string | undefined) => {
  const n = parseFloat(v || "");
  return Number.isFinite(n) && n > 0 ? n : null;
};

export function spendFrom(f: Partial<Form>): SpendLimits {
  return {
    enabled: !!f.spend_on,
    session_usd: amount(f.spend_session),
    warn_percent: parseInt(f.spend_warn || "80", 10) || 80,
  };
}

const archive = (n: number | undefined): Form["archive"] => (["7", "30", "90"].includes(String(n)) ? (String(n) as Form["archive"]) : "0");

const EMPTY_FILES: SandboxFiles = { deny_read: [], write: [], deny_write: [] };

// The folder lists a preset fills in, from what the backend says they are.
export function presetFiles(info: SandboxInfo | undefined, preset: Form["sb_preset"]): SandboxFiles | null {
  if (preset === "workspace") return info?.workspace ?? EMPTY_FILES;
  if (preset === "read-only") return info?.read_only ?? EMPTY_FILES;
  return null;
}

export const presetNet = (preset: Form["sb_preset"]): Form["sb_net"] | null => (preset === "workspace" ? "all" : preset === "read-only" ? "off" : null);

const lines = (v: string[] | undefined) => (v || []).join("\n");
const unlines = (v: string | undefined) =>
  (v || "")
    .split("\n")
    .map((l) => l.trim())
    .filter(Boolean);

function sandboxFields(info: AppInfo): Pick<Form, "sb_on" | "sb_preset" | "sb_write" | "sb_deny_write" | "sb_deny_read" | "sb_net" | "sb_sites" | "sb_escape" | "sb_unavailable" | "sb_was_set"> {
  const p = info.settings.sandbox;
  const preset = p?.preset === "read-only" || p?.preset === "custom" ? p.preset : "workspace";
  const files = presetFiles(info.sandbox, preset) ?? { ...(info.sandbox?.workspace ?? EMPTY_FILES), ...p?.filesystem };
  return {
    sb_on: !!p?.enabled,
    sb_preset: preset,
    sb_write: lines(files.write),
    sb_deny_write: lines(files.deny_write),
    sb_deny_read: lines(files.deny_read),
    sb_net: presetNet(preset) ?? (p?.network?.mode === "off" || p?.network?.mode === "allowlist" ? p.network.mode : "all"),
    sb_sites: lines(p?.network?.allow ?? info.sandbox?.sites),
    sb_escape: p?.escape === "never" ? "never" : "ask",
    sb_unavailable: p?.if_unavailable === "refuse" ? "refuse" : "ask",
    sb_was_set: !!info.sandbox?.set,
  };
}

// The policy to save, or null to leave config.json without one (it was never set and is still off).
export function sandboxFrom(f: Form): SandboxPolicy | null {
  if (!f.sb_was_set && !f.sb_on) return null;
  return {
    enabled: f.sb_on,
    preset: f.sb_preset,
    filesystem: { write: unlines(f.sb_write), deny_write: unlines(f.sb_deny_write), deny_read: unlines(f.sb_deny_read) },
    network: { mode: f.sb_net, allow: unlines(f.sb_sites) },
    escape: f.sb_escape,
    if_unavailable: f.sb_unavailable,
  };
}

// The form from the backend's settings and the window's own choices (look, view, panels).
export function fromInfo(info: AppInfo, ui: UiPrefs): Form {
  const s = info.settings;
  // The tiers new sessions get: the app's own once it has saved some, else config.json's.
  const tiers = s.model_tiers ?? info.effective.model_tiers ?? {};
  const [fast, fastE] = tierParts(tiers.fast);
  const [standard, standardE] = tierParts(tiers.standard);
  const [deep, deepE] = tierParts(tiers.deep);
  const a = cleanLook(ui.look);
  const v = viewOf(ui.view);
  const p = s.session || {};
  const chatKnown = isKnownFont("chat", a.chat_font);
  const codeKnown = isKnownFont("code", a.code_font);
  const termKnown = isKnownFont("terminal", a.terminal_font);
  return {
    provider: s.provider || info.effective.provider || "",
    model: s.model || "",
    api_base: s.api_base || "",
    api_key_env: s.api_key_env || "",
    reasoning_effort: (["low", "medium", "high"].includes(s.reasoning_effort || "") ? s.reasoning_effort : "") as Form["reasoning_effort"],
    spend_on: !!s.spend?.enabled,
    spend_session: s.spend?.session_usd != null ? String(s.spend.session_usd) : "",
    spend_warn: warnOf(s.spend?.warn_percent),
    key: "",
    transcript: v.transcript,
    width: v.width,
    titles: p.titles !== false,
    suggestions: !!p.suggestions,
    perm: settingsPerm(s),
    archive: archive(p.archive_after_days ?? 0),
    theme: a.theme as Form["theme"],
    light_theme: a.light_theme,
    dark_theme: a.dark_theme,
    chat_font: chatKnown ? a.chat_font : OTHER,
    chat_custom: chatKnown ? "" : a.chat_font,
    chat_size: String(a.chat_size),
    code_font: codeKnown ? a.code_font : OTHER,
    code_custom: codeKnown ? "" : a.code_font,
    code_size: String(a.code_size),
    code_light: a.code_light,
    code_dark: a.code_dark,
    line_spacing: a.line_spacing as Form["line_spacing"],
    high_contrast: !!a.high_contrast,
    reduce_motion: motionOf(a.reduce_motion),
    terminal_scrollback: String(a.terminal_scrollback),
    terminal_charset: a.terminal_charset,
    terminal_font: termKnown ? a.terminal_font : OTHER,
    terminal_custom: termKnown ? "" : a.terminal_font,
    terminal_size: String(a.terminal_size),
    tier_fast: fast,
    tier_fast_effort: fastE,
    tier_standard: standard,
    tier_standard_effort: standardE,
    tier_deep: deep,
    tier_deep_effort: deepE,
    tiers_were_set: !!(fast || standard || deep),
    ...sandboxFields(info),
    ...browserFields(info),
    art_auto: s.artifacts?.auto !== false,
    art_copy: String(s.artifacts?.copy_max_mb ?? 100),
    art_images: s.artifacts?.images !== false,
    preview: ui.panels.preview === "tab" ? "tab" : "side",
    canvas_open: ui.panels.open_canvas !== false,
    log_keep: (["3", "7", "14", "30", "90"].includes(String(s.logs?.keep_days)) ? String(s.logs?.keep_days) : "14") as Form["log_keep"],
    traces: !!s.logs?.traces,
    nt_digest: (["15", "30", "60"].includes(String(s.notifications?.digest_min)) ? String(s.notifications?.digest_min) : "30") as Form["nt_digest"],
    nt_hour: (["3", "6", "12"].includes(String(s.notifications?.per_hour)) ? String(s.notifications?.per_hour) : "6") as Form["nt_hour"],
    nt_bots: { ...(s.notifications?.bots || {}) },
  };
}

// The tiers as settings keep them; undefined leaves config.json's tiers in charge.
export function tiersFrom(saved: Settings, f: Form): Settings["model_tiers"] {
  const out: Partial<Record<TierName, TierSetting>> = {};
  for (const { id } of TIERS) {
    const model = f[`tier_${id}`].trim();
    const effort = f[`tier_${id}_effort`];
    if (model) out[id] = effort ? { model, reasoning_effort: effort } : model;
  }
  if (!Object.keys(out).length && !f.tiers_were_set && saved.model_tiers == null) return undefined;
  return out;
}

export function lookFrom(f: Partial<Form>): Appearance {
  const font = (kind: "chat" | "code" | "terminal") => {
    const v = f[`${kind}_font`] || DEFAULT_LOOK[`${kind}_font`];
    return v === OTHER ? cleanFontName(f[`${kind}_custom`]) || DEFAULT_LOOK[`${kind}_font`] : v;
  };
  return {
    theme: f.theme || "system",
    light_theme: f.light_theme || DEFAULT_LOOK.light_theme,
    dark_theme: f.dark_theme || DEFAULT_LOOK.dark_theme,
    chat_font: font("chat"),
    chat_size: parseInt(f.chat_size || "", 10) || DEFAULT_LOOK.chat_size,
    code_font: font("code"),
    code_size: parseInt(f.code_size || "", 10) || DEFAULT_LOOK.code_size,
    code_light: f.code_light || DEFAULT_LOOK.code_light,
    code_dark: f.code_dark || DEFAULT_LOOK.code_dark,
    line_spacing: f.line_spacing || DEFAULT_LOOK.line_spacing,
    reduce_motion: motionOf(f.reduce_motion),
    high_contrast: !!f.high_contrast,
    terminal_scrollback: parseInt(f.terminal_scrollback || "", 10) || DEFAULT_LOOK.terminal_scrollback,
    terminal_charset: f.terminal_charset || DEFAULT_LOOK.terminal_charset,
    terminal_font: font("terminal"),
    terminal_size: parseInt(f.terminal_size || "", 10) || DEFAULT_LOOK.terminal_size,
  };
}

export function viewFrom(f: Partial<Form>): ViewPrefs {
  return viewOf({ transcript: f.transcript, width: f.width });
}

export function sessionFrom(f: Partial<Form>): SessionPrefs {
  return {
    suggestions: !!f.suggestions,
    titles: f.titles !== false,
    archive_after_days: parseInt(f.archive || "0", 10) || 0,
  };
}

export function toSettings(saved: Settings, f: Form): Settings {
  return {
    ...saved,
    provider: f.provider || null,
    model: f.model.trim() || null,
    api_base: f.api_base.trim() || null,
    api_key_env: f.api_key_env.trim() || null,
    reasoning_effort: f.reasoning_effort || null,
    // The old "Stop at cost" lives on as the session limit.
    max_cost_usd: null,
    spend: spendFrom(f),
    approve_tools: f.perm === "ask",
    permissions: f.perm,
    session: { ...(saved.session || {}), ...sessionFrom(f) },
    model_tiers: tiersFrom(saved, f),
    sandbox: sandboxFrom(f),
    browser: browserFrom(f),
    artifacts: artifactsFrom(f),
    logs: { keep_days: parseInt(f.log_keep, 10) || 14, traces: !!f.traces },
    notifications: {
      digest_min: parseInt(f.nt_digest, 10) || 30,
      per_hour: parseInt(f.nt_hour, 10) || 6,
      bots: Object.fromEntries(Object.entries(f.nt_bots).filter(([, v]) => v !== "all")),
    },
  };
}

function browserFields(info: AppInfo): Pick<Form, "br_on" | "br_mode" | "br_blocked" | "br_allowed" | "br_local" | "br_profiles" | "br_js" | "br_chrome"> {
  const b = info.settings.browser;
  return {
    br_on: b?.enabled !== false,
    br_mode: b?.sites?.mode === "block_all" ? "block_all" : "allow_all",
    br_blocked: b?.sites?.blocked || [],
    br_allowed: b?.sites?.allowed || [],
    br_local: !!b?.sites?.local_network,
    br_profiles: b?.profiles === "shared" ? "shared" : "project",
    br_js: b?.javascript !== false,
    br_chrome: b?.chrome === "system" || b?.chrome === "download" ? b.chrome : "",
  };
}

export function browserFrom(f: Form): BrowserSettings {
  return {
    enabled: f.br_on,
    sites: { mode: f.br_mode, blocked: f.br_blocked, allowed: f.br_allowed, local_network: f.br_local },
    profiles: f.br_profiles,
    javascript: f.br_js,
    chrome: f.br_chrome || null,
  };
}

// What the window keeps itself from the form.
export function uiFrom(f: Partial<Form>): UiPrefs {
  return { look: cleanLook(lookFrom(f)), view: viewFrom(f), panels: panelsFrom(f) };
}

export function panelsFrom(f: Partial<Form>): PanelPrefs {
  return { preview: f.preview === "tab" ? "tab" : "side", open_canvas: f.canvas_open !== false };
}

export function artifactsFrom(f: Partial<Form>): ArtifactPrefs {
  const mb = parseInt(f.art_copy || "", 10);
  return { auto: f.art_auto !== false, copy_max_mb: Number.isFinite(mb) && mb >= 0 ? Math.min(mb, 10000) : 100, images: f.art_images !== false };
}

// The variable a key is saved under: the one typed in, else the provider's.
export function keyEnvFor(info: AppInfo | null, provider: string, custom: string) {
  if (custom.trim()) return custom.trim();
  const p = info?.providers.find((x) => x.name === provider);
  return p?.key_env || (provider === "anthropic" ? "ANTHROPIC_API_KEY" : "OPENAI_API_KEY");
}
