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
