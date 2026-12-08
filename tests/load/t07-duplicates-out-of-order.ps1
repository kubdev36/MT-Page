# T07: every message sent 10 times in shuffled order -> stored once, one outbox event, newest wins.
param([int]$Count = 300, [int]$Rate = 200, [int]$Conversations = 10)
. "$PSScriptRoot\..\..\scripts\lib.ps1"
$run = New-RunId "t07"
Wait-Ready

Write-Step "T07 ${run}: $Count messages x10 sends, shuffled"
Invoke-Sim @("send", "--run", $run, "--count", $Count, "--dup-each", 9, "--shuffle", "--rate", $Rate, "--conversations", $Conversations) | Out-Null
Write-Result "T07" (Invoke-Sim @("verify", "--run", $run))
