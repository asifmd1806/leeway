// What a provider's models do: chat, or one kind of media (speech to text, text to image...), as each model's
// `input` and `output` say. Settings > Providers shows it for every model and asks it first when a model is added.
import type { ModelDetail } from "@/lib/types";

export interface ModelKind {
  value: string;
  label: string;
  // What a model of this kind takes in and makes; none for chat.
  takes?: string[];
  makes?: string;
  // The unit its price is usually given in.
  per?: string;
}

export const MODEL_KINDS: ModelKind[] = [
  { value: "chat", label: "Chat" },
  { value: "speech_to_text", label: "Speech to text", takes: ["audio"], makes: "text", per: "minute" },
  { value: "text_to_speech", label: "Text to speech", takes: ["text"], makes: "speech", per: "1K characters" },
  { value: "video_to_text", label: "Video to text", takes: ["video"], makes: "text", per: "second" },
  { value: "text_to_image", label: "Text to image", takes: ["text"], makes: "image", per: "image" },
  { value: "image_to_image", label: "Image to image", takes: ["image"], makes: "image", per: "image" },
  { value: "text_to_video", label: "Text to video", takes: ["text"], makes: "video", per: "second" },
  { value: "image_to_video", label: "Image to video", takes: ["image"], makes: "video", per: "second" },
  { value: "text_to_sound", label: "Text to sound", takes: ["text"], makes: "sound", per: "second" },
];

// The units a media model's price can be given in.
export const UNITS = ["image", "second", "minute", "1K characters", "run"];

export const kindNamed = (value: string) => MODEL_KINDS.find((k) => k.value === value) || MODEL_KINDS[0];

// A model is for chat when it says nothing about making media, or makes text from what it is told.
export const isChat = (input?: string[] | null, output?: string | null) =>
  !output || (output === "text" && (!input?.length || input.includes("text")));

// The kind a model that takes `input` and makes `output` is listed under.
export function kindOf(input?: string[] | null, output?: string | null): string {
  if (isChat(input, output)) return "chat";
  return MODEL_KINDS.find((k) => k.makes === output && k.takes?.some((t) => input?.includes(t)))?.value || "chat";
}

const MODALITY: Record<string, string> = { audio: "speech" };
const modality = (m: string) => MODALITY[m] || m;
const first = (s: string) => s.charAt(0).toUpperCase() + s.slice(1);

// What a model does, in words: "Chat", "Text to image, Image to image", "Chat, Video to text".
export function does(m: Pick<ModelDetail, "input" | "output">): string {
  const parts = isChat(m.input, m.output) ? ["Chat"] : [];
  if (m.output) {
    for (const i of m.input || []) {
      if (i === "text" && m.output === "text") continue;
      parts.push(first(`${modality(i)} to ${modality(m.output)}`));
    }
  }
  return parts.join(", ");
}

// The order models are listed in by what they make: chat first.
const OUTPUT_ORDER = ["image", "video", "speech", "sound", "music", "text"];
export const outputRank = (m: Pick<ModelDetail, "input" | "output">) =>
  isChat(m.input, m.output) ? 0 : OUTPUT_ORDER.indexOf(m.output || "") + 1 || 99;
