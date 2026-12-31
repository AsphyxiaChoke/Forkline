[CmdletBinding()]
param(
  [string]$OutputDir = "",
  [string]$TargetDir = "",
  [switch]$Offline
)

$ErrorActionPreference = "Stop"

$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$tauriDir = Join-Path $repoRoot "src-tauri"
$manifestPath = Join-Path $tauriDir "Cargo.toml"
$tauriConfPath = Join-Path $tauriDir "tauri.conf.json"

if (-not (Test-Path -LiteralPath $manifestPath -PathType Leaf)) {
  throw "Rust workspace manifest not found: $manifestPath"
}
if (-not (Test-Path -LiteralPath $tauriConfPath -PathType Leaf)) {
  throw "Tauri config not found: $tauriConfPath"
}

$tauriConf = Get-Content -LiteralPath $tauriConfPath -Raw -Encoding UTF8 | ConvertFrom-Json
$version = [string]$tauriConf.version
if ($version -notmatch "^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$") {
  throw "Invalid version in tauri.conf.json: $version"
}

$cargoToml = Get-Content -LiteralPath $manifestPath -Raw -Encoding UTF8
$cargoVersionMatch = [regex]::Match($cargoToml, '(?m)^version\s*=\s*"([^"]+)"')
if (-not $cargoVersionMatch.Success -or $cargoVersionMatch.Groups[1].Value -ne $version) {
  throw "Version mismatch between src-tauri/Cargo.toml and tauri.conf.json ($version)."
}

$cargoBinMatch = [regex]::Match($cargoToml, '(?m)^name\s*=\s*"([^"]+)"')
$cargoBinName = if ($cargoBinMatch.Success) { $cargoBinMatch.Groups[1].Value } else { "forkline-preview" }

if (-not $OutputDir) {
  $OutputDir = Join-Path $repoRoot "dist\tauri-portable"
}
$OutputDir = [IO.Path]::GetFullPath($OutputDir)

if ($TargetDir) {
  $env:CARGO_TARGET_DIR = [IO.Path]::GetFullPath($TargetDir)
}
$resolvedTargetDir = if ($env:CARGO_TARGET_DIR) {
  [IO.Path]::GetFullPath($env:CARGO_TARGET_DIR)
} else {
  Join-Path $tauriDir "target"
}

$cargoArgs = @(
  "build",
  "--release",
  "--locked",
  "--workspace",
  "--features",
  "portable-default",
  "--manifest-path",
  $manifestPath
)
if ($Offline) {
  $cargoArgs += "--offline"
}

Write-Host "Building Forkline single-file Rust portable desktop v$version (--features portable-default, no Node.js required)..."
& cargo @cargoArgs
if ($LASTEXITCODE -ne 0) {
  throw "cargo build failed with exit code $LASTEXITCODE"
}

$releaseDir = Join-Path $resolvedTargetDir "release"
$mainSource = Join-Path $releaseDir "$cargoBinName.exe"
if (-not (Test-Path -LiteralPath $mainSource -PathType Leaf)) {
  $mainSource = Join-Path $releaseDir "Forkline.exe"
}

if (-not (Test-Path -LiteralPath $mainSource -PathType Leaf)) {
  throw "Required compiled executable not found: $mainSource"
}
$header = [byte[]]::new(2)
$stream = [IO.File]::OpenRead($mainSource)
try {
  $readCount = $stream.Read($header, 0, 2)
} finally {
  $stream.Dispose()
}
if ($readCount -ne 2 -or $header[0] -ne 0x4D -or $header[1] -ne 0x5A) {
  throw "Compiled executable is missing a valid PE (MZ) header: $mainSource"
}

$stageDir = Join-Path $OutputDir "Forkline"
$zipName = "Forkline-v$version-windows-x64-rust-portable.zip"
$zipPath = Join-Path $OutputDir $zipName
$shaPath = "$zipPath.sha256"

New-Item -ItemType Directory -Path $OutputDir -Force | Out-Null
if (Test-Path -LiteralPath $stageDir) {
  Remove-Item -LiteralPath $stageDir -Recurse -Force
}
Remove-Item -LiteralPath $zipPath -Force -ErrorAction SilentlyContinue
Remove-Item -LiteralPath $shaPath -Force -ErrorAction SilentlyContinue

New-Item -ItemType Directory -Path $stageDir -Force | Out-Null
Copy-Item -LiteralPath $mainSource -Destination (Join-Path $stageDir "Forkline.exe") -Force

$stagedItems = @(Get-ChildItem -LiteralPath $stageDir -Force)
if ($stagedItems.Count -ne 1 -or $stagedItems[0].Name -cne "Forkline.exe") {
  throw "Portable stage directory must contain only 'Forkline.exe', found: $($stagedItems.Name -join ', ')"
}

Add-Type -AssemblyName System.IO.Compression.FileSystem
[IO.Compression.ZipFile]::CreateFromDirectory(
  $stageDir,
  $zipPath,
  [IO.Compression.CompressionLevel]::Optimal,
  $false,
  [Text.Encoding]::UTF8
)

$archive = [IO.Compression.ZipFile]::OpenRead($zipPath)
try {
  $entries = @($archive.Entries | ForEach-Object { $_.FullName.Replace("\", "/") })
} finally {
  $archive.Dispose()
}

if ($entries.Count -ne 1 -or $entries[0] -cne "Forkline.exe") {
  throw "Portable ZIP must contain exactly 1 entry named 'Forkline.exe', found ($($entries.Count)): $($entries -join ', ')"
}

$sha = [System.Security.Cryptography.SHA256]::Create()
$zipStream = [IO.File]::OpenRead($zipPath)
try {
  $hash = [BitConverter]::ToString($sha.ComputeHash($zipStream)).Replace("-", "").ToLowerInvariant()
} finally {
  $zipStream.Dispose()
  $sha.Dispose()
}
[IO.File]::WriteAllText($shaPath, "$hash  $zipName`n", [Text.Encoding]::ASCII)

$zipSize = (Get-Item -LiteralPath $zipPath).Length
Write-Host "Portable Dir: $stageDir"
Write-Host "Portable ZIP: $zipPath ($zipSize bytes)"
Write-Host "ZIP Entries: $($entries -join ', ')"
Write-Host "SHA256: $hash"
Write-Host "Checksum File: $shaPath"
