# Prints the ProductCode of an .msi, e.g. {B1D6E1F2-0C3A-4E5F-9A7B-1C2D3E4F5A6B}.
# WiX makes a new one for every build; the winget manifest needs it
# (scripts/package-manifests.py --product-code).
#
#   pwsh scripts/msi-product-code.ps1 -Msi dist/KGet-1.9.0-windows-x64.msi

param([Parameter(Mandatory)] [string] $Msi)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

if (-not (Test-Path -LiteralPath $Msi -PathType Leaf)) { throw "MSI not found: $Msi" }
$msiPath = (Resolve-Path -LiteralPath $Msi).Path

# The Windows Installer COM object has no type information for PowerShell,
# so its methods are called through InvokeMember.
function Invoke-Com($target, [string] $name, [string] $kind, [object[]] $arguments) {
    $flags = [System.Reflection.BindingFlags]::$kind
    return $target.GetType().InvokeMember($name, $flags, $null, $target, $arguments)
}

$installer = New-Object -ComObject WindowsInstaller.Installer
$database = Invoke-Com $installer 'OpenDatabase' 'InvokeMethod' @($msiPath, 0)  # read-only
$view = Invoke-Com $database 'OpenView' 'InvokeMethod' @("SELECT ``Value`` FROM ``Property`` WHERE ``Property`` = 'ProductCode'")
[void](Invoke-Com $view 'Execute' 'InvokeMethod' $null)
$record = Invoke-Com $view 'Fetch' 'InvokeMethod' $null
if ($null -eq $record) { throw "$msiPath has no ProductCode property" }
$code = [string](Invoke-Com $record 'StringData' 'GetProperty' @(1))
[void](Invoke-Com $view 'Close' 'InvokeMethod' $null)
foreach ($o in $record, $view, $database, $installer) {
    [void][System.Runtime.InteropServices.Marshal]::ReleaseComObject($o)
}
if ($code -notmatch '^\{[0-9A-Fa-f]{8}(-[0-9A-Fa-f]{4}){3}-[0-9A-Fa-f]{12}\}$') {
    throw "unexpected ProductCode '$code' in $msiPath"
}
Write-Output $code.ToUpperInvariant()
