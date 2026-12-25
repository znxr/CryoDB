#define AppVersion GetEnv("CRYO_VERSION")
#if AppVersion == ""
  #define AppVersion "1.0.5"
#endif

[Setup]
AppId={{6F3C1B52-0C5E-4B7D-9E21-C4A1D7E0B8A3}
AppName=Cryo
AppVersion={#AppVersion}
AppVerName=Cryo {#AppVersion}
AppPublisher=Mauricio Orquin
DefaultDirName={autopf}\Cryo
DefaultGroupName=Cryo
DisableProgramGroupPage=yes
DisableWelcomePage=no
DisableDirPage=no
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\..\dist
OutputBaseFilename=Cryo-{#AppVersion}-windows-x64-setup
SetupIconFile=..\..\assets\windows\cryo.ico
UninstallDisplayIcon={app}\cryo.exe
UninstallDisplayName=Cryo
WizardStyle=modern
CloseApplications=yes
RestartApplications=no
WizardImageFile=wizard.bmp,wizard@2x.bmp
WizardSmallImageFile=wizard-small.bmp,wizard-small@2x.bmp
WizardImageStretch=no
Compression=lzma2/max
SolidCompression=yes
ChangesEnvironment=yes
ShowLanguageDialog=auto

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "spanish"; MessagesFile: "compiler:Languages\Spanish.isl"
Name: "portuguese"; MessagesFile: "compiler:Languages\BrazilianPortuguese.isl"
Name: "russian"; MessagesFile: "compiler:Languages\Russian.isl"
Name: "japanese"; MessagesFile: "compiler:Languages\Japanese.isl"

[CustomMessages]
english.CommandLine=Command line:
english.AddToPath=Add the cryo command to PATH (use Cryo from any terminal and from AI agents)
spanish.CommandLine=Línea de comandos:
spanish.AddToPath=Agregar el comando cryo al PATH (usar Cryo desde cualquier terminal y desde agentes de IA)
portuguese.CommandLine=Linha de comando:
portuguese.AddToPath=Adicionar o comando cryo ao PATH (usar o Cryo em qualquer terminal e em agentes de IA)
russian.CommandLine=Командная строка:
russian.AddToPath=Добавить команду cryo в PATH (Cryo из любого терминала и из ИИ-агентов)
japanese.CommandLine=コマンドライン:
japanese.AddToPath=cryo コマンドを PATH に追加（どのターミナルや AI エージェントからでも Cryo を使用）

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"
Name: "addtopath"; Description: "{cm:AddToPath}"; GroupDescription: "{cm:CommandLine}"

[Files]
Source: "..\..\target\release\cryo.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\target\release\cryo-cli.exe"; DestDir: "{app}\bin"; DestName: "cryo.exe"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Cryo"; Filename: "{app}\cryo.exe"
Name: "{autodesktop}\Cryo"; Filename: "{app}\cryo.exe"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Classes\AppUserModelId\dev.cryo.Cryo"; ValueType: string; ValueName: "DisplayName"; ValueData: "Cryo"; Flags: uninsdeletekey

[Run]
Filename: "{app}\cryo.exe"; Description: "{cm:LaunchProgram,Cryo}"; Flags: nowait postinstall skipifsilent
Filename: "{app}\cryo.exe"; Flags: nowait runasoriginaluser; Check: RelaunchAfterUpdate

[Code]
const
  UserEnvironment = 'Environment';
  MachineEnvironment = 'SYSTEM\CurrentControlSet\Control\Session Manager\Environment';

function RelaunchAfterUpdate: Boolean;
begin
  Result := WizardSilent and (ExpandConstant('{param:RELAUNCH|0}') = '1');
end;

function PathRoot: Integer;
begin
  if IsAdminInstallMode then
    Result := HKEY_LOCAL_MACHINE
  else
    Result := HKEY_CURRENT_USER;
end;

function PathKey: String;
begin
  if IsAdminInstallMode then
    Result := MachineEnvironment
  else
    Result := UserEnvironment;
end;

function SameDir(A, B: String): Boolean;
begin
  Result := CompareText(RemoveBackslashUnlessRoot(Trim(A)), RemoveBackslashUnlessRoot(Trim(B))) = 0;
end;

function PathWith(Current, Dir: String; Add: Boolean): String;
var
  Rest, Part: String;
  Found, Keep: Boolean;
  Split: Integer;
begin
  Result := '';
  Found := False;
  Rest := Current;
  while Rest <> '' do
  begin
    Split := Pos(';', Rest);
    if Split = 0 then
    begin
      Part := Rest;
      Rest := '';
    end
    else
    begin
      Part := Copy(Rest, 1, Split - 1);
      Rest := Copy(Rest, Split + 1, Length(Rest));
    end;
    if Trim(Part) <> '' then
    begin
      Keep := True;
      if SameDir(Part, Dir) then
      begin
        Found := True;
        Keep := Add;
      end;
      if Keep then
      begin
        if Result = '' then
          Result := Part
        else
          Result := Result + ';' + Part;
      end;
    end;
  end;
  if Add and not Found then
  begin
    if Result = '' then
      Result := Dir
    else
      Result := Result + ';' + Dir;
  end;
end;

procedure UpdatePath(Add: Boolean);
var
  Current, Next, Dir: String;
begin
  Dir := ExpandConstant('{app}\bin');
  if not RegQueryStringValue(PathRoot, PathKey, 'Path', Current) then
    Current := '';
  Next := PathWith(Current, Dir, Add);
  if Next <> Current then
    RegWriteExpandStringValue(PathRoot, PathKey, 'Path', Next);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if (CurStep = ssPostInstall) and WizardIsTaskSelected('addtopath') then
    UpdatePath(True);
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usPostUninstall then
    UpdatePath(False);
end;
