# Mixed load with k6: inbound webhooks + agents (list, unread, history, read, reply) + WebSocket clients
# at the same time, then `mtm-sim verify` on the inbound messages (no loss, no duplicate, outbox, last message).
# Needs k6 (winget install GrafanaLabs.k6) and a running stack (.\scripts\start-all.ps1).
#   .\tests\k6\run-mixed.ps1                                  50 msg/s, 100 agents, 20 WS, 5 min
#   .\tests\k6\run-mixed.ps1 -Duration 1h -Agents 50          soak
param([int]$Rate = 50, [string]$Duration = "5m", [int]$Agents = 100, [int]$Ws = 20, [int]$Convs = 50)
. "$PSScriptRoot\..\..\scripts\lib.ps1"

$k6 = (Get-Command k6 -ErrorAction SilentlyContinue).Source
if (-not $k6) { $k6 = "$env:ProgramFiles\k6\k6.exe" }
if (-not (Test-Path $k6)) { throw "k6 not found: winget install GrafanaLabs.k6" }
Wait-Ready

$run = New-RunId "k6"
$dir = Join-Path $Backend "runs\$run"
New-Item -ItemType Directory -Force $dir | Out-Null
$console = Join-Path $dir "k6-console.log"

Write-Step "k6 mixed load run=${run}: $Rate msg/s, $Agents agents, $Ws WebSocket clients, $Duration"
@{ run = $run; rate = $Rate; duration = $Duration; agents = $Agents; sockets = $Ws; conversations = $Convs;
   api = $ApiUrl; startedAt = [DateTime]::UtcNow.ToString('o'); processors = [Environment]::ProcessorCount } |
    ConvertTo-Json | Set-Content -Encoding utf8 (Join-Path $dir "scenario.json")
$sampler = Start-Job -ArgumentList $Bin, (Join-Path $dir "resources.csv") {
    param($binPath, $csv)
    while ($true) {
        $at = [DateTime]::UtcNow.ToString('o')
        Get-Process mtm-api, mtm-worker -ErrorAction SilentlyContinue |
            Where-Object { $_.Path -and (Split-Path $_.Path) -eq $binPath } |
            ForEach-Object { [pscustomobject]@{ at = $at; process = $_.ProcessName; pid = $_.Id;
                cpuSeconds = $_.CPU; workingSetBytes = $_.WorkingSet64 } } |
            Export-Csv -NoTypeInformation -Append -Path $csv
        Start-Sleep -Seconds 2
    }
}
try {
    & $k6 run --quiet -e API=$ApiUrl -e RUN=$run -e RATE=$Rate -e DURATION=$Duration -e AGENTS=$Agents `
        -e WS=$Ws -e CONVS=$Convs --console-output $console --summary-export (Join-Path $dir "k6-summary.json") `
        "$PSScriptRoot\mixed.js" | Out-Host
    $thresholdsOk = ($LASTEXITCODE -eq 0)
} finally {
    Stop-Job $sampler
    Remove-Job $sampler
}

# Every webhook that got a 200 must be stored exactly once.
$lines = Get-Content $console
$accepted = $lines | ForEach-Object { if ($_ -match 'ACCEPT ([^\s"]+)') { $Matches[1] } }
$rejected = @($lines | Where-Object { $_ -match "REJECT " })
Set-Content -Encoding ascii (Join-Path $dir "accepted.txt") $accepted
Write-Host "webhooks accepted=$(@($accepted).Count) rejected=$($rejected.Count)"
$rejected | Select-Object -First 5 | ForEach-Object { Write-Host "  $_" }
if (@($accepted).Count -eq 0) { throw "no accepted webhooks: cannot validate an empty load run" }

Write-Step "verify run=$run (agents read conversations, so unread may be below the message count)"
$verifyOk = Invoke-Sim @("verify", "--run", $run, "--reads")

$result = if ($thresholdsOk -and $verifyOk) { "PASS" } else { "FAIL" }
Write-Host "`nk6 thresholds: $(if ($thresholdsOk) { 'PASS' } else { 'FAIL' })   verify: $(if ($verifyOk) { 'PASS' } else { 'FAIL' })"
Write-Host "RESULT $result   (k6 summary: runs\$run\k6-summary.json)"
if ($result -ne "PASS") { exit 1 }
