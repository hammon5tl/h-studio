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
    # A tiny real SCM process makes this fast native test exercise automatic
    # virtual profile creation/unloading as well as ACLs, without a Rust/runtime
    # build. It performs no inference and writes no model/application data.
    $fixtureSource=Join-Path $application 'fixture.cs'
    [IO.File]::WriteAllText($fixtureSource, @'
using System;
using System.ServiceProcess;
public sealed class Fixture : ServiceBase {
    public Fixture(string name) { ServiceName=name; AutoLog=false; }
    protected override void OnStart(string[] args) { var path=Environment.GetFolderPath(Environment.SpecialFolder.UserProfile); }
    protected override void OnStop() { }
    public static void Main(string[] args) {
        string name=null;
        for(int i=0;i+1<args.Length;i++) if(args[i]=="--service-name") name=args[++i];
        if(name==null) throw new ArgumentException("Missing scoped test service name");
        ServiceBase.Run(new Fixture(name));
    }
}
'@)
    $framework=Join-Path $env:SystemRoot 'Microsoft.NET/Framework64/v4.0.30319'
    & (Join-Path $framework 'csc.exe') /nologo /target:exe "/out:$Executable" "/reference:$(Join-Path $framework 'System.ServiceProcess.dll')" $fixtureSource
    if($LASTEXITCODE -ne 0) { throw 'Cannot compile the native temporary SCM fixture' }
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
    $output = & "$env:SystemRoot\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $helper -RequestBase64 $base64 2>&1
    if ($LASTEXITCODE -ne 0) { throw "Runner helper '$Action' failed with code ${LASTEXITCODE}: $($output -join "`n")" }
    foreach($line in $output) { Write-Host $line }
}
function Remove-OrPendingProfile {
    try { Manage remove; return $false }
    catch {
        if($_.Exception.Message -notmatch 'Win32 (?:32|170):') { throw }
        $pending=[IO.File]::ReadAllText($journalPath) | ConvertFrom-Json
        if($pending.registrationRemoved -ne $true -or @($pending.grants).Count -ne 0 -or (Get-Service -Name $name -ErrorAction SilentlyContinue)) { throw 'A Windows profile refusal did not retain proof of committed native/ACL removal' }
        $profilePath=Join-Path "$env:SystemRoot\ServiceProfiles" $name
        if(-not (Get-CimInstance Win32_UserProfile -Filter "SID='$serviceSid'") -and -not (Test-Path -LiteralPath $profilePath) -and -not (Test-Path -LiteralPath "Registry::HKEY_USERS\$serviceSid")) { throw 'The profile refusal was not acknowledged by a remaining OS reference' }
        Write-Host 'Verified: Windows retained the stopped service profile (sharing/in-use error). Registration and added ACLs are removed; cleanup remains pending until restart and an explicit app retry. This test does not perform a real reboot.'
        return $true
    }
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
    # Namespace prefixes must never turn an external UNC/object target into an
    # apparently internal relative path. Exercise the shared resolver directly.
    $parseTokens=$null; $parseErrors=$null
    $managementAst=[System.Management.Automation.Language.Parser]::ParseFile((Resolve-Path -LiteralPath $helper).Path,[ref]$parseTokens,[ref]$parseErrors)
    $resolveFunction=$managementAst.Find({param($node) $node -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -eq 'Resolve-LocalLinkTarget'},$false)
    Invoke-Expression $resolveFunction.Extent.Text
    foreach($external in @('\\?\UNC\server\share','\??\UNC\server\share','\\server\share','\\?\GLOBALROOT\Device\HarddiskVolume1','C:relative','\rooted')) {
        if(Resolve-LocalLinkTarget $external $data) { throw "External namespace link was accepted: $external" }
    }
    if((Resolve-LocalLinkTarget 'relative-file' $data) -ne (Join-Path $data 'relative-file')) { throw 'Ordinary relative link resolution failed' }
    $extended='\\?\'+$data+'\relative-file'
    if((Resolve-LocalLinkTarget $extended $data) -ne (Join-Path $data 'relative-file')) { throw 'Absolute local DOS namespace link resolution failed' }
    # A timed-out elevated child may still be running. A second process must
    # fail without touching SCM/ACLs while the shared private lock is held.
    $operationLockPath=Join-Path $data 'service/windows-operation.lock'
    $heldLock=[IO.File]::Open($operationLockPath,[IO.FileMode]::OpenOrCreate,[IO.FileAccess]::ReadWrite,[IO.FileShare]::None)
    $blocked=$false
    try { try { Manage install } catch { $blocked=$true } } finally { $heldLock.Dispose() }
    if(-not $blocked -or (Get-Service -Name $name -ErrorAction SilentlyContinue)) { throw 'Concurrent runner setup did not fail before creating a service' }
    foreach($path in $paths) { if((Explicit-Acl $path) -ne $originalAcls[$path]) { throw "Concurrent runner setup changed permissions on $path" } }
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
    # The daemon can create settings/log/cache files owned by its virtual SID.
    # Uninstall must return that ownership to the controller without deleting
    # content, including a writable model folder since removed from settings.
    $restoreTokens=$null; $restoreErrors=$null
    $helperAst=[System.Management.Automation.Language.Parser]::ParseFile((Resolve-Path -LiteralPath $helper).Path,[ref]$restoreTokens,[ref]$restoreErrors)
    $restoreFunction=$helperAst.Find({param($node) $node -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -eq 'Enable-OwnershipRestore'},$false)
    Invoke-Expression $restoreFunction.Extent.Text
    Enable-OwnershipRestore
    $serviceOwnedFile=Join-Path $oldModels 'service-created-model-cache.bin'
    [IO.File]::WriteAllText($serviceOwnedFile, 'keep the daemon-created file contents')
    $ownedAcl=Get-Acl -LiteralPath $serviceOwnedFile
    $ownedAcl.SetOwner((New-Object Security.Principal.SecurityIdentifier($serviceSid)))
    Set-Acl -LiteralPath $serviceOwnedFile -AclObject $ownedAcl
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
    if ($PermissionsOnly) {
        Start-Service -Name $name
        $service.WaitForStatus('Running', [TimeSpan]::FromSeconds(30))
        Stop-Service -Name $name
        $service.WaitForStatus('Stopped', [TimeSpan]::FromSeconds(30))
    }
    if (-not $PermissionsOnly) {
        Start-Service -Name $name
        $service.WaitForStatus('Running', [TimeSpan]::FromSeconds(30))
        $ping = Control ping
        if ($ping.pid -ne (Get-CimInstance Win32_Service -Filter "Name='$name'").ProcessId) { throw 'The control channel does not belong to the SCM process' }
        Control stop_runner | Out-Null
        $service.WaitForStatus('Stopped', [TimeSpan]::FromSeconds(30))
    }
    if (-not (Get-Service -Name $name -ErrorAction SilentlyContinue) -or -not (Test-Path -LiteralPath $journalPath)) { throw 'Ordinary Stop must preserve the service and its permission journal' }
    if (-not (Get-CimInstance Win32_UserProfile -Filter "SID='$serviceSid'")) { throw 'Ordinary Stop must retain the virtual account profile' }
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
    $crashedRequest=Join-Path $data ('service/windows-request-'+[Guid]::NewGuid().ToString()+'.json')
    $crashedJournal=Join-Path $data ('service/windows-acl-journal.json.'+[Guid]::NewGuid().ToString('N')+'.tmp')
    $unmanagedData=Join-Path $data 'service/preserve-user-file.txt'
    foreach($path in @($crashedRequest,$crashedJournal,$unmanagedData)) { [IO.File]::WriteAllText($path, 'preserve unrelated data; remove only app artifacts') }
    # Unknown non-model payload is not generated Windows scaffolding even
    # when it resides in the exact virtual-account profile. Refusal after SCM
    # deletion must preserve it and a retryable journal, not silently succeed.
    $profileBeforeRemoval=Get-CimInstance Win32_UserProfile -Filter "SID='$serviceSid'"
    if(-not $profileBeforeRemoval) { throw 'The started native fixture did not create a service profile' }
    # Report copied/generated binary-cache names together if a new Windows
    # image needs review. Enumerate metadata only and never follow links.
    $profileInventory=New-Object 'Collections.Generic.Queue[string]'
    $profileInventory.Enqueue($profileBeforeRemoval.LocalPath)
    while($profileInventory.Count -gt 0) {
        foreach($entry in Get-ChildItem -Force -LiteralPath $profileInventory.Dequeue()) {
            if($entry.Attributes -band [IO.FileAttributes]::ReparsePoint) { continue }
            if($entry.PSIsContainer) { $profileInventory.Enqueue($entry.FullName) }
            elseif($entry.Extension -eq '.bin') { Write-Output ('Service-profile binary scaffold: '+$entry.FullName.Substring($profileBeforeRemoval.LocalPath.Length+1)) }
        }
    }
    $profilePayload=Join-Path $profileBeforeRemoval.LocalPath 'llama-deck-user-note.txt'
    [IO.File]::WriteAllText($profilePayload, 'preserve unfamiliar profile payload')
    $profileBlocked=$false
    try { Manage remove } catch { $profileBlocked=$_.Exception.Message.Contains('llama-deck-user-note.txt') }
    if(-not $profileBlocked -or [IO.File]::ReadAllText($profilePayload) -ne 'preserve unfamiliar profile payload' -or -not (Test-Path -LiteralPath $journalPath)) { throw 'Unknown service-profile data was deleted or cleanup was not kept retryable' }
    if(-not (Test-Path -LiteralPath $sourceSentinel) -or -not (Test-Path -LiteralPath $oldSentinel)) { throw 'Refused profile cleanup affected model data' }
    $pendingCleanup=[IO.File]::ReadAllText($journalPath) | ConvertFrom-Json
    if($pendingCleanup.registrationRemoved -ne $true -or @($pendingCleanup.grants).Count -ne 0 -or $pendingCleanup.protectedPaths -notcontains $oldModels -or $pendingCleanup.writableRoots -notcontains $oldModels) { throw 'Historical model/data protection was lost when ACL cleanup finished before a retry' }
    [IO.File]::Delete($profilePayload) # Remove only our intentional test payload.
    $cleanupPending=Remove-OrPendingProfile
    if (-not $cleanupPending -and (Test-Path -LiteralPath $crashedRequest)) { throw 'An interrupted app request file was retained' }
    if (-not $cleanupPending -and (Test-Path -LiteralPath $crashedJournal)) { throw 'An interrupted app journal transaction was retained' }
    if (-not (Test-Path -LiteralPath $unmanagedData)) { throw 'Unrelated data in the service metadata directory must be retained' }
    $modelFileRules=(Get-Acl -LiteralPath $sourceSentinel).GetAccessRules($true,$true,[Security.Principal.SecurityIdentifier])
    if (@($modelFileRules | Where-Object {$_.IdentityReference.Value -eq $serviceSid}).Count) { throw 'Inherited app-created permissions remained on a model file' }
    if (Get-Service -Name $name -ErrorAction SilentlyContinue) { throw 'Runner service removal did not finish' }
    if (-not (Test-Path -LiteralPath $sourceSentinel) -or -not (Test-Path -LiteralPath $oldSentinel) -or -not (Test-Path -LiteralPath $request.executable) -or -not (Test-Path -LiteralPath (Join-Path $data 'settings.json'))) { throw 'Service removal must retain models, settings and application source/build files' }
    if (-not $cleanupPending -and (Test-Path -LiteralPath $journalPath)) { throw 'The completed permissions journal must be removed' }
    if (-not $cleanupPending -and (Test-Path -LiteralPath $operationLockPath)) { throw 'Successful removal left its operation lock file' }
    if ([IO.File]::ReadAllText($serviceOwnedFile) -ne 'keep the daemon-created file contents' -or (Get-Acl -LiteralPath $serviceOwnedFile).GetOwner([Security.Principal.SecurityIdentifier]).Value -ne $ownerSid) { throw 'Service-owned file ownership was not restored without changing data' }
    if (-not $cleanupPending -and (Get-CimInstance Win32_UserProfile -Filter "SID='$serviceSid'")) { throw 'The generated virtual service profile reference must be removed' }
    foreach ($path in $paths) {
        if ((Explicit-Acl $path) -ne $originalAcls[$path]) { throw "Service removal did not restore only its own ACL additions on $path" }
    }
    # Repeating enable/disable must preserve the original explicit service SID
    # grant, rather than treating an empty/new journal as a legacy install.
    Manage install $true
    if ((Get-CimInstance Win32_Service -Filter "Name='$name'").StartMode -ne 'Auto') { throw 'First enable must install automatic startup in one transaction' }
    $reinstalled=[IO.File]::ReadAllText($journalPath) | ConvertFrom-Json
    if($reinstalled.registrationRemoved -ne $false) { throw 'Reinstallation retained a stale committed-removal marker' }
    $cleanupPending=Remove-OrPendingProfile
    $cleanupPending=Remove-OrPendingProfile
    foreach ($path in $paths) { if ((Explicit-Acl $path) -ne $originalAcls[$path]) { throw "Repeated setup/removal changed preexisting ACLs on $path" } }
    # A separate synthetic, never-loaded Windows profile tests actual complete
    # DeleteProfileW cleanup without pretending the hosted worker was rebooted.
    # It uses a new random data-scoped service SID and an absent private path;
    # no existing user/profile registration is modified and its hive never loads.
    $originalRequest=$request
    $freshData=Join-Path $root 'Never started service data'
    New-Item -ItemType Directory -Path $freshData,(Join-Path $freshData 'service') | Out-Null
    $freshAcl=Get-Acl -LiteralPath $freshData; $freshAcl.SetOwner($identity.User); Set-Acl -LiteralPath $freshData -AclObject $freshAcl
    $freshDigest=$sha.ComputeHash([Text.Encoding]::UTF8.GetBytes($ownerSid+[char]0+$freshData.ToLowerInvariant()))
    $freshName='LlamaDeck-'+(($freshDigest[0..11] | ForEach-Object { $_.ToString('x2') }) -join '')
    $freshSidOutput=& "$env:SystemRoot\System32\sc.exe" showsid $freshName
    $freshSid=[Regex]::Match(($freshSidOutput -join "`n"), 'S-1-5-80-(?:[0-9]+-){4}[0-9]+').Value
    if(-not $freshSid) { throw 'Cannot determine the unloaded fixture private service SID' }
    $freshProfile=Join-Path "$env:SystemRoot\ServiceProfiles" $freshName
    $freshProfileKey="Registry::HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList\$freshSid"
    if((Get-Service -Name $freshName -ErrorAction SilentlyContinue) -or (Test-Path -LiteralPath $freshProfile) -or (Test-Path -LiteralPath $freshProfileKey) -or (Test-Path -LiteralPath "Registry::HKEY_USERS\$freshSid")) { throw 'The synthetic unloaded profile fixture must not reuse an existing identity/path' }
    $request=@{action='install';name=$freshName;ownerSid=$ownerSid;executable=$originalRequest.executable;dataDir=$freshData;resources=$originalRequest.resources;enabled=$false;readPaths=@($models);writePaths=@($models)}
    try {
        Manage install
        $default=(Get-ItemProperty -LiteralPath 'Registry::HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList' -Name Default).Default
        $default=[Environment]::ExpandEnvironmentVariables([string]$default)
        New-Item -ItemType Directory -Path $freshProfile | Out-Null
        Copy-Item -LiteralPath (Join-Path $default 'NTUSER.DAT') -Destination (Join-Path $freshProfile 'NTUSER.DAT')
        New-Item -Path $freshProfileKey | Out-Null
        New-ItemProperty -LiteralPath $freshProfileKey -Name ProfileImagePath -PropertyType ExpandString -Value $freshProfile | Out-Null
        foreach($property in @('Flags','State','RefCount')) { New-ItemProperty -LiteralPath $freshProfileKey -Name $property -PropertyType DWord -Value 0 | Out-Null }
        $freshSidValue=New-Object Security.Principal.SecurityIdentifier($freshSid)
        $freshSidBytes=New-Object byte[] $freshSidValue.BinaryLength
        $freshSidValue.GetBinaryForm($freshSidBytes,0)
        New-ItemProperty -LiteralPath $freshProfileKey -Name Sid -PropertyType Binary -Value $freshSidBytes | Out-Null
        $unloaded=Get-CimInstance Win32_UserProfile -Filter "SID='$freshSid'"
        if(-not $unloaded -or $unloaded.Loaded -or $unloaded.LocalPath -ne $freshProfile) { throw 'The synthetic Windows profile fixture must be registered and genuinely unloaded' }
        Manage remove
        if((Get-Service -Name $freshName -ErrorAction SilentlyContinue) -or (Get-CimInstance Win32_UserProfile -Filter "SID='$freshSid'") -or (Test-Path -LiteralPath $freshProfile) -or (Test-Path -LiteralPath $freshProfileKey) -or (Test-Path -LiteralPath (Join-Path $freshData 'service/windows-acl-journal.json')) -or (Test-Path -LiteralPath (Join-Path $freshData 'service/windows-operation.lock'))) { throw 'Synthetic unloaded profile removal left managed Windows references' }
        Manage remove
        Write-Host 'Verified: actual DeleteProfileW completely removed a separate synthetic, unloaded private profile and its native service/ACL/journal references.'
    } finally { $request=$originalRequest }
    if ($PermissionsOnly) { Write-Output 'PASS: Native Windows ACL journal, historical paths, preexisting permissions, data preservation, native pending-profile handling and synthetic unloaded-profile cleanup' }
    else { Write-Output 'PASS: Windows install, scoped controls, named-pipe authentication, Start/Stop, before-login startup, historical ACL cleanup, preexisting permission/data preservation, native pending-profile handling and synthetic unloaded-profile cleanup' }
} finally {
    if ($service) { $service.Dispose() }
    if (Get-Service -Name $name -ErrorAction SilentlyContinue) { Manage remove }
    Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue
}
