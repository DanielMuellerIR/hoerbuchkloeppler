Unicode true
RequestExecutionLevel user
Name "Hörbuchklöppler"
OutFile "${OUTPUT}"
!ifdef HBK_INSTALL_TEST
InstallDir "$TEMP\Hoerbuchkloeppler-NSIS-Test"
!else
InstallDir "$LOCALAPPDATA\Programs\Hoerbuchkloeppler"
InstallDirRegKey HKCU "Software\Hoerbuchkloeppler\Install" "Directory"
!endif
ShowInstDetails show

!include "MUI2.nsh"
!include "FileFunc.nsh"
!include "Sections.nsh"
!include "LogicLib.nsh"

!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\Hoerbuchkloeppler"
!define INSTALL_KEY "Software\Hoerbuchkloeppler\Install"

!define ASSOC_MARKER "${INSTALL_KEY}\Dateizuordnungen"
!define PROG_ID "Hoerbuchkloeppler.Open"
!define PROG_KEY "Software\Classes\${PROG_ID}"
!define OPEN_CMD `'"$INSTDIR\Hoerbuchkloeppler.exe" "%1"'`

!macro AddOpenWith EXT
    ClearErrors
    ReadRegStr $0 HKCU "Software\Classes\${EXT}\OpenWithProgids" "${PROG_ID}"
    ${If} ${Errors}
        ClearErrors
        WriteRegStr HKCU "Software\Classes\${EXT}\OpenWithProgids" "${PROG_ID}" ""
        ${IfNot} ${Errors}
            WriteRegStr HKCU "${ASSOC_MARKER}" "${EXT}" "$INSTDIR"
        ${EndIf}
    ${EndIf}
!macroend

!macro RemoveOpenWith EXT
    ReadRegStr $0 HKCU "${ASSOC_MARKER}" "${EXT}"
    ${If} $0 == "$INSTDIR"
        ClearErrors
        ReadRegStr $0 HKCU "Software\Classes\${EXT}\OpenWithProgids" "${PROG_ID}"
        ${IfNot} ${Errors}
        ${AndIf} $0 == ""
            DeleteRegValue HKCU "Software\Classes\${EXT}\OpenWithProgids" "${PROG_ID}"
            DeleteRegKey /ifempty HKCU "Software\Classes\${EXT}\OpenWithProgids"
            DeleteRegKey /ifempty HKCU "Software\Classes\${EXT}"
        ${EndIf}
        DeleteRegValue HKCU "${ASSOC_MARKER}" "${EXT}"
    ${EndIf}
!macroend

!macro AllFormats ACTION
    !insertmacro ${ACTION} ".hkproject"
    !insertmacro ${ACTION} ".mp3"
    !insertmacro ${ACTION} ".m4a"
    !insertmacro ${ACTION} ".m4b"
    !insertmacro ${ACTION} ".mp4"
    !insertmacro ${ACTION} ".wav"
    !insertmacro ${ACTION} ".flac"
!macroend

!ifndef HBK_INSTALL_TEST
Function RegisterFormats
    ; HKCR lesen berücksichtigt auch bereits vorhandene systemweite Handler.
    ClearErrors
    ReadRegStr $0 HKCR "${PROG_ID}\shell\open\command" ""
    ${If} ${Errors}
        ClearErrors
        WriteRegStr HKCU "${PROG_KEY}\shell\open\command" "" ${OPEN_CMD}
        ${If} ${Errors}
            Return
        ${EndIf}
        WriteRegStr HKCU "${ASSOC_MARKER}" "Command" "$INSTDIR"
    ${Else}
        Return
    ${EndIf}
    !insertmacro AllFormats AddOpenWith

    ReadRegStr $0 HKCR ".hkproject" ""
    ${If} $0 == ""
        ClearErrors
        ReadRegStr $1 HKCU "Software\Classes\.hkproject" ""
        ${If} ${Errors}
            StrCpy $1 "absent"
        ${Else}
            StrCpy $1 "empty"
        ${EndIf}
        ClearErrors
        WriteRegStr HKCU "Software\Classes\.hkproject" "" "${PROG_ID}"
        ${IfNot} ${Errors}
            WriteRegStr HKCU "${ASSOC_MARKER}" "ProjectDefault" "$1"
        ${EndIf}
    ${EndIf}
    System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
FunctionEnd

Function un.UnregisterFormats
    ReadRegStr $0 HKCU "${ASSOC_MARKER}" "Command"
    ReadRegStr $1 HKCU "${PROG_KEY}\shell\open\command" ""
    ${If} $0 != "$INSTDIR"
    ${OrIf} $1 != ${OPEN_CMD}
        Return
    ${EndIf}
    !insertmacro AllFormats RemoveOpenWith
    ReadRegStr $0 HKCU "${ASSOC_MARKER}" "ProjectDefault"
    ReadRegStr $1 HKCU "Software\Classes\.hkproject" ""
    ${If} $1 == "${PROG_ID}"
        ${If} $0 == "absent"
            DeleteRegValue HKCU "Software\Classes\.hkproject" ""
            DeleteRegKey /ifempty HKCU "Software\Classes\.hkproject"
        ${ElseIf} $0 == "empty"
            WriteRegStr HKCU "Software\Classes\.hkproject" "" ""
        ${EndIf}
    ${EndIf}
    DeleteRegValue HKCU "${ASSOC_MARKER}" "ProjectDefault"
    DeleteRegValue HKCU "${ASSOC_MARKER}" "Command"
    DeleteRegKey /ifempty HKCU "${ASSOC_MARKER}"
    DeleteRegValue HKCU "${PROG_KEY}\shell\open\command" ""
    DeleteRegKey /ifempty HKCU "${PROG_KEY}\shell\open\command"
    DeleteRegKey /ifempty HKCU "${PROG_KEY}\shell\open"
    DeleteRegKey /ifempty HKCU "${PROG_KEY}\shell"
    DeleteRegKey /ifempty HKCU "${PROG_KEY}"
    System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
FunctionEnd
!endif

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "Hörbuchklöppler"
VIAddVersionKey "LegalCopyright" "Copyright (c) 2026 Daniel Müller"
VIAddVersionKey "FileDescription" "Hörbuchklöppler – Benutzerinstallation"
VIAddVersionKey "FileVersion" "${VERSION}"

!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "German"

Section "Hörbuchklöppler" Core
    SectionIn RO
    ; Ein vorhandener Ordner gehört möglicherweise einer anderen Installation.
    ${GetParent} "$INSTDIR" $0
    CreateDirectory "$0"
    System::Call 'kernel32::CreateDirectoryW(w "$INSTDIR", p 0) i.r0'
    IntCmp $0 0 existing
    ClearErrors
    SetOutPath "$INSTDIR"
    IfErrors failed
    SetOverwrite off
    File /oname=Hoerbuchkloeppler.exe "${HELPERS}\hbk-gui.exe"
    File /oname=kloeppler.exe "${HELPERS}\hbk-cli.exe"
    File /oname=hbk-maintenance.exe "${HELPERS}\hbk-maintenance.exe"
    WriteUninstaller "$INSTDIR\Uninstall.exe"
    IfErrors failed
    InitPluginsDir
    SetOutPath "$PLUGINSDIR"
    File /oname=payload.zip "${PAYLOAD}"
    IfErrors failed
    ExecWait '"$INSTDIR\hbk-maintenance.exe" bootstrap "$PLUGINSDIR\payload.zip" "${VERSION}" --quiet' $0
    IfErrors failed
    IntCmp $0 0 installed failed failed

    installed:
    !ifndef HBK_INSTALL_TEST
    WriteRegStr HKCU "${INSTALL_KEY}" "Directory" "$INSTDIR"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "Hörbuchklöppler"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${VERSION}"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
    SetOutPath "$INSTDIR"
    CreateShortcut "$SMPROGRAMS\Hörbuchklöppler.lnk" "$INSTDIR\Hoerbuchkloeppler.exe"
    Call RegisterFormats
    !endif
    Goto done

    existing:
    MessageBox MB_OK|MB_ICONSTOP "Der Installationsordner ist belegt. Für Aktualisierungen bitte die App verwenden." /SD IDOK
    SetErrorLevel 1
    Abort

    failed:
    SetOutPath "$TEMP"
    Delete "$INSTDIR\Hoerbuchkloeppler.exe"
    Delete "$INSTDIR\kloeppler.exe"
    Delete "$INSTDIR\hbk-maintenance.exe"
    Delete "$INSTDIR\Uninstall.exe"
    Delete "$INSTDIR\use.lock"
    RMDir "$INSTDIR\versions"
    RMDir "$INSTDIR"
    MessageBox MB_OK|MB_ICONSTOP "Die Installation konnte nicht abgeschlossen werden." /SD IDOK
    SetErrorLevel 1
    Abort
    done:
SectionEnd

!ifndef HBK_INSTALL_TEST
Section /o "kloeppler in den Benutzer-PATH aufnehmen" PathOption
    ExecWait '"$INSTDIR\hbk-maintenance.exe" add-path --quiet' $0
    IfErrors path_failed
    IntCmp $0 0 path_done path_failed path_failed
    path_failed:
    MessageBox MB_OK|MB_ICONEXCLAMATION "Der Benutzer-PATH konnte nicht geändert werden." /SD IDOK
    SetErrorLevel 1
    path_done:
SectionEnd

Function .onInit
    ; Die stille Probe kann den optionalen PATH-Eintrag gezielt einschalten.
    SetShellVarContext current
    ${GetParameters} $0
    ClearErrors
    ${GetOptions} $0 "/ADDCLI" $1
    IfErrors done
    !insertmacro SelectSection ${PathOption}
    done:
FunctionEnd

!endif

Function un.onInit
    SetShellVarContext current
    SetOutPath "$TEMP"
FunctionEnd

Section "Uninstall"
    !ifdef HBK_INSTALL_TEST
    ; Der Testhost räumt seinen eigens erzeugten Ordner auf. Der reguläre
    ; Helfer würde hier die PATH-Verwaltung im Benutzerprofil öffnen.
    SetErrorLevel 1
    Abort
    !else
    ExecWait '"$INSTDIR\hbk-maintenance.exe" uninstall --quiet' $0
    IfErrors blocked
    IntCmp $0 0 remove blocked blocked
    blocked:
    SetErrorLevel 1
    Abort
    remove:
    Call un.UnregisterFormats
    Delete "$SMPROGRAMS\Hörbuchklöppler.lnk"
    DeleteRegKey HKCU "${UNINSTALL_KEY}"
    DeleteRegValue HKCU "${INSTALL_KEY}" "Directory"
    DeleteRegKey /ifempty HKCU "${INSTALL_KEY}"
    Delete "$INSTDIR\Hoerbuchkloeppler.exe"
    Delete "$INSTDIR\kloeppler.exe"
    Delete "$INSTDIR\hbk-maintenance.exe"
    Delete "$INSTDIR\use.lock"
    Delete "$INSTDIR\Uninstall.exe"
    RMDir "$INSTDIR"
    !endif
SectionEnd
