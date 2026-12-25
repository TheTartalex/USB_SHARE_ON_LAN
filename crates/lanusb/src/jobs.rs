//! **Coda lavori AutoShare** sul principale: scansioni e stampe mandate
//! dalle postazioni, eseguite una alla volta per dispositivo, in ordine
//! equo (vedi `lanusb_core::autoshare::jobs`).
//!
//! * Scansione: la postazione sceglie le impostazioni; quando tocca a lei
//!   il principale chiede di posizionare l'originale (il dispositivo resta
//!   riservato a lei), poi scansiona e tiene il file finché non lo scarica.
//! * Stampa: la postazione manda il file con le impostazioni (o un preset
//!   del principale); il lavoro resta "in corso" finché la stampante non
//!   l'ha finito, così la coda è davvero una alla volta.

use lanusb_core::autoshare::jobs::{JobBook, JobId, JobState};
use lanusb_core::autoshare::print::{PrintSettings, PrintSink};
use lanusb_core::autoshare::scan::{ScanBackend, ScanCaps, ScanFormat, ScanSettings, ScanSource, ScanTarget};
use lanusb_core::model::{DeviceKey, Priority};
use lanusb_core::time::Millis;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Massimo per un file da stampare.
pub const MAX_PRINT_BYTES: usize = 256 * 1024 * 1024;
/// Una stampa che non finisce entro questo tempo viene data per conclusa
/// (la coda non resta bloccata per sempre da un lavoro di sistema perso).
const PRINT_WATCH_LIMIT: Duration = Duration::from_secs(30 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobKind {
    Scan,
    Print,
}

#[derive(Debug, Clone)]
pub enum JobSpec {
    Scan(ScanSettings),
    Print { file: PathBuf, name: String, settings: PrintSettings },
}

/// Un lavoro come lo vedono postazioni e interfaccia.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobView {
    pub id: JobId,
    pub device: String,
    pub device_name: String,
    pub kind: JobKind,
    pub client: String,
    pub title: String,
    #[serde(flatten)]
    pub state: JobState,
    /// Posizione in coda (1 = prossimo).
    pub position: Option<usize>,
    pub needs_confirm: bool,
    /// Scansione pronta da scaricare.
    pub has_result: bool,
    pub result_name: Option<String>,
    /// Nomi dei file, quando sono più di uno (foto separate).
    #[serde(default)]
    pub files: Vec<String>,
    /// Perché il lavoro non va avanti (dalla coda di stampa del sistema).
    #[serde(default)]
    pub note: Option<String>,
    /// Bloccato: lo può annullare anche un altro client, così la coda riparte.
    #[serde(default)]
    pub blocked: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScanRequest {
    pub client: String,
    pub settings: ScanSettings,
}

/// Dati del dispositivo che servono per eseguire i lavori.
#[derive(Debug, Clone)]
pub struct JobDevice {
    pub key: DeviceKey,
    pub name: String,
    pub busid: String,
    pub scanner_id: Option<String>,
    pub printer_queue: Option<String>,
    pub print_presets: BTreeMap<String, PrintSettings>,
    /// Prestato in USB fisico a una postazione: i lavori aspettano.
    pub paused: bool,
}

struct Entry {
    book: JobBook<JobSpec>,
    name: String,
}

/// Capacità di uno scanner e quando sono state chieste.
type CachedCaps = (std::time::Instant, ScanCaps);

pub struct JobsService {
    dir: PathBuf,
    scanner: Arc<dyn ScanBackend>,
    sink: Arc<dyn PrintSink>,
    /// Una coda per funzione: su una multifunzione stampa e scansione vanno
    /// avanti insieme, ognuna un lavoro alla volta.
    books: Mutex<HashMap<(DeviceKey, JobKind), Entry>>,
    /// Lavoro → (dispositivo, file del risultato; più di uno per le foto separate).
    results: Mutex<HashMap<JobId, (DeviceKey, Vec<PathBuf>)>>,
    /// Capacità degli scanner: (dispositivo, scanner scelto) → quando e quali.
    caps: Mutex<HashMap<(DeviceKey, Option<String>), CachedCaps>>,
    /// Formati di carta: coda → quando e quali.
    papers: Mutex<HashMap<String, (std::time::Instant, lanusb_core::autoshare::print::PrintCaps)>>,
    /// Uno scanner alla volta viene interrogato (i driver non amano due domande insieme).
    asking: Mutex<()>,
    /// Stampe in corso ferme nella coda di sistema: lavoro → motivo.
    notes: Mutex<HashMap<JobId, String>>,
    pub changed: tokio::sync::Notify,
    /// Stampe tenute per rifarle.
    pub reprints: crate::reprint::Reprints,
}

#[derive(Debug, thiserror::Error)]
pub enum JobsError {
    #[error("{0}")]
    Invalid(String),
    #[error("{}", lanusb_core::tr!("lavoro sconosciuto", "unknown job"))]
    Unknown,
    #[error(transparent)]
    Job(#[from] lanusb_core::autoshare::jobs::JobError),
    #[error("{}", lanusb_core::tr!(format!("file non salvato: {0}", .0), format!("file not saved: {0}", .0)))]
    Io(#[from] std::io::Error),
}

impl JobsService {
    pub fn new(data_dir: &Path, scanner: Arc<dyn ScanBackend>, sink: Arc<dyn PrintSink>) -> std::io::Result<Self> {
        let dir = data_dir.join("jobs");
        // File di lavori di una sessione precedente: non più raggiungibili.
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        Ok(Self { dir, scanner, sink, books: Mutex::new(HashMap::new()), results: Mutex::new(HashMap::new()), notes: Mutex::new(HashMap::new()), caps: Mutex::new(HashMap::new()), papers: Mutex::new(HashMap::new()), asking: Mutex::new(()), changed: tokio::sync::Notify::new(), reprints: crate::reprint::Reprints::open(data_dir) })
    }

    fn view(&self, key: &DeviceKey, e: &Entry, id: JobId) -> Option<JobView> {
        let j = e.book.get(id)?;
        let (kind, title) = match &j.spec {
            JobSpec::Scan(s) => (JobKind::Scan, if s.preview { lanusb_core::tr!("Anteprima", "Preview").to_string() } else if s.split { lanusb_core::tr!(format!("Foto separate {} dpi", s.dpi), format!("Separate photos {} dpi", s.dpi)) } else { lanusb_core::tr!(format!("Scansione {} dpi", s.effective().dpi), format!("Scan {} dpi", s.effective().dpi)) }),
            JobSpec::Print { name, settings, .. } => (JobKind::Print, format!("{name} ×{}", settings.copies)),
        };
        let result = self.results.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&id).map(|(_, p)| p.clone());
        let names: Vec<String> = result.iter().flatten().filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).collect();
        let note = if j.state == JobState::Running { self.notes.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&id).cloned() } else { None };
        Some(JobView {
            id,
            device: key.0.clone(),
            device_name: e.name.clone(),
            kind,
            client: j.client.clone(),
            title,
            state: j.state.clone(),
            position: e.book.position(id),
            needs_confirm: j.needs_confirm,
            has_result: result.is_some(),
            result_name: if names.len() > 1 { Some(zip_name(id)) } else { names.first().cloned() },
            files: if names.len() > 1 { names } else { vec![] },
            blocked: note.is_some(),
            note,
        })
    }

    pub fn scan(&self, dev: &JobDevice, client: &str, priority: Priority, settings: ScanSettings, now: Millis) -> Result<JobView, JobsError> {
        settings.validate().map_err(JobsError::Invalid)?;
        // Piano e trasparenti: serve mettere l'originale. Alimentatore:
        // i fogli si caricano prima di mandare il lavoro.
        let needs_confirm = settings.source != ScanSource::Feeder;
        let quick = settings.preview;
        let mut g = self.books.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let e = g.entry((dev.key.clone(), JobKind::Scan)).or_insert_with(|| Entry { book: JobBook::default(), name: dev.name.clone() });
        e.name = dev.name.clone();
        let id = e.book.submit(client, priority, quick, needs_confirm, JobSpec::Scan(settings), now);
        let v = self.view(&dev.key, e, id).expect("appena creato");
        drop(g);
        self.changed.notify_waiters();
        Ok(v)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn print(&self, dev: &JobDevice, client: &str, priority: Priority, name: &str, settings: PrintSettings, data: &[u8], now: Millis) -> Result<JobView, JobsError> {
        if dev.printer_queue.is_none() {
            return Err(JobsError::Invalid(lanusb_core::tr!("su questo server manca la coda di stampa del dispositivo (impostazioni → coda di stampa)", "this server is missing the device's print queue (settings → print queue)").into()));
        }
        let resolved = settings.resolve(&dev.print_presets).map_err(JobsError::Invalid)?;
        resolved.validate().map_err(JobsError::Invalid)?;
        if data.is_empty() {
            return Err(JobsError::Invalid(lanusb_core::tr!("file vuoto", "empty file").into()));
        }
        let safe = safe_name(name);
        let file = self.dir.join(format!("{}-{safe}", uuid::Uuid::new_v4()));
        std::fs::write(&file, data)?;
        let mut g = self.books.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let e = g.entry((dev.key.clone(), JobKind::Print)).or_insert_with(|| Entry { book: JobBook::default(), name: dev.name.clone() });
        e.name = dev.name.clone();
        let id = e.book.submit(client, priority, false, false, JobSpec::Print { file, name: safe, settings: resolved }, now);
        let v = self.view(&dev.key, e, id).expect("appena creato");
        drop(g);
        self.changed.notify_waiters();
        Ok(v)
    }

    /// Lavori del dispositivo, di tutte le funzioni: in corso, in coda, poi
    /// i finiti dal più recente.
    pub fn list(&self, key: &DeviceKey) -> Vec<JobView> {
        let g = self.books.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        // (in corso / in coda / finito, più recente prima, ordine della coda)
        type Order = (u8, std::cmp::Reverse<Option<Millis>>, usize);
        let mut all: Vec<(Order, JobView)> = Vec::new();
        for kind in [JobKind::Scan, JobKind::Print] {
            let Some(e) = g.get(&(key.clone(), kind)) else { continue };
            for (i, j) in e.book.listing().into_iter().enumerate() {
                let rank = if j.state == JobState::Running { 0 } else if j.state.is_finished() { 2 } else { 1 };
                if let Some(v) = self.view(key, e, j.id) {
                    all.push(((rank, std::cmp::Reverse(j.finished), i), v));
                }
            }
        }
        all.sort_by_key(|(k, _)| *k);
        all.into_iter().map(|(_, v)| v).collect()
    }

    pub fn get(&self, id: JobId) -> Option<JobView> {
        let g = self.books.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        g.iter().find_map(|((k, _), e)| e.book.get(id).and_then(|_| self.view(k, e, id)))
    }

    /// `by = None`: operatore del principale.
    pub fn confirm(&self, id: JobId, by: Option<&str>) -> Result<(), JobsError> {
        let mut g = self.books.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let e = g.values_mut().find(|e| e.book.get(id).is_some()).ok_or(JobsError::Unknown)?;
        e.book.confirm(id, by)?;
        drop(g);
        self.changed.notify_waiters();
        Ok(())
    }

    /// Annulla un lavoro: in attesa, o anche in corso (una stampa in corso
    /// viene tolta pure dalla coda di sistema). Un lavoro bloccato lo può
    /// annullare qualsiasi client.
    pub fn cancel(&self, id: JobId, by: Option<&str>, now: Millis) -> Result<(), JobsError> {
        let blocked = self.notes.lock().unwrap_or_else(std::sync::PoisonError::into_inner).contains_key(&id);
        let mut g = self.books.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let e = g.values_mut().find(|e| e.book.get(id).is_some()).ok_or(JobsError::Unknown)?;
        let was_running = e.book.get(id).is_some_and(|j| j.state == JobState::Running);
        e.book.cancel(id, by, blocked, now)?;
        if let Some(j) = e.book.get(id) {
            tracing::info!("lavoro {} di {} annullato da {}{}", id.0, j.client, by.unwrap_or("operatore del server"), if blocked { " (era bloccato)" } else { "" });
        }
        // Il file di una stampa in corso lo toglie chi la esegue.
        if let (false, Some(JobSpec::Print { file, .. })) = (was_running, e.book.get(id).map(|j| &j.spec)) {
            let _ = std::fs::remove_file(file);
        }
        drop(g);
        self.changed.notify_waiters();
        Ok(())
    }

    /// File del risultato, solo per chi ha mandato il lavoro (o l'operatore).
    pub fn result(&self, id: JobId, by: Option<&str>) -> Result<(PathBuf, &'static str), JobsError> {
        self.results(id, by)?.into_iter().next().ok_or(JobsError::Unknown)
    }

    /// Tutti i file del risultato (più di uno per le foto separate).
    pub fn results(&self, id: JobId, by: Option<&str>) -> Result<Vec<(PathBuf, &'static str)>, JobsError> {
        let owner = self.get(id).ok_or(JobsError::Unknown)?.client;
        if by.is_some_and(|c| c != owner) {
            return Err(JobsError::Job(lanusb_core::autoshare::jobs::JobError::NotOwner));
        }
        let paths = self.results.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&id).map(|(_, p)| p.clone()).ok_or(JobsError::Unknown)?;
        let mime = |path: &Path| match path.extension().and_then(|e| e.to_str()).unwrap_or("") {
            "png" => "image/png",
            "jpg" => "image/jpeg",
            "pdf" => "application/pdf",
            "tiff" => "image/tiff",
            _ => "application/octet-stream",
        };
        Ok(paths.into_iter().map(|p| (p.clone(), mime(&p))).collect())
    }

    /// Che cosa sa fare davvero lo scanner. La prima volta si chiede al
    /// driver (bloccante, anche qualche secondo), poi si ricorda; mentre
    /// scansiona non lo si disturba e si danno valori prudenti.
    pub fn scan_caps(&self, dev: &JobDevice) -> ScanCaps {
        let key = (dev.key.clone(), dev.scanner_id.clone());
        let cached = || {
            let c = self.caps.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            // Un'interrogazione non riuscita si ripete dopo due minuti.
            c.get(&key).filter(|(at, c)| at.elapsed() < Duration::from_secs(if c.known { 24 * 3600 } else { 120 })).map(|(_, c)| c.clone())
        };
        if let Some(c) = cached() {
            return c;
        }
        let _one = self.asking.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(c) = cached() {
            return c;
        }
        let running = self.books.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&(dev.key.clone(), JobKind::Scan)).is_some_and(|e| e.book.listing().iter().any(|j| j.state == JobState::Running));
        if running || dev.paused {
            return ScanCaps::default();
        }
        let target = ScanTarget { description: dev.name.clone(), busid: dev.busid.clone(), scanner_id: dev.scanner_id.clone() };
        let c = self.scanner.capabilities(&target).unwrap_or_else(|e| {
            tracing::info!("scanner {}: capacità non lette ({e}), valori prudenti", dev.name);
            ScanCaps::default()
        });
        if c.known {
            tracing::info!("scanner {}: fino a {} dpi, {:.0}×{:.0} mm{}", dev.name, c.max_dpi(), c.width_mm, c.height_mm, if c.deep { ", 16 bit" } else { "" });
        }
        self.caps.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(key, (std::time::Instant::now(), c.clone()));
        c
    }

    /// Formati di carta della stampante, chiesti al driver (in memoria per
    /// dieci minuti: la carta si cambia di rado).
    pub fn print_caps(&self, queue: &str) -> lanusb_core::autoshare::print::PrintCaps {
        if let Some((at, c)) = self.papers.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(queue) {
            if at.elapsed() < Duration::from_secs(if c.known { 600 } else { 30 }) {
                return c.clone();
            }
        }
        let c = self.sink.capabilities(queue).unwrap_or_else(|e| {
            tracing::info!("stampante «{queue}»: formati non letti ({e})");
            Default::default()
        });
        self.papers.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(queue.to_string(), (std::time::Instant::now(), c.clone()));
        c
    }

    /// Scansione con più foto sul vetro: una sola passata in PNG, poi le foto
    /// si trovano, si raddrizzano e si salvano una per una.
    fn scan_photos(&self, target: &ScanTarget, eff: &ScanSettings, id: JobId) -> Result<Vec<PathBuf>, String> {
        let whole = self.dir.join(format!("{}.png", id.0));
        // PDF e JPEG sono a 8 bit: inutile leggerne 16.
        let bits = if matches!(eff.format, ScanFormat::Jpeg | ScanFormat::Pdf) { 8 } else { eff.bit_depth };
        let raw = ScanSettings { split: false, format: ScanFormat::Png, bit_depth: bits, ..eff.clone() };
        let r = self.scanner.scan(target, &raw, &whole).map_err(|e| e.to_string()).and_then(|()| {
            let stem = format!("{}-{}", lanusb_core::tr!("foto", "photo"), &id.0.simple().to_string()[..8]);
            crate::photos::split(&whole, eff.dpi, eff.format, &self.dir, &stem).map_err(|e| lanusb_core::tr!(format!("foto non separate: {e}"), format!("photos not separated: {e}")))
        });
        let _ = std::fs::remove_file(&whole);
        let (files, found) = r?;
        tracing::info!("scansione {}: {found} foto trovate sul vetro", id.0);
        Ok(files)
    }

    /// Tutti i fogli dell'alimentatore. Un solo PDF, oppure un file per
    /// facciata; le pagine bianche si scartano se chiesto.
    fn scan_feeder(&self, target: &ScanTarget, eff: &ScanSettings, id: JobId) -> Result<Vec<PathBuf>, String> {
        let stem = format!("{}-{}", lanusb_core::tr!("pagina", "page"), &id.0.simple().to_string()[..8]);
        let pdf = eff.format == ScanFormat::Pdf;
        let raw = if pdf { ScanSettings { format: ScanFormat::Jpeg, bit_depth: eff.bit_depth.min(8), ..eff.clone() } } else { eff.clone() };
        let mut pages = self.scanner.scan_all(target, &raw, &self.dir, &stem).map_err(|e| e.to_string())?;
        let all = pages.len();
        if eff.skip_blank && all > 1 {
            pages.retain(|p| {
                let blank = std::fs::read(p).ok().and_then(|b| blank_page(&b)).unwrap_or(false);
                if blank {
                    let _ = std::fs::remove_file(p);
                }
                !blank
            });
            if pages.is_empty() {
                return Err(lanusb_core::tr!("tutte le pagine sono bianche", "all the pages are blank").into());
            }
        }
        tracing::info!("scansione {}: {all} pagine dall'alimentatore, {} tenute", id.0, pages.len());
        if !pdf {
            return Ok(pages);
        }
        let out = self.dir.join(format!("{}.pdf", id.0));
        let r = std::fs::File::create(&out).and_then(|f| {
            let mut f = std::io::BufWriter::new(f);
            lanusb_core::autoshare::pdf::write_jpegs(&mut f, pages.len(), eff.dpi, |n| std::fs::read(&pages[n]))?;
            std::io::Write::flush(&mut f)
        });
        for p in &pages {
            let _ = std::fs::remove_file(p);
        }
        r.map(|()| vec![out]).map_err(|e| lanusb_core::tr!(format!("PDF non creato: {e}"), format!("PDF not created: {e}")))
    }

    /// Un giro del lavoratore: per ogni dispositivo libero avvia il
    /// prossimo lavoro. Restituisce i lavori avviati (da eseguire fuori dal
    /// lucchetto).
    pub fn start_ready(&self, devices: &[JobDevice], now: Millis) -> Vec<(JobDevice, JobId, JobSpec)> {
        let mut out = Vec::new();
        let mut g = self.books.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        for ((key, _), e) in g.iter_mut() {
            let Some(dev) = devices.iter().find(|d| &d.key == key) else {
                // Dispositivo scollegato o non più in AutoShare: i lavori aspettano.
                continue;
            };
            if let Some(id) = e.book.next_runnable(now, dev.paused) {
                e.book.start(id, now);
                let spec = e.book.get(id).expect("c'è").spec.clone();
                out.push((dev.clone(), id, spec));
            }
        }
        out
    }

    /// Esegue un lavoro (bloccante: scanner e stampa sono lenti).
    pub fn execute(&self, dev: &JobDevice, id: JobId, spec: &JobSpec) -> Result<Vec<PathBuf>, String> {
        match spec {
            JobSpec::Scan(s) => {
                let eff = s.effective();
                let out = self.dir.join(format!("{}.{}", id.0, eff.format.ext()));
                let target = ScanTarget { description: dev.name.clone(), busid: dev.busid.clone(), scanner_id: dev.scanner_id.clone() };
                if eff.split {
                    return self.scan_photos(&target, &eff, id);
                }
                if eff.source == ScanSource::Feeder && !eff.preview {
                    return self.scan_feeder(&target, &eff, id);
                }
                self.scanner.scan(&target, &eff, &out).map_err(|e| e.to_string())?;
                if !out.exists() {
                    return Err(lanusb_core::tr!("lo scanner non ha prodotto il file", "the scanner did not produce the file").into());
                }
                Ok(vec![out])
            }
            JobSpec::Print { file, name, settings } => {
                let queue = dev.printer_queue.clone().ok_or(lanusb_core::tr!("coda di stampa non impostata", "print queue not set"))?;
                // Nome del documento unico: serve a seguirlo nella coda di sistema.
                let title = format!("LanUSB {} {name}", &id.0.simple().to_string()[..8]);
                // CUPS non guarda orientamento e profilo colore delle foto.
                let ready = if cfg!(windows) { None } else { crate::photo_prep::for_cups(file) };
                let r = self.sink.submit(&queue, ready.as_deref().unwrap_or(file), &title, settings).map_err(|e| e.to_string());
                let r = r.and_then(|job_ref| self.watch_print(id, &queue, &job_ref));
                self.notes.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&id);
                let _ = ready.map(std::fs::remove_file);
                let client = self.get(id).filter(|j| j.state != JobState::Cancelled).map(|j| j.client);
                let kept = client.is_some_and(|client| {
                    self.reprints.keep(file, crate::reprint::Print { id: id.0, at: crate::reprint::now_ms(), device: dev.key.0.clone(), device_name: dev.name.clone(), client, name: name.clone(), settings: settings.clone(), size: 0, ok: r.is_ok(), times: 1 })
                });
                if !kept {
                    let _ = std::fs::remove_file(file);
                }
                r.map(|_| vec![])
            }
        }
    }

    fn cancelled(&self, id: JobId) -> bool {
        let g = self.books.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        g.values().any(|e| e.book.get(id).is_some_and(|j| j.state == JobState::Cancelled))
    }

    /// Segue la stampa nella coda di sistema finché non è finita. Se si
    /// ferma (carta finita, stampante spenta…) il motivo si vede nella coda
    /// AutoShare e chiunque la può annullare; annullata, si toglie anche
    /// dalla coda di sistema.
    fn watch_print(&self, id: JobId, queue: &str, job_ref: &str) -> Result<(), String> {
        let start = std::time::Instant::now();
        loop {
            if self.cancelled(id) {
                tracing::info!("stampa {job_ref} annullata: tolta dalla coda «{queue}»");
                return self.sink.remove(queue, job_ref).map_err(|e| e.to_string());
            }
            match self.sink.is_done(queue, job_ref) {
                Ok(true) => return Ok(()),
                Ok(false) => {}
                Err(e) => return Err(e.to_string()),
            }
            let problem = self.sink.problem(queue, job_ref).unwrap_or(None);
            let changed = {
                let mut n = self.notes.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                let before = n.get(&id).cloned();
                match &problem {
                    Some(p) => n.insert(id, p.clone()),
                    None => n.remove(&id),
                };
                before != problem
            };
            if changed {
                match &problem {
                    Some(p) => tracing::warn!("stampa {job_ref} ferma nella coda «{queue}»: {p}"),
                    None => tracing::info!("stampa {job_ref} di nuovo in corso"),
                }
                self.changed.notify_waiters();
            }
            if start.elapsed() >= PRINT_WATCH_LIMIT && problem.is_none() {
                tracing::warn!("stampa {job_ref} ancora in coda dopo 30 minuti: la coda AutoShare prosegue");
                return Ok(());
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    }

    pub fn finish(&self, key: &DeviceKey, id: JobId, r: Result<Vec<PathBuf>, String>, now: Millis) {
        let mut g = self.books.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(e) = g.iter_mut().find(|((k, _), e)| k == key && e.book.get(id).is_some()).map(|(_, e)| e) else { return };
        match r {
            Ok(p) if !p.is_empty() => {
                self.results.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(id, (key.clone(), p));
                e.book.finish(id, Ok(()), now);
            }
            Ok(_) => e.book.finish(id, Ok(()), now),
            Err(err) => {
                tracing::warn!("lavoro {} su {}: {err}", id.0, e.name);
                e.book.finish(id, Err(err), now);
            }
        }
        // File dei lavori usciti dalla cronologia.
        let alive: std::collections::HashSet<JobId> = g.values().flat_map(|e| e.book.ids()).collect();
        self.results.lock().unwrap_or_else(std::sync::PoisonError::into_inner).retain(|id, (_, p)| {
            let keep = alive.contains(id);
            if !keep {
                p.iter().for_each(|p| drop(std::fs::remove_file(p)));
            }
            keep
        });
        drop(g);
        self.changed.notify_waiters();
    }

    /// Stampe AutoShare (anche finite di recente), per riconoscerle nella
    /// coda di sistema: (prime 8 cifre del numero, numero, client).
    pub fn print_refs(&self) -> crate::printq::AutoShareJobs {
        let g = self.books.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        g.iter()
            .filter(|((_, kind), _)| *kind == JobKind::Print)
            .flat_map(|(_, e)| e.book.listing().into_iter().map(|j| (j.id.0.simple().to_string()[..8].to_string(), j.id, j.client.clone())))
            .collect()
    }

    /// Ci sono lavori in attesa o in corso (il principale non si aggiorna).
    pub fn busy(&self) -> bool {
        self.books.lock().unwrap_or_else(std::sync::PoisonError::into_inner).values().any(|e| e.book.active_count() > 0)
    }
}

/// Una pagina bianca: quasi nessun punto più scuro della carta. Si guarda un
/// punto ogni otto e si salta il bordo (ombre e fori). `None` se non si legge.
pub fn blank_page(jpg: &[u8]) -> Option<bool> {
    let mut d = jpeg_decoder::Decoder::new(jpg);
    // Un ottavo della misura: basta e costa poco.
    let (w, h, _) = lanusb_core::autoshare::pdf::jpeg_info(jpg)?;
    d.read_info().ok()?;
    d.scale((w / 8).max(1) as u16, (h / 8).max(1) as u16).ok()?;
    let px = d.decode().ok()?;
    let i = d.info()?;
    let n = match i.pixel_format {
        jpeg_decoder::PixelFormat::L8 => 1,
        jpeg_decoder::PixelFormat::RGB24 => 3,
        _ => return None,
    };
    let (w, h) = (usize::from(i.width), usize::from(i.height));
    let (mx, my) = (w / 25, h / 25);
    let mut hist = [0usize; 256];
    for y in my..h - my {
        for x in mx..w - mx {
            // Il canale più scuro: vede anche il testo colorato.
            let p = &px[(y * w + x) * n..][..n];
            hist[usize::from(*p.iter().min()?)] += 1;
        }
    }
    let total: usize = hist.iter().sum();
    // Tono della carta: la mediana. Scuro: 45 livelli sotto.
    let mut c = 0;
    let paper = hist.iter().position(|v| { c += v; c * 2 >= total })?;
    let dark: usize = hist[..paper.saturating_sub(45)].iter().sum();
    Some(paper > 120 && dark * 2000 < total)
}

/// Archivio con tutte le foto di una scansione.
pub fn zip_name(id: JobId) -> String {
    format!("{}-{}.zip", lanusb_core::tr!("foto", "photos"), &id.0.simple().to_string()[..8])
}

/// Nome di file innocuo (niente percorsi né caratteri strani).
pub fn safe_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let s: String = base.chars().map(|c| if c.is_alphanumeric() || " ._-()".contains(c) { c } else { '_' }).take(100).collect();
    let s = s.trim_matches(['.', ' ']).to_string();
    if s.is_empty() {
        "documento".into()
    } else {
        s
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn safe_names() {
        assert_eq!(super::safe_name("../../etc/passwd"), "passwd");
        assert_eq!(super::safe_name(r"C:\Foto\IMG 01.jpg"), "IMG 01.jpg");
        assert_eq!(super::safe_name("..."), "documento");
        assert_eq!(super::safe_name("a<b>.png"), "a_b_.png");
    }
}
