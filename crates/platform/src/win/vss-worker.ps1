param($volume, $control, $response)
$ErrorActionPreference = 'Stop'
try {
    try {
        $r = Invoke-CimMethod -ClassName Win32_ShadowCopy -MethodName Create -Arguments @{
            Volume = $volume
            Context = 'ClientAccessible'
        }
    } catch {
        if ($_.FullyQualifiedErrorId -notmatch '0x80041014') { throw }
        $principal = [Security.Principal.WindowsPrincipal]::new([Security.Principal.WindowsIdentity]::GetCurrent())
        $admin = $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
        if ($admin) { throw }
        $response.WriteLine('Error Provider 1')
        exit 1
    }
    if ($r.ReturnValue -ne 0) {
        $response.WriteLine("Error Provider $($r.ReturnValue)")
        exit 1
    }
    try {
        $copy = Get-CimInstance Win32_ShadowCopy -Filter "ID='$($r.ShadowID)'"
        if (!$copy.DeviceObject) { throw 'VSS device unavailable' }
        $response.WriteLine("OK $($copy.ID) $($copy.DeviceObject)")
        # Release on an explicit signal or when the parent closes its pipe.
        while ($control.ReadLine() -eq '+') {}
    } finally {
        Get-CimInstance Win32_ShadowCopy -Filter "ID='$($r.ShadowID)'" | Remove-CimInstance
    }
    $response.WriteLine('Released')
} catch {
    $response.WriteLine('Error Snapshot')
    exit 1
}
