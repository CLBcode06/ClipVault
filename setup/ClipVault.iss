#define AppName "ClipVault"
#ifndef AppVersion
  #define AppVersion "0.7.0"
#endif
#define IconFile "..\\assets\\clipvault.ico"
#define AppPublisher "ClipVault"
#define AppExeName "clipvault.exe"
#define AppIdGuid "6F4B6C2D-CEB0-4A9C-8A2D-05C11A0A0500"

[Setup]
SetupIconFile={#IconFile}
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
WizardResizable=no
WizardSizePercent=120,120
DisableReadyPage=yes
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

[Code]
var
  WelcomePage: TWizardPage;
  OptionsPage: TWizardPage;
  RootPanel, SidebarPanel, ContentWelcome, ContentOptions, ContentInstall,
    ContentFinish, FooterPanel, LogoPanel, DividerPanel, FooterDivider,
    WelcomeCard, OptionsCard, LaunchCard, ProgressTrack, ProgressFill, FinishIconPanel,
    PrimaryButton, SecondaryButton: TPanel;
  BrandLabel, StepWelcome, StepOptions, StepInstall, StepFinish,
    VersionLabel, WelcomeTitle, WelcomeAccentTitle, WelcomeBody,
    WelcomeCardTitle, WelcomeCardBody, OptionsTitle, OptionsSubtitle,
    PathCaption, InstallTitle, InstallSubtitle,
    InstallStatus, InstallPercent, FinishTitle, FinishSubtitle,
    FinishCheckMark, LaunchTitle, LaunchSubtitle, PrimaryButtonText,
    SecondaryButtonText: TNewStaticText;
  DesktopCheck, LaunchCheck: TNewCheckBox;
  InstallPathEdit: TNewEdit;
  ExistingUninstaller: string;
  ExistingInstallDetected, UninstallCompleted: Boolean;
  LaunchExitCode: Integer;

procedure SetPanelColor(Panel: TPanel; AColor: TColor);
begin
  Panel.BevelOuter := bvNone;
  Panel.StyleElements := [];
  Panel.Color := AColor;
  Panel.ParentBackground := False;
end;

procedure StyleText(Control: TNewStaticText; ASize: Integer; AColor: TColor;
  Bold: Boolean);
begin
  Control.StyleElements := [];
  Control.Font.Name := 'Segoe UI';
  Control.Font.Size := ASize;
  Control.Font.Color := AColor;
  if Bold then
    Control.Font.Style := [fsBold]
  else
    Control.Font.Style := [];
end;

procedure AddStepLabel(var Control: TNewStaticText; Caption: String;
  Top: Integer);
begin
  Control := TNewStaticText.Create(WizardForm);
  Control.Parent := SidebarPanel;
  Control.Caption := Caption;
  Control.SetBounds(ScaleX(24), ScaleY(Top), ScaleX(190), ScaleY(26));
  StyleText(Control, 10, $00B2A29A, False);
end;

function FindExistingInstall(): Boolean;
var
  UninstallKey: string;
begin
  UninstallKey := 'Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\' + '{' + '{#AppIdGuid}' + '}}_is1';
  Result := RegQueryStringValue(HKCU, UninstallKey, 'UninstallString', ExistingUninstaller);
  if not Result then
    Result := RegQueryStringValue(HKLM, UninstallKey, 'UninstallString', ExistingUninstaller);
end;

procedure ContinueClick(Sender: TObject);
begin
  WizardForm.NextButton.OnClick(nil);
end;

procedure BackClick(Sender: TObject);
begin
  WizardForm.BackButton.OnClick(nil);
end;

procedure ExitClick(Sender: TObject);
begin
  WizardForm.CancelButton.OnClick(nil);
end;

procedure FinishClick(Sender: TObject);
begin
  if LaunchCheck.Checked then
  begin
    if not Exec(ExpandConstant('{app}\ClipVault.exe'), '',
      ExpandConstant('{app}'), SW_SHOWNORMAL, ewNoWait, LaunchExitCode) then
      MsgBox('ClipVault was installed, but Windows could not launch it automatically. You can start it from the Start menu.',
        mbInformation, MB_OK);
  end;
  WizardForm.NextButton.OnClick(nil);
end;

procedure CreateText(var Control: TNewStaticText; Parent: TWinControl;
  Caption: String; X, Y, W, H, FontSize: Integer; AColor: TColor;
  Bold: Boolean);
begin
  Control := TNewStaticText.Create(WizardForm);
  Control.Parent := Parent;
  Control.Caption := Caption;
  Control.SetBounds(ScaleX(X), ScaleY(Y), ScaleX(W), ScaleY(H));
  StyleText(Control, FontSize, AColor, Bold);
end;

procedure CreateButton(Parent: TWinControl; var Panel: TPanel;
  var CaptionLabel: TNewStaticText; Caption: String; X, Y, W: Integer;
  AColor: TColor; ClickProc: TNotifyEvent; TextColor: TColor);
var
  ButtonFace: TPanel;
begin
  { A one-pixel outer border gives the secondary action a complete outline.
    The previous VCL bevel produced the broken-corner effect in Windows. }
  Panel := TPanel.Create(WizardForm);
  Panel.Parent := Parent;
  Panel.SetBounds(ScaleX(X), ScaleY(Y), ScaleX(W), ScaleY(44));
  Panel.BevelOuter := bvNone;
  Panel.StyleElements := [];
  Panel.ParentBackground := False;
  if AColor = $00181311 then
    Panel.Color := $00504A45
  else
    Panel.Color := AColor;
  Panel.OnClick := ClickProc;

  ButtonFace := TPanel.Create(WizardForm);
  ButtonFace.Parent := Panel;
  ButtonFace.SetBounds(ScaleX(1), ScaleY(1), Panel.Width - ScaleX(2),
    Panel.Height - ScaleY(2));
  ButtonFace.BevelOuter := bvNone;
  ButtonFace.StyleElements := [];
  ButtonFace.ParentBackground := False;
  ButtonFace.Color := AColor;
  ButtonFace.OnClick := ClickProc;

  CaptionLabel := TNewStaticText.Create(WizardForm);
  CaptionLabel.Parent := ButtonFace;
  CaptionLabel.Caption := Caption;
  CaptionLabel.SetBounds(0, 0, ButtonFace.Width, ButtonFace.Height);
  CaptionLabel.AutoSize := False;
  CaptionLabel.Alignment := taCenter;
  CaptionLabel.Layout := tlCenter;
  StyleText(CaptionLabel, 10, TextColor, True);
  CaptionLabel.OnClick := ClickProc;
end;

procedure CreateInstallerUI();
var
  MainDivider: TPanel;
begin
  WizardForm.Caption := 'ClipVault Setup';
  WizardForm.ClientWidth := ScaleX(840);
  WizardForm.ClientHeight := ScaleY(560);
  WizardForm.Position := poScreenCenter;
  { Retain standard Windows title bar and system controls. }
  WizardForm.BorderStyle := bsSingle;
  WizardForm.BorderIcons := [biSystemMenu, biMinimize, biMaximize];

  { Hide every stock wizard surface/control. The installer engine remains active
    underneath this fully custom ClipVault shell. }
  WizardForm.OuterNotebook.Visible := False;
  WizardForm.InnerNotebook.Visible := False;
  WizardForm.MainPanel.Visible := False;
  WizardForm.Bevel.Visible := False;
  WizardForm.Bevel1.Visible := False;
  WizardForm.PageNameLabel.Visible := False;
  WizardForm.PageDescriptionLabel.Visible := False;
  WizardForm.WizardBitmapImage.Visible := False;
  WizardForm.WizardSmallBitmapImage.Visible := False;
  WizardForm.NextButton.Visible := False;
  WizardForm.BackButton.Visible := False;
  WizardForm.CancelButton.Visible := False;
  WizardForm.BeveledLabel.Visible := False;

  RootPanel := TPanel.Create(WizardForm);
  RootPanel.Parent := WizardForm;
  RootPanel.SetBounds(0, 0, WizardForm.ClientWidth, WizardForm.ClientHeight);
  RootPanel.Anchors := [akLeft, akTop, akRight, akBottom];
  SetPanelColor(RootPanel, $00181311);

  SidebarPanel := TPanel.Create(WizardForm);
  SidebarPanel.Parent := RootPanel;
  SidebarPanel.SetBounds(0, 0, ScaleX(240), WizardForm.ClientHeight);
  SidebarPanel.Anchors := [akLeft, akTop, akBottom];
  SetPanelColor(SidebarPanel, $00140F0E);

  MainDivider := TPanel.Create(WizardForm);
  MainDivider.Parent := RootPanel;
  MainDivider.SetBounds(ScaleX(239), 0, ScaleX(1), WizardForm.ClientHeight);
  MainDivider.Anchors := [akLeft, akTop, akBottom];
  SetPanelColor(MainDivider, $00382C27);

  LogoPanel := TPanel.Create(WizardForm);
  LogoPanel.Parent := SidebarPanel;
  LogoPanel.SetBounds(ScaleX(24), ScaleY(32), ScaleX(36), ScaleY(36));
  SetPanelColor(LogoPanel, $002A3040);
  CreateText(FinishCheckMark, LogoPanel, '●', 0, 4, 36, 28, 22, $003AA4F7, True);
  FinishCheckMark.Alignment := taCenter;
  CreateText(BrandLabel, SidebarPanel, 'ClipVault', 72, 37, 130, 28, 13, clWhite, True);

  AddStepLabel(StepWelcome, '1  Welcome', 112);
  AddStepLabel(StepOptions, '2  Options', 152);
  AddStepLabel(StepInstall, '3  Install', 192);
  AddStepLabel(StepFinish, '4  Finish', 232);
  CreateText(VersionLabel, SidebarPanel, 'Version {#AppVersion}', 24, 510, 180, 22, 9, $00B2A29A, False);

  ContentWelcome := TPanel.Create(WizardForm);
  ContentWelcome.Parent := RootPanel;
  ContentWelcome.SetBounds(ScaleX(240), 0, ScaleX(600), ScaleY(474));
  SetPanelColor(ContentWelcome, $00181311);

  ContentOptions := TPanel.Create(WizardForm);
  ContentOptions.Parent := RootPanel;
  ContentOptions.SetBounds(ScaleX(240), 0, ScaleX(600), ScaleY(474));
  SetPanelColor(ContentOptions, $00181311);

  ContentInstall := TPanel.Create(WizardForm);
  ContentInstall.Parent := RootPanel;
  ContentInstall.SetBounds(ScaleX(240), 0, ScaleX(600), ScaleY(474));
  SetPanelColor(ContentInstall, $00181311);

  ContentFinish := TPanel.Create(WizardForm);
  ContentFinish.Parent := RootPanel;
  ContentFinish.SetBounds(ScaleX(240), 0, ScaleX(600), ScaleY(474));
  SetPanelColor(ContentFinish, $00181311);

  FooterPanel := TPanel.Create(WizardForm);
  FooterPanel.Parent := RootPanel;
  FooterPanel.SetBounds(ScaleX(240), ScaleY(474), ScaleX(600), ScaleY(86));
  FooterPanel.Anchors := [akLeft, akRight, akBottom];
  SetPanelColor(FooterPanel, $00181311);

  FooterDivider := TPanel.Create(WizardForm);
  FooterDivider.Parent := FooterPanel;
  FooterDivider.SetBounds(0, 0, FooterPanel.Width, ScaleY(1));
  FooterDivider.Anchors := [akLeft, akTop, akRight];
  SetPanelColor(FooterDivider, $00382C27);

  { Welcome page }
  CreateText(WelcomeTitle, ContentWelcome, 'Your moments.', 48, 56, 500, 54, 27, clWhite, True);
  CreateText(WelcomeAccentTitle, ContentWelcome, 'Safely kept.', 48, 104, 500, 54, 27, $003AA4F7, True);
  CreateText(WelcomeBody, ContentWelcome,
    'Record gameplay, save instant replays and keep your clips on your own PC.',
    48, 176, 500, 54, 11, $00B2A29A, False);
  WelcomeCard := TPanel.Create(WizardForm);
  WelcomeCard.Parent := ContentWelcome;
  WelcomeCard.SetBounds(ScaleX(48), ScaleY(262), ScaleX(502), ScaleY(106));
  SetPanelColor(WelcomeCard, $00271D1A);
  CreateText(WelcomeCardTitle, WelcomeCard, 'Your library stays yours', 20, 18, 450, 22, 10, clWhite, True);
  CreateText(WelcomeCardBody, WelcomeCard,
    'Clips, screenshots and settings are stored apart from the app. Updating or uninstalling keeps them.',
    20, 48, 455, 42, 9, $00B2A29A, False);
  WelcomeCardBody.WordWrap := True;

  { Options page }
  CreateText(OptionsTitle, ContentOptions, 'Choose your options', 48, 52, 500, 40, 22, clWhite, True);
  CreateText(OptionsSubtitle, ContentOptions,
    'Installs for your account only. No administrator prompt.',
    48, 102, 500, 30, 10, $00B2A29A, False);
  OptionsCard := TPanel.Create(WizardForm);
  OptionsCard.Parent := ContentOptions;
  OptionsCard.SetBounds(ScaleX(48), ScaleY(146), ScaleX(502), ScaleY(76));
  SetPanelColor(OptionsCard, $00181311);
  CreateText(PathCaption, OptionsCard, 'Install location', 20, 12, 450, 18, 9, $00B2A29A, False);
  InstallPathEdit := TNewEdit.Create(WizardForm);
  InstallPathEdit.Parent := OptionsCard;
  InstallPathEdit.Text := ExpandConstant('{localappdata}\\Programs\\ClipVault');
  InstallPathEdit.SetBounds(ScaleX(20), ScaleY(34), ScaleX(462), ScaleY(30));
  InstallPathEdit.StyleElements := [];
  InstallPathEdit.Font.Name := 'Segoe UI';
  InstallPathEdit.Font.Size := 10;
  InstallPathEdit.Font.Color := clWhite;
  InstallPathEdit.Color := $00271D1A;

  LaunchCard := TPanel.Create(WizardForm);
  LaunchCard.Parent := ContentOptions;
  LaunchCard.SetBounds(ScaleX(48), ScaleY(242), ScaleX(502), ScaleY(78));
  SetPanelColor(LaunchCard, $00271D1A);
  DesktopCheck := TNewCheckBox.Create(WizardForm);
  DesktopCheck.Parent := LaunchCard;
  DesktopCheck.Caption := 'Desktop shortcut';
  DesktopCheck.Checked := False;
  DesktopCheck.SetBounds(ScaleX(20), ScaleY(18), ScaleX(450), ScaleY(24));
  DesktopCheck.StyleElements := [];
  DesktopCheck.Font.Name := 'Segoe UI';
  DesktopCheck.Font.Size := 10;
  DesktopCheck.Font.Color := clWhite;
  DesktopCheck.Font.Style := [fsBold];
  CreateText(LaunchSubtitle, LaunchCard, 'Add ClipVault to your desktop', 56, 43, 400, 20, 9, $00B2A29A, False);

  { Install page }
  CreateText(InstallTitle, ContentInstall, 'Installing ClipVault', 48, 52, 500, 42, 22, clWhite, True);
  CreateText(InstallSubtitle, ContentInstall,
    'This window shows progress while files are copied.',
    48, 102, 500, 30, 10, $00B2A29A, False);
  CreateText(InstallStatus, ContentInstall, 'Copying ClipVault files', 48, 196, 390, 24, 10, clWhite, False);
  CreateText(InstallPercent, ContentInstall, '0%', 480, 196, 70, 24, 10, $003AA4F7, True);
  ProgressTrack := TPanel.Create(WizardForm);
  ProgressTrack.Parent := ContentInstall;
  ProgressTrack.SetBounds(ScaleX(48), ScaleY(232), ScaleX(502), ScaleY(10));
  SetPanelColor(ProgressTrack, $00282B36);
  ProgressFill := TPanel.Create(WizardForm);
  ProgressFill.Parent := ProgressTrack;
  ProgressFill.SetBounds(0, 0, 0, ProgressTrack.Height);
  ProgressFill.Anchors := [akLeft, akTop, akBottom];
  SetPanelColor(ProgressFill, $003AA4F7);

  { Finish page }
  FinishIconPanel := TPanel.Create(WizardForm);
  FinishIconPanel.Parent := ContentFinish;
  FinishIconPanel.SetBounds(ScaleX(48), ScaleY(48), ScaleX(58), ScaleY(58));
  SetPanelColor(FinishIconPanel, $003AA4F7);
  CreateText(FinishCheckMark, FinishIconPanel, '✓', 0, 10, 58, 40, 28, $00181311, True);
  FinishCheckMark.Alignment := taCenter;
  CreateText(FinishTitle, ContentFinish, 'ClipVault is ready', 48, 128, 500, 44, 22, clWhite, True);
  CreateText(FinishSubtitle, ContentFinish,
    'Launch it to start capturing and managing your clips.',
    48, 180, 500, 28, 10, $00B2A29A, False);
  LaunchCard := TPanel.Create(WizardForm);
  LaunchCard.Parent := ContentFinish;
  LaunchCard.SetBounds(ScaleX(48), ScaleY(222), ScaleX(502), ScaleY(78));
  SetPanelColor(LaunchCard, $00271D1A);
  LaunchCheck := TNewCheckBox.Create(WizardForm);
  LaunchCheck.Parent := LaunchCard;
  LaunchCheck.Caption := 'Launch ClipVault';
  LaunchCheck.Checked := True;
  LaunchCheck.SetBounds(ScaleX(20), ScaleY(14), ScaleX(450), ScaleY(24));
  LaunchCheck.StyleElements := [];
  LaunchCheck.Font.Name := 'Segoe UI';
  LaunchCheck.Font.Size := 10;
  LaunchCheck.Font.Color := clWhite;
  LaunchCheck.Font.Style := [fsBold];
  CreateText(LaunchSubtitle, LaunchCard, 'Open the app when setup closes', 56, 40, 400, 22, 9, $00B2A29A, False);

  CreateButton(FooterPanel, SecondaryButton, SecondaryButtonText,
    'Exit', 370, 21, 84, $00181311, @ExitClick, clWhite);
  CreateButton(FooterPanel, PrimaryButton, PrimaryButtonText,
    'Continue', 462, 21, 102, $003AA4F7, @ContinueClick, $00181311);
  { Position is already set to poScreenCenter above. }
end;

procedure ShowDesignPage(PageID: Integer);
var
  StepColor, MutedColor: TColor;
begin
  ContentWelcome.Visible := PageID = WelcomePage.ID;
  ContentOptions.Visible := PageID = OptionsPage.ID;
  ContentInstall.Visible := (PageID = wpPreparing) or (PageID = wpInstalling);
  ContentFinish.Visible := PageID = wpFinished;

  StepColor := $003AA4F7;
  MutedColor := $00B2A29A;
  StepWelcome.Font.Color := MutedColor;
  StepOptions.Font.Color := MutedColor;
  StepInstall.Font.Color := MutedColor;
  StepFinish.Font.Color := MutedColor;

  if PageID = WelcomePage.ID then
  begin
    StepWelcome.Font.Color := StepColor;
    SecondaryButton.Visible := True;
    SecondaryButtonText.Caption := 'Exit';
    PrimaryButtonText.Caption := 'Continue';
    SecondaryButton.OnClick := @ExitClick;
    PrimaryButton.OnClick := @ContinueClick;
    PrimaryButtonText.OnClick := @ContinueClick;
  end
  else if PageID = OptionsPage.ID then
  begin
    StepOptions.Font.Color := StepColor;
    SecondaryButton.Visible := True;
    SecondaryButtonText.Caption := 'Back';
    PrimaryButtonText.Caption := 'Install';
    SecondaryButton.OnClick := @BackClick;
    SecondaryButtonText.OnClick := @BackClick;
    PrimaryButton.OnClick := @ContinueClick;
    PrimaryButtonText.OnClick := @ContinueClick;
  end
  else if (PageID = wpPreparing) or (PageID = wpInstalling) then
  begin
    StepInstall.Font.Color := StepColor;
    SecondaryButton.Visible := False;
    PrimaryButton.Visible := False;
  end
  else if PageID = wpFinished then
  begin
    StepFinish.Font.Color := StepColor;
    SecondaryButton.Visible := False;
    PrimaryButtonText.Caption := 'Finish';
    PrimaryButton.OnClick := @FinishClick;
    PrimaryButtonText.OnClick := @FinishClick;
    PrimaryButton.Visible := True;
  end;
end;

procedure InitializeWizard();
begin
  WelcomePage := CreateCustomPage(wpWelcome, 'Welcome', '');
  OptionsPage := CreateCustomPage(WelcomePage.ID, 'Options', '');
  ExistingInstallDetected := FindExistingInstall();
  CreateInstallerUI();
  ShowDesignPage(WelcomePage.ID);
end;

function ShouldSkipPage(PageID: Integer): Boolean;
begin
  Result := (PageID = wpWelcome) or (PageID = wpSelectDir) or
    (PageID = wpSelectProgramGroup) or (PageID = wpSelectTasks) or
    (PageID = wpReady);
end;

function NextButtonClick(CurPageID: Integer): Boolean;
var
  UninstallerExitCode: Integer;
  UninstallerPath: string;
  Choice: Integer;
begin
  Result := True;
  if (CurPageID = WelcomePage.ID) and ExistingInstallDetected then
  begin
    Choice := MsgBox(
      'An existing ClipVault installation was found.' + #13#10 + #13#10 +
      'Choose Yes to update it, or No to uninstall it. Your clips, screenshots and settings are preserved either way.',
      mbConfirmation, MB_YESNOCANCEL);
    if Choice = IDNO then
    begin
      if MsgBox('Remove the ClipVault application from this PC? Your saved library and settings will remain.',
        mbConfirmation, MB_YESNO) <> IDYES then
      begin
        Result := False;
        Exit;
      end;
      UninstallerPath := RemoveQuotes(ExistingUninstaller);
      if Exec(UninstallerPath, '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART',
        '', SW_SHOW, ewWaitUntilTerminated, UninstallerExitCode) and
        (UninstallerExitCode = 0) then
      begin
        UninstallCompleted := True;
        MsgBox('ClipVault has been uninstalled. Your clips, screenshots and settings have been kept.',
          mbInformation, MB_OK);
        WizardForm.Close;
      end
      else
        MsgBox('The uninstaller did not complete successfully. You can try again from Windows Settings.',
          mbError, MB_OK);
      Result := False;
      Exit;
    end;
    if Choice = IDCANCEL then
    begin
      Result := False;
      Exit;
    end;
  end;

  if CurPageID = OptionsPage.ID then
  begin
    WizardForm.DirEdit.Text := InstallPathEdit.Text;
    if DesktopCheck.Checked then
      WizardSelectTasks('desktopicon')
    else
      WizardSelectTasks('');
  end;
end;

procedure CurPageChanged(CurPageID: Integer);
begin
  ShowDesignPage(CurPageID);
end;

procedure CurInstallProgressChanged(CurProgress, MaxProgress: Integer);
var
  Percent: Integer;
begin
  if MaxProgress > 0 then
  begin
    Percent := (CurProgress * 100) div MaxProgress;
    if Percent > 100 then Percent := 100;
    InstallPercent.Caption := IntToStr(Percent) + '%';
    ProgressFill.Width := (ProgressTrack.Width * Percent) div 100;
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
