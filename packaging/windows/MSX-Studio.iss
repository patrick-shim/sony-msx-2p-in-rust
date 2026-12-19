; The release payload is assembled by build-package.ps1.
; The program owns only {app}; the user's separate data directory is never removed.
#ifndef PayloadRoot
  #error Pass PayloadRoot using build-package.ps1
#endif
#ifndef PackageOutput
  #error Pass PackageOutput using build-package.ps1
#endif
#ifndef AppVersion
  #error Pass AppVersion using build-package.ps1
#endif

[Setup]
#ifdef LifecycleFixture
AppId=MSXStudio.ReleaseFixture.{#FixtureIdentity}
AppName=MSX Studio Release Fixture {#FixtureIdentity}
DefaultDirName={#FixtureRoot}\program-default
CloseApplications=no
#else
  #ifdef SetupSelfTest
AppId={{BFCE1AE6-81E0-48CB-A671-F0B6A307D0C8}
  #else
AppId={{F1A4FF41-9F03-4A64-ABFC-3E8AB847A4A4}
  #endif
AppName=MSX Studio
DefaultDirName={localappdata}\Programs\MSX Studio
CloseApplications=yes
#endif
AppVersion={#AppVersion}
AppPublisher=MSX Studio contributors
AppComments=Independent Sony HB-F1XV emulator
PrivilegesRequired=lowest
#ifndef AppPlatform
  #define AppPlatform "x64"
#endif
#if AppPlatform == "arm64"
; The 32-bit bootstrap runs on both Windows 10 and 11 on ARM.
; Only the native ARM64 app payload is installed.
SetupArchitecture=x86
ArchitecturesAllowed=arm64
ArchitecturesInstallIn64BitMode=arm64
#else
SetupArchitecture=x64
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
#endif
MinVersion=10.0.17763
UsePreviousAppDir=yes
DisableWelcomePage=no
DisableDirPage=no
DisableProgramGroupPage=yes
WizardStyle=modern dynamic windows11
WizardImageFile=assets\sidebar.png
WizardImageFileDynamicDark=assets\sidebar.png
WizardSmallImageFile=..\..\crates\msx-desktop\assets\branding\msx-studio-256.png
WizardSmallImageFileDynamicDark=..\..\crates\msx-desktop\assets\branding\msx-studio-256.png
WizardImageStretch=yes
SetupIconFile=..\..\crates\msx-desktop\assets\branding\msx-studio.ico
UninstallDisplayIcon={app}\MSX Studio.exe
UninstallDisplayName=MSX Studio
OutputDir={#PackageOutput}
OutputBaseFilename=MSX-Studio-{#AppVersion}-windows-{#AppPlatform}-Setup
Compression=lzma2/ultra64
SolidCompression=yes
CloseApplicationsFilter=MSX Studio.exe
RestartApplications=no
SetupLogging=yes
VersionInfoVersion={#AppVersion}.0
VersionInfoProductName=MSX Studio
VersionInfoDescription=MSX Studio setup

[Tasks]
Name: desktopicon; Description: "Create a &desktop shortcut"; Flags: unchecked

[Dirs]
; A direct launch must find the recorded directory even when the user unchecks
; Launch on the finish page. The program owns none of the contents here.
Name: "{code:SelectedWorkspace}"; Flags: uninsneveruninstall

[Files]
Source: "{#PayloadRoot}\MSX Studio.exe"; DestDir: "{app}"; Flags: ignoreversion
; Preserve installed firmware and starter batteries while refreshing other assets.
Source: "{#PayloadRoot}\assets\*.rom"; DestDir: "{app}\assets"; Flags: onlyifdoesntexist recursesubdirs skipifsourcedoesntexist
Source: "{#PayloadRoot}\assets\*.sram"; DestDir: "{app}\assets"; Flags: onlyifdoesntexist recursesubdirs skipifsourcedoesntexist
Source: "{#PayloadRoot}\assets\*"; Excludes: "*.rom,*.sram"; DestDir: "{app}\assets"; Flags: ignoreversion recursesubdirs createallsubdirs skipifsourcedoesntexist
Source: "{#PayloadRoot}\NOTICES.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#PayloadRoot}\notices\*"; DestDir: "{app}\notices"; Flags: ignoreversion
Source: "{#PayloadRoot}\payload-manifest.json"; DestDir: "{app}"; Flags: ignoreversion
; Track ownership for uninstall without replacing a valid locator during file
; copying. The selected path is published atomically at ssPostInstall below.
#ifndef LegacyFixture
Source: "workspace-location.template"; DestDir: "{app}"; DestName: "workspace-location.txt"; Flags: onlyifdoesntexist
#endif

[Icons]
#ifdef LifecycleFixture
Name: "{autoprograms}\MSX Studio Release Fixture {#FixtureIdentity}"; Filename: "{app}\MSX Studio.exe"; Parameters: "{code:WorkspaceArguments}"; WorkingDir: "{app}"; AppUserModelID: MSXStudio.ReleaseFixture.{#FixtureIdentity}
#else
Name: "{autoprograms}\MSX Studio"; Filename: "{app}\MSX Studio.exe"; Parameters: "{code:WorkspaceArguments}"; WorkingDir: "{app}"; AppUserModelID: MSXStudio.Desktop
Name: "{autodesktop}\MSX Studio"; Filename: "{app}\MSX Studio.exe"; Parameters: "{code:WorkspaceArguments}"; WorkingDir: "{app}"; AppUserModelID: MSXStudio.Desktop; Tasks: desktopicon
#endif

[Run]
#ifndef LifecycleFixture
#ifndef SetupSelfTest
Filename: "{app}\MSX Studio.exe"; Parameters: "--initialize-workspace {code:WorkspaceArguments}"; WorkingDir: "{app}"; StatusMsg: "Preparing missing firmware and FM-PAC files…"; Flags: runhidden waituntilterminated
Filename: "{app}\MSX Studio.exe"; Parameters: "{code:WorkspaceArguments}"; WorkingDir: "{app}"; Description: "Launch MSX Studio"; Flags: nowait postinstall skipifsilent
#endif
#endif

[Code]
var
  WorkspacePage: TInputDirWizardPage;

function NativeFileAttributes(Path: String): LongWord;
  external 'GetFileAttributesW@kernel32.dll stdcall';
function NativeMoveFileEx(ExistingPath, NewPath: String; Flags: LongWord): Boolean;
  external 'MoveFileExW@kernel32.dll stdcall';
function NativeTempFileName(Directory, Prefix: String; Unique: LongWord; Buffer: String): LongWord;
  external 'GetTempFileNameW@kernel32.dll stdcall';
function NativeOpenProcess(Access, Inherit, ProcessId: LongWord): THandle;
  external 'OpenProcess@kernel32.dll stdcall';
function NativeWaitForSingleObject(Handle: THandle; Timeout: LongWord): LongWord;
  external 'WaitForSingleObject@kernel32.dll stdcall';
function NativeCloseHandle(Handle: THandle): Boolean;
  external 'CloseHandle@kernel32.dll stdcall';

{ Only wait on the launching process. Never terminate another session. }
function StudioExited(ProcessId: String; Timeout: LongWord): Boolean;
var
  Id: Integer;
  Handle: THandle;
begin
  Result := ProcessId = '';
  if Result then Exit;
  Id := StrToIntDef(ProcessId, 0);
  if (Id <= 0) or (IntToStr(Id) <> ProcessId) then Exit;
  Handle := NativeOpenProcess($00100000, 0, Id); { SYNCHRONIZE }
  if Handle = 0 then
  begin
    { An already exited PID returns ERROR_INVALID_PARAMETER. Access denied
      and all other errors must stop the update before file replacement. }
    Result := DLLGetLastError = 87;
    Exit;
  end;
  try
    Result := NativeWaitForSingleObject(Handle, Timeout) = 0;
  finally
    NativeCloseHandle(Handle);
  end;
end;

function InTree(Path, Parent: String): Boolean;
begin
  Result := Pos(AddBackslash(Lowercase(ExpandFileName(Parent))),
    AddBackslash(Lowercase(ExpandFileName(Path)))) = 1;
end;

function PathError(Path: String; ProgramFolder: Boolean): String;
var
  Parent, Tail: String;
  Attributes: LongWord;
  Separator, Index: Integer;
begin
  Result := '';
  if (Length(Path) < 4) or (Length(Path) > 4096) or (Pos('"', Path) > 0) or
     (Copy(Path, 1, 4) = '\\?\') or (Copy(Path, 1, 4) = '\\.\') or
     not (((Copy(Path, 2, 2) = ':\') and
       (Uppercase(Copy(Path, 1, 1)) >= 'A') and
       (Uppercase(Copy(Path, 1, 1)) <= 'Z')) or (Copy(Path, 1, 2) = '\\')) then
  begin
    Result := 'Choose a complete folder path below a drive or network-share root.';
    Exit;
  end;
  for Index := 1 to Length(Path) do
    if (Ord(Path[Index]) < 32) or (Pos(Path[Index], '<>|?*') > 0) or
       ((Path[Index] = ':') and (Index <> 2)) then
    begin
      Result := 'The folder path contains unsupported characters.';
      Exit;
    end;
  if Copy(Path, 1, 2) = '\\' then
  begin
    Tail := Copy(Path, 3, Length(Path));
    Separator := Pos('\', Tail);
    if Separator > 0 then Tail := Copy(Tail, Separator + 1, Length(Tail));
    if (Separator = 0) or (Pos('\', Tail) = 0) or
       (Pos('\', Tail) = Length(Tail)) then
    begin
      Result := 'Choose a folder below the network-share root.';
      Exit;
    end;
  end;
  Parent := RemoveBackslashUnlessRoot(ExpandFileName(Path));
  if Length(Parent) < 4 then
  begin
    Result := 'Choose a folder below the drive root.';
    Exit;
  end;
  while Parent <> '' do
  begin
    Attributes := NativeFileAttributes(Parent);
    if Attributes <> $FFFFFFFF then
    begin
      if (Attributes and $400) <> 0 then
      begin
        Result := 'Choose a direct folder path without junctions or symbolic links.';
        Exit;
      end;
      if (Attributes and $10) = 0 then
      begin
        Result := 'The selected path contains a file. Choose a folder.';
        Exit;
      end;
    end;
    if (CompareText(ExtractFileName(Parent), 'sony-msx-hbf1xv-codex') = 0) or
       (ProgramFolder and FileExists(AddBackslash(Parent) + 'Cargo.toml')) or
       (FileExists(AddBackslash(Parent) + 'CMakeLists.txt') and
        FileExists(AddBackslash(Parent) + 'src\main.cpp')) then
    begin
      Result := 'Source and read-only reference folders cannot be setup targets. ' +
        'Choose a separate program and data folder.';
      Exit;
    end;
    Tail := ExtractFileDir(Parent);
    if Tail = Parent then Break;
    Parent := Tail;
  end;
  if InTree(Path, ExpandConstant('{win}')) or
     InTree(Path, ExpandConstant('{pf32}')) or
     InTree(Path, ExpandConstant('{pf64}')) then
    Result := 'Choose a writable per-user folder outside Windows and Program Files.';
end;

function WorkspacePath: String;
begin
  Result := RemoveBackslashUnlessRoot(Trim(WorkspacePage.Values[0]));
end;

function WorkspaceArguments(Param: String): String;
begin
  Result := '--workspace "' + WorkspacePath + '"';
end;

function SelectedWorkspace(Param: String): String;
begin
  Result := WorkspacePath;
end;

function AdjacentWorkspace(SetupDirectory: String): String;
var
  Candidate: String;
  Attempt: Integer;
begin
  Result := '';
  Candidate := RemoveBackslashUnlessRoot(ExpandFileName(SetupDirectory));
  for Attempt := 0 to 1 do
  begin
    if FileExists(AddBackslash(Candidate) + 'Cargo.toml') and
       DirExists(AddBackslash(Candidate) + 'local\saves') and
       DirExists(AddBackslash(Candidate) + 'roms') and
       DirExists(AddBackslash(Candidate) + 'disks') and
       (PathError(Candidate, False) = '') then
    begin
      Result := Candidate;
      Exit;
    end;
    Candidate := ExtractFileDir(Candidate);
    if Candidate = '' then Exit;
  end;
end;

function ChooseWorkspace(ExplicitPath, PreviousPath, AdjacentPath, DefaultPath: String): String;
begin
  if Trim(ExplicitPath) <> '' then Result := ExplicitPath
  else if Trim(PreviousPath) <> '' then Result := PreviousPath
  else if Trim(AdjacentPath) <> '' then Result := AdjacentPath
  else Result := DefaultPath;
end;

#ifdef LifecycleFixture
function InitializeSetup: Boolean;
begin
  { A fixture cannot be installed by double-clicking or by another input source.
    It has a unique identity and never closes apps or launches its dummy payload. }
  Result := WizardSilent and
    (ExpandConstant('{param:LIFECYCLEFIXTURE|}') = '{#FixtureIdentity}');
end;
#endif

#ifdef SetupSelfTest
var
  SelfTestFailures, SelfTestCount: Integer;

procedure Expect(Value: Boolean; Name: String);
begin
  SelfTestCount := SelfTestCount + 1;
  if not Value then
  begin
    SelfTestFailures := SelfTestFailures + 1;
    Log('MSX_SETUP_SELFTEST_FAIL: ' + Name);
  end;
end;

function InitializeSetup: Boolean;
var
  Root, Portable: String;
begin
  { Test builds always exit here, before wizard construction or install writes. }
  SelfTestFailures := 0;
  SelfTestCount := 0;
  Root := ExpandConstant('{param:SELFTESTROOT|}');
  Portable := AddBackslash(Root) + 'portable';
  Expect(StudioExited('', 0), 'manual installation needs no process ID');
  Expect(not StudioExited('invalid', 0), 'malformed update process rejected');
  Expect(not StudioExited('0', 0), 'invalid zero process rejected');
  Expect(not StudioExited(ExpandConstant('{param:UPDATEPID|}'), 0), 'running updater parent blocks replacement');
  Expect(ChooseWorkspace('explicit', 'previous', 'adjacent', 'default') = 'explicit', 'explicit first');
  Expect(ChooseWorkspace('', 'previous', 'adjacent', 'default') = 'previous', 'previous second');
  Expect(ChooseWorkspace('', '', 'adjacent', 'default') = 'adjacent', 'adjacent third');
  Expect(ChooseWorkspace('', '', '', 'default') = 'default', 'per-user fallback');
  Expect(ChooseWorkspace(' ', ' ', '', 'default') = 'default', 'blank choices');
  Expect(AdjacentWorkspace(AddBackslash(Portable) + 'dist') = Portable, 'installer in dist');
  Expect(AdjacentWorkspace(Portable) = Portable, 'installer in workspace');
  Expect(AdjacentWorkspace(AddBackslash(Root) + 'plain') = '', 'copied installer elsewhere');
  Expect(PathError(Portable, False) = '', 'existing Rust workspace allowed as data');
  Expect(PathError(Portable, True) <> '', 'Rust workspace blocked as program');
  Expect(PathError(AddBackslash(Root) + 'sony-msx-hbf1xv-codex\missing', False) <> '', 'reference data blocked');
  Expect(PathError(AddBackslash(Root) + 'sony-msx-hbf1xv-codex\missing', True) <> '', 'reference install blocked');
  Expect(PathError(AddBackslash(Root) + 'cmake-reference\missing', True) <> '', 'reference source markers blocked');
  Expect(PathError('C:\', False) <> '', 'drive root blocked');
  Expect(PathError('\\server\share', False) <> '', 'network-share root blocked');
  Expect(PathError(AddBackslash(Root) + 'linked\child', True) <> '', 'linked ancestry blocked');
  Expect(InTree(AddBackslash(Root) + 'program\data', AddBackslash(Root) + 'program'), 'inside program detected');
  Expect(not InTree(AddBackslash(Root) + 'program-other', AddBackslash(Root) + 'program'), 'sibling prefix allowed');
  Expect(PathError(ExpandConstant('{win}'), True) <> '', 'Windows program target blocked');
  if SelfTestFailures = 0 then
    Log(Format('MSX_SETUP_SELFTEST_PASS: %d assertions', [SelfTestCount]));
  Result := False;
end;
#endif

procedure InitializeWizard;
begin
  WorkspacePage := CreateInputDirPage(wpSelectDir,
    'Your MSX data', 'Choose where to keep your library, settings and saves.',
    'Use an existing MSX Studio workspace to keep using its games and saves. ' +
    'Setup adds missing firmware, FM-PAC and a blank starter battery. ' +
    'Existing files always take priority. Uninstalling keeps this data folder.', False, '');
  WorkspacePage.Add('Data folder:');
  #ifdef LifecycleFixture
  WorkspacePage.Values[0] := ChooseWorkspace(ExpandConstant('{param:DATADIR|}'),
    GetPreviousData('Workspace', ''), '', '{#FixtureRoot}\data-default');
  #else
  WorkspacePage.Values[0] := ChooseWorkspace(ExpandConstant('{param:DATADIR|}'),
    GetPreviousData('Workspace', ''), AdjacentWorkspace(ExpandConstant('{src}')),
    ExpandConstant('{localappdata}\MSX Studio'));
  #endif
end;

function WorkspaceError: String;
var
  DataPath, AppPath: String;
begin
  Result := '';
  DataPath := WorkspacePath;
  Result := PathError(DataPath, False);
  if Result <> '' then Exit;
  AppPath := AddBackslash(Lowercase(ExpandFileName(WizardDirValue)));
  if Pos(AppPath, AddBackslash(Lowercase(ExpandFileName(DataPath)))) = 1 then
  begin
    Result := 'Choose a data folder outside the program folder so uninstalling ' +
      'cannot remove your data.';
  end;
end;

function NextButtonClick(CurPageID: Integer): Boolean;
var
  Error: String;
begin
  Result := True;
  if CurPageID = wpSelectDir then Error := PathError(WizardDirValue, True)
  else if CurPageID = WorkspacePage.ID then Error := WorkspaceError
  else Exit;
  Result := Error = '';
  if not Result then MsgBox(Error, mbError, MB_OK);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  #ifdef PreviewOnly
    Result := 'Preview only. Installation is disabled in this synthetic wizard.';
    Exit;
  #endif
  { Silent installation must validate too, even though the page was not shown. }
  Result := PathError(WizardDirValue, True);
  if Result = '' then Result := WorkspaceError;
  if (Result = '') and (not StudioExited(ExpandConstant('{param:UPDATEPID|}'), 15000)) then
    Result := 'Could not confirm that MSX Studio exited. Close it and retry the update.';
  #ifdef LifecycleFixture
  if (Result = '') and
     (not InTree(WizardDirValue, '{#FixtureRoot}') or
      not InTree(WorkspacePath, '{#FixtureRoot}')) then
    Result := 'Release fixtures must remain inside their owned temporary root.';
  #endif
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  TempPath, Buffer: String;
  Lines: TArrayOfString;
begin
  #ifdef LegacyFixture
  Exit;
  #endif
  if CurStep <> ssPostInstall then Exit;
  SetArrayLength(Lines, 2);
  Lines[0] := 'MSX-STUDIO-WORKSPACE/1';
  Lines[1] := WorkspacePath;
  Buffer := StringOfChar(#0, 32768);
  if NativeTempFileName(ExpandConstant('{app}'), 'msx', 0, Buffer) = 0 then
    RaiseException('Could not allocate a temporary locator beside the application. Setup cannot finish safely.');
  TempPath := Copy(Buffer, 1, Pos(#0, Buffer) - 1);
  try
    if not SaveStringsToUTF8FileWithoutBOM(TempPath, Lines, False) then
      RaiseException('Could not save the selected data folder. Setup cannot finish safely.');
    { MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH. This replaces the
      installer-owned locator entry, never files in the selected data folder. }
    if not NativeMoveFileEx(TempPath, ExpandConstant('{app}\workspace-location.txt'), 9) then
      RaiseException('Could not publish the selected data folder. Setup cannot finish safely.');
  finally
    if FileExists(TempPath) then DeleteFile(TempPath);
  end;
end;

procedure RegisterPreviousData(PreviousDataKey: Integer);
begin
  SetPreviousData(PreviousDataKey, 'Workspace', WorkspacePath);
end;

function UpdateReadyMemo(Space, NewLine, MemoUserInfoInfo, MemoDirInfo,
  MemoTypeInfo, MemoComponentsInfo, MemoGroupInfo, MemoTasksInfo: String): String;
begin
  Result := MemoDirInfo + NewLine + NewLine + 'Data folder:' + NewLine +
    Space + WorkspacePath + NewLine + NewLine +
    'Your games, saves and settings remain in the data folder after uninstall.';
  if MemoTasksInfo <> '' then Result := Result + NewLine + NewLine + MemoTasksInfo;
end;
