# Embedded by Harbor.iss. Keep this command free of double quotes.
$ErrorActionPreference = 'Stop'
function Remove-HarborTask([string]$sid) {
    $probe = !$sid
    if ($probe) { $sid = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value }
    $name = 'Harbor-VSS-v1-' + $sid
    $scheduler = New-Object -ComObject Schedule.Service
    $scheduler.Connect()
    $folder = $scheduler.GetFolder('\')
    try {
        $task = $folder.GetTask($name)
    } catch {
        $code = $_.Exception.GetBaseException().HResult
        if ($code -in @(-2147024894,-2147024893)) { return }
        if (!$probe -or $code -ne -2147024891) { throw }
        # Access denied during discovery. Check again with administrator rights.
    }
    if ($probe) {
        $sid
        return
    }

    # Check the native helper path even when PowerShell is running under WOW64.
    $root = $env:ProgramW6432
    if (!$root) { $root = [Environment]::GetFolderPath('ProgramFiles') }
    $helper = [IO.Path]::Combine($root, 'Harbor', 'HarborVss.exe')
    $actions = $task.Definition.Actions
    if ($actions.Count -ne 1 -or $actions.Item(1).Path -ne $helper -or $actions.Item(1).Arguments -ne $sid) {
        throw 'Unexpected Harbor task action'
    }
    $folder.DeleteTask($name, 0)
}
