# T36 chia hội thoại (ADR-028), over HTTP, in "Chia thủ công" so that the worker changes nothing by itself.
# A: only those with settings.assignment open the settings (an agent gets 403); a page in two configs of one mode is refused (400).
# B: with the feature on, an agent sees only the conversations given to them; another one answers 404, even by id.
# C: the one allowed to split (leader) gives a conversation to the agent; a second try with the old version is refused (409);
#    the history keeps who gave it; an agent without the right cannot give it away (403).
# D: Bắt đầu / Ngừng nhận hội thoại and the presence report show in /assignment/people.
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
$ids = @(Invoke-Psql "SELECT id FROM conversations WHERE channel_id = '$Channel' ORDER BY last_message_at DESC LIMIT 2")
$given = [long]$ids[0]; $other = [long]$ids[1]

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

    # The visibility of a person is kept 3 s.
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
    $mine = (Invoke-Api "GET" "/conversations?channels=$Channel&assignee=me" $null $agent).Body | ConvertFrom-Json
    $newVersion = ($assigned.Body | ConvertFrom-Json).assignmentVersion
    $giveAway = (Invoke-Api "POST" "/conversations/$given/assignment" "{""staffId"":$leaderId,""version"":$newVersion}" $agent).Code
    $history = ((Invoke-Api "GET" "/conversations/$given/assignment").Body | ConvertFrom-Json).history
    $last = $history | Select-Object -First 1
    $leaderSees = @(((Invoke-Api "GET" "/conversations?channels=$Channel" $null $leader).Body | ConvertFrom-Json).items).Count
    Write-Host "agent saw $(@($before.items).Count) before (open=$openBefore), $(@($after.items).Count) after: $(@($after.items).id -join ','); mine=$(@($mine.items).Count); open given=$openGiven, other=$openOther"
    Write-Host "assigned=$($assigned.Code), stale=$($stale.Code) $($stale.Body.Substring(0, [Math]::Min(80, $stale.Body.Length))), agent gives away=$giveAway, leader sees $leaderSees"
    Write-Host "last event: $($last | ConvertTo-Json -Compress)"
    $seesOwn = @($before.items).Count -eq 0 -and $openBefore -eq "404" -and @($after.items).Count -eq 1 -and @($after.items)[0].id -eq $given -and
        @($mine.items).Count -eq 1 -and $openGiven -eq "200" -and $openOther -eq "404" -and $leaderSees -gt 1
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
    $presenceOk = $start -eq "204" -and $alive -eq "204" -and $p1.online -and $p1.receiving -and $stop -eq "204" -and -not $p2.receiving -and
        $me.enabled -and $me.mode -eq "manual" -and -not $me.canAssign
} finally {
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
    $null = Invoke-Psql "UPDATE conversations SET assignee_id = NULL, team_id = NULL, assigned_at = NULL WHERE id IN ($given, $other); DELETE FROM assignment_events WHERE conversation_id IN ($given, $other); DELETE FROM staff WHERE username LIKE '$run-%'"
}

$checks = [ordered]@{
    "A settings for the right only; a page in two configs refused" = $settingsOk
    "B an agent sees only their own conversations, others 404"     = $seesOwn
    "C leader assigns; old version 409; history; agent cannot"     = $assignOk
    "D receiving and presence show in people"                      = $presenceOk
    "E the setup is put back"                                      = ($restored -eq "200")
}
$pass = $true
foreach ($k in $checks.Keys) { Write-Host "$(if ($checks[$k]) { 'PASS' } else { 'FAIL' }) $k"; $pass = $pass -and $checks[$k] }
Write-Result "T36" $pass
