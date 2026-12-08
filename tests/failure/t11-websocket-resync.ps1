# T11: a client loses its WebSocket mid-stream, messages keep arriving while it is offline,
# it reconnects and resyncs over REST -> it holds every accepted message, without duplicates.
# The client (mtm-sim listen) applies the same rules as the web UI: upsert by messageKey,
# REST resync after reconnect.
param([int]$Count = 300, [int]$Rate = 30, [int]$DisconnectAfter = 60, [int]$OfflineSec = 4)
. "$PSScriptRoot\..\..\scripts\lib.ps1"
$run = New-RunId "t11"
Wait-Ready

Write-Step "T11 ${run}: $Count messages @ $Rate/s, client drops WS after $DisconnectAfter msgs for ${OfflineSec}s"
$client = Start-Job -ArgumentList $Bin, $Backend, $run, $Count, $DisconnectAfter, $OfflineSec {
    param($bin, $dir, $run, $count, $after, $offline)
    Set-Location $dir
    & "$bin\mtm-sim.exe" listen --run $run --seconds 90 --expect $count --disconnect-after $after --offline-secs $offline 2>&1
    "EXIT=$LASTEXITCODE"
}
Start-Sleep 1
Invoke-Sim @("send", "--run", $run, "--count", $Count, "--rate", $Rate, "--conversations", 5) | Out-Null
$out = Receive-Job $client -Wait -AutoRemoveJob
$out | Out-Host

$restRecovered = [regex]::Match(($out -join "`n"), "client (\d+) -> (\d+) messages")
$gap = if ($restRecovered.Success) { [int]$restRecovered.Groups[2].Value - [int]$restRecovered.Groups[1].Value } else { 0 }
Write-Host "messages recovered by REST resync after reconnect: $gap (must be > 0 for the test to be meaningful)"
$pass = ($out -match "^RESULT PASS$") -and ($gap -gt 0)
Write-Result "T11" ([bool]$pass)
