#ifndef AppVersion
  #define AppVersion "0.2.0"
#endif
#ifndef AppGuid
  #define AppGuid "7E5631EC-8BF4-46AF-A437-756866D6E891"
#endif
#ifndef AppDisplayName
  #define AppDisplayName "NieoLand"
#endif
#ifndef StartupName
  #define StartupName "NieoLand"
#endif

[Setup]
AppId={{{#AppGuid}}
AppName={#AppDisplayName}
AppVersion={#AppVersion}
AppPublisher=NieoLand
DefaultDirName={code:GetDefaultDirName}
UsePreviousAppDir=yes
DefaultGroupName={#AppDisplayName}
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
DisableProgramGroupPage=yes
WizardStyle=modern
SetupIconFile=..\..\assets\nieoland.ico
UninstallDisplayIcon={app}\nieoland.exe
LicenseFile=..\..\LICENSE
OutputDir=..\..\dist
OutputBaseFilename=NieoLand-{#AppVersion}-Setup
Compression=lzma2
SolidCompression=yes
CloseApplications=yes
RestartApplications=no
SetupLogging=yes

[Languages]
Name: "chinesesimplified"; MessagesFile: "languages\ChineseSimplified.isl"

[Tasks]
Name: "desktopicon"; Description: "创建桌面快捷方式"; GroupDescription: "快捷方式："

[Dirs]
Name: "{app}"; Flags: uninsalwaysuninstall
Name: "{app}\data"; Flags: uninsneveruninstall

[Files]
Source: "..\..\target\release\nieoland.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "uninstall-helper.ps1"; DestDir: "{app}\support"; Flags: ignoreversion
Source: "INNO-SETUP-LICENSE.txt"; DestDir: "{app}\support"; Flags: ignoreversion

[Icons]
Name: "{group}\NieoLand"; Filename: "{app}\nieoland.exe"; WorkingDir: "{app}"
Name: "{autodesktop}\NieoLand"; Filename: "{app}\nieoland.exe"; WorkingDir: "{app}"; Tasks: desktopicon

[Run]
Filename: "{app}\nieoland.exe"; Description: "启动 NieoLand"; Flags: nowait postinstall skipifsilent

[Code]
var
  DeleteUserData: Boolean;

function InstalledDirectory(Root: Integer; var Directory: String): Boolean;
begin
  Result := RegQueryStringValue(Root,
    'Software\Microsoft\Windows\CurrentVersion\Uninstall\{{#AppGuid}}_is1',
    'InstallLocation', Directory);
  if not Result then
    Result := RegQueryStringValue(Root,
      'Software\Microsoft\Windows\CurrentVersion\Uninstall\{{#AppGuid}}_is1',
      'Inno Setup: App Path', Directory);
  Result := Result and FileExists(AddBackslash(Directory) + 'nieoland.exe');
end;

function StartupExecutable(Command: String): String;
var
  EndQuote: Integer;
begin
  Result := '';
  Command := Trim(Command);
  if Copy(Command, 1, 1) = '"' then
  begin
    { Keep indexing in Unicode Copy throughout; Pascal Script Pos may use an
      ANSI byte offset for non-ASCII paths. }
    EndQuote := 2;
    while (Copy(Command, EndQuote, 1) <> '') and
          (Copy(Command, EndQuote, 1) <> '"') do
      EndQuote := EndQuote + 1;
    if Copy(Command, EndQuote, 1) = '"' then
      Result := Copy(Command, 2, EndQuote - 2);
  end
  else if FileExists(Command) then
    Result := Command;
end;

function GetDefaultDirName(Param: String): String;
var
  Directory, Command, Executable: String;
begin
  { Keep the 0.1 AppId. Upgrade files in place; never run the old uninstaller. }
  if InstalledDirectory(HKCU, Directory) or
     InstalledDirectory(HKLM64, Directory) or
     InstalledDirectory(HKLM32, Directory) then
  begin
    Result := Directory;
    Exit;
  end;
  { A portable 0.1 copy may have only registered its startup command. }
  if RegQueryStringValue(HKCU,
    'Software\Microsoft\Windows\CurrentVersion\Run', '{#StartupName}', Command) then
  begin
    Executable := StartupExecutable(Command);
    if (CompareText(ExtractFileName(Executable), 'nieoland.exe') = 0) and
       FileExists(Executable) then
    begin
      Result := ExtractFileDir(Executable);
      Exit;
    end;
  end;
  Result := ExpandConstant('{localappdata}\Programs\NieoLand');
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  Command, Executable: String;
begin
  if CurStep = ssPostInstall then
  begin
    { Repair an existing entry only. Do not enable startup for other users,
      other copies, or overwrite Windows Startup Apps' disabled status. }
    if RegQueryStringValue(HKCU,
      'Software\Microsoft\Windows\CurrentVersion\Run', '{#StartupName}', Command) then
    begin
      Log('Found existing NieoLand startup registration.');
      Executable := StartupExecutable(Command);
      if CompareText(Executable, ExpandConstant('{app}\nieoland.exe')) = 0 then
      begin
        if RegWriteStringValue(HKCU,
          'Software\Microsoft\Windows\CurrentVersion\Run', '{#StartupName}',
          '"' + ExpandConstant('{app}\nieoland.exe') + '" --autostart') then
          Log('Updated existing NieoLand startup command.')
        else
          Log('Could not repair startup command; change it in NieoLand settings.');
      end
      else
        Log('Startup belongs to another copy; leaving it unchanged.');
    end;
  end;
end;

function InitializeUninstall(): Boolean;
var
  Answer: Integer;
begin
  Result := True;
  if UninstallSilent then
    DeleteUserData := ExpandConstant('{param:PURGEDATA|0}') = '1'
  else
  begin
    Answer := MsgBox('是否同时删除 NieoLand 的设置、邮箱缓存、词库和已下载模型？' + #13#10 + #13#10 +
      '选择“是”：完整清除。' + #13#10 + '选择“否”：保留安装目录中的 data 文件夹。' + #13#10 +
      '选择“取消”：退出卸载。', mbConfirmation, MB_YESNOCANCEL);
    Result := Answer <> IDCANCEL;
    DeleteUserData := Answer = IDYES;
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Params: String;
  ExitCode: Integer;
begin
  if CurUninstallStep = usUninstall then
  begin
    Params := '-NoProfile -NonInteractive -ExecutionPolicy Bypass -File "' +
      ExpandConstant('{app}\support\uninstall-helper.ps1') + '" -InstallDirectory "' +
      ExpandConstant('{app}') + '"';
    if DeleteUserData then
      Params := Params + ' -PurgeData';
    if not Exec(ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe'), Params,
      '', SW_HIDE, ewWaitUntilTerminated, ExitCode) then
      RaiseException('无法准备卸载。请关闭 NieoLand 后重新运行卸载程序。');
    if ExitCode <> 0 then
      RaiseException('无法关闭 NieoLand 或清理数据。请关闭程序后重新运行卸载程序。');
  end;
end;
