#Requires -RunAsAdministrator
$ErrorActionPreference = "Stop"

$root = Split-Path -Parent $PSScriptRoot
$svcExe = Join-Path $root "src-tauri\target\release\rustsearch-service.exe"

if (-not (Test-Path $svcExe)) {
    Write-Error "未找到 $svcExe，请先运行 build-release.ps1 编译。"
    exit 1
}

Write-Host "正在安装并启动 RustSearchService ($svcExe)..." -ForegroundColor Cyan
& $svcExe --install
Get-Service RustSearchService | Format-Table Name, Status, StartType -AutoSize
