<#
.SYNOPSIS
    构建并校验 x86-64 Windows GNU 便携版，默认输出最小可用包至 D:\ProgramData\.Temp，仅显式传 -FullRelease 时全量打包。
#>
[CmdletBinding()]
param(
    [string]$OutputDir,
    [string]$TempDir = 'D:\ProgramData\.Temp',
    [string]$Python = 'python',
    [string]$Toolchain = '1.100.0-x86_64-pc-windows-gnu',
    [string[]]$MingwLibDirs = @(),
    [switch]$Offline,
    [switch]$UnsignedQa,
    [switch]$FullRelease,
    [switch]$Delta,
    [string]$BaselineZip,
    [string]$BaselineSha256
)

$ErrorActionPreference = 'Stop'
$Repo = (Resolve-Path (Join-Path $PSScriptRoot '..\..\..')).Path
$TempDir = [System.IO.Path]::GetFullPath($TempDir)
New-Item -ItemType Directory -Force -Path $TempDir | Out-Null
if (-not $OutputDir) {
    $OutputDir = Join-Path $TempDir 'yima-portable-out'
}
$OutputDir = [System.IO.Path]::GetFullPath($OutputDir)
$targetDir = Join-Path $TempDir 'yima-portable-target'
$releaseDataDir = Join-Path $TempDir 'yima-release-data'
$variables = @('CARGO_TARGET_DIR', 'YIMA_UIACCESS', 'PYTHONUTF8', 'RUSTUP_TOOLCHAIN', 'CARGO_ENCODED_RUSTFLAGS', 'TEMP', 'TMP', 'YIMA_RELEASE_DATA_DIR', 'YIMA_WORK_TEMP')
$saved = @{}
foreach ($name in $variables) { $saved[$name] = [Environment]::GetEnvironmentVariable($name, 'Process') }

Push-Location $Repo
try {
    $env:CARGO_TARGET_DIR = $targetDir
    $env:YIMA_UIACCESS = '0'
    $env:PYTHONUTF8 = '1'
    $env:RUSTUP_TOOLCHAIN = $Toolchain
    $env:TEMP = $TempDir
    $env:TMP = $TempDir
    $env:YIMA_RELEASE_DATA_DIR = $releaseDataDir
    $env:YIMA_WORK_TEMP = $TempDir
    if ($MingwLibDirs.Count -gt 0) {
        $flags = @('-C', 'target-feature=+crt-static', '-C', 'link-self-contained=yes')
        foreach ($dir in $MingwLibDirs) {
            if (-not (Test-Path -LiteralPath $dir -PathType Container)) { throw "找不到 MinGW 库目录：$dir" }
            $flags += @('-L', ('native=' + (Resolve-Path -LiteralPath $dir).Path))
        }
        $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]31
    }
    $dataArgs = @()
    $cargoArgs = @()
    if ($Offline) {
        $dataArgs += '--verify'
        $cargoArgs += '--offline'
    }
    if ($FullRelease) {
        & $Python tools/release/dicts-fetch.py @dataArgs
        if ($LASTEXITCODE -ne 0) { throw '随包词库下载或校验失败' }
        & $Python tools/release/models-fetch.py --platform windows @dataArgs
        if ($LASTEXITCODE -ne 0) { throw '随包模型下载或校验失败' }
    } else {
        & $Python tools/release/dicts-fetch.py --base-only @dataArgs
        if ($LASTEXITCODE -ne 0) { throw '基础词库下载或校验失败' }
    }

    $metadataOutput = & cargo metadata --locked --no-deps --format-version 1 @cargoArgs
    if ($LASTEXITCODE -ne 0) { throw '读取 Cargo 版本失败' }
    $metadata = $metadataOutput | ConvertFrom-Json
    $version = ($metadata.packages | Where-Object { $_.name -eq 'yima-windows-server' }).version
    & $Python tools/release/check-versions.py $version windows
    if ($LASTEXITCODE -ne 0) { throw '便携程序版本不一致' }

    $target = 'x86_64-pc-windows-gnu'
    & cargo build --release --locked --target $target @cargoArgs -p yima-windows-launcher -p yima-windows-server -p yima-windows-tsf -p yima-settings
    if ($LASTEXITCODE -ne 0) { throw '编译便携版失败' }

    $releaseDir = Join-Path (Join-Path $targetDir $target) 'release'
    if ($Delta) {
        if (-not $BaselineZip -or -not $BaselineSha256) { throw '-Delta 必须同时提供 -BaselineZip 与 -BaselineSha256' }
        $dictPath = Join-Path $Repo 'data\generated\dict.ym'
        if (-not (Test-Path -LiteralPath $dictPath)) { $dictPath = Join-Path $Repo 'data\generated\dict.qj' }
        $deltaOut = Join-Path $OutputDir "yima-$version-windows-x86_64-qa-delta.zip"
        & $Python apps/windows/scripts/package-qa-delta.py $BaselineZip $BaselineSha256 $releaseDir $dictPath $deltaOut
        if ($LASTEXITCODE -ne 0) { throw '增量包生成失败' }
    } else {
        $packageArgs = @()
        if ($FullRelease) {
            if ($UnsignedQa) { $packageArgs += '--unsigned-qa' }
        } else {
            # 默认最小体积发包（WE.15）：仅含核心二进制、基础词库与校验清单
            $packageArgs += @('--unsigned-qa', '--minimal-qa')
        }
        & $Python apps/windows/scripts/package-portable.py $version $releaseDir $OutputDir @packageArgs
        if ($LASTEXITCODE -ne 0) { throw '便携版未通过打包校验' }
    }
} finally {
    Pop-Location
    foreach ($name in $variables) {
        [Environment]::SetEnvironmentVariable($name, $saved[$name], 'Process')
    }
}
