# Once for the whole project: the key that updates are signed with. It is kept OUTSIDE the
# repository (a DeskReplay-Keys folder next to it). Never publish it, and keep a copy
# where only you can open it: without it, installed copies can't be updated any more, and
# whoever has it can sign updates.
#
#   powershell -ExecutionPolicy Bypass -File scripts\make-keys.ps1
#
# A key that is there already stays. Writes its public half, which the app checks updates
# with, to res\update-key.txt.
param([string]$Keys = (Join-Path (Split-Path (Split-Path $PSScriptRoot)) 'DeskReplay-Keys'))
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
New-Item -ItemType Directory -Force $Keys, (Join-Path $root 'res') | Out-Null
# Only for this person, the administrators and Windows itself.
icacls $Keys /inheritance:r /grant:r "*$([Security.Principal.WindowsIdentity]::GetCurrent().User):(OI)(CI)F" '*S-1-5-32-544:(OI)(CI)F' '*S-1-5-18:(OI)(CI)F' | Out-Null
if ($LASTEXITCODE -ne 0) { throw "$Keys could not be kept from others" }

# ECDSA P-256.
$file = Join-Path $Keys 'update-key.txt'
if (-not (Test-Path $file)) {
    $p = New-Object Security.Cryptography.CngKeyCreationParameters
    $p.ExportPolicy = [Security.Cryptography.CngExportPolicies]::AllowPlaintextExport
    # Without a name, so Windows doesn't keep it as well; $null would become an empty name.
    $new = [Security.Cryptography.CngKey]::Create([Security.Cryptography.CngAlgorithm]::ECDsaP256, [NullString]::Value, $p)
    [IO.File]::WriteAllText($file, [Convert]::ToBase64String($new.Export([Security.Cryptography.CngKeyBlobFormat]::EccPrivateBlob)))
}
$key = [Security.Cryptography.CngKey]::Import([Convert]::FromBase64String([IO.File]::ReadAllText($file)), [Security.Cryptography.CngKeyBlobFormat]::EccPrivateBlob)
# Without the blob's 8-byte header: X and Y.
$public = $key.Export([Security.Cryptography.CngKeyBlobFormat]::EccPublicBlob)[8..71]
[IO.File]::WriteAllText((Join-Path $root 'res\update-key.txt'), (($public | ForEach-Object { $_.ToString('x2') }) -join ''))
"The key is in $Keys, its public half in res\update-key.txt."
