// Run with `npm test`. The Changes view's staging and commit box (store/git.ts) against a stand-in backend.
import { test, beforeEach } from "node:test";
import assert from "node:assert/strict";
import { backend } from "./support/backend.mjs";
import { useReview } from "../src/store/compare.ts";
import {
  commit,
  entryOf,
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
    if (action === "commit") return { commit: "f".repeat(40), short: "fffffff", amend: false, pushed: null };
    return null;
  });
  useReview.setState({ folder: "/repo", ready: true });
  useGit.setState({ status: null, busy: null, message: "", amend: false });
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
