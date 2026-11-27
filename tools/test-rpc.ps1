param([string]$Exe="$PSScriptRoot\..\target\release\codex-taskbar.exe")
$ErrorActionPreference='Stop'
$taskOldCli=$env:CODEX_TASKBAR_CLI
$taskOldPath=$env:PATH
$taskOldLocal=$env:LOCALAPPDATA
$taskOldAppData=$env:APPDATA
$taskOldProfile=$env:USERPROFILE
try{
 & "$env:USERPROFILE\.cargo\bin\rustc.exe" "$PSScriptRoot\rpc-fixture.rs" -o "$PSScriptRoot\..\target\rpc-fixture.exe"
 if($LASTEXITCODE -ne 0){throw 'Fixture compilation failed'}
 $env:CODEX_TASKBAR_CLI=(Resolve-Path "$PSScriptRoot\..\target\rpc-fixture.exe").Path
 $taskDataFolder=Join-Path $PSScriptRoot ('..\target\rpc-data-'+[Guid]::NewGuid().ToString('N'))
 New-Item -ItemType Directory -Path $taskDataFolder | Out-Null
 $env:LOCALAPPDATA=(Resolve-Path $taskDataFolder).Path
 foreach($taskCase in @('normal','noise','unauth','error','401','403','429','proxy','network','format','crash','timeout')){
  $env:TASKBAR_FIXTURE_CASE=$taskCase
  $taskClock=[Diagnostics.Stopwatch]::StartNew()
  $taskOutput=(& $Exe --probe 2>&1 | Out-String)
  $taskCode=$LASTEXITCODE
  if($taskCase -in @('normal','noise')){
   if($taskCode -ne 0){throw "Fixture $taskCase failed: $taskOutput"}
   $taskData=$taskOutput | ConvertFrom-Json
   if($taskData.five_hour.remaining -ne 73 -or $taskData.weekly.remaining -ne 61 -or $taskData.reset_count -ne 2){throw 'Incorrect quota mapping'}
  }elseif($taskCode -eq 0){throw "Expected failure: $taskCase"}
  if($taskOutput -match 'SECRET_TOKEN|fixture@example'){throw 'Sensitive response leaked'}
  $taskExpected=@{'401'='HTTP 401';'403'='HTTP 403';'429'='HTTP 429';'proxy'='代理连接失败';'network'='网络连接失败';'format'='接口响应格式异常';'timeout'='网络超时';'error'='原因未知'}[$taskCase]
  if($taskExpected -and $taskOutput -notmatch [regex]::Escape($taskExpected)){throw "Incorrect classification: $taskCase"}
  if($taskCase -eq 'timeout' -and ($taskClock.Elapsed.TotalSeconds -lt 29 -or $taskClock.Elapsed.TotalSeconds -gt 35)){throw 'Incorrect RPC timeout'}
  [pscustomobject]@{Case=$taskCase;Result='Pass';Seconds=[math]::Round($taskClock.Elapsed.TotalSeconds,2)}
 }
 $env:CODEX_TASKBAR_CLI="$PSScriptRoot\..\target\missing.exe"
 $env:PATH=''
 $env:LOCALAPPDATA="$PSScriptRoot\..\target\empty-discovery"
 $env:APPDATA=$env:LOCALAPPDATA
 $env:USERPROFILE=$env:LOCALAPPDATA
 $taskOutput=(& $Exe --probe 2>&1 | Out-String)
 if($LASTEXITCODE -eq 0 -or $taskOutput -notmatch '未找到 Codex CLI'){throw 'Missing CLI state failed'}
 [pscustomobject]@{Case='missing-cli';Result='Pass';Seconds=0}
 $taskLogs=Get-Content -LiteralPath (Join-Path $taskDataFolder 'CodexTaskbar\log.txt') -Raw
 if($taskLogs -match 'SECRET_TOKEN|fixture@example'){throw 'Sensitive data leaked into diagnostic logs'}
}finally{
 $env:CODEX_TASKBAR_CLI=$taskOldCli
 $env:PATH=$taskOldPath
 $env:LOCALAPPDATA=$taskOldLocal
 $env:APPDATA=$taskOldAppData
 $env:USERPROFILE=$taskOldProfile
 Remove-Item Env:TASKBAR_FIXTURE_CASE -ErrorAction SilentlyContinue
}
 # Last probe is an expected failure, so $LASTEXITCODE would leak as the script exit code.
 exit 0
