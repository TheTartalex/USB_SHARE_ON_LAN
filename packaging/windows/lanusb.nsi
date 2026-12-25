; LanUSB — installer per Windows 10/11 (NSIS 3, Unicode).
;
; Compilazione:  makensis -DVERSION=0.1.0 -DBINDIR=<cartella con lanusb.exe e lanusbw.exe> lanusb.nsi
;
; Uso:
;   (arm64 al posto di x64 per Windows su ARM: makensis /DARCH=arm64)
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
; Attività temporanea con cui l'aggiornamento automatico gira staccato dal servizio.
!define UPDATE_TASK "LanUSB-Aggiornamento"
!ifndef OUTDIR
  !define OUTDIR "."
!endif
; Architettura dei programmi e dei driver inclusi: x64 o arm64.
!ifndef ARCH
  !define ARCH "x64"
!endif
; Tipo di processore scritto nei programmi (intestazione PE) e nome usato
; da Windows per i pacchetti MSIX.
!if "${ARCH}" == "arm64"
  !define PE_MACHINE 43620 ; 0xAA64
  !define APPX_ARCH "Arm64"
!else
  !define PE_MACHINE 34404 ; 0x8664
  !define APPX_ARCH "X64"
!endif

!define APP "LanUSB"
!define PUBLISHER "LanUSB"
!define UNINST_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\LanUSB"
!define UNINSTALLER "Disinstalla LanUSB.exe"

Name "${APP}"
OutFile "${OUTDIR}\LanUSB-Setup-${VERSION}-${ARCH}.exe"
InstallDir "$PROGRAMFILES64\LanUSB"
InstallDirRegKey HKLM "${UNINST_KEY}" "InstallLocation"
BrandingText "${APP} ${VERSION}"
VIProductVersion "${VERSION}.0"
VIAddVersionKey /LANG=1040 "ProductName" "${APP}"
VIAddVersionKey /LANG=1040 "FileDescription" "Installazione di ${APP}"
VIAddVersionKey /LANG=1040 "FileVersion" "${VERSION}"
VIAddVersionKey /LANG=1040 "ProductVersion" "${VERSION}"
VIAddVersionKey /LANG=1040 "CompanyName" "${PUBLISHER}"
VIAddVersionKey /LANG=1033 "ProductName" "${APP}"
VIAddVersionKey /LANG=1033 "FileDescription" "${APP} setup"
VIAddVersionKey /LANG=1033 "FileVersion" "${VERSION}"
VIAddVersionKey /LANG=1033 "ProductVersion" "${VERSION}"
VIAddVersionKey /LANG=1033 "CompanyName" "${PUBLISHER}"
VIAddVersionKey /LANG=1033 "LegalCopyright" "${PUBLISHER}"
VIAddVersionKey /LANG=1040 "LegalCopyright" "${PUBLISHER}"

!include "MUI2.nsh"
!include "nsDialogs.nsh"
!include "LogicLib.nsh"
!include "FileFunc.nsh"
!include "WinVer.nsh"
!include "x64.nsh"
!include "StrFunc.nsh"
${StrStr}

!define MUI_ICON "..\..\assets\icon\lanusb.ico"
!define MUI_UNICON "..\..\assets\icon\lanusb.ico"
!define MUI_ABORTWARNING
; Grafica (packaging/grafica): colonna della prima e dell'ultima pagina,
; testata delle altre. Disegnate al doppio, così restano nitide a 150-200%.
!define MUI_WELCOMEFINISHPAGE_BITMAP "img\lato.bmp"
!define MUI_UNWELCOMEFINISHPAGE_BITMAP "img\lato.bmp"
!define MUI_HEADERIMAGE
!define MUI_HEADERIMAGE_RIGHT
!define MUI_HEADERIMAGE_BITMAP "img\testata.bmp"
!define MUI_HEADERIMAGE_UNBITMAP "img\testata.bmp"
!define MUI_WELCOMEPAGE_TITLE "$(WelcomeTitle)"
!define MUI_WELCOMEPAGE_TEXT "$(WelcomeText)"

Var Role          ; server | client | both
Var Server        ; principale da seguire (postazioni)
Var KeepAwake     ; 1 = niente sospensione sul principale
Var IsUpdate
Var RadioServer
Var RadioClient
Var RadioBoth
Var AwakeBox
Var RoleFont
Var Card1
Var Card2
Var Card3
Var Pic1
Var Pic2
Var Pic3
Var ScFlags       ; scelte salvate (righe chiave=0/1 da «lanusb shortcuts --show-flags»)
Var ScAppMenu
Var ScAppDesk
Var ScPrint
Var ScAppsMenu
Var ScAppsDesk

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_LICENSE "license.txt"
Page custom RolePage RolePageLeave
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
Page custom ShortcutsPage ShortcutsPageLeave
!define MUI_PAGE_CUSTOMFUNCTION_PRE FinishPicture
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

; Lingua: quella di Windows se c'è, altrimenti inglese (la prima).
!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "Italian"
!include "lingue.nsh"

LangString WelcomeTitle ${LANG_ENGLISH} "${APP} ${VERSION} setup"
LangString WelcomeTitle ${LANG_ITALIAN} "Installazione di ${APP} ${VERSION}"
LangString WelcomeText ${LANG_ENGLISH} "LanUSB shares scanners, printers, webcams and other USB devices over the local network between the server and the clients.$\r$\n$\r$\nEvery change to the system is recorded and uninstalling undoes it."
LangString WelcomeText ${LANG_ITALIAN} "LanUSB condivide in rete locale scanner, stampanti, webcam e altri dispositivi USB tra il server e i client.$\r$\n$\r$\nTutte le modifiche al sistema vengono annotate e la disinstallazione le annulla."
LangString Need64 ${LANG_ENGLISH} "LanUSB needs 64-bit Windows."
LangString Need64 ${LANG_ITALIAN} "LanUSB richiede Windows a 64 bit."
LangString NeedArm ${LANG_ENGLISH} "This PC runs Windows on ARM: use LanUSB-Setup-${VERSION}-arm64.exe (the drivers of this installer are for x64 PCs)."
LangString NeedArm ${LANG_ITALIAN} "Questo PC ha Windows su ARM: usa LanUSB-Setup-${VERSION}-arm64.exe (i driver di questo installer sono per PC x64)."
LangString NeedX64 ${LANG_ENGLISH} "This installer is for Windows on ARM: on this PC use LanUSB-Setup-${VERSION}-x64.exe."
LangString NeedX64 ${LANG_ITALIAN} "Questo installer è per Windows su ARM: su questo PC usa LanUSB-Setup-${VERSION}-x64.exe."
LangString AppDescription ${LANG_ENGLISH} "USB devices shared over the network"
LangString AppDescription ${LANG_ITALIAN} "Dispositivi USB condivisi in rete"
LangString WrongArch ${LANG_ENGLISH} "Removed (program for another processor):"
LangString WrongArch ${LANG_ITALIAN} "Tolto (programma per un altro processore):"
LangString NeedWin10 ${LANG_ENGLISH} "LanUSB needs Windows 10 or Windows 11."
LangString NeedWin10 ${LANG_ITALIAN} "LanUSB richiede Windows 10 o Windows 11."
LangString RoleTitle ${LANG_ENGLISH} "How will you use this PC?"
LangString RoleTitle ${LANG_ITALIAN} "Come userai questo PC?"
LangString RoleSub ${LANG_ENGLISH} "You can change it later by running the installer again."
LangString RoleSub ${LANG_ITALIAN} "Puoi cambiarlo dopo, rilanciando l'installer."
LangString RoleClient ${LANG_ENGLISH} "Client"
LangString RoleClient ${LANG_ITALIAN} "Client"
LangString RoleServer ${LANG_ENGLISH} "Server"
LangString RoleServer ${LANG_ITALIAN} "Server"
LangString RoleBoth ${LANG_ENGLISH} "Both"
LangString RoleBoth ${LANG_ITALIAN} "Entrambi"
LangString RoleClientD ${LANG_ENGLISH} "Uses the devices plugged into the server."
LangString RoleClientD ${LANG_ITALIAN} "Usa i dispositivi collegati al server."
LangString RoleServerD ${LANG_ENGLISH} "The USB devices are plugged into this PC."
LangString RoleServerD ${LANG_ITALIAN} "I dispositivi USB sono collegati a questo PC."
LangString RoleBothD ${LANG_ENGLISH} "Shares its own devices and uses those of others."
LangString RoleBothD ${LANG_ITALIAN} "Condivide i suoi dispositivi e usa quelli degli altri."
LangString AwakeLabel ${LANG_ENGLISH} "Server: do not go to sleep while on mains power"
LangString AwakeLabel ${LANG_ITALIAN} "Server: non andare in sospensione quando è collegato alla corrente"
LangString UpdateKeeps ${LANG_ENGLISH} "Update: role and settings stay as they were."
LangString UpdateKeeps ${LANG_ITALIAN} "Aggiornamento: ruolo e impostazioni restano quelli di prima."
LangString Configuring ${LANG_ENGLISH} "Configuring the system (every change is recorded)…"
LangString Configuring ${LANG_ITALIAN} "Configurazione del sistema (ogni modifica viene annotata)…"
LangString ConfigWarn ${LANG_ENGLISH} "Warning: configuration finished with warnings (code $0)."
LangString ConfigWarn ${LANG_ITALIAN} "Attenzione: configurazione completata con avvisi (codice $0)."
LangString Restoring ${LANG_ENGLISH} "Restoring the system to its previous state…"
LangString Restoring ${LANG_ITALIAN} "Ripristino del sistema allo stato precedente…"

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_ICONSTOP "$(Need64)"
    Abort
  ${EndIf}
  ; I driver (USB/IP, schermo virtuale) devono essere dell'architettura del PC.
  !if "${ARCH}" == "arm64"
    ${IfNot} ${IsNativeARM64}
      MessageBox MB_ICONSTOP "$(NeedX64)" /SD IDOK
      Abort
    ${EndIf}
  !else
    ${If} ${IsNativeARM64}
      MessageBox MB_ICONSTOP "$(NeedArm)" /SD IDOK
      Abort
    ${EndIf}
  !endif
  ${IfNot} ${AtLeastWin10}
    MessageBox MB_ICONSTOP "$(NeedWin10)"
    Abort
  ${EndIf}
  SetRegView 64
  ; I messaggi di lanusb.exe nella finestra: nsExec li legge con la tabella
  ; codici di Windows, non in UTF-8 («giÃ  a posto»): così arrivano giusti.
  System::Call 'kernel32::SetEnvironmentVariable(t "LANUSB_LOG_ANSI", t "1")'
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
    ; Aggiornamento automatico: l'installer è stato avviato dal servizio di
    ; LanUSB, che sta per essere fermato (con tutti i suoi processi figli,
    ; installer compreso). Ci si rilancia come attività pianificata a sé,
    ; che non dipende da LanUSB, e questa copia esce subito.
    ClearErrors
    ${GetOptions} $R0 "/DETACHED" $R1
    ${If} ${Errors}
      nsExec::Exec `schtasks.exe /Create /TN "${UPDATE_TASK}" /TR "\"$EXEPATH\" /S /UPDATE /DETACHED" /SC ONCE /ST 00:00 /RU SYSTEM /RL HIGHEST /F`
      Pop $0
      ${If} $0 == "0"
        nsExec::Exec `schtasks.exe /Run /TN "${UPDATE_TASK}"`
        Pop $0
        ${If} $0 == "0"
          Quit
        ${EndIf}
      ${EndIf}
    ${EndIf}
  ${EndIf}
  ; Già installato: si aggiorna mantenendo cartella, ruolo e impostazioni.
  ReadRegStr $R2 HKLM "${UNINST_KEY}" "InstallLocation"
  ${If} $R2 != ""
    StrCpy $INSTDIR $R2
    StrCpy $IsUpdate "1"
  ${EndIf}
FunctionEnd

LangString ScTitle ${LANG_ENGLISH} "Shortcuts"
LangString ScTitle ${LANG_ITALIAN} "Scorciatoie"
LangString ScSub ${LANG_ENGLISH} "Which shortcuts do you want on this PC? You can change them later in Settings."
LangString ScSub ${LANG_ITALIAN} "Quali scorciatoie vuoi su questo PC? Puoi cambiarle dopo in Impostazioni."
LangString ScAppMenuL ${LANG_ENGLISH} "LanUSB in the Start menu"
LangString ScAppMenuL ${LANG_ITALIAN} "LanUSB nel menu Start"
LangString ScAppDeskL ${LANG_ENGLISH} "LanUSB on the desktop"
LangString ScAppDeskL ${LANG_ITALIAN} "LanUSB sul desktop"
LangString ScPrintL ${LANG_ENGLISH} "“Print with LanUSB” in the right-click menu of images"
LangString ScPrintL ${LANG_ITALIAN} "«Stampa con LanUSB» nel menu del tasto destro delle immagini"
LangString ScAppsMenuL ${LANG_ENGLISH} "Remote programs of the server in the Start menu"
LangString ScAppsMenuL ${LANG_ITALIAN} "Programmi remoti del server nel menu Start"
LangString ScAppsDeskL ${LANG_ENGLISH} "Remote programs of the server on the desktop"
LangString ScAppsDeskL ${LANG_ITALIAN} "Programmi remoti del server sul desktop"
LangString ScSaved ${LANG_ENGLISH} "Your choices are saved and proposed again at the next update."
LangString ScSaved ${LANG_ITALIAN} "Le scelte vengono salvate e riproposte al prossimo aggiornamento."

; Scheda di un ruolo: disegno, pulsante di scelta e una riga di spiegazione.
!macro RoleCard X IMG CARD PIC RADIO NAME TEXT PICK
  File "/oname=$PLUGINSDIR\${IMG}" "img\${IMG}"
  ${NSD_CreateBitmap} ${X}% 0 32% 66u ""
  Pop ${CARD}
  ${NSD_SetStretchedBitmap} ${CARD} "$PLUGINSDIR\${IMG}" ${PIC}
  ${NSD_OnClick} ${CARD} ${PICK}
  ${NSD_CreateRadioButton} ${X}% 70u 32% 12u "${NAME}"
  Pop ${RADIO}
  SendMessage ${RADIO} ${WM_SETFONT} $RoleFont 1
  ${NSD_OnClick} ${RADIO} AwakeOnlyServer
  ${NSD_CreateLabel} ${X}% 84u 31% 34u "${TEXT}"
  Pop $0
!macroend

; La sospensione riguarda solo chi ha i dispositivi collegati.
Function AwakeOnlyServer
  ${NSD_GetState} $RadioClient $1
  ${If} $1 == ${BST_CHECKED}
    EnableWindow $AwakeBox 0
  ${Else}
    EnableWindow $AwakeBox 1
  ${EndIf}
FunctionEnd

!macro Pick NAME ON
Function ${NAME}
  Pop $0
  ${NSD_Uncheck} $RadioClient
  ${NSD_Uncheck} $RadioServer
  ${NSD_Uncheck} $RadioBoth
  ${NSD_Check} ${ON}
  Call AwakeOnlyServer
FunctionEnd
!macroend
!insertmacro Pick PickClient $RadioClient
!insertmacro Pick PickServer $RadioServer
!insertmacro Pick PickBoth $RadioBoth

; Ultima pagina: la stessa colonna, con il segno di spunta.
Function FinishPicture
  File "/oname=$PLUGINSDIR\modern-wizard.bmp" "img\fine.bmp"
FunctionEnd

Function RolePage
  ${If} $IsUpdate == "1"
    Abort ; aggiornamento: niente domande
  ${EndIf}
  !insertmacro MUI_HEADER_TEXT "$(RoleTitle)" "$(RoleSub)"
  CreateFont $RoleFont "$(^Font)" "$(^FontSize)" "700"
  nsDialogs::Create 1018
  Pop $0
  ; Tre schede: si può premere anche il disegno.
  !insertmacro RoleCard 0 client.bmp $Card1 $Pic1 $RadioClient "$(RoleClient)" "$(RoleClientD)" PickClient
  !insertmacro RoleCard 34 server.bmp $Card2 $Pic2 $RadioServer "$(RoleServer)" "$(RoleServerD)" PickServer
  !insertmacro RoleCard 68 entrambi.bmp $Card3 $Pic3 $RadioBoth "$(RoleBoth)" "$(RoleBothD)" PickBoth
  ; Il server si sceglie dopo, nella pagina di ricerca della finestra di
  ; LanUSB (o con /SERVER= nelle installazioni senza finestre).
  ${NSD_CreateCheckBox} 0 124u 100% 12u "$(AwakeLabel)"
  Pop $AwakeBox
  ${NSD_Check} $AwakeBox
  ${If} $Role == "server"
    ${NSD_Check} $RadioServer
  ${ElseIf} $Role == "both"
    ${NSD_Check} $RadioBoth
  ${Else}
    ${NSD_Check} $RadioClient
  ${EndIf}
  Call AwakeOnlyServer
  nsDialogs::Show
  ${NSD_FreeBitmap} $Pic1
  ${NSD_FreeBitmap} $Pic2
  ${NSD_FreeBitmap} $Pic3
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
  ${NSD_GetState} $AwakeBox $2
  ${If} $2 == ${BST_CHECKED}
    StrCpy $KeepAwake "1"
  ${Else}
    StrCpy $KeepAwake "0"
  ${EndIf}
FunctionEnd

; Ultimo passo: scorciatoie di questo utente. Le scelte stanno nel file delle
; preferenze dell'utente (lo stesso di Impostazioni → Scorciatoie): qui si
; leggono per riproporle a ogni aggiornamento e si riscrivono all'uscita.
!macro ScCheck BOX KEY
  ${StrStr} $R9 $ScFlags "${KEY}=1"
  ${If} $R9 != ""
    ${NSD_Check} ${BOX}
  ${EndIf}
!macroend

!macro ScArg BOX FLAG
  ${NSD_GetState} ${BOX} $R9
  ${If} $R9 == ${BST_CHECKED}
    StrCpy $R8 "$R8 ${FLAG} true"
  ${Else}
    StrCpy $R8 "$R8 ${FLAG} false"
  ${EndIf}
!macroend

; Icona vicino all'orologio, notifiche e domande: l'attività parte solo
; all'accesso, quindi dopo un aggiornamento restavano spente fino al
; giorno dopo. Avviata da qui gira con l'utente collegato, senza permessi
; di amministratore; se c'è già non ne parte un'altra.
!macro StartAgent
  nsExec::Exec `powershell.exe -NoProfile -NonInteractive -Command "Start-ScheduledTask -TaskPath '\LanUSB\' -TaskName 'Agente' -ErrorAction SilentlyContinue"`
  Pop $0
!macroend

Function ShortcutsPage
  IfFileExists "$INSTDIR\lanusb.exe" +2
    Abort
  nsExec::ExecToStack '"$INSTDIR\lanusb.exe" shortcuts --show-flags'
  Pop $0
  Pop $ScFlags
  ${If} $0 != "0"
    StrCpy $ScFlags ""
  ${EndIf}
  ; Ruolo: quello scelto ora o, per un aggiornamento, quello salvato.
  ${StrStr} $R9 $ScFlags "role=server"
  ${If} $IsUpdate == "1"
  ${AndIf} $R9 != ""
    StrCpy $R7 "server"
  ${ElseIf} $IsUpdate != "1"
    StrCpy $R7 $Role
  ${Else}
    StrCpy $R7 ""
  ${EndIf}
  !insertmacro MUI_HEADER_TEXT "$(ScTitle)" "$(ScSub)"
  nsDialogs::Create 1018
  Pop $0
  ${NSD_CreateCheckBox} 0 0 100% 12u "$(ScAppMenuL)"
  Pop $ScAppMenu
  ${NSD_CreateCheckBox} 0 16u 100% 12u "$(ScAppDeskL)"
  Pop $ScAppDesk
  ${NSD_CreateCheckBox} 0 32u 100% 12u "$(ScPrintL)"
  Pop $ScPrint
  ${NSD_CreateCheckBox} 0 48u 100% 12u "$(ScAppsMenuL)"
  Pop $ScAppsMenu
  ${NSD_CreateCheckBox} 0 64u 100% 12u "$(ScAppsDeskL)"
  Pop $ScAppsDesk
  ${NSD_CreateLabel} 0 88u 100% 20u "$(ScSaved)"
  Pop $0
  !insertmacro ScCheck $ScAppMenu "app_menu"
  !insertmacro ScCheck $ScAppDesk "app_desktop"
  !insertmacro ScCheck $ScPrint "print_menu"
  !insertmacro ScCheck $ScAppsMenu "apps_menu"
  !insertmacro ScCheck $ScAppsDesk "apps_desktop"
  ; Solo server: niente stampa da questo PC né programmi remoti.
  ${If} $R7 == "server"
    EnableWindow $ScPrint 0
    EnableWindow $ScAppsMenu 0
    EnableWindow $ScAppsDesk 0
  ${EndIf}
  nsDialogs::Show
FunctionEnd

Function ShortcutsPageLeave
  StrCpy $R8 ""
  !insertmacro ScArg $ScAppMenu "--app-menu"
  !insertmacro ScArg $ScAppDesk "--app-desktop"
  !insertmacro ScArg $ScPrint "--print-menu"
  !insertmacro ScArg $ScAppsMenu "--apps-menu"
  !insertmacro ScArg $ScAppsDesk "--apps-desktop"
  ; --show: salva e applica icona e menu, senza aspettare i server (le
  ; icone dei programmi remoti le mette l'agente).
  nsExec::Exec '"$INSTDIR\lanusb.exe" shortcuts$R8 --show'
  Pop $0
  !insertmacro StartAgent
FunctionEnd

; Ferma LanUSB prima di sostituire i file.
!macro StopLanUSB
  nsExec::Exec `powershell.exe -NoProfile -NonInteractive -Command "Get-ScheduledTask -TaskPath '\LanUSB\' -ErrorAction SilentlyContinue | Stop-ScheduledTask"`
  Pop $0
  ; Prima il servizio (lanusb.exe), che altrimenti rilancia l'agente
  ; (lanusbw.exe), poi di nuovo tutti e due.
  nsExec::Exec 'taskkill.exe /F /IM lanusb.exe /T'
  Pop $0
  nsExec::Exec 'taskkill.exe /F /IM lanusbw.exe /T'
  Pop $0
  Sleep 800
  nsExec::Exec 'taskkill.exe /F /IM lanusb.exe /T'
  Pop $0
  nsExec::Exec 'taskkill.exe /F /IM lanusbw.exe /T'
  Pop $0
  Sleep 700
!macroend


!macro UnPrintVerb EXT
  DeleteRegKey HKLM "Software\Classes\SystemFileAssociations\${EXT}\shell\LanUSB.Print"
!macroend

;; Tipo di processore di un programma (intestazione PE): 34404 x64,
;; 43620 ARM64, 332 x86; "" se il file manca o non è un programma.
Function PeMachine
  Exch $R0
  Push $R1
  Push $R2
  Push $R3
  Push $R4
  StrCpy $R1 ""
  ClearErrors
  FileOpen $R2 "$R0" r
  ${IfNot} ${Errors}
    ; e_lfanew (offset 0x3C): dove comincia l'intestazione "PE\0\0".
    FileSeek $R2 60 SET
    FileReadByte $R2 $R3
    FileReadByte $R2 $R4
    IntOp $R4 $R4 << 8
    IntOp $R3 $R3 + $R4
    FileReadByte $R2 $R4
    IntOp $R4 $R4 << 16
    IntOp $R3 $R3 + $R4
    FileSeek $R2 $R3 SET
    FileReadByte $R2 $R3
    FileReadByte $R2 $R4
    ${If} $R3 == 80 ; P
    ${AndIf} $R4 == 69 ; E
      FileSeek $R2 2 CUR
      FileReadByte $R2 $R3
      FileReadByte $R2 $R4
      IntOp $R4 $R4 << 8
      IntOp $R1 $R3 + $R4
    ${EndIf}
    FileClose $R2
  ${EndIf}
  StrCpy $R0 $R1
  Pop $R4
  Pop $R3
  Pop $R2
  Pop $R1
  Exch $R0
FunctionEnd

;; File che può essere in uso: si sposta da parte (.old) e si cancella
;; appena possibile, così al suo posto si può scrivere quello nuovo.
!macro MoveAside FILE
  Delete "${FILE}.old"
  IfFileExists "${FILE}" 0 +3
    Rename "${FILE}" "${FILE}.old"
    Delete /REBOOTOK "${FILE}.old"
!macroend

;; Programma lasciato da un installer per un altro processore (ARM64 su un
;; PC x64 o viceversa): si toglie, così non resta niente che Windows
;; rifiuta con «Impossibile eseguire questa app nel tuo PC».
!macro DropWrongArch FILE
  Push "${FILE}"
  Call PeMachine
  Pop $0
  ${If} $0 != ""
  ${AndIf} $0 != ${PE_MACHINE}
    DetailPrint "$(WrongArch) ${FILE}"
    !insertmacro MoveAside "${FILE}"
  ${EndIf}
!macroend

!macro RegisterWebcam
  nsExec::Exec '"$WINDIR\Sysnative\regsvr32.exe" /s "$INSTDIR\vcam\UnityCaptureFilter64.dll" "/i:UnityCaptureName=LanUSB Webcam" /i:UnityCaptureDevices=2'
  Pop $0
  nsExec::Exec '"$WINDIR\SysWOW64\regsvr32.exe" /s "$INSTDIR\vcam\UnityCaptureFilter32.dll" "/i:UnityCaptureName=LanUSB Webcam" /i:UnityCaptureDevices=2'
  Pop $0
  WriteRegStr HKLM "Software\LanUSB" "VirtualWebcam" "1"
!macroend

Section "LanUSB" SecMain
  SetShellVarContext all
  SetRegView 64
  !insertmacro StopLanUSB

  ; Residui di un installer per l'altro processore: programmi, driver dello
  ; schermo virtuale e menu di Windows 11 (pacchetto MSIX per architettura).
  !insertmacro DropWrongArch "$INSTDIR\lanusb.exe"
  !insertmacro DropWrongArch "$INSTDIR\lanusbw.exe"
  !insertmacro DropWrongArch "$INSTDIR\lanusb_shell.dll"
  !insertmacro DropWrongArch "$INSTDIR\ffmpeg.exe"
  Push "$INSTDIR\vdd\nefconc.exe"
  Call PeMachine
  Pop $0
  ${If} $0 != ""
  ${AndIf} $0 != ${PE_MACHINE}
    DetailPrint "$(WrongArch) $INSTDIR\vdd"
    RMDir /r "$INSTDIR\vdd"
  ${EndIf}
  nsExec::ExecToLog `powershell.exe -NoProfile -NonInteractive -Command "Get-AppxPackage -AllUsers -Name 'LanUSB.Menu' -ErrorAction SilentlyContinue | Where-Object { $$_.Architecture -ne '${APPX_ARCH}' } | Remove-AppxPackage -AllUsers -ErrorAction SilentlyContinue"`
  Pop $0

  SetOutPath "$INSTDIR"
  !insertmacro MoveAside "$INSTDIR\lanusb.exe"
  !insertmacro MoveAside "$INSTDIR\lanusbw.exe"
  File "${BINDIR}\lanusb.exe"
  File "${BINDIR}\lanusbw.exe"
  ; Copie vecchie ancora aperte: si chiudono, le nuove partono dopo.
  nsExec::Exec 'taskkill.exe /F /IM lanusbw.exe /T'
  Pop $0
  nsExec::Exec 'taskkill.exe /F /IM lanusb.exe /T'
  Pop $0
  File "/oname=lanusb.ico" "..\..\assets\icon\lanusb.ico"
  File "/oname=lanusb.png" "..\..\assets\icon\png\lanusb-256.png"
  File "license.txt"
  File "/oname=LICENZE-TERZE-PARTI.txt" "third-party.txt"
  ; Menu breve di Windows 11 («Stampa con LanUSB»): pacchetto e certificato
  ; creati da build-shell-menu.ps1; li registra «lanusb system setup».
  !if /FileExists "shell\dist\LanUSB-menu.msix"
    ; Esplora file può tenere caricata la DLL: quella vecchia si sposta
    ; (si può anche se è in uso) e si cancella appena possibile.
    Delete "$INSTDIR\lanusb_shell.dll.old"
    Rename "$INSTDIR\lanusb_shell.dll" "$INSTDIR\lanusb_shell.dll.old"
    Delete /REBOOTOK "$INSTDIR\lanusb_shell.dll.old"
    File "${BINDIR}\lanusb_shell.dll"
    SetOutPath "$INSTDIR\shell"
    File "shell\dist\LanUSB-menu.msix"
    File "shell\dist\LanUSB-menu.cer"
    SetOutPath "$INSTDIR"
  !endif
  ; Webcam virtuale "LanUSB Webcam" (filtro DirectShow Unity Capture, MIT).
  ; Qualsiasi programma che usa le webcam (browser, Teams, Zoom…) tiene
  ; caricate le DLL: non si possono sovrascrivere («Errore nell'apertura del
  ; file in scrittura»), ma si possono spostare. Quelle vecchie si
  ; cancellano subito se libere, altrimenti al riavvio.
  SetOutPath "$INSTDIR\vcam"
  !insertmacro MoveAside "$INSTDIR\vcam\UnityCaptureFilter64.dll"
  !insertmacro MoveAside "$INSTDIR\vcam\UnityCaptureFilter32.dll"
  File "vcam\UnityCaptureFilter64.dll"
  File "vcam\UnityCaptureFilter32.dll"
  File "vcam\LICENSE-UnityCapture.txt"
  ; Programmi di terze parti inclusi (installazione senza Internet): li
  ; scarica fetch-deps.ps1 quando si crea la versione. Si installano solo
  ; se mancano e la disinstallazione toglie quelli installati da LanUSB.
  !if /FileExists "deps\usbipd-win.msi"
    SetOutPath "$INSTDIR\deps"
    File "deps\usbipd-win.msi"
    File "deps\usbip-win2.exe"
    File /nonfatal "deps\FONTI.txt"
    File /nonfatal "deps\LICENSE-ffmpeg.txt"
    ; ffmpeg: sul principale cattura e codifica (webcam AutoShare, App
    ; remote); sui client decodifica H.264/H.265/AV1 col chip video per la
    ; webcam virtuale (senza, la webcam arriva in MJPEG: molta più rete).
    SetOutPath "$INSTDIR"
    !insertmacro MoveAside "$INSTDIR\ffmpeg.exe"
    File "deps\ffmpeg.exe"
  !endif
  !if /FileExists "deps\vdd\nefconc.exe"
    SetOutPath "$INSTDIR\vdd"
    File /r "deps\vdd\*.*"
  !endif
  SetOutPath "$INSTDIR"
  WriteUninstaller "$INSTDIR\${UNINSTALLER}"

  ; Dalla 0.3.11 nessuna scorciatoia di default: icona di LanUSB nel menu
  ; Start e sul desktop, «Stampa con LanUSB» e icone dei programmi remoti
  ; si scelgono per ogni client in Impostazioni → Scorciatoie (le crea
  ; l'agente per l'utente). Si tolgono quelle messe dalle versioni prima.
  Delete "$SMPROGRAMS\LanUSB.lnk"
  Delete "$DESKTOP\LanUSB.lnk"
  ; Collegamento nella cartella di LanUSB: apre la finestra (da copiare
  ; dove si vuole; lanusbw.exe senza argomenti fa lo stesso).
  CreateShortCut "$INSTDIR\LanUSB.lnk" "$INSTDIR\lanusbw.exe" "gui" "$INSTDIR\lanusb.ico" 0 SW_SHOWNORMAL "" "$(AppDescription)"

  ; Notifiche: nome e icona "LanUSB" nel Centro notifiche, e indirizzi
  ; lanusb:// per i pulsanti ("Cedi ora", "Mi servono 5 min").
  WriteRegStr HKLM "Software\Classes\AppUserModelId\LanUSB" "DisplayName" "LanUSB"
  WriteRegStr HKLM "Software\Classes\AppUserModelId\LanUSB" "IconUri" "$INSTDIR\lanusb.png"
  WriteRegStr HKLM "Software\Classes\lanusb" "" "URL:LanUSB"
  WriteRegStr HKLM "Software\Classes\lanusb" "URL Protocol" ""
  WriteRegStr HKLM "Software\Classes\lanusb\DefaultIcon" "" "$INSTDIR\lanusb.ico"
  WriteRegStr HKLM "Software\Classes\lanusb\shell\open\command" "" '"$INSTDIR\lanusbw.exe" "%1"'

  ; «Stampa con LanUSB» per tutti gli utenti (versioni prima della 0.3.11):
  ; ora è una scelta di ogni utente (HKCU), quindi quella comune si toglie.
  !insertmacro UnPrintVerb ".jpg"
  !insertmacro UnPrintVerb ".jpeg"
  !insertmacro UnPrintVerb ".png"
  !insertmacro UnPrintVerb ".tif"
  !insertmacro UnPrintVerb ".tiff"
  !insertmacro UnPrintVerb ".bmp"
  !insertmacro UnPrintVerb ".gif"

  ; Le postazioni vedono le webcam del principale come "LanUSB Webcam" in
  ; qualsiasi programma (Zoom, Teams, programmi di acquisizione...).
  ReadRegStr $3 HKLM "Software\LanUSB" "VirtualWebcam"
  ${If} $IsUpdate == "1"
    StrCpy $4 $3
  ${ElseIf} $Role != "server"
    StrCpy $4 "1"
  ${Else}
    StrCpy $4 ""
  ${EndIf}
  ${If} $4 == "1"
    !insertmacro RegisterWebcam
  ${EndIf}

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
  CopyFiles /SILENT "$EXEPATH" "$APPDATA\LanUSB\updates\${VERSION}\LanUSB-Setup-${VERSION}-${ARCH}.exe"

  ${If} $IsUpdate == "1"
    DetailPrint "$(UpdateKeeps)"
    nsExec::Exec `schtasks.exe /Delete /TN "${UPDATE_TASK}" /F`
    Pop $0
    ; Configurazione del sistema con il ruolo salvato: le novità della
    ; versione (firewall, programmi necessari) valgono anche per chi aggiorna.
    nsExec::ExecToLog '"$INSTDIR\lanusb.exe" system setup --install-dir "$INSTDIR"'
    Pop $0
    nsExec::Exec `powershell.exe -NoProfile -NonInteractive -Command "Start-ScheduledTask -TaskPath '\LanUSB\' -TaskName 'Servizio'"`
    Pop $0
    !insertmacro StartAgent
  ${Else}
    StrCpy $1 ""
    ${If} $Server != ""
      StrCpy $1 '--server "$Server"'
    ${EndIf}
    StrCpy $2 ""
    ${If} $KeepAwake == "1"
      StrCpy $2 "--keep-awake"
    ${EndIf}
    DetailPrint "$(Configuring)"
    nsExec::ExecToLog '"$INSTDIR\lanusb.exe" system setup --role $Role $1 $2 --install-dir "$INSTDIR"'
    Pop $0
    ${If} $0 != "0"
      DetailPrint "$(ConfigWarn)"
    ${EndIf}
  ${EndIf}
SectionEnd

Function un.onInit
  ; I messaggi di lanusb.exe nella finestra: nsExec li legge con la tabella
  ; codici di Windows, non in UTF-8 («giÃ  a posto»): così arrivano giusti.
  System::Call 'kernel32::SetEnvironmentVariable(t "LANUSB_LOG_ANSI", t "1")'
  SetRegView 64
FunctionEnd

Section "Uninstall"
  SetShellVarContext all
  SetRegView 64
  !insertmacro StopLanUSB

  ; Rimette il sistema com'era e cancella dati e icone di tutti gli utenti.
  DetailPrint "$(Restoring)"
  nsExec::ExecToLog '"$INSTDIR\lanusb.exe" system revert --purge'
  Pop $0
  nsExec::Exec `schtasks.exe /Delete /TN "${UPDATE_TASK}" /F`
  Pop $0

  ; Webcam virtuale: si toglie dal sistema prima di cancellare i file.
  nsExec::Exec '"$WINDIR\Sysnative\regsvr32.exe" /u /s "$INSTDIR\vcam\UnityCaptureFilter64.dll"'
  Pop $0
  nsExec::Exec '"$WINDIR\SysWOW64\regsvr32.exe" /u /s "$INSTDIR\vcam\UnityCaptureFilter32.dll"'
  Pop $0
  ; Se un programma le tiene ancora caricate spariscono al riavvio.
  Delete /REBOOTOK "$INSTDIR\vcam\UnityCaptureFilter64.dll"
  Delete /REBOOTOK "$INSTDIR\vcam\UnityCaptureFilter32.dll"
  Delete /REBOOTOK "$INSTDIR\vcam\UnityCaptureFilter64.dll.old"
  Delete /REBOOTOK "$INSTDIR\vcam\UnityCaptureFilter32.dll.old"
  RMDir /r /REBOOTOK "$INSTDIR\vcam"

  RMDir /r "$INSTDIR\deps"
  RMDir /r "$INSTDIR\vdd"
  Delete "$INSTDIR\ffmpeg.exe"

  Delete "$SMPROGRAMS\LanUSB.lnk"
  Delete "$DESKTOP\LanUSB.lnk"
  Delete "$INSTDIR\LanUSB.lnk"
  Delete "$INSTDIR\lanusb.exe"
  Delete "$INSTDIR\lanusbw.exe"
  ; Il pacchetto del menu è già tolto da «system revert».
  Delete /REBOOTOK "$INSTDIR\lanusb_shell.dll"
  Delete /REBOOTOK "$INSTDIR\lanusb_shell.dll.old"
  RMDir /r "$INSTDIR\shell"
  Delete "$INSTDIR\lanusb.ico"
  Delete "$INSTDIR\lanusb.png"
  Delete "$INSTDIR\license.txt"
  Delete "$INSTDIR\LICENZE-TERZE-PARTI.txt"
  Delete /REBOOTOK "$INSTDIR\lanusb.exe.old"
  Delete /REBOOTOK "$INSTDIR\lanusbw.exe.old"
  Delete /REBOOTOK "$INSTDIR\ffmpeg.exe.old"
  Delete "$INSTDIR\${UNINSTALLER}"
  RMDir /REBOOTOK "$INSTDIR"
  ; Dati di sistema (nel caso il programma non sia riuscito a cancellarli).
  RMDir /r "$APPDATA\LanUSB"

  DeleteRegKey HKLM "${UNINST_KEY}"
  DeleteRegKey HKLM "Software\LanUSB"
  DeleteRegKey HKLM "Software\Classes\AppUserModelId\LanUSB"
  DeleteRegKey HKLM "Software\Classes\lanusb"
  !insertmacro UnPrintVerb ".jpg"
  !insertmacro UnPrintVerb ".jpeg"
  !insertmacro UnPrintVerb ".png"
  !insertmacro UnPrintVerb ".tif"
  !insertmacro UnPrintVerb ".tiff"
  !insertmacro UnPrintVerb ".bmp"
  !insertmacro UnPrintVerb ".gif"
  DeleteRegKey HKCU "Software\Classes\AppUserModelId\LanUSB"
  ; «Stampa con LanUSB» scelto dagli utenti (HKCU): si toglie a tutti quelli
  ; con la sessione caricata (gli altri hanno solo una voce che non fa nulla).
  nsExec::Exec `powershell.exe -NoProfile -NonInteractive -Command "Get-ChildItem Registry::HKEY_USERS | ForEach-Object { foreach ($$e in '.jpg','.jpeg','.png','.tif','.tiff','.bmp','.gif') { Remove-Item -LiteralPath ('Registry::' + $$_.Name + '\Software\Classes\SystemFileAssociations\' + $$e + '\shell\LanUSB.Print') -Recurse -Force -ErrorAction SilentlyContinue } }"`
  Pop $0
SectionEnd
