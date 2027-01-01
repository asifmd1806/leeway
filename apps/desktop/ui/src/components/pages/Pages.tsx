import { Button } from "@/components/ui/button";
import { Plus } from "lucide-react";
import { ReviewPage } from "@/components/review/ReviewPage";
import { newChatInFolder, useApp } from "@/store/app";
import { useSched } from "@/store/schedules";
import { BookmarksPage } from "./BookmarksPage";
import { BotPage } from "./BotPage";
import { BotsPage } from "./BotsPage";
import { ProjectPage, SpacePage } from "./ProjectPage";
import { ProjectsPage } from "./ProjectsPage";
import { SchedulePage, SchedulesPage } from "./SchedulesPage";

// The page in the main column instead of the chat: all projects, one project, the bots, the scheduled sessions or one schedule,
// the bookmarks, or the review of the session's changes. Each page fades in as it opens.
export function Pages() {
  const page = useApp((s) => s.page);
  const key = page ? `${page.kind}:${"id" in page ? page.id : ""}:${"view" in page ? page.view : ""}` : "all";
  return (
    <div key={key} className="enter-fade flex min-h-0 min-w-0 flex-1 flex-col">
      <PageBody />
    </div>
  );
}

function PageBody() {
  const page = useApp((s) => s.page);
  const project = useApp((s) =>
    s.page?.kind === "project" ? s.projects.find((p) => p.id === (s.page as { id: string }).id) : undefined,
  );
  const space = useApp((s) =>
    s.page?.kind === "space" ? s.spaces.find((p) => p.id === (s.page as { id: string }).id) : undefined,
  );
  const bot = useApp((s) =>
    s.page?.kind === "bot" ? s.bots.find((b) => b.id === (s.page as { id: string }).id) : undefined,
  );
  const schedule = useSched((s) => (page?.kind === "schedule" ? s.list.find((x) => x.id === page.id) : undefined));
  const loaded = useSched((s) => s.loaded);
  if (page?.kind === "chats")
    return (
      <div className="flex flex-1 flex-col items-center justify-center gap-3 text-center">
        <h1 className="m-0 text-page-title">Chats</h1>
        <p className="m-0 text-text-3">Select a chat from the list or start a new one.</p>
        <Button variant="primary" onClick={() => void newChatInFolder()}>
          <Plus />
          New chat
        </Button>
      </div>
    );
  if (page?.kind === "bots") return <BotsPage />;
  if (page?.kind === "bot")
    return bot ? <BotPage key={`${bot.id}:${page.tab ?? ""}`} b={bot} tab={page.tab} /> : <BotsPage />;
  if (page?.kind === "scheduled") return <SchedulesPage />;
  if (page?.kind === "schedule") return schedule ? <SchedulePage s={schedule} /> : loaded ? <SchedulesPage /> : null;
  if (page?.kind === "bookmarks") return <BookmarksPage />;
  if (page?.kind === "review") return <ReviewPage />;
  if (page?.kind === "space" && space) return <SpacePage p={space} />;
  if (page?.kind === "project" && project) return <ProjectPage p={project} />;
  return <ProjectsPage />;
}
