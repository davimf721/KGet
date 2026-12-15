# Checks that an .exe has the KGet icon embedded: an RT_GROUP_ICON resource
# whose images match packaging/windows/kget.ico (same count, sizes and bytes).
# Explorer, the taskbar and shortcuts use this resource; build.rs adds it to
# kget-gui.exe.
#
#   pwsh scripts/check-windows-icon.ps1 -Exe target/debug/kget-gui.exe

param(
    [Parameter(Mandatory)] [string] $Exe,
    [string] $Ico = (Join-Path $PSScriptRoot '../packaging/windows/kget.ico')
)

$ErrorActionPreference = 'Stop'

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

$path = (Resolve-Path $Exe).Path
# LOAD_LIBRARY_AS_DATAFILE | LOAD_LIBRARY_AS_IMAGE_RESOURCE: read, do not run.
$module = [KGet.Res]::LoadLibraryExW($path, [IntPtr]::Zero, 0x22)
if ($module -eq [IntPtr]::Zero) { throw "could not open $path" }
try {
    $group = [KGet.Res]::Read($module, 1, 14)
    if (-not $group) { throw "$path has no icon (RT_GROUP_ICON 1 is missing)" }
    $ico = [System.IO.File]::ReadAllBytes((Resolve-Path $Ico).Path)
    $count = [BitConverter]::ToUInt16($group, 4)
    $expected = [BitConverter]::ToUInt16($ico, 4)
    if ($count -ne $expected) { throw "the icon has $count images, kget.ico has $expected" }
    for ($i = 0; $i -lt $count; $i++) {
        $entry = 6 + 14 * $i
        $id = [BitConverter]::ToUInt16($group, $entry + 12)
        $size = [BitConverter]::ToUInt32($group, $entry + 8)
        $image = [KGet.Res]::Read($module, $id, 3)
        if (-not $image) { throw "RT_ICON $id is missing" }
        $icoEntry = 6 + 16 * $i
        $offset = [BitConverter]::ToUInt32($ico, $icoEntry + 12)
        $icoSize = [BitConverter]::ToUInt32($ico, $icoEntry + 8)
        $want = $ico[$offset..($offset + $icoSize - 1)]
        if ($image.Length -ne $icoSize -or $size -ne $icoSize -or
            [Convert]::ToBase64String($image) -ne [Convert]::ToBase64String([byte[]]$want)) {
            throw "RT_ICON $id differs from image $i of kget.ico"
        }
        $px = if ($group[$entry] -eq 0) { 256 } else { $group[$entry] }
        Write-Host "ok: ${px}px image, $icoSize bytes"
    }
    Write-Host "ok: $path has the KGet icon ($count images)"
}
finally {
    [void][KGet.Res]::FreeLibrary($module)
}
