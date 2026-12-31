use crate::*;
use std::collections::HashSet;

pub fn lines(text:&str) -> Vec<Value> {
    let mut hunk: Option<u32> = None;
    let mut rows = Vec::new();
    for line in text.lines() {
        let kind = if line.starts_with("diff --git ") {
            hunk = None;
            "meta"
        } else if line.starts_with("@@ ") {
            hunk = Some(hunk.map_or(0, |i|i+1));
            "meta"
        } else if hunk.is_none() || line.starts_with("\\ No newline") { "meta" }
        else if line.starts_with('+') {"add"}
        else if line.starts_with('-') {"del"}
        else {"ctx"};
        rows.push(json!({"type":kind,"text":line,"hunkIndex":hunk}));
    }
    rows
}

pub fn number(v:&Value, max:usize) -> Result<usize> {
    v.as_u64().or_else(||v.as_str()?.parse().ok()).map(|n|n as usize)
        .filter(|n| *n<=max).ok_or_else(||"改动块序号或 Diff 行号不合法，请刷新后再试。".into())
}

fn range(start:usize,count:usize) -> String {
    if count==1 {start.to_string()} else {format!("{start},{count}")}
}

fn selected_patch(text:&str,b:&Value,mode:&str,hunk:Option<usize>) -> Result<String> {
    let mut selected = HashSet::new();
    if hunk.is_none() {
        if b.rows("lines").len()>300 { return Err("一次最多暂存 300 行，请分批操作。".into()); }
        for row in b.rows("lines") {
            selected.insert((number(&row["hunkIndex"],200)?,number(&row["lineIndex"],10000)?));
        }
        if selected.is_empty() {return Err("请选择要暂存的 Diff 行。".into())}
    }
    // 仅按 LF 切分补丁，保留工作区每行的 CR 和无行尾换行标记。
    let mut sections = text.trim_end_matches('\n').split("\n@@ ");
    let header = sections.next().unwrap_or("");
    let moved = mode=="unstage-moved-file";
    let new = mode=="unstage-new-file";
    let deleted = mode=="stage-deleted-file";
    let mut chunks = Vec::new();
    let mut changes = 0;
    let mut matched = 0;
    for (index,chunk) in sections.enumerate() {
        if let Some(which) = hunk {
            if index!=which { continue; }
            if !moved { return Ok(format!("{header}\n@@ {chunk}\n")); }
        }
        let (title,body) = chunk.split_once('\n').ok_or("Diff 块头不合法，请刷新后再试。")?;
        let mut fields = title.split_whitespace();
        let mut start = || -> Result<usize> {
            fields.next().and_then(|s|s.get(1..)?.split(',').next()?.parse().ok()).ok_or_else(||"Diff 块头不合法".into())
        };
        let old = start()?;
        let next = start()?;
        let mut kept = Vec::new();
        let mut included = false;
        let mut ordinal = 0;
        let before = matched;
        for line in body.split('\n') {
            if line.starts_with('\\') {
                if included { kept.push(line.to_owned()); }
                continue;
            }
            let choose = hunk.is_some() || selected.contains(&(index,ordinal));
            ordinal += 1;
            included = true;
            if !line.starts_with(['+','-']) {
                kept.push(line.to_owned());
                continue;
            }
            changes+=1;
            let add = line.starts_with('+');
            if choose {
                matched+=1;
                if moved || new {
                    kept.push(format!("{}{}",if add {'-'} else {'+'},&line[1..]));
                } else { kept.push(line.to_owned()); }
            } else if add == (mode=="unstage" || moved || new) {
                kept.push(format!(" {}",&line[1..]));
            } else { included = false; }
        }
        if before==matched {continue}
        let del_count = kept.iter().filter(|s|!s.starts_with(['+','\\'])).count();
        let add_count = kept.iter().filter(|s|!s.starts_with(['-','\\'])).count();
        let from = if moved || new {next} else {old};
        let to = if (new || deleted) && add_count==0 {0} else if from==0 {next} else {from};
        chunks.push(format!("@@ -{} +{} @@\n{}",range(from,del_count),range(to,add_count),kept.join("\n")));
    }
    if matched==0 || (hunk.is_none() && matched!=selected.len()) {
        return Err("部分 Diff 行已经变化，请刷新后再试。".into());
    }
    let mut prefix = header.to_string();
    if new || deleted || moved {
        let field = |start:&str|header.lines().find_map(|s|s.strip_prefix(start));
        let raw = field(if deleted {"--- "} else {"+++ "}).ok_or("Diff 头不完整")?;
        let target = raw.split('\t').next().unwrap_or("").get(2..).ok_or("Diff 路径不合法")?;
        let title = format!("diff --git a/{target} b/{target}");
        prefix = if !moved && changes==matched {
            let mode = field("new file mode ").or_else(||field("deleted file mode ")).unwrap_or("100644");
            format!("{title}\ndeleted file mode {mode}\n--- a/{target}\n+++ /dev/null")
        } else {format!("{title}\n--- a/{target}\n+++ b/{target}")};
    }
    Ok(format!("{prefix}\n{}\n", chunks.join("\n")))
}

impl Repo<'_> {
    pub fn diff_text(&self,file:&str,previous:&str,scope:&str,context:u32) -> Result<String> {
        if scope=="untracked" {
            let data = forkline_backend::editor::read(Path::new(&self.path),file,false)?;
            let Ok(text) = std::str::from_utf8(&data) else {return Ok(String::new())};
            if text.contains('\0') {return Ok(String::new())}
            let mut out = format!("diff --git a/{file} b/{file}\nnew file mode 100644\n--- /dev/null\n+++ b/{file}\n");
            let rows:Vec<_> = text.split_terminator('\n').collect();
            for (i,chunk) in rows.chunks(40).enumerate() {
                out.push_str(&format!("@@ -0,0 +{},{} @@\n",i*40+1,chunk.len()));
                for row in chunk {out.push('+');out.push_str(row);out.push('\n');}
            }
            if !text.is_empty() && !text.ends_with('\n') {out.push_str("\\ No newline at end of file\n");}
            return Ok(out);
        }
        let context = format!("--unified={context}");
        let mut args = vec!["diff","--find-renames","--find-copies","--no-ext-diff",&context];
        if scope=="staged" { args.push("--cached"); }
        args.extend(["--",file]);
        if !previous.is_empty() {args.push(previous);}
        self.git(&args)
    }

    pub fn patch_action(&self,b:&Value,row:&Value) -> Result<Value> {
        let action = b.s("action");
        let file = row.s("file");
        if row.flag("conflict") {return Err("请先解决冲突。".into())}
        let unstaging = action.starts_with("unstage");
        let untracked = row.s("indexStatus")=="?";
        let kind = if unstaging {"unstage"} else if action=="discardWorktreeHunk" {"discard"} else {"stage"};
        if unstaging != (b.s("scope")=="staged") || (untracked && kind!="stage") {
            return Err("文件状态已经变化，请刷新后再试。".into());
        }
        let scope = if unstaging {"staged"} else if untracked {"untracked"} else {"unstaged"};
        let whole = action.ends_with("Hunk");
        let zero = whole && !untracked && b["diffContext"]==0;
        let diff = self.diff_text(file,row.s("previousFile"),scope,if zero {0} else {8})?;
        let moved = unstaging && (diff.contains("\nrename from ") || diff.contains("\ncopy from "));
        let mode = if moved {"unstage-moved-file"} else if unstaging && diff.contains("\n--- /dev/null\n") {"unstage-new-file"}
            else if !unstaging && diff.contains("\n+++ /dev/null\n") {"stage-deleted-file"} else {kind};
        let index = if whole {Some(number(&b["hunkIndex"],200)?)} else {None};
        let patch = selected_patch(&diff,b,mode,index)?;
        let temp = Temp::write(patch.as_bytes())?;
        let args = if whole { writes::patch_args(kind.into(),temp.path(),zero,moved)? }
            else {writes::selected_line_args(mode.into(),temp.path())?};
        self.run(args)?;
        if !whole {
            let verb = if unstaging {"已取消暂存所选"} else {"已暂存所选"};
            return Ok(output(format!("{verb} {} 行",b.rows("lines").len())));
        }
        Ok(output(match kind {"stage"=>"已暂存所选改动","unstage"=>"已取消暂存所选改动",_=>"工作区改动块已丢弃"}))
    }
}
