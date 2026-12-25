param(
    [string] $Version = "0.3.1"
)

$ErrorActionPreference = "Stop"
$Root = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$Stage = Join-Path $Root "clients\windows\packaging\out\stage"
$Portable = Join-Path $Root "out\BFALL-windows-x64-portable"
$Zip = Join-Path $Root "out\BFALL-windows-x64-portable.zip"

if (-not (Test-Path -LiteralPath $Stage)) {
    throw "Portable stage not found. Run clients/windows/packaging/build-msi.ps1 first."
}

New-Item -ItemType Directory -Force -Path (Join-Path $Root "out") | Out-Null
if (Test-Path -LiteralPath $Portable) { Remove-Item -LiteralPath $Portable -Recurse -Force }
if (Test-Path -LiteralPath $Zip) { Remove-Item -LiteralPath $Zip -Force }

Copy-Item -LiteralPath $Stage -Destination $Portable -Recurse
Compress-Archive -LiteralPath $Portable -DestinationPath $Zip

Write-Output $Zip
