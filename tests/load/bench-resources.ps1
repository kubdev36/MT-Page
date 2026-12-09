# RAM / CPU of mtm-api and mtm-worker, idle and under load, per processing mode.
# For each repeat and mode: restart the worker, sample both processes every 500 ms
#   idle : $IdleSec seconds with no traffic
#   load : $Rate req/s for $Seconds s (plus one WebSocket client), until the queue is drained
# CPU is "% of one core" (100 = one full core; the machine has [Environment]::ProcessorCount cores).
# RAM is the working set (what Task Manager shows as memory) in MB.
#   .\tests\load\bench-resources.ps1                      150 req/s x 30 s, 3 repeats
#   .\tests\load\bench-resources.ps1 -Rate 250 -Repeat 1
param([string[]]$Modes = @("batch", "write-behind"), [int]$Rate = 150, [int]$Seconds = 30, [int]$IdleSec = 15,
      [int]$Repeat = 3, [int]$Conversations = 200)
. "$PSScriptRoot\..\..\scripts\lib.ps1"
Wait-Ready
$procs = "mtm-api", "mtm-worker"

function Get-Backlog {
    [int]("$(Invoke-Psql "SELECT count(*) FROM apalis.jobs WHERE job_type = 'ingest' AND status IN ('Pending', 'Running')")".Trim())
}

# Samples both processes every 500 ms for at least $MinSec seconds and then while & $Busy is true.
function Measure-Window([int]$MinSec, [scriptblock]$Busy = { $false }) {
    $prev = @{}
    foreach ($n in $procs) {
        $p = Get-Process $n | Select-Object -First 1
        $prev[$n] = @{ Cpu = $p.TotalProcessorTime.TotalSeconds; At = [DateTime]::UtcNow }
    }
    $start = Get-Date
    do {
        Start-Sleep -Milliseconds 500
        foreach ($n in $procs) {
            $p = Get-Process $n -ErrorAction SilentlyContinue | Select-Object -First 1
            if (-not $p) { continue }
            $now = [DateTime]::UtcNow; $cpu = $p.TotalProcessorTime.TotalSeconds
            $pct = 100 * ($cpu - $prev[$n].Cpu) / ($now - $prev[$n].At).TotalSeconds
            $prev[$n] = @{ Cpu = $cpu; At = $now }
            [pscustomobject]@{ Proc = $n; Cpu = $pct; MemMB = $p.WorkingSet64 / 1MB }
        }
    } while (((Get-Date) - $start).TotalSeconds -lt $MinSec -or (& $Busy))
}

function Get-Stats($Samples, $Mode, $Rep, $Phase, $Result) {
    foreach ($n in $procs) {
        $s = @($Samples | Where-Object Proc -eq $n)
        $cpu = $s | Measure-Object Cpu -Average -Maximum
        $mem = $s | Measure-Object MemMB -Average -Maximum
        [pscustomobject]@{
            Mode = $Mode; Run = $Rep; Phase = $Phase; Process = $n; Result = $Result; Samples = $s.Count
            "CPU avg %" = [math]::Round($cpu.Average, 1); "CPU peak %" = [math]::Round($cpu.Maximum, 1)
            "RAM avg MB" = [math]::Round($mem.Average, 1); "RAM peak MB" = [math]::Round($mem.Maximum, 1)
        }
    }
}

$count = $Rate * $Seconds
$rows = foreach ($rep in 1..$Repeat) { foreach ($mode in $Modes) {
    Restart-Worker $mode
    Start-Sleep 3
    Write-Step "run $rep, ${mode}: idle $IdleSec s"
    $idle = Measure-Window $IdleSec
    Get-Stats $idle $mode $rep "idle" "-"

    $run = New-RunId "res-$mode"
    Write-Step "run $rep, ${mode}: load $Rate req/s x $Seconds s ($count messages) run=$run"
    $listener = Start-Job -ArgumentList $Bin, $Backend, $run, ($Seconds + 60) {
        param($bin, $dir, $run, $secs)
        Set-Location $dir
        & "$bin\mtm-sim.exe" listen --run $run --seconds $secs 2>&1
    }
    Start-Sleep 1
    $sender = Start-Job -ArgumentList $Bin, $Backend, $run, $count, $Rate, $Conversations {
        param($bin, $dir, $run, $count, $rate, $conv)
        Set-Location $dir
        & "$bin\mtm-sim.exe" send --run $run --count $count --rate $rate --conversations $conv --concurrency 128 2>&1
    }
    # Busy while the sender runs, then until the worker has drained the queue.
    $load = Measure-Window $Seconds { ($sender.State -eq "Running") -or ((Get-Backlog) -gt 0) }
    Receive-Job $sender -Wait -AutoRemoveJob | Select-String "actual|5xx" | Out-Host
    $ok = Invoke-Sim @("verify", "--run", $run, "--wait", 60)
    Stop-Job $listener; Remove-Job $listener -Force
    Get-Stats $load $mode $rep "load" $(if ($ok) { "PASS" } else { "FAIL" })
} }

Write-Step "All runs (CPU: % of one core, machine has $([Environment]::ProcessorCount) logical cores; RAM: working set)"
$rows | Format-Table -AutoSize | Out-Host

Write-Step "Median of $Repeat runs ($Rate req/s load)"
$rows | Group-Object Mode, Phase, Process | ForEach-Object {
    $g = $_.Group
    [pscustomobject]@{
        Mode = $g[0].Mode; Phase = $g[0].Phase; Process = $g[0].Process
        "CPU avg %"   = Get-Median ($g | ForEach-Object { $_."CPU avg %" })
        "CPU peak %"  = ($g | Measure-Object "CPU peak %" -Maximum).Maximum
        "RAM avg MB"  = Get-Median ($g | ForEach-Object { $_."RAM avg MB" })
        "RAM peak MB" = ($g | Measure-Object "RAM peak MB" -Maximum).Maximum
    }
} | Sort-Object Mode, Phase, Process | Format-Table -AutoSize | Out-Host

$out = Join-Path $Backend ("runs\resources-" + (Get-Date -Format "yyyyMMdd-HHmmss") + ".csv")
New-Item -ItemType Directory -Force (Split-Path $out) | Out-Null
$rows | Export-Csv -NoTypeInformation -Encoding UTF8 $out
Write-Host "saved $out"
Set-Mode "write-behind" | Out-Null
