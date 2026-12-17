# E2E cold start + search latency probe (the two user-facing timings the in-process benches
# cannot see: process start → first interactive frame, and keystroke → result refresh incl. UI).
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools\platform-probes\cold-start.ps1 -Exe dist\KwikPaste.exe [-Rounds 3] [-Keep]
#
# Prerequisites:
#   - KwikPaste.exe in selftest mode (KWIKPASTE_SELFTEST=1) with --selftest-platform/--selftest-ui-panel
#   - the probe data directory (com.library.kwikpaste.native-dev.selftest-platform\dev) seeded:
#     run tools\platform-probes\memory.ps1 first (it wipes and seeds that directory), or pass -NoSeed
#     if your own data is already there.
#   - an interactive desktop, input desktop available, user idle for -IdleSeconds (30 s default).
#
# What is measured:
#   1. cold start: fresh process, --selftest-platform --selftest-ui-panel --selftest-show, then
#      Stopwatch from CreateProcess-entry to the 'shown' probe event (panel shown + list first frame
#      submitted by the app). Rounds 3-10, median + min + max reported. The process is killed
#      between rounds so each round is a real cold start (OS file cache may keep the exe warm;
#      use -ColdCache to drop the standby list? not needed for the app-visible number).
#   2. search input latency: panel is shown, focus the search box (Ctrl+F), tap one letter at a
#      time (e.g. "h","t","t","p","s") and measure the time from Tap() to the probe event
#      'count' returned by --selftest-count (which awaits core.list_items, i.e. DB + presenter).
#      Requires no seeded history? works on whatever history is in the probe data directory.
param(
    [string]$Exe = '',
    [int]$Rounds = 3,
    [int]$IdleSeconds = 30,
    [string]$SearchLetters = 'https',
    [switch]$NoSeed,
    [switch]$Keep
)

. "$PSScriptRoot\common.ps1"

$Exe = Resolve-AppExe $Exe
$results = New-ResultDir 'cold-start'
$report = New-Object System.Collections.Generic.List[string]
function Note([string]$Line) { $report.Add($Line); Write-Host $Line }

Assert-Desktop -IdleSeconds $IdleSeconds -NeedsInput

$script:Run = 0
$pids = New-Object System.Collections.Generic.List[int]
function Start-PlatformApp([string]$Tag) {
    $script:Run++
    $dir = (New-Item -ItemType Directory -Force -Path (Join-Path $results "$Tag-$($script:Run)")).FullName
    $log = Join-Path $dir 'probe.jsonl'
    $stderr = Join-Path $dir 'app-stderr.txt'
    [Probe]::ResetLog()
    $script:ProbeEvents.Clear()
    $env:KWIKPASTE_SELFTEST = '1'
    $env:KWIKPASTE_PROBE_LOG = $log
    $sw = [Diagnostics.Stopwatch]::StartNew()
    $process = Start-Process -FilePath $Exe -ArgumentList @('--selftest-platform', '--selftest-ui-panel') -PassThru -RedirectStandardError $stderr -NoNewWindow
    $null = $process.Handle
    $script:ProbeLog = $log
    $script:SecondStderr = Join-Path $dir 'second-launch-stderr.txt'
    $pids.Add($process.Id)
    return [pscustomobject]@{ Process = $process; Log = $log; Stderr = $stderr; Stopwatch = $sw; Dir = $dir }
}

function Wait-FirstFrame($app, [int]$TimeoutMs = 15000, [switch]$Show) {
    # 'ready' means the core is up and the panel exists. With -Show, hand the running app a
    # --selftest-show command as soon as it is ready; 'shown' then comes after the panel is
    # shown and the first frame is rendered (the same event memory.ps1 waits for after showing).
    $ready = $null
    $shown = $null
    $showRequested = $false
    $watch = [Diagnostics.Stopwatch]::StartNew()
    while ($watch.ElapsedMilliseconds -lt $TimeoutMs) {
        Read-ProbeEvents
        foreach ($e in @($script:ProbeEvents)) {
            if ($e.event -eq 'ready' -and $null -eq $ready) {
                $ready = $e
                Note ("  ready at {0:N0} ms (pid {1}, hwnd 0x{2:X})" -f $app.Stopwatch.ElapsedMilliseconds, $e.pid, [long]$e.hwnd)
            }
            if ($e.event -eq 'shown' -and $null -eq $shown) { $shown = $e }
        }
        if ($Show -and $null -ne $ready -and -not $showRequested) {
            $showRequested = $true
            Send-ProbeCommand $Exe '--selftest-show'
        }
        if ($null -ne $shown) { break }
        [Probe]::Pump(2)
    }
    return $shown
}

try {
    if (-not $NoSeed) {
        if (-not (Test-Path (Join-Path $script:ProbeDataDir 'db\clipboard.db'))) {
            Note "probe data dir $script:ProbeDataDir is not seeded; run memory.ps1 first (or pass -NoSeed)."
            throw 'No probe history to search.'
        }
        Note "using existing probe data at $script:ProbeDataDir"
    }

    # ---- 1. cold start: fresh process → shown event ----
    Note "1. cold start (process start → first interactive frame), $Rounds rounds"
    $cold = New-Object System.Collections.Generic.List[double]
    for ($round = 1; $round -le $Rounds; $round++) {
        $app = Start-PlatformApp 'cold'
        $shown = Wait-FirstFrame $app 15000 -Show
        if ($null -eq $shown) { Note ("  round {0}: no shown event within 15 s" -f $round); Stop-ProbeApp $app $Exe; continue }
        $ms = $app.Stopwatch.Elapsed.TotalMilliseconds
        $cold.Add($ms)
        Note ("  round {0}: {1:N1} ms" -f $round, $ms)
        Stop-ProbeApp $app $Exe
        Start-Sleep -Milliseconds 300
    }
    if ($cold.Count -gt 0) {
        $sorted = $cold | Sort-Object
        $med = $sorted[[int]($sorted.Count / 2)]
        Note ("  cold start: n={0} min={1:N1} ms median={2:N1} ms max={3:N1} ms" -f $sorted.Count, $sorted[0], $med, $sorted[-1])
    }

    # ---- 2. (optional) search input latency via keystroke + --selftest-count ----
    # NOTE: this needs the probe form to take the foreground; the maintained end-to-end search
    # latency (keyword submit → results on screen) now lives in the list bench
    # (`--selftest-list-bench`, summary.txt "search input latency"), which works headless in CI.
    Note "2. search input latency (keystroke → list refresh via --selftest-count)"
    $app = Start-PlatformApp 'search'
    $shown = Wait-FirstFrame $app 15000 -Show
    if ($null -eq $shown) { throw 'The search round app did not show its panel.' }
    $panel = [IntPtr][long]$shown.hwnd
    $form = New-TargetForm
    # Focus the search box (default shortcut secondary-F, i.e. Ctrl+F on Windows).
    [Probe]::CtrlTap($form, $panel, 0x46)   # 'F'
    [Probe]::Pump(300)

    # Baseline: count round-trip with the panel idle (probe launch + core.list_items + event read).
    $baseSw = [Diagnostics.Stopwatch]::StartNew()
    Send-ProbeCommand $Exe '--selftest-count'
    $base = Wait-ProbeEvent 'count' 5000
    $baseMs = $baseSw.Elapsed.TotalMilliseconds
    Note ("  baseline --selftest-count: {0:N1} ms (total={1})" -f $baseMs, $(if ($null -ne $base) { $base.total } else { 'none' }))

    foreach ($ch in $SearchLetters.ToCharArray()) {
        $vk = [uint16][char]::ToUpper($ch)
        $sw = [Diagnostics.Stopwatch]::StartNew()
        [Probe]::Tap($form, $panel, $vk)
        Send-ProbeCommand $Exe '--selftest-count'
        $count = Wait-ProbeEvent 'count' 5000
        $ms = $sw.Elapsed.TotalMilliseconds
        if ($null -eq $count) { Note ("  '{0}': no count event" -f $ch); continue }
        $delta = $ms - $baseMs
        Note ("  type '{0}': {1:N1} ms (delta vs baseline {2:+0.0;-0.0} ms, total={3})" -f $ch, $ms, $delta, $count.total)
    }
    Stop-ProbeApp $app $Exe
    if ($null -ne $form) { $form.Close() }
} catch {
    Note "ERROR: $($_.Exception.Message)"
} finally {
    foreach ($procId in $pids) {
        try { $p = Get-Process -Id $procId -ErrorAction SilentlyContinue; if ($null -ne $p -and -not $p.HasExited) { $p.Kill() } } catch {}
    }
    if (-not $Keep -and (Test-Path $script:ProbeDataDir)) {
        # keep the seeded probe data: memory.ps1 seeds it and deletion is its job
    }
    $report | Set-Content (Join-Path $results 'summary.txt') -Encoding UTF8
    Write-Host "results: $results"
}
