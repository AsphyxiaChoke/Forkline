use crate::*;
use std::collections::{HashMap, HashSet};

const PREFIX:&str = "refs/forkline/recovery";

fn stamp(t:u64) -> String {
    local_time(t).replace(['-',':'],"").replace(' ',"-")
}

fn point(reference:&str, sha:&str, subject:&str) -> Value {
    let short = reference.strip_prefix("refs/forkline/recovery/").unwrap_or(reference);
    let mut parts = short.split('/');
    let ts = parts.next().unwrap_or("");
    let time = if ts.len()==15 && ts.is_ascii() {
        format!("{}-{}-{} {}:{}:{}",&ts[..4],&ts[4..6],&ts[6..8],&ts[9..11],&ts[11..13],&ts[13..])
    } else {ts.to_owned()};
    let branch = parts.next().unwrap_or("HEAD");
    let raw = parts.next().unwrap_or("operation");
    let action = raw.rsplit_once('-').filter(|(_,v)|v.parse::<u32>().is_ok()).map_or(raw,|(a,_)|a);
    let label = match action {
        "commit"=>"创建提交前","amend"=>"追加提交前","reword"=>"修改提交信息前","pull-rebase"=>"变基拉取前",
        "rebase-onto"=>"变基前","history-squash"=>"压缩提交前","history-fixup"=>"修补提交前",
        "history-drop"=>"丢弃提交前","history-queue"=>"历史编辑队列前","reset-soft"=>"软重置前",
        "reset-mixed"=>"混合重置前","reset-hard"=>"硬重置前","restore-recovery"=>"恢复前",
        "restore-reflog"=>"引用日志恢复前",s if s.starts_with("reflog-")=>"引用日志保存点",_=>"危险操作前"
    };
    json!({"ref":reference,"shortRef":short,"sha":sha,"short":sha.get(..7).unwrap_or(sha),"subject":subject,
        "timestamp":ts,"time":time,"branch":branch,"action":action,"actionLabel":label})
}

impl Repo<'_> {
    pub fn points(&self) -> Result<Value> {
        let data = self.git(&["for-each-ref",PREFIX,"--sort=-refname","--format=%(refname)%00%(objectname)%00%(subject)"])?;
        let mut rows = Vec::new();
        for line in data.lines() {
            let mut f = line.split('\0');
            if let (Some(r),Some(sha),Some(sub)) = (f.next(),f.next(),f.next()) {
                rows.push(point(r,sha,sub));
            }
        }
        Ok(json!(rows))
    }

    pub fn reflog(&self) -> Result<Vec<Value>> {
        if self.head()?.is_empty() {return Ok(vec![]);}
        let data = self.git(&["log","-g","--max-count=80","--date=iso-strict","--format=%H%x00%h%x00%gd%x00%gs%x00%an%x00%ad","HEAD"])?;
        let mut rows = Vec::new();
        for (i,line) in data.lines().enumerate() {
            let f: Vec<_> = line.split('\0').collect();
            if f.len()<6 {continue}
            let action = f[3].split(':').next().unwrap_or("");
            rows.push(json!({"index":i,"sha":f[0],"short":f[1],"selector":f[2],"message":f[3],"action":action,"actionLabel":action,
                "author":f[4],"rawTime":f[5],"time":f[5].get(..19).unwrap_or(f[5]).replace('T'," ")}));
        }
        Ok(rows)
    }

    pub fn recover(&self, action:&str) -> Result<Value> {
        let head = self.head()?;
        if head.is_empty() {return Ok(Value::Null);}
        self.save_point(action,&head)
    }

    fn save_point(&self,action:&str,sha:&str) -> Result<Value> {
        let branch = self.branch()?;
        let ts = stamp(now());
        for attempt in 0..100 {
            let r = writes::recovery_ref(PREFIX.into(),ts.clone(),branch.clone(),action.into(),attempt);
            match self.git(&["update-ref",&r,sha,&"0".repeat(sha.len())]) {
                Ok(_) => return Ok(point(&r,sha,"")),
                Err(error) if self.git(&["show-ref","--verify",&r]).is_err() => return Err(error),
                _=>{}
            }
        }
        Err("恢复点重名过多，请稍后再试。".into())
    }

    pub fn recovery_action(&self,b:&Value) -> Result<Value> {
        let op = b.s("action");
        if matches!(op,"restoreReflogEntry"|"createRecoveryPointFromReflog"|"restoreRecoveryPoint") {
            let sha = self.resolve_commit(oid(b.s("sha"))?)?;
            let log = op!="restoreRecoveryPoint";
            if log {
                if !self.reflog()?.iter().any(|v|v.s("sha")==sha) {return Err("引用日志中没有这条记录，请刷新后再试。".into());}
                if op=="createRecoveryPointFromReflog" {
                    let point = self.save_point(&format!("reflog-{}",sha.get(..7).unwrap_or(&sha)),&sha)?;
                    return Ok(json!({"ok":true,"recovery":point,"output":"已从引用日志创建恢复点"}));
                }
            } else if !self.points()?.as_array().map(Vec::as_slice).unwrap_or_default().iter().any(|v|v["ref"]==b["ref"] && v.s("sha")==sha) {
                return Err("恢复点状态已过期，请刷新后重新选择。".into());
            }
            self.clean_local()?;
            self.protect_submodules()?;
            let before = self.recover(if log {"restore-reflog"} else {"restore-recovery"})?;
            self.run(writes::reset_args("hard".into(),sha)?)?;
            return Ok(json!({"ok":true,"output":"已恢复到选定提交","recovery":before}));
        }
        let points = self.points()?;
        let rows = points.as_array().map(Vec::as_slice).unwrap_or_default();
        let prune = op=="pruneRecoveryPoints";
        let entries = match op {
            "deleteRecoveryPoint"=>std::slice::from_ref(b),
            "deleteRecoveryPoints"=>b.rows("refs"),
            "pruneRecoveryPoints"=>b.rows("deleteRefs"),
            _=>return Err("未知恢复点操作".into())
        };
        let mut refs = HashSet::new();
        let mut safe = Vec::new();
        for entry in entries {
            let r = entry.s("ref");
            if !refs.insert(r) {continue;}
            if !rows.iter().any(|v| v.s("ref")==r && v["sha"]==entry["sha"]) {
                return Err("恢复点状态已过期，请刷新后重新选择。".into());
            }
            safe.push((r,entry.s("sha")));
        }
        if safe.len()>if prune {120} else {80} {return Err("一次删除的恢复点过多，请先缩小范围。".into());}
        let mut result = json!({"ok":true,"output":format!("已删除 {} 个恢复点",safe.len()),"deleted":safe.len()});
        if prune {
            let bound = |key:&str,max:u64| -> Result<u64> {
                if b[key].is_null() || b[key]=="" {return Ok(0);}
                b[key].as_u64().or_else(||b.s(key).parse().ok()).filter(|v|*v<=max).ok_or_else(|| "恢复点保留规则不合法".to_owned())
            };
            let days = bound("keepDays",3650)?;
            let limit = bound("maxPerBranch",500)?;
            if limit==0 && days==0 {return Err("请至少设置一个恢复点保留规则。".into());}
            let cutoff = stamp(now().saturating_sub(days.saturating_mul(86_400_000)));
            let mut counts = HashMap::new();
            let mut planned = Vec::new();
            for row in rows {
                let count = counts.entry(row.s("branch")).or_insert(0u64);
                *count += 1;
                let ts = row.s("timestamp");
                if (limit>0 && *count>limit) || (days>0 && ts.len()==15 && ts<cutoff.as_str()) {planned.push(row);}
            }
            if planned.len()!=refs.len() || planned.iter().any(|v|!refs.contains(v.s("ref"))) {
                return Err("恢复点清理预览已经变化，请刷新恢复点列表后重新清理。".into());
            }
            result["plan"] = json!({"keepDays":days,"maxPerBranch":limit,"deletePoints":planned,"deleteCount":safe.len(),"keepCount":rows.len()-safe.len()});
        } else if safe.is_empty() {return Err("请选择要删除的恢复点".into());}
        for (r,sha) in safe {self.git(&["update-ref","-d",r,sha])?;}
        Ok(result)
    }
}
