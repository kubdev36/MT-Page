# T25 locations (ADR-015): customers' coordinates, each message sent twice.
# A: stored once, the same coordinates over REST, shown in the conversation list, nothing queued for download.
# B: while the worker is down the pending message has them too.
# C: refused (400): out of range, no coordinates, a url instead, an unknown field.
. "$PSScriptRoot\..\..\scripts\lib.ps1"
Wait-Ready
$run = New-RunId "t25"
$points = @(10.7642473, 106.6564314), @(-33.8567844, 151.2152967), @(0, -179.999999)

function Send-Attachment([string]$Id, $Attachment) {
    $body = @{
        platform = "mock"; channelId = "oa-test-001"; messageId = "$run-$Id"; senderId = "$run-cust"; conversationId = "$run-conv"
        content = ""; sentAt = (Get-Date).ToUniversalTime().ToString("o"); attachments = @($Attachment)
    } | ConvertTo-Json -Depth 5 -Compress
    try { [int](Invoke-WebRequest -UseBasicParsing -Method Post "$ApiUrl/webhooks/mock" -ContentType "application/json" -Body $body).StatusCode }
    catch { [int]$_.Exception.Response.StatusCode }
}
function New-Location($Latitude, $Longitude) { @{ type = "location"; coordinates = @{ latitude = $Latitude; longitude = $Longitude } } }
function Get-Conversation { (Invoke-RestMethod "$ApiUrl/conversations").items | Where-Object { $_.externalConversationId -eq "$run-conv" } }
function Get-Points($Conversation) {
    @((Invoke-RestMethod "$ApiUrl/conversations/$($Conversation.id)/messages").items | Sort-Object externalMessageId | ForEach-Object {
        $a = $_.attachments[0]; "$($_.state) $($a.type) $([double]$a.coordinates.latitude) $([double]$a.coordinates.longitude)"
    })
}
function Get-Expected([string]$State, [int]$Count) { @(0..($Count - 1) | ForEach-Object { "$State location $([double]$points[$_][0]) $([double]$points[$_][1])" }) -join "|" }

try {
    Write-Step "B ${run}: worker stopped"
    Stop-Worker
    $accepted = 0
    foreach ($i in 0..1) { foreach ($n in 1..2) { if ((Send-Attachment "m$i" (New-Location $points[$i][0] $points[$i][1])) -eq 200) { $accepted++ } } }
    $pending = (Get-Points (Get-Conversation)) -join "|"
    Write-Host "pending: $pending"
} finally { Start-Worker | Out-Null }

Write-Step "A. worker running"
foreach ($n in 1..2) { if ((Send-Attachment "m2" (New-Location $points[2][0] $points[2][1])) -eq 200) { $accepted++ } }
$deadline = (Get-Date).AddSeconds(30)
do { Start-Sleep 1; $stored = [int](Invoke-Psql "SELECT count(*) FROM messages WHERE external_message_id LIKE '$run-m%'") } while ($stored -lt 3 -and (Get-Date) -lt $deadline)
Start-Sleep 1
$conversation = Get-Conversation
$persisted = (Get-Points $conversation) -join "|"
$media = [int](Invoke-Psql "SELECT count(*) FROM media d JOIN messages m ON m.id = d.message_id WHERE m.external_message_id LIKE '$run-%'")
$preview = "[V" + [char]0x1ECB + " tr" + [char]0xED + "]"
# PowerShell 5.1 reads a JSON answer without a charset as Latin-1.
$shown = [Text.Encoding]::UTF8.GetString([Text.Encoding]::GetEncoding(28591).GetBytes($conversation.lastMessagePreview))
$previewOk = ($conversation.lastMessagePreview -eq $preview) -or ($shown -eq $preview)
Write-Host "accepted=$accepted stored=$stored media rows=$media preview ok=$previewOk"
Write-Host "persisted: $persisted"

Write-Step "C. refused"
$refused = @(
    (Send-Attachment "x1" (New-Location 106.6 10.7)),
    (Send-Attachment "x2" @{ type = "location" }),
    (Send-Attachment "x3" @{ type = "location"; url = "http://127.0.0.1/a" }),
    (Send-Attachment "x4" @{ type = "location"; coordinates = @{ latitude = 1; longitude = 1; altitude = 1 } })
) -join ","
Write-Host "answers: $refused"

$checks = [ordered]@{
    "A every location stored once, same coordinates" = ($accepted -eq 6 -and $stored -eq 3 -and $persisted -eq (Get-Expected "persisted" 3))
    "A conversation list shows it, nothing to download" = ($previewOk -and $media -eq 0)
    "B pending messages have the coordinates"        = ($pending -eq (Get-Expected "pending" 2))
    "C invalid ones refused (400)"                   = ($refused -eq "400,400,400,400")
}
$pass = $true
foreach ($k in $checks.Keys) { Write-Host "$(if ($checks[$k]) { 'PASS' } else { 'FAIL' }) $k"; $pass = $pass -and $checks[$k] }
Write-Result "T25" $pass
