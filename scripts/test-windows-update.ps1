# Runs a real `kget update` on Windows: installs an older KGet, updates it to
# the latest GitHub release and checks the version that ends up installed.
# It installs and removes KGet and Scoop on the machine and needs an elevated
# shell (GitHub's windows runners have one): run it on CI, not on a computer
# you use.
#
#   pwsh scripts/test-windows-update.ps1 -OldVersion 1.9.1 `
#       -Kget <kget.exe of this checkout, built as 1.9.1> -Msi <.msi with it>
#
# Every round runs twice: with the published -OldVersion, which is what people
# have installed, and with the code of this checkout built as -OldVersion, so
# a change that breaks `kget update` fails before it is released.
#
# Rounds: a standalone kget.exe with kget-gui.exe next to it, the .msi, the
# .msi with another kget open (only this checkout), and Scoop. Not covered:
# cargo install (it compiles KGet from crates.io) and winget, which is hidden
# from the .msi rounds: a package there can be behind the GitHub release, so
# the version to expect would not be known. One of them has a fake winget that
# never answers.
#
# GITHUB_TOKEN, if set, is used only to read the latest release. Each msiexec of
# the test writes a log in -LogDir; CI runs this with run-with-limit.ps1.

param(
    [Parameter(Mandatory)] [string] $OldVersion,
    [Parameter(Mandatory)] [string] $Kget,
    [Parameter(Mandatory)] [string] $Msi,
    [string] $LogDir
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$Repo = 'davimf721/KGet'
$BucketUrl = 'https://github.com/davimf721/scoop-kget'
$Kget = (Resolve-Path $Kget).Path
$Msi = (Resolve-Path $Msi).Path
$InstallDir = Join-Path $env:ProgramFiles 'KGet'
$Work = Join-Path ([System.IO.Path]::GetTempPath()) "kget-update-test-$PID"
$Failures = 0

function Check([bool] $ok, [string] $what) {
    if ($ok) { Write-Host "ok:     $what" }
    else { Write-Host "FAILED: $what"; $script:Failures++ }
}

# Runs a program and returns its exit code and output. It waits for that
# program only: what `kget update` leaves running in another window is part of
# the test. stdin is an empty file, so there is no terminal to ask. With -Live
# the output is also shown while the program runs, line by line.
function Invoke-Program([string] $exe, [string[]] $arguments, [int] $seconds = 300, [switch] $Live) {
    $out = Join-Path $Work 'stdout.txt'
    $err = Join-Path $Work 'stderr.txt'
    $p = Start-Process $exe -ArgumentList $arguments -PassThru -NoNewWindow `
        -RedirectStandardInput (Join-Path $Work 'empty.txt') `
        -RedirectStandardOutput $out -RedirectStandardError $err
    $null = $p.Handle # without it, ExitCode is empty after the process ends
    $end = (Get-Date).AddSeconds($seconds)
    $shown = @{ $out = 0; $err = 0 }
    do {
        $ended = $p.WaitForExit(200)
        if ($Live) {
            foreach ($file in $out, $err) {
                $lines = @(Get-Content $file)
                # The last line may not be complete yet.
                $until = if ($ended) { $lines.Count } else { $lines.Count - 1 }
                for (; $shown[$file] -lt $until; $shown[$file]++) { Write-Host "    | $($lines[$shown[$file]])" }
            }
        }
    } until ($ended -or (Get-Date) -ge $end)
    if (-not $ended) {
        $p.Kill()
        throw "$exe $($arguments -join ' ') did not end in $seconds s"
    }
    $text = "$(Get-Content -Raw $out)$(Get-Content -Raw $err)".Trim()
    return [pscustomobject]@{ Code = $p.ExitCode; Text = $text }
}

function VersionOf([string] $exe) {
    if (-not (Test-Path $exe)) { return 'missing' }
    $r = Invoke-Program $exe @('--version') 60
    if ($r.Code -ne 0) { return "exit code $($r.Code)" }
    return ($r.Text -split '\s+')[-1]
}

function Invoke-Update([string] $exe, [string[]] $extra = @()) {
    return Invoke-Program $exe (@('update') + $extra) -Live
}

function Wait-Until([scriptblock] $done, [int] $seconds) {
    $end = (Get-Date).AddSeconds($seconds)
    while ((Get-Date) -lt $end) {
        if (& $done) { return $true }
        Start-Sleep -Seconds 2
    }
    return $false
}

function KGetEntries {
    @(Get-ChildItem 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall' |
        Get-ItemProperty | Where-Object { $_.DisplayName -eq 'KGet' })
}

# Windows Installer holds this mutex while it installs something.
function Test-MsiBusy {
    $mutex = $null
    if ([System.Threading.Mutex]::TryOpenExisting('Global\_MSIExecute', [ref] $mutex)) {
        $mutex.Dispose()
        return $true
    }
    return $false
}

function Invoke-Msiexec([string[]] $arguments) {
    $script:MsiexecRuns++
    $log = Join-Path $LogDir "msiexec-$MsiexecRuns.log"
    # "!" writes each line at once: the log of a hung msiexec has its last lines.
    $p = Start-Process msiexec.exe -PassThru `
        -ArgumentList ($arguments + @('/qn', '/norestart', '/l*v!', "`"$log`""))
    $null = $p.Handle
    if (-not $p.WaitForExit(180000)) {
        Get-Content $log -Tail 60
        throw "msiexec $($arguments -join ' ') did not finish in 180 s"
    }
    if ($p.ExitCode -notin 0, 3010) {
        Get-Content $log -Tail 60
        throw "msiexec $($arguments -join ' ') exited with $($p.ExitCode)"
    }
}

function Get-ReleaseFile([string] $name) {
    $file = Join-Path $Work $name
    Invoke-WebRequest "https://github.com/$Repo/releases/download/v$OldVersion/$name" -OutFile $file `
        -MaximumRetryCount 3 -RetryIntervalSec 5
    $line = $Sums | Where-Object { $_ -match "^[0-9a-f]{64}\s+\*?$([regex]::Escape($name))$" }
    $hash = (Get-FileHash $file -Algorithm SHA256).Hash
    if (-not $line -or $hash -ne ($line -split '\s+')[0]) { throw "$name does not match SHA256SUMS" }
    return $file
}

# After an update, the installed copy must know how it was installed and that
# there is nothing newer.
function Test-UpToDate([string] $exe, [string] $installedWith) {
    $r = Invoke-Update $exe
    Check ($r.Code -eq 0 -and $r.Text.Contains("KGet $Latest is up to date")) 'a second kget update has nothing to do'
    Check ($r.Text.Contains("Installed with: $installedWith")) "still installed with $installedWith"
}

function Test-Standalone([string] $name, [string] $exe, [bool] $asks) {
    Write-Host "== Standalone, $name"
    $dir = Join-Path $Work "standalone-$name"
    New-Item -ItemType Directory $dir | Out-Null
    $cli = Join-Path $dir 'kget.exe'
    $gui = Join-Path $dir 'kget-gui.exe'
    Copy-Item $exe $cli
    Copy-Item $OldGui $gui
    Check ((VersionOf $cli) -eq $OldVersion) "starts at $OldVersion"
    $yes = @()
    if ($asks) {
        $before = (Get-FileHash $cli).Hash
        $r = Invoke-Update $cli
        Check ($r.Code -ne 0 -and $r.Text.Contains('--yes')) 'without a terminal it asks for --yes'
        Check ((Get-FileHash $cli).Hash -eq $before) 'and changes nothing'
        $yes = @('--yes')
    }
    $r = Invoke-Update $cli $yes
    Check ($r.Code -eq 0) "kget update exit code $($r.Code)"
    $version = VersionOf $cli
    Check ($version -eq $Latest) "kget is now $version (expected $Latest)"
    $version = VersionOf $gui
    Check ($version -eq $Latest) "kget-gui is now $version (expected $Latest)"
    Test-UpToDate $cli 'a standalone binary'
    $left = @(Get-ChildItem $dir -Force | Where-Object { $_.Name -notin 'kget.exe', 'kget-gui.exe' })
    Check ($left.Count -eq 0) "no old or temporary file left ($($left.Name -join ', '))"
}

# A winget.exe that never answers, whatever it is asked. Windows PowerShell
# builds it: PowerShell 7 cannot make programs.
function New-HungWinget {
    $dir = Join-Path $Work 'hung-winget'
    New-Item -ItemType Directory $dir | Out-Null
    $code = 'public class P { public static void Main() { System.Threading.Thread.Sleep(600000); } }'
    powershell -NoProfile -Command "Add-Type -OutputType ConsoleApplication -OutputAssembly '$dir\winget.exe' -TypeDefinition '$code'"
    if (-not (Test-Path "$dir\winget.exe")) { throw 'the winget that hangs was not built' }
    return $dir
}

# -HungWinget: with a winget that never answers, instead of none.
function Test-Msi([string] $name, [string] $file, [switch] $HungWinget) {
    Write-Host "== Windows installer, $name"
    Invoke-Msiexec @('/i', "`"$file`"")
    $cli = Join-Path $InstallDir 'kget.exe'
    Check ((VersionOf $cli) -eq $OldVersion) "starts at $OldVersion"
    $path = $env:PATH
    $env:PATH = ($path -split ';' | Where-Object { $_ -and -not (Test-Path (Join-Path $_ 'winget.exe')) }) -join ';'
    if ($HungWinget) { $env:PATH = "$(New-HungWinget);$env:PATH" }
    try { $r = Invoke-Update $cli } finally { $env:PATH = $path }
    Check ($r.Code -eq 0) "kget update exit code $($r.Code)"
    Check ($r.Text.Contains('Starting the installer: msiexec')) 'it started the installer'
    Check (-not $r.Text.Contains('daemon')) 'without a daemon or the extension, it says nothing of a daemon'
    if ($HungWinget) {
        Check ($r.Text -match 'winget did not finish in \d+ s and was stopped; using the installer') 'it gave up on a winget that hangs'
        Check (-not (Get-Process winget -ErrorAction SilentlyContinue)) 'and ended it'
        Check ($r.Text -match 'msiexec /i .* /passive /norestart') 'the installer may not restart Windows'
    }
    # Nothing in Program Files is touched until the installer is done: running
    # kget.exe to ask its version would get in its way.
    $done = Wait-Until {
        $e = KGetEntries
        $e.Count -eq 1 -and $e[0].DisplayVersion -eq $Latest -and -not (Test-MsiBusy)
    } 240
    Check $done "Windows lists KGet $Latest, once"
    if (-not $done) {
        KGetEntries | Format-List DisplayName, DisplayVersion | Out-Host
        Get-Process msiexec -ErrorAction SilentlyContinue | Format-Table Id, StartTime, MainWindowTitle | Out-Host
        Get-WinEvent -ProviderName MsiInstaller -MaxEvents 10 -ErrorAction SilentlyContinue |
            Format-List TimeCreated, Message | Out-Host
    }
    $version = VersionOf $cli
    Check ($version -eq $Latest) "kget is now $version (expected $Latest)"
    $version = VersionOf (Join-Path $InstallDir 'kget-gui.exe')
    Check ($version -eq $Latest) "kget-gui is now $version (expected $Latest)"
    if ($done) { Test-UpToDate $cli 'the Windows installer' }
    foreach ($entry in KGetEntries) { Invoke-Msiexec @('/x', $entry.PSChildName) }
    Check (-not (Test-Path $InstallDir)) 'uninstalled'
}

# Another kget of the .msi installation is open: Windows Installer would close
# it, and with it interrupt every program of its terminal (a Ctrl+C). So
# `kget update` refuses, says what to close, and works once it is closed.
# All of it in one terminal, with a console of its own: the second kget, a
# program that writes down the Ctrl+C it gets, and a kget copied by hand,
# which is not in the way. The kget of a browser extension, in a console of its
# own as browsers start it, is not in the way either.
function Test-InUse([string] $file) {
    Write-Host '== Windows installer, another kget open'
    Set-Content (Join-Path $Work 'listener.py') @"
import signal, sys, time
def got(n, _):
    with open(sys.argv[1], "a") as f:
        f.write(signal.Signals(n).name + "\n")
signal.signal(signal.SIGINT, got)
signal.signal(signal.SIGBREAK, got)
open(sys.argv[1] + ".ready", "w").close()
end = time.time() + 600
while time.time() < end:
    time.sleep(0.05)
"@
    Set-Content (Join-Path $Work 'terminal.ps1') @'
param([string] $Out, [string] $Kget, [string] $Elsewhere)
$second = Start-Process $Kget -NoNewWindow -PassThru -ArgumentList 'mcp'
$other = Start-Process $Elsewhere -NoNewWindow -PassThru -ArgumentList 'mcp'
Start-Process python -NoNewWindow -ArgumentList (Join-Path $PSScriptRoot 'listener.py'), $Out
while (-not (Test-Path "$Out.ready")) { Start-Sleep -Milliseconds 100 }
Start-Sleep 2
& $Kget update *> "$Out.refused"
$code = $LASTEXITCODE
& $Kget update --jsonl > "$Out.jsonl" 2> "$Out.jsonl-errors"
Set-Content "$Out.first" "$($second.Id) $($other.Id) $code $LASTEXITCODE"
while (-not (Test-Path "$Out.go")) { Start-Sleep -Milliseconds 200 }
& $Kget update *> "$Out.update"
Set-Content "$Out.last" $LASTEXITCODE
Start-Sleep 600
'@
    Invoke-Msiexec @('/i', "`"$file`"")
    $cli = Join-Path $InstallDir 'kget.exe'
    $elsewhere = Join-Path $Work 'elsewhere'
    New-Item -ItemType Directory $elsewhere | Out-Null
    $elsewhere = (Copy-Item $cli $elsewhere -PassThru).FullName
    $out = Join-Path $Work 'in-use.txt'
    $path = $env:PATH
    $env:PATH = ($path -split ';' | Where-Object { $_ -and -not (Test-Path (Join-Path $_ 'winget.exe')) }) -join ';'
    $alive = { param($id) [bool] (Get-Process -Id $id -ErrorAction SilentlyContinue) }
    $interrupted = { if (Test-Path $out) { (Get-Content $out) -join ', ' } else { 'nothing' } }
    $shell = $null
    try {
        $browser = Start-Process $cli -WindowStyle Hidden -PassThru -ArgumentList 'native-host', 'manifest.json', 'kget@davimf721.github.io'
        $shell = Start-Process pwsh -WindowStyle Hidden -PassThru -ArgumentList '-NoProfile', '-File',
            (Join-Path $Work 'terminal.ps1'), '-Out', $out, '-Kget', "`"$cli`"", '-Elsewhere', $elsewhere
        if (-not (Wait-Until { Test-Path "$out.first" } 120)) {
            throw 'kget update did not answer in the terminal'
        }
        Start-Sleep 1
        $second, $other, $code, $jsonCode = -split (Get-Content -Raw "$out.first")
        $text = (Get-Content -Raw "$out.refused").Trim()
        Write-Host ($text -replace '(?m)^', '    | ')
        Check ($code -eq '1') "kget update refuses: exit code $code"
        Check ($text.Contains("kget.exe (PID $second)")) "it names the other kget, PID $second"
        Check (-not $text.Contains("PID $other)")) 'and not the one copied by hand'
        Check ((& $alive $browser.Id) -and -not $text.Contains("PID $($browser.Id))")) 'nor the one of the browser, which is running'
        Check (-not $text.Contains('Downloading') -and -not $text.Contains('Starting the installer')) 'nothing was downloaded or started'
        $last = Get-Content "$out.jsonl" | Select-Object -Last 1
        Write-Host "    | $last"
        $event = $last | ConvertFrom-Json
        Check ($jsonCode -eq '1' -and $event.event -eq 'error' -and $event.code -eq 'update_in_use') `
            "with --jsonl: exit code $jsonCode, $($event.event) $($event.code)"
        Check (& $alive $second) 'the other kget is still running'
        Check ((& $interrupted) -eq 'nothing') "the other program of the terminal got $(& $interrupted)"
        $entry = KGetEntries
        Check ($entry.Count -eq 1 -and $entry[0].DisplayVersion -eq $OldVersion) "Windows still lists KGet $OldVersion"
        Stop-Process -Id $second -Force

        # The daemon is another kget too.
        $daemon = Start-Process $cli -ArgumentList 'daemon' -WindowStyle Hidden -PassThru
        $null = $daemon.WaitForExit(60000)
        $r = Invoke-Update $cli
        Check ($r.Code -eq 1 -and $r.Text.Contains('is the daemon: stop it with kget daemon stop')) 'with the daemon running, it says how to stop it'
        Check ($r.Text.Contains('close the browser first')) 'and that the browser may start it again'
        $r = Invoke-Program $cli @('daemon', 'stop') 60
        Check ($r.Code -eq 0) "kget daemon stop: $($r.Text)"

        Check (& $alive $browser.Id) 'the kget of the browser is still running'
        New-Item -ItemType File "$out.go" | Out-Null
        $done = Wait-Until {
            $e = KGetEntries
            $e.Count -eq 1 -and $e[0].DisplayVersion -eq $Latest -and -not (Test-MsiBusy)
        } 240
        $said = if (Test-Path "$out.update") { (Get-Content -Raw "$out.update").Trim() } else { '' }
        Write-Host ($said -replace '(?m)^', '    | ')
        Check ($said.Contains('may start the old daemon again') -and $said.Contains('kget daemon stop')) `
            'with the extension in use, it says that the old daemon may come back, and what to do'
        Check $done "with only the kget of the browser open, Windows lists KGet $Latest, once"
        $version = VersionOf $cli
        Check ($version -eq $Latest) "kget is now $version (expected $Latest)"
        Check ((& $interrupted) -eq 'nothing') "the other program of the terminal got $(& $interrupted)"
        Check (& $alive $other) 'the kget copied by hand is still running'
    }
    finally {
        $env:PATH = $path
        Get-CimInstance Win32_Process -Filter "Name = 'python.exe'" | Where-Object { $_.CommandLine -like '*listener.py*' } |
            ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
        if ($shell) { Stop-Process -Id $shell.Id -Force -ErrorAction SilentlyContinue }
        Get-Process kget -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
        Start-Sleep 1
        foreach ($entry in KGetEntries) { Invoke-Msiexec @('/x', $entry.PSChildName) }
    }
}

function Invoke-Scoop([string[]] $arguments) {
    & (Join-Path $ScoopDir 'shims\scoop.ps1') @arguments 2>&1 | ForEach-Object { Write-Host "    | $_" }
}

function BucketVersion([string] $commit) {
    $json = git -C $Bucket show "${commit}:bucket/kget.json"
    if ($LASTEXITCODE -ne 0) { return '' }
    return ($json | Out-String | ConvertFrom-Json).version
}

function Install-Scoop {
    Write-Host '== Installing Scoop'
    $installer = Join-Path $Work 'install-scoop.ps1'
    Invoke-WebRequest https://get.scoop.sh -OutFile $installer -MaximumRetryCount 3 -RetryIntervalSec 5
    & $installer -RunAsAdmin -ScoopDir $ScoopDir | Out-Host
    Invoke-Scoop @('bucket', 'add', 'kget', $BucketUrl)
    if (-not (Test-Path (Join-Path $Bucket 'bucket\kget.json'))) { throw 'the kget bucket was not added' }
}

function Test-Scoop([string] $name, [string] $exe, [bool] $fromPowerShell7) {
    Write-Host "== Scoop, $name"
    $tip = git -C $Bucket rev-parse '@{upstream}'
    $expected = BucketVersion $tip
    if ([version] $expected -lt [version] $Latest -and $Released -gt (Get-Date).ToUniversalTime().AddDays(-1)) {
        # The bucket gets a new version some time after the release.
        Write-Host "::warning::the bucket still has $expected; $Latest came out less than a day ago"
        if ($expected -eq $OldVersion) { return } # nothing to update to
    }
    else { Check ($expected -eq $Latest) "the bucket has $expected (latest release: $Latest)" }
    $old = git -C $Bucket log --format=%H $tip | Where-Object { (BucketVersion $_) -eq $OldVersion } | Select-Object -First 1
    if (-not $old) { throw "no commit of the bucket has $OldVersion" }
    # Scoop syncs its buckets when the last sync is more than 3 hours old. Keep
    # it from doing so now, and let it do so for the update, like a machine
    # that installed KGet some time ago.
    git -C $Bucket reset --quiet --hard $old
    Invoke-Scoop @('config', 'last_update', (Get-Date -Format o))
    Invoke-Scoop @('install', 'kget/kget')
    $app = Join-Path $ScoopDir 'apps\kget'
    $cli = Join-Path $app 'current\kget.exe'
    Copy-Item $exe $cli -Force
    Check ((VersionOf $cli) -eq $OldVersion) "starts at $OldVersion"
    Invoke-Scoop @('config', 'last_update', (Get-Date).AddDays(-7).ToString('o'))
    # Up to 1.9.2 the window inherited the PSModulePath of PowerShell 7, and
    # Scoop could not check the hash of the new version: those start as from
    # another terminal, without it. This script runs in PowerShell 7.
    $modules = $env:PSModulePath
    if ($fromPowerShell7) { Check ($modules -like '*\powershell\7\Modules*') 'kget update starts from PowerShell 7' }
    else { Remove-Item Env:PSModulePath }
    try { $r = Invoke-Update (Join-Path $ScoopDir 'shims\kget.exe') } finally { $env:PSModulePath = $modules }
    Check ($r.Code -eq 0 -and $r.Text.Contains('Installed with: Scoop')) "kget update exit code $($r.Code)"
    # Scoop writes this file last; older versions of it called it install.json.
    $done = Wait-Until {
        (Test-Path (Join-Path $app "$expected\*install.json")) -and
            (Get-Item (Join-Path $app 'current')).Target -like "*$expected"
    } 240
    Check $done "Scoop's current version is $expected"
    # The window stays open with "Press Enter to close". Close the one this
    # round opened, after giving Scoop time to finish the shortcuts.
    Start-Sleep -Seconds 5
    $windows = @(Get-CimInstance Win32_Process -Filter "Name = 'powershell.exe'" |
        Where-Object { $_.CommandLine -like '*scoop update kget*' })
    Check ($windows.Count -le 1) "at most one update window ($($windows.Count))"
    $windows | ForEach-Object { Stop-Process -Id $_.ProcessId -Force }
    $version = VersionOf $cli
    Check ($version -eq $expected) "kget is now $version (expected $expected)"
    $version = VersionOf (Join-Path $app 'current\kget-gui.exe')
    Check ($version -eq $expected) "kget-gui is now $version (expected $expected)"
    if ($expected -eq $Latest) { Test-UpToDate (Join-Path $ScoopDir 'shims\kget.exe') 'Scoop' }
    Invoke-Scoop @('uninstall', 'kget')
}

if (Test-Path $InstallDir) { throw "KGet is already installed in $InstallDir" }
New-Item -ItemType Directory $Work | Out-Null
New-Item -ItemType File (Join-Path $Work 'empty.txt') | Out-Null
if (-not $LogDir) { $LogDir = $Work }
New-Item -ItemType Directory -Force $LogDir | Out-Null
$MsiexecRuns = 0
$ScoopDir = Join-Path $Work 'scoop'
$Bucket = Join-Path $ScoopDir 'buckets\kget'

# A real update: none of the variables the test suite uses to prevent one.
foreach ($name in 'KGET_TEST', 'KGET_UPDATE_EXE', 'KGET_UPDATE_URL') {
    Remove-Item "Env:$name" -ErrorAction SilentlyContinue
}
$env:KGET_CONFIG_DIR = Join-Path $Work 'config'

$headers = @{ Accept = 'application/vnd.github+json' }
if ($env:GITHUB_TOKEN) { $headers.Authorization = "Bearer $env:GITHUB_TOKEN" }
$answer = Join-Path $Work 'api'
New-Item -ItemType Directory $answer | Out-Null
Invoke-WebRequest "https://api.github.com/repos/$Repo/releases/latest" -Headers $headers `
    -OutFile (Join-Path $answer 'latest.json') -MaximumRetryCount 3 -RetryIntervalSec 5
Remove-Item Env:GITHUB_TOKEN -ErrorAction SilentlyContinue
$release = Get-Content -Raw (Join-Path $answer 'latest.json') | ConvertFrom-Json
$Latest = $release.tag_name.TrimStart('v')
$Released = ([datetime] $release.published_at).ToUniversalTime()
if ([version] $Latest -le [version] $OldVersion) { throw "the latest release, $Latest, is not newer than $OldVersion" }
Write-Host "Updating $OldVersion to $Latest"

$Sums = (Invoke-WebRequest "https://github.com/$Repo/releases/download/v$OldVersion/SHA256SUMS-$OldVersion.txt" `
        -MaximumRetryCount 3 -RetryIntervalSec 5).Content
if ($Sums -is [byte[]]) { $Sums = [System.Text.Encoding]::UTF8.GetString($Sums) }
$Sums = $Sums -split "`r?`n"
$OldCli = Get-ReleaseFile "kget-$OldVersion-windows-x64.exe"
$OldGui = Get-ReleaseFile "kget-$OldVersion-windows-x64-gui.exe"
$OldMsi = Get-ReleaseFile "KGet-$OldVersion-windows-x64.msi"

# The runners share addresses, and GitHub allows few anonymous API requests
# from each one. Ask it once the way users do; the rounds read the same answer
# from this machine. The files always come from the GitHub release.
$r = Invoke-Program $Kget @('--check-update') 60
if ($r.Text.Contains('rate limit')) { Write-Host "::warning::GitHub's API limit was reached; the direct check was skipped" }
else { Check ($r.Code -eq 0 -and $r.Text.Contains("KGet $Latest is available")) "asking GitHub directly: $($r.Text)" }

$port = 8765
$server = Start-Process python -PassThru -NoNewWindow `
    -ArgumentList '-m', 'http.server', $port, '--bind', '127.0.0.1', '--directory', "`"$answer`"" `
    -RedirectStandardOutput (Join-Path $Work 'server.txt') -RedirectStandardError (Join-Path $Work 'server-err.txt')
try {
    $env:KGET_UPDATE_URL = "http://127.0.0.1:$port/latest.json"
    $up = Wait-Until { try { $null = Invoke-WebRequest $env:KGET_UPDATE_URL -TimeoutSec 2; $true } catch { $false } } 30
    if (-not $up) { throw 'the local server did not start' }

    # kget update asks before replacing a standalone binary since 1.9.2.
    Test-Standalone "published $OldVersion" $OldCli ([version] $OldVersion -ge [version] '1.9.2')
    Test-Standalone 'this checkout' $Kget $true
    Test-Msi "published $OldVersion" $OldMsi
    Test-Msi 'this checkout' $Msi -HungWinget
    Test-InUse $Msi
    Install-Scoop
    Test-Scoop "published $OldVersion" $OldCli ([version] $OldVersion -gt [version] '1.9.2')
    Test-Scoop 'this checkout' $Kget $true
}
finally {
    Stop-Process -Id $server.Id -Force -ErrorAction SilentlyContinue
}

if ($Failures -gt 0) {
    Write-Host "::error::$Failures check(s) of kget update failed"
    exit 1
}
Write-Host 'All kget update checks passed'
