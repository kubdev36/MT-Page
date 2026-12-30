# T44: with Chia hội thoại on, what each person sees is worked out from the split's setup, read once for everyone,
# not 7 queries per open tab every 10 s and again by every tab when the setup changes.
# $Agents agents, each with a WebSocket open, the worker stopped (its sweep also reads the settings).
# A: while nothing changes, the settings are read at most every 10 s, not once per tab every 10 s.
# B: an assignment.changed event (as another API instance's save sends it): read again once, not once per tab.
# The setup found at the start is put back at the end.
param([int]$Agents = 30)
. "$PSScriptRoot\..\..\scripts\lib.ps1"
[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding $false
Wait-Ready
$run = New-RunId "t44"
$Password = "t44-password-1"
$Channel = "oa-test-001"
$readSettings = "SELECT coalesce(sum(calls), 0) FROM pg_stat_statements WHERE dbid = (SELECT oid FROM pg_database WHERE datname = current_database()) AND query = 'SELECT settings FROM assignment_settings'"

# As the tester (a director, Connect-Api).
function Invoke-Api([string]$Method, [string]$Path, [string]$Json = $null) {
    $data = @()
    if ($Json) {
        $file = Join-Path ([IO.Path]::GetTempPath()) "$run-body.json"
        [IO.File]::WriteAllText($file, $Json)
        $data = @("-H", "Content-Type: application/json", "--data-binary", "@$file")
    }
    $out = & $Curl -s -w "`n%{http_code}" -X $Method @data "$ApiUrl$Path"
    $lines = @($out)
    @{ Code = $lines[-1]; Body = ($lines[0..($lines.Count - 2)] -join "`n") }
}
function Reads { [int](Invoke-Psql $readSettings) }
# Loaded by the test stack's PostgreSQL (shared_preload_libraries); its view is made once per database.
$null = Invoke-Psql "CREATE EXTENSION IF NOT EXISTS pg_stat_statements"

$original = Invoke-Api "GET" "/assignment"
if ($original.Code -ne "200") { throw "GET /assignment: $($original.Code) $($original.Body)" }
$saved = $original.Body | ConvertFrom-Json
$names = 1..$Agents | ForEach-Object { "$run-a$_" }
Push-Location $Backend
try {
    $env:MTM_STAFF_PASSWORD = $Password
    foreach ($n in $names) { & $ApiExe staff add $n "Tester $n" *> $null; if ($LASTEXITCODE) { throw "cannot add $n" } }
} finally { Remove-Item env:MTM_STAFF_PASSWORD -ErrorAction SilentlyContinue; Pop-Location }
$ids = @(Invoke-Psql "SELECT id FROM staff WHERE username LIKE '$run-a%'" | ForEach-Object { [long]$_ })

$s = $saved.settings | ConvertTo-Json -Depth 10 | ConvertFrom-Json
$s.enabled = $true
$s.mode = "manual"
$s.manual.returnEnabled = $false
$config = @{ mode = "manual"; name = $run; channels = @($Channel); members = @($ids | ForEach-Object { @{ staffId = $_; member = $true; leader = $false } }) }
$listeners = @()
try {
    Write-Step "setup ${run}: the split on, $Agents agents each with a WebSocket open"
    $put = Invoke-Api "PUT" "/assignment" (@{ settings = $s; configs = @($config) } | ConvertTo-Json -Depth 10 -Compress)
    if ($put.Code -ne "200") { throw "PUT /assignment: $($put.Code) $($put.Body)" }
    Stop-Worker
    foreach ($n in $names) {
        $env:MTM_USER = $n; $env:MTM_PASSWORD = $Password
        try {
            $listeners += Start-Process -FilePath $SimExe -ArgumentList @("--api", $ApiUrl, "listen", "--run", $run, "--seconds", "120") `
                -WorkingDirectory $Backend @Hidden -PassThru -RedirectStandardOutput (Join-Path $Logs "t44.$n.out.log") -RedirectStandardError (Join-Path $Logs "t44.$n.err.log")
        } finally { Remove-Item env:MTM_USER, env:MTM_PASSWORD -ErrorAction SilentlyContinue }
    }
    Start-Sleep -Seconds 12   # every socket connected and past its first look again
    $open = @($listeners | Where-Object { -not $_.HasExited }).Count
    Write-Host "sockets open=$open/$Agents"

    Write-Step "A: 30 s with nothing changing"
    $before = Reads
    Start-Sleep -Seconds 30
    $quiet = (Reads) - $before
    Write-Host "settings read $quiet times in 30 s ($Agents tabs, each looks again every 10 s)"

    Write-Step "B: the setup changed on another API instance"
    $before = Reads
    # Through stdin (-x): quotes inside an argument reach a native program differently on Windows and on Linux, and
    # an event the API cannot read is ignored (then only the reading every 10 s could pass this check, by chance).
    $event = @{ type = "assignment.changed"; eventId = "$run-changed" } | ConvertTo-Json -Compress
    $receivers = $event | & docker exec -i $Redis redis-cli -x PUBLISH "mtm:events"
    Write-Host "event published to $receivers subscriber(s)"
    Start-Sleep -Seconds 3
    $changed = (Reads) - $before
    Write-Host "settings read $changed times in the 3 s after the event"
    $stillOpen = @($listeners | Where-Object { -not $_.HasExited }).Count
} finally {
    $listeners | Where-Object { -not $_.HasExited } | Stop-Process -Force -ErrorAction SilentlyContinue
    # The setup saved above replaced the configurations found, so their ids are gone: they go back as new ones.
    foreach ($c in @($saved.configs)) {
        $c.id = $null
        foreach ($t in @($c.teams)) { if ($t) { $t.id = $null } }
        foreach ($sh in @($c.shifts)) { if ($sh) { $sh.id = $null } }
    }
    $back = Invoke-Api "PUT" "/assignment" (@{ settings = $saved.settings; configs = @($saved.configs) } | ConvertTo-Json -Depth 10 -Compress)
    Write-Host "setup put back: $($back.Code)"
    $null = Invoke-Psql "DELETE FROM staff WHERE username LIKE '$run-%'"
    Restart-Worker
}

$checks = [ordered]@{
    "every agent's socket open throughout"                   = ($open -eq $Agents -and $stillOpen -eq $Agents)
    "A quiet: settings read at most every 10 s, not per tab" = ($quiet -le 5)
    "B a change: read again once, not once per tab"          = ($changed -ge 1 -and $changed -le 3)
}
$pass = $true
foreach ($k in $checks.Keys) { Write-Host "$(if ($checks[$k]) { 'PASS' } else { 'FAIL' }) $k"; $pass = $pass -and $checks[$k] }
Write-Result "T44" $pass
