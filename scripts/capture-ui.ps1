#Requires -Version 5.1
<#
.SYNOPSIS
    Launch keyclaim-gui.exe and capture its window into a PNG.

.DESCRIPTION
    Used by CI to keep docs/ui.png current. PrintWindow renders the window into an
    offscreen device context, so this works without an interactive desktop session.

    All text in this file is intentionally ASCII: Windows PowerShell 5.1 decodes
    UTF-8 scripts as ANSI and turns non-ASCII comments into parse errors.

.EXAMPLE
    pwsh -File scripts/capture-ui.ps1 -Exe target/release/keyclaim-gui.exe -Out docs/ui.png
#>
[CmdletBinding()]
param(
    [string]$Exe = "target\release\keyclaim-gui.exe",
    [string]$Out = "docs\ui.png",
    [string]$ClassName = "KeyClaimMain",
    [int]$TimeoutSec = 30,
    # UI language to capture: zh | en | auto. Written to config.ini before launch.
    [string]$Lang = "zh",
    # Assert the window title contains this text (regression check for i18n).
    [string]$ExpectTitle = "",
    # Assert the window title does NOT contain this text.
    [string]$RejectTitle = ""
)

$ErrorActionPreference = "Stop"

if (-not (Test-Path $Exe)) { throw "exe not found: $Exe" }
$Exe = (Resolve-Path $Exe).Path

$outDir = Split-Path -Parent $Out
if ($outDir -and -not (Test-Path $outDir)) {
    New-Item -ItemType Directory -Path $outDir -Force | Out-Null
}

Add-Type -AssemblyName System.Drawing

Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;

public static class UiShot {
    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left, Top, Right, Bottom; }

    [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    public static extern IntPtr FindWindowW(string lpClassName, string lpWindowName);

    [DllImport("user32.dll")]
    public static extern bool GetWindowRect(IntPtr hWnd, out RECT lpRect);

    [DllImport("user32.dll")]
    public static extern bool PrintWindow(IntPtr hWnd, IntPtr hdcBlt, uint nFlags);

    [DllImport("user32.dll")]
    public static extern bool SetProcessDPIAware();

    public delegate bool EnumProc(IntPtr hWnd, IntPtr lParam);

    [DllImport("user32.dll")]
    public static extern bool EnumWindows(EnumProc cb, IntPtr lParam);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    public static extern int GetClassNameW(IntPtr hWnd, System.Text.StringBuilder sb, int n);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    public static extern int GetWindowTextW(IntPtr hWnd, System.Text.StringBuilder sb, int n);

    public static string[] ListWindows() {
        var list = new System.Collections.Generic.List<string>();
        EnumWindows(delegate(IntPtr h, IntPtr l) {
            var c = new System.Text.StringBuilder(256);
            GetClassNameW(h, c, c.Capacity);
            var t = new System.Text.StringBuilder(256);
            GetWindowTextW(h, t, t.Capacity);
            list.Add(c.ToString() + " | " + t.ToString());
            return true;
        }, IntPtr.Zero);
        return list.ToArray();
    }
}
"@

$null = [UiShot]::SetProcessDPIAware()

function Test-Blank {
    param([System.Drawing.Bitmap]$Bmp, [int]$W, [int]$H)
    $pixels = @(
        $Bmp.GetPixel(4, 4),
        $Bmp.GetPixel([int]($W / 2), [int]($H / 2)),
        $Bmp.GetPixel($W - 4, $H - 4),
        $Bmp.GetPixel([int]($W / 2), 30)
    )
    $lit = @($pixels | Where-Object { $_.R -gt 8 -or $_.G -gt 8 -or $_.B -gt 8 }).Count
    return ($lit -eq 0)
}

if ($Lang) {
    $cfgDir = Join-Path $env:APPDATA "KeyClaim"
    New-Item -ItemType Directory -Force -Path $cfgDir | Out-Null
    $cfgFile = Join-Path $cfgDir "config.ini"
    $lines = @()
    if (Test-Path $cfgFile) {
        $lines = @(Get-Content $cfgFile | Where-Object { $_ -notmatch '^\s*lang\s*=' })
    }
    $lines += "lang = $Lang"
    Set-Content -Path $cfgFile -Value $lines -Encoding ascii
}

$proc = Start-Process -FilePath $Exe -PassThru
try {
    $hwnd = [IntPtr]::Zero
    $deadline = (Get-Date).AddSeconds($TimeoutSec)
    while ((Get-Date) -lt $deadline) {
        Start-Sleep -Milliseconds 500
        if ($proc.HasExited) {
            throw "gui process exited early with code $($proc.ExitCode)"
        }
        $hwnd = [UiShot]::FindWindowW($ClassName, [NullString]::Value)
        if ($hwnd -ne [IntPtr]::Zero) { break }
    }
    if ($hwnd -eq [IntPtr]::Zero) {
        Write-Host "top-level windows visible to this session:"
        [UiShot]::ListWindows() | Select-Object -First 40 | ForEach-Object { Write-Host "  $_" }
        throw "window class '$ClassName' not found within ${TimeoutSec}s"
    }

    $sb = New-Object System.Text.StringBuilder 512
    $null = [UiShot]::GetWindowTextW($hwnd, $sb, 512)
    $title = $sb.ToString()
    if ($ExpectTitle -and $title -notlike "*$ExpectTitle*") {
        throw "window title '$title' is missing expected text '$ExpectTitle'"
    }
    if ($RejectTitle -and $title -like "*$RejectTitle*") {
        throw "window title '$title' unexpectedly contains '$RejectTitle' (wrong UI language?)"
    }
    Write-Host "window title: $title"

    # give STATIC/EDIT/SysListView32 a moment to paint
    Start-Sleep -Milliseconds 1500

    $r = [UiShot+RECT]::new()
    if (-not [UiShot]::GetWindowRect($hwnd, [ref]$r)) { throw "GetWindowRect failed" }
    $w = $r.Right - $r.Left
    $h = $r.Bottom - $r.Top
    if ($w -lt 200 -or $h -lt 200) { throw "unexpected window size ${w}x${h}" }

    $shot = $null
    foreach ($flag in 2, 0) {
        $bmp = New-Object System.Drawing.Bitmap $w, $h
        $g = [System.Drawing.Graphics]::FromImage($bmp)
        try {
            $hdc = $g.GetHdc()
            try { $null = [UiShot]::PrintWindow($hwnd, $hdc, [uint32]$flag) }
            finally { $g.ReleaseHdc($hdc) }
        }
        finally { $g.Dispose() }

        if (Test-Blank -Bmp $bmp -W $w -H $h) {
            Write-Host "PrintWindow flag=$flag produced a blank image, retrying"
            $bmp.Dispose()
            continue
        }
        $shot = $bmp
        break
    }
    if (-not $shot) { throw "could not capture a non-blank window image" }

    $shot.Save($Out, [System.Drawing.Imaging.ImageFormat]::Png)
    $shot.Dispose()
    Write-Host "wrote $Out (${w}x${h})"
}
finally {
    if ($proc -and -not $proc.HasExited) {
        Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue
    }
}
