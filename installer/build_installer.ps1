$ErrorActionPreference = "Stop"

# Ensure WinLibs (gcc/windres/dlltool) and Inno Setup are on PATH
$env:Path = [Environment]::GetEnvironmentVariable("Path", "Machine") + ";" + [Environment]::GetEnvironmentVariable("Path", "User")
$repoRoot = Split-Path -Parent $PSScriptRoot
Set-Location $repoRoot

Write-Host "==> Building release binary (with embedded icon)..." -ForegroundColor Cyan
Get-Process game_manager -ErrorAction SilentlyContinue | Stop-Process -Force
cargo build --release --message-format=short
if ($LASTEXITCODE -ne 0) { throw "cargo build --release failed" }

# Locate Inno Setup compiler
$isccCandidates = @(
    "C:\Program Files (x86)\Inno Setup 6\ISCC.exe",
    "C:\Program Files\Inno Setup 6\ISCC.exe",
    "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"
)
$iscc = $isccCandidates | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $iscc) {
    $cmd = Get-Command iscc -ErrorAction SilentlyContinue
    if ($cmd) { $iscc = $cmd.Source }
}
if (-not $iscc) { throw "Inno Setup 6 (ISCC.exe) not found. Install via: winget install JRSoftware.InnoSetup" }

Write-Host "==> Building installer with $iscc ..." -ForegroundColor Cyan
& $iscc (Join-Path $PSScriptRoot "GameHub.iss")
if ($LASTEXITCODE -ne 0) { throw "ISCC failed" }

$setup = Get-ChildItem (Join-Path $repoRoot "dist\GameHub-Setup-*.exe") | Sort-Object LastWriteTime -Descending | Select-Object -First 1
if ($setup) {
    $mb = [math]::Round($setup.Length / 1MB, 2)
    Write-Host "==> Ready: $($setup.FullName) ($mb MB)" -ForegroundColor Green
}
