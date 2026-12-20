; NSIS installer script for Tabby-Rust (invoked by package-windows.ps1).
; Required defines: VERSION, ARCH, BINARY, OUTFILE

!ifndef VERSION
  !define VERSION "0.1.0"
!endif
!ifndef ARCH
  !define ARCH "x64"
!endif
!ifndef BINARY
  !error "BINARY define is required"
!endif
!ifndef OUTFILE
  !error "OUTFILE define is required"
!endif

Unicode True

Name "Tabby-Rust"
OutFile "${OUTFILE}"
InstallDir "$LOCALAPPDATA\Programs\Tabby-Rust"
InstallDirRegKey HKCU "Software\Tabby-Rust" "InstallDir"
RequestExecutionLevel user

Page directory
Page instfiles

UninstPage uninstConfirm
UninstPage instfiles

Section "Tabby-Rust" SecMain
  SetOutPath "$INSTDIR"
  File "${BINARY}"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  WriteRegStr HKCU "Software\Tabby-Rust" "InstallDir" "$INSTDIR"

  CreateShortCut "$SMPROGRAMS\Tabby-Rust.lnk" "$INSTDIR\tabby-app.exe"
  CreateShortCut "$DESKTOP\Tabby-Rust.lnk" "$INSTDIR\tabby-app.exe"

  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Tabby-Rust" "DisplayName" "Tabby-Rust"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Tabby-Rust" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Tabby-Rust" "Publisher" "chenfengly"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Tabby-Rust" "DisplayIcon" "$INSTDIR\tabby-app.exe"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Tabby-Rust" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Tabby-Rust" "NoModify" 1
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Tabby-Rust" "NoRepair" 1
SectionEnd

Section "Uninstall"
  Delete "$INSTDIR\tabby-app.exe"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"

  Delete "$SMPROGRAMS\Tabby-Rust.lnk"
  Delete "$DESKTOP\Tabby-Rust.lnk"

  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Tabby-Rust"
  DeleteRegKey HKCU "Software\Tabby-Rust"
SectionEnd