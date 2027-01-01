import { Plus } from "lucide-react";
import { Button } from "@/components/ui/button";
import { PageHead, PageWrap } from "./common";
import { openProjectDialog } from "./ProjectMenu";
import { SpaceOverview } from "./RosterOverviews";

export function ProjectsPage() {
  return (
    <PageWrap>
      <PageHead title="Spaces">
        <Button variant="primary" onClick={() => openProjectDialog(null)}>
          <Plus />
          New Space
        </Button>
      </PageHead>
      <SpaceOverview />
    </PageWrap>
  );
}
