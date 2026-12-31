"use strict";
const svc=require("../../server/repository-state-service").createRepositoryStateService({
  getCurrentRepo:()=>null, submoduleService:{},
  worktreeService:{sha256Json:value=>require("crypto").createHash("sha256").update(JSON.stringify(value)).digest("hex")},
  laneColors:["#23c7b7", "#ff7a67", "#f0b85b", "#5ca9ff", "#9c7cff", "#6bd58c", "#f071b8"],operationLog:[],listRunningOperations:()=>[]
});
process.stdout.write(JSON.stringify(svc.sampleState()));
