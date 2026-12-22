; The Windows installer: one file that puts fstack in the user's own programs folder, without administrator rights, so
; that an update can still replace the program there. tools/release.ps1 compiles it:
;   ISCC /DBuild=<folder of fstack.exe and fgraph.exe> /O<output folder> setup.iss
[Setup]
AppId={{281D2366-CC73-45C7-9BCA-E6B719178460}
AppName=fstack
; No version: fstack updates itself, so a number here would go stale in Windows' list of apps.
AppVerName=fstack
AppPublisher=mysbryce
AppPublisherURL=https://github.com/mysbryce/fstack
PrivilegesRequired=lowest
DefaultDirName={autopf}\fstack
DisableProgramGroupPage=yes
DisableReadyPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputBaseFilename=fstack-setup-x64
SetupIconFile=..\crates\app\icon.ico
UninstallDisplayIcon={app}\fstack.exe
WizardStyle=modern dynamic
ShowLanguageDialog=no
CloseApplications=no
Compression=lzma2/max
SolidCompression=yes

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "th"; MessagesFile: "compiler:Languages\Thai.isl"

[Files]
Source: "{#Build}\fstack.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Build}\fgraph.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
; The identity the program gives itself, so that its window joins the shortcut pinned to the taskbar.
Name: "{autoprograms}\fstack"; Filename: "{app}\fstack.exe"; AppUserModelID: "fstack"

[Run]
Filename: "{app}\fstack.exe"; Description: "{cm:LaunchProgram,fstack}"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
; What an update leaves. Workspaces and settings, in %APPDATA%\fstack, stay.
Type: files; Name: "{app}\*.exe.old"
Type: filesandordirs; Name: "{app}\fstack-update"

[Code]
// A running fstack is closed by its user, which lets it ask about unsaved edits. Windows' own way to close a program for
// an installer does not, and an uninstaller would leave the open program behind.
function Closed(const Message: String): Boolean;
var
  Exe: String;
begin
  Exe := ExpandConstant('{app}\fstack.exe');
  repeat
    Result := True;
    if FileExists(Exe) then
      try
        TFileStream.Create(Exe, fmOpenReadWrite or fmShareExclusive).Free;
      except
        Result := False;
      end;
  until Result or (SuppressibleMsgBox(Message, mbError, MB_OKCANCEL, IDCANCEL) <> IDOK);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Message: String;
begin
  Message := FmtMessage(SetupMessage(msgSetupAppRunningError), ['fstack']);
  if not Closed(Message) then
    Result := Message;
end;

function InitializeUninstall: Boolean;
begin
  Result := Closed(FmtMessage(SetupMessage(msgUninstallAppRunningError), ['fstack']));
end;
