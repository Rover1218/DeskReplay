# Makes the package for the Microsoft Store: dist\DeskReplay-Store-<version>.msix.
# The Store signs it, so it isn't signed here and can't be opened as it is.
#
#   powershell -ExecutionPolicy Bypass -File scripts\store.ps1
#
# To try it on this PC (Windows' developer mode must be on; quit DeskReplay first):
#   Add-AppxPackage -Register dist\store\AppxManifest.xml
#   Get-AppxPackage Rover1218.DeskReplay | Remove-AppxPackage
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
# The owner's Rust; elsewhere the usual one is used.
if (Test-Path 'E:\Rust\cargo\bin') {
    $env:RUSTUP_HOME = 'E:\Rust\rustup'; $env:CARGO_HOME = 'E:\Rust\cargo'
    $env:Path = "E:\Rust\cargo\bin;$env:Path"
}
# The address for trying updates must never end up in what people get.
Remove-Item Env:DESKREPLAY_FEED -ErrorAction SilentlyContinue

function Step([string]$what, [scriptblock]$do) {
    Write-Host "== $what"
    & $do
    if ($LASTEXITCODE -ne 0) { throw "$what failed" }
}

# The newest Windows SDK with the packaging tools.
$kits = (Get-ItemProperty 'HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows Kits\Installed Roots' -ErrorAction SilentlyContinue).KitsRoot10
if (-not $kits) { throw 'Windows SDK not found' }
$bin = Get-ChildItem (Join-Path $kits 'bin') -Directory | Where-Object { Test-Path (Join-Path $_.FullName 'x64\makeappx.exe') } |
    Sort-Object { [version]$_.Name } -Descending | Select-Object -First 1
if (-not $bin) { throw 'makeappx.exe not found in the Windows SDK' }
$tools = Join-Path $bin.FullName 'x64'

Push-Location $root
try {
    Step 'Licences' { python scripts\notices.py --check }
    Step 'Tests' { cargo test --quiet }
    Step 'Build' { cargo build --release --bin deskreplay }

    $layout = Join-Path $root 'dist\store'
    if (Test-Path $layout) { Remove-Item $layout -Recurse -Force }
    New-Item -ItemType Directory -Force "$layout\Assets" | Out-Null
    $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }
    Copy-Item (Join-Path $target 'release\deskreplay.exe') "$layout\DeskReplay.exe"
    Copy-Item 'package\store\Assets\*' "$layout\Assets"
    Copy-Item 'LICENSE', 'THIRD-PARTY-NOTICES.txt' $layout
    $version = [regex]::Match([IO.File]::ReadAllText("$root\Cargo.toml"), '(?m)^version = "([^"]*)"').Groups[1].Value
    # The Store keeps the last number for itself: it must be 0.
    $manifest = [IO.File]::ReadAllText("$root\package\store\AppxManifest.xml")
    $new = $manifest.Replace('Version="0.0.0.0"', "Version=`"$version.0`"")
    if ($new -eq $manifest) { throw 'No version to fill in' }
    [IO.File]::WriteAllText("$layout\AppxManifest.xml", $new)

    # Which logo belongs to which size.
    $config = Join-Path $root 'dist\priconfig.xml'
    Step 'Logos' { & "$tools\makepri.exe" createconfig /cf $config /dq en-US /o | Out-Null }
    # All in one file: the separate ones it makes by itself only count in a bundle.
    $xml = [xml](Get-Content $config -Raw)
    $split = $xml.resources.SelectSingleNode('packaging')
    if ($split) { [void]$xml.resources.RemoveChild($split); $xml.Save($config) }
    Step 'Index' { & "$tools\makepri.exe" new /pr $layout /cf $config /mn "$layout\AppxManifest.xml" /of "$layout\resources.pri" /o | Out-Null }
    Remove-Item $config
    $out = Join-Path $root "dist\DeskReplay-Store-$version.msix"
    Step 'Package' { & "$tools\makeappx.exe" pack /d $layout /p $out /o | Out-Null }
    Write-Host "Ready: $out"
} finally { Pop-Location }
