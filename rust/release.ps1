# Builds the 32-bit release binaries, then packs the two assets the auto-update
# downloads from a GitHub release:
#   dist\SteamAchievementManager-<version>.zip          SAM.Picker.exe + SAM.Game.exe
#   dist\SteamAchievementManager-<version>.zip.sha256   "<sha256>  <zip name>"
# The version is the [workspace.package] version from Cargo.toml, the same one
# the picker shows and the updater compares against release tags.
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
Push-Location $root
try {
    & (Join-Path $root 'build.ps1')
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

    $inPackage = $false
    $version = $null
    foreach ($line in Get-Content -LiteralPath (Join-Path $root 'Cargo.toml')) {
        if ($line -match '^\s*\[(.+)\]\s*$') {
            $inPackage = ($Matches[1] -eq 'workspace.package')
            continue
        }
        if ($inPackage -and $line -match '^\s*version\s*=\s*"([^"]+)"') {
            $version = $Matches[1]
            break
        }
    }
    if (-not $version) { throw 'Could not read the [workspace.package] version from Cargo.toml.' }

    $dist = Join-Path $root 'dist'
    $exes = @('SAM.Picker.exe', 'SAM.Game.exe')
    foreach ($exe in $exes) {
        if (-not (Test-Path -LiteralPath (Join-Path $dist $exe))) {
            throw "Missing $exe in $dist."
        }
    }

    $name = "SteamAchievementManager-$version.zip"
    $zip = Join-Path $dist $name
    $checksumFile = "$zip.sha256"

    Add-Type -AssemblyName System.IO.Compression
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    # Stage the archive next to its final name, then publish it with one move:
    # an error while packing leaves the previous zip and checksum pair intact.
    $partial = "$zip.tmp"
    if (Test-Path -LiteralPath $partial) { Remove-Item -LiteralPath $partial -Force }
    try {
        $archive = [System.IO.Compression.ZipFile]::Open($partial, [System.IO.Compression.ZipArchiveMode]::Create)
        try {
            foreach ($exe in $exes) {
                [System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile(
                    $archive, (Join-Path $dist $exe), $exe,
                    [System.IO.Compression.CompressionLevel]::Optimal) | Out-Null
            }
        } finally {
            $archive.Dispose()
        }
        $hash = (Get-FileHash -LiteralPath $partial -Algorithm SHA256).Hash.ToLowerInvariant()
        Move-Item -LiteralPath $partial -Destination $zip -Force
    } finally {
        if (Test-Path -LiteralPath $partial) { Remove-Item -LiteralPath $partial -Force }
    }

    [System.IO.File]::WriteAllText($checksumFile, "$hash  $name", [System.Text.Encoding]::ASCII)
    Write-Host "Created $zip"
    Write-Host "Created $checksumFile (SHA-256 $hash)"
} finally {
    Pop-Location
}
