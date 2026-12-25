; Ymemo Windows installer (Inno Setup).
;
; The app and a hidden copy of syncthing ship in one installer:
;   {app}\Ymemo.exe        the app
;   {app}\ymemo-sync.exe   syncthing, renamed so users never see it
; Both live under {app}, so uninstalling removes them together.
;
; Firewall rules are added on install and deleted on uninstall, so neither process ever
; triggers a firewall prompt: the sync daemon accepts connections from other devices, and the
; app itself listens for LAN pairing on UDP 21029 (ymemo_core::lan_pair).
;
; **Getting the running app out of the way** is what makes installing and uninstalling over a
; live installation work. Ymemo lives in the tray with a sync daemon behind it, and a locked
; ymemo-sync.exe is what leaves files behind or demands a reboot. So, before touching any
; file, StopYmemo (below) runs `Ymemo.exe --quit`, which asks the running instance to save,
; close and shut its daemon down, and waits for it. taskkill is only the fallback for an
; instance too old to understand --quit, and CloseApplications=force is the net under that.
;
; Compile: iscc /DAppVersion=0.1.0 ymemo.iss
;   (Ymemo.exe and ymemo-sync.exe must sit next to this .iss)

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#define RunKey "HKCU\Software\Microsoft\Windows\CurrentVersion\Run"

[Setup]
AppId={{7C1D6E2A-3B4F-4E8A-9C0D-59A1B2C3D4E5}
AppName=Ymemo
AppVersion={#AppVersion}
; Windows compares this when a repair or downgrade is offered, and Explorer shows it on the
; file; without it the installer carries no version at all.
VersionInfoVersion={#AppVersion}
AppPublisher=PfClaKr
AppPublisherURL=https://github.com/PfClaKr/Ymemo
DefaultDirName={autopf}\Ymemo
DefaultGroupName=Ymemo
DisableProgramGroupPage=yes
UninstallDisplayIcon={app}\Ymemo.exe
UninstallDisplayName=Ymemo
; Versioned like every other artifact (ymemo-<ver>-...): a setup.exe saved to a downloads
; folder is otherwise the one file on the release page that cannot say which release it
; came from. `update.rs` matches on the `-setup-x86_64.exe` suffix, so this stays found.
OutputBaseFilename=ymemo-{#AppVersion}-setup-x86_64
Compression=lzma2/max
SolidCompression=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=admin
SetupIconFile=..\assets\ymemo.ico
WizardStyle=modern
; Restart Manager: close anything still holding our files instead of asking for a reboot.
; `force` also terminates what will not close on its own — by then StopYmemo has already
; given the app its polite chance. RestartApplications=no because relaunching a tray app
; behind the user's back is worse than leaving it closed.
CloseApplications=force
RestartApplications=no

; Code signing: passing /DSign and /Symemosign="<signtool command> $f" to ISCC signs the
; installer and uninstaller. Without a certificate this block is skipped and the build is
; unsigned; CI adds the flags only when the secrets are present.
#ifdef Sign
SignTool=ymemosign
SignedUninstaller=yes
#endif

[Languages]
Name: "korean"; MessagesFile: "compiler:Languages\Korean.isl"
Name: "english"; MessagesFile: "compiler:Default.isl"

[CustomMessages]
english.StartupTask=Start Ymemo when Windows starts
korean.StartupTask=Windows 시작 시 Ymemo 자동 실행
english.AdditionalTasks=Additional tasks:
korean.AdditionalTasks=추가 작업:
english.UninstallIcon=Uninstall Ymemo
korean.UninstallIcon=Ymemo 제거
english.FirewallStatus=Configuring network settings...
korean.FirewallStatus=네트워크 설정 구성 중...
english.LaunchApp=Launch Ymemo
korean.LaunchApp=Ymemo 실행
english.StoppingApp=Closing Ymemo...
korean.StoppingApp=Ymemo 종료 중...
english.RemoveData=Also delete your memos and settings?%n%nYes (recommended) removes them from this computer, leaving nothing behind; copies on your other devices are untouched. No keeps them here, and a reinstall will ask for the same master password as before.
korean.RemoveData=메모와 설정도 함께 삭제할까요?%n%n예(권장)를 선택하면 이 컴퓨터에서 완전히 지워지며, 다른 기기의 사본은 그대로 유지됩니다. 아니오를 선택하면 이 컴퓨터에 남아, 다시 설치할 때 예전과 같은 마스터 비밀번호를 물어봅니다.

[Tasks]
Name: "startup"; Description: "{cm:StartupTask}"; GroupDescription: "{cm:AdditionalTasks}"

[Files]
Source: "Ymemo.exe";      DestDir: "{app}"; Flags: ignoreversion
Source: "ymemo-sync.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE";  DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion

[Icons]
Name: "{group}\Ymemo"; Filename: "{app}\Ymemo.exe"
Name: "{group}\{cm:UninstallIcon}"; Filename: "{uninstallexe}"

[InstallDelete]
; What the startup task used to make: started with a window, and unknown to the app's settings.
Type: files; Name: "{autostartup}\Ymemo.lnk"

[Run]
; Inbound firewall rules; a failure does not stop the install. Deleted first: `add` never
; replaces, so every update left one more of each.
;   Ymemo Sync — the sync daemon's transfers.
;   Ymemo LAN Pairing — the app's own UDP 21029 listener, which would otherwise pop the
;   Windows firewall dialog at first launch, right when the user is trying to pair.
Filename: "netsh"; Parameters: "advfirewall firewall delete rule name=""Ymemo Sync"""; Flags: runhidden
Filename: "netsh"; Parameters: "advfirewall firewall delete rule name=""Ymemo LAN Pairing"""; Flags: runhidden
Filename: "netsh"; \
  Parameters: "advfirewall firewall add rule name=""Ymemo Sync"" dir=in action=allow program=""{app}\ymemo-sync.exe"" enable=yes profile=any"; \
  Flags: runhidden; StatusMsg: "{cm:FirewallStatus}"
Filename: "netsh"; \
  Parameters: "advfirewall firewall add rule name=""Ymemo LAN Pairing"" dir=in action=allow program=""{app}\Ymemo.exe"" protocol=UDP localport=21029 enable=yes profile=any"; \
  Flags: runhidden; StatusMsg: "{cm:FirewallStatus}"
; The startup task writes the value the app's own switch does (autostart.rs), so the two agree.
Filename: "{sys}\reg.exe"; \
  Parameters: "add ""{#RunKey}"" /v Ymemo /t REG_SZ /d ""\""{app}\Ymemo.exe\"" --hidden"" /f"; \
  Flags: runhidden runasoriginaluser; Tasks: startup; Check: SetsStartup
Filename: "{sys}\reg.exe"; Parameters: "delete ""{#RunKey}"" /v Ymemo /f"; \
  Flags: runhidden runasoriginaluser; Tasks: not startup; Check: SetsStartup
; Optionally launch after install. runasoriginaluser: Setup runs elevated, but Ymemo is a
; per-user tray app — started elevated it would put its vault in the elevating account's
; profile and stand apart from the copy the user starts later.
Filename: "{app}\Ymemo.exe"; Description: "{cm:LaunchApp}"; \
  Flags: nowait postinstall skipifsilent runasoriginaluser

[UninstallRun]
; Remove the firewall rules.
Filename: "netsh"; Parameters: "advfirewall firewall delete rule name=""Ymemo Sync"""; \
  Flags: runhidden; RunOnceId: "DelYmemoFwRule"
Filename: "netsh"; Parameters: "advfirewall firewall delete rule name=""Ymemo LAN Pairing"""; \
  Flags: runhidden; RunOnceId: "DelYmemoPairFwRule"

[UninstallDelete]
; Clean out what is left in the app folder. User data lives in %APPDATA%\ymemo\Ymemo and is
; only removed if the user says so on the way out (see CurUninstallStepChanged).
Type: filesandordirs; Name: "{app}"

[Code]
var
  StartupRead, StartsAtLogin, Updating: Boolean;

{ Reads once, before anything is replaced, whether Ymemo starts at login now — as the user who
  is logged in, who need not be the one Setup runs as. }
procedure ReadStartup;
var
  Code: Integer;
begin
  if StartupRead then
    Exit;
  StartupRead := True;
  Updating := FileExists(AddBackslash(WizardDirValue) + 'Ymemo.exe');
  StartsAtLogin := FileExists(ExpandConstant('{autostartup}\Ymemo.lnk'));
  if not StartsAtLogin then
    StartsAtLogin := ExecAsOriginalUser(ExpandConstant('{sys}\reg.exe'),
      'query "{#RunKey}" /v Ymemo', '', SW_HIDE, ewWaitUntilTerminated, Code) and (Code = 0);
end;

{ An update offers the box as things are, not as they were at the last install. }
procedure CurPageChanged(CurPageID: Integer);
begin
  if (CurPageID <> wpSelectTasks) or StartupRead then
    Exit;
  ReadStartup;
  if Updating then
    if StartsAtLogin then
      WizardSelectTasks('startup')
    else
      WizardSelectTasks('!startup');
end;

{ A silent update asked nothing, so it changes nothing — beyond replacing the old shortcut. }
function SetsStartup: Boolean;
begin
  Result := not (Updating and WizardSilent) or (WizardIsTaskSelected('startup') and StartsAtLogin);
end;

{ Stops a running Ymemo before its files are replaced or removed.

  Three steps, each a fallback for the one before:
    1. `Ymemo.exe --quit` — the app saves open memos, closes its windows and shuts the sync
       daemon down over its REST API. It returns only once the app is really gone.
    2. taskkill on Ymemo.exe — for an installed version older than --quit.
    3. taskkill on ymemo-sync.exe — for a daemon orphaned by a version that predates the job
       object that now ties it to the app's lifetime.
  Every step is best effort: nothing here may stop an install.

  AsOriginalUser decides who sends step 1, and it is not a preference. `--quit` finds the
  running app through `instance.port` in the **per-user** data directory, so it has to run as
  whoever is logged in — but `ExecAsOriginalUser` exists only while installing. Calling it
  from the uninstaller raises "Cannot call ExecAsOriginalUser function during Uninstall" and
  takes the whole uninstall down with it, which is what 1.0.0 shipped.

  So the uninstaller uses plain Exec. Elevating an administrator's own account keeps that
  account's profile, so step 1 still works in the ordinary case; a standard user who typed
  someone else's admin password gets a --quit that finds no port and does nothing, and
  taskkill below removes the app the blunt way. Losing the graceful close is worth far less
  than an uninstall that cannot run at all. }
procedure StopYmemo(AppExe: String; AsOriginalUser: Boolean);
var
  Code: Integer;
begin
  if FileExists(AppExe) then
  begin
    if AsOriginalUser then
      ExecAsOriginalUser(AppExe, '--quit', '', SW_HIDE, ewWaitUntilTerminated, Code)
    else
      Exec(AppExe, '--quit', '', SW_HIDE, ewWaitUntilTerminated, Code);
  end;
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/T /F /IM Ymemo.exe', '',
       SW_HIDE, ewWaitUntilTerminated, Code);
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/T /F /IM ymemo-sync.exe', '',
       SW_HIDE, ewWaitUntilTerminated, Code);
  { The daemon releases its exe a moment after the process ends. }
  Sleep(500);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  ReadStartup;
  WizardForm.PreparingLabel.Caption := ExpandConstant('{cm:StoppingApp}');
  StopYmemo(ExpandConstant('{app}\Ymemo.exe'), True);
  Result := '';
end;

function InitializeUninstall(): Boolean;
begin
  StopYmemo(ExpandConstant('{app}\Ymemo.exe'), False);
  Result := True;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usPostUninstall then
    RegDeleteValue(HKEY_CURRENT_USER, 'Software\Microsoft\Windows\CurrentVersion\Run', 'Ymemo');
  { Someone removing the app usually means all of it, so **Yes is the default** and an
    uninstall that is simply confirmed leaves nothing behind. It still asks, because the
    memos are the user's and no other copy of them may exist: the vault is E2E encrypted
    with no server behind it, so a device without a paired partner is the only copy.

    Only the uninstalling account's data is reachable here; another user's copy under their
    own profile stays. A silent uninstall keeps the data — a script cannot answer, and
    guessing "delete" on the user's behalf is the one mistake with no way back. }
  if CurUninstallStep = usPostUninstall then
    if not UninstallSilent then
      if MsgBox(ExpandConstant('{cm:RemoveData}'), mbConfirmation, MB_YESNO or MB_DEFBUTTON1) = IDYES then
        DelTree(ExpandConstant('{userappdata}\ymemo\Ymemo'), True, True, True);
end;
