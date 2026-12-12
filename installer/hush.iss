#ifndef AppVersion
  #define AppVersion "0.2.1"
#endif

[Setup]
AppId={{9F427B2C-6E90-4D12-8E43-2D914B0F1001}}
AppName=Hush
AppVersion={#AppVersion}
AppPublisher=Hush
AppComments=Private local speech-to-text dictation powered by ggml and transcribe.cpp
DefaultDirName={autopf}\Hush
DefaultGroupName=Hush
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\dist
OutputBaseFilename=Hush-Setup-{#AppVersion}
SetupIconFile=..\assets\hush.ico
UninstallDisplayIcon={app}\hush.exe
UninstallDisplayName=Hush
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern dynamic
CloseApplications=yes
CloseApplicationsFilter=*.exe,*.dll
RestartApplications=no
DisableWelcomePage=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; GroupDescription: "Shortcuts:"; Flags: unchecked

[Files]
Source: "..\dist\Hush-Portable\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\Hush"; Filename: "{app}\hush.exe"; Comment: "Hush — Local Dictation"
Name: "{autodesktop}\Hush"; Filename: "{app}\hush.exe"; Comment: "Hush — Local Dictation"; Tasks: desktopicon

[Run]
Filename: "{app}\hush.exe"; Parameters: "--show"; Description: "Launch Hush"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
Type: filesandordirs; Name: "{localappdata}\Hush\webview"

[Code]
const
  HUSH_MUTEX = 'Local\HushDictationSingleInstance';

procedure RequestRunningHushQuit;
var
  Msg: Longint;
  Retries: Integer;
begin
  if not CheckForMutexes(HUSH_MUTEX) then
    Exit;
  Msg := RegisterWindowMessage('HushRequestQuit');
  if Msg <> 0 then
    PostBroadcastMessage(Msg, 0, 0);
  Retries := 0;
  while CheckForMutexes(HUSH_MUTEX) and (Retries < 14) do
  begin
    Sleep(150);
    Retries := Retries + 1;
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  RequestRunningHushQuit;
  Result := '';
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  AppDataDir, LogsDir: String;
begin
  if CurUninstallStep <> usUninstall then
    Exit;

  RequestRunningHushQuit;
  RegDeleteValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Run', 'Hush');

  if not UninstallSilent then
  begin
    AppDataDir := ExpandConstant('{userappdata}\hush');
    LogsDir := ExpandConstant('{localappdata}\Hush\logs');
    if DirExists(AppDataDir) or DirExists(LogsDir) then
    begin
      if SuppressibleMsgBox(
        'Do you also want to remove Hush models, settings, logs, and dictation history?'#13#10 + AppDataDir,
        mbConfirmation, MB_YESNO or MB_DEFBUTTON2, IDNO) = IDYES then
      begin
        if DirExists(AppDataDir) then
          DelTree(AppDataDir, True, True, True);
        if DirExists(LogsDir) then
          DelTree(LogsDir, True, True, True);
      end;
    end;
  end;
end;
