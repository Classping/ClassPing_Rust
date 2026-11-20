; Inno Setup script for the ClassPing Windows installer.
; Built in CI: iscc /DAppVersion=0.1.0 packaging\windows\ClassPing.iss
; Per-user install (no admin prompt), Start menu + optional desktop shortcut.

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif

[Setup]
; A new AppId, not the Tauri app's: the two install side by side until the
; native app replaces it (PHASES.md, phase 5).
AppId={{6E2C3A1F-8B44-4C1E-9C73-2F5D0A9B7E41}
AppName=ClassPing
AppVersion={#AppVersion}
AppPublisher=ClassPing
AppPublisherURL=https://classping.space
DefaultDirName={localappdata}\Programs\ClassPing
DefaultGroupName=ClassPing
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
; Ask Restart Manager to close a running ClassPing before replacing its exe.
; The [Run] entry below owns the one intentional relaunch.
CloseApplications=yes
RestartApplications=no
OutputDir=..\..\dist
OutputBaseFilename=ClassPing-{#AppVersion}-Windows-x64-Setup
SetupIconFile=ClassPing.ico
UninstallDisplayIcon={app}\ClassPing.exe
Compression=lzma2
SolidCompression=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
WizardStyle=modern

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; Flags: unchecked

[Files]
Source: "..\..\target\release\classping.exe"; DestDir: "{app}"; DestName: "ClassPing.exe"; Flags: ignoreversion

[Icons]
; AppUserModelID: Windows only shows a toast for an app it can name, and the
; Start menu shortcut is where it learns it. Must match NOTICE_APP_ID in main.rs.
Name: "{group}\ClassPing"; Filename: "{app}\ClassPing.exe"; AppUserModelID: "space.classping.native"
Name: "{autodesktop}\ClassPing"; Filename: "{app}\ClassPing.exe"; Tasks: desktopicon; AppUserModelID: "space.classping.native"

[Registry]
; Phase 4c: classping-native:// opens ClassPing with the link as its argument
; (the running copy receives it through the single-instance channel). Per
; user, so no admin prompt, and removed on uninstall.
Root: HKCU; Subkey: "Software\Classes\classping-native"; ValueType: string; ValueName: ""; ValueData: "URL:ClassPing"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\classping-native"; ValueType: string; ValueName: "URL Protocol"; ValueData: ""
Root: HKCU; Subkey: "Software\Classes\classping-native\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: """{app}\ClassPing.exe"",0"
Root: HKCU; Subkey: "Software\Classes\classping-native\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\ClassPing.exe"" ""%1"""
; "Open at login" writes HKCU\...\Run\ClassPing; remove it on uninstall.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: none; ValueName: "ClassPing"; Flags: uninsdeletevalue dontcreatekey

[Run]
Filename: "{app}\ClassPing.exe"; Description: "Open ClassPing"; Flags: nowait postinstall skipifsilent
