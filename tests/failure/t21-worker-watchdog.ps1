# T21: the worker instance hangs without an error. A psql transaction holds the row lock on the instance's row in
# apalis.workers, so apalis' heartbeat UPDATE waits forever and its loop stops fetching and acking: the same
# symptom as the apalis event-channel deadlock. The watchdog must drop the instance after the orphan timeout and
# start a new one; jobs of the hung instance are recovered by the orphan timeout.
# PASS: watchdog.restart logged, a new instance heart-beats, 0 webhook errors, every message stored once.
param([int]$Count = 300, [int]$Rate = 20, [int]$HoldSec = 25)
. "$PSScriptRoot\..\..\scripts\lib.ps1"
Wait-Ready
$run = New-RunId "t21"
$workerLog = "$Logs\worker.main.out.log"

$hung = Invoke-Psql "SELECT id FROM apalis.workers WHERE worker_type = 'ingest' AND last_seen > now() - interval '5 seconds' ORDER BY last_seen DESC LIMIT 1"
if (-not $hung) { throw "no live ingest worker instance found" }
Write-Step "T21 ${run}: lock the heartbeat row of $hung for ${HoldSec}s, send $Count messages @ $Rate/s"
$restartsBefore = @(Select-String -Path $workerLog -Pattern '"stage":"watchdog.restart"').Count

$lock = Start-Job -ArgumentList $hung, $HoldSec, $DbName {
    param($id, $secs, $db)
    docker exec mtmpage_poc_pg psql -U poc -d $db -c "BEGIN; SELECT 1 FROM apalis.workers WHERE id = '$id' FOR UPDATE; SELECT pg_sleep($secs); COMMIT;" 2>&1
}
Start-Sleep 1
$sender = Start-Job -ArgumentList $Bin, $Backend, $run, $Count, $Rate {
    param($bin, $dir, $run, $count, $rate)
    Set-Location $dir
    & "$bin\mtm-sim.exe" send --run $run --count $count --rate $rate --conversations 10 2>&1
}

$started = Get-Date
$restart = $null
while (((Get-Date) - $started).TotalSeconds -lt $HoldSec + 10) {
    $restart = Select-String -Path $workerLog -Pattern '"stage":"watchdog.restart"' | Select-Object -Skip $restartsBefore -First 1
    if ($restart) { break }
    Start-Sleep -Milliseconds 500
}
$detectedAfter = [math]::Round(((Get-Date) - $started).TotalSeconds, 1)
if ($restart) { Write-Host "watchdog fired after ~${detectedAfter}s: $($restart.Line)" } else { Write-Host "watchdog did not fire" }

$send = ((Receive-Job $sender -Wait -AutoRemoveJob) | ForEach-Object { "$_" }) -join "`n"
Write-Host $send
$errors = [int]([regex]::Match($send, "5xx=(\d+)").Groups[1].Value) + [int]([regex]::Match($send, "network_error=(\d+)").Groups[1].Value)
Receive-Job $lock -Wait -AutoRemoveJob | Out-Null

$fresh = Invoke-Psql "SELECT id FROM apalis.workers WHERE worker_type = 'ingest' AND last_seen > now() - interval '5 seconds' ORDER BY last_seen DESC LIMIT 1"
Write-Host "live instance now: $fresh (hung one: $hung)"
$ok = Invoke-Sim @("verify", "--run", $run, "--wait", 120)
Write-Host "webhook errors: $errors"
Write-Result "T21" ([bool]$restart -and $fresh -and $fresh -ne $hung -and $errors -eq 0 -and $ok)
