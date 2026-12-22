#Requires -Version 5.1
<#
.SYNOPSIS
    Drive the real GUI through its commands and assert the results (CI regression test).

.DESCRIPTION
    Launches keyclaim-gui.exe, then talks to it exactly like a user click would:
    WM_COMMAND to the main window, WM_SETTEXT into the keys edit, WM_GETTEXT to read
    the log back. Everything asserted here is ASCII text, so the script stays ASCII-only
    (Windows PowerShell 5.1 decodes BOM-less files as ANSI).

    Covered:
      1. "Detect conflicts" (ID 1002) runs the whole pipeline - parse keys, create probe
         window, SendInput, collect results - and ends with the completion line.
      2. Language button (ID 1012) actually re-renders the window (title follows).

    NOT covered (impossible on a hosted runner):
      - the keyboard hook really swallowing a physical key: production code ignores
        LLKHF_INJECTED events by design, and CI can only inject.

.EXAMPLE
    pwsh -File scripts/ui-test.ps1 -Exe target/release/keyclaim-gui.exe
#>
[CmdletBinding()]
param(
    [string]$Exe = "target\release\keyclaim-gui.exe",
    [string]$ClassName = "KeyClaimMain",
    [int]$TimeoutSec = 20
)

$ErrorActionPreference = "Stop"

if (-not (Test-Path $Exe)) { throw "exe not found: $Exe" }
$Exe = (Resolve-Path $Exe).Path

# Always start in English: every string we compare against is ASCII.
$cfgDir = Join-Path $env:APPDATA "KeyClaim"
New-Item -ItemType Directory -Force -Path $cfgDir | Out-Null
$cfgFile = Join-Path $cfgDir "config.ini"
$lines = @()
if (Test-Path $cfgFile) {
    $lines = @(Get-Content $cfgFile | Where-Object { $_ -notmatch '^\s*lang\s*=' })
}
$lines += "lang = en"
Set-Content -Path $cfgFile -Value $lines -Encoding ascii

Add-Type -TypeDefinition @"
using System;
using System.Text;
using System.Runtime.InteropServices;

public static class UiCtl {
    [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    public static extern IntPtr FindWindowW(string cls, string win);

    [DllImport("user32.dll")]
    public static extern IntPtr GetDlgItem(IntPtr hDlg, int id);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    public static extern IntPtr SendMessageW(IntPtr h, uint msg, IntPtr wp, IntPtr lp);

    // 方法名不能和导出名同名（SendMessageW 已被上面的 IntPtr 重载占用），用 EntryPoint 指回
    [DllImport("user32.dll", CharSet = CharSet.Unicode, EntryPoint = "SendMessageW")]
    public static extern IntPtr SendMessageStr(IntPtr h, uint msg, IntPtr wp, string lp);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    public static extern int GetWindowTextW(IntPtr h, StringBuilder sb, int max);

    // 跨进程读控件文本：GetWindowText 只对顶层窗口标题有效，控件必须走 WM_GETTEXT，
    // 由 USER32 负责把指针封送到目标进程。
    [DllImport("user32.dll", CharSet = CharSet.Unicode, EntryPoint = "SendMessageW")]
    public static extern IntPtr SendMessageGetText(IntPtr h, uint msg, IntPtr wp, StringBuilder lp);

    [DllImport("user32.dll")]
    public static extern bool IsWindow(IntPtr h);

    public const uint WM_SETTEXT = 0x000C;
    public const uint WM_GETTEXT = 0x000D;
    public const uint WM_COMMAND = 0x0111;

    public static string Text(IntPtr h) {
        var sb = new StringBuilder(8192);
        SendMessageGetText(h, WM_GETTEXT, new IntPtr(sb.Capacity), sb);
        return sb.ToString();
    }

    public static string Title(IntPtr h) {
        var sb = new StringBuilder(512);
        GetWindowTextW(h, sb, sb.Capacity);
        return sb.ToString();
    }

    public static void SetText(IntPtr h, string s) {
        SendMessageStr(h, WM_SETTEXT, IntPtr.Zero, s);
    }

    // WM_COMMAND with a control id in the low word and BN_CLICKED (0) in the high word.
    public static void Command(IntPtr h, int id) {
        SendMessageW(h, WM_COMMAND, new IntPtr(id), IntPtr.Zero);
    }
}
"@

$failures = New-Object System.Collections.Generic.List[string]
function Check($name, $cond, $detail) {
    if ($cond) {
        Write-Host "  PASS  $name"
    } else {
        Write-Host "  FAIL  $name -- $detail"
        $failures.Add($name)
    }
}

$proc = Start-Process -FilePath $Exe -PassThru
try {
    # ---- wait for the window
    $hwnd = [IntPtr]::Zero
    $deadline = (Get-Date).AddSeconds($TimeoutSec)
    while ((Get-Date) -lt $deadline) {
        Start-Sleep -Milliseconds 400
        if ($proc.HasExited) { throw "gui exited early with code $($proc.ExitCode)" }
        $hwnd = [UiCtl]::FindWindowW($ClassName, [NullString]::Value)
        if ($hwnd -ne [IntPtr]::Zero) { break }
    }
    if ($hwnd -eq [IntPtr]::Zero) { throw "main window not found" }
    Start-Sleep -Milliseconds 1200

    $title = [UiCtl]::Title($hwnd)
    Write-Host "window title: $title"
    Check "starts in English" ($title -like "*hotkey*") $title

    $edit = [UiCtl]::GetDlgItem($hwnd, 1001)
    $log = [UiCtl]::GetDlgItem($hwnd, 1007)
    Check "keys edit present" ($edit -ne [IntPtr]::Zero) "GetDlgItem(1001) = 0"
    Check "log box present" ($log -ne [IntPtr]::Zero) "GetDlgItem(1007) = 0"
    if ($failures.Count -gt 0) { throw "control lookup failed" }

    # ---- 1. detection pipeline
    # Use a combination no IME should own, so the ordinary runner can reach "delivered".
    [UiCtl]::SetText($edit, "ctrl+alt+shift+f12")
    $before = [UiCtl]::Text($log)
    [UiCtl]::Command($hwnd, 1002)

    $deadline = (Get-Date).AddSeconds($TimeoutSec)
    $logText = $before
    while ((Get-Date) -lt $deadline) {
        Start-Sleep -Milliseconds 500
        $logText = [UiCtl]::Text($log)
        if ($logText -like "*Done. Tick*") { break }
    }
    Check "detect produced output" ($logText.Length -gt $before.Length) "log did not grow"
    Check "detect reached the end" ($logText -like "*Done. Tick*") "no completion line"
    Check "detect reported a verdict" (($logText -like "*delivered*") -or ($logText -like "*stolen*")) "no verdict text"

    # ---- 2. language switch re-renders the window
    [UiCtl]::Command($hwnd, 1012)
    Start-Sleep -Milliseconds 700
    $t2 = [UiCtl]::Title($hwnd)
    Write-Host "title after switch: $t2"
    Check "switched away from English" ($t2 -notlike "*hotkey*" -and $t2.Length -gt 10) $t2

    [UiCtl]::Command($hwnd, 1012)
    Start-Sleep -Milliseconds 700
    $t3 = [UiCtl]::Title($hwnd)
    Write-Host "title after switch back: $t3"
    Check "switched back to English" ($t3 -like "*hotkey*") $t3

    # window must stay alive after all that
    Check "window still alive" ([UiCtl]::IsWindow($hwnd)) "IsWindow returned false"
}
finally {
    if ($proc -and -not $proc.HasExited) {
        Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue
    }
}

if ($failures.Count -gt 0) {
    throw "UI smoke test failed: $($failures -join ', ')"
}
Write-Host "UI smoke test passed"
