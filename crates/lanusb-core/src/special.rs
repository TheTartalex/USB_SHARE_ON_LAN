//! Dispositivi con esigenze particolari: gaming (controller, volanti e
//! simulatori, visori VR) e «maker» (stampanti 3D, laser, CNC: schede con
//! porta seriale USB).
//!
//! Il riconoscimento propone un **uso** che cambia come LanUSB tratta il
//! dispositivo:
//!
//! * **Gaming**: non viene mai rilasciato per inattività (un controller
//!   fermo in un menu è comunque in uso) e i dati che passano nel tunnel
//!   contano come «in uso»; sul server Linux la sospensione automatica USB
//!   è spenta (niente ritardo al primo tasto).
//! * **Lavori lunghi**: oltre a questo, finché passano dati (G-code verso
//!   la stampante o il laser) il lavoro è «in corso» e nessuna richiesta lo
//!   interrompe, per un massimo di 48 ore.
//!
//! * **Licenza**: chiavi hardware di licenza (Sentinel/HASP, CodeMeter,
//!   ROCKEY...). Solo USB fisico, un PC alla volta: non vengono mai
//!   rilasciate per inattività e, a chi le chiede, si passano solo dopo
//!   un avviso lungo (chi la usa salva e chiude il programma protetto).
//!
//! L'utente può sempre scegliere un altro uso dalle impostazioni.

use crate::model::{DeviceKind, UsbDeviceInfo};
use crate::policy::HandoffPolicy;
use crate::time::Dur;
use serde::{Deserialize, Serialize};

/// Categoria riconosciuta.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Special {
    /// Controller (DualSense, Xbox, Switch Pro, 8BitDo...).
    Controller,
    /// Volante, pedaliera, cambio, joystick o HOTAS (simulatori di guida e volo).
    SimRig,
    /// Visore VR, tracker, base station.
    Vr,
    /// Stampante 3D (Marlin, Klipper, Prusa...).
    Printer3d,
    /// Incisore o taglio laser (GRBL, Ruida...).
    Laser,
    /// Fresa CNC.
    Cnc,
    /// Porta seriale USB (CH340, CP210x, FTDI, Arduino, STM32...): di solito
    /// la scheda di una stampante 3D, di un laser o di una CNC.
    Serial,
    /// Chiave hardware di licenza (dongle): Sentinel/HASP, CodeMeter, ROCKEY.
    LicenseKey,
    /// Tastiera, pad o superficie MIDI (dalla 0.4.5, come le seguenti).
    Midi,
    /// Tavoletta grafica o display con penna (Wacom, XP-Pen, Huion).
    Tablet,
    /// Tastierino programmabile (Stream Deck).
    Deck,
    /// Lettore di codici a barre.
    Barcode,
    /// Gruppo di continuità: il programma lo controlla di continuo.
    Ups,
    /// Radio USB: coordinatori Zigbee e Z-Wave, ricevitori SDR.
    Radio,
    /// Categoria di una versione più nuova.
    #[serde(other)]
    Unknown,
}

/// Come LanUSB tratta il dispositivo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Usage {
    Gaming,
    LongJobs,
    /// Chiave di licenza: tenuta finché serve, passata solo con preavviso.
    License,
    /// Anche i valori di versioni più nuove.
    #[default]
    #[serde(other)]
    Standard,
}

impl Special {
    pub fn usage(self) -> Usage {
        match self {
            Special::Controller | Special::SimRig | Special::Vr | Special::Midi | Special::Tablet | Special::Deck | Special::Barcode | Special::Ups => Usage::Gaming,
            Special::Printer3d | Special::Laser | Special::Cnc | Special::Serial | Special::Radio => Usage::LongJobs,
            Special::LicenseKey => Usage::License,
            Special::Unknown => Usage::Standard,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Special::Controller => crate::tr!("Controller", "Game controller"),
            Special::SimRig => crate::tr!("Volante o simulatore", "Wheel or sim gear"),
            Special::Vr => crate::tr!("Visore o tracker VR", "VR headset or tracker"),
            Special::Printer3d => crate::tr!("Stampante 3D", "3D printer"),
            Special::Laser => crate::tr!("Laser", "Laser"),
            Special::Cnc => "CNC",
            Special::Serial => crate::tr!("Porta seriale (stampante 3D, laser, CNC)", "Serial port (3D printer, laser, CNC)"),
            Special::LicenseKey => crate::tr!("Chiave di licenza", "License key"),
            Special::Midi => crate::tr!("Strumento MIDI", "MIDI instrument"),
            Special::Tablet => crate::tr!("Tavoletta grafica", "Drawing tablet"),
            Special::Deck => crate::tr!("Tastierino programmabile", "Macro keypad"),
            Special::Barcode => crate::tr!("Lettore di codici", "Barcode reader"),
            Special::Ups => crate::tr!("Gruppo di continuità", "UPS"),
            Special::Radio => crate::tr!("Radio (Zigbee, Z-Wave, SDR)", "Radio (Zigbee, Z-Wave, SDR)"),
            Special::Unknown => crate::tr!("Altro", "Other"),
        }
    }
}

impl Usage {
    pub fn label(self) -> &'static str {
        match self {
            Usage::Standard => crate::tr!("Normale", "Standard"),
            Usage::Gaming => crate::tr!("Sempre pronto (gaming, MIDI, tavolette)", "Always ready (gaming, MIDI, tablets)"),
            Usage::LongJobs => crate::tr!("Lavori lunghi (stampa 3D, laser, CNC)", "Long jobs (3D printing, laser, CNC)"),
            Usage::License => crate::tr!("Chiave di licenza (passa solo con preavviso)", "License key (handed over only with notice)"),
        }
    }

    /// Spegnere la sospensione automatica USB del dispositivo.
    pub fn keep_awake(self) -> bool {
        self != Usage::Standard
    }

    /// I dati che passano nel tunnel indicano un lavoro da non
    /// interrompere (non solo «in uso»).
    pub fn traffic_is_job(self) -> bool {
        self == Usage::LongJobs
    }
}

/// Uso effettivo: quello scelto dall'utente, altrimenti quello proposto.
pub fn effective_usage(chosen: Option<Usage>, special: Option<Special>) -> Usage {
    chosen.unwrap_or_else(|| special.map(Special::usage).unwrap_or_default())
}

/// Le regole di passaggio adattate all'uso.
pub fn effective_policy(base: &HandoffPolicy, usage: Usage) -> HandoffPolicy {
    match usage {
        Usage::Standard => base.clone(),
        Usage::Gaming => HandoffPolicy { idle_release_alone: None, ..base.clone() },
        Usage::LongJobs => HandoffPolicy {
            idle_release_alone: None,
            busy_max_wait: if base.busy_max_wait > LONG_JOB { base.busy_max_wait } else { LONG_JOB },
            ..base.clone()
        },
        // Il programma protetto controlla la chiave di continuo: toglierla di
        // colpo fa perdere il lavoro. Chi la usa ha tempo per salvare.
        Usage::License => HandoffPolicy {
            idle_release_alone: None,
            idle_handoff_with_queue: base.idle_handoff_with_queue.max(LICENSE_GRACE),
            request_grace: base.request_grace.max(LICENSE_GRACE),
            max_hold_after_request: base.max_hold_after_request.max(Dur::mins(60)),
            extension: base.extension.max(Dur::mins(15)),
            ..base.clone()
        },
    }
}

/// Preavviso prima di passare una chiave di licenza a chi la chiede.
pub const LICENSE_GRACE: Dur = Dur::mins(5);

/// Produttori di chiavi hardware di licenza (tutti i prodotti).
pub const LICENSE_KEY_VIDS: &[(u16, &str)] = &[
    (0x0529, "Thales Sentinel / SafeNet / Aladdin HASP"),
    (0x064f, "Wibu-Systems CodeMeter"),
    (0x096e, "Feitian ROCKEY"),
];
const LICENSE_WORDS: &[&str] = &["sentinel hl", "sentinel hasp", "hasp hl", "codemeter", "wibu-box", "rockey", "dongle key", "license key", "licence key", "chiave di licenza"];

/// Chiave hardware di licenza (dal produttore o dal nome).
pub fn is_license_key(dev: &UsbDeviceInfo) -> bool {
    if dev.vid.is_some_and(|v| LICENSE_KEY_VIDS.iter().any(|(x, _)| *x == v)) {
        return true;
    }
    let text = format!("{} {}", dev.description, dev.product.as_deref().unwrap_or("")).to_lowercase();
    LICENSE_WORDS.iter().any(|w| text.contains(w))
}

/// Un lavoro lungo (stampa 3D di una notte) non viene interrotto prima.
pub const LONG_JOB: Dur = Dur::mins(48 * 60);

// ------------------------------------------------------------ riconoscimento

/// (VID, PID o `None` = tutti i prodotti, categoria).
const IDS: &[(u16, Option<u16>, Special)] = &[
    // Sony: DualShock 3/4, adattatore DS4, DualSense, DualSense Edge.
    (0x054c, Some(0x0268), Special::Controller),
    (0x054c, Some(0x05c4), Special::Controller),
    (0x054c, Some(0x09cc), Special::Controller),
    (0x054c, Some(0x0ba0), Special::Controller),
    (0x054c, Some(0x0ce6), Special::Controller),
    (0x054c, Some(0x0df2), Special::Controller),
    // Microsoft: Xbox 360 (e ricevitore), Xbox One, Elite, Series X|S, adattatore.
    (0x045e, Some(0x028e), Special::Controller),
    (0x045e, Some(0x0719), Special::Controller),
    (0x045e, Some(0x02d1), Special::Controller),
    (0x045e, Some(0x02dd), Special::Controller),
    (0x045e, Some(0x02e3), Special::Controller),
    (0x045e, Some(0x02ea), Special::Controller),
    (0x045e, Some(0x02fe), Special::Controller),
    (0x045e, Some(0x0b00), Special::Controller),
    (0x045e, Some(0x0b12), Special::Controller),
    // Nintendo: Joy-Con, Pro Controller, impugnatura di ricarica.
    (0x057e, Some(0x2006), Special::Controller),
    (0x057e, Some(0x2007), Special::Controller),
    (0x057e, Some(0x2009), Special::Controller),
    (0x057e, Some(0x200e), Special::Controller),
    // Valve: Steam Controller (cavo e ricevitore), comandi di Steam Deck.
    (0x28de, Some(0x1102), Special::Controller),
    (0x28de, Some(0x1142), Special::Controller),
    (0x28de, Some(0x1205), Special::Controller),
    // Logitech F310/F510/F710 (XInput e DirectInput).
    (0x046d, Some(0xc216), Special::Controller),
    (0x046d, Some(0xc218), Special::Controller),
    (0x046d, Some(0xc219), Special::Controller),
    (0x046d, Some(0xc21d), Special::Controller),
    (0x046d, Some(0xc21e), Special::Controller),
    (0x046d, Some(0xc21f), Special::Controller),
    // Produttori di soli controller.
    (0x2dc8, None, Special::Controller), // 8BitDo
    (0x0f0d, None, Special::Controller), // Hori
    (0x0e6f, None, Special::Controller), // PDP
    (0x20d6, None, Special::Controller), // PowerA
    // Volanti Logitech (Driving Force, G25, G27, G29, G920, G923).
    (0x046d, Some(0xc24f), Special::SimRig),
    (0x046d, Some(0xc260), Special::SimRig),
    (0x046d, Some(0xc261), Special::SimRig),
    (0x046d, Some(0xc262), Special::SimRig),
    (0x046d, Some(0xc266), Special::SimRig),
    (0x046d, Some(0xc26d), Special::SimRig),
    (0x046d, Some(0xc26e), Special::SimRig),
    (0x046d, Some(0xc294), Special::SimRig),
    (0x046d, Some(0xc298), Special::SimRig),
    (0x046d, Some(0xc299), Special::SimRig),
    (0x046d, Some(0xc29a), Special::SimRig),
    (0x046d, Some(0xc29b), Special::SimRig),
    // Produttori di volanti, pedaliere e joystick da simulazione.
    (0x0eb7, None, Special::SimRig), // Fanatec
    (0x044f, None, Special::SimRig), // Thrustmaster
    (0x346e, None, Special::SimRig), // Moza Racing
    (0x231d, None, Special::SimRig), // VKB
    (0x3344, None, Special::SimRig), // Virpil
    (0x06a3, None, Special::SimRig), // Saitek
    // VR: HTC Vive e Vive Facial Tracker, Oculus/Meta.
    (0x0bb4, Some(0x2c87), Special::Vr),
    (0x0bb4, Some(0x0320), Special::Vr),
    (0x2833, None, Special::Vr),
    // Stampanti 3D che si presentano col proprio nome.
    (0x2c99, None, Special::Printer3d),          // Prusa Research
    (0x1d50, Some(0x614e), Special::Printer3d),  // Klipper
    // Convertitori seriali e schede usati da stampanti 3D, laser e CNC.
    (0x1a86, Some(0x7523), Special::Serial), // CH340
    (0x1a86, Some(0x5523), Special::Serial), // CH341
    (0x1a86, Some(0x55d3), Special::Serial), // CH343
    (0x1a86, Some(0x55d4), Special::Serial), // CH9102
    (0x10c4, Some(0xea60), Special::Serial), // CP210x
    (0x10c4, Some(0xea70), Special::Serial), // CP2105
    (0x0403, Some(0x6001), Special::Serial), // FT232R
    (0x0403, Some(0x6010), Special::Serial), // FT2232
    (0x0403, Some(0x6011), Special::Serial), // FT4232
    (0x0403, Some(0x6014), Special::Serial), // FT232H
    (0x0403, Some(0x6015), Special::Serial), // FT231X
    (0x067b, Some(0x2303), Special::Serial), // PL2303
    (0x0483, Some(0x5740), Special::Serial), // STM32 porta seriale virtuale
    (0x2e8a, Some(0x000a), Special::Serial), // Raspberry Pi RP2040
    (0x303a, Some(0x1001), Special::Serial), // Espressif ESP32-S3/C3
    (0x16c0, Some(0x0483), Special::Serial), // Teensy
    (0x2341, None, Special::Serial),         // Arduino
    (0x2a03, None, Special::Serial),         // Arduino.org
    // Tavolette grafiche.
    (0x056a, None, Special::Tablet), // Wacom
    (0x28bd, None, Special::Tablet), // XP-Pen
    (0x256c, None, Special::Tablet), // Huion
    // Lettori di codici (marche che fanno solo quello, collegati via USB).
    (0x0c2e, None, Special::Barcode), // Honeywell / Metrologic
    (0x05e0, None, Special::Barcode), // Symbol / Zebra
    (0x05f9, None, Special::Barcode), // Datalogic / PSC
    // Gruppi di continuità.
    (0x051d, None, Special::Ups), // APC
    (0x0764, None, Special::Ups), // CyberPower
    (0x0463, None, Special::Ups), // Eaton / MGE
    // Radio: Zigbee, Z-Wave, SDR.
    (0x1cf1, Some(0x0030), Special::Radio), // ConBee II
    (0x0658, Some(0x0200), Special::Radio), // Aeotec Z-Stick, UZB
    (0x0451, Some(0x16a8), Special::Radio), // CC2531
    (0x0bda, Some(0x2832), Special::Radio), // RTL2832U
    (0x0bda, Some(0x2838), Special::Radio), // RTL2838
    (0x1df7, None, Special::Radio),         // SDRplay
];

const PRINTER_WORDS: &[&str] = &["3d printer", "stampante 3d", "prusa", "creality", "ender", "marlin", "klipper", "anycubic", "elegoo", "voron", "bambu", "artillery", "sovol", "flashforge"];
const LASER_WORDS: &[&str] = &["laser", "engraver", "incisore", "xtool", "sculpfun", "ortur", "atomstack", "falcon", "ruida", "trocen", "omtech", "lightburn", "twotrees"];
const CNC_WORDS: &[&str] = &["cnc", "router", "spindle", "mill", "fresa", "shapeoko", "onefinity", "carbide"];
const SIM_WORDS: &[&str] = &["wheel", "volante", "pedal", "shifter", "hotas", "throttle", "joystick", "button box", "rudder", "yoke", "racing", "flight"];
const PAD_WORDS: &[&str] = &["gamepad", "game controller", "controller", "dualsense", "dualshock", "xbox", "joy-con", "pro controller"];
const VR_WORDS: &[&str] = &["vive", "valve index", "pimax", "lighthouse", "watchman", "oculus", "quest", "vr tracker", "facial tracker", "bigscreen beyond"];

const RADIO_WORDS: &[&str] = &["zigbee", "z-wave", "zwave", "conbee", "skyconnect", "thread dongle", "rtl2838", "rtl-sdr", "airspy", "hackrf"];
const BARCODE_WORDS: &[&str] = &["barcode", "bar code", "code reader", "qr reader", "handheld scanner"];

/// Classe USB «Communications» (CDC) e «CDC Data»: porta seriale.
const CLASS_CDC: u8 = 0x02;
const CLASS_CDC_DATA: u8 = 0x0A;

/// Riconosce le categorie con esigenze particolari. `kind` è il tipo già
/// riconosciuto: una stampante o una webcam restano quello che sono.
pub fn detect(dev: &UsbDeviceInfo, kind: DeviceKind) -> Option<Special> {
    if is_license_key(dev) && matches!(kind, DeviceKind::Input | DeviceKind::Other | DeviceKind::Storage) {
        return Some(Special::LicenseKey);
    }
    if !matches!(kind, DeviceKind::Input | DeviceKind::Other | DeviceKind::Audio) {
        return None;
    }
    let text = format!("{} {} {}", dev.description, dev.manufacturer.as_deref().unwrap_or(""), dev.product.as_deref().unwrap_or("")).to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| text.contains(w));
    let by_id = dev.vid.and_then(|v| IDS.iter().find(|(iv, ip, _)| *iv == v && ip.is_none_or(|p| Some(p) == dev.pid)).map(|(_, _, s)| *s));
    // Valve: i prodotti 0x2000 e oltre sono visori, tracker e base station.
    let by_id = by_id.or_else(|| (dev.vid == Some(0x28de) && dev.pid.is_some_and(|p| p >= 0x2000)).then_some(Special::Vr));
    let classes: Vec<u8> = if dev.interface_classes.is_empty() { dev.interfaces.iter().map(|i| i.class).collect() } else { dev.interface_classes.clone() };
    let cdc = classes.contains(&CLASS_CDC) || classes.contains(&CLASS_CDC_DATA) || dev.device_class == Some(CLASS_CDC);
    // Porta seriale: il nome dice di che macchina si tratta.
    let maker = |base: Special| {
        if has(PRINTER_WORDS) {
            Special::Printer3d
        } else if has(LASER_WORDS) {
            Special::Laser
        } else if has(CNC_WORDS) || text.contains("grbl") {
            Special::Cnc
        } else {
            base
        }
    };
    // Molte radio hanno un convertitore seriale comune: lo dice il nome.
    if has(RADIO_WORDS) {
        return Some(Special::Radio);
    }
    match by_id {
        Some(Special::Serial) => return Some(maker(Special::Serial)),
        Some(s) => return Some(s),
        None => {}
    }
    if has(VR_WORDS) {
        return Some(Special::Vr);
    }
    // Audio con la sola parte MIDI (1/3) e nessun flusso sonoro (1/2):
    // tastiere, pad e superfici. Le schede audio con il MIDI restano audio.
    if dev.interfaces.iter().any(|i| i.class == 1 && i.subclass == 3) && !dev.interfaces.iter().any(|i| i.class == 1 && i.subclass == 2) {
        return Some(Special::Midi);
    }
    if kind == DeviceKind::Input {
        if text.contains("stream deck") {
            return Some(Special::Deck);
        }
        if has(BARCODE_WORDS) {
            return Some(Special::Barcode);
        }
    }
    if kind == DeviceKind::Input {
        if has(SIM_WORDS) {
            return Some(Special::SimRig);
        }
        if has(PAD_WORDS) {
            return Some(Special::Controller);
        }
    }
    if kind == DeviceKind::Other && cdc {
        return Some(maker(Special::Serial));
    }
    if kind == DeviceKind::Other {
        let m = maker(Special::Unknown);
        if m != Special::Unknown {
            return Some(m);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dev(vid: u16, pid: u16, desc: &str, classes: &[u8]) -> UsbDeviceInfo {
        UsbDeviceInfo { busid: "1-1".into(), vid: Some(vid), pid: Some(pid), description: desc.into(), interface_classes: classes.to_vec(), ..Default::default() }
    }

    #[test]
    fn gaming_devices() {
        assert_eq!(detect(&dev(0x054c, 0x0ce6, "Sony DualSense Wireless Controller", &[1, 1, 1, 3]), DeviceKind::Audio), Some(Special::Controller));
        assert_eq!(detect(&dev(0x045e, 0x0b12, "Xbox Controller", &[0xff]), DeviceKind::Other), Some(Special::Controller));
        assert_eq!(detect(&dev(0x046d, 0xc262, "G920 Driving Force Racing Wheel", &[3]), DeviceKind::Input), Some(Special::SimRig));
        assert_eq!(detect(&dev(0x1234, 0x0001, "Simucube 2 Pro Wheel Base", &[3]), DeviceKind::Input), Some(Special::SimRig));
        assert_eq!(detect(&dev(0x28de, 0x2102, "Valve Watchman Dongle", &[3]), DeviceKind::Input), Some(Special::Vr));
        assert_eq!(detect(&dev(0x0bb4, 0x0320, "HTC Vive Facial Tracker", &[0x0e]), DeviceKind::Other), Some(Special::Vr));
        // Tastiere e mouse restano normali.
        assert_eq!(detect(&dev(0x046d, 0xc52b, "Logitech Unifying Receiver", &[3, 3, 3]), DeviceKind::Input), None);
        // Una webcam resta una webcam anche se il produttore fa anche controller.
        assert_eq!(detect(&dev(0x045e, 0x0779, "Microsoft LifeCam", &[0x0e]), DeviceKind::Webcam), None);
    }

    #[test]
    fn maker_devices() {
        assert_eq!(detect(&dev(0x1a86, 0x7523, "QinHeng Electronics CH340 serial converter", &[0xff]), DeviceKind::Other), Some(Special::Serial));
        assert_eq!(detect(&dev(0x2c99, 0x0002, "Prusa Research Original Prusa i3 MK3", &[2, 0x0a]), DeviceKind::Other), Some(Special::Printer3d));
        assert_eq!(detect(&dev(0x0483, 0x5740, "STMicroelectronics Creality Ender-3 V2", &[2, 0x0a]), DeviceKind::Other), Some(Special::Printer3d));
        assert_eq!(detect(&dev(0x1a86, 0x7523, "xTool D1 Pro Laser", &[0xff]), DeviceKind::Other), Some(Special::Laser));
        assert_eq!(detect(&dev(0x2341, 0x0043, "Arduino Uno GRBL", &[2, 0x0a]), DeviceKind::Other), Some(Special::Cnc));
        assert_eq!(detect(&dev(0x9999, 0x0001, "Generic CDC device", &[2, 0x0a]), DeviceKind::Other), Some(Special::Serial));
        assert_eq!(detect(&dev(0x9999, 0x0001, "Ruida RDC6445 controller", &[0xff]), DeviceKind::Other), Some(Special::Laser));
        assert_eq!(detect(&dev(0x9999, 0x0001, "Mass storage", &[8]), DeviceKind::Storage), None);
    }

    #[test]
    fn studio_shop_and_home_devices() {
        use crate::model::UsbInterface;
        let face = |class, subclass| UsbInterface { class, subclass, ..Default::default() };
        let with = |d: UsbDeviceInfo, i: &[(u8, u8)]| UsbDeviceInfo { interfaces: i.iter().map(|(c, s)| face(*c, *s)).collect(), ..d };
        assert_eq!(detect(&with(dev(0x09e8, 0x0032, "AKAI MPK Mini", &[1, 1]), &[(1, 1), (1, 3)]), DeviceKind::Audio), Some(Special::Midi));
        // Una scheda audio con le porte MIDI resta una scheda audio.
        assert_eq!(detect(&with(dev(0x1235, 0x8211, "Scarlett Solo USB", &[1, 1, 1]), &[(1, 1), (1, 2), (1, 3)]), DeviceKind::Audio), None);
        assert_eq!(detect(&dev(0x056a, 0x0374, "Wacom Intuos S", &[3]), DeviceKind::Input), Some(Special::Tablet));
        assert_eq!(detect(&dev(0x0fd9, 0x006d, "Elgato Stream Deck", &[3]), DeviceKind::Input), Some(Special::Deck));
        // Le schede di acquisizione della stessa marca no.
        assert_eq!(detect(&dev(0x0fd9, 0x0066, "Elgato Cam Link 4K", &[0x0e]), DeviceKind::Webcam), None);
        assert_eq!(detect(&dev(0x05e0, 0x1200, "Symbol Bar Code Scanner", &[3]), DeviceKind::Input), Some(Special::Barcode));
        assert_eq!(detect(&dev(0x051d, 0x0002, "APC Back-UPS", &[3]), DeviceKind::Input), Some(Special::Ups));
        assert_eq!(detect(&dev(0x10c4, 0xea60, "ITead Sonoff Zigbee 3.0 USB Dongle Plus", &[0xff]), DeviceKind::Other), Some(Special::Radio));
        assert_eq!(detect(&dev(0x10c4, 0xea60, "CP2102 USB to UART", &[0xff]), DeviceKind::Other), Some(Special::Serial));
        assert_eq!(Special::Midi.usage(), Usage::Gaming);
        assert_eq!(Special::Radio.usage(), Usage::LongJobs);
        assert_eq!(serde_json::to_string(&Special::Barcode).unwrap(), "\"barcode\"");
    }

    #[test]
    fn license_keys() {
        assert_eq!(detect(&dev(0x0529, 0x0001, "Aladdin Knowledge HASP HL 3.21", &[0xff]), DeviceKind::Other), Some(Special::LicenseKey));
        assert_eq!(detect(&dev(0x0529, 0x0620, "SafeNet Token JC", &[3]), DeviceKind::Input), Some(Special::LicenseKey));
        assert_eq!(detect(&dev(0x064f, 0x2af9, "WIBU-Systems CodeMeter-Stick", &[3]), DeviceKind::Input), Some(Special::LicenseKey));
        assert_eq!(effective_usage(None, Some(Special::LicenseKey)), Usage::License);
        let base = HandoffPolicy::default();
        let p = effective_policy(&base, Usage::License);
        assert_eq!(p.idle_release_alone, None);
        assert!(p.request_grace >= LICENSE_GRACE && p.idle_handoff_with_queue >= LICENSE_GRACE);
        // Una chiave che non è una chiave di licenza resta quello che è.
        assert_eq!(detect(&dev(0x0781, 0x5567, "SanDisk Cruzer Blade", &[8]), DeviceKind::Storage), None);
    }

    #[test]
    fn usage_and_policy() {
        assert_eq!(effective_usage(None, Some(Special::Controller)), Usage::Gaming);
        assert_eq!(effective_usage(Some(Usage::Standard), Some(Special::Printer3d)), Usage::Standard);
        assert_eq!(effective_usage(None, None), Usage::Standard);
        let base = HandoffPolicy::default();
        assert_eq!(effective_policy(&base, Usage::Standard), base);
        assert_eq!(effective_policy(&base, Usage::Gaming).idle_release_alone, None);
        let lj = effective_policy(&base, Usage::LongJobs);
        assert_eq!(lj.busy_max_wait, LONG_JOB);
        assert_eq!(lj.request_grace, base.request_grace);
    }

    #[test]
    fn future_values_are_tolerated() {
        assert_eq!(serde_json::from_str::<Special>("\"plotter\"").unwrap(), Special::Unknown);
        assert_eq!(serde_json::from_str::<Usage>("\"turbo\"").unwrap(), Usage::Standard);
        assert_eq!(serde_json::to_string(&Usage::LongJobs).unwrap(), "\"long_jobs\"");
        assert_eq!(serde_json::to_string(&Special::LicenseKey).unwrap(), "\"license_key\"");
    }
}
