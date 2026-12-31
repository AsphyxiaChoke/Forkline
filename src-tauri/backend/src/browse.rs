use std::{fs, io, path::{Path, PathBuf}};

pub struct Directory {
    pub ancestor: Option<PathBuf>,
    pub entries: Vec<(PathBuf, bool)>,
}

// 支持普通仓库、子模块和链接工作树，后两者的 .git 可以是文件。
pub fn scan(current: &Path) -> io::Result<Directory> {
    let ancestor = current.ancestors()
        .find(|path| path.join(".git").exists())
        .map(Path::to_owned);
    let mut entries = Vec::new();
    for item in fs::read_dir(current)? {
        let item = item?;
        if item.file_name() == ".git" {
            continue;
        }
        let path = item.path();
        let kind = item.file_type()?;
        if kind.is_dir() || (kind.is_symlink() && path.is_dir()) {
            entries.push((path.clone(), path.join(".git").exists()));
        }
    }
    Ok(Directory { ancestor, entries })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_detects_ancestor_repo_and_child_repos_and_skips_dot_git() {
        let root = std::env::temp_dir().join(format!("forkline-browse-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("child-repo/.git")).unwrap();
        fs::create_dir_all(root.join("linked-wt")).unwrap();
        fs::write(root.join("linked-wt/.git"), b"gitdir: ../child-repo/.git/worktrees/wt").unwrap();
        fs::create_dir_all(root.join("plain-dir")).unwrap();

        let top = scan(&root).unwrap();
        assert!(top.ancestor.is_none());
        assert_eq!(top.entries.len(), 3);
        assert!(top.entries.iter().any(|(p, is_git)| p.ends_with("child-repo") && *is_git));
        assert!(top.entries.iter().any(|(p, is_git)| p.ends_with("linked-wt") && *is_git));
        assert!(top.entries.iter().any(|(p, is_git)| p.ends_with("plain-dir") && !*is_git));

        let sub = root.join("child-repo/nested");
        fs::create_dir_all(&sub).unwrap();
        let nested = scan(&sub).unwrap();
        assert_eq!(nested.ancestor.as_deref(), Some(root.join("child-repo").as_path()));

        let _ = fs::remove_dir_all(&root);
    }
}
