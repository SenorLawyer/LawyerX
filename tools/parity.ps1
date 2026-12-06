<#
Writes docs/parity.md: everything ShareX 22.5 has (its windows, hotkey tasks, after capture and
after upload tasks; built-in upload destinations are listed as out of scope), read from its source in reference/sharex, each with
LawyerX's status. The statuses are kept below by hand as windows and features are ported.

  .\tools\parity.ps1
#>
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$ref = Join-Path $root 'reference\sharex'
if (-not (Test-Path $ref)) { throw "ShareX's source is not at reference\sharex (git worktree add --detach reference/sharex upstream/master)" }

# Status of each ShareX window in LawyerX: Ported (1:1 from the .axaml), Old (exists, classic look,
# not yet ported), Not needed (only ShareX's updater opens it; LawyerX has none), or Missing. Windows
# not listed are Missing.
$windows = @{
    'MainWindow' = 'Ported'
    'HotkeySettingsWindow' = 'Ported'
    'TaskSettingsWindow' = 'Ported'
    'ApplicationSettingsWindow' = 'Ported'
    'CustomUploaderSettingsWindow' = 'Ported'
    'HistoryWindow' = 'Ported'
    'ImageHistoryWindow' = 'Ported'
    'AboutWindow' = 'Ported'
    'NotificationWindow' = 'Ported'
    'AutoCaptureWindow' = 'Ported'
    'AfterCaptureWindow' = 'Ported'
    'ActionsToolbarWindow' = 'Ported'
    'ActionsToolbarEditorWindow' = 'Ported'
    'ScreenRecordWindow' = 'Ported'
    'ScreenRecorderBarWindow' = 'Ported'
    'ScreenColorPickerWindow' = 'Ported'
    'DebugLogWindow' = 'Ported'
    'DestinationSettingsWindow' = 'Ported'
    'TextUploadWindow' = 'Ported'
    'ResponseWindow' = 'Ported'
    'ParserSelectWindow' = 'Ported'
    'ShortenURLWindow' = 'Ported'
    'URLUploadWindow' = 'Ported'
    'ClipboardUploadWindow' = 'Ported'
    'DragDropUploadWindow' = 'Ported'
    'BeforeUploadWindow' = 'Ported'
    'AfterUploadWindow' = 'Ported'
    'MultiUploadConfirmationWindow' = 'Ported'
    'LargeFileUploadWarningWindow' = 'Ported'
    'FileExistWindow' = 'Ported'
    'ImageCombinerWindow' = 'Ported'
    'ImageSplitterWindow' = 'Ported'
    'ImageResizerWindow' = 'Ported'
    'ImageConverterWindow' = 'Ported'
    'ImageThumbnailerWindow' = 'Ported'
    'ImageWatermarkWindow' = 'Ported'
    'IconConverterWindow' = 'Ported'
    'ImageComparerWindow' = 'Ported'
    'QuickTaskMenuEditorWindow' = 'Ported'
    'StartScreenWindow' = 'Ported'
    'ImageEffectsWindow' = 'Ported'
    'ImageEffectPackagerWindow' = 'Ported'
    'ImageEffectsConfirmationWindow' = 'Ported'
    'MessageBox' = 'Ported'
    'ErrorWindow' = 'Ported'
    'ImageViewerWindow' = 'Ported'
    'ColorPickerWindow' = 'Ported'
    'PrintWindow' = 'Ported'
    'StatsWindow' = 'Ported'
    'DisplayDiagnosticsWindow' = 'Ported'
    'IconPackPromptWindow' = 'Ported'
    'DownloaderWindow' = 'Not needed'
    'UpdateMessageWindow' = 'Not needed'
    'RegionCaptureWindow' = 'Old'
    'EditorWindow' = 'Old'
    'ScrollingCaptureWindow' = 'Ported'
    'VideoConverterWindow' = 'Ported'
    'VideoThumbnailerWindow' = 'Ported'
    'FFmpegOptionsWindow' = 'Ported'
    'AnimatedGifMakerWindow' = 'Ported'
    'AnimatedGifTrimmerWindow' = 'Ported'
    'VideoPlayerWindow' = 'Ported'
    'VideoTrimmerWindow' = 'Ported'
    'ScrollingCaptureRegionWindow' = 'Ported'
    'PinToScreenWindow' = 'Ported'
    'PinToScreenOptionsWindow' = 'Ported'
    'PinToScreenStartupWindow' = 'Ported'
    'RulerWindow' = 'Ported'
    'BackgroundRemoverWindow' = 'Ported'
    'HashCheckerWindow' = 'Ported'
    'DirectoryIndexerWindow' = 'Ported'
    'ClipboardViewerWindow' = 'Ported'
    'MonitorTestWindow' = 'Ported'
    'NetworkMonitorWindow' = 'Ported'
    'InspectWindowWindow' = 'Ported'
    'InspectWindowPickerOverlay' = 'Ported'
    'BorderlessWindowWindow' = 'Ported'
    'ClassicRulerWindow' = 'Ported'
    'MetadataWindow' = 'Ported'
    'QRCodeWindow' = 'Ported'
    'OCRWindow' = 'Ported'
    'AnalyzeImageWindow' = 'Ported'
    'AnalyzeImageOptionsWindow' = 'Ported'
}
# Hotkey tasks LawyerX can run (HotkeyType names; jobs.rs Job::supported).
$jobs = 'FileUpload','ClipboardUpload','PrintScreen','ActiveWindow','CustomWindow','ActiveMonitor','RectangleRegion','RectangleTransparent','CustomRegion','LastRegion','ScrollingCapture','AutoCapture','ScreenRecorder','ScreenRecorderGIF','ScreenColorPicker','Ruler','PinToScreenFromScreen','PinToScreenFromFile','ImageEditor','StartAutoCapture','StopAutoCapture','ScreenRecorderActiveWindow','ScreenRecorderCustomRegion','StartScreenRecorder','ScreenRecorderGIFActiveWindow','ScreenRecorderGIFCustomRegion','StartScreenRecorderGIF','StopScreenRecording','PauseScreenRecording','AbortScreenRecording','PinToScreenFromClipboard','PinToScreenCloseAll','ActiveWindowTopMost','OCR','QRCode','QRCodeScanRegion','DisableHotkeys','OpenMainWindow','OpenScreenshotsFolder','OpenHistory','OpenImageHistory','ExitShareX','ToggleTrayMenu','ToggleActionsToolbar','FolderUpload','ClipboardUploadWithContentViewer','UploadText','UploadURL','DragDropUpload','ShortenURL','ImageCombiner','ImageSplitter','ImageResizer','ImageConverter','ImageThumbnailer','ImageWatermark','ImageComparer','IconConverter','VideoConverter','VideoThumbnailer','AnimatedGifTrimmer','VideoTrimmer','PinToScreen','BackgroundRemover','ImageEffects','ImageViewer','ColorPicker','HashCheck','IndexFolder','ClipboardViewer','MonitorTest','NetworkMonitor','InspectWindow','BorderlessWindow','ActiveWindowBorderless','ClassicRuler','Metadata','StripMetadata','QRCodeDecodeFromScreen','AnalyzeImage','ImageBeautifier','StopUploads','MouseHighlighter'
$after_capture = 'ShowAfterCaptureWindow','BeautifyImage','AnnotateImage','CopyImageToClipboard','PinToScreen','SaveImageToFile','SaveImageToFileWithDialog','SaveThumbnailImageToFile','PerformActions','CopyFileToClipboard','CopyFilePathToClipboard','CopyFolderPathToClipboard','ShowInExplorer','DoOCR','UploadImageToHost','DeleteFile','ShowBeforeUploadWindow','ShowQuickTaskMenu','AddImageEffects','SendImageToPrinter','AnalyzeImage','ScanQRCode'
$after_upload = 'CopyURLToClipboard','OpenURL','ShowAfterUploadWindow','UseURLShortener','ShareURL','ShowQRCode'
$destinations = 'CustomImageUploader','CustomTextUploader','CustomFileUploader'

function Enum-Members($name) {
    $hit = Get-ChildItem $ref -Recurse -Filter *.cs | Where-Object { $_.FullName -notmatch '\\(obj|bin)\\' } | Select-String -Pattern "public enum $name\b" -List | Select-Object -First 1
    if (-not $hit) { return @() }
    $lines = Get-Content $hit.Path
    $i = $hit.LineNumber
    $out = @()
    while ($lines[$i] -notmatch '^\s*\}') {
        if ($lines[$i] -match '^\s+(\w+)\s*(=|,|$)' -and $Matches[1] -ne 'None') { $out += $Matches[1] }
        $i++
    }
    $out
}

$sb = [System.Text.StringBuilder]::new()
[void]$sb.AppendLine('# Parity with ShareX 22.5')
[void]$sb.AppendLine('')
[void]$sb.AppendLine('Generated by `tools/parity.ps1` from ShareX''s source (reference/sharex). The goal: every item')
[void]$sb.AppendLine('Ported/Yes, and LawyerX at least five times as fast as ShareX on the timed actions (benchmarks.md).')
[void]$sb.AppendLine('')
$score = @()

# Windows.
$wins = Get-ChildItem $ref -Recurse -Filter *.axaml | Where-Object { $_.FullName -notmatch '\\(obj|bin)\\' -and (Select-String -Path $_.FullName -Pattern '^<Window\b|^<\w+:\w*Window\b' -Quiet) } | Sort-Object { $_.FullName }
$rows = foreach ($w in $wins) {
    $name = $w.BaseName
    $project = $w.FullName.Substring($ref.Length + 1).Split('\')[0]
    $status = if ($windows.ContainsKey($name)) { $windows[$name] } else { 'Missing' }
    [pscustomobject]@{ Name = $name; Project = $project; Status = $status }
}
$done = ($rows | Where-Object Status -eq 'Ported').Count
$score += "Windows: $done of $($rows.Count) ported, $(($rows | Where-Object Status -eq 'Old').Count) more exist in the old look"
[void]$sb.AppendLine("## Windows ($done of $($rows.Count) ported)")
[void]$sb.AppendLine('')
[void]$sb.AppendLine('| Window | ShareX project | LawyerX |')
[void]$sb.AppendLine('|---|---|---|')
foreach ($r in $rows) { [void]$sb.AppendLine("| $($r.Name) | $($r.Project) | $($r.Status) |") }
[void]$sb.AppendLine('')

function Section($title, $members, $have) {
    $yes = ($members | Where-Object { $have -contains $_ }).Count
    $script:score += "${title}: $yes of $($members.Count)"
    [void]$sb.AppendLine("## $title ($yes of $($members.Count))")
    [void]$sb.AppendLine('')
    [void]$sb.AppendLine(($members | ForEach-Object { if ($have -contains $_) { "- [x] $_" } else { "- [ ] $_" } }) -join "`n")
    [void]$sb.AppendLine('')
}
Section 'Hotkey tasks' (Enum-Members 'HotkeyType') $jobs
Section 'After capture tasks' (Enum-Members 'AfterCaptureTasks') $after_capture
Section 'After upload tasks' (Enum-Members 'AfterUploadTasks') $after_upload
# ShareX's built-in upload services (Imgur, Dropbox and the rest) are out of scope for good:
# LawyerX uploads through custom uploaders only. Listed for reference, not counted.
$dest = @(Enum-Members 'ImageDestination') + @(Enum-Members 'TextDestination') + @(Enum-Members 'FileDestination') + @(Enum-Members 'UrlShortenerType') + @(Enum-Members 'URLSharingServices') | Sort-Object -Unique
[void]$sb.AppendLine("## Upload destinations (out of scope)")
[void]$sb.AppendLine('')
[void]$sb.AppendLine("ShareX's built-in upload services are not ported, by decision. LawyerX uploads through custom uploaders ($($destinations -join ', ')), which work. The other $(($dest | Where-Object { $destinations -notcontains $_ }).Count) services are not counted toward the goal.")
[void]$sb.AppendLine('')

$summary = ($score | ForEach-Object { "- $_" }) -join "`n"
$text = $sb.ToString().Replace("## Windows", "## Summary`n`n$summary`n`n## Windows")
[IO.File]::WriteAllText((Join-Path $root 'docs\parity.md'), $text)
$score
