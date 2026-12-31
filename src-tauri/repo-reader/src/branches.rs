use crate::Result;

pub fn create_branch_args(branch: String, start: String, checkout: bool) -> Vec<String> {
    let mut args = if checkout {
        vec!["switch".into(), "-c".into(), branch]
    } else {
        vec!["branch".into(), branch]
    };
    if !start.is_empty() {
        args.push(start);
    }
    args
}

pub fn switch_args(branch: String, mode: String, track: Option<String>) -> Result<Vec<String>> {
    if !matches!(mode.as_str(), "keep" | "stash" | "force") {
        return Err(String::from("切换分支方式不合法"));
    }
    // 远端签出先清理或储藏，再按本地分支是否已存在决定是否建立跟踪。
    match track {
        Some(reference) if !reference.is_empty() => {
            Ok(vec!["switch".into(), "--track".into(), "-c".into(), branch, reference])
        }
        None if mode == "force" => Ok(vec!["switch".into(), "--force".into(), branch]),
        _ => Ok(vec!["switch".into(), branch]),
    }
}

pub fn delete_branch_args(branch: String, current: String, protected: bool) -> Result<Vec<String>> {
    if branch == current {
        return Err(String::from("不能删除当前所在分支，请先切换到其他分支"));
    }
    if protected {
        return Err(format!("分支 {branch} 是主干/长期分支，Forkline 默认保护，不允许从这里删除。"));
    }
    Ok(vec!["branch".into(), "-d".into(), branch])
}

pub fn rename_branch_args(branch: String, current: String, new_name: String) -> Vec<String> {
    let mut args = vec!["branch".into(), "-m".into()];
    if branch != current {
        args.push(branch);
    }
    args.push(new_name);
    args
}

pub fn integrate_args(current: String, target: String, rebase: bool) -> Result<Vec<String>> {
    if current == target {
        return Err(String::from(if rebase {
            "不能把当前分支变基到自己"
        } else {
            "不能把当前分支合并到自己"
        }));
    }
    if rebase {
        Ok(vec!["rebase".into(), target])
    } else {
        Ok(vec!["merge".into(), "--no-ff".into(), "--no-edit".into(), target])
    }
}

pub struct SyncState {
    pub branch: String,
    pub upstream: String,
    pub upstream_gone: bool,
    pub ahead: u32,
    pub behind: u32,
}

pub fn push_args(state: SyncState, branch: String, upstream: String, remotes: Vec<String>) -> Result<Vec<String>> {
    let mut args = vec!["push".into(), "--progress".into()];
    if upstream.is_empty() {
        let remote = remotes.iter().find(|name| name.as_str() == "origin").or_else(|| remotes.first());
        let Some(name) = remote else {
            return Err(String::from("当前仓库没有远端。请先添加远端仓库后再推送。"));
        };
        args.extend(["-u".into(), name.clone(), branch]);
        return Ok(args);
    }
    if !state.upstream.is_empty() && state.upstream_gone {
        return Err(format!("推送被保护：当前分支的 upstream {} 已不存在。请先抓取远端，并重新设置 upstream；如果要重新创建远端分支，请先取消 upstream 后再推送。", state.upstream));
    }
    if !state.upstream.is_empty() && state.behind > 0 {
        let text = if state.ahead > 0 {
            format!("本地领先 {} 个提交，同时落后 {} 个提交", state.ahead, state.behind)
        } else {
            format!("本地落后 {} 个提交", state.behind)
        };
        return Err(format!("推送被保护：当前分支 {} {text}。普通 git push 会被远端拒绝，或覆盖团队协作风险过高。请先拉取/变基并检查待拉取提交；如果这是改写历史后的预期结果，请使用“安全强推”。", state.branch));
    }
    let (remote, target) = upstream
        .split_once('/')
        .ok_or("upstream 状态不合法，请刷新后再试。")?;
    args.extend([remote.to_owned(), format!("{branch}:{target}")]);
    Ok(args)
}

pub fn fetch_args(remote: Option<String>) -> Vec<String> {
    vec!["fetch".into(), "--progress".into(), remote.unwrap_or_else(|| "--all".into()), "--prune".into()]
}

pub fn pull_args(rebase: bool, dirty_submodules: bool) -> Vec<String> {
    let mode = if rebase { "--rebase" } else { "--ff-only" };
    let mut args = vec!["pull".into(), "--progress".into(), mode.into()];
    if dirty_submodules {
        args.push("--no-recurse-submodules".into());
    }
    args
}

// 删除远端引用与改写分支都只能使用用户确认时的目标，不能退化成无条件强推。
pub fn lease_args(action: String, remote: String, name: String, expected: String) -> Result<Vec<String>> {
    if !(7..=40).contains(&expected.len()) || !expected.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(String::from("远端引用身份不合法，请刷新后重新操作。"));
    }
    let mut args = vec!["push".into()];
    let namespace = if action == "deleteRemoteTag" { "tags" } else { "heads" };
    let reference = format!("refs/{namespace}/{name}");
    if action == "forcePushLease" {
        args.push("--progress".into());
    }
    args.extend([format!("--force-with-lease={reference}:{expected}"), remote]);
    match action.as_str() {
        "forcePushLease" => args.push(format!("HEAD:{name}")),
        "deleteRemoteBranch" => args.extend(["--delete".into(), name]),
        "deleteRemoteTag" => args.push(format!(":{reference}")),
        _ => return Err(String::from("未知操作")),
    }
    Ok(args)
}

pub fn create_tag_args(name: String, target: String, message: Option<String>) -> Vec<String> {
    match message {
        Some(text) => vec!["tag".into(), "-a".into(), name, target, "-m".into(), text],
        None => vec!["tag".into(), name, target],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_args_protects_behind_or_gone_upstream_and_pins_target() {
        let behind = SyncState {
            branch: "main".into(),
            upstream: "origin/main".into(),
            upstream_gone: false,
            ahead: 1,
            behind: 2,
        };
        assert!(push_args(behind, "main".into(), "origin/main".into(), vec!["origin".into()]).is_err());

        let gone = SyncState {
            branch: "feat".into(),
            upstream: "origin/feat".into(),
            upstream_gone: true,
            ahead: 0,
            behind: 0,
        };
        assert!(push_args(gone, "feat".into(), "origin/feat".into(), vec!["origin".into()]).is_err());

        let ok = SyncState {
            branch: "feat".into(),
            upstream: "origin/release".into(),
            upstream_gone: false,
            ahead: 1,
            behind: 0,
        };
        let args = push_args(ok, "feat".into(), "origin/release".into(), vec!["origin".into()]).expect("push args");
        assert_eq!(args, vec!["push", "--progress", "origin", "feat:release"]);
    }

    #[test]
    fn lease_args_rejects_invalid_oid_and_builds_force_with_lease() {
        assert!(lease_args("forcePushLease".into(), "origin".into(), "feat".into(), "xyz".into()).is_err());
        let args = lease_args(
            "forcePushLease".into(),
            "origin".into(),
            "feat".into(),
            "abcdef1234567".into(),
        )
        .expect("lease args");
        assert_eq!(
            args,
            vec![
                "push",
                "--progress",
                "--force-with-lease=refs/heads/feat:abcdef1234567",
                "origin",
                "HEAD:feat"
            ]
        );
    }
}
