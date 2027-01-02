import { test } from "node:test";
import assert from "node:assert/strict";
import { activityLine, toolActivity } from "../src/lib/activity.ts";

test("no tool means the turn waits for the model", () => {
  assert.equal(activityLine(null), "Waiting for the model");
  assert.equal(activityLine({}), "Waiting for the model");
});

test("shell activity is conservative and never echoes arbitrary command text", () => {
  assert.equal(toolActivity("bash", { command: "npm test" }), "Running tests");
  assert.equal(toolActivity("bash", { command: "npm test && curl -H 'Authorization: hi'" }), "Running commands");
  assert.equal(toolActivity("bash", { command: "curl -H 'Authorization: private'" }), "Running commands");
  assert.equal(toolActivity("bash", {}), "Running commands");
});

test("browser and preparation do not leak URL, typed text or skill arguments", () => {
  assert.equal(toolActivity("bash", { command: "browser open https://example.com/a" }), "Using the browser");
  assert.equal(toolActivity("bash", { command: "browser type username PRIVATE" }), "Using the browser");
  assert.equal(toolActivity("load_skill", { name: "private" }), "Preparing tools");
  assert.equal(toolActivity("update_plan", { steps: [] }), "Updating the plan");
  assert.equal(toolActivity("start_thread", { task: "x" }), "Coordinating work");
});

test("connector activity does not infer actions from arbitrary names or dump payloads", () => {
  assert.equal(toolActivity("files__read_file", { path: "/repo/secret" }), "Using a connected tool");
  assert.equal(toolActivity("docs__search", { query: "private query" }), "Using a connected tool");
  assert.equal(toolActivity("unknown", { command: "sensitive" }), "Using a tool");
});
