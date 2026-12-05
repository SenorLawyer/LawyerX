<#
Builds a portable LawyerX package: dist\LawyerX-<label>-windows-x64.zip containing
lawyerx.exe, lx.exe, README.md and LICENSE, and dist\SHA256SUMS.txt listing its hash (the
updater refuses a download that does not match it).

-Label names the package (default: the program's version); CI's development builds use
dev-<commit>.

Unzip anywhere and run lawyerx.exe, or run `lawyerx.exe --install` to install it for the current
user (Start menu, Windows' installed apps). To keep settings and history next to the program
(a USB stick, for example), create an empty folder named `data` beside lawyerx.exe.
#>
param([string]$Label = '')
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
Push-Location $root
try {
    # The dist profile: the whole program optimised as one unit (Cargo.toml), 9% smaller.
    cargo build --profile dist --locked -p lawyerx
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed ($LASTEXITCODE)" }
    if (-not $Label) { $Label = (Get-Item target\dist\lawyerx.exe).VersionInfo.ProductVersion }
    $stage = Join-Path ([IO.Path]::GetTempPath()) "lawyerx-package-$PID"
    New-Item -ItemType Directory -Force "$stage\LawyerX" | Out-Null
    Copy-Item target\dist\lawyerx.exe, target\dist\lx.exe, README.md, LICENSE "$stage\LawyerX"
    if (Test-Path dist) { Remove-Item -Recurse -Force dist }
    New-Item -ItemType Directory -Force dist | Out-Null
    $name = "LawyerX-$Label-windows-x64.zip"
    $zip = Join-Path $root "dist\$name"
    Compress-Archive -Path "$stage\LawyerX" -DestinationPath $zip
    Remove-Item -Recurse -Force $stage
    $hash = (Get-FileHash $zip -Algorithm SHA256).Hash.ToLower()
    # sha256sum's format, so `sha256sum -c SHA256SUMS.txt` checks it too.
    [IO.File]::WriteAllText((Join-Path $root 'dist\SHA256SUMS.txt'), "$hash  $name`n")
    "{0}  ({1:N1} MB)" -f $zip, ((Get-Item $zip).Length / 1MB)
    "SHA-256 $hash"
} finally { Pop-Location }
