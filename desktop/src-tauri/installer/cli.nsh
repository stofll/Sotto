; The native helper edits the unexpanded user PATH without NSIS string limits.
; Exit 0 means the value changed, 2 means it was already in the requested state.
!define SOTTO_CLI_SOURCE "${__FILEDIR__}\..\.tauri-native\cli\sotto.exe"

!macro SottoCliPath action
  ClearErrors
  ExecWait '"$INSTDIR\${MAINBINARYNAME}.exe" --${action}-cli-path' $1
  ${If} ${Errors}
    StrCpy $1 1
  ${EndIf}
  ${If} $1 = 0
    SendMessage ${HWND_BROADCAST} ${WM_SETTINGCHANGE} 0 "STR:Environment" /TIMEOUT=2000
  ${ElseIf} $1 != 2
    DetailPrint "Could not update the user PATH for the Sotto CLI."
  ${EndIf}
!macroend

; The file and the last completed PATH registration can be in different
; locations while an upgrade retries a failed move. Never run the old EXE.
!macro SottoRegisterCli
  ReadRegStr $2 SHCTX "${UNINSTKEY}" "SottoCliPathBin"
  ReadRegDWORD $3 SHCTX "${UNINSTKEY}" "SottoCliPathAdded"
  ; Preserve ownership recorded by builds before SottoCliPathBin.
  ${If} $2 == ""
  ${AndIf} $3 = 1
    StrCpy $2 $0
    WriteRegStr SHCTX "${UNINSTKEY}" "SottoCliPathBin" "$2"
  ${EndIf}
  ; A completed registration is left alone even if the user removed the entry.
  ${If} $2 != "$INSTDIR\bin"
    ${If} $3 = 1
      !insertmacro SottoCliPath unregister
      ${If} $1 != 0
      ${AndIf} $1 != 2
        Goto sotto_cli_done
      ${EndIf}
    ${EndIf}
    WriteRegDWORD SHCTX "${UNINSTKEY}" "SottoCliPathAdded" 0
    WriteRegStr SHCTX "${UNINSTKEY}" "SottoCliPathBin" ""
    !insertmacro SottoCliPath register
    ${If} $1 = 0
      WriteRegDWORD SHCTX "${UNINSTKEY}" "SottoCliPathAdded" 1
    ${EndIf}
    ${If} $1 = 0
    ${OrIf} $1 = 2
      WriteRegStr SHCTX "${UNINSTKEY}" "SottoCliPathBin" "$INSTDIR\bin"
    ${EndIf}
  ${EndIf}
  sotto_cli_done:
!macroend

!macro SottoInstallCli
  ReadRegStr $0 SHCTX "${UNINSTKEY}" "SottoCliBin"
  ${If} $0 == "$INSTDIR\bin"
  ${OrIfNot} ${FileExists} "$INSTDIR\bin\sotto.exe"
    SetOutPath "$INSTDIR\bin"
    File "/oname=sotto.exe" "${SOTTO_CLI_SOURCE}"
    SetOutPath "$INSTDIR"
    !insertmacro SottoRegisterCli
    WriteRegStr SHCTX "${UNINSTKEY}" "SottoCliBin" "$INSTDIR\bin"
  ${Else}
    DetailPrint "An existing bin\sotto.exe was left in place."
  ${EndIf}
!macroend

!macro SottoUninstallCli
  ReadRegStr $0 SHCTX "${UNINSTKEY}" "SottoCliBin"
  ${If} $0 == "$INSTDIR\bin"
    ReadRegDWORD $0 SHCTX "${UNINSTKEY}" "SottoCliPathAdded"
    ${If} $0 = 1
    ${AndIf} $UpdateMode <> 1
      !insertmacro SottoCliPath unregister
    ${EndIf}
    Delete "$INSTDIR\bin\sotto.exe"
    RMDir "$INSTDIR\bin"
  ${EndIf}
!macroend
