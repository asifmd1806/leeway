// The guide is optional and never creates resources itself. Only the existing confirmed creation forms do.
export const GUIDE_STEPS = ["Appearance", "Provider", "Workspace", "First bot", "Team channel"] as const;
export type GuideProgress = { step: number; status: "started" | "finished" };
export const initialGuide: GuideProgress = { step: 0, status: "started" };

export function guideProgress(raw: unknown): GuideProgress | undefined {
  if (!raw || typeof raw !== "object" || !("step" in raw) || !("status" in raw)) return undefined;
  const { step, status } = raw;
  return typeof step === "number" &&
    Number.isInteger(step) &&
    step >= 0 &&
    step < GUIDE_STEPS.length &&
    (status === "started" || status === "finished")
    ? { step, status }
    : undefined;
}

export function guideStep(step: number, delta: number): GuideProgress {
  return { step: Math.min(GUIDE_STEPS.length - 1, Math.max(0, step + delta)), status: "started" };
}

// Older backends cannot establish an untouched installation. Keep the guide manually available, but
// never infer fresh state from a partially populated settings object.
export function hasExistingGuideSettings(info: { settings_configured?: boolean }, previouslyKept: boolean): boolean {
  return previouslyKept || info.settings_configured !== false;
}

// Only offer automatically when all evidence is known and empty. A configured install is never interrupted.
export function shouldOfferGuide(input: {
  kept: boolean;
  existingSettings: boolean;
  hasProvider: boolean;
  projects: number;
  sessions: number;
  bots: number;
  channels: number;
}): boolean {
  return (
    !input.kept &&
    !input.existingSettings &&
    !input.hasProvider &&
    [input.projects, input.sessions, input.bots, input.channels].every((count) => count === 0)
  );
}

export const TEAM_TEMPLATES = [
  {
    id: "engineering",
    title: "Engineering",
    name: "engineering",
    description:
      "Coordinate product delivery, design, implementation and technical review. Ask the owner about scope, trade-offs or actions outside the assigned role.",
    roles: [
      [
        "Designer",
        "Review user journeys, accessibility and design consistency; propose and explain designs. Do not approve releases.",
      ],
      [
        "Product manager",
        "Clarify goals, acceptance criteria and priorities; summarize decisions. Escalate unresolved scope or commitments.",
      ],
      [
        "Developer",
        "Implement and test assigned changes in authorized repositories. Report evidence and blockers; do not deploy without approval.",
      ],
      [
        "Staff engineer",
        "Review architecture, reliability and integration risks. Recommend trade-offs; escalate consequential decisions.",
      ],
      [
        "Scrum facilitator (optional)",
        "Track blockers and coordinate handoffs. Do not commit delivery dates on the owner's behalf.",
      ],
    ],
  },
  {
    id: "sales",
    title: "Sales",
    name: "sales",
    description:
      "Coordinate account research, pipeline follow-ups and proposal drafts. Never contact customers or commit pricing without authorization.",
    roles: [
      [
        "Account researcher",
        "Research relevant accounts and record evidence. Do not invent contacts or access restricted data.",
      ],
      ["Pipeline coordinator", "Organize opportunity updates and next actions. Confirm changes to shared records."],
      ["Proposal reviewer", "Draft and review proposals; flag approval, pricing and legal questions for the owner."],
    ],
  },
  {
    id: "support",
    title: "Customer support",
    name: "customer-support",
    description:
      "Triage customer questions and track ticket resolution. Escalate refunds, account access, sensitive data and exceptions to the owner.",
    roles: [
      [
        "Query responder",
        "Answer from verified support material and draft responses. Escalate unknown or sensitive issues.",
      ],
      [
        "Ticket tracker",
        "Track ticket status, owners and blockers. Do not promise resolution dates or close unverified tickets.",
      ],
    ],
  },
] as const;

export type ChannelDraft = { name: string; description: string; members: string[] };

export function validMembers(ids: string[], available: string[]): string[] {
  return [...new Set(ids)].filter((id) => available.includes(id));
}
