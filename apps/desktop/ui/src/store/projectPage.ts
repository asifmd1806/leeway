// What a project's page reads beyond its chats and artifacts (Backend::project_page): the agents its chats can hand
// work to and the runs they made, its skills and plugins, the memory its chats use, and what a new chat starts with.

import { invoke } from "@/lib/transport";
import type { ModelChoice } from "@/lib/types";

export const projectPage = <T = unknown>(project: string, action: string, args: Record<string, unknown> = {}) =>
  invoke<T>("project_page", { action, args: { project, ...args } });

export type Tier = "fast" | "standard" | "deep";

export interface AgentDef {
  name: string;
  description: string;
  tier?: Tier;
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
  kind: "yours" | "project" | "plugin" | "workbench" | "other";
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
    format_label: string;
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

export interface ProjectContext {
  model: string;
  project_model?: string | null;
  settings_model: string;
  models: ModelChoice[];
  activity: {
    instructions: Instruction[];
    context: { window?: number | null; used: number; categories: { key: string; label: string; tokens: number }[] };
  } | null;
  agents_md: { path: string; exists: boolean };
}

// Runs of the general subagent (no named agent) are listed under this key.
export const GENERAL = "";
