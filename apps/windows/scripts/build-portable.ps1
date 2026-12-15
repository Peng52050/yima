<#
.SYNOPSIS
    构建并校验 x86-64 Windows GNU 便携版，输出全新 ZIP，不触碰已安装版本。
#>
[CmdletBinding()]
param(
    [string]$OutputDir,
    [string]$TempDir,
    [string]$Python = 'python',
    [string]$Toolchain = '1.100.0-x86_64-pc-windows-gnu',
    [string[]]$MingwLibDirs = @(),
    [switch]$Offline,
    [switch]$UnsignedQa
)

$ErrorActionPreference = 'Stop'
$Repo = (Resolve-Path (Join-Path $PSScriptRoot '..\..\..')).Path
if (-not $OutputDir) {
    $OutputDir = Join-Path $Repo 'target\portable'
}
$OutputDir = [System.IO.Path]::GetFullPath($OutputDir)
if (-not $TempDir) {
    $TempDir = [System.IO.Path]::GetTempPath()
}
$targetDir = Join-Path ([System.IO.Path]::GetFullPath($TempDir)) 'yima-portable-target'
$variables = @('CARGO_TARGET_DIR', 'YIMA_UIACCESS', 'PYTHONUTF8', 'RUSTUP_TOOLCHAIN', 'CARGO_ENCODED_RUSTFLAGS')
$saved = @{}
foreach ($name in $variables) { $saved[$name] = [Environment]::GetEnvironmentVariable($name, 'Process') }

Push-Location $Repo
try {
    $env:CARGO_TARGET_DIR = $targetDir
    $env:YIMA_UIACCESS = '0'
    $env:PYTHONUTF8 = '1'
    $env:RUSTUP_TOOLCHAIN = $Toolchain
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
    & $Python tools/release/dicts-fetch.py @dataArgs
    if ($LASTEXITCODE -ne 0) { throw '随包词库下载或校验失败' }
    & $Python tools/release/models-fetch.py --platform windows @dataArgs
    if ($LASTEXITCODE -ne 0) { throw '随包模型下载或校验失败' }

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
    $packageArgs = @()
    if ($UnsignedQa) { $packageArgs += '--unsigned-qa' }
    & $Python apps/windows/scripts/package-portable.py $version $releaseDir $OutputDir @packageArgs
    if ($LASTEXITCODE -ne 0) { throw '便携版未通过打包校验' }
} finally {
    Pop-Location
    foreach ($name in $variables) {
        [Environment]::SetEnvironmentVariable($name, $saved[$name], 'Process')
    }
}
