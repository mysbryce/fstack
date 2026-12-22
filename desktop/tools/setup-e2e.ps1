# Checks the installer: it installs into a scratch folder with no window, installs again over itself, uninstalls, and
# leaves nothing behind. It adds fstack to this user's Start menu and list of apps while it runs, so it stops when fstack
# is installed here already.
#   powershell -File desktop/tools/setup-e2e.ps1 <folder of fstack-setup-x64.exe and the zip>
param([Parameter(Mandatory)][string]$Dist)
$ErrorActionPreference = "Stop"
$Dist = (Resolve-Path $Dist).Path
$setup = "$Dist\fstack-setup-x64.exe"
$key = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\{281D2366-CC73-45C7-9BCA-E6B719178460}_is1"
$menu = "$env:APPDATA\Microsoft\Windows\Start Menu\Programs"
if ((Test-Path $key) -or (Test-Path "$menu\fstack.lnk")) { throw "fstack is installed for this user: uninstall it first" }
$root = Join-Path ([IO.Path]::GetTempPath()) "fstack-setup-$([guid]::NewGuid().ToString('N').Substring(0, 8))"
$app = "$root\app"
$failed = 0
function Confirm-That($name, $ok, $detail = "") {
  if ($ok) { "ok   $name" } else { "FAIL $name  $detail"; $script:failed++ }
}
function Invoke-Hidden($program, $more = "") {
  (Start-Process $program "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART $more" -PassThru -WindowStyle Hidden -Wait).ExitCode
}
# The user's own data folder, by name and size: an uninstall must not touch it.
function Get-Kept { (Get-ChildItem "$env:APPDATA\fstack" -Recurse -File -ErrorAction Ignore | ForEach-Object { "$($_.FullName)|$($_.Length)" }) -join "`n" }

try {
  Expand-Archive "$Dist\fstack-windows-x64.zip" "$root\zip"
  $kept = Get-Kept
  Confirm-That "installs" ((Invoke-Hidden $setup "/DIR=`"$app`"") -eq 0)
  foreach ($f in "fstack.exe", "fgraph.exe") {
    Confirm-That "$f is the one in the zip" ((Get-FileHash "$app\$f").Hash -eq (Get-FileHash "$root\zip\$f").Hash)
  }
  $listed = Get-ItemProperty $key
  Confirm-That "is in the list of apps, with no version to go stale" ($listed.DisplayName -eq "fstack" -and -not $listed.DisplayVersion)
  $link = (New-Object -ComObject Shell.Application).Namespace($menu).ParseName("fstack.lnk")
  Confirm-That "the Start menu opens it" ($link.GetLink.Path -eq "$app\fstack.exe") $link.GetLink.Path
  Confirm-That "the shortcut has the program's identity" ($link.ExtendedProperty("System.AppUserModel.ID") -eq "fstack")
  Confirm-That "installs again over itself" ((Invoke-Hidden $setup) -eq 0 -and (Get-ItemProperty $key).InstallLocation.TrimEnd("\") -eq $app)
  # A program that is open cannot be opened for writing, which this does too.
  $open = [IO.File]::Open("$app\fstack.exe", "Open", "Read", "Read")
  Confirm-That "does not install over an open fstack" ((Invoke-Hidden $setup) -ne 0)
  Invoke-Hidden "$app\unins000.exe" | Out-Null
  Confirm-That "does not uninstall an open fstack" (Test-Path "$app\fgraph.exe")
  $open.Close()
  # What an update leaves.
  Set-Content "$app\fstack.exe.old" "x"
  New-Item -ItemType Directory "$app\fstack-update" | Out-Null
  Set-Content "$app\fstack-update\download.zip" "x"
} finally {
  if (Test-Path "$app\unins000.exe") {
    Invoke-Hidden "$app\unins000.exe" | Out-Null
    for ($i = 0; $i -lt 40 -and (Test-Path $app); $i++) { Start-Sleep -Milliseconds 250 }
  }
}
Confirm-That "uninstalls and leaves nothing" (-not ((Test-Path $app) -or (Test-Path $key) -or (Test-Path "$menu\fstack.lnk")))
Confirm-That "the data folder is as it was" ((Get-Kept) -eq $kept)
Remove-Item $root -Recurse -Force
if ($failed) { "`n$failed failed"; exit 1 } else { "`nall passed" }
