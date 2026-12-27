Unicode true
RequestExecutionLevel user
!include "MUI2.nsh"
!include "x64.nsh"
Name "NWB VIDEO 6.2.2"
OutFile "NWB_VIDEO_6_2_2_Setup_x64.exe"
InstallDir "$LOCALAPPDATA\Programs\NWB VIDEO"
InstallDirRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\NWBVideo" "InstallLocation"
SetCompressor /SOLID lzma
SetCompressorDictSize 32
!define MUI_ICON "..\assets\icons\heart.ico"
!define MUI_UNICON "..\assets\icons\heart.ico"
!define REGKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\NWBVideo"
VIProductVersion "6.2.2.0"
VIAddVersionKey "ProductName" "NWB VIDEO"
VIAddVersionKey "FileDescription" "NWB VIDEO Setup"
VIAddVersionKey "FileVersion" "6.2.2"
VIAddVersionKey "LegalCopyright" "NWB VIDEO"
!define MUI_ABORTWARNING
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_COMPONENTS
!define MUI_PAGE_CUSTOMFUNCTION_LEAVE CheckWritable
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\nwb-video.exe"
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "Russian"
!insertmacro MUI_LANGUAGE "English"
LangString DesktopLink ${LANG_RUSSIAN} "Ярлык на рабочем столе"
LangString DesktopLink ${LANG_ENGLISH} "Desktop shortcut"
Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_ICONSTOP "Windows x64 required."
    Abort
  ${EndIf}
FunctionEnd
Section "NWB VIDEO + FFmpeg"
  SectionIn RO
  SetOutPath "$INSTDIR"
  File /r "payload\*"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateShortcut "$SMPROGRAMS\NWB VIDEO.lnk" "$INSTDIR\nwb-video.exe"
  WriteRegStr HKCU "${REGKEY}" "DisplayName" "NWB VIDEO"
  WriteRegStr HKCU "${REGKEY}" "DisplayVersion" "6.2.2"
  WriteRegStr HKCU "${REGKEY}" "DisplayIcon" "$INSTDIR\nwb-video.exe"
  WriteRegStr HKCU "${REGKEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${REGKEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegDWORD HKCU "${REGKEY}" "NoModify" 1
  WriteRegDWORD HKCU "${REGKEY}" "NoRepair" 1
SectionEnd
Section /o "$(DesktopLink)"
  CreateShortcut "$DESKTOP\NWB VIDEO.lnk" "$INSTDIR\nwb-video.exe"
  WriteRegDWORD HKCU "${REGKEY}" "Shortcut" 1
SectionEnd
Section "Uninstall"
  ReadRegDWORD $0 HKCU "${REGKEY}" "Shortcut"
  ${If} $0 == 1
    Delete "$DESKTOP\NWB VIDEO.lnk"
  ${EndIf}
  Delete "$SMPROGRAMS\NWB VIDEO.lnk"
  !include "remove.nsh"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  DeleteRegKey HKCU "${REGKEY}"
SectionEnd

Function CheckWritable
  ClearErrors
  CreateDirectory "$INSTDIR"
  IfErrors failed
  GetTempFileName $0 "$INSTDIR"
  IfErrors failed
  Delete "$0"
  Return
failed:
  MessageBox MB_ICONEXCLAMATION "$(FolderError)"
  Abort
FunctionEnd
LangString FolderError ${LANG_RUSSIAN} "Нет доступа для записи. Выберите другую папку."
LangString FolderError ${LANG_ENGLISH} "Cannot write to this folder. Choose another location."
