//! **Coda di stampa del sistema** vista dalle postazioni (dalla 0.4.2).
//!
//! Le stampe arrivano nella coda di Windows (o CUPS) del server da più
//! strade: la coda AutoShare, «Stampa immagini» aperta da una postazione, i
//! programmi del server. Se un lavoro si ferma (stampante scollegata, carta
//! finita, driver bloccato) tutti quelli dietro aspettano, e dalla finestra
//! di Windows un utente non può togliere il lavoro di un altro.
//!
//! Qui LanUSB, che gira come servizio con i diritti per farlo:
//!
//! * mostra la coda con proprietario (la postazione, quando si sa), stato e
//!   motivo del blocco;
//! * lascia eliminare un lavoro a chi l'ha mandato, all'operatore del server
//!   e, se il lavoro è bloccato, a qualsiasi postazione;
//! * «Sblocca»: riprende la coda in pausa, fa ripartire i lavori fermi per un
//!   errore passato e toglie a forza quelli rimasti «in eliminazione»;
//! * da solo, quando la stampante è di nuovo collegata, fa ripartire i
//!   lavori rimasti in errore che non avevano ancora stampato nulla.

use lanusb_core::autoshare::jobs::JobId;
use lanusb_core::spooler::{job_problem, JobProblem, SysJob};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Un lavoro «in eliminazione» da più di così è bloccato: serve lo sblocco.
pub const STUCK_DELETING: Duration = Duration::from_secs(30);
/// Un lavoro in errore si fa ripartire solo se l'errore dura almeno così
/// (non si insegue un errore di passaggio).
pub const RESTART_AFTER: Duration = Duration::from_secs(30);
/// Tra un tentativo e l'altro.
pub const RESTART_EVERY: Duration = Duration::from_secs(120);
/// Tentativi automatici per lavoro.
pub const RESTART_TRIES: u32 = 3;
/// Per quanto si ricorda chi ha aperto «Stampa immagini» per un file.
const WIZARD_MEMORY: Duration = Duration::from_secs(6 * 3600);

/// Code che LanUSB ha messo in pausa per un prestito in USB fisico, scritte
/// anche su disco: se il PC si riavvia durante il prestito, al nuovo avvio si
/// riprendono.
pub struct PausedQueues {
    path: std::path::PathBuf,
    now: std::collections::BTreeSet<String>,
    /// Rimaste dall'avvio precedente, con i tentativi falliti.
    left: std::collections::BTreeMap<String, u32>,
}

impl PausedQueues {
    /// All'avvio del PC la coda di stampa può non essere ancora pronta.
    const TRIES: u32 = 60;

    pub fn open(dir: &std::path::Path) -> Self {
        let path = dir.join("code-in-pausa.json");
        let now: std::collections::BTreeSet<String> = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Self { path, left: now.iter().map(|q| (q.clone(), 0)).collect(), now }
    }

    pub fn leftover(&self) -> Vec<String> {
        self.left.keys().cloned().collect()
    }

    pub fn is_leftover(&self, q: &str) -> bool {
        self.left.contains_key(q)
    }

    /// In pausa per un prestito di adesso: la ripresa arriva alla sua fine.
    pub fn add(&mut self, q: &str) {
        self.left.remove(q);
        self.now.insert(q.to_string());
        self.save();
    }

    pub fn remove(&mut self, q: &str) {
        self.left.remove(q);
        self.now.remove(q);
        self.save();
    }

    /// Ripresa non riuscita: `true` quando si smette di provare fino al
    /// prossimo avvio.
    pub fn failed(&mut self, q: &str) -> bool {
        let Some(n) = self.left.get_mut(q) else { return false };
        *n += 1;
        let stop = *n >= Self::TRIES;
        if stop {
            self.left.remove(q);
        }
        stop
    }

    fn save(&self) {
        let r = serde_json::to_vec(&self.now).map_err(std::io::Error::other).and_then(|b| {
            let tmp = self.path.with_extension("tmp");
            std::fs::write(&tmp, b)?;
            std::fs::rename(&tmp, &self.path)
        });
        if let Err(e) = r {
            tracing::warn!("elenco delle code in pausa non salvato: {e}");
        }
    }
}

/// Memoria del server sulle code: da quando un lavoro è fermo, tentativi di
/// ripartenza, chi ha aperto «Stampa immagini» per quale file.
#[derive(Default)]
pub struct Watch {
    problem_since: HashMap<(String, u32), (JobProblem, Instant)>,
    restarts: HashMap<(String, u32), (u32, Instant)>,
    wizard: Vec<(String, String, Instant)>,
}

impl Watch {
    /// Una postazione ha aperto «Stampa immagini» per il file `name`.
    pub fn wizard_opened(&mut self, name: &str, client: &str) {
        self.wizard.retain(|(_, _, t)| t.elapsed() < WIZARD_MEMORY);
        self.wizard.push((name.to_string(), client.to_string(), Instant::now()));
    }

    /// Chi ha mandato il documento, se lo si sa: «Stampa immagini» usa il
    /// nome del file (a volte con un prefisso), il più recente vince.
    fn wizard_client(&self, document: &str) -> Option<String> {
        let d = document.to_lowercase();
        self.wizard.iter().rev().find(|(n, _, t)| t.elapsed() < WIZARD_MEMORY && !n.is_empty() && d.contains(&n.to_lowercase())).map(|(_, c, _)| c.clone())
    }

    /// Aggiorna da quando ogni lavoro della coda è fermo, e dimentica i
    /// lavori spariti.
    fn observe(&mut self, queue: &str, jobs: &[(u32, Option<JobProblem>)]) {
        let now = Instant::now();
        for (id, p) in jobs {
            let k = (queue.to_string(), *id);
            match p {
                Some(p) => {
                    let e = self.problem_since.entry(k).or_insert((*p, now));
                    if e.0 != *p {
                        *e = (*p, now);
                    }
                }
                None => {
                    self.problem_since.remove(&k);
                }
            }
        }
        let alive = |(q, id): &(String, u32)| q != queue || jobs.iter().any(|(j, _)| j == id);
        self.problem_since.retain(|k, _| alive(k));
        self.restarts.retain(|k, _| alive(k));
    }

    fn stuck_for(&self, queue: &str, id: u32) -> Option<Duration> {
        self.problem_since.get(&(queue.to_string(), id)).map(|(_, t)| t.elapsed())
    }
}

/// Un lavoro come lo vede una postazione.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QueueJob {
    pub id: u32,
    pub document: String,
    /// Utente del sistema del server.
    pub owner: String,
    /// Postazione che l'ha mandato, se si sa.
    pub client: Option<String>,
    /// Lavoro della coda AutoShare corrispondente.
    pub lanusb_job: Option<JobId>,
    pub problem: Option<JobProblem>,
    /// Motivo leggibile (con il testo del driver, se c'è).
    pub problem_text: Option<String>,
    /// «In eliminazione» da troppo tempo: solo «Sblocca» lo toglie.
    pub stuck: bool,
    pub printing: bool,
    pub position: u32,
    pub pages_printed: u32,
    pub total_pages: u32,
    /// Secondi dall'invio, se noti.
    pub age_secs: Option<i64>,
    /// La postazione che chiede lo può eliminare.
    pub can_delete: bool,
}

/// La coda di stampa del sistema per un dispositivo.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct QueueView {
    pub queue: String,
    pub device_name: String,
    /// In prestito in USB fisico: la coda è in pausa apposta.
    pub loaned: bool,
    /// Coda in pausa (non per il prestito).
    pub paused: bool,
    pub jobs: Vec<QueueJob>,
    /// Qualcosa ferma la coda.
    pub blocked: bool,
    /// Cosa la ferma, in breve.
    pub reason: Option<String>,
    /// La postazione che chiede può usare «Sblocca».
    pub can_unblock: bool,
}

/// Prime 8 cifre del numero del lavoro AutoShare nel nome del documento
/// («LanUSB 1a2b3c4d foto.jpg», vedi `jobs::JobsService::execute`).
pub fn autoshare_prefix(document: &str) -> Option<&str> {
    let rest = document.strip_prefix("LanUSB ")?;
    let p = rest.get(..8)?;
    (p.chars().all(|c| c.is_ascii_hexdigit()) && rest.as_bytes().get(8) == Some(&b' ')).then_some(p)
}

/// Lavori AutoShare in corso o in attesa: (prime 8 cifre, numero, client).
pub type AutoShareJobs = Vec<(String, JobId, String)>;

pub struct ViewInput<'a> {
    pub queue: &'a str,
    pub device_name: &'a str,
    pub jobs: Vec<SysJob>,
    /// Secondi Unix adesso.
    pub now: i64,
    /// Chi chiede: None = operatore del server.
    pub by: Option<&'a str>,
    pub autoshare: &'a AutoShareJobs,
    pub loaned: bool,
    pub queue_paused: bool,
}

/// Costruisce la vista della coda e aggiorna la memoria dei blocchi.
pub fn view(w: &mut Watch, i: ViewInput<'_>) -> QueueView {
    let problems: Vec<(u32, Option<JobProblem>)> = i.jobs.iter().map(|j| (j.id, job_problem(j, i.now))).collect();
    w.observe(i.queue, &problems);
    let mut jobs = Vec::with_capacity(i.jobs.len());
    for (j, (_, problem)) in i.jobs.iter().zip(problems) {
        let auto = autoshare_prefix(&j.document).and_then(|p| i.autoshare.iter().find(|(pre, _, _)| pre == p));
        let client = auto.map(|(_, _, c)| c.clone()).or_else(|| w.wizard_client(&j.document));
        let stuck = problem == Some(JobProblem::Deleting) && w.stuck_for(i.queue, j.id).is_some_and(|d| d >= STUCK_DELETING);
        // Appena chiesta l'eliminazione non è ancora un blocco.
        let blocking = problem.is_some_and(|p| p != JobProblem::Deleting) || stuck;
        let mine = match i.by {
            None => true,
            Some(b) => client.as_deref() == Some(b),
        };
        let problem_text = problem.map(|p| {
            let extra = j.status_text.trim();
            if extra.is_empty() {
                p.text().to_string()
            } else {
                format!("{} ({extra})", p.text())
            }
        });
        jobs.push(QueueJob {
            id: j.id,
            document: auto.map(|_| j.document.splitn(3, ' ').nth(2).unwrap_or_default().to_string()).unwrap_or_else(|| j.document.clone()),
            owner: j.owner.clone(),
            client,
            lanusb_job: auto.map(|(_, id, _)| *id),
            problem,
            problem_text,
            stuck,
            printing: j.status & lanusb_core::spooler::job_status::PRINTING != 0,
            position: j.position,
            pages_printed: j.pages_printed,
            total_pages: j.total_pages,
            age_secs: j.submitted.map(|t| (i.now - t).max(0)),
            can_delete: mine || blocking,
        });
    }
    let paused = i.queue_paused && !i.loaned;
    let first_block = jobs.iter().find(|j| j.stuck || j.problem.is_some_and(|p| p != JobProblem::Deleting));
    let blocked = paused || first_block.is_some();
    let reason = if paused {
        Some(lanusb_core::tr!("coda di stampa in pausa", "print queue paused").to_string())
    } else {
        first_block.map(|j| format!("{}: {}", j.document, if j.stuck { lanusb_core::tr!("bloccato in eliminazione", "stuck while deleting").to_string() } else { j.problem_text.clone().unwrap_or_default() }))
    };
    QueueView { queue: i.queue.to_string(), device_name: i.device_name.to_string(), loaned: i.loaned, paused, jobs, blocked, reason, can_unblock: blocked && !i.loaned }
}

/// Lavori da far ripartire da soli: fermi per un errore che passa (stampante
/// spenta o scollegata, errore) da almeno [`RESTART_AFTER`], senza pagine già
/// stampate (niente doppioni), con la stampante di nuovo collegata.
pub fn auto_restarts(w: &mut Watch, queue: &str, jobs: &[SysJob], now: i64, device_ready: bool) -> Vec<u32> {
    let problems: Vec<(u32, Option<JobProblem>)> = jobs.iter().map(|j| (j.id, job_problem(j, now))).collect();
    w.observe(queue, &problems);
    if !device_ready {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (j, (_, p)) in jobs.iter().zip(problems) {
        if !p.is_some_and(JobProblem::restartable) || j.pages_printed > 0 {
            continue;
        }
        if !w.stuck_for(queue, j.id).is_some_and(|d| d >= RESTART_AFTER) {
            continue;
        }
        let k = (queue.to_string(), j.id);
        // (Niente «adesso meno qualcosa»: appena acceso il PC non esiste.)
        let (tries, last) = w.restarts.get(&k).map_or((0, None), |(n, t)| (*n, Some(*t)));
        if tries >= RESTART_TRIES || last.is_some_and(|t| t.elapsed() < RESTART_EVERY) {
            continue;
        }
        w.restarts.insert(k, (tries + 1, Instant::now()));
        out.push(j.id);
    }
    out
}

/// Per le prove: finge che il problema del lavoro duri da `ago`.
#[doc(hidden)]
pub fn backdate(w: &mut Watch, queue: &str, id: u32, ago: Duration) {
    if let (Some(e), Some(t)) = (w.problem_since.get_mut(&(queue.to_string(), id)), Instant::now().checked_sub(ago)) {
        e.1 = t;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lanusb_core::spooler::job_status as st;

    const NOW: i64 = 1_800_000_000;

    fn job(id: u32, doc: &str, status: u32, position: u32) -> SysJob {
        SysJob { id, document: doc.into(), owner: "SYSTEM".into(), status, position, submitted: Some(NOW - 60), ..Default::default() }
    }

    fn input<'a>(jobs: Vec<SysJob>, by: Option<&'a str>, auto: &'a AutoShareJobs) -> ViewInput<'a> {
        ViewInput { queue: "EPSON SL-D800", device_name: "SL-D800", jobs, now: NOW, by, autoshare: auto, loaned: false, queue_paused: false }
    }

    #[test]
    fn prefix_of_autoshare_documents() {
        assert_eq!(autoshare_prefix("LanUSB 1a2b3c4d foto.jpg"), Some("1a2b3c4d"));
        assert_eq!(autoshare_prefix("LanUSB 1a2b3c4dfoto.jpg"), None);
        assert_eq!(autoshare_prefix("foto.jpg"), None);
    }

    #[test]
    fn owners_and_who_may_delete() {
        let mut w = Watch::default();
        w.wizard_opened("IMG_0001.jpg", "Cassa");
        let id = JobId(uuid::Uuid::new_v4());
        let auto: AutoShareJobs = vec![("1a2b3c4d".into(), id, "Banco".into())];
        let jobs = vec![job(7, "LanUSB 1a2b3c4d ritratto.jpg", st::PRINTING, 1), job(8, "IMG_0001.jpg", 0, 2), job(9, "Documento", 0, 3)];
        let v = view(&mut w, input(jobs.clone(), Some("Banco"), &auto));
        assert!(!v.blocked);
        assert_eq!(v.jobs[0].client.as_deref(), Some("Banco"));
        assert_eq!(v.jobs[0].document, "ritratto.jpg");
        assert_eq!(v.jobs[0].lanusb_job, Some(id));
        assert_eq!(v.jobs[1].client.as_deref(), Some("Cassa"));
        // Il proprietario sì, gli altri no finché nulla è bloccato.
        assert!(v.jobs[0].can_delete && !v.jobs[1].can_delete && !v.jobs[2].can_delete);
        // L'operatore del server può tutto.
        let v = view(&mut w, input(jobs, None, &auto));
        assert!(v.jobs.iter().all(|j| j.can_delete));
    }

    #[test]
    fn blocked_job_can_be_removed_by_anyone() {
        let mut w = Watch::default();
        let auto = AutoShareJobs::new();
        let jobs = vec![job(3, "IMG_0002.jpg", st::ERROR | st::PRINTING, 1), job(4, "IMG_0003.jpg", 0, 2)];
        let v = view(&mut w, input(jobs, Some("Banco"), &auto));
        assert!(v.blocked && v.can_unblock);
        assert!(v.reason.as_deref().unwrap().contains("IMG_0002.jpg"));
        assert!(v.jobs[0].can_delete, "fermo: lo toglie chiunque");
        assert!(!v.jobs[1].can_delete, "in attesa dietro: solo il proprietario");
    }

    #[test]
    fn deleting_becomes_stuck_after_a_while() {
        let mut w = Watch::default();
        let auto = AutoShareJobs::new();
        let jobs = vec![job(5, "IMG_0004.jpg", st::DELETING | st::ERROR, 1)];
        let v = view(&mut w, input(jobs.clone(), Some("Banco"), &auto));
        assert!(!v.blocked && !v.jobs[0].stuck, "appena chiesta l'eliminazione");
        backdate(&mut w, "EPSON SL-D800", 5, STUCK_DELETING + Duration::from_secs(1));
        let v = view(&mut w, input(jobs, Some("Banco"), &auto));
        assert!(v.blocked && v.jobs[0].stuck && v.can_unblock);
    }

    #[test]
    fn paused_queue_but_not_for_a_loan() {
        let mut w = Watch::default();
        let auto = AutoShareJobs::new();
        let mut i = input(vec![job(1, "a.jpg", 0, 1)], Some("Banco"), &auto);
        i.queue_paused = true;
        let v = view(&mut w, i);
        assert!(v.paused && v.blocked && v.can_unblock);
        let mut i = input(vec![job(1, "a.jpg", 0, 1)], Some("Banco"), &auto);
        i.queue_paused = true;
        i.loaned = true;
        let v = view(&mut w, i);
        assert!(!v.paused && !v.blocked && !v.can_unblock, "in prestito USB fisico: pausa voluta");
    }

    #[test]
    fn restarts_only_after_a_lasting_error_and_without_printed_pages() {
        let mut w = Watch::default();
        let q = "EPSON SL-D800";
        let mut printed = job(2, "b.jpg", st::ERROR, 2);
        printed.pages_printed = 1;
        let jobs = vec![job(1, "a.jpg", st::ERROR | st::OFFLINE, 1), printed, job(3, "c.jpg", st::PAPEROUT, 3)];
        assert!(auto_restarts(&mut w, q, &jobs, NOW, true).is_empty(), "errore appena visto");
        for id in [1, 2, 3] {
            backdate(&mut w, q, id, RESTART_AFTER + Duration::from_secs(1));
        }
        assert!(auto_restarts(&mut w, q, &jobs, NOW, false).is_empty(), "stampante non ancora collegata");
        // Solo il lavoro senza pagine stampate e fermo per un errore che passa.
        assert_eq!(auto_restarts(&mut w, q, &jobs, NOW, true), vec![1]);
        assert!(auto_restarts(&mut w, q, &jobs, NOW, true).is_empty(), "non subito di nuovo");
        // Lavoro sparito (stampato): si dimentica.
        auto_restarts(&mut w, q, &[], NOW, true);
        assert!(w.restarts.is_empty() && w.problem_since.is_empty());
    }
}
