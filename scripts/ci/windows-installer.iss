; Inno Setup 6 installer script for Rabby Terminal.
; Invoked by scripts/ci/package-windows.ps1.
;
; Required defines:
;   VERSION       numeric version, e.g. 0.1.0
;   ARCH          x64 | arm64
;   BINARY        path to rabby-terminal.exe
;   ICON          path to icon.ico
; Optional defines:
;   LICENSEFILE      path to LICENSE (shows a license page and installs LICENSE.txt)
;   NOTICEFILE       path to NOTICE (installed as NOTICE.txt)
;   THIRDPARTYFILE   path to THIRD-PARTY-LICENSES.md (installed as THIRD-PARTY-LICENSES.txt)

#ifndef VERSION
  #define VERSION "0.1.0"
#endif
#ifndef ARCH
  #define ARCH "x64"
#endif
#ifndef BINARY
  #error "BINARY define is required"
#endif
#ifndef ICON
  #define ICON ""
#endif
#ifndef LICENSEFILE
  #define LICENSEFILE ""
#endif
#ifndef NOTICEFILE
  #define NOTICEFILE ""
#endif
#ifndef THIRDPARTYFILE
  #define THIRDPARTYFILE ""
#endif

#define AppName "Rabby Terminal"
#define AppExe "rabby-terminal.exe"
#define AppPublisher "chenfengly"
#define InnoDir "inno"

[Setup]
; Stable AppId so upgrades replace the previous install.
AppId={{4A6DA872-49D2-4712-B262-168E67FDA631}
AppName={#AppName}
AppVersion={#VERSION}
AppVerName={#AppName} {#VERSION}
AppPublisher={#AppPublisher}
VersionInfoVersion={#VERSION}
VersionInfoProductName={#AppName}
VersionInfoProductVersion={#VERSION}
VersionInfoDescription={#AppName} Setup
DefaultDirName={autopf}\{#AppName}
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
; Per-user install by default (same location as the previous NSIS installer),
; with an optional "install for all users" choice in the dialog.
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
#if ARCH == "arm64"
ArchitecturesAllowed=arm64
ArchitecturesInstallIn64BitMode=arm64
#else
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
#endif
OutputDir=.
OutputBaseFilename=rabby-terminal-windows-{#ARCH}-setup
#if ICON != ""
SetupIconFile={#ICON}
UninstallDisplayIcon={app}\{#AppExe}
#endif
#if LICENSEFILE != ""
LicenseFile={#LICENSEFILE}
#endif
WizardStyle=modern dynamic
WizardSmallImageFile={#InnoDir}\wizard-small-55x55.bmp,{#InnoDir}\wizard-small-83x83.bmp,{#InnoDir}\wizard-small-110x110.bmp,{#InnoDir}\wizard-small-138x138.bmp,{#InnoDir}\wizard-small-165x165.bmp
WizardImageFile={#InnoDir}\wizard-large-164x314.bmp,{#InnoDir}\wizard-large-246x471.bmp,{#InnoDir}\wizard-large-328x628.bmp,{#InnoDir}\wizard-large-410x785.bmp,{#InnoDir}\wizard-large-492x942.bmp
ShowLanguageDialog=auto
Compression=lzma2/max
SolidCompression=yes
CloseApplications=yes
RestartApplications=no
UsePreviousAppDir=yes
UsePreviousTasks=yes
DisableWelcomePage=no

[Languages]
Name: "chinesesimp"; MessagesFile: "{#InnoDir}\ChineseSimplified.isl"
Name: "english"; MessagesFile: "compiler:Default.isl"

[Messages]
english.WelcomeLabel2=This will install {#AppName} {#VERSION} on your computer.%n%nA fast native terminal for SSH, serial, telnet and local shells.%n%nIt is recommended that you close all other applications before continuing.
chinesesimp.WelcomeLabel2=即将在您的计算机上安装 {#AppName} {#VERSION}。%n%n一款原生高性能终端，支持 SSH、串口、Telnet 与本地 Shell。%n%n建议您在继续安装前关闭所有其他应用程序。
english.FinishedLabel=Setup has finished installing {#AppName} on your computer.
chinesesimp.FinishedLabel=安装程序已在您的计算机中成功安装 {#AppName}。

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#BINARY}"; DestDir: "{app}"; DestName: "{#AppExe}"; Flags: ignoreversion
#if ICON != ""
Source: "{#ICON}"; DestDir: "{app}"; DestName: "rabby-terminal.ico"; Flags: ignoreversion
#endif
#if LICENSEFILE != ""
Source: "{#LICENSEFILE}"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
#endif
#if NOTICEFILE != ""
Source: "{#NOTICEFILE}"; DestDir: "{app}"; DestName: "NOTICE.txt"; Flags: ignoreversion
#endif
#if THIRDPARTYFILE != ""
Source: "{#THIRDPARTYFILE}"; DestDir: "{app}"; DestName: "THIRD-PARTY-LICENSES.txt"; Flags: ignoreversion
#endif

[Icons]
Name: "{group}\{#AppName}"; Filename: "{app}\{#AppExe}"
Name: "{group}\{cm:UninstallProgram,{#AppName}}"; Filename: "{uninstallexe}"
#if ICON != ""
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; IconFilename: "{app}\rabby-terminal.ico"; Tasks: desktopicon
#else
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; Tasks: desktopicon
#endif

[Run]
Filename: "{app}\{#AppExe}"; Description: "{cm:LaunchProgram,{#AppName}}"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
Type: files; Name: "{app}\rabby-terminal.ico"
Type: files; Name: "{app}\LICENSE.txt"
Type: files; Name: "{app}\NOTICE.txt"
Type: files; Name: "{app}\THIRD-PARTY-LICENSES.txt"
