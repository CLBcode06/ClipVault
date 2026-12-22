#define AppName "ClipVault"
#ifndef AppVersion
  #define AppVersion "0.6.1"
#endif
#define AppPublisher "ClipVault"
#define AppExeName "clipvault.exe"

[Setup]
; Keep this AppId stable across releases so Inno Setup recognises an existing
; ClipVault installation and upgrades it in place instead of creating a second app.
AppId={{6F4B6C2D-CEB0-4A9C-8A2D-05C11A0A0500}}
AppName={#AppName}
AppVersion={#AppVersion}
AppPublisher={#AppPublisher}
DefaultDirName={localappdata}\Programs\ClipVault
DefaultGroupName=ClipVault
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64
ArchitecturesInstallIn64BitMode=x64
OutputDir=..\dist
OutputBaseFilename=ClipVault-{#AppVersion}-Setup-x64
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
Uninstallable=yes
UninstallDisplayName={#AppName}
UninstallDisplayIcon={app}\ClipVault.exe
CloseApplications=yes
RestartApplications=no
UsePreviousAppDir=yes
SetupMutex=ClipVaultSetupMutex
; Clips, settings, indexes and logs are stored below the user's Videos\ClipVault
; data root, outside {app}. Updating or uninstalling the application must not
; delete that user data.

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; GroupDescription: "Additional shortcuts:"; Flags: unchecked

[Files]
Source: "..\target\release\clipvault.exe"; DestDir: "{app}"; DestName: "ClipVault.exe"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\CHANGELOG.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\ClipVault"; Filename: "{app}\ClipVault.exe"; WorkingDir: "{app}"
Name: "{group}\Uninstall ClipVault"; Filename: "{uninstallexe}"
Name: "{autodesktop}\ClipVault"; Filename: "{app}\ClipVault.exe"; WorkingDir: "{app}"; Tasks: desktopicon

[Run]
Filename: "{app}\ClipVault.exe"; Description: "Launch ClipVault"; Flags: postinstall nowait skipifsilent
