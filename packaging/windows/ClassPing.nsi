; NSIS script for the ClassPing Windows installer, built on a Mac:
;   makensis -DVERSION=0.2.0 -DVERSION4=0.2.0.0 packaging/windows/ClassPing.nsi
; (scripts/release-local.sh runs it). The CI build uses ClassPing.iss, which
; only runs on Windows; this is its twin and must install the same way:
; per user (no admin prompt), the same folder, Start menu shortcut with the
; AppUserModelID, optional desktop shortcut, classping-native:// links, and an
; uninstaller that also removes the "Open at login" entry.

Unicode true
!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "StrFunc.nsh"
!include "x64.nsh"
${Using:StrFunc} StrStr

!ifndef VERSION
  !define VERSION "0.0.0"
!endif
!ifndef VERSION4
  !define VERSION4 "0.0.0.0"
!endif

; Must match NOTICE_APP_ID in crates/app/src/main.rs: Windows only shows a
; toast for an app it can name, and the Start menu shortcut is where it learns it.
!define AUMID "space.classping.native"
; Its own Add/Remove Programs entry, not the Inno one ({6E2C...}_is1).
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\ClassPing.Native"

Name "ClassPing"
OutFile "..\..\dist\ClassPing-${VERSION}-Windows-x64-Setup.exe"
InstallDir "$LOCALAPPDATA\Programs\ClassPing"
RequestExecutionLevel user
SetCompressor /SOLID lzma
BrandingText "ClassPing ${VERSION}"

VIProductVersion "${VERSION4}"
VIAddVersionKey "ProductName" "ClassPing"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "FileDescription" "ClassPing Setup"
VIAddVersionKey "CompanyName" "ClassPing"
VIAddVersionKey "LegalCopyright" "Kelvin Wilch"

!define MUI_ICON "ClassPing.ico"
!define MUI_UNICON "ClassPing.ico"
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\ClassPing.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Open ClassPing"

!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

; Stamps an AppUserModelID on an existing shortcut. NSIS can't do this itself,
; so it goes through the shell's COM interfaces, with the System plugin:
;   IShellLinkW → IPersistFile::Load the .lnk → IPropertyStore::SetValue
;   (PKEY_AppUserModel_ID, a VT_LPWSTR) → Commit → IPersistFile::Save.
; Usage: Push "<lnk path>" then Call SetShortcutAumid. Failures are silent:
; the shortcut still works, only toasts would be missing.
Function SetShortcutAumid
  Exch $9 ; lnk path
  Push $0
  Push $1
  Push $2
  Push $3
  Push $4
  Push $5
  Push $6
  ; CLSID_ShellLink, CLSCTX_INPROC_SERVER, IID_IShellLinkW
  System::Call 'ole32::CoCreateInstance(g "{00021401-0000-0000-C000-000000000046}", p 0, i 1, g "{000214F9-0000-0000-C000-000000000046}", *p .r1) i .r0'
  ${If} $0 = 0
    ; IUnknown::QueryInterface(IID_IPersistFile)
    System::Call '$1->0(g "{0000010b-0000-0000-C000-000000000046}", *p .r2) i .r0'
    ${If} $0 = 0
      ; IPersistFile::Load(path, STGM_READWRITE)
      System::Call '$2->5(w r9, i 2) i .r0'
      ; IUnknown::QueryInterface(IID_IPropertyStore)
      System::Call '$1->0(g "{886D8EEB-8CF2-4446-8D02-CDBA1DBDCF99}", *p .r3) i .r0'
      ${If} $0 = 0
        ; PROPERTYKEY { fmtid, pid 5 } and a PROPVARIANT { vt = VT_LPWSTR (31), pwszVal }
        System::Call '*(g "{9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3}", i 5) p .r4'
        System::Call '*(&w${NSIS_MAX_STRLEN} "${AUMID}") p .r5'
        System::Call '*(i 31, i 0, p r5, i 0) p .r6'
        ; IPropertyStore::SetValue, then Commit
        System::Call '$3->6(p r4, p r6) i .r0'
        System::Call '$3->7() i .r0'
        ; IPersistFile::Save(NULL, TRUE): write back to the same file
        System::Call '$2->6(p 0, i 1) i .r0'
        System::Free $6
        System::Free $5
        System::Free $4
        System::Call '$3->2()'
      ${EndIf}
      System::Call '$2->2()'
    ${EndIf}
    System::Call '$1->2()'
  ${EndIf}
  Pop $6
  Pop $5
  Pop $4
  Pop $3
  Pop $2
  Pop $1
  Pop $0
  Pop $9
FunctionEnd

Function .onInit
  ; ClassPing is a 64-bit app; stop with a clear message rather than install
  ; something that can't start.
  ${IfNot} ${RunningX64}
    MessageBox MB_ICONSTOP "ClassPing needs 64-bit Windows 10 or 11."
    Abort
  ${EndIf}

  ; An update launched by the app exits on its next event-loop turn. Give it
  ; five seconds to leave. Older builds stay in the tray, so explain how to
  ; quit them and offer only Retry or Cancel. Continuing with a locked main
  ; executable previously produced NSIS's unsafe Abort/Retry/Ignore dialog.
  StrCpy $2 0
  wait_for_classping:
    nsExec::ExecToStack /OEM /TIMEOUT=5000 '"$SYSDIR\tasklist.exe" /NH /FI "IMAGENAME eq ClassPing.exe"'
    Pop $0
    Pop $1
    ${StrStr} $3 "$1" "ClassPing.exe"
    ${If} $0 != 0
    ${OrIf} $3 == ""
      Goto classping_stopped
    ${EndIf}
    IntOp $2 $2 + 1
    ${If} $2 < 20
      Sleep 250
      Goto wait_for_classping
    ${EndIf}
    MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "ClassPing is still running. Open its system-tray menu and choose Quit, then press Retry." IDRETRY retry_wait IDCANCEL cancel_install
  retry_wait:
    StrCpy $2 0
    Goto wait_for_classping
  cancel_install:
    Abort
  classping_stopped:
FunctionEnd

Section "ClassPing (required)" SecApp
  SectionIn RO
  SetShellVarContext current
  stage_executable:
  SetOutPath "$INSTDIR"
  ; Stage under a private name, then replace the app. The preflight above
  ; prevents a running executable from reaching NSIS's Abort/Retry/Ignore file
  ; prompt; every rename is checked so a failed replacement cannot look sound.
  File "/oname=ClassPing.installing.exe" "..\..\target\x86_64-pc-windows-msvc\release\classping.exe"
  Delete "$INSTDIR\ClassPing.previous.exe"
  IfFileExists "$INSTDIR\ClassPing.exe" 0 install_staged_exe
  ClearErrors
  Rename "$INSTDIR\ClassPing.exe" "$INSTDIR\ClassPing.previous.exe"
  IfErrors replace_failed
  install_staged_exe:
    ClearErrors
    Rename "$INSTDIR\ClassPing.installing.exe" "$INSTDIR\ClassPing.exe"
    IfErrors restore_previous
    Delete "$INSTDIR\ClassPing.previous.exe"
    Goto executable_installed
  restore_previous:
    Rename "$INSTDIR\ClassPing.previous.exe" "$INSTDIR\ClassPing.exe"
  replace_failed:
    Delete "$INSTDIR\ClassPing.installing.exe"
    MessageBox MB_RETRYCANCEL|MB_ICONSTOP "ClassPing could not be updated. Make sure it is closed, then press Retry." IDRETRY stage_executable IDCANCEL cancel_replacement
  cancel_replacement:
    Abort
  executable_installed:
  WriteUninstaller "$INSTDIR\Uninstall.exe"

  CreateShortcut "$SMPROGRAMS\ClassPing.lnk" "$INSTDIR\ClassPing.exe"
  Push "$SMPROGRAMS\ClassPing.lnk"
  Call SetShortcutAumid

  ; Phase 4c: classping-native:// opens ClassPing with the link as its
  ; argument (a running copy receives it through the single-instance channel).
  WriteRegStr HKCU "Software\Classes\classping-native" "" "URL:ClassPing"
  WriteRegStr HKCU "Software\Classes\classping-native" "URL Protocol" ""
  WriteRegStr HKCU "Software\Classes\classping-native\DefaultIcon" "" '"$INSTDIR\ClassPing.exe",0'
  WriteRegStr HKCU "Software\Classes\classping-native\shell\open\command" "" '"$INSTDIR\ClassPing.exe" "%1"'

  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "ClassPing"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "Publisher" "ClassPing"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "URLInfoAbout" "https://classping.space"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" '"$INSTDIR\ClassPing.exe",0'
  WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
SectionEnd

; Unticked by default, as in the Inno installer.
Section /o "Desktop shortcut" SecDesktop
  SetShellVarContext current
  CreateShortcut "$DESKTOP\ClassPing.lnk" "$INSTDIR\ClassPing.exe"
  Push "$DESKTOP\ClassPing.lnk"
  Call SetShortcutAumid
SectionEnd

Section "Uninstall"
  SetShellVarContext current
  ; Only what the installer made, plus the "Open at login" value the app
  ; writes. The planner data in the user's AppData stays, as with Inno.
  Delete "$INSTDIR\ClassPing.exe"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\ClassPing.lnk"
  Delete "$DESKTOP\ClassPing.lnk"
  DeleteRegKey HKCU "Software\Classes\classping-native"
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "ClassPing"
  DeleteRegKey HKCU "${UNINSTALL_KEY}"
SectionEnd
