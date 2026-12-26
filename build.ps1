#requires -Version 5.1
[CmdletBinding()]
param(
    [string]$OutputDirectory,
    [string]$CacheDirectory,
    [string]$Python = 'python',
    [string]$MakeNsis = 'makensis',
    [switch]$Offline,
    [switch]$CliOnly,
    [switch]$Installer
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

if ($env:OS -ne 'Windows_NT' -or $env:PROCESSOR_ARCHITECTURE -ne 'AMD64') {
    throw 'Windows x64 und eine 64-Bit-PowerShell sind erforderlich.'
}
if ($CliOnly -and $Installer) {
    throw '-Installer setzt einen Build mit GUI voraus.'
}

function Invoke-Checked {
    param([string]$Program, [string[]]$Arguments)
    & $Program @Arguments
    if ($LASTEXITCODE -ne 0) {
        throw "$Program wurde mit Exitcode $LASTEXITCODE beendet."
    }
}

$workspace = Join-Path $PSScriptRoot 'windows'
$buildRoot = Join-Path $PSScriptRoot '.build/windows'
$triple = 'x86_64-pc-windows-msvc'

if (-not $OutputDirectory) {
    $id = [Guid]::NewGuid().ToString('N').Substring(0, 8)
    $OutputDirectory = Join-Path $buildRoot "output-$id"
}
if (-not $CacheDirectory) {
    $CacheDirectory = Join-Path $buildRoot 'tool-cache'
}
$OutputDirectory = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputDirectory)
$CacheDirectory = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($CacheDirectory)
if (Test-Path -LiteralPath $OutputDirectory) {
    throw "Ausgabeordner ist bereits belegt: $OutputDirectory"
}
$target = Join-Path $buildRoot 'cargo'
if ($env:CARGO_TARGET_DIR) {
    $target = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($env:CARGO_TARGET_DIR)
}

# Python und gegebenenfalls NSIS vor dem Rust-Build pruefen.
$pythonExe = (Get-Command $Python -CommandType Application -ErrorAction Stop).Source
Invoke-Checked $pythonExe @('-c', 'import sys; sys.exit(0 if sys.version_info >= (3, 11) else 1)')
$nsisExe = $null
if ($Installer) {
    $nsisExe = (Get-Command $MakeNsis -CommandType Application -ErrorAction Stop).Source
}

$cargoArgs = @(
    'build', '--manifest-path', (Join-Path $workspace 'Cargo.toml'),
    '--locked', '--release', '--target', $triple, '--target-dir', $target,
    '--package', 'hbk-cli', '--bin', 'kloeppler'
)
if (-not $CliOnly) {
    $cargoArgs += @('--package', 'hbk-desktop', '--bin', 'Hoerbuchkloeppler')
}
if ($Installer) {
    $cargoArgs += @('--package', 'hbk-update', '--bin', 'hbk-gui', '--bin', 'hbk-cli', '--bin', 'hbk-maintenance')
}

$prepareArgs = @(
    (Join-Path $workspace 'tools/prepare-tools.py'),
    '--cache', $CacheDirectory, '--output', $OutputDirectory
)
if ($Offline) {
    $cargoArgs += '--offline'
    $prepareArgs += '--offline'
}

Invoke-Checked 'cargo' $cargoArgs
Invoke-Checked $pythonExe $prepareArgs

$bin = Join-Path $target "$triple/release"
$cli = Join-Path $OutputDirectory 'kloeppler.exe'
Copy-Item -LiteralPath (Join-Path $bin 'kloeppler.exe') -Destination $cli

if (-not $CliOnly) {
    $gui = Join-Path $OutputDirectory 'Hoerbuchkloeppler.exe'
    Copy-Item -LiteralPath (Join-Path $bin 'Hoerbuchkloeppler.exe') -Destination $gui
    $loader = Join-Path $bin 'WebView2Loader.dll'
    if (Test-Path -LiteralPath $loader -PathType Leaf) {
        Copy-Item -LiteralPath $loader -Destination $OutputDirectory
    }
    $packageArgs = @(
        (Join-Path $workspace 'packaging/package.py'),
        '--gui', $gui, '--cli', $cli,
        '--tools', (Join-Path $OutputDirectory 'tools'),
        '--provenance', (Join-Path $OutputDirectory 'provenance.json'),
        '--licenses', (Join-Path $OutputDirectory 'licenses'),
        '--output', $OutputDirectory, '--check-runtime'
    )
    if ($Installer) {
        $packageArgs += @('--helpers', $bin, '--makensis', $nsisExe)
    }
    Invoke-Checked $pythonExe $packageArgs

    $version = (Get-Content -LiteralPath (Join-Path $PSScriptRoot 'VERSION') -Raw).Trim()
    Write-Output "ZIP=$(Join-Path $OutputDirectory "Hoerbuchkloeppler-$version-x64.zip")"
    if ($Installer) {
        Write-Output "INSTALLER=$(Join-Path $OutputDirectory "Hoerbuchkloeppler-$version-x64-Setup.exe")"
    }
}

Write-Output "BUILD_DIR=$OutputDirectory"
Write-Output "CLI=$cli"
