; Hooks of the NSIS installer: PATH, running processes, updates without uninstalling.

; PATH goes through PowerShell: NSIS strings would cut long values and expand %VAR% entries.
; The folder comes in NULLRADIX_BIN_DIR and needs no quoting; `$$` is a `$` for PowerShell.
!define NULLRADIX_PATH_READ "$$d = $$env:NULLRADIX_BIN_DIR.TrimEnd([char]92); \
$$k = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $$true); \
$$p = [string]$$k.GetValue('Path', '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames); \
$$items = @($$p -split ';' | Where-Object { $$_ -ne '' }); \
$$rest = @($$items | Where-Object { $$_.TrimEnd([char]92) -ne $$d })"

; clearing a missing variable tells new terminals the environment changed
!define NULLRADIX_PATH_NOTIFY "[Environment]::SetEnvironmentVariable('NULLRADIX_PATH_REFRESH', $$null, 'User')"

!define NULLRADIX_PATH_ADD "${NULLRADIX_PATH_READ}; \
if ($$rest.Count -ne $$items.Count) { exit 0 }; \
$$k.SetValue('Path', (($$items + $$d) -join ';'), [Microsoft.Win32.RegistryValueKind]::ExpandString); \
${NULLRADIX_PATH_NOTIFY}"

!define NULLRADIX_PATH_REMOVE "${NULLRADIX_PATH_READ}; \
if ($$rest.Count -eq $$items.Count) { exit 0 }; \
$$k.SetValue('Path', ($$rest -join ';'), [Microsoft.Win32.RegistryValueKind]::ExpandString); \
${NULLRADIX_PATH_NOTIFY}"

; backticks delimit the line: the script holds ' and the call holds "
!macro NULLRADIX_RUN_PATH_SCRIPT SCRIPT
  System::Call 'Kernel32::SetEnvironmentVariable(t "NULLRADIX_BIN_DIR", t "$INSTDIR")i'
  ; a failure does not stop the install; $0 stays for the main script
  Push $0
  nsExec::Exec `powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "${SCRIPT}"`
  Pop $0
  Pop $0
!macroend

; __FILEDIR__ is read up here; inside a macro it names the folder of installer.nsi
!define NULLRADIX_HOOKS_DIR "${__FILEDIR__}"

; runs nullradix-processes.ps1 in a mode; its exit code lands in $0
!macro NULLRADIX_RUN_PROCESS_SCRIPT MODE
  InitPluginsDir
  File "/oname=$PLUGINSDIR\nullradix-processes.ps1" "${NULLRADIX_HOOKS_DIR}\nullradix-processes.ps1"
  System::Call 'Kernel32::SetEnvironmentVariable(t "NULLRADIX_BIN_DIR", t "$INSTDIR")i'
  nsExec::Exec `powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$PLUGINSDIR\nullradix-processes.ps1" -Mode ${MODE}`
  Pop $0
!macroend

; Tauri asks to uninstall first while UninstallString is set; the welcome page moves it aside.
; The install writes it again; a cancelled or failed install puts the old value back.
!define /ifndef NULLRADIX_UNINSTKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\NULLRADIX"
!define MUI_PAGE_CUSTOMFUNCTION_LEAVE NullradixWelcomeLeave
!define MUI_CUSTOMFUNCTION_ABORT NullradixRestoreUninstallString

Function NullradixWelcomeLeave
  Push $0
  Push $1
  !insertmacro NULLRADIX_RUN_PROCESS_SCRIPT runs
  StrCpy $1 $0
  !insertmacro NULLRADIX_RUN_PROCESS_SCRIPT servers
  ; "error" instead of a number, PowerShell missing, counts as 0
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

; ends the app and `serve`, moves locked files aside and empties the old web folder
!macro NSIS_HOOK_PREINSTALL
  Push $0
  !insertmacro NULLRADIX_RUN_PROCESS_SCRIPT install
  Pop $0
!macroend

; an update runs the uninstaller with /UPDATE or from the folder; else it asks while runs go on
!macro NSIS_HOOK_PREUNINSTALL
  Push $0
  StrCmp $UpdateMode 1 nullradix_update
  StrCmp $EXEDIR $INSTDIR nullradix_update
  !insertmacro NULLRADIX_RUN_PROCESS_SCRIPT runs
  IntCmp $0 0 nullradix_uninstall nullradix_uninstall
  MessageBox MB_YESNO|MB_ICONEXCLAMATION|MB_DEFBUTTON2 \
    "NULLRADIX still has $0 running sessions. Uninstalling now stops them.$\r$\n$\r$\nUninstall anyway?" \
    /SD IDYES IDYES nullradix_uninstall
  Pop $0
  Abort "Cancelled: sessions are still running."
  nullradix_uninstall:
  !insertmacro NULLRADIX_RUN_PROCESS_SCRIPT uninstall
  Goto nullradix_done
  nullradix_update:
  !insertmacro NULLRADIX_RUN_PROCESS_SCRIPT update
  nullradix_done:
  Pop $0
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ; the install wrote UninstallString again; the value set aside is no longer needed
  DeleteRegValue SHCTX "${NULLRADIX_UNINSTKEY}" "NullradixUninstallString"
  !insertmacro NULLRADIX_RUN_PATH_SCRIPT "${NULLRADIX_PATH_ADD}"
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  !insertmacro NULLRADIX_RUN_PATH_SCRIPT "${NULLRADIX_PATH_REMOVE}"
!macroend
