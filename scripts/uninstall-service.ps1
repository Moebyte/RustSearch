#Requires -RunAsAdministrator
$ErrorActionPreference = "Stop"

$root = Split-Path -Parent $PSScriptRoot
$svcExe = Join-Path $root "src-tauri\target\release\rustsearch-service.exe"

if (Test-Path $svcExe) {
    Write-Host "正在停止并卸载 RustSearchService..." -ForegroundColor Yellow
    & $svcExe --uninstall
} else {
    sc.exe stop RustSearchService | Out-Null
    sc.exe delete RustSearchService | Out-Null
}
Write-Host "RustSearchService 已卸载。" -ForegroundColor Green
