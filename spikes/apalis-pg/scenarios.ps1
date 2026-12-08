# M0 crash scenarios for apalis-postgres. Uses hard kill (Stop-Process -Force), like SIGKILL.
# Usage: .\scenarios.ps1 s4a|s4b|s6
param([Parameter(Mandatory)][string]$Scenario)

$ErrorActionPreference = "Continue"
$exe  = (Resolve-Path "$PSScriptRoot\target\debug\apalis_pg_spike.exe").Path
$logs = "$PSScriptRoot\logs"
New-Item -ItemType Directory -Force $logs | Out-Null

function Start-Worker([string]$name, [string]$tag) {
    Start-Process -FilePath $exe -ArgumentList "worker", $name, "4" `
        -RedirectStandardOutput "$logs\$tag.log" -RedirectStandardError "$logs\$tag.err" `
        -PassThru -WindowStyle Hidden
}
function Show-Handler([string]$tag) {
    Select-String -Path "$logs\$tag.log" -Pattern "HANDLER" | ForEach-Object { "  [$tag] " + $_.Line }
    Select-String -Path "$logs\$tag.err" -Pattern "orphan" | ForEach-Object { "  [$tag] " + $_.Line }
}

& $exe setup | Out-Null
$suffix = Get-Random

switch ($Scenario) {
    "s4a" {
        "S4a: kill worker mid-job, restart with a NEW worker name"
        $a = Start-Worker "wA-$suffix" "s4a-A"; Start-Sleep 2
        & $exe push 1 "sleep:20000"; Start-Sleep 2
        "kill -9 worker A"; Stop-Process -Id $a.Id -Force
        & $exe status | Select-Object -First 2
        $b = Start-Worker "wB-$suffix" "s4a-B"
        & $exe wait-done 1 40
        Stop-Process -Id $b.Id -Force
        & $exe status | Select-Object -First 2
        Show-Handler "s4a-A"; Show-Handler "s4a-B"
    }
    "s4b" {
        "S4b: kill worker mid-job, restart with the SAME worker name"
        $a = Start-Worker "wA-$suffix" "s4b-A1"; Start-Sleep 2
        & $exe push 1 "sleep:20000"; Start-Sleep 2
        "kill -9 worker A"; Stop-Process -Id $a.Id -Force
        $a2 = Start-Worker "wA-$suffix" "s4b-A2"
        & $exe wait-done 1 40
        Stop-Process -Id $a2.Id -Force
        & $exe status | Select-Object -First 3
        Show-Handler "s4b-A1"; Show-Handler "s4b-A2"
    }
    "s6" {
        "S6: job runs 15s (> orphan timeout 6s) while its worker stays alive; a 2nd worker must not steal it"
        $a = Start-Worker "wA-$suffix" "s6-A"; Start-Sleep 2
        $b = Start-Worker "wB-$suffix" "s6-B"; Start-Sleep 1
        & $exe push 1 "sleep:15000"
        & $exe wait-done 1 40
        Stop-Process -Id $a.Id, $b.Id -Force
        & $exe status | Select-Object -First 2
        Show-Handler "s6-A"; Show-Handler "s6-B"
    }
}
