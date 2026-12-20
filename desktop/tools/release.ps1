# Builds the Windows release of the desktop app: fstack-windows-x64.zip (fstack.exe and fgraph.exe) and its .sha256, which
# the updater downloads and checks. With -Publish it uploads both to an existing GitHub release, which it does not make.
#   powershell -File desktop/tools/release.ps1 [-Out <folder>]
#   powershell -File desktop/tools/release.ps1 -Tag v0.2.0 -Publish [-DryRun]
# -Out: where the two files go (default: dist in cargo's target folder). -DryRun: prints the gh commands, runs none.
param([string]$Out, [string]$Tag, [switch]$Publish, [switch]$DryRun)
$ErrorActionPreference = "Stop"
$desktop = Split-Path -Parent $PSScriptRoot
$version = [regex]::Match((Get-Content "$desktop\Cargo.toml" -Raw), '(?m)^version = "([^"]+)"').Groups[1].Value
$package = (Get-Content "$desktop\..\package.json" -Raw | ConvertFrom-Json).version
# The updater compares the tag with the version the program was built as, and the Bun app with package.json.
if ($version -ne $package) { throw "desktop/Cargo.toml has version $version but package.json has $package" }
if ($Publish) {
  if (-not $Tag) { throw "-Publish needs -Tag vX.Y.Z" }
  if ($Tag -ne "v$version") { throw "the tag is $Tag but the version is $version" }
}

Push-Location $desktop
try {
  # -p fstack-app, not the whole workspace: the snapshot tool turns on test-support, which would reach the release.
  cargo build --release -p fstack-app -p fstack-folder --bin fstack --bin fgraph
  if ($LASTEXITCODE) { throw "cargo build failed" }
} finally { Pop-Location }

$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { "$desktop\target" }
$dist = if ($Out) { $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Out) } else { "$target\dist" }
New-Item -ItemType Directory -Force $dist | Out-Null
$zip = Join-Path $dist "fstack-windows-x64.zip"
Remove-Item $zip -ErrorAction Ignore
Compress-Archive -Path "$target\release\fstack.exe", "$target\release\fgraph.exe" -DestinationPath $zip
$hash = (Get-FileHash $zip -Algorithm SHA256).Hash.ToLower()
# What sha256sum writes: the hash, two spaces and the name, with no byte order mark.
[IO.File]::WriteAllText("$zip.sha256", "$hash  fstack-windows-x64.zip`n", (New-Object Text.UTF8Encoding $false))
"built fstack $version`n$zip`n$zip.sha256`n$hash"

if ($Publish) {
  $commands = @(
    @("release", "view", $Tag),
    @("release", "upload", $Tag, $zip, "$zip.sha256", "--clobber")
  )
  foreach ($c in $commands) {
    if ($DryRun) { "gh $($c -join ' ')" } else { gh @c; if ($LASTEXITCODE) { throw "gh $($c[1]) failed" } }
  }
}
