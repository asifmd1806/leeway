// Test the actual App mounting points and the typed Space routes with a synthetic local backend.
import "../../src/styles/index.css";
import type {
  Bot,
  Opened,
  Project,
  ProjectArtifact,
  ProviderInfo,
  SpaceRow,
  WorkspaceRow,
  SessionRow,
  Settings,
  OwnModel,
} from "../../src/lib/types";

// Opt-in window chrome simulation. Production transport computes the platform before App imports.
// The ordinary fixture still has synthetic IPC but no AppWindow, exactly as before.
const updateMode = new URLSearchParams(location.search).get("update");
const canvasTesting = new URLSearchParams(location.search).has("botcanvas");
let canvasHost = "local";
let canvasHold = false;
let releaseCanvasList: (() => void) | undefined;
const canvasRows = (project = "bot"): ProjectArtifact[] => {
  const now = Math.floor(Date.now() / 1000);
  const row = (
    session: string,
    id: string,
    kind: "canvas" | "file",
    title: string,
    chat: string,
    age: number,
    task = false,
  ) => ({
    id,
    kind,
    title,
    source: "/demo/" + id,
    mime: "text/markdown",
    size: 1024,
    made_by: { session, ...(task ? { thread_of: "bot-chat" } : {}) },
    turn: 1,
    how: "saved",
    created: now - age,
    updated: now - age,
    hash: session + id,
    chat,
    gone: false,
  });
  if (project === "bot-lumen") return [row("bot-lumen-chat", "lumen", "canvas", "Lumen research", "Lumen", 3600)];
  if (canvasHost === "remote") return [row("bot-chat", "remote-only", "canvas", "Remote host checklist", "Atlas", 60)];
  return [
    row("bot-chat", "shared-canvas", "canvas", "Release readiness", "Atlas", 720),
    row("bot-working", "shared-canvas", "canvas", "Release readiness", "Review integration tests", 120, true),
    row("bot-chat", "handoff", "canvas", "Test handoff", "Atlas", 3600),
    row("bot-chat", "notes", "canvas", "Navigation notes", "Atlas", 86400),
    row("bot-chat", "linked-file", "file", "Main test log", "Atlas", 30),
    row("bot-working", "linked-file", "file", "Task test log", "Review integration tests", 20, true),
  ];
};

let fixtureUpdateNotes: string | null =
  "Synthetic release notes for browser verification.\n• Space settings and resource selection\n• Model picker refresh\n• Quieter conversation activity";
let fixtureUpdateError: string | null = null;
let rejectInstall: ((err: Error) => void) | undefined;
const updateProgress = new Set<(e: { payload: unknown }) => void>();
const chromePlatform = new URLSearchParams(location.search).get("chrome");
const rosterTesting = new URLSearchParams(location.search).has("bot-roster");
const alphaTesting = new URLSearchParams(location.search).has("alphaxiv");
const alphaPaper = (id: string, title: string, year?: number) => ({
  id,
  title,
  year: year ?? null,
  arxiv: year ? id : null,
  url: `https://www.alphaxiv.org/abs/${id}`,
});
const alphaPublic = alphaPaper("2412.09871", "Byte Latent Transformer: Patches Scale Better Than Tokens", 2024);
const alphaSecond = alphaPaper("2412.11738", "A Research Notebook on Efficient Language Models", 2024);
const alphaPrivate = alphaPaper("fixture-private", "My reading notes (private)");
let alphaMode = "connected";
type FixturePaper = {
  id: string;
  title: string;
  authors: string[];
  year: number;
  arxiv: string;
  key: string;
  venue: string;
  source: string;
  added: number;
  pdf: boolean;
  pins: string[];
  notes: number;
};
const alphaLocal: FixturePaper[] = [
  {
    id: "arxiv-2412.00001",
    title: "Existing local paper",
    authors: ["A. Researcher"],
    year: 2024,
    arxiv: "2412.00001",
    key: "researcher2024local",
    venue: "arXiv",
    source: "arxiv",
    added: 1,
    pdf: false,
    pins: [],
    notes: 0,
  },
];

let fullscreen = false;
let maximized = false;
const resizeListeners = new Set<() => void>();
const resizeWindow = () => {
  for (const listener of resizeListeners) listener();
};
if (chromePlatform) {
  const platform = chromePlatform === "windows" ? "Win32" : chromePlatform === "linux" ? "Linux x86_64" : "MacIntel";
  Object.defineProperty(navigator, "platform", {
    configurable: true,
    get: () => platform,
  });
}
const mockWindow = {
  label: "main",
  minimize: async () => {},
  close: async () => {},
  toggleMaximize: async () => {
    maximized = !maximized;
    resizeWindow();
  },
  isMaximized: async () => maximized,
  isFullscreen: async () => fullscreen,
  onResized: async (listener: () => void) => {
    resizeListeners.add(listener);
    return () => void resizeListeners.delete(listener);
  },
};

const workspace = (id: string, name: string): WorkspaceRow => ({
  id,
  name,
  workdir: { kind: "local", path: `/demo/${id}` },
  sources: [],
  pinned: false,
  archived: false,
  chats: 1,
  archived_chats: 0,
  last_active: 1,
});
const space = (id: string, name: string): SpaceRow => ({
  ...workspace(id, name),
  primary_session_id: `primary-${id}`,
});
const a = { ...space("northstar", "Project Northstar"), pinned: true };
const b = space("notebook", "Research notebook");
const remote: SpaceRow = {
  ...space("remote", "Remote Space"),
  offline: true,
  primary_session_id: undefined,
  workdir: { kind: "ssh", host: "remote", path: "/remote" },
};
const bot: Bot = {
  ...workspace("bot", "Atlas"),
  kind: "bot",
  picture: { kind: "icon", name: "avatar-atlas" },
  purpose: "Software engineering",
  permissions: "allow_safe",
  paused: false,
  dismissed: [],
  chat: "bot-chat",
};
const secondBot: Bot = {
  ...bot,
  id: "bot-lumen",
  name: "Lumen",
  purpose: "Research and analysis",
  chat: "bot-lumen-chat",
  picture: { kind: "icon", name: "avatar-lumen" },
  workdir: { kind: "local", path: "/demo/lumen" },
};
const rosterBots: Bot[] = rosterTesting
  ? [
      bot,
      secondBot,
      {
        ...secondBot,
        id: "bot-scout",
        name: "Scout",
        purpose: "Working synthetic task",
        chat: "scout-chat",
        picture: { kind: "icon", name: "avatar-explorer" },
      },
      {
        ...secondBot,
        id: "bot-harbor",
        name: "Harbor",
        purpose: "Paused synthetic routines",
        chat: "harbor-chat",
        paused: true,
      },
      {
        ...secondBot,
        id: "bot-remote",
        name: "Remote Observer",
        purpose: "Unavailable remote host",
        chat: "remote-chat",
        offline: true,
        workdir: { kind: "ssh", host: "remote", path: "/remote" },
      },
    ]
  : [bot, secondBot];
const legacy: Project = { ...workspace("legacy", "Legacy project") };
const projects = [legacy, ...rosterBots];
let spaces = [a, b, remote, { ...space("archive", "Archived experiment"), archived: true }];
const ordinary: SessionRow = {
  id: "ordinary",
  title: "Dataset experiment",
  space: a.id,
  cwd: a.workdir.path,
  updated: 1,
  turns: 1,
  status: "idle",
};
const primary: SessionRow = {
  id: a.primary_session_id!,
  title: "Primary conversation",
  space: a.id,
  cwd: a.workdir.path,
  updated: 2,
  turns: 2,
  status: "idle",
  threads: 2,
};
const botRow = {
  ...ordinary,
  id: "bot-chat",
  title: "Atlas",
  space: undefined,
  project: bot.id,
  threads: 1,
};
const botTask = {
  ...ordinary,
  id: "bot-working",
  title: "Review integration tests",
  space: undefined,
  project: rosterTesting ? "bot-scout" : bot.id,
  running: true,
};
const routine = {
  id: "routine-1",
  name: "Repository status review",
  bot: bot.id,
  project: bot.id,
  next_run: 1800000000,
  paused: false,
  ended: false,
  description: "Review",
  instructions: "Review repository",
  when: { every: "daily", times: ["09:00"] },
  permissions: { mode: "auto" },
  created: 1,
  updated: 1,
  runs: [],
  describe: "Daily",
  allows: "Ask",
} as const;
const toolbarSpend = {
  enabled: true,
  session_usd: 0.42,
  session_cap: 5,
  warn_percent: 90,
  warning: false,
  reached: false,
  reported_usd: 0.42,
  reported_calls: 3,
  unpriced_calls: 0,
  parts: { turns: 0.42 },
  input_tokens: 12400,
  cached_tokens: 2400,
  cache_write_tokens: 0,
  output_tokens: 800,
  models: [],
};
const attention = {
  kind: "approval",
  session: "bot-chat",
  title: "Approve deployment review",
  thread_of: { id: "bot-chat", title: "Atlas", exists: true },
  tool: "bash",
  what: "Review",
  since: 1,
} as const;
const legacyRow = {
  ...ordinary,
  id: "legacy-chat",
  title: "Existing legacy conversation",
  space: undefined,
  project: legacy.id,
};
const standaloneRow = {
  ...ordinary,
  id: "standalone",
  title: "Standalone learning notes",
  space: undefined,
  project: undefined,
};
let chats = [
  ordinary,
  primary,
  botRow,
  legacyRow,
  standaloneRow,
  {
    ...ordinary,
    id: "space-run",
    schedule: "routine",
    title: "Scheduled Space task",
  },
];
const browserRef = {
  name: "browser",
  origin: "builtin",
  path: "browser/SKILL.md",
};
const computerRef = {
  name: "computer-use",
  origin: "builtin",
  path: "computer-use/SKILL.md",
};
const resourceInventory = {
  skills: [
    browserRef,
    computerRef,
    {
      name: "browser",
      origin: "project",
      path: "cwd/.leeway/skills/browser/SKILL.md",
    },
  ].map((r) => ({
    name: r.name,
    selection: r,
    description: "Bundled skill",
    from: "Built-in",
    kind: "builtin",
    model_invocation: true,
  })),
  plugins: [
    {
      id: "github@fixture",
      name: "GitHub",
      marketplace: "Fixture",
      enabled: true,
      project_only: false,
      error: null,
    },
  ],
};
const calls: { cmd: string; args: Record<string, unknown> }[] = [];
let workerSerial = 0;
// Opt-in provider fixture: exercise the actual Settings add-model flow and the live composer's picker.
const modelTesting = new URLSearchParams(location.search).has("models");
let fixtureProvider: ProviderInfo = {
  name: "fixture",
  label: "Fixture Models",
  auth: "optional-key",
  kind: "openai-chat",
  custom: true,
  listed: true,
  added: true,
  lists_models: true,
  discover: false,
  api_base: "http://fixture.invalid/v1",
  default_model: "fixture-model",
  picker: ["fixture-model"],
  own_models: [{ id: "fixture-model", name: "Fixture model" }],
};
const fixtureModels = () =>
  (fixtureProvider.picker || []).map((id) => ({
    value: `fixture/${id}`,
    provider: "fixture",
    model: id,
    name: fixtureProvider.own_models?.find((m) => m.id === id)?.name || undefined,
  }));
const opened = (
  id: string | null,
  record: WorkspaceRow | null,
  title: string,
  owner: "space" | "project" = "space",
): Opened => ({
  worker: ++workerSerial,
  session_id: id,
  workdir: record?.workdir.path || "/demo",
  project: owner === "project" ? record?.id : undefined,
  space: owner === "space" ? record?.id : undefined,
  title,
  provider: "fixture",
  model: "fixture-model",
  ...(modelTesting ? { models: fixtureModels() } : {}),
  history:
    canvasTesting && id === "bot-chat"
      ? [
          { kind: "user", text: "Save the release notes as canvases." },
          { kind: "assistant", text: "I’ve prepared the release canvases. The checklist includes test status." },
        ]
      : [],
  workbenches: [],
  permission: "ask",
});
let fixtureSettings = {
  notifications: { bots: { "bot-lumen": "urgent" } },
  ...(modelTesting ? { provider: "fixture", model: "fixture-model" } : {}),
} as unknown as Settings; // exercise conservative handling of older preferences
const fixtureInfo = () => ({
  version: "fixture",
  settings: fixtureSettings,
  effective: modelTesting ? { provider: "fixture", model: "fixture-model" } : {},
  providers: modelTesting ? [fixtureProvider] : [],
});
Object.assign(window, {
  fixtureCalls: () => calls,
  fixtureUpdateProgress: (payload: unknown) => {
    for (const fn of updateProgress) fn({ payload });
  },
  fixtureUpdateReject: (message: string) => {
    rejectInstall?.(Error(message));
    rejectInstall = undefined;
  },
  fixtureUpdateCheckError: (message: string | null) => {
    fixtureUpdateError = message;
  },
  fixtureUpdateNotes: (notes: string | null) => {
    fixtureUpdateNotes = notes;
  },
  __TAURI__: {
    core: {
      invoke: async (command: string, payload: { cmd?: string; args?: Record<string, unknown> }) => {
        const cmd = command === "call" ? payload.cmd : command;
        const args = command === "call" ? payload.args || {} : (payload as Record<string, unknown>);
        calls.push({ cmd: cmd || "", args });
        switch (cmd) {
          case "update_offered":
            return updateMode === "1";
          case "update_check":
            if (updateMode !== "1") throw Error("Updater unavailable in this fixture");
            if (fixtureUpdateError) throw Error(fixtureUpdateError);
            return { version: "0.1.309", notes: fixtureUpdateNotes };
          case "update_install":
            if (updateMode !== "1" || args?.version !== "0.1.309") throw Error("Unexpected install request");
            return new Promise<void>((_, reject) => {
              rejectInstall = reject;
            });
          case "list_projects":
            return projects;
          case "list_spaces":
            return spaces;
          case "update_space": {
            const edit = args.edit as Partial<SpaceRow>;
            const updated = spaces.find((x) => x.id === args.id);
            if (!updated) throw Error("Unknown synthetic Space");
            spaces = spaces.map((x) => (x.id === args.id ? { ...x, ...edit } : x));
            return spaces.find((x) => x.id === args.id);
          }
          case "list_bots":
            return rosterBots;
          case "update_bot": {
            const updated = args.id === bot.id ? bot : args.id === secondBot.id ? secondBot : null;
            if (!updated || typeof args.paused !== "boolean") throw Error("Unexpected synthetic Bot update");
            updated.paused = args.paused;
            return updated;
          }
          case "list_sessions":
            return args.include_threads ? [...chats, botTask] : chats;
          case "bot_chat":
            return args.id === "bot-lumen" ? "bot-lumen-chat" : "bot-chat";
          case "list_sections":
            return [];
          case "open_space_primary": {
            const p = spaces.find((x) => x.id === args.id);
            if (!p?.primary_session_id) throw Error("Coordinator unavailable on remote host");
            if (!chats.some((c) => c.id === p.primary_session_id))
              chats = [...chats, { ...primary, id: p.primary_session_id, space: p.id }];
            return opened(p.primary_session_id, p, "Primary conversation");
          }
          case "new_session":
            return opened(
              null,
              (args.space ? spaces.find((p) => p.id === args.space) : projects.find((p) => p.id === args.project)) ||
                null,
              "New session",
              args.space ? "space" : "project",
            );
          case "resume_session":
            return opened(
              String(args.id),
              args.id === "bot-chat" || args.id === "bot-working"
                ? bot
                : args.id === "bot-lumen-chat"
                  ? secondBot
                  : args.id === "legacy-chat"
                    ? legacy
                    : args.id === "standalone"
                      ? null
                      : a,
              String(args.id),
              String(args.id).startsWith("bot-") || args.id === "legacy-chat" ? "project" : "space",
            );
          case "session_threads":
            return {
              parent: null,
              threads:
                args.id === primary.id
                  ? [
                      {
                        id: "task-1",
                        title: "Dataset documentation",
                        state: "done",
                        complete: true,
                        started: 1,
                        updated: 1,
                        unread: 0,
                      },
                      {
                        id: "task-2",
                        title: "Quality comparison",
                        state: "working",
                        started: 1,
                        updated: 2,
                        unread: 0,
                      },
                    ]
                  : [],
            };
          case "space_page":
          case "project_page": {
            const scoped = args.args as {
              project?: string;
              space?: string;
              path?: string;
            };
            const owner = cmd === "space_page" ? scoped.space : scoped.project;
            if (!owner || (cmd === "space_page" && scoped.project) || (cmd === "project_page" && scoped.space))
              throw Error("Wrong scoped route");
            if (args.action === "memory")
              return {
                enabled: true,
                dir: `/memory/${owner}`,
                files: [
                  { path: "experiment-constraints.md", bytes: 50, tokens: 12 },
                  { path: "dataset-decisions.md", bytes: 40, tokens: 10 },
                ],
              };
            if (args.action === "memory_read") return `Fixed token budget for ${owner}`;
            if (args.action === "media") return { slots: [], generation: false, studio: false };
            if (args.action === "skills") return { skills: [] };
            if (args.action === "plugins") return { plugins: [] };
            if (args.action === "usage")
              return {
                total: 2.12,
                chats: { sessions: 3, usd: 1.48 },
                schedules:
                  owner === "bot"
                    ? [
                        {
                          id: "routine-1",
                          name: "Repository status review",
                          sessions: 1,
                          usd: 0.64,
                        },
                      ]
                    : [],
                bars: [],
                models: [],
                unpriced: false,
              };
            if (args.action === "context")
              return {
                model: "fixture-model",
                project_model: spaces.find((s) => s.id === owner)?.model || "fixture/local-model",
                settings_model: "fixture-model",
                models: [
                  {
                    value: "fixture/local-model",
                    provider: "Local",
                    model: "local-model",
                    name: "Nova local",
                  },
                  {
                    value: "fixture/other-model",
                    provider: "Local",
                    model: "other-model",
                    name: "Other model",
                  },
                ],
                agents_md: {
                  path: "/demo/AGENTS.md",
                  exists: true,
                  words: 2,
                  tokens: 3,
                  text: "Synthetic instructions",
                },
                claude_md: null,
                memory_md: {
                  path: "/demo/MEMORY.md",
                  exists: true,
                  words: 2,
                  tokens: 2,
                },
              };
            return null;
          }
          case "space_network":
            return {
              sandbox: true,
              app: { mode: "all", allow: [] },
              project: null,
              limit: null,
              effective: { mode: "all", allow: [] },
            };
          case "space_at":
            return null;
          case "slash_commands": {
            const space = spaces.find((s) => s.id === useApp.getState().spaceId);
            return [
              {
                name: "undo",
                description: "Undo the last action",
                kind: "command",
              },
              ...(space?.skills || []).map((s) => ({
                name: s.name,
                description: "Attached skill",
                kind: s.origin,
              })),
            ];
          }
          case "space_creation_resources":
            return resourceInventory;
          case "space_resource_inventory": {
            const row = spaces.find((s) => s.id === args.id);
            if (!row || row.offline) throw Error("Unavailable");
            return {
              ...resourceInventory,
              selected_skills: row.skills || [],
              selected_plugins: row.plugins || [],
              selected_mcp_servers: {},
            };
          }
          case "update_space_resources": {
            const row = spaces.find((s) => s.id === args.id);
            if (!row || row.offline) throw Error("Unavailable");
            Object.assign(row, {
              skills: args.skills,
              plugins: args.plugins,
              resource_version: (row.resource_version || 0) + 1,
            });
            return row;
          }
          case "space_mcp":
            return [
              {
                name: "GitHub",
                from: "space",
                enabled: true,
                signs_in: false,
                connection: { state: "connected" },
                entry: { url: "https://fixture.invalid/mcp" },
              },
            ];
          case "library": {
            if (!alphaTesting) return { papers: [] };
            const action = args.action;
            const input = (args.args || {}) as Record<string, unknown>;
            if (action === "list") return { papers: alphaLocal.slice() };
            if (action === "notes") return [];
            if (action === "alphaxiv_folders") {
              await new Promise((resolve) => setTimeout(resolve, 120));
              if (alphaMode === "auth") throw Error("Connect alphaXiv in Settings > Research, then try again.");
              if (alphaMode === "offline")
                throw Error("Could not reach alphaXiv or complete the request. Check the connection and retry.");
              if (alphaMode === "empty") return { folders: [] };
              return {
                folders: [
                  {
                    id: "reading",
                    name: "Reading",
                    paper_count: 52,
                    papers_truncated: true,
                    papers: [alphaPublic, alphaSecond, alphaPrivate],
                  },
                  {
                    id: "completed",
                    name: "Completed",
                    paper_count: 0,
                    papers_truncated: false,
                    papers: [],
                  },
                ],
              };
            }
            if (action === "alphaxiv_search") {
              await new Promise((resolve) => setTimeout(resolve, input.query === "slow" ? 800 : 100));
              return {
                papers: input.query === "missing" ? [] : [alphaPublic, alphaSecond],
              };
            }
            if (action === "alphaxiv_import") {
              if (input.id === alphaSecond.id) await new Promise((resolve) => setTimeout(resolve, 350));
              const existing = alphaLocal.find((p) => p.arxiv === input.id);
              if (existing) return { paper: existing, added: false };
              const remote = [alphaPublic, alphaSecond].find((p) => p.arxiv === input.id);
              if (!remote) throw Error("Invalid public paper");
              const p = {
                id: `arxiv-${remote.id}`,
                title: remote.title,
                authors: ["A. Author"],
                year: remote.year || 2024,
                arxiv: remote.id,
                key: "author2024paper",
                venue: "arXiv",
                source: "alphaxiv",
                added: 2,
                pdf: false,
                pins: ["space:northstar"],
                notes: 0,
              };
              alphaLocal.push(p);
              return { paper: p, added: true };
            }
            return null;
          }
          case "open_link":
            return null;
          case "workbench_settings":
            return {
              title: "Research",
              name: "research",
              mcp: [
                {
                  name: "alphaxiv",
                  title: "alphaXiv",
                  signed_in: false,
                  signs_in: true,
                  url: "https://api.alphaxiv.org/mcp/v1",
                  api_key_url: "https://alphaxiv.org/docs/mcp",
                },
              ],
              choices: [],
            };
          case "list_workbenches":
            return {
              workbenches: [
                {
                  name: "dev",
                  title: "DevBench",
                  installed: true,
                  summary: "Code and development tools",
                },
                {
                  name: "studio",
                  title: "Studio",
                  installed: true,
                  summary: "Media and creative workflows",
                },
                ...(alphaTesting
                  ? [
                      {
                        name: "research",
                        title: "Research",
                        installed: true,
                        mcp_servers: ["alphaxiv"],
                        summary: "Research",
                      },
                    ]
                  : []),
                { name: "unknown", title: "Uninstalled", installed: false },
              ],
              dir: "/demo/benches",
            };
          case "create_space_with_resources": {
            const draft = args.draft as {
              name: string;
              description: string;
              workdir: WorkspaceRow["workdir"];
              sources: WorkspaceRow["sources"];
            };
            if ("kind" in draft || "section" in draft) throw Error("Project fields in Space draft");
            const created = { ...space("created-space", draft.name), ...draft };
            spaces = [...spaces, created];
            return created;
          }
          case "waiting_on_you":
            return [attention];
          case "notifications":
            return { items: [], unread: 0 };
          case "voice_status":
            return {
              listen: !!chromePlatform,
              models: [],
              voice: null,
              voices: [],
            };
          case "talk_start":
            if (
              !rosterTesting ||
              !rosterBots.some((b) => b.id === args.bot && !b.offline && b.workdir.kind === "local")
            )
              throw Error("Unexpected synthetic voice request");
            return null;
          case "session_spend":
            return chromePlatform ? toolbarSpend : null;
          case "configured_models":
            return fixtureModels();
          case "session_model_choices":
            return { worker: workerSerial, models: fixtureModels() };
          case "provider_models":
            return {
              provider: "fixture",
              models: fixtureProvider.own_models || [],
            };
          case "save_provider": {
            if (!modelTesting || args.name !== "fixture") throw Error("Unexpected provider edit");
            // A real disk/RPC save is asynchronous: reject a model check that races ahead of its save.
            await new Promise((resolve) => window.setTimeout(resolve, 80));
            const entry = args.entry as {
              models?: Record<string, Omit<OwnModel, "id">>;
              picker?: string[];
            };
            fixtureProvider = {
              ...fixtureProvider,
              ...(entry.models
                ? {
                    own_models: Object.entries(entry.models).map(([id, model]) => ({ id, ...model })),
                  }
                : {}),
              ...(entry.picker ? { picker: entry.picker } : {}),
            };
            return fixtureInfo();
          }
          case "check_model":
            return args.model === "org/unavailable"
              ? { ok: false, error: "fixture model unavailable" }
              : {
                  ok: fixtureProvider.own_models?.some((m) => m.id === args.model),
                };
          case "set_model": {
            const [provider, ...parts] = String(args.model).split("/");
            onEvent({
              kind: "model",
              worker: workerSerial,
              provider,
              model: parts.join("/"),
            });
            return null;
          }
          case "artifacts": {
            const scoped = args.args as { project?: string; session?: string; id?: string };
            if (canvasTesting) {
              if (args.action === "project" && (scoped.project === "bot" || scoped.project === "bot-lumen")) {
                const rows = canvasRows(scoped.project);
                if (canvasHold && scoped.project === "bot") {
                  canvasHold = false;
                  await new Promise<void>((resolve) => {
                    releaseCanvasList = resolve;
                  });
                }
                return { artifacts: rows };
              }
              if (args.action === "canvas") {
                const row = [...canvasRows(), ...canvasRows("bot-lumen")].find(
                  (a) => a.made_by.session === scoped.session && a.id === scoped.id,
                );
                if (!row || row.kind !== "canvas") throw Error("Unknown synthetic canvas identity");
                const task = scoped.session === "bot-working";
                const blocks =
                  scoped.id === "shared-canvas"
                    ? [
                        {
                          id: "checks",
                          type: "checklist",
                          v: 1,
                          title: "Checks",
                          items: [
                            {
                              text: task ? "Task-native smoke pending" : "Main build and typecheck",
                              state: task ? "todo" : "done",
                            },
                            { text: "Keyboard navigation and focus", state: "done" },
                            { text: "Native verification", state: "todo" },
                          ],
                        },
                        {
                          id: "summary",
                          type: "table",
                          v: 1,
                          title: "Verification summary",
                          columns: ["Suite", "Result"],
                          rows: [
                            ["UI regressions", "Passed"],
                            ["Native smoke", "Pending"],
                          ],
                        },
                        {
                          id: "link",
                          type: "file",
                          v: 1,
                          title: "Evidence",
                          artifact: "linked-file",
                          media: {
                            session: scoped.session,
                            kind: "file",
                            title: task ? "Task test log" : "Main test log",
                            mime: "text/markdown",
                            gone: false,
                          },
                        },
                      ]
                    : [
                        {
                          id: "notes",
                          type: "markdown",
                          v: 1,
                          text: "# " + row.title + "\nNavigation and review notes.",
                        },
                      ];
                return {
                  id: row.id,
                  title: row.title,
                  kind: "report",
                  version: 2,
                  blocks,
                  created: row.created,
                  updated: row.updated,
                  chat: row.chat,
                };
              }
              if (args.action === "text" && scoped.id === "linked-file") {
                return {
                  text:
                    scoped.session === "bot-working"
                      ? "Synthetic task-only test evidence"
                      : "Synthetic main-only test evidence",
                  cut: false,
                };
              }
            }

            if (args.action === "project" && scoped.project === "bot")
              return {
                artifacts: [
                  {
                    id: "notes-artifact",
                    kind: "file",
                    title: "Evaluation notes",
                    source: "/demo/notes.md",
                    mime: "text/markdown",
                    size: 1024,
                    made_by: { session: "bot-chat" },
                    turn: 1,
                    how: "saved",
                    created: 1800000000,
                    hash: "fixture",
                    chat: "Atlas",
                    gone: false,
                  },
                ],
              };
            if (args.action === "text" && scoped.session === "bot-chat")
              return {
                text: "Synthetic artifact evaluation findings",
                cut: false,
              };
            return { artifacts: [] };
          }
          case "save_settings":
            fixtureSettings = args.settings as Settings;
            return fixtureInfo();
          case "get_app_info":
            return fixtureInfo();
          case "schedules":
            return { schedules: [routine], runners: [], timezone: "UTC" };
          case "hosts":
            return { hosts: [], importable: [], passwords: false };
          case "session_activity":
            return null;
          default:
            return [];
        }
      },
    },
    event: {
      listen: async (name: string, fn: (e: { payload: unknown }) => void) => {
        if (name !== "leeway://update") return () => {};
        updateProgress.add(fn);
        return () => updateProgress.delete(fn);
      },
      emitTo: async (label: string, event: string) => {
        if (rosterTesting) calls.push({ cmd: "emit_to", args: { label, event } });
      },
    },
    ...(chromePlatform && chromePlatform !== "web" ? { window: { getCurrentWindow: () => mockWindow } } : {}),
  },
});
const { createRoot } = await import("react-dom/client");
const { StrictMode } = await import("react");
const { App } = await import("../../src/App");
const { useApp, newChatInSpace, onEvent, showPage } = await import("../../src/store/app");
const { applyUi, setUi, useUi } = await import("../../src/store/ui");
const { useSched } = await import("../../src/store/schedules");
const { useThreads } = await import("../../src/store/threads");
if (rosterTesting) {
  const { useIsland } = await import("../../src/store/talk");
  Object.assign(window, {
    fixtureTalkPhase: (bot: string | null, phase: "off" | "starting" | "live") => useIsland.setState({ bot, phase }),
  });
}
const { useArt } = await import("../../src/store/artifacts");
applyUi();
if (chromePlatform) setUi({ look: { ...useUi.getState().look, style: "glass", theme: "dark" } });
const show = (p: WorkspaceRow | null, sessionId: string, title: string, owner: "space" | "project" = "space") =>
  useApp.setState({
    page: null,
    worker: ++workerSerial,
    projectId: owner === "project" ? p?.id || null : null,
    spaceId: owner === "space" ? p?.id || null : null,
    navigation: p && owner === "space" ? "spaces" : "conversations",
    sessionId,
    title,
    workdir: p?.workdir.path || "/demo",
    sidebarOpen: true,
    activityOpen: false,
    right: null,
    items: [
      {
        id: 1,
        kind: "user",
        text: "Plan a small training run and compare two datasets.",
        level: "normal",
      },
      {
        id: 2,
        kind: "assistant",
        text: "I’ll compare the dataset documentation and evaluation constraints.",
        level: "normal",
      },
    ],
  });
useApp.setState({
  projects,
  spaces,
  chats,
  bots: rosterBots,
  sections: [],
  model: { provider: "fixture", model: "fixture-model" },
  ...(modelTesting ? { models: fixtureModels() } : {}),
});
show(a, primary.id, "Primary conversation");
if (alphaTesting) {
  const { useWb } = await import("../../src/store/workbench");
  useWb.setState({
    session: [
      {
        name: "research",
        title: "Research",
        panels: [
          { id: "library", title: "Library", view: "library" },
          { id: "experiments", title: "Experiments", view: "experiments" },
          { id: "papers", title: "Papers", view: "list" },
        ],
      },
    ],
    order: [],
    active: null,
  });
  useApp.setState({ right: "workbench" });
  setUi({ look: { ...useUi.getState().look, style: "glass", theme: "dark" } });
  Object.assign(window, {
    fixtureAlphaMode: (mode: string) => {
      alphaMode = mode;
    },
  });
}

useSched.setState({
  list: [routine as unknown as import("../../src/lib/types").Schedule],
  loaded: true,
  timezone: "UTC",
});
useThreads.setState({ waiting: [attention] });
Object.assign(window, {
  fixtureCanvasOwn: () => {
    if (!canvasTesting) return;
    useArt.setState({
      session: "bot-chat",
      list: canvasRows().filter((a) => a.made_by.session === "bot-chat"),
      missing: [],
    });
  },
  fixtureCanvasHost: (mode: "local" | "remote" | "offline") => {
    if (!canvasTesting) return;
    canvasHost = mode === "offline" ? "remote" : mode;
    const workdir =
      mode === "local"
        ? { kind: "local", path: "/demo/atlas" }
        : { kind: "ssh", host: "synthetic-host", path: "/demo/remote-atlas" };
    const update = (p: Project) => (p.id === bot.id ? { ...p, workdir, offline: mode === "offline" } : p);
    useApp.setState((state) => ({ bots: state.bots.map(update) as Bot[], projects: state.projects.map(update) }));
  },
  fixtureHoldCanvas: () => {
    canvasHold = true;
  },
  fixtureCanvasPending: () => !!releaseCanvasList,
  fixtureReleaseCanvas: () => {
    releaseCanvasList?.();
    releaseCanvasList = undefined;
  },
  fixtureShowToolbarBot: () => {
    show(bot, "bot-chat", "Atlas", "project");
    useApp.setState({ spend: toolbarSpend, navigation: "bots" });
  },
  fixtureCurrent: () => useApp.getState().sessionId,
  fixtureOwner: () => ({
    space: useApp.getState().spaceId,
    project: useApp.getState().projectId,
  }),
  fixtureWorker: () => useApp.getState().worker,
  fixtureBotOverview: () => showPage({ kind: "bots" }),
  fixturePaletteOpen: () => useApp.getState().palette,
  fixtureNewChat: () => newChatInSpace(a.id),
  fixturePersist: () =>
    onEvent({
      kind: "session",
      worker: useApp.getState().worker,
      id: "newly-saved",
      title: "Saved experiment",
    }),
  fixtureReload: () => onEvent({ kind: "reload_session" }),
  fixtureShow: (id: string) => {
    if (id === "bot") show(bot, "bot-chat", "Atlas", "project");
    else if (id === "legacy") show(legacy, "legacy-chat", "Existing legacy conversation", "project");
    else if (id === "none") show(null, "standalone", "Standalone");
    else if (id === "notebook") show(b, "ordinary-b", "Research notes");
    else if (id === "page") useApp.setState({ page: { kind: "all" } });
    else show(a, ordinary.id, ordinary.title!);
  },
  ...(chromePlatform
    ? {
        fixtureFullscreen: (value: boolean) => {
          fullscreen = value;
          resizeWindow();
        },
        fixtureChromePanels: (sidebar: boolean, panel: boolean, maximizePanel = false) =>
          useApp.setState({
            sidebarOpen: sidebar,
            right: panel ? "workbench" : null,
            panelMaximized: maximizePanel,
          }),
      }
    : {}),
  fixtureAppearance: (appearance: "classic" | "glass") =>
    setUi({ look: { ...useUi.getState().look, style: appearance } }),
  fixtureTheme: (theme: "light" | "dark") => setUi({ look: { ...useUi.getState().look, theme } }),
});
createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
