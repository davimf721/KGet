# Checks that an .exe has the KGet icon embedded: an RT_GROUP_ICON resource
# whose images match packaging/windows/kget.ico (same count, sizes and bytes).
# Explorer, the taskbar and shortcuts use this resource; build.rs adds it to
# kget-gui.exe.
#
#   pwsh scripts/check-windows-icon.ps1 -Exe target/debug/kget-gui.exe

param(
    [Parameter(Mandatory)] [string] $Exe,
    [string] $IcoPath = (Join-Path $PSScriptRoot '../packaging/windows/kget.ico')
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

# Variable names ignore case in PowerShell, and a [string] parameter turns
# whatever is assigned to it into text: the path is $IcoPath, the bytes
# $icoBytes. Error messages give sizes and offsets, never byte arrays.
foreach ($file in $Exe, $IcoPath) {
    if (-not (Test-Path -LiteralPath $file -PathType Leaf)) { throw "not found: $file" }
}

Add-Type -Namespace KGet -Name Res -MemberDefinition @'
[DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
public static extern IntPtr LoadLibraryExW(string path, IntPtr file, uint flags);
[DllImport("kernel32.dll", SetLastError = true)]
public static extern IntPtr FindResourceW(IntPtr module, IntPtr name, IntPtr type);
[DllImport("kernel32.dll", SetLastError = true)]
public static extern IntPtr LoadResource(IntPtr module, IntPtr info);
[DllImport("kernel32.dll", SetLastError = true)]
public static extern uint SizeofResource(IntPtr module, IntPtr info);
[DllImport("kernel32.dll")]
public static extern IntPtr LockResource(IntPtr data);
[DllImport("kernel32.dll")]
public static extern bool FreeLibrary(IntPtr module);

public static byte[] Read(IntPtr module, int name, int type) {
    IntPtr info = FindResourceW(module, (IntPtr)name, (IntPtr)type);
    if (info == IntPtr.Zero) return null;
    uint size = SizeofResource(module, info);
    IntPtr data = LockResource(LoadResource(module, info));
    byte[] bytes = new byte[size];
    System.Runtime.InteropServices.Marshal.Copy(data, bytes, 0, (int)size);
    return bytes;
}
'@

$path = (Resolve-Path -LiteralPath $Exe).Path
# LOAD_LIBRARY_AS_DATAFILE | LOAD_LIBRARY_AS_IMAGE_RESOURCE: read, do not run.
$module = [KGet.Res]::LoadLibraryExW($path, [IntPtr]::Zero, 0x22)
if ($module -eq [IntPtr]::Zero) { throw "could not open $path" }
try {
    $group = [KGet.Res]::Read($module, 1, 14)
    if ($null -eq $group) { throw "$path has no icon (RT_GROUP_ICON 1 is missing)" }
    [byte[]] $icoBytes = [System.IO.File]::ReadAllBytes((Resolve-Path -LiteralPath $IcoPath).Path)
    $count = [BitConverter]::ToUInt16($group, 4)
    $expected = [BitConverter]::ToUInt16($icoBytes, 4)
    if ($count -ne $expected) { throw "the icon has $count images, kget.ico has $expected" }
    for ($i = 0; $i -lt $count; $i++) {
        $entry = 6 + 14 * $i
        $id = [BitConverter]::ToUInt16($group, $entry + 12)
        $size = [BitConverter]::ToUInt32($group, $entry + 8)
        $image = [KGet.Res]::Read($module, $id, 3)
        if ($null -eq $image) { throw "RT_ICON $id is missing" }
        $icoEntry = 6 + 16 * $i
        $offset = [BitConverter]::ToUInt32($icoBytes, $icoEntry + 12)
        $icoSize = [BitConverter]::ToUInt32($icoBytes, $icoEntry + 8)
        if ($offset + $icoSize -gt $icoBytes.Length) {
            throw "kget.ico image $i (offset $offset, $icoSize bytes) runs past the end of the file ($($icoBytes.Length) bytes)"
        }
        if ($image.Length -ne $icoSize -or $size -ne $icoSize) {
            throw "RT_ICON $id is $($image.Length) bytes (group says $size), image $i of kget.ico is $icoSize bytes"
        }
        $want = [Convert]::ToBase64String($icoBytes, [int]$offset, [int]$icoSize)
        if ([Convert]::ToBase64String($image) -ne $want) {
            throw "RT_ICON $id ($icoSize bytes) differs from image $i of kget.ico (offset $offset)"
        }
        $px = if ($group[$entry] -eq 0) { 256 } else { $group[$entry] }
        Write-Host "ok: ${px}px image, $icoSize bytes"
    }
    Write-Host "ok: $path has the KGet icon ($count images)"
}
finally {
    [void][KGet.Res]::FreeLibrary($module)
}
