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
        $hint = if ($admin) {
            'Check Windows System (DistributedCOM) and Application (VSS) events at the time of failure.'
        } else {
            'Run the job with an account that has VSS permissions.'
        }
        throw "Win32_ShadowCopy initialization failed for $volume (0x80041014). Administrator token: $admin. $hint"
    }
    if ($r.ReturnValue -ne 0) { throw "VSS provider error $($r.ReturnValue)" }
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
    $response.WriteLine('Error ' + ($_.Exception.Message -replace '[\r\n]+', ' '))
    exit 1
}
