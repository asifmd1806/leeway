import { ShieldCheck, ShieldOff, Hand, type LucideIcon } from "lucide-react";

// The permission modes. A session has all three (the message box's picker, Settings > Session); a scheduled session
// has the first two (SCHEDULE_PERMS), since nobody watches its run to answer every call.
export type Perm = "auto" | "bypass" | "ask";

export const PERMS: { value: Perm; label: string; title: string; help: string; scheduled: string; icon: LucideIcon }[] =
  [
    {
      value: "auto",
      label: "Auto-approve",
      title: "Auto-approve",
      help: "Asks you only before destructive steps, like deleting files.",
      scheduled: "A destructive tool call waits until you allow or decline it on the schedule's page. The rest run.",
      icon: ShieldCheck,
    },
    {
      value: "bypass",
      label: "Approve all",
      title: "Approve all",
      help: "Every tool call runs without asking. Stop the agent at any time with the stop button.",
      scheduled: "Every tool call runs without asking.",
      icon: ShieldOff,
    },
    {
      value: "ask",
      label: "Ask",
      title: "Ask every time",
      help: "The session waits at every change until you allow it.",
      scheduled: "",
      icon: Hand,
    },
  ];

// In a bot's chat and threads, the two modes a bot's Permissions setting maps to go by that setting's names.
const BOT_NAMES: Partial<Record<Perm, string>> = { auto: "Allow safe, ask otherwise", bypass: "Always allow" };
export const permName = (p: Perm, bot: boolean, full = false) => {
  const m = permOf(p);
  return (bot && BOT_NAMES[p]) || (full ? m.title : m.label);
};

export const SCHEDULE_PERMS = PERMS.filter((p) => p.value !== "ask");

export const asPerm = (v: unknown): Perm => (v === "bypass" || v === "ask" ? v : "auto");
export const permOf = (v: unknown) => PERMS.find((p) => p.value === asPerm(v))!;
