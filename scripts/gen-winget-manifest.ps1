#Requires -Version 5.1
<#
.SYNOPSIS
    Generate winget manifests (v1.6.0 schema) from the templates in packaging/winget.

.DESCRIPTION
    Pure ASCII script: all non-ASCII text lives in the UTF-8 templates, which are read
    with [Text.Encoding]::UTF8 and written back as UTF-8 without BOM.

.EXAMPLE
    .\scripts\gen-winget-manifest.ps1 -Version 0.1.0 -Sha256 (Get-FileHash .\keyclaim-0.1.0-windows-x64.zip -Algorithm SHA256).Hash -Repo huangjj/keyclaim

.EXAMPLE
    # verify locally before submitting a PR
    winget validate --manifest .\manifests
    winget install --manifest .\manifests
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$Version,
    [Parameter(Mandatory = $true)][string]$Sha256,
    [string]$Repo = "OWNER/keyclaim",
    [string]$Identifier = "HuangJunjie.KeyClaim",
    [string]$TemplateDir = (Join-Path $PSScriptRoot "..\packaging\winget"),
    [string]$OutDir = (Join-Path $PSScriptRoot "..\manifests"),
    [string]$ReleaseDate = (Get-Date -Format "yyyy-MM-dd")
)

$ErrorActionPreference = "Stop"

$Version = $Version.Trim() -replace '^v', ''
$Sha256 = $Sha256.Trim().ToUpperInvariant()

if ($Sha256 -notmatch '^[0-9A-F]{64}$') {
    throw "InstallerSha256 must be 64 hex chars, got '$Sha256'"
}
if ($Repo -notmatch '^[^/]+/[^/]+$') {
    throw "-Repo must look like owner/repo, got '$Repo'"
}

$owner = ($Repo -split '/')[0]

$map = [ordered]@{
    '__IDENTIFIER__' = $Identifier
    '__VERSION__'    = $Version
    '__SHA256__'     = $Sha256
    '__REPO__'       = $Repo
    '__OWNER__'      = $owner
    '__DATE__'       = $ReleaseDate
}

$jobs = @(
    @{ Template = 'package.yaml.template';       Output = "$Identifier.yaml" },
    @{ Template = 'installer.yaml.template';     Output = "$Identifier.installer.yaml" },
    @{ Template = 'locale.zh-CN.yaml.template';  Output = "$Identifier.locale.zh-CN.yaml" }
)

if (-not (Test-Path $OutDir)) {
    New-Item -ItemType Directory -Path $OutDir -Force | Out-Null
}

$utf8NoBom = New-Object System.Text.UTF8Encoding($false)

foreach ($job in $jobs) {
    $src = Join-Path $TemplateDir $job.Template
    if (-not (Test-Path $src)) { throw "template not found: $src" }

    $text = [IO.File]::ReadAllText($src, [Text.Encoding]::UTF8)
    foreach ($key in $map.Keys) {
        $text = $text.Replace($key, $map[$key])
    }
    if ($text -match '__[A-Z]+__') {
        throw "unreplaced placeholder left in $($job.Template)"
    }
    # keep manifests LF-only so diffs against winget-pkgs stay clean
    $text = $text -replace "`r`n", "`n"

    $dst = Join-Path $OutDir $job.Output
    [IO.File]::WriteAllText($dst, $text, $utf8NoBom)
    Write-Host "wrote $dst"
}

Write-Host ""
Write-Host "Next steps:"
Write-Host "  1) winget validate --manifest $OutDir"
Write-Host "  2) winget install --manifest $OutDir"
Write-Host "  3) copy $OutDir to manifests/<first-letter>/<$Repo-with-dash>/<version>/ of a winget-pkgs fork"
