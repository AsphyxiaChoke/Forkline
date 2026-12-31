use crate::*;
use std::collections::{HashMap, HashSet};
use forkline_backend::editor::snapshot;

const FORMAT: &str = "%H%x00%h%x00%an%x00%ar%x00%s%x00%D%x00%P";
const COLORS: [&str; 7] = ["#23c7b7","#ff7a67","#f0b85b","#5ca9ff","#9c7cff","#6bd58c","#f071b8"];
const REFS: &str = "--format=%(refname)\t%(refname:short)\t%(objectname)\t%(objectname:short)\t%(committerdate:relative)\t%(committerdate:unix)\t%(creatordate:relative)\t%(objecttype)\t%(upstream:short)\t%(upstream:track)\t%(subject)";

pub fn sample(page: &str, q: &Value) -> Result<Value> {
    let mut v: Value = serde_json::from_str(include_str!(concat!(env!("OUT_DIR"), "/sample.json")))
        .map_err(|e| format!("示例仓库数据解析失败：{e}"))?;
    let selected = q.s("ref");
    let commits = v.rows("commits");
    let commit = commits
        .iter()
        .find(|c| c.s("sha") == q.s("sha"))
        .or_else(|| commits.first())
        .ok_or("示例仓库缺少提交数据。")?;
    match page {
        "state" | "ref-state" => {
            let count = commits.len();
            v["history"] = json!({"limit":120,"loaded":count,"pageSize":120,"maxLimit":5000,"hasMore":false});
            v["repo"]["selectedRef"] = json!(selected);
            Ok(v)
        }
        "worktree" | "open-details" | "sync-state" | "state-details" => Ok(v),
        "worktree-diff" => Ok(json!({"file":q["file"],"scope":"unstaged","diff":commit["diff"]})),
        "commit" => Ok(commit.clone()),
        "stash" => Ok(json!({"files":[],"diff":[]})),
        "action" => Ok(output("示例模式不会执行真实 Git 命令")),
        "file-history" => Ok(json!({"ok":true,"file":q["file"],"commits":commits})),
        "file-blame" => Ok(json!({"ok":true,"file":q["file"],"lines":[{"line":1,"text":"示例内容","sha":commit["sha"],"author":commit["author"],"summary":commit["message"]}]})),
        "compare" => Ok(json!({"base":q["base"],"head":q["head"],"baseOnlyCommits":[],"headOnlyCommits":commits,"files":commit["files"],"diff":commit["diff"]})),
        "patch" => Ok(json!({"ok":true,"fileName":"example.patch","patch":format!("From {}\nSubject: [PATCH] {}\n",commit.s("sha"),commit.s("message"))})),
        _ => Err("请先打开一个 Git 仓库。".into()),
    }
}

pub fn is_protected(branch: &str) -> bool {
    matches!(branch.to_ascii_lowercase().as_str(),"main"|"master"|"develop"|"development"|"dev"|"trunk")
}

fn digest(v: &Value) -> String { snapshot(&serde_json::to_vec(v).unwrap_or_default()) }

fn disk(root: &Path, file: &str) -> Result<String> {
    if file.is_empty() { return Ok(String::new()); }
    let path = root.join(file_name(file)?);
    let stat = match fs::symlink_metadata(&path) {
        Ok(stat) => stat,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok("missing".into()),
        Err(e) => return Err(e.to_string()),
    };
    if stat.is_symlink() {
        return fs::read_link(path).map(|p| format!("link:{}",p.display())).map_err(|e|e.to_string());
    }
    if stat.is_dir() { return Ok("directory".into()); }
    let hash = forkline_backend::editor::file_snapshot(&path)?;
    Ok(format!("file:{}:{hash}",stat.len()))
}

pub struct Working {
    pub status: String,
    pub files: Vec<Value>,
    pub snapshot: String,
}

impl Repo<'_> {
    pub fn status(&self) -> Result<String> {
        self.git_env(&["status","--short","-z","--untracked-files=all"], &[("GIT_OPTIONAL_LOCKS","0")])
    }

    pub fn working(&self) -> Result<Working> {
        let status = self.status()?;
        let parsed = worktree::parse_status(status.clone());
        let mut files = Vec::new();
        let mut keys = Vec::new();
        let mut index = HashMap::new();
        if !parsed.is_empty() {
            for pair in worktree::parse_index(vec![self.git(&["ls-files","--stage","-z"])?]) {
                index.insert(pair[0].clone(),pair[1].clone());
            }
        }
        for f in parsed {
            let root = Path::new(&self.path);
            let mut item = json!(&f);
            let hash = digest(&json!([item,index.get(&f.file),index.get(&f.previous_file),
                disk(root,&f.file)?,disk(root,&f.previous_file)?]));
            item["snapshot"] = json!(hash);
            keys.push(format!("{}\0{}\0{}",f.file,f.previous_file,hash));
            files.push(item);
        }
        keys.sort();
        Ok(Working { status, files, snapshot:digest(&json!(keys)) })
    }

    pub fn worktree(&self, q: &Value) -> Result<Value> {
        let working = self.working()?;
        let mut result = json!({"operation":self.operation()?,"worktreeSnapshot":working.snapshot});
        if q.s("stashes") != "1" && q.s("expectedSnapshot") == working.snapshot {
            result["unchanged"] = json!(true);
        } else {
            result["workingFiles"] = json!(working.files);
            if q.s("stashes") == "1" { result["stashes"] = self.stashes()?; }
        }
        Ok(result)
    }

    pub fn git_dir(&self) -> Result<PathBuf> {
        let dir = Path::new(&self.path).join(".git");
        if dir.is_dir() { return Ok(dir); }
        self.value(&["rev-parse","--absolute-git-dir"]).map(PathBuf::from)
    }

    pub fn operation(&self) -> Result<Value> {
        let dir = self.git_dir()?;
        for (marker, kind, label) in [("REVERT_HEAD","revert","还原"),("CHERRY_PICK_HEAD","cherryPick","挑选"),
            ("MERGE_HEAD","merge","合并"),("rebase-merge","rebase","变基"),("rebase-apply","rebase","变基")] {
            if !dir.join(marker).exists() { continue; }
            let mut files = vec!["HEAD","ORIG_HEAD","MERGE_HEAD","MERGE_MSG","CHERRY_PICK_HEAD","REVERT_HEAD","REBASE_HEAD"]
                .into_iter().map(|s|dir.join(s)).collect::<Vec<_>>();
            for part in ["rebase-merge","rebase-apply","sequencer"] {
                if !dir.join(part).is_dir() { continue; }
                for file in fs::read_dir(dir.join(part)).map_err(|e| e.to_string())? {
                    let path = file.map_err(|e|e.to_string())?.path();
                    if path.is_file() { files.push(path); }
                }
            }
            files.sort();
            let mut data = Vec::new();
            for path in files {
                if path.is_file() {
                    data.push((path.to_string_lossy().into_owned(),snapshot(&fs::read(path).map_err(|e|e.to_string())?)));
                }
            }
            return Ok(json!({"type":kind,"label":label,"snapshot":digest(&json!(data))}));
        }
        Ok(Value::Null)
    }

    pub fn branch(&self) -> Result<String> {
        let branch = read_head(self.git_dir()?.to_string_lossy().into_owned());
        if !branch.is_empty() { return Ok(branch); }
        self.value(&["symbolic-ref","--short","HEAD"])
    }

    pub fn head(&self) -> Result<String> {
        match self.value(&["rev-parse","--verify","HEAD"]) {
            Ok(sha) => Ok(sha),
            Err(e) => {
                let status = self.value(&["status","--porcelain=v2","--branch","-uno"])?;
                if status.lines().any(|l|l == "# branch.oid (initial)") { Ok(String::new()) } else { Err(e) }
            }
        }
    }

    pub fn stashes(&self) -> Result<Value> {
        let raw = self.git(&["stash","list","--format=%gd%x00%H%x00%gs%x00%cr"])?;
        let mut rows = Vec::new();
        for l in raw.lines() {
            let f: Vec<_> = l.split('\0').collect();
            if f.len() < 4 { continue; }
            let subject = f[2].strip_prefix("On ").or_else(||f[2].strip_prefix("WIP on ")).unwrap_or(f[2]);
            let (branch, msg) = subject.split_once(": ").unwrap_or(("",subject));
            let msg = match msg.split_once(' ') {
                Some((sha,tail)) if f[2].starts_with("WIP on ") && oid(sha).is_ok() => tail,
                _ => msg,
            };
            rows.push(json!({"ref":f[0],"sha":f[1],"branch":branch,"message":msg,"subject":f[2],
                "time":f[3],"label":format!("{} · {branch}",f[0])}));
        }
        Ok(json!(rows))
    }

    pub fn trees(&self, enrich: bool) -> Result<(Vec<Value>, String, Value)> {
        let raw = self.git(&["worktree","list","--porcelain","-z"])?;
        let mut rows = Vec::new();
        let mut branches = json!({});
        let mut prune = Vec::new();
        for record in raw.split("\0\0") {
            let fields: HashMap<_,_> = record.split('\0').map(|v|v.split_once(' ').unwrap_or((v,""))).collect();
            let Some(&path) = fields.get("worktree") else { continue };
            let current = normalized(path)==normalized(&self.path);
            let head = fields.get("HEAD").copied().unwrap_or("");
            let branch = fields.get("branch").copied().unwrap_or("").trim_start_matches("refs/heads/");
            let prunable = fields.contains_key("prunable");
            let reason = fields.get("prunable").copied().unwrap_or("");
            let bare = fields.contains_key("bare");
            let exists = Path::new(path).is_dir();
            if !current && !branch.is_empty() { branches[branch] = json!({"worktreePath":path}); }
            if prunable { prune.push(format!("{path}\0{branch}\0{head}\0{reason}")); }
            let mut row = json!({"path":path,"head":head,"shortHead":head.get(..7).unwrap_or(head),
                "branch":branch,"label":if branch.is_empty() {"detached HEAD"} else {branch},"current":current,
                "bare":bare,"detached":fields.contains_key("detached"),"locked":fields.contains_key("locked"),
                "lockReason":fields.get("locked").copied().unwrap_or(""),"prunable":prunable,
                "pruneReason":reason,"exists":exists,"status":if exists {"unknown"} else {"missing"},
                "dirtyCount":0,"operation":null});
            if enrich && exists && !prunable && !bare {
                let repo = self.at(path);
                if let Ok(status) = repo.status() {
                    let count = worktree::parse_status(status).len();
                    row["dirtyCount"] = json!(count);
                    row["status"] = json!(if count == 0 {"clean"} else {"dirty"});
                    row["operation"] = repo.operation()?;
                }
            }
            rows.push(row);
        }
        prune.sort();
        Ok((rows, digest(&json!(prune)), branches))
    }

    pub fn submodules(&self) -> Result<Vec<Value>> {
        if !Path::new(&self.path).join(".gitmodules").is_file() { return Ok(vec![]); }
        let config = self.git(&["config","-z","--file",".gitmodules","--list"])?;
        let mut modules = HashMap::new();
        for line in config.split('\0') {
            let Some((k,v)) = line.split_once('\n') else { continue };
            let Some((n,field)) = k.strip_prefix("submodule.").and_then(|key|key.rsplit_once('.')) else { continue };
            if !matches!(field,"path"|"url"|"branch") { continue; }
            let item = modules.entry(n).or_insert_with(||json!({"name":n,"branch":"","url":""}));
            item[field] = json!(v);
        }
        let mut rows = Vec::new();
        for mut row in modules.into_values() {
            let path = file_name(row.s("path"))?;
            let dir = Path::new(&self.path).join(&path);
            let init = dir.join(".git").exists();
            let target = self.value(&["rev-parse","--verify",&format!(":{path}")]).unwrap_or_default();
            let mut head = String::new();
            let mut branch = String::new();
            let mut count = 0;
            if init {
                let nested = self.at(&dir.to_string_lossy());
                head = nested.head()?;
                branch = nested.branch()?;
                count = worktree::parse_status(nested.status()?).len();
            }
            let (status,label) = if !init { ("uninitialized","未初始化") }
                else if head != target { ("modified","提交不一致") } else { ("clean","已同步") };
            let sha = if init { &head } else { &target };
            if let (Some(dst), Some(src)) = (
                row.as_object_mut(),
                json!({"path":path,"sha":sha,"shortSha":sha.get(..7).unwrap_or(""),
                    "status":status,"statusLabel":label,"summary":"","initialized":init,"dirtyCount":count,
                    "worktreeHead":head,"worktreeBranch":branch,"exists":dir.exists()}).as_object(),
            ) {
                dst.extend(src.clone());
            }
            rows.push(row);
        }
        rows.sort_by(|a,b|a.s("path").cmp(b.s("path")));
        Ok(rows)
    }

    fn graph(&self, selected: &str, limit: u32) -> Result<Value> {
        if !selected.is_empty() { name(selected)?; }
        let selected_ref = if selected.is_empty() {
            String::new()
        } else if self.git(&["show-ref","--verify",&format!("refs/heads/{selected}")]).is_ok() {
            format!("refs/heads/{selected}")
        } else {
            selected.to_owned()
        };
        let output = self.run(log_args(selected_ref,limit,FORMAT.into())).or_else(|err| {
            if self.head()?.is_empty() { Ok(String::new()) } else { Err(err) }
        })?;
        let mut commits = parse_log(output,COLORS.iter().map(|s|s.to_string()).collect())?;
        let more = commits.len() > limit as usize;
        commits.truncate(limit as usize);
        Ok(json!({"commits":commits,"history":{"limit":limit,"loaded":commits.len(),"hasMore":more,"pageSize":120,"maxLimit":5000}}))
    }

    pub fn refs(&self) -> Result<Value> {
        let branch = self.branch()?;
        let head = self.head()?;
        let data = self.git(&["for-each-ref",REFS,"refs/heads","refs/remotes","refs/tags","--sort=-creatordate"])?;
        let refs = split_repository_ref_details(data);
        let mut branches = Vec::new();
        let mut info = json!({});
        let mut remote_info = json!({});
        let mut remotes = Vec::new();
        let mut tags = Vec::new();
        let urls = self.remotes()?;
        let names: Vec<_> = urls.iter().map(|v|v.s("name")).collect();
        for line in refs.branch_meta_output.lines() {
            let f: Vec<_> = line.splitn(6,'\t').collect();
            if f.len()<6 {continue}
            branches.push(f[0].to_owned());
            info[f[0]] = json!({"sha":f[1],"short":f[2],"updated":f[3],"updatedUnix":f[4].parse::<u64>().unwrap_or(0),"subject":f[5]});
        }
        branches.sort();
        if branch != "detached HEAD" && !branches.contains(&branch) {
            branches.insert(0,branch.clone());
            info[&branch] = json!({"sha":"","upstream":"","ahead":0,"behind":0,"upstreamGone":false});
        }
        for line in refs.tracking_output.lines() {
            let f: Vec<_> = line.split('\t').collect();
            if f.len() < 3 {continue}
            let count = |term:&str| f[2].split_once(term).and_then(|(_,v)|v.split([' ',']',',']).next()?.parse::<u32>().ok()).unwrap_or(0);
            let v = &mut info[f[0]];
            v["upstream"] = json!(f[1]);
            v["trackingLabel"] = json!(f[2]);
            v["ahead"] = json!(count("ahead "));
            v["behind"] = json!(count("behind "));
            v["upstreamGone"] = json!(f[2].contains("gone"));
        }
        for line in refs.remote_meta_output.lines() {
            let f: Vec<_> = line.split('\t').collect();
            if f.len()<3 || f[0].ends_with("/HEAD") || !names.iter().any(|n|f[0].starts_with(&format!("{n}/"))) {continue}
            remotes.push(f[0]);
            remote_info[f[0]] = json!({"sha":f[1],"short":f[2]});
        }
        remotes.sort();
        for line in refs.tag_output.lines() {
            let f: Vec<_> = line.split('\t').collect();
            if f.len()<6 {continue}
            tags.push(json!({"name":f[0],"object":f[1],"short":f[2],"time":f[3],"subject":f[4..f.len()-1].join("\t"),"type":f.last()}));
        }
        let local = &info[&branch];
        let upstream = local.s("upstream");
        let sha = remote_info[upstream].s("sha");
        let detached = branch=="detached HEAD";
        let sync = json!({"branch":if detached {"HEAD"} else {&branch},"detached":detached,"unborn":head.is_empty(),
            "upstream":upstream,"upstreamSha":sha,"upstreamGone":!upstream.is_empty() && sha.is_empty(),
            "ahead":local["ahead"].as_u64().unwrap_or(0),"behind":local["behind"].as_u64().unwrap_or(0),
            "remotes":urls,"incoming":[],"outgoing":[],"pullRequest":auth::pull_link(&urls,&branch,upstream,&branches)});
        Ok(json!({"repo":{"name":Path::new(&self.path).file_name().unwrap_or_default().to_string_lossy(),"path":self.path,
            "branch":branch,"headSha":head,"isSample":false,"remoteNames":names},
            "branches":branches,"branchInfo":info,"remoteInfo":remote_info,"remotes":remotes,"tags":tags,"sync":sync}))
    }

    fn add_sync(&self, s: &mut Value) -> Result<()> {
        let upstream = s.s("upstream").to_owned();
        if upstream.is_empty() || s.flag("upstreamGone") { return Ok(()); }
        for (count, key, range) in [("ahead","outgoing",format!("{upstream}..HEAD")),("behind","incoming",format!("HEAD..{upstream}"))] {
            if s[count].as_u64().unwrap_or(0)>0 {
                s[key] = json!(self.basic_log(&range,20)?);
            }
        }
        Ok(())
    }

    pub fn sync_panel(&self) -> Result<Value> {
        let mut state = self.refs()?;
        self.add_sync(&mut state["sync"])?;
        let branch = state["repo"].s("branch");
        let mut current = json!({});
        if branch != "detached HEAD" { current[branch] = state["branchInfo"][branch].clone(); }
        Ok(json!({"repo":state["repo"],"branchInfo":current,"remoteInfo":state["remoteInfo"],
            "remotes":state["remotes"],"sync":state["sync"]}))
    }

    fn cleanup(&self, v: &Value) -> Value {
        let merged = self.git(&["branch","--merged","HEAD","--format=%(refname:short)"]).unwrap_or_default();
        let merged: HashSet<_> = merged.lines().collect();
        let mut rows = Vec::new();
        for branch in v.rows("branches").iter().filter_map(Value::as_str) {
            let meta = &v["branchInfo"][branch];
            let current = branch == v["repo"].s("branch");
            let occupied = !meta.s("worktreePath").is_empty();
            let protected = current || occupied || is_protected(branch);
            let clean = merged.contains(branch);
            let stale = meta["updatedUnix"].as_u64().is_some_and(|t|now()/1000>t+30*86400);
            let gone = meta.flag("upstreamGone");
            let reason = if current {"当前分支"} else if occupied {"其他工作树正在使用"}
                else if protected {"主干/长期分支"} else if clean {"已合并到当前 HEAD"}
                else if gone {"上游丢失"} else if stale {"长期未更新"} else {"有未合并提交"};
            rows.push(json!({"branch":branch,"current":current,"occupied":occupied,"protected":protected,
                "protectedReason":if protected {reason} else {""},"worktreePath":meta.s("worktreePath"),
                "mergedIntoCurrent":clean,"upstream":meta.s("upstream"),"upstreamGone":gone,
                "ahead":meta["ahead"],"behind":meta["behind"],"stale":stale,"attention":gone||stale,
                "recommended":!protected&&clean,"canDelete":!protected,"statusLabel":reason,"reason":reason,
                "lastCommitSha":meta["sha"],"lastCommitShort":meta["short"],"lastSubject":meta["subject"],"lastUpdated":meta["updated"]}));
        }
        json!(rows)
    }

    pub fn repository_state(&self, page: &str, q: &Value) -> Result<Value> {
        let section = q.s("section");
        if page == "state-details" {
            match section {
                "stashes" => return Ok(json!({"section":section,"stashes":self.stashes()?})),
                "recoveryPoints" => return Ok(json!({"section":section,"recoveryPoints":self.points()?})),
                "submodules" => return Ok(json!({"section":section,"submodules":self.submodules()?})),
                "worktrees" => {
                    let (rows,hash,info) = self.trees(true)?;
                    return Ok(json!({"section":section,"worktrees":rows,"worktreePruneSnapshot":hash,"worktreeBranchInfo":info}));
                }
                "branchCleanup" => {}
                _ => return Err("detail section is invalid".into()),
            }
        }
        let progressive = page == "progressive";
        let full = page == "state" && q.s("details") != "core";
        let mut v = self.refs()?;
        let mut selected = q.s("ref");
        if progressive && v["repo"].s("branch") != "detached HEAD" {
            selected = v["repo"].s("branch");
        }
        let selected = selected.to_owned();
        v["repo"]["selectedRef"] = json!(selected);
        v["repo"]["operation"] = self.operation()?;
        if !matches!(page,"open-details"|"state-details") {
            let limit = q.s("limit").parse::<u32>().unwrap_or(120).clamp(20,5000);
            let graph = self.graph(&selected,limit)?;
            if page == "ref-state" {
                return Ok(json!({"repo":v["repo"],"commits":graph["commits"],"history":graph["history"]}));
            }
            if let (Some(dst), Some(src)) = (v.as_object_mut(), graph.as_object()) {
                dst.extend(src.clone());
            }
            self.add_sync(&mut v["sync"])?;
        }
        if progressive {
            for key in ["tags","branchCleanup","worktrees","stashes","recoveryPoints","workingFiles","submodules"] {
                v[key] = json!([]);
            }
            v["progressive"] = json!(true);
            v["worktreeSnapshot"] = json!("");
            v["worktreePruneSnapshot"] = json!("");
            return Ok(v);
        }
        let (trees,hash,info) = self.trees(full)?;
        v["worktreePruneSnapshot"] = json!(hash);
        if let Some(entries) = info.as_object() {
            for (branch,row) in entries {
                v["branchInfo"][branch]["worktreePath"] = row["worktreePath"].clone();
            }
        }
        if full || page == "state-details" {
            v["branchCleanup"] = self.cleanup(&v);
            if page == "state-details" {
                return Ok(json!({"section":section,"branchCleanup":v["branchCleanup"],"branches":v["branches"],"branchInfo":v["branchInfo"]}));
            }
            v["worktrees"] = json!(trees);
            v["stashes"] = self.stashes()?;
            v["recoveryPoints"] = self.points()?;
            v["submodules"] = json!(self.submodules()?);
        }
        let work = self.working()?;
        v["workingFiles"] = json!(work.files);
        v["worktreeSnapshot"] = json!(work.snapshot);
        if page == "open-details" {
            return Ok(json!({"repo":{"operation":v["repo"]["operation"]},"branchInfo":v["branchInfo"],
                "workingFiles":v["workingFiles"],"worktreeSnapshot":v["worktreeSnapshot"],
                "worktreePruneSnapshot":hash,"tags":v["tags"]}));
        }
        Ok(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_static_sample_state_is_valid_without_node() {
        let state = sample("state", &Value::Null).expect("parse embedded sample state");
        assert_eq!(state["repo"]["isSample"], true);
        assert!(state["commits"].as_array().is_some_and(|rows| !rows.is_empty()));
        assert!(state["branches"].as_array().is_some_and(|rows| !rows.is_empty()));
        assert!(state["history"]["loaded"].as_u64().unwrap_or(0) > 0);
    }
}
