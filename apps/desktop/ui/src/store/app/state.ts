// The window's state: what each part of the app reads, the items of a transcript, and the store itself.

import { create } from "zustand";
import type { Perm } from "@/lib/permissions";
import { load, objectOf, type Kept } from "@/lib/persisted";
import type {
  Activity,
  AppInfo,
  Bookmark,
  Bot,
  Detail,
  ModelChoice,
  ForkParent,
  Plan,
  Project,
  SpaceRow,
  Section,
  SessionRow,
  SpendReport,
  ToolOutcome,
  ToolEvidence,
} from "../../lib/types";

// ---- the transcript ------------------------------------------------------------------------------------------------
// Everything the session produces is kept as an item; the transcript view (Focused, Normal, Thinking, Verbose) only decides
// which items are drawn and how tool calls are grouped, so switching views re-lays the chat without asking again.

export interface TextItem {
  id: number;
  // from_parent: a message from the session that started this one, when it is a thread
  kind: "user" | "from_parent" | "assistant" | "note" | "status" | "error";
  text: string;
  // from_parent in a thread another bot asked for: that bot's name.
  from?: string;
  level: Detail;
  streaming?: boolean;
}
export interface ReasoningItem {
  id: number;
  kind: "reasoning";
  text: string;
  level: "thinking";
  live: boolean;
}
export interface ToolItem {
  id: number;
  kind: "tool";
  level: "normal";
  name: string;
  args: unknown;
  output?: string;
  outcome?: ToolOutcome;
  evidence?: ToolEvidence;
  callId?: string;
  approvalId?: string;
  duration?: number;
  ok: boolean;
  done: boolean;
  waiting: boolean;
  approvalPending?: boolean;
  // Why the Auto mode's check asks about this call (none when the session asks about every call).
  reason?: string | null;
  declined?: boolean;
}
// A thread's report, as the session that started the thread got it. `first` marks the first of the reports that came in
// one message (they count as one message).
export interface ReportItem {
  id: number;
  kind: "report";
  level: "normal";
  thread: string;
  state: string;
  title: string;
  text: string;
  first: boolean;
}
export type Item = TextItem | ReasoningItem | ToolItem | ReportItem;

// A bot's tasks as its chat's Tasks tab shows them: all of them by where they stand, the routines it suggested, and its
// routines.
export type BotView = "all" | "suggested" | "scheduled";

export type Page =
  | { kind: "chats" }
  | { kind: "all" }
  | { kind: "project"; id: string }
  | { kind: "space"; id: string }
  | { kind: "bots" }
  | { kind: "bot"; id: string; tab?: "Settings" }
  | { kind: "bookmarks" }
  | { kind: "review" }
  | { kind: "scheduled" }
  | { kind: "schedule"; id: string };
// The panel on the right of a session: the side panel (files, terminals and the views of its workbench). The session's
// activity (its folders, instructions, memory and context) is a drawer over the chat instead (`activityOpen`).
export type RightPanel = "workbench";
// Before values had versions this was plain text, "workbench" or "closed".
export const RIGHT: Kept<RightPanel | null> = {
  key: "leeway-right-panel",
  fallback: null,
  read: (raw) => (raw === "workbench" ? "workbench" : null),
};

// Whether the side panel fills the window, hiding the chat (its bar's maximise button). Kept between runs; "1" or "0"
// before values had versions.
export const MAXIMIZED: Kept<boolean> = {
  key: "leeway-panel-maximized",
  fallback: false,
  read: (raw) => raw === true || raw === 1 || raw === "1",
};

// Which sidebar groups are folded.
export const COLLAPSED: Kept<Record<string, boolean>> = { key: "leeway-collapsed", fallback: {}, read: objectOf({}) };

// `wb:NAME` is an installed workbench's own section (its MCP servers' sign-in or API key).
export type SettingsPane =
  | "model"
  | "session"
  | "notifications"
  | "appearance"
  | "providers"
  | "plugins"
  | "skills"
  | "workbenches"
  | "sandbox"
  | "hosts"
  | "voice"
  | "web"
  | `wb:${string}`;

interface Confirm {
  title: string;
  text: string;
  ok: string;
  // The OK button is red unless the step is a plain one, like switching the primary bot.
  plain?: boolean;
  // The other button's label; "Cancel" when left out.
  cancel?: string;
  resolve: (yes: boolean) => void;
}

export interface AppState {
  info: AppInfo | null;
  // the open session
  worker: number; // id of the open session's thread; events from older ones are ignored
  sessionId: string | null;
  projectId: string | null;
  spaceId: string | null;
  workdir: string | null;
  title: string | null;
  parent: ForkParent | null; // the session the open one was forked from
  branch: string | null; // the branch of its own git worktree, when it works in one
  threadOf: ForkParent | null; // the session that started the open one, when it is a thread
  plan: Plan | null; // the open session's plan (update_plan), shown above the transcript
  pinned: boolean;
  archived: boolean;
  renaming: boolean;
  busy: boolean;
  switching: boolean; // a model switch is on its way to the session
  models: ModelChoice[];
  modelsLoading: boolean;
  modelsError: boolean;
  model: { provider: string; model: string } | null;
  perm: Perm; // the open session's permission mode (the message box's permission picker)
  permOwn: boolean; // ...because it was picked for this session, not by following Settings > Session
  items: Item[];
  own: Detail | null; // the view picked for the open session, or null to follow Settings > Session
  waiting: string | null; // the "waiting for the model" line under the transcript
  suggestion: string | null;
  draft: string;
  focusInput: number;
  scrollDown: number; // bumped to put the transcript at its end
  historyEnd: number; // the last item read from a saved session: it and those before it are drawn without the arrival animation
  flash: { key: string; turn: number; nonce: number } | null;
  // the sidebar
  workdirInput: string;
  focusWorkdir: number;
  allFolders: boolean;
  archivedOnly: boolean;
  sessions: SessionRow[];
  // projects, the sections the sidebar files them under, and the pages in the main column
  projects: Project[];
  spaces: SpaceRow[];
  bots: Bot[]; // the bots, also in projects (kind "bot") so their chats find them
  sections: Section[];
  collapsed: Record<string, boolean>; // sidebar groups folded shut: "pinned", "loose", "s:<section id>", "p:<project id>"
  sidebarArchived: boolean; // the sidebar also lists archived chats
  editing: string | null; // what the sidebar is renaming inline: "chat:<id>" or "section:<id>"
  chats: SessionRow[];
  running: string[]; // ids of the sessions with a turn running now, wherever they run (polled, see `watchRunning`)
  page: Page | null;
  navigation: "conversations" | "spaces" | "bots"; // which independent roster remains alongside its chat
  showArchivedChats: boolean;
  bookmarks: Bookmark[];
  bookmarksLoaded: boolean;
  // panels and dialogs
  sidebarOpen: boolean;
  right: RightPanel | null; // the panel on the right of the session
  panelMaximized: boolean; // the side panel fills the window and the chat is hidden
  activityOpen: boolean; // the activity drawer over the chat
  activity: Activity | null;
  spend: SpendReport | null; // the open session's cost against the spend limits (shown only while they're on)
  settings: SettingsPane | null;
  projectDialog: { project: Project | null; space: SpaceRow | null } | null;
  botDialog: boolean; // New bot is open
  sectionDialog: { project: string | null } | null; // naming a new section (and filing that project under it)
  palette: boolean;
  confirm: Confirm | null;
}

export const useApp = create<AppState>(() => ({
  info: null,
  worker: 0,
  sessionId: null,
  projectId: null,
  spaceId: null,
  workdir: null,
  title: null,
  parent: null,
  branch: null,
  threadOf: null,
  plan: null,
  pinned: false,
  archived: false,
  renaming: false,
  busy: false,
  switching: false,
  models: [],
  modelsLoading: false,
  modelsError: false,
  model: null,
  perm: "auto",
  permOwn: false,
  items: [],
  own: null,
  waiting: null,
  suggestion: null,
  draft: "",
  focusInput: 0,
  scrollDown: 0,
  historyEnd: 0,
  flash: null,
  workdirInput: "",
  focusWorkdir: 0,
  allFolders: false,
  archivedOnly: false,
  sessions: [],
  projects: [],
  spaces: [],
  bots: [],
  sections: [],
  collapsed: readCollapsed(),
  sidebarArchived: false,
  editing: null,
  chats: [],
  running: [],
  page: null,
  navigation: "conversations",
  showArchivedChats: false,
  bookmarks: [],
  bookmarksLoaded: false,
  sidebarOpen: false,
  right: load(RIGHT),
  panelMaximized: load(MAXIMIZED),
  activityOpen: false,
  activity: null,
  spend: null,
  settings: null,
  projectDialog: null,
  botDialog: false,
  sectionDialog: null,
  palette: false,
  confirm: null,
}));

function readCollapsed(): Record<string, boolean> {
  return load(COLLAPSED);
}
