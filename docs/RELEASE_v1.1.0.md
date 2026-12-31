# Forkline v1.1.0

Forkline Rust（Tauri v2）桌面版正式转正为纯单文件可执行程序 `Forkline.exe`（标识符 `io.github.asphyxiachoke.forkline`），彻底合并原 `forkline-git-editor.exe` 侧车并移除便携版对 `forkline-portable.json` 的强制依赖，实现与 Electron 版 `window.forklineDesktop` 21/21 桌面桥接全对等、零 Node.js 构建与运行、真实 GitHub Release 联网检测与便携版 SHA-256 校验安全替换升级。

## 主要变化

### 1. 纯单文件 `Forkline.exe` 架构与安全/稳定性加固（P0）
- **历史编辑助手零侧车自调度**：将原 `forkline-git-editor` 核心逻辑收口至 `forkline-repo-reader::git_editor` 并在 `Forkline.exe` 入口最前端（早于单实例互斥锁、数据目录创建、WebView2 预检与 GUI 初始化）识别 `--forkline-internal-git-editor` 参数静默执行；交互式变基与队列历史编辑不再需要独立 `forkline-git-editor.exe`。
- **便携版纯单文件零配置启动**：通过编译期特性 `portable-default` 构建便携版，压缩包解压后仅包含单个 `Forkline.exe`（无需 `forkline-portable.json`），默认自动将数据、偏好、最近仓库与 WebView2 缓存落盘至同目录 `data/`；同时向下兼容 `FORKLINE_DATA_DIR`、`FORKLINE_PORTABLE` 环境变量及同目录已有 `forkline-portable.json`（含自定义 `dataDir` 或 `"portable": false/true`）。
- **原子单实例与跨实例切仓**：入口采用 Windows `CreateMutexW`（按数据目录隔离命名）与仅限当前会话的 Named Pipe，消除双开竞态；二次启动携带仓库目录自动前置主窗口并打开目标仓库。
- **外链安全白名单**：仅允许非同源 `http://` / `https://` 经 `ShellExecuteW` 由系统默认浏览器打开，拒绝 `file://`、`javascript:`、`data:`、`cmd:`、`ms-msdt:`、UNC 与控制字符。
- **仓库读写并发隔离**：引入仓库级 `RwLock` 保护 `.git` 与切仓过程不被并发读撕裂；控制面接口（`/api/operations`、`operations/cancel`、`browse`、`app-update*`）全程免锁不阻塞。
- **零生产 `.unwrap()` / `.expect()` 与 Win32 FFI 加固**：引入 `ActiveOpGuard`（panic 自动清理活跃态）与统一锁恢复，完善 `WaitForSingleObject` / `FileTimeToSystemTime` / `CompareStringEx` / 编码转换返回值检查。
- **GBK / GB18030 无损补丁与流式编码**：元数据命令统一 UTF-8 输出，流式进度维护 UTF-8 跨块尾缓冲，按行/按块暂存全程原始字节保真。

### 2. 21/21 桌面桥接全对等与原生体验
- **用户数据与便携隔离**：NSIS 安装版（默认编译特性）复用 `%APPDATA%\forkline` 直接继承原 Electron 偏好与最近仓库；便携版（`portable-default`）开箱即用落盘同目录 `data/`；WebView2 独立使用 `<data_dir>/webview2`。
- **原生 Win32 DWM 标题栏**：保留 Windows 原生标题栏并通过 `DwmSetWindowAttribute` 跟随 6 套主题动态变色。
- **完整桌面桥接**：涵盖 10 键原子偏好、最近仓库去重排序、5 档同步缩放与快捷键、多显示器工作区校正与防抖窗口记忆、8 MiB 纯内存崩溃草稿恢复、独立单例 `"file-editor"` 窗口（含脏关闭确认拦截）、以及 `onOpenRepository` 与 4 项更新器桥接。

### 3. 真实联网更新检测与单文件便携版 SHA-256 安全替换
- 基于 Windows 原生 WinHTTP 实现 GitHub Releases API 检测（10 分钟缓存、8 秒超时、限流自动回退 302 `Location`），强制禁用自动重定向并逐跳校验官方 HTTPS 域名白名单。
- 便携版匹配 `Forkline-v<ver>-windows-x64-rust-portable.zip`（兼容 `rust-preview.zip`）与同名 `.sha256`：流式校验 SHA-256（1 字节篡改即删绝不解包）、纯 Rust 防 Zip Slip/符号链接/防压缩炸弹解压、校验单文件 `Forkline.exe` PE `MZ` 头，通过无窗口独立替换助手完成等待退出→备份→替换→安全清理旧版残留 `Forkline-Preview.exe` 与 `forkline-git-editor.exe`→保留 `data/` 与自定义 `forkline-portable.json`→重启，任一环节失败自动完整回滚。
- 安装版或缺少便携资产时，经外链白名单在系统默认浏览器打开官方 Release 页面下载安装包。

### 4. 去 Node.js 构建、NSIS/WebView2 与 CI 门禁
- `src-tauri/repo-reader/build.rs` 改为直接读取静态化 `shared/sample-state.json`，Rust 编译与测试彻底零 Node.js 依赖。
- `scripts/build-tauri-portable.ps1` 以 `--features portable-default` 构建纯单文件 `Forkline.exe`，并用 .NET `ZipFile` 硬断言便携 ZIP 有且仅有单个 `Forkline.exe`，同步输出 `.sha256`。
- `src-tauri/tauri.conf.json` 配置当前用户零侧车 NSIS 安装包（中英双语、WebView2 `downloadBootstrapper`），启动前增加 WebView2 注册表 `pv` 预检。
- `.github/workflows/rust-ci.yml` 与 `.github/workflows/release-rust.yml` 同时覆盖默认安装模式与 `--features portable-default` 两种配置的全量测试、`cargo clippy -- -D warnings`、单文件便携 ZIP 与 `Forkline-Rust-Setup-1.1.0-windows-x64.exe`。

## 安装与使用说明
- **Rust 便携版（推荐）**：解压 `Forkline-v1.1.0-windows-x64-rust-portable.zip` 至任意可写目录，内含且仅含单个 `Forkline.exe`（无需任何 `.json` 或辅助 `.exe`），双击即可运行。个人偏好、最近仓库与 WebView2 缓存自动保存在同目录 `data/`，移动目录或便携升级时完整保留。
- **Rust 安装版**：运行 `Forkline-Rust-Setup-1.1.0-windows-x64.exe`（当前用户安装，安装目录仅含 `Forkline.exe` 与卸载程序，无需管理员权限；未进行代码签名，如遇 Windows SmartScreen 提示请核对官方 Release SHA-256）。
- **系统前提**：Windows x64、Git for Windows、Microsoft Edge WebView2 Runtime（Windows 11 默认内置）。
- **Electron / Web 版**：继续保留 `Forkline-Setup-1.1.0-windows-x64.exe`、`Forkline-v1.1.0-windows-x64-portable.zip` 与 `Forkline-v1.1.0-windows-x64-web.zip`。
