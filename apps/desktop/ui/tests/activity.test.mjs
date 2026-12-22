// Run with `npm test` (Node 22 strips the TypeScript types itself).
import { test } from "node:test";
import assert from "node:assert/strict";
import { activityLine, toolActivity } from "../src/lib/activity.ts";

test("no tool means the turn waits for the model", () => {
  assert.equal(activityLine(null), "Waiting for the model");
  assert.equal(activityLine({}), "Waiting for the model");
});

test("a command is named, cut to one short line", () => {
  assert.equal(toolActivity("bash", { command: "npm test" }), "Running npm test");
  assert.equal(toolActivity("bash", {}), "Running a command");
  const long = toolActivity("bash", { command: `cargo test -p leeway-core ${"x".repeat(100)}\necho done` });
  assert.ok(long.length <= 68 && long.endsWith("…"));
});

test("pages, skills and Leeway's own tools say what they do", () => {
  assert.equal(toolActivity("bash", { command: "browser open https://example.com/a?b=c" }), "Opening example.com");
  assert.equal(toolActivity("bash", { command: "browser open example.com" }), "Opening example.com");
  assert.equal(toolActivity("bash", { command: "browser snapshot" }), "Reading the page");
  assert.equal(toolActivity("load_skill", { name: "pdf" }), "Loading the pdf skill");
  assert.equal(toolActivity("update_plan", { steps: [] }), "Updating the plan");
  assert.equal(toolActivity("start_thread", { task: "x" }), "Starting a thread");
});

test("a connector's tool is read from its name and arguments", () => {
  assert.equal(toolActivity("files__read_file", { path: "/repo/src/main.rs" }), "Reading main.rs");
  assert.equal(toolActivity("files__write_file", { path: "notes/plan.md", content: "…" }), "Writing plan.md");
  assert.equal(toolActivity("files__edit_file", { file_path: "a/b.ts" }), "Editing b.ts");
  assert.equal(toolActivity("docs__search", { query: "rate limits" }), "Searching for “rate limits”");
  assert.equal(toolActivity("web__fetch", { url: "https://docs.rs/serde" }), "Fetching docs.rs");
  assert.equal(toolActivity("tickets__create_issue", { title: "Bug" }), "Using create issue");
});
