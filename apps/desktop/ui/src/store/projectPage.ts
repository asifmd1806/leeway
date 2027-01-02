// What a project's page reads beyond its chats and artifacts (Backend::project_page): the agents its chats can hand
// work to and the runs they made, its skills and plugins, the memory its chats use, and what a new chat starts with.

import { invoke } from "@/lib/transport";
import type { ModelChoice, WorkspaceScope } from "@/lib/types";

export const projectPage = <T = unknown>(project: string, action: string, args: Record<string, unknown> = {}) =>
  workspacePage<T>({ project }, action, args);
export const workspacePage = <T = unknown>(
  scope: WorkspaceScope,
  action: string,
  args: Record<string, unknown> = {},
) => {
  if ("space" in args || "project" in args || (scope.space !== undefined && scope.project !== undefined))
    return Promise.reject(new Error("Workspace ownership is part of the route, not resource arguments."));
  return invoke<T>(scope.space !== undefined ? "space_page" : "project_page", { action, args: { ...args, ...scope } });
};

export interface AgentDef {
  name: string;
  description: string;
  // "provider/model" the agent always runs on, and its effort; unset: the agent that hands it work picks.
  model?: string | null;
  effort?: string | null;
  instructions: string;
  path: string;
  scope: "user" | "project";
}

export interface AgentRun {
  chat: string;
  chat_title: string;
  run: string;
  agent?: string | null;
  model: string;
  task: string;
  status: string;
  created: number;
  cost?: number | null;
  calls: number;
}

export interface Agents {
  agents: AgentDef[];
  runs: AgentRun[];
  subagents: boolean;
  folder: string;
}

export interface TraceStep {
  kind: "user" | "assistant" | "call" | "result" | "note";
  name?: string | null;
  text: string;
}

export interface Trace {
  task: string;
  agent?: string | null;
  status: string;
  summary?: string | null;
  steps: TraceStep[];
  path: string;
}

export interface SkillRow {
  name: string;
  description: string;
  path: string;
  model_invocation: boolean;
  kind: "builtin" | "yours" | "project" | "plugin" | "workbench" | "other";
  role: "skill" | "command" | "agent"; // a plugin's command or agent, which chats get as a skill
  from: string;
}

export interface PluginRow {
  id: string;
  name: string;
  marketplace: string;
  version?: string | null;
  enabled: boolean;
  project: boolean; // added in this project's settings, not on for every chat
  error?: string | null;
  summary?: {
    description: string;
    skills: string[];
    commands: string[];
    agents: string[];
    mcp_servers: string[];
  } | null;
}

export interface MemoryFile {
  path: string;
  bytes: number;
  tokens: number;
  text?: string;
}

export interface ProjectMemory {
  enabled: boolean;
  dir?: string | null;
  files: MemoryFile[];
}

export interface Instruction {
  path: string;
  kind: string;
  tokens: number;
  text: string;
}

// A file the Context section shows: AGENTS.md or memory's MEMORY.md.
export interface ContextFile {
  path: string;
  exists: boolean;
  text?: string | null;
  words: number;
  tokens: number;
}

export interface ProjectContext {
  model: string;
  project_model?: string | null;
  settings_model: string;
  models: ModelChoice[];
  agents_md: ContextFile;
  claude_md: "link" | "file" | null; // a CLAUDE.md beside AGENTS.md, and whether it links to it
  memory_md: ContextFile | null; // null: memory is off
}

// Runs of the general subagent (no named agent) are listed under this key.
export const GENERAL = "";
