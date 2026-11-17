#define AppVersion GetEnv("CRYO_VERSION")
#if AppVersion == ""
  #define AppVersion "0.1.0"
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
WizardImageFile=wizard.bmp,wizard@2x.bmp
WizardSmallImageFile=wizard-small.bmp,wizard-small@2x.bmp
WizardImageStretch=no
Compression=lzma2/max
SolidCompression=yes
CloseApplications=yes
RestartApplications=no
ShowLanguageDialog=auto

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "spanish"; MessagesFile: "compiler:Languages\Spanish.isl"
Name: "portuguese"; MessagesFile: "compiler:Languages\BrazilianPortuguese.isl"
Name: "russian"; MessagesFile: "compiler:Languages\Russian.isl"
Name: "japanese"; MessagesFile: "compiler:Languages\Japanese.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"

[Files]
Source: "..\..\target\release\cryo.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Cryo"; Filename: "{app}\cryo.exe"
Name: "{autodesktop}\Cryo"; Filename: "{app}\cryo.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\cryo.exe"; Description: "{cm:LaunchProgram,Cryo}"; Flags: nowait postinstall skipifsilent
