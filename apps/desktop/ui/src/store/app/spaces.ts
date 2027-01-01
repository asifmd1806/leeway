import { toast } from "../toast";
import type { Space, SpaceRow } from "@/lib/types";
import { plural } from "@/lib/format";
import { call, ask } from "./helpers";
import { refreshProjects } from "./projects";
import { closeDeleted } from "./sessions";
import { showPage } from "./layout";
import { useApp } from "./state";

export const spaceById = (id: string | null | undefined) => useApp.getState().spaces.find((s) => s.id === id);

export async function updateSpace(space: SpaceRow, edit: Partial<Space>) {
  await call("update_space", { id: space.id, edit });
  await refreshProjects();
}

export async function archiveSpaceChats(space: SpaceRow) {
  const n = await call<number>("archive_space_chats", { id: space.id });
  toast(n ? `Archived ${plural(n, "chat", "chats")} in ${space.name}.` : `${space.name} has no chats to archive.`);
  await refreshProjects();
}

export async function removeSpace(space: SpaceRow) {
  if (
    !(await ask(
      `Remove ${space.name}?`,
      "This Space and its conversations will be removed from the app’s lists. Stored conversation and working-folder files stay on disk. Archive the Space instead to keep it accessible.",
      "Remove",
    ))
  )
    return;
  await call("remove_space", { id: space.id });
  const { page, spaceId } = useApp.getState();
  // The stored conversations are deliberately not reclassified. Clear only a
  // retained foreground session owned by this removed Space; never fall back
  // to a standalone or legacy Project worker.
  if (spaceId === space.id) closeDeleted();
  if ((!page && spaceId === space.id) || (page?.kind === "space" && page.id === space.id)) showPage({ kind: "all" });
  await refreshProjects();
  toast(`Removed ${space.name}.`);
}
