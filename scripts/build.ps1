param(
    [ValidateSet('test', 'main')]
    [string]$Edition = 'main'
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$isTest = ($Edition -eq 'test')
$procName = if ($isTest) { 'Q账房-测试' } else { 'Q账房' }
$exeName = "$procName.exe"
$dataDir = if ($isTest) { '%APPDATA%\Q账房-测试\' } else { '%APPDATA%\Q账房\' }

$edLabel = if ($isTest) { '测试版' } else { '正式版' }
Write-Host "============================================================" -ForegroundColor Cyan
Write-Host "  Q账房 构建 [$edLabel] -> dist\$exeName" -ForegroundColor Cyan
Write-Host "  数据目录: $dataDir"
Write-Host "============================================================" -ForegroundColor Cyan

if ($isTest) { $env:QQV_EDITION_TEST = '1' } else { Remove-Item Env:QQV_EDITION_TEST -ErrorAction SilentlyContinue }

$cargo = Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe'
if (-not (Test-Path $cargo)) { $cargo = 'cargo' }

Write-Host "[1/3] 编译 release..." -ForegroundColor Yellow
& $cargo build --release --manifest-path (Join-Path $root 'Cargo.toml')
if ($LASTEXITCODE -ne 0) {
    Write-Host "*** 编译失败 ***" -ForegroundColor Red
    exit 1
}

Write-Host "[2/3] 部署到 dist\$exeName ..." -ForegroundColor Yellow
$distDir = Join-Path $root 'dist'
if (-not (Test-Path $distDir)) { New-Item -ItemType Directory -Path $distDir | Out-Null }

$running = Get-Process -Name $procName -ErrorAction SilentlyContinue
if ($running) {
    Write-Host "      正在关闭占用中的 $exeName ..." -ForegroundColor DarkGray
    $running | Stop-Process -Force
    Start-Sleep -Milliseconds 300
}

$srcExe = Join-Path $root 'target\release\qqwallet.exe'
$dstExe = Join-Path $distDir $exeName
Copy-Item -Force $srcExe $dstExe

$info = Get-Item $dstExe
Write-Host "[3/3] 完成！" -ForegroundColor Green
Write-Host ("  产物: {0} ({1:N2} MB)" -f $info.FullName, ($info.Length / 1MB))
