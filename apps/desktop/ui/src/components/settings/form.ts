// Settings as a form: React Hook Form keeps the fields, Zod checks and shapes them, and `toSettings` turns them back
// into what save_settings takes (starting from the saved settings, so fields this window doesn't show are kept).

import { z } from "zod";
import { cleanFontName, DEFAULT_LOOK, isKnownFont, lookOf, OTHER, sessionOf } from "@/lib/appearance";
import type { AppInfo, Appearance, SessionPrefs, Settings } from "@/lib/types";

export const schema = z.object({
  provider: z.string(),
  model: z.string(),
  api_base: z.string(),
  api_key_env: z.string(),
  reasoning_effort: z.enum(["", "low", "medium", "high"]),
  max_cost: z.string().refine((v) => v.trim() === "" || (Number.isFinite(Number(v)) && Number(v) >= 0), "Stop at cost must be a number of dollars."),
  key: z.string(),
  plugins: z.array(z.string()),
  transcript: z.enum(["normal", "thinking", "verbose"]),
  width: z.enum(["narrow", "medium", "wide"]),
  titles: z.boolean(),
  suggestions: z.boolean(),
  perm: z.enum(["ask", "auto"]),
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
});

export type Form = z.infer<typeof schema>;

const archive = (n: number | undefined): Form["archive"] => (["7", "30", "90"].includes(String(n)) ? (String(n) as Form["archive"]) : "0");

export function fromInfo(info: AppInfo): Form {
  const s = info.settings;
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
    max_cost: s.max_cost_usd != null ? String(s.max_cost_usd) : "",
    key: "",
    plugins: s.plugins || [],
    transcript: p.transcript,
    width: p.width as Form["width"],
    titles: p.titles !== false,
    suggestions: !!p.suggestions,
    perm: s.approve_tools ? "ask" : "auto",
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
  };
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
  const cost = parseFloat(f.max_cost);
  return {
    ...saved,
    provider: f.provider || null,
    model: f.model.trim() || null,
    api_base: f.api_base.trim() || null,
    api_key_env: f.api_key_env.trim() || null,
    reasoning_effort: f.reasoning_effort || null,
    max_cost_usd: Number.isFinite(cost) && cost > 0 ? cost : null,
    plugins: f.plugins,
    approve_tools: f.perm === "ask",
    appearance: lookFrom(f),
    session: { ...sessionOf(saved.session), ...sessionFrom(f) },
  };
}

// The variable a key is saved under: the one typed in, else the provider's.
export function keyEnvFor(info: AppInfo | null, provider: string, custom: string) {
  if (custom.trim()) return custom.trim();
  const p = info?.providers.find((x) => x.name === provider);
  return p?.key_env || (provider === "anthropic" ? "ANTHROPIC_API_KEY" : "OPENAI_API_KEY");
}
