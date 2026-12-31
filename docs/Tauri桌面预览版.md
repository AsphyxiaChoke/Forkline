# Forkline 桌面预览版（Windows x64）

## 试用

在已安装 Git for Windows 和 WebView2 的 Windows 电脑上，解压整个 `Forkline-Preview-windows-x64.zip`，双击 `Forkline-Preview.exe`。请将同版本的历史编辑助手 `forkline-git-editor.exe` 保留在旁边。本机构建在 `dist/tauri-preview/Forkline-Preview/`。升级时退出程序，解压完整新版到新目录后启动。

在顶部输入路径并点击“打开”。本版会记住最近打开的仓库；从旧版升级后首次使用时可能要重新选择。再次双击程序会唤起已有窗口。

桌面窗口直接连接程序内的 Rust 后台。界面和样式内嵌在主程序中，运行不需要 Node.js，也不监听 15177。浏览器使用独立 Web 版：从源码运行 `start.cmd`，或从 Web 压缩包运行 `Forkline.cmd`。两个入口各自保存当前仓库和操作状态。

可以在新仓库里暂存文件并创建首个提交。首个提交没有可回退的旧版本；之后创建或追加提交时，程序会先保存恢复点。签出远端分支前会核对远端最新提交。如果远端已经变化，请刷新并重新选择目标。安全强推也会核对确认时的远端提交。

## 使用与退出

- 在“操作日志”中查看长任务的进度并取消。关闭主窗口会停止本次启动的 Git 任务及其子进程。取消或中断操作后，重新打开仓库检查实际状态；已完成的 Git 操作不会自动回滚。
- 在同步页按需检查 SSH 文件信息、ssh-agent、Git Credential Manager 和远端连接；可打开 Windows 凭据管理器。登录由 Git 和系统凭据工具处理。诊断结果短时复用，可手动刷新。

- 浏览目录可识别普通仓库和链接工作树。从子目录打开时优先定位所属仓库；当前目录只有一个直接子仓库时可定位到它，存在多个时列出候选。
- 双击工作区文件进行对照。最多编辑 1 MiB，超过 1 MiB 至 16 MiB 只读。保存时保留 UTF-8 BOM 和原换行方式；先写同目录临时文件，复核原文件内容后再替换。如果外部修改已被检测到，请重新打开文件确认。GBK 或 GB18030 无法完整表示输入时会停止保存，原文件保留。
- 批量修改提交信息时，独立助手按 Git 实际重放顺序匹配提交。匹配缺失或不唯一时停止操作，避免把说明写到其他提交。

- Git 状态、工作区刷新、补丁、分支、标签、储藏、工作树、子模块、同步和恢复点由 Rust 后台调用系统 Git 处理。暂存撤销会校验索引树，储藏和丢弃前会检查子模块的未提交修改；合并提交没有单一补丁可导出，请选择普通提交。

**操作会作用到所打开的真实仓库**，建议首次用测试仓库。文件对照在主窗口内打开，偏好与 Electron 独立。独立编辑窗口、桌面草稿恢复、外链弹窗和自动安装更新尚未接入。退出前请保存编辑内容。

## 重新构建

在 Windows x64 上准备 Rust MSVC 工具链、Visual Studio C++ 桌面构建工具、Windows SDK、Node.js 和 Git。验证环境使用 Rust 1.93.0、MSVC 14.44、Windows SDK 10.0.26100 和 Node.js 24.13.0。项目根目录首次使用时执行 `npm.cmd ci` 安装打包依赖。

```powershell
node src-tauri/build-preview.cjs
```

构建时使用 Node.js 生成示例数据并组装 ZIP。脚本按 Cargo.lock 编译 Rust 工作区，将 `public/` 资源嵌入桌面程序，默认生成 `dist/tauri-preview/Forkline-Preview/` 和同级 ZIP。输出目录必须是新目录。已有预览版时可以指定其他输出位置，例如：

```powershell
node src-tauri/build-preview.cjs "D:\ForklineBuild\preview-new"
```

## 验证与回退

先由测试工具占用 15177，再从 ZIP 的解压目录启动桌面程序，确认正常打开、主进程没有监听套接字、没有启动 Node 服务。用中文路径临时仓库检查当前分支、全部分支图谱、重命名和历史文件对照，重启检查最近仓库。用独立的本地模拟远端检查抓取进度、取消和退出；同时运行另一个 Git 进程，确认它仍能正常完成。

验证写入时，在临时仓库里新建带 UTF-8 BOM、CRLF 换行的 `说明.txt`，双击文件，编辑两行中文并保存。检查磁盘上的中文、BOM 和换行，再点击“暂存全部”，填写摘要和正文，点击“创建提交”。核对提交历史、提交中的文件字节与工作区状态。再修改文件并提交，检查“恢复点”是否指向上一次提交。同步测试使用临时本地裸仓库模拟远端。

在项目根目录复测 Rust 后台，包括中断写入、历史编辑匹配、仓库切换、内容过期及远端地址变化保护：

```powershell
cargo test --release --locked --workspace --manifest-path src-tauri/Cargo.toml
```

独立 Web 版的接口和保护测试在源码目录中运行。可使用路径只含 ASCII 字符的临时目录来兼容旧版请求头用例。

```powershell
node --test --test-concurrency=1 tests/git-api.test.js tests/git-snapshot-guards.test.js tests/file-editor-performance.test.js
```

回退时关闭预览版，从原有 Forkline 快捷方式或 `start-electron.cmd` 启动即可。预览版程序和 ZIP 可单独移走，仓库内容仍以实际 Git 状态为准。
