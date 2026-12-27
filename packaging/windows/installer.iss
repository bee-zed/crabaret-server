; The installer. For one person, without administrator rights. build.ps1 gives Version, App (the finished folder) and Out.
[Setup]
AppId={{6B0E4C1B-6B0D-4C8E-9C0E-0B7A6C5D2F11}
AppName=Crabaret Server
AppVersion={#Version}
AppVerName=Crabaret Server {#Version}
AppPublisher=Crabaret
VersionInfoVersion={#Version}
PrivilegesRequired=lowest
DefaultDirName={autopf}\Crabaret Server
DisableProgramGroupPage=yes
DisableDirPage=auto
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
SetupIconFile=..\icons\crabaret-server.ico
UninstallDisplayIcon={app}\Crabaret Server.exe
; It is stopped below, in its own way
CloseApplications=no
OutputDir={#Out}
OutputBaseFilename=crabaret-server-{#Version}-windows-x64-setup

[Tasks]
Name: atsignin; Description: "Start when I sign in to Windows"; Flags: unchecked
Name: desktop; Description: "Icon on the desktop"; Flags: unchecked

[InstallDelete]
; Files of the web app have other names in each version
Type: filesandordirs; Name: "{app}\program\web"

[Files]
Source: "{#App}\*"; DestDir: "{app}"; Excludes: "\portable.txt,\Read me.txt,\Stop Crabaret Server.cmd"; Flags: ignoreversion recursesubdirs

[Icons]
Name: "{autoprograms}\Crabaret Server"; Filename: "{app}\Crabaret Server.exe"
Name: "{autoprograms}\Stop Crabaret Server"; Filename: "{app}\Crabaret Server.exe"; Parameters: "--stop"
Name: "{userdesktop}\Crabaret Server"; Filename: "{app}\Crabaret Server.exe"; Tasks: desktop
Name: "{userstartup}\Crabaret Server"; Filename: "{app}\Crabaret Server.exe"; Parameters: "--quiet"; Tasks: atsignin

[Run]
Filename: "{app}\Crabaret Server.exe"; Description: "Start Crabaret Server"; Flags: postinstall nowait skipifsilent

[UninstallRun]
Filename: "{app}\Crabaret Server.exe"; Parameters: "--stop --quiet"; RunOnceId: "stop"

[Code]
function PrepareToInstall(var NeedsRestart: Boolean): String;
var Code: Integer;
begin
  Result := '';
  if FileExists(ExpandConstant('{app}\Crabaret Server.exe')) then
    if not Exec(ExpandConstant('{app}\Crabaret Server.exe'), '--stop --quiet', '', SW_HIDE, ewWaitUntilTerminated, Code) or (Code <> 0) then
      Result := 'Crabaret Server is still running. Stop it with its icon near the clock, then try again.';
end;

{ Only what the server made itself, by name: whatever else somebody has put there stays }
procedure DeleteData(Folder: String);
begin
  DeleteFile(Folder + '\server.db'); DeleteFile(Folder + '\server.db-wal'); DeleteFile(Folder + '\server.db-shm');
  DeleteFile(Folder + '\config.json'); DeleteFile(Folder + '\config.json.part'); DeleteFile(Folder + '\secret'); DeleteFile(Folder + '\lock'); DeleteFile(Folder + '\running');
  DeleteFile(Folder + '\server.log'); DeleteFile(Folder + '\server.old.log');
  DelTree(Folder + '\subtitles', True, True, True);
  DelTree(Folder + '\watching', True, True, True);
  DelTree(Folder + '\prepared', True, True, True);
  DelTree(Folder + '\pictures', True, True, True);
  RemoveDir(Folder);
end;

procedure CurUninstallStepChanged(Step: TUninstallStep);
var Folder: String;
begin
  Folder := ExpandConstant('{localappdata}\Crabaret Server');
  if (Step = usPostUninstall) and DirExists(Folder) and not UninstallSilent then
    if MsgBox('Delete the settings, users and watched marks of Crabaret Server as well?' + #13#10#13#10 + 'Your films and series are not touched either way.', mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES then
      DeleteData(Folder);
end;
