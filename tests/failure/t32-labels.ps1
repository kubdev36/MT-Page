# T32 labels (ADR-023), over HTTP. Uses the group of oa-test-001, or makes one for the test; removes what it made.
# A: several requests at once for the same label: added once, one line of history, one event, published.
# B: a label switched off stays on the conversation but cannot be added; new messages keep the labels.
# C: filter by label and "none"; a deleted label is gone from every answer.
# D: refused: a key in use (409), invalid input (400), an unknown channel (403), an unknown conversation (404).
. "$PSScriptRoot\..\..\scripts\lib.ps1"
Wait-Ready
$run = New-RunId "t32"
$channel = "oa-test-001"

# Answers @{ Status; Body }.
function Send-Json([string]$Method, [string]$Path, $Body) {
    $json = if ($null -ne $Body) { $Body | ConvertTo-Json -Depth 6 -Compress }
    try {
        $r = Invoke-WebRequest -UseBasicParsing -Method $Method "$ApiUrl$Path" -ContentType "application/json" -Body $json
        @{ Status = [int]$r.StatusCode; Body = $r.Content | ConvertFrom-Json }
    } catch { @{ Status = [int]$_.Exception.Response.StatusCode; Body = $null } }
}
function Send-Message([string]$Id, [string]$Customer) {
    $r = Send-Json "Post" "/webhooks/mock" @{
        platform = "mock"; channelId = $channel; messageId = "$run-$Id"; senderId = "$run-$Customer"; conversationId = "$run-$Customer"
        content = "hi"; sentAt = (Get-Date).ToUniversalTime().ToString("o")
    }
    if ($r.Status -ne 200) { throw "webhook answered $($r.Status)" }
    $deadline = (Get-Date).AddSeconds(30)
    while ((Invoke-Psql "SELECT count(*) FROM messages WHERE external_message_id = '$run-$Id'") -ne "1") {
        if ((Get-Date) -gt $deadline) { throw "message $Id not stored" }
        Start-Sleep -Milliseconds 300
    }
}
function Get-Filtered([string]$Labels) {
    ((Invoke-RestMethod "$ApiUrl/conversations?labels=$Labels&limit=50").items | Where-Object { $_.externalConversationId -like "$run-*" } |
        ForEach-Object { $_.externalConversationId.Substring($run.Length + 1) } | Sort-Object) -join ","
}
function New-Label([string]$Name, $Shortcut) { @{ name = "$run $Name"; shortcut = $Shortcut; background = "#FF0000"; color = "#ffffff"; enabled = $true } }

$ownGroup = $null; $made = @()
try {
    $groups = @((Invoke-RestMethod "$ApiUrl/label-groups").items)
    $group = $groups | Where-Object { $_.channels -contains $channel } | Select-Object -First 1
    if ($group) { $groupId = $group.id } else {
        $ownGroup = $groupId = (Send-Json "Post" "/label-groups" @{ name = $run }).Body.id
        Send-Json "Put" "/label-groups/$groupId" @{ name = $run; channels = @($channel) } | Out-Null
    }
    $used = @($group.labels | ForEach-Object { $_.shortcut })
    $key = [string]([char[]](65..90) | Where-Object { $used -notcontains [string]$_ } | Select-Object -First 1)
    $a = (Send-Json "Post" "/label-groups/$groupId/labels" (New-Label "A" $key)).Body.id
    $b = (Send-Json "Post" "/label-groups/$groupId/labels" (New-Label "B" $null)).Body.id
    $made = @($a, $b)
    Send-Message "m1" "x"; Send-Message "m2" "y"
    $x, $y = "x", "y" | ForEach-Object { [long](Invoke-Psql "SELECT id FROM conversations WHERE external_conversation_id = '$run-$_'") }

    Write-Step "A ${run}: five at once"
    $clients = 1..5 | ForEach-Object { Start-Process curl.exe -ArgumentList "-s -o NUL -X PUT $ApiUrl/conversations/$x/labels/$a" -WindowStyle Hidden -PassThru }
    $clients | Wait-Process -Timeout 30
    Start-Sleep 2
    $row = Invoke-Psql "SELECT label_ids::text || '/' || labels_version FROM conversations WHERE id = $x"
    $history = @((Invoke-RestMethod "$ApiUrl/conversations/$x/label-events").items)
    $events = Invoke-Psql "SELECT count(*) || '/' || count(published_at) FROM outbox_events WHERE event_type = 'conversation.labels' AND aggregate_id = $x"
    Write-Host "labels/version=$row history=$($history.Count) $($history[0].action) events/published=$events"

    Write-Step "B. switched off"
    $off = New-Label "A" $key; $off.enabled = $false
    $switched = (Send-Json "Put" "/labels/$a" $off).Status
    $refusedOff = (Send-Json "Put" "/conversations/$y/labels/$a").Status
    Send-Message "m3" "x"
    $kept = ((Invoke-RestMethod "$ApiUrl/conversations").items | Where-Object { $_.id -eq $x }).labelIds -join ","
    Write-Host "switched=$switched adding=$refusedOff kept=$kept"

    Write-Step "C. filter, then delete"
    Send-Json "Put" "/conversations/$y/labels/$b" | Out-Null
    $filters = "$(Get-Filtered $a)|$(Get-Filtered $b)|$(Get-Filtered "$a,$b")|$(Get-Filtered "none")"
    Send-Json "Post" "/labels/delete" @{ ids = @($a) } | Out-Null
    $after = "$(Get-Filtered "$b")|$(Get-Filtered "none")"
    Write-Host "filters=$filters after deleting A=$after"

    Write-Step "D. refused"
    $taken = New-Label "C" $key
    $c = (Send-Json "Post" "/label-groups/$groupId/labels" $taken).Body.id; $made += $c
    $bad = New-Label "E" $null; $bad.background = "red"
    $refused = @(
        (Send-Json "Post" "/label-groups/$groupId/labels" (New-Label "D" $key)).Status
        (Send-Json "Post" "/label-groups/$groupId/labels" $bad).Status
        (Send-Json "Post" "/label-groups/$groupId/labels" (New-Label "F" "0")).Status
        (Send-Json "Put" "/label-groups/$groupId" @{ name = $run; channels = @("not-a-channel") }).Status
        (Send-Json "Put" "/conversations/999999999999/labels/$b").Status
    ) -join ","
    Write-Host "answers: $refused"
} finally {
    Send-Json "Post" "/labels/delete" @{ ids = @($made | Where-Object { $_ }) } | Out-Null
    if ($ownGroup) { Send-Json "Delete" "/label-groups/$ownGroup" | Out-Null }
}

$checks = [ordered]@{
    "A added once, one history line, one published event" = ($row -eq "{$a}/1" -and $history.Count -eq 1 -and $history[0].action -eq "added" -and $events -eq "1/1")
    "B switched off: stays, cannot be added"              = ($switched -eq 200 -and $refusedOff -eq 400 -and $kept -eq "$a")
    "C filters; a deleted label is gone"                  = ($filters -eq "x|y|x,y|" -and $after -eq "y|x")
    "D invalid ones refused"                              = ($refused -eq "409,400,400,403,404")
}
$pass = $true
foreach ($k in $checks.Keys) { Write-Host "$(if ($checks[$k]) { 'PASS' } else { 'FAIL' }) $k"; $pass = $pass -and $checks[$k] }
Write-Result "T32" $pass
