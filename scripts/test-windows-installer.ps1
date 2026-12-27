# Installs a KGet .msi silently, checks what it put on the machine, then
# uninstalls it and checks that everything is gone. Needs an elevated shell
# (GitHub's windows runners are), and changes the machine: run it on CI, not
# on a computer you use.
#
#   pwsh scripts/test-windows-installer.ps1 -Msi <file.msi> [-Version X.Y.Z]
#       [-UpgradeMsi <file.msi> -UpgradeVersion X.Y.Z]
#       [-LogDir <folder>] [-MsiexecSeconds N]
#
# Each msiexec writes a log in -LogDir and has -MsiexecSeconds to finish; one
# that hangs is ended and fails the test, so CI can still upload the logs.
#
# Rounds: everything (the default for a silent install); without the "Add kget
# to PATH" feature (ADDLOCAL=Main), which must leave PATH alone; and, with
# -UpgradeMsi (the same files built with a higher -Version), an upgrade over
# -Msi followed by a downgrade attempt that must be refused.

param(
    [Parameter(Mandatory)] [string] $Msi,
    [string] $Version,
    [string] $UpgradeMsi,
    [string] $UpgradeVersion,
    [string] $LogDir,
    [int] $MsiexecSeconds = 300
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

function Start-Msiexec([string[]] $arguments, [string] $log) {
    # "!" writes each line at once: the log of a hung msiexec has its last lines.
    $p = Start-Process msiexec.exe -ArgumentList ($arguments + @('/qn', '/norestart', '/l*v!', "`"$log`"")) -PassThru
    $null = $p.Handle # without it, ExitCode can be empty
    if (-not $p.WaitForExit($MsiexecSeconds * 1000)) {
        Get-CimInstance Win32_Process | Where-Object { $_.Name -match '^(msiexec|kget|kget-gui)\.exe$' } |
            Format-List ProcessId, ParentProcessId, CreationDate, CommandLine | Out-Host
        # Also the Windows Installer service, which does the work and holds the log.
        Stop-Process -Name msiexec -Force -ErrorAction SilentlyContinue
        if (Test-Path $log) { Get-Content $log -Tail 60 | Out-Host }
        throw "msiexec $($arguments -join ' ') did not finish in $MsiexecSeconds s"
    }
    return $p.ExitCode
}

function Invoke-Msiexec([string[]] $arguments, [string] $log) {
    $code = Start-Msiexec $arguments $log
    if ($code -ne 0 -and $code -ne 3010) {
        Get-Content $log -Tail 60
        throw "msiexec $($arguments -join ' ') exited with $code"
    }
}

function KGetEntries {
    @(Get-ChildItem 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall' |
        Get-ItemProperty | Where-Object { $_.DisplayName -eq 'KGet' })
}

function MachinePath { (Get-ItemProperty $EnvKey).Path -split ';' | ForEach-Object { $_.TrimEnd('\') } }

# Runs an installed executable with stdout redirected to a file. That also
# works for kget-gui, a GUI-subsystem program that has no console.
function VersionOf([string] $exe) {
    $out = New-TemporaryFile
    $p = Start-Process $exe -ArgumentList '--version' -PassThru -NoNewWindow -RedirectStandardOutput $out.FullName
    $null = $p.Handle
    if (-not $p.WaitForExit(120000)) { $p.Kill(); return 'nothing in 120 s' }
    $p.WaitForExit() # the output is complete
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

    $arp = KGetEntries
    Check ($arp.Count -eq 1 -and $arp[0].DisplayVersion -eq $Version) "Apps and features lists KGet $Version once"
}

function Test-Removed {
    Check (-not (Test-Path $InstallDir)) "$InstallDir removed"
    Check (-not (Test-Path $Shortcut)) 'Start menu shortcut removed'
    Check (-not ((MachinePath) -contains $InstallDir)) 'system PATH entry removed'
    Check (-not (Test-Path $SchemeKey)) 'kget:// registration removed'
    Check (-not (Test-Path 'HKLM:\Software\KGet')) 'HKLM\Software\KGet removed'
}

$Logs = if ($LogDir) { $LogDir } else { Join-Path ([System.IO.Path]::GetTempPath()) "kget-msi-logs-$PID" }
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

if ($UpgradeMsi) {
    if (-not $UpgradeVersion) { throw '-UpgradeMsi needs -UpgradeVersion' }
    $UpgradeMsi = (Resolve-Path $UpgradeMsi).Path
    Write-Host "== Upgrade: $Version, then $UpgradeVersion over it"
    Invoke-Msiexec @('/i', "`"$Msi`"") (Join-Path $Logs 'upgrade-old.log')
    Invoke-Msiexec @('/i', "`"$UpgradeMsi`"") (Join-Path $Logs 'upgrade-new.log')
    $arp = KGetEntries
    Check ($arp.Count -eq 1) "one Apps and features entry after the upgrade (found $($arp.Count))"
    Check ($arp.Count -ge 1 -and $arp[0].DisplayVersion -eq $UpgradeVersion) "the entry is version $UpgradeVersion"
    $count = @((MachinePath) | Where-Object { $_ -eq $InstallDir }).Count
    Check ($count -eq 1) "system PATH has $InstallDir once (found $count)"
    $cmd = (Get-ItemProperty "$SchemeKey\shell\open\command" -ErrorAction SilentlyContinue).'(default)'
    Check ($cmd -eq "`"$InstallDir\kget-gui.exe`" -- `"%1`"") "kget:// still opens with: $cmd"
    Check (Test-Path (Join-Path $InstallDir 'kget-gui.exe')) 'kget-gui.exe still installed'
    Check (Test-Path $Shortcut) 'Start menu shortcut still there'

    Write-Host "== Downgrade to $Version must be refused"
    $code = Start-Msiexec @('/i', "`"$Msi`"") (Join-Path $Logs 'downgrade.log')
    Check ($code -ne 0 -and $code -ne 3010) "downgrade refused (msiexec exit code $code)"
    $arp = KGetEntries
    Check ($arp.Count -eq 1 -and $arp[0].DisplayVersion -eq $UpgradeVersion) "KGet $UpgradeVersion still installed"

    Write-Host '== Uninstall'
    Invoke-Msiexec @('/x', "`"$UpgradeMsi`"") (Join-Path $Logs 'upgrade-uninstall.log')
    Test-Removed
}

if ($Failures -gt 0) {
    Write-Host "$Failures check(s) failed; msiexec logs are in $Logs"
    exit 1
}
Write-Host 'All installer checks passed'
