$ErrorActionPreference = 'Stop'
$account = [Security.Principal.SecurityIdentifier]::new($env:HARBOR_VSS_ACCOUNT)
$sid = $account.Value
$name = "Harbor-VSS-v1-$sid"
$scheduler = New-Object -ComObject Schedule.Service
$scheduler.Connect()
$task = $scheduler.NewTask(0)
# UAC approval may come from a different account than the one running Harbor.
$author = try {
    $account.Translate([Security.Principal.NTAccount]).Value
} catch [System.SystemException] {
    # An offline domain controller should not prevent snapshot setup.
    $sid
}
$task.RegistrationInfo.Author = $author
$task.RegistrationInfo.Description = 'Harbor on-demand VSS snapshot creation and cleanup for ' + $sid + '. If this task is disabled or stopped, Harbor will not be able to run backup jobs that require VSS unless Harbor is run as an administrator.'
$task.Principal.UserId = 'SYSTEM'
$task.Principal.LogonType = 5
$task.Settings.DisallowStartIfOnBatteries = $false
$task.Settings.StopIfGoingOnBatteries = $false
$task.Settings.ExecutionTimeLimit = 'PT49H'
$task.Settings.MultipleInstances = 2 # IgnoreNew. One server and lease per user.
$hash = $env:HARBOR_VSS_HASH
if ($hash -notmatch '^[a-f0-9]{64}$') { throw 'Missing helper digest' }
$root = [IO.Path]::Combine([Environment]::GetFolderPath('ProgramFiles'), 'Harbor')

$action = $task.Actions.Create(0)
$action.Path = [IO.Path]::Combine($root, 'HarborVss.exe') # Caution: This MUST only be put into an administrator-controlled folder. If replaced by an attacker, it could be used to perform a privilege escalation attack as the Task Scheduler task runs it using the SYSTEM account.
$action.WorkingDirectory = $root
$action.Arguments = $sid
$security = "O:BAD:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;FRFX;;;$sid)"

function Assert-Protected($item) {
    if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Redirected helper location' }
    $acl = $item.GetAccessControl()
    $admins = @('S-1-5-18','S-1-5-32-544','S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464')
    if ($acl.GetOwner([Security.Principal.SecurityIdentifier]).Value -notin $admins) { throw 'Unsafe helper owner' }
    foreach ($rule in $acl.GetAccessRules($true,$true,[Security.Principal.SecurityIdentifier])) {
        # CREATOR OWNER applies only to new descendants. We explicitly set
        # Administrators as owner and check every path before using it.
        if ($rule.IdentityReference.Value -eq 'S-1-3-0' -and ($rule.PropagationFlags -band [Security.AccessControl.PropagationFlags]::InheritOnly)) { continue }
        if ($rule.AccessControlType -eq 'Allow' -and $rule.IdentityReference.Value -notin $admins -and
            ([int]$rule.FileSystemRights -band 0x500d0156)) { throw 'Writable helper location' }
    }
}

# Never execute a file from the user's download or profile directory.
if ($sid -notmatch '^S-1-(5-21|12-1)(-\d+){4}$') { throw 'Expected a Windows user account SID' }
$sha = [Security.Cryptography.SHA256]::Create()
function Assert-Digest($bytes) {
    if ([BitConverter]::ToString($sha.ComputeHash($bytes)).Replace('-','') -ne $hash) { throw 'Wrong helper digest' }
}
$buffer = [IO.MemoryStream]::new()
[Console]::OpenStandardInput().CopyTo($buffer)
Assert-Digest $buffer.ToArray()
$folder = $scheduler.GetFolder('\')
try { $existing = $folder.GetTask($name) } catch {
    if ($_.Exception.GetBaseException().HResult -notin @(-2147024894,-2147024893)) { throw }
}
if ($existing) {
    $definition = $existing.Definition
    $actions = $definition.Actions
    if ($existing.State -ne 3 -or $definition.Principal.UserId -notin @('SYSTEM','S-1-5-18') -or
        $actions.Count -ne 1 -or $actions.Item(1).Path -ne $action.Path -or
        $actions.Item(1).WorkingDirectory -ne $root -or $actions.Item(1).Arguments -ne $sid) {
        throw 'Expected an idle Harbor VSS task with the configured helper action'
    }
}
$acl = [Security.AccessControl.DirectorySecurity]::new()
$acl.SetSecurityDescriptorSddlForm('O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;FRFX;;;BU)')
Assert-Protected ([IO.Directory]::CreateDirectory($root,$acl))
$exists = [IO.File]::Exists($action.Path)
if ($exists) {
    Assert-Protected ([IO.FileInfo]::new($action.Path))
    $installed = [BitConverter]::ToString($sha.ComputeHash([IO.File]::ReadAllBytes($action.Path))).Replace('-','')
}
if (!$exists -or $installed -ne $hash) {
    # Stage beside the destination so replacement is atomic on the same volume.
    $temp = [IO.Path]::Combine($root,[IO.Path]::GetRandomFileName())
    $fileAcl = [Security.AccessControl.FileSecurity]::new()
    $fileAcl.SetSecurityDescriptorSddlForm('O:BAD:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;FRFX;;;BU)')
    $stream = [IO.FileStream]::new($temp,[IO.FileMode]::CreateNew,[Security.AccessControl.FileSystemRights]::Write,[IO.FileShare]::None,4096,[IO.FileOptions]::None,$fileAcl)
    try {
        try { $buffer.WriteTo($stream) } finally { $stream.Dispose() }
        Assert-Digest ([IO.File]::ReadAllBytes($temp))
        if ($exists) {
            [IO.File]::Replace($temp,$action.Path,[NullString]::Value)
        } else {
            [IO.File]::Move($temp,$action.Path)
        }
    } finally {
        if ([IO.File]::Exists($temp)) { [IO.File]::Delete($temp) }
    }
}
Assert-Protected ([IO.FileInfo]::new($action.Path))
Assert-Digest ([IO.File]::ReadAllBytes($action.Path))
if (!$existing) {
    # TASK_CREATE only. Updating the helper binary never rewrites a task.
    [void]$folder.RegisterTaskDefinition($name, $task, 2, 'SYSTEM', $null, 5, $security)
}
