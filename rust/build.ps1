# Builds the 32-bit release binaries and lays them out under dist/ with the
# names the picker, the updater script and the release archive expect:
# SAM.Picker.exe and SAM.Game.exe (Cargo does not allow dots in crate names).
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
Push-Location $root
try {
    cargo build --release
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    $out = Join-Path $root 'target\i686-pc-windows-msvc\release'
    $dist = Join-Path $root 'dist'
    New-Item -ItemType Directory -Force -Path $dist | Out-Null
    Copy-Item (Join-Path $out 'sam-picker.exe') (Join-Path $dist 'SAM.Picker.exe') -Force
    Copy-Item (Join-Path $out 'sam-game.exe') (Join-Path $dist 'SAM.Game.exe') -Force
    Write-Host "Built $dist\SAM.Picker.exe and $dist\SAM.Game.exe"
} finally {
    Pop-Location
}
