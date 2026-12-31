#ifndef MyAppVersion
  #define MyAppVersion "1.1.0"
#endif

#ifndef TargetReleaseDir
  #define TargetReleaseDir "..\..\target\release"
#endif

#ifndef OutputDir
  #define OutputDir "..\..\dist"
#endif

#define MyAppName "Noctis"
#define MyAppPublisher "NaufalSaputraa"
#define MyAppURL "https://github.com/NaufalSaputraa/Noctis"
#define MyDaemonExeName "pet-daemon.exe"
#define MySettingsExeName "pet-settings.exe"
#define MyStartupValueName "PetCompanion"
#define MyAppMutex "Local\PetCompanion_SingleInstance"

[Setup]
AppId={{8D6E4A2F-5C91-4B3E-9A74-2F1E6C8B0D5A}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL={#MyAppURL}/issues
AppUpdatesURL={#MyAppURL}/releases
PrivilegesRequired=lowest
DefaultDirName={localappdata}\Programs\{#MyAppName}
DefaultGroupName={#MyAppName}
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
SetupIconFile=..\..\apps\pet-settings\src-tauri\icons\icon.ico
UninstallDisplayIcon={app}\{#MyDaemonExeName}
UninstallDisplayName={#MyAppName}
OutputDir={#OutputDir}
OutputBaseFilename={#MyAppName}-v{#MyAppVersion}-x64-setup
CloseApplications=yes
CloseApplicationsFilter={#MyDaemonExeName},{#MySettingsExeName}
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "startup"; Description: "Run {#MyAppName} at Windows startup"; GroupDescription: "Startup options:"; Flags: unchecked

[Files]
Source: "{#TargetReleaseDir}\{#MyDaemonExeName}"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#TargetReleaseDir}\{#MySettingsExeName}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\assets\default-pet\noctis.petpack"; DestDir: "{app}\assets\default-pet"; Flags: ignoreversion
Source: "..\..\assets\packs\selene.petpack"; DestDir: "{app}\assets\packs"; Flags: ignoreversion

[Icons]
; Anti-orphan guardrail: never create a standalone shortcut to pet-settings.exe.
Name: "{autoprograms}\{#MyAppName}"; Filename: "{app}\{#MyDaemonExeName}"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyDaemonExeName}"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "{#MyStartupValueName}"; ValueData: """{app}\{#MyDaemonExeName}"""; Flags: uninsdeletevalue; Tasks: startup

[Run]
Filename: "{app}\{#MyDaemonExeName}"; Description: "Launch {#MyAppName}"; Flags: nowait postinstall skipifsilent

[Code]
procedure StopNoctisProcesses();
var
  ResultCode: Integer;
  Attempts: Integer;
begin
  { Stop settings UI first so it cannot be orphaned or hold files open. }
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/IM {#MySettingsExeName} /T /F', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);

  { Try graceful close of pet-daemon.exe and wait up to 2s for its mutex to clear. }
  if CheckForMutexes('{#MyAppMutex}') then
  begin
    Exec(ExpandConstant('{sys}\taskkill.exe'), '/IM {#MyDaemonExeName}', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
    Attempts := 0;
    while CheckForMutexes('{#MyAppMutex}') and (Attempts < 10) do
    begin
      Sleep(200);
      Attempts := Attempts + 1;
    end;
    { Force-stop fallback if the daemon did not exit in time. }
    if CheckForMutexes('{#MyAppMutex}') then
    begin
      Exec(ExpandConstant('{sys}\taskkill.exe'), '/IM {#MyDaemonExeName} /T /F', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
    end;
    Sleep(300);
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  StopNoctisProcesses();
  Result := '';
end;

function InitializeUninstall(): Boolean;
begin
  StopNoctisProcesses();
  Result := True;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  DataDir: String;
begin
  if CurUninstallStep = usPostUninstall then
  begin
    { Always clear startup entry even if it was enabled from inside Noctis Settings. }
    RegDeleteValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Run', '{#MyStartupValueName}');

    { Prompt only on interactive uninstall (not silent/upgrade). }
    DataDir := ExpandConstant('{userappdata}\{#MyStartupValueName}');
    if (not UninstallSilent) and DirExists(DataDir) then
    begin
      if MsgBox(
           'Do you also want to remove your Noctis configuration, logs, and imported .petpack files from:' + #13#10 + #13#10 +
           DataDir + '?',
           mbConfirmation,
           MB_YESNO or MB_DEFBUTTON2
         ) = IDYES then
      begin
        DelTree(DataDir, True, True, True);
      end;
    end;
  end;
end;
