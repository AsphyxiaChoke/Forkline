use serde::Serialize;
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

const MAIN_EXE_CANDIDATES: [&str; 2] = ["Forkline.exe", "Forkline-Preview.exe"];
const LEGACY_CLEANUP_EXES: [&str; 2] = ["Forkline-Preview.exe", "forkline-git-editor.exe"];
const MIN_PE_BYTES: u64 = 64;

#[derive(Debug, Clone)]
pub struct StagedPayload {
    pub root_dir: PathBuf,
    pub main_exe_name: String,
    pub files: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct ApplyOutcome {
    pub backed_up: Vec<String>,
    pub replaced: Vec<String>,
    pub launched_exe: PathBuf,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PortableReplacePlan {
    pub install_dir: String,
    pub staging_dir: String,
    pub backup_dir: String,
    pub data_dir: String,
    pub parent_pid: u32,
    pub target_version: String,
    pub old_exe_name: String,
    pub new_exe_name: String,
    pub files: Vec<String>,
    #[serde(default)]
    pub remove_files: Vec<String>,
    pub result_file: String,
    pub ready_file: String,
    pub apply_file: String,
    pub cancel_file: String,
    #[serde(default)]
    pub skip_relaunch: bool,
    #[serde(default)]
    pub retry_attempts: u32,
    #[serde(default)]
    pub retry_delay_ms: u32,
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

/// 校验可执行文件为常规非链接文件，具备最小体积与合法 PE `MZ` 头。
pub fn verify_pe_executable(path: &Path) -> Result<(), String> {
    if is_reparse_or_symlink(path) {
        return Err(format!("可执行文件不能是符号链接：{}", path.display()));
    }
    let meta = fs::metadata(path).map_err(|_| format!("缺少必要的可执行文件：{}", path.display()))?;
    if !meta.is_file() {
        return Err(format!("目标路径不是有效文件：{}", path.display()));
    }
    if meta.len() < MIN_PE_BYTES {
        return Err(format!("可执行文件体积异常：{}", path.display()));
    }
    let mut file = File::open(path).map_err(|e| format!("无法读取可执行文件：{e}"))?;
    let mut magic = [0u8; 2];
    file.read_exact(&mut magic)
        .map_err(|_| "无法读取可执行文件 PE 头。".to_owned())?;
    if &magic != b"MZ" {
        return Err(format!("文件缺少合法 PE (MZ) 可执行头：{}", path.display()));
    }
    Ok(())
}

fn find_main_exe(dir: &Path) -> Option<&'static str> {
    MAIN_EXE_CANDIDATES
        .iter()
        .copied()
        .find(|name| dir.join(name).is_file())
}

fn collect_relative_files(base: &Path, current: &Path, out: &mut Vec<String>) -> Result<(), String> {
    let entries = fs::read_dir(current).map_err(|e| format!("读取解压目录失败：{e}"))?;
    for entry_res in entries {
        let entry = entry_res.map_err(|e| format!("遍历解压目录失败：{e}"))?;
        let path = entry.path();
        if is_reparse_or_symlink(&path) {
            return Err("解压目录中不允许包含符号链接。".into());
        }
        let rel = path
            .strip_prefix(base)
            .map_err(|_| "计算解压相对路径失败。".to_owned())?;
        let mut parts = Vec::new();
        for comp in rel.components() {
            let text = comp
                .as_os_str()
                .to_str()
                .ok_or_else(|| "解压文件包含非 UTF-8 路径。".to_owned())?;
            if text == "." || text == ".." || text.is_empty() {
                return Err("解压文件包含非法路径段。".into());
            }
            parts.push(text);
        }
        if let Some(first) = parts.first() {
            if first.eq_ignore_ascii_case("data") || first.eq_ignore_ascii_case(".git") {
                return Err("便携版更新包不允许覆盖用户 data 目录。".into());
            }
        }
        if path.is_dir() {
            collect_relative_files(base, &path, out)?;
        } else if path.is_file() {
            out.push(parts.join("/"));
        }
    }
    Ok(())
}

/// 计算升级到新版便携包后需要安全清理的残留旧可执行文件清单（保留用户可能自定义的 `forkline-portable.json`）。
pub fn legacy_cleanup_files(
    new_files: &[String],
    old_exe_name: Option<&str>,
    new_exe_name: &str,
) -> Vec<String> {
    let mut removals = Vec::new();
    let mut push_if_removable = |candidate: &str| {
        if candidate.is_empty()
            || candidate.eq_ignore_ascii_case(new_exe_name)
            || new_files.iter().any(|f| f.eq_ignore_ascii_case(candidate))
            || removals
                .iter()
                .any(|f: &String| f.eq_ignore_ascii_case(candidate))
        {
            return;
        }
        removals.push(candidate.to_owned());
    };
    if let Some(old_name) = old_exe_name {
        push_if_removable(old_name);
    }
    for legacy in LEGACY_CLEANUP_EXES {
        push_if_removable(legacy);
    }
    removals
}

/// 校验解压后的便携版 payload：定位程序根目录（兼容平铺与单层外框目录）、允许仅含单个 `Forkline.exe` 并校验全部可执行文件的 PE `MZ` 头。
pub fn validate_staged_payload(staging_dir: &Path) -> Result<StagedPayload, String> {
    let root_dir = if find_main_exe(staging_dir).is_some() {
        staging_dir.to_path_buf()
    } else {
        let mut entries = Vec::new();
        for item in fs::read_dir(staging_dir).map_err(|e| format!("无法读取解压目录：{e}"))? {
            let entry = item.map_err(|e| format!("读取解压目录条目失败：{e}"))?;
            entries.push(entry.path());
        }
        if entries.len() == 1 && entries[0].is_dir() && !is_reparse_or_symlink(&entries[0]) {
            entries[0].clone()
        } else {
            return Err("便携版压缩包缺少 Forkline.exe（或 Forkline-Preview.exe）。".into());
        }
    };

    let main_exe_name = find_main_exe(&root_dir)
        .ok_or_else(|| "便携版压缩包缺少 Forkline.exe（或 Forkline-Preview.exe）。".to_owned())?
        .to_owned();

    verify_pe_executable(&root_dir.join(&main_exe_name))?;

    let mut files = Vec::new();
    collect_relative_files(&root_dir, &root_dir, &mut files)?;
    files.sort();

    if files.is_empty() {
        return Err("便携版压缩包未包含可替换文件。".into());
    }

    for rel in &files {
        if !rel.eq_ignore_ascii_case(&main_exe_name)
            && Path::new(rel)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
        {
            let exe_path = join_safe_relative(&root_dir, rel)?;
            verify_pe_executable(&exe_path)?;
        }
    }

    Ok(StagedPayload {
        root_dir,
        main_exe_name,
        files,
    })
}

fn join_safe_relative(base: &Path, relative: &str) -> Result<PathBuf, String> {
    let mut path = base.to_path_buf();
    let mut first = true;
    for part in relative.split('/') {
        if part.is_empty() || part == "." || part == ".." || part.contains(['\\', ':']) {
            return Err(format!("拒绝非法相对路径：{relative}"));
        }
        if first && (part.eq_ignore_ascii_case("data") || part.eq_ignore_ascii_case(".git")) {
            return Err(format!("拒绝触碰受保护目录：{relative}"));
        }
        first = false;
        path.push(part);
    }
    Ok(path)
}

/// 在目标安装目录执行事务性备份 -> 替换 -> 失败自动回滚（严禁触碰 `data/` 目录）。
pub fn apply_staged_update(
    install_dir: &Path,
    payload: &StagedPayload,
    backup_dir: &Path,
    old_exe_name: Option<&str>,
) -> Result<ApplyOutcome, String> {
    if !install_dir.is_dir() {
        return Err("目标便携版目录不存在。".into());
    }
    if backup_dir.exists() {
        fs::remove_dir_all(backup_dir).map_err(|e| format!("无法清理旧备份目录：{e}"))?;
    }
    fs::create_dir_all(backup_dir).map_err(|e| format!("无法创建回滚备份目录：{e}"))?;

    let removals = legacy_cleanup_files(&payload.files, old_exe_name, &payload.main_exe_name);
    let mut managed_files = payload.files.clone();
    for rem in &removals {
        if !managed_files.iter().any(|f| f.eq_ignore_ascii_case(rem)) {
            managed_files.push(rem.clone());
        }
    }

    let mut backed_up = Vec::new();
    let mut backed_up_set = HashSet::new();
    for rel in &managed_files {
        let src = join_safe_relative(install_dir, rel)?;
        if !src.exists() {
            continue;
        }
        if !src.is_file() || is_reparse_or_symlink(&src) {
            return Err(format!("目标路径不是常规可替换文件：{rel}"));
        }
        let dst = join_safe_relative(backup_dir, rel)?;
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("创建备份子目录失败：{e}"))?;
        }
        fs::copy(&src, &dst).map_err(|e| format!("备份旧文件 {rel} 失败：{e}"))?;
        backed_up.push(rel.clone());
        backed_up_set.insert(rel.to_ascii_lowercase());
    }

    let mut touched = Vec::new();
    let apply_result: Result<(), String> = (|| {
        for rel in &payload.files {
            let src = join_safe_relative(&payload.root_dir, rel)?;
            let dst = join_safe_relative(install_dir, rel)?;
            if let Some(parent) = dst.parent() {
                fs::create_dir_all(parent).map_err(|e| format!("创建目标子目录失败：{e}"))?;
            }
            if dst.exists() && (!dst.is_file() || is_reparse_or_symlink(&dst)) {
                return Err(format!("目标文件位置被非常规条目占用：{rel}"));
            }
            let tmp_name = format!(
                ".{}.forkline-new.tmp",
                dst.file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("update")
            );
            let tmp = dst.with_file_name(tmp_name);
            let _ = fs::remove_file(&tmp);
            fs::copy(&src, &tmp).map_err(|e| format!("写入新文件 {rel} 临时副本失败：{e}"))?;
            if let Err(err) = fs::rename(&tmp, &dst) {
                let _ = fs::remove_file(&tmp);
                return Err(format!("替换文件 {rel} 失败：{err}"));
            }
            touched.push(rel.clone());
        }

        for rem in &removals {
            let old_path = join_safe_relative(install_dir, rem)?;
            if old_path.is_file() {
                fs::remove_file(old_path)
                    .map_err(|e| format!("移除旧可执行文件 {rem} 失败：{e}"))?;
                touched.push(rem.clone());
            }
        }
        Ok(())
    })();

    if let Err(apply_err) = apply_result {
        let mut rollback_errors = Vec::new();
        for rel in touched.iter().rev() {
            let Ok(target) = join_safe_relative(install_dir, rel) else {
                continue;
            };
            if backed_up_set.contains(&rel.to_ascii_lowercase()) {
                if let Ok(backup_src) = join_safe_relative(backup_dir, rel) {
                    if let Err(e) = fs::copy(&backup_src, &target) {
                        rollback_errors.push(format!("{rel}: {e}"));
                    }
                }
            } else if target.is_file() {
                if let Err(e) = fs::remove_file(&target) {
                    rollback_errors.push(format!("{rel}: {e}"));
                }
            }
        }
        if rollback_errors.is_empty() {
            return Err(format!("{apply_err}（已自动回滚到更新前版本）"));
        }
        return Err(format!(
            "{apply_err}；自动回滚部分失败：{}",
            rollback_errors.join("; ")
        ));
    }

    Ok(ApplyOutcome {
        backed_up,
        replaced: payload.files.clone(),
        launched_exe: install_dir.join(&payload.main_exe_name),
    })
}

const PORTABLE_REPLACER_SCRIPT: &str = r#"[CmdletBinding()]
param(
  [Parameter(Mandatory = $true)][string]$PlanPath
)

$ErrorActionPreference = 'Stop'
$plan = Get-Content -Raw -Encoding UTF8 -LiteralPath $PlanPath | ConvertFrom-Json
$installDir = [IO.Path]::GetFullPath($plan.installDir).TrimEnd('\')
$stagingDir = [IO.Path]::GetFullPath($plan.stagingDir).TrimEnd('\')
$backupDir = [IO.Path]::GetFullPath($plan.backupDir).TrimEnd('\')
$retryAttempts = if ($plan.retryAttempts -and [int]$plan.retryAttempts -gt 0) { [int]$plan.retryAttempts } else { 25 }
$retryDelayMs = if ($plan.retryDelayMs -and [int]$plan.retryDelayMs -gt 0) { [int]$plan.retryDelayMs } else { 200 }
$skipRelaunch = [bool]$plan.skipRelaunch

function Write-Result($value) {
  $parent = [IO.Path]::GetDirectoryName($plan.resultFile)
  if ($parent) { [void][IO.Directory]::CreateDirectory($parent) }
  [IO.File]::WriteAllText($plan.resultFile, ($value | ConvertTo-Json -Depth 5), [Text.UTF8Encoding]::new($false))
}

function Assert-NotReparsePoint([string]$PathToCheck) {
  try {
    $attrs = [IO.File]::GetAttributes($PathToCheck)
    if (([int]$attrs -band [int][IO.FileAttributes]::ReparsePoint) -ne 0) {
      throw "Refusing to operate on symbolic link or reparse point: $PathToCheck"
    }
  } catch [IO.FileNotFoundException] {
    return
  } catch [IO.DirectoryNotFoundException] {
    return
  }
}

function Resolve-SafePath([string]$BaseDir, [string]$Relative) {
  $parts = $Relative.Replace('\', '/').Split('/')
  if (-not $Relative -or [IO.Path]::IsPathRooted($Relative) -or $Relative -match '[<>:"|?*\x00-\x1f]' -or
      @($parts | Where-Object { -not $_ -or $_ -in @('.', '..') }).Count -or
      $parts[0] -in @('data', '.git')) {
    throw "Unsafe update path: $Relative"
  }
  $root = [IO.Path]::GetFullPath($BaseDir).TrimEnd('\') + '\'
  $target = [IO.Path]::GetFullPath((Join-Path $BaseDir $Relative))
  if (-not $target.StartsWith($root, [StringComparison]::OrdinalIgnoreCase)) {
    throw "Path escaped base directory: $Relative"
  }
  Assert-NotReparsePoint $BaseDir
  $cursor = $target
  while ($cursor -and $cursor.Length -ge $root.Length) {
    Assert-NotReparsePoint $cursor
    $cursor = [IO.Path]::GetDirectoryName($cursor)
  }
  return $target
}

function Copy-AtomicWithRetry([string]$Source, [string]$Destination) {
  Assert-NotReparsePoint $Source
  Assert-NotReparsePoint $Destination
  $parent = [IO.Path]::GetDirectoryName($Destination)
  if ($parent) {
    [void][IO.Directory]::CreateDirectory($parent)
    Assert-NotReparsePoint $parent
  }
  $fileName = [IO.Path]::GetFileName($Destination)
  $tmp = Join-Path $parent ('.' + $fileName + '.forkline-new.tmp')
  $lastError = $null
  for ($i = 0; $i -lt $retryAttempts; $i++) {
    try {
      Assert-NotReparsePoint $Destination
      if ([IO.File]::Exists($tmp)) { [IO.File]::Delete($tmp) }
      [IO.File]::Copy($Source, $tmp, $true)
      if ([IO.File]::Exists($Destination)) {
        [IO.File]::Replace($tmp, $Destination, [NullString]::Value, $true)
      } else {
        [IO.File]::Move($tmp, $Destination)
      }
      return
    } catch {
      $lastError = $_
      try { if ([IO.File]::Exists($tmp)) { [IO.File]::Delete($tmp) } } catch {}
      Start-Sleep -Milliseconds $retryDelayMs
    }
  }
  throw $lastError
}

function Remove-WithRetry([string]$TargetPath) {
  Assert-NotReparsePoint $TargetPath
  $lastError = $null
  for ($i = 0; $i -lt $retryAttempts; $i++) {
    Assert-NotReparsePoint $TargetPath
    if (-not [IO.File]::Exists($TargetPath)) { return }
    try {
      [IO.File]::Delete($TargetPath)
      return
    } catch {
      $lastError = $_
      Start-Sleep -Milliseconds $retryDelayMs
    }
  }
  if ($lastError) { throw $lastError }
}

[IO.File]::WriteAllText($plan.readyFile, 'ready', [Text.UTF8Encoding]::new($false))

$waitDeadline = [DateTime]::UtcNow.AddMinutes(2)
while (-not (Test-Path -LiteralPath $plan.applyFile)) {
  if ((Test-Path -LiteralPath $plan.cancelFile) -or [DateTime]::UtcNow -gt $waitDeadline) {
    exit 0
  }
  Start-Sleep -Milliseconds 100
}

$parentProc = Get-Process -Id $plan.parentPid -ErrorAction SilentlyContinue
if ($parentProc -and -not $parentProc.WaitForExit(30000)) {
  Write-Result @{
    state = 'error'
    phase = 'failed'
    rollbackState = 'not-needed'
    serviceState = 'unchanged'
    targetVersion = $plan.targetVersion
    error = 'Previous Forkline process did not exit within 30s; no files were modified.'
  }
  exit 1
}

$saved = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
$touched = [Collections.Generic.List[string]]::new()

try {
  Assert-NotReparsePoint $installDir
  Assert-NotReparsePoint $stagingDir
  Assert-NotReparsePoint $backupDir
  if (Test-Path -LiteralPath $backupDir) { Remove-Item -LiteralPath $backupDir -Recurse -Force }
  [void][IO.Directory]::CreateDirectory($backupDir)

  $toRemove = [Collections.Generic.List[string]]::new()
  if ($plan.removeFiles) {
    foreach ($rel in $plan.removeFiles) {
      $item = [string]$rel
      if ($item -and ($item -match '^[^\\/]+\.exe$') -and ($plan.files -notcontains $item) -and ($item -ne [string]$plan.newExeName) -and ($toRemove -notcontains $item)) {
        $toRemove.Add($item)
      }
    }
  }
  foreach ($fallbackLegacy in @([string]$plan.oldExeName, 'Forkline-Preview.exe', 'forkline-git-editor.exe')) {
    if ($fallbackLegacy -and ($plan.files -notcontains $fallbackLegacy) -and ($fallbackLegacy -ne [string]$plan.newExeName) -and ($toRemove -notcontains $fallbackLegacy)) {
      $toRemove.Add($fallbackLegacy)
    }
  }

  $toBackup = [Collections.Generic.List[string]]::new()
  foreach ($rel in $plan.files) {
    $item = [string]$rel
    if ($item -and ($toBackup -notcontains $item)) { $toBackup.Add($item) }
  }
  foreach ($rel in $toRemove) {
    if ($toBackup -notcontains $rel) { $toBackup.Add($rel) }
  }

  foreach ($rel in $toBackup) {
    $src = Resolve-SafePath $installDir $rel
    if ([IO.File]::Exists($src)) {
      $bak = Resolve-SafePath $backupDir $rel
      Copy-AtomicWithRetry $src $bak
      [void]$saved.Add($rel)
    }
  }

  foreach ($rel in $plan.files) {
    $src = Resolve-SafePath $stagingDir ([string]$rel)
    $dst = Resolve-SafePath $installDir ([string]$rel)
    Copy-AtomicWithRetry $src $dst
    $touched.Add([string]$rel)
  }

  foreach ($rel in $toRemove) {
    $oldPath = Resolve-SafePath $installDir $rel
    if ([IO.File]::Exists($oldPath)) {
      Remove-WithRetry $oldPath
      $touched.Add($rel)
    }
  }

  Write-Result @{
    state = 'success'
    targetVersion = $plan.targetVersion
  }

  if (-not $skipRelaunch) {
    $launchExe = Resolve-SafePath $installDir ([string]$plan.newExeName)
    Start-Process -FilePath $launchExe -WorkingDirectory $installDir | Out-Null
  }
} catch {
  $failure = $_.Exception.Message
  try {
    for ($idx = $touched.Count - 1; $idx -ge 0; $idx--) {
      $rel = $touched[$idx]
      $dst = Resolve-SafePath $installDir $rel
      if ($saved.Contains($rel)) {
        $bak = Resolve-SafePath $backupDir $rel
        Copy-AtomicWithRetry $bak $dst
      } elseif ([IO.File]::Exists($dst)) {
        Remove-WithRetry $dst
      }
    }
    Write-Result @{
      state = 'error'
      phase = 'failed'
      rollbackState = 'complete'
      serviceState = 'restored'
      targetVersion = $plan.targetVersion
      error = $failure
    }
    if (-not $skipRelaunch) {
      $fallbackExe = Resolve-SafePath $installDir ([string]$plan.oldExeName)
      if ([IO.File]::Exists($fallbackExe)) {
        Start-Process -FilePath $fallbackExe -WorkingDirectory $installDir | Out-Null
      }
    }
  } catch {
    Write-Result @{
      state = 'error'
      phase = 'failed'
      rollbackState = 'failed'
      serviceState = 'unknown'
      targetVersion = $plan.targetVersion
      error = "$failure; rollback: $($_.Exception.Message)"
    }
    exit 1
  }
  exit 1
}
"#;

fn resolve_powershell_path() -> PathBuf {
    if let Some(root) = std::env::var_os("SystemRoot") {
        let candidate = PathBuf::from(root)
            .join("System32")
            .join("WindowsPowerShell")
            .join("v1.0")
            .join("powershell.exe");
        if candidate.is_file() {
            return candidate;
        }
    }
    PathBuf::from("powershell.exe")
}

/// 写出替换计划与无窗口独立 PowerShell 替换助手并等待其就绪握手。
pub fn spawn_detached_replacer(update_dir: &Path, plan: &PortableReplacePlan) -> Result<(), String> {
    fs::create_dir_all(update_dir).map_err(|e| format!("无法创建更新计划目录：{e}"))?;
    let script_path = update_dir.join("apply-rust-portable-update.ps1");
    let plan_path = update_dir.join("plan.json");

    let _ = fs::remove_file(&plan.ready_file);
    let _ = fs::remove_file(&plan.apply_file);
    let _ = fs::remove_file(&plan.cancel_file);

    let mut script_bytes = Vec::with_capacity(3 + PORTABLE_REPLACER_SCRIPT.len());
    script_bytes.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
    script_bytes.extend_from_slice(PORTABLE_REPLACER_SCRIPT.as_bytes());
    fs::write(&script_path, script_bytes)
        .map_err(|e| format!("无法写入便携版替换脚本：{e}"))?;
    let plan_bytes =
        serde_json::to_vec_pretty(plan).map_err(|e| format!("无法序列化更新计划：{e}"))?;
    fs::write(&plan_path, plan_bytes).map_err(|e| format!("无法写入更新计划文件：{e}"))?;

    let ps = resolve_powershell_path();
    let mut child = Command::new(ps)
        .current_dir(update_dir)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ])
        .arg(&script_path)
        .arg("-PlanPath")
        .arg(&plan_path)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("无法启动便携版替换助手：{e}"))?;

    let ready_path = PathBuf::from(&plan.ready_file);
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if ready_path.is_file() {
            return Ok(());
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                let mut err_text = String::new();
                if let Some(mut stderr) = child.stderr.take() {
                    let _ = stderr.read_to_string(&mut err_text);
                }
                let detail = err_text.trim();
                if detail.is_empty() {
                    return Err(format!("便携版替换助手提前退出（状态：{status}）。"));
                }
                return Err(format!("便携版替换助手启动失败：{detail}"));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => return Err(format!("检查便携版替换助手状态失败：{e}")),
        }
    }

    let _ = fs::write(&plan.cancel_file, b"cancel");
    Err("便携版替换助手启动超时，已取消替换。".into())
}
