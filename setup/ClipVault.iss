#define AppName "ClipVault"
#ifndef AppVersion
  #define AppVersion "0.6.1"
#endif
#define AppPublisher "ClipVault"
#define AppExeName "clipvault.exe"
#define AppIdGuid "6F4B6C2D-CEB0-4A9C-8A2D-05C11A0A0500"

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
; User data is stored outside {app}; neither updating nor uninstalling removes it.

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

[Code]
var
  ExistingInstallPage: TInputOptionWizardPage;
  ExistingUninstaller: string;
  ExistingInstallDetected: Boolean;
  UninstallCompleted: Boolean;

function FindExistingInstall(): Boolean;
var
  UninstallKey: string;
begin
  UninstallKey := 'Software\Microsoft\Windows\CurrentVersion\Uninstall\' + '{' + '{#AppIdGuid}' + '}}_is1';
  Result := RegQueryStringValue(HKCU, UninstallKey, 'UninstallString', ExistingUninstaller);
  if not Result then
    Result := RegQueryStringValue(HKLM, UninstallKey, 'UninstallString', ExistingUninstaller);
end;

procedure InitializeWizard();
begin
  ExistingInstallDetected := FindExistingInstall();
  if ExistingInstallDetected then
  begin
    ExistingInstallPage := CreateInputOptionPage(
      wpWelcome,
      'Existing ClipVault installation found',
      'What would you like to do?',
      'ClipVault is already installed. Choose whether to update the existing installation or uninstall it.',
      True, False);
    ExistingInstallPage.Add('Update ClipVault');
    ExistingInstallPage.Add('Uninstall ClipVault');
    ExistingInstallPage.SelectedValueIndex := 0;
  end;
end;

function NextButtonClick(CurPageID: Integer): Boolean;
var
  UninstallerExitCode: Integer;
  UninstallerPath: string;
begin
  Result := True;
  if ExistingInstallDetected and (CurPageID = ExistingInstallPage.ID) and
     (ExistingInstallPage.SelectedValueIndex = 1) then
  begin
    UninstallerPath := RemoveQuotes(ExistingUninstaller);
    if Exec(UninstallerPath, '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART',
       '', SW_SHOW, ewWaitUntilTerminated, UninstallerExitCode) then
    begin
      if UninstallerExitCode = 0 then
      begin
        MsgBox('ClipVault has been uninstalled. Your clips and settings have been kept.', mbInformation, MB_OK);
        { Derive the folder from the registered uninstaller path because the app directory is not initialized yet. }
        RemoveDir(ExtractFileDir(RemoveQuotes(ExistingUninstaller)));
        UninstallCompleted := True;
        WizardForm.Close;
        Result := False;
      end
      else
        MsgBox('The uninstaller did not complete successfully. You can try again from Windows Settings.', mbError, MB_OK);
    end
    else
      MsgBox('Could not start the ClipVault uninstaller. You can uninstall it from Windows Settings.', mbError, MB_OK);
  end;
end;

procedure CancelButtonClick(CurPageID: Integer; var Cancel, Confirm: Boolean);
begin
  if UninstallCompleted then
  begin
    Cancel := False;
    Confirm := False;
  end;
end;
