use crate::*;

const BASIC: &str = "--format=%H%x00%h%x00%an%x00%ar%x00%s%x00%P";

fn commit(line:&str) -> Option<Value> {
    let f:Vec<_> = line.split('\0').collect();
    if f.len()<6 || oid(f[0]).is_err() {return None;}
    Some(json!({"sha":f[0],"short":f[1],"author":f[2],"time":f[3],"message":f[4],
        "parents":f[5].split_whitespace().collect::<Vec<_>>()}))
}

fn changes(text:&str) -> Vec<Value> {
    let mut rows = Vec::new();
    for line in text.lines() {
        let f:Vec<_> = line.split('\t').collect();
        if f.len()<2 {continue;}
        let state = match f[0].as_bytes().first() {
            Some(b'A') => "A",
            Some(b'D') => "D",
            Some(b'R') => "R",
            Some(b'C') => "C",
            _ => "M",
        };
        rows.push(json!({"state":state,"extra":f[0],"file":f.last(),"previousFile":if f.len()>2 {f[1]} else {""}}));
    }
    rows
}

impl Repo<'_> {
    pub fn resolve_commit(&self, reference:&str) -> Result<String> {
        let reference = name(reference)?;
        let resolved = if self.git(&["show-ref","--verify",&format!("refs/heads/{reference}")]).is_ok() {
            format!("refs/heads/{reference}")
        } else {
            reference.to_owned()
        };
        self.value(&["rev-parse","--verify","--end-of-options",&format!("{resolved}^{{commit}}")])
    }

    pub fn basic_log(&self, range:&str,limit:usize) -> Result<Vec<Value>> {
        let output = self.git(&["log",BASIC,&format!("--max-count={limit}"),range,"--"])?;
        Ok(output.lines().filter_map(commit).collect())
    }

    pub fn history(&self,page:&str,q:&Value) -> Result<Value> {
        if page=="compare" {
            let mut base = q.s("base");
            if base.is_empty(){base="HEAD";}
            let head = q.s("head");
            let a = self.resolve_commit(base)?;
            let b = self.resolve_commit(head)?;
            let merge = self.value(&["merge-base",&a,&b]).unwrap_or_default();
            let base_ref = if merge.is_empty() { a.as_str() } else { merge.as_str() };
            let diff = format!("{base_ref}..{b}");
            let counts = self.value(&["rev-list","--left-right","--count",&format!("{a}...{b}")])?;
            let mut nums = counts.split_whitespace().filter_map(|v| v.parse::<usize>().ok());
            return Ok(json!({"ok":true,"base":base,"head":head,"baseSha":a,"headSha":b,
                "baseShort":a.get(..7).unwrap_or(&a),"headShort":b.get(..7).unwrap_or(&b),"mergeBase":merge,"mergeBaseShort":merge.get(..7).unwrap_or(""),
                "baseOnlyCount":nums.next(),"headOnlyCount":nums.next(),
                "baseOnlyCommits":self.basic_log(&format!("{b}..{a}"),40)?,
                "headOnlyCommits":self.basic_log(&format!("{a}..{b}"),40)?,
                "files":changes(&self.git(&["diff","--name-status","--find-renames",&diff])?),
                "diff":patch::lines(&self.git(&["diff","-U8","--no-ext-diff",&diff])?),
                "command":format!("git diff {base}...{head}")}));
        }
        if page=="stash" {
            let r = q.s("ref");
            if !self.stashes()?.as_array().map(Vec::as_slice).unwrap_or_default().iter().any(|v|v.s("ref")==r) {return Err("储藏已经变化，请刷新".into());}
            return Ok(json!({"ref":r,"files":changes(&self.git(&["stash","show","--include-untracked","--name-status",r])?),
                "diff":patch::lines(&self.git(&["stash","show","--include-untracked","-p","--no-ext-diff","-U8",r])?)}));
        }
        if page.starts_with("file-") { return self.file_history(q,page=="file-blame"); }
        let sha = self.resolve_commit(oid(q.s("sha"))?)?;
        let raw = self.git(&["show","-s",&format!("{BASIC}%x00%B%x00"),&sha])?;
        let mut item = commit(&raw).ok_or("无法解析提交")?;
        if page=="patch" {
            if item.rows("parents").len() > 1 {
                return Err("合并提交没有单一补丁可导出，请选择普通提交。".into());
            }
            let patch = self.git(&["format-patch","-1","--stdout",&sha])?;
            return Ok(json!({"ok":true,"sha":sha,"short":item["short"],"fileName":format!("{}-commit.patch",item.s("short")),
                "patch":patch,"command":format!("git format-patch -1 {} --stdout",item.s("short"))}));
        }
        item["summary"] = item["message"].clone();
        item["message"] = json!(raw.split('\0').nth(6).unwrap_or("").trim_end());
        item["files"] = json!(changes(&self.git(&["show","--first-parent","--name-status","--format=","--find-renames",&sha])?));
        let include = matches!(q.s("diff"),"1"|"true");
        item["diffLoaded"] = json!(include);
        item["diff"] = if include { json!(patch::lines(&self.git(&["show","--first-parent","--format=","--find-renames","-U8","--no-ext-diff",&sha])?)) } else {json!([])};
        Ok(item)
    }

    fn file_history(&self,q:&Value,blame:bool) -> Result<Value> {
        let file = file_name(q.s("file"))?;
        let reference = if q.s("ref").is_empty() {"HEAD"} else {name(q.s("ref"))?};
        let mut revision = self.resolve_commit(reference).map_err(|_| {
            let action = if blame {"逐行追踪"} else {"查看文件历史"};
            format!("引用 {reference} 还没有任何提交或已失效，无法{action}。请先创建首个提交或选择已有引用。")
        })?;
        let mut path = file.clone();
        let mut previous = String::new();
        if self.git(&["cat-file","-e",&format!("{revision}:{file}")]).is_err() {
            if let Some(row) = worktree::parse_status(self.status()?).iter().find(|f|f.file==file && !f.previous_file.is_empty()) {
                path = row.previous_file.clone();
                previous = path.clone();
            }
            if blame && self.git(&["cat-file","-e",&format!("{revision}:{path}")]).is_err() {
                let latest = self.value(&["log","--format=%H","-1",&revision,"--",&path])?;
                revision = self.value(&["rev-parse","--verify",&format!("{}^",oid(&latest)?)])?;
            }
        }
        let mut v = json!({"ok":true,"ref":reference,"file":file,"historyFile":path,"previousFile":previous});
        if !blame {
            let raw = self.git(&["log","--follow","--find-renames","--max-count=80",BASIC,"--name-status",&revision,"--",&path])?;
            let mut rows = Vec::new();
            for record in raw.split("\n\n").filter(|v|!v.is_empty()) {
                for line in record.lines() {
                    if let Some(mut item) = commit(line) {
                        item["files"] = json!([]);
                        item["previousFile"] = json!("");
                        item["change"] = json!("");
                        rows.push(item);
                    } else if let Some(item) = rows.last_mut() {
                        for change in changes(line) {
                            if item.rows("files").is_empty() || change.s("file")==path {
                                item["change"] = change["state"].clone();
                                item["previousFile"] = change["previousFile"].clone();
                            }
                            if let Some(files) = item["files"].as_array_mut() {
                                if files.len()<40 { files.push(change); }
                            }
                        }
                    }
                }
            }
            v["commits"] = json!(rows);
            v["command"] = json!(format!("git log --follow {reference} -- {path}"));
            return Ok(v);
        }
        let raw = self.git(&["blame","--line-porcelain",&revision,"--",&path])?;
        let mut rows = Vec::new();
        let mut truncated = false;
        let mut row = json!({});
        for line in raw.lines() {
            if let Some(text) = line.strip_prefix('\t') {
                if rows.len()>=600 {truncated=true;break;}
                row["text"] = json!(text);
                rows.push(row.take());
            } else if let Some((key,value)) = line.split_once(' ') {
                match key {
                    "author" | "summary" => row[key] = json!(value),
                    "author-time" => row["time"] = json!(local_time(value.parse::<u64>().unwrap_or_default().saturating_mul(1000))),
                    _ if key.len()==40 && oid(key).is_ok() => {
                        let n = value.split_whitespace().nth(1).and_then(|v|v.parse::<usize>().ok()).unwrap_or_else(|| rows.len() + 1);
                        row = json!({"sha":key,"short":key.get(..7).unwrap_or(key),"line":n});
                    }
                    _=>{}
                }
            }
        }
        v["blameRef"] = json!(reference);
        v["command"] = json!(format!("git blame --line-porcelain {reference} -- {path}"));
        v["lines"] = json!(rows);
        v["truncated"] = json!(truncated);
        Ok(v)
    }

    pub fn preview(&self,b:&Value,queue:bool) -> Result<Value> {
        let requested = if queue {b.rows("items")} else {std::slice::from_ref(b)};
        if requested.is_empty() || requested.len()>100 {return Err("请选择要编辑的提交。".into());}
        let branch = self.branch()?;
        let mut blockers = Vec::new();
        let mut warnings = Vec::new();
        let dirty = worktree::parse_status(self.status()?).len();
        if dirty>0 {blockers.push("工作区还有未提交修改，请先提交或储藏。");}
        if branch=="detached HEAD" || !self.operation()?.is_null() {blockers.push("请切换到本地分支并完成当前操作。");}
        let mut actions:Vec<Value> = Vec::new();
        let mut earliest = 0;
        let mut reword = false;
        let mut fold = false;
        for input in requested {
            let mode = input.s("mode");
            let title = match mode {
                "drop" => {warnings.push("丢弃的提交将从当前分支历史中移除。");"丢弃"},
                "fixup" => {fold=true;"修补"},
                "squash" => {fold=true;"压缩"},
                "reword" => {reword=true;"修改提交信息"},
                _=>return Err("历史编辑类型不合法".into()),
            };
            let sha = self.resolve_commit(oid(input.s("sha"))?)?;
            if actions.iter().any(|e|e.s("sha")==sha) {return Err("请勿重复选择同一提交。".into());}
            self.git(&["merge-base","--is-ancestor",&sha,"HEAD"]).map_err(|_|"目标提交不在当前分支历史中。")?;
            let target = self.basic_log(&sha,1)?.into_iter().next().ok_or("未找到目标提交")?;
            let parents = target.rows("parents");
            if parents.len()>1 {blockers.push("暂不支持对 merge 提交执行历史编辑。");}
            let parent = if let Some(p) = parents.first().and_then(Value::as_str) {
                self.basic_log(p,1)?.into_iter().next().unwrap_or(Value::Null)
            } else { Value::Null };
            let combine = matches!(mode,"fixup"|"squash");
            if combine && parent.is_null() {blockers.push("根提交没有父提交，不能合并进父提交。");}
            let depth = self.value(&["rev-list","--count",&format!("{sha}..HEAD")])?.parse::<usize>().map_err(|e|e.to_string())?;
            earliest = earliest.max(depth+1+usize::from(combine && !parent.is_null()));
            actions.push(json!({"target":target,"sha":sha,"mode":mode,"modeLabel":title,"parent":parent,
                "parentSha":parent.s("sha"),"summary":input.s("summary").trim(),"body":input.s("body").trim()}));
        }
        if fold && reword {blockers.push("批量修改提交信息暂不和压缩/修补混用，请分两次执行。");}
        let mut affected = self.basic_log("HEAD",earliest)?;
        affected.reverse();
        if affected.iter().any(|c|c.rows("parents").len()>1) {blockers.push("历史范围包含 merge 提交，请选择线性历史。");}
        let upstream = affected.first().and_then(|c|c.rows("parents").first()?.as_str()).unwrap_or("--root").to_owned();
        let mut target_index = 0;
        let mut last = "";
        for (idx,c) in affected.iter_mut().enumerate() {
            let action = actions.iter().find(|a|a["sha"]==c["sha"]);
            let mode = action.map(|a|a.s("mode")).unwrap_or("pick");
            if action.is_some() {target_index=idx;}
            if matches!(mode,"squash"|"fixup") && last=="drop" {blockers.push("不能将提交合并到已丢弃的提交。");}
            last=mode;
            c["action"] = json!(mode);
            c["queueAction"] = json!(mode);
            c["isTarget"] = json!(action.is_some());
        }
        let first = &actions[0];
        let title = if queue {"历史编辑队列"} else {first.s("modeLabel")};
        let mode = if queue {"queue"} else {first.s("mode")};
        Ok(json!({"ok":true,"mode":mode,"title":title,"effect":"当前分支将重放所选提交和后续历史。","branch":branch,
            "target":first["target"],"parent":first["parent"],"targetIndex":target_index,"actions":actions,"queueCount":actions.len(),
            "affectedCount":affected.len(),"affectedPreview":affected.iter().take(30).collect::<Vec<_>>(),"dirtyCount":dirty,
            "blockers":blockers,"warnings":warnings,"canRun":blockers.is_empty(),"upstream":upstream,"rebaseStart":upstream,
            "command":format!("git rebase -i {upstream}")}))
    }

    pub fn rewrite(&self,body:&Value) -> Result<Value> {
        let mut input = body.clone();
        if body.s("action")=="rewordCommit" {input["mode"] = json!("reword");}
        let preview = self.preview(&input, body.s("action")=="rewriteHistoryQueue")?;
        if !preview.flag("canRun") {return Err(preview["blockers"][0].as_str().unwrap_or("无法编辑历史").to_string());}
        let edits = preview.rows("actions");
        let reword = edits.iter().any(|v|v.s("mode")=="reword");
        if edits.iter().any(|v|v.s("mode")=="reword" && v.s("summary").is_empty()) {return Err("请填写新的提交摘要".into());}
        let mode = preview.s("mode");
        let action = if mode=="reword" {"reword".to_owned()} else {format!("history-{mode}")};
        let recovery = self.recover(&action)?;
        if mode=="reword" && edits[0].s("sha")==self.head()? {
            self.run(writes::commit_args(true,edits[0].s("summary").into(),edits[0].s("body").into())?)?;
        } else {
            let helper = self.host.git_editor_executable()?;
            if !helper.is_file() {
                return Err("无法定位当前 Forkline 可执行文件，无法执行历史编辑。".into());
            }
            let plan_bytes = serde_json::to_vec(edits).map_err(|e| e.to_string())?;
            let plan = Temp::write(&plan_bytes)?;
            let helper_cmd_path = git_editor::format_exe_path_for_git_shell(&helper);
            let sequence_editor = git_editor::build_git_editor_command("sequence");
            let message_editor = git_editor::build_git_editor_command("message");
            let editor = if reword { message_editor.as_str() } else { ":" };
            let plan_path = plan.path();
            self.git_env(
                &["rebase", "-i", preview.s("upstream")],
                &[
                    (git_editor::GIT_EDITOR_BIN_ENV, helper_cmd_path.as_str()),
                    (git_editor::EDIT_PLAN_ENV, plan_path.as_str()),
                    ("GIT_SEQUENCE_EDITOR", sequence_editor.as_str()),
                    ("GIT_EDITOR", editor),
                ],
            )?;
        }
        Ok(json!({"ok":true,"output":"已编辑提交历史","recovery":recovery}))
    }
}
