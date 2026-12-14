//! Nucleo di LanUSB.
//!
//! * [`arbiter`]: decide chi usa un dispositivo e quando passarlo (passaggio
//!   automatico basato su richieste, lavoro in corso, uso reale, inattività).
//! * [`settings`]: impostazioni per dispositivo (modalità, regole), salvate sul
//!   PC a cui il dispositivo è collegato.
//! * [`classify`]: riconoscimento del tipo di dispositivo, anche per modelli
//!   futuri (classe USB, produttore, descrizione).
//! * [`backend`]: comandi USB/IP (usbipd-win, usbip-win2, usbip Linux, finto).
//! * [`probe`]: sonde di attività sulle postazioni (programmi aperti, webcam
//!   in uso, coda di stampa).
//! * [`autoshare`]: uso contemporaneo da più postazioni, su misura per tipo
//!   (coda lavori, scanner, stampa, trasmissione input).
//! * [`fairqueue`]: coda equa a turni per i lavori in AutoShare.
//! * [`media`]: valutazione automatica di chi codifica e distribuisce i
//!   flussi video pesanti (4K) tra server e postazioni.
//! * [`api`]: tipi scambiati tra server, client e interfaccia grafica.

pub mod api;
pub mod apphost;
pub mod arbiter;
pub mod audio;
pub mod autoshare;
pub mod backend;
pub mod catalog;
pub mod classify;
pub mod fairqueue;
pub mod i18n;
pub mod fsutil;
pub mod identity;
pub mod media;
pub mod abr;
pub mod bitstream;
pub mod model;
pub mod policy;
pub mod power;
pub mod probe;
pub mod recognize;
pub mod settings;
pub mod shortcuts;
pub mod software;
pub mod special;
pub mod spooler;
pub mod system_changes;
pub mod text;
pub mod time;
pub mod usbids;
pub mod update;

/// Porta TCP del servizio di controllo LanUSB.
pub const CONTROL_PORT: u16 = 7340;
/// Porta TCP standard del protocollo USB/IP.
pub const USBIP_PORT: u16 = 3240;
/// Ricerca dei principali in rete (UDP): i principali ascoltano qui...
pub const DISCOVERY_PORT: u16 = 7341;
/// ...e le postazioni ricevono le risposte qui (porta fissa per poterla
/// aprire nel firewall; se è occupata se ne usa una qualsiasi).
pub const DISCOVERY_REPLY_PORT: u16 = 7342;
/// Tunnel USB/IP cifrato (TCP): le postazioni abbinate collegano i
/// dispositivi da qui invece che dalla porta 3240.
pub const TUNNEL_PORT: u16 = 7343;
/// API locale di automazione della postazione (Home Assistant, script,
/// server MCP): solo 127.0.0.1, salvo scelta diversa.
pub const AUTOMATION_PORT: u16 = 7344;
/// Server: proxy per condividere la sua connessione internet con le
/// postazioni (AutoShare Wi‑Fi). Solo postazioni abbinate.
pub const INTERNET_PORT: u16 = 7345;

/// Pagina per telefoni e tablet in HTTPS (dalla 0.4; in HTTP resta sulla 7340).
pub const PORTAL_PORT: u16 = 7346;
