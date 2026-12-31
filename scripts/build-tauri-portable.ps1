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
  "--manifest-path",
  $manifestPath
)
if ($Offline) {
  $cargoArgs += "--offline"
}

Write-Host "Building Forkline Rust desktop v$version (no Node.js required)..."
& cargo @cargoArgs
if ($LASTEXITCODE -ne 0) {
  throw "cargo build failed with exit code $LASTEXITCODE"
}

$releaseDir = Join-Path $resolvedTargetDir "release"
$mainSource = Join-Path $releaseDir "Forkline.exe"
if (-not (Test-Path -LiteralPath $mainSource -PathType Leaf)) {
  $mainSource = Join-Path $releaseDir "forkline-preview.exe"
}
$editorSource = Join-Path $releaseDir "forkline-git-editor.exe"

foreach ($required in @($mainSource, $editorSource)) {
  if (-not (Test-Path -LiteralPath $required -PathType Leaf)) {
    throw "Required compiled executable not found: $required"
  }
  $header = [byte[]]::new(2)
  $stream = [IO.File]::OpenRead($required)
  try {
    $readCount = $stream.Read($header, 0, 2)
  } finally {
    $stream.Dispose()
  }
  if ($readCount -ne 2 -or $header[0] -ne 0x4D -or $header[1] -ne 0x5A) {
    throw "Compiled executable is missing a valid PE (MZ) header: $required"
  }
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
Copy-Item -LiteralPath $editorSource -Destination (Join-Path $stageDir "forkline-git-editor.exe") -Force

$markerJson = (@{
  mode = "portable"
  kind = "rust-portable"
  version = $version
} | ConvertTo-Json -Compress) + "`n"
[IO.File]::WriteAllText(
  (Join-Path $stageDir "forkline-portable.json"),
  $markerJson,
  [Text.UTF8Encoding]::new($false)
)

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

foreach ($expected in @("Forkline.exe", "forkline-git-editor.exe", "forkline-portable.json")) {
  if ($entries -cnotcontains $expected) {
    throw "Portable ZIP is missing required entry: $expected"
  }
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
Write-Host "SHA256: $hash"
Write-Host "Checksum File: $shaPath"
