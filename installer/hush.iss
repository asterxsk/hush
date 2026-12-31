#ifndef AppVersion
  #define AppVersion "0.2.8"
#endif

[Setup]
AppId={{9F427B2C-6E90-4D12-8E43-2D914B0F1001}}
AppName=Hush
AppVersion={#AppVersion}
AppPublisher=Hush
AppComments=Private local speech-to-text dictation powered by Blood, Direct3D 12, and transcribe.cpp
DefaultDirName={autopf}\Hush
DefaultGroupName=Hush
UsePreviousAppDir=yes
DirExistsWarning=no
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\dist
OutputBaseFilename=Hush-Setup-{#AppVersion}
SetupIconFile=..\assets\hush.ico
WizardImageFile=wizard-banner.bmp
WizardSmallImageFile=wizard-small.bmp
#if VER >= 0x06060000
WizardImageFileDynamicDark=wizard-banner.bmp
WizardSmallImageFileDynamicDark=wizard-small.bmp
#endif
UninstallDisplayIcon={app}\assets\hush.ico
UninstallDisplayName=Hush
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern dynamic
CloseApplications=yes
CloseApplicationsFilter=*.exe,*.dll
RestartApplications=no
DisableWelcomePage=yes
DisableDirPage=yes
DisableFinishedPage=yes
DisableReadyPage=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[InstallDelete]
; Clean up legacy Rust + WebView2 files when upgrading in-place from Hush 0.x
Type: files; Name: "{app}\hush-cleanup.exe"
Type: files; Name: "{app}\transcribe.dll"
Type: files; Name: "{app}\WebView2Loader.dll"
Type: files; Name: "{app}\ggml.dll"
Type: files; Name: "{app}\ggml-base.dll"
Type: files; Name: "{app}\ggml-vulkan.dll"
Type: files; Name: "{app}\ggml-cpu-*.dll"
Type: files; Name: "{app}\models\silero-vad-v6.2-F32.gguf"
Type: dirifempty; Name: "{app}\models"
Type: filesandordirs; Name: "{app}\licenses"
Type: filesandordirs; Name: "{localappdata}\Hush\webview"

[Files]
Source: "..\dist\Hush-Blood\noise\*"; DestDir: "{app}\noise"; Flags: ignoreversion
Source: "..\dist\Hush-Blood\hush.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\dist\Hush-Blood\assets\*"; DestDir: "{app}\assets"; Flags: ignoreversion recursesubdirs createallsubdirs; Excludes: "hush.rc"
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Hush"; Filename: "{app}\hush.exe"; IconFilename: "{app}\assets\hush.ico"; Comment: "Hush — Private Local Dictation"

[Run]
Filename: "{app}\hush.exe"; Flags: nowait skipifsilent

[UninstallDelete]
Type: filesandordirs; Name: "{localappdata}\Hush\webview"

[Code]
const
  HUSH_BLOOD_MUTEX  = 'Local\HushBloodDictationMutex';
  HUSH_LEGACY_MUTEX = 'Local\HushDictationSingleInstance';

  AudioKey = 'SOFTWARE\HushDenoiser';

function RunAudioAdmin(Args: String): Boolean;
var
  Code: Integer;
begin
  Result := ShellExec('runas', ExpandConstant('{app}\noise\apo-ctl.exe'), Args,
    '', SW_HIDE, ewWaitUntilTerminated, Code) and (Code = 0);
end;

function IsAnyHushRunning: Boolean;
begin
  Result := CheckForMutexes(HUSH_BLOOD_MUTEX) or CheckForMutexes(HUSH_LEGACY_MUTEX);
end;

procedure RequestRunningHushQuit;
var
  Msg: Longint;
  Retries: Integer;
begin
  if not IsAnyHushRunning then
    Exit;
  Msg := RegisterWindowMessage('HushRequestQuit');
  if Msg <> 0 then
    PostBroadcastMessage(Msg, 0, 0);
  Retries := 0;
  while IsAnyHushRunning and (Retries < 16) do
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
  if RegKeyExists(HKLM64, AudioKey) then
  begin
    if not RunAudioAdmin('remove-hush') then
      RaiseException('Microphone restoration failed or was cancelled. Run the uninstaller again and approve the Windows audio changes.');
  end;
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
