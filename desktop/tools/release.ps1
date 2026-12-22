# Builds the Windows release of the desktop app: fstack-windows-x64.zip (fstack.exe and fgraph.exe) and its .sha256, which
# the updater downloads and checks, and fstack-setup-x64.exe, the installer that holds the same two programs. With -Publish
# it uploads them to an existing GitHub release, which it does not make.
#   powershell -File desktop/tools/release.ps1 [-Out <folder>]
#   powershell -File desktop/tools/release.ps1 -Tag v0.2.0 -Publish [-DryRun]
# -Out: where the three files go (default: dist in cargo's target folder). -DryRun: prints the gh commands, runs none.
param([string]$Out, [string]$Tag, [switch]$Publish, [switch]$DryRun)
$ErrorActionPreference = "Stop"
$desktop = Split-Path -Parent $PSScriptRoot
$version = [regex]::Match((Get-Content "$desktop\Cargo.toml" -Raw), '(?m)^version = "([^"]+)"').Groups[1].Value
# The build embeds skills/ as it is on disk, and audier needs its submodule.
if (-not (Test-Path "$desktop\..\skills\audier\vendor\faster-whisper\faster_whisper")) { throw "run: git submodule update --init" }
if ($Publish) {
  if (-not $Tag) { throw "-Publish needs -Tag vX.Y.Z" }
  # The updater compares the tag with the version the program was built as.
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

# The compiler of setup.iss, Inno Setup, as its NuGet package has it: fetched once, and only the package named here is used.
$inno = "$target\innosetup-7.1.1"
if (-not (Test-Path "$inno\tools\ISCC.exe")) {
  $package = "$target\innosetup.zip"
  $ProgressPreference = "SilentlyContinue"
  Invoke-WebRequest -UseBasicParsing -OutFile $package "https://api.nuget.org/v3-flatcontainer/tools.innosetup/7.1.1/tools.innosetup.7.1.1.nupkg"
  if ((Get-FileHash $package -Algorithm SHA256).Hash -ne "116cc1548c861f2f9bb9aef9b3017ed834e49804b6435853a8b6ba2e8f76ba67") { throw "the Inno Setup package is not the one expected" }
  Expand-Archive $package $inno -Force
  Remove-Item $package
}
& "$inno\tools\ISCC.exe" /Qp "/DBuild=$target\release" "/O$dist" "$PSScriptRoot\setup.iss"
if ($LASTEXITCODE) { throw "the installer did not build" }
$setup = Join-Path $dist "fstack-setup-x64.exe"
"built fstack $version`n$setup`n$zip`n$zip.sha256`n$hash"

if ($Publish) {
  $commands = @(
    @("release", "view", $Tag),
    @("release", "upload", $Tag, $setup, $zip, "$zip.sha256", "--clobber")
  )
  foreach ($c in $commands) {
    if ($DryRun) { "gh $($c -join ' ')" } else { gh @c; if ($LASTEXITCODE) { throw "gh $($c[1]) failed" } }
  }
}
