# Latency per pipeline stage + total PostgreSQL load per category.
#   enqueue -> queue wait -> batch wait -> db write (COMMIT) -> outbox -> websocket
#   PG load: queue (apalis: insert, fetch, ack, heartbeat, NOTIFY), business, outbox, tx control
#   .\tests\load\bench-stages.ps1                           50 req/s x 30 s, 3 repeats
#   .\tests\load\bench-stages.ps1 -Rate 100 -Repeat 1
param([int]$Rate = 50, [int]$Seconds = 30, [int]$Repeat = 3)
. "$PSScriptRoot\..\..\scripts\lib.ps1"
. "$PSScriptRoot\loadrun.ps1"
Wait-Ready
$count = $Rate * $Seconds

$runs = foreach ($rep in 1..$Repeat) { Invoke-LoadRun -Rate $Rate -Count $count }

Write-Step "Latency per stage, median over $Repeat runs ($Rate req/s, $count msgs; ms)"
$stageRows = foreach ($r in $runs) { foreach ($s in $r.Stages) { [pscustomobject]@{ Stage = $s.Stage; P50 = $s.P50; P95 = $s.P95; P99 = $s.P99 } } }
$stageTable = $stageRows | Group-Object Stage | Sort-Object Name | ForEach-Object {
    [pscustomobject]@{
        Stage = $_.Name
        p50   = [math]::Round((Get-Median ($_.Group | ForEach-Object { $_.P50 })), 1)
        p95   = [math]::Round((Get-Median ($_.Group | ForEach-Object { $_.P95 })), 1)
    }
}
$stageTable | Format-Table -AutoSize | Out-Host

Write-Step "PostgreSQL load per message, median over $Repeat runs (stmts = statements, ms = PG execution time)"
$cols = @($runs | ForEach-Object { $_.Load.PSObject.Properties.Name } | Select-Object -Unique)
$o = [ordered]@{ Passed = "$(@($runs | Where-Object Result -eq 'PASS').Count)/$(@($runs).Count)" }
foreach ($c in $cols) {
    $vals = $runs | ForEach-Object { $v = $_.Load.$c; if ($null -eq $v) { 0 } else { [double]$v } }
    $med = Get-Median $vals
    $o[$c] = if ($c -match "/msg") { $med } else { [math]::Round($med / $count, 3) }
}
$loadTable = [pscustomobject]$o
$loadTable | Format-List | Out-Host

$stamp = Get-Date -Format "yyyyMMdd-HHmmss"
$stageTable | Export-Csv -NoTypeInformation -Encoding UTF8 (Join-Path $Backend "runs\stages-$stamp.csv")
$loadTable | Export-Csv -NoTypeInformation -Encoding UTF8 (Join-Path $Backend "runs\pgload-$stamp.csv")
Write-Host "saved runs\stages-$stamp.csv, runs\pgload-$stamp.csv"
Restart-Backend | Out-Null
