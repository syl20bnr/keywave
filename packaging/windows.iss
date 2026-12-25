[Setup]
AppId=com.syl20bnr.keywave
AppName=Keywave
AppVersion={#AppVersion}
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=lowest
DefaultDirName={autopf}\Keywave
DisableProgramGroupPage=yes
SetupIconFile=Keywave.ico
UninstallDisplayName=Keywave
UninstallDisplayIcon={app}\Keywave.exe
OutputDir=..\dist
OutputBaseFilename=Keywave-windows-x86_64-setup
#ifdef SignKeywave
SignTool=KeywaveSigner
SignedUninstaller=yes
#endif

[Files]
#ifdef SignKeywave
Source: "..\dist\Keywave.exe"; DestDir: "{app}"; Flags: ignoreversion sign
#else
Source: "..\dist\Keywave.exe"; DestDir: "{app}"; Flags: ignoreversion
#endif
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\THIRD-PARTY-NOTICES.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Keywave"; Filename: "{app}\Keywave.exe"

[Code]
const
  RunKey = 'Software\Microsoft\Windows\CurrentVersion\Run';

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Command: String;
begin
  { A portable copy can take ownership of the same per-user startup entry. }
  if (CurUninstallStep = usPostUninstall) and
     RegQueryStringValue(HKCU, RunKey, 'Keywave', Command) and
     (CompareText(RemoveQuotes(Command), ExpandConstant('{app}\Keywave.exe')) = 0) then
    RegDeleteValue(HKCU, RunKey, 'Keywave');
end;
