<#
.SYNOPSIS
    安装 keyclaim（单文件绿色工具）到当前用户目录。

.EXAMPLE
    .\install.ps1
    .\install.ps1 -Autostart
    .\install.ps1 -Source .\keyclaim-gui.exe -Dir "D:\Tools\keyclaim"

.NOTES
    不需要管理员权限：安装目录在当前用户下，开机自启写在 HKCU\...\Run。
#>
[CmdletBinding()]
param(
    [string]$Source,
    [string]$Dir = (Join-Path $env:LOCALAPPDATA "Programs\KeyClaim"),
    [switch]$Autostart,
    [switch]$NoShortcut
)

$ErrorActionPreference = "Stop"
$AppName = "keyclaim"
$ExeName = "keyclaim-gui.exe"
$RunKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run"

# 1. 找 exe
if (-not $Source) {
    $here = $PSScriptRoot
    $root = Split-Path $here -Parent
    $candidates = @(
        (Join-Path $here $ExeName),
        (Join-Path $root $ExeName),
        (Join-Path $root "target\x86_64-pc-windows-gnu\release\$ExeName"),
        (Join-Path $root "target\release\$ExeName")
    )
    $Source = $candidates | Where-Object { Test-Path $_ } | Select-Object -First 1
}
if (-not $Source -or -not (Test-Path $Source)) {
    throw "找不到 $ExeName。请把它放在本脚本的上级目录或当前目录，或用 -Source 指定路径。"
}
$Source = (Resolve-Path $Source).Path
Write-Host "源文件: $Source"

# 2. 关掉正在跑的实例（exe 正在运行会锁文件）
Get-Process -Name "keyclaim-gui" -ErrorAction SilentlyContinue | ForEach-Object {
    Write-Host "关闭已在运行的实例 (PID $($_.Id))"
    $_.CloseMainWindow() | Out-Null
}
Start-Sleep -Milliseconds 600
Get-Process -Name "keyclaim-gui" -ErrorAction SilentlyContinue | Stop-Process -Force

# 3. 复制
if (-not (Test-Path $Dir)) { New-Item -ItemType Directory -Path $Dir -Force | Out-Null }
$target = Join-Path $Dir $ExeName
Copy-Item $Source $target -Force
Write-Host "已安装到: $target"

# 4. 开始菜单快捷方式
if (-not $NoShortcut) {
    $startDir = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs"
    $lnk = Join-Path $startDir "$AppName.lnk"
    $ws = New-Object -ComObject WScript.Shell
    $sc = $ws.CreateShortcut($lnk)
    $sc.TargetPath = $target
    $sc.WorkingDirectory = $Dir
    $sc.Description = "快捷键冲突检测与接管"
    $sc.IconLocation = "$target,0"
    $sc.Save()
    Write-Host "已创建开始菜单快捷方式: $lnk"
}

# 5. 开机自启（登录后静默进托盘并自动接管配置文件里的按键）
if ($Autostart) {
    Set-ItemProperty -Path $RunKey -Name "KeyClaim" -Value "`"$target`" --tray --guard"
    Write-Host "已设置开机自启: $target --tray --guard"
} else {
    Write-Host "未设置开机自启。需要的话重跑 install.ps1 -Autostart，或在界面里勾「开机自启」。"
}

Write-Host ""
Write-Host "完成。启动方式：开始菜单搜索 keyclaim，或直接运行 $target"
