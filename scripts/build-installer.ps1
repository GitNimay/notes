# Builds the release exe and the installer: dist\Notes-Setup-<version>.exe
# Needs Inno Setup 6 (winget install -e --id JRSoftware.InnoSetup).
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot -Parent)

$version = (Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
$iscc = @(
    "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
    "$env:ProgramFiles\Inno Setup 6\ISCC.exe",
    "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"
) | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $iscc) { throw 'Inno Setup 6 not found. Run: winget install -e --id JRSoftware.InnoSetup' }

cargo build --release --locked
if ($LASTEXITCODE) { throw 'cargo build failed' }
& $iscc "/DMyAppVersion=$version" installer\notes.iss
if ($LASTEXITCODE) { throw 'ISCC failed' }
Write-Host "Built dist\Notes-Setup-$version.exe"
