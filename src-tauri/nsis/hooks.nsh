; RustSearch NSIS Installer & Uninstaller Hooks (Tauri v2)
; - Pre-install: gracefully stop running tray app and service before upgrade
; - Pre-uninstall: stop tray app, remove RustSearchService (elevated only if installed)
; - Post-uninstall: clean HKCU Run auto-start entry and optional %APPDATA%\RustSearch

!macro NSIS_HOOK_PREINSTALL
  ; Stop running rustsearch.exe before upgrading files
  nsExec::ExecToLog 'taskkill /F /IM rustsearch.exe'
  ; If RustSearchService exists, stop it cleanly so rustsearch-service.exe can be updated
  nsExec::Exec 'sc.exe query RustSearchService'
  Pop $0
  ${If} $0 == 0
    ExecShellWait "runas" "sc.exe" "stop RustSearchService" SW_HIDE
    Sleep 600
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  ; 1. Close running tray daemon and any on-demand UI process
  nsExec::ExecToLog 'taskkill /F /IM rustsearch.exe'
  Sleep 250

  ; 2. Only elevate to uninstall RustSearchService if the service is actually installed
  nsExec::Exec 'sc.exe query RustSearchService'
  Pop $0
  ${If} $0 == 0
    ${If} ${FileExists} "$INSTDIR\rustsearch-service.exe"
      ExecShellWait "runas" "$INSTDIR\rustsearch-service.exe" "--uninstall" SW_HIDE
    ${Else}
      ExecShellWait "runas" "cmd.exe" '/C sc.exe stop RustSearchService & timeout /t 1 /nobreak >nul & sc.exe delete RustSearchService' SW_HIDE
    ${EndIf}
    Sleep 800
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ; 3. Remove HKCU auto-start registry value
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "RustSearch"

  ; 4. Remove %APPDATA%\RustSearch when user elects to delete app data (never on upgrade)
  ${If} $DeleteAppDataCheckboxState == 1
    RMDir /r "$APPDATA\RustSearch"
  ${EndIf}
!macroend
