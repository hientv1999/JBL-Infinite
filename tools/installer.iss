; Per-user Windows installer (Inno Setup 6). Built by package-windows.ps1, which passes Arch and IconFile.
#ifndef Arch
  #define Arch "x64"
#endif
#define Exe "..\dist\JBL-Infinite-windows-" + Arch + "\JBL-Infinite.exe"
#define Major
#define Minor
#define Rev
#define Build
#expr GetVersionComponents(Exe, Major, Minor, Rev, Build)
#define Version Str(Major) + "." + Str(Minor) + "." + Str(Rev)

[Setup]
; Never change AppId: upgrades and uninstall depend on it.
AppId={{6B0E5C53-6C0B-4C0E-9D53-2F0C1B7A94E1}
AppName=JBL Infinite
AppVersion={#Version}
AppVerName=JBL Infinite {#Version}
VersionInfoVersion={#Version}
DefaultDirName={autopf}\JBL Infinite
PrivilegesRequired=lowest
MinVersion=10.0.15063
#if Arch == "arm64"
ArchitecturesAllowed=arm64
ArchitecturesInstallIn64BitMode=arm64
#else
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
#endif
DisableProgramGroupPage=yes
; Restart Manager can't close a tray app whose window is hidden; see CloseInstalled.
CloseApplications=no
UninstallDisplayIcon={app}\Infinite.exe
#ifdef IconFile
SetupIconFile={#IconFile}
#endif
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
OutputDir=..\dist
OutputBaseFilename=JBL-Infinite-Setup-{#Arch}

[Files]
Source: "{#Exe}"; DestDir: "{app}"; DestName: "Infinite.exe"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion

; Shortcut name used by the first installer.
[InstallDelete]
Type: files; Name: "{autoprograms}\Infinite.lnk"

[Icons]
Name: "{autoprograms}\JBL Infinite"; Filename: "{app}\Infinite.exe"

[Run]
Filename: "{app}\Infinite.exe"; Description: "{cm:LaunchProgram,JBL Infinite}"; Flags: nowait postinstall skipifsilent

[Code]
// Ends only the installed copy (matched by path), not a portable one.
procedure CloseInstalled;
var
  Wmi, Procs, P: Variant;
  I: Integer;
begin
  try
    Wmi := CreateOleObject('WbemScripting.SWbemLocator');
    Wmi := Wmi.ConnectServer('.', 'root\cimv2');
    Procs := Wmi.ExecQuery('SELECT * FROM Win32_Process WHERE Name = "Infinite.exe"');
    for I := 0 to Procs.Count - 1 do
    begin
      P := Procs.ItemIndex(I);
      if not VarIsNull(P.ExecutablePath) then
        if CompareText(P.ExecutablePath, ExpandConstant('{app}\Infinite.exe')) = 0 then
        begin
          P.Terminate;
          Sleep(500);
        end;
    end;
  except
    Log('CloseInstalled: ' + GetExceptionMessage);
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  CloseInstalled;
  Result := '';
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usUninstall then
    CloseInstalled;
end;
