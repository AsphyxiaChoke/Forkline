use crate::*;

pub fn remote_url(value:&str) -> Result<&str> {
    let v = value.trim();
    if v.is_empty() || v.starts_with('-') || v.contains(['\0','\n','\r']) {return Err("远端 URL 不合法".into());}
    Ok(v)
}

fn remote<'a>(list:&'a [Value],key:&str) -> Result<&'a Value> {
    name(key)?;
    list.iter().find(|r|r.s("name")==key).ok_or_else(||format!("远端 {key} 已不存在，请刷新后重新操作。"))
}

fn split<'a,'b>(list:&'a [Value],reference:&'b str) -> Option<(&'a Value,&'b str)> {
    list.iter().filter_map(|v|reference.strip_prefix(v.s("name"))?.strip_prefix('/').map(|s|(v,s)))
        .max_by_key(|(v,_)|v.s("name").len())
}

fn verify(r:&Value,b:&Value,prefix:&str) -> Result<()> {
    let (fetch,push) = if prefix.is_empty() {("fetchUrl".into(),"pushUrl".into())}
        else {(format!("{prefix}FetchUrl"),format!("{prefix}PushUrl"))};
    let urls = format!("{push}s");
    if b.get(&fetch).is_none() || (b.get(&push).is_none() && b.get(&urls).is_none()) {
        return Err("页面远端配置已过期，请刷新后重新执行这个操作。".into());
    }
    let expected = b.get(&urls).cloned().unwrap_or_else(||json!([b[&push]]));
    if r["fetchUrl"]!=b[&fetch] || r["pushUrls"]!=expected {
        return Err(format!("远端 {} 的 URL 已经变化。请刷新后重新操作。",r.s("name")));
    }
    Ok(())
}

impl Repo<'_> {
    pub fn remotes(&self) -> Result<Vec<Value>> {
        let mut rows:Vec<Value> = Vec::new();
        for line in self.git(&["remote","-v"])?.lines() {
            let Some((key,detail)) = line.split_once('\t') else {continue};
            let Some((url,kind)) = detail.rsplit_once(" (") else {continue};
            if rows.last().is_none_or(|v|v["name"]!=key) {
                rows.push(json!({"name":key,"fetchUrl":"","pushUrl":"","pushUrls":[]}));
            }
            if let Some(row) = rows.last_mut() {
                if kind=="fetch)" {row["fetchUrl"]=json!(url);}
                if kind=="push)" {
                    if row["pushUrl"]=="" {row["pushUrl"]=json!(url);}
                    if let Some(urls) = row["pushUrls"].as_array_mut() {
                        urls.push(json!(url));
                    }
                }
            }
        }
        Ok(rows)
    }

    // 切换、合并和删除前同时验证本地跟踪引用和远端当前指向。
    pub fn check_target(&self,b:&Value,reference:&str) -> Result<()> {
        if reference.is_empty() || matches!(reference,"HEAD"|"@") {return Ok(());}
        let op = b.s("action");
        let forced = matches!(op,"checkoutRemoteBranch"|"deleteRemoteBranch"|"setUpstream");
        let local = format!("refs/heads/{}",name(reference)?);
        let is_local = !forced && self.git(&["show-ref","--verify",&local]).is_ok();
        let list = self.remotes()?;
        let other = split(&list,reference).filter(|_|!is_local);
        if forced && other.is_none() {return Err("远端分支不存在，请刷新后重新操作。".into());}
        if !is_local && other.is_none() {
            let tag = reference.strip_prefix("refs/tags/").unwrap_or(reference);
            if let Ok(actual) = self.value(&["show-ref","--hash","--verify",&format!("refs/tags/{tag}")]) {
                if !actual.starts_with(oid(b.s("expectedTargetSha"))?) {
                    return Err(format!("Tag {tag} 已经变化，请刷新后重新操作。"));
                }
            }
            return Ok(());
        }
        let expected = oid(b.s(if op=="deleteRemoteBranch" {"sha"} else {"expectedTargetSha"}))
            .map_err(|_|"目标分支状态已过期，请刷新后重新执行这个操作。")?;
        let full = if is_local {local} else {format!("refs/remotes/{reference}")};
        if !self.resolve_commit(&full)?.starts_with(expected) {return Err(format!("分支 {reference} 已经变化，请刷新后重新操作。"));}
        if let Some((r,branch)) = other {
            verify(r,b,"expected")?;
            let live = self.git(&["ls-remote","--heads",name(r.s("name"))?,&format!("refs/heads/{}",name(branch)?)])?;
            if !live.starts_with(expected) {
                // 本次操作仍然拒绝；更新跟踪引用供用户刷新后重新选择。
                let _ = self.git(&["fetch",r.s("name"),"--prune"]);
                return Err(format!("远端分支 {reference} 已经变化，请刷新后重新操作。"));
            }
        }
        Ok(())
    }

    fn transfer(&self,b:&Value) -> Result<Value> {
        let op = b.s("action");
        let refs = self.refs()?;
        let sync = &refs["sync"];
        let branch = sync.s("branch");
        if sync.flag("detached") {return Err("当前处于游离 HEAD，请先切换到本地分支。".into());}
        if sync.flag("unborn") {return Err(format!("当前分支 {branch} 还没有任何提交，请先创建首个提交。"));}
        let upstream = sync.s("upstream");
        if b["expectedUpstream"]!=upstream {return Err("当前分支 upstream 已经变化，请刷新后重新操作。".into());}
        let list = sync.rows("remotes");
        let mut target = "";
        let mut origin = "";
        if !upstream.is_empty() {
            let (r,short) = split(list,upstream).ok_or("当前分支的 upstream 已不存在。")?;
            origin = name(r.s("name"))?;
            target = name(short)?;
            if !b.s("expectedUpstreamRemote").is_empty() && b["expectedUpstreamRemote"]!=origin {
                return Err("当前分支 upstream 远端已经变化，请刷新后重新操作。".into());
            }
            verify(r,b,"expectedUpstream")?;
        } else if op=="push" {
            let r = list.iter().find(|r|r["name"]=="origin").or_else(|| list.first()).ok_or("当前仓库没有远端。请先添加远端仓库后再推送。")?;
            if r["name"]!=b["expectedDefaultRemote"] {return Err("默认推送远端已经变化，请刷新后重新操作。".into());}
            verify(r,b,"expectedDefaultRemote")?;
        } else {return Err("当前分支没有 upstream，请先在同步页设置 upstream。".into());}
        if op=="unsetUpstream" {
            self.git(&["branch","--unset-upstream",branch])?;
            return Ok(output("已取消 upstream"));
        }
        if sync.flag("upstreamGone") {return Err("当前分支的 upstream 已不存在，请先抓取远端并重新设置 upstream。".into());}
        if matches!(op,"pull"|"pullRebase") {
            let rebase = op=="pullRebase";
            if rebase {self.clean_local()?;}
            let dirty = self.submodules()?.iter().any(|v|v["dirtyCount"]!=0);
            let mut result = output("已拉取远端更新");
            if rebase {result["recovery"]=self.recover("pull-rebase")?;}
            let log = self.run(branches::pull_args(rebase,dirty))?;
            if !log.trim().is_empty() {result["output"]=json!(log);}
            if dirty {result["output"]=json!(format!("{}\n已跳过有改动的子模块。",result.s("output")));}
            return Ok(result);
        }
        if state::is_protected(target) && (op=="forcePushLease" || target!=branch) {
            return Err(format!("远端分支 {upstream} 是主干/长期分支，Forkline 默认保护。"));
        }
        let args = if op=="forcePushLease" {
            let sha = sync.s("upstreamSha");
            if !sha.starts_with(oid(b.s("expectedUpstreamSha"))?) {return Err(format!("upstream {upstream} 的提交已经变化，请刷新后重新操作。"));}
            branches::lease_args(op.into(),origin.into(),target.into(),sha.into())?
        } else {
            let state = branches::SyncState {branch:branch.into(),upstream:upstream.into(),upstream_gone:sync.flag("upstreamGone"),
                ahead:sync["ahead"].as_u64().unwrap_or(0) as u32,behind:sync["behind"].as_u64().unwrap_or(0) as u32};
            let names = list.iter().map(|v|name(v.s("name")).map(str::to_owned)).collect::<Result<Vec<_>>>()?;
            branches::push_args(state,branch.into(),upstream.into(),names)?
        };
        self.run(args)?;
        Ok(output(format!("已推送当前分支 {branch}")))
    }

    pub fn sync_action(&self,b:&Value) -> Result<Value> {
        let op = b.s("action");
        if matches!(op,"push"|"forcePushLease"|"pull"|"pullRebase"|"unsetUpstream") {return self.transfer(b);}
        let list = self.remotes()?;
        if op=="fetch" {
            if !b["expectedRemotes"].is_array() || b.rows("expectedRemotes").len()!=list.len() {return Err("远端列表已经变化，请刷新后重新操作。".into());}
            for r in &list {
                let entry = b.rows("expectedRemotes").iter().find(|v|v["name"]==r["name"]).ok_or("远端列表已经变化，请刷新后重新操作。")?;
                verify(r,entry,"")?;
            }
            self.run(branches::fetch_args(None))?;
            return Ok(output("已抓取远端"));
        }
        if matches!(op,"setUpstream"|"deleteRemoteBranch") {
            let reference = name(b["ref"].as_str().or_else(|| b["upstream"].as_str()).unwrap_or_else(|| b.s("branch")))?;
            self.check_target(b,reference)?;
            if op=="setUpstream" {
                self.git(&["branch","--set-upstream-to",reference])?;
                return Ok(output(format!("已设置 upstream 为 {reference}")));
            }
            let (r,branch) = split(&list,reference).ok_or("远端分支不存在")?;
            if state::is_protected(branch)||branch=="HEAD" {return Err("不能删除远端主干/长期分支或 HEAD 引用。".into());}
            let sha = self.resolve_commit(&format!("refs/remotes/{reference}"))?;
            if !sha.starts_with(oid(b.s("sha"))?) {return Err("远端分支已经变化，请刷新后重试。".into());}
            self.run(branches::lease_args(op.into(),r.s("name").into(),branch.into(),sha)?)?;
            return Ok(output(format!("已删除远端分支 {reference}")));
        }
        let key = name(b.s("name"))?;
        if op=="createTag" {
            let target = self.resolve_commit(oid(b.s("target"))?)?;
            let message = b.flag("annotated").then(|| if b.s("message").trim().is_empty() {key.into()} else {b.s("message").trim().into()});
            self.run(branches::create_tag_args(key.into(),target,message))?;
            return Ok(json!({"ok":true,"output":format!("已创建 Tag {key}"),"tag":key}));
        }
        if matches!(op,"deleteTag"|"pushTag"|"deleteRemoteTag") {
            let reference = format!("refs/tags/{key}");
            let sha = oid(b.s("sha"))?;
            if op!="deleteRemoteTag" && !self.value(&["show-ref","--hash","--verify",&reference])?.starts_with(sha) {
                return Err("本地 Tag 已经变化，请刷新后重新操作。".into());
            }
            if op=="deleteTag" {
                return Ok(output(self.git(&["tag","-d",key])?));
            }
            let target = name(b.s("remote"))?;
            verify(remote(&list,target)?,b,"expected")?;
            if op=="pushTag" {
                self.git(&["push",target,&reference])?;
                return Ok(output(format!("已推送 Tag {key}")));
            }
            let row = self.value(&["ls-remote","--tags",target,&reference])?;
            if !row.starts_with(sha) {return Err("远端 Tag 已经变化，请刷新后重新操作。".into());}
            let remote_sha = row.split_whitespace().next()
                .ok_or("远端 Tag 已经变化，请刷新后重新操作。")?;
            self.run(branches::lease_args(op.into(),target.into(),key.into(),remote_sha.into())?)?;
            return Ok(output(format!("已删除远端 Tag {key}")));
        }
        if op=="addRemote" {
            self.git(&["remote","add",key,remote_url(b.s("url"))?])?;
            return Ok(output(format!("已添加远端 {key}")));
        }
        let r = remote(&list,key)?;
        if op=="testRemote" {
            let detail = self.git(&["ls-remote","--heads",key])?;
            let count = detail.lines().count();
            let summary = format!("远端 {key} 可访问，发现 {count} 个分支");
            return Ok(json!({"ok":true,"output":summary,"remoteCheck":{"status":"success",
                "remote":key,"fetchUrl":r["fetchUrl"],"pushUrl":r["pushUrl"],"checkedAt":local_time(now()),
                "output":summary,"heads":count,"command":format!("git ls-remote --heads {key}")}}));
        }
        verify(r,b,"expected")?;
        match op {
            "fetchRemote"=>{self.run(branches::fetch_args(Some(key.into())))?;Ok(output(format!("已抓取远端 {key}")))}
            "setRemoteUrl"=>{
                let url = remote_url(b.s("url"))?;
                let push = format!("remote.{key}.pushurl");
                let explicit = self.git(&["config","--get-all",&push]).is_ok();
                self.git(&["remote","set-url",key,url])?;
                if explicit {self.git(&["config","--replace-all",&push,url])?;}
                Ok(output(format!("已修改远端 {key} 的 URL")))
            }
            "deleteRemote"=>{self.git(&["remote","remove",key])?;Ok(output(format!("已删除远端 {key}")))}
            _=>Err("未知操作".into())
        }
    }
}
