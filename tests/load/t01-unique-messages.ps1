# T01: N unique messages at a constant rate -> every accepted id stored once, realtime delivers all.
param([int]$Count = 1000, [int]$Rate = 100, [int]$Conversations = 50)
. "$PSScriptRoot\..\..\scripts\lib.ps1"
$run = New-RunId "t01"
Wait-Ready

Write-Step "T01 ${run}: $Count messages @ $Rate/s, with WebSocket listener"
$listener = Start-Job -ArgumentList $Bin, $Backend, $run, $Count {
    param($bin, $dir, $run, $count)
    Set-Location $dir
    & "$bin\mtm-sim.exe" listen --run $run --seconds 120 --expect $count 2>&1
}
Wait-Listener $listener
Invoke-Sim @("send", "--run", $run, "--count", $Count, "--rate", $Rate, "--conversations", $Conversations) | Out-Null
$listen = Receive-Job $listener -Wait -AutoRemoveJob
$listen | Out-Host

$ok = Invoke-Sim @("verify", "--run", $run)
$wsOk = [bool]($listen | Select-String "client messages=$Count ") -and [bool]($listen | Select-String "^RESULT PASS$")
if (-not $wsOk) { Write-Host "WebSocket did not receive all $Count messages" -ForegroundColor Yellow }
Write-Result "T01" ($ok -and $wsOk)
