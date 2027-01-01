; Showcase installer hooks (Tauri NSIS).
;
; The installer adds no Windows-startup entry. The app has one of its own,
; under its name, only while the player's switch is on and a game waits to be
; read (see src/startup.rs); uninstalling takes it away. Finals Replay's own
; entry is never touched.
;
; "Showcase + THE FINALS" ("Play THE FINALS" until 2026-12-29) starts this app beside the game, then asks Steam to start
; THE FINALS the normal way (see src/lifecycle.rs, PLAY_ARG).
;
; The app was called "Finals Tracker" until 2026-12-22. An install with that
; name is taken over: this one goes into its folder, over its exe, so the
; pinned shortcuts still work and no old version is left to start. ("THE FINALS Post Game" and "THE FINALS Showcase", its names in between, had no installer that anyone ran.)
; Then its shortcuts and its line in Windows' list of apps go. The
; settings and recordings are elsewhere and stay as they are.

!define NEW_NAME "Showcase"
!define OLD_NAME "Finals Tracker"
; As in src/desktop.rs.
!define GAME_ICON "Showcase + THE FINALS"
!define GAME_ICON_WAS "Play THE FINALS"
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

; The icon that starts the game too gets its new name, where it still is.
!macro RenameGameIcon folder
  !insertmacro IsShortcutTarget "${folder}\${GAME_ICON_WAS}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
  Pop $IsOldShortcut
  ${If} $IsOldShortcut = 1
    ${If} ${FileExists} "${folder}\${GAME_ICON}.lnk"
      Delete "${folder}\${GAME_ICON_WAS}.lnk"
    ${Else}
      Rename "${folder}\${GAME_ICON_WAS}.lnk" "${folder}\${GAME_ICON}.lnk"
    ${EndIf}
  ${EndIf}
!macroend

; The app's own folder in %APPDATA%, as in src/identity.rs: a test build has its
; own. Only known here once the installer has its name, which is after this file.
!macro NameDataDir
  !ifndef DATA_DIR
    !if "${PRODUCTNAME}" == "Showcase Update Test"
      !define DATA_DIR "FinalsUpdateTest"
    !else
      !define DATA_DIR "FinalsTracker"
    !endif
  !endif
!macroend

; The version that is there now is put aside, one only, so that the player can go
; back to it (src/goback.rs): the program itself, and its number. Not when it's the
; same version once more. Whatever goes wrong here, the new one is installed.
!macro KeepVersionBefore
  !insertmacro NameDataDir
  ${If} ${FileExists} "$INSTDIR\${MAINBINARYNAME}.exe"
    ClearErrors
    GetDLLVersion "$INSTDIR\${MAINBINARYNAME}.exe" $R0 $R1
    ${IfNot} ${Errors}
      IntOp $R2 $R0 >> 16
      IntOp $R2 $R2 & 0xFFFF
      IntOp $R3 $R0 & 0xFFFF
      IntOp $R4 $R1 >> 16
      IntOp $R4 $R4 & 0xFFFF
      ${If} "$R2.$R3.$R4" != "${VERSION}"
        Delete "$APPDATA\${DATA_DIR}\before\before.json"
        Delete "$APPDATA\${DATA_DIR}\before\version.txt"
        Delete "$APPDATA\${DATA_DIR}\before\Showcase.exe"
        ; Not on a nearly full drive: the new program needs the room (ROOM_BYTES in src/updates.rs).
        ${GetRoot} "$APPDATA" $R5
        ClearErrors
        ${DriveSpace} "$R5\" "/D=F /S=M" $R6
        ${IfNot} ${Errors}
        ${AndIf} $R6 >= 300
          CreateDirectory "$APPDATA\${DATA_DIR}\before"
          ClearErrors
          CopyFiles /SILENT "$INSTDIR\${MAINBINARYNAME}.exe" "$APPDATA\${DATA_DIR}\before\Showcase.exe"
          ; Its number goes in last: without one there is nothing to go back to.
          ${If} ${Errors}
            Delete "$APPDATA\${DATA_DIR}\before\Showcase.exe"
          ${Else}
            FileOpen $R5 "$APPDATA\${DATA_DIR}\before\version.txt" w
            FileWrite $R5 "$R2.$R3.$R4"
            FileClose $R5
          ${EndIf}
        ${EndIf}
      ${EndIf}
    ${EndIf}
    ClearErrors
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
  !insertmacro KeepVersionBefore
!macroend

; What a change of version left beside the program (src/goback.rs): the folder is
; to be empty then.
!macro NSIS_HOOK_PREUNINSTALL
  Delete "$INSTDIR\left.exe"
  Delete "$INSTDIR\before.part"
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ; The developer's tool came along until 2026-12-23; the uninstaller no longer
  ; knows it.
  Delete "$INSTDIR\hud-replay.exe"
  Delete "$INSTDIR\left.exe"
  Delete "$INSTDIR\before.part"
  !insertmacro RenameGameIcon "$SMPROGRAMS"
  !insertmacro RenameGameIcon "$DESKTOP"
  ; Not when the app updates itself: a shortcut the player took away stays away.
  ${If} $UpdateMode <> 1
    CreateShortCut "$SMPROGRAMS\${GAME_ICON}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe" "--play" "$INSTDIR\${MAINBINARYNAME}.exe" 0
    CreateShortCut "$DESKTOP\${GAME_ICON}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe" "--play" "$INSTDIR\${MAINBINARYNAME}.exe" 0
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
    ; The version before is the app's, not the player's.
    !insertmacro NameDataDir
    SetShellVarContext current
    Delete "$APPDATA\${DATA_DIR}\before\Showcase.exe"
    Delete "$APPDATA\${DATA_DIR}\before\before.json"
    Delete "$APPDATA\${DATA_DIR}\before\version.txt"
    RMDir "$APPDATA\${DATA_DIR}\before"
    Delete "$SMPROGRAMS\${GAME_ICON}.lnk"
    Delete "$DESKTOP\${GAME_ICON}.lnk"
    Delete "$SMPROGRAMS\${GAME_ICON_WAS}.lnk"
    Delete "$DESKTOP\${GAME_ICON_WAS}.lnk"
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
    ; Those for the feedback (src/feedback.rs): they show the game.
    Delete "$APPDATA\FinalsTracker\showcase-picture-*.jpg"
    RMDir /r "$APPDATA\FinalsTracker\logs"
    RMDir "$APPDATA\FinalsTracker"
  ${EndIf}
!macroend
