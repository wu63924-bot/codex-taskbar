param([string]$Exe="$PSScriptRoot\..\target\release\codex-taskbar.exe")
$ErrorActionPreference='Stop'
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class RecoveryTest {
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern IntPtr FindWindow(string cls,string title);
 [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr hwnd,uint msg,IntPtr wp,IntPtr lp);
}
'@
if([RecoveryTest]::FindWindow('CodexTaskbar.Window','Codex Taskbar') -ne [IntPtr]::Zero){throw 'Exit existing monitor before recovery test'}
$taskFolder=Join-Path $PSScriptRoot ('..\target\recovery-'+[Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $taskFolder | Out-Null
$taskFolder=(Resolve-Path $taskFolder).Path
$taskNames=@('CODEX_TASKBAR_CLI','LOCALAPPDATA','TASKBAR_FIXTURE_CASE','TASKBAR_FIXTURE_LOG','TASKBAR_FIXTURE_RECOVERY_FILE')
$taskSaved=@{};foreach($name in $taskNames){$taskSaved[$name]=[Environment]::GetEnvironmentVariable($name,'Process')}
try {
 & "$env:USERPROFILE\.cargo\bin\rustc.exe" "$PSScriptRoot\rpc-fixture.rs" -o "$PSScriptRoot\..\target\rpc-fixture.exe"
 if($LASTEXITCODE -ne 0){throw 'Fixture compilation failed'}
 $env:CODEX_TASKBAR_CLI=(Resolve-Path "$PSScriptRoot\..\target\rpc-fixture.exe").Path
 $env:LOCALAPPDATA=$taskFolder
 $env:TASKBAR_FIXTURE_CASE='recover'
 $env:TASKBAR_FIXTURE_LOG=Join-Path $taskFolder 'rpc.log'
 $env:TASKBAR_FIXTURE_RECOVERY_FILE=Join-Path $taskFolder 'failed-once'
 $taskProcess=Start-Process -FilePath (Resolve-Path $Exe).Path -WindowStyle Hidden -PassThru
 Start-Sleep -Seconds 5
 $taskLog=Join-Path $taskFolder 'CodexTaskbar\log.txt'
 $initial=Get-Content $taskLog -Raw
 if($initial -notmatch 'delay_seconds=60' -or $initial -notmatch 'method=account/rateLimits/read'){throw 'Failure diagnostics/backoff missing'}
 if(@(Get-Content $env:TASKBAR_FIXTURE_LOG | Where-Object {$_ -eq 'quota'}).Count -ne 1){throw 'Unexpected early retry'}
 'Initial failure and no immediate retry: Pass'
 Start-Sleep -Seconds 58
 $taskCache=Join-Path $taskFolder 'CodexTaskbar\cache.json'
 $deadline=[DateTime]::UtcNow.AddSeconds(10)
 while(!(Test-Path $taskCache) -and [DateTime]::UtcNow -lt $deadline){Start-Sleep -Milliseconds 200}
 $data=Get-Content $taskCache -Raw | ConvertFrom-Json
 if($data.snapshot.five_hour.remaining -ne 73){throw 'Recovery quota incorrect'}
 $result=Get-Content $taskLog -Raw
 if($result -notmatch 'quota_recovered'){throw 'Recovery transition missing'}
 if($result -match 'SECRET_TOKEN|fixture@example'){throw 'Sensitive data leaked'}
 if(@(Get-Content $env:TASKBAR_FIXTURE_LOG | Where-Object {$_ -eq 'quota'}).Count -ne 2){throw 'Unexpected retry count'}
 'Automatic recovery after 60-second backoff and sanitized logs: Pass'
} finally {
 if($taskProcess -and !$taskProcess.HasExited){
  $window=[RecoveryTest]::FindWindow('CodexTaskbar.Window','Codex Taskbar')
  [void][RecoveryTest]::PostMessage($window,0x10,[IntPtr]::Zero,[IntPtr]::Zero)
  if(!$taskProcess.WaitForExit(5000)){$taskProcess.Kill()}
 }
 foreach($name in $taskNames){[Environment]::SetEnvironmentVariable($name,$taskSaved[$name],'Process')}
}
