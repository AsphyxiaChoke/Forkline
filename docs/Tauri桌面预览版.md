# Forkline Rust 桌面版（Windows x64）

自 `v1.1.0` 起，基于 Tauri v2 + Rust 后台的桌面版本正式转正为 **Forkline**（应用标识 `io.github.asphyxiachoke.forkline`），运行时与构建期均不依赖 Node.js，也不监听 15177 端口。

## 使用方式

### 便携版（推荐）
1. 在已安装 Git for Windows 和 Microsoft Edge WebView2 Runtime 的 Windows x64 电脑上，解压 `Forkline-v<version>-windows-x64-rust-portable.zip` 到任意可写目录。
2. 压缩包内仅包含单个 `Forkline.exe`（无需 `forkline-git-editor.exe` 或 `forkline-portable.json`），直接双击 `Forkline.exe` 即可启动。
3. 便携版以 `--features portable-default` 编译，默认将界面偏好、最近仓库、窗口状态及 WebView2 数据保存在同目录 `data/`（WebView2 缓存位于 `data/webview2`），移动文件夹或通过设置页一键便携升级时完整保留用户数据；同时兼容 `FORKLINE_DATA_DIR`、`FORKLINE_PORTABLE` 及同目录已有 `forkline-portable.json` 覆盖配置。

### 安装版
- 通过 `Forkline-Rust-Setup-<version>-windows-x64.exe` 安装到当前用户目录（零侧车，安装目录仅含 `Forkline.exe` 与卸载程序，卸载保留用户数据）。
- 安装版以默认非便携模式编译，复用 `%APPDATA%\forkline` 直接继承原 Electron 版偏好与最近仓库，WebView2 缓存隔离在 `%APPDATA%\forkline\webview2`。

## 核心能力与桌面特性

- **零 Node.js 与无监听端口**：界面资源内嵌主程序，通过 Tauri 受限 IPC 直连 Rust 仓库后台；独立 Web 版仍可通过 `start.cmd` 或 `Forkline.cmd` 单独运行。
- **原子单实例与二次启动切仓**：基于 Windows `CreateMutexW` + Named Pipe 按数据目录隔离单实例；再次运行并携带目录参数时自动唤起主窗口并切换仓库。
- **21/21 桌面桥接全对等**：支持 10 键原子偏好、最近仓库、5 档同步缩放与 `Ctrl+-/=/0` 快捷键、多屏防抖窗口状态记忆、Win32 DWM 原生标题栏跟随 6 套主题变色、8 MiB 纯内存崩溃草稿恢复、独立单例 `"file-editor"` 文件编辑器窗口（含脏关闭确认拦截）以及完整更新状态桥接。
- **安全与编码保障**：外链严格白名单（仅 `http://`/`https://` 由默认浏览器打开）；仓库级读写并发保护与控制面免锁；GBK/GB18030 仓库按行/按块暂存原始字节无损；启动前自动检测 WebView2 运行时注册表版本并给出中文指引。
- **真实更新检测与便携安全替换**：通过原生 WinHTTP 检测 GitHub Releases（10 分钟缓存 + 302 回退 + 逐跳官方域名白名单）；便携版支持 SHA-256 校验、防 Zip Slip 解压、PE 头校验、事务备份替换与失败自动回滚；安装版点击更新经外链白名单打开官方 Release 页面下载安装包。

## 零 Node.js 本地构建与打包

准备 Windows x64 环境下的 Rust MSVC 工具链、Visual Studio C++ 构建工具、Windows SDK 与 Git（**无需 Node.js**）：

```powershell
# 运行全工作区 Rust 单元测试与集成测试
cargo test --release --locked --workspace --manifest-path src-tauri/Cargo.toml

# 纯 PowerShell 构建便携目录、UTF-8 ZIP 与 .sha256
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/build-tauri-portable.ps1 -OutputDir dist/tauri-v1.1.0
```

脚本会校验 `tauri.conf.json` 与 `Cargo.toml` 版本一致，使用 `--features portable-default` 编译纯单文件 release 产物，校验 PE `MZ` 头，组装仅含单个 `Forkline.exe` 的 `Forkline/`，用 .NET `ZipFile` 硬断言 ZIP 有且仅有单个 `Forkline.exe` 条目，并生成 `Forkline-v<version>-windows-x64-rust-portable.zip` 与同名 `.sha256`。示例仓库数据已静态化在 `shared/sample-state.json`，仅当服务端示例结构变化时才需手工运行 `node src-tauri/repo-reader/sample.cjs` 刷新。

## CI 与发布

- `.github/workflows/rust-ci.yml`：PR 与 `main` 推送自动在 `windows-latest` 执行零生产 `.unwrap()`/`.expect()` 检查，以及默认安装模式与 `--features portable-default` 双配置的 `cargo test --locked --workspace --all-targets`、`cargo clippy -- -D warnings` 与 `cargo build --release --locked`。
- `.github/workflows/release-rust.yml`：发布 Release 或手动触发时自动完成双配置测试与 Clippy，构建并校验纯单文件 `Forkline-v<version>-windows-x64-rust-portable.zip`、零侧车 `Forkline-Rust-Setup-<version>-windows-x64.exe` 及各自 `.sha256`。
