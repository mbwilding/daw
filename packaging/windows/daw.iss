; Inno Setup script for the Windows installer. CI passes Version, Arch (x64 or arm64), Exe,
; Readme and License with /D. It installs for the current user without admin, or for everyone
; when run as admin, and can make .daw projects open with daw as the app itself does.

#if Arch == "arm64"
  #define Allowed "arm64"
#else
  #define Allowed "x64compatible"
#endif

[Setup]
AppId={{7A0E5C9B-3D2F-4B6E-9C11-5D2A8E4F7B30}
AppName=daw
AppVersion={#Version}
AppVerName=daw {#Version}
AppPublisher=daw
DefaultDirName={autopf}\daw
DefaultGroupName=daw
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed={#Allowed}
ArchitecturesInstallIn64BitMode={#Allowed}
OutputBaseFilename=daw-v{#Version}-windows-{#Arch}-setup
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
UninstallDisplayIcon={app}\daw.exe
ChangesAssociations=yes
LicenseFile={#License}

[Tasks]
Name: "associate"; Description: "Open .daw projects with daw"; GroupDescription: "Files:"
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#Exe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Readme}"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#License}"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\daw"; Filename: "{app}\daw.exe"
Name: "{autodesktop}\daw"; Filename: "{app}\daw.exe"; Tasks: desktopicon

[Registry]
Root: HKA; Subkey: "Software\Classes\.daw"; ValueType: string; ValueName: ""; ValueData: "daw.project"; Flags: uninsdeletevalue; Tasks: associate
Root: HKA; Subkey: "Software\Classes\.daw"; ValueType: string; ValueName: "Content Type"; ValueData: "application/x-daw-project"; Flags: uninsdeletevalue; Tasks: associate
Root: HKA; Subkey: "Software\Classes\.daw\OpenWithProgids"; ValueType: string; ValueName: "daw.project"; ValueData: ""; Flags: uninsdeletevalue; Tasks: associate
Root: HKA; Subkey: "Software\Classes\daw.project"; ValueType: string; ValueName: ""; ValueData: "daw project"; Flags: uninsdeletekey; Tasks: associate
Root: HKA; Subkey: "Software\Classes\daw.project\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\daw.exe,0"; Tasks: associate
Root: HKA; Subkey: "Software\Classes\daw.project\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\daw.exe"" ""%1"""; Tasks: associate

[Run]
Filename: "{app}\daw.exe"; Description: "{cm:LaunchProgram,daw}"; Flags: nowait postinstall skipifsilent
