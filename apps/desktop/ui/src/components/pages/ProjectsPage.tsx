import { Plus } from "lucide-react";
import { Button } from "@/components/ui/button";
import { PageHead, PageWrap } from "./common";
import { openSpaceDialog } from "./ProjectMenu";
import { SpaceOverview } from "./RosterOverviews";

export function ProjectsPage() {
  return (
    <PageWrap>
      <PageHead title="Spaces">
        <Button variant="primary" onClick={() => openSpaceDialog(null)}>
          <Plus />
          New Space
        </Button>
      </PageHead>
      <SpaceOverview />
    </PageWrap>
  );
}
