use crate::*;
use std::{process::Command,time::Instant};
use url::Url;

pub fn open_credentials() -> Result<Value> {
    let system = std::env::var_os("SystemRoot").ok_or("无法定位系统目录")?;
    let mut child = Command::new(PathBuf::from(system).join("System32/control.exe"))
        .args(["/name", "Microsoft.CredentialManager"])
        .spawn()
        .map_err(|e| format!("无法打开 Windows 凭据管理器：{e}"))?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(output("已打开 Windows 凭据管理器。Forkline 不会自动读取、修改或删除其中的凭据。"))
}

fn remote_summary(remote:&Value) -> Value {
    let mut raw = remote.s("pushUrl");
    if raw.is_empty() {raw = remote.s("fetchUrl");}
    let mut base = String::new();
    let mut host = String::new();
    let mut kind = "local";
    let mut label = "本地路径";
    let scp = raw.split_once('@').and_then(|(_,v)|v.split_once(':')).filter(|_|!raw.contains("://"));
    let parsed = match scp {
        Some((host,path))=>Url::parse(&format!("ssh://{host}/{path}")),
        None=>Url::parse(raw)
    };
    if let Ok(mut url) = parsed {
        if matches!(url.scheme(),"ssh"|"https"|"http") {
            host = url.host_str().unwrap_or("").to_lowercase();
            if url.scheme()=="ssh" {
                kind = "ssh";
                label = "SSH";
                base = format!("https://{}{}",host,url.path());
            } else {
                kind = "https";
                label = "HTTPS";
                let _ = url.set_username("");
                let _ = url.set_password(None);
                url.set_fragment(None);
                url.set_query(None);
                base = url.to_string();
            }
            base = base.trim_end_matches('/').trim_end_matches(".git").to_owned();
        }
    }
    let (platform,title,status) = match host.as_str() {
        "github.com"=>("github","GitHub","https://www.githubstatus.com/"),
        "gitlab.com"=>("gitlab","GitLab","https://status.gitlab.com/"),
        "bitbucket.org"=>("bitbucket","Bitbucket","https://bitbucket.status.atlassian.com/"),
        h if h.contains("gitlab")=>("gitlab","GitLab",""),
        h if h.contains("gitea")=>("gitea","Gitea",""),
        ""=>("local","本地",""),
        _=>("generic","Git","")
    };
    json!({"name":remote["name"],"kind":kind,"kindLabel":label,"url":raw,"host":host,"webBase":base,"platform":platform,"platformLabel":title,"statusUrl":status})
}

pub fn pull_link(remotes:&[Value],branch:&str,upstream:&str,local:&[String]) -> Value {
    if branch=="detached HEAD" {return json!({"available":false,"reason":"当前处于游离 HEAD，请先切换或创建本地分支。","url":""});}
    let Some(remote) = remotes.iter().map(remote_summary).filter(|v|!v.s("webBase").is_empty()).min_by_key(|r|r["name"]!="origin")
        else {return json!({"available":false,"reason":"当前仓库没有可识别的 GitHub / GitLab / Bitbucket / Gitea 网页远端。","url":""});};
    let target = upstream.split_once('/').map(|(_,s)|s).filter(|s|*s!=branch)
        .or_else(||["main","master","develop","development","dev","trunk"].into_iter().find(|s|*s!=branch && local.iter().any(|v|v==s)))
        .or_else(||local.iter().find(|s|s.as_str()!=branch).map(String::as_str));
    let Some(target) = target else {return json!({"available":false,"reason":"没有找到可作为目标的主分支。","url":""});};
    let encode = |s:&str|url::form_urlencoded::byte_serialize(s.as_bytes()).collect::<String>();
    let (src,dst) = (encode(branch),encode(target));
    let base = remote.s("webBase");
    let link = match remote.s("platform") {
        "github"=>format!("{base}/compare/{dst}...{src}?expand=1"),
        "gitlab"=>format!("{base}/-/merge_requests/new?merge_request%5Bsource_branch%5D={src}&merge_request%5Btarget_branch%5D={dst}"),
        "bitbucket"=>format!("{base}/pull-requests/new?source={src}&dest={dst}"),
        _=>format!("{base}/compare/{dst}...{src}"),
    };
    json!({"available":true,"url":link,"source":branch,"target":target,"remote":remote["name"],"remoteUrl":remote["url"],
        "platform":remote["platform"],"platformLabel":remote["platformLabel"],"reason":"",
        "title":if remote["platform"]=="gitlab" {"创建 Merge Request"} else {"创建 Pull Request"}})
}

fn inventory() -> Value {
    let profile = std::env::var_os("HOME").or_else(||std::env::var_os("USERPROFILE")).unwrap_or_default();
    let dir = PathBuf::from(profile).join(".ssh");
    let mut keys = std::collections::BTreeMap::new();
    let mut known = false;
    // 只检查目录项和修改时间，不读取密钥内容。
    for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
        if !entry.file_type().is_ok_and(|t|t.is_file()) {continue;}
        let file = entry.file_name().to_string_lossy().into_owned();
        if file.starts_with("known_hosts") {known=true;continue;}
        let public = file.ends_with(".pub");
        if !public && file!="identity" && !(file.starts_with("id_") && file.bytes().all(|v|v.is_ascii_alphanumeric()||v==b'_'||v==b'-')) {continue;}
        let key = file.trim_end_matches(".pub");
        let row = keys.entry(key.to_owned()).or_insert_with(||json!({"name":key,"publicKey":false,"privateKey":false,"publicFile":"","privateFile":""}));
        row[if public {"publicKey"} else {"privateKey"}] = json!(true);
        row[if public {"publicFile"} else {"privateFile"}] = json!(file);
        if let Some(t) = entry.metadata().and_then(|m|m.modified()).ok().and_then(|v|v.duration_since(std::time::UNIX_EPOCH).ok()) {
            row["updated"] = json!(local_time(t.as_millis() as u64));
        }
    }
    let mut rows:Vec<_> = keys.into_values().collect();
    rows.sort_by_key(|r|!r.flag("privateKey"));
    rows.truncate(12);
    json!({"directory":"~/.ssh","exists":dir.is_dir(),"configExists":dir.join("config").is_file(),"knownHostsExists":known,"keys":rows,
        "message":if rows.is_empty() {"没有发现常见 SSH key 文件".to_owned()} else {format!("发现 {} 组 SSH key 文件",rows.len())}})
}

impl Repo<'_> {
    pub fn diagnostics(&self,refresh:bool) -> Result<Value> {
        let remotes: Vec<_> = self.remotes()?.iter().map(remote_summary).collect();
        let key = format!("{}:{}",self.path,json!(remotes));
        if !refresh {
            if let Some((previous,start,data)) = &self.host.lock_state().auth {
                if *previous == key && start.elapsed().as_secs() < 60 {
                    let mut cached = data.clone();
                    cached["cached"] = json!(true);
                    return Ok(cached);
                }
            }
        }
        let ssh = inventory();
        let mut cmd = Command::new("ssh-add.exe");
        cmd.arg("-l");
        let probe = self.execute(cmd,"ssh-add -l",5);
        let text = match &probe { Ok(bytes)=>git::decode_text(bytes).trim().to_string(),Err(e)=>e.clone() };
        let count = if probe.is_ok() {text.lines().count()} else {0};
        let message = if count>0 {format!("ssh-agent 已加载 {count} 个 key。")} else if text.contains("no identities") {
            "ssh-agent 可用，但没有加载 key。".into()
        } else {text.clone()};
        let agent = json!({"available":probe.is_ok()||text.contains("no identities"),"loaded":count>0,"keyCount":count,"message":message,"output":text});
        let mut gcm = json!({"available":false,"name":"Git Credential Manager","version":"","message":"没有检测到 Git Credential Manager 命令。"});
        for (bin,arg,title) in [("credential-manager","version","Git Credential Manager"),("credential-manager-core","--version","Git Credential Manager Core")] {
            if let Ok(version) = self.at("").value(&[bin,arg]) {
                gcm=json!({"available":true,"name":title,"version":version.lines().next().unwrap_or(title),"message":format!("{title} 可用。")});
                break;
            }
        }
        let mut commands = vec!["git remote -v".to_owned()];
        let mut advice = Vec::new();
        let mut level = "ok";
        let keys = ssh.rows("keys").len();
        if remotes.is_empty() {
            level = "info";
            advice.push("当前仓库还没有远端，添加远端后再检查认证状态。");
        }
        if remotes.iter().any(|r|r["kind"]=="ssh") {
            commands.push("ssh-add -l".into());
            for host in remotes.iter().filter(|r|r["kind"]=="ssh").map(|r|r.s("host")).filter(|h|!h.is_empty()).take(3) {
                commands.push(format!("ssh -T git@{host}"));
            }
            if keys==0 {
                level = "warn";
                advice.push("远端使用 SSH，但没有在 ~/.ssh 里发现常见 key 文件。需要先创建 SSH key 并添加到 Git 平台。");
            } else if count==0 {
                level = "info";
                advice.push("远端使用 SSH，已发现 key 文件；ssh-agent 没有报告已加载 key，推送失败时请执行 ssh-add。");
            }
        }
        if remotes.iter().any(|r|r["kind"]=="https") {
            commands.extend(["git credential-manager version".into(),"git credential-manager diagnose".into()]);
            if !gcm.flag("available") {
                if level=="ok" {level="info";}
                advice.push("远端使用 HTTPS，但没有检测到 Git Credential Manager。推送时可能需要手动输入 Token。");
            }
        }
        if advice.is_empty() {advice.push("当前远端认证配置没有明显风险；如果抓取或推送失败，请先点远端行的“诊断”。");}
        let summary = format!("{} 个远端；{keys} 组 SSH key；agent {count} 个 key；{}",remotes.len(),if gcm.flag("available") {"GCM 可用"} else {"GCM 未检测到"});
        let data = json!({"summary":summary,"level":level,"advice":advice.join(" "),"remotes":remotes,
            "ssh":ssh,"agent":agent,"credentialManager":gcm,"checkedAt":local_time(now()),"cached":false,"cacheExpiresAt":local_time(now()+60000),
            "systemCredentialManager":{"available":true,"canOpen":true,"name":"Windows 凭据管理器","message":"可打开 Windows 凭据管理器查看或更新 Git HTTPS 登录信息。"},
            "commands":commands});
        self.host.lock_state().auth = Some((key,Instant::now(),data.clone()));
        Ok(data)
    }
}
