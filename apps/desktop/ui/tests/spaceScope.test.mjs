import assert from "node:assert/strict";
import { beforeEach, test } from "node:test";
import { backend } from "./support/backend.mjs";
import { workspacePage } from "../src/store/projectPage.ts";
import { workspaceMemoryFile } from "../src/store/projectMemory.ts";
import { workspaceArtifacts } from "../src/store/artifacts.ts";
import { workspaceScope, workspaceKey } from "../src/lib/workspace.ts";
import { fileState, loadEdits, useStudio } from "../src/store/studio.ts";
import { loadExperiments, useXp } from "../src/store/experiments.ts";
import { loadAssessments, useAsm } from "../src/store/security.ts";
import { useApp } from "../src/store/app/state.ts";
import { removeSpace } from "../src/store/app/spaces.ts";
import { answerConfirm } from "../src/store/app/helpers.ts";
import { folderForNew, setFolder } from "../src/store/terminal.ts";

beforeEach(() => {
  backend.reset();
  useApp.setState({ spaceId: null, projectId: null });
});

test("explicit resource scope uses independent routes even for identical owner ids", async () => {
  backend.answer("space_page", "space");
  backend.answer("project_page", "project");
  const file = workspaceMemoryFile({ space: "same" }, "note.md");
  assert.equal(await file.read(), "space");
  await file.write("update");
  assert.equal(await workspacePage({ project: "same" }, "memory_read", { path: "note.md" }), "project");
  assert.deepEqual(backend.sent("space_page"), [
    { action: "memory_read", args: { path: "note.md", space: "same" } },
    { action: "memory_save", args: { path: "note.md", text: "update", space: "same" } },
  ]);
  assert.deepEqual(backend.sent("project_page"), [
    { action: "memory_read", args: { path: "note.md", project: "same" } },
  ]);
  backend.answer("artifacts", { artifacts: [] });
  await workspaceArtifacts({ space: "same" });
  await workspaceArtifacts({ project: "same" });
  assert.deepEqual(backend.sent("artifacts"), [
    { action: "space", args: { space: "same" } },
    { action: "project", args: { project: "same" } },
  ]);
});

test("Studio, Research and Security receive the actual owner, not a synthetic project ID", async () => {
  useApp.setState({ spaceId: "same" });
  backend.answer("studio", {});
  backend.answer("experiments", { experiments: [] });
  backend.answer("security", { assessments: [], findings: [], targets: [] });
  await fileState("media.mp4");
  await loadExperiments();
  await loadAssessments();
  assert.deepEqual(backend.sent("studio"), [{ action: "state", args: { file: "media.mp4", space: "same" } }]);
  assert.deepEqual(backend.sent("experiments"), [{ action: "list", args: { space: "same" } }]);
  assert.deepEqual(backend.sent("security"), [{ action: "assessments", args: { space: "same" } }]);
  useApp.setState({ spaceId: null, projectId: "same" });
  await fileState("legacy.mp4");
  assert.deepEqual(backend.sent("studio").at(-1), { action: "state", args: { file: "legacy.mp4", project: "same" } });
  assert.notEqual(
    workspaceKey({ spaceId: "same", projectId: null }),
    workspaceKey({ spaceId: null, projectId: "same" }),
  );
  assert.deepEqual(workspaceScope({ spaceId: null, projectId: null }), null);
});

test("terminal cwd reuse remains isolated between distinct Space and legacy Project owners", () => {
  setFolder(101, "/space/folder");
  const state = { active: 101, list: [{ id: 101, space: "same" }] };
  assert.equal(folderForNew(null, state, "same"), "/space/folder");
  assert.equal(folderForNew("same", state, null), null);
  assert.equal(folderForNew(null, state, "other"), null);
});

test("a pending old-workspace response cannot repopulate caches after a Space owner switch", async () => {
  useApp.setState({ spaceId: "A", projectId: null });
  const pending = {};
  backend.answer(
    "studio",
    () =>
      new Promise((resolve) => {
        pending.studio = resolve;
      }),
  );
  backend.answer(
    "experiments",
    () =>
      new Promise((resolve) => {
        pending.research = resolve;
      }),
  );
  backend.answer(
    "security",
    () =>
      new Promise((resolve) => {
        pending.security = resolve;
      }),
  );
  const a = loadEdits(),
    b = loadExperiments(),
    c = loadAssessments();
  await Promise.resolve();
  useApp.setState({ spaceId: "B", projectId: null });
  pending.studio({ edits: [{ folder: "secret-A" }] });
  pending.research({ experiments: [{ id: "secret-A" }] });
  pending.security({ assessments: [{ id: "secret-A" }] });
  await Promise.all([a, b, c]);
  assert.equal(useStudio.getState().edits, null);
  assert.equal(useXp.getState().list, null);
  assert.equal(useAsm.getState().work, null);
  assert.equal(useStudio.getState().project, "space:B");
});

test("owner arguments cannot be overridden by a resource request", async () => {
  await assert.rejects(workspacePage({ space: "A" }, "memory", { project: "B" }), /ownership/);
  assert.deepEqual(backend.sent("space_page"), []);
  assert.throws(() => workspaceScope({ spaceId: "A", projectId: "B" }), /both Space and Project/);
});

test("removing a Space discloses hidden retained conversations and clears only its active UI owner", async () => {
  const space = { id: "A", name: "A" };
  useApp.setState({ spaceId: "A", projectId: null, worker: 42, sessionId: "A-chat", page: null, spaces: [space] });
  backend.answer("list_spaces", []);
  backend.answer("list_projects", []);
  backend.answer("list_bots", []);
  backend.answer("list_sessions", []);
  backend.answer("list_sections", []);
  const declined = removeSpace(space);
  assert.match(useApp.getState().confirm.text, /conversations will be removed from the app’s lists/);
  answerConfirm(false);
  await declined;
  assert.deepEqual(backend.sent("remove_space"), []);
  const accepted = removeSpace(space);
  answerConfirm(true);
  await accepted;
  assert.deepEqual(backend.sent("remove_space"), [{ id: "A" }]);
  assert.equal(useApp.getState().spaceId, null);
  assert.equal(useApp.getState().projectId, null);
  assert.equal(useApp.getState().worker, 0);
  assert.deepEqual(useApp.getState().page, { kind: "all" });
});
