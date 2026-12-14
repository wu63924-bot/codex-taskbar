<#
  批次 A：多账户认证隔离离线验证（不登录、不调用真实额度 API、不读取真实凭据）

  验证目标：
    V1 CODEX_HOME 注入生效：子进程确实以指定目录为 home
    V2 账户隔离：空 home 读不到默认凭据；假 API key home 读到的是该目录的假凭据
    V3 子进程回收：每轮结束后本脚本启动的进程树残留 = 0
    V4 冷启动耗时分布：记录 initialize 往返 P50/P95
    V6 泄漏红线：捕获的原始响应中不得出现邮箱 / 令牌 / 账户标识

  安全边界：
    - 始终注入 CODEX_HOME 指向临时目录，从不启动使用默认 ~/.codex 的实例
    - 两个场景都不会触发网络请求：无凭据时 account/read 直接返回 null；
      apiKey 模式不满足 ChatGPT 额度读取前置条件，rateLimits/read 直接返回错误
    - 只清理本脚本自己启动的进程，绝不触碰用户已有的 codex 进程
    - 不打印任何原始 JSON 响应，只输出布尔值与分类

  用法：
    .\tools\test-multi-account-isolation.ps1
    .\tools\test-multi-account-isolation.ps1 -Rounds 20
#>
param(
  [string]$CodexExe,
  [int]$Rounds = 10,
  [int]$TimeoutSeconds = 30
)

$ErrorActionPreference = 'Stop'

# ---- CLI 发现：与 src/codex.rs::discover() 同序（CODEX_TASKBAR_CLI → PATH → LOCALAPPDATA） ----
function Resolve-CodexExe {
  if ($env:CODEX_TASKBAR_CLI -and (Test-Path $env:CODEX_TASKBAR_CLI)) { return $env:CODEX_TASKBAR_CLI }
  foreach ($dir in ($env:PATH -split ';')) {
    if (-not $dir) { continue }
    $candidate = Join-Path $dir 'codex.exe'
    if (Test-Path $candidate) { return $candidate }
  }
  $base = Join-Path $env:LOCALAPPDATA 'OpenAI\Codex\bin'
  $paths = @()
  if (Test-Path $base) {
    $paths = Get-ChildItem $base -Directory -ErrorAction SilentlyContinue |
      ForEach-Object { Join-Path $_.FullName 'codex.exe' } |
      Where-Object { Test-Path $_ }
  }
  if ($paths.Count -gt 0) { return ($paths | Select-Object -Last 1) }
  throw '未找到 codex.exe，请用 -CodexExe 指定'
}

if (-not $CodexExe) { $CodexExe = Resolve-CodexExe }

# 与生产 src/codex.rs::start_with_wake() 相同的参数（禁用遥测、MCP、插件、守护进程自动启动）
$CliArgs = @(
  'app-server', '--stdio',
  '-c', 'analytics.enabled=false',
  '-c', 'otel.exporter="none"',
  '-c', 'otel.metrics_exporter="none"',
  '-c', 'otel.trace_exporter="none"',
  '-c', 'mcp_servers={}',
  '-c', 'features.plugins=false',
  '-c', 'features.apps=false',
  '-c', 'features.code_mode_host=false',
  '-c', 'features.daemon_auto_start=false'
)

$FakeKey = 'sk-batch-a-probe-invalid-key'
$script:SensitiveHits = 0
$script:SensitiveSamples = New-Object System.Collections.Generic.List[string]

function Test-Sensitive {
  param([string]$Line)
  if (-not $Line) { return }
  # 排除本脚本自造的假 key，其余一律按敏感处理
  $probe = $Line.Replace($FakeKey, 'FAKEKEY')
  $patterns = @(
    '[\w.+-]+@[\w-]+\.[\w.]{2,}',   # 邮箱
    'sk-[A-Za-z0-9_\-]{16,}',        # API key
    'Bearer\s+\S+',                  # 授权头
    'access_token|refresh_token|id_token|accessToken|idToken|chatgptAuthTokens',
    'chatgptAccountId|account_id|user_id'
  )
  foreach ($pattern in $patterns) {
    if ($probe -match $pattern) {
      $script:SensitiveHits++
      # 只记录命中的模式名，绝不记录原文
      $script:SensitiveSamples.Add($pattern)
      return
    }
  }
}

function Send-Rpc {
  param(
    [System.Diagnostics.Process]$Process,
    [int]$Id,
    [string]$Method,
    [hashtable]$Params,
    [int]$TimeoutSec
  )
  $payload = @{ id = $Id; method = $Method; params = $Params } | ConvertTo-Json -Compress -Depth 10
  $Process.StandardInput.WriteLine($payload)
  $Process.StandardInput.Flush()
  $deadline = (Get-Date).AddSeconds($TimeoutSec)
  while ((Get-Date) -lt $deadline) {
    $task = $Process.StandardOutput.ReadLineAsync()
    $remaining = [int][math]::Max(1, ($deadline - (Get-Date)).TotalMilliseconds)
    if (-not $task.Wait($remaining)) { return @{ Status = 'timeout' } }
    $line = $task.Result
    if ($null -eq $line) { return @{ Status = 'eof' } }
    Test-Sensitive -Line $line
    $obj = $null
    try { $obj = $line | ConvertFrom-Json } catch { continue }
    if ($null -eq $obj.id) { continue }          # 服务端通知，跳过
    if ([int]$obj.id -ne $Id) { continue }        # 迟到响应，跳过
    return @{ Status = 'ok'; Object = $obj }
  }
  return @{ Status = 'timeout' }
}

function Invoke-Probe {
  param([string]$CodexHome, [string]$Label, [string]$StorageMode = '')

  $psi = New-Object System.Diagnostics.ProcessStartInfo
  $psi.FileName = $CodexExe
  $argList = $CliArgs
  if ($StorageMode) { $argList = $CliArgs + @('-c', "cli_auth_credentials_store=$StorageMode") }
  $psi.Arguments = ($argList -join ' ')
  $psi.UseShellExecute = $false
  $psi.CreateNoWindow = $true
  $psi.RedirectStandardInput = $true
  $psi.RedirectStandardOutput = $true
  $psi.RedirectStandardError = $true
  $psi.StandardOutputEncoding = [System.Text.Encoding]::UTF8
  $psi.StandardErrorEncoding = [System.Text.Encoding]::UTF8
  $psi.EnvironmentVariables['CODEX_HOME'] = $CodexHome

  $stderrText = New-Object System.Text.StringBuilder
  $proc = New-Object System.Diagnostics.Process
  $proc.StartInfo = $psi
  $errAction = { if ($EventArgs.Data) { [void]$Event.MessageData.AppendLine($EventArgs.Data) } }
  Register-ObjectEvent -InputObject $proc -EventName ErrorDataReceived -Action $errAction -MessageData $stderrText | Out-Null

  $result = [ordered]@{
    Label              = $Label
    StartMs            = 0
    InitMs             = -1
    AccountPresent     = $null
    AccountType        = ''
    RequiresOpenaiAuth = $null
    RateLimits         = ''
    RateLimitsCode     = ''
    ExitMs             = -1
    TotalMs            = -1
    Residual           = 0
    Error              = ''
  }

  $preexisting = @(Get-Process -Name 'codex' -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Id)

  try {
    $totalSw = [Diagnostics.Stopwatch]::StartNew()
    $sw = [Diagnostics.Stopwatch]::StartNew()
    [void]$proc.Start()
    $proc.BeginErrorReadLine()
    $result.StartMs = [int]$sw.ElapsedMilliseconds

    # 生产握手：initialize → initialized 通知
    $init = Send-Rpc -Process $proc -Id 1 -Method 'initialize' -TimeoutSec $TimeoutSeconds -Params @{
      clientInfo = @{ name = 'codex_taskbar_isolation_probe'; title = 'Isolation Probe'; version = '0.0.0' }
    }
    $result.InitMs = [int]$sw.ElapsedMilliseconds
    if ($init.Status -ne 'ok') { $result.Error = "initialize=$($init.Status)"; return $result }
    $proc.StandardInput.WriteLine((@{ method = 'initialized'; params = @{} } | ConvertTo-Json -Compress))
    $proc.StandardInput.Flush()

    $account = Send-Rpc -Process $proc -Id 2 -Method 'account/read' -TimeoutSec $TimeoutSeconds -Params @{ refreshToken = $false }
    if ($account.Status -ne 'ok') {
      $result.Error = "account_read=$($account.Status)"
    } else {
      $obj = $account.Object
      $hasError = $null -ne $obj.error
      if ($hasError) {
        $result.Error = 'account_read_rpc_error'
      } else {
        $acc = $obj.result.account
        $result.AccountPresent = ($null -ne $acc)
        if ($null -ne $acc -and $acc.type) { $result.AccountType = [string]$acc.type }
        if ($null -ne $obj.result.requiresOpenaiAuth) {
          $result.RequiresOpenaiAuth = [bool]$obj.result.requiresOpenaiAuth
        }
      }
    }

    # 额度读取：两个场景都不满足前置条件，预期返回错误且不发网络请求
    $limits = Send-Rpc -Process $proc -Id 3 -Method 'account/rateLimits/read' -TimeoutSec $TimeoutSeconds -Params @{}
    if ($limits.Status -ne 'ok') {
      $result.RateLimits = $limits.Status
    } elseif ($null -ne $limits.Object.error) {
      $result.RateLimits = 'error'
      if ($null -ne $limits.Object.error.code) { $result.RateLimitsCode = [string]$limits.Object.error.code }
    } else {
      $result.RateLimits = 'ok'
    }

    $sw.Restart()
    $proc.StandardInput.Close()
    if (-not $proc.WaitForExit(10000)) {
      $result.Error = ($result.Error + ' exit_timeout').Trim()
    }
    $result.ExitMs = [int]$sw.ElapsedMilliseconds
    $result.TotalMs = [int]$totalSw.ElapsedMilliseconds
  } catch {
    $result.Error = ($result.Error + ' exception').Trim()
  } finally {
    # stderr 同样可能泄漏（CLI warning/log 走 stderr），真实账户复用前必须纳入敏感检查
    if ($stderrText -and $stderrText.Length -gt 0) {
      foreach ($line in ($stderrText.ToString() -split "`r?`n")) { Test-Sensitive -Line $line }
    }
    # 只清理本脚本启动的进程树（含孙进程），绝不触碰用户已有进程
    $owned = @($proc.Id)
    $children = @(Get-CimInstance Win32_Process -Filter "ParentProcessId=$($proc.Id)" -ErrorAction SilentlyContinue |
      Select-Object -ExpandProperty ProcessId)
    $owned += $children
    foreach ($child in $children) {
      $owned += @(Get-CimInstance Win32_Process -Filter "ParentProcessId=$child" -ErrorAction SilentlyContinue |
        Select-Object -ExpandProperty ProcessId)
    }
    Start-Sleep -Milliseconds 300
    $alive = @(Get-Process -Id $owned -ErrorAction SilentlyContinue)
    $result.Residual = $alive.Count
    foreach ($p in $alive) {
      if ($preexisting -notcontains $p.Id) { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue }
    }
    Get-EventSubscriber | Where-Object { $_.SourceObject -eq $proc } | Unregister-Event -ErrorAction SilentlyContinue
    $proc.Dispose()
  }
  return [pscustomobject]$result
}

# ---- 并发双实例：两个 CODEX_HOME 同时存活时，各自必须只读到自己的凭据 ----
function Invoke-ConcurrentPair {
  param([string]$HomeA, [string]$HomeB)

  $preexisting = @(Get-Process -Name 'codex' -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Id)
  $procs = @()
  $stderrBuilders = @()
  $types = @{ A = 'n/a'; B = 'n/a' }
  $residual = 0

  try {
    foreach ($h in @($HomeA, $HomeB)) {
      $psi = New-Object System.Diagnostics.ProcessStartInfo
      $psi.FileName = $CodexExe
      $psi.Arguments = ($CliArgs -join ' ')
      $psi.UseShellExecute = $false
      $psi.CreateNoWindow = $true
      $psi.RedirectStandardInput = $true
      $psi.RedirectStandardOutput = $true
      $psi.RedirectStandardError = $true
      $psi.StandardOutputEncoding = [System.Text.Encoding]::UTF8
      $psi.StandardErrorEncoding = [System.Text.Encoding]::UTF8
      $psi.EnvironmentVariables['CODEX_HOME'] = $h
      $p = New-Object System.Diagnostics.Process
      $p.StartInfo = $psi
      [void]$p.Start()
      $p.BeginErrorReadLine()
      $procs += $p
    }

    # 两进程同时存活期间交替握手
    for ($i = 0; $i -lt $procs.Count; $i++) {
      $init = Send-Rpc -Process $procs[$i] -Id 1 -Method 'initialize' -TimeoutSec $TimeoutSeconds -Params @{
        clientInfo = @{ name = 'codex_taskbar_isolation_probe'; title = 'Isolation Probe'; version = '0.0.0' }
      }
      if ($init.Status -ne 'ok') { $types[($i -eq 0 ? 'A' : 'B')] = "init=$($init.Status)"; continue }
      $procs[$i].StandardInput.WriteLine((@{ method = 'initialized'; params = @{} } | ConvertTo-Json -Compress))
      $procs[$i].StandardInput.Flush()
    }

    # 交替查询：验证并发存活时不会串号
    for ($i = 0; $i -lt $procs.Count; $i++) {
      $label = if ($i -eq 0) { 'A' } else { 'B' }
      $acc = Send-Rpc -Process $procs[$i] -Id 2 -Method 'account/read' -TimeoutSec $TimeoutSeconds -Params @{ refreshToken = $false }
      if ($acc.Status -ne 'ok') { $types[$label] = "read=$($acc.Status)"; continue }
      $a = $acc.Object.result.account
      $types[$label] = if ($null -eq $a) { 'null' } else { [string]$a.type }
    }
  } catch {
    $types['A'] = 'exception'
  } finally {
    $owned = @()
    foreach ($p in $procs) {
      $owned += $p.Id
      $owned += @(Get-CimInstance Win32_Process -Filter "ParentProcessId=$($p.Id)" -ErrorAction SilentlyContinue |
        Select-Object -ExpandProperty ProcessId)
    }
    foreach ($p in $procs) {
      try { $p.StandardInput.Close() } catch { }
      [void]$p.WaitForExit(5000)
    }
    Start-Sleep -Milliseconds 300
    $alive = @(Get-Process -Id $owned -ErrorAction SilentlyContinue)
    $residual = $alive.Count
    foreach ($p in $alive) {
      if ($preexisting -notcontains $p.Id) { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue }
    }
    foreach ($p in $procs) {
      Get-EventSubscriber | Where-Object { $_.SourceObject -eq $p } | Unregister-Event -ErrorAction SilentlyContinue
      $p.Dispose()
    }
  }
  return [pscustomobject]@{ A = $types['A']; B = $types['B']; Residual = $residual }
}

# ---- 前提固化：否则"空 home 返回 null"无法区分"隔离生效"与"本来就无账户" ----
# 只检查默认凭据文件是否存在，绝不读取其内容
$defaultAuth = Join-Path $env:USERPROFILE '.codex\auth.json'
if (-not (Test-Path -LiteralPath $defaultAuth)) {
  throw '前提不成立：默认凭据文件不存在，空 home 场景将失去隔离证明力（本脚本只检查存在性，不读取内容）'
}
if ($env:OPENAI_API_KEY) {
  throw '前提不成立：环境变量 OPENAI_API_KEY 已设置，可能绕过 CODEX_HOME 注入凭据；生产实现必须清理子进程继承的凭据环境变量'
}

# ---- 准备两个隔离 home ----
$scratchRoot = if ($env:PI_SCRATCH_DIR) { $env:PI_SCRATCH_DIR } else { Join-Path $PSScriptRoot '..\target' }
$root = Join-Path $scratchRoot ('isolation-' + [Guid]::NewGuid().ToString('N'))
$homeEmpty = Join-Path $root 'home-empty'
$homeFake = Join-Path $root 'home-fakekey'
New-Item -ItemType Directory -Force -Path $homeEmpty | Out-Null
New-Item -ItemType Directory -Force -Path $homeFake | Out-Null
# 自造假凭据：仅用于证明 CLI 读取的是 CODEX_HOME 下的文件，而非默认目录
'{ "OPENAI_API_KEY": "' + $FakeKey + '" }' | Set-Content -LiteralPath (Join-Path $homeFake 'auth.json') -Encoding UTF8

$rows = New-Object System.Collections.Generic.List[object]
try {
  for ($i = 1; $i -le $Rounds; $i++) {
    $rows.Add((Invoke-Probe -CodexHome $homeEmpty -Label 'empty'))
    $rows.Add((Invoke-Probe -CodexHome $homeFake -Label 'fakekey'))
  }
  # 凭据存储模式矩阵：确定 file / keyring / auto 在本机的实际行为（同一假凭据 home）
  foreach ($mode in @('file', 'keyring', 'auto', 'ephemeral')) {
    for ($i = 1; $i -le 2; $i++) {
      $rows.Add((Invoke-Probe -CodexHome $homeFake -Label "mode-$mode" -StorageMode $mode))
    }
  }
  # 并发双实例：多账户目标形态下两个 CODEX_HOME 同时存活
  $concurrent = Invoke-ConcurrentPair -HomeA $homeEmpty -HomeB $homeFake
} finally {
  Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue
}

$rows | Format-Table Label, InitMs, TotalMs, AccountPresent, AccountType, RequiresOpenaiAuth, RateLimits, RateLimitsCode, ExitMs, Residual, Error -AutoSize

$empty = @($rows | Where-Object { $_.Label -eq 'empty' })
$fake = @($rows | Where-Object { $_.Label -eq 'fakekey' })
$initMs = @($rows | Where-Object { $_.InitMs -ge 0 } | Select-Object -ExpandProperty InitMs | Sort-Object)
$p50 = if ($initMs.Count) { $initMs[[int][math]::Floor(($initMs.Count - 1) * 0.5)] } else { -1 }
$p95 = if ($initMs.Count) { $initMs[[int][math]::Floor(($initMs.Count - 1) * 0.95)] } else { -1 }
$exitMs = @($rows | Where-Object { $_.ExitMs -ge 0 } | Select-Object -ExpandProperty ExitMs | Sort-Object)
$exitP95 = if ($exitMs.Count) { $exitMs[[int][math]::Floor(($exitMs.Count - 1) * 0.95)] } else { -1 }
$totalMs = @($rows | Where-Object { $_.TotalMs -ge 0 } | Select-Object -ExpandProperty TotalMs | Sort-Object)
$totalP50 = if ($totalMs.Count) { $totalMs[[int][math]::Floor(($totalMs.Count - 1) * 0.5)] } else { -1 }
$totalP95 = if ($totalMs.Count) { $totalMs[[int][math]::Floor(($totalMs.Count - 1) * 0.95)] } else { -1 }

$failures = New-Object System.Collections.Generic.List[string]

# V1/V2：空 home 必须读不到任何账户（默认目录有真实登录，隔离失效会返回非 null）
if (@($empty | Where-Object { $_.AccountPresent -ne $false }).Count -gt 0) {
  $failures.Add('V2 空 CODEX_HOME 仍读到账户：隔离失效')
}
# V1/V2：假 key home 必须读到 apiKey 类型，而非默认目录的真实 ChatGPT 账户
if (@($fake | Where-Object { $_.AccountType -ne 'apiKey' }).Count -gt 0) {
  $failures.Add('V2 假 key home 未读到 apiKey：CODEX_HOME 未生效')
}
# 凭据存储模式：file 必须读到假 key；keyring 不得读文件凭据
$modeFile = @($rows | Where-Object { $_.Label -eq 'mode-file' })
$modeKeyring = @($rows | Where-Object { $_.Label -eq 'mode-keyring' })
$modeAuto = @($rows | Where-Object { $_.Label -eq 'mode-auto' })
if (@($modeFile | Where-Object { $_.AccountType -ne 'apiKey' }).Count -gt 0) {
  $failures.Add('存储模式 file 未读到假 key')
}
if (@($modeKeyring | Where-Object { $_.AccountPresent -ne $false }).Count -gt 0) {
  $failures.Add('存储模式 keyring 仍读到文件凭据：隔离语义不符')
}
$modeEphemeral = @($rows | Where-Object { $_.Label -eq 'mode-ephemeral' })

# 并发双实例：两 home 同时存活时不得串号
if ($concurrent.A -ne 'null') { $failures.Add("并发场景 A（空 home）读到账户：$($concurrent.A)") }
if ($concurrent.B -ne 'apiKey') { $failures.Add("并发场景 B（假 key）未读到 apiKey：$($concurrent.B)") }
if ($concurrent.Residual -ne 0) { $failures.Add("并发场景存在残留进程：$($concurrent.Residual)") }

# V3：残留进程
if (@($rows | Where-Object { $_.Residual -ne 0 }).Count -gt 0) {
  $failures.Add('V3 存在本脚本启动的残留进程')
}
# V6：敏感泄漏
if ($script:SensitiveHits -gt 0) {
  $failures.Add("V6 捕获到敏感模式命中 $($script:SensitiveHits) 次：$((($script:SensitiveSamples | Sort-Object -Unique) -join ', '))")
}
# 额度读取在两个场景都不得成功（未认证 / 非 ChatGPT）
if (@($rows | Where-Object { $_.RateLimits -eq 'ok' }).Count -gt 0) {
  $failures.Add('未认证或 apiKey 场景下额度读取意外成功')
}
if (@($rows | Where-Object { $_.Error -ne '' }).Count -gt 0) {
  $failures.Add('存在探测错误，见表格 Error 列')
}

[pscustomobject]@{
  CodexExe        = $CodexExe
  Rounds          = $Rounds
  InitMsP50       = $p50
  InitMsP95       = $p95
  ExitMsP95       = $exitP95
  TotalMsP50      = $totalP50
  TotalMsP95      = $totalP95
  SensitiveHits   = $script:SensitiveHits
  EmptyAccountNull = (@($empty | Where-Object { $_.AccountPresent -eq $false }).Count -eq $empty.Count)
  FakeKeyIsApiKey  = (@($fake | Where-Object { $_.AccountType -eq 'apiKey' }).Count -eq $fake.Count)
  TotalResidual    = (@($rows | Measure-Object -Property Residual -Sum).Sum)
  StorageFileIsApiKey  = (@($modeFile | Where-Object { $_.AccountType -eq 'apiKey' }).Count -eq $modeFile.Count)
  StorageKeyringIsNull = (@($modeKeyring | Where-Object { $_.AccountPresent -eq $false }).Count -eq $modeKeyring.Count)
  StorageAutoAccount   = $(if ($modeAuto.Count) { if ($modeAuto[0].AccountType) { $modeAuto[0].AccountType } else { 'null' } } else { 'n/a' })
  StorageEphemeralAccount = $(if ($modeEphemeral.Count) { if ($modeEphemeral[0].AccountType) { $modeEphemeral[0].AccountType } else { 'null' } } else { 'n/a' })
  ConcurrentA          = $concurrent.A
  ConcurrentB          = $concurrent.B
  ConcurrentResidual   = $concurrent.Residual
} | Format-List

if ($failures.Count -gt 0) {
  'RESULT: Fail'
  $failures | ForEach-Object { "  - $_" }
  exit 1
}
'RESULT: Pass'
exit 0
