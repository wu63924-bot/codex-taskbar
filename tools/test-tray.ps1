param(
  [switch]$RestartExplorer,
  [string]$Exe = "$PSScriptRoot\..\target\release\codex-taskbar.exe"
)
# 托盘契约回归：按当前设计分别验证
#   1) 没有任何可显示内容时，浮层隐藏且托盘图标提供操作入口；
#   2) 浮层创建失败时托盘图标兜底；
#   3) 单实例、托盘注册与退出清理保护不被削弱。
# 全程使用隔离数据目录与离线夹具，不访问真实账户数据、不做真实登录、不改开机启动项。
$ErrorActionPreference = 'Stop'

Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class TrayTest {
 [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left,Top,Right,Bottom; }
 [StructLayout(LayoutKind.Sequential)] public struct ICONID { public uint Size; public IntPtr Hwnd; public uint Id; public Guid Guid; }
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern IntPtr FindWindow(string cls,string title);
 [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr hwnd,uint msg,IntPtr wp,IntPtr lp);
 [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hwnd);
 [DllImport("shell32.dll")] static extern int Shell_NotifyIconGetRect(ref ICONID id,out RECT rect);
 public static bool Present(IntPtr hwnd){var id=new ICONID{Size=(uint)Marshal.SizeOf<ICONID>(),Hwnd=hwnd,Id=1};RECT rect;return Shell_NotifyIconGetRect(ref id,out rect)>=0;}
}
'@

$root = Split-Path -Parent $PSScriptRoot
$hostClass = 'CodexTaskbar.Window'
$overlayClass = 'CodexTaskbar.QuotaOverlay'
$fixtureDir = Join-Path $root 'target\tray-fixture'
New-Item -ItemType Directory -Path $fixtureDir -Force | Out-Null
$rpcLog = Join-Path $fixtureDir 'rpc.log'
Set-Content -LiteralPath $rpcLog -Value ''
$fixtureExe = Join-Path $root 'target\rpc-fixture.exe'
& "$env:USERPROFILE\.cargo\bin\rustc.exe" "$PSScriptRoot\rpc-fixture.rs" -o $fixtureExe
if ($LASTEXITCODE -ne 0) { throw 'Fixture compilation failed' }
$exePath = (Resolve-Path -LiteralPath $Exe).Path

if ([TrayTest]::FindWindow($hostClass, 'Codex Taskbar') -ne [IntPtr]::Zero) {
  throw '先退出正在运行的实例再执行托盘测试'
}

function Wait-For {
  param([scriptblock]$Probe, [int]$Seconds, [string]$What)
  $deadline = (Get-Date).AddSeconds($Seconds)
  while ((Get-Date) -lt $deadline) {
    if (& $Probe) { return }
    Start-Sleep -Milliseconds 250
  }
  throw "等待超时：$What"
}

function Assert-SingleInstance {
  param([string]$Path)
  $duplicate = Start-Process -FilePath $Path -WindowStyle Hidden -PassThru
  if (-not $duplicate.WaitForExit(3000)) {
    $duplicate | Stop-Process -Force
    throw 'Duplicate instance did not exit'
  }
}

function Close-Monitor {
  param([System.Diagnostics.Process]$Process, [IntPtr]$Window)
  [void][TrayTest]::PostMessage($Window, 0x10, [IntPtr]::Zero, [IntPtr]::Zero)
  if (-not $Process.WaitForExit(60000)) { throw 'Monitor failed to exit within timeout' }
}

$taskProcess = $null
$taskWindow = [IntPtr]::Zero
$taskRecovery = 'Not tested'
$taskOldCli = $env:CODEX_TASKBAR_CLI
$taskOldLocal = $env:LOCALAPPDATA
try {
  $env:LOCALAPPDATA = (Resolve-Path -LiteralPath $fixtureDir).Path
  $env:CODEX_TASKBAR_CLI = (Resolve-Path -LiteralPath $fixtureExe).Path
  $env:TASKBAR_FIXTURE_LOG = (Resolve-Path -LiteralPath $rpcLog).Path
  $env:TASKBAR_FIXTURE_CASE = 'normal'
  $env:CODEX_TASKBAR_SKIP_STARTUP_REPAIR = '1'
  $env:CODEX_TASKBAR_SKIP_BROWSER = '1'

  # 场景一：隔离目录没有任何托管账户且 OpenCode 关闭 —— 没有可显示内容。
  # 浮层必然隐藏，此时必须由托盘图标提供操作入口，否则用户无法添加账户。
  $taskProcess = Start-Process -FilePath $exePath -ArgumentList '--monitor-smoke' -WindowStyle Hidden -PassThru
  Wait-For { [TrayTest]::FindWindow($hostClass, 'Codex Taskbar') -ne [IntPtr]::Zero } 20 '宿主窗口创建'
  $taskWindow = [TrayTest]::FindWindow($hostClass, 'Codex Taskbar')
  Wait-For { [TrayTest]::Present($taskWindow) } 20 '无内容时托盘图标提供入口'
  Start-Sleep -Seconds 2
  $taskOverlay = [TrayTest]::FindWindow($overlayClass, [NullString]::Value)
  if ($taskOverlay -ne [IntPtr]::Zero -and [TrayTest]::IsWindowVisible($taskOverlay)) {
    throw '没有可显示内容时浮层不应可见'
  }
  Assert-SingleInstance $exePath
  Close-Monitor $taskProcess $taskWindow
  if ([TrayTest]::Present($taskWindow)) { throw '退出后仍残留托盘图标' }
  $taskNormal = 'Pass'

  # 场景二：浮层创建失败 —— 托盘图标兜底。
  $env:CODEX_TASKBAR_FORCE_OVERLAY_FAILURE = '1'
  $taskProcess = Start-Process -FilePath $exePath -ArgumentList '--monitor-smoke' -WindowStyle Hidden -PassThru
  Wait-For { [TrayTest]::FindWindow($hostClass, 'Codex Taskbar') -ne [IntPtr]::Zero } 20 '宿主窗口创建'
  $taskWindow = [TrayTest]::FindWindow($hostClass, 'Codex Taskbar')
  Wait-For { [TrayTest]::Present($taskWindow) } 20 '兜底托盘图标注册'
  if ([TrayTest]::FindWindow($overlayClass, [NullString]::Value) -ne [IntPtr]::Zero) {
    throw '浮层创建失败时不应存在浮层窗口'
  }
  $taskLogFile = Join-Path $fixtureDir 'CodexTaskbar\log.txt'
  if (-not (Test-Path -LiteralPath $taskLogFile) -or
      -not (Select-String -LiteralPath $taskLogFile -Pattern 'taskbar_attach_failed fallback=tray' -Quiet)) {
    throw '缺少托盘兜底日志 taskbar_attach_failed fallback=tray'
  }
  Assert-SingleInstance $exePath
  if ($RestartExplorer) {
    $taskExplorer = Get-Process explorer | Where-Object SessionId -eq $taskProcess.SessionId
    $taskExplorer | Stop-Process -Force
    Start-Sleep -Seconds 2
    if (-not (Get-Process explorer -ErrorAction SilentlyContinue | Where-Object SessionId -eq $taskProcess.SessionId)) {
      Start-Process explorer.exe -WindowStyle Hidden
    }
    $taskRestored = $false
    for ($taskAttempt = 0; $taskAttempt -lt 10; $taskAttempt++) {
      Start-Sleep -Seconds 1
      if ([TrayTest]::Present($taskWindow)) { $taskRestored = $true; break }
    }
    if (-not $taskRestored) { throw 'Tray did not recover after Explorer restart' }
    $taskRecovery = 'Pass'
  }
  Close-Monitor $taskProcess $taskWindow
  if ([TrayTest]::Present($taskWindow)) { throw '退出后仍残留托盘图标' }

  [pscustomobject]@{
    NoContentTrayEntry = $taskNormal
    OverlayFailureTrayFallback = 'Pass'
    Registration = 'Pass'
    SingleInstance = 'Pass'
    ExitCleanup = 'Pass'
    ExplorerRestart = $taskRecovery
    ProcessId = $taskProcess.Id
  }
}
finally {
  if ($taskProcess -and -not $taskProcess.HasExited) {
    if ($taskWindow -ne [IntPtr]::Zero) {
      [void][TrayTest]::PostMessage($taskWindow, 0x10, [IntPtr]::Zero, [IntPtr]::Zero)
    }
    if (-not $taskProcess.WaitForExit(10000)) { $taskProcess | Stop-Process -Force }
  }
  $env:CODEX_TASKBAR_CLI = $taskOldCli
  $env:LOCALAPPDATA = $taskOldLocal
  Remove-Item Env:TASKBAR_FIXTURE_CASE, Env:TASKBAR_FIXTURE_LOG, Env:CODEX_TASKBAR_SKIP_STARTUP_REPAIR, Env:CODEX_TASKBAR_SKIP_BROWSER, Env:CODEX_TASKBAR_FORCE_OVERLAY_FAILURE -ErrorAction SilentlyContinue
}
