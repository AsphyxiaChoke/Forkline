use serde::Deserialize;
use std::collections::VecDeque;
use std::env;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::Write;
use std::path::Path;

pub const INTERNAL_GIT_EDITOR_ARG: &str = "--forkline-internal-git-editor";
pub const EDIT_PLAN_ENV: &str = "FORKLINE_EDIT_PLAN";
pub const GIT_EDITOR_BIN_ENV: &str = "FORKLINE_GIT_EDITOR";

#[derive(Deserialize)]
struct Edit {
    sha: String,
    mode: String,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    body: String,
}

/// 将 Windows 可执行文件路径规范化为可供 MSYS2 `sh` 中 `"$FORKLINE_GIT_EDITOR"` 安全调用的路径。
pub fn format_exe_path_for_git_shell(path: &Path) -> String {
    let raw = path.to_string_lossy();
    if let Some(unc) = raw
        .get(..8)
        .filter(|prefix| prefix.eq_ignore_ascii_case(r"\\?\UNC\"))
        .and_then(|_| raw.get(8..))
    {
        format!("//{}", unc.replace('\\', "/"))
    } else if let Some(stripped) = raw.strip_prefix(r"\\?\") {
        stripped.replace('\\', "/")
    } else {
        raw.replace('\\', "/")
    }
}

/// 构造 `git rebase -i` 使用的编辑器命令字符串（配合环境变量 `$FORKLINE_GIT_EDITOR` 避免空格、引号、中文或特殊字符被 `sh` 拆分）。
pub fn build_git_editor_command(action: &str) -> String {
    format!(r#""${GIT_EDITOR_BIN_ENV}" {INTERNAL_GIT_EDITOR_ARG} {action}"#)
}

// 先匹配整个待办列表。任何目标缺失或不唯一，都不能只改写队列的一部分。
fn plan(todo: &str, edits: &[Edit]) -> Result<(String, Vec<String>), String> {
    let mut seen = vec![false; edits.len()];
    let mut result = String::with_capacity(todo.len());
    let mut messages = Vec::new();
    for line in todo.split_inclusive('\n') {
        let trimmed = line.trim_start();
        let mut fields = trimmed.split_whitespace();
        let (Some(command @ ("pick" | "p")), Some(hash)) = (fields.next(), fields.next()) else {
            result.push_str(line);
            continue;
        };
        let mut matches = edits
            .iter()
            .enumerate()
            .filter(|(_, e)| e.sha.starts_with(hash));
        let Some((index, edit)) = matches.next() else {
            result.push_str(line);
            continue;
        };
        if seen[index] || matches.next().is_some() {
            return Err(format!("提交 {hash} 无法唯一匹配，请刷新历史后重试。"));
        }
        seen[index] = true;
        match edit.mode.as_str() {
            "reword" => {
                if edit.summary.trim().is_empty() {
                    return Err("请填写新的提交摘要".into());
                }
                let mut message = edit.summary.clone();
                if !edit.body.is_empty() {
                    message.push_str("\n\n");
                    message.push_str(&edit.body);
                }
                message.push('\n');
                messages.push(message);
            }
            "drop" | "fixup" | "squash" => {}
            _ => return Err("历史编辑类型不合法".into()),
        }
        result.push_str(&line[..line.len() - trimmed.len()]);
        result.push_str(&edit.mode);
        result.push_str(&trimmed[command.len()..]);
    }
    if edits.is_empty() || seen.contains(&false) {
        return Err("历史编辑目标与 Git 的重放列表不一致，请刷新后重试。".into());
    }
    Ok((result, messages))
}

/// 执行内部 Git 历史编辑逻辑（`sequence` 或 `message`）。
pub fn run_with_args(action: &OsStr, file: &OsStr, plan_path: &OsStr) -> Result<(), String> {
    if plan_path.is_empty() {
        return Err("缺少历史编辑计划".into());
    }
    let data = fs::read(plan_path).map_err(|e| e.to_string())?;
    match action.to_str() {
        Some("sequence") => {
            let edits: Vec<Edit> = serde_json::from_slice(&data).map_err(|e| e.to_string())?;
            let todo_text = fs::read_to_string(file).map_err(|e| e.to_string())?;
            let (todo, messages) = plan(&todo_text, &edits)?;
            // Git 依次请求每条说明，沿用同一个临时文件传递未使用的内容。
            let encoded = serde_json::to_vec(&messages).map_err(|e| e.to_string())?;
            fs::write(plan_path, encoded).map_err(|e| e.to_string())?;
            fs::write(file, todo).map_err(|e| e.to_string())?;
            Ok(())
        }
        Some("message") => {
            let mut messages: VecDeque<String> =
                serde_json::from_slice(&data).map_err(|e| e.to_string())?;
            let next = messages
                .pop_front()
                .ok_or_else(|| "没有匹配的提交说明".to_owned())?;
            fs::write(file, next).map_err(|e| e.to_string())?;
            let encoded = serde_json::to_vec(&messages).map_err(|e| e.to_string())?;
            fs::write(plan_path, encoded).map_err(|e| e.to_string())?;
            Ok(())
        }
        _ => Err("未知历史编辑操作".into()),
    }
}

/// 内部入口分发（用于 `main()` 最开头）：
/// - 若第 1 个参数不是 `--forkline-internal-git-editor`，返回 `None`（走正常桌面启动）；
/// - 若命中内部编辑器模式，立即执行编辑并返回 `Some(exit_code)`（不创建任何目录、不锁单实例、不启动 GUI）。
pub fn try_run_from_args<I, S>(args: I) -> Option<i32>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    try_run_with_plan(args, || env::var_os(EDIT_PLAN_ENV))
}

pub fn try_run_with_plan<I, S, F>(args: I, get_plan_path: F) -> Option<i32>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
    F: FnOnce() -> Option<OsString>,
{
    let mut iter = args.into_iter();
    let _program = iter.next();
    let first = iter.next()?;
    if first.as_ref() != OsStr::new(INTERNAL_GIT_EDITOR_ARG) {
        return None;
    }
    let result = (|| -> Result<(), String> {
        let action = iter.next().ok_or_else(|| "缺少编辑操作".to_owned())?;
        let file = iter.next().ok_or_else(|| "缺少 Git 编辑文件".to_owned())?;
        let plan_path = get_plan_path().ok_or_else(|| "缺少历史编辑计划".to_owned())?;
        run_with_args(action.as_ref(), file.as_ref(), plan_path.as_os_str())
    })();
    match result {
        Ok(()) => Some(0),
        Err(error) => {
            let _ = writeln!(std::io::stderr(), "{error}");
            Some(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(1);

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(tag: &str) -> Self {
            let id = SEQ.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "forkline-git-editor-{tag}-{}-{id}",
                std::process::id()
            ));
            fs::create_dir_all(&dir).expect("create temp dir");
            Self(dir)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn matches_abbreviations_preserves_comments_and_uses_git_order() {
        let edits = serde_json::from_str::<Vec<Edit>>(
            r#"[
            {"sha":"def45678","mode":"reword","summary":"乙","body":"有引号 \"a\"\n第二行"},
            {"sha":"abc12345","mode":"reword","summary":"甲"}
        ]"#,
        )
        .expect("parse edits");
        let (todo, messages) =
            plan(" p abc1234 A\r\n# 注释\r\npick def4567 B\n", &edits).expect("plan");
        assert_eq!(todo, " reword abc1234 A\r\n# 注释\r\nreword def4567 B\n");
        assert_eq!(messages, ["甲\n", "乙\n\n有引号 \"a\"\n第二行\n"]);
    }

    #[test]
    fn missing_duplicate_or_ambiguous_targets_stop_the_edit() {
        let edits = serde_json::from_str::<Vec<Edit>>(
            r#"[
            {"sha":"abc12345","mode":"drop"},
            {"sha":"abc12346","mode":"fixup"}
        ]"#,
        )
        .expect("parse edits");
        assert!(plan("pick abc12345 A\n", &edits).is_err());
        assert!(plan("pick abc12345 A\npick abc12345 A\n", &edits).is_err());
        assert!(plan("pick abc1234 A\npick abc12346 B\n", &edits).is_err());
    }

    #[test]
    fn rejects_empty_reword_summary_and_invalid_mode() {
        let empty_summary = serde_json::from_str::<Vec<Edit>>(
            r#"[{"sha":"abc12345","mode":"reword","summary":"   "}]"#,
        )
        .expect("parse empty summary");
        assert!(plan("pick abc12345 A\n", &empty_summary).is_err());

        let invalid_mode = serde_json::from_str::<Vec<Edit>>(
            r#"[{"sha":"abc12345","mode":"exec"}]"#,
        )
        .expect("parse invalid mode");
        assert!(plan("pick abc12345 A\n", &invalid_mode).is_err());
    }

    #[test]
    fn self_dispatch_ignores_normal_launch_and_handles_sequence_and_message() {
        // 正常启动或拖入仓库路径不得触发内部编辑器模式。
        assert_eq!(try_run_with_plan(["Forkline.exe"], || None), None);
        assert_eq!(
            try_run_with_plan(["Forkline.exe", r"C:\Users\演示\Git管理工具\demo"], || None),
            None
        );
        assert_eq!(
            try_run_with_plan(["Forkline.exe", "--devtools"], || None),
            None
        );

        // 命中内部触发参数但缺少计划环境变量时，必须返回非零退出码而非启动 GUI。
        assert_eq!(
            try_run_with_plan(
                ["Forkline.exe", INTERNAL_GIT_EDITOR_ARG, "sequence", "todo"],
                || None
            ),
            Some(1)
        );

        // 完整 sequence + message 双阶段流转。
        let dir = TempDir::new("中文 空格");
        let plan_file = dir.0.join("plan.json");
        let todo_file = dir.0.join("git-rebase-todo");
        let msg_file = dir.0.join("COMMIT_EDITMSG");

        fs::write(
            &plan_file,
            r#"[{"sha":"abc12345","mode":"reword","summary":"新标题","body":"新正文"}]"#,
        )
        .expect("write plan");
        fs::write(&todo_file, "pick abc1234 旧标题\n").expect("write todo");

        let seq_code = try_run_with_plan(
            [
                OsString::from("Forkline.exe"),
                OsString::from(INTERNAL_GIT_EDITOR_ARG),
                OsString::from("sequence"),
                todo_file.as_os_str().to_os_string(),
            ],
            || Some(plan_file.as_os_str().to_os_string()),
        );
        assert_eq!(seq_code, Some(0));
        assert_eq!(
            fs::read_to_string(todo_file).expect("read todo"),
            "reword abc1234 旧标题\n"
        );

        let msg_code = try_run_with_plan(
            [
                OsString::from("Forkline.exe"),
                OsString::from(INTERNAL_GIT_EDITOR_ARG),
                OsString::from("message"),
                msg_file.as_os_str().to_os_string(),
            ],
            || Some(plan_file.as_os_str().to_os_string()),
        );
        assert_eq!(msg_code, Some(0));
        assert_eq!(
            fs::read_to_string(msg_file).expect("read msg"),
            "新标题\n\n新正文\n"
        );
    }

    #[test]
    fn formats_windows_paths_with_spaces_cjk_and_verbatim_prefixes_for_git_shell() {
        assert_eq!(
            format_exe_path_for_git_shell(Path::new(
                r"C:\Users\Administrator\Documents\Git管理工具\测试 目录\Forkline.exe"
            )),
            "C:/Users/Administrator/Documents/Git管理工具/测试 目录/Forkline.exe"
        );
        assert_eq!(
            format_exe_path_for_git_shell(Path::new(r"\\?\D:\Forkline 便携\Forkline.exe")),
            "D:/Forkline 便携/Forkline.exe"
        );
        assert_eq!(
            format_exe_path_for_git_shell(Path::new(r"\\?\UNC\server\share\Forkline.exe")),
            "//server/share/Forkline.exe"
        );
        assert_eq!(
            format_exe_path_for_git_shell(Path::new(r"\\?\unc\server\share\Forkline.exe")),
            "//server/share/Forkline.exe"
        );
        assert_eq!(
            build_git_editor_command("sequence"),
            r#""$FORKLINE_GIT_EDITOR" --forkline-internal-git-editor sequence"#
        );
        assert_eq!(
            build_git_editor_command("message"),
            r#""$FORKLINE_GIT_EDITOR" --forkline-internal-git-editor message"#
        );
    }
}
