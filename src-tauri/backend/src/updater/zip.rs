use crc32fast::Hasher as Crc32Hasher;
use flate2::read::DeflateDecoder;
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

const EOCD_SIG: u32 = 0x0605_4b50;
const CD_SIG: u32 = 0x0201_4b50;
const LFH_SIG: u32 = 0x0403_4b50;

const MAX_ZIP_ENTRIES: usize = 1024;
const MAX_SINGLE_FILE_BYTES: u64 = 256 * 1024 * 1024;
const MAX_TOTAL_UNPACKED_BYTES: u64 = 512 * 1024 * 1024;
const COPY_BUF_SIZE: usize = 64 * 1024;

const RESERVED_WINDOWS_NAMES: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

#[derive(Debug, Clone)]
struct CdEntry {
    name: String,
    is_dir: bool,
    method: u16,
    crc32: u32,
    compressed_size: u64,
    uncompressed_size: u64,
    local_header_offset: u64,
}

fn read_u16_le(buf: &[u8], offset: usize) -> Option<u16> {
    let bytes: [u8; 2] = buf.get(offset..offset + 2)?.try_into().ok()?;
    Some(u16::from_le_bytes(bytes))
}

fn read_u32_le(buf: &[u8], offset: usize) -> Option<u32> {
    let bytes: [u8; 4] = buf.get(offset..offset + 4)?.try_into().ok()?;
    Some(u32::from_le_bytes(bytes))
}

fn is_reserved_windows_name(component: &str) -> bool {
    let stem = component.split('.').next().unwrap_or(component);
    RESERVED_WINDOWS_NAMES
        .iter()
        .any(|reserved| reserved.eq_ignore_ascii_case(stem))
}

/// 严格校验 ZIP 条目相对路径，彻底阻断 Zip Slip、盘符、UNC、绝对路径、控制字符和保留设备名。
pub fn sanitize_zip_entry_path(raw: &str, is_dir: bool) -> Result<Vec<String>, String> {
    if raw.is_empty() {
        return Err("压缩包包含空路径条目。".into());
    }
    if raw.starts_with('/') || raw.starts_with('\\') {
        return Err(format!("压缩包包含非法的绝对路径：{raw}"));
    }
    if raw.contains(':') || raw.chars().any(char::is_control) {
        return Err(format!("压缩包路径包含非法字符：{raw}"));
    }
    let normalized = raw.replace('\\', "/");
    let trimmed = if is_dir {
        normalized.trim_end_matches('/')
    } else {
        normalized.as_str()
    };
    if trimmed.is_empty() {
        return Err("压缩包包含无效目录条目。".into());
    }
    let mut parts = Vec::new();
    for part in trimmed.split('/') {
        if part.is_empty()
            || part == "."
            || part == ".."
            || part.ends_with('.')
            || part.ends_with(' ')
            || part.contains(['<', '>', '"', '|', '?', '*'])
            || is_reserved_windows_name(part)
        {
            return Err(format!("压缩包包含危险路径段：{raw}"));
        }
        parts.push(part.to_owned());
    }
    if let Some(first) = parts.first() {
        if first.eq_ignore_ascii_case("data") || first.eq_ignore_ascii_case(".git") {
            return Err(format!("压缩包不允许包含受保护目录：{raw}"));
        }
    }
    Ok(parts)
}

fn is_reparse_or_symlink(path: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
        if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return true;
        }
    }
    false
}

fn ensure_safe_path_under(root: &Path, parts: &[String]) -> Result<PathBuf, String> {
    let mut cursor = root.to_path_buf();
    if is_reparse_or_symlink(&cursor) {
        return Err("目标解压目录不能是符号链接。".into());
    }
    for part in parts {
        cursor.push(part);
        if is_reparse_or_symlink(&cursor) {
            return Err("解压目标路径包含符号链接，已拒绝解包。".into());
        }
    }
    Ok(cursor)
}

fn parse_central_directory(file: &mut File, file_len: u64) -> Result<Vec<CdEntry>, String> {
    if file_len < 22 {
        return Err("便携版压缩包已损坏（文件头过短）。".into());
    }
    let tail_len = file_len.min(65_557) as usize;
    let tail_start = file_len - tail_len as u64;
    file.seek(SeekFrom::Start(tail_start))
        .map_err(|e| format!("无法读取压缩包目录尾：{e}"))?;
    let mut tail = vec![0u8; tail_len];
    file.read_exact(&mut tail)
        .map_err(|e| format!("读取压缩包目录尾失败：{e}"))?;

    let mut eocd_pos: Option<usize> = None;
    let mut pos = tail.len().saturating_sub(22);
    loop {
        if read_u32_le(&tail, pos) == Some(EOCD_SIG) {
            let comment_len = read_u16_le(&tail, pos + 20).unwrap_or(u16::MAX) as usize;
            if pos + 22 + comment_len == tail.len() {
                eocd_pos = Some(pos);
                break;
            }
        }
        if pos == 0 {
            break;
        }
        pos -= 1;
    }
    let eocd_idx = eocd_pos.ok_or_else(|| "便携版压缩包格式无效（未找到 ZIP 目录尾）。".to_owned())?;

    let disk_no = read_u16_le(&tail, eocd_idx + 4).unwrap_or(u16::MAX);
    let cd_disk = read_u16_le(&tail, eocd_idx + 6).unwrap_or(u16::MAX);
    let entries_disk = read_u16_le(&tail, eocd_idx + 8).unwrap_or(u16::MAX);
    let total_entries = read_u16_le(&tail, eocd_idx + 10).unwrap_or(u16::MAX);
    let cd_size = read_u32_le(&tail, eocd_idx + 12).unwrap_or(u32::MAX) as u64;
    let cd_offset = read_u32_le(&tail, eocd_idx + 16).unwrap_or(u32::MAX) as u64;

    if disk_no != 0 || cd_disk != 0 || entries_disk != total_entries {
        return Err("不支持分卷 ZIP 压缩包。".into());
    }
    if total_entries == 0 || usize::from(total_entries) > MAX_ZIP_ENTRIES {
        return Err("压缩包条目数量异常，已拒绝解包。".into());
    }
    if cd_offset == u32::MAX as u64 || cd_size == u32::MAX as u64 {
        return Err("不支持 ZIP64 扩展格式的压缩包。".into());
    }
    let cd_end = cd_offset
        .checked_add(cd_size)
        .ok_or_else(|| "压缩包目录偏移溢出。".to_owned())?;
    if cd_end > file_len || cd_size > 16 * 1024 * 1024 {
        return Err("压缩包目录结构异常。".into());
    }

    file.seek(SeekFrom::Start(cd_offset))
        .map_err(|e| format!("无法定位 ZIP 中央目录：{e}"))?;
    let mut cd = vec![0u8; cd_size as usize];
    file.read_exact(&mut cd)
        .map_err(|e| format!("读取 ZIP 中央目录失败：{e}"))?;

    let mut entries = Vec::with_capacity(usize::from(total_entries));
    let mut cursor = 0usize;
    let mut total_unpacked: u64 = 0;
    let mut seen_lower = HashSet::new();

    for _ in 0..total_entries {
        if cursor + 46 > cd.len() || read_u32_le(&cd, cursor) != Some(CD_SIG) {
            return Err("ZIP 中央目录记录损坏。".into());
        }
        let flags = read_u16_le(&cd, cursor + 8).unwrap_or(0);
        let method = read_u16_le(&cd, cursor + 10).unwrap_or(u16::MAX);
        let crc32 = read_u32_le(&cd, cursor + 16).unwrap_or(0);
        let compressed_size = read_u32_le(&cd, cursor + 20).unwrap_or(0) as u64;
        let uncompressed_size = read_u32_le(&cd, cursor + 24).unwrap_or(0) as u64;
        let name_len = read_u16_le(&cd, cursor + 28).unwrap_or(0) as usize;
        let extra_len = read_u16_le(&cd, cursor + 30).unwrap_or(0) as usize;
        let comment_len = read_u16_le(&cd, cursor + 32).unwrap_or(0) as usize;
        let ext_attr = read_u32_le(&cd, cursor + 38).unwrap_or(0);
        let local_header_offset = read_u32_le(&cd, cursor + 42).unwrap_or(0) as u64;

        let name_start = cursor + 46;
        let name_end = name_start
            .checked_add(name_len)
            .ok_or_else(|| "ZIP 条目名长度溢出。".to_owned())?;
        let next_cursor = name_end
            .checked_add(extra_len)
            .and_then(|v| v.checked_add(comment_len))
            .ok_or_else(|| "ZIP 条目偏移溢出。".to_owned())?;
        if next_cursor > cd.len() {
            return Err("ZIP 条目记录截断。".into());
        }

        if (flags & 0x0001) != 0 {
            return Err("不支持加密的 ZIP 压缩包。".into());
        }
        let unix_mode = (ext_attr >> 16) & 0xF000;
        if unix_mode == 0xA000 {
            return Err("压缩包包含符号链接条目，已拒绝解包。".into());
        }
        if method != 0 && method != 8 {
            return Err(format!("压缩包使用了不支持的压缩算法（{method}）。"));
        }
        if uncompressed_size > MAX_SINGLE_FILE_BYTES {
            return Err("压缩包单个文件超出安全大小上限。".into());
        }
        total_unpacked = total_unpacked
            .checked_add(uncompressed_size)
            .ok_or_else(|| "压缩包解压总大小溢出。".to_owned())?;
        if total_unpacked > MAX_TOTAL_UNPACKED_BYTES {
            return Err("压缩包解压总大小超出安全上限。".into());
        }

        let name_bytes = &cd[name_start..name_end];
        let name = std::str::from_utf8(name_bytes)
            .map_err(|_| "压缩包包含非 UTF-8 文件名。".to_owned())?
            .to_owned();
        let is_dir = name.ends_with('/') || name.ends_with('\\');
        let parts = sanitize_zip_entry_path(&name, is_dir)?;
        let normalized_key = parts.join("/").to_ascii_lowercase();
        if !is_dir && !seen_lower.insert(normalized_key) {
            return Err(format!("压缩包包含重复文件路径：{name}"));
        }

        entries.push(CdEntry {
            name,
            is_dir,
            method,
            crc32,
            compressed_size,
            uncompressed_size,
            local_header_offset,
        });
        cursor = next_cursor;
    }

    Ok(entries)
}

fn extract_entry(file: &mut File, file_len: u64, dest_dir: &Path, entry: &CdEntry) -> Result<Option<String>, String> {
    let parts = sanitize_zip_entry_path(&entry.name, entry.is_dir)?;
    let target = ensure_safe_path_under(dest_dir, &parts)?;
    if entry.is_dir {
        fs::create_dir_all(&target).map_err(|e| format!("无法创建解压目录：{e}"))?;
        return Ok(None);
    }

    let lfh_end = entry
        .local_header_offset
        .checked_add(30)
        .ok_or_else(|| "ZIP 本地头偏移溢出。".to_owned())?;
    if lfh_end > file_len {
        return Err("ZIP 本地文件头越界。".into());
    }
    file.seek(SeekFrom::Start(entry.local_header_offset))
        .map_err(|e| format!("无法定位 ZIP 文件头：{e}"))?;
    let mut lfh = [0u8; 30];
    file.read_exact(&mut lfh)
        .map_err(|e| format!("读取 ZIP 文件头失败：{e}"))?;
    if read_u32_le(&lfh, 0) != Some(LFH_SIG) {
        return Err("ZIP 本地文件头签名无效。".into());
    }
    let local_name_len = read_u16_le(&lfh, 26).unwrap_or(0) as u64;
    let local_extra_len = read_u16_le(&lfh, 28).unwrap_or(0) as u64;
    let data_start = lfh_end
        .checked_add(local_name_len)
        .and_then(|v| v.checked_add(local_extra_len))
        .ok_or_else(|| "ZIP 数据偏移溢出。".to_owned())?;
    let data_end = data_start
        .checked_add(entry.compressed_size)
        .ok_or_else(|| "ZIP 数据长度溢出。".to_owned())?;
    if data_end > file_len {
        return Err("ZIP 条目数据截断。".into());
    }

    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("无法创建解压父目录：{e}"))?;
    }
    let mut out = File::create_new(&target).map_err(|e| format!("无法写入解压文件：{e}"))?;

    file.seek(SeekFrom::Start(data_start))
        .map_err(|e| format!("无法定位 ZIP 压缩数据：{e}"))?;
    let limited = file.take(entry.compressed_size);

    let mut crc = Crc32Hasher::new();
    let mut written: u64 = 0;
    let mut buf = vec![0u8; COPY_BUF_SIZE];

    match entry.method {
        0 => {
            if entry.compressed_size != entry.uncompressed_size {
                return Err("ZIP STORE 条目大小不一致。".into());
            }
            let mut reader = limited;
            loop {
                let n = reader
                    .read(&mut buf)
                    .map_err(|e| format!("读取 ZIP 内容失败：{e}"))?;
                if n == 0 {
                    break;
                }
                written = written.saturating_add(n as u64);
                if written > entry.uncompressed_size {
                    return Err("ZIP 解压数据超出声明体积。".into());
                }
                out.write_all(&buf[..n])
                    .map_err(|e| format!("写入解压文件失败：{e}"))?;
                crc.update(&buf[..n]);
            }
        }
        8 => {
            let mut decoder = DeflateDecoder::new(limited);
            loop {
                let n = decoder
                    .read(&mut buf)
                    .map_err(|e| format!("解压 ZIP 数据流失败：{e}"))?;
                if n == 0 {
                    break;
                }
                written = written.saturating_add(n as u64);
                if written > entry.uncompressed_size || written > MAX_SINGLE_FILE_BYTES {
                    return Err("ZIP 解压数据超出声明体积（疑似压缩炸弹）。".into());
                }
                out.write_all(&buf[..n])
                    .map_err(|e| format!("写入解压文件失败：{e}"))?;
                crc.update(&buf[..n]);
            }
        }
        other => return Err(format!("不支持的压缩方式：{other}")),
    }

    out.sync_all()
        .map_err(|e| format!("刷盘解压文件失败：{e}"))?;
    drop(out);

    if written != entry.uncompressed_size {
        return Err("ZIP 条目解压长度校验失败。".into());
    }
    if crc.finalize() != entry.crc32 {
        return Err(format!("ZIP 条目 CRC32 校验失败：{}", entry.name));
    }

    Ok(Some(parts.join("/")))
}

/// 将便携版 ZIP 安全解压到全新的临时目录；失败时自动清理全部半成品。
pub fn extract_zip_safely(zip_path: &Path, dest_dir: &Path) -> Result<Vec<String>, String> {
    if dest_dir.exists() {
        fs::remove_dir_all(dest_dir).map_err(|e| format!("无法清理旧的解压目录：{e}"))?;
    }
    fs::create_dir_all(dest_dir).map_err(|e| format!("无法创建解压目录：{e}"))?;

    let result = (|| -> Result<Vec<String>, String> {
        let mut file = File::open(zip_path).map_err(|e| format!("无法打开便携版压缩包：{e}"))?;
        let file_len = file
            .metadata()
            .map_err(|e| format!("无法读取压缩包元数据：{e}"))?
            .len();
        let entries = parse_central_directory(&mut file, file_len)?;
        let mut extracted = Vec::new();
        for entry in &entries {
            if let Some(rel) = extract_entry(&mut file, file_len, dest_dir, entry)? {
                extracted.push(rel);
            }
        }
        if extracted.is_empty() {
            return Err("便携版压缩包内没有可解压的文件。".into());
        }
        Ok(extracted)
    })();

    if result.is_err() {
        let _ = fs::remove_dir_all(dest_dir);
    }
    result
}
