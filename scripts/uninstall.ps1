<#
.SYNOPSIS
    卸载 keyclaim：停进程、清开机自启、删安装目录。

.EXAMPLE
    .\uninstall.ps1
    .\uninstall.ps1 -KeepConfig

.NOTES
    IM 输入法 / 其他软件被改动过的东西不需要恢复：本工具从不修改输入法配置或注册表热键，
    所有接管都只在其运行时存在，退出即完全恢复原状。
#>
[CmdletBinding()]
param(
    [string]$Dir = (Join-Path $env:LOCALAPPDATA "Programs\KeyClaim"),
    [switch]$KeepConfig
)

$ErrorActionPreference = "Stop"
$AppName = "keyclaim"
$RunKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run"

# 1. 停进程
Get-Process -Name "keyclaim-gui","$AppName" -ErrorAction SilentlyContinue | ForEach-Object {
    Write-Host "停止进程 (PID $($_.Id))"
    $_.CloseMainWindow() | Out-Null
}
Start-Sleep -Milliseconds 600
Get-Process -Name "keyclaim-gui","$AppName" -ErrorAction SilentlyContinue | Stop-Process -Force

# 2. 开机自启
if (Get-ItemProperty -Path $RunKey -Name "KeyClaim" -ErrorAction SilentlyContinue) {
    Remove-ItemProperty -Path $RunKey -Name "KeyClaim"
    Write-Host "已移除开机自启项"
}

# 3. 开始菜单快捷方式
$lnk = Join-Path (Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs") "$AppName.lnk"
if (Test-Path $lnk) { Remove-Item $lnk -Force; Write-Host "已删除快捷方式" }

# 4. 安装目录
if (Test-Path $Dir) { Remove-Item $Dir -Recurse -Force; Write-Host "已删除 $Dir" }

# 5. 配置
$cfgDir = Join-Path $env:APPDATA $AppName
if (-not $KeepConfig -and (Test-Path $cfgDir)) {
    Remove-Item $cfgDir -Recurse -Force
    Write-Host "已删除配置 $cfgDir"
} elseif (Test-Path $cfgDir) {
    Write-Host "保留了配置 $cfgDir"
}

Write-Host "卸载完成。"
