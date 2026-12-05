; Notes installer (Inno Setup 6). Build: scripts\build-installer.ps1
; Version comes from the command line: ISCC /DMyAppVersion=0.2.0 installer\notes.iss
#ifndef MyAppVersion
  #define MyAppVersion "0.0.0"
#endif
#define MyAppName "Notes"
#define MyAppExe  "notes.exe"

[Setup]
; Generated once. Never change it: it identifies the install for upgrades and uninstall.
AppId={{6EEF0426-641E-4558-93D4-88E1EAADB6E2}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
VersionInfoVersion={#MyAppVersion}.0
AppPublisher=GitNimay
AppPublisherURL=https://github.com/GitNimay/notes
DefaultDirName={autopf}\Notes
DefaultGroupName=Notes
DisableProgramGroupPage=yes
DisableDirPage=no
UsePreviousAppDir=yes
; Per-user install, no UAC. Only an explicit /ALLUSERS on the command line can change that,
; so the in-app updater (which never passes it) always updates the same copy.
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=commandline
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\dist
OutputBaseFilename=Notes-Setup-{#MyAppVersion}
SetupIconFile=..\assets\icon.ico
UninstallDisplayIcon={app}\{#MyAppExe}
WizardStyle=modern
Compression=lzma2/ultra64
SolidCompression=yes
; Same name as the mutex the app creates (win::claim_single_instance).
AppMutex=Local\NotesApp-GitNimay
CloseApplications=yes
; The [Run] entry below relaunches the app; avoid a double start.
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; Flags: unchecked
Name: "startup"; Description: "Launch Notes when Windows starts"; Flags: unchecked

[Files]
Source: "..\target\release\{#MyAppExe}"; DestDir: "{app}"; Flags: ignoreversion restartreplace

[Icons]
Name: "{group}\Notes"; Filename: "{app}\{#MyAppExe}"
Name: "{autodesktop}\Notes"; Filename: "{app}\{#MyAppExe}"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "Notes"; ValueData: """{app}\{#MyAppExe}"""; Flags: uninsdeletevalue; Tasks: startup

[Run]
; Interactive install: optional "Launch Notes" checkbox on the finish page.
Filename: "{app}\{#MyAppExe}"; Description: "Launch Notes"; Flags: nowait postinstall skipifsilent
; Silent install (in-app update): relaunch automatically.
Filename: "{app}\{#MyAppExe}"; Flags: nowait runasoriginaluser skipifnotsilent

[Code]
// User notes live in %APPDATA%\Notes and are kept by default. Interactive uninstalls ask once
// (default No); silent uninstalls always keep them.
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Dir: String;
begin
  if (CurUninstallStep = usPostUninstall) and not UninstallSilent then
  begin
    Dir := ExpandConstant('{userappdata}\Notes');
    if DirExists(Dir) and
       (MsgBox('Also delete your notes in ' + Dir + '?', mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES) then
      DelTree(Dir, True, True, True);
  end;
end;
