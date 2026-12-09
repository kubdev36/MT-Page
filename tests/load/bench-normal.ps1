# Normal load (poc-scope: 50 msg/s) against the reference targets, with one WebSocket client:
#   webhook p95 < 500 ms, shown in UI (WS) p95 < 500 ms, committed to DB p95 < 1 s.
#   .\tests\load\bench-normal.ps1                 50 req/s x 30 s, both modes, 3 repeats
param([int]$Rate = 50, [int]$Seconds = 30, [string[]]$Modes = @("batch", "write-behind"), [int]$Repeat = 3, [int]$Conversations = 50)
. "$PSScriptRoot\..\..\scripts\lib.ps1"
Wait-Ready
$count = $Rate * $Seconds

function Get-Num([string]$Text, [string]$Pattern) {
    $m = [regex]::Match($Text, $Pattern)
    if ($m.Success) { [double]$m.Groups[1].Value } else { [double]::NaN }
}

$rows = foreach ($rep in 1..$Repeat) { foreach ($mode in $Modes) {
    Restart-Worker $mode
    $run = New-RunId "normal-$mode"
    Write-Step "run $rep, $mode @ $Rate req/s x $Seconds s run=$run"
    $listener = Start-Job -ArgumentList $Bin, $Backend, $run, $count, ($Seconds + 60) {
        param($bin, $dir, $run, $count, $secs)
        Set-Location $dir
        & "$bin\mtm-sim.exe" listen --run $run --expect $count --seconds $secs 2>&1
    }
    Start-Sleep 1
    Push-Location $Backend
    $send = (& "$Bin\mtm-sim.exe" send --run $run --count $count --rate $Rate --conversations $Conversations 2>&1 | ForEach-Object { "$_" }) -join "`n"
    $verify = (& "$Bin\mtm-sim.exe" verify --run $run --wait 60 2>&1 | ForEach-Object { "$_" }) -join "`n"
    Pop-Location
    $listen = ((Receive-Job $listener -Wait -AutoRemoveJob) | ForEach-Object { "$_" }) -join "`n"
    [pscustomobject]@{
        Mode         = $mode
        Run          = $rep
        Result       = if (($verify -match "RESULT PASS") -and ($listen -match "RESULT PASS")) { "PASS" } else { "FAIL" }
        "Hook p95"   = Get-Num $send "webhook latency \(200\) p50=[\d.]+ms p95=([\d.]+)ms"
        "Hook p99"   = Get-Num $send "webhook latency \(200\) p50=[\d.]+ms p95=[\d.]+ms p99=([\d.]+)ms"
        "UI p50"     = Get-Num $listen "realtime latency .*? p50=([\d.]+)ms"
        "UI p95"     = Get-Num $listen "realtime latency .*? p95=([\d.]+)ms"
        "DB p50"     = Get-Num $verify "persistence latency .*? p50=([\d.]+)ms"
        "DB p95"     = Get-Num $verify "persistence latency .*? p95=([\d.]+)ms"
        "DB p99"     = Get-Num $verify "persistence latency .*? p99=([\d.]+)ms"
    }
} }

Write-Step "Normal load $Rate req/s, all runs (ms). Targets: Hook p95 < 500, UI p95 < 500, DB p95 < 1000"
$rows | Format-Table -AutoSize | Out-Host
Write-Step "Median of $Repeat runs"
$rows | Group-Object Mode | ForEach-Object {
    $g = $_.Group
    $o = [ordered]@{ Mode = $_.Name; Passed = "$(@($g | Where-Object Result -eq 'PASS').Count)/$($g.Count)" }
    foreach ($c in "Hook p95", "Hook p99", "UI p50", "UI p95", "DB p50", "DB p95", "DB p99") { $o[$c] = Get-Median ($g | ForEach-Object { $_.$c }) }
    [pscustomobject]$o
} | Format-Table -AutoSize | Out-Host
$out = Join-Path $Backend ("runs\normal-" + (Get-Date -Format "yyyyMMdd-HHmmss") + ".csv")
$rows | Export-Csv -NoTypeInformation -Encoding UTF8 $out
Write-Host "saved $out"
Set-Mode "write-behind" | Out-Null
