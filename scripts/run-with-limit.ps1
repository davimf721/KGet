# Runs a PowerShell or Python test script with a time limit, for the CI steps that install
# the .msi on Windows. What the script prints goes to the screen and to a file
# at the same time. At the limit it prints what there is to see (processes,
# Windows Installer's state and logs, the files of the test and of the update,
# daemon.pid), ends the script with every program it started, and fails.
#
#   pwsh scripts/run-with-limit.ps1 -Seconds 360 -LogDir <folder> `
#       -Script scripts/test-windows-update.ps1 -Arguments '-OldVersion', '1.9.1', ...
#
# It ends kget, kget-gui and msiexec whoever started them: run it on CI, not on
# a computer you use. It cannot help when the whole machine is gone: then only
# GitHub's limit of the job ends the wait, and no log is left.

param(
    [Parameter(Mandatory)] [int] $Seconds,
    [Parameter(Mandatory)] [string] $LogDir,
    [Parameter(Mandatory)] [string] $Script,
    [string[]] $Arguments = @()
)

$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Force $LogDir | Out-Null
$LogDir = (Resolve-Path $LogDir).Path
$Temp = [System.IO.Path]::GetTempPath()
$Start = Get-Date

# Prints what was added to the files since the last time.
$Shown = @{}
function Show-New([string[]] $files) {
    foreach ($file in $files) {
        $text = [string] (Get-Content -Raw $file -ErrorAction SilentlyContinue)
        $from = [int] $Shown[$file]
        if ($text.Length -gt $from) {
            Write-Host -NoNewline $text.Substring($from)
            $Shown[$file] = $text.Length
        }
    }
}

# One part that fails must not hide the others, nor one file that goes away
# meanwhile the rest of its part: inside a part an error is only skipped.
function Show-Part([string] $title, [scriptblock] $part) {
    $ErrorActionPreference = 'SilentlyContinue'
    Write-Host "-- $title"
    try { & $part | Out-String -Width 400 | ForEach-Object { Write-Host $_.Trim() } }
    catch { Write-Host "could not be read: $_" }
}

function Show-State {
    Show-Part 'Processes, with their age in seconds' {
        $now = Get-Date
        Get-CimInstance Win32_Process -OperationTimeoutSec 30 |
            Where-Object { $_.Name -match '^(kget.*|msiexec|pwsh|powershell|python|winget|git)\.exe$' } |
            Sort-Object CreationDate | ForEach-Object {
                "$($_.ProcessId) (parent $($_.ParentProcessId)), $([int] ($now - $_.CreationDate).TotalSeconds) s: $($_.Name) $($_.CommandLine)"
            }
    }
    Show-Part 'Is Windows Installer installing something?' {
        $mutex = $null
        $busy = [System.Threading.Mutex]::TryOpenExisting('Global\_MSIExecute', [ref] $mutex)
        if ($mutex) { $mutex.Dispose() }
        $busy
    }
    # test-windows-update.ps1 names its folder kget-update-test-*; test-app-update.py, ku*.
    $work = @(Get-ChildItem $Temp -Directory -ErrorAction SilentlyContinue | Where-Object { $_.Name -match '^(kget-|ku)' } | ForEach-Object FullName)
    Show-Part 'Files of the test and of the update' {
        Get-ChildItem $Temp -Force -File | Where-Object { $_.Name -like '.kget-update-*' -or $_.Name -like 'KGet-*.msi' } |
            ForEach-Object { "$($_.Length) $($_.LastWriteTime.ToString('HH:mm:ss')) $($_.FullName)" }
        if ($work) {
            Get-ChildItem $work -Force -File -Recurse -Depth 1 |
                ForEach-Object { "$($_.Length) $($_.LastWriteTime.ToString('HH:mm:ss')) $($_.FullName)" }
        }
        Get-ChildItem (Join-Path $env:ProgramFiles 'KGet') -Force -ErrorAction SilentlyContinue |
            ForEach-Object { "$($_.Length) $($_.LastWriteTime.ToString('HH:mm:ss')) $($_.FullName)" }
    }
    if ($work) {
        Show-Part 'daemon.pid and the lock files of kget' {
            Get-ChildItem $work -Force -File -Recurse -Include 'daemon.pid', '*.lock', '*.kget-lock' -ErrorAction SilentlyContinue |
                ForEach-Object { "$($_.FullName): $(Get-Content -Raw $_ -ErrorAction SilentlyContinue)" }
        }
        Show-Part 'Output of the last programs' {
            Get-ChildItem $work -Force -File | Where-Object { $_.Name -match '^(stdout|stderr)\.txt$|^in-use\.txt' } |
                ForEach-Object { "[$($_.Name)]"; Get-Content $_ -Tail 40 }
        }
    }
    Show-Part 'Last events of Windows Installer and of restarts' {
        Get-WinEvent -FilterHashtable @{ LogName = 'Application'; ProviderName = 'MsiInstaller'; StartTime = $Start } `
            -MaxEvents 8 -ErrorAction SilentlyContinue | ForEach-Object { "$($_.TimeCreated) $($_.Id) $($_.Message)" }
        Get-WinEvent -FilterHashtable @{ LogName = 'System'; Id = 1074, 6008; StartTime = $Start } `
            -MaxEvents 4 -ErrorAction SilentlyContinue | ForEach-Object { "$($_.TimeCreated) $($_.Id) $($_.Message)" }
    }
    Show-Part 'End of the newest Windows Installer log' {
        $log = Get-ChildItem $LogDir, $Temp -File | Where-Object { $_.Name -match '^MSI.*\.LOG$|^msiexec.*\.log$|(install|upgrade|downgrade).*\.log$' } |
            Sort-Object LastWriteTime | Select-Object -Last 1
        if ($log) { $log.FullName; Get-Content $log -Tail 40 }
    }
}

# The msiexec that `kget update` starts has no log of its own: this policy of
# the machine makes Windows Installer write MSI*.LOG in the temporary folder
# ("!" writes each line at once).
$policy = 'HKLM:\Software\Policies\Microsoft\Windows\Installer'
if (-not (Test-Path $policy)) { New-Item $policy -Force | Out-Null }
Set-ItemProperty $policy -Name Logging -Value 'voicewarmup!'

$out = Join-Path $LogDir 'output.txt'
$err = Join-Path $LogDir 'errors.txt'
$env:PYTHONUNBUFFERED = '1' # or the file gets the output only at the end
$program, $first = if ($Script -like '*.py') { 'python', @('-B') } else { 'pwsh', @('-NoProfile', '-NonInteractive', '-File') }
$words = $first + (Resolve-Path $Script).Path + $Arguments |
    ForEach-Object { if ($_ -match '\s') { "`"$_`"" } else { $_ } }
$p = Start-Process $program -ArgumentList $words -NoNewWindow -PassThru -RedirectStandardOutput $out -RedirectStandardError $err
$null = $p.Handle # without it, ExitCode can be empty
$ended = $false
while (-not $ended -and ((Get-Date) - $Start).TotalSeconds -lt $Seconds) {
    $ended = $p.WaitForExit(1000)
    Show-New $out, $err
}
if (-not $ended) {
    Write-Host ''
    Write-Host "::error::$(Split-Path -Leaf $Script) did not end in $Seconds s; what was running follows"
    try { Show-State *>&1 | Tee-Object -FilePath (Join-Path $LogDir 'state.txt') | Out-Host }
    catch { Write-Host "the rest could not be shown: $_" }
    finally {
        # Whatever happened above, nothing is left running.
        try { $p.Kill($true) } catch { Write-Host "the test could not be ended: $_" }
        # Windows Installer's service too: it holds the log.
        Stop-Process -Name kget, kget-gui, msiexec -Force -ErrorAction SilentlyContinue
    }
    Start-Sleep 1
}
Get-ChildItem $Temp -File -Filter 'MSI*.LOG' | Copy-Item -Destination $LogDir -ErrorAction SilentlyContinue
if (-not $ended) { exit 1 }
Write-Host "$(Split-Path -Leaf $Script) ended in $([int] ((Get-Date) - $Start).TotalSeconds) s"
exit $p.ExitCode
