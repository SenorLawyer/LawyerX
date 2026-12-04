<#
.SYNOPSIS
  Head-to-head benchmark: LawyerX against ShareX on this machine.

.DESCRIPTION
  Without -Run, only checks prerequisites and prints the plan. Nothing is started
  and no setting is changed.

  With -Run, it takes over every screen, the mouse and the keyboard for about four
  minutes. Run it only when nothing else is using the computer. It:

    1. Builds LawyerX and the timing harness in release mode, if needed.
    2. Times each app the same way: cold start to region overlay (the app ended before
       every run), idle memory and CPU, command to overlay, hotkey to overlay, and
       selection release to image on the clipboard; then disk size.
    3. Writes bench/results/compare-<date>.md and prints it.

  Both apps are timed by Windows, not by themselves. The harness takes "overlay
  visible" from the compositor's present timestamp, counting a frame only when the app
  under test owns the window shown on that monitor (so other apps redrawing a screen are
  not mistaken for the overlay), and "on clipboard" from the clipboard sequence number.

  Both run the same after-capture steps, ShareX's defaults: copy to the clipboard, save the
  file, show the notification (uploads blocked). LawyerX saves into its temporary folder.

  Safety:
  - ShareX runs with -sandbox (default settings, nothing saved to its configuration),
    so your ShareX settings, hotkeys and history are not read or changed.
  - Uploads are blocked for the whole run: HKCU\SOFTWARE\ShareX\DisableUpload is set
    to 1 and put back to its previous state afterwards, even if the script fails. The old
    value is written to bench/results first, so if the run is killed outright, the next run
    of this script (even a dry run) restores it.
  - Every ShareX command carries -sandbox, and the run stops rather than ever start ShareX
    on your own settings.
  - Screenshot files ShareX saves during the run are deleted afterwards.
  - LawyerX runs with its own temporary settings folder.
  - The clipboard is used (that is what is measured). It ends up holding a test capture.

.PARAMETER Run
  Actually run the benchmark.

.PARAMETER Runs
  Repetitions per measurement (default 15).

.PARAMETER ShareX
  Path to ShareX.exe (default: C:\Program Files\ShareX\ShareX.exe).
#>
param(
    [switch]$Run,
    [int]$Runs = 20,
    [int]$ColdRuns = 5,
    [string]$ShareX = 'C:\Program Files\ShareX\ShareX.exe',
    # 'ShareX' runs only ShareX's part (to redo it without timing LawyerX again).
    [string]$Only = ''
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$lawyerx = Join-Path $root 'target\release\lawyerx.exe'
$latency = Join-Path $root 'target\release\latency.exe'
$hotkey = 'ctrl+shift+alt+F9'

function Section($t) { Write-Host ''; Write-Host "== $t ==" -ForegroundColor Yellow }

# If an earlier run was killed before it could restore ShareX's upload setting, put it back now.
$marker = Join-Path $PSScriptRoot 'results\.sharex-upload-restore.json'
$regPath = 'HKCU:\SOFTWARE\ShareX'
function Restore-Upload($state) {
    if ($null -eq $state.value) { Remove-ItemProperty -Path $regPath -Name DisableUpload -ErrorAction SilentlyContinue } else { Set-ItemProperty -Path $regPath -Name DisableUpload -Value $state.value -ErrorAction SilentlyContinue }
    if (-not $state.hadKey) { Remove-Item -Path $regPath -Recurse -Force -ErrorAction SilentlyContinue }
}
if (Test-Path $marker) {
    Restore-Upload (Get-Content $marker -Raw | ConvertFrom-Json)
    Remove-Item $marker -Force
    Write-Host '  restored the ShareX upload setting left by an interrupted run' -ForegroundColor Cyan
}

# The screenshots folder ShareX uses, following its documented personal-folder rules.
function Get-ShareXScreenshots {
    $personal = $null
    foreach ($hive in 'HKCU:', 'HKLM:') { $v = (Get-ItemProperty "$hive\SOFTWARE\ShareX" -Name PersonalPath -ErrorAction SilentlyContinue).PersonalPath; if ($v) { $personal = $v; break } }
    $cfg = Join-Path ([Environment]::GetFolderPath('MyDocuments')) 'ShareX\PersonalPath.cfg'
    if (-not $personal -and (Test-Path $cfg)) { $personal = (Get-Content $cfg -Raw).Trim() }
    if (-not $personal) { $personal = Join-Path ([Environment]::GetFolderPath('MyDocuments')) 'ShareX' }
    Join-Path ([Environment]::ExpandEnvironmentVariables($personal)) 'Screenshots'
}

# ---------------------------------------------------------------- prerequisites
Section 'Checks'
$problems = @()
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) { $problems += 'cargo is not on PATH' }
if (-not (Test-Path $ShareX)) { $problems += "ShareX not found at $ShareX (pass -ShareX <path>)" } else { "ShareX: " + (Get-Item $ShareX).VersionInfo.ProductVersion }
if (Get-Process ShareX -ErrorAction SilentlyContinue) { $problems += 'ShareX is running. Quit it first, so the benchmark controls its settings' }
if (Get-Process lawyerx -ErrorAction SilentlyContinue) { $problems += 'LawyerX is running. Quit it first' }
# ShareX reads its policy values from both hives and the machine-wide one wins. A machine-wide
# DisableUpload=0 would override the per-user block this script relies on.
$hklm = (Get-ItemProperty 'HKLM:\SOFTWARE\ShareX' -Name DisableUpload -ErrorAction SilentlyContinue).DisableUpload
if ($null -ne $hklm -and $hklm -eq 0) { $problems += 'HKLM\SOFTWARE\ShareX\DisableUpload is 0, which would override the upload block; the ShareX part cannot be run safely' }
# Ask LawyerX's own tool: PowerShell is not DPI-aware and would report scaled sizes.
$lx = Join-Path $root 'target\release\lx.exe'
$screens = if (Test-Path $lx) { @(& $lx monitors) } else { @() }
"Monitors: {0}" -f $screens.Count; $screens | ForEach-Object { "  $_" }
$cpu = (Get-CimInstance Win32_Processor | Select-Object -First 1).Name.Trim(); $gpu = (Get-CimInstance Win32_VideoController | Where-Object { $_.CurrentHorizontalResolution } | Select-Object -First 1).Name
"Machine: $cpu, $gpu"
if ($problems) { $problems | ForEach-Object { Write-Host "  ! $_" -ForegroundColor Red } } else { '  all good' }

Section 'Plan'
@"
  LawyerX  smoke test x2 (aborts before ShareX if the harness sees nothing), launch->ready x10, cold start->overlay x$ColdRuns, idle 10 s, command->overlay x$Runs, hotkey->overlay x$Runs, release->clipboard x$Runs
  ShareX   cold start->overlay x$ColdRuns, idle 10 s, command->overlay x$Runs, hotkey (Ctrl+PrintScreen)->overlay x$Runs, release->clipboard x$Runs
  Both     after-capture steps: copy, save, notification (ShareX's defaults)
  Uploads blocked via HKCU\SOFTWARE\ShareX\DisableUpload during the run, restored after.
"@
if (-not $Run) {
    Write-Host ''
    Write-Host 'Dry run only. Re-run with -Run when nothing else is using the screens.' -ForegroundColor Cyan
    exit 0
}
if ($problems) { throw 'Fix the problems above first.' }

# ---------------------------------------------------------------- build
Section 'Build'
Push-Location $root
try {
    # cargo reports progress on stderr; with ErrorActionPreference=Stop, Windows PowerShell would treat that as fatal.
    $ErrorActionPreference = 'Continue'
    cargo build --release -p lawyerx -p latency 2>&1 | ForEach-Object { "$_" } | Select-String -Pattern 'Finished|error' | ForEach-Object { "  $_" }
    $built = $LASTEXITCODE
    $ErrorActionPreference = 'Stop'
    if ($built -ne 0) { throw "build failed (exit $built)" }
} finally { Pop-Location }

$report = [System.Collections.Generic.List[string]]::new()
$report.Add("# LawyerX vs ShareX, $(Get-Date -Format 'yyyy-MM-dd HH:mm')")
$report.Add('')
$report.Add("Machine: $cpu, $gpu, $($screens.Count) monitors ($(($screens -join '; '))). ShareX $((Get-Item $ShareX).VersionInfo.ProductVersion), LawyerX $((Get-Item $lawyerx).VersionInfo.ProductVersion).")
$report.Add('')
function Add-Block($title, $lines) { $report.Add("## $title"); $report.Add(''); $report.Add('```'); $lines | ForEach-Object { $report.Add("$_") }; $report.Add('```'); $report.Add('') }

# ---------------------------------------------------------------- safety
$hadKey = Test-Path $regPath
$oldDisable = if ($hadKey) { (Get-ItemProperty $regPath -Name DisableUpload -ErrorAction SilentlyContinue).DisableUpload } else { $null }
$shotsDir = Get-ShareXScreenshots
'  ShareX screenshots folder: ' + $shotsDir
$before = if (Test-Path $shotsDir) { Get-ChildItem $shotsDir -Recurse -File | ForEach-Object FullName } else { @() }
$benchHome = Join-Path ([IO.Path]::GetTempPath()) "lawyerx-bench-$PID"
New-Item -ItemType Directory -Force $benchHome | Out-Null

try {
    # Written first, so a killed run is undone by the next run of this script.
    New-Item -ItemType Directory -Force (Split-Path $marker) | Out-Null
    @{ hadKey = $hadKey; value = $oldDisable } | ConvertTo-Json | Set-Content $marker
    if (-not $hadKey) { New-Item -Path $regPath -Force | Out-Null }
    New-ItemProperty -Path $regPath -Name DisableUpload -Value 1 -PropertyType DWord -Force | Out-Null

    # ------------------------------------------------------------ LawyerX
    if ($Only -ne 'ShareX') {
    Section 'LawyerX'
    # ShareX's default after-capture steps (copy, save, notification), saved into the bench folder.
    $shotsLx = (Join-Path $benchHome 'shots') -replace '\\', '\\'
    @"
{ "hotkeys": { "region": "$hotkey", "fullscreen": "", "window": "", "palette": "", "record": "", "record_gif": "", "last_region": "" },
  "save_dir": "$shotsLx", "welcomed": true }
"@ | Set-Content (Join-Path $benchHome 'settings.json')
    $env:LAWYERX_HOME = $benchHome
    $log = Join-Path $benchHome 'logs\lawyerx.log'
    $starts = @()
    for ($i = 0; $i -lt 10; $i++) {
        if (Test-Path $log) { Remove-Item $log -Force }
        $t0 = [DateTime]::UtcNow; $p = Start-Process $lawyerx -PassThru
        $deadline = (Get-Date).AddSeconds(15)
        while (-not ((Test-Path $log) -and (Select-String -Path $log -Pattern 'ready in' -Quiet))) { if ((Get-Date) -gt $deadline) { throw 'LawyerX did not become ready within 15 s' }; Start-Sleep -Milliseconds 2 }
        $starts += [math]::Round(((Get-Item $log).LastWriteTimeUtc - $t0).TotalMilliseconds, 1)
        if ($i -lt 9) { & $lawyerx quit; $p.WaitForExit(5000) | Out-Null }
    }
    $sorted = $starts | Sort-Object
    $lxStart = "launch to ready (external): first $($starts[0]) ms, then median $($sorted[5]) ms (min $($sorted[0]), max $($sorted[-1]))"
    $lxStart
    # Smoke test: if the harness cannot see LawyerX's overlay, stop before ShareX is touched.
    $smoke = & $latency overlay --exe $lawyerx --arg region --dismiss-exe $lawyerx --dismiss-arg cancel --runs 2 --label smoke
    $smoke
    if (($smoke -join "`n") -match 'nothing appeared|no samples|error') { throw 'smoke test failed: the harness could not see the overlay. Nothing was run against ShareX.' }
    $lxIdle = & $latency proc lawyerx --idle 10
    $lxIdle
    $lxCmd = & $latency overlay --exe $lawyerx --arg region --dismiss-exe $lawyerx --dismiss-arg cancel --runs $Runs --label 'lawyerx region'
    $lxCmd
    $lxKey = & $latency overlay $hotkey --process lawyerx.exe --dismiss-exe $lawyerx --dismiss-arg cancel --runs $Runs --label "LawyerX hotkey $hotkey"
    $lxKey
    $lxClip = & $latency clipboard $hotkey --process lawyerx.exe --runs $Runs --label 'LawyerX'
    $lxClip
    $lxAfter = & $latency proc lawyerx --idle 5
    # Cold: LawyerX ended before each run; `lawyerx region` starts it and asks for the region.
    $lxCold = & $latency overlay --exe $lawyerx --arg region --cold --runs $ColdRuns --timeout 15000 --dismiss-exe $lawyerx --dismiss-arg cancel --label 'LawyerX cold start + region'
    $lxCold
    & $lawyerx quit; Start-Sleep -Milliseconds 500
    Add-Block 'LawyerX' (@($lxStart) + $lxCold + @($lxIdle) + $lxCmd + $lxKey + $lxClip + @("after the run: $lxAfter"))
    }

    # ------------------------------------------------------------ ShareX
    Section 'ShareX'
    # Cold: ShareX ended before each run; one command starts it and asks for a region capture.
    $cold = & $latency overlay --exe $ShareX --arg -sandbox --arg -RectangleRegion --cold --runs $ColdRuns --timeout 15000 --label 'ShareX cold start + region'
    $cold
    # The last cold run leaves ShareX running, warm, for the rest.
    Start-Sleep -Seconds 3
    $sxIdle = & $latency proc sharex --idle 10
    $sxIdle
    if (-not (Get-Process ShareX -ErrorAction SilentlyContinue)) { throw 'the sandboxed ShareX is not running; stopping rather than start ShareX with your own settings' }
    $sxCmd = & $latency overlay --exe $ShareX --arg -sandbox --arg -RectangleRegion --runs $Runs --label 'ShareX -RectangleRegion'
    $sxCmd
    # ShareX's default region hotkey, Ctrl+PrintScreen (PrintScreen alone is its full-screen capture).
    $sxKey = & $latency overlay ctrl+PrintScreen --process ShareX.exe --runs $Runs --label 'ShareX hotkey Ctrl+PrintScreen'
    $sxKey
    if (-not (Get-Process ShareX -ErrorAction SilentlyContinue)) { throw 'the sandboxed ShareX is not running; stopping rather than start ShareX with your own settings' }
    $sxClip = & $latency clipboard ctrl+PrintScreen --process ShareX.exe --runs $Runs --label 'ShareX'
    $sxClip
    $sxAfter = & $latency proc sharex --idle 5
    Get-Process ShareX -ErrorAction SilentlyContinue | Stop-Process -Force
    Add-Block 'ShareX' ($cold + @($sxIdle) + $sxCmd + $sxKey + $sxClip + @("after the run: $sxAfter"))

    # ------------------------------------------------------------ size on disk
    $lxSize = ((Get-Item $lawyerx).Length + (Get-Item (Join-Path $root 'target\release\lx.exe')).Length) / 1MB
    $sxSize = (Get-ChildItem (Split-Path $ShareX) -Recurse -File | Measure-Object Length -Sum).Sum / 1MB
    Add-Block 'Size on disk' @(("LawyerX: {0:N1} MB (lawyerx.exe and lx.exe, no runtime needed)" -f $lxSize), ("ShareX: {0:N1} MB (its install folder)" -f $sxSize))

    $report.Add('## Notes')
    $report.Add('')
    $report.Add('- Hotkey to overlay is the everyday path; both apps were driven by a real key press (SendInput). "Command to overlay" launches each app''s own command (`lawyerx region`, `ShareX -RectangleRegion`), so it also includes starting a process and handing the request to the running instance.')
    $report.Add('- "Cold start + region" ends the app first, so it includes the app starting. ShareX starts with -sandbox (its defaults, nothing saved).')
    $report.Add('- A frame counts as the overlay only when the app under test owns the window shown at that monitor''s centre, so other apps redrawing a monitor are not counted.')
    $report.Add('- Both ran the same after-capture steps (ShareX''s defaults): copy to the clipboard, save the file, show the notification. Uploads were blocked.')
    $report.Add("- The first press after idle is printed separately by the harness and left out of the statistics (not for cold runs, which are all cold).")
}
finally {
    # Restore first: nothing below may stop it from happening.
    try { Restore-Upload @{ hadKey = $hadKey; value = $oldDisable }; Remove-Item $marker -Force -ErrorAction SilentlyContinue } catch { Write-Host "  ! could not restore DisableUpload: $_" -ForegroundColor Red }
    try { Get-Process ShareX, lawyerx -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue } catch {}
    try { if (Test-Path $shotsDir) { Get-ChildItem $shotsDir -Recurse -File | Where-Object { $before -notcontains $_.FullName } | Remove-Item -Force -ErrorAction SilentlyContinue } } catch {}
    Remove-Item Env:LAWYERX_HOME -ErrorAction SilentlyContinue
    Remove-Item -Recurse -Force $benchHome -ErrorAction SilentlyContinue
    Write-Host '  restored ShareX upload setting and removed test files'
}
$out = Join-Path $root "bench\results\compare-$(Get-Date -Format 'yyyy-MM-dd-HHmm').md"
New-Item -ItemType Directory -Force (Split-Path $out) | Out-Null
$report | Set-Content $out
Section 'Report'
Get-Content $out
"`nSaved to $out"
