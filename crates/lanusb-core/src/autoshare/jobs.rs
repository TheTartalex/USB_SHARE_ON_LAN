//! Coda lavori AutoShare di un dispositivo (scansioni, stampe, scatti).
//!
//! * Un lavoro alla volta per dispositivo.
//! * Ordine equo: priorità più alta prima; a parità, la postazione servita
//!   meno di recente; dentro la stessa postazione, l'ordine di invio.
//!   Le anteprime passano davanti (sono brevi).
//! * Lavori che richiedono un intervento fisico (originale sul vetro dello
//!   scanner) aspettano la conferma: il dispositivo resta **riservato** al
//!   primo della coda, così non si scansiona mai l'originale di un altro.
//!   Senza conferma entro il tempo previsto, il lavoro torna in fondo.

use crate::model::{ClientId, Priority};
use crate::time::{Dur, Millis};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct JobId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum JobState {
    Queued,
    /// Primo in coda, aspetta "originale posizionato".
    WaitingConfirm,
    Running,
    Done,
    Failed { error: String },
    Cancelled,
}

impl JobState {
    pub fn is_finished(&self) -> bool {
        matches!(self, JobState::Done | JobState::Failed { .. } | JobState::Cancelled)
    }
}

#[derive(Debug, Clone)]
pub struct Job<S> {
    pub id: JobId,
    pub client: ClientId,
    pub priority: Priority,
    /// Lavoro breve che passa davanti (anteprima).
    pub quick: bool,
    pub needs_confirm: bool,
    pub confirmed: bool,
    pub spec: S,
    pub state: JobState,
    pub seq: u64,
    pub created: Millis,
    pub started: Option<Millis>,
    pub finished: Option<Millis>,
    waiting_since: Option<Millis>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum JobError {
    #[error("{}", crate::tr!("lavoro sconosciuto", "unknown job"))]
    Unknown,
    #[error("{}", crate::tr!("il lavoro è di un altro client", "the job belongs to another client"))]
    NotOwner,
    #[error("{}", crate::tr!("il lavoro non è più annullabile", "the job can no longer be cancelled"))]
    NotCancellable,
    #[error("{}", crate::tr!("il lavoro non aspetta conferma", "the job is not waiting for confirmation"))]
    NotWaiting,
}

#[derive(Debug, Clone)]
pub struct JobRules {
    /// Tempo per confermare "originale posizionato".
    pub confirm_timeout: Dur,
    /// Stessa postazione entro questo tempo dal suo lavoro precedente:
    /// conferma automatica (l'originale è ancora sul vetro, es. anteprima →
    /// scansione).
    pub auto_confirm_same_client: Dur,
    /// Lavori finiti mostrati nella cronologia.
    pub keep_finished: usize,
}

impl Default for JobRules {
    fn default() -> Self {
        Self { confirm_timeout: Dur::mins(5), auto_confirm_same_client: Dur::mins(3), keep_finished: 30 }
    }
}

#[derive(Debug)]
pub struct JobBook<S> {
    jobs: Vec<Job<S>>,
    seq: u64,
    serve_counter: u64,
    last_served: HashMap<ClientId, u64>,
    last_finished: Option<(ClientId, Millis)>,
    /// Annullati mentre erano in corso: il dispositivo resta occupato finché
    /// chi li esegue non ha davvero smesso.
    stopping: Vec<JobId>,
    pub rules: JobRules,
}

impl<S> Default for JobBook<S> {
    fn default() -> Self {
        Self { jobs: Vec::new(), seq: 0, serve_counter: 0, last_served: HashMap::new(), last_finished: None, stopping: Vec::new(), rules: JobRules::default() }
    }
}

impl<S> JobBook<S> {
    pub fn new(rules: JobRules) -> Self {
        Self { rules, ..Self::default() }
    }

    pub fn submit(&mut self, client: &str, priority: Priority, quick: bool, needs_confirm: bool, spec: S, now: Millis) -> JobId {
        self.seq += 1;
        let id = JobId(Uuid::new_v4());
        self.jobs.push(Job {
            id,
            client: client.to_string(),
            priority,
            quick,
            needs_confirm,
            confirmed: false,
            spec,
            state: JobState::Queued,
            seq: self.seq,
            created: now,
            started: None,
            finished: None,
            waiting_since: None,
        });
        id
    }

    pub fn get(&self, id: JobId) -> Option<&Job<S>> {
        self.jobs.iter().find(|j| j.id == id)
    }

    /// Annulla un lavoro in attesa o in corso (chi lo esegue se ne accorge e
    /// lo ferma). `by = None`: operatore del principale. `anyone`: il lavoro
    /// è bloccato e lo può togliere chiunque, così non ferma gli altri.
    pub fn cancel(&mut self, id: JobId, by: Option<&str>, anyone: bool, now: Millis) -> Result<(), JobError> {
        let j = self.jobs.iter_mut().find(|j| j.id == id).ok_or(JobError::Unknown)?;
        if !anyone && by.is_some_and(|c| c != j.client) {
            return Err(JobError::NotOwner);
        }
        if j.state.is_finished() {
            return Err(JobError::NotCancellable);
        }
        if j.state == JobState::Running {
            self.stopping.push(id);
        }
        j.state = JobState::Cancelled;
        j.finished = Some(now);
        Ok(())
    }

    /// "Originale posizionato".
    pub fn confirm(&mut self, id: JobId, by: Option<&str>) -> Result<(), JobError> {
        let j = self.jobs.iter_mut().find(|j| j.id == id).ok_or(JobError::Unknown)?;
        if by.is_some_and(|c| c != j.client) {
            return Err(JobError::NotOwner);
        }
        if j.state != JobState::WaitingConfirm {
            return Err(JobError::NotWaiting);
        }
        j.confirmed = true;
        Ok(())
    }

    pub fn running(&self) -> Option<&Job<S>> {
        self.jobs.iter().find(|j| j.state == JobState::Running)
    }

    /// Lavori in attesa o in corso.
    pub fn active_count(&self) -> usize {
        self.jobs.iter().filter(|j| !j.state.is_finished()).count()
    }

    /// Ordine di esecuzione dei lavori in attesa (indici in `jobs`).
    fn queue_order(&self) -> Vec<usize> {
        let mut pending: Vec<usize> = (0..self.jobs.len())
            .filter(|&i| matches!(self.jobs[i].state, JobState::Queued | JobState::WaitingConfirm))
            .collect();
        let mut served = self.last_served.clone();
        let mut counter = self.serve_counter;
        let mut order = Vec::with_capacity(pending.len());
        while !pending.is_empty() {
            let best = *pending
                .iter()
                .min_by_key(|&&i| {
                    let j = &self.jobs[i];
                    let level = j.priority.level() + if j.quick { 1 } else { 0 };
                    // Chi aspetta la conferma resta in testa: il dispositivo è riservato.
                    let reserved = j.state == JobState::WaitingConfirm;
                    (!reserved, std::cmp::Reverse(level), served.get(&j.client).copied().unwrap_or(0), j.seq)
                })
                .expect("non vuoto");
            counter += 1;
            served.insert(self.jobs[best].client.clone(), counter);
            pending.retain(|&i| i != best);
            order.push(best);
        }
        order
    }

    /// Posizione in coda (1 = prossimo), se in attesa.
    pub fn position(&self, id: JobId) -> Option<usize> {
        self.queue_order().iter().position(|&i| self.jobs[i].id == id).map(|p| p + 1)
    }

    /// Prossimo lavoro da eseguire, se il dispositivo è libero. Gestisce
    /// riserva e conferme. `paused`: AutoShare in pausa (prestito USB fisico).
    pub fn next_runnable(&mut self, now: Millis, paused: bool) -> Option<JobId> {
        if paused || self.running().is_some() || !self.stopping.is_empty() {
            return None;
        }
        // Conferma scaduta: il lavoro torna in fondo e libera la riserva.
        let timeout = self.rules.confirm_timeout;
        for j in self.jobs.iter_mut() {
            if j.state == JobState::WaitingConfirm && !j.confirmed && j.waiting_since.is_some_and(|t| now.since(t) >= timeout) {
                j.state = JobState::Queued;
                j.waiting_since = None;
                self.seq += 1;
                j.seq = self.seq;
                // Conta come servito: gli altri passano avanti.
                self.serve_counter += 1;
                self.last_served.insert(j.client.clone(), self.serve_counter);
            }
        }
        let head = *self.queue_order().first()?;
        let auto_confirm = self
            .last_finished
            .as_ref()
            .is_some_and(|(c, t)| *c == self.jobs[head].client && now.since(*t) <= self.rules.auto_confirm_same_client);
        let j = &mut self.jobs[head];
        if j.needs_confirm && !j.confirmed && !auto_confirm {
            if j.state != JobState::WaitingConfirm {
                j.state = JobState::WaitingConfirm;
                j.waiting_since = Some(now);
            }
            return None;
        }
        Some(j.id)
    }

    pub fn start(&mut self, id: JobId, now: Millis) {
        if let Some(j) = self.jobs.iter_mut().find(|j| j.id == id) {
            j.state = JobState::Running;
            j.started = Some(now);
            self.serve_counter += 1;
            self.last_served.insert(j.client.clone(), self.serve_counter);
        }
    }

    pub fn finish(&mut self, id: JobId, result: Result<(), String>, now: Millis) {
        self.stopping.retain(|s| *s != id);
        if let Some(j) = self.jobs.iter_mut().find(|j| j.id == id) {
            // Annullato mentre era in corso: resta annullato.
            if j.state == JobState::Cancelled {
                self.last_finished = Some((j.client.clone(), now));
                self.prune();
                return;
            }
            j.state = match result {
                Ok(()) => JobState::Done,
                Err(error) => JobState::Failed { error },
            };
            j.finished = Some(now);
            self.last_finished = Some((j.client.clone(), now));
        }
        self.prune();
    }

    /// Per l'interfaccia: in corso, poi coda in ordine, poi i finiti più recenti.
    pub fn listing(&self) -> Vec<&Job<S>> {
        let mut out: Vec<&Job<S>> = self.jobs.iter().filter(|j| j.state == JobState::Running).collect();
        out.extend(self.queue_order().into_iter().map(|i| &self.jobs[i]));
        let mut done: Vec<&Job<S>> = self.jobs.iter().filter(|j| j.state.is_finished()).collect();
        done.sort_by_key(|j| std::cmp::Reverse(j.finished));
        out.extend(done);
        out
    }

    fn prune(&mut self) {
        let keep = self.rules.keep_finished;
        let mut finished: Vec<(Millis, JobId)> = self.jobs.iter().filter(|j| j.state.is_finished()).map(|j| (j.finished.unwrap_or_default(), j.id)).collect();
        if finished.len() > keep {
            finished.sort();
            let drop: Vec<JobId> = finished[..finished.len() - keep].iter().map(|(_, id)| *id).collect();
            self.jobs.retain(|j| !drop.contains(&j.id));
        }
    }

    /// Lavori finiti rimossi dalla cronologia (per cancellarne i file).
    pub fn ids(&self) -> Vec<JobId> {
        self.jobs.iter().map(|j| j.id).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: u64) -> Millis {
        Millis(s * 1000)
    }

    fn run_all(b: &mut JobBook<u32>, mut now: u64) -> Vec<u32> {
        let mut out = vec![];
        while let Some(id) = b.next_runnable(t(now), false) {
            b.start(id, t(now));
            out.push(b.get(id).unwrap().spec);
            b.finish(id, Ok(()), t(now));
            now += 1;
        }
        out
    }

    #[test]
    fn round_robin_between_workstations() {
        let mut b = JobBook::default();
        for n in 1..=4 {
            b.submit("Banco-1", Priority::Normal, false, false, n, t(0));
        }
        b.submit("Reception", Priority::Normal, false, false, 100, t(1));
        b.submit("Ritocco-2", Priority::Normal, false, false, 200, t(2));
        assert_eq!(run_all(&mut b, 10), vec![1, 100, 200, 2, 3, 4]);
    }

    #[test]
    fn priority_and_quick_jobs_first() {
        let mut b = JobBook::default();
        b.submit("A", Priority::Normal, false, false, 1, t(0));
        b.submit("B", Priority::Normal, true, false, 2, t(1)); // anteprima
        b.submit("C", Priority::High, false, false, 3, t(2));
        // C (alta) e B (anteprima = +1 livello) pari livello: prima chi è arrivato prima.
        assert_eq!(run_all(&mut b, 10), vec![2, 3, 1]);
    }

    #[test]
    fn scanner_is_reserved_until_original_is_confirmed() {
        let mut b = JobBook::default();
        let a = b.submit("A", Priority::Normal, false, true, 1, t(0));
        let _bb = b.submit("B", Priority::Normal, false, false, 2, t(1));
        // A è in testa e aspetta conferma: nessuno passa avanti.
        assert_eq!(b.next_runnable(t(2), false), None);
        assert_eq!(b.get(a).unwrap().state, JobState::WaitingConfirm);
        assert_eq!(b.confirm(a, Some("B")), Err(JobError::NotOwner));
        b.confirm(a, Some("A")).unwrap();
        assert_eq!(b.next_runnable(t(3), false), Some(a));
    }

    #[test]
    fn unconfirmed_job_goes_back_after_timeout() {
        let mut b = JobBook::default();
        let a = b.submit("A", Priority::Normal, false, true, 1, t(0));
        let bb = b.submit("B", Priority::Normal, false, false, 2, t(1));
        assert_eq!(b.next_runnable(t(2), false), None);
        assert_eq!(b.next_runnable(t(2 + 5 * 60), false), Some(bb));
        assert_eq!(b.position(a), Some(2));
        b.start(bb, t(2 + 5 * 60));
        assert_eq!(b.position(a), Some(1));
        assert_eq!(b.get(a).unwrap().state, JobState::Queued);
    }

    #[test]
    fn same_client_follow_up_is_auto_confirmed() {
        let mut b = JobBook::default();
        let preview = b.submit("A", Priority::Normal, true, true, 1, t(0));
        b.next_runnable(t(0), false);
        b.confirm(preview, Some("A")).unwrap();
        assert_eq!(b.next_runnable(t(1), false), Some(preview));
        b.start(preview, t(1));
        b.finish(preview, Ok(()), t(5));
        let scan = b.submit("A", Priority::Normal, false, true, 2, t(30));
        assert_eq!(b.next_runnable(t(30), false), Some(scan), "l'originale è ancora sul vetro");
    }

    #[test]
    fn cancel_rules_and_pause() {
        let mut b = JobBook::default();
        let a = b.submit("A", Priority::Normal, false, false, 1, t(0));
        assert_eq!(b.next_runnable(t(0), true), None, "in pausa per prestito USB fisico");
        assert_eq!(b.cancel(a, Some("B"), false, t(1)), Err(JobError::NotOwner));
        let id = b.next_runnable(t(1), false).unwrap();
        b.start(id, t(1));
        b.finish(id, Err("carta esaurita".into()), t(3));
        assert!(matches!(b.get(a).unwrap().state, JobState::Failed { .. }));
        assert_eq!(b.cancel(a, Some("A"), false, t(4)), Err(JobError::NotCancellable), "già finito");
    }

    #[test]
    fn running_job_can_be_cancelled() {
        let mut b = JobBook::default();
        let a = b.submit("A", Priority::Normal, false, false, 1, t(0));
        let next = b.submit("B", Priority::Normal, false, false, 2, t(0));
        let id = b.next_runnable(t(0), false).unwrap();
        assert_eq!(id, a);
        b.start(a, t(0));
        // Un altro client non può, se il lavoro non è bloccato…
        assert_eq!(b.cancel(a, Some("B"), false, t(1)), Err(JobError::NotOwner));
        // …ma sì quando è bloccato e ferma la coda.
        b.cancel(a, Some("B"), true, t(2)).unwrap();
        assert_eq!(b.get(a).unwrap().state, JobState::Cancelled);
        assert_eq!(b.next_runnable(t(2), false), None, "chi lo esegue non ha ancora smesso");
        // Chi lo eseguiva finisce dopo: resta annullato e la coda va avanti.
        b.finish(a, Ok(()), t(3));
        assert_eq!(b.get(a).unwrap().state, JobState::Cancelled);
        assert_eq!(b.next_runnable(t(3), false), Some(next));
    }

    #[test]
    fn history_is_bounded() {
        let mut b = JobBook::new(JobRules { keep_finished: 3, ..JobRules::default() });
        for n in 0..10 {
            b.submit("A", Priority::Normal, false, false, n, t(0));
        }
        run_all(&mut b, 1);
        assert_eq!(b.listing().len(), 3);
    }
}
