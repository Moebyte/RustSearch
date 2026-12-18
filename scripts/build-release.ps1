$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot

Push-Location $root
try {
    Write-Host "[1/3] 构建前端资源 (Vite + React + Tailwind)..." -ForegroundColor Cyan
    npm run build
    if ($LASTEXITCODE -ne 0) { throw "npm run build failed" }

    Write-Host "[2/3] 编译 NTFS 后台服务 (rustsearch-service.exe)..." -ForegroundColor Cyan
    Push-Location (Join-Path $root "src-tauri")
    cargo build --release -p rustsearch-service
    if ($LASTEXITCODE -ne 0) { throw "cargo build rustsearch-service failed" }

    Write-Host "[3/3] 编译主程序 (rustsearch.exe，内置 dist 前端资源)..." -ForegroundColor Cyan
    cargo build --release -p rustsearch --features custom-protocol
    if ($LASTEXITCODE -ne 0) { throw "cargo build rustsearch failed" }
    Pop-Location

    $outDir = Join-Path $root "release"
    New-Item -ItemType Directory -Force -Path $outDir | Out-Null
    Copy-Item (Join-Path $root "src-tauri\target\release\rustsearch.exe") (Join-Path $outDir "rustsearch.exe") -Force
    try {
        Copy-Item (Join-Path $root "src-tauri\target\release\rustsearch-service.exe") (Join-Path $outDir "rustsearch-service.exe") -Force
    } catch {
        Write-Host "提示：rustsearch-service.exe 正在作为系统服务运行，已保留现有运行中服务文件。" -ForegroundColor Yellow
    }

    Write-Host "`n构建完成！产物位于 $outDir :" -ForegroundColor Green
    Get-ChildItem $outDir | Select-Object Name, @{N='Size(MB)';E={[math]::Round($_.Length/1MB,2)}}
} finally {
    Pop-Location
}
