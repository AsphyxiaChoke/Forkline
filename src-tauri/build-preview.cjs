"use strict";

const fs = require("node:fs");
const path = require("node:path");
const { execFileSync } = require("node:child_process");
const { getPath7za } = require("app-builder-lib/out/toolsets/7zip");

async function main() {
  const root = path.resolve(__dirname, "..");
  const output = path.resolve(process.argv[2] || path.join(root, "dist", "tauri-preview"));
  if (fs.existsSync(output)) throw new Error("输出目录已存在，请指定新目录：" + output);

  const build = execFileSync("cargo", ["build", "--workspace", "--release", "--locked", "--message-format=json-render-diagnostics"], {
    cwd: __dirname, encoding: "utf8", stdio: ["ignore", "pipe", "inherit"], windowsHide: true, maxBuffer: 4 * 1024 * 1024,
  });
  const artifacts = build.trim().split("\n").map(line => JSON.parse(line));
  const binary = artifacts.find(item => item.target?.name === "forkline-preview" && item.executable);
  if (!binary) throw new Error("未找到预览版可执行文件。");

  const editor = artifacts.find(item => item.target?.name === "forkline-git-editor" && item.executable);
  if (!editor) throw new Error("未找到 Git 历史编辑助手。");
  const folder = path.join(output, "Forkline-Preview");
  fs.mkdirSync(folder, { recursive: true });
  fs.copyFileSync(binary.executable, path.join(folder, "Forkline-Preview.exe"));
  fs.copyFileSync(editor.executable, path.join(folder, "forkline-git-editor.exe"));

  const archive = path.join(output, "Forkline-Preview-windows-x64.zip");
  execFileSync(await getPath7za(), ["a", "-tzip", "-mx=9", archive, "."], {
    cwd: folder, stdio: "inherit", windowsHide: true,
  });
  console.log(archive);
}

main().catch(error => {
  console.error(error.message);
  process.exitCode = 1;
});
