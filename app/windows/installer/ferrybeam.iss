; FerryBeam installer for Windows (Inno Setup 6).
;
; Built by the release workflow (docs/development/releasing.md, "Windows"); by hand:
;   iscc /DAppVersion=1.0.2 /DSourceDir=<Release folder> /DOutputDir=<dir> app\windows\installer\ferrybeam.iss
; SourceDir is the output of `flutter build windows --release` with the Visual C++ runtime DLLs
; copied next to ferrybeam.exe.
;
; The installer asks nothing: it installs for the current user (no administrator prompt) into
; %LOCALAPPDATA%\Programs\FerryBeam, adds Start menu and desktop shortcuts, and opens the app at
; the end. Installing a newer version over an older one closes the running app first and keeps
; the same folder, so "Start with Windows" keeps pointing at the right file. Uninstalling keeps
; the user's data (identity, paired devices, received files) so a reinstall picks up where it
; left off.

#ifndef AppVersion
  #error Define AppVersion, e.g. /DAppVersion=1.0.2
#endif
#ifndef SourceDir
  #error Define SourceDir, the folder with ferrybeam.exe
#endif
#ifndef OutputDir
  #define OutputDir "."
#endif
; Never change it: it is how a newer installer finds the installed app.
#define AppGuid "C35D2446-C6AE-47F8-A0FA-99B3E0AA6944"

[Setup]
AppId={{{#AppGuid}}
AppName=FerryBeam
AppVersion={#AppVersion}
AppVerName=FerryBeam
AppPublisher=FerryBeam
AppPublisherURL=https://ferrybeam.com/
AppSupportURL=https://ferrybeam.com/support/
AppUpdatesURL=https://ferrybeam.com/download/
VersionInfoVersion={#AppVersion}
VersionInfoProductName=FerryBeam
VersionInfoDescription=FerryBeam Setup

PrivilegesRequired=lowest
DefaultDirName={autopf}\FerryBeam
DisableDirPage=yes
DisableProgramGroupPage=yes
DisableReadyPage=yes
UsePreviousAppDir=yes

ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0

; The app keeps running in the tray, so an update closes it without asking (PrepareToInstall
; below; the Restart Manager is the fallback). No AppMutex: it would ask the user instead.
CloseApplications=force
RestartApplications=no

SetupIconFile=..\runner\resources\app_icon.ico
UninstallDisplayIcon={app}\ferrybeam.exe
UninstallDisplayName=FerryBeam
WizardStyle=modern
ShowLanguageDialog=no
Compression=lzma2/max
SolidCompression=yes
OutputDir={#OutputDir}
OutputBaseFilename=FerryBeam-{#AppVersion}-Setup

[Languages]
; The app's languages (app/lib/l10n); the installer follows the Windows display language.
; Inno Setup 6 ships Simplified Chinese only as an unofficial translation, so a copy is kept here
; (from jrsoftware/issrc, tag is-6_7_1, Files/Languages/Unofficial).
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "zh"; MessagesFile: "ChineseSimplified.isl"

[Files]
Source: "{#SourceDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[InstallDelete]
; Files of an older version that the new one no longer has (the app is replaced as a whole).
Type: filesandordirs; Name: "{app}\data"

[Icons]
Name: "{autoprograms}\FerryBeam"; Filename: "{app}\ferrybeam.exe"
; Only on the first install, so a shortcut the user deleted does not come back with each update.
Name: "{autodesktop}\FerryBeam"; Filename: "{app}\ferrybeam.exe"; Check: not IsUpdate

[Run]
Filename: "{app}\ferrybeam.exe"; Description: "{cm:LaunchProgram,FerryBeam}"; Flags: nowait postinstall skipifsilent

[Code]
const
  RunKey = 'Software\Microsoft\Windows\CurrentVersion\Run';

var
  Updating: Boolean;

// Read before anything is installed: the uninstall entry is written at the end of the install.
function InitializeSetup: Boolean;
begin
  Updating := RegKeyExists(HKCU,
    'Software\Microsoft\Windows\CurrentVersion\Uninstall\{' + '{#AppGuid}' + '}_is1');
  Result := True;
end;

function IsUpdate: Boolean;
begin
  Result := Updating;
end;

// Ends a running FerryBeam from the install folder before its files are replaced or removed.
// Matched by path, because the command-line tool is also called ferrybeam.exe.
procedure StopApp;
var
  Exe, Cmd: String;
  Code: Integer;
begin
  Exe := ExpandConstant('{app}\ferrybeam.exe');
  StringChangeEx(Exe, '''', '''''', True);
  Cmd := '-NoProfile -NonInteractive -Command "Get-Process ferrybeam -ErrorAction SilentlyContinue | '
    + 'Where-Object { $_.Path -eq ''' + Exe + ''' } | Stop-Process -Force; Start-Sleep -Milliseconds 500"';
  Exec(ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe'), Cmd, '', SW_HIDE,
    ewWaitUntilTerminated, Code);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  StopApp;
  Result := '';
end;

function InitializeUninstall: Boolean;
begin
  StopApp;
  Result := True;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  // "Start with Windows" (app/windows/runner/desktop_integration.cpp) would point at a
  // missing file.
  if CurUninstallStep = usPostUninstall then
    RegDeleteValue(HKCU, RunKey, 'FerryBeam');
end;
