# T03: worker commits to PG, then dies before the job is acked -> the job runs again, and the
# re-run must be a no-op (inserted=false): no second unread increment, no second outbox event.
# Uses the test-only hook FAULT_SLEEP_AFTER_COMMIT_MS.
param([int]$Count = 50)
. "$PSScriptRoot\..\..\scripts\lib.ps1"
$run = New-RunId "t03"
Wait-Ready

Write-Step "T03 ${run}: restart worker with FAULT_SLEEP_AFTER_COMMIT_MS=5000"
Get-Process mtm-worker -ErrorAction SilentlyContinue | Stop-Process -Force
$faulty = Start-Worker "t03-faulty" @{ FAULT_SLEEP_AFTER_COMMIT_MS = "5000" }
Start-Sleep 2

Invoke-Sim @("send", "--run", $run, "--count", $Count, "--rate", 50, "--conversations", 5) | Out-Null
Start-Sleep 1
$state = Invoke-Psql "SELECT (SELECT count(*) FROM messages WHERE external_message_id LIKE '$run-%') || ' committed, jobs: ' || (SELECT string_agg(status || '=' || c, ' ') FROM (SELECT status, count(*) c FROM apalis.jobs WHERE idempotency_key LIKE '%:$run-%' GROUP BY status) x)"
Write-Host "before kill: $state"
# Every message committed by the faulty worker is unacked (it sleeps after commit), so each of those
# jobs must run again as a no-op. How many got that far depends on worker concurrency (mode A caps it
# to the PG pool), so compare with this number, not with $Count.
$committedBeforeKill = [int]("$(Invoke-Psql "SELECT count(*) FROM messages WHERE external_message_id LIKE '$run-%'")".Trim())
Stop-Process -Id $faulty.Id -Force
Write-Host "faulty worker killed (committed but not acked)"

Start-Worker "t03" | Out-Null
$ok = Invoke-Sim @("verify", "--run", $run, "--wait", 60)
$replayed = (Get-Content "$Logs\worker.t03.out.log" | Select-String ":$run-" | Select-String '"inserted":false').Count
Write-Host "jobs re-run as no-op (inserted=false): $replayed, committed before the kill: $committedBeforeKill (of $Count)"
Write-Result "T03" ($ok -and $committedBeforeKill -gt 0 -and $replayed -eq $committedBeforeKill)
