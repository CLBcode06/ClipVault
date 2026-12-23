#if Ver < EncodeVer(6,7,0)
  #error This script needs Inno Setup 6.7 or later
#endif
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
; Installer artwork: unpacked to a temporary folder, never installed.
Source: "ui\*.bmp"; Flags: dontcopy
Source: "..\target\release\clipvault.exe"; DestDir: "{app}"; DestName: "ClipVault.exe"; Flags: ignoreversion
Source: "..\assets\clipvault.ico"; DestDir: "{app}"; DestName: "clipvault.ico"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\CHANGELOG.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\ClipVault"; Filename: "{app}\ClipVault.exe"; WorkingDir: "{app}"
Name: "{group}\Uninstall ClipVault"; Filename: "{uninstallexe}"
Name: "{autodesktop}\ClipVault"; Filename: "{app}\ClipVault.exe"; WorkingDir: "{app}"; Tasks: desktopicon

[Code]
const
  cAccentHover = $0066C0FF;
  cGhostHover = $00322824;
  cBg = $00181311;
  cRail = $00140F0E;
  cCard = $00271D1A;
  cBorder = $00382C27;
  cMuted = $00B2A29A;
  cAccent = $003AA4F7;
  cText = $00F8F4F2;

type
  TCursorPoint = record
    X, Y: Longint;
  end;
  TDesignButton = record
    Page: TPanel;
    Image: TBitmapImage;
    Text: TNewStaticText;
    Primary, Hot: Boolean;
  end;

var
  Buttons: array of TDesignButton;
  HoverTimer: Longword;
  WelcomePage, OptionsPage: TWizardPage;
  RootPanel, PageWelcome, PageOptions, PageInstall, PageFinish,
    ProgressTrack, ProgressFill: TPanel;
  StepLabels: array[0..3] of TNewStaticText;
  InstallPercent: TNewStaticText;
  InstallPathEdit: TNewEdit;
  DesktopBox, LaunchBox: TBitmapImage;
  DesktopOn, LaunchOn: Boolean;
  ExistingUninstaller: string;
  ExistingInstallDetected, UninstallCompleted: Boolean;
  OriginalCancelButtonLeft: Integer;

function AddPanel(Parent: TWinControl; X, Y, W, H: Integer; AColor: TColor): TPanel;
begin
  Result := TPanel.Create(WizardForm);
  Result.Parent := Parent;
  Result.SetBounds(ScaleX(X), ScaleY(Y), ScaleX(W), ScaleY(H));
  Result.BevelOuter := bvNone;
  Result.StyleElements := [];
  Result.ParentBackground := False;
  Result.Color := AColor;
end;

function AddText(Parent: TWinControl; Text: String; X, Y, W, H, Size: Integer;
  AColor, Back: TColor; Bold: Boolean): TNewStaticText;
begin
  Result := TNewStaticText.Create(WizardForm);
  Result.Parent := Parent;
  Result.StyleElements := [];
  Result.AutoSize := False;
  Result.WordWrap := True;
  Result.Color := Back;
  Result.Font.Name := 'Segoe UI';
  Result.Font.Size := Size;
  Result.Font.Color := AColor;
  if Bold then
    Result.Font.Style := [fsBold];
  Result.SetBounds(ScaleX(X), ScaleY(Y), ScaleX(W), ScaleY(H));
  Result.Caption := Text;
  Result.Visible := True;
  { Keep labels above later-created bitmap and panel siblings. }
  Result.BringToFront;
end;

function AddImage(Parent: TWinControl; FileName: String; X, Y, W, H: Integer): TBitmapImage;
begin
  ExtractTemporaryFile(FileName);
  Result := TBitmapImage.Create(WizardForm);
  Result.Parent := Parent;
  Result.Stretch := True;
  Result.Bitmap.LoadFromFile(ExpandConstant('{tmp}\') + FileName);
  Result.SetBounds(ScaleX(X), ScaleY(Y), ScaleX(W), ScaleY(H));
  Result.Visible := True;
end;

procedure MakeClickable(Control: TNewStaticText; Handler: TNotifyEvent);
begin
  Control.OnClick := Handler;
  Control.Cursor := crHand;
end;

function GetCursorPos(var Point: TCursorPoint): BOOL;
external 'GetCursorPos@user32.dll stdcall';
function ScreenToClient(Wnd: Longword; var Point: TCursorPoint): BOOL;
external 'ScreenToClient@user32.dll stdcall';
function SetTimer(Wnd, IDEvent, Elapse, TimerFunc: Longword): Longword;
external 'SetTimer@user32.dll stdcall';
function KillTimer(Wnd, IDEvent: Longword): BOOL;
external 'KillTimer@user32.dll stdcall';

procedure AddButton(Page: TPanel; Caption: String; X, Y, W: Integer;
  Primary: Boolean; Handler: TNotifyEvent);
var
  N: Integer;
  FileName: String;
  TextColor, Back: TColor;
  Image: TBitmapImage;
  Text: TNewStaticText;
begin
  if Primary then
  begin
    FileName := 'btn_primary.bmp';
    TextColor := cBg;
    Back := cAccent;
  end
  else
  begin
    FileName := 'btn_ghost.bmp';
    TextColor := cText;
    Back := cBg;
  end;
  Image := AddImage(Page, FileName, X, Y, W, 44);
  Image.Visible := True;
  Image.BringToFront;
  Image.OnClick := Handler;
  Image.Cursor := crHand;

  Text := AddText(Page, Caption, X + 8, Y, W - 16, 20, 10, TextColor, Back, True);
  Text.Alignment := taCenter;
  { Measure the text, then centre it vertically on the button at any DPI. }
  Text.AdjustHeight;
  Text.Top := Image.Top + (Image.Height - Text.Height) div 2;
  Text.Visible := True;
  Text.BringToFront;
  MakeClickable(Text, Handler);

  N := GetArrayLength(Buttons);
  SetArrayLength(Buttons, N + 1);
  Buttons[N].Page := Page;
  Buttons[N].Image := Image;
  Buttons[N].Text := Text;
  Buttons[N].Primary := Primary;
  Buttons[N].Hot := False;
end;

procedure SetButtonHot(N: Integer; Hot: Boolean);
var
  FileName: String;
  Back: TColor;
begin
  Buttons[N].Hot := Hot;
  if Buttons[N].Primary then
  begin
    if Hot then
    begin
      FileName := 'btn_primary_hover.bmp';
      Back := cAccentHover;
    end
    else
    begin
      FileName := 'btn_primary.bmp';
      Back := cAccent;
    end;
  end
  else
  begin
    if Hot then
    begin
      FileName := 'btn_ghost_hover.bmp';
      Back := cGhostHover;
    end
    else
    begin
      FileName := 'btn_ghost.bmp';
      Back := cBg;
    end;
  end;
  ExtractTemporaryFile(FileName);
  Buttons[N].Image.Bitmap.LoadFromFile(ExpandConstant('{tmp}\') + FileName);
  Buttons[N].Text.Color := Back;
end;

{ Inno Setup scripts have no mouse-enter event, so check the pointer on a timer. }
procedure HoverTick(Wnd, Msg, IDEvent, Time: Longword);
var
  I: Integer;
  P: TCursorPoint;
  Image: TBitmapImage;
  Hot: Boolean;
begin
  for I := 0 to GetArrayLength(Buttons) - 1 do
  begin
    Hot := False;
    if RootPanel.Visible and Buttons[I].Page.Visible then
      if GetCursorPos(P) then
        if ScreenToClient(Buttons[I].Page.Handle, P) then
        begin
          Image := Buttons[I].Image;
          Hot := (P.X >= Image.Left) and (P.X < Image.Left + Image.Width) and
            (P.Y >= Image.Top) and (P.Y < Image.Top + Image.Height);
        end;
    if Hot <> Buttons[I].Hot then
      SetButtonHot(I, Hot);
  end;
end;

procedure DeinitializeSetup();
begin
  if HoverTimer <> 0 then
    KillTimer(0, HoverTimer);
end;

procedure SetCheck(Box: TBitmapImage; Checked: Boolean);
var
  FileName: String;
begin
  if Checked then FileName := 'check_on.bmp' else FileName := 'check_off.bmp';
  ExtractTemporaryFile(FileName);
  Box.Bitmap.LoadFromFile(ExpandConstant('{tmp}\') + FileName);
end;

procedure ToggleDesktop(Sender: TObject);
begin
  DesktopOn := not DesktopOn;
  SetCheck(DesktopBox, DesktopOn);
end;

procedure ToggleLaunch(Sender: TObject);
begin
  LaunchOn := not LaunchOn;
  SetCheck(LaunchBox, LaunchOn);
end;

procedure ContinueClick(Sender: TObject);
begin
  WizardForm.NextButton.OnClick(WizardForm.NextButton);
end;

procedure BackClick(Sender: TObject);
begin
  WizardForm.BackButton.OnClick(WizardForm.BackButton);
end;

procedure ExitClick(Sender: TObject);
begin
  { Route the custom button through Inno Setup's native Cancel handler. }
  Log('ExitClick: invoking native Cancel button handler');
  WizardForm.CancelButton.OnClick(WizardForm.CancelButton);
end;

procedure FinishClick(Sender: TObject);
var
  ExitCode: Integer;
begin
  if LaunchOn then
    if not Exec(ExpandConstant('{app}\ClipVault.exe'), '', ExpandConstant('{app}'),
      SW_SHOWNORMAL, ewNoWait, ExitCode) then
      MsgBox('ClipVault was installed but could not be launched. You can start it from the Start menu.',
        mbInformation, MB_OK);
  WizardForm.NextButton.OnClick(WizardForm.NextButton);
end;

procedure BuildWelcome(Page: TPanel);
begin
  AddImage(Page, 'card_welcome.bmp', 48, 262, 502, 106);
  AddText(Page, 'Your moments.', 48, 57, 520, 54, 30, cText, cBg, True);
  AddText(Page, 'Safely kept.', 48, 105, 520, 54, 30, cAccent, cBg, True);
  AddText(Page, 'Record gameplay, save instant replays and keep your clips on your own PC.', 48, 178, 504, 48, 11, cMuted, cBg, False);
  AddText(Page, 'Your library stays yours', 68, 283, 460, 20, 10, cText, cCard, True);
  AddText(Page, 'Clips, screenshots and settings are stored apart from the app. Updating or uninstalling keeps them.', 68, 309, 464, 44, 9, cMuted, cCard, False);
  AddButton(Page, 'Exit', 370, 495, 63, False, @ExitClick);
  AddButton(Page, 'Continue', 445, 495, 122, True, @ContinueClick);
end;

procedure BuildOptions(Page: TPanel);
var
  Img: TBitmapImage;
begin
  AddText(Page, 'Choose your options', 48, 46, 520, 40, 21, cText, cBg, True);
  AddText(Page, 'Installs for your account only. No administrator prompt.', 48, 98, 520, 24, 10, cMuted, cBg, False);
  AddImage(Page, 'card_path.bmp', 48, 144, 504, 72);
  AddText(Page, 'Install location', 68, 156, 460, 18, 9, cMuted, cBg, False);
  InstallPathEdit := TNewEdit.Create(WizardForm);
  InstallPathEdit.Parent := Page;
  InstallPathEdit.StyleElements := [];
  InstallPathEdit.BorderStyle := bsNone;
  InstallPathEdit.Color := cCard;
  InstallPathEdit.Font.Name := 'Segoe UI';
  InstallPathEdit.Font.Size := 10;
  InstallPathEdit.Font.Color := cText;
  InstallPathEdit.SetBounds(ScaleX(68), ScaleY(182), ScaleX(464), ScaleY(22));
  InstallPathEdit.Visible := True;
  InstallPathEdit.BringToFront;
  InstallPathEdit.Text := WizardForm.DirEdit.Text;
  Img := AddImage(Page, 'card_check.bmp', 48, 236, 504, 80);
  Img.OnClick := @ToggleDesktop;
  Img.Cursor := crHand;
  DesktopBox := AddImage(Page, 'check_off.bmp', 68, 266, 20, 20);
  DesktopBox.OnClick := @ToggleDesktop;
  DesktopBox.Cursor := crHand;
  MakeClickable(AddText(Page, 'Desktop shortcut', 104, 256, 430, 20, 10, cText, cCard, True), @ToggleDesktop);
  MakeClickable(AddText(Page, 'Add ClipVault to your desktop', 104, 280, 430, 20, 9, cMuted, cCard, False), @ToggleDesktop);
  AddButton(Page, 'Back', 360, 495, 84, False, @BackClick);
  AddButton(Page, 'Install', 456, 495, 112, True, @ContinueClick);
end;

procedure BuildInstall(Page: TPanel);
begin
  AddText(Page, 'Installing ClipVault', 48, 46, 520, 40, 21, cText, cBg, True);
  AddText(Page, 'Please wait while setup copies the files.', 48, 98, 520, 24, 10, cMuted, cBg, False);
  AddText(Page, 'Copying ClipVault files', 48, 190, 400, 22, 10, cText, cBg, False);
  InstallPercent := AddText(Page, '0%', 472, 190, 80, 22, 10, cAccent, cBg, True);
  ProgressTrack := AddPanel(Page, 48, 222, 504, 10, cBorder);
  ProgressFill := AddPanel(ProgressTrack, 0, 0, 0, 10, cAccent);
  AddButton(Page, 'Cancel', 484, 495, 84, False, @ExitClick);
end;

procedure BuildFinish(Page: TPanel);
var
  Img: TBitmapImage;
begin
  AddImage(Page, 'done.bmp', 48, 48, 56, 56);
  AddText(Page, 'ClipVault is ready', 48, 124, 520, 40, 21, cText, cBg, True);
  AddText(Page, 'Launch it to start capturing and managing your clips.', 48, 176, 520, 24, 10, cMuted, cBg, False);
  Img := AddImage(Page, 'card_check.bmp', 48, 224, 504, 80);
  Img.OnClick := @ToggleLaunch;
  Img.Cursor := crHand;
  LaunchBox := AddImage(Page, 'check_on.bmp', 68, 254, 20, 20);
  LaunchBox.OnClick := @ToggleLaunch;
  LaunchBox.Cursor := crHand;
  MakeClickable(AddText(Page, 'Launch ClipVault', 104, 244, 430, 20, 10, cText, cCard, True), @ToggleLaunch);
  MakeClickable(AddText(Page, 'Open the app when setup closes', 104, 268, 430, 20, 9, cMuted, cCard, False), @ToggleLaunch);
  AddButton(Page, 'Finish', 456, 495, 112, True, @FinishClick);
end;

{ The standard wizard stays underneath. It is only shown again for the
  "Preparing to Install" page, which asks what to do if ClipVault is running. }
procedure ShowStockWizard(Show: Boolean);
begin
  RootPanel.Visible := not Show;
  WizardForm.OuterNotebook.Visible := Show;
  WizardForm.InnerNotebook.Visible := Show;
  WizardForm.MainPanel.Visible := Show;
  WizardForm.NextButton.Visible := Show;
  WizardForm.CancelButton.Visible := True;
  WizardForm.CancelButton.Enabled := True;
  if Show then
    WizardForm.CancelButton.Left := OriginalCancelButtonLeft
  else
    WizardForm.CancelButton.Left := -ScaleX(1000);
  WizardForm.BackButton.Visible := False;
  WizardForm.Bevel.Visible := Show;
  WizardForm.Bevel1.Visible := False;
  WizardForm.BeveledLabel.Visible := False;
end;

procedure CreateInstallerUI();
var
  Sidebar: TPanel;
  I: Integer;
  Names: array[0..3] of String;
begin
  WizardForm.Caption := 'ClipVault Setup';
  WizardForm.ClientWidth := ScaleX(840);
  WizardForm.ClientHeight := ScaleY(560);
  WizardForm.Position := poScreenCenter;
  WizardForm.BorderIcons := [biSystemMenu, biMinimize];

  RootPanel := AddPanel(WizardForm, 0, 0, 840, 560, cBg);
  Sidebar := AddPanel(RootPanel, 0, 0, 240, 560, cRail);
  AddPanel(RootPanel, 239, 0, 1, 560, cBorder);
  AddImage(Sidebar, 'logo.bmp', 24, 32, 36, 36);
  AddText(Sidebar, 'ClipVault', 72, 38, 150, 28, 13, cText, cRail, True);

  Names[0] := '1  Welcome';
  Names[1] := '2  Options';
  Names[2] := '3  Install';
  Names[3] := '4  Finish';
  for I := 0 to 3 do
    StepLabels[I] := AddText(Sidebar, Names[I], 24, 110 + I * 39, 190, 24, 10, cMuted, cRail, False);
  AddText(Sidebar, 'Version {#AppVersion}', 24, 514, 190, 20, 9, cMuted, cRail, False);

  PageWelcome := AddPanel(RootPanel, 240, 0, 600, 560, cBg);
  PageOptions := AddPanel(RootPanel, 240, 0, 600, 560, cBg);
  PageInstall := AddPanel(RootPanel, 240, 0, 600, 560, cBg);
  PageFinish := AddPanel(RootPanel, 240, 0, 600, 560, cBg);
  AddPanel(PageWelcome, 0, 474, 600, 1, cBorder);
  AddPanel(PageOptions, 0, 474, 600, 1, cBorder);
  AddPanel(PageInstall, 0, 474, 600, 1, cBorder);
  AddPanel(PageFinish, 0, 474, 600, 1, cBorder);
  BuildWelcome(PageWelcome);
  BuildOptions(PageOptions);
  BuildInstall(PageInstall);
  BuildFinish(PageFinish);
end;

procedure SetStep(Index: Integer);
var
  I: Integer;
begin
  for I := 0 to 3 do
    if I = Index then
    begin
      StepLabels[I].Font.Color := cAccent;
      StepLabels[I].Font.Style := [fsBold];
    end
    else
    begin
      StepLabels[I].Font.Color := cMuted;
      StepLabels[I].Font.Style := [];
    end;
end;

procedure ShowDesignPage(PageID: Integer);
var
  KnownPage: Boolean;
begin
  Log(Format('ShowDesignPage: PageID=%d WelcomePage.ID=%d PageWelcome.Visible=%s', [PageID, WelcomePage.ID, IntToStr(Ord(PageWelcome.Visible))]));

  { Keep the stock Preparing page visible for the existing-install/running-app
    flow. It is not one of the custom design pages. }
  if PageID = wpPreparing then
  begin
    ShowStockWizard(True);
    Log('ShowDesignPage: wpPreparing - showing stock wizard');
    Exit;
  end;

  KnownPage := (PageID = WelcomePage.ID) or (PageID = OptionsPage.ID) or
    (PageID = wpInstalling) or (PageID = wpFinished);
  if not KnownPage then
  begin
    { Inno may report wpWelcome before entering the first custom page. Do not
      hide the custom panels on an unknown/intermediate callback. }
    Log(Format('ShowDesignPage: ignoring unmatched PageID=%d; preserving current custom page', [PageID]));
    Exit;
  end;

  ShowStockWizard(False);
  PageWelcome.Visible := PageID = WelcomePage.ID;
  PageOptions.Visible := PageID = OptionsPage.ID;
  PageInstall.Visible := PageID = wpInstalling;
  PageFinish.Visible := PageID = wpFinished;
  Log(Format('ShowDesignPage: after update PageWelcome.Visible=%s', [IntToStr(Ord(PageWelcome.Visible))]));
  if PageID = WelcomePage.ID then SetStep(0);
  if PageID = OptionsPage.ID then SetStep(1);
  if PageID = wpInstalling then SetStep(2);
  if PageID = wpFinished then SetStep(3);
end;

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
  WelcomePage := CreateCustomPage(wpWelcome, 'Welcome', '');
  OptionsPage := CreateCustomPage(WelcomePage.ID, 'Options', '');
  ExistingInstallDetected := FindExistingInstall();
  DesktopOn := False;
  LaunchOn := True;
  OriginalCancelButtonLeft := WizardForm.CancelButton.Left;
  CreateInstallerUI();
  ShowDesignPage(WelcomePage.ID);
  HoverTimer := SetTimer(0, 0, 50, CreateCallback(@HoverTick));
end;

function ShouldSkipPage(PageID: Integer): Boolean;
begin
  Result := (PageID = wpWelcome) or (PageID = wpSelectDir) or
    (PageID = wpSelectProgramGroup) or (PageID = wpSelectTasks) or
    (PageID = wpReady);
end;

function ExistingInstallChoice(): Integer;
var
  Form: TSetupForm;
  Info: TNewStaticText;
  UpdateButton, DeleteButton, CancelChoiceButton: TNewButton;
begin
  Form := CreateCustomForm(430, 174, True, True);
  try
    Form.Caption := 'Existing ClipVault installation';
    Form.Position := poScreenCenter;
    Form.BorderStyle := bsDialog;

    Info := TNewStaticText.Create(Form);
    Info.Parent := Form;
    Info.Left := ScaleX(20);
    Info.Top := ScaleY(18);
    Info.Width := ScaleX(390);
    Info.Height := ScaleY(78);
    Info.AutoSize := False;
    Info.WordWrap := True;
    Info.Caption :=
      'An existing ClipVault installation was found.' + #13#10 + #13#10 +
      'Choose Update to keep the current installation and install this version, or Delete to uninstall it. Your clips, screenshots and settings are preserved either way.';

    UpdateButton := TNewButton.Create(Form);
    UpdateButton.Parent := Form;
    UpdateButton.Caption := 'Update';
    UpdateButton.Left := ScaleX(20);
    UpdateButton.Top := ScaleY(122);
    UpdateButton.Width := ScaleX(110);
    UpdateButton.ModalResult := IDYES;
    UpdateButton.Default := True;

    DeleteButton := TNewButton.Create(Form);
    DeleteButton.Parent := Form;
    DeleteButton.Caption := 'Delete';
    DeleteButton.Left := ScaleX(160);
    DeleteButton.Top := ScaleY(122);
    DeleteButton.Width := ScaleX(110);
    DeleteButton.ModalResult := IDNO;

    CancelChoiceButton := TNewButton.Create(Form);
    CancelChoiceButton.Parent := Form;
    CancelChoiceButton.Caption := 'Cancel';
    CancelChoiceButton.Left := ScaleX(300);
    CancelChoiceButton.Top := ScaleY(122);
    CancelChoiceButton.Width := ScaleX(110);
    CancelChoiceButton.ModalResult := IDCANCEL;
    CancelChoiceButton.Cancel := True;

    Result := Form.ShowModal();
  finally
    Form.Free();
  end;
end;

function NextButtonClick(CurPageID: Integer): Boolean;
var
  UninstallerExitCode: Integer;
  UninstallerPath: string;
  Choice: Integer;
begin
  Result := True;
  { Silent installs keep their command-line settings and show no prompts. }
  if WizardSilent then
    Exit;
  if (CurPageID = WelcomePage.ID) and ExistingInstallDetected then
  begin
    Choice := ExistingInstallChoice();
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
    if DesktopOn then
      WizardSelectTasks('desktopicon')
    else
      WizardSelectTasks('!desktopicon');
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
  Log(Format('CancelButtonClick: CurPageID=%d UninstallCompleted=%s', [CurPageID, IntToStr(Ord(UninstallCompleted))]));

  { Permit normal cancellation from both the title-bar X and Cancel button.
    Do not show a second confirmation dialog. }
  Cancel := True;
  Confirm := False;
end;