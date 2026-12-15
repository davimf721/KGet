# Opens the desktop app on Windows and checks that it really starts: a window
# titled "KGet Downloader" appears and the app stays alive. Then checks that a
# second launch hands over to it (one app per user) and closes it. Also runs
# --version and --doctor.
#
#   pwsh scripts/gui-smoke-test.ps1 -Bin <kget-gui.exe> [-MesaDir <dir>]
#
# GitHub's Windows runners have no GPU and only OpenGL 1.1, which egui cannot
# use. -MesaDir points at an extracted Mesa for Windows (mesa-dist-win, x64
# folder): its software OpenGL is copied next to a temporary copy of the app,
# so the real build and the system stay untouched. Uses a temporary
# KGET_CONFIG_DIR.

param(
    [Parameter(Mandatory)] [string] $Bin,
    [string] $MesaDir
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

# Variable names ignore case in PowerShell: keep $AppExe (the path) and $proc
# (the running app) distinct.
if (-not (Test-Path -LiteralPath $Bin -PathType Leaf)) { throw "kget-gui not found: $Bin" }
$Bin = (Resolve-Path -LiteralPath $Bin).Path
if ($MesaDir) {
    if (-not (Test-Path -LiteralPath $MesaDir -PathType Container)) { throw "Mesa folder not found: $MesaDir" }
    $MesaDir = (Resolve-Path -LiteralPath $MesaDir).Path
}
$Title = 'KGet Downloader'
$WaitWindow = 60
$StayAlive = 5

$Work = Join-Path ([System.IO.Path]::GetTempPath()) "kget-gui-smoke-$PID"
New-Item -ItemType Directory -Force -Path $Work | Out-Null
$env:KGET_CONFIG_DIR = Join-Path $Work 'config'
New-Item -ItemType Directory -Force -Path $env:KGET_CONFIG_DIR | Out-Null

# A copy, so Mesa's opengl32.dll only applies to this test.
$AppExe = Join-Path $Work 'kget-gui.exe'
Copy-Item $Bin $AppExe
if ($MesaDir) {
    foreach ($dll in 'opengl32.dll', 'libgallium_wgl.dll') {
        $src = Join-Path $MesaDir $dll
        if (-not (Test-Path $src)) { throw "$src not found" }
        Copy-Item $src $Work
    }
    $glapi = Join-Path $MesaDir 'libglapi.dll'
    if (Test-Path $glapi) { Copy-Item $glapi $Work }
    # Mesa's WGL would try d3d12 first, which on a runner without a GPU lands
    # on WARP and needs dxil.dll; llvmpipe is plain software rendering.
    $env:GALLIUM_DRIVER = 'llvmpipe'
}

# kget-gui is a GUI-subsystem program: redirecting its output is what makes
# it visible here.
function Run-Captured([string[]] $arguments, [int] $timeoutMs = 30000) {
    $out = Join-Path $Work 'out.txt'
    $err = Join-Path $Work 'err.txt'
    $p = Start-Process $AppExe -ArgumentList $arguments -PassThru -NoNewWindow `
        -RedirectStandardOutput $out -RedirectStandardError $err
    if (-not $p.WaitForExit($timeoutMs)) { $p.Kill(); throw "kget-gui $arguments did not exit within $($timeoutMs / 1000)s" }
    $p.WaitForExit()
    $text = "$(Get-Content -Raw $out)$(Get-Content -Raw $err)"
    return @{ Code = $p.ExitCode; Text = $text.Trim() }
}

# What the running app printed, for error messages.
$GuiOut = Join-Path $Work 'gui-out.txt'
$GuiErr = Join-Path $Work 'gui-err.txt'
function Gui-Log {
    $text = "$(Get-Content -Raw $GuiOut -ErrorAction SilentlyContinue)$(Get-Content -Raw $GuiErr -ErrorAction SilentlyContinue)"
    return "`n--- kget-gui output`n$($text.Trim())"
}

$proc = $null
try {
    foreach ($arg in '--version', '--doctor') {
        Write-Host "== kget-gui $arg"
        $r = Run-Captured @($arg)
        Write-Host $r.Text
        if ($r.Code -ne 0) { throw "kget-gui $arg exited with $($r.Code)" }
    }

    Write-Host '== Start the app'
    $proc = Start-Process $AppExe -PassThru -NoNewWindow `
        -RedirectStandardOutput $GuiOut -RedirectStandardError $GuiErr
    $found = $false
    for ($i = 0; $i -lt $WaitWindow; $i++) {
        Start-Sleep -Seconds 1
        $proc.Refresh()
        if ($proc.HasExited) { throw "kget-gui exited with $($proc.ExitCode) before its window appeared$(Gui-Log)" }
        # An error dialog is titled "KGet", so only the real window matches.
        if ($proc.MainWindowTitle -eq $Title) { $found = $true; break }
    }
    if (-not $found) {
        throw "no window titled '$Title' after ${WaitWindow}s (main window title: '$($proc.MainWindowTitle)')$(Gui-Log)"
    }
    Write-Host "ok: window '$Title' is open"
    Start-Sleep -Seconds $StayAlive
    $proc.Refresh()
    if ($proc.HasExited) { throw "kget-gui exited within ${StayAlive}s of opening its window$(Gui-Log)" }
    Write-Host "ok: still running ${StayAlive}s later"

    Write-Host '== A second launch must hand over to the running app and exit'
    $r = Run-Captured @('https://example.com/smoke-test.iso')
    Write-Host $r.Text
    if ($r.Code -ne 0) { throw "the second launch exited with $($r.Code)" }
    if ($r.Text -notmatch 'already open') { throw 'the second launch did not report the running app' }
    $proc.Refresh()
    if ($proc.HasExited) { throw "the first app exited after the second launch$(Gui-Log)" }
    Write-Host 'ok: second launch handed over to the running app'
    Write-Host 'All desktop app checks passed'
}
finally {
    if ($proc -and -not $proc.HasExited) { Stop-Process -Id $proc.Id -Force }
    Start-Sleep -Seconds 1
    Remove-Item -Recurse -Force $Work -ErrorAction SilentlyContinue
}
