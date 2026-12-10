import { ShieldCheck, ShieldOff, Hand, type LucideIcon } from "lucide-react";

// The three permission modes, the same for a session (the message box's picker, Settings > Session) and a scheduled
// session (where nobody is watching, so a call that needs you stops the run instead of waiting).
export type Perm = "auto" | "bypass" | "ask";

export const PERMS: { value: Perm; label: string; title: string; help: string; scheduled: string; icon: LucideIcon }[] = [
  {
    value: "auto",
    label: "Auto",
    title: "Auto",
    help: "A quick model check lets safe tool calls run and asks you about risky ones.",
    scheduled: "A quick model check lets safe tool calls run. A risky one stops the run for you to look at.",
    icon: ShieldCheck,
  },
  {
    value: "bypass",
    label: "Bypass",
    title: "Bypass permissions",
    help: "Every tool call runs without asking. Stop the agent at any time with the stop button.",
    scheduled: "Every tool call runs without asking.",
    icon: ShieldOff,
  },
  {
    value: "ask",
    label: "Ask",
    title: "Ask every time",
    help: "The session waits at every command or file change until you allow it.",
    scheduled: "The run stops at its first tool call, so it can only answer from what it knows.",
    icon: Hand,
  },
];

export const asPerm = (v: unknown): Perm => (v === "bypass" || v === "ask" ? v : "auto");
export const permOf = (v: unknown) => PERMS.find((p) => p.value === asPerm(v))!;
