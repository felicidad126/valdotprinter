; A tiny installer around hooks.nsh, so CI can check what the hooks do to a real registry.
Unicode true
!include "hooks.nsh"
Name "ValPrinter hooks test"
OutFile "test-hooks.exe"
InstallDir "$LOCALAPPDATA\ValPrinter hooks test"
RequestExecutionLevel user

Section
  SetShellVarContext current
  SetOutPath $INSTDIR
  WriteUninstaller "$INSTDIR\uninstall.exe"
  !insertmacro NSIS_HOOK_POSTINSTALL
SectionEnd

Section "Uninstall"
  SetShellVarContext current
  !insertmacro NSIS_HOOK_POSTUNINSTALL
SectionEnd
