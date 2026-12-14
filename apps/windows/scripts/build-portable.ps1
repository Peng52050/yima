<#
.SYNOPSIS
    使用 Rust 构建 yima 输入法 Windows 便携版（Portable），编译临时文件夹强制落盘到 D:\ProgramData\.Temp。
.DESCRIPTION
    1) 将 TEMP / TMP / CARGO_TARGET_DIR 全部指向 D:\ProgramData\.Temp；
    2) 自动定位 llvm-mingw / rust-lld（GNU 静态链接 CRT，免 MSVC 与 vcruntime140.dll）；
    3) 使用 YIMA_UIACCESS=0 编译 release 产物（全部内嵌「逸」主图标）：
       - 根目录主入口：yima.exe
       - bin\ 运行时：YimaServer.exe、YimaConfig.exe、yima_tsf.dll
    4) 组装零脚本便携目录：assets 归入 data\assets\，用户配置与输入方案/词库/主题扁平归入 user\。
#>
[CmdletBinding()]
param(
    [string]$OutputDir,
    [string]$TempDir = 'D:\ProgramData\.Temp',
    [switch]$SkipBuild,
    [switch]$IncludeOnnxRuntime
)

$ErrorActionPreference = 'Stop'

# apps\windows\scripts -> 仓库根
$Repo = (Resolve-Path (Join-Path $PSScriptRoot '..\..\..')).Path
if (-not $OutputDir) {
    $OutputDir = Join-Path (Split-Path -Parent $Repo) 'yima-portable'
}

# 1) 强制将编译临时目录与 target 目录指向 D:\ProgramData\.Temp
New-Item -ItemType Directory -Force -Path $TempDir | Out-Null
$TargetDir = Join-Path $TempDir 'yima-target'
New-Item -ItemType Directory -Force -Path $TargetDir | Out-Null
$env:TEMP = $TempDir
$env:TMP = $TempDir
$env:CARGO_TARGET_DIR = $TargetDir
$env:YIMA_UIACCESS = '0'

# 2) 确保 dlltool.exe 与 rust-lld 在 PATH 中
$extraBins = @(
    'D:\ProgramFiles\GreenSoft\Agent\Rust\llvm-mingw\bin',
    'D:\ProgramFiles\GreenSoft\Agent\Rust\shims'
)
if ($env:RUSTUP_HOME) {
    $extraBins += (Join-Path $env:RUSTUP_HOME 'toolchains\stable-x86_64-pc-windows-gnu\lib\rustlib\x86_64-pc-windows-gnu\bin')
}
foreach ($dir in $extraBins) {
    if ((Test-Path $dir) -and ($env:PATH -notlike "*$dir*")) {
        $env:PATH = "$dir;$env:PATH"
    }
}

Write-Host "== 便携构建配置" -ForegroundColor Cyan
Write-Host "   源码目录: $Repo"
Write-Host "   编译缓存: $TargetDir"
Write-Host "   临时目录: $TempDir"
Write-Host "   输出目录: $OutputDir"

# 3) 编译 release 产物
if (-not $SkipBuild) {
    Write-Host "== 编译 release 便携产物 (x86_64-pc-windows-gnu, static CRT)..." -ForegroundColor Cyan
    Push-Location $Repo
    try {
        cargo build --release --offline -p yima-windows-launcher -p yima-windows-server -p yima-windows-tsf -p yima-settings
        if ($LASTEXITCODE -ne 0) {
            throw "cargo build --release 失败（退出码 $LASTEXITCODE）"
        }
    } finally {
        Pop-Location
    }
}

$ReleaseDir = Join-Path $TargetDir 'release'
$launcherExe = Join-Path $ReleaseDir 'yima.exe'
$serverExe = Join-Path $ReleaseDir 'YimaServer.exe'
$tsfDll = Join-Path $ReleaseDir 'yima_tsf.dll'
$configExe = Join-Path $ReleaseDir 'YimaConfig.exe'
foreach ($bin in @($launcherExe, $serverExe, $tsfDll, $configExe)) {
    if (-not (Test-Path -LiteralPath $bin)) {
        throw "缺少编译产物：$bin"
    }
}

# 4) 组装便携目录（根目录仅保留 yima.exe + bin/ + data/ + user/ + logs/）
Write-Host "== 组装便携版目录：$OutputDir" -ForegroundColor Cyan
Get-Process -Name 'yima', 'YimaServer', 'YimaConfig', 'yima-server', 'yima-settings' -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
Start-Sleep -Milliseconds 300

$BinDir = Join-Path $OutputDir 'bin'
New-Item -ItemType Directory -Force -Path $OutputDir, $BinDir | Out-Null

# 清理上一版平铺在根目录的旧文件/旧目录
foreach ($legacy in @(
    'yima-server.exe',
    'yima-settings.exe',
    'YimaServer.exe',
    'YimaConfig.exe',
    'yima_tsf.dll',
    'onnxruntime.dll',
    'yima.ico',
    'assets',
    'register-portable.ps1',
    'unregister-portable.ps1',
    '启用逸码便携版(管理员).bat',
    '停用卸载便携版(管理员).bat',
    '打开逸码设置.bat',
    '启动逸码服务.bat',
    'portable'
)) {
    $legacyPath = Join-Path $OutputDir $legacy
    if (Test-Path -LiteralPath $legacyPath) {
        Remove-Item -LiteralPath $legacyPath -Recurse -Force
    }
}

Copy-Item -LiteralPath $launcherExe -Destination $OutputDir -Force
Copy-Item -LiteralPath $serverExe -Destination $BinDir -Force
Copy-Item -LiteralPath $configExe -Destination $BinDir -Force
Copy-Item -LiteralPath $tsfDll -Destination $BinDir -Force

# 默认纯 Rust SIMD 推理无需 onnxruntime.dll；仅在显式指定 -IncludeOnnxRuntime 时随包携带，否则清理残留副本。
$binOnnx = Join-Path $BinDir 'onnxruntime.dll'
if ($IncludeOnnxRuntime) {
    $onnx = Join-Path $Repo 'onnxruntime.dll'
    if (Test-Path -LiteralPath $onnx) {
        Copy-Item -LiteralPath $onnx -Destination $BinDir -Force
    } else {
        Write-Warning "未找到 $onnx，跳过复制 onnxruntime.dll"
    }
} elseif (Test-Path -LiteralPath $binOnnx) {
    Remove-Item -LiteralPath $binOnnx -Force
    Write-Host '   已移除默认不再随包的 bin\onnxruntime.dll' -ForegroundColor Yellow
}
$ico = Join-Path $Repo 'apps\windows\tsf\resources\yima.ico'
if (Test-Path -LiteralPath $ico) {
    Copy-Item -LiteralPath $ico -Destination $BinDir -Force
}

# 5) 组装 data/（基础词库与语言模型 -> data\generated\，原 assets -> data\assets\）
$dataSrc = Join-Path $Repo 'data\generated'
$dataDst = Join-Path $OutputDir 'data\generated'
if (Test-Path -LiteralPath $dataSrc) {
    New-Item -ItemType Directory -Force -Path $dataDst | Out-Null
    Copy-Item -Path (Join-Path $dataSrc '*') -Destination $dataDst -Recurse -Force
}

# 内置默认顶功方案配置（仅内置逸码 / 奕码 / 易码，不含额外第三方方案）
$builtinSchemesSrc = Join-Path $Repo 'data\schemes'
$builtinSchemesDst = Join-Path $OutputDir 'data\schemes'
if (Test-Path -LiteralPath $builtinSchemesSrc) {
    foreach ($schemeId in @('yima', 'yima_yi', 'yima_easy')) {
        $srcDir = Join-Path $builtinSchemesSrc $schemeId
        if (Test-Path -LiteralPath $srcDir) {
            $dstDir = Join-Path $builtinSchemesDst $schemeId
            New-Item -ItemType Directory -Force -Path $dstDir | Out-Null
            Copy-Item -Path (Join-Path $srcDir '*') -Destination $dstDir -Recurse -Force
        }
    }
}

$assetsDst = Join-Path $OutputDir 'data\assets'
New-Item -ItemType Directory -Force -Path (Join-Path $OutputDir 'data\models') | Out-Null
$microModelSrc = Join-Path $Repo 'data\models\yima-micro'
if (Test-Path -LiteralPath $microModelSrc) {
    $microModelDst = Join-Path $OutputDir 'data\models\yima-micro'
    New-Item -ItemType Directory -Force -Path $microModelDst | Out-Null
    Copy-Item -Path (Join-Path $microModelSrc '*') -Destination $microModelDst -Recurse -Force
}
foreach ($sub in @('emoji', 'levels', 'sample', 'stroke')) {
    $src = Join-Path $Repo "assets\$sub"
    if (Test-Path -LiteralPath $src) {
        $dst = Join-Path $assetsDst $sub
        New-Item -ItemType Directory -Force -Path $dst | Out-Null
        Copy-Item -Path (Join-Path $src '*') -Destination $dst -Recurse -Force
    }
}

# 6) 初始化扁平化 user/（config.toml、schemes/、dicts/、themes/）与 logs/
$userDir = Join-Path $OutputDir 'user'
$userSchemes = Join-Path $userDir 'schemes'
$userDicts = Join-Path $userDir 'dicts'
$userReverse = Join-Path $userDir 'reverse'
$userFonts = Join-Path $userDir 'fonts'
$userThemes = Join-Path $userDir 'themes'
$logsDir = Join-Path $OutputDir 'logs'
New-Item -ItemType Directory -Force -Path $userDir, $userSchemes, $userDicts, $userReverse, $userFonts, $userThemes, $logsDir | Out-Null

$fontsReadme = Join-Path $userFonts 'README.txt'
if (-not (Test-Path -LiteralPath $fontsReadme)) {
    $fontsTip = @'
将 .ttf / .otf / .ttc 字体文件放入本目录，重启 YimaServer.exe 后即可免系统安装直接生效：
1. 可作为候选字型与生僻字（CJK 扩展区 / 字根字体）的回退字体自动加载；
2. 也可在 user\config.toml 的 [general] font = "字体名" 或皮肤样式中直接指定。
'@
    [System.IO.File]::WriteAllText($fontsReadme, $fontsTip, [System.Text.UTF8Encoding]::new($false))
}

# 随包方案与扩展词库已位于 data\generated\，引擎自动读取；user\schemes 与 user\dicts 仅存放用户自定义文件，不再重复复制 65+ MB 词库。
# 清理历史便携目录中与 data\generated\ 哈希完全一致的冗余内置副本（若用户自行修改过则保留）。
$duplicateBuiltins = @(
    @{ User = (Join-Path $userDicts 'general.qj'); Builtin = (Join-Path $dataDst 'dicts\general.qj') },
    @{ User = (Join-Path $userDicts 'idioms.qj'); Builtin = (Join-Path $dataDst 'dicts\idioms.qj') },
    @{ User = (Join-Path $userSchemes 'wubi86.qj'); Builtin = (Join-Path $dataDst 'schemes\wubi86.qj') }
)
foreach ($pair in $duplicateBuiltins) {
    if ((Test-Path -LiteralPath $pair.User) -and (Test-Path -LiteralPath $pair.Builtin)) {
        $userHash = (Get-FileHash -LiteralPath $pair.User -Algorithm SHA256).Hash
        $builtinHash = (Get-FileHash -LiteralPath $pair.Builtin -Algorithm SHA256).Hash
        if ($userHash -eq $builtinHash) {
            Remove-Item -LiteralPath $pair.User -Force
            Write-Host "   已清理重复内置文件：$($pair.User)" -ForegroundColor Yellow
        }
    }
}

$userConfig = Join-Path $userDir 'config.toml'
if (-not (Test-Path -LiteralPath $userConfig)) {
    $defaultConfig = @'
# yima 逸码输入法便携版默认配置（知意主题 + 高占比紧凑面板）

[general]
learning_language = "en"
page_size = 9
page_keys = "[]"
appearance = "system"
theme = "zhiyi"
layout = "vertical"
renderer = "yima"
animations = true
glass_backdrop = true
glass_opacity = 72
compact_panel = true
preedit = "both"
english_candidates = true
english_in_chinese = true

[status_bar]
enabled = true
size = 100
'@
    [System.IO.File]::WriteAllText($userConfig, $defaultConfig, [System.Text.UTF8Encoding]::new($false))
}

$readme = @'
yima 输入法 Windows 便携版 (Portable)
=====================================

1. 主程序入口：直接双击根目录的 yima.exe
   - 提供统一图形控制中心，可实时查看 TSF 与服务状态
   - 一键完成：启用并注册输入法（自动提权）、打开设置 (YimaConfig.exe)、启动/重启服务 (YimaServer.exe)、停用并卸载
   - 命令行直达：yima.exe --register | --unregister | --start | --stop | --hook | --settings

2. 目录结构：
   - yima.exe        主控程序入口
   - bin\            运行时组件（YimaServer.exe、YimaConfig.exe、yima_tsf.dll）
   - data\           静态只读基础数据（generated\ 与 assets\）
   - user\           用户配置与定制目录（config.toml、schemes\、dicts\、reverse\、fonts\、themes\）
   - logs\           运行日志

3. 外观与方案定制：
   - 默认启用「水杉玻璃」主题（Windows 11 亚克力玻璃态 + 高占比紧凑面板）
   - 输入方案（形码、双拼、辅码）统一放 user\schemes\，用户词库放 user\dicts\，主题放 user\themes\
'@
[System.IO.File]::WriteAllText((Join-Path $OutputDir 'README-PORTABLE.txt'), $readme, [System.Text.UTF8Encoding]::new($true))

Write-Host "== 便携版构建完成：$OutputDir" -ForegroundColor Green
$totalBytes = (Get-ChildItem -LiteralPath $OutputDir -Recurse -File | Measure-Object -Property Length -Sum).Sum
Write-Host ("   便携目录总大小: {0:N2} MB ({1:N0} bytes)" -f ($totalBytes / 1MB), $totalBytes) -ForegroundColor Green
Get-ChildItem -LiteralPath $OutputDir | Select-Object Name, Length | Format-Table -AutoSize
Write-Host "== bin/ 目录：" -ForegroundColor Cyan
Get-ChildItem -LiteralPath $BinDir | Select-Object Name, Length | Format-Table -AutoSize
Write-Host "== user/ 目录：" -ForegroundColor Cyan
Get-ChildItem -LiteralPath $userDir | Select-Object Name, Length | Format-Table -AutoSize
