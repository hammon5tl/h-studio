# Native Windows SCM smoke test. Run after compiling the app and preparing its
# bundled runtime. Hosted Windows CI is already elevated; no user password is
# collected, persisted or passed by this test.
param(
    [string]$Executable,
    [string]$Resources,
    [switch]$PermissionsOnly
)
$ErrorActionPreference = 'Stop'
$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
if (-not ([Security.Principal.WindowsPrincipal]$identity).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) { throw 'This native service integration test requires an elevated Windows CI account' }
$ownerSid = $identity.User.Value
$root = Join-Path ([IO.Path]::GetTempPath()) ('llama-deck-service-smoke-' + [Guid]::NewGuid().ToString('N'))
$data = Join-Path $root 'User data with spaces'
$models = Join-Path $root 'Models with spaces'
New-Item -ItemType Directory -Path $data,$models,(Join-Path $data 'service') -Force | Out-Null
if ($PermissionsOnly) {
    $application=Join-Path $root 'Application'
    $Resources=Join-Path $root 'Runtime resources'
    New-Item -ItemType Directory -Path $application,$Resources | Out-Null
    $Executable=Join-Path $application 'fixture.exe'
    # The permissions test never starts this registered fixture. It must never
    # grant or rewrite permissions on the actual Windows/System32 executable.
    Copy-Item -LiteralPath "$env:SystemRoot\System32\cmd.exe" -Destination $Executable
} elseif (-not $Executable -or -not $Resources) { throw 'Supply the compiled executable and resources for the native runner lifecycle test' }
# Elevated CI otherwise defaults ownership to BUILTIN\Administrators. Actual
# desktop installs create these folders as the normal controlling user.
foreach ($path in @($root,$data,$models)) {
    $acl = Get-Acl -LiteralPath $path
    $acl.SetOwner($identity.User)
    Set-Acl -LiteralPath $path -AclObject $acl
}
$sourceSentinel = Join-Path $models 'preserve-model.txt'
[IO.File]::WriteAllText($sourceSentinel, 'keep this local model data')
$settings = @{ downloadDirectory=$models; modelDirectories=@($models); runnerBeforeLogin=$false; runnerAutostart=$false; appAutostart=$false; apiPort=19283 }
[IO.File]::WriteAllText((Join-Path $data 'settings.json'), ($settings | ConvertTo-Json -Depth 8))
$sha = [Security.Cryptography.SHA256]::Create()
$key = $ownerSid + [char]0 + $data.ToLowerInvariant()
$digest = $sha.ComputeHash([Text.Encoding]::UTF8.GetBytes($key))
$name = 'LlamaDeck-' + (($digest[0..11] | ForEach-Object { $_.ToString('x2') }) -join '')
# Preexisting ACLs for the same future SID and an unrelated identity must
# survive both setup and removal. No user data is stored in the journal.
$sidOutput = & "$env:SystemRoot\System32\sc.exe" showsid $name
$serviceSid = [Regex]::Match(($sidOutput -join "`n"), 'S-1-5-80-(?:[0-9]+-){4}[0-9]+').Value
if (-not $serviceSid) { throw 'Cannot determine the temporary service SID' }
$preexistingAcl = Get-Acl -LiteralPath $models
$preexistingRule = New-Object Security.AccessControl.FileSystemAccessRule((New-Object Security.Principal.SecurityIdentifier($serviceSid)), 'ReadAttributes', 'Allow')
$preexistingAcl.AddAccessRule($preexistingRule)
$otherRule = New-Object Security.AccessControl.FileSystemAccessRule((New-Object Security.Principal.SecurityIdentifier('S-1-5-32-545')), 'ReadAttributes', 'Allow')
$preexistingAcl.AddAccessRule($otherRule)
Set-Acl -LiteralPath $models -AclObject $preexistingAcl
$oldModels = Join-Path $root 'Old model folder removed from settings'
New-Item -ItemType Directory -Path $oldModels | Out-Null
$acl=Get-Acl -LiteralPath $oldModels; $acl.SetOwner($identity.User); Set-Acl -LiteralPath $oldModels -AclObject $acl
$oldSentinel=Join-Path $oldModels 'keep-old-model.gguf'
[IO.File]::WriteAllText($oldSentinel, 'older local model data')
function Explicit-Acl([string]$Path) {
    $rules=(Get-Acl -LiteralPath $Path).GetAccessRules($true, $false, [Security.Principal.SecurityIdentifier])
    return (@($rules | ForEach-Object { '{0}|{1}|{2}|{3}|{4}' -f $_.IdentityReference.Value, [int64]$_.FileSystemRights, [int]$_.InheritanceFlags, [int]$_.PropagationFlags, $_.AccessControlType } | Sort-Object) -join "`n")
}
$paths=@($data,$models,$oldModels,(Resolve-Path -LiteralPath $Executable).Path,(Resolve-Path -LiteralPath $Resources).Path,[IO.Path]::GetDirectoryName((Resolve-Path -LiteralPath $Executable).Path))
$originalAcls=@{}
foreach ($path in $paths) { $originalAcls[$path]=Explicit-Acl $path }
$helper = Join-Path $PSScriptRoot '../../src-tauri/scripts/manage-windows-service.ps1'
$request = @{ action='install'; name=$name; ownerSid=$ownerSid; executable=(Resolve-Path -LiteralPath $Executable).Path; dataDir=$data; resources=(Resolve-Path -LiteralPath $Resources).Path; enabled=$false; readPaths=@($models); writePaths=@($models) }
function Manage([string]$Action, [bool]$Enabled=$false) {
    $request.action = $Action
    $request.enabled = $Enabled
    $base64 = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes(($request | ConvertTo-Json -Depth 8)))
    # A separate process reproduces the helper's actual `exit` semantics.
    & "$env:SystemRoot\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $helper -RequestBase64 $base64
    if ($LASTEXITCODE -ne 0) { throw "Runner helper '$Action' failed with code $LASTEXITCODE" }
}
function Read-Exactly([IO.Stream]$Stream, [int]$Count) {
    $buffer = New-Object byte[] $Count
    $offset = 0
    while ($offset -lt $Count) {
        $pending = $Stream.ReadAsync($buffer, $offset, $Count-$offset)
        if (-not $pending.Wait(20000)) { throw 'The runner control reply timed out' }
        $read = $pending.Result
        if ($read -eq 0) { throw 'The service closed its control channel before replying' }
        $offset += $read
    }
    return ,$buffer
}
function Control([string]$Method) {
    $pipe = New-Object IO.Pipes.NamedPipeClientStream('.', "$name-control-v1", [IO.Pipes.PipeDirection]::InOut, [IO.Pipes.PipeOptions]::Asynchronous, [Security.Principal.TokenImpersonationLevel]::Identification)
    try {
        $pipe.Connect(15000)
        $body = [Text.Encoding]::UTF8.GetBytes((@{version=1;method=$Method;params=@{}} | ConvertTo-Json -Compress))
        $prefix = [BitConverter]::GetBytes([Net.IPAddress]::HostToNetworkOrder([int]$body.Length))
        $pipe.Write($prefix,0,4); $pipe.Write($body,0,$body.Length); $pipe.Flush()
        $size = [Net.IPAddress]::NetworkToHostOrder([BitConverter]::ToInt32((Read-Exactly $pipe 4),0))
        if ($size -le 0 -or $size -gt 8388608) { throw 'Invalid runner reply frame length' }
        $reply = [Text.Encoding]::UTF8.GetString((Read-Exactly $pipe $size)) | ConvertFrom-Json
        if ($reply.version -ne 1 -or $reply.error) { throw "Runner control failed: $($reply.error)" }
        return $reply.result
    } finally { $pipe.Dispose() }
}
try {
    Manage install
    $service = Get-Service -Name $name
    if ($service.Status -ne 'Stopped') { throw 'Installation must not start inference' }
    $native = Get-CimInstance Win32_Service -Filter "Name='$name'"
    if ($native.StartName -ne "NT SERVICE\$name" -or $native.StartMode -ne 'Manual') { throw 'The service must be manual by default and use its passwordless virtual account' }
    $security = & "$env:SystemRoot\System32\sc.exe" sdshow $name
    $sddl = ($security | Where-Object { $_ -match '^[OGDS]:' } | Select-Object -First 1)
    $descriptor = New-Object Security.AccessControl.RawSecurityDescriptor($sddl)
    $controller = @($descriptor.DiscretionaryAcl | Where-Object { $_.SecurityIdentifier.Value -eq $ownerSid })
    if ($controller.Count -ne 1 -or $controller[0].AccessMask -ne 0x20035) { throw 'Controller service rights must be limited to query, start, stop and read-control' }
    Manage access
    # A normal Start may authorize a new model folder. Removing it from the
    # catalog must not lose its eventual uninstall cleanup record.
    $request.readPaths=@($models,$oldModels); $request.writePaths=@($models,$oldModels)
    Manage access
    $request.readPaths=@($models); $request.writePaths=@($models)
    # A later manual grant for the same SID is not ours to remove. This also
    # exercises preserving access bits coalesced into an existing allow ACE.
    $changedAcl=Get-Acl -LiteralPath $oldModels
    $manualRule=New-Object Security.AccessControl.FileSystemAccessRule((New-Object Security.Principal.SecurityIdentifier($serviceSid)), 'ChangePermissions', 'ContainerInherit,ObjectInherit', 'None', 'Allow')
    $changedAcl.AddAccessRule($manualRule)
    Set-Acl -LiteralPath $oldModels -AclObject $changedAcl
    $expectedOld=Get-Acl -LiteralPath $oldModels
    foreach ($rule in @($expectedOld.GetAccessRules($true,$false,[Security.Principal.SecurityIdentifier]))) { if($rule.IdentityReference.Value -eq $serviceSid) { $expectedOld.RemoveAccessRuleSpecific($rule) } }
    $expectedOld.AddAccessRule($manualRule)
    $expectedOldRules=$expectedOld.GetAccessRules($true,$false,[Security.Principal.SecurityIdentifier])
    $originalAcls[$oldModels]=(@($expectedOldRules | ForEach-Object { '{0}|{1}|{2}|{3}|{4}' -f $_.IdentityReference.Value, [int64]$_.FileSystemRights, [int]$_.InheritanceFlags, [int]$_.PropagationFlags, $_.AccessControlType } | Sort-Object) -join "`n")
    $journalPath=Join-Path $data 'service/windows-acl-journal.json'
    $journal=[IO.File]::ReadAllText($journalPath) | ConvertFrom-Json
    if (-not @($journal.grants | Where-Object { $_.path -eq $oldModels }).Count) { throw 'The permissions journal must retain historical model paths' }
    if (-not $PermissionsOnly) {
        Start-Service -Name $name
        $service.WaitForStatus('Running', [TimeSpan]::FromSeconds(30))
        $ping = Control ping
        if ($ping.pid -ne (Get-CimInstance Win32_Service -Filter "Name='$name'").ProcessId) { throw 'The control channel does not belong to the SCM process' }
        Control stop_runner | Out-Null
        $service.WaitForStatus('Stopped', [TimeSpan]::FromSeconds(30))
    }
    Manage startup $true
    if ((Get-CimInstance Win32_Service -Filter "Name='$name'").StartMode -ne 'Auto') { throw 'Before-login startup was not enabled' }
    if ((Get-Service -Name $name).Status -ne 'Stopped') { throw 'Changing startup must not implicitly start a stopped service' }
    Manage startup $false
    if ((Get-CimInstance Win32_Service -Filter "Name='$name'").StartMode -ne 'Manual') { throw 'Before-login startup was not disabled' }
    if (-not $PermissionsOnly) {
        Start-Service -Name $name
        $service.WaitForStatus('Running', [TimeSpan]::FromSeconds(30))
        Control ping | Out-Null
        Stop-Service -Name $name
        $service.WaitForStatus('Stopped', [TimeSpan]::FromSeconds(30))
    }
    # Release native ServiceController handles before requesting DeleteService.
    $service.Dispose(); $service = $null
    [GC]::Collect(); [GC]::WaitForPendingFinalizers()
    Manage remove
    if (Get-Service -Name $name -ErrorAction SilentlyContinue) { throw 'Runner service removal did not finish' }
    if (-not (Test-Path -LiteralPath $sourceSentinel) -or -not (Test-Path -LiteralPath $oldSentinel) -or -not (Test-Path -LiteralPath $request.executable) -or -not (Test-Path -LiteralPath (Join-Path $data 'settings.json'))) { throw 'Service removal must retain models, settings and application source/build files' }
    if (Test-Path -LiteralPath $journalPath) { throw 'The completed permissions journal must be removed' }
    if (Get-CimInstance Win32_UserProfile -Filter "SID='$serviceSid'") { throw 'The generated virtual service profile reference must be removed' }
    foreach ($path in $paths) {
        if ((Explicit-Acl $path) -ne $originalAcls[$path]) { throw "Service removal did not restore only its own ACL additions on $path" }
    }
    # Repeating enable/disable must preserve the original explicit service SID
    # grant, rather than treating an empty/new journal as a legacy install.
    Manage install $true
    if ((Get-CimInstance Win32_Service -Filter "Name='$name'").StartMode -ne 'Auto') { throw 'First enable must install automatic startup in one transaction' }
    Manage remove
    Manage remove
    foreach ($path in $paths) { if ((Explicit-Acl $path) -ne $originalAcls[$path]) { throw "Repeated setup/removal changed preexisting ACLs on $path" } }
    if ($PermissionsOnly) { Write-Output 'PASS: Native Windows ACL journal, historical paths, preexisting permissions, data preservation and repeated before-login setup/removal' }
    else { Write-Output 'PASS: Windows install, scoped controls, named-pipe authentication, Start/Stop, before-login startup, historical ACL cleanup, preexisting permission/data preservation and repeated removal' }
} finally {
    if ($service) { $service.Dispose() }
    if (Get-Service -Name $name -ErrorAction SilentlyContinue) { Manage remove }
    Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue
}
