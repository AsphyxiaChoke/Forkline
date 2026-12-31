#![cfg_attr(not(test), windows_subsystem = "windows")]

use serde::Deserialize;
use std::{collections::VecDeque, env, fs, process::ExitCode};

#[derive(Deserialize)]
struct Edit {
    sha: String,
    mode: String,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    body: String,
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
        let mut matches = edits.iter().enumerate().filter(|(_, e)| e.sha.starts_with(hash));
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

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = env::args_os().skip(1);
    let action = args.next().ok_or("缺少编辑操作")?;
    let file = args.next().ok_or("缺少 Git 编辑文件")?;
    let plan_path = env::var_os("FORKLINE_EDIT_PLAN").ok_or("缺少历史编辑计划")?;
    let data = fs::read(&plan_path)?;
    if action == "sequence" {
        let edits: Vec<Edit> = serde_json::from_slice(&data)?;
        let (todo, messages) = plan(&fs::read_to_string(&file)?, &edits)?;
        // Git 依次请求每条说明，沿用同一个临时文件传递未使用的内容。
        fs::write(&plan_path, serde_json::to_vec(&messages)?)?;
        fs::write(file, todo)?;
    } else if action == "message" {
        let mut messages: VecDeque<String> = serde_json::from_slice(&data)?;
        let next = messages.pop_front().ok_or("没有匹配的提交说明")?;
        fs::write(file, next)?;
        fs::write(&plan_path, serde_json::to_vec(&messages)?)?;
    } else {
        return Err("未知历史编辑操作".into());
    }
    Ok(())
}

fn main() -> ExitCode {
    if let Err(error) = run() {
        eprintln!("{error}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_abbreviations_preserves_comments_and_uses_git_order() {
        let edits = serde_json::from_str::<Vec<Edit>>(r#"[
            {"sha":"def45678","mode":"reword","summary":"乙","body":"有引号 \"a\"\n第二行"},
            {"sha":"abc12345","mode":"reword","summary":"甲"}
        ]"#).unwrap();
        let (todo, messages) = plan(" p abc1234 A\r\n# 注释\r\npick def4567 B\n", &edits).unwrap();
        assert_eq!(todo, " reword abc1234 A\r\n# 注释\r\nreword def4567 B\n");
        assert_eq!(messages, ["甲\n", "乙\n\n有引号 \"a\"\n第二行\n"]);
    }

    #[test]
    fn missing_duplicate_or_ambiguous_targets_stop_the_edit() {
        let edits = serde_json::from_str::<Vec<Edit>>(r#"[
            {"sha":"abc12345","mode":"drop"},
            {"sha":"abc12346","mode":"fixup"}
        ]"#).unwrap();
        assert!(plan("pick abc12345 A\n", &edits).is_err());
        assert!(plan("pick abc12345 A\npick abc12345 A\n", &edits).is_err());
        assert!(plan("pick abc1234 A\npick abc12346 B\n", &edits).is_err());
    }

    #[test]
    fn rejects_empty_reword_summary_and_invalid_mode() {
        let empty_summary = serde_json::from_str::<Vec<Edit>>(
            r#"[{"sha":"abc12345","mode":"reword","summary":"   "}]"#,
        )
        .unwrap();
        assert!(plan("pick abc12345 A\n", &empty_summary).is_err());

        let invalid_mode = serde_json::from_str::<Vec<Edit>>(
            r#"[{"sha":"abc12345","mode":"exec"}]"#,
        )
        .unwrap();
        assert!(plan("pick abc12345 A\n", &invalid_mode).is_err());
    }
}
