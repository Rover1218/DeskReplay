# Makes the portable copy: dist\DeskReplay-portable-x64.zip. It is the same program in a
# folder of its own; the file portable.txt beside it makes it keep its settings there too
# (see src\app\portable.rs).
#
#   powershell -ExecutionPolicy Bypass -File scripts\portable.ps1 -Program dist\store\DeskReplay.exe
param([Parameter(Mandatory)][string]$Program)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$dist = Join-Path $root 'dist'
$box = Join-Path $dist 'portable'
$zip = Join-Path $dist 'DeskReplay-portable-x64.zip'
if (Test-Path $box) { Remove-Item $box -Recurse -Force }
$folder = Join-Path $box 'DeskReplay'
New-Item -ItemType Directory -Force $folder | Out-Null
Copy-Item $Program (Join-Path $folder 'DeskReplay.exe')
$licences = 'LICENSE', 'THIRD-PARTY-NOTICES.txt' | ForEach-Object { [IO.File]::ReadAllText((Join-Path $root $_)) }
[IO.File]::WriteAllText((Join-Path $folder 'Licences.txt'), ($licences -join "`n"))
[IO.File]::WriteAllText((Join-Path $folder 'portable.txt'), @'
This file makes DeskReplay portable. Keep it beside DeskReplay.exe.

- Open DeskReplay.exe to start. Nothing is installed.
- The settings, the log and the replay are in the "data" folder, which comes at the first
  start. The replay writes to it all the time, so a normal drive is better than a USB stick.
- Your clips go to Videos\DeskReplay, or the folder you choose.
- Updates replace DeskReplay.exe here, after you click.
- To remove it: switch off "Start with Windows" if you had it on, quit DeskReplay from its
  icon next to the clock, and delete this folder.
'@)
Compress-Archive -Path $folder -DestinationPath $zip -Force
Remove-Item $box -Recurse -Force
Write-Host "Ready: $zip"
