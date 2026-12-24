# T37: a page connected with `mtm-api page connect` (ADR-030). Its token is sealed in the database; the worker opens it
# with CHANNEL_SECRET_KEY and sends through the Zalo-style API without ZALO_ACCESS_TOKENS.
# A: replies to the connected OA reach the customer through Zalo; the database holds no token in clear.
# B: Zalo refuses the token -> the reply fails at once with Zalo's reason, and the page is marked token_invalid.
# C: connected again with a good token -> the agent resends that reply, it goes out once, the page is active again.
# D: disconnected -> its token is deleted and the inbox no longer takes replies for it.
# At the end the page is one of the configuration again, as before the test.
param([int]$Count = 6)
. "$PSScriptRoot\..\..\scripts\lib.ps1"
Wait-Ready
$run = New-RunId "t37"
$oa = "oa-test-001"
$goodToken = "at-$oa-1"   # what the simulated Zalo gives this OA
$key = [Convert]::ToBase64String([byte[]](1..32 | ForEach-Object { Get-Random -Maximum 256 }))
# No ZALO_ACCESS_TOKENS: the only token is the one in the database.
$workerEnv = @{ ZALO_API_URL = $PlatformUrl; CHANNEL_SECRET_KEY = $key }
$refresh = 7   # the API and the worker read the pages every 5 s

function Invoke-Page([string[]]$PageArgs, [string]$Token = "") {
    Push-Location $Backend
    try {
        $env:CHANNEL_SECRET_KEY = $key
        if ($Token) { $env:MTM_PAGE_TOKEN = $Token }
        & $ApiExe page @PageArgs | Out-Host
        return $LASTEXITCODE -eq 0
    } finally {
        Remove-Item env:CHANNEL_SECRET_KEY, env:MTM_PAGE_TOKEN -ErrorAction SilentlyContinue
        Pop-Location
    }
}
function Connect-Oa([string]$Token) { Invoke-Page @("connect", $oa, "--platform", "zalo_oa", "--external-id", $oa) $Token }
function Send-Json([string]$Url, $Body) {
    Invoke-RestMethod -Method Post -Uri $Url -ContentType "application/json" -Body ($Body | ConvertTo-Json -Depth 5 -Compress)
}
function Get-Received([string]$Match) {
    (Invoke-RestMethod "$PlatformUrl/admin/zalo/state").messages | Where-Object { $_.src -eq 0 -and $_.text.Contains($Match) }
}
function Get-Count([string]$Like, [string]$Status) {
    [int](Invoke-Psql "SELECT count(*) FROM messages WHERE external_message_id LIKE 'out-$Like' AND delivery_status = '$Status'")
}
function Wait-Decided([string]$Like, [int]$Seconds) {
    $deadline = (Get-Date).AddSeconds($Seconds)
    while ((Get-Date) -lt $deadline -and (Get-Count $Like "sending") -gt 0) { Start-Sleep 1 }
}
function Get-Page { Invoke-Psql "SELECT source || ' ' || status || ' ' || (credentials IS NOT NULL) FROM pages WHERE channel_id = '$oa'" }

$before = Get-Page
try {
    Write-Step "T37 ${run}: 3 conversations on $oa"
    $ok0 = Invoke-Sim @("send", "--run", $run, "--count", 3, "--rate", 50, "--conversations", 3, "--channel", $oa)
    $ok0 = $ok0 -and (Invoke-Sim @("verify", "--run", $run, "--wait", 30))
    Start-Platform
    # Zalo accepts a message only for a user who wrote to the OA before.
    Invoke-Psql "SELECT cu.external_customer_id FROM conversations c JOIN customers cu ON cu.id = c.customer_id WHERE c.external_conversation_id LIKE '$run-conv-%'" |
        Where-Object { $_ } | ForEach-Object {
            Send-Json "$PlatformUrl/admin/zalo/message" @{ oaId = $oa; userId = $_; text = "hi" } | Out-Null
        }
    Stop-Worker
    Start-Sleep -Milliseconds 500
    Start-Worker "t37" $workerEnv | Out-Null

    Write-Step "A. connected from the command line, $Count replies"
    $connectedA = Connect-Oa $goodToken
    $clear = [int](Invoke-Psql "SELECT count(*) FROM pages WHERE channel_id = '$oa' AND position(convert_to('$goodToken', 'UTF8') IN credentials) > 0")
    $pageA = Get-Page
    Start-Sleep $refresh
    $okA = Invoke-Sim @("reply", "--run", $run, "--count", $Count)
    Wait-Decided "$run-r%" 60
    $sentA = Get-Count "$run-r%" "sent"; $receivedA = @(Get-Received "($run)").Count
    Write-Host "page=$pageA token in clear=$clear sent=$sentA/$Count received through Zalo=$receivedA"

    Write-Step "B. a token Zalo refuses"
    $connectedB = Connect-Oa "at-wrong"
    Start-Sleep $refresh
    $conv = Invoke-Psql "SELECT id FROM conversations WHERE external_conversation_id LIKE '$run-conv-%' ORDER BY id LIMIT 1"
    $b = Send-Json "$ApiUrl/conversations/$conv/messages" @{ clientMessageId = "$run-b"; content = "B $run" }
    Wait-Decided "$run-b" 30
    $failedB = [int](Invoke-Psql "SELECT count(*) FROM messages WHERE external_message_id = 'out-$run-b' AND delivery_status = 'failed' AND delivery_attempts = 1 AND delivery_error LIKE '%(-216)%'")
    $pageB = Get-Page
    Write-Host "failed at once with Zalo's reason=$failedB page=$pageB"

    Write-Step "C. connected again, the agent resends"
    $connectedC = Connect-Oa $goodToken
    $pageC0 = Get-Page
    Start-Sleep $refresh
    Invoke-RestMethod -Method Post "$ApiUrl/messages/$($b.id)/retry" | Out-Null
    Wait-Decided "$run-b" 30
    $sentC = Get-Count "$run-b" "sent"; $receivedC = @(Get-Received "B $run").Count
    Write-Host "page after connect=$pageC0 sent=$sentC received=$receivedC"

    Write-Step "D. disconnected"
    $disconnected = Invoke-Page @("disconnect", $oa)
    $pageD = Get-Page
    Start-Sleep $refresh
    $refused = $false
    try { Send-Json "$ApiUrl/conversations/$conv/messages" @{ clientMessageId = "$run-d"; content = "D $run" } | Out-Null }
    catch { $refused = $_.Exception.Response.StatusCode.value__ -eq 404 }
    Write-Host "page=$pageD reply refused by the inbox=$refused"
} finally {
    # Back to a page of the configuration (MOCK_CHANNELS), a healthy platform and a normal worker.
    Invoke-Psql "UPDATE pages SET source = 'config', external_id = NULL, status = 'active', status_detail = NULL, status_checked_at = NULL, credentials = NULL, credentials_expires_at = NULL WHERE channel_id = '$oa'" | Out-Null
    Start-Platform
    Restart-Worker
    Start-Sleep $refresh
}
$after = Get-Page

$checks = [ordered]@{
    "conversations created, replies accepted"                    = ($ok0 -and $okA)
    "A connected: sealed in the database, no token in clear"     = ($connectedA -and $pageA -eq "connected active true" -and $clear -eq 0)
    "A every reply sent through Zalo with the database's token"  = ($sentA -eq $Count -and $receivedA -eq $Count)
    "B refused token: failed at once with the reason, page marked" = ($connectedB -and $failedB -eq 1 -and $pageB -eq "connected token_invalid true")
    "C connected again: active, the resent reply received once"  = ($connectedC -and $pageC0 -eq "connected active true" -and $sentC -eq 1 -and $receivedC -eq 1)
    "D disconnected: token deleted, no more replies"             = ($disconnected -and $pageD -eq "connected disconnected false" -and $refused)
    "page back to the configuration"                             = ($after -eq "config active false" -and $after -eq $before)
}
$pass = $true
foreach ($k in $checks.Keys) { Write-Host "$(if ($checks[$k]) { 'PASS' } else { 'FAIL' }) $k"; $pass = $pass -and $checks[$k] }
Write-Result "T37" $pass
