$ErrorActionPreference = 'Stop'
$principal = [Security.Principal.WindowsPrincipal]::new([Security.Principal.WindowsIdentity]::GetCurrent())
$admin = $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
$interactive = [Environment]::UserInteractive -and [Diagnostics.Process]::GetCurrentProcess().SessionId -ne 0
$worker = $env:HARBOR_VSS_WORKER
if ($admin -or !$interactive) {
    & ([scriptblock]::Create($worker)) $env:HARBOR_VSS_VALUE ([Console]::In) ([Console]::Out)
    exit 0
}

$sid = $principal.Identity.User.Value
$name = "Harbor-VSS-v1-$sid"
function Find-HarborTask {
    $scheduler = New-Object -ComObject Schedule.Service
    $scheduler.Connect()
    try { return $scheduler.GetFolder('\').GetTask($name) }
    catch {
        # Task Scheduler returns either file or path not found for a missing task.
        $missing = @(-2147024894, -2147024893)
        if ($_.Exception.GetBaseException().HResult -notin $missing) { throw }
    }
}

function Install-HarborTask {
    try {
        $child = Start-Process -FilePath $env:HARBOR_VSS_EXE -Verb RunAs -WindowStyle Hidden -Wait -PassThru -WorkingDirectory $PSHOME -ArgumentList "--install-vss-helper $sid"
    } catch {
        throw "Could not obtain administrator approval for VSS. $($_.Exception.Message)"
    }
    if ($child.ExitCode -ne 0) { throw "Could not register the Harbor VSS task ($($child.ExitCode))." }
}

function Test-HarborHelper($task) {
    if (!$task) { return $false }
    $actions = $task.Definition.Actions
    $expected = [IO.Path]::Combine([Environment]::GetFolderPath('ProgramFiles'), 'Harbor', 'HarborVss.exe')
    if ($actions.Count -ne 1 -or $actions.Item(1).Path -ne $expected -or $actions.Item(1).WorkingDirectory -ne [IO.Path]::GetDirectoryName($expected) -or $actions.Item(1).Arguments -ne $sid) {
        throw 'Unexpected Harbor VSS task action'
    }
    if (![IO.File]::Exists($expected)) { return $false }
    $sha = [Security.Cryptography.SHA256]::Create()
    $digest = [BitConverter]::ToString($sha.ComputeHash([IO.File]::ReadAllBytes($expected))).Replace('-','')
    return $digest -eq $env:HARBOR_VSS_HASH
}

function Start-HarborSnapshot {
    $gate = [Threading.Mutex]::new($false, "Local\$name")
    try {
        try { [void]$gate.WaitOne() } catch [Threading.AbandonedMutexException] {}
        try {
            $task = Find-HarborTask
            if (!(Test-HarborHelper $task)) {
                Install-HarborTask
                $task = Find-HarborTask
                if (!(Test-HarborHelper $task)) { throw 'Native Harbor VSS helper unavailable or failed integrity check' }
            }
            if ($task.State -ne 3) { throw 'Harbor VSS helper is busy or disabled' }
            [void]$task.Run($null)
        } finally { $gate.ReleaseMutex() }
    } finally { $gate.Dispose() }
}

Start-HarborSnapshot
$pipe = [IO.Pipes.NamedPipeClientStream]::new('.', $name, [IO.Pipes.PipeAccessRights]::ReadWrite, 'None', 'Anonymous', 'None')
try {
    $pipe.Connect(30000)
    if ($pipe.GetAccessControl().GetOwner([Security.Principal.SecurityIdentifier]).Value -ne 'S-1-5-18') {
        throw 'Untrusted VSS helper pipe'
    }
    $bytes = ([guid]$env:HARBOR_VSS_VALUE.Substring(10,38)).ToByteArray()
    $pipe.Write($bytes, 0, 16)
    $reader = [IO.StreamReader]::new($pipe)
    $reply = $reader.ReadLine()
    if (!$reply) { throw 'VSS helper exited before creating a snapshot.' }
    [Console]::WriteLine($reply)
    if ($reply.StartsWith('OK ')) {
        while ([Console]::ReadLine() -eq '+') { $pipe.WriteByte(43) }
        $pipe.WriteByte(10)
        $done = $reader.ReadLine()
        if ($done -ne 'Released') { throw "VSS cleanup failed. $done" }
        [Console]::WriteLine($done)
    }
} finally {
    $pipe.Dispose()
}
