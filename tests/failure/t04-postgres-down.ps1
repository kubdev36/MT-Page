# T04: stop PostgreSQL during load -> webhook answers 503 (never a false 200), /health/ready is 503,
# everything recovers by itself after PG is back, and every message that got 200 is stored.
param([int]$Count = 1500, [int]$Rate = 50, [int]$StopAfterSec = 5, [int]$DownSec = 10)
. "$PSScriptRoot\..\..\scripts\lib.ps1"
$run = New-RunId "t04"
Wait-Ready

Write-Step "T04 ${run}: $Count messages @ $Rate/s, stop PG at ${StopAfterSec}s for ${DownSec}s"
$sender = Start-Job -ArgumentList $Bin, $Backend, $run, $Count, $Rate {
    param($bin, $dir, $run, $count, $rate)
    Set-Location $dir
    & "$bin\mtm-sim.exe" send --run $run --count $count --rate $rate --conversations 20 2>&1
}
Start-Sleep $StopAfterSec
docker stop -t 2 mtmpage_poc_pg | Out-Null
Start-Sleep 2
$readyDown = curl.exe -s -o NUL -w "%{http_code}" "$ApiUrl/health/ready"
Write-Host "PG stopped; /health/ready = $readyDown"
Start-Sleep ($DownSec - 2)
docker start mtmpage_poc_pg | Out-Null
docker exec mtmpage_poc_pg sh -c "until pg_isready -U poc -q; do sleep 0.5; done"
Write-Host "PG started"

$send = Receive-Job $sender -Wait -AutoRemoveJob
$send | Out-Host
Wait-Ready 60
$ok = Invoke-Sim @("verify", "--run", $run, "--wait", 90)
$got503 = [bool]($send | Select-String "5xx=[1-9]")
Write-Host "ready while down = $readyDown (expect 503); some requests got 5xx = $got503 (expect True)"
Write-Result "T04" ($ok -and $readyDown -eq "503" -and $got503)
