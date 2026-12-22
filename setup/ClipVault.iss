#define AppName "ClipVault"
#ifndef AppVersion
  #define AppVersion "0.6.2"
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
WizardStyle=modern dark
WizardResizable=yes
WizardSizePercent=120,120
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
  WelcomeAccent: TPanel;
  WelcomeEyebrow: TNewStaticText;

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
  { Native Inno Setup dark styling keeps the installation engine and controls
    accessible, while the ClipVault accents provide a branded first impression. }
  WizardForm.Caption := 'ClipVault Setup';
  WizardForm.WelcomeLabel1.Caption := 'Welcome to ClipVault';
  WizardForm.WelcomeLabel1.Font.Size := 19;
  WizardForm.WelcomeLabel1.Font.Style := [fsBold];
  WizardForm.WelcomeLabel2.Caption :=
    'Capture the moments that matter. This setup will install or update ClipVault on this PC. Your clips and settings stay safe.';
  WizardForm.WelcomeLabel2.Font.Size := 9;
  WizardForm.PageNameLabel.Font.Style := [fsBold];
  WizardForm.PageDescriptionLabel.Font.Size := 9;
  WizardForm.FinishedLabel.Caption :=
    'ClipVault is ready. Launch it to start capturing and managing your clips.';

  WelcomeAccent := TPanel.Create(WizardForm);
  WelcomeAccent.Parent := WizardForm.WelcomePage;
  WelcomeAccent.SetBounds(WizardForm.WelcomeLabel1.Left - ScaleX(12),
    WizardForm.WelcomeLabel1.Top, ScaleX(4), ScaleY(76));
  WelcomeAccent.Anchors := [akLeft, akTop];
  WelcomeAccent.BevelOuter := bvNone;
  WelcomeAccent.Color := $003AA4F7;
  WelcomeAccent.ParentBackground := False;

  WelcomeEyebrow := TNewStaticText.Create(WizardForm);
  WelcomeEyebrow.Parent := WizardForm.WelcomePage;
  WelcomeEyebrow.Caption := 'CLIPVAULT  /  WINDOWS INSTALLER';
  WelcomeEyebrow.SetBounds(WizardForm.WelcomeLabel1.Left,
    WizardForm.WelcomeLabel1.Top - ScaleY(24), ScaleX(300), ScaleY(18));
  WelcomeEyebrow.Font.Size := 8;
  WelcomeEyebrow.Font.Style := [fsBold];
  WelcomeEyebrow.Font.Color := $003AA4F7;
  WelcomeEyebrow.Transparent := True;

  WizardForm.NextButton.Caption := 'Continue';
  WizardForm.CancelButton.Caption := 'Exit';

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
    if MsgBox(
      'This will remove the ClipVault application from this PC.' + #13#10 + #13#10 +
      'Your saved clips, screenshots and settings are stored separately and will not be deleted.' +
      #13#10 + #13#10 + 'Do you want to continue?',
      mbConfirmation, MB_YESNO) <> IDYES then
    begin
      Result := False;
      Exit;
    end;

    if Exec(UninstallerPath, '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART',
       '', SW_SHOW, ewWaitUntilTerminated, UninstallerExitCode) then
    begin
      if UninstallerExitCode = 0 then
      begin
        MsgBox('ClipVault has been uninstalled.' + #13#10 + #13#10 + 'Your clips, screenshots and settings have been kept.', mbInformation, MB_OK);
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
