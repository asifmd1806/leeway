// The one line that says what a running conversation is doing right now: under its transcript, on its row in a
// bot's task list and in a task's head. It names the command, file, page or search where the call has one.

import type { Doing } from "@/lib/types";

const MAX = 60;

const clip = (s: string) => {
  const one = s.replace(/\s+/g, " ").trim();
  return one.length > MAX ? `${one.slice(0, MAX - 1).trimEnd()}…` : one;
};

const str = (v: unknown) => (typeof v === "string" && v.trim() ? v.trim() : null);

const base = (path: string) => {
  const parts = path.replace(/[\\/]+$/, "").split(/[\\/]/);
  return parts[parts.length - 1] || path;
};

const host = (url: string) => {
  try {
    return new URL(url).host || url;
  } catch {
    return url;
  }
};

// The first of `keys` the arguments hold as text.
function pick(args: Record<string, unknown>, keys: string[]): string | null {
  for (const k of keys) {
    const v = str(args[k]);
    if (v) return v;
  }
  return null;
}

// Leeway's own tools, by name.
const FIXED: Record<string, string> = {
  browser_console: "Reading the browser console",
  browser_downloads: "Checking the browser's downloads",
  browser_emulate: "Setting up the browser",
  browser_eval: "Running a script on the page",
  browser_network: "Reading the page's network calls",
  browser_screenshot: "Looking at the page",
  browser_snapshot: "Reading the page",
  browser_tabs: "Checking the browser's tabs",
  browser_text: "Reading the page",
  browser_upload: "Uploading a file on the page",
  browser_wait: "Waiting for the page",
  canvas_write: "Writing the canvas",
  canvas_edit: "Editing the canvas",
  canvas_read: "Reading the canvas",
  artifact_save: "Saving an artifact",
  artifact_list: "Looking through artifacts",
  artifact_read: "Reading an artifact",
  update_plan: "Updating the plan",
  start_thread: "Starting a thread",
  message_thread: "Writing to a thread",
  list_threads: "Checking threads",
  read_thread: "Reading a thread",
  message_bot: "Writing to another bot",
  subagent: "Running a subagent",
  find_skills: "Looking for skills",
  search_tools: "Looking for tools",
  notify: "Sending a notification",
  suggest_routine: "Suggesting a routine",
  remove_routine: "Removing a routine",
  review_comments: "Reading review comments",
};

// What a tool call does, in a few words.
export function toolActivity(tool: string, args: unknown): string {
  const a = (args && typeof args === "object" ? args : {}) as Record<string, unknown>;
  if (tool === "bash") {
    const cmd = pick(a, ["command"]);
    return cmd ? `Running ${clip(cmd)}` : "Running a command";
  }
  if (tool === "browser_navigate") {
    const url = pick(a, ["url"]);
    return url ? `Opening ${host(url)}` : "Opening a page";
  }
  if (tool === "load_skill") {
    const name = pick(a, ["name", "skill"]);
    return name ? `Loading the ${clip(name)} skill` : "Loading a skill";
  }
  if (FIXED[tool]) return FIXED[tool];
  // Any other tool (a connector's or a workbench's): by what it does to what its arguments name.
  const name = (tool.includes("__") ? tool.slice(tool.lastIndexOf("__") + 2) : tool).toLowerCase();
  const has = (...words: string[]) => words.some((w) => name.includes(w));
  const cmd = pick(a, ["command", "cmd"]);
  if (cmd) return `Running ${clip(cmd)}`;
  const query = pick(a, ["query", "q", "pattern", "search", "keywords"]);
  if (
    query &&
    (has("search", "grep", "find", "query", "lookup", "look_up") ||
      !pick(a, ["path", "file_path", "file", "filename", "url"]))
  )
    return `Searching for “${clip(query)}”`;
  const path = pick(a, ["path", "file_path", "file", "filename", "filepath", "notebook_path"]);
  if (path) {
    const f = clip(base(path));
    if (has("write", "create", "save", "new")) return `Writing ${f}`;
    if (has("edit", "patch", "update", "replace", "modify", "insert")) return `Editing ${f}`;
    if (has("delete", "remove")) return `Deleting ${f}`;
    if (has("list", "ls", "dir", "tree")) return `Looking in ${f}`;
    return `Reading ${f}`;
  }
  const url = pick(a, ["url", "uri", "link"]);
  if (url) return has("fetch", "get", "read", "download") ? `Fetching ${host(url)}` : `Opening ${host(url)}`;
  const words = name.replace(/[_-]+/g, " ").trim();
  return `Using ${words || tool}`;
}

// The activity line for what a running turn does now: its tool, or the model when it runs none.
export function activityLine(doing: Doing | null | undefined): string {
  return doing?.tool ? toolActivity(doing.tool, doing.args) : "Waiting for the model";
}
