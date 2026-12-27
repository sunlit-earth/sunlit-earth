; The Windows installer, compiled by `cargo xtask installer`, which defines
; AppVersion, NumericVersion and SourceDir (the unpacked release archive).

#if !Defined(AppVersion) || !Defined(NumericVersion) || !Defined(SourceDir)
  #error Compile this with `cargo xtask installer --archive <zip> --out <dir>`
#endif

; What makes a later installer an upgrade of an earlier one. Never change it.
#define AppGuid "3986C6C9-0ABF-402E-B404-A7225607BDC3"
#define AppName "Sunlit Earth"
#define AppExe "sunlit-earth.exe"

; Names the app defines. A test in crates/sunlit-app/src/install.rs compares
; them with the app's constants.
#define AppMutex "sunlit-earth-app"
#define SessionEndClass "SunlitEarthSessionEnd"
#define RunKey "Software\Microsoft\Windows\CurrentVersion\Run"
#define ApprovedKey "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run"
#define RunValue "SunlitEarth"
#define DataFolder "SunlitEarth"

[Setup]
AppId={{{#AppGuid}}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher=Sunlit Earth
AppPublisherURL=https://sunlit.earth
AppSupportURL=https://github.com/sunlit-earth/sunlit-earth/issues
AppUpdatesURL=https://github.com/sunlit-earth/sunlit-earth/releases
VersionInfoVersion={#NumericVersion}
PrivilegesRequired=lowest
MinVersion=10.0
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
DefaultDirName={autopf}\{#AppName}
DirExistsWarning=no
DisableWelcomePage=yes
DisableDirPage=yes
DisableProgramGroupPage=yes
DisableReadyPage=yes
RestartApplications=no
UninstallDisplayName={#AppName}
UninstallDisplayIcon={app}\{#AppExe}
SetupIconFile=..\icon\baked\sunlit-earth.ico
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes

[Messages]
SelectTasksLabel2=Setup will install [name] for your user account. Click Install to continue.

[Tasks]
Name: "desktopicon"; Description: "Create a &desktop icon"; Flags: unchecked

[InstallDelete]
Type: filesandordirs; Name: "{app}\textures"

[Files]
Source: "{#SourceDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExe}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#AppExe}"; Description: "Launch {#AppName}"; Flags: nowait postinstall skipifsilent

[Code]
const
  WM_ENDSESSION = $0016;
  ENDSESSION_CLOSEAPP = 1;
  CloseTimeout = 10000;
  PollInterval = 200;
  Paragraph = #13#10#13#10;

var
  DeleteData: Boolean;

procedure CurPageChanged(CurPageID: Integer);
begin
  if CurPageID = wpSelectTasks then
    WizardForm.NextButton.Caption := SetupMessage(msgButtonInstall);
end;

{ Only tray mode holds the mutex; the window exists in every mode. }
function AppRunning: Boolean;
begin
  Result := CheckForMutexes('{#AppMutex}') or
    (FindWindowByClassName('{#SessionEndClass}') <> 0);
end;

{ The process outlives its mutex and its windows by a moment, and Windows
  refuses to open a running executable for writing. }
function ExeInUse: Boolean;
var
  Exe: String;
  Stream: TFileStream;
begin
  Result := False;
  Exe := ExpandConstant('{app}\{#AppExe}');
  if FileExists(Exe) then
    try
      Stream := TFileStream.Create(Exe, fmOpenReadWrite or fmShareDenyNone);
      Stream.Free;
    except
      Result := True;
    end;
end;

{ Restart Manager cannot close the app: wgpu keeps a hidden window that never
  answers it. The app's own listener for the end of the session does. }
function CloseApp: Boolean;
var
  Waited: Integer;
  Wnd: HWND;
begin
  Waited := 0;
  while (AppRunning or ExeInUse) and (Waited < CloseTimeout) do begin
    Wnd := FindWindowByClassName('{#SessionEndClass}');
    if Wnd <> 0 then
      SendNotifyMessage(Wnd, WM_ENDSESSION, 1, ENDSESSION_CLOSEAPP);
    Sleep(PollInterval);
    Waited := Waited + PollInterval;
  end;
  Result := not AppRunning;
  if Result then
    Log('{#AppName} is closed.')
  else
    Log('{#AppName} is still running.');
end;

{ Close the app, after asking unless Silent. False if it still runs. }
function CloseAppAfterAsking(Silent: Boolean): Boolean;
begin
  Result := False;
  if not Silent then
    if MsgBox('{#AppName} is running and will be closed.', mbInformation, MB_OKCANCEL) <> IDOK then
      Exit;
  Result := CloseApp;
  while not Result and not Silent do begin
    if MsgBox('{#AppName} did not close.' + Paragraph +
      'Quit it from its tray icon, then click Retry.', mbError, MB_RETRYCANCEL) <> IDRETRY then
      Exit;
    Result := CloseApp;
  end;
end;

{ A copy running from another folder is not in the way of an install. }
function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  if AppRunning and ExeInUse then
    if not CloseAppAfterAsking(WizardSilent) then
      Result := '{#AppName} is still running. Quit it from its tray icon and try again.';
end;

function DataDir: String;
begin
  Result := ExpandConstant('{localappdata}\{#DataFolder}');
end;

function AskDeleteData: Boolean;
begin
  Result := False;
  if UninstallSilent or not DirExists(DataDir) then
    Exit;
  Result := MsgBox('Delete the settings and data of {#AppName} too?' + Paragraph +
    DataDir + Paragraph +
    'This folder holds the settings, the caches and the generated wallpapers, ' +
    'possibly including the one on your desktop. A copy of {#AppName} installed ' +
    'with Scoop or unpacked from an archive uses the same folder.',
    mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES;
end;

{ The executable a startup command line names: up to the closing quote, or to
  the first space where it is not quoted. }
function ProgramOf(CommandLine: String): String;
var
  Stop: Integer;
begin
  if Copy(CommandLine, 1, 1) = '"' then begin
    Delete(CommandLine, 1, 1);
    Stop := Pos('"', CommandLine);
  end else
    Stop := Pos(' ', CommandLine);
  if Stop > 0 then
    Result := Copy(CommandLine, 1, Stop - 1)
  else
    Result := CommandLine;
end;

procedure RemoveStartupEntry;
var
  CommandLine: String;
begin
  if not RegQueryStringValue(HKCU, '{#RunKey}', '{#RunValue}', CommandLine) then
    Exit;
  if CompareText(ExtractFileDir(ProgramOf(CommandLine)),
    RemoveBackslash(ExpandConstant('{app}'))) <> 0 then begin
    Log('The startup entry starts another copy and stays: ' + CommandLine);
    Exit;
  end;
  RegDeleteValue(HKCU, '{#RunKey}', '{#RunValue}');
  RegDeleteValue(HKCU, '{#ApprovedKey}', '{#RunValue}');
end;

procedure RemoveData;
begin
  if AppRunning then begin
    MsgBox('{#AppName} was started again, so its settings and data were kept in' +
      Paragraph + DataDir, mbInformation, MB_OK);
    Exit;
  end;
  if not DelTree(DataDir, True, True, True) then
    MsgBox('Some of the settings and data could not be deleted from' +
      Paragraph + DataDir, mbError, MB_OK);
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  case CurUninstallStep of
    usAppMutexCheck:
      begin
        if AppRunning then
          if not CloseAppAfterAsking(UninstallSilent) then
            Abort;
        DeleteData := AskDeleteData;
      end;
    usUninstall:
      RemoveStartupEntry;
    usPostUninstall:
      if DeleteData then
        RemoveData;
  end;
end;
