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
