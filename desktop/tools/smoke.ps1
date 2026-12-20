# Runs the real `fstack` binary on a hidden Win32 desktop and saves a PNG of its window, so nothing appears on the user's
# desktop, takes focus or flashes the taskbar. For the window itself (title bar, system theme, startup); for a view's
# pixels use `snapshot`, which needs no process.
#   powershell -File desktop/tools/smoke.ps1 -Exe desktop/target/debug/fstack.exe -Data <data folder> -Out out.png
param([Parameter(Mandatory)][string]$Exe, [Parameter(Mandatory)][string]$Data, [Parameter(Mandatory)][string]$Out)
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
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr dc, uint f);
  [DllImport("kernel32.dll")] public static extern bool TerminateProcess(IntPtr h, uint code);
  [DllImport("kernel32.dll")] public static extern uint WaitForSingleObject(IntPtr h, uint ms);
  public static List<IntPtr> Windows(IntPtr desk) { var l = new List<IntPtr>(); EnumDesktopWindows(desk, (h, p) => { l.Add(h); return true; }, IntPtr.Zero); return l; }
  public static string Title(IntPtr h) { var b = new StringBuilder(256); GetWindowText(h, b, 256); return b.ToString(); }
}
"@
$name = "fstack-hidden-" + [guid]::NewGuid().ToString("N").Substring(0, 8)
$desk = [HD]::CreateDesktopW($name, [IntPtr]::Zero, [IntPtr]::Zero, 0, 0x10000000, [IntPtr]::Zero)
if ($desk -eq [IntPtr]::Zero) { throw "CreateDesktop failed: $([Runtime.InteropServices.Marshal]::GetLastWin32Error())" }
$env:FSTACK_DATA = $Data
$si = New-Object HD+STARTUPINFO; $si.cb = [Runtime.InteropServices.Marshal]::SizeOf($si); $si.lpDesktop = "WinSta0\$name"
$pi = New-Object HD+PROCESS_INFORMATION
try {
  if (-not [HD]::CreateProcessW([NullString]::Value, "`"$Exe`"", [IntPtr]::Zero, [IntPtr]::Zero, $false, 0, [IntPtr]::Zero, [NullString]::Value, [ref]$si, [ref]$pi)) { throw "CreateProcess failed: $([Runtime.InteropServices.Marshal]::GetLastWin32Error())" }
  $found = [IntPtr]::Zero
  for ($i = 0; $i -lt 40 -and $found -eq [IntPtr]::Zero; $i++) {
    Start-Sleep -Milliseconds 250
    foreach ($w in [HD]::Windows($desk)) { if ([HD]::Title($w) -eq "fstack" -and [HD]::IsWindowVisible($w)) { $found = $w } }
  }
  $alive = ([HD]::WaitForSingleObject($pi.hProcess, 0) -eq 258)
  "alive=$alive window=$($found -ne [IntPtr]::Zero) desktop=$name"
  if ($found -ne [IntPtr]::Zero) {
    Start-Sleep -Milliseconds 1500
    $r = New-Object HD+RECT; [HD]::GetWindowRect($found, [ref]$r) | Out-Null
    $w = $r.R - $r.L; $h = $r.B - $r.T
    $bmp = New-Object System.Drawing.Bitmap $w, $h; $g = [System.Drawing.Graphics]::FromImage($bmp)
    $dc = $g.GetHdc(); $ok = [HD]::PrintWindow($found, $dc, 2); $g.ReleaseHdc($dc)
    $bmp.Save($Out, [System.Drawing.Imaging.ImageFormat]::Png); "printed=$ok ${w}x${h}"
  }
} finally {
  if ($pi.hProcess -ne [IntPtr]::Zero) { [HD]::TerminateProcess($pi.hProcess, 0) | Out-Null }
  [HD]::CloseDesktop($desk) | Out-Null
}


