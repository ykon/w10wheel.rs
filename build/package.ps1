<#
.SYNOPSIS
    Builds W10Wheel.exe and packages it with the licenses into a zip, and into an installer.

.DESCRIPTION
    The version is that of Cargo.toml (the one source: the exe, its version information and About
    use it). Written to artifacts/:
      W10Wheel.rs-<version>.zip        W10Wheel.exe, License.txt, Library.txt (in a folder of the
                                       same name)
    And, with Inno Setup 6 (build/W10Wheel.iss), the installer of the same files:
      W10Wheel.rs-<version>-setup.exe  installs in Program Files, with an uninstaller
    Library.txt is written by cargo-about (about.toml, build/about.hbs): the licenses of all the
    crates compiled into the exe (cargo install cargo-about --locked --features cli).
    Used both locally and by .github/workflows/build.yml.

.PARAMETER Offline
    Builds with the crates already downloaded (cargo --offline), as the local builds do.

.PARAMETER SkipBuild
    Packages target/release/W10Wheel.exe as it is (built before).

.EXAMPLE
    pwsh build/package.ps1 -Offline
#>
#Requires -Version 7
param(
    [string]$OutDir,
    [switch]$Offline,
    [switch]$SkipBuild
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
if (-not $OutDir) { $OutDir = Join-Path $root 'artifacts' }
# Absolute (a relative one from the current folder): ISCC would read a relative one from build/
$OutDir = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutDir)
# Without a trailing separator, but for the root of a drive (no space: not quoted): in a quoted
# argument of ISCC ("/DOutputDir=C:\my out\"), \" would not end it with every PowerShell
$OutDir = $OutDir.TrimEnd('\', '/')
if ($OutDir -match '^[A-Za-z]:$') { $OutDir += '\' }

# The version of the package: the first "version" of Cargo.toml (in [package])
$cargoToml = Get-Content (Join-Path $root 'Cargo.toml') -Raw
if ($cargoToml -notmatch '(?m)^version\s*=\s*"([^"]+)"') {
    throw 'version not found in Cargo.toml'
}
$version = $Matches[1]
Write-Host "Version: $version"

if (-not $SkipBuild) {
    $cargoArgs = @('build', '--release', '--locked')
    if ($Offline) { $cargoArgs += '--offline' }
    Push-Location $root
    try {
        & cargo @cargoArgs | Out-Host
        if ($LASTEXITCODE -ne 0) { throw "cargo build failed (exit code $LASTEXITCODE)" }
    }
    finally {
        Pop-Location
    }
}

$exe = Join-Path $root 'target/release/W10Wheel.exe'
if (-not (Test-Path $exe)) { throw "Not built: $exe" }
# The exe of this version (e.g. not one built before Cargo.toml was changed, with -SkipBuild)
$exeVersion = [System.Diagnostics.FileVersionInfo]::GetVersionInfo($exe).ProductVersion
if ($exeVersion -ne $version) {
    throw "W10Wheel.exe is version '$exeVersion', not '$version': build it again."
}

$name = "W10Wheel.rs-$version"
$staging = Join-Path $OutDir $name
$zip = Join-Path $OutDir "$name.zip"
$setupPath = Join-Path $OutDir "$name-setup.exe"

# The installer too, made or not below: one of before would not hold the files of the new zip
foreach ($old in $staging, $zip, $setupPath) {
    if (Test-Path $old) { Remove-Item $old -Recurse -Force }
}
New-Item $staging -ItemType Directory -Force | Out-Null

Copy-Item $exe $staging
Copy-Item (Join-Path $root 'License.txt') $staging
# The licenses of the crates compiled in, as Cargo.lock has them
$aboutArgs = @('about', 'generate', '--locked', '-m', (Join-Path $root 'Cargo.toml'),
    '-c', (Join-Path $root 'about.toml'), '-o', (Join-Path $staging 'Library.txt'),
    (Join-Path $PSScriptRoot 'about.hbs'))
if ($Offline) { $aboutArgs += '--offline' }
& cargo @aboutArgs | Out-Host
if ($LASTEXITCODE -ne 0) { throw "cargo about failed (exit code $LASTEXITCODE): cargo install cargo-about --locked --features cli" }

Compress-Archive -Path $staging -DestinationPath $zip -CompressionLevel Optimal

Write-Host ("Created: {0} ({1:N0} bytes)" -f $zip, (Get-Item $zip).Length)

# ISCC.exe of Inno Setup 6: on the PATH, or where its installer puts it (for all users, or for the
# user only, as winget may install it)
function Find-Iscc {
    $command = Get-Command 'ISCC.exe' -ErrorAction SilentlyContinue
    if ($command) { return $command.Source }
    $dirs = @(${env:ProgramFiles(x86)}, $env:ProgramFiles,
        $(if ($env:LOCALAPPDATA) { Join-Path $env:LOCALAPPDATA 'Programs' })) |
        Where-Object { $_ }
    foreach ($dir in $dirs) {
        $iscc = Join-Path $dir 'Inno Setup 6\ISCC.exe'
        if (Test-Path $iscc) { return $iscc }
    }
    $null
}

# The installer, from the folder of the zip (the same files): required in CI, skipped locally
# without Inno Setup (the zip is still made)
$setup = $null
$iscc = Find-Iscc
if ($iscc) {
    $setup = $setupPath
    & $iscc /Q "/DAppVersion=$version" "/DSourceDir=$staging" "/DOutputDir=$OutDir" (Join-Path $PSScriptRoot 'W10Wheel.iss') | Out-Host
    if ($LASTEXITCODE -ne 0) { throw "ISCC failed (exit code $LASTEXITCODE)" }
    Write-Host ("Created: {0} ({1:N0} bytes)" -f $setup, (Get-Item $setup).Length)
} elseif ($env:GITHUB_ACTIONS) {
    throw 'ISCC.exe (Inno Setup 6) not found'
} else {
    Write-Warning 'ISCC.exe (Inno Setup 6) not found: the installer is not made'
}

if ($env:GITHUB_OUTPUT) {
    "version=$version" | Out-File $env:GITHUB_OUTPUT -Append -Encoding utf8
    "zip=$zip" | Out-File $env:GITHUB_OUTPUT -Append -Encoding utf8
    "setup=$setup" | Out-File $env:GITHUB_OUTPUT -Append -Encoding utf8
}
