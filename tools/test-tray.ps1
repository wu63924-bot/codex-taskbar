param([switch]$RestartExplorer,[string]$Exe="$PSScriptRoot\..\target\debug\codex-taskbar.exe")
$ErrorActionPreference='Stop'
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class TrayTest {
 [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left,Top,Right,Bottom; }
 [StructLayout(LayoutKind.Sequential)] public struct ICONID { public uint Size; public IntPtr Hwnd; public uint Id; public Guid Guid; }
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern IntPtr FindWindow(string cls,string title);
 [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr hwnd,uint msg,IntPtr wp,IntPtr lp);
 [DllImport("shell32.dll")] static extern int Shell_NotifyIconGetRect(ref ICONID id,out RECT rect);
 public static bool Present(IntPtr hwnd) { var id=new ICONID{Size=(uint)Marshal.SizeOf<ICONID>(),Hwnd=hwnd,Id=1};RECT rect;return Shell_NotifyIconGetRect(ref id,out rect)>=0; }
}
'@
$taskProcess=Start-Process -FilePath (Resolve-Path -LiteralPath $Exe).Path -ArgumentList '--monitor-smoke' -WindowStyle Hidden -PassThru
try {
 Start-Sleep -Seconds 3
 $taskWindow=[TrayTest]::FindWindow('CodexTaskbar.Window','Codex Taskbar')
 if($taskWindow -eq [IntPtr]::Zero -or -not [TrayTest]::Present($taskWindow)){throw 'Tray registration failed'}
 $taskDuplicate=Start-Process -FilePath (Resolve-Path -LiteralPath $Exe).Path -WindowStyle Hidden -PassThru
 if(-not $taskDuplicate.WaitForExit(3000)){throw 'Duplicate instance did not exit'}
 $taskRecovery='Not tested'
 if($RestartExplorer){
  $taskExplorer=Get-Process explorer | Where-Object SessionId -eq $taskProcess.SessionId
  $taskExplorer | Stop-Process -Force
  Start-Sleep -Seconds 2
  if(-not (Get-Process explorer -ErrorAction SilentlyContinue | Where-Object SessionId -eq $taskProcess.SessionId)){Start-Process explorer.exe -WindowStyle Hidden}
  $taskRestored=$false
  for($taskAttempt=0;$taskAttempt -lt 10;$taskAttempt++){Start-Sleep -Seconds 1;if([TrayTest]::Present($taskWindow)){$taskRestored=$true;break}}
  if(-not $taskRestored){throw 'Tray did not recover after Explorer restart'}
  $taskRecovery='Pass'
 }
 [pscustomobject]@{Registration='Pass';SingleInstance='Pass';ExplorerRestart=$taskRecovery;ProcessId=$taskProcess.Id}
} finally {
 if($taskWindow -ne [IntPtr]::Zero){[TrayTest]::PostMessage($taskWindow,0x10,[IntPtr]::Zero,[IntPtr]::Zero)|Out-Null}
 if(-not $taskProcess.WaitForExit(60000)){throw 'Monitor failed to exit within timeout'}
}
