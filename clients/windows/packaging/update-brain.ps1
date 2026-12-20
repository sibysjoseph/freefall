<#
.SYNOPSIS
  Put this checkout's brain (src\freefall) and, optionally, a freshly built
  client into an installed Freefall, to test a branch without building an
  MSI.

.DESCRIPTION
  The MSI ships the brain as a package in its own Python:
  <install>\brain\python\Lib\site-packages\freefall. A client built from a
  branch talks to that brain, so a change on both sides (a new capability,
  a prompt change) only works once the brain is replaced too.

  This script stops Freefall (the client; its brain exits with it), keeps the
  installed brain once as freefall.before-update next to it, copies
  src\freefall over it, and checks that the installed Python imports it.
  With -Client it also copies that freefall-windows.exe into <install>\bin.
  Run it in an elevated PowerShell (Program Files needs it). Reinstalling the
  MSI puts the shipped files back; so does -Restore.

.EXAMPLE
  cargo build --release --manifest-path clients\Cargo.toml -p freefall-windows
  .\clients\windows\packaging\update-brain.ps1 -Client clients\target\release\freefall-windows.exe
#>
#requires -RunAsAdministrator
param(
  [string]$InstallDir = (Join-Path $env:ProgramFiles "Freefall"),
  [string]$Client = "",
  [switch]$Restore
)
$ErrorActionPreference = "Stop"
$Root = (Resolve-Path (Join-Path $PSScriptRoot "..\..\..")).Path
$Python = Join-Path $InstallDir "brain\python\python.exe"
$Site = Join-Path $InstallDir "brain\python\Lib\site-packages"
$Dest = Join-Path $Site "freefall"
$Backup = Join-Path $Site "freefall.before-update"
if (-not (Test-Path -LiteralPath $Python)) { throw "no installed Freefall brain at $Python" }
$Source = Join-Path $Root "src\freefall"
if (-not $Restore -and -not (Test-Path -LiteralPath (Join-Path $Source "__init__.py"))) {
  throw "run this from a Freefall checkout: $Source is missing"
}

# Files in use cannot be replaced: stop the client (the listener included);
# the brain it started exits when the client does.
Get-Process -Name "freefall-windows" -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Seconds 2

if ($Restore) {
  if (-not (Test-Path -LiteralPath $Backup)) { throw "nothing to restore: $Backup is missing" }
  Remove-Item -LiteralPath $Dest -Recurse -Force
  Move-Item -LiteralPath $Backup -Destination $Dest
  Write-Host "Restored the installed brain."
} else {
  if (-not (Test-Path -LiteralPath $Backup)) {
    Copy-Item -LiteralPath $Dest -Destination $Backup -Recurse
    Write-Host "Kept the installed brain as $Backup"
  }
  Remove-Item -LiteralPath $Dest -Recurse -Force
  Copy-Item -LiteralPath $Source -Destination $Dest -Recurse
  Get-ChildItem -LiteralPath $Dest -Recurse -Directory -Filter "__pycache__" | Remove-Item -Recurse -Force
  Write-Host "Copied $Source to $Dest"
}

if ($Client) {
  $Exe = (Resolve-Path -LiteralPath $Client).Path
  Copy-Item -LiteralPath $Exe -Destination (Join-Path $InstallDir "bin\freefall-windows.exe") -Force
  Write-Host "Copied $Exe to $(Join-Path $InstallDir 'bin')"
}

& $Python -I -B -c "import freefall.cli, freefall.brain.prompt; print('brain imports')"
if ($LASTEXITCODE -ne 0) { throw "the installed Python cannot import the brain; run with -Restore" }
Write-Host "Done. Start Freefall from the Start menu again."
