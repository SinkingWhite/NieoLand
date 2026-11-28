#ifndef AppVersion
  #define AppVersion "0.1.0"
#endif

[Setup]
AppId={{7E5631EC-8BF4-46AF-A437-756866D6E891}
AppName=NieoLand
AppVersion={#AppVersion}
AppPublisher=NieoLand
DefaultDirName={localappdata}\Programs\NieoLand
DefaultGroupName=NieoLand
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
