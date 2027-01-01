// Projects and the sidebar's sections: reading them, changing, archiving and removing a project, and sections.

import { keepDraftsOf } from "@/lib/drafts";
import { save } from "@/lib/persisted";
import { invoke } from "../../lib/transport";
import { toast } from "../toast";
import { plural } from "../../lib/format";
import type { Bot, Project, Section, SessionRow, SpaceRow, WorkspaceFields, WorkspaceScope } from "../../lib/types";
import { call, ask } from "./helpers";
import { refreshSessions } from "./sessions";
import { COLLAPSED, useApp } from "./state";

const set = useApp.setState;
const get = useApp.getState;

export function projectName(id: string | null | undefined, projects = get().projects): string {
  return projects.find((p) => p.id === id)?.name || "a removed project";
}

export const byId = (id: string | null | undefined) => get().projects.find((p) => p.id === id);

export async function refreshProjects() {
  const [list, spaces, listed, sections, bots] = await Promise.all([
    invoke<Project[]>("list_projects").catch(() => get().projects),
    invoke<SpaceRow[]>("list_spaces")
      .then((rows) => (Array.isArray(rows) ? rows : get().spaces))
      .catch(() => get().spaces),
    invoke<SessionRow[]>("list_sessions", { include_archived: true, limit: 5000 }).catch(() => null),
    invoke<Section[]>("list_sections").catch(() => get().sections),
    invoke<Bot[]>("list_bots").catch(() => get().bots),
  ]);
  if (listed && listed.length < 5000) void keepDraftsOf(listed.map((r) => r.id));
  const chats = listed || get().chats;
  set((s) => {
    // A project page whose project is gone goes back to all projects.
    const page =
      s.page?.kind === "space" && !spaces.some((p) => p.id === (s.page as { id: string }).id)
        ? { kind: "all" as const }
        : s.page?.kind === "project" && !list.some((p) => p.id === (s.page as { id: string }).id)
          ? null
          : s.page;
    return { projects: list, spaces, bots, chats, sections, page };
  });
}

export async function updateWorkspace(scope: WorkspaceScope, edit: Partial<WorkspaceFields>) {
  if (scope.space !== undefined) await call("update_space", { id: scope.space, edit });
  else await call("update_project", { id: scope.project, edit });
  await refreshProjects();
}
export async function updateProject(p: Project, edit: Partial<Project>) {
  await call("update_project", { id: p.id, edit });
  await refreshProjects();
}

export async function setProjectArchived(p: Project, archived: boolean) {
  await updateProject(p, { archived });
  toast(
    archived
      ? `Archived ${p.name}. Find it under Archived on the projects page.`
      : `${p.name} is back with the active projects.`,
  );
}

export async function archiveProjectChats(p: Project) {
  const n = await call<number>("archive_project_chats", { id: p.id });
  toast(n ? `Archived ${plural(n, "chat", "chats")} in ${p.name}.` : `${p.name} has no chats to archive.`);
  void refreshSessions();
}

// Projects as listed for projects: bots have their own page and sidebar section.
export const plainProjects = (list: Project[]) => list.filter((p) => p.kind !== "bot");

export async function removeProject(p: Project) {
  const kept = p.chats + p.archived_chats;
  const text = kept
    ? `The project leaves the list. Its ${plural(kept, "chat stays", "chats stay")} on this computer, as ${kept === 1 ? "a session" : "sessions"} without a project. No files are touched.`
    : "The project leaves the list. No files are touched.";
  if (!(await ask(`Remove ${p.name}?`, text, "Remove"))) return;
  await call("remove_project", { id: p.id });
  const page = get().page;
  if (page?.kind === "project" && page.id === p.id) set({ page: { kind: "all" } });
  toast(`Removed ${p.name}.`);
  void refreshSessions();
}

// ---- sections and the sidebar's groups -----------------------------------------------------------------------------

export function toggleCollapsed(key: string, open?: boolean) {
  set((s) => {
    const collapsed = { ...s.collapsed, [key]: open === undefined ? !s.collapsed[key] : !open };
    if (!collapsed[key]) delete collapsed[key];
    save(COLLAPSED, collapsed);
    return { collapsed };
  });
}

// A new section, at the end of the list; from a project's menu, the project moves into it. False when it failed.
export async function createSection(name: string, project: string | null = null): Promise<boolean> {
  if (!name.trim()) return false;
  try {
    const s = await call<Section>("create_section", { name: name.trim() });
    await refreshProjects();
    const p = project ? get().projects.find((x) => x.id === project) : null;
    if (p) await setProjectSection(p, s.id);
    return true;
  } catch {
    // call() showed the error
    return false;
  }
}

export async function renameSection(s: Section, name: string) {
  set({ editing: null });
  if (!name.trim() || name.trim() === s.name) return;
  try {
    await call("rename_section", { id: s.id, name });
    await refreshProjects();
  } catch {
    // shown
  }
}

export async function moveSection(s: Section, to: number) {
  await call("move_section", { id: s.id, to: Math.max(0, to) });
  await refreshProjects();
}

export async function removeSection(s: Section) {
  const n = get().projects.filter((p) => p.section === s.id).length;
  const text = n
    ? `The section leaves the sidebar. Its ${plural(n, "project stays", "projects stay")}, listed under Projects. No chats or files are touched.`
    : "The section leaves the sidebar. No chats or files are touched.";
  if (!(await ask(`Remove the section ${s.name}?`, text, "Remove"))) return;
  await call("remove_section", { id: s.id });
  toast(`Removed the section ${s.name}.`);
  await refreshProjects();
}

// File a project under a section, or under none.
export async function setProjectSection(p: Project, section: string | null) {
  if ((p.section || null) === section) return;
  await updateProject(p, { section });
  const name = get().sections.find((s) => s.id === section)?.name;
  toast(name ? `Moved ${p.name} to ${name}.` : `${p.name} is in no section now.`, 2200);
}
