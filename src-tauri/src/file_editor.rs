use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

pub const FILE_EDITOR_LABEL: &str = "file-editor";
pub const EVENT_OPEN_CONTEXT: &str = "forkline:file-editor:open-context";
pub const EVENT_CLOSE_REQUESTED: &str = "forkline:file-editor:close-requested";

const MAX_FILE_EDITOR_PATH_CHARS: usize = 4096;
const ALLOWED_THEMES: [&str; 6] = ["dark", "light", "graphite", "forest", "rose", "contrast"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileEditorRequest {
    pub file: String,
    pub previous_file: String,
    pub source: String,
    pub commit: String,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub theme: String,
}

fn bounded_editor_path(raw: &str) -> Option<String> {
    if raw.is_empty()
        || raw.contains('\0')
        || raw.chars().any(char::is_control)
        || raw.chars().count() > MAX_FILE_EDITOR_PATH_CHARS
    {
        return None;
    }
    Some(raw.to_owned())
}

fn normalize_commit_sha(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if !(7..=64).contains(&trimmed.len()) || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(trimmed.to_owned())
}

fn normalize_editor_theme(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Some(String::new());
    }
    let lowered = trimmed.to_ascii_lowercase();
    if ALLOWED_THEMES.contains(&lowered.as_str()) {
        Some(lowered)
    } else {
        None
    }
}

/// 严格校验独立文件编辑器打开请求（100% 对齐 electron/file-editor-window.js）。
pub fn normalize_request(value: &Value) -> Option<FileEditorRequest> {
    let obj = value.as_object()?;
    let file = bounded_editor_path(obj.get("file").and_then(Value::as_str).unwrap_or(""))?;
    let raw_prev = obj
        .get("previousFile")
        .and_then(Value::as_str)
        .unwrap_or("");
    let previous_file = if raw_prev.is_empty() {
        String::new()
    } else {
        bounded_editor_path(raw_prev)?
    };
    let source = obj.get("source").and_then(Value::as_str)?;
    if source != "worktree" && source != "commit" {
        return None;
    }
    let commit = if source == "commit" {
        normalize_commit_sha(obj.get("commit").and_then(Value::as_str).unwrap_or(""))?
    } else {
        String::new()
    };
    let theme = normalize_editor_theme(obj.get("theme").and_then(Value::as_str).unwrap_or(""))?;
    Some(FileEditorRequest {
        file,
        previous_file,
        source: source.to_owned(),
        commit,
        theme,
    })
}

/// 生成独立编辑器窗口加载路径（index.html?fileEditorWindow=1&...）。
pub fn build_window_url_path(request: &FileEditorRequest) -> String {
    let mut serializer = url::form_urlencoded::Serializer::new(String::new());
    serializer.append_pair("fileEditorWindow", "1");
    serializer.append_pair("file", &request.file);
    if !request.previous_file.is_empty() {
        serializer.append_pair("previousFile", &request.previous_file);
    }
    serializer.append_pair("source", &request.source);
    if !request.commit.is_empty() {
        serializer.append_pair("commit", &request.commit);
    }
    if !request.theme.is_empty() {
        serializer.append_pair("theme", &request.theme);
    }
    format!("index.html?{}", serializer.finish())
}

#[derive(Default)]
pub struct FileEditorController {
    allow_close: AtomicBool,
    quitting: AtomicBool,
    pending_context: Mutex<Option<FileEditorRequest>>,
}

impl FileEditorController {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn allow_next_close(&self) {
        self.allow_close.store(true, Ordering::Release);
    }

    pub fn reset_close_flag(&self) {
        self.allow_close.store(false, Ordering::Release);
    }

    pub fn mark_quitting(&self) {
        self.quitting.store(true, Ordering::Release);
        self.allow_close.store(true, Ordering::Release);
    }

    pub fn should_allow_close(&self) -> bool {
        self.quitting.load(Ordering::Acquire) || self.allow_close.load(Ordering::Acquire)
    }

    pub fn set_pending_context(&self, request: FileEditorRequest) {
        let mut slot = self
            .pending_context
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        *slot = Some(request);
    }

    pub fn take_pending_context(&self) -> Option<FileEditorRequest> {
        let mut slot = self
            .pending_context
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        slot.take()
    }

    pub fn on_destroyed(&self) {
        self.allow_close.store(false, Ordering::Release);
        let mut slot = self
            .pending_context
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        *slot = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn normalizes_valid_worktree_and_commit_requests() {
        let wt = normalize_request(&json!({
            "file": "src/说明.rs",
            "previousFile": "src/旧名.rs",
            "source": "worktree",
            "commit": "ignored",
            "theme": "Forest"
        }))
        .expect("valid worktree request");
        assert_eq!(wt.file, "src/说明.rs");
        assert_eq!(wt.previous_file, "src/旧名.rs");
        assert_eq!(wt.source, "worktree");
        assert_eq!(wt.commit, "");
        assert_eq!(wt.theme, "forest");

        let url = build_window_url_path(&wt);
        assert!(url.starts_with("index.html?fileEditorWindow=1&"));
        assert!(url.contains("source=worktree"));
        assert!(url.contains("theme=forest"));

        let commit = normalize_request(&json!({
            "file": "README.md",
            "source": "commit",
            "commit": "abcdef1234",
            "theme": ""
        }))
        .expect("valid commit request");
        assert_eq!(commit.commit, "abcdef1234");
        assert!(build_window_url_path(&commit).contains("commit=abcdef1234"));
    }

    #[test]
    fn rejects_invalid_source_sha_theme_and_control_characters() {
        assert!(normalize_request(&json!({"file": "", "source": "worktree"})).is_none());
        assert!(normalize_request(&json!({"file": "a\0b.txt", "source": "worktree"})).is_none());
        assert!(normalize_request(&json!({"file": "a\nb.txt", "source": "worktree"})).is_none());
        assert!(normalize_request(&json!({"file": "a.txt", "source": "other"})).is_none());
        assert!(normalize_request(&json!({"file": "a.txt", "source": "commit", "commit": "short"})).is_none());
        assert!(normalize_request(&json!({"file": "a.txt", "source": "commit", "commit": "zzzzzzz"})).is_none());
        assert!(normalize_request(&json!({"file": "a.txt", "source": "worktree", "theme": "neon"})).is_none());
        assert!(normalize_request(&json!({
            "file": "a".repeat(MAX_FILE_EDITOR_PATH_CHARS + 1),
            "source": "worktree"
        }))
        .is_none());
    }

    #[test]
    fn controller_tracks_close_guard_and_pending_context() {
        let ctrl = FileEditorController::new();
        assert!(!ctrl.should_allow_close());
        ctrl.allow_next_close();
        assert!(ctrl.should_allow_close());
        ctrl.reset_close_flag();
        assert!(!ctrl.should_allow_close());

        let req = normalize_request(&json!({"file": "a.txt", "source": "worktree"}))
            .expect("valid req");
        ctrl.set_pending_context(req.clone());
        assert_eq!(ctrl.take_pending_context(), Some(req));
        assert!(ctrl.take_pending_context().is_none());

        ctrl.mark_quitting();
        assert!(ctrl.should_allow_close());
    }
}
