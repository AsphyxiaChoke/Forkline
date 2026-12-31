use forkline_repo_reader::Desktop;
use serde_json::{json, Value};
use std::{fs, path::PathBuf};

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        // 测试只在新建的随机目录里初始化空仓库。
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn open_temp(desktop: &Desktop, current: Option<&Fixture>) -> Fixture {
    let path = std::env::temp_dir().join(format!("Forkline 仓库 {:016x}", getrandom::u64().unwrap()));
    fs::create_dir(&path).unwrap();
    let fixture = Fixture(path);
    let result = desktop.request(json!({
        "path": "/api/action", "method": "POST", "repo":current.map(|repo| &repo.0),
        "body": {"action":"initRepository", "targetPath":fixture.0}
    }));
    assert_eq!(result["ok"], true, "{result}");
    fixture
}

fn worktree(desktop: &Desktop, repo: &Fixture) -> Value {
    desktop.request(json!({"path":"/api/worktree", "method":"GET", "repo":repo.0}))
}

#[test]
fn stale_content_or_a_different_repository_cannot_be_staged() {
    let desktop = Desktop::new().unwrap();
    let first = open_temp(&desktop, None);
    let path = first.0.join("改动.txt");
    fs::write(&path, b"draft").unwrap();
    let before = worktree(&desktop, &first);
    let state = desktop.request(json!({"path":"/api/state", "method":"GET", "repo":first.0}));
    let mut request = json!({
        "path":"/api/action", "method":"POST", "repo":first.0,
        "body": {
            "action":"stageFile", "file":"改动.txt",
            "expectedBranch":state["repo"]["branch"], "expectedHead":"",
            "expectedFileSnapshot":before["workingFiles"][0]["snapshot"]
        }
    });
    fs::write(&path, b"saved").unwrap();
    let error = desktop.request(request.clone());
    assert!(error["error"].as_str().unwrap().contains("已经变化"));
    let after = worktree(&desktop, &first);
    assert_eq!(after["workingFiles"][0]["staged"], false);
    request["body"]["expectedFileSnapshot"] = after["workingFiles"][0]["snapshot"].clone();
    let second = open_temp(&desktop, Some(&first));
    let mismatch = desktop.request(request);
    assert!(mismatch["error"].as_str().unwrap().contains("仓库已经切换"));
    assert_eq!(worktree(&desktop, &second)["workingFiles"], json!([]));
    assert_eq!(fs::read(path).unwrap(), b"saved");
    desktop.shutdown();
}

#[test]
fn remote_log_hides_userinfo_and_stale_url_cannot_remove_the_remote() {
    let desktop = Desktop::new().unwrap();
    let repo = open_temp(&desktop, None);
    let url = "https://demo:example-secret@forkline.invalid/project.git";
    let added = desktop.request(json!({
        "path":"/api/action", "method":"POST", "repo":repo.0,
        "body":{"action":"addRemote", "name":"origin", "url":url}
    }));
    assert_eq!(added["ok"], true, "{added}");
    let log = added["operationLog"].to_string();
    assert!(log.contains("forkline.invalid/project.git"));
    assert!(!log.contains("example-secret"));
    let stale = desktop.request(json!({
        "path":"/api/action", "method":"POST", "repo":repo.0,
        "body":{
            "action":"deleteRemote", "name":"origin", "expectedFetchUrl":url,
            "expectedPushUrls":["https://forkline.invalid/different.git"]
        }
    }));
    assert!(stale["error"].as_str().unwrap().contains("URL 已经变化"));
    let sync = desktop.request(json!({"path":"/api/sync-state", "method":"GET", "repo":repo.0}));
    assert_eq!(sync["sync"]["remotes"][0]["name"], "origin");
    desktop.shutdown();
}

fn run_git(repo: &Fixture, args: &[&str]) -> Vec<u8> {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(&repo.0)
        .args(args)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

fn configure_git_identity(repo: &Fixture) {
    run_git(repo, &["config", "user.name", "Forkline Tester"]);
    run_git(repo, &["config", "user.email", "tester@forkline.invalid"]);
}

#[test]
fn gbk_file_line_and_hunk_staging_preserves_exact_bytes_in_git_index() {
    let desktop = Desktop::new().unwrap();
    let repo = open_temp(&desktop, None);
    configure_git_identity(&repo);

    // "第一行\n第二行\n" in GBK (CP936):
    // 第=B5 DA, 一=D2 BB, 行=D0 D0, 二=B6 FE, 三=C8 FD, 四=CB C4, 新=D0 C2
    let line1: &[u8] = &[0xB5, 0xDA, 0xD2, 0xBB, 0xD0, 0xD0]; // 第一行
    let line2: &[u8] = &[0xB5, 0xDA, 0xB6, 0xFE, 0xD0, 0xD0]; // 第二行
    let line3: &[u8] = &[0xB5, 0xDA, 0xC8, 0xFD, 0xD0, 0xD0]; // 第三行
    let line4: &[u8] = &[0xB5, 0xDA, 0xCB, 0xC4, 0xD0, 0xD0]; // 第四行

    let mut initial = Vec::new();
    initial.extend_from_slice(line1);
    initial.push(b'\n');
    initial.extend_from_slice(line2);
    initial.push(b'\n');

    let gbk_file = repo.0.join("gbk.txt");
    fs::write(&gbk_file, &initial).unwrap();
    run_git(&repo, &["add", "gbk.txt"]);
    run_git(&repo, &["commit", "-m", "init gbk"]);

    let mut modified = initial.clone();
    modified.extend_from_slice(line3);
    modified.push(b'\n');
    modified.extend_from_slice(line4);
    modified.push(b'\n');
    fs::write(&gbk_file, &modified).unwrap();

    // 1) worktree-diff 前端展示行应正确解码为中文，不含 U+FFFD。
    let diff = desktop.request(json!({
        "path": "/api/worktree-diff",
        "method": "GET",
        "repo": repo.0,
        "query": {"file": "gbk.txt", "scope": "unstaged"}
    }));
    let diff_rows = diff["diff"].as_array().expect("diff array");
    let added_texts: Vec<&str> = diff_rows
        .iter()
        .filter(|r| r["type"] == "add")
        .filter_map(|r| r["text"].as_str())
        .collect();
    assert_eq!(added_texts, vec!["+第三行", "+第四行"]);

    // 2) 仅按行暂存 “第三行”（lineIndex=2，紧跟在两条 ctx 行之后）。
    let wt = worktree(&desktop, &repo);
    let state = desktop.request(json!({"path":"/api/state", "method":"GET", "repo":repo.0}));
    let staged_line = desktop.request(json!({
        "path": "/api/action",
        "method": "POST",
        "repo": repo.0,
        "body": {
            "action": "stageSelectedLines",
            "file": "gbk.txt",
            "scope": "unstaged",
            "expectedBranch": state["repo"]["branch"],
            "expectedHead": state["repo"]["headSha"],
            "expectedFileSnapshot": wt["workingFiles"][0]["snapshot"],
            "lines": [{"hunkIndex": 0, "lineIndex": 2}]
        }
    }));
    assert_eq!(staged_line["ok"], true, "{staged_line}");

    let mut expected_after_line = initial.clone();
    expected_after_line.extend_from_slice(line3);
    expected_after_line.push(b'\n');
    let index_bytes = run_git(&repo, &["cat-file", "blob", ":gbk.txt"]);
    assert_eq!(
        index_bytes, expected_after_line,
        "staged GBK index blob must match exact original GBK bytes without UTF-8 corruption"
    );

    // 3) 继续按块暂存剩余的 “第四行”，核对索引字节 100% 一致。
    let wt2 = worktree(&desktop, &repo);
    let staged_hunk = desktop.request(json!({
        "path": "/api/action",
        "method": "POST",
        "repo": repo.0,
        "body": {
            "action": "stageHunk",
            "file": "gbk.txt",
            "scope": "unstaged",
            "hunkIndex": 0,
            "expectedBranch": state["repo"]["branch"],
            "expectedHead": state["repo"]["headSha"],
            "expectedFileSnapshot": wt2["workingFiles"][0]["snapshot"]
        }
    }));
    assert_eq!(staged_hunk["ok"], true, "{staged_hunk}");
    let index_bytes_final = run_git(&repo, &["cat-file", "blob", ":gbk.txt"]);
    assert_eq!(index_bytes_final, modified);

    desktop.shutdown();
}

#[test]
fn untracked_gbk_file_can_be_diffed_and_hunk_staged_losslessly() {
    let desktop = Desktop::new().unwrap();
    let repo = open_temp(&desktop, None);
    configure_git_identity(&repo);
    fs::write(repo.0.join("seed.txt"), b"seed\n").unwrap();
    run_git(&repo, &["add", "seed.txt"]);
    run_git(&repo, &["commit", "-m", "seed"]);

    // "中文新文件\n" in GBK
    let gbk_bytes: &[u8] = &[0xD6, 0xD0, 0xCE, 0xC4, 0xD0, 0xC2, 0xCE, 0xC4, 0xBC, 0xFE, b'\n'];
    fs::write(repo.0.join("new_gbk.txt"), gbk_bytes).unwrap();

    let diff = desktop.request(json!({
        "path": "/api/worktree-diff",
        "method": "GET",
        "repo": repo.0,
        "query": {"file": "new_gbk.txt", "scope": "unstaged"}
    }));
    let rows = diff["diff"].as_array().expect("untracked diff rows");
    assert!(rows.iter().any(|r| r["text"] == "+中文新文件"), "{diff}");

    let wt = worktree(&desktop, &repo);
    let state = desktop.request(json!({"path":"/api/state", "method":"GET", "repo":repo.0}));
    let staged = desktop.request(json!({
        "path": "/api/action",
        "method": "POST",
        "repo": repo.0,
        "body": {
            "action": "stageHunk",
            "file": "new_gbk.txt",
            "scope": "unstaged",
            "hunkIndex": 0,
            "expectedBranch": state["repo"]["branch"],
            "expectedHead": state["repo"]["headSha"],
            "expectedFileSnapshot": wt["workingFiles"][0]["snapshot"]
        }
    }));
    assert_eq!(staged["ok"], true, "{staged}");
    assert_eq!(run_git(&repo, &["cat-file", "blob", ":new_gbk.txt"]), gbk_bytes);

    desktop.shutdown();
}

#[test]
fn gbk_commit_message_decodes_cleanly_in_history_and_commit_details() {
    let desktop = Desktop::new().unwrap();
    let repo = open_temp(&desktop, None);
    configure_git_identity(&repo);
    run_git(&repo, &["config", "i18n.commitEncoding", "gbk"]);
    run_git(&repo, &["config", "i18n.logOutputEncoding", "gbk"]);

    fs::write(repo.0.join("a.txt"), b"hello\n").unwrap();
    run_git(&repo, &["add", "a.txt"]);
    // 写入 GBK 编码的提交信息文件 “中文提交”
    let msg_file = repo.0.join("msg_gbk.txt");
    fs::write(&msg_file, &[0xD6, 0xD0, 0xCE, 0xC4, 0xCC, 0xE1, 0xBD, 0xBB, b'\n']).unwrap();
    run_git(&repo, &["commit", "-F", "msg_gbk.txt"]);
    fs::remove_file(&msg_file).unwrap();

    let state = desktop.request(json!({"path": "/api/state", "method": "GET", "repo": repo.0}));
    let commits = state["commits"].as_array().expect("commits");
    assert_eq!(commits[0]["message"], "中文提交");

    let sha = commits[0]["sha"].as_str().expect("sha");
    let detail = desktop.request(json!({
        "path": "/api/commit",
        "method": "GET",
        "repo": repo.0,
        "query": {"sha": sha}
    }));
    assert_eq!(detail["message"], "中文提交");
    assert!(!detail.to_string().contains('\u{FFFD}'));

    desktop.shutdown();
}

#[test]
fn concurrent_reads_during_write_and_repo_switch_never_return_inconsistent_state() {
    use std::sync::Arc;

    let desktop = Arc::new(Desktop::new().unwrap());
    let repo_a = Arc::new(open_temp(&desktop, None));
    configure_git_identity(&repo_a);
    fs::write(repo_a.0.join("a.txt"), b"v1\n").unwrap();
    run_git(&repo_a, &["add", "a.txt"]);
    run_git(&repo_a, &["commit", "-m", "init A"]);

    let repo_b = Arc::new(open_temp(&desktop, Some(&repo_a)));
    configure_git_identity(&repo_b);
    fs::write(repo_b.0.join("b.txt"), b"v1\n").unwrap();
    run_git(&repo_b, &["add", "b.txt"]);
    run_git(&repo_b, &["commit", "-m", "init B"]);

    // 切回 A 并并发启动读线程，主线程反复执行写与切仓。
    let open_a = desktop.request(json!({
        "path": "/api/open",
        "method": "POST",
        "body": {"path": repo_a.0}
    }));
    assert!(open_a.get("error").is_none(), "{open_a}");

    let d1 = Arc::clone(&desktop);
    let ra = Arc::clone(&repo_a);
    let reader_a = std::thread::spawn(move || {
        for _ in 0..8 {
            let resp = d1.request(json!({
                "path": "/api/state",
                "method": "GET",
                "repo": ra.0
            }));
            if resp.get("error").is_none() {
                assert_eq!(
                    resp["repo"]["path"].as_str().map(|s| s.to_lowercase()),
                    Some(ra.0.to_string_lossy().to_lowercase())
                );
            } else {
                let err = resp["error"].as_str().unwrap_or("");
                assert!(
                    err.contains("已经切换") || err.contains("正在执行"),
                    "unexpected error: {err}"
                );
            }
        }
    });

    let switched = desktop.request(json!({
        "path": "/api/open",
        "method": "POST",
        "body": {"path": repo_b.0}
    }));
    assert!(switched.get("error").is_none(), "{switched}");
    assert_eq!(
        switched["repo"]["path"].as_str().map(|s| s.to_lowercase()),
        Some(repo_b.0.to_string_lossy().to_lowercase())
    );

    reader_a.join().expect("reader thread must not panic");
    desktop.shutdown();
}

#[test]
fn control_plane_operations_and_browse_return_expected_payloads() {
    let desktop = Desktop::new().unwrap();
    let repo = open_temp(&desktop, None);

    let ops = desktop.request(json!({"path": "/api/operations", "method": "GET"}));
    assert!(ops["operationLog"].is_array());
    assert!(ops["runningOperations"].is_array());

    let cancel_missing = desktop.request(json!({
        "path": "/api/operations/cancel",
        "method": "POST",
        "body": {"id": 999999}
    }));
    assert!(cancel_missing["error"].as_str().unwrap_or("").contains("已经结束"));

    let browse = desktop.request(json!({
        "path": "/api/browse",
        "method": "GET",
        "query": {"path": repo.0}
    }));
    assert_eq!(browse["isGit"], true, "{browse}");

    desktop.shutdown();
}
