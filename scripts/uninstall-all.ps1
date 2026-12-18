<#
.SYNOPSIS
    一键彻底清理 RustSearch（停主程序 + 卸载 NTFS 后台服务 + 删除开机自启 + 可选清理配置）。
#>
[CmdletBinding()]
param(
    [switch]$KeepConfig
)

$ErrorActionPreference = "Continue"

Write-Host "=== 正在彻底清理 RustSearch ===" -ForegroundColor Cyan

# 1. 停止正在运行的 rustsearch.exe
Get-Process rustsearch -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
Write-Host "[1/4] 已停止 rustsearch.exe 进程" -ForegroundColor Green

# 2. 卸载 RustSearchService（若已安装则自动申请管理员权限卸载）
$svc = Get-Service RustSearchService -ErrorAction SilentlyContinue
if ($svc) {
    $isAdmin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole(
        [Security.Principal.WindowsBuiltInRole]::Administrator
    )
    $root = Split-Path -Parent $PSScriptRoot
    $candidates = @(
        (Join-Path $PSScriptRoot "rustsearch-service.exe"),
        (Join-Path $root "release\rustsearch-service.exe"),
        (Join-Path $root "src-tauri\target\release\rustsearch-service.exe")
    )
    $svcExe = $candidates | Where-Object { Test-Path $_ } | Select-Object -First 1

    if ($isAdmin) {
        if ($svcExe) {
            & $svcExe --uninstall
        } else {
            sc.exe stop RustSearchService | Out-Null
            Start-Sleep -Milliseconds 500
            sc.exe delete RustSearchService | Out-Null
        }
    } else {
        Write-Host "      正在请求 UAC 管理员权限卸载 RustSearchService..." -ForegroundColor Yellow
        if ($svcExe) {
            Start-Process -Verb RunAs -Wait $svcExe -ArgumentList "--uninstall" -WindowStyle Hidden
        } else {
            Start-Process -Verb RunAs -Wait cmd.exe -ArgumentList "/C sc.exe stop RustSearchService & timeout /t 1 /nobreak >nul & sc.exe delete RustSearchService" -WindowStyle Hidden
        }
    }
    Write-Host "[2/4] 已卸载 RustSearchService 系统服务" -ForegroundColor Green
} else {
    Write-Host "[2/4] 未检测到 RustSearchService 服务，跳过" -ForegroundColor DarkGray
}

# 3. 清理开机自启注册表
$runKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run"
if (Get-ItemProperty -Path $runKey -Name "RustSearch" -ErrorAction SilentlyContinue) {
    Remove-ItemProperty -Path $runKey -Name "RustSearch" -ErrorAction SilentlyContinue
    Write-Host "[3/4] 已删除开机自启注册表项" -ForegroundColor Green
} else {
    Write-Host "[3/4] 未检测到开机自启项，跳过" -ForegroundColor DarkGray
}

# 4. 清理 %APPDATA%\RustSearch 配置目录
if (-not $KeepConfig) {
    $appDataDir = Join-Path $env:APPDATA "RustSearch"
    if (Test-Path $appDataDir) {
        Remove-Item -Recurse -Force $appDataDir -ErrorAction SilentlyContinue
        Write-Host "[4/4] 已删除配置目录 $appDataDir" -ForegroundColor Green
    } else {
        Write-Host "[4/4] 未检测到 %APPDATA%\RustSearch，跳过" -ForegroundColor DarkGray
    }
} else {
    Write-Host "[4/4] 已保留配置文件 (-KeepConfig)" -ForegroundColor DarkGray
}

Write-Host "`n清理完成！直接删除程序目录即可 100% 无残留卸载。" -ForegroundColor Green
