# T23: agent replies through the Zalo-style API (ADR-012), which has no idempotency keys: a blind resend would reach
# the customer twice. The worker runs with ZALO_ACCESS_TOKENS for the three test OAs.
# A: 10 % of answers lost, 5 % errors, more replies than one OA may send in a minute (100) -> lost answers are
#    found in the history; errors are left to the agent, who resends them; each reply is received once.
# B: the worker is killed after Zalo accepted replies but before it recorded them -> found in the history, not resent.
# C: answer lost and nothing in the history -> "unknown", the conversation goes on; the agent resends one reply (the
#    only way to a second copy) and marks the other as sent.
# D: a reply with a text and 3 images is 3 messages, in order, despite lost answers: a photo whose answer is lost is
#    "unknown" (the history cannot tell it from one sent from the Zalo app), the agent marks it and the rest follows;
#    an image over 1 MB fails at once.
# E: a sticker whose answer is lost -> "unknown", never sent again by the system; marked by the agent, received once.
param([int]$Count = 180, [int]$Conversations = 12)
. "$PSScriptRoot\..\..\scripts\lib.ps1"
Wait-Ready
$run = New-RunId "t23"
$tmp = Join-Path ([IO.Path]::GetTempPath()) $run
New-Item -ItemType Directory $tmp | Out-Null
$zaloEnv = @{ ZALO_API_URL = $PlatformUrl; ZALO_ACCESS_TOKENS = "oa-test-001=at-oa-test-001-1,oa-test-002=at-oa-test-002-1,oa-test-003=at-oa-test-003-1" }

function Start-ZaloWorker([string]$Tag, [hashtable]$Extra = @{}) {
    Stop-Worker
    Start-Sleep -Milliseconds 500
    Start-Worker $Tag ($zaloEnv + $Extra) | Out-Null
    Start-Sleep 3
}
function Send-Json([string]$Url, $Body) {
    Invoke-RestMethod -Method Post -Uri $Url -ContentType "application/json" -Body ($Body | ConvertTo-Json -Depth 5 -Compress)
}
# A fresh platform. Zalo accepts a message only for a user who wrote to the OA before.
function Start-Zalo([string[]]$PlatformArgs = @()) {
    Start-Platform $PlatformArgs
    Invoke-Psql "SELECT c.channel_id || ' ' || cu.external_customer_id FROM conversations c JOIN customers cu ON cu.id = c.customer_id WHERE c.external_conversation_id LIKE '$run-conv-%'" |
        Where-Object { $_ } | ForEach-Object {
            $oa, $user = $_ -split " "
            Send-Json "$PlatformUrl/admin/zalo/message" @{ oaId = $oa; userId = $user; text = "hi" } | Out-Null
        }
}
function Get-Zalo { Invoke-RestMethod "$PlatformUrl/admin/zalo/state" }
# What customers received from the OAs, in order.
function Get-Received([string]$Match) { (Get-Zalo).messages | Where-Object { $_.src -eq 0 -and $_.text.Contains($Match) } }
function Get-Count([string]$Like, [string]$Status) {
    [int](Invoke-Psql "SELECT count(*) FROM messages WHERE external_message_id LIKE 'out-$Like' AND delivery_status = '$Status'")
}
function Wait-Decided([string]$Like, [int]$Seconds) {
    $deadline = (Get-Date).AddSeconds($Seconds)
    while ((Get-Date) -lt $deadline -and (Get-Count $Like "sending") -gt 0) { Start-Sleep 1 }
}
# Every sent reply is one the customer received, and each conversation received them in stored order.
function Test-Order([string]$Like, $Received) {
    $position = @{}; $i = 0
    foreach ($m in $Received) { $position[$m.messageId] = $i++ }
    $lastConv = $null; $last = -1
    foreach ($line in @(Invoke-Psql "SELECT conversation_id || ' ' || provider_message_id FROM messages WHERE external_message_id LIKE 'out-$Like' AND delivery_status = 'sent' ORDER BY conversation_id, sent_at, id") | Where-Object { $_ }) {
        $c, $id = $line -split " "
        if (-not $position.ContainsKey($id)) { return $false }
        if ($c -eq $lastConv -and $position[$id] -lt $last) { return $false }
        $lastConv = $c; $last = $position[$id]
    }
    return $true
}
function Get-Twice($Received) { @($Received | Group-Object text | Where-Object { $_.Count -gt 1 }).Count }

try {
    Write-Step "T23 ${run}: $Conversations conversations"
    $ok0 = Invoke-Sim @("send", "--run", $run, "--count", $Conversations, "--rate", 50, "--conversations", $Conversations)
    $ok0 = $ok0 -and (Invoke-Sim @("verify", "--run", $run, "--wait", 30))
    Start-ZaloWorker "t23-a"

    Write-Step "A. $Count replies, 10 % of answers lost, 5 % errors"
    Start-Zalo @("--lost-response-rate", "0.1", "--fail-rate", "0.05", "--latency-ms", "20")
    $okA = Invoke-Sim @("reply", "--run", $run, "--count", $Count)
    $watch = [Diagnostics.Stopwatch]::StartNew()
    Wait-Decided "$run-r%" 300
    Invoke-Psql "SELECT channel_id, delivery_status, count(*) FROM messages WHERE external_message_id LIKE 'out-$run-r%' GROUP BY 1, 2 ORDER BY 1, 2" | Out-Host
    Write-Host "decided after $([int]$watch.Elapsed.TotalSeconds) s"
    $received = @(Get-Received "($run)")
    $countersA = (Get-Zalo).counters
    $sentA = Get-Count "$run-r%" "sent"; $orderA = Test-Order "$run-r%" $received
    $unknownA = Get-Count "$run-r%" "unknown"; $errorsA = [int]$countersA.errors.'-200'
    Write-Host "sent=$sentA unknown=$unknownA of $Count, received=$($received.Count), lost answers=$($countersA.lostResponses) errors=$($countersA.errors | ConvertTo-Json -Compress)"
    $okA2 = $sentA -eq $received.Count -and $unknownA -eq $errorsA -and $sentA + $unknownA -eq $Count
    Set-Platform @{ failRate = 0; lostResponseRate = 0 }
    @(Invoke-Psql "SELECT id FROM messages WHERE external_message_id LIKE 'out-$run-r%' AND delivery_status = 'unknown'") | Where-Object { $_ } |
        ForEach-Object { Invoke-RestMethod -Method Post "$ApiUrl/messages/$_/retry" | Out-Null }
    Wait-Decided "$run-r%" 120
    $received = @(Get-Received "($run)")
    $sentA = Get-Count "$run-r%" "sent"; $twiceA = Get-Twice $received
    Write-Host "after the agent resent the unknown ones: sent=$sentA/$Count received=$($received.Count) more than once=$twiceA"

    Write-Step "B. worker killed between Zalo accepting and the record"
    Start-Zalo
    Start-ZaloWorker "t23-before-kill" @{ FAULT_SLEEP_AFTER_SEND_MS = "4000" }
    $tagB = "$run-b"; $countB = 2 * $Conversations
    $okB = Invoke-Sim @("reply", "--run", $run, "--tag", $tagB, "--count", $countB)
    Start-Sleep 5   # the first round of sends is recorded, the second one is in the window
    $recordedAtKill = Get-Count "$tagB-r%" "sent"; $atKill = @(Get-Received "($tagB)").Count
    Start-ZaloWorker "t23"
    Write-Host "at the kill: received=$atKill recorded=$recordedAtKill"
    Wait-Decided "$tagB-r%" 90
    $receivedB = @(Get-Received "($tagB)")
    $sentB = Get-Count "$tagB-r%" "sent"; $twiceB = Get-Twice $receivedB; $orderB = Test-Order "$tagB-r%" $receivedB
    Write-Host "sent=$sentB/$countB received=$($receivedB.Count) more than once=$twiceB"

    Write-Step "C. answers lost and the history does not show the replies"
    Start-Zalo @("--lost-response-rate", "1")
    Send-Json "$PlatformUrl/admin/zalo/config" @{ historyLagMs = 3600000 } | Out-Null
    $conv = Invoke-Psql "SELECT id FROM conversations WHERE external_conversation_id LIKE '$run-conv-%' ORDER BY id LIMIT 1"
    $c = foreach ($n in 1..2) { Send-Json "$ApiUrl/conversations/$conv/messages" @{ clientMessageId = "$run-c$n"; content = "C$n $run" } }
    Wait-Decided "$run-c%" 60
    $unknown = Get-Count "$run-c%" "unknown"
    $copiesBefore = @(Get-Received $run).Count
    Set-Platform @{ lostResponseRate = 0 }
    foreach ($i in 1..2) { Invoke-RestMethod -Method Post "$ApiUrl/messages/$($c[0].id)/retry" | Out-Null }
    foreach ($i in 1..2) { Invoke-RestMethod -Method Post "$ApiUrl/messages/$($c[1].id)/confirm-sent" | Out-Null }
    Wait-Decided "$run-c%" 30
    $copies1 = @(Get-Received "C1 $run").Count; $copies2 = @(Get-Received "C2 $run").Count
    $sentC = Get-Count "$run-c%" "sent"
    Write-Host "unknown=$unknown copies before the choice=$copiesBefore; resent one: copies=$copies1, marked one: copies=$copies2, sent=$sentC"

    Write-Step "D. text + 3 images, 40 % of answers lost; an image over 1 MB"
    Start-Zalo
    $ids = foreach ($i in 1..3) {
        $file = Join-Path $tmp "d$i.png"
        & $Curl -s -o $file "$PlatformUrl/images/$run-d$i.png" | Out-Null
        (& $Curl -s -X POST --data-binary "@$file" "$ApiUrl/conversations/$conv/media" | ConvertFrom-Json).id
    }
    Set-Platform @{ lostResponseRate = 0.4 }
    Send-Json "$ApiUrl/conversations/$conv/messages" @{ clientMessageId = "$run-d"; content = "D $run"; attachmentIds = @($ids) } | Out-Null
    $big = Join-Path $tmp "big.png"
    $bytes = New-Object byte[] (1MB + 1); [byte[]]$head = 0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A; $head.CopyTo($bytes, 0)
    [IO.File]::WriteAllBytes($big, $bytes)
    $bigId = (& $Curl -s -X POST -H "Expect:" --data-binary "@$big" "$ApiUrl/conversations/$conv/media" | ConvertFrom-Json).id
    Send-Json "$ApiUrl/conversations/$conv/messages" @{ clientMessageId = "$run-e"; content = "E $run"; attachmentIds = @($bigId) } | Out-Null
    $markedD = Confirm-Unknown "$run-d" 120; Wait-Decided "$run-e" 30
    $photos = @((Get-Zalo).messages | Where-Object { $_.src -eq 0 })
    $intact = 0
    for ($i = 0; $i -lt [math]::Min(3, $photos.Count); $i++) {
        $file = Join-Path $tmp "got$i"; & $Curl -s -o $file $photos[$i].imageUrl | Out-Null
        if ((Get-FileHash $file).Hash -eq (Get-FileHash (Join-Path $tmp "d$($i + 1).png")).Hash) { $intact++ }
    }
    $captions = ($photos | ForEach-Object { if ($_.text) { "text" } else { "-" } }) -join ","
    $sentD = Get-Count "$run-d" "sent"
    $bigRefused = [int](Invoke-Psql "SELECT count(*) FROM messages WHERE external_message_id = 'out-$run-e' AND delivery_status = 'failed' AND delivery_attempts = 1 AND delivery_error LIKE '%1 MB%'")
    Write-Host "images received=$($photos.Count) intact and in order=$intact captions=$captions sent=$sentD (agent marked $markedD lost photos); big image refused=$bigRefused"

    Write-Step "E. a sticker, its answer lost"
    Set-Platform @{ lostResponseRate = 1 }
    $stickerId = "d90a1f6c2229cb779238"
    Send-Json "$ApiUrl/conversations/$conv/messages" @{ clientMessageId = "$run-stk"; content = ""; stickerId = $stickerId } | Out-Null
    Start-Sleep 1
    $lostE = [int](Invoke-Psql "SELECT count(*) FROM messages WHERE external_message_id = 'out-$run-stk' AND send_started_at IS NOT NULL")
    Set-Platform @{ lostResponseRate = 0 }
    Wait-Decided "$run-stk" 60
    $unknownE = Get-Count "$run-stk" "unknown"
    Start-Sleep 2   # nothing sent again meanwhile
    $beforeE = @((Get-Zalo).messages | Where-Object { $_.stickerId -eq $stickerId }).Count
    $markedE = Confirm-Unknown "$run-stk" 30
    $sentE = Get-Count "$run-stk" "sent"
    $stickers = @((Get-Zalo).messages | Where-Object { $_.stickerId -eq $stickerId })
    Write-Host "answer lost=$lostE then unknown=$unknownE received before the agent=$beforeE; marked=$markedE sent=$sentE received=$($stickers.Count)"
} finally {
    Start-Platform   # back to a healthy platform and a normal worker for the next tests
    Restart-Worker
    Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue
}

$checks = [ordered]@{
    "conversations created, replies accepted"                        = ($ok0 -and $okA -and $okB)
    "A answers really lost, and errors injected"                     = ($countersA.lostResponses -gt 0 -and $countersA.injectedFailures -gt 0)
    "A lost answers found again, errors left to the agent"           = $okA2
    "A after the agent's resend: each received exactly once"         = ($sentA -eq $Count -and $received.Count -eq $Count -and $twiceA -eq 0)
    "A order kept, stayed below the OA's request limit"              = ($orderA -and -not $countersA.errors.'-32')
    "B killed in the window: received but not recorded"              = ($atKill -gt $recordedAtKill)
    "B every reply received exactly once, in order"                  = ($sentB -eq $countB -and $receivedB.Count -eq $countB -and $twiceB -eq 0 -and $orderB)
    "C left to the agent, nothing resent by the system"              = ($unknown -eq 2 -and $copiesBefore -eq 2)
    "C double clicks: resent once, marked one not sent again"        = ($copies1 -eq 2 -and $copies2 -eq 1 -and $sentC -eq 2)
    "D 3 images once each, in order, byte for byte, text on the 1st" = ($sentD -eq 1 -and $photos.Count -eq 3 -and $intact -eq 3 -and $captions -eq "text,-,-")
    "D image over 1 MB refused at once with a reason"                = ($bigRefused -eq 1)
    "E sticker: answer lost, left to the agent, received once"       = ($lostE -eq 1 -and $unknownE -eq 1 -and $beforeE -eq 1 -and $markedE -eq 1 -and $sentE -eq 1 -and $stickers.Count -eq 1)
}
$pass = $true
foreach ($k in $checks.Keys) { Write-Host "$(if ($checks[$k]) { 'PASS' } else { 'FAIL' }) $k"; $pass = $pass -and $checks[$k] }
Write-Result "T23" $pass
