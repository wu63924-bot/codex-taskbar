#Requires -Version 7.0
# 批次 A 契约 Mock：只读已生成的 schema；不启动进程、不联网、不访问凭据存储。
param([Parameter(Mandatory)][string]$SchemaDir)
$ErrorActionPreference = 'Stop'
function Assert($Condition, [string]$Case) {
    if (-not $Condition) { throw "FAIL: $Case" }
}
function Schema([string]$File) {
    Get-Content -LiteralPath (Join-Path $SchemaDir $File) -Raw | ConvertFrom-Json -AsHashtable
}
$requests = (Schema 'ClientRequest.json').oneOf | ForEach-Object { $_.properties.method.enum }
$notices = (Schema 'ServerNotification.json').oneOf | ForEach-Object { $_.properties.method.enum }
foreach ($method in 'account/login/start','account/login/cancel','account/read','account/rateLimits/read') {
    Assert ($method -cin $requests) "request $method"
}
foreach ($method in 'account/login/completed','account/updated') {
    Assert ($method -cin $notices) "notification $method"
}
$start = (Schema 'v2/LoginAccountParams.json').oneOf | Where-Object { $_.properties.type.enum -ccontains 'chatgpt' }
$browser = (Schema 'v2/LoginAccountResponse.json').oneOf | Where-Object { $_.properties.type.enum -ccontains 'chatgpt' }
Assert (@($start).Count -eq 1 -and @($browser).Count -eq 1) 'unique browser variants'
Assert ($start.required -ccontains 'type') 'browser request discriminant'
Assert (('authUrl' -cin $browser.required) -and ('loginId' -cin $browser.required)) 'browser response fields'
$done = Schema 'v2/AccountLoginCompletedNotification.json'
Assert (($done.required -ccontains 'success') -and $done.properties.Contains('loginId')) 'completion correlation fields'
# loginId 在核查版本中不是必填；客户端必须处理缺失，不能把通知当成归属证明。
Assert ((Schema 'v2/CancelLoginAccountParams.json').required -ccontains 'loginId') 'cancel correlation field'

# 内存模型仅用于固定验收行为。Binding 代表此次采集使用的本地凭据引用，不是平台身份或额度池 ID。
function New-Attempt($Id, $Provider, $Generation, $Binding, $LoginId = '') {
    @{ Id=$Id; Provider=$Provider; Generation=$Generation; Binding=$Binding; LoginId=$LoginId
       State= $(if ($Provider -eq 'codex') { 'WaitingLogin' } else { 'Verifying' }); Quota=$null }
}
function Complete-Login($Attempt, $Notice) {
    if ($Attempt.State -ne 'WaitingLogin' -or -not $Notice.loginId -or $Notice.loginId -cne $Attempt.LoginId) { return }
    $Attempt.State = if ($Notice.success -is [bool] -and $Notice.success) { 'Verifying' } else { 'Failed' }
}
function Complete-Sample($Attempt, $Reply) {
    if ($Attempt.State -ne 'Verifying' -or $Reply.Id -cne $Attempt.Id -or
        $Reply.Generation -ne $Attempt.Generation -or $Reply.Binding -cne $Attempt.Binding) { return }
    if ($Reply.Status -ne 200 -or $null -eq $Reply.Quota) { return }
    $Attempt.Quota = $Reply.Quota
    $Attempt.State = 'Confirming'
}
function Confirm-Binding($Attempt, [bool]$Saved) {
    # 显式确认读数归属后才提交；持久化失败时不发布，可重试。
    if ($Attempt.State -eq 'Confirming' -and $Saved) { $Attempt.State = 'Connected' }
}
function Is-Visible($Attempt) { $Attempt.State -eq 'Connected' }

$failed = New-Attempt 'local-failed' 'codex' 1 'home-failed' 'login-failed'
Complete-Login $failed @{loginId='login-failed';success=$false}
Assert ($failed.State -eq 'Failed' -and -not (Is-Visible $failed)) 'explicit login failure does not publish'
$a = New-Attempt 'local-a' 'codex' 1 'home-a' 'login-a'
$b = New-Attempt 'local-b' 'opencode' 1 'key-ref-b'
Complete-Login $a ('{"loginId":"login-b","success":true}' | ConvertFrom-Json -AsHashtable)
Complete-Login $a ('{"success":true}' | ConvertFrom-Json -AsHashtable)
Assert ($a.State -eq 'WaitingLogin') 'foreign or missing loginId ignored'
Complete-Login $a ('{"loginId":"login-a","success":true}' | ConvertFrom-Json -AsHashtable)
Assert ($a.State -eq 'Verifying' -and -not (Is-Visible $a)) 'OAuth success alone does not publish'
$sample = @{ Id='local-a'; Generation=1; Binding='home-a'; Status=200; Quota=@{ five_hour=0; weekly=62 } }
Complete-Sample $b $sample
foreach ($status in 401,403,429,500) {
    Complete-Sample $b @{ Id='local-b'; Generation=1; Binding='key-ref-b'; Status=$status; Quota=$sample.Quota }
}
Complete-Sample $b @{ Id='local-b'; Generation=1; Binding='key-ref-b'; Status=200; Quota=$null }
Assert ($b.State -eq 'Verifying' -and $null -eq $b.Quota) 'wrong instance, HTTP errors or missing quota cannot publish'
Complete-Sample $a $sample
Confirm-Binding $a $false
Assert ($a.State -eq 'Confirming' -and -not (Is-Visible $a)) 'commit failure does not publish'
Confirm-Binding $a $true
Assert ((Is-Visible $a) -and $a.Quota.five_hour -eq 0 -and $a.Quota.weekly -eq 62) 'confirmed connection publishes both windows including zero'

$old = New-Attempt 'local-a' 'codex' 2 'home-staged' 'login-staged'
$old.State = 'Cancelled'
Complete-Login $old @{loginId='login-staged';success=$true}
Assert ($old.State -eq 'Cancelled' -and (Is-Visible $a)) 'cancelled reconnect ignores late success and preserves active connection'
$new = New-Attempt 'local-a' 'codex' 3 'home-a' 'login-new'
Complete-Login $new @{loginId='login-new';success=$true}
Assert ($new.State -eq 'Verifying') 'reconnect can verify'
Complete-Sample $new $sample
Assert ($new.State -eq 'Verifying') 'old generation ignored'
$foreign = $sample.Clone()
$foreign.Generation = 3
$foreign.Binding = 'home-other'
Complete-Sample $new $foreign
Assert ($new.State -eq 'Verifying') 'foreign binding ignored'
Complete-Sample $b @{ Id='local-b'; Generation=1; Binding='key-ref-b'; Status=200; Quota=@{ five_hour=0; weekly=62 } }
Confirm-Binding $b $true
Assert ((Is-Visible $a) -and (Is-Visible $b) -and $a.Id -cne $b.Id) 'equal readings do not merge connections'
foreach ($state in 'Disconnected','Invalid','Unverified') {
    $a.State=$state; $a.Quota=$null
    Complete-Sample $a $sample
    Assert (-not (Is-Visible $a) -and $null -eq $a.Quota -and (Is-Visible $b)) "$state does not surface old quota or affect B"
}
'PASS: CLI schema and offline connection contract'
