use std::collections::HashMap;

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileStatus {
    pub state: String,
    pub file: String,
    pub extra: String,
    pub conflict: bool,
    pub staged: bool,
    pub unstaged: bool,
    pub index_status: String,
    pub worktree_status: String,
    pub previous_file: String,
}

pub fn parse_status(output: String) -> Vec<FileStatus> {
    let mut files = Vec::new();
    let mut records = output.split('\0').filter(|record| !record.is_empty());
    while let Some(record) = records.next() {
        let Some(file) = record.get(3..) else { continue };
        let Some(status) = record.get(..2) else { continue };
        let index = status.as_bytes()[0];
        let worktree = status.as_bytes()[1];
        // Git 的 -z 模式先给出目标路径，重命名或复制的源路径单独占一条。
        let previous = if matches!(index, b'R' | b'C') {
            records.next().unwrap_or("")
        } else {
            ""
        };
        let conflict = index == b'U' || worktree == b'U' || matches!(status, "AA" | "DD");
        let display = if worktree != b' ' { worktree } else { index };
        let state = match display {
            _ if conflict => "C",
            b'A' | b'?' => "A",
            b'D' => "D",
            b'R' => "R",
            _ => "M",
        };
        let extra = status.trim();
        files.push(FileStatus {
            state: state.into(),
            file: file.into(),
            extra: if extra.is_empty() { "M" } else { extra }.into(),
            conflict,
            staged: !matches!(index, b' ' | b'?'),
            unstaged: worktree != b' ' || index == b'?',
            index_status: char::from(index).to_string().trim().into(),
            worktree_status: char::from(worktree).to_string().trim().into(),
            previous_file: previous.into(),
        });
    }
    files
}

pub fn parse_index(outputs: Vec<String>) -> Vec<Vec<String>> {
    let mut entries: HashMap<&str, Vec<String>> = HashMap::new();
    for output in &outputs {
        for record in output.split('\0') {
            let Some((metadata, file)) = record.split_once('\t') else { continue };
            let mut fields = metadata.split_whitespace();
            let (Some(mode), Some(sha), Some(stage)) = (fields.next(), fields.next(), fields.next()) else {
                continue;
            };
            if !file.is_empty() {
                entries.entry(file).or_default().push(format!("{mode}:{sha}:{stage}"));
            }
        }
    }
    // 冲突文件可能有多条索引记录，排序后再计算快照。
    entries.into_iter().map(|(path, mut rows)| {
        rows.sort_unstable();
        vec![path.to_owned(), rows.join(",")]
    }).collect()
}
