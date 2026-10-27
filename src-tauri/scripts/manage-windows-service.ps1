# Invoked by Llama Deck, with a base64 JSON request. Never accepts a password.
# Install/remove/startup-type changes run under the Windows UAC consent dialog;
# normal Start/Stop use the service's scoped DACL instead.
param([Parameter(Mandatory=$true)][string]$RequestBase64)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$request = [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($RequestBase64)) | ConvertFrom-Json
function Invoke-Sc([string[]]$ScArguments) {
    $output = & "$env:SystemRoot\System32\sc.exe" @ScArguments 2>&1
    if ($LASTEXITCODE -ne 0) { throw ($output -join "`n") }
}
# The journal records only rights added for this installation's virtual SID.
# It never stores or restores another account's ACL, ownership or inheritance.
# Write-ahead entries make interrupted setup/removal safe to retry, and retain
# paths removed from the model configuration until their grants are cleaned up.
function Assert-PlainPath([string]$Path) {
    if (-not [IO.Path]::IsPathRooted($Path) -or $Path -match '["\r\n]' -or $Path.StartsWith('\\')) { throw 'Runner permission paths must be local absolute paths' }
    $pathItem = Get-Item -Force -LiteralPath $Path -ErrorAction SilentlyContinue
    if (-not $pathItem) { return }
    while ($pathItem) {
        if ($pathItem.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Runner permission paths must not cross Windows reparse points: $Path" }
        $parent = [IO.Path]::GetDirectoryName($pathItem.FullName.TrimEnd('\'))
        if (-not $parent -or $parent -eq $pathItem.FullName) { break }
        $pathItem = Get-Item -Force -LiteralPath $parent -ErrorAction Stop
    }
}
function Get-GrantMasks($Acl, [string]$Sid) {
    $masks = @{}
    foreach ($rule in $Acl.GetAccessRules($true, $false, [Security.Principal.SecurityIdentifier])) {
        if ($rule.IdentityReference.Value -ne $Sid -or $rule.AccessControlType -ne 'Allow') { continue }
        $key = '{0}:{1}' -f [int]$rule.InheritanceFlags, [int]$rule.PropagationFlags
        $masks[$key] = [int64]$masks[$key] -bor [int64]$rule.FileSystemRights
    }
    return $masks
}
function New-Journal {
    return @{ version=1; name=$name; ownerSid=$ownerSid; serviceSid=$serviceSid; registrationRemoved=$false; grants=@(); writableRoots=@(); protectedPaths=@() }
}
function Read-Journal {
    Assert-PlainPath $journalPath
    if (-not (Test-Path -LiteralPath $journalPath)) { return New-Journal }
    if ((Get-Item -LiteralPath $journalPath).Length -gt 2097152) { throw 'Runner permission journal is too large; existing permissions were retained' }
    $value = [IO.File]::ReadAllText($journalPath) | ConvertFrom-Json
    if ($value.version -ne 1 -or $value.name -ne $name -or $value.ownerSid -ne $ownerSid -or $value.serviceSid -ne $serviceSid -or @($value.grants).Count -gt 16384) { throw 'Runner permission journal identity is invalid; existing permissions were retained' }
    if($null -ne $value.registrationRemoved -and $value.registrationRemoved -isnot [bool]) { throw 'Runner cleanup progress is invalid; existing permissions were retained' }
    $grants = @()
    foreach ($entry in @($value.grants)) {
        if (-not $entry.path -or $entry.inheritance -notin @(0,1,2,3) -or $entry.propagation -notin @(0,1,2,3) -or [int64]$entry.mask -le 0 -or [int64]$entry.mask -gt 2032127 -or [int64]$entry.after -lt 0 -or [int64]$entry.after -gt 2032127) { throw 'Runner permission journal entry is invalid; existing permissions were retained' }
        $grants += @{ path=[string]$entry.path; inheritance=[int]$entry.inheritance; propagation=[int]$entry.propagation; mask=[int64]$entry.mask; after=[int64]$entry.after }
    }
    $roots=@($value.writableRoots | Where-Object { $_ })
    if ($roots.Count -gt 16384) { throw 'Runner writable-path journal is invalid' }
    foreach($root in $roots) { if($root -isnot [string] -or -not [IO.Path]::IsPathRooted($root)) { throw 'Runner writable-path journal contains an invalid path' } }
    $protected=@($value.protectedPaths | Where-Object { $_ }) + @($roots) + @($grants | ForEach-Object { $_.path })
    $protected=@($protected | Sort-Object -Unique)
    if($protected.Count -gt 16384) { throw 'Runner protected-path journal is invalid' }
    foreach($path in $protected) { if($path -isnot [string] -or -not [IO.Path]::IsPathRooted($path)) { throw 'Runner protected-path journal contains an invalid path' } }
    return @{ version=1; name=$name; ownerSid=$ownerSid; serviceSid=$serviceSid; registrationRemoved=($value.registrationRemoved -eq $true); grants=$grants; writableRoots=$roots; protectedPaths=$protected }
}
function Save-Journal {
    Assert-PlainPath ([IO.Path]::GetDirectoryName($journalPath))
    if (-not (Test-Path -LiteralPath ([IO.Path]::GetDirectoryName($journalPath)))) { throw 'The app must prepare its private service folder before installing before-login startup' }
    $temporary = $journalPath + '.' + [Guid]::NewGuid().ToString('N') + '.tmp'
    try {
        $bytes = [Text.Encoding]::UTF8.GetBytes(($script:journal | ConvertTo-Json -Depth 8 -Compress))
        if ($bytes.Length -gt 2097152 -or @($script:journal.grants).Count -gt 16384 -or @($script:journal.writableRoots).Count -gt 16384 -or @($script:journal.protectedPaths).Count -gt 16384) { throw 'Too many runner permission records; no further permissions were applied' }
        $stream = New-Object IO.FileStream($temporary, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None, 4096, [IO.FileOptions]::WriteThrough)
        try { $stream.Write($bytes, 0, $bytes.Length); $stream.Flush($true) } finally { $stream.Dispose() }
        if (Test-Path -LiteralPath $journalPath) { [IO.File]::Replace($temporary, $journalPath, [NullString]::Value) } else { [IO.File]::Move($temporary, $journalPath) }
    } finally { if (Test-Path -LiteralPath $temporary) { Remove-Item -Force -LiteralPath $temporary } }
}
function Add-PathAccess([string]$Path, [string]$Sid, [string]$Permission) {
    if (-not (Test-Path -LiteralPath $Path)) { return }
    Assert-PlainPath $Path
    $item = Get-Item -Force -LiteralPath $Path
    $acl = Get-Acl -LiteralPath $Path
    if($script:journal.protectedPaths -notcontains $item.FullName) {
        $script:journal.protectedPaths += $item.FullName
        Save-Journal
    }
    $identity = New-Object Security.Principal.SecurityIdentifier($Sid)
    if ($Permission -eq 'Modify' -and $script:journal.writableRoots -notcontains $item.FullName) {
        $script:journal.writableRoots += $item.FullName
        Save-Journal
    }
    $needed = [Security.AccessControl.FileSystemRights]$Permission
    # Do not rewrite existing Program Files or administrator-managed ACLs on
    # ordinary Start when the account already has the required access.
    foreach ($existingRule in $acl.GetAccessRules($true, $true, [Security.Principal.SecurityIdentifier])) {
        $inheritedByChildren = -not $item.PSIsContainer -or (($existingRule.InheritanceFlags -band [Security.AccessControl.InheritanceFlags]'ContainerInherit,ObjectInherit') -eq [Security.AccessControl.InheritanceFlags]'ContainerInherit,ObjectInherit')
        if ($existingRule.IdentityReference.Value -eq $Sid -and $existingRule.AccessControlType -eq 'Allow' -and (($existingRule.FileSystemRights -band $needed) -eq $needed) -and $inheritedByChildren) { return }
    }
    if ($Permission -eq 'Modify' -and $acl.GetOwner([Security.Principal.SecurityIdentifier]).Value -ne $ownerSid) { throw "Choose a writable data/download folder owned by your Windows account: $Path" }
    $before = Get-GrantMasks $acl $Sid
    if ($item.PSIsContainer) { $rule = New-Object Security.AccessControl.FileSystemAccessRule($identity, $Permission, 'ContainerInherit,ObjectInherit', 'None', 'Allow') }
    else { $rule = New-Object Security.AccessControl.FileSystemAccessRule($identity, $Permission, 'Allow') }
    # AddAccessRule preserves preexisting explicit grants for this SID. The old
    # SetAccessRule replaced them and made exact uninstall restoration impossible.
    $acl.AddAccessRule($rule)
    $after = Get-GrantMasks $acl $Sid
    foreach ($key in $after.Keys) {
        $added = [int64]$after[$key] -band (-bnot [int64]$before[$key])
        if ($added -eq 0) { continue }
        $flags = $key.Split(':')
        $script:journal.grants += @{ path=$item.FullName; inheritance=[int]$flags[0]; propagation=[int]$flags[1]; mask=$added; after=[int64]$after[$key] }
    }
    Save-Journal
    Set-Acl -LiteralPath $Path -AclObject $acl
}
function Undo-RecordedGrant($Entry) {
    if (-not (Test-Path -LiteralPath $Entry.path)) { return }
    Assert-PlainPath $Entry.path
    $acl = Get-Acl -LiteralPath $Entry.path
    $descriptor = New-Object Security.AccessControl.RawSecurityDescriptor($acl.GetSecurityDescriptorBinaryForm(), 0)
    $rawFlags = 0
    if ($Entry.inheritance -band 1) { $rawFlags = $rawFlags -bor 2 }
    if ($Entry.inheritance -band 2) { $rawFlags = $rawFlags -bor 1 }
    if ($Entry.propagation -band 1) { $rawFlags = $rawFlags -bor 4 }
    if ($Entry.propagation -band 2) { $rawFlags = $rawFlags -bor 8 }
    for ($index=$descriptor.DiscretionaryAcl.Count-1; $index -ge 0; $index--) {
        $ace=$descriptor.DiscretionaryAcl[$index]
        if ($ace -isnot [Security.AccessControl.CommonAce] -or $ace.SecurityIdentifier.Value -ne $serviceSid -or $ace.AceQualifier -ne 'AccessAllowed' -or [int]$ace.AceFlags -ne $rawFlags) { continue }
        # A raw ACE keeps its precise remaining mask: FileSystemAccessRule's
        # constructor otherwise silently adds Synchronize even during removal.
        $mask = [int64]$ace.AccessMask -band (-bnot [int64]$Entry.mask)
        # A later manually added Allow mask can coalesce with ours. Preserve
        # its Synchronize bit when a new non-app right proves that mutation;
        # ordinary uninstall still restores an original raw mask exactly.
        if ($Entry.after -gt 0 -and ($ace.AccessMask -band (-bnot [int64]$Entry.after)) -ne 0 -and ($ace.AccessMask -band 1048576) -ne 0) { $mask=$mask -bor 1048576 }
        if ($mask -eq 0) { $descriptor.DiscretionaryAcl.RemoveAce($index) } else { $ace.AccessMask=[int]$mask }
    }
    $bytes=New-Object byte[] $descriptor.BinaryLength
    $descriptor.GetBinaryForm($bytes, 0)
    $acl.SetSecurityDescriptorBinaryForm($bytes, [Security.AccessControl.AccessControlSections]::Access)
    Set-Acl -LiteralPath $Entry.path -AclObject $acl
}
function Undo-Journal {
    while (@($script:journal.grants).Count -gt 0) {
        $last = $script:journal.grants.Count - 1
        Undo-RecordedGrant $script:journal.grants[$last]
        if ($last -eq 0) { $script:journal.grants=@() } else { $script:journal.grants=@($script:journal.grants[0..($last-1)]) }
        Save-Journal
    }
}
function Add-LegacyCleanup([string]$Path) {
    if (-not (Test-Path -LiteralPath $Path)) { return }
    Assert-PlainPath $Path
    $full=(Get-Item -LiteralPath $Path).FullName
    if($script:journal.protectedPaths -notcontains $full) { $script:journal.protectedPaths += $full }
    $acl = Get-Acl -LiteralPath $Path
    foreach ($rule in $acl.GetAccessRules($true, $false, [Security.Principal.SecurityIdentifier])) {
        if ($rule.IdentityReference.Value -eq $serviceSid -and $rule.AccessControlType -eq 'Allow') {
            # Releases before the journal used this deterministic, app-specific
            # SID exclusively. Restrict migration to explicit grants on the
            # known app/data/model paths, never other users or inherited ACLs.
            $script:journal.grants += @{ path=(Get-Item -LiteralPath $Path).FullName; inheritance=[int]$rule.InheritanceFlags; propagation=[int]$rule.PropagationFlags; mask=[int64]$rule.FileSystemRights; after=[int64]$rule.FileSystemRights }
        }
    }
}
function Enable-OwnershipRestore {
    if ('LlamaDeckOwnershipRestore' -as [type]) { return }
    Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;
public static class LlamaDeckOwnershipRestore {
    [StructLayout(LayoutKind.Sequential)] struct Luid { public uint Low; public int High; }
    [StructLayout(LayoutKind.Sequential)] struct Privilege { public uint Count; public Luid Id; public uint Attributes; }
    [DllImport("kernel32.dll")] static extern IntPtr GetCurrentProcess();
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr value);
    [DllImport("advapi32.dll", SetLastError=true)] static extern bool OpenProcessToken(IntPtr process, uint access, out IntPtr token);
    [DllImport("advapi32.dll", CharSet=CharSet.Unicode, SetLastError=true)] static extern bool LookupPrivilegeValue(string system, string name, out Luid value);
    [DllImport("userenv.dll", CharSet=CharSet.Unicode, SetLastError=true)] static extern bool DeleteProfile(string sid, string path, string computer);
    [DllImport("advapi32.dll", SetLastError=true)] static extern bool AdjustTokenPrivileges(IntPtr token, bool all, ref Privilege value, uint size, IntPtr previous, IntPtr returned);
    public static void Enable() {
        IntPtr token;
        if(!OpenProcessToken(GetCurrentProcess(), 0x28, out token)) throw new Win32Exception(Marshal.GetLastWin32Error());
        try {
            foreach(string name in new [] { "SeRestorePrivilege", "SeBackupPrivilege" }) {
                Luid id;
                if(!LookupPrivilegeValue(null, name, out id)) throw new Win32Exception(Marshal.GetLastWin32Error());
                var value=new Privilege {Count=1, Id=id, Attributes=2};
                if(!AdjustTokenPrivileges(token, false, ref value, 0, IntPtr.Zero, IntPtr.Zero)) throw new Win32Exception(Marshal.GetLastWin32Error());
                int error=Marshal.GetLastWin32Error();
                if(error != 0) throw new Win32Exception(error);
            }
        } finally {CloseHandle(token);}
    }
    public static void DeletePrivateProfile(string sid, string path) {
        if(!System.Text.RegularExpressions.Regex.IsMatch(sid, "^S-1-5-80-(?:[0-9]+-){4}[0-9]+$")) throw new ArgumentException("Invalid private service profile");
        if(!DeleteProfile(sid, path, null)) {
            int error=Marshal.GetLastWin32Error();
            throw new Win32Exception(error, "Windows could not delete the stopped runner's private service profile (Win32 " + error + ": " + new Win32Exception(error).Message + ")");
        }
    }
}
'@
    # A UAC credential prompt may authorize a different administrator. Restore
    # ownership to the original controller SID, never to that administrator.
    [LlamaDeckOwnershipRestore]::Enable()
}
function Restore-ServiceOwnedFiles {
    $roots=@($data) + @($script:journal.writableRoots) + @($request.writePaths)
    $pending=New-Object 'Collections.Generic.Queue[string]'
    $seen=New-Object 'Collections.Generic.HashSet[string]' ([StringComparer]::OrdinalIgnoreCase)
    foreach($root in $roots) { if($root -and (Test-Path -LiteralPath $root)) { Assert-PlainPath $root; $pending.Enqueue([IO.Path]::GetFullPath($root)) } }
    $restoreEnabled=$false
    while($pending.Count -gt 0) {
        $path=$pending.Dequeue()
        if(-not $seen.Add($path)) { continue }
        $item=Get-Item -Force -LiteralPath $path
        # Never traverse junctions/symlinks into unrelated model or data trees.
        if($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { continue }
        $acl=Get-Acl -LiteralPath $path
        if($acl.GetOwner([Security.Principal.SecurityIdentifier]).Value -eq $serviceSid) {
            if(-not $restoreEnabled) { Enable-OwnershipRestore; $restoreEnabled=$true }
            $acl.SetOwner((New-Object Security.Principal.SecurityIdentifier($ownerSid)))
            Set-Acl -LiteralPath $path -AclObject $acl
        }
        if($item.PSIsContainer) {
            foreach($child in Get-ChildItem -Force -LiteralPath $path) {
                if(-not ($child.Attributes -band [IO.FileAttributes]::ReparsePoint)) { $pending.Enqueue($child.FullName) }
            }
        }
    }
}
function Resolve-LocalLinkTarget([string]$Target, [string]$Parent) {
    if(-not $Target) { return $null }
    if($Target.StartsWith('\??\') -or $Target.StartsWith('\\?\')) {
        $Target=$Target.Substring(4)
        # Extended UNC/object namespace paths must never become apparently
        # relative after prefix removal. Accept only an absolute DOS drive.
        if($Target -notmatch '^[A-Za-z]:[\\/]') { return $null }
    } elseif($Target.StartsWith('\') -or $Target.StartsWith('/') -or ($Target -match '^[A-Za-z]:' -and $Target -notmatch '^[A-Za-z]:[\\/]')) { return $null }
    if(-not [IO.Path]::IsPathRooted($Target)) { $Target=Join-Path $Parent $Target }
    return [IO.Path]::GetFullPath($Target).TrimEnd('\')
}
function Test-DefaultProfileCopy([IO.FileInfo]$File, [string]$Relative) {
    # SCM initializes a service profile from Windows' configured Default user
    # template. Image vendors may add ordinary files there (for example CI
    # tool configuration). A byte-identical copy is generated scaffolding;
    # changed/unrecognized payload and model formats remain protected.
    if($File.Extension -match '^\.(?:gguf|safetensors|pt|pth|onnx|pkl)$') { return $false }
    # .bin is a generic extension, not a reliable model discriminator. Like
    # every other candidate it needs exact relative-path/length/SHA256 equality
    # with the untouched Default template; new or changed payload stays intact.
    $default=(Get-ItemProperty -LiteralPath 'Registry::HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList' -Name Default -ErrorAction Stop).Default
    $default=[Environment]::ExpandEnvironmentVariables([string]$default)
    if(-not $default -or -not [IO.Path]::IsPathRooted($default)) { return $false }
    $original=Join-Path $default $Relative
    if(-not (Test-Path -LiteralPath $original -PathType Leaf)) { return $false }
    $default=[IO.Path]::GetFullPath($default).TrimEnd('\')
    Assert-PlainPath $default
    $source=$null
    for($hop=0; $hop -lt 16; $hop++) {
        # Profile creation may materialize a template's file symlink (for
        # example a tool alias). Resolve only the template leaf, within its
        # exact Default tree; never traverse directory or external links.
        Assert-PlainPath ([IO.Path]::GetDirectoryName($original))
        $source=Get-Item -Force -LiteralPath $original
        if($source.PSIsContainer) { return $false }
        if(-not ($source.Attributes -band [IO.FileAttributes]::ReparsePoint)) { break }
        if($source.LinkType -ne 'SymbolicLink' -or @($source.Target).Count -ne 1) { return $false }
        $target=[string]@($source.Target)[0]
        $target=Resolve-LocalLinkTarget $target ([IO.Path]::GetDirectoryName($original))
        if(-not $target -or -not $target.StartsWith($default+'\', [StringComparison]::OrdinalIgnoreCase)) { return $false }
        $original=$target
        $source=$null
    }
    if(-not $source -or ($source.Attributes -band [IO.FileAttributes]::ReparsePoint) -or $source.Length -ne $File.Length) { return $false }
    return (Get-FileHash -LiteralPath $source.FullName -Algorithm SHA256).Hash -eq (Get-FileHash -LiteralPath $File.FullName -Algorithm SHA256).Hash
}
function Get-InternalLinkTarget($Entry, [string]$Root) {
    if($Entry.LinkType -notin @('Junction','SymbolicLink') -or @($Entry.Target).Count -ne 1) { return $null }
    $target=[string]@($Entry.Target)[0]
    $target=Resolve-LocalLinkTarget $target ([IO.Path]::GetDirectoryName($Entry.FullName))
    if(-not $target) { return $null }
    $Root=[IO.Path]::GetFullPath($Root).TrimEnd('\')
    if(-not $target.StartsWith($Root+'\', [StringComparison]::OrdinalIgnoreCase)) { return $null }
    return $target.Substring($Root.Length+1)
}
function Test-DefaultProfileLink($Entry, [string]$Relative, [string]$ProfileTarget) {
    $default=(Get-ItemProperty -LiteralPath 'Registry::HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList' -Name Default -ErrorAction Stop).Default
    $default=[Environment]::ExpandEnvironmentVariables([string]$default)
    if(-not $default -or -not [IO.Path]::IsPathRooted($default)) { return $false }
    $default=[IO.Path]::GetFullPath($default).TrimEnd('\')
    Assert-PlainPath $default
    $original=Join-Path $default $Relative
    Assert-PlainPath ([IO.Path]::GetDirectoryName($original))
    $source=Get-Item -Force -LiteralPath $original -ErrorAction SilentlyContinue
    if(-not $source) { return $false }
    if(-not ($source.Attributes -band [IO.FileAttributes]::ReparsePoint) -or $source.LinkType -ne $Entry.LinkType) { return $false }
    $sourceTarget=Get-InternalLinkTarget $source $default
    # Both are links to the same relative place within their own profile root.
    # Neither link is followed; a changed or external target is never accepted.
    return $sourceTarget -and $sourceTarget.Equals($ProfileTarget,[StringComparison]::OrdinalIgnoreCase)
}
function Remove-ServiceProfile {
    # SCM can create a profile for its virtual account, but it is not a SAM
    # user account. Use Windows' profile provider only for this exact private
    # service SID, never delete a similarly named user or an arbitrary folder.
    $expected = [IO.Path]::GetFullPath((Join-Path "$env:SystemRoot\ServiceProfiles" $name)).TrimEnd('\')
    $profile = Get-CimInstance Win32_UserProfile -Filter "SID='$serviceSid'" -ErrorAction Stop
    if (-not $profile) {
        # A failed Windows deletion may already have removed the provider's
        # registration while leaving a locked directory/hive. A retry must not
        # mistake that partial state for complete cleanup.
        $hive=(Test-Path -LiteralPath "Registry::HKEY_USERS\$serviceSid") -or (Test-Path -LiteralPath "Registry::HKEY_USERS\${serviceSid}_Classes")
        $registered=Test-Path -LiteralPath "Registry::HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList\$serviceSid"
        if(-not $hive -and -not $registered -and -not (Test-Path -LiteralPath $expected)) { return }
        $profile=[pscustomobject]@{LocalPath=$expected; Loaded=$hive; RefCount=$null}
    }
    $deadline = [DateTime]::UtcNow.AddSeconds(15)
    while ($profile.Loaded -and [DateTime]::UtcNow -lt $deadline) {
        Start-Sleep -Milliseconds 150
        $updated = Get-CimInstance Win32_UserProfile -Filter "SID='$serviceSid'" -ErrorAction Stop
        if ($updated) { $profile=$updated }
        else { $profile.Loaded=(Test-Path -LiteralPath "Registry::HKEY_USERS\$serviceSid") -or (Test-Path -LiteralPath "Registry::HKEY_USERS\${serviceSid}_Classes") }
    }
    $profilePath = [IO.Path]::GetFullPath([string]$profile.LocalPath).TrimEnd('\')
    if (-not $profilePath.Equals($expected, [StringComparison]::OrdinalIgnoreCase)) { throw "The runner's Windows profile uses an unexpected location; it was preserved: $profilePath" }
    Assert-PlainPath $profilePath
    $protected = @($data, [string]$request.resources, [string]$request.executable) + @($request.readPaths) + @($request.writePaths) + @($script:journal.grants | ForEach-Object { $_.path }) + @($script:journal.protectedPaths) + @($script:journal.writableRoots)
    foreach ($path in $protected) {
        if (-not $path) { continue }
        $full = [IO.Path]::GetFullPath([string]$path).TrimEnd('\')
        if ($full.Equals($profilePath, [StringComparison]::OrdinalIgnoreCase) -or $full.StartsWith($profilePath+'\', [StringComparison]::OrdinalIgnoreCase)) { throw "A model or data path uses the runner's Windows profile; it was preserved: $profilePath" }
    }
    if (Test-Path -LiteralPath $profilePath) {
        $pending=New-Object 'Collections.Generic.Queue[string]'
        $pending.Enqueue($profilePath)
        while($pending.Count -gt 0) {
            foreach ($entry in Get-ChildItem -Force -LiteralPath $pending.Dequeue()) {
                $relative=$entry.FullName.Substring($profilePath.Length+1)
                if($entry.Attributes -band [IO.FileAttributes]::ReparsePoint) {
                    # Default Windows profiles include compatibility junctions
                    # such as Application Data -> AppData/Roaming. Accept only
                    # known scaffold names pointing within this exact private
                    # profile, and never traverse the link during validation.
                    $target=Get-InternalLinkTarget $entry $profilePath
                    if(-not $target) { throw "The runner profile links to data outside its directory or uses an unfamiliar link; all files were preserved: $($entry.FullName)" }
                    $known=$entry.LinkType -eq 'Junction' -and $relative -match '^(?:Application Data|Cookies|Local Settings|My Documents|NetHood|PrintHood|Recent|SendTo|Start Menu|Templates|AppData\\Local\\(?:Application Data|History|Temporary Internet Files)|Documents\\(?:My Music|My Pictures|My Videos))$'
                    if(-not $known -and -not (Test-DefaultProfileLink $entry $relative $target)) { throw "The runner profile contains a link that differs from its Windows template; its files were preserved: $($entry.FullName)" }
                    continue
                }
                Assert-PlainPath $entry.FullName
                if ($entry.PSIsContainer) { $pending.Enqueue($entry.FullName); continue }
                # Generated registry hives/logs are OS scaffolding, not model
                # data. Any unfamiliar payload remains untouched.
                if ($relative -notmatch '^(?:NTUSER\.INI|NTUSER\.DAT(?:\.LOG[12]?)?|NTUSER\.DAT\{[0-9a-f-]+\}\.(?:TM\.blf|TMContainer[0-9]+\.regtrans-ms)|AppData\\Local\\Microsoft\\Windows\\UsrClass\.dat(?:\.LOG[12]?|\{[0-9a-f-]+\}\.(?:TM\.blf|TMContainer[0-9]+\.regtrans-ms))?)$' -and -not (Test-DefaultProfileCopy $entry $relative)) { throw "The runner profile contains files that may be user data; all files were preserved: $($entry.FullName)" }
            }
        }
    }
    # SCM may keep a profile marked Loaded after its service was deleted. Use
    # the documented profile lifecycle API directly; that flag is diagnostic,
    # not a reason to manipulate registry handles owned by Windows. Never force
    # an unload or close another process' handles when Windows refuses removal.
    Enable-OwnershipRestore
    try { [LlamaDeckOwnershipRestore]::DeletePrivateProfile($serviceSid,$profilePath) }
    catch { throw "Private runner profile cleanup is incomplete (Loaded=$($profile.Loaded), RefCount=$($profile.RefCount)). $($_.Exception.Message). Its permission journal was retained for a safe retry" }
    if ((Get-CimInstance Win32_UserProfile -Filter "SID='$serviceSid'" -ErrorAction Stop) -or
        (Test-Path -LiteralPath $profilePath) -or
        (Test-Path -LiteralPath "Registry::HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList\$serviceSid") -or
        (Test-Path -LiteralPath "Registry::HKEY_USERS\$serviceSid") -or
        (Test-Path -LiteralPath "Registry::HKEY_USERS\${serviceSid}_Classes")) { throw 'Windows did not confirm complete removal of the generated runner profile; its permission journal was retained for a safe retry' }
}
function Get-ServiceSid([string]$Name) {
    $output = & "$env:SystemRoot\System32\sc.exe" showsid $Name
    if ($LASTEXITCODE -ne 0) { throw 'Cannot determine the app-specific Windows service identity' }
    $match = [Regex]::Match(($output -join "`n"), 'S-1-5-80-(?:[0-9]+-){4}[0-9]+')
    if (-not $match.Success) { throw 'Windows returned an invalid service identity' }
    return $match.Value
}
$name = [string]$request.name
if ($name -notmatch '^LlamaDeck-[a-f0-9]{24}$') { throw 'Invalid Llama Deck service identity' }
$ownerSid = [string]$request.ownerSid
if ($ownerSid -notmatch '^S-1-5-21-(\d+-){3}\d+$' -and $ownerSid -notmatch '^S-1-12-1-(\d+-){3}\d+$') { throw 'The controller must be a local, domain or Microsoft Entra user account' }
$action = [string]$request.action
$data = [string]$request.dataDir
Assert-PlainPath $data
$journalPath = Join-Path $data 'service/windows-acl-journal.json'
# FileShare.None serializes GUI, service-access synchronization and an earlier
# elevated helper that may outlive the desktop's timeout. No privileged broker
# or global cross-session mutex is needed; the controlling user owns this path.
$operationLockPath=Join-Path $data 'service/windows-operation.lock'
Assert-PlainPath ([IO.Path]::GetDirectoryName($operationLockPath))
Assert-PlainPath $operationLockPath
try { $operationLock=[IO.File]::Open($operationLockPath,[IO.FileMode]::OpenOrCreate,[IO.FileAccess]::ReadWrite,[IO.FileShare]::None) }
catch { throw 'Another Windows runner setup or cleanup operation is still running. Wait for it to finish, then retry; no permissions were changed' }
$removeOperationLock=$false
try {
$service = Get-Service -Name $name -ErrorAction SilentlyContinue
$serviceSid = Get-ServiceSid $name
$journalExisted = Test-Path -LiteralPath $journalPath
$script:journal = Read-Journal
if ($action -eq 'access') {
    if (-not $service) { throw 'Install before-login startup before granting its model access' }
    $script:journal.registrationRemoved=$false
    Save-Journal
    Add-PathAccess $data $serviceSid 'Modify'
    Add-PathAccess ([string]$request.resources) $serviceSid 'ReadAndExecute'
    Add-PathAccess ([string]$request.executable) $serviceSid 'ReadAndExecute'
    foreach ($path in $request.readPaths) { Add-PathAccess ([string]$path) $serviceSid 'ReadAndExecute' }
    foreach ($path in $request.writePaths) { Add-PathAccess ([string]$path) $serviceSid 'Modify' }
    exit 0
}
$isAdmin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
if (-not $isAdmin) { throw 'Windows administrator approval is required for this service configuration change' }
if ($action -eq 'remove') {
    $wasInstalled=[bool]$service
    if ($service) {
        $native = Get-CimInstance Win32_Service -Filter "Name='$name'"
        if ($native.StartName -ne "NT SERVICE\$name") { throw 'Refusing to remove a service that uses a different Windows account' }
        if ($service.Status -ne 'Stopped') { Stop-Service -Name $name -Force; $service.WaitForStatus('Stopped', [TimeSpan]::FromSeconds(30)) }
        $service.Dispose(); $service=$null
    }
    if (-not $journalExisted -and $wasInstalled) {
        foreach ($path in @($data, [string]$request.resources, [string]$request.executable, [IO.Path]::GetDirectoryName([string]$request.executable)) + @($request.readPaths) + @($request.writePaths)) { Add-LegacyCleanup ([string]$path) }
        Save-Journal
    }
    Restore-ServiceOwnedFiles
    # Cleanup precedes DeleteService: if a protected path cannot be restored,
    # the app retains a discoverable installation and can retry the same switch.
    Undo-Journal
    $remaining = Get-Service -Name $name -ErrorAction SilentlyContinue
    if ($remaining) { $remaining.Dispose(); Invoke-Sc -ScArguments @('delete', $name) }
    $deleteDeadline=[DateTime]::UtcNow.AddSeconds(15)
    do {
        $pendingService=Get-Service -Name $name -ErrorAction SilentlyContinue
        if(-not $pendingService) { break }
        $pendingService.Dispose()
        if([DateTime]::UtcNow -ge $deleteDeadline) { throw 'Windows is still releasing the deleted runner service. Retry cleanup after closing other service-management windows' }
        Start-Sleep -Milliseconds 150
    } while($true)
    # Persist a separate committed boundary: the registration and all tracked
    # ACL deltas are gone, and no process still uses this private identity. A
    # later profile refusal must not put the app back into the deleted service.
    foreach($process in Get-CimInstance Win32_Process) {
        $owner=Invoke-CimMethod -InputObject $process -MethodName GetOwnerSid -ErrorAction SilentlyContinue
        if($owner.ReturnValue -eq 0 -and $owner.Sid -eq $serviceSid) { throw 'A runner service process is still exiting. Wait and retry removal; all profile files were preserved' }
    }
    if($script:journal.grants.Count -ne 0) { throw 'Runner permissions remain; cleanup cannot switch to desktop mode yet' }
    $script:journal.registrationRemoved=$true
    Save-Journal
    Remove-ServiceProfile
    if (Test-Path -LiteralPath $journalPath) { Remove-Item -Force -LiteralPath $journalPath }
    # Interrupted GUI shutdown may have left fixed-format helper/request files.
    # Only these app-owned ephemeral artifacts are eligible, never model/data
    # files or arbitrary contents of the service/data directory.
    foreach ($artifact in Get-ChildItem -Force -LiteralPath ([IO.Path]::GetDirectoryName($journalPath))) {
        if (($artifact.Name -match '^windows-(?:helper-[0-9a-f-]{36}\.ps1|request-[0-9a-f-]{36}\.json|result-[0-9a-f-]{36}\.txt)$' -or $artifact.Name -match '^windows-acl-journal\.json\.[0-9a-f]{32}\.tmp$') -and -not $artifact.PSIsContainer) {
            Assert-PlainPath $artifact.FullName
            Remove-Item -Force -LiteralPath $artifact.FullName
        }
    }
    $removeOperationLock=$true
    exit 0
}
if ($action -eq 'startup') {
    if (-not $service) { throw 'The runner service is not installed' }
    $script:journal.registrationRemoved=$false
    Save-Journal
    $startup = if ($request.enabled) { 'auto' } else { 'demand' }
    Invoke-Sc -ScArguments @('config', $name, 'start=', $startup)
    exit 0
}
if ($action -ne 'install') { throw 'Unknown Windows service operation' }
# Installation may repair the same account's known service, never replace a
# service owned by a different identity or start an arbitrary LocalSystem image.
$exe = [string]$request.executable
$data = [string]$request.dataDir
$resources = [string]$request.resources
foreach ($path in @($exe, $data, $resources)) {
    if (-not [IO.Path]::IsPathRooted($path) -or $path -match '["\r\n]') { throw 'Service paths must be absolute and must not contain quotation marks or newlines' }
    if (-not (Test-Path -LiteralPath $path)) { throw "A required runner path is unavailable: $path" }
}
$account = "NT SERVICE\$name"
$binaryPath = '"{0}" --headless --windows-service --service-name {1} --owner-sid {2} --data-dir "{3}" --resources "{4}"' -f $exe, $name, $ownerSid, $data.TrimEnd('\'), $resources.TrimEnd('\')
$created = $false
$existing = $null
$previousSddl = $null
$previousPrivileges = $null
# Even an installation whose paths already grant this SID needs an empty
# journal: its removal must not mistake those preexisting grants for legacy ones.
if (-not $journalExisted) {
    if ($service) {
        $legacy = Get-CimInstance Win32_Service -Filter "Name='$name'"
        if ($legacy.StartName -ne $account) { throw 'Refusing to adopt a service with a different account' }
        foreach ($path in @($data, $resources, $exe, [IO.Path]::GetDirectoryName($exe)) + @($request.readPaths) + @($request.writePaths)) { Add-LegacyCleanup ([string]$path) }
    }
    Save-Journal
}
$initialGrantCount = $script:journal.grants.Count
$script:journal.registrationRemoved=$false
Save-Journal
try {
    if ($service) {
        $existing = Get-CimInstance Win32_Service -Filter "Name='$name'"
        if ($existing.StartName -ne $account) { throw 'Refusing to replace a service that uses a different Windows account' }
        if ($service.Status -ne 'Stopped') { throw 'Stop the existing runner before repairing its installation' }
        $previousSddl = ((& "$env:SystemRoot\System32\sc.exe" sdshow $name) | Where-Object { $_ -match '^[OGDS]:' } | Select-Object -First 1)
        if ($LASTEXITCODE -ne 0 -or -not $previousSddl) { throw 'Cannot snapshot the runner service permissions before repair' }
        $privilegeOutput = & "$env:SystemRoot\System32\sc.exe" qprivs $name
        if ($LASTEXITCODE -ne 0) { throw 'Cannot snapshot the runner service privileges before repair' }
        $previousPrivileges = @([Regex]::Matches(($privilegeOutput -join "`n"), 'Se[A-Za-z]+Privilege') | ForEach-Object { $_.Value }) -join '/'
        if (-not $previousPrivileges) { throw 'The existing service privilege configuration is not recognized; repair was not started' }
        $changed = Invoke-CimMethod -InputObject $existing -MethodName Change -Arguments @{ PathName = $binaryPath; StartName = $account }
        if ($changed.ReturnValue -ne 0) { throw "Windows could not repair the runner service (code $($changed.ReturnValue))" }
    } else {
        # A virtual account requires a NULL password, not an empty credential.
        # Use the native API explicitly so no cmdlet can prompt for or persist
        # a personal account password, and paths retain their exact quoting.
        Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;
public static class LlamaDeckServiceInstaller {
    [DllImport("advapi32.dll", CharSet=CharSet.Unicode, SetLastError=true)]
    static extern IntPtr OpenSCManager(string machine, string database, uint access);
    [DllImport("advapi32.dll", CharSet=CharSet.Unicode, SetLastError=true)]
    static extern IntPtr CreateService(IntPtr manager, string name, string display, uint access, uint type, uint start, uint error, string path, string group, IntPtr tag, string dependencies, string account, string password);
    [DllImport("advapi32.dll")] static extern bool CloseServiceHandle(IntPtr handle);
    public static void Create(string name, string display, string path, string account) {
        IntPtr manager = OpenSCManager(null, null, 2);
        if(manager == IntPtr.Zero) throw new Win32Exception(Marshal.GetLastWin32Error());
        try {
            IntPtr service = CreateService(manager, name, display, 0xF01FF, 16, 3, 1, path, null, IntPtr.Zero, null, account, null);
            if(service == IntPtr.Zero) throw new Win32Exception(Marshal.GetLastWin32Error());
            CloseServiceHandle(service);
        } finally { CloseServiceHandle(manager); }
    }
}
'@
        [LlamaDeckServiceInstaller]::Create($name, "Llama Deck runner ($($name.Substring(10,6)))", $binaryPath, $account)
        $created = $true
    }
    Invoke-Sc -ScArguments @('sidtype', $name, 'unrestricted')
    # Inference never gets LocalSystem or service-token impersonation rights.
    Invoke-Sc -ScArguments @('privs', $name, 'SeChangeNotifyPrivilege')
    # Controller gets QueryConfig, QueryStatus, Start, Stop and ReadControl only.
    # In particular SERVICE_CHANGE_CONFIG is not delegated: it changes the image
    # and account, not only the before-login startup type.
    $sddl = 'D:(A;;CCDCLCSWRPWPDTLOCRSDRCWDWO;;;SY)(A;;CCDCLCSWRPWPDTLOCRSDRCWDWO;;;BA)(A;;CCLCRPWPRC;;;{0})' -f $ownerSid
    Invoke-Sc -ScArguments @('sdset', $name, $sddl)
    $serviceSid = Get-ServiceSid $name
    Add-PathAccess $data $serviceSid 'Modify'
    Add-PathAccess $resources $serviceSid 'ReadAndExecute'
    Add-PathAccess $exe $serviceSid 'ReadAndExecute'
    foreach ($path in $request.readPaths) { Add-PathAccess ([string]$path) $serviceSid 'ReadAndExecute' }
    foreach ($path in $request.writePaths) { Add-PathAccess ([string]$path) $serviceSid 'Modify' }
    # The Windows loader must also traverse the executable directory and read
    # runtime DLLs next to the app; no write permission is granted there.
    Add-PathAccess ([IO.Path]::GetDirectoryName($exe)) $serviceSid 'ReadAndExecute'
    if ($request.enabled) { Invoke-Sc -ScArguments @('config', $name, 'start=', 'auto') }
} catch {
    $originalError = $_
    try {
        if ($created) {
            Undo-Journal
            Invoke-Sc -ScArguments @('delete', $name)
            if (Test-Path -LiteralPath $journalPath) { Remove-Item -Force -LiteralPath $journalPath }
        } elseif ($existing -and $previousSddl -and $previousPrivileges) {
            while ($script:journal.grants.Count -gt $initialGrantCount) {
                $last=$script:journal.grants.Count-1
                Undo-RecordedGrant $script:journal.grants[$last]
                if ($last -eq 0) { $script:journal.grants=@() } else { $script:journal.grants=@($script:journal.grants[0..($last-1)]) }
                Save-Journal
            }
            $restored = Invoke-CimMethod -InputObject $existing -MethodName Change -Arguments @{ PathName = $existing.PathName; StartName = $existing.StartName }
            if ($restored.ReturnValue -ne 0) { throw "Cannot restore the previous runner image (code $($restored.ReturnValue))" }
            $previousStart = if ($existing.StartMode -eq 'Auto') { 'auto' } elseif ($existing.StartMode -eq 'Disabled') { 'disabled' } else { 'demand' }
            Invoke-Sc -ScArguments @('config', $name, 'start=', $previousStart)
            Invoke-Sc -ScArguments @('privs', $name, $previousPrivileges)
            Invoke-Sc -ScArguments @('sdset', $name, $previousSddl)
        } elseif (-not $journalExisted -and $script:journal.grants.Count -eq 0 -and (Test-Path -LiteralPath $journalPath)) {
            Remove-Item -Force -LiteralPath $journalPath
        }
    } catch {
        Write-Error -ErrorAction Continue "Runner setup failed and Windows could not confirm rollback: $($_.Exception.Message). Original error: $($originalError.Exception.Message)"
        exit 75
    }
    throw $originalError
}
# Installation intentionally does not call Start-Service.
} finally {
    $operationLock.Dispose()
    if($removeOperationLock) {
        # Delete only after releasing our handle. A concurrent operation opens
        # with FileShare.None and therefore prevents this deletion safely.
        try { [IO.File]::Delete($operationLockPath) } catch { }
    }
}
