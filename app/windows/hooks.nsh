; NSIS hooks for the ValPrinter installer (Tauri `bundle.windows.nsis.installerHooks`).
;
; Scanning uses WIA through the HP scan driver; the app checks for it at runtime and shows
; "Scan belum tersedia" when it is missing. Installing a WinUSB driver for the scan interface
; as a fallback is PRD DV-9 (P2) and will be added here when that milestone starts.

!macro NSIS_HOOK_PREINSTALL
!macroend

!macro NSIS_HOOK_POSTINSTALL
  DetailPrint "ValPrinter: printing goes through the HP print queue (RAW), scanning through WIA."
!macroend

!macro NSIS_HOOK_PREUNINSTALL
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
!macroend
