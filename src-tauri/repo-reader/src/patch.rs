use crate::*;
use std::collections::HashSet;

pub fn lines(text: &str) -> Vec<Value> {
    lines_from_bytes(text.as_bytes())
}

// 逐行解码用于前端展示，兼容“UTF-8 路径头 + GBK/GB18030 内容行”混合 Diff。
pub fn lines_from_bytes(raw: &[u8]) -> Vec<Value> {
    let mut hunk: Option<u32> = None;
    let mut rows = Vec::new();
    let trimmed = raw.strip_suffix(b"\n").unwrap_or(raw);
    if raw.is_empty() {
        return rows;
    }
    for segment in trimmed.split(|&b| b == b'\n') {
        let line_bytes = segment.strip_suffix(b"\r").unwrap_or(segment);
        let kind = if line_bytes.starts_with(b"diff --git ") {
            hunk = None;
            "meta"
        } else if line_bytes.starts_with(b"@@ ") {
            hunk = Some(hunk.map_or(0, |i| i + 1));
            "meta"
        } else if hunk.is_none() || line_bytes.starts_with(b"\\ No newline") {
            "meta"
        } else if line_bytes.starts_with(b"+") {
            "add"
        } else if line_bytes.starts_with(b"-") {
            "del"
        } else {
            "ctx"
        };
        rows.push(json!({"type": kind, "text": git::decode_text(line_bytes), "hunkIndex": hunk}));
    }
    rows
}

pub fn number(v: &Value, max: usize) -> Result<usize> {
    v.as_u64().or_else(|| v.as_str()?.parse().ok()).map(|n| n as usize)
        .filter(|n| *n <= max).ok_or_else(|| "改动块序号或 Diff 行号不合法，请刷新后再试。".into())
}

fn range(start: usize, count: usize) -> String {
    if count == 1 { start.to_string() } else { format!("{start},{count}") }
}

fn contains_subslice(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() {
        return true;
    }
    haystack.windows(needle.len()).any(|w| w == needle)
}

fn split_subslice<'a>(haystack: &'a [u8], needle: &[u8]) -> Vec<&'a [u8]> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return vec![haystack];
    }
    let mut parts = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i + needle.len() <= haystack.len() {
        if &haystack[i..i + needle.len()] == needle {
            parts.push(&haystack[start..i]);
            i += needle.len();
            start = i;
        } else {
            i += 1;
        }
    }
    parts.push(&haystack[start..]);
    parts
}

fn split_once_byte(bytes: &[u8], sep: u8) -> Option<(&[u8], &[u8])> {
    let pos = bytes.iter().position(|&b| b == sep)?;
    Some((&bytes[..pos], &bytes[pos + 1..]))
}

fn join_bytes(items: &[Vec<u8>], sep: u8) -> Vec<u8> {
    let total: usize = items.iter().map(Vec::len).sum::<usize>() + items.len().saturating_sub(1);
    let mut out = Vec::with_capacity(total);
    for (idx, item) in items.iter().enumerate() {
        if idx > 0 {
            out.push(sep);
        }
        out.extend_from_slice(item);
    }
    out
}

// 全程按原始字节重组补丁，仅识别 ASCII 补丁头与行前缀，确保 GBK/GB18030 内容字节无损。
pub(crate) fn selected_patch_bytes(raw: &[u8], b: &Value, mode: &str, hunk: Option<usize>) -> Result<Vec<u8>> {
    let mut selected = HashSet::new();
    if hunk.is_none() {
        if b.rows("lines").len() > 300 {
            return Err("一次最多暂存 300 行，请分批操作。".into());
        }
        for row in b.rows("lines") {
            selected.insert((number(&row["hunkIndex"], 200)?, number(&row["lineIndex"], 10000)?));
        }
        if selected.is_empty() {
            return Err("请选择要暂存的 Diff 行。".into());
        }
    }
    // 仅按单个末尾 LF 剥离行尾，保留 diff.suppressBlankEmpty=true 下的末尾空上下文行及每行 CR。
    let trimmed = raw.strip_suffix(b"\n").unwrap_or(raw);
    let sections_vec = split_subslice(trimmed, b"\n@@ ");
    let mut sections = sections_vec.into_iter();
    let header = sections.next().unwrap_or(b"");
    let moved = mode == "unstage-moved-file";
    let new = mode == "unstage-new-file";
    let deleted = mode == "stage-deleted-file";
    let mut chunks: Vec<Vec<u8>> = Vec::new();
    let mut changes = 0usize;
    let mut matched = 0usize;

    for (index, chunk) in sections.enumerate() {
        if let Some(which) = hunk {
            if index != which {
                continue;
            }
            if !moved {
                let mut out = Vec::with_capacity(header.len() + 4 + chunk.len() + 1);
                out.extend_from_slice(header);
                out.extend_from_slice(b"\n@@ ");
                out.extend_from_slice(chunk);
                out.push(b'\n');
                return Ok(out);
            }
        }
        let (title, body) = split_once_byte(chunk, b'\n')
            .ok_or("Diff 块头不合法，请刷新后再试。")?;
        let mut fields = title.split(|&c| c.is_ascii_whitespace()).filter(|s| !s.is_empty());
        let mut start = || -> Result<usize> {
            let token = fields.next().ok_or_else(|| "Diff 块头不合法".to_owned())?;
            let rest = token.get(1..).ok_or_else(|| "Diff 块头不合法".to_owned())?;
            let num = rest.split(|&c| c == b',').next().unwrap_or(rest);
            std::str::from_utf8(num)
                .ok()
                .and_then(|s| s.parse().ok())
                .ok_or_else(|| "Diff 块头不合法".to_owned())
        };
        let old = start()?;
        let next = start()?;
        let mut kept: Vec<Vec<u8>> = Vec::new();
        let mut included = false;
        let mut ordinal = 0usize;
        let before = matched;

        for line in body.split(|&c| c == b'\n') {
            if line.starts_with(b"\\") {
                if included {
                    kept.push(line.to_vec());
                }
                continue;
            }
            let choose = hunk.is_some() || selected.contains(&(index, ordinal));
            ordinal += 1;
            included = true;
            let first = line.first().copied();
            if !matches!(first, Some(b'+' | b'-')) {
                kept.push(line.to_vec());
                continue;
            }
            changes += 1;
            let add = first == Some(b'+');
            if choose {
                matched += 1;
                if moved || new {
                    let mut flipped = Vec::with_capacity(line.len());
                    flipped.push(if add { b'-' } else { b'+' });
                    flipped.extend_from_slice(&line[1..]);
                    kept.push(flipped);
                } else {
                    kept.push(line.to_vec());
                }
            } else if add == (mode == "unstage" || moved || new) {
                let mut ctx = Vec::with_capacity(line.len());
                ctx.push(b' ');
                ctx.extend_from_slice(&line[1..]);
                kept.push(ctx);
            } else {
                included = false;
            }
        }
        if before == matched {
            continue;
        }
        let del_count = kept.iter().filter(|s| !matches!(s.first(), Some(b'+' | b'\\'))).count();
        let add_count = kept.iter().filter(|s| !matches!(s.first(), Some(b'-' | b'\\'))).count();
        let from = if moved || new { next } else { old };
        let to = if (new || deleted) && add_count == 0 { 0 } else if from == 0 { next } else { from };
        let mut rebuilt = format!("@@ -{} +{} @@\n", range(from, del_count), range(to, add_count)).into_bytes();
        rebuilt.extend_from_slice(&join_bytes(&kept, b'\n'));
        chunks.push(rebuilt);
    }

    if matched == 0 || (hunk.is_none() && matched != selected.len()) {
        return Err("部分 Diff 行已经变化，请刷新后再试。".into());
    }

    let mut prefix = header.to_vec();
    if new || deleted || moved {
        let field = |prefix_bytes: &[u8]| -> Option<&[u8]> {
            header.split(|&b| b == b'\n').find_map(|line| {
                let clean = line.strip_suffix(b"\r").unwrap_or(line);
                clean.strip_prefix(prefix_bytes)
            })
        };
        let raw_target = field(if deleted { b"--- " } else { b"+++ " }).ok_or("Diff 头不完整")?;
        let target_field = raw_target.split(|&b| b == b'\t').next().unwrap_or(b"");
        let target = target_field.get(2..).ok_or("Diff 路径不合法")?;
        let mut title = Vec::with_capacity(14 + target.len() * 2);
        title.extend_from_slice(b"diff --git a/");
        title.extend_from_slice(target);
        title.extend_from_slice(b" b/");
        title.extend_from_slice(target);

        let mut rebuilt_prefix = Vec::new();
        rebuilt_prefix.extend_from_slice(&title);
        if !moved && changes == matched {
            let file_mode = field(b"new file mode ")
                .or_else(|| field(b"deleted file mode "))
                .unwrap_or(b"100644");
            rebuilt_prefix.extend_from_slice(b"\ndeleted file mode ");
            rebuilt_prefix.extend_from_slice(file_mode);
            rebuilt_prefix.extend_from_slice(b"\n--- a/");
            rebuilt_prefix.extend_from_slice(target);
            rebuilt_prefix.extend_from_slice(b"\n+++ /dev/null");
        } else {
            rebuilt_prefix.extend_from_slice(b"\n--- a/");
            rebuilt_prefix.extend_from_slice(target);
            rebuilt_prefix.extend_from_slice(b"\n+++ b/");
            rebuilt_prefix.extend_from_slice(target);
        }
        prefix = rebuilt_prefix;
    }

    let mut out = Vec::with_capacity(prefix.len() + 2);
    out.extend_from_slice(&prefix);
    out.push(b'\n');
    out.extend_from_slice(&join_bytes(&chunks, b'\n'));
    out.push(b'\n');
    Ok(out)
}

impl Repo<'_> {
    pub fn diff_bytes(&self, file: &str, previous: &str, scope: &str, context: u32) -> Result<Vec<u8>> {
        if scope == "untracked" {
            let data = forkline_backend::editor::read(Path::new(&self.path), file, false)?;
            if data.iter().any(|b| matches!(*b, 0..=8 | 14..=31 | 127)) {
                return Ok(Vec::new());
            }
            let mut out = format!(
                "diff --git a/{file} b/{file}\nnew file mode 100644\n--- /dev/null\n+++ b/{file}\n"
            )
            .into_bytes();
            if !data.is_empty() {
                let trimmed = data.strip_suffix(b"\n").unwrap_or(&data);
                let rows: Vec<&[u8]> = trimmed.split(|&c| c == b'\n').collect();
                for (i, chunk) in rows.chunks(40).enumerate() {
                    out.extend_from_slice(
                        format!("@@ -0,0 +{},{} @@\n", i * 40 + 1, chunk.len()).as_bytes(),
                    );
                    for row in chunk {
                        out.push(b'+');
                        out.extend_from_slice(row);
                        out.push(b'\n');
                    }
                }
                if !data.ends_with(b"\n") {
                    out.extend_from_slice(b"\\ No newline at end of file\n");
                }
            }
            return Ok(out);
        }
        let context = format!("--unified={context}");
        let mut args = vec!["diff", "--find-renames", "--find-copies", "--no-ext-diff", &context];
        if scope == "staged" {
            args.push("--cached");
        }
        args.extend(["--", file]);
        if !previous.is_empty() {
            args.push(previous);
        }
        self.bytes(&args, &[])
    }

    pub fn patch_action(&self, b: &Value, row: &Value) -> Result<Value> {
        let action = b.s("action");
        let file = row.s("file");
        if row.flag("conflict") {
            return Err("请先解决冲突。".into());
        }
        let unstaging = action.starts_with("unstage");
        let untracked = row.s("indexStatus") == "?";
        let kind = if unstaging {
            "unstage"
        } else if action == "discardWorktreeHunk" {
            "discard"
        } else {
            "stage"
        };
        if unstaging != (b.s("scope") == "staged") || (untracked && kind != "stage") {
            return Err("文件状态已经变化，请刷新后再试。".into());
        }
        let scope = if unstaging {
            "staged"
        } else if untracked {
            "untracked"
        } else {
            "unstaged"
        };
        let whole = action.ends_with("Hunk");
        let zero = whole && !untracked && b["diffContext"] == 0;
        let diff = self.diff_bytes(file, row.s("previousFile"), scope, if zero { 0 } else { 8 })?;
        let moved = unstaging
            && (contains_subslice(&diff, b"\nrename from ")
                || contains_subslice(&diff, b"\ncopy from "));
        let mode = if moved {
            "unstage-moved-file"
        } else if unstaging && contains_subslice(&diff, b"\n--- /dev/null\n") {
            "unstage-new-file"
        } else if !unstaging && contains_subslice(&diff, b"\n+++ /dev/null\n") {
            "stage-deleted-file"
        } else {
            kind
        };
        let index = if whole { Some(number(&b["hunkIndex"], 200)?) } else { None };
        let patch = selected_patch_bytes(&diff, b, mode, index)?;
        let temp = Temp::write(&patch)?;
        let args = if whole {
            writes::patch_args(kind.into(), temp.path(), zero, moved)?
        } else {
            writes::selected_line_args(mode.into(), temp.path())?
        };
        self.run(args)?;
        if !whole {
            let verb = if unstaging { "已取消暂存所选" } else { "已暂存所选" };
            return Ok(output(format!("{verb} {} 行", b.rows("lines").len())));
        }
        Ok(output(match kind {
            "stage" => "已暂存所选改动",
            "unstage" => "已取消暂存所选改动",
            _ => "工作区改动块已丢弃",
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_patch_bytes_preserves_raw_gbk_bytes_and_non_utf8_hunk_context() {
        let gbk_ctx = files::encode_codepage("第一行", 936).expect("gbk");
        let gbk_add1 = files::encode_codepage("新增甲", 936).expect("gbk");
        let gbk_add2 = files::encode_codepage("新增乙", 936).expect("gbk");
        let gbk_hdr = files::encode_codepage("// 中文函数", 936).expect("gbk");

        let mut raw_diff = Vec::new();
        raw_diff.extend_from_slice(b"diff --git a/demo.txt b/demo.txt\n--- a/demo.txt\n+++ b/demo.txt\n@@ -1,1 +1,3 @@ ");
        raw_diff.extend_from_slice(&gbk_hdr);
        raw_diff.extend_from_slice(b"\n ");
        raw_diff.extend_from_slice(&gbk_ctx);
        raw_diff.extend_from_slice(b"\n+");
        raw_diff.extend_from_slice(&gbk_add1);
        raw_diff.extend_from_slice(b"\n+");
        raw_diff.extend_from_slice(&gbk_add2);
        raw_diff.push(b'\n');

        let body = json!({"lines": [{"hunkIndex": 0, "lineIndex": 1}]});
        let patch = selected_patch_bytes(&raw_diff, &body, "stage", None).expect("build byte patch");
        assert!(contains_subslice(&patch, &gbk_ctx));
        assert!(contains_subslice(&patch, &gbk_add1));
        assert!(!contains_subslice(&patch, &gbk_add2));
        // 绝不包含 UTF-8 替换字符 EF BF BD。
        assert!(!contains_subslice(&patch, &[0xEF, 0xBF, 0xBD]));
    }

    #[test]
    fn lines_from_bytes_decodes_mixed_utf8_header_and_gbk_diff_body() {
        let gbk_line = files::encode_codepage("中文正文", 936).expect("gbk");
        let mut raw = Vec::new();
        raw.extend_from_slice("diff --git a/说明.txt b/说明.txt\n@@ -0,0 +1,1 @@\n+".as_bytes());
        raw.extend_from_slice(&gbk_line);
        raw.push(b'\n');

        let rows = lines_from_bytes(&raw);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0]["text"], "diff --git a/说明.txt b/说明.txt");
        assert_eq!(rows[2]["type"], "add");
        assert_eq!(rows[2]["text"], "+中文正文");
    }

    #[test]
    fn selected_patch_bytes_preserves_trailing_blank_context_line_under_suppress_blank_empty() {
        // 模拟 git config diff.suppressBlankEmpty true：末尾空上下文行为裸 LF（双 \n 结尾）。
        let raw_diff = b"diff --git a/demo.txt b/demo.txt\n--- a/demo.txt\n+++ b/demo.txt\n@@ -1,2 +1,3 @@\n line1\n+added\n\n";
        let body = json!({"lines": [{"hunkIndex": 0, "lineIndex": 1}]});
        let patch = selected_patch_bytes(raw_diff, &body, "stage", None).expect("build patch");
        let text = String::from_utf8(patch).expect("utf8 patch");
        assert!(text.contains("@@ -1,2 +1,3 @@"), "hunk header must keep trailing blank context line: {text:?}");
        assert!(text.ends_with("+added\n\n"), "must retain trailing blank context line: {text:?}");
    }
}
