; Instalátor pro jednoho uživatele, bez práv správce. Sestaví ho tools/package-windows.sh.
Unicode true
RequestExecutionLevel user
SetCompressor /SOLID lzma
ManifestDPIAware true

!include MUI2.nsh
!include WinVer.nsh
!include LogicLib.nsh
!include FileFunc.nsh

!define UNINSTALL "Software\Microsoft\Windows\CurrentVersion\Uninstall\Dropcord"
!define WEBVIEW "Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"

Name "Dropcord"
OutFile "${OUTPUT}"
; Nastavení a klíče jsou v %LOCALAPPDATA%\dropcord. Program musí být jinde, aby je
; odinstalace nesmazala.
InstallDir "$LOCALAPPDATA\Programs\Dropcord"
BrandingText "Dropcord ${VERSION}"
VIProductVersion "${VERSION}.0"
VIAddVersionKey ProductName "Dropcord"
VIAddVersionKey FileDescription "Dropcord installer"
VIAddVersionKey FileVersion "${VERSION}"
VIAddVersionKey LegalCopyright "MIT License"

!define MUI_ICON "${ICON}"
!define MUI_UNICON "${ICON}"
!define MUI_FINISHPAGE_TITLE "Dropcord is installed"
!define MUI_FINISHPAGE_TEXT "You will find it in the Start menu. While it runs, its icon is next to the clock."
!define MUI_FINISHPAGE_RUN "$INSTDIR\dropcord-desktop.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Open Dropcord"
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

; Aktualizaci spouští sama aplikace: `/S /UPDATE`. Po ní se má zase otevřít, i když se nepovedla.
Var IsUpdate
; Když aktualizaci spustila aplikace sama, přidá `/HIDDEN` a otevře se zase bez okna.
Var Arguments

; Počká, až půjde soubor přepsat. Windows ho po ukončení programu ještě chvíli drží.
!macro WaitFor FILE HINT
  ${If} ${FileExists} "$INSTDIR\${FILE}"
    StrCpy $0 0
    ${Do}
      ClearErrors
      FileOpen $1 "$INSTDIR\${FILE}" a
      ${IfNot} ${Errors}
        FileClose $1
        ${Break}
      ${EndIf}
      Sleep 250
      IntOp $0 $0 + 1
    ${LoopUntil} $0 > 60
    ${If} $0 > 60
      MessageBox MB_OK|MB_ICONEXCLAMATION "${HINT}" /SD IDOK
      ${If} $IsUpdate == 1
        Exec '"$INSTDIR\dropcord-desktop.exe" $Arguments'
      ${EndIf}
      SetErrorLevel 2
      Abort "${HINT}"
    ${EndIf}
  ${EndIf}
!macroend

; Běžící program se nejdřív sám ukončí, aby se stihl rozloučit s druhou stranou.
!macro CloseApp
  ${If} ${FileExists} "$INSTDIR\dropcord-desktop.exe"
    DetailPrint "Closing Dropcord"
    ExecWait '"$INSTDIR\dropcord-desktop.exe" --quit'
  ${EndIf}
  !insertmacro WaitFor "dropcord-desktop.exe" "Dropcord is still running. Quit it from its icon next to the clock and try again."
  !insertmacro WaitFor "dropcord.exe" "Dropcord is still running in a command line. Stop it there and try again."
!macroend

Function .onInit
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/UPDATE" $1
  ${IfNot} ${Errors}
    StrCpy $IsUpdate 1
  ${EndIf}
  ClearErrors
  ${GetOptions} $0 "/HIDDEN" $1
  ${IfNot} ${Errors}
    StrCpy $Arguments "--hidden"
  ${EndIf}
  ${IfNot} ${AtLeastWin10}
    MessageBox MB_OK|MB_ICONSTOP "Dropcord needs Windows 10 or newer." /SD IDOK
    Abort
  ${EndIf}
FunctionEnd

Section
  !insertmacro CloseApp
  SetOutPath "$INSTDIR"
  File "${FILES}/dropcord-desktop.exe"
  File "${FILES}/dropcord.exe"
  File "${FILES}/WebView2Loader.dll"
  File "${FILES}/LICENSE.txt"
  File "${FILES}/THIRD-PARTY-LICENSES.txt"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  CreateShortcut "$SMPROGRAMS\Dropcord.lnk" "$INSTDIR\dropcord-desktop.exe"

  WriteRegStr HKCU "${UNINSTALL}" DisplayName "Dropcord"
  WriteRegStr HKCU "${UNINSTALL}" DisplayVersion "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL}" Publisher "localinference.eu"
  WriteRegStr HKCU "${UNINSTALL}" URLInfoAbout "https://dropcord.localinference.eu"
  WriteRegStr HKCU "${UNINSTALL}" DisplayIcon "$INSTDIR\dropcord-desktop.exe"
  WriteRegStr HKCU "${UNINSTALL}" InstallLocation "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL}" UninstallString '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINSTALL}" QuietUninstallString '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINSTALL}" EstimatedSize ${SIZE_KB}
  WriteRegDWORD HKCU "${UNINSTALL}" NoModify 1
  WriteRegDWORD HKCU "${UNINSTALL}" NoRepair 1

  ; Součást Windows, která kreslí okno. Ve Windows 11 je vždy, ve Windows 10 skoro vždy.
  ReadRegStr $0 HKLM "SOFTWARE\WOW6432Node\${WEBVIEW}" pv
  ${If} $0 == ""
    ReadRegStr $0 HKLM "SOFTWARE\${WEBVIEW}" pv
  ${EndIf}
  ${If} $0 == ""
    ReadRegStr $0 HKCU "Software\${WEBVIEW}" pv
  ${EndIf}
  ${If} $0 == ""
    MessageBox MB_YESNO|MB_ICONINFORMATION "Dropcord also needs Microsoft Edge WebView2, which is missing on this computer. Open the Microsoft page where you can download it?" /SD IDNO IDNO +2
    ExecShell open "https://developer.microsoft.com/microsoft-edge/webview2/"
  ${EndIf}
  ${If} $IsUpdate == 1
    Exec '"$INSTDIR\dropcord-desktop.exe" $Arguments'
  ${EndIf}
SectionEnd

Section Uninstall
  ; Agenti by jinak dál ukazovali na adresu, za kterou už nic není.
  nsExec::Exec '"$INSTDIR\dropcord.exe" unconfigure opencode'
  Pop $0
  nsExec::Exec '"$INSTDIR\dropcord.exe" unconfigure codex'
  Pop $0
  nsExec::Exec '"$INSTDIR\dropcord.exe" unconfigure claude'
  Pop $0
  !insertmacro CloseApp
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Dropcord"
  DeleteRegKey HKCU "${UNINSTALL}"
  ; Název a ikona u oznámení, zapisuje je program.
  DeleteRegKey HKCU "Software\Classes\AppUserModelId\app.dropcord.desktop"
  Delete "$SMPROGRAMS\Dropcord.lnk"
  Delete "$INSTDIR\dropcord-desktop.exe"
  Delete "$INSTDIR\dropcord.exe"
  Delete "$INSTDIR\WebView2Loader.dll"
  Delete "$INSTDIR\LICENSE.txt"
  Delete "$INSTDIR\THIRD-PARTY-LICENSES.txt"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  MessageBox MB_YESNO|MB_DEFBUTTON2|MB_ICONQUESTION "Delete your Dropcord settings too? Devices you invited and models shared with you would need new invite links." /SD IDNO IDNO +2
  RMDir /r "$LOCALAPPDATA\dropcord"
SectionEnd
