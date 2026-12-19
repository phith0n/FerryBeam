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
; the same folder, so "Start with Windows" keeps pointing at the right file. Uninstalling asks
; whether to delete the user's data (identity, paired devices, messages, received files) as well;
; the answer defaults to No, which keeps it so a reinstall picks up where it left off. A silent
; uninstall never asks and keeps the data.
;
; The app updates itself with this installer (app/lib/state/update_controller.dart): it downloads
; it and runs it with /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /RELAUNCH=1. The installer closes
; the running app (StopApp), installs, and because of /RELAUNCH=1 opens the app again. A silent
; install without /RELAUNCH=1 (the release workflow's check on a build machine) never starts it.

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
; Inno Setup 6 ships Chinese only as unofficial translations, so copies are kept here
; (from jrsoftware/issrc, tag is-6_7_1, Files/Languages/Unofficial). The Traditional Chinese one
; lacks the newer messages (downloads, archives), which this installer never shows. Japanese is
; an official translation that comes with Inno Setup.
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "zh"; MessagesFile: "ChineseSimplified.isl"
Name: "zhHant"; MessagesFile: "ChineseTraditional.isl"
Name: "ja"; MessagesFile: "compiler:Languages\Japanese.isl"

[CustomMessages]
en.DeleteData=Also delete FerryBeam's data on this computer?%n%nThis deletes your messages, the files you received and this computer's pairing with your other devices. If you keep it, reinstalling FerryBeam picks up where you left off.
zh.DeleteData=同时删除这台电脑上的 FerryBeam 数据吗？%n%n将删除消息、收到的文件，以及这台电脑与其他设备的配对。保留的话，重新安装 FerryBeam 后可以接着使用。
zhHant.DeleteData=同時刪除這台電腦上的 FerryBeam 資料嗎？%n%n將刪除訊息、收到的檔案，以及這台電腦與其他裝置的配對。保留的話，重新安裝 FerryBeam 後可以接著使用。
ja.DeleteData=このパソコンの FerryBeam のデータも削除しますか？%n%nメッセージと受信ファイルが削除され、ほかのデバイスとのペアリングが解除されます。データを残すと、再インストール後も続きから使えます。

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
; The app's own update: a silent install started with /RELAUNCH=1 opens the app again.
Filename: "{app}\ferrybeam.exe"; Flags: nowait skipifnotsilent; Check: RelaunchRequested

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

// /RELAUNCH=1 on the command line: the app started this install to update itself.
function RelaunchRequested: Boolean;
begin
  Result := ExpandConstant('{param:RELAUNCH|0}') = '1';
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
  if CurUninstallStep <> usPostUninstall then
    Exit;
  // "Start with Windows" (app/windows/runner/desktop_integration.cpp) would point at a
  // missing file.
  RegDeleteValue(HKCU, RunKey, 'FerryBeam');
  // The app's data directory (lib/main.dart, %LOCALAPPDATA%\FerryBeam). The app is already
  // stopped (InitializeUninstall). Default No: a reinstall is then the same device.
  if not UninstallSilent and DirExists(ExpandConstant('{localappdata}\FerryBeam')) then
    if MsgBox(CustomMessage('DeleteData'), mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES then
      DelTree(ExpandConstant('{localappdata}\FerryBeam'), True, True, True);
end;
