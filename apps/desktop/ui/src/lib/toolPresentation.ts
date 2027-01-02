// Presentation only: the agent's permission checks and execution are independent of this policy.
import type { ToolOutcome, Detail } from "./types";
import { RANK } from "./appearance";
import type { ToolItem, Item, ReportItem } from "../store/app/state";

export const startsTurn = (it: Item) =>
  it.kind === "user" || it.kind === "from_parent" || (it.kind === "report" && it.first);

const preparation = new Set(["find_skills", "load_skill", "search_tools"]);
const readOnly = new Set([
  "artifact_list",
  "artifact_read",
  "canvas_read",
  "list_threads",
  "read_thread",
  "review_comments",
  "library_search",
  "library_read",
  "library_cite",
  "experiment_list",
  "experiment_read",
  "report_list",
  "report_get",
  "vuln_search",
  "vuln_get",
  "studio_edit_list",
  "studio_draft_query",
  "studio_look",
  "studio_media_probe",
  "studio_catalog_search",
  "studio_describe",
  "studio_mix_loudness",
  "media_video_capabilities",
]);
const ownCard = new Set(["start_thread", "message_bot", "suggest_routine"]);
const nativeEffect = new Set(["remove_routine", "git_create_branch", "git_commit", "git_push"]);
const nativeContent = new Set(["artifact_save", "canvas_write", "canvas_edit"]);

const object = (args: unknown): Record<string, unknown> =>
  args && typeof args === "object" && !Array.isArray(args) ? (args as Record<string, unknown>) : {};

export const argument = (args: unknown, key: string) => {
  const value = object(args)[key];
  return typeof value === "string" ? value : "";
};

// An exact simple invocation is evidence of the requested operation, not proof of any external effect.
// Compound scripts, redirects, dynamic expressions and unknown tools always remain neutral.
const simpleCommand = (args: unknown) => {
  const command = argument(args, "command").trim();
  return command && !/[;&|<>`$\\\r\n]/.test(command) ? command : "";
};
const tests =
  /^(?:npm (?:run )?test|pnpm (?:run )?test|yarn (?:run )?test|cargo test|pytest|python(?:3)? -m pytest|go test)(?:\s|$)/;
const browser = /^browser (open|snapshot|text|click|hover|type|select|press|scroll|wait|eval|screenshot|tabs)(?:\s|$)/;
// Test discovery/help/build-only invocations do not establish passing tests.
const testOnlyInspection =
  /(?:^|\s)(?:--help|-h|--version|-V|--list(?:Tests)?|--dry-run|--no-run|--collect-only|--showConfig)(?:\s|$)/i;
const isKnownTestRun = (args: unknown) =>
  tests.test(simpleCommand(args)) && !testOnlyInspection.test(simpleCommand(args));
const mcpDiscovery = /^mcp (servers|tools|search|schema)(?:\s|$)/;

export type ToolPhase =
  | "preparation"
  | "reading"
  | "browser"
  | "commands"
  | "tests"
  | "plan"
  | "content"
  | "delegation"
  | "connector"
  | "media"
  | "other";
export function toolPhase(name: string, args: unknown): ToolPhase {
  if (preparation.has(name)) return "preparation";
  if (readOnly.has(name)) return "reading";
  if (name === "update_plan") return "plan";
  if (nativeContent.has(name)) return "content";
  if (ownCard.has(name) || name === "subagent" || name === "message_thread") return "delegation";
  if (
    [
      "media_generate",
      "media_jobs",
      "media_wait",
      "media_cancel",
      "studio_export",
      "studio_transcribe",
      "studio_speak",
    ].includes(name)
  )
    return "media";
  if (name === "run_tests") return "tests";
  if (name === "bash") {
    const command = simpleCommand(args);
    if (tests.test(command)) return "tests";
    if (browser.test(command)) return "browser";
    if (mcpDiscovery.test(command)) return "preparation";
    return "commands";
  }
  return name.includes("__") ? "connector" : "other";
}

export function toolOutcome(tool: ToolItem): ToolOutcome | "running" | "waiting" {
  if (tool.waiting) return "waiting";
  if (tool.declined && !tool.done) return "declined";
  if (!tool.done) return "running";
  if (tool.outcome) return tool.outcome;
  // Older live web workers provide an explicit ok boolean; history always supplies unknown if no typed outcome.
  return tool.ok ? "succeeded" : "failed";
}

export const outcomeLabel: Record<ReturnType<typeof toolOutcome>, string> = {
  waiting: "Waiting for you",
  running: "Running",
  succeeded: "Completed",
  failed: "Failed",
  blocked: "Blocked",
  declined: "Declined",
  cancelled: "Cancelled",
  not_run: "Not run",
  unknown: "Result unavailable",
};

export function legacyAttentionLabel(tool: ToolItem): string | undefined {
  if (toolOutcome(tool) !== "unknown") return;
  if (
    tool.output?.startsWith(`${tool.name}: blocked by hook: `) ||
    /(^|\n)\[sandbox\] blocked:/.test(tool.output || "")
  )
    return "Reported block";
  if (tool.output?.startsWith(`${tool.name}: not run: `)) return "Reported not run";
}

export function attention(tool: ToolItem): boolean {
  const outcome = toolOutcome(tool);
  // Explicit safety and permission failures must remain visible even if another attempt succeeded.
  if (["waiting", "blocked", "declined", "cancelled", "not_run", "failed"].includes(outcome)) return true;
  // Compatibility with old recorded safety stops, without interpreting arbitrary output as success.
  return legacyAttentionLabel(tool) !== undefined;
}

export function isRoutineProposal(tool: ToolItem): boolean {
  return (
    tool.name === "suggest_routine" &&
    tool.evidence?.kind === "routine_proposal" &&
    ["succeeded", "unknown"].includes(toolOutcome(tool))
  );
}

export function isReceipt(tool: ToolItem): boolean {
  if (isRoutineProposal(tool)) return true;
  if (toolOutcome(tool) !== "succeeded") return false;
  return (
    ownCard.has(tool.name) ||
    nativeEffect.has(tool.name) ||
    (tool.name !== "canvas_edit" && nativeContent.has(tool.name) && tool.evidence?.kind === "artifact") ||
    (tool.name === "media_generate" && tool.evidence?.kind === "artifact") ||
    toolPhase(tool.name, tool.args) === "tests"
  );
}

const phases: Record<ToolPhase, string> = {
  preparation: "Preparing tools",
  reading: "Reviewing information",
  browser: "Using the browser",
  commands: "Running commands",
  tests: "Running tests",
  plan: "Updating the plan",
  content: "Working with files",
  delegation: "Coordinating work",
  connector: "Using a connected tool",
  media: "Working with media",
  other: "Using a tool",
};

export function safeActivity(name: string, args: unknown): string {
  return phases[toolPhase(name, args)];
}

const labels: Record<string, string> = {
  find_skills: "Find skills",
  load_skill: "Load skill",
  search_tools: "Find tools",
  update_plan: "Update plan",
  artifact_save: "Save artifact",
  artifact_list: "List artifacts",
  artifact_read: "Read artifact",
  canvas_write: "Write canvas",
  canvas_edit: "Edit canvas",
  canvas_read: "Read canvas",
  start_thread: "Start thread",
  message_bot: "Message bot",
  message_thread: "Message thread",
  subagent: "Run subagent",
  list_threads: "List threads",
  read_thread: "Read thread",
  review_comments: "Read review comments",
  notify: "Send notification",
  suggest_routine: "Suggest routine",
  remove_routine: "Remove routine",
  media_generate: "Request media generation",
  run_tests: "Test command",
  git_create_branch: "Create branch",
  git_commit: "Commit changes",
  git_push: "Push changes",
};
export function toolTitle(name: string, args: unknown): string {
  if (name === "bash") {
    const phase = toolPhase(name, args);
    return phase === "tests"
      ? "Test command"
      : phase === "browser"
        ? "Browser action"
        : phase === "preparation"
          ? "Connector discovery"
          : "Command";
  }
  return labels[name] ?? (name.includes("__") ? "Connected tool" : "Tool call");
}

// Result-led labels use the observed outcome rather than details inferred from arbitrary output.
// A native run_tests invocation without override uses the workbench's detector. An arbitrary command override
// can merely complete; do not call that "tests passed". The known shell runner invocation is conservative.
export function toolHeadline(tool: ToolItem): string {
  const outcome = toolOutcome(tool);
  if (outcome === "running" || outcome === "waiting") return toolTitle(tool.name, tool.args);
  const phase = toolPhase(tool.name, tool.args);
  const testInvocation =
    isKnownTestRun(tool.args) || (tool.name === "run_tests" && !argument(tool.args, "command").trim());
  if (phase === "tests" && testInvocation && outcome === "succeeded") return "Tests passed";
  if (phase === "tests" && outcome === "failed") return "Test run failed";
  const resultNames: Record<string, string> = {
    find_skills: "Skill search",
    load_skill: "Skill load",
    search_tools: "Tool search",
    update_plan: "Plan update",
    artifact_save: "Artifact save",
    artifact_list: "Artifact list",
    artifact_read: "Artifact read",
    canvas_write: "Canvas write",
    canvas_edit: "Canvas edit",
    canvas_read: "Canvas read",
    start_thread: "Thread request",
    message_bot: "Bot request",
    message_thread: "Thread message",
    subagent: "Subagent run",
    list_threads: "Thread list",
    read_thread: "Thread read",
    review_comments: "Review comments",
    notify: "Notification request",
    suggest_routine: "Routine proposal",
    remove_routine: "Routine removal",
    media_generate: "Media request",
    git_create_branch: "Branch request",
    git_commit: "Commit request",
    git_push: "Push request",
    run_tests: "Test run",
  };
  const operation =
    phase === "tests"
      ? "Test run"
      : phase === "browser"
        ? "Browser action"
        : phase === "connector"
          ? "Connected tool"
          : tool.name === "bash"
            ? "Command"
            : (resultNames[tool.name] ?? "Tool call");
  const legacy = legacyAttentionLabel(tool);
  if (legacy) return `${operation} · ${legacy.toLowerCase()}`;
  const state = outcome === "unknown" ? "result unavailable" : outcomeLabel[outcome].toLowerCase();
  return `${operation} ${state}`;
}

export function groupSummary(tools: ToolItem[]): string {
  // Routine bookkeeping remains available but never produces a unique visible row.
  const visible = new Set(tools.filter((t) => t.done).map((t) => toolPhase(t.name, t.args)));
  if (!visible.size || (visible.size === 1 && (visible.has("plan") || visible.has("preparation"))))
    return "Execution details";
  if (visible.size === 1 && visible.has("browser")) return "Browser activity";
  if (visible.size === 1 && visible.has("reading")) return "Read operations";
  return "Execution details";
}

// Defense in depth for a mixed-version remote worker. The current backend redacts at the UI boundary;
// never mutate the actual request or a routine proposal's operational fields here.
const secretKey = (key: string) =>
  /(?:password|passwd|passphrase|token|secret|apikey|privatekey|credential|authorization|auth|cookie)s?$/i.test(
    key.replace(/[^a-z0-9]/gi, ""),
  );

export function safeToolText(text: string): string {
  return text
    .replace(/(\b(?:authorization|proxy-authorization)\s*:\s*)(?:(?:bearer|basic)\s+)?[^\s'"]+/gi, "$1[redacted]")
    .replace(/(\bbearer\s+)[A-Za-z0-9._~+/=-]+/gi, "$1[redacted]")
    .replace(
      /(\b[A-Za-z0-9_-]*(?:password|passwd|passphrase|token|secret|api[-_]?key|private[-_]?key|credential|cookie)[A-Za-z0-9_-]*\s*[=:]\s*)(?:"[^"]*"|'[^']*'|[^\s,;}&]+)/gi,
      "$1[redacted]",
    )
    .replace(/(https?:\/\/)[^\s/@:]+:[^\s/@]+@/gi, "$1[redacted]@");
}

function projectedArgs(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(projectedArgs);
  if (value && typeof value === "object")
    return Object.fromEntries(
      Object.entries(value).map(([key, child]) => [
        safeToolText(key),
        secretKey(key) ? "[redacted]" : projectedArgs(child),
      ]),
    );
  return typeof value === "string" ? safeToolText(value) : value;
}

function safeOutput(text: string): string {
  try {
    const parsed: unknown = JSON.parse(text);
    if (parsed && typeof parsed === "object") return JSON.stringify(projectedArgs(parsed), null, 2);
  } catch {
    // An ordinary command's output is text.
  }
  return safeToolText(text);
}

// No raw command/query/filename in headers or group summaries. Details are rendered once, on demand.
export function toolArgsText(args: unknown): string {
  if (args == null) return "";
  if (typeof args === "string") return safeOutput(args);
  if (typeof args === "object" && !Object.keys(args).length) return "";
  return JSON.stringify(projectedArgs(args), null, 2);
}

const primaryKeys = new Set([
  "path",
  "file",
  "filename",
  "file_path",
  "filepath",
  "target",
  "url",
  "uri",
  "host",
  "folder",
  "directory",
  "project",
  "repo",
  "branch",
  "name",
  "title",
  "query",
  "pattern",
  "skill",
  "bot",
  "thread",
  "model",
]);

// The compact detail shows actual requested inputs, never guessed effects. In an approval every argument (including
// destination, scope and non-primary parameters) is shown, not just the compact subset. Raw details keep the
// complete sanitized request and returned output.
export function toolDetail(tool: ToolItem, approval = false) {
  const projected = projectedArgs(tool.args);
  const safe = object(projected);
  const command = typeof safe.command === "string" ? safe.command : "";
  const fields = Object.entries(safe)
    .filter(([key]) => key !== "command" || !command)
    .filter(([key]) => approval || primaryKeys.has(key))
    .map(([key, value]) => ({
      label: key.replace(/[_-]+/g, " "),
      value: typeof value === "string" ? value : JSON.stringify(value, null, 2),
    }));
  // An old host may send an unusual argument shape. Do not silently omit its actual approval request.
  if (approval && tool.args != null && typeof projected !== "object") {
    fields.push({ label: "input", value: String(projected) });
  } else if (approval && Array.isArray(projected)) {
    fields.push({ label: "input", value: JSON.stringify(projected, null, 2) });
  }
  const raw = safeOutput(tool.output || "");
  // Native tools often echo the exact command in their result. One readable copy in the compact view is enough.
  const first = raw.indexOf("\n");
  const withoutEcho = command && first !== -1 && raw.slice(0, first) === `$ ${command}` ? raw.slice(first + 1) : raw;
  const lines = withoutEcho.split("\n");
  const compact = lines.length > 14 ? [...lines.slice(0, 5), "…", ...lines.slice(-8)].join("\n") : withoutEcho;
  const truncated = compact !== withoutEcho || compact.length > 2400;
  const result = compact.length > 2400 ? `${compact.slice(0, 1200)}\n…\n${compact.slice(-1200)}` : compact;
  return { command, fields, result, truncated, raw };
}

// One expandable execution record per turn. Its position is stable while calls arrive; only actual
// attention and confirmed receipts occupy their own rows. Verbose remains the old explicit ordered diagnostic view.
type Block = { kind: "item"; item: Item } | { kind: "group"; id: number; tools: ToolItem[] };

export function toolLayout(items: Item[], detail: Detail, goal: Item | null): Block[] {
  const last = new Set<number>();
  let reply: Item | null = null;
  for (const it of items) {
    if (startsTurn(it)) {
      if (reply) last.add(reply.id);
      reply = null;
    } else if (it.kind === "assistant" && (it.text.trim() || it.streaming)) reply = it;
  }
  if (reply) last.add(reply.id);
  const out: Block[] = [];
  let group: Extract<Block, { kind: "group" }> | null = null;
  const lastArtifact = new Map<string, number>();
  const repeatedArtifact = new Set<number>();
  for (const it of items) {
    if (startsTurn(it)) lastArtifact.clear();
    if (it.kind === "tool" && it.evidence?.kind === "artifact" && isReceipt(it)) {
      // The most recent receipt for the same object replaces redundant prior saves. We keep all actual calls in logs.
      const previous = lastArtifact.get(it.evidence.id);
      if (previous !== undefined) repeatedArtifact.add(previous);
      lastArtifact.set(it.evidence.id, it.id);
    }
  }
  const reports = new Set(items.filter((it): it is ReportItem => it.kind === "report").map((it) => it.thread));
  for (const it of items) {
    if (startsTurn(it)) group = null;
    if (it === goal) continue;
    if (it.kind === "tool") {
      if (detail === "verbose") {
        out.push({ kind: "item", item: it });
        continue;
      }
      // Every actual call remains accessible in the execution record, including plan updates and skill discovery.
      if (!group) {
        group = { kind: "group", id: it.id, tools: [] };
        out.push(group);
      }
      group.tools.push(it);
      const hasReport = it.evidence?.kind === "thread" && reports.has(it.evidence.id);
      if (attention(it) || (isReceipt(it) && !hasReport && !repeatedArtifact.has(it.id)))
        out.push({ kind: "item", item: it });
      continue;
    }
    if (detail === "focused") {
      if (RANK[it.level] > RANK.normal) continue;
      if (
        !(
          it.kind === "user" ||
          it.kind === "from_parent" ||
          it.kind === "report" ||
          it.kind === "error" ||
          last.has(it.id)
        )
      )
        continue;
    } else if (RANK[detail] < RANK[it.level]) continue;
    out.push({ kind: "item", item: it });
  }
  return out;
}
