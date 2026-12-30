# Copy the tested Windows preview pair to Cargo's development entry point.
# Never touch the product runtime, a running process or a profile.
[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
$project = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
$target = Join-Path $project 'target'
$preview = Join-Path $target 'rune-preview\debug'
$debugDir = Join-Path $target 'debug'
$null = New-Item -Path $debugDir -ItemType Directory -Force
foreach ($folder in @($target, (Join-Path $target 'rune-preview'), $preview, $debugDir)) {
    if ((Get-Item -LiteralPath $folder -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) {
        throw "Refusing to stage through a junction or symlink: $folder"
    }
}
# FileStream lifetime is the lock. Concurrent scripts must never interleave
# their two moves. The backup lives on the same volume as the mapped exe.
$lock = [IO.File]::Open((Join-Path $debugDir '.rune-sync-lock'), 'OpenOrCreate', 'ReadWrite', 'None')
try {
    $stamp = (Get-Date -Format 'yyyyMMdd-HHmmss') + '-' + [guid]::NewGuid().ToString('N')
    $backup = Join-Path $debugDir ".rune-previous-$stamp"
    $items = @()
    foreach ($name in @('xenterm-rdp.exe', 'xenterm.exe')) {
        $source = Join-Path $preview $name
        $dest = Join-Path $debugDir $name
        $hash = (Get-FileHash -LiteralPath $source -Algorithm SHA256).Hash
        $prior = $null
        if (Test-Path -LiteralPath $dest) {
            $file = Get-Item -LiteralPath $dest -Force
            if ($file.PSIsContainer -or ($file.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
                throw "Unexpected debug output: $dest"
            }
            $prior = (Get-FileHash -LiteralPath $dest -Algorithm SHA256).Hash
        }
        if ($prior -eq $hash) { continue }
        $items += [pscustomobject]@{
            Name = $name
            Source = $source
            Destination = $dest
            Staging = Join-Path $backup "$name.next"
            Original = Join-Path $backup $name
            Hash = $hash
            Prior = $prior
            Moved = $false
            Installed = $false
        }
    }
    if ($items.Count -eq 0) {
        Write-Output 'Both debug executables already match the preview.'
        return
    }
    $null = New-Item -ItemType Directory -Path $backup
    foreach ($item in $items) {
        [IO.File]::Copy($item.Source, $item.Staging, $false)
        if ((Get-FileHash -LiteralPath $item.Staging).Hash -ne $item.Hash) {
            throw "Incomplete staged copy of $($item.Name). Debug files were not changed."
        }
    }
    try {
        foreach ($item in $items) {
            if ($item.Prior) {
                if ((Get-FileHash -LiteralPath $item.Destination).Hash -ne $item.Prior) {
                    throw "Debug file changed while staging $($item.Name)."
                }
                # Windows may allow renaming a mapped image but disallow
                # writing to it. Never overwrite it or request process exit.
                [IO.File]::Move($item.Destination, $item.Original)
                $item.Moved = $true
            }
            [IO.File]::Move($item.Staging, $item.Destination)
            $item.Installed = $true
            if ((Get-FileHash -LiteralPath $item.Destination).Hash -ne $item.Hash) {
                throw "Hash mismatch after copying $($item.Name)."
            }
        }
    }
    catch {
        $failure = $_
        [array]::Reverse($items)
        foreach ($item in $items) {
            if ($item.Installed) { [IO.File]::Move($item.Destination, $item.Staging) }
            if ($item.Moved) { [IO.File]::Move($item.Original, $item.Destination) }
        }
        throw "Sync stopped. Previous files restored. Staged files are in $backup. $failure"
    }
    if ($items.Moved -contains $true) { Write-Output "Previous debug files retained in $backup" }
    $items | Select-Object Destination, Hash
}
finally {
    $lock.Dispose()
}
