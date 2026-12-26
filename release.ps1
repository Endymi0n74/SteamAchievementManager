# Builds the C# Release solution and packs the two release assets at the repository root:
#   SteamAchievementManager-<version>.zip          11 files: LICENSE.txt, the two
#                                                  executables, their .config files,
#                                                  SAM.API.dll and its five dependencies
#   SteamAchievementManager-<version>.zip.sha256   "<sha256>  <zip name>" (no newline)
# The version is read from SAM.Picker\SAM.Picker.csproj and checked against SAM.Game
# and SAM.API: it is the <Version> the assemblies report and the updater compares with
# release tags. Pass -OutputDirectory to write the pair somewhere else.
param(
    [string] $OutputDirectory = ''
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
if (-not $OutputDirectory) { $OutputDirectory = $root }
if (-not (Test-Path -LiteralPath $OutputDirectory)) {
    New-Item -ItemType Directory -Force -Path $OutputDirectory | Out-Null
}
# Resolve before Push-Location: .NET calls below use the process directory, not the
# PowerShell location, so a relative path would point to two different folders.
$OutputDirectory = (Resolve-Path -LiteralPath $OutputDirectory).Path
Push-Location $root
try {
    dotnet build SAM.sln -c Release
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

    function Read-Version([string] $project) {
        $path = Join-Path $root $project
        foreach ($line in Get-Content -LiteralPath $path) {
            if ($line -match '<Version>\s*([^<]+?)\s*</Version>') { return $Matches[1] }
        }
        throw "Could not read <Version> from $project."
    }
    $version = Read-Version 'SAM.Picker\SAM.Picker.csproj'
    foreach ($project in @('SAM.Game\SAM.Game.csproj', 'SAM.API\SAM.API.csproj')) {
        $other = Read-Version $project
        if ($other -ne $version) {
            throw "Version mismatch: SAM.Picker is $version but $project is $other."
        }
    }

    $upload = Join-Path $root 'upload'
    $license = Join-Path $root 'LICENSE.txt'
    if (-not (Test-Path -LiteralPath $license)) { throw 'Missing LICENSE.txt.' }
    $entries = [ordered]@{}
    $entries['LICENSE.txt'] = $license
    $files = Get-ChildItem -LiteralPath $upload -File |
        Where-Object { $_.Extension -in '.exe', '.dll', '.config' } |
        Sort-Object Name
    foreach ($file in $files) { $entries[$file.Name] = $file.FullName }
    foreach ($required in @('SAM.Picker.exe', 'SAM.Game.exe', 'SAM.API.dll')) {
        if (-not $entries.Contains($required)) { throw "Missing $required in $upload." }
    }

    $name = "SteamAchievementManager-$version.zip"
    $zip = Join-Path $OutputDirectory $name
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
            foreach ($entry in $entries.GetEnumerator()) {
                [System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile(
                    $archive, $entry.Value, $entry.Key,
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
