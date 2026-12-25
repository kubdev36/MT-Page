# T42: a job that used up its attempts (DLQ) keeps its message out, and the platform sending it again does not get
# it in (the job's key is taken). `mtm-api jobs failed` lists it and `mtm-api jobs replay` stores the message, once.
# A: while the worker is off, the job of a message is made one with no attempts left; with the worker on, nothing
#    is stored, and the same webhook again is answered 200 but stores nothing either.
# B: `jobs failed` lists the job; `jobs replay <id>` gets the message stored once; `jobs failed` is empty of it.
. "$PSScriptRoot\..\..\scripts\lib.ps1"
Wait-Ready
$run = New-RunId "t42"
$channel = "oa-test-001"
$messageId = "$run-m"
$hook = Join-Path ([IO.Path]::GetTempPath()) "$run-hook.json"
[IO.File]::WriteAllText($hook, (@{
    platform = "mock"; channelId = $channel; messageId = $messageId; senderId = "$run-c"; conversationId = "$run-c"
    content = "DLQ $run"; sentAt = (Get-Date).ToUniversalTime().ToString("o")
} | ConvertTo-Json -Compress))
function Send-Hook { & $Curl -s -o $NullOut -w "%{http_code}" -X POST -H "Content-Type: application/json" --data-binary "@$hook" "$ApiUrl/webhooks/mock" }
function Stored { [int](Invoke-Psql "SELECT count(*) FROM messages WHERE channel_id = '$channel' AND external_message_id = '$messageId'") }
function Invoke-Jobs([string[]]$JobArgs) {
    Push-Location $Backend
    try { $out = & $ApiExe jobs @JobArgs 2>&1; @{ Exit = $LASTEXITCODE; Out = ($out | Out-String) } } finally { Pop-Location }
}

Write-Step "A ${run}: the job of a message, out of attempts"
Stop-Worker
$first = Send-Hook
$job = Invoke-Psql "SELECT id FROM apalis.jobs WHERE idempotency_key = '${channel}:$messageId'"
if (-not $job) { throw "no job for $messageId (webhook answered $first)" }
$null = Invoke-Psql "UPDATE apalis.jobs SET status = 'Failed', attempts = max_attempts, last_result = jsonb_build_object('Err', 't42') WHERE id = '$job'"
Start-Worker "t42" | Out-Null
Start-Sleep -Seconds 6
$again = Send-Hook
Start-Sleep -Seconds 3
$storedDead = Stored
Write-Host "webhook=$first, job $job dead; worker on 6 s, webhook again=${again}: stored=$storedDead"

Write-Step "B: listed, replayed, stored once"
$listed = Invoke-Jobs @("failed")
$hasJob = $listed.Exit -eq 0 -and $listed.Out -match [regex]::Escape($job)
$replay = Invoke-Jobs @("replay", $job)
$deadline = (Get-Date).AddSeconds(30)
while ((Stored) -lt 1 -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 500 }
$again2 = Send-Hook
Start-Sleep -Seconds 2
$storedAfter = Stored
$listedAfter = Invoke-Jobs @("failed")
$gone = $listedAfter.Exit -eq 0 -and $listedAfter.Out -notmatch [regex]::Escape($job)
$noArgs = (Invoke-Jobs @("replay")).Exit
Write-Host "listed=$hasJob replay: $($replay.Out.Trim()) stored=$storedAfter (webhook again=$again2) no longer listed=$gone, replay without an id exits $noArgs"

$checks = [ordered]@{
    "A a job out of attempts stores nothing, even sent again"      = ($first -eq "200" -and $again -eq "200" -and $storedDead -eq 0)
    "B jobs failed lists it; replay stores it once; then not listed" = ($hasJob -and $replay.Out -match "replayed=1" -and $storedAfter -eq 1 -and $gone -and $noArgs -ne 0)
}
$pass = $true
foreach ($k in $checks.Keys) { Write-Host "$(if ($checks[$k]) { 'PASS' } else { 'FAIL' }) $k"; $pass = $pass -and $checks[$k] }
Write-Result "T42" $pass
