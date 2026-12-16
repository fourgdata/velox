# Records where Fervor's CPU time goes while the game runs, with the Tracy
# profiler's command-line tools, and writes a per-zone CSV next to this script.
#
# Use it with the PROFILING build of Fervor (fervor-tracy-*, made by the release
# workflow with its tracy input set; Builds tab of Fervor.exe), whose engine
# carries Tracy zones. A normal build gathers nothing.
#
#   1. Start the game from Fervor.exe and load into the world.
#   2. Run profile.cmd (beside this script, or Record a profile on the Builds
#      tab) and keep playing as you normally
#      would (drive through the city) until it says it is done.
#   3. Send back the files it names.
#
# Tracy 0.14.1 (the version the profiling build speaks) is downloaded once
# from github.com/wolfpld/tracy into tools\tracy and checked by SHA-256.
param(
    [int]$Seconds = 90,
    [switch]$Fine
)
$ErrorActionPreference = 'Stop'
$here = $PSScriptRoot
$tracyDir = Join-Path $here 'tracy'
$zipUrl = 'https://github.com/wolfpld/tracy/releases/download/v0.14.1/windows-0.14.1.zip'
$zipSha = 'F7499D74914AA3BA94A2C1CE72F36477D7B61D9D0F7C9790E05274C258C97FB5'

$capture = Join-Path $tracyDir 'tracy-capture.exe'
$csv = Join-Path $tracyDir 'tracy-csvexport.exe'
if (-not (Test-Path $capture) -or -not (Test-Path $csv)) {
    New-Item -ItemType Directory -Force $tracyDir | Out-Null
    $zip = Join-Path $tracyDir 'tracy.zip'
    Write-Host "downloading Tracy 0.14.1 tools..."
    Invoke-WebRequest -UseBasicParsing -Uri $zipUrl -OutFile $zip
    $got = (Get-FileHash $zip -Algorithm SHA256).Hash
    if ($got -ne $zipSha) { Remove-Item $zip; throw "Tracy download has SHA-256 $got, expected $zipSha" }
    Expand-Archive -Force $zip $tracyDir
    Remove-Item $zip
}

if (-not (Get-Process -Name fervor-engine, larp -ErrorAction SilentlyContinue)) {
    throw 'The game is not running: start it from Fervor.exe, load into the world, then run this again.'
}
if ($Fine) { Write-Warning 'LARP_TRACY_FINE is read when the game starts: set it in user.env before starting the game.' }

$stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
$trace = Join-Path $here "fervor-$stamp.tracy"
$zones = Join-Path $here "fervor-$stamp.zones.csv"
Write-Host "recording $Seconds s: keep playing (drive around the city) until this says it is done"
& $capture -a 127.0.0.1 -o $trace -s $Seconds -f
if ($LASTEXITCODE -ne 0) { throw "tracy-capture exited $LASTEXITCODE" }
& $csv $trace | Set-Content -Encoding utf8 $zones
if ($LASTEXITCODE -ne 0) { throw "tracy-csvexport exited $LASTEXITCODE" }
Write-Host ''
Write-Host 'done. Files:'
Write-Host "  $zones   (small: zone totals, send this)"
Write-Host "  $trace   (the whole recording, open it in tracy-profiler.exe)"
