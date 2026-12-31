use crate::*;
use forkline_backend::editor;
use windows_sys::Win32::Globalization::*;

const EDIT: usize = 1024 * 1024;
const VIEW: usize = 16 * EDIT;

fn home() -> PathBuf {
    std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default()
}

pub fn resolve(value: &str) -> Result<PathBuf> {
    let input = value.trim().replace('/', "\\");
    if input.is_empty() { return Err("请选择文件夹".into()); }
    let path = if input == "~" { home() }
        else if let Some(rest) = input.strip_prefix("~\\") { home().join(rest) }
        else { PathBuf::from(input) };
    std::path::absolute(path).map_err(|e|e.to_string())
}

fn compare_wide_names(left: &[u16], right: &[u16]) -> std::cmp::Ordering {
    let (Ok(left_len), Ok(right_len)) = (i32::try_from(left.len()), i32::try_from(right.len())) else {
        return left.cmp(right);
    };
    let code = unsafe {
        CompareStringEx(
            windows_sys::w!("zh-CN"),
            SORT_DIGITSASNUMBERS,
            left.as_ptr(),
            left_len,
            right.as_ptr(),
            right_len,
            std::ptr::null(),
            std::ptr::null(),
            0,
        )
    };
    // CompareStringEx returns 0 on failure; falling back avoids breaking sort_by strict weak ordering.
    match code {
        1 => std::cmp::Ordering::Less,
        2 => std::cmp::Ordering::Equal,
        3 => std::cmp::Ordering::Greater,
        _ => left.cmp(right),
    }
}

fn folder_order(a: &Path, b: &Path) -> std::cmp::Ordering {
    let wide = |p: &Path| {
        p.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .encode_utf16()
            .collect::<Vec<_>>()
    };
    let left = wide(a);
    let right = wide(b);
    compare_wide_names(&left, &right)
}

pub fn browse(input: &str, repo: &str) -> Result<Value> {
    let path = if !input.is_empty() { resolve(input)? } else if !repo.is_empty() { PathBuf::from(repo) } else { home() };
    let mut scan = forkline_backend::browse::scan(&path).map_err(|e|e.to_string())?;
    scan.entries.sort_by(|a,b|folder_order(&a.0,&b.0));
    let mut candidates = Vec::new();
    let mut entries = Vec::new();
    for (dir, is_git) in scan.entries {
        if is_git && scan.ancestor.is_none() { candidates.push(dir.clone()); }
        if entries.len() < 300 {
            entries.push(json!({"name":dir.file_name().unwrap_or_default().to_string_lossy(),"path":dir,"isGit":is_git}));
        }
    }
    let is_git = scan.ancestor.as_ref() == Some(&path);
    let target = if candidates.len() == 1 { candidates[0].clone() } else { scan.ancestor.unwrap_or_default() };
    let mut roots = Vec::new();
    for disk in 'A'..='Z' {
        let drive = format!("{disk}:\\");
        if Path::new(&drive).is_dir() { roots.push(json!({"path":drive,"name":drive})); }
    }
    let mut shortcuts = Vec::new();
    for (label,dir) in [("当前仓库",PathBuf::from(repo)),("桌面",home().join("Desktop")),("下载",home().join("Downloads")),
                        ("文档",home().join("Documents")),("用户目录",home())] {
        if dir.is_dir() { shortcuts.push(json!({"name":label,"path":dir})); }
    }
    Ok(json!({"current":path,"parent":path.parent().unwrap_or_else(|| Path::new("")),"roots":roots,"shortcuts":shortcuts,
        "isGit":is_git,"entries":entries,"repositoryPath":target,"repositoryCandidates":candidates}))
}

// 先按文件原编码转换，再逐字节往返校验。系统替代字符不能当成成功。
pub(crate) fn decode_codepage(data: &[u8], cp: u32) -> Option<String> {
    if data.is_empty() {
        return Some(String::new());
    }
    let data_len = i32::try_from(data.len()).ok()?;
    let mut buf = vec![0u16; data.len()];
    let buf_len = i32::try_from(buf.len()).ok()?;
    let n = unsafe {
        MultiByteToWideChar(
            cp,
            MB_ERR_INVALID_CHARS,
            data.as_ptr(),
            data_len,
            buf.as_mut_ptr(),
            buf_len,
        )
    };
    if n <= 0 {
        return None;
    }
    String::from_utf16(&buf[..n as usize]).ok()
}

pub(crate) fn encode_codepage(text: &str, cp: u32) -> Option<Vec<u8>> {
    if text.is_empty() {
        return Some(Vec::new());
    }
    let wide: Vec<_> = text.encode_utf16().collect();
    let wide_len = i32::try_from(wide.len()).ok()?;
    let cap = wide.len().checked_mul(4)?;
    let mut buf = vec![0u8; cap];
    let buf_len = i32::try_from(buf.len()).ok()?;
    // CP 54936 (GB18030) requires dwFlags = 0 and lpUsedDefaultChar = NULL per Win32 docs.
    let (flags, used_ptr, mut used_default) = if cp == 54936 {
        (0u32, std::ptr::null_mut(), 0i32)
    } else {
        (WC_NO_BEST_FIT_CHARS, std::ptr::null_mut(), 0i32)
    };
    let lp_used = if cp == 54936 { used_ptr } else { &mut used_default as *mut i32 };
    let n = unsafe {
        WideCharToMultiByte(
            cp,
            flags,
            wide.as_ptr(),
            wide_len,
            buf.as_mut_ptr(),
            buf_len,
            std::ptr::null(),
            lp_used,
        )
    };
    if n <= 0 || used_default != 0 {
        return None;
    }
    buf.truncate(n as usize);
    Some(buf)
}

fn decode(data: &[u8], cp: u32) -> Option<String> {
    decode_codepage(data, cp)
}

fn encode(text: &str, cp: u32) -> Option<Vec<u8>> {
    encode_codepage(text, cp)
}

fn payload(file: &str, data:&[u8]) -> Result<Value> {
    if data.len()>VIEW {return Err("文件超过 16 MiB，当前对照窗口暂不支持打开。".into())}
    let (content,bom,ending,encoding) = if let Some(text) = editor::utf8(data)? {
        (text.content.to_owned(),text.bom,text.line_ending,"utf-8")
    } else {
        let mut decoded = None;
        for (cp,encoding) in [(936,"gbk"),(54936,"gb18030")] {
            let Some(text) = decode(data,cp) else {continue};
            if encode(&text,cp).as_deref() != Some(data) { continue; }
            let ending = match text.find(['\r','\n']) {
                Some(n) if text[n..].starts_with("\r\n") => "crlf",
                Some(n) if text.as_bytes()[n]==b'\r' => "cr",
                _ => "lf",
            };
            decoded = Some((text,false,ending,encoding));
            break;
        }
        decoded.ok_or("文件不是有效的 UTF-8、GBK 或 GB18030 文本，当前编辑器无法打开。")?
    };
    Ok(json!({"file":file,"content":content,"encoding":encoding,"bom":bom,"lineEnding":ending,
        "snapshot":editor::snapshot(data),"byteLength":data.len(),"exists":true,"largeFile":data.len()>EDIT}))
}

fn empty() -> Value {
    json!({"content":"","exists":false,"encoding":"","bom":false,"lineEnding":"","byteLength":0,"largeFile":false})
}

impl Repo<'_> {
    pub fn save(&self,b: &Value) -> Result<Value> {
        let file = file_name(b.s("file"))?;
        let root = Path::new(&self.path);
        let cur = payload(&file,&editor::read(root,&file,true)?)?;
        let expected = b.s("expectedSnapshot");
        if expected != cur.s("snapshot") {return Err("文件已被其他程序修改，请重新打开文件后再保存。".into())}
        let content = b["content"].as_str().ok_or("文件内容不合法")?;
        let mut bytes = editor::encode_utf8(content,cur.s("lineEnding"),cur.flag("bom"));
        let encoding = cur.s("encoding");
        if encoding!="utf-8" {
            let cp = if encoding=="gbk" {936} else {54936};
            let text = std::str::from_utf8(&bytes).map_err(|e|e.to_string())?;
            bytes = encode(text,cp).filter(|v|decode(v,cp).as_deref()==Some(text))
                .ok_or_else(||format!("{} 无法表示部分字符，文件未保存。请修改这些字符后重试。",encoding.to_uppercase()))?;
        }
        let mut v = payload(&file,&bytes)?;
        editor::save(root,&file,&bytes,expected)?;
        v["output"] = json!("文件已保存");
        Ok(v)
    }

    fn blob(&self, object:&str, file:&str, strict:bool) -> Result<Value> {
        let data = match self.bytes(&["cat-file","blob",object], &[]) {
            Ok(v) => v,
            Err(err) => {
                if let Ok(size) = self.value(&["cat-file","-s",object]) {
                    if size.parse::<usize>().unwrap_or(0)>VIEW { return Err("文件超过 16 MiB".into()); }
                    return Err(err);
                }
                return Ok(empty());
            }
        };
        match payload(file,&data) {
            Err(e) if !strict => Ok(json!({"exists":true,"content":"","encoding":"","lineEnding":"","byteLength":data.len(),"unavailable":e,"largeFile":data.len()>EDIT})),
            other => other,
        }
    }

    pub fn file_view(&self,page:&str,q:&Value) -> Result<Value> {
        let file = file_name(q.s("file"))?;
        let previous = if q.s("previousFile").is_empty() {String::new()} else {file_name(q.s("previousFile"))?};
        if page == "commit-file" {
            let sha = oid(q.s("sha"))?;
            let line = self.value(&["rev-list","--parents","-1",sha])?;
            let mut revisions = line.split_whitespace();
            let commit = revisions.next().ok_or("提交不存在")?;
            let parent = revisions.next().unwrap_or("");
            let old_file = if previous.is_empty() {&file} else {&previous};
            let mut cur = self.blob(&format!("{commit}:{file}"),&file,true)?;
            let old = if parent.is_empty() {empty()} else {self.blob(&format!("{parent}:{old_file}"),old_file,true)?};
            cur["file"] = json!(file);
            cur["commit"] = json!(commit);
            cur["parent"] = json!(parent);
            cur["previousFile"] = json!(previous);
            attach_old(&mut cur,old_file,&old,true);
            return Ok(cur);
        }
        let status = worktree::parse_status(self.status()?);
        let scope = q.s("scope");
        let item = status.iter().find(|i|i.file==file && match scope {
            "staged" => i.staged, "unstaged" => i.unstaged, _ => true,
        });
        let untracked = item.is_some_and(|i|i.index_status=="?");
        let prev = item.map(|i|i.previous_file.as_str()).unwrap_or("");
        if page=="worktree-diff" {
            let requested = if scope.is_empty() {"auto"} else {scope};
            let mut selected = if requested=="staged" {"staged"} else if untracked {"untracked"} else {"unstaged"};
            let mut bytes = self.diff_bytes(&file,prev,selected,8)?;
            if bytes.is_empty() && requested=="auto" {
                selected = "staged";
                bytes = self.diff_bytes(&file,prev,selected,8)?;
            }
            return Ok(json!({"file":file,"previousFile":prev,"scope":selected,"requestedScope":requested,"diff":patch::lines_from_bytes(&bytes)}));
        }
        let mut cur = payload(&file,&editor::read(Path::new(&self.path),&file,false)?)?;
        let conflict = item.is_some_and(|i|i.conflict);
        let old = if conflict {empty()} else { self.blob(&format!(":{file}"),&file,false)? };
        let versions = if conflict {
            json!({"ours":self.blob(&format!(":2:{file}"),&file,false)?,
                   "theirs":self.blob(&format!(":3:{file}"),&file,false)?})
        } else {Value::Null};
        let large = versions["ours"].flag("largeFile") || versions["theirs"].flag("largeFile");
        attach_old(&mut cur,&file,&old,large);
        cur["oldSource"] = json!("index");
        cur["oldUnavailable"] = json!(if conflict {"冲突文件的暂存区没有单一版本，请先解决冲突。"} else {old.s("unavailable")});
        cur["conflict"] = json!(conflict);
        cur["conflictVersions"] = versions;
        cur["previousFile"] = json!(if previous.is_empty() {prev} else {&previous});
        let mut diff = vec![];
        let mut scope = "";
        if !cur.flag("readOnly") && !conflict && item.is_some_and(|i|i.unstaged) {
            scope = if untracked {"untracked"} else {"unstaged"};
            diff = patch::lines_from_bytes(&self.diff_bytes(&file,prev,scope,0)?);
        }
        cur["diffScope"] = json!(scope);
        cur["diffContext"] = json!(0);
        cur["canStage"] = json!(!diff.is_empty());
        cur["diff"] = Value::Array(diff);
        Ok(cur)
    }
}

fn attach_old(cur:&mut Value,file:&str,old:&Value,readonly:bool) {
    cur["oldFile"] = json!(file);
    for (key,source) in [("oldExists","exists"),("oldContent","content"),("oldEncoding","encoding"),
        ("oldByteLength","byteLength"),("oldBom","bom"),("oldLineEnding","lineEnding")] {
        cur[key] = old[source].clone();
    }
    cur["largeFile"] = json!(cur.flag("largeFile") || old.flag("largeFile"));
    cur["readOnly"] = json!(readonly || cur.flag("largeFile"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compare_wide_names_uses_natural_digit_order_and_is_transitive() {
        let w = |s: &str| s.encode_utf16().collect::<Vec<_>>();
        let f2 = w("file2");
        let f10 = w("file10");
        let f100 = w("file100");
        assert_eq!(compare_wide_names(&f2, &f10), std::cmp::Ordering::Less);
        assert_eq!(compare_wide_names(&f10, &f2), std::cmp::Ordering::Greater);
        assert_eq!(compare_wide_names(&f10, &f100), std::cmp::Ordering::Less);
        assert_eq!(compare_wide_names(&f2, &f100), std::cmp::Ordering::Less);
        assert_eq!(compare_wide_names(&f2, &f2), std::cmp::Ordering::Equal);
    }

    #[test]
    fn encode_codepage_rejects_unrepresentable_gbk_char_and_accepts_gb18030() {
        assert!(encode_codepage("原文𠀀", 936).is_none());
        let gb18030 = encode_codepage("原文𠀀", 54936).expect("gb18030 encodes ext-B");
        assert_eq!(decode_codepage(&gb18030, 54936).as_deref(), Some("原文𠀀"));
        let gbk = encode_codepage("中文测试", 936).expect("gbk encodes basic CJK");
        assert_eq!(decode_codepage(&gbk, 936).as_deref(), Some("中文测试"));
    }
}
