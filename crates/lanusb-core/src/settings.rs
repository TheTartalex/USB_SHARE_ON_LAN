//! Impostazioni per dispositivo, salvate sul PC a cui è collegato.
//!
//! File JSON leggibile (`devices.json` nella cartella dati del servizio),
//! scritto in modo atomico (file temporaneo + rinomina) per non corrompersi
//! se il PC si spegne durante il salvataggio.

use crate::model::{ClientId, DeviceKey, DeviceKind, Mode, Priority};
use crate::autoshare::print::PrintSettings;
use crate::autoshare::remoteapp::RemoteAppConfig;
use crate::policy::HandoffPolicy;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeviceSettings {
    /// Nome mostrato (vuoto = descrizione del dispositivo).
    pub display_name: Option<String>,
    pub mode: Mode,
    /// Tipo scelto dall'utente, se diverso da quello riconosciuto.
    pub kind_override: Option<DeviceKind>,
    pub policy: HandoffPolicy,
    /// AutoShare per stampanti: nome della coda di stampa sul server.
    pub printer_queue: Option<String>,
    /// Programmi che, se aperti sulla postazione, indicano che il dispositivo
    /// è in uso (es. "EpsonScan2.exe").
    pub busy_processes: Vec<String>,
    /// Priorità delle postazioni per questo dispositivo.
    pub client_priorities: BTreeMap<ClientId, Priority>,
    /// Postazioni ammesse (vuoto = tutte quelle abbinate).
    pub allowed_clients: Vec<ClientId>,
    /// Scanner: identificativo esplicito (nome SANE o ID WIA), se il
    /// riconoscimento automatico non basta.
    pub scanner_id: Option<String>,
    /// Webcam: nome della videocamera (Windows: nome DirectShow; Debian:
    /// /dev/videoN), se il riconoscimento automatico non basta.
    #[serde(default)]
    pub camera_id: Option<String>,
    /// Webcam: modalità di cattura («auto», «max_fps» o «1920x1080@60»;
    /// vuoto = auto: la risoluzione più alta con almeno 24 fps, fino a 6K).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_mode: Option<String>,
    /// Webcam: codec verso le postazioni («mjpeg», «h264», «hevc», «av1»;
    /// vuoto = auto: il migliore che server e postazione fanno nel chip video).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_codec: Option<String>,
    /// Audio in rete: ingresso da catturare (Windows: nome DirectShow;
    /// Debian: «hw:2» o nome ALSA; macOS: nome AVFoundation), se il
    /// riconoscimento automatico non basta.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_id: Option<String>,
    /// Stampa AutoShare: preset del produttore offerti alle postazioni.
    pub print_presets: BTreeMap<String, PrintSettings>,
    /// Programmi del produttore offerti come App remota (quanti se ne vuole).
    pub remote_apps: Vec<RemoteAppConfig>,
    /// Chiavette e dischi in AutoShare: le postazioni possono solo leggere.
    #[serde(default)]
    pub read_only: bool,
    /// Uso scelto dall'utente (gaming, lavori lunghi); vuoto = quello
    /// riconosciuto (vedi [`crate::special`]).
    #[serde(default)]
    pub usage: Option<crate::special::Usage>,
    /// Programmi del dispositivo aggiunti a mano (oltre a quelli trovati
    /// dalla ricerca): indicano che è in uso.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub programs: Vec<DeviceProgram>,
    /// Programmi trovati dalla ricerca e tolti a mano (id del catalogo).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hidden_programs: Vec<String>,
    /// Scanner e multifunzione: anche come scanner di rete senza driver
    /// (eSCL, scansione di rete standard) per Windows, macOS, Linux e telefoni (dalla 0.3.9).
    #[serde(default)]
    pub escl: bool,
    /// Gruppo della pagina «Dispositivi» («Sala 1», «Laboratorio»; dalla 0.4.5).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// Nota per chi lo usa («carta 15 × 20 caricata»), sulla scheda di tutti.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Orari in cui è condiviso (vuoto = sempre). Chi lo sta già usando
    /// finisce; le richieste nuove aspettano l'apertura.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hours: Option<Hours>,
    /// Versione delle regole predefinite con cui è stato salvato (0 = prima
    /// della 0.4.3), per aggiornare solo i valori mai scelti a mano.
    #[serde(default)]
    pub policy_rev: u8,
}

/// 1 = le stampanti non si rilasciano più da sole dopo 10 minuti.
const POLICY_REV: u8 = 1;

/// Programma aggiunto a mano a un dispositivo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceProgram {
    pub name: String,
    /// Percorso dell'eseguibile o solo il nome del processo.
    pub exe: String,
}

impl DeviceProgram {
    /// Nome del processo da osservare ("C:\\…\\EPSON Scan.exe" → "epson scan").
    pub fn process(&self) -> String {
        let file = self.exe.rsplit(['\\', '/']).next().unwrap_or(&self.exe).trim();
        let lower = file.to_lowercase();
        lower.strip_suffix(".exe").unwrap_or(&lower).to_string()
    }
}

impl Default for DeviceSettings {
    fn default() -> Self {
        Self::for_kind(DeviceKind::Other)
    }
}

impl DeviceSettings {
    /// Impostazioni proposte per un dispositivo appena collegato.
    ///
    /// Condiviso: ogni client sceglie USB fisico o AutoShare quando lo usa;
    /// finché nessuno lo tiene resta al server.
    pub fn for_kind(kind: DeviceKind) -> Self {
        Self {
            display_name: None,
            mode: Mode::AutoShare,
            kind_override: None,
            policy: HandoffPolicy::for_kind(kind),
            printer_queue: None,
            busy_processes: Vec::new(),
            client_priorities: BTreeMap::new(),
            allowed_clients: Vec::new(),
            scanner_id: None,
            camera_id: None,
            video_mode: None,
            video_codec: None,
            audio_id: None,
            print_presets: BTreeMap::new(),
            remote_apps: Vec::new(),
            read_only: false,
            usage: None,
            programs: Vec::new(),
            hidden_programs: Vec::new(),
            escl: false,
            group: None,
            note: None,
            hours: None,
            policy_rev: POLICY_REV,
        }
    }

    pub fn priority_of(&self, client: &str) -> Priority {
        self.client_priorities.get(client).copied().unwrap_or_default()
    }

    pub fn is_allowed(&self, client: &str) -> bool {
        self.allowed_clients.is_empty() || self.allowed_clients.iter().any(|c| c == client)
    }

    /// Condiviso adesso? `clock`: giorno (0 = lunedì) e minuto del server.
    pub fn open_at(&self, clock: (u8, u16)) -> bool {
        self.hours.is_none_or(|h| h.contains(clock.0, clock.1))
    }
}

/// Dalle… alle… (minuti dalla mezzanotte), nei giorni scelti.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hours {
    pub from: u16,
    pub to: u16,
    /// Un bit per giorno, lunedì = 1.
    pub days: u8,
}

impl Hours {
    /// `day`: 0 = lunedì. Un orario che passa la mezzanotte (22–6) vale per
    /// la sera del giorno scelto e la mattina dopo.
    pub fn contains(&self, day: u8, minute: u16) -> bool {
        let on = |d: u8| self.days & (1 << (d % 7)) != 0;
        if self.from == self.to {
            on(day) // stessa ora: tutto il giorno
        } else if self.from < self.to {
            on(day) && (self.from..self.to).contains(&minute)
        } else {
            (on(day) && minute >= self.from) || (on(day + 6) && minute < self.to)
        }
    }
}

impl Hours {
    /// «lun mar mer · 09:00–18:00», nella lingua del programma.
    pub fn text(&self) -> String {
        let names = crate::tr!(["lun", "mar", "mer", "gio", "ven", "sab", "dom"], ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]);
        let days: Vec<&str> = names.iter().enumerate().filter(|(i, _)| self.days & (1 << i) != 0).map(|(_, n)| *n).collect();
        let days = match self.days & 0x7f {
            0x7f => crate::tr!("ogni giorno", "every day").to_string(),
            0x1f => crate::tr!("lun–ven", "Mon–Fri").to_string(),
            0x3f => crate::tr!("lun–sab", "Mon–Sat").to_string(),
            _ => days.join(" "),
        };
        format!("{days} {:02}:{:02}–{:02}:{:02}", self.from / 60, self.from % 60, self.to / 60, self.to % 60)
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct FileFormat {
    version: u32,
    devices: BTreeMap<DeviceKey, DeviceSettings>,
}

const FORMAT_VERSION: u32 = 1;

#[derive(Debug)]
pub struct SettingsStore {
    path: PathBuf,
    devices: BTreeMap<DeviceKey, DeviceSettings>,
}

impl SettingsStore {
    /// Apre (o crea vuoto) il file nella cartella dati.
    pub fn open(data_dir: &Path) -> io::Result<Self> {
        std::fs::create_dir_all(data_dir)?;
        let path = data_dir.join("devices.json");
        let devices = match std::fs::read(&path) {
            Ok(bytes) => {
                let f: FileFormat = serde_json::from_slice(&bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("{}: {e}", path.display())))?;
                f.devices.into_iter().map(|(k, mut s)| {
                    s.mode = s.mode.normalized();
                    (k, s)
                }).collect()
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => BTreeMap::new(),
            Err(e) => return Err(e),
        };
        Ok(Self { path, devices })
    }

    pub fn get(&self, key: &DeviceKey) -> Option<&DeviceSettings> {
        self.devices.get(key)
    }

    /// Impostazioni del dispositivo; se è nuovo le crea dai predefiniti del
    /// tipo e le salva.
    pub fn get_or_create(&mut self, key: &DeviceKey, kind: DeviceKind) -> io::Result<DeviceSettings> {
        if let Some(s) = self.devices.get(key) {
            let mut s = s.clone();
            if s.policy_rev < POLICY_REV {
                if s.kind_override.unwrap_or(kind) == DeviceKind::Printer && s.policy.idle_release_alone == Some(crate::time::Dur::mins(10)) {
                    s.policy.idle_release_alone = None;
                }
                s.policy_rev = POLICY_REV;
                self.set(key.clone(), s.clone())?;
            }
            return Ok(s);
        }
        let s = DeviceSettings::for_kind(kind);
        self.set(key.clone(), s.clone())?;
        Ok(s)
    }

    pub fn set(&mut self, key: DeviceKey, mut settings: DeviceSettings) -> io::Result<()> {
        settings.mode = settings.mode.normalized();
        settings.policy_rev = POLICY_REV;
        self.devices.insert(key, settings);
        self.save()
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn save(&self) -> io::Result<()> {
        let f = FileFormat { version: FORMAT_VERSION, devices: self.devices.clone() };
        let json = serde_json::to_vec_pretty(&f).map_err(io::Error::other)?;
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, json)?;
        std::fs::rename(&tmp, &self.path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::time::Dur;

    #[test]
    fn sharing_hours() {
        let work = Hours { from: 540, to: 1080, days: 0x1f };
        assert!(work.contains(0, 540) && work.contains(4, 1079));
        assert!(!work.contains(0, 1080) && !work.contains(5, 600));
        assert!(work.text().ends_with("09:00–18:00"), "{}", work.text());
        let night = Hours { from: 1320, to: 360, days: 1 }; // lunedì sera
        assert!(night.contains(0, 1330) && night.contains(1, 100) && !night.contains(0, 100));
        let day = Hours { from: 0, to: 0, days: 0x7f };
        assert!(day.contains(3, 0) && day.contains(6, 1439));
        // Senza orari è sempre aperto, e un file vecchio si legge ancora.
        let old: DeviceSettings = serde_json::from_str("{}").unwrap();
        assert!(old.hours.is_none() && old.group.is_none() && old.open_at((0, 0)));
    }

    #[test]
    fn settings_persist_across_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let key = DeviceKey("04b8-012c-sn-x".into());
        {
            let mut st = SettingsStore::open(dir.path()).unwrap();
            let mut s = st.get_or_create(&key, DeviceKind::Scanner).unwrap();
            assert_eq!(s.mode, Mode::AutoShare, "condiviso fin dall'inizio");
            s.mode = Mode::Physical;
            s.policy.request_grace = Dur::secs(90);
            s.busy_processes.push("EpsonScan2.exe".into());
            st.set(key.clone(), s).unwrap();
        }
        let st = SettingsStore::open(dir.path()).unwrap();
        let s = st.get(&key).unwrap();
        assert_eq!(s.mode, Mode::AutoShare);
        assert_eq!(s.policy.request_grace, Dur::secs(90));
        assert_eq!(s.busy_processes, vec!["EpsonScan2.exe".to_string()]);
    }

    #[test]
    fn old_printers_stop_being_released_after_ten_minutes() {
        let dir = tempfile::tempdir().unwrap();
        let (dnp, epson) = (DeviceKey("dnp".into()), DeviceKey("epson".into()));
        {
            let mut st = SettingsStore::open(dir.path()).unwrap();
            let mut s = DeviceSettings::for_kind(DeviceKind::Printer);
            s.policy.idle_release_alone = Some(Dur::mins(10));
            st.set(dnp.clone(), s.clone()).unwrap();
            s.policy.idle_release_alone = Some(Dur::mins(3));
            st.set(epson.clone(), s).unwrap();
            // Come lo scriveva la 0.4.2: senza la versione.
            let p = st.path().to_path_buf();
            let t = std::fs::read_to_string(&p).unwrap();
            let mut v: serde_json::Value = serde_json::from_str(&t).unwrap();
            for d in v["devices"].as_object_mut().unwrap().values_mut() {
                d.as_object_mut().unwrap().remove("policy_rev");
            }
            std::fs::write(&p, serde_json::to_vec(&v).unwrap()).unwrap();
        }
        let mut st = SettingsStore::open(dir.path()).unwrap();
        assert_eq!(st.get_or_create(&dnp, DeviceKind::Printer).unwrap().policy.idle_release_alone, None);
        assert_eq!(st.get_or_create(&epson, DeviceKind::Printer).unwrap().policy.idle_release_alone, Some(Dur::mins(3)), "scelto a mano: resta");
        // Chi rimette 10 minuti dopo l'aggiornamento li tiene.
        let mut s = st.get(&dnp).unwrap().clone();
        s.policy.idle_release_alone = Some(Dur::mins(10));
        st.set(dnp.clone(), s).unwrap();
        let mut st = SettingsStore::open(dir.path()).unwrap();
        assert_eq!(st.get_or_create(&dnp, DeviceKind::Printer).unwrap().policy.idle_release_alone, Some(Dur::mins(10)));
    }

    #[test]
    fn missing_fields_take_defaults() {
        let s: DeviceSettings = serde_json::from_str(r#"{"mode":"shared","policy":{"request_grace":120}}"#).unwrap();
        assert_eq!(s.mode, Mode::AutoShare);
        assert_eq!(s.policy.request_grace, Dur::secs(120));
        assert_eq!(s.policy.heartbeat_timeout, Dur::secs(15));
    }
}
