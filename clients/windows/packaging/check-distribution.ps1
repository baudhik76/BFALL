param([Parameter(Mandatory)] [string] $Distribution)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

$Dist = (Resolve-Path -LiteralPath $Distribution).Path
$SetupName = "BFALL-windows-x64-setup.exe"
$PortableName = "BFALL-windows-x64-portable.zip"
$Manifest = Get-Content -LiteralPath (Join-Path $Dist "SHA256SUMS")
foreach ($Name in @($SetupName, "BFALL-windows-x64.msi", $PortableName)) {
  $Hash = (Get-FileHash -LiteralPath (Join-Path $Dist $Name) -Algorithm SHA256).Hash.ToLowerInvariant()
  if ("$Hash  $Name" -cnotin $Manifest) { throw "checksum mismatch for $Name" }
}
if (@($Manifest).Count -ne 3) { throw "unexpected checksum manifest entries" }

function Test-Client([string] $Folder) {
  $Client = Join-Path $Folder "bin\bfall.exe"
  if ((Get-Item -LiteralPath $Client).VersionInfo.ProductName -cne "BFALL") {
    throw "BFALL is missing from the client metadata"
  }
  $Help = & $Client --help | Out-String
  if ($LASTEXITCODE -ne 0 -or $Help -notmatch "usage:") { throw "BFALL help failed: $Help" }
  $Brain = Join-Path $Folder "bin\bfall-brain.cmd"
  $Help = & $Brain --help | Out-String
  if ($LASTEXITCODE -ne 0 -or $Help -notmatch "usage:") { throw "BFALL brain help failed: $Help" }
}

$Work = Join-Path $env:RUNNER_TEMP ("bfall-" + [guid]::NewGuid())
New-Item -ItemType Directory -Path $Work | Out-Null
try {
  Expand-Archive -LiteralPath (Join-Path $Dist $PortableName) -DestinationPath $Work
  Test-Client $Work
} finally {
  $ResolvedWork = (Resolve-Path -LiteralPath $Work).Path
  $ExpectedRoot = (Resolve-Path -LiteralPath $env:RUNNER_TEMP).Path
  if ((Split-Path -Parent $ResolvedWork) -ne $ExpectedRoot) { throw "unexpected test directory" }
  Remove-Item -LiteralPath $ResolvedWork -Recurse -Force
}

$Setup = Join-Path $Dist $SetupName
$Install = Join-Path $env:ProgramFiles "BFALL"
$Shortcut = Join-Path $env:ProgramData "Microsoft\Windows\Start Menu\Programs\BFALL.lnk"
if ((Test-Path -LiteralPath $Install) -or (Test-Path -LiteralPath $Shortcut)) {
  throw "the setup test needs a clean machine"
}

function Invoke-Setup([string[]] $Arguments) {
  $Result = Start-Process -FilePath $Setup -ArgumentList $Arguments -Wait -PassThru
  if ($Result.ExitCode -notin @(0, 3010)) { throw "BFALL setup exited with $($Result.ExitCode)" }
}

Invoke-Setup @("/install", "/quiet", "/norestart")
try {
  Test-Client $Install
  if (-not (Test-Path -LiteralPath $Shortcut)) { throw "setup is missing the BFALL Start menu shortcut" }
} finally {
  Invoke-Setup @("/uninstall", "/quiet", "/norestart")
}
if ((Test-Path -LiteralPath $Install) -or (Test-Path -LiteralPath $Shortcut)) {
  throw "BFALL setup left files after uninstall"
}
