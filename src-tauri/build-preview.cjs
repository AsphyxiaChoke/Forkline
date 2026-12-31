"use strict";

// 兼容旧版手工调用入口：委托纯 PowerShell 打包脚本产出 Forkline.exe 便携包。
const path = require("node:path");
const { execFileSync } = require("node:child_process");

function main() {
  const root = path.resolve(__dirname, "..");
  const script = path.join(root, "scripts", "build-tauri-portable.ps1");
  const output = path.resolve(process.argv[2] || path.join(root, "dist", "tauri-portable"));
  const ps = process.env.SystemRoot
    ? path.join(process.env.SystemRoot, "System32", "WindowsPowerShell", "v1.0", "powershell.exe")
    : "powershell.exe";
  const args = ["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", script, "-OutputDir", output];
  if (process.argv.includes("--offline")) args.push("-Offline");
  execFileSync(ps, args, { cwd: root, stdio: "inherit", windowsHide: true });
}

try {
  main();
} catch (error) {
  console.error(error.message);
  process.exitCode = 1;
}
