use forkline_repo_reader::git_editor::{EDIT_PLAN_ENV, INTERNAL_GIT_EDITOR_ARG};
use forkline_repo_reader::Desktop;
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

static SEQ: AtomicU64 = AtomicU64::new(1);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "forkline-self-dispatch-{tag}-{}-{id}",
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

fn run_git(repo: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn copy_real_forkline_exe(tag: &str) -> (TempDir, PathBuf) {
    let dir = TempDir::new(tag);
    let dst = dir.0.join("Forkline.exe");
    fs::copy(Path::new(env!("CARGO_BIN_EXE_forkline-preview")), &dst)
        .expect("copy compiled Forkline binary");
    (dir, dst)
}

#[test]
fn real_binary_self_dispatches_git_rebase_reword_and_drop_from_cjk_space_dir() {
    let (exe_dir, forkline_exe) = copy_real_forkline_exe("中文 空格 便携");
    let repo_dir = TempDir::new("测试 仓库");

    run_git(&repo_dir.0, &["init", "-b", "main"]);
    run_git(&repo_dir.0, &["config", "user.name", "Forkline Tester"]);
    run_git(
        &repo_dir.0,
        &["config", "user.email", "tester@forkline.invalid"],
    );

    fs::write(repo_dir.0.join("a.txt"), "v1\n").expect("write v1");
    run_git(&repo_dir.0, &["add", "a.txt"]);
    run_git(&repo_dir.0, &["commit", "-m", "initial commit"]);

    fs::write(repo_dir.0.join("a.txt"), "v2\n").expect("write v2");
    run_git(&repo_dir.0, &["add", "a.txt"]);
    run_git(&repo_dir.0, &["commit", "-m", "old second message"]);
    let second_sha = run_git(&repo_dir.0, &["rev-parse", "HEAD"])
        .trim()
        .to_owned();

    fs::write(repo_dir.0.join("drop.txt"), "temporary\n").expect("write drop");
    run_git(&repo_dir.0, &["add", "drop.txt"]);
    run_git(&repo_dir.0, &["commit", "-m", "commit to drop"]);
    let third_sha = run_git(&repo_dir.0, &["rev-parse", "HEAD"])
        .trim()
        .to_owned();

    let desktop = Desktop::new()
        .expect("git installed")
        .with_git_editor_executable(forkline_exe);
    let opened = desktop.request(json!({
        "path": "/api/open",
        "method": "POST",
        "body": { "path": repo_dir.0 }
    }));
    assert!(opened.get("error").is_none(), "open failed: {opened}");
    let repo_path = opened["repo"]["path"]
        .as_str()
        .expect("opened repo path")
        .to_owned();

    let rewritten = desktop.request(json!({
        "path": "/api/action",
        "method": "POST",
        "repo": repo_path,
        "body": {
            "action": "rewriteHistoryQueue",
            "expectedBranch": opened["repo"]["branch"],
            "expectedHead": opened["repo"]["headSha"],
            "items": [
                {
                    "sha": second_sha,
                    "mode": "reword",
                    "summary": "中文改写后的标题",
                    "body": "第一行正文\n第二行正文"
                },
                {
                    "sha": third_sha,
                    "mode": "drop"
                }
            ]
        }
    }));
    assert_eq!(rewritten["ok"], true, "rewrite failed: {rewritten}");

    let subjects = run_git(&repo_dir.0, &["log", "--format=%s"]);
    let lines: Vec<&str> = subjects.lines().collect();
    assert_eq!(lines, ["中文改写后的标题", "initial commit"]);

    let full_msg = run_git(&repo_dir.0, &["log", "-1", "--format=%B"]);
    assert!(full_msg.contains("中文改写后的标题"));
    assert!(full_msg.contains("第一行正文\n第二行正文"));
    assert!(!repo_dir.0.join("drop.txt").exists());

    // 内部编辑器自调度绝不能在 exe 同目录创建 data/ 或其他副作用文件。
    assert!(!exe_dir.0.join("data").exists());
    desktop.shutdown();
}

#[test]
fn real_binary_internal_editor_rejects_missing_plan_without_creating_data_dir() {
    let (exe_dir, forkline_exe) = copy_real_forkline_exe("无计划 校验");
    let dummy_todo = exe_dir.0.join("git-rebase-todo");
    fs::write(&dummy_todo, "pick abc1234 sample\n").expect("write dummy todo");

    let output = Command::new(forkline_exe)
        .args([INTERNAL_GIT_EDITOR_ARG, "sequence"])
        .arg(dummy_todo)
        .env_remove(EDIT_PLAN_ENV)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("spawn Forkline.exe in internal editor mode");

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("缺少历史编辑计划"),
        "expected missing-plan error on stderr, got: {stderr:?}"
    );
    assert!(
        !exe_dir.0.join("data").exists(),
        "internal git-editor mode must never create data/ directory"
    );
}

#[test]
fn portable_default_feature_propagates_to_desktop_store() {
    assert_eq!(
        forkline_backend::desktop_store::DEFAULT_PORTABLE,
        cfg!(feature = "portable-default")
    );
}
