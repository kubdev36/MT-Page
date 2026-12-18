# T33 internal notes (ADR-025), over HTTP.
# A: several requests at once with the same clientNoteId: one note, one event, published.
# B: a file in a note cannot go out in a reply, and notes never become messages to the customer.
# C: a deleted note is gone; deleting it again is harmless.
# D: refused: empty, invalid colour, short id, unknown file (400), unknown conversation (404).
. "$PSScriptRoot\..\..\scripts\lib.ps1"
Wait-Ready
$run = New-RunId "t33"
$tmp = Join-Path ([IO.Path]::GetTempPath()) $run
New-Item -ItemType Directory $tmp | Out-Null

# Answers @{ Status; Body }.
function Send-Json([string]$Method, [string]$Path, $Body) {
    $json = if ($null -ne $Body) { $Body | ConvertTo-Json -Depth 6 -Compress }
    try {
        $r = Invoke-WebRequest -UseBasicParsing -Method $Method "$ApiUrl$Path" -ContentType "application/json" -Body $json
        @{ Status = [int]$r.StatusCode; Body = $r.Content | ConvertFrom-Json }
    } catch { @{ Status = [int]$_.Exception.Response.StatusCode; Body = $null } }
}

try {
    $sent = Send-Json "Post" "/webhooks/mock" @{
        platform = "mock"; channelId = "oa-test-001"; messageId = "$run-m1"; senderId = "$run-x"; conversationId = "$run-x"
        content = "hi"; sentAt = (Get-Date).ToUniversalTime().ToString("o")
    }
    if ($sent.Status -ne 200) { throw "webhook answered $($sent.Status)" }
    $deadline = (Get-Date).AddSeconds(30)
    while (-not ($id = Invoke-Psql "SELECT id FROM conversations WHERE external_conversation_id = '$run-x'")) {
        if ((Get-Date) -gt $deadline) { throw "conversation not stored" }
        Start-Sleep -Milliseconds 300
    }
    $notes = "/conversations/$id/notes"

    Write-Step "A ${run}: five at once"
    $file = Join-Path $tmp "note.json"
    [IO.File]::WriteAllText($file, (@{ clientNoteId = "$run-a"; content = "call back"; color = "#FEF3C7" } | ConvertTo-Json -Compress))
    $clients = 1..5 | ForEach-Object {
        Start-Process curl.exe -ArgumentList "-s -o NUL -X POST -H Content-Type:application/json --data-binary `"@$file`" $ApiUrl$notes" -WindowStyle Hidden -PassThru
    }
    $clients | Wait-Process -Timeout 30
    Start-Sleep 2
    $listed = @((Invoke-RestMethod "$ApiUrl$notes").items)
    $events = Invoke-Psql "SELECT count(*) || '/' || count(published_at) FROM outbox_events WHERE event_type = 'conversation.notes' AND aggregate_id = $id"
    Write-Host "notes=$($listed.Count) $($listed[0].content) $($listed[0].color) by $($listed[0].actor) events/published=$events"

    Write-Step "B. a file in a note"
    $pdf = Join-Path $tmp "a.pdf"
    do { $code = curl.exe -s -o $pdf -w "%{http_code}" "$PlatformUrl/files/$run-a.pdf" } while ($code -ne "200")
    $upload = (curl.exe -s -X POST -H "Expect:" --data-binary "@$pdf" "$ApiUrl/conversations/$id/media?type=file&name=a.pdf" | ConvertFrom-Json).id
    $withFile = Send-Json "Post" $notes @{ clientNoteId = "$run-b"; attachmentIds = @($upload) }
    $reply = (Send-Json "Post" "/conversations/$id/messages" @{ clientMessageId = "$run-r"; content = "x"; attachmentIds = @($upload) }).Status
    $again = (Send-Json "Post" $notes @{ clientNoteId = "$run-c"; content = "x"; attachmentIds = @($upload) }).Status
    $outbound = Invoke-Psql "SELECT count(*) FROM messages WHERE conversation_id = $id AND direction = 'outbound'"
    Write-Host "note=$($withFile.Status) $($withFile.Body.attachments[0].name) reply=$reply second note=$again outbound=$outbound"

    Write-Step "C. delete"
    $note = $listed[0].id
    $deleted = "$((Send-Json "Delete" "$notes/$note").Status),$((Send-Json "Delete" "$notes/$note").Status)"
    $left = @((Invoke-RestMethod "$ApiUrl$notes").items)
    Write-Host "answers=$deleted left=$($left.Count)"

    Write-Step "D. refused"
    $refused = @(
        (Send-Json "Post" $notes @{ clientNoteId = "$run-d"; content = " " }).Status
        (Send-Json "Post" $notes @{ clientNoteId = "$run-d"; content = "x"; color = "red" }).Status
        (Send-Json "Post" $notes @{ clientNoteId = "short"; content = "x" }).Status
        (Send-Json "Post" $notes @{ clientNoteId = "$run-d"; content = "x"; attachmentIds = @("nothing") }).Status
        (Send-Json "Post" "/conversations/999999999999/notes" @{ clientNoteId = "$run-d"; content = "x" }).Status
        (Send-Json "Delete" "$notes/999999999999").Status
    ) -join ","
    Write-Host "answers: $refused"
} finally { Remove-Item -Recurse -Force $tmp }

$checks = [ordered]@{
    "A stored once, one published event"         = ($listed.Count -eq 1 -and $listed[0].color -eq "#fef3c7" -and $events -eq "1/1")
    "B a file in a note never reaches a customer" = ($withFile.Status -eq 201 -and $withFile.Body.attachments[0].name -eq "a.pdf" -and $reply -eq 400 -and $again -eq 400 -and $outbound -eq "0")
    "C deleted, twice"                           = ($deleted -eq "200,200" -and $left.Count -eq 1)
    "D invalid ones refused"                     = ($refused -eq "400,400,400,400,404,404")
}
$pass = $true
foreach ($k in $checks.Keys) { Write-Host "$(if ($checks[$k]) { 'PASS' } else { 'FAIL' }) $k"; $pass = $pass -and $checks[$k] }
Write-Result "T33" $pass
