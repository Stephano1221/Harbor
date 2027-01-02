$ErrorActionPreference = 'Stop'
$source = Get-Content "$PSScriptRoot/uninstall-vss.ps1" -Raw
if ($source.Contains('"')) { throw 'Unescaped double quote in installer command' }
# Load only the function. All scheduler and elevation calls below are simulated.
. ([scriptblock]::Create($source))
$sid = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
$action = [pscustomobject]@{
    Path = [IO.Path]::Combine($env:ProgramW6432, 'Harbor', 'HarborVss.exe')
    Arguments = $sid
}
$actions = [pscustomobject]@{Count = 1}
$actions | Add-Member ScriptMethod Item { $action }
$fake = [pscustomobject]@{ Missing = $true; Deleted = ''; Denied = $false }
$fake | Add-Member ScriptMethod Connect {}
$fake | Add-Member ScriptMethod GetFolder { $fake }
$fake | Add-Member ScriptMethod GetTask {
    if ($fake.Denied) { throw [UnauthorizedAccessException]::new() }
    if ($fake.Missing) { throw [IO.FileNotFoundException]::new() }
    @{Definition = @{Actions = $actions}}
}
$fake | Add-Member ScriptMethod DeleteTask { param($name, $flags) $fake.Deleted = $name }
function New-Object($ComObject) { $fake }

if (Remove-HarborTask) { throw 'Missing task would prompt for approval' }
$fake.Denied = $true
if ((Remove-HarborTask) -ne $sid) { throw 'Access denied must trigger administrator approval' }
$fake.Denied = $false
$fake.Missing = $false
if ((Remove-HarborTask) -ne $sid -or $fake.Deleted) { throw 'Unexpected discovery result' }
Remove-HarborTask $sid
if ($fake.Deleted -ne "Harbor-VSS-v1-$sid") { throw 'Wrong task' }
$fake.Deleted = ''
$action.Arguments = 'another account'
try { Remove-HarborTask $sid } catch {
    if ($_.Exception.Message -ne 'Unexpected Harbor task action') { throw }
    if ($fake.Deleted) { throw 'Deleted a mismatched task' }
    return
}
throw 'Accepted an unexpected task'
