# Latency per pipeline stage + total PostgreSQL load per category, per processing mode.
#   enqueue -> queue wait -> batch wait -> db write (COMMIT) -> outbox -> websocket
#   PG load: queue (apalis: insert, fetch, ack, heartbeat, NOTIFY), business, outbox, tx control
#   .\tests\load\bench-stages.ps1                                   A, B at 50 req/s x 30 s, 3 repeats
#   .\tests\load\bench-stages.ps1 -Modes write-behind -Rate 100 -Repeat 1
param([string[]]$Modes = @("batch", "write-behind"), [int]$Rate = 50, [int]$Seconds = 30, [int]$Repeat = 3)
. "$PSScriptRoot\..\..\scripts\lib.ps1"
. "$PSScriptRoot\loadrun.ps1"
Wait-Ready
$count = $Rate * $Seconds

$runs = foreach ($rep in 1..$Repeat) { foreach ($mode in $Modes) { Invoke-LoadRun -Mode $mode -Rate $Rate -Count $count } }

Write-Step "Latency per stage, median over $Repeat runs ($Rate req/s, $count msgs; ms)"
$stageRows = foreach ($r in $runs) { foreach ($s in $r.Stages) { [pscustomobject]@{ Mode = $r.Mode; Stage = $s.Stage; P50 = $s.P50; P95 = $s.P95; P99 = $s.P99 } } }
$stageTable = $stageRows | Group-Object Stage | Sort-Object Name | ForEach-Object {
    $o = [ordered]@{ Stage = $_.Name }
    foreach ($m in $Modes) {
        $g = @($_.Group | Where-Object Mode -eq $m)
        if ($g.Count) {
            $o["$m p50"] = [math]::Round((Get-Median ($g | ForEach-Object { $_.P50 })), 1)
            $o["$m p95"] = [math]::Round((Get-Median ($g | ForEach-Object { $_.P95 })), 1)
        }
    }
    [pscustomobject]$o
}
$stageTable | Format-Table -AutoSize | Out-Host

Write-Step "PostgreSQL load per message, median over $Repeat runs (stmts = statements, ms = PG execution time)"
$cols = @($runs | ForEach-Object { $_.Load.PSObject.Properties.Name } | Select-Object -Unique)
$loadTable = foreach ($m in $Modes) {
    $g = @($runs | Where-Object Mode -eq $m)
    $o = [ordered]@{ Mode = $m; Passed = "$(@($g | Where-Object Result -eq 'PASS').Count)/$($g.Count)" }
    foreach ($c in $cols) {
        $vals = $g | ForEach-Object { $v = $_.Load.$c; if ($null -eq $v) { 0 } else { [double]$v } }
        $med = Get-Median $vals
        # absolute counters -> per message, except the ones already per message
        $o[$c] = if ($c -match "/msg") { $med } else { [math]::Round($med / $count, 3) }
    }
    [pscustomobject]$o
}
$loadTable | Format-List | Out-Host

$stamp = Get-Date -Format "yyyyMMdd-HHmmss"
$stageTable | Export-Csv -NoTypeInformation -Encoding UTF8 (Join-Path $Backend "runs\stages-$stamp.csv")
$loadTable | Export-Csv -NoTypeInformation -Encoding UTF8 (Join-Path $Backend "runs\pgload-$stamp.csv")
Write-Host "saved runs\stages-$stamp.csv, runs\pgload-$stamp.csv"
Set-Mode "write-behind" | Out-Null
