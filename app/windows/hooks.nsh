; NSIS hooks for the ValPrinter installer (Tauri `bundle.windows.nsis.installerHooks`).
;
; They list ValPrinter under "Open with" for PDFs and images. Tauri's own file associations
; would make it the default program for them, which a printer app should not be.

!define VALPRINTER_FILE "ValPrinter.File"

!macro VALPRINTER_OPEN_WITH EXTENSION
  WriteRegStr SHCTX "Software\Classes\${EXTENSION}\OpenWithProgids" "${VALPRINTER_FILE}" ""
!macroend

!macro VALPRINTER_FORGET EXTENSION
  DeleteRegValue SHCTX "Software\Classes\${EXTENSION}\OpenWithProgids" "${VALPRINTER_FILE}"
!macroend

; Tells Explorer that programs for files have changed (SHCNE_ASSOCCHANGED).
!macro VALPRINTER_REFRESH
  System::Call "shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)"
!macroend

!macro NSIS_HOOK_PREINSTALL
!macroend

!macro NSIS_HOOK_POSTINSTALL
  WriteRegStr SHCTX "Software\Classes\${VALPRINTER_FILE}" "" "ValPrinter"
  WriteRegStr SHCTX "Software\Classes\${VALPRINTER_FILE}\shell\open" "FriendlyAppName" "ValPrinter"
  WriteRegStr SHCTX "Software\Classes\${VALPRINTER_FILE}\shell\open\command" "" '"$INSTDIR\ValPrinter.exe" "%1"'
  !insertmacro VALPRINTER_OPEN_WITH ".pdf"
  !insertmacro VALPRINTER_OPEN_WITH ".jpg"
  !insertmacro VALPRINTER_OPEN_WITH ".jpeg"
  !insertmacro VALPRINTER_OPEN_WITH ".png"
  !insertmacro VALPRINTER_REFRESH
!macroend

!macro NSIS_HOOK_PREUNINSTALL
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  !insertmacro VALPRINTER_FORGET ".pdf"
  !insertmacro VALPRINTER_FORGET ".jpg"
  !insertmacro VALPRINTER_FORGET ".jpeg"
  !insertmacro VALPRINTER_FORGET ".png"
  DeleteRegKey SHCTX "Software\Classes\${VALPRINTER_FILE}"
  !insertmacro VALPRINTER_REFRESH
!macroend
