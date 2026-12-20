; Adds the install folder to the current user's PATH, so `vivavox` works in a terminal.
; Removes it again on uninstall.

!macro NSIS_HOOK_POSTINSTALL
  Push $0
  Push $1
  ReadRegStr $0 HKCU "Environment" "PATH"
  ${StrLoc} $1 "$0" "$INSTDIR" ">"
  ${If} $1 == ""
    ${If} $0 == ""
      WriteRegExpandStr HKCU "Environment" "PATH" "$INSTDIR"
    ${Else}
      WriteRegExpandStr HKCU "Environment" "PATH" "$0;$INSTDIR"
    ${EndIf}
    SendMessage 0xFFFF 0x1A 0 "STR:Environment" /TIMEOUT=5000
  ${EndIf}
  Pop $1
  Pop $0
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  Push $0
  Push $1
  Push $2
  ReadRegStr $0 HKCU "Environment" "PATH"
  ${WordReplace} "$0" ";$INSTDIR" "" "+" $1
  ${If} $1 == $0
    ${WordReplace} "$0" "$INSTDIR;" "" "+" $1
  ${EndIf}
  ${If} $1 == $0
    ${If} $0 == "$INSTDIR"
      StrCpy $1 ""
    ${EndIf}
  ${EndIf}
  ${If} $1 != $0
    WriteRegExpandStr HKCU "Environment" "PATH" "$1"
    SendMessage 0xFFFF 0x1A 0 "STR:Environment" /TIMEOUT=5000
  ${EndIf}
  Pop $2
  Pop $1
  Pop $0
!macroend
