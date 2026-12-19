# T34 quick messages (ADR-026), over HTTP.
# A: a group name, a page and a shortcut are each used once (409).
# B: an import stores all or nothing.
# C: a quick message's file is never sent itself; each reply gets its own copy, and the original stays.
# D: a copy to another group leaves out a shortcut in use there; deleting a group deletes its messages.
. "$PSScriptRoot\..\..\scripts\lib.ps1"
Wait-Ready
$run = New-RunId "t34"
$tmp = Join-Path ([IO.Path]::GetTempPath()) $run
New-Item -ItemType Directory $tmp | Out-Null

# Answers @{ Status; Body }.
function Send-Json([string]$Method, [string]$Path, $Body) {
    $json = if ($null -ne $Body) { $Body | ConvertTo-Json -Depth 6 -Compress }
    try {
        $r = Invoke-WebRequest -UseBasicParsing -Method $Method "$ApiUrl$Path" -ContentType "application/json; charset=utf-8" -Body ([Text.Encoding]::UTF8.GetBytes("$json"))
        @{ Status = [int]$r.StatusCode; Body = $r.Content | ConvertFrom-Json }
    } catch { @{ Status = [int]$_.Exception.Response.StatusCode; Body = $null } }
}
function New-Quick([string]$Shortcut, [string]$Title, $Attachments = @(), $Children = @()) {
    @{ shortcut = $Shortcut; title = $Title; background = "#0d7bff"; color = "#ffffff"; content = "text of $Title"
       attachmentIds = @($Attachments); children = @($Children); enabled = $true }
}
function Get-Group([int]$Id) { @((Invoke-RestMethod "$ApiUrl/quick-message-groups").items) | Where-Object { $_.id -eq $Id } }

try {
    Write-Step "A ${run}: names, pages, shortcuts"
    $g1 = (Send-Json "Post" "/quick-message-groups" @{ name = "$run one" }).Body.id
    $g2 = (Send-Json "Post" "/quick-message-groups" @{ name = "$run two" }).Body.id
    $sameName = (Send-Json "Post" "/quick-message-groups" @{ name = "$run ONE" }).Status
    $page = "oa-test-003"
    $first = (Send-Json "Put" "/quick-message-groups/$g1" @{ name = "$run one"; channels = @($page) }).Status
    $taken = (Send-Json "Put" "/quick-message-groups/$g2" @{ name = "$run two"; channels = @($page) }).Status
    $m1 = Send-Json "Post" "/quick-message-groups/$g1/messages" (New-Quick "/Hi" "Hello")
    $dup = (Send-Json "Post" "/quick-message-groups/$g1/messages" (New-Quick "hi" "Again")).Status
    $bad = (Send-Json "Post" "/quick-message-groups/$g1/messages" (New-Quick "h i" "Bad")).Status
    $stored = (Get-Group $g1).messages[0].shortcut
    # "/STT" numbers are on by default; leaving autoNumbers out keeps the setting.
    $numbersAtFirst = (Get-Group $g1).autoNumbers
    $null = Send-Json "Put" "/quick-message-groups/$g1" @{ name = "$run one"; channels = @($page); autoNumbers = $false }
    $null = Send-Json "Put" "/quick-message-groups/$g1" @{ name = "$run one"; channels = @($page) }
    $numbersKept = (Get-Group $g1).autoNumbers
    Write-Host "group twice=$sameName page=$first,$taken message=$($m1.Status) shortcut=$stored again=$dup invalid=$bad numbers=$numbersAtFirst,$numbersKept"

    Write-Step "B. import"
    $half = (Send-Json "Post" "/quick-message-groups/$g1/import" @{ items = @((New-Quick "a1" "A1"), (New-Quick "a2" " ")) }).Status
    $clash = (Send-Json "Post" "/quick-message-groups/$g1/import" @{ items = @((New-Quick "a1" "A1"), (New-Quick "hi" "Clash")) }).Status
    $twice = (Send-Json "Post" "/quick-message-groups/$g1/import" @{ items = @((New-Quick "a1" "A1"), (New-Quick "a1" "A1 again")) }).Status
    $afterBad = @((Get-Group $g1).messages).Count
    $ok = Send-Json "Post" "/quick-message-groups/$g1/import" @{ items = @((New-Quick "a1" "A1"), (New-Quick $null "No shortcut")) }
    $afterOk = @((Get-Group $g1).messages).Count
    Write-Host "invalid=$half clash=$clash twice=$twice count=$afterBad then=$($ok.Status) ids=$($ok.Body.ids.Count) count=$afterOk"

    Write-Step "C. a file of a quick message"
    $pdf = Join-Path $tmp "a.pdf"
    do { $code = & $Curl -s -o $pdf -w "%{http_code}" "$PlatformUrl/files/$run-a.pdf" } while ($code -ne "200")
    $quickFile, $childFile = 1..2 | ForEach-Object { (& $Curl -s -X POST -H "Expect:" --data-binary "@$pdf" "$ApiUrl/quick-messages/media?type=file&name=a.pdf" | ConvertFrom-Json).id }
    $twiceInOne = (Send-Json "Post" "/quick-message-groups/$g1/messages" (New-Quick "p2" "P2" @($quickFile) @(@{ content = "child"; attachmentIds = @($quickFile) }))).Status
    $withFile = Send-Json "Post" "/quick-message-groups/$g1/messages" ((New-Quick "price" "Price" @($quickFile) @(@{ content = "child"; attachmentIds = @($childFile) })) + @{ textFirst = $true })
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
    $direct = (Send-Json "Post" "/conversations/$id/messages" @{ clientMessageId = "$run-r0"; content = "x"; attachmentIds = @($quickFile) }).Status
    $copy1 = Send-Json "Post" "/conversations/$id/media/copy?from=$quickFile" $null
    $copy2 = Send-Json "Post" "/conversations/$id/media/copy?from=$quickFile" $null
    $unknown = (Send-Json "Post" "/conversations/$id/media/copy?from=$($copy1.Body.id)" $null).Status
    $reply = (Send-Json "Post" "/conversations/$id/messages" @{ clientMessageId = "$run-r1"; content = "x"; attachmentIds = @($copy1.Body.id) }).Status
    $reuse = (Send-Json "Post" "/conversations/$id/messages" @{ clientMessageId = "$run-r2"; content = "x"; attachmentIds = @($copy1.Body.id) }).Status
    $still = (Get-Group $g1).messages | Where-Object { $_.shortcut -eq "price" }
    $download = & $Curl -s -o $NullOut -w "%{http_code}" "$ApiUrl/media/$quickFile"
    Write-Host "same file twice=$twiceInOne message=$($withFile.Status) direct=$direct copies=$($copy1.Status),$($copy2.Status) different=$($copy1.Body.id -ne $copy2.Body.id) copy of a copy=$unknown reply=$reply reuse=$reuse kept=$($still.attachments[0].id -eq $quickFile),$($still.children[0].attachments[0].id -eq $childFile) download=$download text first=$($still.textFirst)"

    Write-Step "D. copy and delete"
    $null = Send-Json "Post" "/quick-message-groups/$g2/messages" (New-Quick "hi" "Taken")
    $ids = @((Get-Group $g1).messages | ForEach-Object { $_.id })
    $copied = (Send-Json "Post" "/quick-message-groups/$g2/copy" @{ ids = $ids }).Body.copied
    $there = @((Get-Group $g2).messages)
    $noShortcut = @($there | Where-Object { -not $_.shortcut }).Count
    $copiedFile = @($there | Where-Object { $_.title -eq "Price" })[0].attachments[0].id -eq $quickFile
    $deleted = (Send-Json "Post" "/quick-messages/delete" @{ ids = @($ids[0]) }).Body.deleted
    $gone = (Send-Json "Delete" "/quick-message-groups/$g1").Status
    $left = Invoke-Psql "SELECT count(*) FROM quick_messages WHERE group_id = $g1"
    $missing = "$((Send-Json "Delete" "/quick-message-groups/$g1").Status),$((Send-Json "Put" "/quick-messages/$($ids[0])" (New-Quick "z" "Z")).Status),$((Send-Json "Post" "/quick-message-groups/$g1/messages" (New-Quick "z" "Z")).Status)"
    $null = Send-Json "Delete" "/quick-message-groups/$g2"
    Write-Host "copied=$copied of $($ids.Count) without shortcut=$noShortcut file=$copiedFile deleted=$deleted group=$gone left=$left missing=$missing"
} finally { Remove-Item -Recurse -Force $tmp }

$checks = [ordered]@{
    "A a name, a page and a shortcut once"            = ($sameName -eq 409 -and $first -eq 200 -and $taken -eq 409 -and $m1.Status -eq 201 -and $stored -eq "hi" -and $dup -eq 409 -and $bad -eq 400 -and $numbersAtFirst -eq $true -and $numbersKept -eq $false)
    "B import all or nothing"                         = ($half -eq 400 -and $clash -eq 409 -and $twice -eq 409 -and $afterBad -eq 1 -and $ok.Status -eq 201 -and $ok.Body.ids.Count -eq 2 -and $afterOk -eq 3)
    "C the quick file is copied for each reply only"  = ($twiceInOne -eq 400 -and $withFile.Status -eq 201 -and $direct -eq 400 -and $copy1.Status -eq 201 -and $copy2.Status -eq 201 -and $copy1.Body.id -ne $copy2.Body.id -and $unknown -eq 404 -and $reply -eq 201 -and $reuse -eq 400 -and $download -eq "200" -and $still.attachments[0].id -eq $quickFile -and $still.children[0].attachments[0].id -eq $childFile -and $still.textFirst)
    "D copy leaves out used shortcuts, delete cascades" = ($copied -eq 4 -and $noShortcut -eq 2 -and $copiedFile -and $deleted -eq 1 -and $gone -eq 200 -and $left -eq "0" -and $missing -eq "404,404,404")
}
$pass = $true
foreach ($k in $checks.Keys) { Write-Host "$(if ($checks[$k]) { 'PASS' } else { 'FAIL' }) $k"; $pass = $pass -and $checks[$k] }
Write-Result "T34" $pass
