# Installs a KGet .msi silently, checks what it put on the machine, then
# uninstalls it and checks that everything is gone. Needs an elevated shell
# (GitHub's windows runners are), and changes the machine: run it on CI, not
# on a computer you use.
#
#   pwsh scripts/test-windows-installer.ps1 -Msi <file.msi> [-Version X.Y.Z]
#
# Two rounds: everything (the default for a silent install), then without the
# "Add kget to PATH" feature (ADDLOCAL=Main), which must leave PATH alone.

param(
    [Parameter(Mandatory)] [string] $Msi,
    [string] $Version
)

$ErrorActionPreference = 'Stop'
$Root = Split-Path -Parent $PSScriptRoot
if (-not $Version) {
    $line = Select-String -Path (Join-Path $Root 'Cargo.toml') -Pattern '^version = "(.*)"' | Select-Object -First 1
    $Version = $line.Matches[0].Groups[1].Value
}
$Msi = (Resolve-Path $Msi).Path
$InstallDir = Join-Path $env:ProgramFiles 'KGet'
$Shortcut = Join-Path $env:ProgramData 'Microsoft\Windows\Start Menu\Programs\KGet.lnk'
$EnvKey = 'HKLM:\SYSTEM\CurrentControlSet\Control\Session Manager\Environment'
$SchemeKey = 'HKLM:\Software\Classes\kget'
$Failures = 0

function Check([bool] $ok, [string] $what) {
    if ($ok) { Write-Host "ok:     $what" }
    else { Write-Host "FAILED: $what"; $script:Failures++ }
}

function Invoke-Msiexec([string[]] $arguments, [string] $log) {
    $p = Start-Process msiexec.exe -ArgumentList ($arguments + @('/qn', '/norestart', '/l*v', "`"$log`"")) -Wait -PassThru
    if ($p.ExitCode -ne 0 -and $p.ExitCode -ne 3010) {
        Get-Content $log -Tail 60
        throw "msiexec $($arguments -join ' ') exited with $($p.ExitCode)"
    }
}

function MachinePath { (Get-ItemProperty $EnvKey).Path -split ';' | ForEach-Object { $_.TrimEnd('\') } }

# Runs an installed executable with stdout redirected to a file. That also
# works for kget-gui, a GUI-subsystem program that has no console.
function VersionOf([string] $exe) {
    $out = New-TemporaryFile
    $p = Start-Process $exe -ArgumentList '--version' -Wait -PassThru -NoNewWindow -RedirectStandardOutput $out.FullName
    $text = (Get-Content -Raw $out.FullName).Trim()
    Remove-Item $out
    if ($p.ExitCode -ne 0) { return "exit code $($p.ExitCode)" }
    return $text
}

function Test-Installed([bool] $withPath) {
    Check (Test-Path (Join-Path $InstallDir 'kget-gui.exe')) 'kget-gui.exe installed'
    Check (Test-Path (Join-Path $InstallDir 'kget.exe')) 'kget.exe installed'
    Check (Test-Path (Join-Path $InstallDir 'kget.ico')) 'kget.ico installed'
    Check (Test-Path (Join-Path $InstallDir 'LICENSE.txt')) 'LICENSE.txt installed'
    Check (Test-Path $Shortcut) "Start menu shortcut at $Shortcut"

    $gui = VersionOf (Join-Path $InstallDir 'kget-gui.exe')
    Check ($gui -eq "kget-gui $Version") "installed kget-gui --version printed '$gui'"
    $cli = VersionOf (Join-Path $InstallDir 'kget.exe')
    Check ($cli -match " $([regex]::Escape($Version))$") "installed kget --version printed '$cli'"

    $inPath = (MachinePath) -contains $InstallDir
    if ($withPath) { Check $inPath "system PATH contains $InstallDir" }
    else { Check (-not $inPath) "system PATH does not contain $InstallDir (feature not selected)" }

    $cmd = (Get-ItemProperty "$SchemeKey\shell\open\command" -ErrorAction SilentlyContinue).'(default)'
    $expected = "`"$InstallDir\kget-gui.exe`" -- `"%1`""
    Check ($cmd -eq $expected) "kget:// opens with: $cmd"
    $protocol = Get-ItemProperty $SchemeKey -Name 'URL Protocol' -ErrorAction SilentlyContinue
    Check ($null -ne $protocol) 'kget:// key has the URL Protocol value'

    $arp = Get-ChildItem 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall' |
        Get-ItemProperty | Where-Object { $_.DisplayName -eq 'KGet' }
    Check ($null -ne $arp -and $arp.DisplayVersion -eq $Version) "Apps and features lists KGet $Version"
}

function Test-Removed {
    Check (-not (Test-Path $InstallDir)) "$InstallDir removed"
    Check (-not (Test-Path $Shortcut)) 'Start menu shortcut removed'
    Check (-not ((MachinePath) -contains $InstallDir)) 'system PATH entry removed'
    Check (-not (Test-Path $SchemeKey)) 'kget:// registration removed'
    Check (-not (Test-Path 'HKLM:\Software\KGet')) 'HKLM\Software\KGet removed'
}

$Logs = Join-Path ([System.IO.Path]::GetTempPath()) "kget-msi-logs-$PID"
New-Item -ItemType Directory -Force -Path $Logs | Out-Null

Write-Host "== Install with every feature: $Msi"
Invoke-Msiexec @('/i', "`"$Msi`"") (Join-Path $Logs 'install-all.log')
Test-Installed $true
Write-Host '== Uninstall'
Invoke-Msiexec @('/x', "`"$Msi`"") (Join-Path $Logs 'uninstall-all.log')
Test-Removed

Write-Host '== Install without the PATH feature (ADDLOCAL=Main)'
Invoke-Msiexec @('/i', "`"$Msi`"", 'ADDLOCAL=Main') (Join-Path $Logs 'install-main.log')
Test-Installed $false
Write-Host '== Uninstall'
Invoke-Msiexec @('/x', "`"$Msi`"") (Join-Path $Logs 'uninstall-main.log')
Test-Removed

if ($Failures -gt 0) {
    Write-Host "$Failures check(s) failed; msiexec logs are in $Logs"
    exit 1
}
Write-Host 'All installer checks passed'
