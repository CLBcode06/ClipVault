#define AppName "ClipVault"
#ifndef AppVersion
  #define AppVersion "0.7.0"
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
  CustomWelcomePage: TWizardPage;
  WelcomeHeroPanel: TPanel;
  WelcomeAccent: TPanel;
  WelcomeInfoPanel: TPanel;
  WelcomeEyebrow: TNewStaticText;
  WelcomeHeading: TNewStaticText;
  WelcomeBody: TNewStaticText;
  WelcomeVersion: TNewStaticText;
  WelcomeSafetyHeading: TNewStaticText;
  WelcomeSafetyBody: TNewStaticText;
  ExistingInstallPage: TInputOptionWizardPage;
  ExistingUninstaller: string;
  ExistingInstallDetected: Boolean;
  UninstallCompleted: Boolean;

function FindExistingInstall(): Boolean;
var
  UninstallKey: string;
begin
  UninstallKey := 'Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\' + '{' + '{#AppIdGuid}' + '}}_is1';
  Result := RegQueryStringValue(HKCU, UninstallKey, 'UninstallString', ExistingUninstaller);
  if not Result then
    Result := RegQueryStringValue(HKLM, UninstallKey, 'UninstallString', ExistingUninstaller);
end;

procedure InitializeWizard();
begin
  WizardForm.Caption := 'ClipVault Setup';
  WizardForm.PageNameLabel.Font.Style := [fsBold];
  WizardForm.PageDescriptionLabel.Font.Size := 9;
  WizardForm.FinishedLabel.Caption :=
    'ClipVault is ready. Launch it to start capturing and managing your clips.';
  WizardForm.NextButton.Caption := 'Continue';
  WizardForm.CancelButton.Caption := 'Exit';

  { Replace the stock welcome screen with a page composed from ClipVault-branded
    controls. The standard welcome page is skipped in ShouldSkipPage below. }
  CustomWelcomePage := CreateCustomPage(
    wpWelcome,
    'Welcome to ClipVault',
    'A focused setup experience for your capture library.');

  WelcomeHeroPanel := TPanel.Create(WizardForm);
  WelcomeHeroPanel.Parent := CustomWelcomePage.Surface;
  WelcomeHeroPanel.SetBounds(0, 0, CustomWelcomePage.SurfaceWidth, ScaleY(174));
  WelcomeHeroPanel.Anchors := [akLeft, akTop, akRight];
  WelcomeHeroPanel.BevelOuter := bvNone;
  WelcomeHeroPanel.Color := $0025221F;
  WelcomeHeroPanel.ParentBackground := False;

  WelcomeAccent := TPanel.Create(WizardForm);
  WelcomeAccent.Parent := WelcomeHeroPanel;
  WelcomeAccent.SetBounds(0, 0, ScaleX(5), ScaleY(174));
  WelcomeAccent.Anchors := [akLeft, akTop, akBottom];
  WelcomeAccent.BevelOuter := bvNone;
  WelcomeAccent.Color := $003AA4F7;
  WelcomeAccent.ParentBackground := False;

  WelcomeEyebrow := TNewStaticText.Create(WizardForm);
  WelcomeEyebrow.Parent := WelcomeHeroPanel;
  WelcomeEyebrow.Caption := 'CLIPVAULT  /  WINDOWS SETUP';
  WelcomeEyebrow.SetBounds(ScaleX(24), ScaleY(20), ScaleX(330), ScaleY(18));
  WelcomeEyebrow.Font.Size := 8;
  WelcomeEyebrow.Font.Style := [fsBold];
  WelcomeEyebrow.Font.Color := $003AA4F7;

  WelcomeHeading := TNewStaticText.Create(WizardForm);
  WelcomeHeading.Parent := WelcomeHeroPanel;
  WelcomeHeading.Caption := 'Your moments.' + #13#10 + 'Safely kept.';
  WelcomeHeading.SetBounds(ScaleX(24), ScaleY(48), CustomWelcomePage.SurfaceWidth - ScaleX(48), ScaleY(58));
  WelcomeHeading.Anchors := [akLeft, akTop, akRight];
  WelcomeHeading.Font.Size := 22;
  WelcomeHeading.Font.Style := [fsBold];
  WelcomeHeading.Font.Color := clWhite;

  WelcomeBody := TNewStaticText.Create(WizardForm);
  WelcomeBody.Parent := WelcomeHeroPanel;
  WelcomeBody.Caption :=
    'Install or update ClipVault and get back to capturing the moments that matter.';
  WelcomeBody.SetBounds(ScaleX(26), ScaleY(119), CustomWelcomePage.SurfaceWidth - ScaleX(52), ScaleY(38));
  WelcomeBody.Anchors := [akLeft, akTop, akRight];
  WelcomeBody.Font.Size := 9;
  WelcomeBody.Font.Color := $00D8D8D8;
  WelcomeBody.WordWrap := True;

  WelcomeInfoPanel := TPanel.Create(WizardForm);
  WelcomeInfoPanel.Parent := CustomWelcomePage.Surface;
  WelcomeInfoPanel.SetBounds(0, ScaleY(190), CustomWelcomePage.SurfaceWidth, ScaleY(78));
  WelcomeInfoPanel.Anchors := [akLeft, akTop, akRight];
  WelcomeInfoPanel.BevelOuter := bvNone;
  WelcomeInfoPanel.Color := $002B2926;
  WelcomeInfoPanel.ParentBackground := False;

  WelcomeVersion := TNewStaticText.Create(WizardForm);
  WelcomeVersion.Parent := WelcomeInfoPanel;
  WelcomeVersion.Caption := 'VERSION  {#AppVersion}';
  WelcomeVersion.SetBounds(ScaleX(18), ScaleY(12), ScaleX(250), ScaleY(18));
  WelcomeVersion.Font.Size := 8;
  WelcomeVersion.Font.Style := [fsBold];
  WelcomeVersion.Font.Color := $003AA4F7;

  WelcomeSafetyHeading := TNewStaticText.Create(WizardForm);
  WelcomeSafetyHeading.Parent := WelcomeInfoPanel;
  WelcomeSafetyHeading.Caption := 'Your library stays yours';
  WelcomeSafetyHeading.SetBounds(ScaleX(18), ScaleY(32), CustomWelcomePage.SurfaceWidth - ScaleX(36), ScaleY(18));
  WelcomeSafetyHeading.Anchors := [akLeft, akTop, akRight];
  WelcomeSafetyHeading.Font.Size := 10;
  WelcomeSafetyHeading.Font.Style := [fsBold];
  WelcomeSafetyHeading.Font.Color := clWhite;

  WelcomeSafetyBody := TNewStaticText.Create(WizardForm);
  WelcomeSafetyBody.Parent := WelcomeInfoPanel;
  WelcomeSafetyBody.Caption :=
    'Clips, screenshots and settings are stored separately from the app and are kept during updates and uninstall.';
  WelcomeSafetyBody.SetBounds(ScaleX(18), ScaleY(51), CustomWelcomePage.SurfaceWidth - ScaleX(36), ScaleY(22));
  WelcomeSafetyBody.Anchors := [akLeft, akTop, akRight];
  WelcomeSafetyBody.Font.Size := 8;
  WelcomeSafetyBody.Font.Color := $00D8D8D8;
  WelcomeSafetyBody.WordWrap := True;

  ExistingInstallDetected := FindExistingInstall();
  if ExistingInstallDetected then
  begin
    ExistingInstallPage := CreateInputOptionPage(
      CustomWelcomePage.ID,
      'Existing ClipVault installation found',
      'Choose how to continue',
      'ClipVault is already installed on this PC. Update the existing app or choose to uninstall it.',
      True, False);
    ExistingInstallPage.Add('Update ClipVault');
    ExistingInstallPage.Add('Uninstall ClipVault');
    ExistingInstallPage.SelectedValueIndex := 0;
  end;
end;

function ShouldSkipPage(PageID: Integer): Boolean;
begin
  Result := (PageID = wpWelcome);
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
      'Your saved clips, screenshots and settings are stored separately and will not be deleted.' + #13#10 + #13#10 + 'Do you want to continue?',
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
