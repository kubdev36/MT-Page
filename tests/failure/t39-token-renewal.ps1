# T39: renewing the access token of a connected Zalo page (ADR-030), against the Zalo simulator of mtm-sim, whose
# refresh tokens work once, like Zalo's.
# A: connected with a refresh token -> renewed at once; replies go out with the new token (the old one no longer works).
# B: Zalo says the token expired -> the reply fails at once, the page is token_invalid, renewed within seconds,
#    active again; the agent resends and the customer gets it once.
# C: a refresh token Zalo refuses -> the page stays token_invalid with Zalo's reason and is no longer renewed.
# At the end the page is one of the configuration again, as before the test.
param([int]$Count = 6)
. "$PSScriptRoot\..\..\scripts\lib.ps1"
Wait-Ready
$run = New-RunId "t39"
$oa = "oa-test-001"
$key = [Convert]::ToBase64String([byte[]](1..32 | ForEach-Object { Get-Random -Maximum 256 }))
$workerEnv = @{ ZALO_API_URL = $PlatformUrl; ZALO_OAUTH_URL = $PlatformUrl; CHANNEL_SECRET_KEY = $key
    ZALO_APP_ID = "zalo-app-test"; ZALO_APP_SECRET = "zalo-app-secret-test" }
$refresh = 7   # the API and the worker read the pages every 5 s

function Connect-Oa([string]$Access, [string]$Renew) {
    Push-Location $Backend
    try {
        $env:CHANNEL_SECRET_KEY = $key; $env:MTM_PAGE_TOKEN = $Access; $env:MTM_PAGE_REFRESH_TOKEN = $Renew
        & $ApiExe page connect $oa --platform zalo_oa --external-id $oa | Out-Host
        return $LASTEXITCODE -eq 0
    } finally {
        Remove-Item env:CHANNEL_SECRET_KEY, env:MTM_PAGE_TOKEN, env:MTM_PAGE_REFRESH_TOKEN -ErrorAction SilentlyContinue
        Pop-Location
    }
}
function Send-Json([string]$Url, $Body) {
    Invoke-RestMethod -Method Post -Uri $Url -ContentType "application/json" -Body ($Body | ConvertTo-Json -Depth 5 -Compress)
}
function Get-Zalo { Invoke-RestMethod "$PlatformUrl/admin/zalo/state" }
function Get-Received([string]$Match) { (Get-Zalo).messages | Where-Object { $_.src -eq 0 -and $_.text.Contains($Match) } }
function Get-Count([string]$Like, [string]$Status) {
    [int](Invoke-Psql "SELECT count(*) FROM messages WHERE external_message_id LIKE 'out-$Like' AND delivery_status = '$Status'")
}
function Wait-Decided([string]$Like, [int]$Seconds) {
    $deadline = (Get-Date).AddSeconds($Seconds)
    while ((Get-Date) -lt $deadline -and (Get-Count $Like "sending") -gt 0) { Start-Sleep 1 }
}
function Wait-For([scriptblock]$Done, [int]$Seconds) {
    $deadline = (Get-Date).AddSeconds($Seconds)
    while ((Get-Date) -lt $deadline -and -not (& $Done)) { Start-Sleep -Milliseconds 500 }
    return [bool](& $Done)
}
# status, whether it renews, and the token's expiry as epoch seconds (0: unknown).
function Get-Page {
    Invoke-Psql "SELECT source || ' ' || status || ' ' || (refresh_at IS NOT NULL) || ' ' || COALESCE(extract(epoch FROM credentials_expires_at)::bigint, 0) FROM pages WHERE channel_id = '$oa'"
}
function Get-Refreshes { [int](Get-Zalo).counters.tokenRefreshes }

$before = Invoke-Psql "SELECT source || ' ' || status || ' ' || (credentials IS NOT NULL) FROM pages WHERE channel_id = '$oa'"
try {
    Write-Step "T39 ${run}: 3 conversations on $oa"
    $ok0 = Invoke-Sim @("send", "--run", $run, "--count", 3, "--rate", 50, "--conversations", 3, "--channel", $oa)
    $ok0 = $ok0 -and (Invoke-Sim @("verify", "--run", $run, "--wait", 30))
    Start-Platform
    Invoke-Psql "SELECT cu.external_customer_id FROM conversations c JOIN customers cu ON cu.id = c.customer_id WHERE c.external_conversation_id LIKE '$run-conv-%'" |
        Where-Object { $_ } | ForEach-Object {
            Send-Json "$PlatformUrl/admin/zalo/message" @{ oaId = $oa; userId = $_; text = "hi" } | Out-Null
        }
    Stop-Worker
    Start-Sleep -Milliseconds 500
    Start-Worker "t39" $workerEnv | Out-Null

    Write-Step "A. connected with a refresh token"
    $connectedA = Connect-Oa "at-$oa-1" "rt-$oa-1"
    $renewedA = Wait-For { (Get-Page) -match "^connected active true [1-9]" } 30
    $pageA = Get-Page; $refreshesA = Get-Refreshes
    $inADay = ([int64]($pageA -split " ")[3]) - [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
    Start-Sleep $refresh
    $okA = Invoke-Sim @("reply", "--run", $run, "--count", $Count)
    Wait-Decided "$run-r%" 60
    $sentA = Get-Count "$run-r%" "sent"; $receivedA = @(Get-Received "($run)").Count
    Write-Host "page=$pageA renewals=$refreshesA expires in ${inADay}s sent=$sentA/$Count received=$receivedA"

    Write-Step "B. Zalo says the token expired"
    Send-Json "$PlatformUrl/admin/zalo/config" @{ expireAccessTokens = $true } | Out-Null
    $conv = Invoke-Psql "SELECT id FROM conversations WHERE external_conversation_id LIKE '$run-conv-%' ORDER BY id LIMIT 1"
    $b = Send-Json "$ApiUrl/conversations/$conv/messages" @{ clientMessageId = "$run-b"; content = "B $run" }
    Wait-Decided "$run-b" 30
    $failedB = [int](Invoke-Psql "SELECT count(*) FROM messages WHERE external_message_id = 'out-$run-b' AND delivery_status = 'failed' AND delivery_attempts = 1 AND delivery_error LIKE '%(-220)%'")
    $activeB = Wait-For { (Get-Page) -match "^connected active true" -and (Get-Refreshes) -eq ($refreshesA + 1) } 30
    $pageB = Get-Page
    Start-Sleep $refresh
    Invoke-RestMethod -Method Post "$ApiUrl/messages/$($b.id)/retry" | Out-Null
    Wait-Decided "$run-b" 30
    $sentB = Get-Count "$run-b" "sent"; $receivedB = @(Get-Received "B $run").Count
    Write-Host "failed at once=$failedB page=$pageB renewed=$activeB sent=$sentB received=$receivedB"

    Write-Step "C. a refresh token Zalo refuses"
    $connectedC = Connect-Oa "at-wrong" "rt-wrong"
    $refusedC = Wait-For { (Get-Page) -match "^connected token_invalid false" } 30
    $reasonC = Invoke-Psql "SELECT status_detail FROM pages WHERE channel_id = '$oa'"
    Start-Sleep 12   # longer than a renewal round
    $refreshesC = Get-Refreshes
    Write-Host "page=$(Get-Page) reason=$reasonC renewals=$refreshesC"
} finally {
    Invoke-Psql "UPDATE pages SET source = 'config', external_id = NULL, status = 'active', status_detail = NULL, status_checked_at = NULL, credentials = NULL, credentials_expires_at = NULL, refresh_at = NULL, last_event_at = NULL WHERE channel_id = '$oa'" | Out-Null
    Start-Platform @("--receipts-url", "$ApiUrl/webhooks/mock/receipts")
    Restart-Worker
    Start-Sleep $refresh
}
$after = Invoke-Psql "SELECT source || ' ' || status || ' ' || (credentials IS NOT NULL) FROM pages WHERE channel_id = '$oa'"

$checks = [ordered]@{
    "conversations created, replies accepted"                         = ($ok0 -and $okA)
    "A renewed at once after connecting, expiry known (about 25 h)"   = ($connectedA -and $renewedA -and $refreshesA -eq 1 -and $inADay -gt 24 * 3600 -and $inADay -le 25 * 3600)
    "A every reply sent with the renewed token"                       = ($sentA -eq $Count -and $receivedA -eq $Count)
    "B expired: failed at once, renewed, page active again"           = ($failedB -eq 1 -and $activeB)
    "B the agent's resend received once"                              = ($sentB -eq 1 -and $receivedB -eq 1)
    "C refused refresh token: token_invalid with the reason, stopped" = ($connectedC -and $refusedC -and $reasonC -like "*-14014*" -and $refreshesC -eq $refreshesA + 1)
    "page back to the configuration"                                  = ($after -eq $before)
}
$pass = $true
foreach ($k in $checks.Keys) { Write-Host "$(if ($checks[$k]) { 'PASS' } else { 'FAIL' }) $k"; $pass = $pass -and $checks[$k] }
Write-Result "T39" $pass
