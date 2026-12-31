"use strict";

// 仅用于开发期手动刷新 shared/sample-state.json；Rust 构建期不再调用 Node.js。
const fs = require("node:fs");
const path = require("node:path");
const crypto = require("node:crypto");

const svc = require("../../server/repository-state-service").createRepositoryStateService({
  getCurrentRepo: () => null,
  submoduleService: {},
  worktreeService: {
    sha256Json: (value) => crypto.createHash("sha256").update(JSON.stringify(value)).digest("hex"),
  },
  laneColors: ["#23c7b7", "#ff7a67", "#f0b85b", "#5ca9ff", "#9c7cff", "#6bd58c", "#f071b8"],
  operationLog: [],
  listRunningOperations: () => [],
});

const payload = svc.sampleState();
if (process.argv.includes("--stdout")) {
  process.stdout.write(JSON.stringify(payload));
} else {
  const target = path.resolve(__dirname, "..", "..", "shared", "sample-state.json");
  fs.mkdirSync(path.dirname(target), { recursive: true });
  fs.writeFileSync(target, JSON.stringify(payload, null, 2) + "\n", "utf8");
  process.stdout.write(target + "\n");
}
