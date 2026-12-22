# Build a release binary for Windows and package it as a .zip archive and,
# when Inno Setup (ISCC.exe) is available, an installer .exe.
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

cargo build --release --locked -p rabby-app --bin rabby-terminal --target $Target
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
$ZipItems = @(
    $Binary,
    (Join-Path $RootDir "LICENSE"),
    (Join-Path $RootDir "NOTICE"),
    (Join-Path $RootDir "THIRD-PARTY-LICENSES.md")
)
Compress-Archive -Path $ZipItems -DestinationPath $Zip -Force

function Find-Iscc {
    $command = Get-Command iscc -ErrorAction SilentlyContinue
    if ($command) { return $command.Source }
    $candidates = @(
        (Join-Path ${env:ProgramFiles(x86)} "Inno Setup 6\ISCC.exe"),
        (Join-Path $env:ProgramFiles "Inno Setup 6\ISCC.exe"),
        (Join-Path $env:LOCALAPPDATA "Programs\Inno Setup 6\ISCC.exe")
    )
    foreach ($candidate in $candidates) {
        if ($candidate -and (Test-Path $candidate)) { return $candidate }
    }
    return $null
}

$Iscc = Find-Iscc
if ($Iscc) {
    $SetupBase = "rabby-terminal-windows-$Arch-setup"
    $Setup = Join-Path $Dist "$SetupBase.exe"
    if (Test-Path $Setup) {
        Remove-Item $Setup -Force
    }
    $IssScript = Join-Path $RootDir "scripts\ci\windows-installer.iss"
    $Icon = Join-Path $RootDir "assets\icons\app\icon.ico"
    $License = Join-Path $RootDir "LICENSE"
    $Notice = Join-Path $RootDir "NOTICE"
    $ThirdParty = Join-Path $RootDir "THIRD-PARTY-LICENSES.md"
    $IsccArgs = @(
        "/Qp",
        "/O$Dist",
        "/F$SetupBase",
        "/DVERSION=$NumericVersion",
        "/DARCH=$Arch",
        "/DBINARY=$Binary",
        "/DICON=$Icon",
        "/DLICENSEFILE=$License",
        "/DNOTICEFILE=$Notice",
        "/DTHIRDPARTYFILE=$ThirdParty",
        $IssScript
    )
    & $Iscc @IsccArgs
    if ($LASTEXITCODE -ne 0) {
        throw "ISCC (Inno Setup) failed"
    }
}
else {
    Write-Warning "ISCC (Inno Setup) not found; skipping the installer .exe. Install Inno Setup 6 (e.g. 'winget install JRSoftware.InnoSetup') on the runner to build it."
}

Get-ChildItem $Dist | Format-Table Name, Length
