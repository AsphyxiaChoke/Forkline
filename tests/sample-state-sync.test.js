"use strict";

const assert = require("node:assert/strict");
const crypto = require("node:crypto");
const fs = require("node:fs");
const path = require("node:path");
const test = require("node:test");
const { createRepositoryStateService } = require("../server/repository-state-service");

const root = path.resolve(__dirname, "..");

test("shared/sample-state.json matches repository-state-service sampleState and Rust build.rs requires no Node.js", () => {
  const sampleFile = path.join(root, "shared", "sample-state.json");
  assert.equal(fs.existsSync(sampleFile), true, "shared/sample-state.json must exist");
  const committed = JSON.parse(fs.readFileSync(sampleFile, "utf8"));

  const svc = createRepositoryStateService({
    getCurrentRepo: () => null,
    submoduleService: {},
    worktreeService: {
      sha256Json: (value) => crypto.createHash("sha256").update(JSON.stringify(value)).digest("hex"),
    },
    laneColors: ["#23c7b7", "#ff7a67", "#f0b85b", "#5ca9ff", "#9c7cff", "#6bd58c", "#f071b8"],
    operationLog: [],
    listRunningOperations: () => [],
  });

  const normalizeDynamic = (state) => ({
    ...state,
    runningOperations: (state.runningOperations || []).map((op) => ({
      ...op,
      startedAt: 0,
    })),
  });

  assert.deepEqual(normalizeDynamic(committed), normalizeDynamic(svc.sampleState()));
  for (const op of committed.runningOperations || []) {
    assert.equal(Number.isFinite(op.startedAt) && op.startedAt > 0, true);
  }

  const buildRs = fs.readFileSync(path.join(root, "src-tauri", "repo-reader", "build.rs"), "utf8");
  assert.match(buildRs, /shared\/sample-state\.json/);
  assert.doesNotMatch(buildRs, /Command::new\(\s*"node"\s*\)/);
});
