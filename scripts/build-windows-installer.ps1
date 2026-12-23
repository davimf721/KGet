# Builds the KGet Windows installer (.msi) from packaging/windows/kget.wxs.
#
#   pwsh scripts/build-windows-installer.ps1 -Kget <kget.exe> -KgetGui <kget-gui.exe> -Out <file.msi>
#
# Runs on Windows with the .NET SDK (GitHub's windows runners have it). It
# installs the WiX Toolset 5 .NET tool if `wix` is missing. WiX is pinned to
# 5.0.2: it is MS-RL licensed, while WiX 6 and later come with the Open Source
# Maintenance Fee EULA. The version comes from Cargo.toml unless -Version is given.
# Used by ci.yml and release.yml; see scripts/test-windows-installer.ps1.

param(
    [Parameter(Mandatory)] [string] $Kget,
    [Parameter(Mandatory)] [string] $KgetGui,
    [Parameter(Mandatory)] [string] $Out,
    [string] $Version
)

$ErrorActionPreference = 'Stop'
$WixVersion = '5.0.2'
$Root = Split-Path -Parent $PSScriptRoot

if (-not $Version) {
    $line = Select-String -Path (Join-Path $Root 'Cargo.toml') -Pattern '^version = "(.*)"' | Select-Object -First 1
    $Version = $line.Matches[0].Groups[1].Value
}
if ($Version -notmatch '^\d+\.\d+\.\d+$') {
    throw "MSI versions must look like X.Y.Z, got '$Version'"
}

if (-not (Get-Command wix -ErrorAction SilentlyContinue)) {
    dotnet tool install --global wix --version $WixVersion
    if ($LASTEXITCODE -ne 0) { throw 'Could not install the WiX .NET tool' }
    $env:PATH = "$env:PATH;$env:USERPROFILE\.dotnet\tools"
}
wix extension add -g "WixToolset.UI.wixext/$WixVersion"
if ($LASTEXITCODE -ne 0) { throw 'Could not add the WiX UI extension' }

# Everything the installer packs goes into one staging folder.
$Stage = Join-Path ([System.IO.Path]::GetTempPath()) "kget-msi-$PID"
New-Item -ItemType Directory -Force -Path $Stage | Out-Null
Copy-Item $Kget (Join-Path $Stage 'kget.exe')
Copy-Item $KgetGui (Join-Path $Stage 'kget-gui.exe')
Copy-Item (Join-Path $Root 'packaging/windows/kget.ico') (Join-Path $Stage 'kget.ico')
Copy-Item (Join-Path $Root 'LICENSE') (Join-Path $Stage 'LICENSE.txt')

# The license page needs RTF: plain text with RTF's special characters escaped.
$license = Get-Content -Raw (Join-Path $Root 'LICENSE')
$escaped = $license.Replace('\', '\\').Replace('{', '\{').Replace('}', '\}')
$escaped = ($escaped -replace "`r?`n", "\par`r`n")
$rtf = "{\rtf1\ansi\deff0{\fonttbl{\f0 Segoe UI;}}\f0\fs18`r`n$escaped}"
$LicenseRtf = Join-Path $Stage 'LICENSE.rtf'
Set-Content -Path $LicenseRtf -Value $rtf -Encoding ascii

$OutDir = Split-Path -Parent $Out
if ($OutDir) { New-Item -ItemType Directory -Force -Path $OutDir | Out-Null }

wix build (Join-Path $Root 'packaging/windows/kget.wxs') `
    -arch x64 `
    -ext "WixToolset.UI.wixext/$WixVersion" `
    -d "Version=$Version" `
    -d "BinDir=$Stage" `
    -d "LicenseRtf=$LicenseRtf" `
    -o $Out
if ($LASTEXITCODE -ne 0) { throw 'wix build failed' }
# The debug symbols file would otherwise end up next to the release assets.
Remove-Item ([System.IO.Path]::ChangeExtension($Out, '.wixpdb')) -ErrorAction SilentlyContinue

Remove-Item -Recurse -Force $Stage
Get-Item $Out | Format-List Name, Length
