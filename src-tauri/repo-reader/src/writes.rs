use crate::Result;

use crate::worktree::parse_status;

// 只生成参数列表，由现有 Git 运行器负责进程、超时和取消。
pub fn commit_args(amend: bool, summary: String, detail: String) -> Result<Vec<String>> {
    let mut args = vec!["commit".into()];
    if amend {
        args.push("--amend".into());
        if summary.is_empty() && detail.is_empty() {
            args.push("--no-edit".into());
            return Ok(args);
        }
    }
    if summary.is_empty() {
        return Err(String::from(if amend {
            "覆盖上一次提交信息时，请填写提交摘要"
        } else {
            "请填写提交摘要"
        }));
    }
    args.extend(["-m".into(), summary]);
    if !detail.is_empty() {
        args.extend(["-m".into(), detail]);
    }
    Ok(args)
}

pub fn replay_args(revert: bool, target: String, parent_line: String, mainline: f64) -> Result<Vec<String>> {
    let parents = parent_line.split_whitespace().skip(1).count();
    let mut args = vec![if revert { "revert" } else { "cherry-pick" }.into()];
    if parents > 1 {
        if !mainline.is_finite() || mainline < 1.0 || mainline > parents as f64 || mainline.fract() != 0.0 {
            return Err(format!("请选择 merge 提交主线：1-{parents}"));
        }
        args.extend(["-m".into(), mainline.to_string()]);
    }
    if revert {
        args.push("--no-edit".into());
    }
    args.push(target);
    Ok(args)
}

pub fn reset_args(mode: String, target: String) -> Result<Vec<String>> {
    match mode.as_str() {
        "mixed" => Ok(vec!["reset".into(), target]),
        "soft" | "hard" => Ok(vec!["reset".into(), format!("--{mode}"), target]),
        _ => Err(String::from("Reset 类型不合法")),
    }
}

pub fn restore_index_args(target: String, expected: String, current: String) -> Result<Vec<String>> {
    if current != expected {
        return Err(String::from("暂存区状态已经变化。为避免覆盖新的暂存内容，请刷新后重新撤销或恢复。"));
    }
    Ok(vec!["read-tree".into(), "--reset".into(), target])
}

pub fn stage_args(file: Option<String>) -> Vec<String> {
    match file {
        Some(path) => vec!["add".into(), "--".into(), path],
        None => vec!["add".into(), "-A".into()],
    }
}

pub fn file_change_args(action: String, file: String, status: String) -> Result<Vec<String>> {
    let files = parse_status(status);
    if action == "discardWorktreeFile" {
        let Some(target) = files.iter().find(|item| item.file == file && item.unstaged) else {
            return Err(String::from("这个文件没有可丢弃的工作区改动"));
        };
        return Ok(if target.index_status == "?" {
            vec!["clean".into(), "-f".into(), "--".into(), file]
        } else {
            vec!["restore".into(), "--worktree".into(), "--".into(), file]
        });
    }
    let unstage = action == "unstageFile";
    if !unstage && action != "discardStagedFile" {
        return Err(String::from("未知操作"));
    }
    let Some(target) = files.iter().find(|item| item.file == file && item.staged) else {
        return Err(String::from(if unstage {
            "这个文件没有可取消暂存的改动"
        } else {
            "这个文件没有可丢弃的已暂存改动"
        }));
    };
    let moved = !target.previous_file.is_empty();
    let edited = !target.worktree_status.is_empty();
    // 重命名后又编辑过，或删除后在原路径重建了文件时，必须保留工作区副本。
    let mut args = if unstage || (moved && edited) {
        vec!["reset".into(), "-q".into()]
    } else if !moved && target.index_status == "A" {
        let mut rm = vec!["rm".into()];
        if edited {
            rm.push("--cached".into());
        }
        rm.push("-f".into());
        rm
    } else if !moved && files.iter().any(|item| item.file == file && item.index_status == "?") {
        vec!["restore".into(), "--staged".into()]
    } else {
        let mut restore = vec!["restore".into(), "--source=HEAD".into(), "--staged".into()];
        if !edited {
            restore.push("--worktree".into());
        }
        restore
    };
    args.push("--".into());
    if moved {
        args.push(target.previous_file.clone());
    }
    args.push(file);
    Ok(args)
}

pub fn conflict_steps(file: String, side: String, status: String) -> Result<Vec<Vec<String>>> {
    if !matches!(side.as_str(), "ours" | "theirs") {
        return Err(String::from("请选择要保留的冲突版本。"));
    }
    if !parse_status(status).iter().any(|item| item.file == file && item.conflict) {
        return Err(String::from("这个文件当前没有未解决冲突。"));
    }
    Ok(vec![
        vec!["checkout".into(), format!("--{side}"), "--".into(), file.clone()],
        stage_args(Some(file)),
    ])
}

pub fn patch_args(kind: String, file: String, zero_context: bool, moved: bool) -> Result<Vec<String>> {
    let mut args = vec!["apply".into(), "--whitespace=nowarn".into()];
    if zero_context {
        args.push("--unidiff-zero".into());
    }
    match kind.as_str() {
        "stage" => args.push("--cached".into()),
        "unstage" => {
            args.push("--cached".into());
            if !moved {
                args.push("--reverse".into());
            }
        }
        "discard" => args.push("--reverse".into()),
        _ => return Err(String::from("未知操作")),
    }
    args.push(file);
    Ok(args)
}

pub fn stash_push_args(status: String, message: String, paths: Vec<String>) -> Result<Vec<String>> {
    use std::collections::{HashMap, HashSet};

    let files = parse_status(status);
    let selected: HashSet<_> = paths.iter().map(String::as_str).collect();
    let untracked: HashSet<_> = files.iter().filter(|item| item.index_status == "?")
        .map(|item| item.file.as_str()).collect();
    let mut changed = false;
    let mut moved = HashMap::new();
    for item in &files {
        let name = item.file.as_str();
        let old = item.previous_file.as_str();
        let included = selected.contains(name) || (!old.is_empty() && selected.contains(old));
        changed |= included;
        if !old.is_empty() {
            moved.entry(name).or_insert(item);
            moved.entry(old).or_insert(item);
        }
        // -u 会把同名重建的文件同时存进工作区和未跟踪树，导致储藏无法展开。
        let removed = match item.index_status.as_str() {
            "D" => name,
            "R" if !old.is_empty() => old,
            _ => continue,
        };
        if untracked.contains(removed) && (paths.is_empty() || included) {
            return Err(format!("当前路径 {removed} 同时存在“已暂存删除/重命名旧路径”和“未跟踪重建”。Git stash -u 会生成无法查看或应用的储藏。请先取消暂存删除，或把重建文件改名后再储藏。"));
        }
    }
    let mut args = vec!["stash".into(), "push".into(), "-u".into(), "-m".into(), message];
    if !paths.is_empty() {
        if !changed {
            return Err(String::from("所选文件没有可储藏的改动。请刷新工作区后重新选择有改动的文件。"));
        }
        for file in &paths {
            if let Some(item) = moved.get(file.as_str()) {
                return Err(format!("所选文件包含已暂存重命名：{} -> {}。Git 不支持只储藏这个重命名的一部分，请改用“储藏全部”，或先取消暂存后再选择要储藏的文件。", item.previous_file, item.file));
            }
        }
        args.push("--".into());
        args.extend(paths);
    }
    Ok(args)
}

pub fn stash_args(action: String, reference: String, branch: Option<String>) -> Result<Vec<String>> {
    match (action.as_str(), branch) {
        ("apply" | "pop" | "drop", None) => Ok(vec!["stash".into(), action, reference]),
        ("branch", Some(name)) => Ok(vec!["stash".into(), action, name, reference]),
        _ => Err(String::from("未知储藏操作")),
    }
}

pub fn operation_args(action: String, active: String) -> Result<Vec<String>> {
    let (kind, verb) = match action.as_str() {
        "continueRevert" => ("revert", "--continue"),
        "abortRevert" => ("revert", "--abort"),
        "continueCherryPick" => ("cherryPick", "--continue"),
        "skipCherryPick" => ("cherryPick", "--skip"),
        "abortCherryPick" => ("cherryPick", "--abort"),
        "continueMerge" => ("merge", "--continue"),
        "abortMerge" => ("merge", "--abort"),
        "continueRebase" => ("rebase", "--continue"),
        "skipRebase" => ("rebase", "--skip"),
        "abortRebase" => ("rebase", "--abort"),
        _ => return Err(String::from("未知操作")),
    };
    if active != kind {
        return Err(String::from("进行中的 Git 操作类型已过期，请刷新后重新执行这个操作。"));
    }
    let command = if kind == "cherryPick" { "cherry-pick" } else { kind };
    Ok(vec![command.into(), verb.into()])
}

fn recovery_slug(input: &str, fallback: &str) -> String {
    let mut slug = String::new();
    for c in input.trim_matches('.').chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '.' | '-') {
            slug.push(c);
        } else if !slug.ends_with('_') {
            slug.push('_');
        }
        if slug.len() == 64 {
            break;
        }
    }
    if slug.is_empty() {
        return fallback.into();
    }
    slug
}

pub fn recovery_ref(prefix: String, timestamp: String, branch: String, action: String, attempt: u32) -> String {
    let branch = recovery_slug(&branch, "HEAD");
    let action = recovery_slug(&action, "operation");
    let base = format!("{prefix}/{timestamp}/{branch}/{action}");
    if attempt == 0 {
        return base;
    }
    format!("{base}-{}", attempt + 1)
}

pub fn selected_line_args(mode: String, file: String) -> Result<Vec<String>> {
    let mut args = vec!["apply".into(), "--cached".into(), "--whitespace=nowarn".into(), "--recount".into()];
    // 新增和移动文件的取消暂存补丁已按目标方向生成，不能再反转。
    match mode.as_str() {
        "unstage" => args.push("--reverse".into()),
        "stage" | "stage-deleted-file" | "unstage-new-file" | "unstage-moved-file" => {}
        _ => return Err(String::from("未知操作")),
    }
    args.push(file);
    Ok(args)
}

pub fn apply_patch_steps(file: String, stage: bool) -> Vec<Vec<String>> {
    let mut apply = vec!["apply".into(), "--binary".into()];
    if stage {
        apply.push("--index".into());
    }
    apply.push(file);
    let mut check = apply.clone();
    check.insert(1, "--check".into());
    vec![check, apply]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_ref_sanitizes_branch_and_appends_attempt_suffix() {
        let first = recovery_ref(
            "refs/forkline/recovery".into(),
            "20261231-140000".into(),
            "feat/中文 分支".into(),
            "commit".into(),
            0,
        );
        let second = recovery_ref(
            "refs/forkline/recovery".into(),
            "20261231-140000".into(),
            "feat/中文 分支".into(),
            "commit".into(),
            1,
        );
        assert_eq!(first, "refs/forkline/recovery/20261231-140000/feat_/commit");
        assert_eq!(second, "refs/forkline/recovery/20261231-140000/feat_/commit-2");
    }
}
