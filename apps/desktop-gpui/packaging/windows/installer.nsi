Unicode true
!include "x64.nsh"
!include "LogicLib.nsh"
!define APPKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\LocalVaultGPUI"
Name "LocalVault"
OutFile "LocalVaultInstaller.exe"
Icon "icon.ico"
InstallDir "$LOCALAPPDATA\LocalVault"
RequestExecutionLevel user
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "LocalVault"
VIAddVersionKey "FileDescription" "LocalVault"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "Soflution"
Page instfiles
UninstPage uninstConfirm
UninstPage instfiles
!macro CheckClosed filename
  IfFileExists "$INSTDIR\${filename}" 0 +5
  ClearErrors
  FileOpen $0 "$INSTDIR\${filename}" a
  IfErrors locked
  FileClose $0
!macroend
Function .onInit
  StrCpy $INSTDIR "$LOCALAPPDATA\LocalVault"
  IfFileExists "$INSTDIR\installed-by-msi" 0 ready
  MessageBox MB_OK|MB_ICONSTOP "Utilisez le fichier MSI pour mettre à jour LocalVault." /SD IDOK
  Abort
  ready:
  SetRegView 64
  !insertmacro CheckClosed "localvault.exe"
  !insertmacro CheckClosed "vault-native-host.exe"
  !insertmacro CheckClosed "vault-mcp.exe"
  !insertmacro CheckClosed "vault-cli.exe"
  Goto done
  locked:
  MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "Fermez LocalVault et ses outils en cours d’utilisation, puis cliquez sur Réessayer." /SD IDCANCEL IDRETRY ready
  Abort
  done:
FunctionEnd
Section
  SetRegView 64
  SetOutPath "$INSTDIR"
  SetOverwrite on
  File "localvault.exe"
  File "vault-native-host.exe"
  File "vault-mcp.exe"
  File "vault-cli.exe"
  File "icon.ico"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateShortcut "$SMPROGRAMS\LocalVault.lnk" "$INSTDIR\localvault.exe" "" "$INSTDIR\icon.ico"
  WriteRegStr HKCU "${APPKEY}" "DisplayName" "LocalVault"
  WriteRegStr HKCU "${APPKEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${APPKEY}" "Publisher" "Soflution"
  WriteRegStr HKCU "${APPKEY}" "DisplayIcon" "$INSTDIR\icon.ico"
  WriteRegStr HKCU "${APPKEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "Software\Classes\.localvault" "" "LocalVault.Invitation"
  WriteRegStr HKCU "Software\Classes\LocalVault.Invitation\shell\open\command" "" '"$INSTDIR\localvault.exe" "%1"'
  WriteRegStr HKCU "Software\Classes\otpauth" "" "URL:otpauth"
  WriteRegStr HKCU "Software\Classes\otpauth" "URL Protocol" ""
  WriteRegStr HKCU "Software\Classes\otpauth\shell\open\command" "" '"$INSTDIR\localvault.exe" "%1"'
SectionEnd
Section "Uninstall"
  IfFileExists "$INSTDIR\installed-by-msi" 0 nsis
  Abort
  nsis:
  SetRegView 64
  ReadRegStr $0 HKCU "Software\Classes\otpauth\shell\open\command" ""
  StrCmp $0 '"$INSTDIR\localvault.exe" "%1"' 0 invitation
  DeleteRegKey HKCU "Software\Classes\otpauth"
  invitation:
  ReadRegStr $0 HKCU "Software\Classes\.localvault" ""
  StrCmp $0 "LocalVault.Invitation" 0 cleanup
  DeleteRegValue HKCU "Software\Classes\.localvault" ""
  DeleteRegKey /ifempty HKCU "Software\Classes\.localvault"
  cleanup:
  DeleteRegKey HKCU "Software\Classes\LocalVault.Invitation"
  DeleteRegKey HKCU "${APPKEY}"
  Delete "$SMPROGRAMS\LocalVault.lnk"
  Delete "$INSTDIR\localvault.exe"
  Delete "$INSTDIR\vault-native-host.exe"
  Delete "$INSTDIR\vault-mcp.exe"
  Delete "$INSTDIR\vault-cli.exe"
  Delete "$INSTDIR\icon.ico"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
SectionEnd
