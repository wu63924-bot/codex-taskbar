param([string]$Exe="$PSScriptRoot\..\target\release\codex-taskbar.exe")
$ErrorActionPreference='Stop'
Add-Type @'
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class InteractionTest {
 public delegate bool EnumCallback(IntPtr hwnd,IntPtr param);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern IntPtr FindWindow(string cls,string title);
 [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr hwnd,uint msg,IntPtr wp,IntPtr lp);
 [DllImport("user32.dll")] static extern bool EnumWindows(EnumCallback callback,IntPtr param);
 [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd,out uint pid);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern int GetClassName(IntPtr hwnd,StringBuilder name,int max);
 [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hwnd);
 public static bool MenuVisible(int process){bool found=false;EnumWindows((h,p)=>{uint id;GetWindowThreadProcessId(h,out id);var text=new StringBuilder(64);GetClassName(h,text,64);if(id==process&&text.ToString()=="#32768"&&IsWindowVisible(h))found=true;return true;},IntPtr.Zero);return found;}
}
'@
if([InteractionTest]::FindWindow('CodexTaskbar.Window','Codex Taskbar') -ne [IntPtr]::Zero){throw 'Exit existing monitor before interaction test'}
$taskFolder="$PSScriptRoot\..\target\ui-fixture"
if(Test-Path -LiteralPath $taskFolder){Remove-Item -LiteralPath $taskFolder -Recurse -Force}
New-Item -ItemType Directory -Path $taskFolder -Force | Out-Null
$taskData=Join-Path $taskFolder 'CodexTaskbar'
$accountId='0123456789abcdef0123456789abcdef'
$taskHome=Join-Path $taskData "codex-accounts\$accountId"
New-Item -ItemType Directory -Path $taskHome -Force | Out-Null
$taskLog=Join-Path $taskHome 'rpc.log'
$taskMode=Join-Path $taskHome 'fixture-mode.txt'
Set-Content -LiteralPath $taskMode -Value 'normal' -Encoding ASCII
Set-Content -LiteralPath $taskLog -Value ''
$accountsJson='{"version":1,"accounts":[{"id":"'+$accountId+'","platform":"codex","credential":"managed","managed_home":"'+$accountId+'","generation":1,"monitoring":true,"presentation":{"name":"Test Account","icon":"platform","color":null,"visible":true,"windows":["5h"]}}]}'
[IO.File]::WriteAllText((Join-Path $taskData 'accounts.json'),$accountsJson,[Text.Encoding]::ASCII)
$taskOldCli=$env:CODEX_TASKBAR_CLI;$taskOldLocal=$env:LOCALAPPDATA
try{
 & "$env:USERPROFILE\.cargo\bin\rustc.exe" "$PSScriptRoot\rpc-fixture.rs" -o "$PSScriptRoot\..\target\rpc-fixture.exe"
 if($LASTEXITCODE -ne 0){throw 'Fixture compilation failed'}
 $env:CODEX_TASKBAR_CLI=(Resolve-Path "$PSScriptRoot\..\target\rpc-fixture.exe").Path
 $env:LOCALAPPDATA=(Resolve-Path $taskFolder).Path
 $env:TASKBAR_FIXTURE_LOG=(Resolve-Path $taskLog).Path
 $env:TASKBAR_FIXTURE_CASE='normal'
 $taskProcess=Start-Process -FilePath (Resolve-Path -LiteralPath $Exe).Path -ArgumentList '--monitor-smoke' -WindowStyle Hidden -PassThru
 $taskDeadline=(Get-Date).AddSeconds(15)
 do{
  $taskWindow=[InteractionTest]::FindWindow('CodexTaskbar.Window','Codex Taskbar')
  $taskInitial=@(Get-Content -LiteralPath $taskLog | Where-Object {$_ -eq 'quota'}).Count
  if($taskWindow -ne [IntPtr]::Zero -and $taskInitial -ge 1){break}
  Start-Sleep -Milliseconds 200
 }while((Get-Date) -lt $taskDeadline)
 if($taskWindow -eq [IntPtr]::Zero){throw 'Monitor window unavailable'}
 if($taskInitial -ne 1){throw 'Initial read failed'}
 [void][InteractionTest]::PostMessage($taskWindow,0x8001,[IntPtr]::Zero,[IntPtr]::new(0x7b))
 Start-Sleep -Milliseconds 500
 if(-not [InteractionTest]::MenuVisible($taskProcess.Id)){throw 'Native menu did not open'}
 [void][InteractionTest]::PostMessage($taskWindow,0x1f,[IntPtr]::Zero,[IntPtr]::Zero)
 Start-Sleep -Milliseconds 200
 [void][InteractionTest]::PostMessage($taskWindow,0x8001,[IntPtr]::Zero,[IntPtr]::new(0x400))
 Start-Sleep -Seconds 1
 $taskManual=@(Get-Content -LiteralPath $taskLog | Where-Object {$_ -eq 'quota'}).Count
 if($taskManual -ne 2){throw 'Left-click refresh did not read quota'}
 Start-Sleep -Seconds 61
 $taskAuto=@(Get-Content -LiteralPath $taskLog | Where-Object {$_ -eq 'quota'}).Count
 if($taskAuto -lt 3){throw '60-second timer did not read quota'}
 [void][InteractionTest]::PostMessage($taskWindow,0x10,[IntPtr]::Zero,[IntPtr]::Zero)
 if(-not $taskProcess.WaitForExit(3000)){throw 'Normal shutdown failed'}
Set-Content -LiteralPath $taskMode -Value 'timeout' -Encoding ASCII
$env:TASKBAR_FIXTURE_CASE='timeout'
 $taskProcess=Start-Process -FilePath (Resolve-Path -LiteralPath $Exe).Path -WindowStyle Hidden -PassThru
 $taskOtherBefore=@(Get-Content -LiteralPath $taskLog | Where-Object {$_ -eq 'other'}).Count
 $taskDeadline=(Get-Date).AddSeconds(15)
 do{
  $taskWindow=[InteractionTest]::FindWindow('CodexTaskbar.Window','Codex Taskbar')
  $taskOther=@(Get-Content -LiteralPath $taskLog | Where-Object {$_ -eq 'other'}).Count
  if($taskWindow -ne [IntPtr]::Zero -and $taskOther -ge $taskOtherBefore+2){break}
  Start-Sleep -Milliseconds 200
 }while((Get-Date) -lt $taskDeadline)
 if($taskWindow -eq [IntPtr]::Zero){throw 'Monitor window unavailable'}
 if($taskOther -lt $taskOtherBefore+2){throw 'Pending RPC did not start'}
 $taskClock=[Diagnostics.Stopwatch]::StartNew()
 [void][InteractionTest]::PostMessage($taskWindow,0x10,[IntPtr]::Zero,[IntPtr]::Zero)
 if(-not $taskProcess.WaitForExit(3000)){throw 'Pending RPC shutdown failed'}
 [pscustomobject]@{NativeMenu='Pass';LeftClickRefresh='Pass';AutoRefresh60s='Pass';PendingRpcShutdownMs=$taskClock.ElapsedMilliseconds;Cache='Isolated test directory'}
}finally{
 if($taskProcess -and -not $taskProcess.HasExited){[void][InteractionTest]::PostMessage($taskWindow,0x1f,[IntPtr]::Zero,[IntPtr]::Zero);[void][InteractionTest]::PostMessage($taskWindow,0x10,[IntPtr]::Zero,[IntPtr]::Zero);[void]$taskProcess.WaitForExit(5000)}
 $env:CODEX_TASKBAR_CLI=$taskOldCli;$env:LOCALAPPDATA=$taskOldLocal
 Remove-Item Env:TASKBAR_FIXTURE_CASE,Env:TASKBAR_FIXTURE_LOG -ErrorAction SilentlyContinue
}
