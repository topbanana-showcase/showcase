; Showcase installer hooks (Tauri NSIS).
;
; The installer adds no Windows-startup entry. The app has one of its own,
; under its name, only while the player's switch is on and a game waits to be
; read (see src/startup.rs); uninstalling takes it away. Finals Replay's own
; entry is never touched.
;
; "Play THE FINALS" starts this app beside the game, then asks Steam to start
; THE FINALS the normal way (see src/lifecycle.rs, PLAY_ARG).
;
; The app was called "Finals Tracker" until 2026-12-22. An install with that
; name is taken over: this one goes into its folder, over its exe, so the
; pinned shortcuts still work and no old version is left to start. ("THE FINALS Post Game" and "THE FINALS Showcase", its names in between, had no installer that anyone ran.)
; Then its shortcuts and its line in Windows' list of apps go. The
; settings and recordings are elsewhere and stay as they are.

!define NEW_NAME "Showcase"
!define OLD_NAME "Finals Tracker"
!define OLD_KEY "Software\Finals Tracker (fork of Finals Replay by QuentinSoftpaw)"
!define OLD_UNINSTKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${OLD_NAME}"

; Where the app is installed under its old name ("": it isn't).
Var OldDir
Var IsOldShortcut

; Before the first page: the old app's folder, unless another was asked for or
; the app is installed under its new name already.
!define MUI_CUSTOMFUNCTION_GUIINIT TakeOldFolder
Function TakeOldFolder
  ReadRegStr $OldDir HKCU "${OLD_KEY}\${OLD_NAME}" ""
  ${IfNot} ${FileExists} "$OldDir\finals-tracker.exe"
    StrCpy $OldDir ""
  ${EndIf}
  ${If} $OldDir != ""
  ${AndIf} $INSTDIR == "$LOCALAPPDATA\${NEW_NAME}"
    StrCpy $INSTDIR $OldDir
  ${EndIf}
FunctionEnd

; A shortcut of the old app goes. $IsOldShortcut: 1 if there was one.
!macro DropOldShortcut folder
  !insertmacro IsShortcutTarget "${folder}\${OLD_NAME}.lnk" "$OldDir\${MAINBINARYNAME}.exe"
  Pop $IsOldShortcut
  ${If} $IsOldShortcut = 1
    Delete "${folder}\${OLD_NAME}.lnk"
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREINSTALL
  ${If} ${Silent}
    ; No pages, so the folder wasn't looked up yet.
    Call TakeOldFolder
    ${If} $OldDir == $INSTDIR
      SetOutPath $INSTDIR
      RMDir "$LOCALAPPDATA\${NEW_NAME}"
    ${EndIf}
  ${EndIf}
  ${If} $OldDir != ""
  ${AndIf} $OldDir != $INSTDIR
    !insertmacro CheckIfAppIsRunning "$OldDir\${MAINBINARYNAME}.exe" "${OLD_NAME}"
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ; The developer's tool came along until 2026-12-23; the uninstaller no longer
  ; knows it.
  Delete "$INSTDIR\hud-replay.exe"
  ; Not when the app updates itself: a shortcut the player took away stays away.
  ${If} $UpdateMode <> 1
    CreateShortCut "$SMPROGRAMS\Play THE FINALS.lnk" "$INSTDIR\${MAINBINARYNAME}.exe" "--play" "$INSTDIR\${MAINBINARYNAME}.exe" 0
    CreateShortCut "$DESKTOP\Play THE FINALS.lnk" "$INSTDIR\${MAINBINARYNAME}.exe" "--play" "$INSTDIR\${MAINBINARYNAME}.exe" 0
  ${EndIf}
  ${If} $OldDir != ""
    !insertmacro DropOldShortcut "$SMPROGRAMS"
    !insertmacro DropOldShortcut "$DESKTOP"
    ${If} $IsOldShortcut = 1
      CreateShortCut "$DESKTOP\${NEW_NAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
      !insertmacro SetLnkAppUserModelId "$DESKTOP\${NEW_NAME}.lnk"
    ${EndIf}
    ${If} $OldDir != $INSTDIR
      Delete "$OldDir\${MAINBINARYNAME}.exe"
      Delete "$OldDir\hud-replay.exe"
      Delete "$OldDir\uninstall.exe"
      RMDir "$OldDir"
    ${EndIf}
    DeleteRegKey HKCU "${OLD_UNINSTKEY}"
    DeleteRegKey HKCU "${OLD_KEY}\${OLD_NAME}"
    DeleteRegKey /ifempty HKCU "${OLD_KEY}"
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $UpdateMode <> 1
    Delete "$SMPROGRAMS\Play THE FINALS.lnk"
    Delete "$DESKTOP\Play THE FINALS.lnk"
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Showcase"
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "THE FINALS Showcase"
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "THE FINALS Post Game"
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Finals Tracker"
  ${EndIf}
  ; "Delete the application data": the settings and the log. Only the app's own
  ; files by name: with no other place for them, videos go in here too, and
  ; those are the player's. A test build has a folder of its own.
  ${If} $DeleteAppDataCheckboxState = 1
  ${AndIf} $UpdateMode <> 1
  ${AndIf} "${PRODUCTNAME}" == "${NEW_NAME}"
    SetShellVarContext current
    Delete "$APPDATA\FinalsTracker\*.json"
    Delete "$APPDATA\FinalsTracker\*.txt"
    RMDir /r "$APPDATA\FinalsTracker\logs"
    RMDir "$APPDATA\FinalsTracker"
  ${EndIf}
!macroend
