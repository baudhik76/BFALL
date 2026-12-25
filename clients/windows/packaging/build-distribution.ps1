param(
  [ValidatePattern('^\d+\.\d+\.\d+$')] [string] $Version = "0.3.1",
  [string] $HostPython = "python",
  [string] $WixVersion = "5.0.2"
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

$Here = $PSScriptRoot
$Build = Join-Path $Here "out"
$Dist = Join-Path $Build "distribution"
& (Join-Path $Here "build-msi.ps1") -Version $Version -HostPython $HostPython -WixVersion $WixVersion

$Msi = Join-Path $Build "BFALL-$Version-x64.msi"
$Root = (Resolve-Path -LiteralPath (Join-Path $Here "..\..\..")).Path
& $HostPython -I (Join-Path $Root "scripts\ci\check_msi.py") tables $Msi
if ($LASTEXITCODE -ne 0) { throw "BFALL MSI table validation failed" }

New-Item -ItemType Directory -Force -Path $Dist | Out-Null
$MsiName = "BFALL-windows-x64.msi"
$SetupName = "BFALL-windows-x64-setup.exe"
$PortableName = "BFALL-windows-x64-portable.zip"
Copy-Item -LiteralPath $Msi -Destination (Join-Path $Dist $MsiName)

$Wix = Join-Path $Build "tools\wix-$WixVersion\wix.exe"
$Bal = "WixToolset.Bal.wixext/$WixVersion"
$BalDll = Join-Path $Build ".wix/extensions/WixToolset.Bal.wixext/$WixVersion/wixext5/WixToolset.BootstrapperApplications.wixext.dll"
$License = Join-Path $Build "license.rtf"
$Icon = Join-Path $Here "BFALL.ico"
$Setup = Join-Path $Dist $SetupName
Push-Location -LiteralPath $Build
try {
  & $Wix extension add $Bal
  if ($LASTEXITCODE -ne 0) { throw "cannot add $Bal" }
  & $Wix build (Join-Path $Here "Setup.wxs") -arch x64 -ext $BalDll -d "Version=$Version" -d "MsiPath=$Msi" -d "IconPath=$Icon" -d "LicenseRtf=$License" -o $Setup
  if ($LASTEXITCODE -ne 0) { throw "BFALL setup build failed" }
} finally {
  Pop-Location
}

# Archive the exact MSI payload so the portable version ships the same runtime.
$Stage = Join-Path $Build "stage"
$Portable = Join-Path $Dist $PortableName
Add-Type -AssemblyName System.IO.Compression.FileSystem
if (Test-Path -LiteralPath $Portable) { Remove-Item -LiteralPath $Portable }
[IO.Compression.ZipFile]::CreateFromDirectory($Stage, $Portable, "Optimal", $false)

$Sums = foreach ($Name in @($SetupName, $MsiName, $PortableName)) {
  $Hash = (Get-FileHash -Algorithm SHA256 -LiteralPath (Join-Path $Dist $Name)).Hash.ToLowerInvariant()
  "$Hash  $Name"
}
[IO.File]::WriteAllText((Join-Path $Dist "SHA256SUMS"), ($Sums -join [char]10) + [char]10)
