use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::sync::Mutex;

pub const MAX_RENDERER_DRAFT_BYTES: usize = 8 * 1024 * 1024;
const MAX_REPOSITORY_PATH_CHARS: usize = 4096;
const MAX_FILE_PATH_CHARS: usize = 4096;
const MAX_COMMIT_SUMMARY_CHARS: usize = 64 * 1024;
const MAX_COMMIT_BODY_CHARS: usize = 2 * 1024 * 1024;
const MAX_DIAGNOSTIC_CHARS: usize = 260;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecoveryState {
    pub repo_path: String,
    pub file_editor_dirty: bool,
    pub file_editor_file: String,
    pub commit_draft_dirty: bool,
}

fn bounded_diagnostic(value: Option<&str>) -> String {
    value
        .unwrap_or_default()
        .trim()
        .chars()
        .take(MAX_DIAGNOSTIC_CHARS)
        .collect()
}

pub fn normalize_recovery_state(value: &Value) -> RecoveryState {
    let Some(obj) = value.as_object() else {
        return RecoveryState::default();
    };
    RecoveryState {
        repo_path: bounded_diagnostic(obj.get("repoPath").and_then(Value::as_str)),
        file_editor_dirty: obj
            .get("fileEditorDirty")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        file_editor_file: bounded_diagnostic(obj.get("fileEditorFile").and_then(Value::as_str)),
        commit_draft_dirty: obj
            .get("commitDraftDirty")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    }
}

fn strict_string(value: Option<&Value>, label: &str, max_chars: usize) -> Result<String, String> {
    match value {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(s)) => {
            if s.chars().count() > max_chars {
                return Err(format!("{label} is too large"));
            }
            Ok(s.clone())
        }
        Some(_) => Err(format!("{label} must be a string")),
    }
}

fn normalize_view_number(value: Option<&Value>, integer: bool) -> Option<Value> {
    let num = value?.as_f64()?;
    if !num.is_finite() {
        return None;
    }
    let clamped = if integer {
        num.trunc().clamp(0.0, 10_000_000.0)
    } else {
        num.clamp(0.0, 10_000_000.0)
    };
    if integer {
        Some(json!(clamped as i64))
    } else {
        Some(json!(clamped))
    }
}

fn normalize_draft_view(value: Option<&Value>) -> Option<Value> {
    let obj = value?.as_object()?;
    let mut view = Map::new();
    for (field, integer) in [
        ("line", true),
        ("left", false),
        ("oldLine", true),
        ("oldLeft", false),
        ("incomingLine", true),
        ("incomingLeft", false),
    ] {
        if let Some(v) = normalize_view_number(obj.get(field), integer) {
            view.insert(field.to_owned(), v);
        }
    }
    if view.is_empty() {
        None
    } else {
        Some(Value::Object(view))
    }
}

fn normalize_commit_draft(value: Option<&Value>) -> Result<Option<Value>, String> {
    let Some(obj) = value.and_then(Value::as_object) else {
        return Ok(None);
    };
    let summary = strict_string(obj.get("summary"), "commit summary", MAX_COMMIT_SUMMARY_CHARS)?;
    let body = strict_string(obj.get("body"), "commit body", MAX_COMMIT_BODY_CHARS)?;
    let amend = obj.get("amend").and_then(Value::as_bool).unwrap_or(false);
    if summary.trim().is_empty() && body.trim().is_empty() && !amend {
        return Ok(None);
    }
    Ok(Some(json!({
        "summary": summary,
        "body": body,
        "amend": amend
    })))
}

fn normalize_file_draft(value: Option<&Value>) -> Result<Option<Value>, String> {
    let Some(obj) = value.and_then(Value::as_object) else {
        return Ok(None);
    };
    let file = strict_string(obj.get("file"), "file path", MAX_FILE_PATH_CHARS)?
        .trim()
        .to_owned();
    let previous_file =
        strict_string(obj.get("previousFile"), "previous file path", MAX_FILE_PATH_CHARS)?
            .trim()
            .to_owned();
    let snapshot = strict_string(obj.get("snapshot"), "file snapshot", 64)?
        .trim()
        .to_ascii_lowercase();
    let content = strict_string(obj.get("content"), "file content", MAX_RENDERER_DRAFT_BYTES)?;
    if file.is_empty() && previous_file.is_empty() && snapshot.is_empty() && content.is_empty() {
        return Ok(None);
    }
    if file.is_empty() {
        return Err("file path is required".into());
    }
    if snapshot.len() != 64 || !snapshot.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return Err("file snapshot must be a SHA-256 value".into());
    }
    let mut normalized = Map::new();
    normalized.insert("file".into(), json!(file));
    normalized.insert("previousFile".into(), json!(previous_file));
    normalized.insert("snapshot".into(), json!(snapshot));
    normalized.insert("content".into(), json!(content));
    if let Some(view) = normalize_draft_view(obj.get("view")) {
        normalized.insert("view".into(), view);
    }
    Ok(Some(Value::Object(normalized)))
}

pub fn normalize_renderer_draft(
    value: &Value,
    max_bytes: usize,
) -> Result<Option<Value>, String> {
    if value.is_null() {
        return Ok(None);
    }
    let Some(obj) = value.as_object() else {
        return Err("renderer draft must be an object".into());
    };
    let commit = normalize_commit_draft(obj.get("commit"))?;
    let file_editor = normalize_file_draft(obj.get("fileEditor"))?;
    if commit.is_none() && file_editor.is_none() {
        return Ok(None);
    }
    let repo_path = strict_string(
        obj.get("repoPath"),
        "repository path",
        MAX_REPOSITORY_PATH_CHARS,
    )?
    .trim()
    .to_owned();
    if repo_path.is_empty() {
        return Err("repository path is required".into());
    }
    let mut out = Map::new();
    out.insert("repoPath".into(), json!(repo_path));
    if let Some(commit_val) = commit {
        out.insert("commit".into(), commit_val);
    }
    if let Some(file_val) = file_editor {
        out.insert("fileEditor".into(), file_val);
    }
    let result = Value::Object(out);
    let encoded_len = serde_json::to_vec(&result)
        .map_err(|e| e.to_string())?
        .len();
    if encoded_len > max_bytes {
        return Err("renderer recovery draft exceeds 8 MiB".into());
    }
    Ok(Some(result))
}

/// 仅驻留主进程内存的崩溃恢复草稿存储，绝不写入磁盘。
pub struct RendererDraftStore {
    max_bytes: usize,
    draft: Mutex<Option<Value>>,
    state: Mutex<RecoveryState>,
}

impl Default for RendererDraftStore {
    fn default() -> Self {
        Self::new(MAX_RENDERER_DRAFT_BYTES)
    }
}

impl RendererDraftStore {
    pub fn new(max_bytes: usize) -> Self {
        Self {
            max_bytes: max_bytes.max(1),
            draft: Mutex::new(None),
            state: Mutex::new(RecoveryState::default()),
        }
    }

    pub fn save(&self, value: &Value) -> Result<bool, String> {
        let normalized = normalize_renderer_draft(value, self.max_bytes)?;
        let mut slot = self.draft.lock().unwrap_or_else(|e| e.into_inner());
        *slot = normalized;
        Ok(true)
    }

    pub fn read(&self) -> Option<Value> {
        let slot = self.draft.lock().unwrap_or_else(|e| e.into_inner());
        slot.clone()
    }

    pub fn clear(&self) {
        let mut slot = self.draft.lock().unwrap_or_else(|e| e.into_inner());
        *slot = None;
    }

    pub fn report_state(&self, value: &Value) -> RecoveryState {
        let normalized = normalize_recovery_state(value);
        let mut slot = self.state.lock().unwrap_or_else(|e| e.into_inner());
        *slot = normalized.clone();
        normalized
    }

    pub fn recovery_state(&self) -> RecoveryState {
        let slot = self.state.lock().unwrap_or_else(|e| e.into_inner());
        slot.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALID_SHA256: &str =
        "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    #[test]
    fn draft_store_saves_reads_clones_and_clears_in_memory() {
        let store = RendererDraftStore::default();
        assert!(store.read().is_none());

        let saved = store
            .save(&json!({
                "repoPath": "D:\\Work\\Forkline",
                "commit": {"summary": "feat: test", "body": "detail", "amend": false},
                "fileEditor": {
                    "file": "src/main.rs",
                    "previousFile": "",
                    "snapshot": VALID_SHA256.to_uppercase(),
                    "content": "fn main() {}\n",
                    "view": {"line": 12.8, "left": 4.5, "oldLine": -3}
                }
            }))
            .expect("save valid draft");
        assert!(saved);

        let restored = store.read().expect("read saved draft");
        assert_eq!(restored["repoPath"], "D:\\Work\\Forkline");
        assert_eq!(restored["fileEditor"]["snapshot"], VALID_SHA256);
        assert_eq!(restored["fileEditor"]["view"]["line"], 12);
        assert_eq!(restored["fileEditor"]["view"]["oldLine"], 0);

        store.save(&Value::Null).expect("clear via null");
        assert!(store.read().is_none());
    }

    #[test]
    fn draft_store_rejects_invalid_hex_and_oversized_without_clobbering_previous() {
        let store = RendererDraftStore::new(512);
        store
            .save(&json!({
                "repoPath": "D:\\Repo",
                "commit": {"summary": "keep me", "body": "", "amend": false}
            }))
            .expect("save initial");

        // 非法 SHA-256 快照应被拒绝。
        assert!(store
            .save(&json!({
                "repoPath": "D:\\Repo",
                "fileEditor": {
                    "file": "a.txt",
                    "snapshot": "not-a-sha256",
                    "content": "abc"
                }
            }))
            .is_err());

        // 超过字节上限应被拒绝。
        assert!(store
            .save(&json!({
                "repoPath": "D:\\Repo",
                "commit": {"summary": "x".repeat(600), "body": "", "amend": false}
            }))
            .is_err());

        // 上一次合法草稿完整保留。
        let kept = store.read().expect("previous draft kept");
        assert_eq!(kept["commit"]["summary"], "keep me");
    }

    #[test]
    fn recovery_state_bounds_diagnostic_fields() {
        let store = RendererDraftStore::default();
        let state = store.report_state(&json!({
            "repoPath": "a".repeat(500),
            "fileEditorDirty": true,
            "fileEditorFile": "b".repeat(500),
            "commitDraftDirty": true
        }));
        assert_eq!(state.repo_path.chars().count(), MAX_DIAGNOSTIC_CHARS);
        assert_eq!(state.file_editor_file.chars().count(), MAX_DIAGNOSTIC_CHARS);
        assert!(state.file_editor_dirty && state.commit_draft_dirty);
        assert_eq!(store.recovery_state(), state);
    }

    #[test]
    fn draft_store_rejects_non_string_fields_and_clears_when_empty() {
        let store = RendererDraftStore::default();
        assert!(store
            .save(&json!({
                "repoPath": "D:\\Repo",
                "commit": {"summary": 12345, "body": "", "amend": false}
            }))
            .is_err());

        // 非空 repoPath 但所有草稿字段为空时自动清空草稿。
        store
            .save(&json!({
                "repoPath": "D:\\Repo",
                "commit": {"summary": "temp", "body": "", "amend": false}
            }))
            .expect("save temp");
        assert!(store.read().is_some());

        store
            .save(&json!({
                "repoPath": "D:\\Repo",
                "commit": {"summary": "   ", "body": "  ", "amend": false}
            }))
            .expect("clear empty draft");
        assert!(store.read().is_none());

        // 测试 8 MiB 上限拒绝。
        let over_8m = "x".repeat(MAX_RENDERER_DRAFT_BYTES + 1);
        assert!(store
            .save(&json!({
                "repoPath": "D:\\Repo",
                "fileEditor": {
                    "file": "big.txt",
                    "snapshot": VALID_SHA256,
                    "content": over_8m
                }
            }))
            .is_err());
    }
}
