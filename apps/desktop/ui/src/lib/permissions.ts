import { ShieldCheck, ShieldOff, Hand, type LucideIcon } from "lucide-react";

// The permission modes. A session has all three (the message box's picker, Settings > Session); a scheduled session
// has the first two (SCHEDULE_PERMS), since nobody watches its run to answer every call.
export type Perm = "auto" | "bypass" | "ask";

export const PERMS: { value: Perm; label: string; title: string; help: string; scheduled: string; icon: LucideIcon }[] = [
  {
    value: "auto",
    label: "Auto-approve",
    title: "Auto-approve",
    help: "A quick model check lets safe tool calls run and asks you about risky ones.",
    scheduled: "A quick model check lets safe tool calls run. A risky one waits until you allow or decline it on the schedule's page.",
    icon: ShieldCheck,
  },
  {
    value: "bypass",
    label: "Bypass",
    title: "Bypass all permissions",
    help: "Every tool call runs without asking. Stop the agent at any time with the stop button.",
    scheduled: "Every tool call runs without asking.",
    icon: ShieldOff,
  },
  {
    value: "ask",
    label: "Ask",
    title: "Ask every time",
    help: "The session waits at every command or file change until you allow it.",
    scheduled: "",
    icon: Hand,
  },
];

export const SCHEDULE_PERMS = PERMS.filter((p) => p.value !== "ask");

export const asPerm = (v: unknown): Perm => (v === "bypass" || v === "ask" ? v : "auto");
export const permOf = (v: unknown) => PERMS.find((p) => p.value === asPerm(v))!;
