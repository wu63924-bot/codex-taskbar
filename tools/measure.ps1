param([int]$Seconds=600,[string]$Exe="$PSScriptRoot\..\target\release\codex-taskbar.exe")
$ErrorActionPreference='Stop'
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class MonitorMeasure {
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern IntPtr FindWindow(string cls,string title);
 [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr hwnd,uint msg,IntPtr wp,IntPtr lp);
 [DllImport("user32.dll")] public static extern uint GetDpiForSystem();
 [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
 [StructLayout(LayoutKind.Sequential)] public struct RECT {public int Left,Top,Right,Bottom;}
 [StructLayout(LayoutKind.Sequential)] public struct ICONID {public uint Size;public IntPtr Hwnd;public uint Id;public Guid Guid;}
 [DllImport("shell32.dll")] static extern int Shell_NotifyIconGetRect(ref ICONID id,out RECT rect);
 public static bool Present(IntPtr hwnd){var id=new ICONID{Size=(uint)Marshal.SizeOf<ICONID>(),Hwnd=hwnd,Id=1};RECT rect;return Shell_NotifyIconGetRect(ref id,out rect)>=0;}
}
'@
if([MonitorMeasure]::FindWindow('CodexTaskbar.Window','Codex Taskbar') -ne [IntPtr]::Zero){throw 'An existing monitor must exit before measurement'}
$taskPath=(Resolve-Path -LiteralPath $Exe).Path
$taskClock=[Diagnostics.Stopwatch]::StartNew()
$taskProcess=Start-Process -FilePath $taskPath -WindowStyle Hidden -PassThru
$taskSamples=[Collections.Generic.List[object]]::new()
$taskWindow=[IntPtr]::Zero
$taskStartupMs=$null
$taskFirstQuotaMs=$null
$taskStartedEpoch=[DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
$taskCachePath=Join-Path $env:LOCALAPPDATA 'CodexTaskbar\cache.json'
$taskChildIds=[Collections.Generic.HashSet[int]]::new()
try{
 while($taskClock.Elapsed.TotalSeconds -lt 10){
  $taskWindow=[MonitorMeasure]::FindWindow('CodexTaskbar.Window','Codex Taskbar')
  if($taskWindow -ne [IntPtr]::Zero -and [MonitorMeasure]::Present($taskWindow)){$taskStartupMs=$taskClock.ElapsedMilliseconds;break}
  Start-Sleep -Milliseconds 20
 }
 while($taskClock.Elapsed.TotalSeconds -lt $Seconds){
  $taskProcess.Refresh()
  if($taskProcess.HasExited){throw 'Monitor unexpectedly exited'}
  if($taskWindow -eq [IntPtr]::Zero){$taskWindow=[MonitorMeasure]::FindWindow('CodexTaskbar.Window','Codex Taskbar');if($taskWindow -ne [IntPtr]::Zero){$taskStartupMs=$taskClock.ElapsedMilliseconds}}
  $taskInventory=Get-CimInstance Win32_Process | Select-Object ProcessId,ParentProcessId
  $taskServerId=$taskInventory | Where-Object ParentProcessId -eq $taskProcess.Id | Select-Object -First 1 -ExpandProperty ProcessId
  $taskServer=if($taskServerId){Get-Process -Id $taskServerId -ErrorAction SilentlyContinue}else{$null}
  if($null -eq $taskFirstQuotaMs -and (Test-Path -LiteralPath $taskCachePath)){
   $taskCache=Get-Content -LiteralPath $taskCachePath | ConvertFrom-Json
   if($taskCache.snapshot.fetched_at -ge $taskStartedEpoch){$taskFirstQuotaMs=$taskClock.ElapsedMilliseconds}
  }
  $taskTree=[Collections.Generic.HashSet[int]]::new();[void]$taskTree.Add($taskProcess.Id)
  do{$taskAdded=$false;foreach($taskItem in $taskInventory){if($taskTree.Contains([int]$taskItem.ParentProcessId) -and $taskTree.Add([int]$taskItem.ProcessId)){$taskAdded=$true}}}while($taskAdded)
  $taskChildWs=0L;$taskChildPrivate=0L;$taskChildCpu=0.0;$taskChildPeak=0L
  foreach($taskChildId in $taskTree){if($taskChildId -eq $taskProcess.Id){continue};[void]$taskChildIds.Add($taskChildId);$taskChild=Get-Process -Id $taskChildId -ErrorAction SilentlyContinue;if($taskChild){$taskChildWs+=$taskChild.WorkingSet64;$taskChildPrivate+=$taskChild.PrivateMemorySize64;$taskChildCpu+=$taskChild.TotalProcessorTime.TotalSeconds;$taskChildPeak+=$taskChild.PeakWorkingSet64}}
  $taskSamples.Add([pscustomobject]@{Elapsed=[math]::Round($taskClock.Elapsed.TotalSeconds,3);MainWs=$taskProcess.WorkingSet64;MainPrivate=$taskProcess.PrivateMemorySize64;MainPeak=$taskProcess.PeakWorkingSet64;MainCpu=$taskProcess.TotalProcessorTime.TotalSeconds;ChildWs=$taskChildWs;ChildPrivate=$taskChildPrivate;ChildPeak=$taskChildPeak;ChildCpu=$taskChildCpu;Children=$taskTree.Count-1;AppServerWs=if($taskServer){$taskServer.WorkingSet64}else{0};AppServerPeak=if($taskServer){$taskServer.PeakWorkingSet64}else{0}})
  Start-Sleep -Seconds 5
 }
}finally{
 if($taskWindow -eq [IntPtr]::Zero){$taskWindow=[MonitorMeasure]::FindWindow('CodexTaskbar.Window','Codex Taskbar')}
 if($taskWindow -ne [IntPtr]::Zero){[void][MonitorMeasure]::PostMessage($taskWindow,0x10,[IntPtr]::Zero,[IntPtr]::Zero)}
 if(-not $taskProcess.WaitForExit(10000)){throw 'Monitor did not shut down promptly'}
}
$taskSamples | Export-Csv -LiteralPath "$PSScriptRoot\..\performance-samples.csv" -NoTypeInformation
$taskSteady=@($taskSamples | Where-Object Elapsed -ge 30)
$taskFirst=$taskSteady[0];$taskLast=$taskSteady[-1]
$taskDelta=$taskLast.Elapsed-$taskFirst.Elapsed
$taskCpuPeak=0.0
$taskMainIdle=100.0
for($taskIndex=1;$taskIndex -lt $taskSteady.Count;$taskIndex++){$taskA=$taskSteady[$taskIndex-1];$taskB=$taskSteady[$taskIndex];$taskCpu=100*(($taskB.MainCpu+$taskB.ChildCpu)-($taskA.MainCpu+$taskA.ChildCpu))/($taskB.Elapsed-$taskA.Elapsed);$taskCpuPeak=[math]::Max($taskCpuPeak,$taskCpu)}
for($taskIndex=1;$taskIndex -lt $taskSteady.Count;$taskIndex++){$taskA=$taskSteady[$taskIndex-1];$taskB=$taskSteady[$taskIndex];$taskMainIdle=[math]::Min($taskMainIdle,100*($taskB.MainCpu-$taskA.MainCpu)/($taskB.Elapsed-$taskA.Elapsed))}
[void][MonitorMeasure]::SetThreadDpiAwarenessContext([IntPtr]::new(-4))
$taskReport=[ordered]@{
 Windows=(Get-CimInstance Win32_OperatingSystem).Caption;Build=[Environment]::OSVersion.Version.ToString();Dpi=[MonitorMeasure]::GetDpiForSystem();Architecture=if([Environment]::Is64BitOperatingSystem){'x64'}else{'x86'}
 DurationSeconds=$taskClock.Elapsed.TotalSeconds;TrayRegistrationMs=$taskStartupMs;FirstQuotaDetectedMs=$taskFirstQuotaMs;ExeBytes=(Get-Item -LiteralPath $taskPath).Length
 MainAverageWsBytes=($taskSteady.MainWs | Measure-Object -Average).Average;MainPeakWsBytes=($taskSamples.MainPeak | Measure-Object -Maximum).Maximum
 MainAveragePrivateBytes=($taskSteady.MainPrivate | Measure-Object -Average).Average;MainCpuPercentOneCore=100*($taskLast.MainCpu-$taskFirst.MainCpu)/$taskDelta
 MainMinimumFiveSecondCpuPercent=$taskMainIdle
 AppServerAverageWsBytes=($taskSteady.AppServerWs | Measure-Object -Average).Average;AppServerPeakWsBytes=($taskSamples.AppServerPeak | Measure-Object -Maximum).Maximum
 ChildAverageWsBytes=($taskSteady.ChildWs | Measure-Object -Average).Average;ChildPeakWsBytes=($taskSamples.ChildPeak | Measure-Object -Maximum).Maximum
 ChildAveragePrivateBytes=($taskSteady.ChildPrivate | Measure-Object -Average).Average;ChildCpuPercentOneCore=100*($taskLast.ChildCpu-$taskFirst.ChildCpu)/$taskDelta
 TotalAverageWsBytes=($taskSteady | ForEach-Object {$_.MainWs+$_.ChildWs} | Measure-Object -Average).Average
 TotalCpuPeakPercentFiveSecondOneCore=$taskCpuPeak;MaxChildProcesses=($taskSamples.Children | Measure-Object -Maximum).Maximum
 ShutdownChildrenRemaining=@($taskChildIds | ForEach-Object {Get-Process -Id $_ -ErrorAction SilentlyContinue}).Count
}
$taskReport | ConvertTo-Json | Set-Content -LiteralPath "$PSScriptRoot\..\performance.json" -Encoding utf8
$taskReport | ConvertTo-Json
