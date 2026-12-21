// Run with `npm test`. The Changes view's staging and commit box (store/git.ts) against a stand-in backend.
import { test, beforeEach } from "node:test";
import assert from "node:assert/strict";
import { backend } from "./support/backend.mjs";
import { useReview } from "../src/store/compare.ts";
import {
  aiMessage,
  aiStage,
  commit,
  entryOf,
  lineAction,
  lineState,
  loadLines,
  pull,
  redo,
  switchBranch,
  undo,
  takeSide,
  toggleLine,
  refreshStatus,
  setAmend,
  setMessage,
  stage,
  together,
  unstage,
  useGit,
} from "../src/store/git.ts";

const status = {
  branch: "main",
  head: "abc",
  upstream: null,
  ahead: 0,
  behind: 0,
  files: [
    { path: "new.txt", old_path: "old.txt", staged: "all", untracked: false, conflicted: false },
    { path: "a.txt", staged: "some", untracked: false, conflicted: false },
  ],
};

const actions = () => backend.sent("review").map((a) => a.action);
const argsOf = (action) =>
  backend
    .sent("review")
    .filter((a) => a.action === action)
    .map((a) => a.args);

beforeEach(async () => {
  backend.reset();
  backend.answer("review", ({ action }) => {
    if (action === "status") return status;
    if (action === "last_message") return "Last one";
    if (action === "line_states") return { unstaged_adds: [3], staged_dels: [7] };
    if (action === "commit")
      return {
        commit: "f".repeat(40),
        short: "fffffff",
        amend: false,
        pushed: null,
        record: { kind: "head", before: "a", after: "f", mode: "soft", label: "commit" },
      };
    if (action === "ai_message") return "Write the message";
    if (action === "ai_stage") return { staged: 1, of: 3 };
    if (action === "stashes") return [{ index: 0, message: "On main: wip", date: 1 }];
    return null;
  });
  useReview.setState({ folder: "/repo", ready: true });
  useGit.setState({ status: null, busy: null, message: "", amend: false, done: [], undone: [] });
  await refreshStatus();
});

test("the status says how much of each file is staged", () => {
  assert.equal(entryOf("a.txt").staged, "some");
  assert.equal(entryOf("missing.txt"), undefined);
});

test("staging a renamed file sends both of its paths, in the session's folder", async () => {
  await unstage(["new.txt"]);
  await stage(["a.txt"]);
  assert.deepEqual(argsOf("unstage")[0], { folder: "/repo", paths: ["new.txt", "old.txt"] });
  assert.deepEqual(argsOf("stage")[0].paths, ["a.txt"]);
  // Each change reads the status again.
  assert.ok(actions().filter((a) => a === "status").length >= 3);
});

test("a commit sends the message and clears the box", async () => {
  setMessage("Fix the thing");
  await commit(true);
  assert.deepEqual(argsOf("commit")[0], { folder: "/repo", message: "Fix the thing", amend: false, push: true });
  assert.equal(useGit.getState().message, "");
});

test("amend starts from the last commit's message, but keeps one already written", async () => {
  await setAmend(true);
  assert.equal(useGit.getState().message, "Last one");
  await setAmend(false);
  setMessage("Mine");
  await setAmend(true);
  assert.equal(useGit.getState().message, "Mine");
});

test("a folder's box is ticked only when all of it is staged", () => {
  assert.equal(together(["all", "all"]), "all");
  assert.equal(together(["all", "none"]), "some");
  assert.equal(together(["some"]), "some");
  assert.equal(together(["none", undefined]), "none");
  assert.equal(together([]), "none");
});

test("a partly staged file's lines say which are staged", async () => {
  const add = (n) => ({ kind: "add", new: n, text: "" });
  const del = (n) => ({ kind: "del", old: n, text: "" });
  const f = { path: "a.txt", status: "modified", additions: 2, deletions: 2, binary: false };
  assert.equal(lineState("a.txt", add(3)), null); // not read yet
  await loadLines(f);
  assert.deepEqual(argsOf("line_states")[0], { folder: "/repo", path: "a.txt", old_path: null });
  assert.equal(lineState("a.txt", add(3)), "unstaged");
  assert.equal(lineState("a.txt", add(4)), "staged");
  assert.equal(lineState("a.txt", del(7)), "staged");
  assert.equal(lineState("a.txt", del(8)), "unstaged");
  assert.equal(lineState("a.txt", { kind: "context", old: 1, new: 1, text: "" }), null);
  // A file staged whole needs no reading.
  assert.equal(lineState("new.txt", add(1)), "staged");
});

test("Shift+click stages every changed line from the last one clicked", async () => {
  const f = { path: "a.txt", status: "modified", additions: 2, deletions: 2, binary: false };
  await loadLines(f);
  const lines = [
    { kind: "del", old: 8, text: "" },
    { kind: "add", new: 2, text: "" },
    { kind: "add", new: 3, text: "" },
  ];
  toggleLine(f, lines[0], false, lines);
  await new Promise((r) => setTimeout(r, 10));
  assert.deepEqual(argsOf("stage_lines")[0], { folder: "/repo", path: "a.txt", old_path: null, adds: [], dels: [8] });
  await loadLines(f);
  toggleLine(f, lines[2], true, lines);
  await new Promise((r) => setTimeout(r, 10));
  assert.deepEqual(argsOf("stage_lines")[1].adds, [2, 3]);
  assert.deepEqual(argsOf("stage_lines")[1].dels, [8]);
});

test("pulls, switches and settles conflicts in the session's folder", async () => {
  await pull("rebase");
  await switchBranch("origin/side");
  await takeSide(["f.txt"], "theirs");
  assert.deepEqual(argsOf("pull")[0], { folder: "/repo", how: "rebase" });
  assert.deepEqual(argsOf("switch")[0], { folder: "/repo", name: "origin/side" });
  assert.deepEqual(argsOf("take_side")[0], { folder: "/repo", paths: ["f.txt"], side: "theirs" });
});

test("a commit can be undone and redone with the record it answered", async () => {
  setMessage("Undo me");
  await commit(false);
  assert.equal(useGit.getState().done.length, 1);
  assert.deepEqual(useGit.getState().stashes, [{ index: 0, message: "On main: wip", date: 1 }]);
  await undo();
  assert.equal(argsOf("undo")[0].record.label, "commit");
  assert.equal(useGit.getState().done.length, 0);
  assert.equal(useGit.getState().undone.length, 1);
  await redo();
  assert.equal(argsOf("redo")[0].record.after, "f");
  assert.equal(useGit.getState().done.length, 1);
});

test("AI help writes the commit message and stages by description", async () => {
  await aiMessage();
  assert.equal(useGit.getState().message, "Write the message");
  assert.ok(await aiStage("the parser fix"));
  assert.deepEqual(argsOf("ai_stage")[0], { folder: "/repo", message: "the parser fix" });
});

test("lines of a file with a conflict are never staged one by one", async () => {
  useGit.setState({
    status: { ...status, files: [{ path: "c.txt", staged: "none", untracked: false, conflicted: true }] },
  });
  const f = { path: "c.txt", status: "modified", additions: 3, deletions: 0, binary: false };
  await lineAction(f, "stage", [{ kind: "add", new: 1, text: "<<<<<<< HEAD" }]);
  assert.equal(argsOf("stage_lines").length, 0);
});
