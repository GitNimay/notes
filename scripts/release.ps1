# Usage: scripts\release.ps1 0.3.0
# Bumps Cargo.toml and Cargo.lock, commits "Release vX.Y.Z", tags it and pushes both.
# The tag push starts .github/workflows/release.yml, which builds and publishes the release.
param([Parameter(Mandatory, Position = 0)][ValidatePattern('^\d+\.\d+\.\d+$')][string]$Version)
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot -Parent)
$tag = "v$Version"
if (git status --porcelain) { throw 'working tree not clean' }
if ((git rev-parse --abbrev-ref HEAD) -ne 'main') { throw 'not on main' }
if (git rev-parse -q --verify "refs/tags/$tag") { throw "$tag already exists" }
git pull --rebase -q
if ($LASTEXITCODE) { throw 'git pull failed' }

$path = Join-Path (Get-Location) 'Cargo.toml'
$text = [IO.File]::ReadAllText($path)
$new = [regex]::new('(?m)^version = ".*?"').Replace($text, "version = `"$Version`"", 1)
[IO.File]::WriteAllText($path, $new)   # no BOM, unlike Set-Content -Encoding utf8 on 5.1

cargo metadata --format-version 1 --no-deps | Out-Null   # refreshes the root version in Cargo.lock
if ($LASTEXITCODE) { throw 'cargo metadata failed' }
git add Cargo.toml Cargo.lock
git commit -m "Release $tag"
if ($LASTEXITCODE) { throw 'commit failed' }
git tag -a $tag -m "Notes $tag"
git push -q origin HEAD $tag   # -q: PS 5.1 treats git's stderr progress as an error
if ($LASTEXITCODE) { throw 'push failed' }
Write-Host "Pushed $tag. Watch: gh run watch"
