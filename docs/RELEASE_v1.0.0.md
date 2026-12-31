# Forkline v1.0.0

**[下载 Rust 桌面版（Windows x64）](https://github.com/AsphyxiaChoke/Forkline/releases/download/v1.0.0/Forkline-v1.0.0-windows-x64-rust.zip)** · [SHA-256 校验文件](https://github.com/AsphyxiaChoke/Forkline/releases/download/v1.0.0/Forkline-v1.0.0-windows-x64-rust.zip.sha256)

请安装 Git for Windows 和 WebView2，将压缩包解压至新目录，双击 `Forkline-Preview.exe`。请将 `forkline-git-editor.exe` 留在同一目录，编辑提交历史时需要它。升级时退出应用后替换整包。

Rust 桌面版内嵌新版界面，直接调用 Rust 仓库后台。附件中标为“旧预览包”的 `*-rust-preview.zip` 内部版本为 0.4.24，使用上方链接可获得 1.0.0。

原有 Electron 用户可继续使用 `Forkline-Setup-1.0.0-windows-x64.exe` 安装版或 `Forkline-v1.0.0-windows-x64-portable.zip` 绿色版。浏览器用户可解压 `Forkline-v1.0.0-windows-x64-web.zip` 并运行 `Forkline.cmd`。

## 主要变化

- 更新仓库切换、历史视图与工作区布局。窄窗口中的仓库操作按钮保持可见，打开失败后保留输入路径。历史列表区分 HEAD、分支和标签，侧栏显示工作分支。
- Rust 桌面版负责仓库读取、文件编辑、Git 写操作、历史编辑、恢复、分支、同步和认证诊断。
- 桌面窗口保留 Git 任务进度与取消；关闭窗口时只结束本窗口启动的 Git 任务。
- 保留 SSH 诊断、Git 凭据诊断和打开 Windows 凭据管理器的入口。
- Web 版继续独立运行，Rust 桌面版运行时无需 Node.js，也不监听 15177 端口。
- 保留中英文界面、快照保护、子模块保护、冲突处理、GBK/GB18030 编码保护和历史编辑能力。

## 验证

- Rust 工作区测试：5/5。
- Git API 回归：41/41。
- Electron 壳回归：36/36。
- 扩展 UI 回归：158/158。
- 前端定向回归：77/77。
- 桌面专项验证覆盖推送目标、子模块独立提交保护、合并提交补丁拒绝、历史引用读取、端口占用隔离、启动与退出回收。

GitHub Actions 的 451 项自动化测试、Chromium 和 Electron 专项均已通过。本地 Chromium 测试中，4000 个文件的工作区首次读取仍超过 350 ms 的目标。
