; The Windows installer, compiled by `cargo xtask installer`, which defines
; AppVersion, NumericVersion and SourceDir (the unpacked release archive).

#if !Defined(AppVersion) || !Defined(NumericVersion) || !Defined(SourceDir)
  #error Compile this with `cargo xtask installer --archive <zip> --out <dir>`
#endif

; What makes a later installer an upgrade of an earlier one. Never change it.
#define AppGuid "3986C6C9-0ABF-402E-B404-A7225607BDC3"
#define UninstallKey "Software\Microsoft\Windows\CurrentVersion\Uninstall\{" + AppGuid + "}_is1"
#define AppName "Sunlit Earth"
#define AppExe "sunlit-earth.exe"
#define Icons "..\icon\baked\hicolor"

; Names the app defines. A test in crates/sunlit-app/src/install.rs compares
; them with the app's constants.
#define AppMutex "sunlit-earth-app"
#define SessionEndClass "SunlitEarthSessionEnd"
#define RunKey "Software\Microsoft\Windows\CurrentVersion\Run"
#define ApprovedKey "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run"
#define RunValue "SunlitEarth"
#define DataFolder "SunlitEarth"

; The xtask's VM images, inside the data folder of whoever develops the app. A
; test in crates/xtask/src/commands/installer.rs compares it with the xtask's.
#define VmFolder "vm"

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
AllowCancelDuringInstall=no
RestartApplications=no
UninstallDisplayName={#AppName}
UninstallDisplayIcon={app}\{#AppExe}
SetupIconFile=..\icon\baked\sunlit-earth.ico
WizardStyle=modern
WizardSmallImageFile={#Icons}\64x64\apps\sunlit-earth.png,{#Icons}\128x128\apps\sunlit-earth.png,{#Icons}\256x256\apps\sunlit-earth.png
WizardImageFile={#Icons}\256x256\apps\sunlit-earth.png
Compression=lzma2/max
SolidCompression=yes

[Messages]
WizardSelectTasks=Install {#AppName} {#AppVersion}
SelectTasksLabel2=
SelectTasksDesc={#AppName} will be installed for your user account only. No administrator rights are needed.

[Tasks]
Name: "startmenuicon"; Description: "Create a &Start menu entry"
Name: "desktopicon"; Description: "Create a &desktop icon"; Flags: unchecked

[Files]
Source: "{#SourceDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs; BeforeInstall: RememberShipped

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExe}"; Tasks: startmenuicon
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
  NotRunningHint = 'If it is not running, another program may have {#AppExe} open, or the file is read-only.';
  PROCESS_QUERY_LIMITED_INFORMATION = $1000;
  SHARE_ALL = 7;
  OPEN_EXISTING = 3;
  LINK = $400;
  MaxPathLength = 32767;

var
  DeleteData: Boolean;
  Shipped: TStringList;
  EarlierTasks: String;
  ContentTop: Integer;

function FindWindowEx(Parent, After: HWND; ClassName: String; Title: HWND): HWND;
  external 'FindWindowExW@user32.dll stdcall';
function GetWindowThreadProcessId(Wnd: HWND; var ProcessId: DWORD): DWORD;
  external 'GetWindowThreadProcessId@user32.dll stdcall';
function OpenProcess(Access: DWORD; Inherit: BOOL; ProcessId: DWORD): THandle;
  external 'OpenProcess@kernel32.dll stdcall';
function QueryFullProcessImageName(Process: THandle; Flags: DWORD; Path: String; var Size: DWORD): BOOL;
  external 'QueryFullProcessImageNameW@kernel32.dll stdcall';
function CreateFile(Path: String; Access, Share: DWORD; Security: THandle; Disposition, Flags: DWORD; Template: THandle): THandle;
  external 'CreateFileW@kernel32.dll stdcall';
function GetFinalPathNameByHandle(Handle: THandle; Path: String; Size, Flags: DWORD): DWORD;
  external 'GetFinalPathNameByHandleW@kernel32.dll stdcall';
function CloseHandle(Handle: THandle): BOOL;
  external 'CloseHandle@kernel32.dll stdcall';
function GetFileAttributes(Path: String): Integer;
  external 'GetFileAttributesW@kernel32.dll stdcall';

function InitializeSetup: Boolean;
begin
  Shipped := TStringList.Create;
  Result := True;
end;

{ The first page has its only sentence below the title, so the choices take the
  place of the label above them. The last page stretches its picture over a tall
  area, and the icon is square. }
procedure InitializeWizard;
var
  Side, Gap: Integer;
begin
  with WizardForm do begin
    Gap := TasksList.Top - SelectTasksLabel.Top;
    SelectTasksLabel.Visible := False;
    TasksList.SetBounds(TasksList.Left, TasksList.Top - Gap, TasksList.Width, TasksList.Height + Gap);
    PageDescriptionLabel.Top := PageDescriptionLabel.Top + ScaleY(7);
    ContentTop := InnerNotebook.Top;
  end;
  with WizardForm.WizardBitmapImage2 do begin
    Side := Width * 3 div 4;
    SetBounds(Left + (Width - Side) div 2, Top + (Height - Side) div 2, Side, Side);
  end;
end;

{ The choices start right below the header; other pages keep Setup's distance. }
procedure CurPageChanged(CurPageID: Integer);
begin
  with WizardForm do
    if CurPageID = wpSelectTasks then begin
      NextButton.Caption := SetupMessage(msgButtonInstall);
      InnerNotebook.Top := MainPanel.Top + MainPanel.Height;
    end else
      InnerNotebook.Top := ContentTop;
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

{ The path of a file with every link in it resolved. }
function RealPath(Path: String): String;
var
  Handle: THandle;
  Size: DWORD;
begin
  Handle := CreateFile(Path, 0, SHARE_ALL, 0, OPEN_EXISTING, 0, 0);
  SetLength(Result, MaxPathLength);
  Size := GetFinalPathNameByHandle(Handle, Result, MaxPathLength, 0);
  CloseHandle(Handle);
  if (Size > 0) and (Size < MaxPathLength) then
    SetLength(Result, Size)
  else
    Result := Path;
end;

function ExeOfWindow(Wnd: HWND): String;
var
  ProcessId, Size: DWORD;
  Process: THandle;
begin
  Result := '';
  GetWindowThreadProcessId(Wnd, ProcessId);
  Process := OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, False, ProcessId);
  if Process = 0 then
    Exit;
  Size := MaxPathLength;
  SetLength(Result, Size);
  if QueryFullProcessImageName(Process, 0, Result, Size) then
    SetLength(Result, Size)
  else
    Result := '';
  CloseHandle(Process);
end;

procedure SendClose(AnyCopy: Boolean);
var
  Wnd: HWND;
  Exe: String;
begin
  Exe := RealPath(ExpandConstant('{app}\{#AppExe}'));
  Wnd := FindWindowEx(0, 0, '{#SessionEndClass}', 0);
  while Wnd <> 0 do begin
    if AnyCopy or (CompareText(RealPath(ExeOfWindow(Wnd)), Exe) = 0) then
      SendNotifyMessage(Wnd, WM_ENDSESSION, 1, ENDSESSION_CLOSEAPP);
    Wnd := FindWindowEx(0, Wnd, '{#SessionEndClass}', 0);
  end;
end;

{ A copy in another folder is not in the way of an install. It is in the way of
  an uninstall, because every copy uses the same data folder. }
function InTheWay(AnyCopy: Boolean): Boolean;
begin
  Result := ExeInUse or (AnyCopy and AppRunning);
end;

{ Restart Manager cannot close the app: wgpu keeps a hidden window that never
  answers it. The app's own listener for the end of the session does. }
function CloseApp(AnyCopy: Boolean): Boolean;
var
  Waited: Integer;
begin
  Waited := 0;
  while InTheWay(AnyCopy) and (Waited < CloseTimeout) do begin
    SendClose(AnyCopy);
    Sleep(PollInterval);
    Waited := Waited + PollInterval;
  end;
  Result := not InTheWay(AnyCopy);
  if Result then
    Log('{#AppName} is closed.')
  else
    Log('{#AppName} is still running.');
end;

{ Close the app if it is in the way, after asking unless Silent. False if it
  still is. }
function MakeWay(AnyCopy, Silent: Boolean): Boolean;
begin
  Result := not InTheWay(AnyCopy);
  if Result then
    Exit;
  if not Silent then
    if MsgBox('{#AppName} is running and will be closed.', mbInformation, MB_OKCANCEL) <> IDOK then
      Exit;
  Result := CloseApp(AnyCopy);
  while not Result and not Silent do begin
    if MsgBox('{#AppName} did not close.' + Paragraph +
      'Quit it from its tray icon, then click Retry.' + Paragraph + NotRunningHint,
      mbError, MB_RETRYCANCEL) <> IDRETRY then
      Exit;
    Result := CloseApp(AnyCopy);
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  if not MakeWay(False, WizardSilent) then
    Result := '{#AppName} is still running. Quit it from its tray icon and try again.' +
      Paragraph + NotRunningHint;
end;

procedure RememberShipped;
begin
  Shipped.Add(ExpandConstant(CurrentFilename));
end;

function IsLink(Path: String): Boolean;
var
  Attributes: Integer;
begin
  Attributes := GetFileAttributes(Path);
  Result := (Attributes <> -1) and (Attributes and LINK <> 0);
end;

{ The files an earlier version installed and this one does not have. }
procedure RemoveStaleFiles(Dir: String);
var
  Found: TFindRec;
  Path: String;
begin
  if IsLink(Dir) or not FindFirst(Dir + '\*', Found) then
    Exit;
  try
    repeat
      Path := Dir + '\' + Found.Name;
      if Found.Attributes and FILE_ATTRIBUTE_DIRECTORY <> 0 then begin
        if (Found.Name <> '.') and (Found.Name <> '..') then
          RemoveStaleFiles(Path);
      end else if Shipped.IndexOf(Path) < 0 then begin
        if DeleteFile(Path) then
          Log('Removed a file this version does not have: ' + Path)
        else
          Log('Could not remove a file this version does not have: ' + Path);
      end;
    until not FindNext(Found);
  finally
    FindClose(Found);
  end;
end;

{ Setup leaves a shortcut in place when its box is unticked in an upgrade. One it
  never created is the user's own and stays. }
procedure RemoveDeselectedShortcut(Task, Folder: String);
begin
  if (Pos(',' + Task + ',', ',' + EarlierTasks + ',') > 0) and not WizardIsTaskSelected(Task) then
    DeleteFile(ExpandConstant(Folder + '\{#AppName}.lnk'));
end;

{ Only once every file is in place, so that a failed upgrade takes nothing away
  from the version that was there. }
procedure CurStepChanged(CurStep: TSetupStep);
begin
  case CurStep of
    ssInstall:
      RegQueryStringValue(HKCU, '{#UninstallKey}', 'Inno Setup: Selected Tasks', EarlierTasks);
    ssPostInstall:
      begin
        RemoveStaleFiles(ExpandConstant('{app}\textures'));
        RemoveDeselectedShortcut('startmenuicon', '{autoprograms}');
        RemoveDeselectedShortcut('desktopicon', '{autodesktop}');
      end;
  end;
end;

function DataDir: String;
begin
  Result := ExpandConstant('{localappdata}\{#DataFolder}');
end;

function VmDir: String;
begin
  Result := DataDir + '\{#VmFolder}';
end;

function AskDeleteData: Boolean;
var
  Kept: String;
begin
  Result := False;
  if UninstallSilent or not DirExists(DataDir) then
    Exit;
  if DirExists(VmDir) then
    Kept := Paragraph + 'The virtual machine images in its {#VmFolder} folder are kept.';
  Result := MsgBox('Delete the settings and data of {#AppName} too?' + Paragraph +
    DataDir + Paragraph +
    'This folder holds the settings, the caches and the generated wallpapers, ' +
    'possibly including the one on your desktop. A copy of {#AppName} installed ' +
    'with Scoop or unpacked from an archive uses the same folder.' + Kept,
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

{ False if something other than the VM images is left. A link is removed and
  what it points to is not. }
function DeleteDataFolder: Boolean;
var
  Found: TFindRec;
begin
  Result := True;
  if not IsLink(DataDir) and FindFirst(DataDir + '\*', Found) then
    try
      repeat
        if (Found.Name <> '.') and (Found.Name <> '..') and
          (CompareText(Found.Name, '{#VmFolder}') <> 0) then
          if not DelTree(DataDir + '\' + Found.Name,
            Found.Attributes and FILE_ATTRIBUTE_DIRECTORY <> 0, True, True) then
            Result := False;
      until not FindNext(Found);
    finally
      FindClose(Found);
    end;
  if not RemoveDir(DataDir) and not DirExists(VmDir) then
    Result := False;
end;

procedure RemoveData;
begin
  if AppRunning then begin
    MsgBox('{#AppName} was started again, so its settings and data were kept in' +
      Paragraph + DataDir, mbInformation, MB_OK);
    Exit;
  end;
  if not DeleteDataFolder then
    MsgBox('Some of the settings and data could not be deleted from' +
      Paragraph + DataDir, mbError, MB_OK);
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  case CurUninstallStep of
    usAppMutexCheck:
      begin
        DeleteData := AskDeleteData;
        { Last, so that nothing waits for an answer between this and the
          removal, and the app cannot be started again meanwhile. }
        if not MakeWay(True, UninstallSilent) then
          Abort;
      end;
    usUninstall:
      RemoveStartupEntry;
    usPostUninstall:
      if DeleteData then
        RemoveData;
  end;
end;
