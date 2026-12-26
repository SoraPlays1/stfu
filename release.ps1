# Tests, builds and publishes the version in Cargo.toml. Every installed copy then updates to it.
param(
    [string]$Notes,
    # Stop before publishing.
    [switch]$Prepare
)
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
$repo = 'SoraPlays1/stfu-downloads'
if (-not $Prepare -and -not $Notes) { throw 'Say what changed with -Notes.' }

cargo test
if ($LASTEXITCODE) { throw 'The tests failed.' }
cargo build --release
if ($LASTEXITCODE) { throw 'The build failed.' }

$about = cargo metadata --no-deps --format-version 1 | ConvertFrom-Json
$version = $about.packages[0].version
New-Item -ItemType Directory -Force dist | Out-Null
Copy-Item (Join-Path $about.target_directory 'release\stfu.exe') dist\STFU.exe
$exe = Get-Item dist\STFU.exe
if ($exe.VersionInfo.FileVersion -ne $version) { throw "The .exe says $($exe.VersionInfo.FileVersion), not $version." }
$latest = [ordered]@{
    version = $version
    url     = "https://github.com/$repo/releases/download/v$version/STFU.exe"
    size    = $exe.Length
    sha256  = (Get-FileHash $exe -Algorithm SHA256).Hash.ToLower()
} | ConvertTo-Json
# Not Set-Content, which would add an invisible mark at the start that STFU can't read.
[IO.File]::WriteAllText("$PSScriptRoot\dist\latest.json", $latest)
Write-Host "Version $version is ready in dist."

if (-not $Prepare) {
    gh release create "v$version" dist/STFU.exe dist/latest.json --repo $repo --title "STFU $version" --notes $Notes
    if ($LASTEXITCODE) { throw 'Publishing failed. Look for an unfinished draft on the releases page.' }
}
