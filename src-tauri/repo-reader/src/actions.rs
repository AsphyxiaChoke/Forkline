use crate::*;

const CURRENT_BRANCH: &[&str] = &[
    "pull", "pullRebase", "push", "forcePushLease",
    "setUpstream", "unsetUpstream", "checkoutBranch", "checkoutRemoteBranch",
    "createBranch", "renameBranch", "createWorktree", "initSubmodules",
    "updateSubmodules", "syncSubmodules", "stageAll", "restoreIndexTree",
    "discardAll", "commit", "amendCommit", "mergeRef",
    "rebaseOntoRef", "rewordCommit", "rewriteHistoryCommit", "rewriteHistoryQueue",
    "cherryPickCommit", "revertCommit", "resetToCommit", "restoreRecoveryPoint",
    "createRecoveryPointFromReflog", "restoreReflogEntry", "applyPatch", "restoreCheckoutStash",
    "createStash", "applyStash", "popStash", "dropStash",
    "branchFromStash", "stageFile", "ignoreWorktreePath", "unstageFile",
    "resolveConflictFile", "stageHunk", "stageSelectedLines", "unstageSelectedLines",
    "unstageHunk", "discardWorktreeHunk", "discardWorktreeFile", "discardStagedFile",
    "continueRevert", "abortRevert", "continueCherryPick", "skipCherryPick",
    "abortCherryPick", "continueMerge", "abortMerge", "continueRebase",
    "skipRebase", "abortRebase",
];

const WORKTREE: &[&str] = &[
    "pull", "pullRebase", "stageAll", "restoreIndexTree",
    "discardAll", "checkoutBranch", "checkoutRemoteBranch", "mergeRef",
    "commit", "amendCommit", "cherryPickCommit", "revertCommit",
    "createStash", "applyStash", "popStash", "restoreCheckoutStash",
    "branchFromStash", "resetToCommit", "applyPatch", "ignoreWorktreePath",
    "initSubmodules", "updateSubmodules", "syncSubmodules", "continueRevert",
    "abortRevert", "continueCherryPick", "skipCherryPick", "abortCherryPick",
    "continueMerge", "abortMerge", "continueRebase", "skipRebase",
    "abortRebase",
];

const FILE: &[&str] = &[
    "stageFile", "unstageFile", "resolveConflictFile", "stageHunk",
    "stageSelectedLines", "unstageSelectedLines", "unstageHunk", "discardWorktreeHunk",
    "discardWorktreeFile", "discardStagedFile",
];

const OPERATION: &[&str] = &[
    "continueRevert", "abortRevert", "continueCherryPick", "skipCherryPick",
    "abortCherryPick", "continueMerge", "abortMerge", "continueRebase",
    "skipRebase", "abortRebase",
];

pub fn label(action:&str) -> &str {
    match action {
        "fetch" => "抓取远端",
        "pull" => "拉取远端",
        "pullRebase" => "变基拉取远端",
        "push" => "推送到远端",
        "forcePushLease" => "安全强推到远端",
        "cloneRepository" => "克隆仓库",
        "initRepository" => "初始化仓库",
        "createWorktree" => "创建工作树",
        "openWorktree" => "打开工作树",
        "pruneAllWorktrees" => "清理失效工作树记录",
        "initSubmodules" => "初始化子模块",
        "updateSubmodules" => "更新子模块",
        "syncSubmodules" => "同步子模块 URL",
        "fetchRemote" => "抓取指定远端",
        "testRemote" => "检查远端连接",
        "addRemote" => "添加远端",
        "setRemoteUrl" => "修改远端 URL",
        "deleteRemote" => "删除远端",
        "setUpstream" => "设置 upstream",
        "unsetUpstream" => "取消 upstream",
        "stageAll" => "暂存全部更改",
        "discardAll" => "丢弃全部未提交更改",
        "continueRevert" => "继续还原",
        "abortRevert" => "中止还原",
        "continueCherryPick" => "继续挑选提交",
        "skipCherryPick" => "跳过挑选提交",
        "abortCherryPick" => "中止挑选提交",
        "continueMerge" => "继续合并",
        "abortMerge" => "中止合并",
        "continueRebase" => "继续变基",
        "skipRebase" => "跳过变基提交",
        "abortRebase" => "中止变基",
        "createBranch" => "创建分支",
        "renameBranch" => "重命名分支",
        "deleteBranch" => "删除分支",
        "deleteBranches" => "批量删除分支",
        "deleteRemoteBranch" => "删除远端分支",
        "mergeRef" => "合并分支",
        "rebaseOntoRef" => "变基当前分支",
        "createTag" => "创建 Tag",
        "deleteTag" => "删除本地 Tag",
        "pushTag" => "推送 Tag",
        "deleteRemoteTag" => "删除远端 Tag",
        "pruneWorktrees" => "清理 worktree 记录",
        "findCheckoutStash" => "查找签出储藏",
        "restoreCheckoutStash" => "恢复签出储藏",
        "createStash" => "创建储藏",
        "applyStash" => "应用储藏",
        "popStash" => "弹出储藏",
        "dropStash" => "删除储藏",
        "branchFromStash" => "从储藏创建分支",
        "applyPatch" => "应用补丁到工作区",
        "restoreRecoveryPoint" => "恢复到恢复点",
        "restoreIndexTree" => "恢复暂存区",
        "createRecoveryPointFromReflog" => "从引用日志创建恢复点",
        "restoreReflogEntry" => "恢复到引用日志",
        "deleteRecoveryPoint" => "删除恢复点",
        "deleteRecoveryPoints" => "批量删除恢复点",
        "pruneRecoveryPoints" => "按保留策略清理恢复点",
        "stageFile" => "暂存文件",
        "ignoreWorktreePath" => "加入 .gitignore",
        "unstageFile" => "取消暂存文件",
        "resolveConflictFile" => "解决冲突文件",
        "stageHunk" => "暂存改动块",
        "stageSelectedLines" => "暂存所选行",
        "unstageSelectedLines" => "取消暂存所选行",
        "unstageHunk" => "取消暂存改动块",
        "discardWorktreeHunk" => "丢弃改动块",
        "discardWorktreeFile" => "丢弃工作区文件",
        "discardStagedFile" => "丢弃已暂存文件",
        "commit" => "创建提交",
        "amendCommit" => "追加到上一次提交",
        "rewordCommit" => "修改历史提交信息",
        "rewriteHistoryCommit" => "编辑历史提交",
        "rewriteHistoryQueue" => "执行历史编辑队列",
        "cherryPickCommit" => "挑选提交",
        "revertCommit" => "还原提交",
        "resetToCommit" => "重置到提交",
        "checkoutBranch" => "切换分支",
        "checkoutRemoteBranch" => "签出远端分支",
        "open" => "打开仓库",
        "worktree-file" => "保存文件",
        _ => action,
    }
}

fn target_folder(b:&Value) -> Result<&str> {
    let value = b["targetPath"].as_str().unwrap_or_else(|| b.s("path")).trim();
    let path = Path::new(value);
    if !path.is_absolute() || !path.parent().is_some_and(Path::is_dir) || path.file_name().is_none() {
        return Err("请选择上级目录存在的本机绝对路径。".into());
    }
    if path.exists() && !path.is_dir() {return Err("目标路径已存在但不是文件夹。".into());}
    if b.s("action")!="initRepository" && path.exists() && fs::read_dir(path).map_err(|e|e.to_string())?.next().is_some() {
        return Err("目标文件夹不是空的。".into());
    }
    Ok(value)
}

impl Repo<'_> {
    pub fn setup_repo(&self,b:&Value) -> Result<Value> {
        let path = target_folder(b)?;
        let mut result = if b.s("action")=="initRepository" {
            if Path::new(path).join(".git").exists() {return Err("这个文件夹已经是 Git 仓库。".into());}
            let log = self.at("").git(&["init",path])?;
            json!({"ok":true,"output":format!("初始化仓库完成\n位置：{path}"),"initializedPath":path,"gitOutput":log})
        } else {
            let url = sync::remote_url(b["url"].as_str().unwrap_or_else(|| b.s("source")))?;
            let log = self.at("").git(&["clone","--progress","--",url,path])?;
            json!({"ok":true,"output":format!("克隆完成\n位置：{path}"),"clonedPath":path,"gitOutput":log})
        };
        if b["openAfter"]!=false {result["state"]=self.open(path,false)?;}
        Ok(result)
    }

    pub fn clean_local(&self) -> Result<()> {
        if self.branch()?=="detached HEAD" {return Err("当前处于游离 HEAD，请先切换到本地分支。".into());}
        if !self.operation()?.is_null() {return Err("仓库还有未完成操作，请先继续或中止。".into());}
        if !self.status()?.is_empty() {return Err("当前有未提交修改。请先提交或储藏后再操作。".into());}
        Ok(())
    }

    pub fn protect_submodules(&self) -> Result<()> {
        if self.submodules()?.iter().any(|r| {
            r.flag("initialized") && r.s("status") != "clean"
        }) {
            return Err("子模块中有未提交的修改，请先在子模块中提交或储藏。".into());
        }
        Ok(())
    }

    pub fn action(&self,b:&Value) -> Result<Value> {
        let op = b.s("action");
        if CURRENT_BRANCH.contains(&op) {
            let branch = self.branch()?;
            if b["expectedBranch"]!=branch {return Err(format!("当前分支已经切换到 {branch}，请刷新后重新操作。"));}
            if b["expectedHead"].is_string() && b["expectedHead"]!=self.head()? {
                return Err(format!("当前分支 {branch} 的 HEAD 已经变化，请刷新后重新操作。"));
            }
        }
        if OPERATION.contains(&op) || (op=="resolveConflictFile" && !b.s("expectedOperationType").is_empty()) {
            let active = self.operation()?;
            if active.is_null() || active["type"]!=b["expectedOperationType"] || active["snapshot"]!=b["expectedOperationSnapshot"] {
                return Err("正在进行的 Git 操作已经变化，请刷新后重新操作。".into());
            }
        }
        let mut status = String::new();
        let mut row = Value::Null;
        if WORKTREE.contains(&op) || FILE.contains(&op) {
            let work = self.working()?;
            if FILE.contains(&op) {
                let file = file_name(b.s("file"))?;
                let scope = match op {
                    "resolveConflictFile"=>"conflict",
                    "unstageFile"|"discardStagedFile"|"unstageHunk"|"unstageSelectedLines"=>"staged",
                    _=>"unstaged",
                };
                row = work.files.into_iter().find(|v|v["file"]==file && v.flag(scope)).ok_or("这个文件状态已经变化。请刷新后重新选择。")?;
                if row["snapshot"]!=b["expectedFileSnapshot"] {
                    return Err(format!("文件 {file} 的内容或暂存状态已经变化，请刷新后重新操作。"));
                }
            } else if b["expectedWorktreeSnapshot"]!=work.snapshot {
                return Err("工作区状态已经变化。为避免旧页面操作到新的文件内容，请刷新后重新操作。".into());
            }
            status = work.status;
        }
        let track = matches!(op,"stageAll"|"stageFile"|"unstageFile"|"stageHunk"|"unstageHunk"|"stageSelectedLines"|"unstageSelectedLines"|"restoreIndexTree");
        let before = if track && !worktree::parse_status(status.clone()).iter().any(|f|f.conflict) {
            self.value(&["write-tree"])?
        } else {String::new()};
        let mut result = self.perform(b,status,&row,&before)?;
        if !before.is_empty() {
            let after = self.value(&["write-tree"])?;
            if before!=after {result["indexHistory"] = json!({"before":before,"after":after});}
        }
        Ok(result)
    }

    fn perform(&self,b:&Value,status:String,row:&Value,before:&str) -> Result<Value> {
        let op = b.s("action");
        let file = row.s("file").to_owned();
        let mut result = output(label(op));
        match op {
            "stageAll"|"stageFile"=>{ self.run(writes::stage_args((op=="stageFile").then_some(file)))?; }
            "unstageFile"|"discardStagedFile"|"discardWorktreeFile"=>{
                if op!="unstageFile" && self.submodules()?.iter().any(|r|r["path"]==file && r["dirtyCount"]!=0) {
                    return Err("子模块中有未提交的修改，请先在子模块中处理。".into());
                }
                self.run(writes::file_change_args(op.into(),file,status)?)?;
            }
            "resolveConflictFile"=>{
                for args in writes::conflict_steps(file,b.s("side").into(),status)? {self.run(args)?;}
            }
            "stageHunk"|"stageSelectedLines"|"unstageHunk"|"unstageSelectedLines"|"discardWorktreeHunk"=>return self.patch_action(b,row),
            "ignoreWorktreePath"=>return self.ignore(b,status),
            "restoreIndexTree"=>{
                let tree = oid(b.s("tree"))?;
                if before.is_empty() || self.value(&["cat-file","-t",tree])?!="tree" {return Err("暂存区快照不合法。".into());}
                self.run(writes::restore_index_args(tree.into(),oid(b.s("expectedIndexTree"))?.into(),before.into())?)?;
            }
            "discardAll"=>self.discard()?,
            "applyPatch"=>{
                let patch = b.s("patch");
                if patch.trim().is_empty() || patch.contains('\0') {return Err("请输入有效的补丁内容。".into());}
                let temp = Temp::write(patch.as_bytes())?;
                for args in writes::apply_patch_steps(temp.path(),b.flag("stage")) {self.run(args)?;}
            }
            "commit"|"amendCommit"=>{
                let amend = op=="amendCommit";
                if amend && self.head()?.is_empty() {return Err("当前分支还没有提交，请先创建首个提交。".into());}
                let args = writes::commit_args(amend,b.s("summary").trim().into(),b.s("body").trim().into())?;
                let point = self.recover(if amend {"amend"} else {"commit"})?;
                if !point.is_null() {result["recovery"]=point;}
                result["output"]=json!(self.run(args)?);
            }
            "resetToCommit"=>{
                let mode = b.s("mode");
                let target = self.resolve_commit(oid(b.s("sha"))?)?;
                let args = writes::reset_args(mode.into(),target)?;
                if mode=="hard" {self.protect_submodules()?;}
                result["recovery"]=self.recover(&format!("reset-{mode}"))?;
                self.run(args)?;
            }
            "cherryPickCommit"|"revertCommit"=>{
                self.clean_local()?;
                let target = self.resolve_commit(oid(b.s("sha"))?)?;
                let parents = self.value(&["rev-list","--parents","-n","1",&target])?;
                let mainline = b["mainline"].as_f64().or_else(||b.s("mainline").parse().ok()).unwrap_or_default();
                self.run(writes::replay_args(op=="revertCommit",target,parents,mainline)?)?;
            }
            _ if OPERATION.contains(&op)=>{
                let args = writes::operation_args(op.into(),b.s("expectedOperationType").into())?;
                self.git_env(&[&args[0],&args[1]], &[("GIT_EDITOR",":")])?;
            }
            "rewordCommit"|"rewriteHistoryQueue"|"rewriteHistoryCommit"=>return self.rewrite(b),
            "restoreRecoveryPoint"|"restoreReflogEntry"|"createRecoveryPointFromReflog"|
            "deleteRecoveryPoint"|"deleteRecoveryPoints"|"pruneRecoveryPoints"=>return self.recovery_action(b),
            "checkoutBranch"|"checkoutRemoteBranch"|"createBranch"|"renameBranch"|"deleteBranch"|
            "deleteBranches"|"mergeRef"|"rebaseOntoRef"=>return self.branch_action(b,status),
            "createWorktree"|"openWorktree"|"pruneAllWorktrees"|"pruneWorktrees"|
            "initSubmodules"|"updateSubmodules"|"syncSubmodules"=>return self.tree_action(b),
            "findCheckoutStash"|"restoreCheckoutStash"|"createStash"|"applyStash"|"popStash"|"dropStash"|
            "branchFromStash"=>return self.stash_action(b,status),
            "fetch"|"pull"|"pullRebase"|"push"|"forcePushLease"|"fetchRemote"|"testRemote"|"addRemote"|
            "setRemoteUrl"|"deleteRemote"|"setUpstream"|"unsetUpstream"|"deleteRemoteBranch"|
            "createTag"|"deleteTag"|"pushTag"|"deleteRemoteTag"=>return self.sync_action(b),
            _=>return Err("未知操作".into())
        }
        Ok(result)
    }

    fn discard(&self) -> Result<()> {
        self.protect_submodules()?;
        if self.head()?.is_empty() {
            self.git(&["read-tree","--empty"])?;
        } else {
            self.git(&["reset","--hard","HEAD"])?;
        }
        self.git(&["clean","-fd"])?;
        Ok(())
    }

    fn ignore(&self,b:&Value,status:String) -> Result<Value> {
        use std::io::Write;
        let file = file_name(b.s("file"))?;
        if !worktree::parse_status(status).iter().any(|f|f.file==file && f.index_status=="?" && f.worktree_status=="?") {
            return Err("只能把未跟踪文件加入 .gitignore。".into());
        }
        let dir = b["mode"]=="directory";
        let rel = if dir {file.rsplit_once('/').ok_or("根目录文件没有可忽略的所在目录。")?.0} else {&file};
        let mut pattern = String::from("/");
        for c in rel.chars() {
            if "*?[]#!".contains(c) {pattern.push('\\');}
            pattern.push(c);
        }
        if dir {pattern.push('/');}
        let path = Path::new(&self.path).join(".gitignore");
        if path.is_symlink() {return Err("不能写入链接文件。".into());}
        let text = if path.exists() {fs::read_to_string(&path).map_err(|e|e.to_string())?} else {String::new()};
        if !text.lines().any(|v|v==pattern) {
            let prefix = if text.is_empty()||text.ends_with('\n') {""} else {"\n"};
            let mut f = fs::OpenOptions::new().create(true).append(true).open(path).map_err(|e|e.to_string())?;
            f.write_all(format!("{prefix}{pattern}\n").as_bytes()).map_err(|e|e.to_string())?;
        }
        Ok(output(format!("已加入 .gitignore：{pattern}")))
    }

    fn check_gitlinks(&self, args:&[&str]) -> Result<()> {
        let text = self.git(args)?;
        if text.split('\0').any(|row|row.starts_with(":160000 ") || row.starts_with(':') && row.split_whitespace().nth(1)==Some("160000")) {
            return Err("储藏包含子模块 gitlink 改动，不能安全创建或应用。请先单独处理子模块。".into());
        }
        Ok(())
    }

    fn stash_push(&self,status:String,message:String,files:Vec<String>) -> Result<String> {
        if status.is_empty() {return Err("当前工作区没有可储藏的改动。".into());}
        if self.head()?.is_empty() {return Err("当前分支还没有任何提交，不能储藏。请先创建首个提交。".into());}
        for sub in self.submodules()? {
            if sub["dirtyCount"]!=0 && (files.is_empty() || files.iter().any(|f|f==sub.s("path"))) {
                return Err("子模块中有未提交的修改，不能储藏。".into());
            }
        }
        for cached in [false,true] {
            let mut args = vec!["diff","--raw","--no-abbrev","-z"];
            if cached {args.push("--cached");}
            args.push("--");
            args.extend(files.iter().map(String::as_str));
            self.check_gitlinks(&args)?;
        }
        self.run(writes::stash_push_args(status,message,files)?)
    }

    fn stash_action(&self,b:&Value,status:String) -> Result<Value> {
        let op = b.s("action");
        let message = b.s("message").trim();
        if op=="createStash" {
            let message = if message.is_empty() {format!("Forkline: 手动储藏 {}",local_time(now()))} else {message.to_owned()};
            let files = b.rows("files").iter().map(|v|file_name(v.as_str().unwrap_or(""))).collect::<Result<Vec<_>>>()?;
            return Ok(output(self.stash_push(status,message,files)?));
        }
        let all = self.stashes()?;
        let checkout = matches!(op,"findCheckoutStash"|"restoreCheckoutStash");
        let stash = all.as_array().map(Vec::as_slice).unwrap_or_default().iter().find(|s|{
            if checkout {
                s["branch"]==b["branch"] && s.s("message").starts_with("Forkline: checkout ") &&
                    (message.is_empty() || message==s.s("message")) &&
                    (op=="findCheckoutStash" || s.s("sha").starts_with(b.s("sha")))
            } else {s["ref"]==b["ref"]}
        });
        if op=="findCheckoutStash" {return Ok(json!({"ok":true,"stash":stash}));}
        let row = stash.ok_or("这条储藏已经不存在，请刷新储藏列表后重新选择。")?;
        let sha = row.s("sha");
        if !sha.starts_with(oid(b.s("sha"))?) {return Err("储藏已经变化，请刷新后重新选择。".into());}
        if checkout && self.branch()?!=b.s("branch") {return Err("请先切回创建储藏时所在的分支。".into());}
        if op!="dropStash" {
            for end in [sha.to_owned(),format!("{sha}^2")] {
                self.check_gitlinks(&["diff","--raw","--no-abbrev","-z",&format!("{sha}^1"),&end])?;
            }
        }
        let (action,branch) = match op {
            "applyStash"=>("apply",None),
            "dropStash"=>("drop",None),
            "branchFromStash"=>{ self.clean_local()?; ("branch",Some(name(b.s("branch"))?.into())) }
            _=>("pop",None)
        };
        let log = self.run(writes::stash_args(action.into(),row.s("ref").into(),branch)?)?;
        Ok(json!({"ok":true,"output":log,"branch":b["branch"]}))
    }

    fn local_branch(&self,entry:&Value) -> Result<String> {
        let branch = name(entry["branch"].as_str().unwrap_or_else(|| entry.s("name")))?;
        let sha = self.resolve_commit(&format!("refs/heads/{branch}"))?;
        if !sha.starts_with(oid(entry.s("sha"))?) {return Err(format!("本地分支 {branch} 已经变化，请刷新分支列表后重新选择。"));}
        Ok(branch.into())
    }

    fn branch_action(&self,b:&Value,status:String) -> Result<Value> {
        let op = b.s("action");
        let current = self.branch()?;
        let mut result = output(label(op));
        if matches!(op,"deleteBranch"|"deleteBranches") {
            let entries = if op=="deleteBranch" {std::slice::from_ref(b)} else {b.rows("branches")};
            let mut deleted = Vec::new();
            let mut failed = Vec::new();
            for entry in entries {
                let item = self.local_branch(entry).and_then(|branch|{
                    let args = branches::delete_branch_args(branch.clone(),current.clone(),state::is_protected(&branch))?;
                    self.run(args)?;
                    Ok(branch)
                });
                match item {
                    Ok(branch)=>deleted.push(branch),
                    Err(error)=>failed.push(json!({"branch":entry["branch"],"error":error})),
                }
            }
            if deleted.is_empty() {return Err(failed.first().map(|v|v.s("error")).unwrap_or("请选择要删除的本地分支").into());}
            return Ok(json!({"ok":true,"deleted":deleted,"failed":failed,"output":format!("已删除 {} 个分支，失败 {} 个",deleted.len(),failed.len())}));
        }
        if op=="renameBranch" {
            let branch = self.local_branch(b)?;
            if state::is_protected(&branch) {return Err("主干/长期分支不允许从这里重命名。".into());}
            let new = name(b.s("newBranch"))?;
            self.run(branches::rename_branch_args(branch,current,new.into()))?;
            result["branch"]=json!(new);
            return Ok(result);
        }
        if !self.operation()?.is_null() {return Err("仓库还有未完成操作，请先继续或中止。".into());}
        if op=="createBranch" {
            let branch = name(b.s("branch"))?;
            let start = b.s("start").trim();
            if !start.is_empty() {self.check_target(b,name(start)?)?;}
            self.run(branches::create_branch_args(branch.into(),start.into(),b.flag("checkout")))?;
            result["output"]=json!(if b.flag("checkout") {format!("已创建并切换到 {branch}")} else {format!("已创建分支 {branch}")});
            result["branch"]=json!(branch);
            return Ok(result);
        }
        let reference = name(if op=="checkoutBranch" {b.s("branch")} else {b.s("ref")})?;
        self.check_target(b,reference)?;
        if matches!(op,"mergeRef"|"rebaseOntoRef") {
            let rebase = op=="rebaseOntoRef";
            let args = branches::integrate_args(current,reference.into(),rebase)?;
            if rebase {
                self.clean_local()?;
                result["recovery"]=self.recover("rebase-onto")?;
            }
            result["output"]=json!(self.run(args)?);
            return Ok(result);
        }
        let remote = op=="checkoutRemoteBranch";
        let branch = if remote {
            let remotes = self.remotes()?;
            remotes.iter().filter_map(|r|reference.strip_prefix(r.s("name"))?.strip_prefix('/'))
                .min_by_key(|s|s.len()).ok_or("远端分支不存在。")?
        } else {reference};
        name(branch)?;
        let local = format!("refs/heads/{branch}");
        let exists = self.git(&["show-ref","--verify",&local]).is_ok();
        if !remote && !exists {return Err("只能切换到本地分支。".into());}
        if !self.trees(false)?.2[branch].is_null() {return Err(format!("分支 {branch} 已在其他工作树签出。"));}
        let mode = b["mode"].as_str().unwrap_or("keep");
        let track = (remote && !exists).then_some(reference.into());
        let args = branches::switch_args(branch.into(),mode.into(),track)?;
        if mode=="force" {self.discard()?;}
        if mode=="stash" {
            self.protect_submodules()?;
            if !status.is_empty() {
                let message = format!("Forkline: checkout {branch} {}",local_time(now()));
                self.stash_push(status,message.clone(),vec![])?;
                let sha = self.value(&["rev-parse","--verify","stash@{0}^{commit}"])?;
                result["stash"]=json!({"branch":current,"target":branch,"message":message,"ref":"stash@{0}","sha":sha});
            }
        }
        self.run(args)?;
        if remote && exists && self.value(&["for-each-ref",&local,"--format=%(upstream:short)"])?.is_empty() {
            self.git(&["branch","--set-upstream-to",reference,branch])?;
        }
        result["branch"]=json!(branch);
        if remote {result["remote"]=json!(reference);}
        Ok(result)
    }

    fn tree_action(&self,b:&Value) -> Result<Value> {
        let op = b.s("action");
        let mut result = output(label(op));
        match op {
            "createWorktree"=>{
                let path = target_folder(b)?;
                let reference = name(b["ref"].as_str().filter(|r|!r.is_empty()).unwrap_or("HEAD"))?;
                self.check_target(b,reference)?;
                let branch = b.s("branch").trim();
                let mut args = vec!["worktree","add"];
                if !branch.is_empty() {args.extend(["-b",name(branch)?]);}
                args.extend([path,reference]);
                result["gitOutput"]=json!(self.git(&args)?);
                result["targetPath"]=json!(path);
                result["branch"]=json!(branch);
                result["ref"]=json!(reference);
            }
            "openWorktree"=>{
                let path = b["path"].as_str().unwrap_or_else(|| b.s("targetPath"));
                if !self.trees(false)?.0.iter().any(|v|normalized(v.s("path"))==normalized(path)) {return Err("工作树列表已经变化，请刷新后再试。".into());}
                result["state"]=self.open(path,false)?;
                return Ok(result);
            }
            "pruneAllWorktrees"|"pruneWorktrees"=>{
                let (items,snapshot,_) = self.trees(false)?;
                let prune:Vec<_> = items.iter().filter(|v|v.flag("prunable")).collect();
                if b["expectedWorktreePruneSnapshot"]!=snapshot || (op=="pruneWorktrees" && (prune.len()!=1 || prune[0]["branch"]!=b["branch"])) {
                    return Err("失效 worktree 列表已经变化，请刷新后重新清理。".into());
                }
                result["gitOutput"]=json!(self.git(&["worktree","prune","--verbose"])?);
            }
            _=>{
                let modules = self.submodules()?;
                if modules.is_empty() {return Err("当前仓库没有配置子模块。".into());}
                let mut args = if op=="syncSubmodules" {vec!["submodule","sync","--recursive"]}
                    else {vec!["submodule","update","--progress","--init","--recursive"]};
                let path = b.s("path");
                if op=="updateSubmodules" && !path.is_empty() {
                    if !modules.iter().any(|s|s["path"]==path) {return Err("子模块不存在，请刷新后重试。".into());}
                    args.extend(["--",path]);
                }
                result["gitOutput"]=json!(self.git(&args)?);
            }
        }
        result["state"]=self.repository_state("state",&Value::Null)?;
        Ok(result)
    }
}
