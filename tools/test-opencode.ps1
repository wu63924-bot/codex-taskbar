param([string]$Exe="$PSScriptRoot\..\target\release\codex-taskbar.exe",[int]$Port=18973)
$ErrorActionPreference='Stop'
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class OpenCodeIsolation {
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern IntPtr FindWindow(string cls,string title);
 [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr hwnd,uint msg,IntPtr wp,IntPtr lp);
}
'@
if([OpenCodeIsolation]::FindWindow('CodexTaskbar.Window','Codex Taskbar') -ne [IntPtr]::Zero){throw '请先退出正在运行的监控程序'}

$taskFixture="$PSScriptRoot\..\target\rpc-fixture.exe"
if(-not (Test-Path -LiteralPath $taskFixture)){
  & "$env:USERPROFILE\.cargo\bin\rustc.exe" "$PSScriptRoot\rpc-fixture.rs" -o $taskFixture
  if($LASTEXITCODE -ne 0){throw 'Fixture 编译失败'}
}

# 本地黑洞代理：接受连接后既不读也不写，用于制造真实 HTTPS 阻塞（不产生外部流量）。
$taskJobs=New-Object System.Collections.ArrayList
function Start-Blackhole {
  $job=Start-Job -ScriptBlock {
    param($taskPort)
    $listener=[System.Net.Sockets.TcpListener]::new([System.Net.IPAddress]::Loopback,$taskPort)
    $listener.Start()
    $held=New-Object System.Collections.ArrayList
    while($true){ try{ [void]$held.Add($listener.AcceptTcpClient()) } catch { break } }
  } -ArgumentList $Port
  Start-Sleep -Milliseconds 1500
  return $job
}

$taskOldCli=$env:CODEX_TASKBAR_CLI; $taskOldLocal=$env:LOCALAPPDATA
$taskOldKey=$env:OPENCODE_API_KEY; $taskOldProxy=$env:HTTPS_PROXY
$taskResults=New-Object System.Collections.ArrayList
$taskBase=Join-Path $PSScriptRoot ('..\target\opencode-isolation-'+[Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $taskBase -Force | Out-Null
try{
  $env:CODEX_TASKBAR_CLI=(Resolve-Path -LiteralPath $taskFixture).Path
  $env:TASKBAR_FIXTURE_CASE='normal'
  $env:OPENCODE_API_KEY='invalid-key-for-isolation-test'

  function Invoke-Case {
    param([string]$Name,[string]$Settings,[switch]$Blocked,[int]$Wait,[int]$CloseAfter)
    $folder=Join-Path $taskBase $Name
    New-Item -ItemType Directory -Path (Join-Path $folder 'CodexTaskbar') -Force | Out-Null
    Set-Content -LiteralPath (Join-Path $folder 'CodexTaskbar\settings.json') -Value $Settings
    $env:LOCALAPPDATA=(Resolve-Path -LiteralPath $folder).Path
    $taskJob=$null
    if($Blocked){
      $env:HTTPS_PROXY="http://127.0.0.1:$Port"
      $taskJob=Start-Blackhole
      [void]$taskJobs.Add($taskJob)
    } else {
      Remove-Item Env:\HTTPS_PROXY -ErrorAction SilentlyContinue
    }
    $started=Get-Date
    $process=Start-Process -FilePath (Resolve-Path -LiteralPath $Exe).Path -ArgumentList '--monitor-smoke' -WindowStyle Hidden -PassThru
    Start-Sleep -Milliseconds 2500
    $window=[OpenCodeIsolation]::FindWindow('CodexTaskbar.Window','Codex Taskbar')
    if($window -eq [IntPtr]::Zero){throw "$Name 窗口不可用"}
    $shutdownMs=-1
    if($CloseAfter -gt 0){
      Start-Sleep -Seconds $CloseAfter
      $clock=[Diagnostics.Stopwatch]::StartNew()
      [void][OpenCodeIsolation]::PostMessage($window,0x10,[IntPtr]::Zero,[IntPtr]::Zero)
      [void]$process.WaitForExit(40000)
      $clock.Stop()
      $shutdownMs=$clock.ElapsedMilliseconds
    } else {
      Start-Sleep -Seconds $Wait
      $clock=[Diagnostics.Stopwatch]::StartNew()
      [void][OpenCodeIsolation]::PostMessage($window,0x10,[IntPtr]::Zero,[IntPtr]::Zero)
      [void]$process.WaitForExit(40000)
      $clock.Stop()
      $shutdownMs=$clock.ElapsedMilliseconds
    }
    if(-not $process.HasExited){ $process | Stop-Process -Force }
    $logPath=Join-Path $folder 'CodexTaskbar\log.txt'
    $lines=@(Get-Content -LiteralPath $logPath -ErrorAction SilentlyContinue)
    $samples=@($lines | Where-Object { $_ -match 'test_sample id=codex' })
    $openCodeLines=@($lines | Where-Object { $_ -match 'OPENCODE|OpenCode|opencode|网络超时|代理连接失败|认证失效' })
    $startedAt=if($lines.Count -gt 0){ [int64]($lines[0] -split ' ')[0] } else { 0 }
    $firstFailure=0
    if($openCodeLines.Count -gt 0){ $firstFailure=[int64]($openCodeLines[0] -split ' ')[0] }
    $elapsed=if($firstFailure -gt 0 -and $startedAt -gt 0){ $firstFailure - $startedAt } else { -1 }
    [void]$taskResults.Add([pscustomobject]@{
      Case=$Name
      CodexSamples=$samples.Count
      OpenCodeFailures=$openCodeLines.Count
      OpenCodeFailAfterSec=$elapsed
      ShutdownMs=$shutdownMs
      LogLines=$lines.Count
    })
    if($taskJob){ Stop-Job $taskJob -ErrorAction SilentlyContinue; Remove-Job $taskJob -Force -ErrorAction SilentlyContinue }
    if($process.HasExited){ } else { $process | Stop-Process -Force }
  }

  Invoke-Case -Name 'segregated-codex-only' -Settings '{"notifications":false}' -Wait 6
  Invoke-Case -Name 'dual-blocked-refresh' -Settings '{"notifications":false,"opencode_enabled":true,"main_platform":"opencode"}' -Blocked -Wait 72
  Invoke-Case -Name 'dual-blocked-exit' -Settings '{"notifications":false,"opencode_enabled":true,"main_platform":"opencode"}' -Blocked -CloseAfter 6

  $taskResults | Format-Table -AutoSize | Out-String -Width 200
  $taskResults | ForEach-Object { if($_.ShutdownMs -gt 3000){throw "$($_.Case) 退出耗时超过 3 秒"} }
  foreach($name in 'segregated-codex-only','dual-blocked-refresh'){
    $log=Join-Path $taskBase "$name\CodexTaskbar\log.txt"
    "--- $name 日志 ---"
    Get-Content -LiteralPath $log
  }
  exit 0
}
finally{
  $env:CODEX_TASKBAR_CLI=$taskOldCli; $env:LOCALAPPDATA=$taskOldLocal
  $env:OPENCODE_API_KEY=$taskOldKey
  if($taskOldProxy){ $env:HTTPS_PROXY=$taskOldProxy } else { Remove-Item Env:\HTTPS_PROXY -ErrorAction SilentlyContinue }
  foreach($job in $taskJobs){ Stop-Job $job -ErrorAction SilentlyContinue; Remove-Job $job -Force -ErrorAction SilentlyContinue }
}
