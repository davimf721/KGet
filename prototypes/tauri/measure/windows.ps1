# Start time, memory and idle CPU of a desktop app, like linux.sh.
#   windows.ps1 -Label x -Bin app.exe -Title "KGet ..." [-Shot file.png]
# Memory: private working set of the app and its children, 8 s after start.
param([string] $Label, [string] $Bin, [string] $Title, [string] $Shot)
$ErrorActionPreference = 'Stop'
$Runs = 5
function Tree([int] $id) {
    $all = Get-CimInstance Win32_Process | Select-Object ProcessId, ParentProcessId, Name
    $found = @($id); $i = 0
    while ($i -lt $found.Count) {
        $parent = $found[$i]
        $found += @($all | Where-Object { $_.ParentProcessId -eq $parent -and $found -notcontains $_.ProcessId } | ForEach-Object { [int] $_.ProcessId })
        $i++
    }
    return $found
}
function Cpu([int[]] $ids) { ($ids | ForEach-Object { (Get-Process -Id $_ -ErrorAction SilentlyContinue).CPU } | Measure-Object -Sum).Sum }
$starts = @()
for ($run = 1; $run -le $Runs; $run++) {
    $env:KGET_CONFIG_DIR = Join-Path $env:RUNNER_TEMP "cfg-$Label-$run"
    New-Item -ItemType Directory -Force $env:KGET_CONFIG_DIR | Out-Null
    $clock = [Diagnostics.Stopwatch]::StartNew()
    $p = Start-Process $Bin -PassThru
    while ($true) {
        $p.Refresh()
        if ($p.HasExited) { throw "$Label ended early with $($p.ExitCode)" }
        # MainWindowHandle only finds visible windows.
        if ($p.MainWindowHandle -ne 0 -and $p.MainWindowTitle -eq $Title) { break }
        if ($clock.Elapsed.TotalSeconds -gt 60) { throw "$Label has no window (title '$($p.MainWindowTitle)')" }
        Start-Sleep -Milliseconds 15
    }
    $starts += $clock.ElapsedMilliseconds
    if ($run -eq $Runs) {
        Start-Sleep 8
        $ids = Tree $p.Id
        $sum = 0
        foreach ($m in Get-CimInstance Win32_PerfRawData_PerfProc_Process | Where-Object { $ids -contains [int] $_.IDProcess }) {
            Write-Host "   $($m.Name): $([math]::Round($m.WorkingSetPrivate / 1MB)) MB"
            $sum += $m.WorkingSetPrivate
        }
        $a = Cpu $ids; Start-Sleep 10; $b = Cpu $ids
        if ($Shot) {
            Add-Type -AssemblyName System.Drawing, System.Windows.Forms
            $r = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
            $bmp = New-Object System.Drawing.Bitmap $r.Width, $r.Height
            [System.Drawing.Graphics]::FromImage($bmp).CopyFromScreen(0, 0, 0, 0, $bmp.Size)
            $bmp.Save($Shot)
        }
    }
    foreach ($id in (Tree $p.Id)) { Stop-Process -Id $id -Force -ErrorAction SilentlyContinue }
    Start-Sleep 1
}
Write-Host "RESULT windows ${Label}: start ms $($starts -join ' '); memory $([math]::Round($sum / 1MB)) MB in $($ids.Count) processes; idle CPU $([math]::Round(($b - $a) * 10, 1))% of one core"
