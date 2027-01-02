// The shapes the backend (crates/leeway-app) sends. Only what the window reads is typed; the rest passes through.

export type Detail = "focused" | "normal" | "thinking" | "verbose";
export type Width = "narrow" | "medium" | "wide";
export type Theme = "system" | "light" | "dark";
export type Leading = "compact" | "normal" | "relaxed";

export type Motion = "system" | "on" | "off";

export type GlassBackgroundMode = "gradient" | "solid" | "image";
export interface GlassSchemePrefs {
  mode: GlassBackgroundMode;
  gradient: string;
  color: string;
  image: string | null; // Bounded, locally re-encoded JPEG data, not a path or network URL.
  transparency: number;
}

export interface Appearance {
  theme: Theme;
  style: "classic" | "glass";
  classic_background: string;
  glass_background: string;
  glass_transparency: number;
  /** Independent selections; the earlier shared values above are retained as migration defaults. */
  glass_light: GlassSchemePrefs;
  glass_dark: GlassSchemePrefs;
  reduce_transparency: boolean;
  /** The colors while the window is light, and while it is dark (index.css's palettes). */
  light_theme: string;
  dark_theme: string;
  /** Main buttons, switches, ticks and links: `mono` or a color (index.css's accents). */
  accent: string;
  /** The interface font; independent of the transcript, code and terminal. */
  ui_font: string;
  chat_font: string;
  chat_size: number;
  code_font: string;
  code_size: number;
  code_light: string;
  code_dark: string;
  line_spacing: Leading;
  /** `system` follows the computer's reduce-motion setting; `on` always reduces motion, `off` always animates. */
  reduce_motion: Motion;
  high_contrast: boolean;
  /** Lines a terminal keeps to scroll back through. */
  terminal_scrollback: number;
  /** The terminal's character set, a WHATWG encoding name such as "utf-8". */
  terminal_charset: string;
  /** `system` (the computer's own terminal font), `code` (the code font), a monospace font id or an installed font. */
  terminal_font: string;
  terminal_size: number;
}

// How the chat shows a session (Settings > Session); the window keeps it (store/ui.ts).
export interface ViewPrefs {
  transcript: Detail;
  width: Width;
}

export interface SessionPrefs {
  suggestions: boolean;
  titles: boolean;
  archive_after_days: number;
  start_at_login?: boolean;
  worktrees?: string | null;
}

// Spend limits (Settings › Session): what counts is the backend's spend book, which every session reads.
export interface SpendLimits {
  enabled: boolean;
  session_usd?: number | null;
  warn_percent: number;
  // The most context a session may grow to, in tokens; null: the model's window.
  context_tokens?: number | null;
}

// Where the open session stands: what it has spent, against its limit.
export interface SpendReport {
  enabled: boolean;
  session_usd: number;
  session_cap?: number | null;
  warn_percent: number;
  warning: boolean;
  reached: boolean;
  reported_usd: number;
  reported_calls: number;
  unpriced_calls: number;
  parts: Record<string, number>;
  input_tokens: number;
  cached_tokens: number;
  cache_write_tokens: number;
  output_tokens: number;
  models?: ModelSpend[]; // the same tokens and cost by model, the one that ran most first
}

export interface ModelSpend {
  model: string;
  calls: number;
  input_tokens: number;
  cached_tokens: number;
  cache_write_tokens: number;
  output_tokens: number;
  cost_usd: number;
  parts?: Record<string, number>;
}

// The sandbox commands run in (Settings > Sandbox), as config.json's `sandbox` keeps it.
export interface SandboxFiles {
  deny_read: string[];
  write: string[];
  deny_write: string[];
}

export interface SandboxPolicy {
  enabled: boolean;
  preset: "workspace" | "read-only" | "custom";
  filesystem: SandboxFiles;
  network: { mode: "off" | "allowlist" | "all"; allow?: string[] };
  escape: "ask" | "never";
  if_unavailable: "ask" | "refuse";
}

export interface SandboxInfo {
  status: { available: boolean; backend: string; label: string; fix?: string | null };
  // config.json has a `sandbox` setting.
  set: boolean;
  workspace: SandboxFiles;
  read_only: SandboxFiles;
  // The sites an allowlist starts with.
  sites?: string[];
}

// Settings > Session > Artifacts: what new sessions keep of the files the agent makes.
export interface ArtifactPrefs {
  auto: boolean; // pick up media files a tool call made
  copy_max_mb: number; // files up to this size are copied into the session; bigger ones stay where they are
  images: boolean; // artifact_read shows images to the model
}

export interface Settings {
  provider?: string | null;
  model?: string | null;
  api_base?: string | null;
  api_key_env?: string | null;
  reasoning_effort?: string | null;
  max_cost_usd?: number | null;
  spend?: SpendLimits;
  plugins?: string[];
  approve_tools?: boolean;
  permissions?: string | null;
  last_workdir?: string | null;
  session?: Partial<SessionPrefs>;
  sandbox?: SandboxPolicy | null;
  artifacts?: ArtifactPrefs | null;
  logs?: LogPrefs;
  notifications?: NotifyPrefs;
  voice?: VoicePrefs;
  [k: string]: unknown;
}

// The island's looks and places (Settings > Voice).
export type PanelStyle = "notch" | "rounded" | "dot";
export type PanelPlace = "top-centre" | "top-right" | "bottom-centre";

export interface VoicePrefs {
  model?: string; // the speech-to-speech model voice mode uses, as "provider/model"; "" until one is picked
  voice?: string; // the voice it speaks in; "" for the model's default
  talk_shortcut?: string; // the keys that start talking to the primary bot from anywhere; "" for none
  panel_style?: PanelStyle; // how the island looks
  panel_place?: PanelPlace; // where the island opens on the screen under the pointer
}

// A speech-to-speech model of a provider the person added.
export interface SpeechModel {
  value: string; // "provider/model"
  provider: string;
  provider_label: string; // "OpenAI", "Google Gemini API"
  model: string;
  label: string;
  kind: "open_ai" | "gemini";
}

// What voice_status reports: the speech-to-speech models there are, the default one and its voices.
export interface VoiceStatus {
  listen: boolean; // this build has the microphone (the desktop app)
  models: SpeechModel[];
  model: string | null; // the one picked in Settings > Voice, else the first there is
  voice: string | null;
  voices: string[];
}

// How voice mode is going (voice_poll).
export interface VoiceTranscriptLine {
  speaker: "user" | "bot";
  text: string;
}

export interface VoiceLive {
  active: boolean;
  bot?: string;
  session?: string;
  model?: string;
  connecting?: boolean;
  hearing?: string; // the person's words in the turn so far
  saying?: string; // the reply's words so far
  transcript?: VoiceTranscriptLine[]; // bounded recent settled speech; the chat keeps the full record
  level?: number; // how loud the microphone is, 0 to 1
  speaking?: boolean;
  ended?: boolean;
  error?: string | null;
}

// Settings > Notifications: each bot is On or Off.
export type BotNotify = "all" | "off";
export interface NotifyPrefs {
  bots: Record<string, BotNotify>; // by bot id; a bot not here is "all"
}

// What a bot told the person with its notify tool (the rail's bell).
export interface NotificationItem {
  id: string;
  at: number;
  bot: string;
  bot_name: string;
  session: string; // the chat, task or routine run it came from
  title: string;
  body?: string;
  priority: "urgent" | "normal" | "low";
  state: "pending" | "shown" | "listed";
  read: boolean;
}

// A system notification due now: one independent item.
export interface NotificationOut {
  title: string;
  body: string;
  session: string;
  ids: string[];
}

// Settings > Session > Logs and telemetry: how many days of app log files are kept, and whether sessions keep traces.
export interface LogPrefs {
  keep_days: number;
  traces: boolean;
}

// Where a Markdown file's preview shows (Settings > Workbenches): beside its editor or in a tab of its own. The window
// keeps it (store/ui.ts).
// What Enter does in the message box while the agent is working: put the message in the queue, sent when the turn
// ends, or send it into the running turn at once.
export interface ChatPrefs {
  enter: "queue" | "steer";
}

export interface PanelPrefs {
  open_canvas: boolean; // open the side panel on a canvas the agent writes
}

export interface ProviderInfo {
  name: string;
  label?: string;
  key_env?: string;
  default_model?: string;
  auth?: "key" | "optional-key" | "account" | "cloud" | string;
  key?: string;
  api_base?: string | null;
  // Where its model list is asked for, when the person set an address of its own.
  models_url?: string | null;
  key_command?: string | null;
  lists_models?: boolean;
  custom?: boolean;
  // Makes media only (ElevenLabs, fal...): no chat models.
  media_only?: boolean;
  note?: string | null;
  // The API it speaks: "openai-chat", "openai-responses", "anthropic"..., a built-in's own name.
  kind?: string;
  // Has settings of its own in config.json (added or changed in Settings > Providers).
  added?: boolean;
  // Shown in Settings > Providers' list.
  listed?: boolean;
  // Leeway asks its API for its models; off when the person enters them.
  discover?: boolean;
  // Extra HTTP headers sent with every request; "$NAME" values are read from a saved key or the environment.
  headers?: Record<string, string>;
  // The models the message box's picker offers, when the person chose them.
  picker?: string[] | null;
  // The models its config.json entry lists.
  own_models?: OwnModel[];
  // How many models its API listed last time it was asked.
  model_count?: number | null;
  // What its models make ("Chat", "Speech to text", "Images"...) and "Local" or "Hosted", to filter the list by.
  tags?: string[];
}

export interface OwnModel {
  id: string;
  name?: string | null;
  context_window?: number | null;
  // US dollars per million tokens.
  input?: number | null;
  output?: number | null;
  // What a model that makes media takes in and makes; none for a chat model.
  takes?: string[] | null;
  makes?: string | null;
  price?: UnitPrice | null;
}

// A media model's price in US dollars for each `per` (image, second, minute, 1K characters, run...).
export interface UnitPrice {
  usd: number;
  per: string;
}

// A model in a provider's list (Settings > Providers). Unknown details are missing.
export interface ModelDetail {
  id: string;
  name?: string;
  description?: string;
  context_window?: number;
  max_output_tokens?: number;
  reasoning?: boolean;
  /** The reasoning effort levels it takes, weakest first; empty when it takes none. */
  efforts?: string[];
  default_effort?: string;
  tools?: boolean;
  vision?: boolean;
  created?: number;
  sources?: string[];
  // What a model that makes media takes in ("text", "image", "audio", "video") and makes ("image", "video",
  // "speech", "sound", "music", or "text" from sound or video). A chat model has neither.
  input?: string[];
  output?: string;
  price?: UnitPrice;
  price_per_million?: {
    input: number;
    output: number;
    cached_input?: number;
    cache_write?: number;
    long?: { above_tokens: number; input: number; output: number };
  };
}

// A provider's models, chat and media alike.
export interface ModelList {
  provider: string;
  models: ModelDetail[];
  fetched_at?: number | null;
  error?: string | null;
}

/** How an open session's connection to an MCP server is doing. */
export interface McpHealth {
  server: string;
  state: "connected" | "reconnecting" | "disconnected";
  /** The try under way while reconnecting. */
  attempt: number;
  error?: string | null;
  since: number;
}

export interface McpInfo {
  name: string;
  signs_in?: boolean;
  signed_in?: boolean;
  signing_in?: boolean;
  /** None when no open session uses the server. */
  connection?: McpHealth | null;
}

export interface ChatgptAccount {
  signed_in?: boolean;
  signing_in?: boolean;
  label?: string;
}

export interface AppInfo {
  version: string;
  home: string;
  settings: Settings;
  // Backend evidence, independent of the window’s own preferences. Absent on an older backend.
  settings_configured?: boolean;
  effective: { provider: string; model?: string };
  providers: ProviderInfo[];
  plugins: { name: string; description: string }[];
  keys: Record<string, string>;
  // Where saved keys and sign-ins are kept: their key in the keychain, a passphrase or a file.
  secrets?: SecretsStatus;
  chatgpt?: ChatgptAccount;
  mcp?: McpInfo[];
  sandbox?: SandboxInfo;
  // The window's own choices an older version kept in desktop.json, for the window to take into its storage once.
  legacy_ui?: {
    appearance?: Partial<Appearance>;
    transcript?: string;
    width?: string;
    panels?: Partial<PanelPrefs>;
  } | null;
}

export interface Folder {
  kind: "local" | "ssh" | string;
  path: string;
  host?: string;
}

// Settings shared structurally by workspace-bearing records, not an ownership identity.
export interface WorkspaceFields {
  id: string;
  name: string;
  description?: string;
  workdir: Folder;
  sources: Folder[];
  pinned: boolean;
  archived: boolean;
  workbench?: string | null;
  model?: string | null;
  mcp_servers?: Record<string, McpEntry>;
  plugins?: string[];
  network?: SandboxNetwork | null;
  media?: Record<string, { provider: string; model: string }>;
  generation?: boolean;
  created?: number;
  updated?: number;
}

export interface WorkspaceRow extends WorkspaceFields {
  chats: number;
  archived_chats: number;
  last_active: number;
  offline?: boolean;
}

// Legacy projects and Bot-owned workspaces remain separate from new human Spaces.
export interface Project extends WorkspaceRow {
  kind?: "bot";
  section?: string | null;
}

export interface SpaceSkillRef {
  name: string;
  origin: string;
  path: string;
}
export type Space = WorkspaceFields & { skills?: SpaceSkillRef[]; resource_version?: number };

export interface SpaceRow extends Space, WorkspaceRow {
  primary_session_id?: string | null;
}

// Explicit route ownership; never infer it from an ID or folder.
export type WorkspaceScope = { space: string; project?: never } | { project: string; space?: never };

// A bot's picture: its first letter on one of the tones, or an image (a data URL).
export type BotPictureValue =
  { kind: "letter"; tone: number } | { kind: "icon"; name: string } | { kind: "image"; data: string };

export interface Bot extends Project {
  kind: "bot";
  picture: BotPictureValue;
  permissions: "allow_safe" | "always_allow"; // its one permission setting, for its chat, threads and routines
  paused: boolean; // its routines don't run
  primary?: boolean; // the one the person talks to for all the bots
  purpose: string; // what it is for
  chat?: string | null; // its one chat's session id, once made
  dismissed: string[]; // the suggested routines dismissed in its chat, by key (routineKey)
  voice_model?: string | null; // its own voice model, "provider/model"; null: the one in Settings > Voice
}

// A sandbox network: off, only the sites listed ("!site" keeps one out), or on.
export interface SandboxNetwork {
  mode: "off" | "allowlist" | "all";
  allow: string[];
}

// The project page's view of a project's network.
export interface ProjectNetwork {
  sandbox: boolean; // the sandbox is on in Settings
  app: SandboxNetwork; // Settings' network, with its preset applied
  project: SandboxNetwork | null; // the project's own; null: Settings'
  limit: { sites?: string[]; error?: string } | null; // what its workbench keeps commands to, if anything
  effective: SandboxNetwork; // what that comes to
}

// An MCP server as config.json's `mcp_servers` holds it.
export interface McpEntry {
  command?: string;
  args?: string[];
  env?: Record<string, string>;
  url?: string;
  enabled?: boolean;
}

// A named group of projects in the sidebar.
export interface Section {
  id: string;
  name: string;
  created: number;
}

export interface Deleted {
  deleted: string[];
  failed: [string, string][];
}

export interface SessionRow {
  id: string;
  title?: string | null;
  cwd: string;
  updated: number;
  turns: number;
  cost?: number | null;
  status: string;
  space?: string | null;
  project?: string | null;
  pinned?: boolean;
  archived?: boolean;
  running?: boolean; // a turn is running in it now, wherever it runs
  unseen?: boolean; // a turn ended since it was last opened here
  /** The schedule that started it, for a scheduled run. */
  schedule?: string | null;
  /** The session it was forked from, for a fork: the sidebar lists it under that one. */
  forked_from?: string | null;
  threads?: number; // how many threads it started
  waiting?: boolean; // a tool call of it or of one of its threads waits for the person
}

// ---- scheduled sessions (Backend::schedules) ------------------------------------------------------------------------

export type Recurrence =
  | { every: "interval"; minutes: number; from?: number }
  | { every: "hourly"; minute: number }
  | { every: "daily"; times: string[] }
  | { every: "weekly"; days: string[]; times: string[] }
  | { every: "monthly"; days: number[]; times: string[] };

export interface SchedulePermissions {
  /** Auto-approve (a destructive tool call waits for you) or Approve all. */
  mode: "auto" | "bypass";
}

/** A tool call a run is waiting on you to allow or decline. */
export interface ScheduleWaiting {
  tool: string;
  /** The call in a few words: its description or command. */
  what: string;
  /** Why the Auto-approve check asks. */
  reason?: string | null;
  since: number;
}

export interface ScheduleRun {
  id: string;
  session?: string | null;
  due: number;
  started: number;
  finished?: number | null;
  /** running, done, failed, stopped, missed or skipped. */
  status: string;
  /** While running: the tool call it is waiting on you for. */
  waiting?: ScheduleWaiting | null;
  /** schedule or manual. */
  trigger: string;
  summary?: string | null;
  cost?: number | null;
  count?: number;
  runner?: string | null;
  stop?: boolean;
}

export interface Schedule {
  id: string;
  name: string;
  description: string;
  instructions: string;
  /** Its project; without one its runs start in your home folder. */
  space?: string | null;
  project?: string | null;
  /** A routine: the bot it belongs to (also its project). Its runs are threads of the bot's chat. */
  bot?: string | null;
  model?: string | null;
  when: Recurrence;
  permissions: SchedulePermissions;
  paused: boolean;
  /** When it stops running (Unix seconds); none runs until it's deleted. */
  ends_at?: number | null;
  /** Its end has passed, or no run of its cadence is left before it. */
  ended?: boolean;
  created: number;
  updated: number;
  next_run?: number | null;
  runs: ScheduleRun[];
  /** The recurrence in words, like "weekdays at 09:00" (the window words it itself: describeWhen). */
  describe: string;
  /** The permission mode in words. */
  allows: string;
}

/** Read-only scheduler projection, not an actual run or a predicted duration. */
export interface UpcomingOccurrence {
  schedule: string;
  due: number;
}

export interface UpcomingDay {
  date: string; // YYYY-MM-DD on the scheduler computer's clock
  occurrences: UpcomingOccurrence[];
  truncated: boolean;
}

export interface UpcomingWeek {
  offset: number;
  today: string;
  timezone: string;
  days: UpcomingDay[];
}

export interface ScheduleRunner {
  id: string;
  kind: "app" | "serve" | "daemon" | "cli";
  pid: number;
  started: number;
  beat: number;
}

export interface ModelChoice {
  value: string;
  provider: string;
  model: string;
  // The model's display name, where the provider or the person gave one.
  name?: string;
  /** Current selection, no longer offered by the configured picker. */
  unlisted?: boolean;
}

export type ToolEvidence =
  { kind: "thread" | "artifact"; id: string } | { kind: "tests"; exit_code: number } | { kind: "routine_proposal" };
export type ToolOutcome = "succeeded" | "failed" | "blocked" | "declined" | "cancelled" | "not_run" | "unknown";

export interface HistoryEntry {
  kind: "user" | "from_parent" | "report" | "assistant" | "thinking" | "note" | "status" | "tool";
  text?: string;
  // from_parent in a thread another bot asked for: that bot's name.
  from?: string;
  // A thread's report: the thread's id, state and title.
  thread?: string;
  state?: string;
  title?: string;
  verbose?: boolean;
  name?: string;
  args?: unknown;
  output?: string;
  outcome?: ToolOutcome;
  evidence?: ToolEvidence;
  call_id?: string;
  duration_s?: number | null;
}

// A file kept in a session's artifacts folder: an image, a video, a recording, a PDF, a page or any other file.
export type ArtifactKind = "image" | "video" | "audio" | "pdf" | "html" | "file" | "canvas";

export interface Artifact {
  id: string;
  kind: ArtifactKind;
  title: string;
  file?: string; // the copy; missing when the file was too big to copy and `source` is the file
  source: string;
  mime: string;
  size: number;
  width?: number;
  height?: number;
  made_by: { session: string; thread_of?: string | null };
  turn: number;
  how: "auto" | "saved" | "you";
  created: number; // seconds since 1970
  hash: string; // changes with every edit of a canvas, whose id stays
  updated?: number; // when a canvas last changed
  made_with?: { provider: string; model: string; prompt: string }; // a media job's file
}

// Something a chat asked a media service to make (Studio's media jobs): a video takes minutes, so it shows with the
// chat's artifacts while it is made.
export interface MediaJob {
  id: string;
  kind: string; // text_to_video and so on
  provider: string;
  model: string;
  prompt: string;
  name: string;
  status: "running" | "done" | "failed" | "stopped";
  files: string[];
  error?: string;
  started: number; // seconds since 1970, by the clock of the computer it runs on
  finished?: number;
}

// An artifact of one of a project's chats or threads (the backend's `artifacts project`).
export interface ProjectArtifact extends Artifact {
  chat: string; // the title of the chat that made it
  gone: boolean; // the file is no longer where it was
}

export interface Opened {
  worker: number;
  session_id?: string | null;
  workdir: string;
  space?: string | null;
  project?: string | null;
  title?: string | null;
  pinned?: boolean;
  archived?: boolean;
  view?: Detail | null;
  provider: string;
  model: string;
  models?: ModelChoice[];
  history?: HistoryEntry[];
  workbenches?: string[];
  permission?: string;
  permission_own?: boolean;
  forked_from?: ForkParent | null;
  thread_of?: ForkParent | null; // the session that started it, for a thread
  busy?: boolean; // a turn is running: it was still at work in the background
  asking?: {
    approval_id?: string | null;
    call_id?: string | null;
    tool: string;
    args: unknown;
    reason?: string | null;
  } | null; // the tool call waiting for approval
  doing?: Doing | null; // what the running turn is doing now
  plan?: Plan | null; // the steps the model keeps with update_plan, when it keeps them
  branch?: string | null; // the branch of its own git worktree, when it works in one
}

// The plan a session keeps with its update_plan tool (leeway_core::plan).
export type PlanStatus = "pending" | "in_progress" | "done";
export interface PlanStep {
  text: string;
  status: PlanStatus;
}
export interface Plan {
  steps: PlanStep[];
  updated: number;
}
// How far a thread's plan is: "3 of 5", and the step it is on.
// What a running turn is doing now: the tool it runs, with its arguments shortened, or no tool while it waits for
// the model (see lib/activity.ts).
export interface Doing {
  response_turn?: number | null;
  call_id?: string | null;
  tool?: string | null;
  args?: unknown;
}

export interface PlanProgress {
  done: number;
  total: number;
  now?: string | null;
}

// A thread a session started (Backend::session_threads).
export type ThreadState = "starting" | "working" | "waiting" | "done" | "stopped" | "failed";
export interface TaskEvidence {
  kind: "reply" | "tool_output";
  reference: string;
}
export type TaskOutcome =
  | { kind: "verified"; summary: string; evidence: TaskEvidence[] }
  | { kind: "review"; reason: string; requires_action: boolean }
  | { kind: "input" | "blocked"; reason: string };
export interface TaskOutcomeReceipt {
  task_id: string;
  attempt_id: string;
  at: number;
  run_id?: string | null;
  outcome: TaskOutcome;
  accepted_at?: number | null;
  replied_at?: number | null;
  completion_error?: string | null; // completion hook veto for this attempt
}
export interface ThreadInfo {
  id: string;
  title: string;
  state: ThreadState;
  started: number;
  updated: number;
  last?: string | null; // the start of its last report
  unread: number;
  waiting?: { tool: string; what: string; reason?: string | null; since: number } | null;
  doing?: Doing | null; // what it is doing now, while it runs
  cost?: number | null;
  plan?: PlanProgress | null;
  complete?: boolean; // authoritative resolution of the current attempt (manual or verified)
  attempt_id?: string | null; // current lifecycle-instrumented attempt, even before a receipt is persisted
  lifecycle_known?: boolean; // true also when a lifecycle ledger is unavailable, corrupt, or reopened
  outcome?: TaskOutcomeReceipt | null; // absent for legacy or not-yet-verified threads
}
export interface SessionThreads {
  parent?: ForkParent | null;
  threads: ThreadInfo[];
}

// Something waiting on the person (Backend::waiting_on_you): a tool call to allow in any session, thread or scheduled
// run, a thread's question, a finished thread not opened yet, or a schedule whose latest run failed.
export interface WaitingItem {
  kind: "approval" | "question" | "review" | "failed";
  session: string; // empty for a failed run that never started one
  title?: string | null;
  thread_of?: ForkParent | null;
  schedule?: string | null; // the schedule's name, for a scheduled run
  schedule_id?: string | null;
  tool: string; // for an approval
  what: string; // the call, the question, the start of the reply or why the run failed
  reason?: string | null;
  since: number;
}

// The session a fork was made from, as its header names it.
export interface ForkParent {
  id: string;
  title?: string | null;
  exists: boolean; // false once that session was deleted
}

// A row of the message box's slash menu: Leeway's own command, or a skill or plugin command.
export interface SlashCommand {
  name: string;
  description: string;
  kind: "command" | "builtin" | "yours" | "workbench" | "plugin" | "project" | "other";
  from?: string;
}

// A row of the message box's @ menu.
export interface Mention {
  root: number;
  path: string;
  kind: "file" | "dir";
  insert: string;
}

export interface Bookmark {
  space?: string | null;
  id: string;
  session_id: string;
  reply_key: string;
  turn: number;
  text: string;
  message?: string;
  title?: string | null;
  project?: string | null;
  created: number;
  exists: boolean;
  // A chat on an SSH host that isn't connected: the host.
  waiting_for?: string | null;
}

export interface HookStats {
  found: boolean;
  recorded?: number;
  rows: { hook: string; event: string; runs: number; total_ms: number; max_ms: number; blocked: number }[];
  runs?: HookRun[];
}

// One hook command's run (leeway_core::hooks::HandlerRun).
export interface HookRun {
  event: string;
  subject?: string;
  source: string;
  matcher?: string;
  command: string;
  exit_code: number | null;
  duration_ms: number;
  outcome: "ok" | "blocked" | "failed" | "timeout" | "cancelled";
  background?: boolean;
  decision?: Record<string, unknown>;
  stderr?: string;
}

// ---- activity (leeway_core::activity) ------------------------------------------------------------------------------

export interface Piece {
  name: string;
  detail?: string;
  tokens: number;
}

export interface InstructionFile {
  path: string;
  kind: "user" | "project" | string;
  tokens: number;
  text: string;
}

export interface MemoryChange {
  path: string;
  action: "created" | "updated" | "deleted" | string;
  turn: number;
  tokens?: number | null;
}

export interface MemoryFile {
  path: string;
  bytes: number;
  tokens: number;
  text?: string;
}

export interface Activity {
  session_id?: string | null;
  note?: string | null;
  workdir: string;
  source_dirs: string[];
  session?: {
    id?: string | null;
    project?: { id: string; name?: string } | null;
    created?: number | null;
    forked_from?: string | null;
    dir?: string | null;
  };
  instructions: InstructionFile[];
  memory: {
    enabled: boolean;
    dir?: string | null;
    index?: { tokens: number } | null;
    changes: MemoryChange[];
    files?: MemoryFile[];
  };
  context: {
    used: number;
    window?: number | null;
    free?: number;
    autocompact_buffer?: number;
    compaction?: boolean;
    last_request?: number | null;
    categories: { key: string; label: string; tokens: number }[];
    mcp_tools: Piece[];
    memory_files: Piece[];
    skills: Piece[];
    system_tools: Piece[];
    custom_agents: Piece[];
  };
}

// ---- workbenches ---------------------------------------------------------------------------------------------------

export interface PanelInfo {
  id: string;
  title: string;
  view: "list" | "markdown" | "structure" | string;
  poll_s?: number;
}

export interface WorkbenchInfo {
  name: string;
  title: string;
  summary?: string;
  starters?: string[];
  panels: PanelInfo[];
  layout?: "tabs" | "stack" | string; // how the workbench panel lays its panels out
  requires?: { program: string; found: boolean }[];
}

export interface CatalogRow {
  name: string;
  title?: string;
  version?: string;
  installed: boolean;
  update?: boolean;
  bundled?: boolean;
  summary?: string;
  description?: string;
  tools?: string[];
  skills?: string[];
  panels?: { title: string }[];
  mcp_servers?: string[];
  choices?: { key: string; label: string }[];
  requires?: { program: string; found: boolean }[];
  network?: string[];
}

export interface Catalog {
  dir: string;
  workbenches: CatalogRow[];
  errors?: string[];
}

// ---- events (leeway://event) ---------------------------------------------------------------------------------------

// A terminal the backend runs (see crates/leeway-app/src/terminals.rs).
export interface TerminalInfo {
  space?: string | null;
  id: number;
  title: string;
  folder: string;
  host: string;
  remote: boolean;
  project?: string;
  cols: number;
  rows: number;
  exited?: number;
}

export type TerminalEvent =
  | { kind: "terminal_output"; terminal: number; data: string; end: number }
  | { kind: "terminal_exit"; terminal: number; code: number }
  | { kind: "terminals_reload" };

export type BackendEvent =
  | TerminalEvent
  | { kind: "account"; account: ChatgptAccount & { label: string }; error?: string }
  | { kind: "mcp_account"; server: string; error?: string }
  | ({ kind: "mcp_health" } & McpHealth)
  | { kind: "schedules"; schedule?: string; session?: string; status?: string }
  | { kind: "hosts"; hosts: import("@/store/hosts").HostStatus[] }
  | { kind: "reload_session" }
  | { kind: "session_models_changed" }
  | { kind: "threads" }
  | ({ worker: number } & (
      | { kind: "model_call"; turn: number | string }
      | { kind: "delta"; text: string; reasoning?: boolean }
      | { kind: "assistant"; text: string }
      | { kind: "sent"; text: string; from?: string }
      | { kind: "tool_start"; name: string; args: unknown; call_id?: string }
      | {
          kind: "tool_end";
          name: string;
          ok: boolean;
          output: string;
          outcome?: ToolOutcome;
          evidence?: ToolEvidence;
          call_id?: string;
          duration_s?: number | null;
        }
      | {
          kind: "approval";
          approval_id?: string | null;
          call_id?: string | null;
          tool: string;
          args: unknown;
          reason?: string | null;
        }
      | { kind: "approval_done"; call_id?: string | null; approval_id?: string | null }
      | { kind: "permission"; mode: string; own: boolean }
      | { kind: "report"; reports: HistoryEntry[] }
      | { kind: "plan"; plan: Plan | null }
      | { kind: "artifacts"; added: Artifact[] }
      | { kind: "note"; text: string; verbose?: boolean }
      | { kind: "hook"; event: string; runs: HookRun[]; messages: string[] }
      | { kind: "hook_status"; text: string | null }
      | { kind: "retry"; attempt: number; wait_s: number; reason: string }
      | { kind: "transcript_edit"; before: number; after: number }
      | { kind: "meter"; line: string }
      | { kind: "spend"; spend: SpendReport }
      | { kind: "session"; id: string; title?: string; branch?: string | null }
      | { kind: "worktree"; workdir: string; branch: string }
      | { kind: "title"; id: string; title: string }
      | { kind: "history"; entries: HistoryEntry[] }
      | { kind: "activity"; activity: Activity }
      | { kind: "model"; provider: string; model: string }
      | { kind: "idle" }
      | { kind: "suggestion"; text: string }
      | { kind: "turn_end"; ok: boolean; status: string; summary?: string }
      | { kind: "error"; message: string }
    ));

export interface SecretsStatus {
  mode: "keychain" | "passphrase" | "file" | "environment" | null;
  keychain: boolean;
  keychain_name: string;
  plain: string[];
  problem: string | null;
}
