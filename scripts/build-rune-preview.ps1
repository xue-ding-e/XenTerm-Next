# Build a development pair. Only -SyncDebug updates the Cargo debug entry point.
[CmdletBinding()]
param(
    [string] $Toolchain = '1.99.1-x86_64-pc-windows-msvc',
    [string] $MainBuildDir,
    [string] $RdpBuildDir,
    [string] $RdpCargoHome,
    [switch] $Offline,
    [switch] $SyncDebug
)
$ErrorActionPreference = 'Stop'
$project = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
$target = Join-Path $project 'target'
$preview = Join-Path $target 'rune-preview'
$outDir = Join-Path $preview 'debug'
if (!$MainBuildDir) { $MainBuildDir = $target }
if (!$RdpBuildDir) { $RdpBuildDir = Join-Path $target 'rdp-worker' }
$oldBuildDir = $env:CARGO_BUILD_BUILD_DIR
$oldHome = $env:CARGO_HOME
$oldBash = $env:XT_BASH
$extra = @('--locked')
if ($Offline) { $extra += '--offline' }
Push-Location -LiteralPath $project
try {
    if (!$env:XT_BASH) {
        $git = Get-Command git.exe -ErrorAction Stop
        $bash = Join-Path (Split-Path -Parent (Split-Path -Parent $git.Source)) 'bin\bash.exe'
        if (Test-Path -LiteralPath $bash -PathType Leaf) { $env:XT_BASH = $bash }
    }
    $env:CARGO_BUILD_BUILD_DIR = $MainBuildDir
    cargo "+$Toolchain" build @extra --features rune-ui,remote-mcp,remote-desktop --bin xenterm --target-dir $preview
    if ($LASTEXITCODE) { throw "XenTerm build failed ($LASTEXITCODE)" }

    $env:CARGO_BUILD_BUILD_DIR = $RdpBuildDir
    if ($RdpCargoHome) { $env:CARGO_HOME = $RdpCargoHome }
    cargo "+$Toolchain" build @extra --manifest-path tools/rdp-client/Cargo.toml --target-dir $RdpBuildDir
    if ($LASTEXITCODE) { throw "RDP companion build failed ($LASTEXITCODE)" }

    $worker = Join-Path $RdpBuildDir 'debug\xenterm-rdp.exe'
    $staged = Join-Path $outDir 'xenterm-rdp.exe'
    Copy-Item -LiteralPath $worker -Destination $staged -Force
    if ((Get-FileHash -LiteralPath $worker).Hash -ne (Get-FileHash -LiteralPath $staged).Hash) {
        throw 'RDP companion copy did not match the built file'
    }
    Copy-Item -LiteralPath 'LICENSE','THIRD_PARTY_NOTICES.md','Start-Rune-Preview.cmd' -Destination $outDir -Force
    $notices = Join-Path $outDir 'licenses'
    $null = New-Item -ItemType Directory -Path $notices -Force
    Get-ChildItem -LiteralPath (Join-Path $project 'licenses') -File | ForEach-Object {
        Copy-Item -LiteralPath $_.FullName -Destination $notices -Force
    }
    Get-Item -LiteralPath (Join-Path $outDir 'xenterm.exe'),$staged |
        Select-Object -Property FullName,Length,LastWriteTime
    if ($SyncDebug) {
        & (Join-Path $PSScriptRoot 'sync-rune-debug.ps1')
    }
}
finally {
    $env:CARGO_BUILD_BUILD_DIR = $oldBuildDir
    $env:CARGO_HOME = $oldHome
    $env:XT_BASH = $oldBash
    Pop-Location
}
