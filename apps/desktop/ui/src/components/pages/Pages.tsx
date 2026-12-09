import { useApp } from "@/store/app";
import { BookmarksPage } from "./BookmarksPage";
import { ExtensionsPage } from "./ExtensionsPage";
import { ProjectPage } from "./ProjectPage";
import { ProjectsPage } from "./ProjectsPage";

// The page in the main column instead of the chat: all projects, one project, the bookmarks, or plugins and skills.
export function Pages() {
  const page = useApp((s) => s.page);
  const project = useApp((s) => (s.page?.kind === "project" ? s.projects.find((p) => p.id === (s.page as { id: string }).id) : undefined));
  if (page?.kind === "bookmarks") return <BookmarksPage />;
  if (page?.kind === "extensions") return <ExtensionsPage />;
  if (page?.kind === "project" && project) return <ProjectPage p={project} />;
  return <ProjectsPage />;
}
