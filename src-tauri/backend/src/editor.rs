use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};

const EDIT_LIMIT: usize = 1024 * 1024;
const VIEW_LIMIT: usize = 16 * EDIT_LIMIT;
const STALE: &str = "文件已被其他程序修改，本次内容尚未保存。请重新打开文件，确认最新内容后再编辑。";
const INVALID_PATH: &str = "文件路径不合法";

pub fn snapshot(bytes: &[u8]) -> String {
    hex_digest(Sha256::digest(bytes).as_slice())
}

// 轮询时分块计算工作区文件快照，避免将大型未跟踪文件整体读入内存。
pub fn file_snapshot(path: &Path) -> Result<String, String> {
    let mut file = File::open(path).map_err(|err| err.to_string())?;
    let mut hash = Sha256::new();
    let mut buf = [0; 64 * 1024];
    loop {
        let n = file.read(&mut buf).map_err(|err| err.to_string())?;
        if n == 0 { break; }
        hash.update(&buf[..n]);
    }
    Ok(hex_digest(hash.finalize().as_slice()))
}

fn hex_digest(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut hex = String::with_capacity(64);
    for byte in bytes {
        write!(&mut hex, "{byte:02x}").unwrap();
    }
    hex
}

fn checked_path(repo: &Path, file: &str) -> Result<PathBuf, String> {
    if file.is_empty() || file.contains(':') || file.starts_with("..") {
        return Err(INVALID_PATH.into());
    }
    for part in Path::new(file).components() {
        match part {
            Component::Normal(name) => {
                if name.to_string_lossy().trim_end_matches(['.', ' ']).eq_ignore_ascii_case(".git") {
                    return Err("不能编辑 Git 内部文件。".into());
                }
            }
            Component::CurDir => {}
            _ => return Err(INVALID_PATH.into()),
        }
    }
    let path = repo.join(file);
    let info = fs::symlink_metadata(&path).map_err(|err| {
        if err.kind() == io::ErrorKind::NotFound {
            "文件不存在，可能已经被删除或移动。请刷新工作区后再试。".to_owned()
        } else {
            err.to_string()
        }
    })?;
    if info.file_type().is_symlink() {
        return Err("符号链接文件暂不支持直接编辑。".into());
    }
    if !info.is_file() {
        return Err("只能编辑普通文本文件。".into());
    }
    // 目录联接也可能跳出仓库或指向 .git，后续读写使用核对过的真实路径。
    let root = repo.canonicalize().map_err(|e| e.to_string())?;
    let real = path.canonicalize().map_err(|e| e.to_string())?;
    let relative = real.strip_prefix(&root).map_err(|_| INVALID_PATH)?;
    if relative.components().any(|p| p.as_os_str().to_string_lossy().eq_ignore_ascii_case(".git")) {
        return Err("不能编辑 Git 内部文件。".into());
    }
    Ok(real)
}

fn read_bounded(path: &Path, editing: bool) -> Result<Vec<u8>, String> {
    let limit = if editing { EDIT_LIMIT } else { VIEW_LIMIT };
    let input = File::open(path).map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    input.take((limit + 1) as u64).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    if bytes.len() > limit {
        return Err(if editing {
            "文件超过 1 MiB，当前编辑器暂不支持直接编辑。请使用大文件只读模式查看。"
        } else {
            "文件超过 16 MiB，当前对照窗口暂不支持打开。"
        }.into());
    }
    Ok(bytes)
}

pub fn read(repo: &Path, file: &str, editing: bool) -> Result<Vec<u8>, String> {
    read_bounded(&checked_path(repo, file)?, editing)
}

pub fn save(repo: &Path, file: &str, bytes: &[u8], expected: &str) -> Result<(), String> {
    if bytes.len() > EDIT_LIMIT {
        return Err("文件保存后超过 1 MiB，当前编辑器暂不支持这么大的文件。".into());
    }
    let path = checked_path(repo, file)?;
    replace_file(&path, expected, |out| out.write_all(bytes))
}

fn replace_file(
    path: &Path,
    expected: &str,
    write: impl FnOnce(&mut File) -> io::Result<()>,
) -> Result<(), String> {
    let mut nonce = [0_u8; 8];
    getrandom::fill(&mut nonce).map_err(|e| e.to_string())?;
    let temp = path.with_file_name(format!(".forkline-save-{}-{:016x}.tmp", std::process::id(), u64::from_le_bytes(nonce)));
    let mut out = File::create_new(&temp).map_err(|e| e.to_string())?;
    // 先写完并关闭临时文件，再复核源内容，失败时仅清理本次创建的文件。
    let flushed = write(&mut out).and_then(|_| out.sync_all());
    drop(out);
    let result = flushed.map_err(|e| e.to_string()).and_then(|_| {
        if snapshot(&read_bounded(path, true)?) != expected {
            return Err(STALE.into());
        }
        fs::rename(&temp, path).map_err(|e| e.to_string())
    });
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

pub struct Text<'a> {
    pub content: &'a str,
    pub bom: bool,
    pub line_ending: &'static str,
}

pub fn utf8(bytes: &[u8]) -> Result<Option<Text<'_>>, String> {
    let bom = bytes.starts_with(b"\xef\xbb\xbf");
    let data = if bom { &bytes[3..] } else { bytes };
    if data.iter().any(|b| matches!(*b, 0..=8 | 14..=31 | 127)) {
        return Err("这是二进制文件，不能使用文本编辑器打开。".into());
    }
    let Ok(content) = std::str::from_utf8(data) else {
        if bom {
            return Err("文件不是有效的 UTF-8、GBK 或 GB18030 文本，当前编辑器无法打开。".into());
        }
        // 旧编码交由原有 GBK / GB18030 转换器做字节往返检查。
        return Ok(None);
    };
    let line_ending = match content.find(['\r', '\n']) {
        Some(i) if content[i..].starts_with("\r\n") => "crlf",
        Some(i) if data[i] == b'\r' => "cr",
        _ => "lf",
    };
    Ok(Some(Text { content, bom, line_ending }))
}

pub fn encode_utf8(content: &str, line_ending: &str, bom: bool) -> Vec<u8> {
    let ending = match line_ending {
        "crlf" => "\r\n",
        "cr" => "\r",
        _ => "\n",
    };
    let mut bytes = Vec::with_capacity(content.len());
    if bom {
        bytes.extend_from_slice(b"\xef\xbb\xbf");
    }
    let mut input = content.bytes().peekable();
    while let Some(byte) = input.next() {
        if byte == b'\r' {
            input.next_if_eq(&b'\n');
        } else if byte != b'\n' {
            bytes.push(byte);
            continue;
        }
        bytes.extend_from_slice(ending.as_bytes());
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interrupted_write_and_external_change_keep_the_original() {
        let dir = std::env::temp_dir().join(format!("forkline-save-test-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("说明.txt");
        fs::write(&path, b"original").unwrap();
        let expected = snapshot(b"original");

        let failed = replace_file(&path, &expected, |temp| {
            temp.write_all(b"partial")?;
            Err(io::Error::other("模拟写入中断"))
        });
        assert_eq!(failed.unwrap_err(), "模拟写入中断");
        assert_eq!(fs::read(&path).unwrap(), b"original");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);

        let stale = replace_file(&path, &expected, |temp| {
            temp.write_all(b"replacement")?;
            fs::write(&path, b"external")
        });
        assert_eq!(stale.unwrap_err(), STALE);
        assert_eq!(fs::read(&path).unwrap(), b"external");
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
