# T36 chia hội thoại (ADR-028), over HTTP, in "Chia thủ công" so that the worker changes nothing by itself.
# A: only those with settings.assignment open the settings (an agent gets 403); a page in two configs of one mode is refused (400).
# B: with the feature on, an agent sees only the conversations given to them; another one answers 404, even by id,
#    and even with the id written as %xx.
# C: the one allowed to split (leader) gives a conversation to the agent; a second try with the old version is refused (409);
#    the history keeps who gave it; an agent without the right cannot give it away (403).
# D: Bắt đầu / Ngừng nhận hội thoại and the presence report show in /assignment/people; login names and groups
#    there for the leader, not for the agent.
# F: a leader not given the page of a conversation does not see its assignment, nor give it, nor split it, nor reach
#    it through any other route that names it (404).
# G: the messages of a new customer not stored yet (worker stopped, provisional id) are not for an agent who sees only
#    their own conversations.
# The setup found at the start is put back at the end.
. "$PSScriptRoot\..\..\scripts\lib.ps1"
# The API answers UTF-8; PowerShell 5.1 would read curl in the console code page and put the names of the
# configurations back garbled.
[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding $false
Wait-Ready
$run = New-RunId "t36"
$Password = "t36-password-1"
$Channel = "oa-test-001"

function Add-Staff([string]$Name) {
    Push-Location $Backend
    try { $env:MTM_STAFF_PASSWORD = $Password; & $ApiExe staff add $Name "Tester $Name" *> $null; if ($LASTEXITCODE) { throw "cannot add $Name" } }
    finally { Remove-Item env:MTM_STAFF_PASSWORD -ErrorAction SilentlyContinue; Pop-Location }
}
function Get-Token([string]$User) {
    $body = Join-Path ([IO.Path]::GetTempPath()) "$run-login.json"
    [IO.File]::WriteAllText($body, (@{ username = $User; password = $Password } | ConvertTo-Json -Compress))
    $out = & $Curl -q -s -i -X POST -H "Content-Type: application/json" --data-binary "@$body" "$ApiUrl/auth/login"
    $cookie = $out | Where-Object { $_ -match "^set-cookie: mtm_session=([^;]+)" } | Select-Object -First 1
    if ($cookie -match "mtm_session=([^;]+)") { $Matches[1] } else { throw "cannot sign in as $User" }
}
# Answers @{ Code; Body }. Without -Token: as the tester (a director).
function Invoke-Api([string]$Method, [string]$Path, [string]$Json = $null, [string]$Token = $null) {
    $who = if ($Token) { @("-q", "-H", "Cookie: mtm_session=$Token") } else { @() }
    $data = @()
    if ($Json) {
        $file = Join-Path ([IO.Path]::GetTempPath()) "$run-body.json"
        [IO.File]::WriteAllText($file, $Json)
        $data = @("-H", "Content-Type: application/json", "--data-binary", "@$file")
    }
    $out = & $Curl @who -s -w "`n%{http_code}" -X $Method @data "$ApiUrl$Path"
    $lines = @($out)
    @{ Code = $lines[-1]; Body = ($lines[0..($lines.Count - 2)] -join "`n") }
}

$original = Invoke-Api "GET" "/assignment"
if ($original.Code -ne "200") { throw "GET /assignment: $($original.Code) $($original.Body)" }
$saved = $original.Body | ConvertFrom-Json

$leaderName = "$run-lead"; $agentName = "$run-agent"
Add-Staff $leaderName; Add-Staff $agentName
$leaderId = [long](Invoke-Psql "SELECT id FROM staff WHERE username = '$leaderName'")
$agentId = [long](Invoke-Psql "SELECT id FROM staff WHERE username = '$agentName'")
$leader = Get-Token $leaderName
$agent = Get-Token $agentName
# Two customers of the run write in (a new database of the test stack has none), then wait to be stored.
foreach ($who in "given", "other") {
    $hook = Join-Path ([IO.Path]::GetTempPath()) "$run-hook.json"
    [IO.File]::WriteAllText($hook, (@{
        platform = "mock"; channelId = $Channel; messageId = "$run-$who"; senderId = "$run-$who"; conversationId = "$run-$who"
        content = "hi"; sentAt = (Get-Date).ToUniversalTime().ToString("o")
    } | ConvertTo-Json -Compress))
    $code = & $Curl -s -o $NullOut -w "%{http_code}" -X POST -H "Content-Type: application/json" --data-binary "@$hook" "$ApiUrl/webhooks/mock"
    if ($code -ne "200") { throw "webhook answered $code" }
}
$deadline = (Get-Date).AddSeconds(30)
while ((Invoke-Psql "SELECT count(*) FROM messages WHERE external_message_id IN ('$run-given', '$run-other')") -ne "2") {
    if ((Get-Date) -gt $deadline) { throw "the messages of the run were not stored" }
    Start-Sleep -Milliseconds 300
}
$given = [long](Invoke-Psql "SELECT id FROM conversations WHERE external_conversation_id = '$run-given'")
$other = [long](Invoke-Psql "SELECT id FROM conversations WHERE external_conversation_id = '$run-other'")

function New-Setup([bool]$Enabled, [object[]]$Configs) {
    $s = $saved.settings | ConvertTo-Json -Depth 10 | ConvertFrom-Json
    $s.enabled = $Enabled
    $s.mode = "manual"
    $s.manual.returnEnabled = $false
    @{ settings = $s; configs = $Configs } | ConvertTo-Json -Depth 10 -Compress
}
$config = @{
    mode = "manual"; name = "$run"; channels = @($Channel)
    members = @(
        @{ staffId = $leaderId; member = $true; leader = $true },
        @{ staffId = $agentId; member = $false; leader = $false }
    )
}

try {
    Write-Step "A ${run}: settings for those with the right only"
    $agentSettings = (Invoke-Api "GET" "/assignment" $null $agent).Code
    $twice = $config.Clone(); $twice.name = "$run-2"
    $double = Invoke-Api "PUT" "/assignment" (New-Setup $true @($config, $twice))
    $put = Invoke-Api "PUT" "/assignment" (New-Setup $true @($config))
    Write-Host "agent opens settings=$agentSettings, one page in two configs=$($double.Code) $($double.Body), saved=$($put.Code)"
    $settingsOk = $agentSettings -eq "403" -and $double.Code -eq "400" -and $double.Body -match '"invalid"' -and $put.Code -eq "200"

    # Saved on this API: what people see is worked out again at once. A moment for the event to reach the sockets.
    Start-Sleep -Seconds 4
    Write-Step "B: an agent sees only their own conversations"
    $now = Invoke-Api "GET" "/conversations/$given/assignment"
    $version = ($now.Body | ConvertFrom-Json).conversation.assignmentVersion
    $nobody = Invoke-Api "POST" "/conversations/$given/assignment" "{""staffId"":null,""version"":$version}" $leader
    if ($nobody.Code -eq "200") { $version = ($nobody.Body | ConvertFrom-Json).assignmentVersion }
    $before = (Invoke-Api "GET" "/conversations?channels=$Channel" $null $agent).Body | ConvertFrom-Json
    $openBefore = (Invoke-Api "GET" "/conversations/$given/messages?channels=$Channel" $null $agent).Code

    Write-Step "C: the leader gives one to the agent"
    $assigned = Invoke-Api "POST" "/conversations/$given/assignment" "{""staffId"":$agentId,""version"":$version}" $leader
    $stale = Invoke-Api "POST" "/conversations/$given/assignment" "{""staffId"":$leaderId,""version"":$version}" $leader
    $after = (Invoke-Api "GET" "/conversations?channels=$Channel" $null $agent).Body | ConvertFrom-Json
    $openGiven = (Invoke-Api "GET" "/conversations/$given/messages?channels=$Channel" $null $agent).Code
    $openOther = (Invoke-Api "GET" "/conversations/$other/messages?channels=$Channel" $null $agent).Code
    # The same id written with %xx (the router decodes it): still not theirs.
    $encoded = ($other.ToString().ToCharArray() | ForEach-Object { "%{0:X2}" -f [int]$_ }) -join ""
    $openEncoded = (Invoke-Api "GET" "/conversations/$encoded/messages?channels=$Channel" $null $agent).Code
    # The name of the route encoded too: the router decodes every part, so must the check.
    $openRoute = (Invoke-Api "GET" "/%63onversations/$other/messages?channels=$Channel" $null $agent).Code
    $openNotes = (Invoke-Api "GET" "/%63onversations/$encoded/notes?channels=$Channel" $null $agent).Code
    $mine = (Invoke-Api "GET" "/conversations?channels=$Channel&assignee=me" $null $agent).Body | ConvertFrom-Json
    $newVersion = ($assigned.Body | ConvertFrom-Json).assignmentVersion
    $giveAway = (Invoke-Api "POST" "/conversations/$given/assignment" "{""staffId"":$leaderId,""version"":$newVersion}" $agent).Code
    $history = ((Invoke-Api "GET" "/conversations/$given/assignment").Body | ConvertFrom-Json).history
    $last = $history | Select-Object -First 1
    $leaderSees = @(((Invoke-Api "GET" "/conversations?channels=$Channel" $null $leader).Body | ConvertFrom-Json).items).Count
    Write-Host "agent saw $(@($before.items).Count) before (open=$openBefore), $(@($after.items).Count) after: $(@($after.items).id -join ','); mine=$(@($mine.items).Count); open given=$openGiven, other=$openOther, other as $encoded=$openEncoded, as %63onversations=$openRoute, notes=$openNotes"
    Write-Host "assigned=$($assigned.Code), stale=$($stale.Code) $($stale.Body.Substring(0, [Math]::Min(80, $stale.Body.Length))), agent gives away=$giveAway, leader sees $leaderSees"
    Write-Host "last event: $($last | ConvertTo-Json -Compress)"
    $seesOwn = @($before.items).Count -eq 0 -and $openBefore -eq "404" -and @($after.items).Count -eq 1 -and @($after.items)[0].id -eq $given -and
        @($mine.items).Count -eq 1 -and $openGiven -eq "200" -and $openOther -eq "404" -and $openEncoded -eq "404" -and $openRoute -eq "404" -and $openNotes -eq "404" -and $leaderSees -gt 1
    $assignOk = $assigned.Code -eq "200" -and $stale.Code -eq "409" -and $stale.Body -match '"stale"' -and $giveAway -eq "403" -and
        $last.toStaff -eq "Tester $agentName" -and $last.byStaff -eq "Tester $leaderName" -and $last.reason -eq "manual"

    Write-Step "D: receiving and presence"
    $start = (Invoke-Api "PUT" "/assignment/me/receiving" '{"receiving":true}' $agent).Code
    $alive = (Invoke-Api "POST" "/assignment/presence" '{"active":true}' $agent).Code
    $p1 = ((Invoke-Api "GET" "/assignment/people" $null $agent).Body | ConvertFrom-Json).items | Where-Object { $_.id -eq $agentId }
    $stop = (Invoke-Api "PUT" "/assignment/me/receiving" '{"receiving":false}' $agent).Code
    $p2 = ((Invoke-Api "GET" "/assignment/people" $null $agent).Body | ConvertFrom-Json).items | Where-Object { $_.id -eq $agentId }
    $me = (Invoke-Api "GET" "/assignment/me" $null $agent).Body | ConvertFrom-Json
    Write-Host "start=$start presence=$alive -> online=$($p1.online) receiving=$($p1.receiving); stop=$stop -> receiving=$($p2.receiving); me: enabled=$($me.enabled) mode=$($me.mode) canAssign=$($me.canAssign)"
    # Login names and groups: for the leader, who splits; not for the agent, who sees names only (as in Vpage).
    $asLeader = ((Invoke-Api "GET" "/assignment/people" $null $leader).Body | ConvertFrom-Json).items | Where-Object { $_.id -eq $agentId }
    Write-Host "agent sees username=[$($p2.username)] group=[$($p2.groupName)]; leader sees username=[$($asLeader.username)] group=[$($asLeader.groupName)]"
    $presenceOk = $start -eq "204" -and $alive -eq "204" -and $p1.online -and $p1.receiving -and $stop -eq "204" -and -not $p2.receiving -and
        $me.enabled -and $me.mode -eq "manual" -and -not $me.canAssign -and
        -not $p2.username -and -not $p2.groupName -and $p2.displayName -and $asLeader.username -eq $agentName -and $asLeader.groupName

    Write-Step "F: the leader loses the page: its conversations are not there for them, even to split"
    $otherPage = Invoke-Psql "SELECT channel_id FROM pages WHERE channel_id <> '$Channel' ORDER BY channel_id LIMIT 1"
    if (-not $otherPage) { throw "a second page is needed" }
    $null = Invoke-Psql "UPDATE staff SET all_pages = false WHERE id = $leaderId; INSERT INTO staff_page_access (staff_id, channel_id) VALUES ($leaderId, '$otherPage')"
    # "Chia hàng loạt" needs conversation.assign: in a group of this run, so that it is the page that refuses.
    $null = Invoke-Api "POST" "/permission-groups" "{""name"":""$run-assign""}"
    $groupId = Invoke-Psql "SELECT id FROM permission_groups WHERE name = '$run-assign'"
    $null = Invoke-Api "PUT" "/permission-groups/$groupId/rights/conversation.assign" '{"granted":true}'
    $null = Invoke-Api "PUT" "/staff/$leaderName" "{""groupId"":$groupId}"
    # The session of a person is kept 5 s.
    Start-Sleep -Seconds 6
    $nowVersion = ((Invoke-Api "GET" "/conversations/$given/assignment").Body | ConvertFrom-Json).conversation.assignmentVersion
    $offRead = (Invoke-Api "GET" "/conversations/$given/assignment" $null $leader).Code
    $offAssign = (Invoke-Api "POST" "/conversations/$given/assignment" "{""staffId"":$leaderId,""version"":$nowVersion}" $leader).Code
    $split = Invoke-Api "POST" "/assignment/split" "{""conversationIds"":[$given],""staffIds"":[$leaderId]}" $leader
    if ($split.Code -ne "200") { throw "split answered $($split.Code) $($split.Body)" }
    $offSplit = $split.Body | ConvertFrom-Json
    $stillAgent = ((Invoke-Api "GET" "/conversations/$given/assignment").Body | ConvertFrom-Json).conversation.assigneeId
    # The guard checks the page of every route that names a conversation, also of one whose handler does not
    # (taking away a pin or a mute).
    $offOthers = @("GET /conversations/$given/messages", "GET /conversations/$given/notes", "DELETE /conversations/$given/pin", "DELETE /conversations/$given/mute") |
        ForEach-Object { $m, $p = $_ -split " "; (Invoke-Api $m $p $null $leader).Code }
    Write-Host "page $otherPage only: read=$offRead assign=$offAssign messages,notes,unpin,unmute=$($offOthers -join ',') split=$(@($offSplit.items)[0] | ConvertTo-Json -Compress); still with $stillAgent"
    $pageOk = $offRead -eq "404" -and $offAssign -eq "404" -and @($offSplit.items)[0].error -and -not @($offSplit.items)[0].conversation -and
        $stillAgent -eq $agentId -and -not ($offOthers | Where-Object { $_ -ne "404" })

    Write-Step "G: a new customer's message not stored yet (provisional id): for those who see the whole page only"
    Stop-Worker
    $hook = Join-Path ([IO.Path]::GetTempPath()) "$run-hook.json"
    [IO.File]::WriteAllText($hook, (@{
        platform = "mock"; channelId = $Channel; messageId = "$run-pending"; senderId = "$run-pending"; conversationId = "$run-pending"
        content = "hi"; sentAt = (Get-Date).ToUniversalTime().ToString("o")
    } | ConvertTo-Json -Compress))
    $null = & $Curl -s -o $NullOut -X POST -H "Content-Type: application/json" --data-binary "@$hook" "$ApiUrl/webhooks/mock"
    $deadline = (Get-Date).AddSeconds(15)
    do {
        Start-Sleep -Milliseconds 300
        $provisional = @(((Invoke-Api "GET" "/conversations?channels=$Channel").Body | ConvertFrom-Json).items | Where-Object { $_.externalConversationId -eq "$run-pending" })[0]
    } while (-not $provisional -and (Get-Date) -lt $deadline)
    $pendingId = if ($provisional) { $provisional.id } else { 0 }
    $directorReads = @(((Invoke-Api "GET" "/conversations/$pendingId/messages?channels=$Channel").Body | ConvertFrom-Json).items).Count
    $agentGets = Invoke-Api "GET" "/conversations/$pendingId/messages?channels=$Channel" $null $agent
    $agentReads = @(($agentGets.Body | ConvertFrom-Json).items).Count
    Write-Host "provisional id=$pendingId; the director reads $directorReads, the agent $agentReads ($($agentGets.Code))"
    $pendingOk = $pendingId -lt 0 -and $directorReads -eq 1 -and $agentGets.Code -eq "200" -and $agentReads -eq 0
} finally {
    Restart-Worker
    # The setups saved above replaced the configurations found, so their ids are gone: they go back as new ones
    # (as restoreAssignment of the e2e tests does), or the save is refused as "deleted by someone else".
    foreach ($c in @($saved.configs)) {
        $c.id = $null
        foreach ($t in @($c.teams)) { if ($t) { $t.id = $null } }
        foreach ($s in @($c.shifts)) { if ($s) { $s.id = $null } }
    }
    $back = @{ settings = $saved.settings; configs = @($saved.configs) } | ConvertTo-Json -Depth 10 -Compress
    $put = Invoke-Api "PUT" "/assignment" $back
    $restored = $put.Code
    Write-Host "setup put back: $restored $(if ($restored -ne '200') { $put.Body })"
    $null = Invoke-Psql "UPDATE conversations SET assignee_id = NULL, team_id = NULL, assigned_at = NULL WHERE id IN ($given, $other); DELETE FROM assignment_events WHERE conversation_id IN ($given, $other); DELETE FROM staff WHERE username LIKE '$run-%'; DELETE FROM permission_groups WHERE name LIKE '$run-%'"
}

$checks = [ordered]@{
    "A settings for the right only; a page in two configs refused" = $settingsOk
    "B an agent sees only their own conversations, others 404"     = $seesOwn
    "C leader assigns; old version 409; history; agent cannot"     = $assignOk
    "D presence in people; login names for the leader only"        = $presenceOk
    "E the setup is put back"                                      = ($restored -eq "200")
    "F a page not given: its conversations 404 on every route"     = $pageOk
    "G a message not stored yet: not for an agent who sees their own" = $pendingOk
}
$pass = $true
foreach ($k in $checks.Keys) { Write-Host "$(if ($checks[$k]) { 'PASS' } else { 'FAIL' }) $k"; $pass = $pass -and $checks[$k] }
Write-Result "T36" $pass
