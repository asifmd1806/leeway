// Settings as a form: React Hook Form keeps the fields, Zod checks and shapes them, and `toSettings` turns them back
// into what save_settings takes (starting from the saved settings, so fields this window doesn't show are kept).

import { z } from "zod";
import { settingsPerm } from "@/store/app";
import { cleanFontName, DEFAULT_LOOK, isKnownFont, lookOf, OTHER, sessionOf } from "@/lib/appearance";
import type { AppInfo, Appearance, SessionPrefs, Settings, SpendLimits, TierName, TierSetting } from "@/lib/types";

export const schema = z.object({
  provider: z.string(),
  model: z.string(),
  api_base: z.string(),
  api_key_env: z.string(),
  reasoning_effort: z.enum(["", "low", "medium", "high"]),
  spend_on: z.boolean(),
  spend_session: z.string().refine((v) => v.trim() === "" || (Number.isFinite(Number(v)) && Number(v) > 0), "Enter an amount in US dollars, or leave it empty for no limit."),
  spend_daily: z.string().refine((v) => v.trim() === "" || (Number.isFinite(Number(v)) && Number(v) > 0), "Enter an amount in US dollars, or leave it empty for no limit."),
  spend_warn: z.enum(["50", "75", "80", "90"]),
  key: z.string(),
  plugins: z.array(z.string()),
  transcript: z.enum(["normal", "thinking", "verbose"]),
  width: z.enum(["narrow", "medium", "wide"]),
  titles: z.boolean(),
  suggestions: z.boolean(),
  perm: z.enum(["auto", "bypass", "ask"]),
  archive: z.enum(["0", "7", "30", "90"]),
  theme: z.enum(["system", "light", "dark"]),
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
  reduce_motion: z.boolean(),
  terminal_scrollback: z.string(),
  terminal_charset: z.string(),
  tier_fast: z.string(),
  tier_fast_effort: z.enum(["", "low", "medium", "high"]),
  tier_standard: z.string(),
  tier_standard_effort: z.enum(["", "low", "medium", "high"]),
  tier_deep: z.string(),
  tier_deep_effort: z.enum(["", "low", "medium", "high"]),
  // Whether a tier was set when the dialog opened (so clearing them all is saved, not ignored).
  tiers_were_set: z.boolean(),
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
    daily_usd: amount(f.spend_daily),
    warn_percent: parseInt(f.spend_warn || "80", 10) || 80,
  };
}

const archive = (n: number | undefined): Form["archive"] => (["7", "30", "90"].includes(String(n)) ? (String(n) as Form["archive"]) : "0");

export function fromInfo(info: AppInfo): Form {
  const s = info.settings;
  // The tiers new sessions get: the app's own once it has saved some, else config.json's.
  const tiers = s.model_tiers ?? info.effective.model_tiers ?? {};
  const [fast, fastE] = tierParts(tiers.fast);
  const [standard, standardE] = tierParts(tiers.standard);
  const [deep, deepE] = tierParts(tiers.deep);
  const a = lookOf(s.appearance);
  const p = sessionOf(s.session);
  const chatKnown = isKnownFont("chat", a.chat_font);
  const codeKnown = isKnownFont("code", a.code_font);
  return {
    provider: s.provider || info.effective.provider || "",
    model: s.model || "",
    api_base: s.api_base || "",
    api_key_env: s.api_key_env || "",
    reasoning_effort: (["low", "medium", "high"].includes(s.reasoning_effort || "") ? s.reasoning_effort : "") as Form["reasoning_effort"],
    spend_on: !!s.spend?.enabled,
    spend_session: s.spend?.session_usd != null ? String(s.spend.session_usd) : "",
    spend_daily: s.spend?.daily_usd != null ? String(s.spend.daily_usd) : "",
    spend_warn: warnOf(s.spend?.warn_percent),
    key: "",
    plugins: s.plugins || [],
    transcript: p.transcript,
    width: p.width as Form["width"],
    titles: p.titles !== false,
    suggestions: !!p.suggestions,
    perm: settingsPerm(s),
    archive: archive(p.archive_after_days),
    theme: a.theme as Form["theme"],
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
    reduce_motion: !!a.reduce_motion,
    terminal_scrollback: String(a.terminal_scrollback),
    terminal_charset: a.terminal_charset,
    tier_fast: fast,
    tier_fast_effort: fastE,
    tier_standard: standard,
    tier_standard_effort: standardE,
    tier_deep: deep,
    tier_deep_effort: deepE,
    tiers_were_set: !!(fast || standard || deep),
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
  const font = (kind: "chat" | "code") => {
    const v = f[`${kind}_font`] || DEFAULT_LOOK[`${kind}_font`];
    return v === OTHER ? cleanFontName(f[`${kind}_custom`]) || DEFAULT_LOOK[`${kind}_font`] : v;
  };
  return {
    theme: f.theme || "system",
    chat_font: font("chat"),
    chat_size: parseInt(f.chat_size || "", 10) || DEFAULT_LOOK.chat_size,
    code_font: font("code"),
    code_size: parseInt(f.code_size || "", 10) || DEFAULT_LOOK.code_size,
    code_light: f.code_light || DEFAULT_LOOK.code_light,
    code_dark: f.code_dark || DEFAULT_LOOK.code_dark,
    line_spacing: f.line_spacing || DEFAULT_LOOK.line_spacing,
    reduce_motion: !!f.reduce_motion,
    high_contrast: !!f.high_contrast,
    terminal_scrollback: parseInt(f.terminal_scrollback || "", 10) || DEFAULT_LOOK.terminal_scrollback,
    terminal_charset: f.terminal_charset || DEFAULT_LOOK.terminal_charset,
  };
}

export function sessionFrom(f: Partial<Form>): SessionPrefs {
  return {
    ...sessionOf(null),
    transcript: f.transcript || "normal",
    width: f.width || "medium",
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
    plugins: f.plugins,
    approve_tools: f.perm === "ask",
    permissions: f.perm,
    appearance: lookFrom(f),
    session: { ...sessionOf(saved.session), ...sessionFrom(f) },
    model_tiers: tiersFrom(saved, f),
  };
}

// The variable a key is saved under: the one typed in, else the provider's.
export function keyEnvFor(info: AppInfo | null, provider: string, custom: string) {
  if (custom.trim()) return custom.trim();
  const p = info?.providers.find((x) => x.name === provider);
  return p?.key_env || (provider === "anthropic" ? "ANTHROPIC_API_KEY" : "OPENAI_API_KEY");
}
