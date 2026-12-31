param(
    [string]$Version = "",
    [string]$ReleaseDir = "",
    [string]$OutputDir = "dist"
)

$ErrorActionPreference = "Stop"

$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path

if (-not $Version) {
    $cargoToml = Get-Content (Join-Path $RepoRoot "Cargo.toml") -Raw
    if ($cargoToml -match '(?ms)^\[workspace\.package\].*?^version\s*=\s*"([^"]+)"') {
        $Version = $Matches[1]
    } else {
        throw "Could not determine version from Cargo.toml [workspace.package]."
    }
}

if (-not $ReleaseDir) {
    $candidates = @()
    if ($env:CARGO_TARGET_DIR) {
        $candidates += (Join-Path $env:CARGO_TARGET_DIR "release")
    }
    $candidates += "D:\.cargo-target\release"
    $candidates += (Join-Path $RepoRoot "target\release")
    foreach ($candidate in $candidates) {
        if (Test-Path (Join-Path $candidate "pet-daemon.exe")) {
            $ReleaseDir = $candidate
            break
        }
    }
    if (-not $ReleaseDir) {
        throw "Could not find release binaries. Pass -ReleaseDir explicitly."
    }
}

$ReleaseDir = (Resolve-Path $ReleaseDir).Path
if (-not [System.IO.Path]::IsPathRooted($OutputDir)) {
    $OutputDir = Join-Path $RepoRoot $OutputDir
}
New-Item -ItemType Directory -Force -Path $OutputDir | Out-Null
$OutputDir = (Resolve-Path $OutputDir).Path

$required = @(
    (Join-Path $ReleaseDir "pet-daemon.exe"),
    (Join-Path $ReleaseDir "pet-settings.exe"),
    (Join-Path $RepoRoot "assets\default-pet\noctis.petpack"),
    (Join-Path $RepoRoot "assets\packs\selene.petpack")
)
foreach ($file in $required) {
    if (-not (Test-Path $file -PathType Leaf)) {
        throw "Missing required input file: $file"
    }
}

$isccPaths = @(
    (Get-Command iscc.exe -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Source -ErrorAction SilentlyContinue),
    "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
    "${env:ProgramFiles}\Inno Setup 6\ISCC.exe",
    "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"
) | Where-Object { $_ -and (Test-Path $_ -PathType Leaf) } | Select-Object -Unique

if (-not $isccPaths) {
    Write-Error @"
Inno Setup compiler (ISCC.exe) was not found.
Install it with:
  winget install JRSoftware.InnoSetup
Then re-run:
  pwsh -File scripts/build_installer.ps1
"@
    exit 1
}

$iscc = $isccPaths | Select-Object -First 1
$issPath = Join-Path $RepoRoot "packaging\inno\noctis.iss"

Write-Host "Using ISCC:       $iscc"
Write-Host "Version:          $Version"
Write-Host "ReleaseDir:       $ReleaseDir"
Write-Host "OutputDir:        $OutputDir"

& $iscc `
    "/DMyAppVersion=$Version" `
    "/DTargetReleaseDir=$ReleaseDir" `
    "/DOutputDir=$OutputDir" `
    $issPath

if ($LASTEXITCODE -ne 0) {
    throw "ISCC failed with exit code $LASTEXITCODE."
}

$installerName = "Noctis-v$Version-x64-setup.exe"
$installerPath = Join-Path $OutputDir $installerName
if (-not (Test-Path $installerPath -PathType Leaf)) {
    throw "Expected installer was not produced: $installerPath"
}

$size = (Get-Item $installerPath).Length
$hash = (Get-FileHash -Path $installerPath -Algorithm SHA256).Hash.ToLowerInvariant()
$shaPath = "$installerPath.sha256"
Set-Content -Path $shaPath -Value "$hash  $installerName" -Encoding UTF8 -NoNewline
Add-Content -Path $shaPath -Value "`n" -NoNewline

Write-Host "Built installer:  $installerPath"
Write-Host "Size (bytes):     $size"
Write-Host "SHA-256:          $hash"
Write-Host "Checksum file:    $shaPath"
