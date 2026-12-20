# Build a release binary for Windows and package it as a .zip archive and,
# when NSIS (makensis) is available, an installer .exe.
#
# Usage: scripts/ci/package-windows.ps1 [-Arch x64|arm64]
param(
    [ValidateSet("x64", "arm64")]
    [string]$Arch = "x64"
)

$ErrorActionPreference = "Stop"

$RootDir = (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path
Set-Location $RootDir

$Version = $env:CI_COMMIT_TAG
if (-not $Version) {
    $cargoToml = Get-Content "Cargo.toml" -Raw
    if ($cargoToml -match '(?m)^version\s*=\s*"([^"]+)"') {
        $Version = "v" + $Matches[1]
    }
    else {
        $Version = "v0.0.0"
    }
}
$NumericVersion = $Version.TrimStart("v")

switch ($Arch) {
    "x64" { $Target = "x86_64-pc-windows-msvc" }
    "arm64" { $Target = "aarch64-pc-windows-msvc" }
}

rustup target add $Target | Write-Host

cargo build --release --locked -p tabby-app --bin rabby-terminal --target $Target
if ($LASTEXITCODE -ne 0) {
    throw "cargo build failed"
}

$Binary = Join-Path $RootDir "target\$Target\release\rabby-terminal.exe"
if (-not (Test-Path $Binary)) {
    throw "Expected binary not found: $Binary"
}

$Dist = Join-Path $RootDir "dist"
New-Item -ItemType Directory -Force -Path $Dist | Out-Null

$Zip = Join-Path $Dist "rabby-terminal-windows-$Arch.zip"
if (Test-Path $Zip) {
    Remove-Item $Zip -Force
}
Compress-Archive -Path $Binary -DestinationPath $Zip -Force

$Nsis = Get-Command makensis -ErrorAction SilentlyContinue
if ($Nsis) {
    $Setup = Join-Path $Dist "rabby-terminal-windows-$Arch-setup.exe"
    if (Test-Path $Setup) {
        Remove-Item $Setup -Force
    }
    $NsiScript = Join-Path $RootDir "scripts\ci\windows-installer.nsi"
    $Icon = Join-Path $RootDir "assets\icons\app\icon.ico"
    & makensis "/DVERSION=$NumericVersion" "/DARCH=$Arch" "/DBINARY=$Binary" "/DICON=$Icon" "/DOUTFILE=$Setup" "$NsiScript"
    if ($LASTEXITCODE -ne 0) {
        throw "makensis failed"
    }
}
else {
    Write-Warning "makensis (NSIS) not found; skipping the installer .exe. Install NSIS (e.g. 'choco install nsis') on the runner to build it."
}

Get-ChildItem $Dist | Format-Table Name, Length