# Presses Update in the real fstack window on a hidden Win32 desktop, so nothing appears on the user's screen, takes focus
# or flashes the taskbar, and says what happened. Driven by update-gui-e2e.ts, which serves the releases.
#   powershell -File desktop/tools/update-gui.ps1 -Exe <fstack.exe> -Data <data folder> -Releases <url> -Out <folder>
# It prints key=value lines: the bar's button was found (dark theme: the one big light block in the top 80 rows, under the title bar), the
# first program exited, a new fstack.exe got a window on the same desktop, and whether that window shows the bar.
param([Parameter(Mandatory)][string]$Exe, [Parameter(Mandatory)][string]$Data, [Parameter(Mandatory)][string]$Releases, [Parameter(Mandatory)][string]$Out)
Add-Type -AssemblyName System.Drawing
Add-Type @"
using System; using System.Runtime.InteropServices; using System.Text; using System.Collections.Generic;
public class HD {
  [StructLayout(LayoutKind.Sequential, CharSet=CharSet.Unicode)] public struct STARTUPINFO { public int cb; public string lpReserved; public string lpDesktop; public string lpTitle; public int dwX, dwY, dwXSize, dwYSize, dwXCountChars, dwYCountChars, dwFillAttribute, dwFlags; public short wShowWindow, cbReserved2; public IntPtr lpReserved2, hStdInput, hStdOutput, hStdError; }
  [StructLayout(LayoutKind.Sequential)] public struct PROCESS_INFORMATION { public IntPtr hProcess, hThread; public int dwProcessId, dwThreadId; }
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr CreateDesktopW(string name, IntPtr dev, IntPtr dm, int flags, uint access, IntPtr sa);
  [DllImport("user32.dll")] public static extern bool CloseDesktop(IntPtr h);
  [DllImport("kernel32.dll", CharSet=CharSet.Unicode, SetLastError=true)] public static extern bool CreateProcessW(string app, string cmd, IntPtr pa, IntPtr ta, bool inherit, uint flags, IntPtr env, string cwd, ref STARTUPINFO si, out PROCESS_INFORMATION pi);
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] public static extern bool EnumDesktopWindows(IntPtr desk, EnumProc f, IntPtr l);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, StringBuilder b, int n);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr dc, uint f);
  [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h, uint msg, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("kernel32.dll")] public static extern bool TerminateProcess(IntPtr h, uint code);
  [DllImport("kernel32.dll")] public static extern uint WaitForSingleObject(IntPtr h, uint ms);
  public static List<IntPtr> Windows(IntPtr desk) { var l = new List<IntPtr>(); EnumDesktopWindows(desk, (h, p) => { l.Add(h); return true; }, IntPtr.Zero); return l; }
  public static string Title(IntPtr h) { var b = new StringBuilder(256); GetWindowText(h, b, 256); return b.ToString(); }
  public static uint Pid(IntPtr h) { uint p; GetWindowThreadProcessId(h, out p); return p; }
  public static IntPtr Pt(int x, int y) { return (IntPtr)((y << 16) | (x & 0xFFFF)); }
}
"@
$name = "fstack-hidden-" + [guid]::NewGuid().ToString("N").Substring(0, 8)
$desk = [HD]::CreateDesktopW($name, [IntPtr]::Zero, [IntPtr]::Zero, 0, 0x10000000, [IntPtr]::Zero)
if ($desk -eq [IntPtr]::Zero) { throw "CreateDesktop failed: $([Runtime.InteropServices.Marshal]::GetLastWin32Error())" }
New-Item -ItemType Directory -Force $Out | Out-Null

function Window([IntPtr]$desk, [int]$except = 0) {
  foreach ($w in [HD]::Windows($desk)) { if ([HD]::Title($w) -eq "fstack" -and [HD]::IsWindowVisible($w) -and [HD]::Pid($w) -ne $except) { return $w } }
  [IntPtr]::Zero
}

# The client area as a bitmap (PW_CLIENTONLY | PW_RENDERFULLCONTENT), so a point in it is a point in the window's client.
function Shot([IntPtr]$w, [string]$file) {
  $r = New-Object HD+RECT; [HD]::GetClientRect($w, [ref]$r) | Out-Null
  $bmp = New-Object System.Drawing.Bitmap $r.R, $r.B; $g = [System.Drawing.Graphics]::FromImage($bmp)
  $dc = $g.GetHdc(); [HD]::PrintWindow($w, $dc, 3) | Out-Null; $g.ReleaseHdc($dc)
  if ($file) { $bmp.Save($file, [System.Drawing.Imaging.ImageFormat]::Png) }
  $bmp
}

# Where the button is: the longest run of light pixels (all channels over 200) in the top 80 rows. Text there is thinner
# than the run, so only the filled button gives one of its width. Returns the run's middle, or $null.
function Button($bmp) {
  $best = 0; $at = $null
  for ($y = 2; $y -lt [Math]::Min(80, $bmp.Height); $y++) {
    $run = 0
    for ($x = 0; $x -lt $bmp.Width; $x++) {
      $p = $bmp.GetPixel($x, $y)
      if ($p.R -gt 200 -and $p.G -gt 200 -and $p.B -gt 200) { $run++; if ($run -gt $best) { $best = $run; $at = @(($x - [int]($run / 2)), $y) } } else { $run = 0 }
    }
  }
  if ($best -ge 40) { $at } else { $null }
}

$env:FSTACK_DATA = $Data
$env:FSTACK_RELEASES_URL = $Releases
$si = New-Object HD+STARTUPINFO; $si.cb = [Runtime.InteropServices.Marshal]::SizeOf($si); $si.lpDesktop = "WinSta0\$name"
$pi = New-Object HD+PROCESS_INFORMATION
$spawned = @()
try {
  if (-not [HD]::CreateProcessW([NullString]::Value, "`"$Exe`"", [IntPtr]::Zero, [IntPtr]::Zero, $false, 0, [IntPtr]::Zero, [NullString]::Value, [ref]$si, [ref]$pi)) { throw "CreateProcess failed: $([Runtime.InteropServices.Marshal]::GetLastWin32Error())" }
  $first = $pi.dwProcessId
  $w = [IntPtr]::Zero
  for ($i = 0; $i -lt 60 -and $w -eq [IntPtr]::Zero; $i++) { Start-Sleep -Milliseconds 250; $w = Window $desk }
  "window=$($w -ne [IntPtr]::Zero)"
  if ($w -eq [IntPtr]::Zero) { return }

  # The check runs when the window opens, off the UI thread: wait for the bar.
  $point = $null
  for ($i = 0; $i -lt 40 -and -not $point; $i++) { Start-Sleep -Milliseconds 250; $point = Button (Shot $w (Join-Path $Out "before.png")) }
  "bar=$([bool]$point)"
  if (-not $point) { return }
  $lp = [HD]::Pt($point[0], $point[1])
  [HD]::PostMessageW($w, 0x0200, [IntPtr]::Zero, $lp) | Out-Null   # WM_MOUSEMOVE
  Start-Sleep -Milliseconds 100
  [HD]::PostMessageW($w, 0x0201, [IntPtr]1, $lp) | Out-Null        # WM_LBUTTONDOWN
  Start-Sleep -Milliseconds 60
  [HD]::PostMessageW($w, 0x0202, [IntPtr]::Zero, $lp) | Out-Null   # WM_LBUTTONUP

  # The steps show while it runs: keep the last picture the old program gives, until it ends.
  for ($i = 0; $i -lt 400 -and ([HD]::WaitForSingleObject($pi.hProcess, 0) -eq 258); $i++) {
    Start-Sleep -Milliseconds 50
    if ($i % 4 -eq 0) { try { Shot $w (Join-Path $Out "during.png") | Out-Null } catch { } }
  }
  "first_exited=$([HD]::WaitForSingleObject($pi.hProcess, 0) -ne 258)"

  # A new program shows its window on this desktop: it is the one that was started by the old one.
  $w2 = [IntPtr]::Zero
  for ($i = 0; $i -lt 120 -and $w2 -eq [IntPtr]::Zero; $i++) { Start-Sleep -Milliseconds 250; $w2 = Window $desk $first }
  "restarted=$($w2 -ne [IntPtr]::Zero)"
  if ($w2 -eq [IntPtr]::Zero) { return }
  $spawned += [HD]::Pid($w2)
  "new_pid_differs=$([HD]::Pid($w2) -ne $first)"
  # Its first check has to be asked and answered before there is anything to show or not show.
  Start-Sleep -Milliseconds 6000
  "bar_after=$([bool](Button (Shot $w2 (Join-Path $Out "after.png"))))"
} finally {
  if ($pi.hProcess -ne [IntPtr]::Zero) { [HD]::TerminateProcess($pi.hProcess, 0) | Out-Null }
  foreach ($p in $spawned) { Stop-Process -Id $p -Force -ErrorAction Ignore }
  [HD]::CloseDesktop($desk) | Out-Null
}
