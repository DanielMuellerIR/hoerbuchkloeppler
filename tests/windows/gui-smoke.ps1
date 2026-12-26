#requires -Version 5.1
<#
.SYNOPSIS
Startet die echte GUI-EXE in einer entsperrten Windows-11-Sitzung.
.EXAMPLE
powershell.exe -NoProfile -File .\tests\windows\gui-smoke.ps1 -ExePath C:\Build\hoerbuchkloeppler.exe -EvidenceDir "$env:USERPROFILE\Testprotokolle\Hoerbuchkloeppler" -Screenshot
.DESCRIPTION
Prüft Startimport, Wiedergabe und Einstellungen per UI Automation.
Voraussetzungen sind ein separates Testprofil, WebView2 sowie die
von der App erwarteten Medienwerkzeuge. -Export prüft die M4B mit ffprobe.
-FfprobePath überschreibt die Suche neben der EXE und im PATH.
#>
[CmdletBinding(DefaultParameterSetName = 'Run')]
param(
    [Parameter(Mandatory, ParameterSetName = 'Run')][string]$ExePath,
    [Parameter(Mandatory, ParameterSetName = 'Run')][string]$EvidenceDir,
    [Parameter(ParameterSetName = 'Run')][ValidateRange(45, 600)][int]$TimeoutSeconds = 120,
    [Parameter()][switch]$Screenshot,
    [Parameter()][switch]$Export,
    [Parameter(ParameterSetName = 'Run')][string]$FfprobePath,
    [Parameter(ParameterSetName = 'Worker', DontShow)][string]$OutputPath,

    [Parameter(Mandatory, ParameterSetName = 'Worker', DontShow)][switch]$Worker,
    [Parameter(Mandatory, ParameterSetName = 'Worker', DontShow)][int]$AppId,
    [Parameter(Mandatory, ParameterSetName = 'Worker', DontShow)][long]$AppStartTicks,
    [Parameter(Mandatory, ParameterSetName = 'Worker', DontShow)][string]$RunDir
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if ($PSVersionTable.PSEdition -ne 'Desktop' -or
    -not [Environment]::UserInteractive -or [Diagnostics.Process]::GetCurrentProcess().SessionId -eq 0) {
    throw 'Windows PowerShell 5.1 in einer interaktiven Windows-Sitzung ist erforderlich.'
}

$fixtureNames = @('01 UIA Auftakt.wav', '02 UIA Fortsetzung.wav')

function Write-SilentWav([string]$Path) {
    $sampleRate = 16000
    $bytes = 2 * 10 * $sampleRate
    $writer = [IO.BinaryWriter]::new([IO.File]::Open($Path, [IO.FileMode]::CreateNew))
    try {
        $writer.Write([Text.Encoding]::ASCII.GetBytes('RIFF'))
        $writer.Write([uint32](36 + $bytes))
        $writer.Write([Text.Encoding]::ASCII.GetBytes('WAVEfmt '))
        $writer.Write([uint32]16)
        $writer.Write([uint16]1)
        $writer.Write([uint16]1)
        $writer.Write([uint32]$sampleRate)
        $writer.Write([uint32](2 * $sampleRate))
        $writer.Write([uint16]2)
        $writer.Write([uint16]16)
        $writer.Write([Text.Encoding]::ASCII.GetBytes('data'))
        $writer.Write([uint32]$bytes)
        $writer.Write([byte[]]::new($bytes))
    } finally { $writer.Dispose() }
}

function Assert-AppWindow {
    if ($script:app.HasExited -or $script:window -eq [IntPtr]::Zero) {
        throw 'Das Testfenster ist nicht mehr verfügbar.'
    }
    [uint32]$owner = 0
    $null = [HbkSmokeWindow]::GetWindowThreadProcessId($script:window, [ref]$owner)
    if ($owner -ne $script:app.Id) { throw 'Das Fenster gehört nicht zur gestarteten Testinstanz.' }
}

function Wait-For([string]$Description, [scriptblock]$Probe, [int]$Seconds = 12) {
    $clock = [Diagnostics.Stopwatch]::StartNew()
    while ($clock.Elapsed.TotalSeconds -lt $Seconds) {
        if ($script:app.HasExited) { throw 'Die Testinstanz wurde vorzeitig beendet.' }
        try {
            $result = & $Probe
            if ($result) { return $result }
        } catch [System.Windows.Automation.ElementNotAvailableException] {
            # Der WebView ersetzt bei Zustandswechseln einzelne UIA-Elemente.
        }
        Start-Sleep -Milliseconds 150
    }
    throw "Zeitlimit für $Description."
}

function Find-Control([string]$Name, [System.Windows.Automation.ControlType]$Type) {
    Assert-AppWindow
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($script:window)
    $nameCondition = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::NameProperty, $Name)
    $condition = $nameCondition
    if ($null -ne $Type) {
        $typeCondition = [System.Windows.Automation.PropertyCondition]::new(
            [System.Windows.Automation.AutomationElement]::ControlTypeProperty, $Type)
        $condition = [System.Windows.Automation.AndCondition]::new($nameCondition, $typeCondition)
    }
    $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $condition)
}

function Find-EnabledButton([string]$Name) {
    $button = Find-Control $Name ([System.Windows.Automation.ControlType]::Button)
    if ($null -ne $button -and $button.Current.IsEnabled -and -not $button.Current.IsOffscreen) {
        $button
    }
}

function Count-Chapters {
    Assert-AppWindow
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($script:window)
    $condition = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::NameProperty, 'Kapiteltitel')
    $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $condition).Count
}

function Invoke-Button([string]$Name) {
    $button = Wait-For "Schaltfläche [$Name]" { Find-EnabledButton $Name }
    $pattern = $null
    if (-not $button.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$pattern)) {
        throw "Die Schaltfläche [$Name] bietet kein InvokePattern an."
    }
    Assert-AppWindow
    $pattern.Invoke()
}

function Export-UiaTree([string]$Path) {
    Assert-AppWindow
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($script:window)
    $items = $root.FindAll([System.Windows.Automation.TreeScope]::Descendants,
        [System.Windows.Automation.Condition]::TrueCondition)
    $entries = for ($index = 0; $index -lt [Math]::Min($items.Count, 200); $index++) {
        $item = $items.Item($index)
        $current = $item.Current
        $pattern = $null
        [ordered]@{
            name = $current.Name
            type = $current.ControlType.ProgrammaticName
            class = $current.ClassName
            enabled = $current.IsEnabled
            offscreen = $current.IsOffscreen
            invoke = $item.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$pattern)
        }
    }
    [ordered]@{ count = $items.Count; elements = @($entries) } |
        ConvertTo-Json -Depth 4 | Set-Content -LiteralPath $Path -Encoding UTF8
}

function Save-WindowImage([string]$Path) {
    Assert-AppWindow
    $oldDpi = [HbkSmokeWindow]::SetThreadDpiAwarenessContext([IntPtr]::new(-4))
    try {
        $rect = [HbkSmokeWindow+Rect]::new()
        if (-not [HbkSmokeWindow]::GetWindowRect($script:window, [ref]$rect)) {
            return 'Fensterabmessungen konnten nicht bestimmt werden.'
        }
        $width = $rect.Right - $rect.Left
        $height = $rect.Bottom - $rect.Top
        if ($width -lt 100 -or $height -lt 100 -or $width -gt 8192 -or $height -gt 8192) {
            return "Fensterabmessungen ungeeignet ($width × $height)."
        }
        $bitmap = [System.Drawing.Bitmap]::new($width, $height)
        try {
            $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
            try {
                $dc = $graphics.GetHdc()
                try {
                    # PW_RENDERFULLCONTENT erfasst nur das eigene Fenster.
                    if (-not [HbkSmokeWindow]::PrintWindow($script:window, $dc, 2)) {
                        return 'PrintWindow konnte das Fenster nicht aufnehmen.'
                    }
                } finally { $graphics.ReleaseHdc($dc) }
            } finally { $graphics.Dispose() }
            $colors = [Collections.Generic.HashSet[int]]::new()
            for ($y = 1; $y -lt 10; $y++) {
                for ($x = 1; $x -lt 10; $x++) {
                    $color = $bitmap.GetPixel([int]([Math]::Floor($width * $x / 10)),
                        [int]([Math]::Floor($height * $y / 10)))
                    $null = $colors.Add($color.ToArgb())
                }
            }
            if ($colors.Count -le 2) { return 'PrintWindow lieferte eine fast einfarbige Aufnahme.' }
            $bitmap.Save($Path, [System.Drawing.Imaging.ImageFormat]::Png)
            return 'window.png gespeichert. Der WebView-Inhalt muss im Bild kontrolliert werden.'
        } finally { $bitmap.Dispose() }
    } finally {
        if ($oldDpi -ne [IntPtr]::Zero) { $null = [HbkSmokeWindow]::SetThreadDpiAwarenessContext($oldDpi) }
    }
}

function Find-SaveDialog {
    Assert-AppWindow
    foreach ($handle in [HbkSmokeWindow]::OwnedDialogs($script:window, [uint32]$script:app.Id)) {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($handle)
        $editType = [System.Windows.Automation.PropertyCondition]::new(
            [System.Windows.Automation.AutomationElement]::ControlTypeProperty,
            [System.Windows.Automation.ControlType]::Edit)
        $edits = $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $editType)
        $save = $null
        foreach ($name in @('Speichern', 'Save')) {
            $condition = [System.Windows.Automation.PropertyCondition]::new(
                [System.Windows.Automation.AutomationElement]::NameProperty, $name)
            $save = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $condition)
            if ($null -ne $save) { break }
        }
        if ($null -eq $save) { continue }
        foreach ($edit in $edits) {
            $current = $edit.Current
            if ($current.IsOffscreen -or -not $current.IsEnabled -or
                ($current.AutomationId -ne '1001' -and $current.Name -notmatch '^(Dateiname|File name)\s*:?$')) { continue }
            $value = $null
            $invoke = $null
            if ($edit.TryGetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern, [ref]$value) -and
                -not $value.Current.IsReadOnly -and
                $save.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$invoke)) {
                return @{ Value = $value; Save = $invoke }
            }
        }
        # Beim x64-WebView auf ARM64 liefert UIA für klassische Controls
        # mitunter lediglich „Pane“. Die Alternative bleibt auf den eigenen
        # Dialog, seine "Edit"-Klasse und genau den vorgeschlagenen Namen begrenzt.
        $all = $root.FindAll([System.Windows.Automation.TreeScope]::Descendants,
            [System.Windows.Automation.Condition]::TrueCondition)
        foreach ($item in $all) {
            if ($item.Current.ClassName -eq 'Edit' -and $item.Current.Name -eq 'Hoerbuch.m4b' -and
                $save.Current.ClassName -eq 'Button') {
                return @{ Native = $true; Dialog = $handle; Field = $item.Current.NativeWindowHandle;
                    Button = $save.Current.NativeWindowHandle }
            }
        }
    }
}

function Invoke-Export([string]$Path) {
    Invoke-Button 'Hörbuch erzeugen'
    $dialog = Wait-For 'nativen Speicherdialog mit beschreibbarem Dateinamen' { Find-SaveDialog } 25
    if ($dialog.ContainsKey('Native')) {
        Assert-AppWindow
        if (-not [HbkSmokeWindow]::SaveAs($dialog.Dialog, [IntPtr]$dialog.Field, [IntPtr]$dialog.Button, $Path)) {
            throw 'Der eigene Speicherdialog hat den Zielpfad nicht bestätigt.'
        }
    } else {
        $dialog.Value.SetValue($Path)
        if ($dialog.Value.Current.Value -ne $Path) { throw 'Der Speicherdialog übernahm den Testzielpfad nicht.' }
        $dialog.Save.Invoke()
    }
    $null = Wait-For 'Ausgabevorschau am Testziel' {
        $heading = Find-Control 'Ausgabevorschau' $null
        $target = Find-Control $Path $null
        if ($null -ne $heading -and $null -ne $target) { Find-EnabledButton 'Starten' }
    } 25
    Invoke-Button 'Starten'
    $null = Wait-For 'Exportabschluss' {
        $errorText = Find-Control 'Keine erfolgreiche Ausgabe' $null
        if ($null -ne $errorText) { throw 'Die Oberfläche meldet keine erfolgreiche Ausgabe.' }
        $success = Find-Control 'Alle Ausgaben erfolgreich' $null
        if ($null -ne $success -and (Test-Path -LiteralPath $Path -PathType Leaf)) { $true }
    } 80
    $null = Wait-For 'Explorer-Aktion für die M4B' {
        Find-EnabledButton ('Zielordner öffnen: ' + [IO.Path]::GetFileName($Path))
    }
}

function Test-ExportMedia([string]$Ffprobe, [string]$Path) {
    $arguments = '-v error -show_format -show_streams -show_chapters -of json "{0}"' -f $Path
    $start = [Diagnostics.ProcessStartInfo]::new($Ffprobe, $arguments)
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    $probe = [Diagnostics.Process]::Start($start)
    try {
        $stdout = $probe.StandardOutput.ReadToEndAsync()
        $stderr = $probe.StandardError.ReadToEndAsync()
        if (-not $probe.WaitForExit(15000) -or -not $stdout.Wait(2000) -or -not $stderr.Wait(2000)) {
            throw 'Zeitlimit für ffprobe.'
        }
        if ($probe.ExitCode -ne 0) { throw "ffprobe fehlgeschlagen: $($stderr.Result)" }
        $data = $stdout.Result | ConvertFrom-Json
        $audio = @($data.streams | Where-Object { $_.codec_type -eq 'audio' })
        $duration = [double]::Parse($data.format.duration, [Globalization.CultureInfo]::InvariantCulture)
        if ($audio.Count -ne 1 -or $audio[0].codec_name -ne 'aac' -or
            $data.format.format_name -notmatch '(^|,)mp4(,|$)' -or @($data.chapters).Count -ne 2 -or
            [Math]::Abs($duration - 20) -gt 0.5) {
            throw 'Die Ausgabe muss AAC im MP4-Container, zwei Kapitel und rund 20 Sekunden Dauer enthalten.'
        }
        return $stdout.Result
    } finally {
        try { Stop-OwnedProcess $probe } finally { $probe.Dispose() }
    }
}

function Invoke-Worker {
    Add-Type -AssemblyName UIAutomationClient
    Add-Type -AssemblyName UIAutomationTypes
    if ($Screenshot) { Add-Type -AssemblyName System.Drawing }
    Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class HbkSmokeWindow {
    private delegate bool EnumCallback(IntPtr window, IntPtr data);
    [DllImport("user32.dll")] private static extern bool EnumWindows(EnumCallback callback, IntPtr data);
    [DllImport("user32.dll")] private static extern IntPtr GetWindow(IntPtr window, uint command);
    [DllImport("user32.dll")] private static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll")] private static extern bool IsChild(IntPtr parent, IntPtr child);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] private static extern IntPtr SendMessageW(IntPtr window, uint message, IntPtr w, string text);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] private static extern IntPtr SendMessageW(IntPtr window, uint message, IntPtr w, System.Text.StringBuilder text);
    [DllImport("user32.dll")] private static extern bool PostMessageW(IntPtr window, uint message, IntPtr w, IntPtr l);
    public static bool SaveAs(IntPtr dialog, IntPtr field, IntPtr button, string path) {
        if (!IsChild(dialog,field) || !IsChild(dialog,button)) return false;
        SendMessageW(field, 12, IntPtr.Zero, path);
        var actual = new System.Text.StringBuilder(1024);
        SendMessageW(field, 13, new IntPtr(actual.Capacity), actual);
        return actual.ToString() == path && PostMessageW(button, 245, IntPtr.Zero, IntPtr.Zero);
    }
    public static IntPtr[] OwnedDialogs(IntPtr main, uint pid) {
        var result = new System.Collections.Generic.List<IntPtr>();
        EnumWindows(delegate (IntPtr window, IntPtr data) {
            uint ownerPid;
            GetWindowThreadProcessId(window, out ownerPid);
            if (ownerPid == pid && window != main && IsWindowVisible(window)) {
                for (IntPtr owner = GetWindow(window, 4); owner != IntPtr.Zero; owner = GetWindow(owner, 4)) {
                    if (owner == main) { result.Add(window); break; }
                }
            }
            return true;
        }, IntPtr.Zero);
        return result.ToArray();
    }
    [StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr window, out uint pid);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr window, out Rect rect);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr window, IntPtr dc, uint flags);
    [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
}
"@
    $script:app = [Diagnostics.Process]::GetProcessById($AppId)
    $script:window = [IntPtr]::Zero
    $report = [ordered]@{ pid = $AppId; hwnd = $null; steps = @(); screenshot = 'nicht angefordert'; error = $null }
    try {
        if ($script:app.StartTime.ToUniversalTime().Ticks -ne $AppStartTicks) {
            throw 'Die Prozess-ID gehört nicht mehr zur gestarteten Testinstanz.'
        }
        $script:window = Wait-For 'das Hauptfenster' {
            $script:app.Refresh()
            $handle = $script:app.MainWindowHandle
            if ($handle -ne [IntPtr]::Zero) { $handle }
        } 25
        Assert-AppWindow
        $report.hwnd = $script:window.ToInt64()
        $report.steps += 'Eigener Fenster-Handle bestätigt.'

        $null = Wait-For 'Startimport und sichtbare Kapitel' {
            $conflict = Find-Control 'Metadaten vervollständigen' $null
            $finish = Find-EnabledButton 'Fertig'
            if ($null -ne $conflict -and -not $conflict.Current.IsOffscreen -and $null -ne $finish) {
                Invoke-Button 'Fertig'
            }
            $first = Find-Control $fixtureNames[0] $null
            $second = Find-Control $fixtureNames[1] $null
            if ($null -ne $first -and $null -ne $second -and
                -not $first.Current.IsOffscreen -and -not $second.Current.IsOffscreen) {
                Find-EnabledButton 'Hörbuch erzeugen'
            }
        } 35
        $report.steps += 'Beide Startargumente erscheinen als sichtbare Kapitel. Export-Schaltfläche ist aktiv.'
        Export-UiaTree (Join-Path $RunDir 'window-uia.json')
        Invoke-Button 'Kapitel anhören'
        $null = Wait-For 'Wiedergabestatus' { Find-EnabledButton 'Wiedergabe anhalten' }
        Invoke-Button 'Wiedergabe anhalten'
        $null = Wait-For 'Rückkehr zur Wiedergabeaktion' {
            if ($null -eq (Find-EnabledButton 'Wiedergabe anhalten')) { Find-EnabledButton 'Kapitel anhören' }
        }
        $report.steps += 'Kapitel per UIA gestartet und angehalten.'

        Invoke-Button 'Kapitel anhören'
        Invoke-Button 'Teilen'
        $null = Wait-For 'geteiltes Kapitel' { (Count-Chapters) -eq 3 }
        Invoke-Button 'Rückgängig'
        $null = Wait-For 'zurückgenommene Teilung' { (Count-Chapters) -eq 2 }
        Invoke-Button 'Wiederholen'
        $null = Wait-For 'wiederhergestellte Teilung' { (Count-Chapters) -eq 3 }
        Invoke-Button 'Rückgängig'
        $null = Wait-For 'ursprüngliche Kapitel' { (Count-Chapters) -eq 2 }
        $report.steps[-1] += ' Teilung, Rückgängig und Wiederholen geprüft.'
        Invoke-Button 'Einstellungen'
        $null = Wait-For 'Einstellungsdialog und Abtastrate' {
            $heading = Find-Control 'Audio Kodierung' $null
            $sampleRate = Find-Control 'Abtastrate' $null
            if ($null -ne $heading -and -not $heading.Current.IsOffscreen -and
                $null -ne $sampleRate -and -not $sampleRate.Current.IsOffscreen) {
                Find-EnabledButton 'Abbrechen'
            }
        }
        foreach ($name in @('Schließen', 'Minimieren', 'Maximieren')) {
            $null = Wait-For "Fensteraktion im Einstellungsdialog: $name" { Find-EnabledButton $name }
        }
        Invoke-Button 'Abbrechen'
        $null = Wait-For 'Rückkehr aus Einstellungen' {
            $heading = Find-Control 'Audio Kodierung' $null
            if ($null -eq $heading -or $heading.Current.IsOffscreen) { Find-EnabledButton 'Hörbuch erzeugen' }
        }
        $report.steps += 'Einstellungsdialog geöffnet, Abtastrate geprüft und Dialog geschlossen.'
        if ($Export) {
            if (-not $OutputPath) { throw 'Der Exporttest benötigt einen temporären Zielpfad.' }
            Invoke-Export $OutputPath
            $report.steps += 'Export per nativem Speicherdialog und Ausgabevorschau abgeschlossen.'
        }
        if ($Screenshot) { $report.screenshot = Save-WindowImage (Join-Path $RunDir 'window.png') }
    } catch {
        $report.error = $_.Exception.Message
        if ($script:window -ne [IntPtr]::Zero) {
            try { Export-UiaTree (Join-Path $RunDir 'failure-uia.json') }
            catch { $report.error += " UIA-Diagnose fehlgeschlagen: $($_.Exception.Message)" }
        }
        throw
    } finally {
        $report | ConvertTo-Json -Depth 5 |
            Set-Content -LiteralPath (Join-Path $RunDir 'uia-result.json') -Encoding UTF8
        $script:app.Dispose()
    }
}

if ($Worker) {
    Invoke-Worker
    return
}

function Stop-OwnedProcess([Diagnostics.Process]$Process) {
    if ($null -eq $Process -or $Process.HasExited) { return }
    try { $Process.Kill() } catch [InvalidOperationException] { if (-not $Process.HasExited) { throw } }
    if (-not $Process.WaitForExit(5000)) { throw "Testprozess $($Process.Id) wurde nicht beendet." }
}

$exe = Get-Item -LiteralPath $ExePath
if ($exe.PSIsContainer -or $exe.Extension -ine '.exe') { throw 'ExePath muss auf die GUI-EXE zeigen.' }
$evidencePath = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($EvidenceDir)
$evidence = [IO.Directory]::CreateDirectory($evidencePath).FullName
$runId = 'uia-' + [DateTime]::UtcNow.ToString('yyyyMMddTHHmmssZ') + '-' + [Guid]::NewGuid().ToString('N')
$run = [IO.Directory]::CreateDirectory((Join-Path $evidence $runId)).FullName
$temp = Join-Path ([IO.Path]::GetTempPath()) "hbk-$runId"
$profile = Join-Path $temp 'profile'
$app = $null
$uia = $null
$summary = [ordered]@{
    utc = [DateTime]::UtcNow.ToString('o')
    binary = $exe.Name
    file_version = $exe.VersionInfo.FileVersion
    binary_sha256 = $null
    success = $false
    worker_exit = $null
    shutdown_forced = $null
    error = $null
    cleanup_errors = @()
}
try {
    $null = [IO.Directory]::CreateDirectory($profile)
    if ($Export) {
        if (-not $FfprobePath) {
            $adjacent = Join-Path $exe.DirectoryName 'tools\ffprobe.exe'
            if (Test-Path -LiteralPath $adjacent -PathType Leaf) { $FfprobePath = $adjacent }
            else { $FfprobePath = (Get-Command 'ffprobe.exe' -CommandType Application | Select-Object -First 1).Source }
        }
        $ffprobe = (Get-Item -LiteralPath $FfprobePath).FullName
        $output = Join-Path $temp 'UIA Prüfexport.m4b'
    }
    $summary.binary_sha256 = (Get-FileHash -LiteralPath $exe.FullName -Algorithm SHA256).Hash
    $sources = foreach ($name in $fixtureNames) {
        $path = Join-Path $temp $name
        Write-SilentWav $path
        '"' + $path + '"'
    }
    $start = [Diagnostics.ProcessStartInfo]::new($exe.FullName, ($sources -join ' '))
    $start.WorkingDirectory = $temp
    $start.UseShellExecute = $false
    $start.EnvironmentVariables['HBK_TEST_PROFILE'] = $profile
    $start.EnvironmentVariables['WEBVIEW2_USER_DATA_FOLDER'] = Join-Path $temp 'webview2'
    $app = [Diagnostics.Process]::Start($start)

    # Ein separater UIA-Prozess hält die Gesamtlaufzeit auch dann begrenzt,
    # wenn ein COM-Aufruf oder PrintWindow im Provider hängen bleibt.
    $arguments = ('-NoProfile -NonInteractive -STA -File "{0}" -Worker -AppId {1} -AppStartTicks {2} -RunDir "{3}"' -f
        $PSCommandPath, $app.Id, $app.StartTime.ToUniversalTime().Ticks, $run)
    if ($Screenshot) { $arguments += ' -Screenshot' }
    if ($Export) { $arguments += ' -Export -OutputPath "{0}"' -f $output }
    $workerStart = [Diagnostics.ProcessStartInfo]::new((Join-Path $PSHOME 'powershell.exe'), $arguments)
    $workerStart.UseShellExecute = $false
    $workerStart.CreateNoWindow = $true
    $uia = [Diagnostics.Process]::Start($workerStart)
    if (-not $uia.WaitForExit($TimeoutSeconds * 1000)) { throw "UIA-Gesamtzeitlimit von $TimeoutSeconds Sekunden erreicht." }
    $summary.worker_exit = $uia.ExitCode
    $resultPath = Join-Path $run 'uia-result.json'
    if (-not (Test-Path -LiteralPath $resultPath -PathType Leaf)) { throw 'Der UIA-Prozess schrieb keinen Prüfbeleg.' }
    $result = Get-Content -LiteralPath $resultPath -Raw | ConvertFrom-Json
    $expectedSteps = if ($Export) { 5 } else { 4 }
    if ($uia.ExitCode -ne 0 -or $result.error -or @($result.steps).Count -ne $expectedSteps) {
        throw "UIA-Prüfung fehlgeschlagen (Exit $($uia.ExitCode)). $($result.error)"
    }
    if ($Export) {
        Test-ExportMedia $ffprobe $output | Set-Content -LiteralPath (Join-Path $run 'ffprobe.json') -Encoding UTF8
    }
    $summary.success = $true
} catch {
    $summary.error = $_.Exception.Message
    throw
} finally {
    try { Stop-OwnedProcess $uia } catch { $summary.cleanup_errors += $_.Exception.Message }
    try {
        if ($null -ne $app -and -not $app.HasExited) {
            $graceful = $app.CloseMainWindow() -and $app.WaitForExit(3000)
            $summary.shutdown_forced = -not $graceful
        }
    } catch { $summary.cleanup_errors += $_.Exception.Message }
    try { Stop-OwnedProcess $app } catch { $summary.cleanup_errors += $_.Exception.Message }
    if ($null -ne $uia) { $uia.Dispose() }
    if ($null -ne $app) { $app.Dispose() }
    for ($attempt = 0; $attempt -lt 10; $attempt++) {
        try {
            if (Test-Path -LiteralPath $temp) { Remove-Item -LiteralPath $temp -Recurse -Force }
            break
        } catch {
            if ($attempt -eq 9) { $summary.cleanup_errors += "Temporärer Testordner blieb erhalten: $temp" }
            else { Start-Sleep -Milliseconds 250 }
        }
    }
    if ($summary.cleanup_errors.Count -ne 0) { $summary.success = $false }
    $summary | ConvertTo-Json -Depth 4 |
        Set-Content -LiteralPath (Join-Path $run 'result.json') -Encoding UTF8
    Write-Output "Prüfbelege: $run"
}
if ($summary.cleanup_errors.Count -ne 0) { throw ($summary.cleanup_errors -join [Environment]::NewLine) }
