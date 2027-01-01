import { useCallback, useEffect, useRef, useState } from "react";
import type { OpenFile } from "@/components/side/FileDialog";
import type { WorkspaceScope } from "@/lib/types";
import { workspacePage, type ProjectMemory } from "./projectPage";

type MemoryState = { project: string; data: ProjectMemory | null; error: string };
type Scope = { project: string; request: number };
const empty = (project: string): MemoryState => ({ project, data: null, error: "" });

// Keep the data tied to its project, ignore obsolete responses after a project switch/unmount, and only accept the
// latest request when reloads overlap. Each view still decides how it presents loading or errors.
export function useProjectMemory(project: string, enabled = true) {
  return useWorkspaceMemory({ project }, enabled);
}

export function useWorkspaceMemory(owner: WorkspaceScope, enabled = true) {
  const kind = owner.space !== undefined ? "space" : "project";
  const id = owner.space ?? owner.project;
  const project = `${kind}:${id}`;
  const [state, setState] = useState(() => empty(project));
  const active = useRef<Scope | null>(null);
  const reload = useCallback(async () => {
    const scope = active.current;
    if (!scope || scope.project !== project) return;
    const request = ++scope.request;
    const current = () => active.current === scope && scope.request === request;
    try {
      const data = await workspacePage<ProjectMemory>(kind === "space" ? { space: id } : { project: id }, "memory");
      if (current()) setState({ project, data, error: "" });
    } catch (e) {
      if (current()) {
        setState((previous) => ({
          project,
          data: previous.project === project ? previous.data : null,
          error: String(e),
        }));
      }
    }
  }, [project, id, kind]);
  useEffect(() => {
    if (!enabled) return;
    const scope = { project, request: 0 };
    active.current = scope;
    setState(empty(project));
    void reload();
    return () => {
      if (active.current === scope) active.current = null;
    };
  }, [project, reload, enabled]);
  // Effects run after render; never expose a previous project's list even for that intermediate render.
  const { data, error } = state.project === project ? state : empty(project);
  return { data, error, reload };
}

// Capture the project ID and path at opening time. A new file starts as an empty draft and must not read a missing
// backend file first. Callers keep their own facts and whether a newly opened file should start in edit mode.
export function projectMemoryFile(project: string, path: string, editNow = false, facts = "Memory"): OpenFile {
  return workspaceMemoryFile({ project }, path, editNow, facts);
}
export function workspaceMemoryFile(scope: WorkspaceScope, path: string, editNow = false, facts = "Memory"): OpenFile {
  return {
    name: path,
    path,
    facts,
    editNow,
    text: editNow ? "" : undefined,
    read: () => (editNow ? Promise.resolve("") : workspacePage<string>(scope, "memory_read", { path })),
    write: (text) => workspacePage(scope, "memory_save", { path, text }).then(() => undefined),
  };
}
