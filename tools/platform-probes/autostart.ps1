# Autostart and run-as-admin on the real machine, with the probe app's own task name only.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools\platform-probes\autostart.ps1 [-Exe <KwikPaste.exe>]
#
# The probe app (identity ...selftest-platform) uses the scheduled task name derived from its
# identifier; the official task KwikPasteAdmin and HKCU Run value KwikPaste belong to the installed
# app and must be untouched: the script reads them before and after and fails on any change.
# It never writes them. No input is injected; settings are changed through --selftest-settings.
#
# 1. general.autoStart on/off three times: the task with LogonTrigger and LeastPrivilege appears and
#    disappears with the setting (no HKCU Run value is written).
# 2. A restart with autoStart on recreates the task at startup; turning it off removes it again.
# 3. general.runAsAdmin on/off: the task uses HighestAvailable and no trigger; turning it off removes
#    it again. Both on: LogonTrigger + HighestAvailable.
# Any probe task left behind is removed at the end.
param(
    [string]$Exe = ''
)

. "$PSScriptRoot\common.ps1"
$Exe = Resolve-AppExe $Exe
$results = New-ResultDir 'autostart'
$report = New-Object System.Collections.Generic.List[string]
function Note([string]$Line) { $report.Add($Line); Write-Host $Line }
$failures = New-Object System.Collections.Generic.List[string]
function Check([string]$Name, [bool]$Passed, [string]$Detail = '') {
    Note ("  {0}: {1}{2}" -f $Name, $(if ($Passed) { 'ok' } else { 'FAIL' }), $(if ($Detail) { " ($Detail)" } else { '' }))
    if (-not $Passed) { $failures.Add($Name) }
}

$runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$officialName = 'KwikPaste'
$officialTask = 'KwikPasteAdmin'
$probeName = 'com.fastthree.kwikpaste.native-dev.selftest-platform'
$probeTask = "$probeName.admin"

function Get-Value([string]$Key, [string]$Name) {
    $item = Get-ItemProperty $Key -ErrorAction SilentlyContinue
    if ($null -eq $item) { return $null }
    $property = $item.PSObject.Properties[$Name]
    if ($null -eq $property) { return $null }
    return $property.Value
}
function Get-TaskXml([string]$Name) {
    # schtasks writes "not found" to stderr; with ErrorActionPreference Stop that would throw.
    $ErrorActionPreference = 'Continue'
    $xml = & schtasks /Query /TN $Name /XML 2>$null
    if ($LASTEXITCODE -ne 0) { return $null }
    return ($xml -join "`n")
}
function Get-OfficialState {
    $task = Get-TaskXml $officialTask
    return [pscustomobject]@{
        Run = Get-Value $runKey $officialName
        Task = if ($null -eq $task) { '<none>' } else { $task }
    }
}
function Set-Setting([string]$Json, [int]$WaitMs = 800) {
    Send-ProbeCommand $Exe "--selftest-settings=$Json"
    [Probe]::Pump($WaitMs)
}
function Remove-ProbeEntries {
    if ($null -ne (Get-TaskXml $probeTask)) { & schtasks /Delete /TN $probeTask /F | Out-Null }
}
function Assert-Task([string]$Xml, [bool]$Trigger, [string]$RunLevel) {
    if ($null -eq $Xml) { return $false }
    $command = [regex]::Escape("<Command>$Exe</Command>")
    $triggerOk = ($Xml -match '<LogonTrigger>') -eq $Trigger
    return $triggerOk -and $Xml -match "<RunLevel>$RunLevel</RunLevel>" -and $Xml -match $command -and $Xml -match '<Arguments>--kwikpaste-admin-restarted</Arguments>' -and $Xml -match '<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>'
}

$before = Get-OfficialState
Note "official before: Run '$($before.Run)', task $(if ($before.Task -eq '<none>') { 'absent' } else { 'present' })"
Remove-ProbeEntries

$app = $null
$script:Run = 0
function Start-AutostartApp {
    $script:Run++
    $dir = (New-Item -ItemType Directory -Force -Path (Join-Path $results "run$($script:Run)")).FullName
    return Start-ProbeApp $Exe $dir -KeepState
}
try {
    $app = Start-AutostartApp
    Note "probe app pid $($app.Process.Id); task '$probeTask'; exe '$Exe'"
    Set-Setting '{"general":{"autoStart":false,"runAsAdmin":false}}'

    Note '1. autoStart on/off x3'
    $count = @{ On = 0; Off = 0 }
    for ($round = 1; $round -le 3; $round++) {
        Set-Setting '{"general":{"autoStart":true}}'
        $xml = Get-TaskXml $probeTask
        if ((Assert-Task $xml $true 'LeastPrivilege') -and $null -eq (Get-Value $runKey $probeName)) { $count.On++ } else { Note "  on #${round}: $xml" }
        Set-Setting '{"general":{"autoStart":false}}'
        if ($null -eq (Get-TaskXml $probeTask)) { $count.Off++ } else { Note "  off #${round}: task still present" }
    }
    Check 'on: LogonTrigger + LeastPrivilege task written, no HKCU Run value' ($count.On -eq 3) "$($count.On)/3"
    Check 'off: task removed' ($count.Off -eq 3) "$($count.Off)/3"

    Note '2. startup sync'
    Set-Setting '{"general":{"autoStart":true}}'
    Stop-ProbeApp $app $Exe
    $app = $null
    Remove-ProbeEntries
    $app = Start-AutostartApp
    [Probe]::Pump(800)
    Check 'a restart with autoStart on recreates the task' (Assert-Task (Get-TaskXml $probeTask) $true 'LeastPrivilege')
    Set-Setting '{"general":{"autoStart":false}}'
    Check 'turned off again' ($null -eq (Get-TaskXml $probeTask))

    Note '3. runAsAdmin and both switches'
    Set-Setting '{"general":{"runAsAdmin":true}}' 3000
    $xml = Get-TaskXml $probeTask
    Check 'runAsAdmin on: HighestAvailable task without trigger' (Assert-Task $xml $false 'HighestAvailable')
    if ($null -ne $xml) { $xml | Set-Content (Join-Path $results 'probe-task.xml') -Encoding UTF8 }
    Set-Setting '{"general":{"autoStart":true}}'
    Check 'both on: LogonTrigger + HighestAvailable' (Assert-Task (Get-TaskXml $probeTask) $true 'HighestAvailable')
    Set-Setting '{"general":{"runAsAdmin":false}}'
    Check 'runAsAdmin off: back to LogonTrigger + LeastPrivilege' (Assert-Task (Get-TaskXml $probeTask) $true 'LeastPrivilege')
} catch {
    $failures.Add("ERROR: $($_.Exception.Message)")
    Note "ERROR: $($_.Exception.Message)"
} finally {
    # The settings persist in the probe's data directory: leave both off for the other probes.
    try { if ($null -ne $app -and -not $app.Process.HasExited) { Set-Setting '{"general":{"autoStart":false,"runAsAdmin":false}}' 3000 } } catch {}
    Stop-ProbeApp $app $Exe
    Remove-ProbeEntries
    $after = Get-OfficialState
    Note "official after:  Run '$($after.Run)', task $(if ($after.Task -eq '<none>') { 'absent' } else { 'present' })"
    Check 'official Run value and admin task unchanged' ($before.Run -eq $after.Run -and $before.Task -eq $after.Task)
    Check 'no probe task left' ($null -eq (Get-TaskXml $probeTask))
    $report | Set-Content (Join-Path $results 'summary.txt') -Encoding UTF8
    Write-Host "results: $results"
}

if ($failures.Count -gt 0) { Write-Host "FAILED: $($failures -join '; ')"; exit 1 }
Write-Host 'PASSED'
