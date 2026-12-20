; NSIS installer script for Rabby Terminal (invoked by package-windows.ps1).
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
!ifndef ICON
  !define ICON ""
!endif

Unicode True

Name "Rabby Terminal"
OutFile "${OUTFILE}"
InstallDir "$LOCALAPPDATA\Programs\Rabby Terminal"
InstallDirRegKey HKCU "Software\Rabby Terminal" "InstallDir"
RequestExecutionLevel user

Page directory
Page instfiles

UninstPage uninstConfirm
UninstPage instfiles

Section "Rabby Terminal" SecMain
  SetOutPath "$INSTDIR"
  File "${BINARY}"
  !if "${ICON}" != ""
    File "/oname=rabby-terminal.ico" "${ICON}"
  !endif
  WriteUninstaller "$INSTDIR\uninstall.exe"
  WriteRegStr HKCU "Software\Rabby Terminal" "InstallDir" "$INSTDIR"

  !if "${ICON}" != ""
    CreateShortCut "$SMPROGRAMS\Rabby Terminal.lnk" "$INSTDIR\rabby-terminal.exe" "" "$INSTDIR\rabby-terminal.ico" 0
    CreateShortCut "$DESKTOP\Rabby Terminal.lnk" "$INSTDIR\rabby-terminal.exe" "" "$INSTDIR\rabby-terminal.ico" 0
  !else
    CreateShortCut "$SMPROGRAMS\Rabby Terminal.lnk" "$INSTDIR\rabby-terminal.exe"
    CreateShortCut "$DESKTOP\Rabby Terminal.lnk" "$INSTDIR\rabby-terminal.exe"
  !endif

  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Rabby Terminal" "DisplayName" "Rabby Terminal"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Rabby Terminal" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Rabby Terminal" "Publisher" "chenfengly"
  !if "${ICON}" != ""
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Rabby Terminal" "DisplayIcon" "$INSTDIR\rabby-terminal.ico"
  !else
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Rabby Terminal" "DisplayIcon" "$INSTDIR\rabby-terminal.exe"
  !endif
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Rabby Terminal" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Rabby Terminal" "NoModify" 1
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Rabby Terminal" "NoRepair" 1
SectionEnd

Section "Uninstall"
  Delete "$INSTDIR\rabby-terminal.exe"
  Delete "$INSTDIR\rabby-terminal.ico"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"

  Delete "$SMPROGRAMS\Rabby Terminal.lnk"
  Delete "$DESKTOP\Rabby Terminal.lnk"

  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Rabby Terminal"
  DeleteRegKey HKCU "Software\Rabby Terminal"
SectionEnd