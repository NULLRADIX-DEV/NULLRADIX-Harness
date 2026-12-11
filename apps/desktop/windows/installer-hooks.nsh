; Hooks of the NSIS installer: user PATH, our processes, updates without uninstalling first.

; __FILEDIR__ is read up here; inside a macro it names the folder of installer.nsi
!define NULLRADIX_HOOKS_DIR "${__FILEDIR__}"

; runs nullradix-installer.ps1 in a mode; its exit code, or error or timeout, lands in $0
!macro NULLRADIX_RUN_SCRIPT MODE
  InitPluginsDir
  File "/oname=$PLUGINSDIR\nullradix-installer.ps1" "${NULLRADIX_HOOKS_DIR}\nullradix-installer.ps1"
  System::Call 'Kernel32::SetEnvironmentVariable(t "NULLRADIX_BIN_DIR", t "$INSTDIR")i'
  nsExec::ExecToLog `powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$PLUGINSDIR\nullradix-installer.ps1" -Mode ${MODE}`
  Pop $0
!macroend

; a required step: its failure is shown, the installer goes on and the log keeps the reason
!macro NULLRADIX_STEP MODE WHAT
  Push $0
  !insertmacro NULLRADIX_RUN_SCRIPT ${MODE}
  StrCmp $0 0 +2
  MessageBox MB_OK|MB_ICONEXCLAMATION "${WHAT} did not work (result $0). The details show why." /SD IDOK
  Pop $0
!macroend

; Tauri asks to uninstall first while UninstallString is set; the welcome page moves it aside.
!define /ifndef NULLRADIX_UNINSTKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\NULLRADIX"
!define MUI_PAGE_CUSTOMFUNCTION_LEAVE NullradixWelcomeLeave
!define MUI_CUSTOMFUNCTION_ABORT NullradixRestoreUninstallString

Function NullradixWelcomeLeave
  Push $0
  Push $1
  !insertmacro NULLRADIX_RUN_SCRIPT runs
  StrCpy $1 $0
  !insertmacro NULLRADIX_RUN_SCRIPT servers
  ; below zero or error: the count failed, the install itself ends what runs
  IntCmp $0 0 nullradix_hidden nullradix_hidden
  StrCpy $0 "NULLRADIX is running and closes for the update."
  IntCmp $1 1 nullradix_one_run nullradix_hint nullradix_many_runs
  nullradix_one_run:
  StrCpy $0 "$0$\r$\n$\r$\nThe running session goes on; NULLRADIX picks up its result after the restart."
  Goto nullradix_hint
  nullradix_many_runs:
  StrCpy $0 "$0$\r$\n$\r$\nThe $1 running sessions go on; NULLRADIX picks up their results after the restart."
  nullradix_hint:
  MessageBox MB_OKCANCEL|MB_ICONINFORMATION $0 /SD IDOK IDOK nullradix_hidden
  Pop $1
  Pop $0
  ; Cancel stays on the welcome page
  Abort
  nullradix_hidden:
  ReadRegStr $0 SHCTX "${NULLRADIX_UNINSTKEY}" "UninstallString"
  StrCmp $0 "" nullradix_done
  WriteRegStr SHCTX "${NULLRADIX_UNINSTKEY}" "NullradixUninstallString" $0
  DeleteRegValue SHCTX "${NULLRADIX_UNINSTKEY}" "UninstallString"
  nullradix_done:
  Pop $1
  Pop $0
FunctionEnd

Function NullradixRestoreUninstallString
  Push $0
  ReadRegStr $0 SHCTX "${NULLRADIX_UNINSTKEY}" "NullradixUninstallString"
  StrCmp $0 "" +3
  WriteRegStr SHCTX "${NULLRADIX_UNINSTKEY}" "UninstallString" $0
  DeleteRegValue SHCTX "${NULLRADIX_UNINSTKEY}" "NullradixUninstallString"
  Pop $0
FunctionEnd

Function .onInstFailed
  Call NullradixRestoreUninstallString
FunctionEnd

; stops the daemon and the app, moves our locked programs aside and empties the old web build
!macro NSIS_HOOK_PREINSTALL
  !insertmacro NULLRADIX_STEP install "Closing the running NULLRADIX"
!macroend

; an update runs the uninstaller with /UPDATE or from the folder; else it asks while runs go on
!macro NSIS_HOOK_PREUNINSTALL
  Push $0
  StrCmp $UpdateMode 1 nullradix_update
  StrCmp $EXEDIR $INSTDIR nullradix_update
  !insertmacro NULLRADIX_RUN_SCRIPT runs
  StrCmp $0 "error" nullradix_unknown
  StrCmp $0 "timeout" nullradix_unknown
  IntCmp $0 0 nullradix_uninstall nullradix_unknown
  MessageBox MB_YESNO|MB_ICONEXCLAMATION|MB_DEFBUTTON2 \
    "NULLRADIX still has $0 running sessions. Uninstalling now stops them.$\r$\n$\r$\nUninstall anyway?" \
    /SD IDYES IDYES nullradix_uninstall
  Goto nullradix_cancel
  nullradix_unknown:
  MessageBox MB_YESNO|MB_ICONEXCLAMATION|MB_DEFBUTTON2 \
    "NULLRADIX could not check for running sessions ($0). Uninstalling now stops any that run.$\r$\n$\r$\nUninstall anyway?" \
    /SD IDYES IDYES nullradix_uninstall
  nullradix_cancel:
  Pop $0
  Abort "Cancelled: sessions may still be running."
  nullradix_uninstall:
  Pop $0
  !insertmacro NULLRADIX_STEP uninstall "Closing NULLRADIX and its sessions"
  Goto nullradix_done
  nullradix_update:
  Pop $0
  !insertmacro NULLRADIX_STEP update "Closing the running NULLRADIX"
  nullradix_done:
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ; the install wrote UninstallString again; the value set aside is no longer needed
  DeleteRegValue SHCTX "${NULLRADIX_UNINSTKEY}" "NullradixUninstallString"
  !insertmacro NULLRADIX_STEP path-add "Adding NULLRADIX to the PATH"
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ; an update keeps the sender of the toasts; an uninstall by another user clears only that user's HKCU
  StrCmp $UpdateMode 1 nullradix_sender_kept
  StrCmp $EXEDIR $INSTDIR nullradix_sender_kept
  DeleteRegKey HKCU "Software\Classes\AppUserModelId\NULLRADIX.Notifications"
  nullradix_sender_kept:
  !insertmacro NULLRADIX_STEP path-remove "Removing NULLRADIX from the PATH"
!macroend
