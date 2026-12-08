; LanUSB — installer per Windows 10/11 (NSIS 3, Unicode).
;
; Compilazione:  makensis -DVERSION=0.1.0 -DBINDIR=<cartella con lanusb.exe e lanusbw.exe> lanusb.nsi
;
; Uso:
;   LanUSB-Setup-x.y.z-x64.exe                          finestre: ruolo, principale, cartella
;   LanUSB-Setup-x.y.z-x64.exe /S /ROLE=client /SERVER=pc-lab     senza finestre
;   LanUSB-Setup-x.y.z-x64.exe /S /UPDATE               aggiornamento (tiene ruolo e impostazioni)
;
; Disinstallazione: Impostazioni > App (o Pannello di controllo > Programmi e
; funzionalità) > LanUSB > Disinstalla. Il disinstallatore rimette il
; sistema com'era (firewall, eccezioni antivirus, attività pianificate,
; risparmio energetico, registro, programmi e driver installati da LanUSB)
; e cancella dati, impostazioni, icone e registri di tutti gli utenti.

Unicode true
ManifestDPIAware true
SetCompressor /SOLID lzma
RequestExecutionLevel admin

!ifndef VERSION
  !define VERSION "0.1.0"
!endif
!ifndef BINDIR
  !define BINDIR "..\..\target\x86_64-pc-windows-msvc\release"
!endif
!ifndef OUTDIR
  !define OUTDIR "."
!endif

!define APP "LanUSB"
!define PUBLISHER "LanUSB"
!define UNINST_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\LanUSB"
!define UNINSTALLER "Disinstalla LanUSB.exe"

Name "${APP}"
OutFile "${OUTDIR}\LanUSB-Setup-${VERSION}-x64.exe"
InstallDir "$PROGRAMFILES64\LanUSB"
InstallDirRegKey HKLM "${UNINST_KEY}" "InstallLocation"
BrandingText "${APP} ${VERSION}"
VIProductVersion "${VERSION}.0"
VIAddVersionKey /LANG=1040 "ProductName" "${APP}"
VIAddVersionKey /LANG=1040 "FileDescription" "Installazione di ${APP}"
VIAddVersionKey /LANG=1040 "FileVersion" "${VERSION}"
VIAddVersionKey /LANG=1040 "ProductVersion" "${VERSION}"
VIAddVersionKey /LANG=1040 "CompanyName" "${PUBLISHER}"
VIAddVersionKey /LANG=1040 "LegalCopyright" "${PUBLISHER}"

!include "MUI2.nsh"
!include "nsDialogs.nsh"
!include "LogicLib.nsh"
!include "FileFunc.nsh"
!include "WinVer.nsh"
!include "x64.nsh"

!define MUI_ICON "..\..\assets\icon\lanusb.ico"
!define MUI_UNICON "..\..\assets\icon\lanusb.ico"
!define MUI_ABORTWARNING
!define MUI_WELCOMEPAGE_TITLE "Installazione di ${APP} ${VERSION}"
!define MUI_WELCOMEPAGE_TEXT "LanUSB condivide in rete locale scanner, stampanti, webcam e altri dispositivi USB tra il PC principale e le postazioni.$\r$\n$\r$\nTutte le modifiche al sistema vengono annotate e la disinstallazione le annulla."

Var Role          ; server | client | both
Var Server        ; principale da seguire (postazioni)
Var KeepAwake     ; 1 = niente sospensione sul principale
Var IsUpdate
Var RadioServer
Var RadioClient
Var RadioBoth
Var ServerField
Var AwakeBox

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_LICENSE "license.txt"
Page custom RolePage RolePageLeave
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "Italian"

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_ICONSTOP "LanUSB richiede Windows a 64 bit."
    Abort
  ${EndIf}
  ${IfNot} ${AtLeastWin10}
    MessageBox MB_ICONSTOP "LanUSB richiede Windows 10 o Windows 11."
    Abort
  ${EndIf}
  SetRegView 64
  StrCpy $Role "client"
  StrCpy $Server ""
  StrCpy $KeepAwake "1"
  StrCpy $IsUpdate "0"
  ${GetParameters} $R0
  ClearErrors
  ${GetOptions} $R0 "/ROLE=" $R1
  ${IfNot} ${Errors}
    StrCpy $Role $R1
  ${EndIf}
  ClearErrors
  ${GetOptions} $R0 "/SERVER=" $R1
  ${IfNot} ${Errors}
    StrCpy $Server $R1
  ${EndIf}
  ClearErrors
  ${GetOptions} $R0 "/UPDATE" $R1
  ${IfNot} ${Errors}
    StrCpy $IsUpdate "1"
  ${EndIf}
  ; Già installato: si aggiorna mantenendo cartella, ruolo e impostazioni.
  ReadRegStr $R2 HKLM "${UNINST_KEY}" "InstallLocation"
  ${If} $R2 != ""
    StrCpy $INSTDIR $R2
    StrCpy $IsUpdate "1"
  ${EndIf}
FunctionEnd

Function RolePage
  ${If} $IsUpdate == "1"
    Abort ; aggiornamento: niente domande
  ${EndIf}
  !insertmacro MUI_HEADER_TEXT "Ruolo di questo PC" "Che cosa fa questo PC con LanUSB?"
  nsDialogs::Create 1018
  Pop $0
  ${NSD_CreateRadioButton} 0 0 100% 12u "Postazione: usa i dispositivi collegati al PC principale"
  Pop $RadioClient
  ${NSD_CreateRadioButton} 0 16u 100% 12u "PC principale: i dispositivi sono collegati a questo PC"
  Pop $RadioServer
  ${NSD_CreateRadioButton} 0 32u 100% 12u "Entrambi"
  Pop $RadioBoth
  ${NSD_CreateLabel} 0 56u 100% 10u "PC principale (vuoto = cercato in automatico nella rete; es. PC-LAB):"
  Pop $0
  ${NSD_CreateText} 0 68u 60% 12u $Server
  Pop $ServerField
  ${NSD_CreateCheckBox} 0 92u 100% 12u "PC principale: non andare in sospensione quando è collegato alla corrente"
  Pop $AwakeBox
  ${NSD_Check} $AwakeBox
  ${If} $Role == "server"
    ${NSD_Check} $RadioServer
  ${ElseIf} $Role == "both"
    ${NSD_Check} $RadioBoth
  ${Else}
    ${NSD_Check} $RadioClient
  ${EndIf}
  nsDialogs::Show
FunctionEnd

Function RolePageLeave
  ${NSD_GetState} $RadioServer $0
  ${NSD_GetState} $RadioBoth $1
  ${If} $0 == ${BST_CHECKED}
    StrCpy $Role "server"
  ${ElseIf} $1 == ${BST_CHECKED}
    StrCpy $Role "both"
  ${Else}
    StrCpy $Role "client"
  ${EndIf}
  ${NSD_GetText} $ServerField $Server
  ${NSD_GetState} $AwakeBox $2
  ${If} $2 == ${BST_CHECKED}
    StrCpy $KeepAwake "1"
  ${Else}
    StrCpy $KeepAwake "0"
  ${EndIf}
  ${If} $Role == "client"
  ${AndIf} $Server == ""
    MessageBox MB_ICONEXCLAMATION "Scrivi il nome del PC principale (lo trovi in Impostazioni > Sistema > Informazioni sul PC principale)."
    Abort
  ${EndIf}
FunctionEnd

; Ferma LanUSB prima di sostituire i file.
!macro StopLanUSB
  nsExec::Exec 'powershell.exe -NoProfile -NonInteractive -Command "Get-ScheduledTask -TaskPath ''\LanUSB\'' -ErrorAction SilentlyContinue | Stop-ScheduledTask"'
  Pop $0
  nsExec::Exec 'taskkill.exe /F /IM lanusbw.exe /T'
  Pop $0
  nsExec::Exec 'taskkill.exe /F /IM lanusb.exe /T'
  Pop $0
  Sleep 800
!macroend

Section "LanUSB" SecMain
  SetShellVarContext all
  SetRegView 64
  !insertmacro StopLanUSB

  SetOutPath "$INSTDIR"
  File "${BINDIR}\lanusb.exe"
  File "${BINDIR}\lanusbw.exe"
  File "/oname=lanusb.ico" "..\..\assets\icon\lanusb.ico"
  File "license.txt"
  File "/oname=LICENZE-TERZE-PARTI.txt" "third-party.txt"
  WriteUninstaller "$INSTDIR\${UNINSTALLER}"

  ; Finestra di LanUSB (interfaccia grafica) nel menu Start e sul desktop.
  CreateShortCut "$SMPROGRAMS\LanUSB.lnk" "$INSTDIR\lanusbw.exe" "gui" "$INSTDIR\lanusb.ico" 0
  CreateShortCut "$DESKTOP\LanUSB.lnk" "$INSTDIR\lanusbw.exe" "gui" "$INSTDIR\lanusb.ico" 0

  ; Voce in "App installate" / "Programmi e funzionalità".
  WriteRegStr HKLM "${UNINST_KEY}" "DisplayName" "${APP}"
  WriteRegStr HKLM "${UNINST_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKLM "${UNINST_KEY}" "Publisher" "${PUBLISHER}"
  WriteRegStr HKLM "${UNINST_KEY}" "DisplayIcon" "$INSTDIR\lanusb.ico"
  WriteRegStr HKLM "${UNINST_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKLM "${UNINST_KEY}" "UninstallString" '"$INSTDIR\${UNINSTALLER}"'
  WriteRegStr HKLM "${UNINST_KEY}" "QuietUninstallString" '"$INSTDIR\${UNINSTALLER}" /S'
  WriteRegStr HKLM "${UNINST_KEY}" "URLInfoAbout" "https://github.com/TheTartalex/USB_SHARE_ON_LAN"
  WriteRegDWORD HKLM "${UNINST_KEY}" "NoModify" 1
  WriteRegDWORD HKLM "${UNINST_KEY}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  IntFmt $0 "0x%08X" $0
  WriteRegDWORD HKLM "${UNINST_KEY}" "EstimatedSize" "$0"

  ; Copia di questo installer per le postazioni (si allineano alla versione del principale).
  CreateDirectory "$APPDATA\LanUSB\updates\${VERSION}"
  CopyFiles /SILENT "$EXEPATH" "$APPDATA\LanUSB\updates\${VERSION}\LanUSB-Setup-${VERSION}-x64.exe"

  ${If} $IsUpdate == "1"
    DetailPrint "Aggiornamento: ruolo e impostazioni restano quelli di prima."
    nsExec::Exec 'powershell.exe -NoProfile -NonInteractive -Command "Start-ScheduledTask -TaskPath ''\LanUSB\'' -TaskName ''Servizio''"'
    Pop $0
  ${Else}
    StrCpy $1 ""
    ${If} $Server != ""
      StrCpy $1 '--server "$Server"'
    ${EndIf}
    StrCpy $2 ""
    ${If} $KeepAwake == "1"
      StrCpy $2 "--keep-awake"
    ${EndIf}
    DetailPrint "Configurazione del sistema (ogni modifica viene annotata)…"
    nsExec::ExecToLog '"$INSTDIR\lanusb.exe" system setup --role $Role $1 $2 --install-dir "$INSTDIR"'
    Pop $0
    ${If} $0 != "0"
      DetailPrint "Attenzione: configurazione completata con avvisi (codice $0)."
    ${EndIf}
  ${EndIf}
SectionEnd

Function un.onInit
  SetRegView 64
FunctionEnd

Section "Uninstall"
  SetShellVarContext all
  SetRegView 64
  !insertmacro StopLanUSB

  ; Rimette il sistema com'era e cancella dati e icone di tutti gli utenti.
  DetailPrint "Ripristino del sistema allo stato precedente…"
  nsExec::ExecToLog '"$INSTDIR\lanusb.exe" system revert --purge'
  Pop $0

  Delete "$SMPROGRAMS\LanUSB.lnk"
  Delete "$DESKTOP\LanUSB.lnk"
  Delete "$INSTDIR\lanusb.exe"
  Delete "$INSTDIR\lanusbw.exe"
  Delete "$INSTDIR\lanusb.ico"
  Delete "$INSTDIR\license.txt"
  Delete "$INSTDIR\LICENZE-TERZE-PARTI.txt"
  Delete "$INSTDIR\${UNINSTALLER}"
  RMDir "$INSTDIR"
  ; Dati di sistema (nel caso il programma non sia riuscito a cancellarli).
  RMDir /r "$APPDATA\LanUSB"

  DeleteRegKey HKLM "${UNINST_KEY}"
  DeleteRegKey HKLM "Software\LanUSB"
SectionEnd
