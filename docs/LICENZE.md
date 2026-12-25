# Licenze dei componenti e permessi da chiedere

Sintesi: **per la prima versione non serve chiedere permessi a nessuno**
per i componenti open source. Tutti quelli scelti hanno licenze che
permettono l'uso in un prodotto chiuso, oppure vengono **installati dalla
loro fonte ufficiale** (winget, apt) e usati come programmi separati, senza
inglobarli nel nostro. Servono invece verifiche per i **programmi dei
produttori** usati da remoto e per la licenza di Windows (sotto).

Non è una consulenza legale: prima di vendere LanUSB a terzi conviene una
verifica con un legale, soprattutto per le voci GPL.

## Componenti usati

| Componente | A cosa serve | Licenza | Come lo usiamo | Permesso? |
|---|---|---|---|---|
| [usbipd-win](https://github.com/dorssel/usbipd-win) | USB fisico, server Windows | GPL-3.0 | installato da winget dalla fonte ufficiale, comandato da riga di comando | No. Se un giorno lo includessimo nell'installer: va bene, basta indicare dove si trova il sorgente |
| [usbip-win2](https://github.com/vadimgrn/usbip-win2) | USB fisico, client Windows | BSD-2-Clause (dalla 0.9.7.0), driver firmati Microsoft | installato da winget | No. ⚠️ Il progetto si dichiara "non pronto per la produzione": va provato bene sul campo |
| usbip del kernel Linux | USB fisico su Debian | GPL-2.0 | pacchetto Debian `usbip` | No |
| [Virtual Display Driver](https://github.com/VirtualDrivers/Virtual-Display-Driver) | schermo virtuale (App remota nascosta su Windows) | MIT, firmato tramite SignPath Foundation; derivato dall'esempio Microsoft (MS-PL) | scaricato dal rilascio ufficiale solo se si attiva "Nascosto" | No (va riportato l'avviso di licenza) |
| [NefCon](https://github.com/nefarius/nefcon) | crea il dispositivo dello schermo virtuale | BSD-3-Clause (da confermare) | strumento separato | No; in alternativa lo facciamo noi con le API di Windows |
| [softcam](https://github.com/tshino/softcam) | webcam virtuale su Windows 10 (DirectShow) | MIT | libreria inclusa | No (avviso di licenza) |
| Webcam virtuale Windows 11 (`MFCreateVirtualCamera`), cattura finestre (Windows Graphics Capture), codifica H.264/HEVC (Media Foundation) | video e App remota | parte di Windows | API del sistema | No: brevetti H.264/HEVC coperti dalla licenza di Windows |
| Codifica video su Debian | video | GStreamer/FFmpeg in versione **LGPL**, codificatori hardware VA-API | librerie di sistema, collegate dinamicamente | No. Da evitare x264 e le build "GPL" di FFmpeg |
| [Xpra](https://xpra.org) | App remota nascosta su server Debian | GPL-2.0+ | programma separato installato con apt sul server | No. Il visore sui client lo scriviamo noi (stesso protocollo delle finestre Windows), così non serve distribuire Xpra |
| [usb.ids](http://www.linux-usb.org/usb.ids) | nomi di riserva dei dispositivi (produttori e modelli) | GPL-2.0-or-later o BSD-3-Clause, a scelta: usiamo la BSD-3-Clause | dentro il programma (`crates/lanusb-core/data/usb-ids.txt`, solo produttori e modelli) | Sì: avviso e licenza in LICENZE-TERZE-PARTI.txt |
| SANE (`scanimage`) | scanner su Debian/macOS | GPL con eccezione | programma separato | No |
| [gphoto2](http://gphoto.org) | fotocamere AutoShare (Nikon, Canon, Sony, Fujifilm e altre PTP): foto, scatto, mirino, impostazioni | gphoto2 GPL-2.0+, libgphoto2 LGPL-2.1+ | programma separato installato sul server (`apt install gphoto2`, `brew install gphoto2`), avviato da riga di comando; né incluso né collegato | No |
| CUPS via IPP (Get-Printer-Attributes) | materiali e avvisi delle stampanti AutoShare | protocollo aperto (RFC 8010/8011) | richieste IPP scritte da noi verso il CUPS del server | No |
| Epson Scan 2 per Linux (`epsonscan2`) | backend scanner Epson su Debian | licenza Epson (gratuito) | installato dall'utente dal sito Epson | No |
| CUPS | stampa su Debian/macOS | Apache-2.0 | sistema | No |
| eSCL / IPP Everywhere | scanner e stampa senza driver | protocolli aperti | implementati da noi | No. Nei testi niente marchi Apple ("AirPrint", "AirScan"): si scrive "stampa/scansione di rete standard" |
| Firewall, rete, IP | regole e porte | `netsh`, Defender, `ufw`, `firewalld` | strumenti del sistema | No |
| [mdns-sd](https://github.com/keepsimple1/mdns-sd) | annuncio dello scanner di rete (`_uscan._tcp`) | MIT o Apache-2.0 | libreria Rust inclusa | No (avviso nel file degli avvisi) |
| [async-compression](https://github.com/Nullus157/async-compression) | caricamenti grandi compressi al volo (zstd) dalla finestra | MIT o Apache-2.0 | libreria Rust inclusa (era già usata da tower-http) | No (avviso nel file degli avvisi) |
| [cpal](https://github.com/RustAudio/cpal) | audio in rete su Windows: uscita WASAPI verso altoparlanti e cavi audio virtuali | Apache-2.0 | libreria Rust inclusa (solo Windows) | No (avviso nel file degli avvisi) |
| [fontdue](https://github.com/mooman219/fontdue) | misura e disegna i caratteri del riepilogo degli ordini | MIT, Apache-2.0 o Zlib | libreria Rust inclusa | No (avviso nel file degli avvisi) |
| Roboto (Google) | carattere del riepilogo in PDF, ridotto alle lettere che servono | Apache-2.0 | incluso nell'eseguibile (`crates/lanusb/data`) | No: avviso in `third-party.txt` |
| VB-CABLE, Voicemeeter (VB-Audio) | microfono virtuale su Windows, se già installati | gratuiti (donationware), non ridistribuiti | programma esterno installato dall'utente | Non si includono: LanUSB li trova e li usa |
| Librerie Rust (≈195) | tutto il programma | MIT, Apache-2.0, BSD, ISC, Zlib, Unicode-3.0, CDLA-Permissive-2.0 (certificati radice) | incluse nell'eseguibile | No: va incluso il file degli avvisi (`LICENZE-TERZE-PARTI.txt`, generato a ogni versione) |
| Tauri 2 + WebView2 (interfaccia grafica) | app LanUSB | MIT/Apache-2.0; WebView2 ridistribuibile Microsoft | incluse | No |
| NSIS | installer Windows | zlib | strumento di compilazione | No |

## Spunti da altri progetti (0.3.9)

Studiati per idee e protocolli; **nessuna riga di codice copiata** da
progetti GPL/LGPL/AGPL:

| Progetto | Licenza | Cosa ne abbiamo preso |
|---|---|---|
| ipp-usb (OpenPrinting) | BSD-2-Clause | multifunzione che parlano IPP/eSCL direttamente sulla USB |
| AirSane | GPL-3.0 | solo l'idea: scanner di rete eSCL sopra SANE. Il protocollo eSCL è pubblicato da Mopria; il server eSCL di LanUSB è scritto da noi |
| PAPPL | Apache-2.0 | riferimento per una futura stampante di rete standard (IPP Everywhere) |
| Gutenprint / escputil / selphy_print | GPL | solo l'idea: livelli d'inchiostro e nastro dai marker della coda CUPS, letti con IPP |
| go2rtc / mediamtx | MIT | scelta del formato video più adatto; spunto per H.264 con codifica hardware |
| nusb | MIT o Apache-2.0 | eventi di collegamento USB al posto dei controlli a intervallo (da fare) |
| glibc `malloc_trim` / `mallopt` | interfaccia di sistema | memoria restituita al sistema dopo i lavori grandi (Linux) |

**Scartati per la licenza**: Parsec VDD (driver firmato da Parsec, termini di
ridistribuzione non pubblici), Amyuni usbmmidd (licenza non chiara),
OBS Virtual Camera (GPL-2, si legherebbe al nostro programma), x264 (GPL).
Se servissero, si chiede il permesso a Parsec/Amyuni, ma le alternative
scelte sono equivalenti.

## Da verificare (qui il permesso o la conferma serve davvero)

1. **Programmi dei produttori usati come App remota** (un'installazione sul
   server, usata da più client a turno):
   * Epson Scan / Epson Scan 2, Epson SureLab Order Controller → Epson;
   * Futudent Recording Software → Futudent;
   * Hot Folder Print / software DNP → DNP;
   * SilverFast (licenza legata allo scanner) → LaserSoft Imaging.

   Domanda da fare: "il programma installato su un PC può essere usato a
   turno da altri PC della stessa rete tramite condivisione dello schermo
   del PC su cui è installato?". Per la maggior parte dei programmi
   gratuiti forniti con l'hardware è normale; per quelli a pagamento
   (Order Controller, SilverFast) è la domanda giusta.
2. **Windows 10/11 Pro**: un utente al server e un altro che usa un
   programma dal client nella stessa sessione (Specchio o schermo
   virtuale) è simile all'assistenza remota, permessa dalla licenza; da
   confermare con il rivenditore Microsoft. Ogni client ha già la sua
   licenza di Windows.
3. **Licenza di LanUSB stesso**: il repository diventerà pubblico; va
   scelto se pubblicare il codice con una licenza aperta (es. MIT o
   GPL-3.0) o tenerlo "tutti i diritti riservati" con il codice visibile.
   Con GPL-3.0 potremmo anche includere usbipd-win nell'installer senza
   pensieri.
4. **Firma del codice** (non è una licenza ma serve per distribuire):
   * Windows: senza firma SmartScreen mostra "Windows ha protetto il PC"
     al primo avvio dell'installer. LanUSB **non tocca mai SmartScreen**:
     la soluzione è firmare (Azure Trusted Signing, pochi €/mese, oppure
     certificato OV/EV);
   * macOS: senza Apple Developer Program (99 $/anno) il pacchetto va
     aperto con clic destro › Apri.
