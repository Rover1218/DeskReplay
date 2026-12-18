# Makes a release: raises the version, tests, builds, and makes both the Store's package and
# the setup file with its signed update.json, from one and the same program.
#
#   powershell -ExecutionPolicy Bypass -File scripts\release.ps1 -Version 1.0.1
#   ... the same with -Publish: also commits, tags, pushes and puts it on GitHub
#
# Write what is new in dist\release-notes.md first; {sha256} in it becomes the setup's. It
# needs the private key made by make-keys.ps1 and, for -Publish, the GitHub CLI (gh), signed
# in. Installed copies find the release within about an hour.
param(
    [Parameter(Mandatory)][ValidatePattern('^\d+\.\d+\.\d+$')][string]$Version,
    [string]$Keys,
    [string]$Gh = 'gh',
    [switch]$Publish
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot

function Step([string]$what, [scriptblock]$do) {
    Write-Host "== $what"
    & $do
    if ($LASTEXITCODE -ne 0) { throw "$what failed" }
}

Push-Location $root
try {
    $dist = Join-Path $root 'dist'
    $notes = Join-Path $dist 'release-notes.md'
    if (-not (Test-Path $notes)) { throw "Write $notes first" }
    if ($Publish) {
        if (git status --porcelain) { throw 'There are changes that are not committed' }
        if (git tag --list "v$Version") { throw "v$Version is there already" }
        Step 'GitHub' { & $Gh auth status }
    }
    # Only the package's own version, the first in the file.
    $toml = [IO.File]::ReadAllText("$root\Cargo.toml")
    $new = ([regex]'(?m)^version = "[^"]*"').Replace($toml, "version = `"$Version`"", 1)
    if ($new -ne $toml) { [IO.File]::WriteAllText("$root\Cargo.toml", $new) }

    # Tests and builds too.
    & (Join-Path $PSScriptRoot 'store.ps1')
    $setup = Join-Path $dist 'DeskReplay-Setup.exe'
    $offer = Join-Path $dist 'update.json'
    Copy-Item (Join-Path $dist 'store\DeskReplay.exe') $setup -Force
    # A copy that looks anywhere else would never hear of another release.
    $program = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($setup))
    if (-not $program.Contains('https://github.com/Rover1218/DeskReplay/releases/latest/download/')) {
        throw 'This program does not look for updates at GitHub'
    }
    $sign = @{ File = $setup; Version = $Version; Out = $offer }
    if ($Keys) { $sign.Keys = $Keys }
    & (Join-Path $PSScriptRoot 'sign-update.ps1') @sign
    $hash = (Get-FileHash $setup -Algorithm SHA256).Hash.ToLower()
    $text = Join-Path $dist 'release-notes-final.md'
    [IO.File]::WriteAllText($text, [IO.File]::ReadAllText($notes).Replace('{sha256}', $hash))
    Write-Host "Ready: $setup, $offer"

    if (-not $Publish) { return }
    if (git status --porcelain) {
        Step 'Commit' { git commit -q -m "chore: release $Version" -- Cargo.toml Cargo.lock }
    }
    Step 'Tag' { git tag "v$Version" }
    Step 'Push' { git push origin HEAD "v$Version" }
    # Both files at once: the newest release must never have one without the other.
    Step 'Release' { & $Gh release create "v$Version" $setup $offer --title "DeskReplay $Version" --notes-file $text --latest }
} finally { Pop-Location }
