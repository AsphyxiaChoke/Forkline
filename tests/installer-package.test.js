"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const test = require("node:test");

const root = path.resolve(__dirname, "..");
const pkg = JSON.parse(fs.readFileSync(path.join(root, "package.json"), "utf8"));
const lock = JSON.parse(fs.readFileSync(path.join(root, "package-lock.json"), "utf8"));
const workflow = fs.readFileSync(path.join(root, ".github", "workflows", "release-installer.yml"), "utf8");
const installerInclude = fs.readFileSync(path.join(root, "electron", "installer.nsh"), "utf8");

test("Windows installer is per-user, assisted, x64, and creates standard shortcuts", () => {
  assert.equal(pkg.version, "1.1.0");
  assert.equal(pkg.devDependencies.electron, "^43.4.1");
  assert.equal(lock.version, pkg.version);
  assert.equal(lock.packages[""].version, pkg.version);
  assert.equal(lock.packages["node_modules/electron"].version, "43.4.1");
  assert.equal(pkg.description, "中文 Git 可视化管理工具");
  assert.equal(pkg.author, "AsphyxiaChoke");
  assert.equal(pkg.scripts["build:installer"], "electron-builder --win nsis --x64 --publish never");
  assert.equal(pkg.build.appId, "io.github.asphyxiachoke.forkline");
  assert.equal(pkg.build.win.target[0].target, "nsis");
  assert.deepEqual(pkg.build.win.target[0].arch, ["x64"]);
  assert.equal(pkg.build.win.artifactName, "Forkline-Setup-${version}-windows-x64.${ext}");
  assert.equal(pkg.build.nsis.oneClick, false);
  assert.equal(pkg.build.nsis.perMachine, false);
  assert.equal(pkg.build.nsis.allowElevation, false);
  assert.equal(pkg.build.nsis.include, "electron/installer.nsh");
  assert.match(installerInclude, /!macro\s+customInstallMode\s*\r?\n\s*StrCpy\s+\$isForceCurrentInstall\s+"1"\s*\r?\n!macroend/);
  assert.equal(pkg.build.nsis.allowToChangeInstallationDirectory, true);
  assert.equal(pkg.build.nsis.createDesktopShortcut, "always");
  assert.equal(pkg.build.nsis.createStartMenuShortcut, true);
  assert.equal(pkg.build.nsis.deleteAppDataOnUninstall, false);
  assert.equal(pkg.build.compression, "maximum");
  assert.deepEqual(pkg.build.electronLanguages, ["zh-CN", "en-US"]);
  assert.equal(pkg.scripts["build:desktop-portable"], "node scripts/build-electron-portable.js");
});

test("v0.4.24 manual retry restores the tag after borrowing only corrected test harnesses", () => {
  assert.match(workflow, /name: Use corrected v0\.4\.24 native drag harness\s+if: github\.event_name == 'workflow_dispatch' && steps\.release\.outputs\.tag == 'v0\.4\.24'\s+shell: pwsh\s+run: git restore --source='\$\{\{ github\.sha \}\}' --worktree -- tests\/helpers\/layout-drag\.js tests\/browser-performance\.test\.js/);
  assert.match(workflow, /name: Restore v0\.4\.24 native drag harness\s+if: always\(\) && github\.event_name == 'workflow_dispatch' && steps\.release\.outputs\.tag == 'v0\.4\.24'\s+shell: pwsh\s+run: git restore --worktree -- tests\/helpers\/layout-drag\.js tests\/browser-performance\.test\.js/);
  assert.ok(workflow.indexOf('Restore v0.4.24 native drag harness') < workflow.indexOf('Build unsigned Windows x64 installer'));
});

test("installer release workflow publishes updater metadata and checksums", () => {
  assert.match(workflow, /release:\s*\r?\n\s*types:\s*\[published\]/);
  assert.match(workflow, /ref:\s*\$\{\{ steps\.release\.outputs\.tag \}\}/);
  assert.match(workflow, /npm\.cmd ci/);
  assert.match(workflow, /name:\s*Install Electron test runtime[\s\S]*?node node_modules\/electron\/install\.js[\s\S]*?Test-Path -LiteralPath \$electron -PathType Leaf/);
  assert.match(workflow, /name:\s*Use corrected release browser regression harness[\s\S]*?github\.event_name == 'workflow_dispatch' && \(steps\.release\.outputs\.tag == 'v0\.4\.1' \|\| steps\.release\.outputs\.tag == 'v0\.4\.3' \|\| steps\.release\.outputs\.tag == 'v0\.4\.22'\)[\s\S]*?git restore --source='\$\{\{ github\.sha \}\}' --worktree -- tests\/browser-performance\.test\.js/);
  assert.match(workflow, /name:\s*Run automated tests[\s\S]*?TEMP:\s*\$\{\{ runner\.temp \}\}[\s\S]*?TMP:\s*\$\{\{ runner\.temp \}\}[\s\S]*?Where-Object \{ \$_\.Name -notin @\('browser-performance\.test\.js', 'electron-file-editor-performance\.test\.js'\) \}[\s\S]*?node --test --test-concurrency=1 \$tests/);
  assert.match(workflow, /name:\s*Run Chromium performance regression[\s\S]*?FORKLINE_BROWSER_PERFORMANCE_SCALE:\s*'3'[\s\S]*?node --test --test-concurrency=1 tests\/browser-performance\.test\.js/);
  assert.match(workflow, /name:\s*Run Electron editor regression[\s\S]*?node --test --test-concurrency=1 tests\/electron-file-editor-performance\.test\.js/);
  assert.match(workflow, /name:\s*Restore release-tag browser regression harness[\s\S]*?always\(\)[\s\S]*?steps\.release\.outputs\.tag == 'v0\.4\.22'[\s\S]*?git restore --worktree -- tests\/browser-performance\.test\.js/);
  assert.match(workflow, /CSC_IDENTITY_AUTO_DISCOVERY/);
  assert.match(workflow, /npm\.cmd run build:installer/);
  assert.match(workflow, /Forkline-Setup-\*-windows-x64\.exe\.blockmap/);
  assert.match(workflow, /Forkline-Setup-\*-windows-x64\.exe\.sha256/);
  assert.match(workflow, /dist\/installer\/latest\.yml/);
  assert.match(workflow, /gh release upload/);
  assert.match(workflow, /npm\.cmd run build:desktop-portable/);
  assert.match(workflow, /dist\/desktop-portable\/Forkline-v\*-windows-x64-portable\.zip/);
  assert.doesNotMatch(workflow, /--clobber/);
});

test("Rust desktop packaging enforces single-file Forkline.exe for portable ZIP and NSIS installer", () => {
  const tauriCargo = fs.readFileSync(path.join(root, "src-tauri", "Cargo.toml"), "utf8");
  const tauriConf = JSON.parse(fs.readFileSync(path.join(root, "src-tauri", "tauri.conf.json"), "utf8"));
  const portableScript = fs.readFileSync(path.join(root, "scripts", "build-tauri-portable.ps1"), "utf8");
  const rustCi = fs.readFileSync(path.join(root, ".github", "workflows", "rust-ci.yml"), "utf8");
  const releaseRust = fs.readFileSync(path.join(root, ".github", "workflows", "release-rust.yml"), "utf8");
  const releaseNote = fs.readFileSync(path.join(root, "docs", "RELEASE_v1.1.0.md"), "utf8");

  assert.equal(tauriConf.version, pkg.version);
  assert.equal(tauriConf.mainBinaryName, "Forkline");
  assert.equal(tauriConf.bundle?.externalBin, undefined);
  assert.equal(fs.existsSync(path.join(root, "src-tauri", "tauri.nsis.conf.json")), false);
  assert.equal(fs.existsSync(path.join(root, "src-tauri", "backend", "src", "bin", "forkline-git-editor.rs")), false);

  assert.match(tauriCargo, /portable-default\s*=/);
  assert.match(portableScript, /"--features",\s*\r?\n\s*"portable-default"/);
  assert.match(portableScript, /ZipFile\]::OpenRead\(\$zipPath\)/);
  assert.match(portableScript, /\$entries\.Count -ne 1 -or \$entries\[0\] -cne "Forkline\.exe"/);
  assert.doesNotMatch(portableScript, /forkline-git-editor/);
  assert.doesNotMatch(portableScript, /forkline-portable\.json/);

  assert.match(rustCi, /cargo test --locked --workspace --all-targets --manifest-path src-tauri\/Cargo\.toml/);
  assert.match(rustCi, /cargo test --locked --workspace --all-targets --features portable-default --manifest-path src-tauri\/Cargo\.toml/);
  assert.match(rustCi, /cargo clippy --locked --workspace --all-targets --manifest-path src-tauri\/Cargo\.toml -- -D warnings/);
  assert.match(rustCi, /cargo clippy --locked --workspace --all-targets --features portable-default --manifest-path src-tauri\/Cargo\.toml -- -D warnings/);

  assert.match(releaseRust, /cargo test --locked --workspace --all-targets --features portable-default --manifest-path src-tauri\/Cargo\.toml/);
  assert.match(releaseRust, /cargo clippy --locked --workspace --all-targets --features portable-default --manifest-path src-tauri\/Cargo\.toml -- -D warnings/);
  assert.match(releaseRust, /\$entries\.Count -ne 1 -or \$entries\[0\] -cne 'Forkline\.exe'/);
  assert.match(releaseRust, /cargo tauri build --bundles nsis -- --locked/);
  assert.match(releaseRust, /gh release upload \$tag --clobber @toUpload/);
  assert.doesNotMatch(releaseRust, /forkline-git-editor/);
  assert.doesNotMatch(releaseRust, /src-tauri\/binaries/);
  assert.doesNotMatch(releaseRust, /tauri\.nsis\.conf\.json/);

  assert.match(releaseNote, /纯单文件/);
  assert.match(releaseNote, /--forkline-internal-git-editor/);
  assert.match(releaseNote, /portable-default/);
});
