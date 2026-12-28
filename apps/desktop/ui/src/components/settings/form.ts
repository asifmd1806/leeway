// Settings as a form: React Hook Form keeps the fields, Zod checks and shapes them, and `toSettings` turns them back
// into what save_settings takes (starting from the saved settings, so fields this window doesn't show are kept).

import { z } from "zod";
import { settingsPerm } from "@/store/app";
import {
  cleanFontName,
  cleanLook,
  DEFAULT_LOOK,
  glassTransparency,
  glassSchemeOf,
  isKnownFont,
  motionOf,
  OTHER,
  viewOf,
} from "@/lib/appearance";
import { MAX_GLASS_IMAGE_CHARS } from "@/lib/glassWallpaper";
import { chatOf, type UiPrefs } from "@/store/ui";
import { isEffort } from "./efforts";
import type {
  AppInfo,
  Appearance,
  ArtifactPrefs,
  PanelPrefs,
  SandboxFiles,
  SandboxInfo,
  SandboxPolicy,
  SessionPrefs,
  Settings,
  SpendLimits,
  ViewPrefs,
} from "@/lib/types";

const glassSchemeSchema = z.object({
  mode: z.enum(["gradient", "solid", "image"]),
  gradient: z.string(),
  color: z.string(),
  image: z.string().max(MAX_GLASS_IMAGE_CHARS).nullable(),
  transparency: z.number().min(0).max(100),
});

export const schema = z.object({
  provider: z.string(),
  model: z.string(),
  api_base: z.string(),
  api_key_env: z.string(),
  reasoning_effort: z.string(),
  spend_on: z.boolean(),
  spend_session: z
    .string()
    .refine(
      (v) => v.trim() === "" || (Number.isFinite(Number(v)) && Number(v) > 0),
      "Enter an amount in US dollars, or leave it empty for no limit.",
    ),
  spend_warn: z.enum(["50", "75", "80", "90"]),
  // Settings > Session > Max context, in tokens; "0" is the model's own window.
  ctx_max: z.string(),
  key: z.string(),
  transcript: z.enum(["focused", "normal", "thinking", "verbose"]),
  width: z.enum(["narrow", "medium", "wide"]),
  titles: z.boolean(),
  suggestions: z.boolean(),
  // Settings > Session: what Enter does while the agent works (the window keeps it).
  enter: z.enum(["queue", "steer"]),
  perm: z.enum(["auto", "bypass", "ask"]),
  archive: z.enum(["0", "7", "30", "90"]),
  start_at_login: z.boolean(),
  // Settings > Session > Worktrees folder; empty is ~/.leeway/worktrees.
  worktrees: z.string(),
  theme: z.enum(["system", "light", "dark"]),
  style: z.enum(["classic", "glass"]),
  classic_background: z.string(),
  glass_background: z.string(),
  glass_transparency: z.number().min(0).max(100),
  glass_light: glassSchemeSchema,
  glass_dark: glassSchemeSchema,
  reduce_transparency: z.boolean(),
  light_theme: z.string(),
  dark_theme: z.string(),
  accent: z.string(),
  ui_font: z.string(),
  ui_custom: z.string(),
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
  // Settings > Session > Artifacts.
  art_auto: z.boolean(),
  art_copy: z
    .string()
    .refine((v) => /^\d+$/.test(v.trim()) && Number(v) >= 0 && Number(v) <= 10000, "Enter a size from 0 to 10000 MB."),
  art_images: z.boolean(),
  canvas_open: z.boolean(),
  // Settings > Session > Logs and telemetry.
  log_keep: z.enum(["3", "7", "14", "30", "90"]),
  traces: z.boolean(),
  // Settings > Notifications.
  nt_digest: z.enum(["15", "30", "60"]),
  nt_hour: z.enum(["3", "6", "12"]),
  nt_bots: z.record(z.string(), z.enum(["all", "urgent", "off"])),
});

const effortOf = (v: unknown): string => (isEffort(v) ? v : "");

export type Form = z.infer<typeof schema>;

const warnOf = (n: number | undefined): Form["spend_warn"] =>
  ["50", "75", "90"].includes(String(n)) ? (String(n) as Form["spend_warn"]) : "80";

const amount = (v: string | undefined) => {
  const n = parseFloat(v || "");
  return Number.isFinite(n) && n > 0 ? n : null;
};

export function spendFrom(f: Partial<Form>): SpendLimits {
  return {
    enabled: !!f.spend_on,
    session_usd: amount(f.spend_session),
    warn_percent: parseInt(f.spend_warn || "80", 10) || 80,
    context_tokens: parseInt(f.ctx_max || "0", 10) || null,
  };
}

const archive = (n: number | undefined): Form["archive"] =>
  ["7", "30", "90"].includes(String(n)) ? (String(n) as Form["archive"]) : "0";

const EMPTY_FILES: SandboxFiles = { deny_read: [], write: [], deny_write: [] };

// The folder lists a preset fills in, from what the backend says they are.
export function presetFiles(info: SandboxInfo | undefined, preset: Form["sb_preset"]): SandboxFiles | null {
  if (preset === "workspace") return info?.workspace ?? EMPTY_FILES;
  if (preset === "read-only") return info?.read_only ?? EMPTY_FILES;
  return null;
}

export const presetNet = (preset: Form["sb_preset"]): Form["sb_net"] | null =>
  preset === "workspace" ? "all" : preset === "read-only" ? "off" : null;

const lines = (v: string[] | undefined) => (v || []).join("\n");
const unlines = (v: string | undefined) =>
  (v || "")
    .split("\n")
    .map((l) => l.trim())
    .filter(Boolean);

function sandboxFields(
  info: AppInfo,
): Pick<
  Form,
  | "sb_on"
  | "sb_preset"
  | "sb_write"
  | "sb_deny_write"
  | "sb_deny_read"
  | "sb_net"
  | "sb_sites"
  | "sb_escape"
  | "sb_unavailable"
  | "sb_was_set"
> {
  const p = info.settings.sandbox;
  const preset = p?.preset === "read-only" || p?.preset === "custom" ? p.preset : "workspace";
  const files = presetFiles(info.sandbox, preset) ?? { ...(info.sandbox?.workspace ?? EMPTY_FILES), ...p?.filesystem };
  return {
    sb_on: !!p?.enabled,
    sb_preset: preset,
    sb_write: lines(files.write),
    sb_deny_write: lines(files.deny_write),
    sb_deny_read: lines(files.deny_read),
    sb_net:
      presetNet(preset) ?? (p?.network?.mode === "off" || p?.network?.mode === "allowlist" ? p.network.mode : "all"),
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
    filesystem: {
      write: unlines(f.sb_write),
      deny_write: unlines(f.sb_deny_write),
      deny_read: unlines(f.sb_deny_read),
    },
    network: { mode: f.sb_net, allow: unlines(f.sb_sites) },
    escape: f.sb_escape,
    if_unavailable: f.sb_unavailable,
  };
}

// The form from the backend's settings and the window's own choices (look, view, panels).
export function fromInfo(info: AppInfo, ui: UiPrefs): Form {
  const s = info.settings;
  const a = cleanLook(ui.look);
  const v = viewOf(ui.view);
  const p = s.session || {};
  const uiKnown = isKnownFont("ui", a.ui_font);
  const chatKnown = isKnownFont("chat", a.chat_font);
  const codeKnown = isKnownFont("code", a.code_font);
  const termKnown = isKnownFont("terminal", a.terminal_font);
  return {
    provider: s.provider || info.effective.provider || "",
    model: s.model || "",
    api_base: s.api_base || "",
    api_key_env: s.api_key_env || "",
    reasoning_effort: effortOf(s.reasoning_effort),
    spend_on: !!s.spend?.enabled,
    spend_session: s.spend?.session_usd != null ? String(s.spend.session_usd) : "",
    spend_warn: warnOf(s.spend?.warn_percent),
    ctx_max: String(s.spend?.context_tokens || 0),
    key: "",
    transcript: v.transcript,
    width: v.width,
    titles: p.titles !== false,
    suggestions: !!p.suggestions,
    perm: settingsPerm(s),
    archive: archive(p.archive_after_days ?? 0),
    start_at_login: p.start_at_login !== false,
    worktrees: p.worktrees || "",
    theme: a.theme as Form["theme"],
    style: a.style,
    classic_background: a.classic_background,
    glass_background: a.glass_background,
    glass_transparency: a.glass_transparency,
    glass_light: a.glass_light,
    glass_dark: a.glass_dark,
    reduce_transparency: a.reduce_transparency,
    light_theme: a.light_theme,
    dark_theme: a.dark_theme,
    accent: a.accent,
    ui_font: uiKnown ? a.ui_font : OTHER,
    ui_custom: uiKnown ? "" : a.ui_font,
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
    ...sandboxFields(info),
    art_auto: s.artifacts?.auto !== false,
    art_copy: String(s.artifacts?.copy_max_mb ?? 100),
    art_images: s.artifacts?.images !== false,
    canvas_open: ui.panels.open_canvas !== false,
    enter: chatOf(ui.chat).enter,
    log_keep: (["3", "7", "14", "30", "90"].includes(String(s.logs?.keep_days))
      ? String(s.logs?.keep_days)
      : "14") as Form["log_keep"],
    traces: !!s.logs?.traces,
    nt_digest: (["15", "30", "60"].includes(String(s.notifications?.digest_min))
      ? String(s.notifications?.digest_min)
      : "30") as Form["nt_digest"],
    nt_hour: (["3", "6", "12"].includes(String(s.notifications?.per_hour))
      ? String(s.notifications?.per_hour)
      : "6") as Form["nt_hour"],
    nt_bots: { ...(s.notifications?.bots || {}) },
  };
}

export function lookFrom(f: Partial<Form>): Appearance {
  const font = (kind: "ui" | "chat" | "code" | "terminal") => {
    const v = f[`${kind}_font`] || DEFAULT_LOOK[`${kind}_font`];
    return v === OTHER ? cleanFontName(f[`${kind}_custom`]) || DEFAULT_LOOK[`${kind}_font`] : v;
  };
  return {
    theme: f.theme || DEFAULT_LOOK.theme,
    style: f.style || DEFAULT_LOOK.style,
    classic_background: f.classic_background || DEFAULT_LOOK.classic_background,
    glass_background: f.glass_background || DEFAULT_LOOK.glass_background,
    glass_transparency: glassTransparency(f.glass_transparency),
    glass_light: glassSchemeOf(
      { glass_light: f.glass_light, glass_background: f.glass_background, glass_transparency: f.glass_transparency },
      "light",
    ),
    glass_dark: glassSchemeOf(
      { glass_dark: f.glass_dark, glass_background: f.glass_background, glass_transparency: f.glass_transparency },
      "dark",
    ),
    reduce_transparency: !!f.reduce_transparency,
    light_theme: f.light_theme || DEFAULT_LOOK.light_theme,
    dark_theme: f.dark_theme || DEFAULT_LOOK.dark_theme,
    accent: f.accent || DEFAULT_LOOK.accent,
    ui_font: font("ui"),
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
    start_at_login: f.start_at_login !== false,
    worktrees: (f.worktrees || "").trim() || null,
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
    sandbox: sandboxFrom(f),
    artifacts: artifactsFrom(f),
    logs: { keep_days: parseInt(f.log_keep, 10) || 14, traces: !!f.traces },
    notifications: {
      digest_min: parseInt(f.nt_digest, 10) || 30,
      per_hour: parseInt(f.nt_hour, 10) || 6,
      bots: Object.fromEntries(Object.entries(f.nt_bots).filter(([, v]) => v !== "all")),
    },
  };
}

// What the window keeps itself from the form.
export function uiFrom(f: Partial<Form>): UiPrefs {
  return { look: cleanLook(lookFrom(f)), view: viewFrom(f), panels: panelsFrom(f), chat: chatOf({ enter: f.enter }) };
}

export function panelsFrom(f: Partial<Form>): PanelPrefs {
  return { open_canvas: f.canvas_open !== false };
}

export function artifactsFrom(f: Partial<Form>): ArtifactPrefs {
  const mb = parseInt(f.art_copy || "", 10);
  return {
    auto: f.art_auto !== false,
    copy_max_mb: Number.isFinite(mb) && mb >= 0 ? Math.min(mb, 10000) : 100,
    images: f.art_images !== false,
  };
}

// The variable a key is saved under: the one typed in, else the provider's.
export function keyEnvFor(info: AppInfo | null, provider: string, custom: string) {
  if (custom.trim()) return custom.trim();
  const p = info?.providers.find((x) => x.name === provider);
  return p?.key_env || (provider === "anthropic" ? "ANTHROPIC_API_KEY" : "OPENAI_API_KEY");
}
