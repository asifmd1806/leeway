/** Read-only display of persisted channel receipts. Never authorize, retry or infer delivery
 * from labels. Legacy tasks and hidden conversations intentionally have distinct visibility. */
export interface ChannelAssignmentReceipt {
  bot: string;
  task: string;
  delivery: string;
  status?: string;
  outcome?: string;
  interaction?: boolean;
}
export interface ChannelDeliveryReceipt {
  author: string;
  delivery?: "pending" | "submitted" | "uncertain" | null;
  task_status?: string | null;
  assignments?: ChannelAssignmentReceipt[];
}
export interface DeliveryFeedback {
  key: string;
  bot?: string;
  text: string;
  emphasis: boolean;
}
const UNCERTAIN_TASK = "Delivery uncertain. Check linked task before sending again.";
const UNCERTAIN_INTERACTION = "Delivery uncertain. Review before sending again.";

export function deliveryFeedback(message: ChannelDeliveryReceipt): DeliveryFeedback[] {
  if (message.author !== "person") return [];
  const rows: DeliveryFeedback[] = [];
  const legacy = message.task_status ?? "";
  if (message.delivery === "pending" || message.delivery === "uncertain" || legacy.startsWith("uncertain")) {
    rows.push({ key: "legacy", text: UNCERTAIN_TASK, emphasis: true });
  } else if (["waiting on you", "working", "failed", "stopped", "turn finished · no channel result"].includes(legacy)) {
    rows.push({ key: "legacy", text: legacy, emphasis: false });
  }
  for (const a of message.assignments ?? []) {
    const status = a.outcome ?? a.status ?? "";
    let text: string;
    if (a.interaction) {
      // Queue/working, silence, and reaction are valid normal conversation outcomes.
      if (["done", "no reply", "reacted"].includes(status) || a.delivery === "queued" || status === "working" || !status) continue;
      text = a.delivery === "uncertain" ? UNCERTAIN_INTERACTION : status;
    } else {
      const unresolved = a.delivery !== "submitted" || status.startsWith("uncertain");
      if (!unresolved && (["done", "no reply", "turn finished", "completed"].includes(status) || !status)) continue;
      text = unresolved ? UNCERTAIN_TASK : status;
    }
    rows.push({ key: a.task, bot: a.bot, text, emphasis: false });
  }
  return rows;
}
