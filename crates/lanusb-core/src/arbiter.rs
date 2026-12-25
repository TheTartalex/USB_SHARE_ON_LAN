//! Arbitro di un dispositivo: decide chi lo usa e quando passarlo.
//!
//! Il passaggio automatico non è solo a tempo. Considera:
//! * **richieste**: chi aspetta, con quale priorità, da quanto, se è urgente;
//! * **lavoro in corso** (stampa, scansione, video attivo): mai interrotto,
//!   entro un tempo massimo;
//! * **uso reale**: attività segnalata dalla postazione (programmi aperti,
//!   traffico, webcam accesa); un dispositivo fermo passa subito a chi aspetta;
//! * **inattività senza coda**: il dispositivo torna libero per tutti;
//! * **postazione persa**: PC spento o fuori rete, il dispositivo si libera;
//! * **AutoShare**: il prestito in USB fisico mette in pausa la coda
//!   a lavoro finito e la riprende al rilascio.
//!
//! L'arbitro è puro e deterministico: non fa I/O e riceve sempre `now`.
//! Le conseguenze (collegare, scollegare, mettere in pausa la coda) sono
//! restituite come [`Action`] ed eseguite dal servizio.

use crate::model::{ClientId, Mode, Priority};
use crate::policy::HandoffPolicy;
use crate::time::{Dur, Millis};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SessionId(pub Uuid);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RequestId(pub Uuid);

/// Stato di lavoro riportato periodicamente dalla postazione che usa il
/// dispositivo, calcolato dalle sonde (vedi [`crate::probe`]).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivityReport {
    /// Lavoro in corso che non va interrotto, con descrizione leggibile
    /// (es. "scansione in corso", "video attivo", "2 stampe in coda").
    pub busy: Option<String>,
    /// Il dispositivo è in uso adesso (programma aperto, attività recente).
    pub active: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RevokeReason {
    /// La postazione ha rilasciato il dispositivo.
    Released,
    /// Nessun segno di vita dalla postazione.
    HeartbeatLost,
    /// Qualcuno aspettava e il dispositivo era fermo.
    IdleWithQueue,
    /// Nessuno aspettava e il dispositivo era fermo da tempo.
    IdleAlone,
    /// Finito il tempo concesso dopo la richiesta di passaggio.
    GraceExpired,
    /// Lavoro in corso oltre il tempo massimo di attesa.
    BusyTimeout,
    /// Il dispositivo è stato scollegato dal server.
    DeviceRemoved,
    /// La modalità del dispositivo è cambiata.
    ModeChanged,
}

impl RevokeReason {
    pub fn label_it(self) -> &'static str {
        match self {
            RevokeReason::Released => "rilasciato",
            RevokeReason::HeartbeatLost => crate::tr!("client non raggiungibile", "client unreachable"),
            RevokeReason::IdleWithQueue => crate::tr!("inattivo con altri in attesa", "idle with others waiting"),
            RevokeReason::IdleAlone => crate::tr!("inattivo da tempo", "idle for a long time"),
            RevokeReason::GraceExpired => crate::tr!("tempo concesso scaduto", "time granted expired"),
            RevokeReason::BusyTimeout => crate::tr!("lavoro oltre il tempo massimo", "job over the maximum time"),
            RevokeReason::DeviceRemoved => crate::tr!("dispositivo scollegato dal server", "device unplugged from the server"),
            RevokeReason::ModeChanged => crate::tr!("modalità cambiata", "mode changed"),
        }
    }
}

/// Conseguenze da eseguire.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Il dispositivo è assegnato a `client`.
    Granted { session: SessionId, client: ClientId },
    /// Chiedi a chi lo usa di cederlo a `to` entro `deadline`.
    HandoffRequested { session: SessionId, client: ClientId, to: ClientId, deadline: Millis },
    /// Il dispositivo è tolto a `client`: va scollegato.
    Revoked { session: SessionId, client: ClientId, reason: RevokeReason },
    /// AutoShare: metti in pausa la coda (nessun nuovo lavoro).
    PauseShared,
    /// AutoShare: riprendi la coda.
    ResumeShared,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ArbiterError {
    #[error("{}", crate::tr!("il dispositivo non è condiviso", "the device is not shared"))]
    Disabled,
    #[error("{}", crate::tr!("il dispositivo è in AutoShare e il prestito in USB fisico non è consentito", "the device is in AutoShare and lending it as physical USB is not allowed"))]
    BorrowNotAllowed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RequestOutcome {
    Queued(RequestId),
    /// La postazione ha già il dispositivo.
    AlreadyHolding(SessionId),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum PollStatus {
    Waiting { position: usize, holder: Option<ClientId> },
    Granted { session: SessionId },
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandoffInfo {
    pub to: ClientId,
    pub remaining: Dur,
    pub can_extend: bool,
    /// Tempo in più che dà una proroga.
    #[serde(default)]
    pub extension: Dur,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum HeartbeatStatus {
    Holding { waiting: usize, handoff: Option<HandoffInfo> },
    Revoked { reason: RevokeReason },
    Unknown,
}

/// Fotografia dello stato, per API e interfaccia grafica.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snapshot {
    pub mode: Mode,
    pub holder: Option<HolderView>,
    pub queue: Vec<WaiterView>,
    pub shared_busy: bool,
    pub shared_paused: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HolderView {
    pub client: ClientId,
    pub held_for: Dur,
    pub busy: Option<String>,
    pub idle_for: Dur,
    pub handoff: Option<HandoffInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaiterView {
    pub client: ClientId,
    pub waited: Dur,
    pub priority: Priority,
    pub urgent: bool,
}

#[derive(Debug, Clone)]
struct Handoff {
    requested_at: Millis,
    deadline: Millis,
    to: ClientId,
}

#[derive(Debug, Clone)]
struct Holder {
    session: SessionId,
    client: ClientId,
    granted_at: Millis,
    last_heartbeat: Millis,
    last_activity: Millis,
    busy: Option<String>,
    handoff: Option<Handoff>,
}

#[derive(Debug, Clone)]
struct Waiter {
    id: RequestId,
    client: ClientId,
    priority: Priority,
    urgent: bool,
    enqueued_at: Millis,
    last_poll: Millis,
}

/// Quanto a lungo si ricordano assegnazioni e revoche già comunicate, per
/// rispondere correttamente a poll/heartbeat arrivati in ritardo.
const MEMORY: Dur = Dur::mins(10);

#[derive(Debug, Clone)]
pub struct Arbiter {
    mode: Mode,
    policy: HandoffPolicy,
    holder: Option<Holder>,
    queue: Vec<Waiter>,
    shared_busy: bool,
    shared_last_busy: Option<Millis>,
    shared_paused_by_us: bool,
    granted: HashMap<RequestId, (SessionId, Millis)>,
    revoked: HashMap<SessionId, (RevokeReason, Millis)>,
}

impl Arbiter {
    pub fn new(mode: Mode, policy: HandoffPolicy) -> Self {
        Self {
            mode,
            policy,
            holder: None,
            queue: Vec::new(),
            shared_busy: false,
            shared_last_busy: None,
            shared_paused_by_us: false,
            granted: HashMap::new(),
            revoked: HashMap::new(),
        }
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn policy(&self) -> &HandoffPolicy {
        &self.policy
    }

    pub fn set_policy(&mut self, policy: HandoffPolicy) {
        self.policy = policy;
    }

    /// Cambia modalità. Chi ha il dispositivo lo perde se la nuova modalità
    /// non lo consente; in ogni caso la coda resta valida.
    pub fn set_mode(&mut self, mode: Mode, now: Millis) -> Vec<Action> {
        let mut out = Vec::new();
        if mode == self.mode {
            return out;
        }
        self.mode = mode;
        let keep_holder = match mode {
            Mode::Physical => true,
            Mode::AutoShare => self.policy.allow_exclusive_borrow,
            Mode::Disabled => false,
        };
        if !keep_holder {
            self.revoke(ModeChangedOrRemoved::Mode, now, &mut out);
        }
        if mode == Mode::Disabled {
            self.queue.clear();
        }
        if mode != Mode::AutoShare && self.shared_paused_by_us {
            self.shared_paused_by_us = false;
            out.push(Action::ResumeShared);
        }
        out
    }

    /// Una postazione chiede il dispositivo in USB fisico (o in prestito,
    /// se il dispositivo è in AutoShare).
    pub fn request(&mut self, client: &str, priority: Priority, urgent: bool, now: Millis) -> Result<RequestOutcome, ArbiterError> {
        match self.mode {
            Mode::Disabled => return Err(ArbiterError::Disabled),
            Mode::AutoShare if !self.policy.allow_exclusive_borrow => return Err(ArbiterError::BorrowNotAllowed),
            _ => {}
        }
        if let Some(h) = &self.holder {
            if h.client == client {
                return Ok(RequestOutcome::AlreadyHolding(h.session));
            }
        }
        if let Some(w) = self.queue.iter_mut().find(|w| w.client == client) {
            w.urgent |= urgent;
            w.priority = w.priority.max(priority);
            w.last_poll = now;
            return Ok(RequestOutcome::Queued(w.id));
        }
        let id = RequestId(Uuid::new_v4());
        self.queue.push(Waiter { id, client: client.to_string(), priority, urgent, enqueued_at: now, last_poll: now });
        Ok(RequestOutcome::Queued(id))
    }

    pub fn cancel(&mut self, id: RequestId) -> bool {
        let before = self.queue.len();
        self.queue.retain(|w| w.id != id);
        before != self.queue.len()
    }

    /// Chi aspetta controlla il proprio turno (vale anche come segno di vita).
    pub fn poll(&mut self, id: RequestId, now: Millis) -> PollStatus {
        if let Some((session, _)) = self.granted.get(&id) {
            return PollStatus::Granted { session: *session };
        }
        let Some(w) = self.queue.iter_mut().find(|w| w.id == id) else {
            return PollStatus::Unknown;
        };
        w.last_poll = now;
        let order = self.queue_order(now);
        let position = order.iter().position(|&i| self.queue[i].id == id).map(|p| p + 1).unwrap_or(0);
        PollStatus::Waiting { position, holder: self.holder.as_ref().map(|h| h.client.clone()) }
    }

    /// Segno di vita di chi ha il dispositivo, con lo stato di lavoro.
    pub fn heartbeat(&mut self, session: SessionId, report: &ActivityReport, now: Millis) -> HeartbeatStatus {
        if let Some((reason, _)) = self.revoked.get(&session) {
            return HeartbeatStatus::Revoked { reason: *reason };
        }
        let waiting = self.queue.len();
        let policy = self.policy.clone();
        let Some(h) = self.holder.as_mut().filter(|h| h.session == session) else {
            return HeartbeatStatus::Unknown;
        };
        h.last_heartbeat = now;
        if report.active || report.busy.is_some() {
            h.last_activity = now;
        }
        h.busy = report.busy.clone();
        HeartbeatStatus::Holding { waiting, handoff: handoff_info(h, &policy, now) }
    }

    /// Chi ha il dispositivo chiede più tempo ("mi servono 5 minuti").
    /// Funziona solo se c'è una richiesta di passaggio, ed entro il limite
    /// massimo previsto dalle regole.
    pub fn extend(&mut self, session: SessionId, now: Millis) -> bool {
        let policy = &self.policy;
        let Some(h) = self.holder.as_mut().filter(|h| h.session == session) else {
            return false;
        };
        let Some(hd) = h.handoff.as_mut() else { return false };
        let cap = hd.requested_at.plus(policy.max_hold_after_request);
        let wanted = hd.deadline.max(now).plus(policy.extension).min(cap);
        if wanted > hd.deadline {
            hd.deadline = wanted;
            // Chiedere una proroga è anche un segno di uso attivo.
            h.last_activity = now;
            true
        } else {
            false
        }
    }

    pub fn release(&mut self, session: SessionId, now: Millis) -> Vec<Action> {
        let mut out = Vec::new();
        if self.holder.as_ref().is_some_and(|h| h.session == session) {
            self.revoke_with(RevokeReason::Released, now, &mut out);
        }
        out
    }

    /// AutoShare: stato della coda/del flusso sul server.
    pub fn set_shared_busy(&mut self, busy: bool, now: Millis) {
        if busy || self.shared_busy {
            self.shared_last_busy = Some(now);
        }
        self.shared_busy = busy;
    }

    /// Il dispositivo è sparito dal server (scollegato fisicamente).
    pub fn device_removed(&mut self, now: Millis) -> Vec<Action> {
        let mut out = Vec::new();
        self.revoke(ModeChangedOrRemoved::Removed, now, &mut out);
        out
    }

    /// Valuta le regole. Da chiamare spesso (es. ogni 500 ms).
    pub fn tick(&mut self, now: Millis) -> Vec<Action> {
        let mut out = Vec::new();
        self.prune(now);

        let p = self.policy.clone();
        // Chi aspetta e non si fa più sentire esce dalla coda.
        self.queue.retain(|w| now.since(w.last_poll) <= p.heartbeat_timeout);

        if let Some(h) = &self.holder {
            if now.since(h.last_heartbeat) > p.heartbeat_timeout {
                self.revoke_with(RevokeReason::HeartbeatLost, now, &mut out);
            }
        }

        let best = self.queue_order(now).first().map(|&i| self.queue[i].clone());
        if let Some(h) = self.holder.as_mut() {
            let idle_for = |threshold: Dur| -> bool {
                h.busy.is_none() && now >= h.granted_at.plus(p.startup_grace) && now.since(h.last_activity) >= threshold
            };
            let mut revoke: Option<RevokeReason> = None;
            match &best {
                Some(next) => {
                    if idle_for(p.idle_handoff_with_queue) {
                        revoke = Some(RevokeReason::IdleWithQueue);
                    } else {
                        match h.handoff.as_mut() {
                            None => {
                                let grace = if next.urgent { p.request_grace.half() } else { p.request_grace };
                                let deadline = now.plus(grace.min(p.max_hold_after_request));
                                h.handoff = Some(Handoff { requested_at: now, deadline, to: next.client.clone() });
                                out.push(Action::HandoffRequested { session: h.session, client: h.client.clone(), to: next.client.clone(), deadline });
                            }
                            Some(hd) => {
                                hd.to = next.client.clone();
                                if h.busy.is_some() {
                                    if now.since(hd.requested_at) >= p.busy_max_wait {
                                        revoke = Some(RevokeReason::BusyTimeout);
                                    }
                                } else if now >= hd.deadline {
                                    revoke = Some(RevokeReason::GraceExpired);
                                }
                            }
                        }
                    }
                }
                None => {
                    // Chi aveva chiesto ha rinunciato: nessun passaggio pendente.
                    h.handoff = None;
                    if p.idle_release_alone.is_some_and(idle_for) {
                        revoke = Some(RevokeReason::IdleAlone);
                    } else if self.shared_busy && idle_for(crate::policy::SHARED_JOBS_WAIT) {
                        // Nessuno chiede l'USB, ma nella coda AutoShare (in
                        // pausa per il prestito) ci sono stampe che aspettano.
                        revoke = Some(RevokeReason::IdleWithQueue);
                    }
                }
            }
            if let Some(reason) = revoke {
                self.revoke_with(reason, now, &mut out);
            }
        }

        if self.holder.is_none() {
            if let Some(next) = best {
                match self.mode {
                    Mode::Physical => self.grant(next.id, now, &mut out),
                    Mode::AutoShare => {
                        if !self.shared_paused_by_us {
                            self.shared_paused_by_us = true;
                            out.push(Action::PauseShared);
                        }
                        let quiet = !self.shared_busy
                            && self.shared_last_busy.is_none_or(|t| now.since(t) >= p.shared_quiet_before_borrow);
                        if quiet {
                            self.grant(next.id, now, &mut out);
                        }
                    }
                    Mode::Disabled => self.queue.clear(),
                }
            } else if self.shared_paused_by_us {
                self.shared_paused_by_us = false;
                out.push(Action::ResumeShared);
            }
        }
        out
    }

    pub fn snapshot(&self, now: Millis) -> Snapshot {
        let holder = self.holder.as_ref().map(|h| HolderView {
            client: h.client.clone(),
            held_for: now.since(h.granted_at),
            busy: h.busy.clone(),
            idle_for: now.since(h.last_activity),
            handoff: handoff_info(h, &self.policy, now),
        });
        let queue = self
            .queue_order(now)
            .into_iter()
            .map(|i| {
                let w = &self.queue[i];
                WaiterView { client: w.client.clone(), waited: now.since(w.enqueued_at), priority: w.priority, urgent: w.urgent }
            })
            .collect();
        Snapshot { mode: self.mode, holder, queue, shared_busy: self.shared_busy, shared_paused: self.shared_paused_by_us }
    }

    /// Postazione che ha il dispositivo, se c'è.
    pub fn holder_client(&self) -> Option<&str> {
        self.holder.as_ref().map(|h| h.client.as_str())
    }

    /// La richiesta è ancora in coda o appena accolta (risponde a `poll`).
    pub fn knows_request(&self, id: RequestId) -> bool {
        self.granted.contains_key(&id) || self.queue.iter().any(|w| w.id == id)
    }

    /// La sessione è in corso o appena revocata (risponde a `heartbeat`).
    pub fn knows_session(&self, session: SessionId) -> bool {
        self.revoked.contains_key(&session) || self.holder.as_ref().is_some_and(|h| h.session == session)
    }

    pub fn holder_session(&self) -> Option<SessionId> {
        self.holder.as_ref().map(|h| h.session)
    }

    // --- interni ---

    /// Indici della coda in ordine di turno: attesa + priorità (+ urgenza).
    /// A parità passa chi è arrivato prima.
    fn queue_order(&self, now: Millis) -> Vec<usize> {
        let step = self.policy.priority_step.0;
        let score = |w: &Waiter| -> u64 {
            let urgent_bonus = if w.urgent { step * 3 } else { 0 };
            now.since(w.enqueued_at).0 + w.priority.level() * step + urgent_bonus
        };
        let mut idx: Vec<usize> = (0..self.queue.len()).collect();
        idx.sort_by(|&a, &b| {
            let (wa, wb) = (&self.queue[a], &self.queue[b]);
            score(wb).cmp(&score(wa)).then(wa.enqueued_at.cmp(&wb.enqueued_at))
        });
        idx
    }

    fn grant(&mut self, id: RequestId, now: Millis, out: &mut Vec<Action>) {
        let Some(pos) = self.queue.iter().position(|w| w.id == id) else { return };
        let w = self.queue.remove(pos);
        let session = SessionId(Uuid::new_v4());
        self.holder = Some(Holder {
            session,
            client: w.client.clone(),
            granted_at: now,
            last_heartbeat: now,
            last_activity: now,
            busy: None,
            handoff: None,
        });
        self.granted.insert(id, (session, now));
        out.push(Action::Granted { session, client: w.client });
    }

    fn revoke(&mut self, why: ModeChangedOrRemoved, now: Millis, out: &mut Vec<Action>) {
        let reason = match why {
            ModeChangedOrRemoved::Mode => RevokeReason::ModeChanged,
            ModeChangedOrRemoved::Removed => RevokeReason::DeviceRemoved,
        };
        self.revoke_with(reason, now, out);
    }

    fn revoke_with(&mut self, reason: RevokeReason, now: Millis, out: &mut Vec<Action>) {
        if let Some(h) = self.holder.take() {
            self.revoked.insert(h.session, (reason, now));
            out.push(Action::Revoked { session: h.session, client: h.client, reason });
        }
    }

    fn prune(&mut self, now: Millis) {
        self.granted.retain(|_, (_, at)| now.since(*at) <= MEMORY);
        self.revoked.retain(|_, (_, at)| now.since(*at) <= MEMORY);
    }
}

enum ModeChangedOrRemoved {
    Mode,
    Removed,
}

fn handoff_info(h: &Holder, p: &HandoffPolicy, now: Millis) -> Option<HandoffInfo> {
    h.handoff.as_ref().map(|hd| HandoffInfo {
        to: hd.to.clone(),
        remaining: if h.busy.is_some() {
            // Con lavoro in corso il limite è il tempo massimo di attesa.
            hd.requested_at.plus(p.busy_max_wait).since(now)
        } else {
            hd.deadline.since(now)
        },
        can_extend: hd.deadline < hd.requested_at.plus(p.max_hold_after_request),
        extension: p.extension,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(secs: u64) -> Millis {
        Millis(secs * 1000)
    }

    fn arb() -> Arbiter {
        Arbiter::new(Mode::Physical, HandoffPolicy::default())
    }

    fn queued(o: RequestOutcome) -> RequestId {
        match o {
            RequestOutcome::Queued(id) => id,
            other => panic!("atteso Queued, ottenuto {other:?}"),
        }
    }

    fn session_of(a: &mut Arbiter, id: RequestId, now: Millis) -> SessionId {
        match a.poll(id, now) {
            PollStatus::Granted { session } => session,
            other => panic!("atteso Granted, ottenuto {other:?}"),
        }
    }

    /// Fa avanzare il tempo secondo per secondo, con heartbeat e poll regolari.
    struct Sim {
        a: Arbiter,
        now: u64,
        actions: Vec<Action>,
    }

    impl Sim {
        fn new(a: Arbiter) -> Self {
            Self { a, now: 0, actions: vec![] }
        }
        fn run(&mut self, secs: u64, holder: Option<(SessionId, ActivityReport)>, waiters: &[RequestId]) {
            for _ in 0..secs {
                self.now += 1;
                let now = t(self.now);
                if let Some((s, r)) = &holder {
                    self.a.heartbeat(*s, r, now);
                }
                for w in waiters {
                    self.a.poll(*w, now);
                }
                let acts = self.a.tick(now);
                self.actions.extend(acts);
            }
        }
        fn revoked(&self) -> Option<RevokeReason> {
            self.actions.iter().find_map(|a| match a {
                Action::Revoked { reason, .. } => Some(*reason),
                _ => None,
            })
        }
    }

    #[test]
    fn first_request_is_granted_immediately() {
        let mut a = arb();
        let id = queued(a.request("Banco-1", Priority::Normal, false, t(0)).unwrap());
        let acts = a.tick(t(0));
        assert!(matches!(acts.as_slice(), [Action::Granted { client, .. }] if client == "Banco-1"));
        session_of(&mut a, id, t(1));
        assert_eq!(a.holder_client(), Some("Banco-1"));
    }

    #[test]
    fn forgets_finished_requests_and_sessions() {
        let mut a = arb();
        let id = queued(a.request("A", Priority::Normal, false, t(0)).unwrap());
        assert!(a.knows_request(id));
        a.tick(t(0));
        let s = session_of(&mut a, id, t(0));
        assert!(a.knows_session(s));
        a.release(s, t(1));
        // Per un po' resta nota, così la postazione legge «rilasciato».
        assert!(a.knows_session(s));
        a.tick(t(3600));
        assert!(!a.knows_session(s));
        assert!(!a.knows_request(id));
    }

    #[test]
    fn repeated_request_reuses_id_and_holder_gets_session() {
        let mut a = arb();
        let id = queued(a.request("A", Priority::Normal, false, t(0)).unwrap());
        a.tick(t(0));
        let s = session_of(&mut a, id, t(0));
        assert_eq!(a.request("A", Priority::Normal, false, t(1)).unwrap(), RequestOutcome::AlreadyHolding(s));
        let b1 = queued(a.request("B", Priority::Normal, false, t(1)).unwrap());
        let b2 = queued(a.request("B", Priority::High, true, t(2)).unwrap());
        assert_eq!(b1, b2);
    }

    #[test]
    fn idle_holder_passes_device_to_waiter() {
        let mut a = arb();
        let ida = queued(a.request("A", Priority::Normal, false, t(0)).unwrap());
        a.tick(t(0));
        let sa = session_of(&mut a, ida, t(0));
        let mut sim = Sim::new(a);
        // A usa il dispositivo per 70 s, poi lo lascia fermo.
        sim.run(70, Some((sa, ActivityReport { busy: None, active: true })), &[]);
        let idb = queued(sim.a.request("B", Priority::Normal, false, t(sim.now)).unwrap());
        sim.run(29, Some((sa, ActivityReport::default())), &[idb]);
        assert_eq!(sim.revoked(), None, "ancora entro la soglia di inattività");
        sim.run(2, Some((sa, ActivityReport::default())), &[idb]);
        assert_eq!(sim.revoked(), Some(RevokeReason::IdleWithQueue));
        assert_eq!(sim.a.holder_client(), Some("B"));
    }

    #[test]
    fn busy_job_is_never_interrupted_then_handoff() {
        let mut a = arb();
        let ida = queued(a.request("A", Priority::Normal, false, t(0)).unwrap());
        a.tick(t(0));
        let sa = session_of(&mut a, ida, t(0));
        let mut sim = Sim::new(a);
        let busy = ActivityReport { busy: Some("scansione in corso".into()), active: true };
        sim.run(5, Some((sa, busy.clone())), &[]);
        let idb = queued(sim.a.request("B", Priority::Normal, false, t(sim.now)).unwrap());
        // La scansione dura 5 minuti: ben oltre i 60 s concessi, ma è un lavoro in corso.
        sim.run(300, Some((sa, busy)), &[idb]);
        assert!(sim.actions.iter().any(|a| matches!(a, Action::HandoffRequested { to, .. } if to == "B")));
        assert_eq!(sim.revoked(), None);
        // Finita la scansione la scadenza è già passata: passaggio immediato.
        sim.run(1, Some((sa, ActivityReport { busy: None, active: true })), &[idb]);
        assert_eq!(sim.revoked(), Some(RevokeReason::GraceExpired));
        assert_eq!(sim.a.holder_client(), Some("B"));
    }

    #[test]
    fn active_holder_gets_grace_then_loses_device() {
        let mut a = arb();
        let ida = queued(a.request("A", Priority::Normal, false, t(0)).unwrap());
        a.tick(t(0));
        let sa = session_of(&mut a, ida, t(0));
        let mut sim = Sim::new(a);
        let active = ActivityReport { busy: None, active: true };
        sim.run(100, Some((sa, active.clone())), &[]);
        let idb = queued(sim.a.request("B", Priority::Normal, false, t(sim.now)).unwrap());
        sim.run(59, Some((sa, active.clone())), &[idb]);
        assert_eq!(sim.revoked(), None);
        sim.run(2, Some((sa, active)), &[idb]);
        assert_eq!(sim.revoked(), Some(RevokeReason::GraceExpired));
    }

    #[test]
    fn extension_is_capped_by_max_hold() {
        let p = HandoffPolicy { max_hold_after_request: Dur::mins(8), ..HandoffPolicy::default() };
        let mut a = Arbiter::new(Mode::Physical, p);
        let ida = queued(a.request("A", Priority::Normal, false, t(0)).unwrap());
        a.tick(t(0));
        let sa = session_of(&mut a, ida, t(0));
        assert!(!a.extend(sa, t(1)), "nessuna richiesta di passaggio: niente da prorogare");
        let _idb = queued(a.request("B", Priority::Normal, false, t(100)).unwrap());
        a.heartbeat(sa, &ActivityReport { busy: None, active: true }, t(100));
        a.tick(t(100)); // richiesta di passaggio, scadenza 160
        assert!(a.extend(sa, t(110))); // 160 + 300 = 460
        assert!(a.extend(sa, t(120))); // limite 100 + 480 = 580
        assert!(!a.extend(sa, t(130)), "oltre il limite");
        match a.heartbeat(sa, &ActivityReport::default(), t(130)) {
            HeartbeatStatus::Holding { handoff: Some(h), .. } => {
                assert_eq!(h.remaining, Dur::secs(450));
                assert!(!h.can_extend);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn lost_workstation_frees_device() {
        let mut a = arb();
        let ida = queued(a.request("A", Priority::Normal, false, t(0)).unwrap());
        a.tick(t(0));
        let sa = session_of(&mut a, ida, t(0));
        let idb = queued(a.request("B", Priority::Normal, false, t(1)).unwrap());
        a.poll(idb, t(15));
        let acts = a.tick(t(16));
        assert!(acts.iter().any(|x| matches!(x, Action::Revoked { reason: RevokeReason::HeartbeatLost, .. })));
        assert!(acts.iter().any(|x| matches!(x, Action::Granted { client, .. } if client == "B")));
        assert_eq!(a.heartbeat(sa, &ActivityReport::default(), t(17)), HeartbeatStatus::Revoked { reason: RevokeReason::HeartbeatLost });
    }

    #[test]
    fn startup_grace_protects_new_holder() {
        let mut a = arb();
        let ida = queued(a.request("A", Priority::Normal, false, t(0)).unwrap());
        a.tick(t(0));
        let sa = session_of(&mut a, ida, t(0));
        let mut sim = Sim::new(a);
        let idb = queued(sim.a.request("B", Priority::Normal, false, t(0)).unwrap());
        sim.run(45, Some((sa, ActivityReport::default())), &[idb]);
        assert_eq!(sim.revoked(), None, "A sta ancora aprendo il programma");
    }

    #[test]
    fn idle_alone_releases_device() {
        let mut a = arb();
        let ida = queued(a.request("A", Priority::Normal, false, t(0)).unwrap());
        a.tick(t(0));
        let sa = session_of(&mut a, ida, t(0));
        let mut sim = Sim::new(a);
        sim.run(14 * 60, Some((sa, ActivityReport::default())), &[]);
        assert_eq!(sim.revoked(), None);
        sim.run(61, Some((sa, ActivityReport::default())), &[]);
        assert_eq!(sim.revoked(), Some(RevokeReason::IdleAlone));
    }

    #[test]
    fn printer_stays_attached_until_someone_needs_it() {
        let mut a = Arbiter::new(Mode::AutoShare, HandoffPolicy::for_kind(crate::model::DeviceKind::Printer));
        let ida = queued(a.request("A", Priority::Normal, false, t(0)).unwrap());
        a.tick(t(0));
        let sa = session_of(&mut a, ida, t(0));
        let mut sim = Sim::new(a);
        // Ore senza stampare: resta collegata.
        sim.run(3 * 3600, Some((sa, ActivityReport::default())), &[]);
        assert_eq!(sim.revoked(), None);
        // Stampa in corso: non si interrompe anche se altri hanno stampe ferme.
        sim.a.set_shared_busy(true, t(3 * 3600));
        sim.run(5, Some((sa, ActivityReport { active: true, busy: Some("stampa".into()) })), &[]);
        assert_eq!(sim.revoked(), None);
        sim.run(9 * 60, Some((sa, ActivityReport::default())), &[]);
        assert_eq!(sim.revoked(), None);
        sim.run(90, Some((sa, ActivityReport::default())), &[]);
        assert_eq!(sim.revoked(), Some(RevokeReason::IdleWithQueue));
    }

    #[test]
    fn priority_and_aging_order() {
        let mut a = arb();
        let ida = queued(a.request("Holder", Priority::Normal, false, t(0)).unwrap());
        a.tick(t(0));
        let _ = session_of(&mut a, ida, t(0));
        let low = queued(a.request("Low", Priority::Low, false, t(0)).unwrap());
        let high = queued(a.request("High", Priority::High, false, t(60)).unwrap());
        // A t=60: Low ha 60 s + 0, High 0 s + 2 livelli × 120 s: passa prima High.
        assert!(matches!(a.poll(high, t(60)), PollStatus::Waiting { position: 1, .. }));
        assert!(matches!(a.poll(low, t(60)), PollStatus::Waiting { position: 2, .. }));
        // A t=300: Low 300 s, High 240 + 240 = 480 s: High ancora prima.
        // A t=1000: Low 1000, High 940 + 240 = 1180. High resta davanti di 180 s;
        // un Normal arrivato a t=0 (1000 + 120) però supererebbe Low.
        let normal_late = queued(a.request("Late", Priority::Normal, false, t(250)).unwrap());
        assert!(matches!(a.poll(normal_late, t(250)), PollStatus::Waiting { position: 3, .. }));
    }

    #[test]
    fn waiter_that_stops_polling_leaves_queue() {
        let mut a = arb();
        let ida = queued(a.request("A", Priority::Normal, false, t(0)).unwrap());
        a.tick(t(0));
        let _ = session_of(&mut a, ida, t(0));
        let idb = queued(a.request("B", Priority::Normal, false, t(1)).unwrap());
        a.tick(t(20));
        assert_eq!(a.poll(idb, t(20)), PollStatus::Unknown);
        assert!(a.snapshot(t(20)).queue.is_empty());
    }

    #[test]
    fn shared_mode_borrow_pauses_and_resumes_queue() {
        let mut a = Arbiter::new(Mode::AutoShare, HandoffPolicy::default());
        a.set_shared_busy(true, t(0)); // stampa in corso
        let id = queued(a.request("Manutenzione", Priority::Normal, false, t(0)).unwrap());
        assert_eq!(a.tick(t(0)), vec![Action::PauseShared]);
        a.poll(id, t(10));
        assert!(a.tick(t(10)).is_empty(), "stampa ancora in corso");
        a.set_shared_busy(false, t(12));
        a.poll(id, t(14));
        assert!(a.tick(t(14)).is_empty(), "coda ferma da meno di 5 s");
        a.poll(id, t(17));
        let acts = a.tick(t(17));
        assert!(matches!(acts.as_slice(), [Action::Granted { .. }]));
        let s = session_of(&mut a, id, t(17));
        let acts = a.release(s, t(30));
        assert!(matches!(acts.as_slice(), [Action::Revoked { reason: RevokeReason::Released, .. }]));
        assert_eq!(a.tick(t(30)), vec![Action::ResumeShared]);
    }

    #[test]
    fn shared_mode_without_borrow_rejects_requests() {
        let p = HandoffPolicy { allow_exclusive_borrow: false, ..HandoffPolicy::default() };
        let mut a = Arbiter::new(Mode::AutoShare, p);
        assert_eq!(a.request("A", Priority::Normal, false, t(0)), Err(ArbiterError::BorrowNotAllowed));
    }

    #[test]
    fn disabling_revokes_holder_and_clears_queue() {
        let mut a = arb();
        let ida = queued(a.request("A", Priority::Normal, false, t(0)).unwrap());
        a.tick(t(0));
        let _ = session_of(&mut a, ida, t(0));
        a.request("B", Priority::Normal, false, t(1)).unwrap();
        let acts = a.set_mode(Mode::Disabled, t(2));
        assert!(matches!(acts.as_slice(), [Action::Revoked { reason: RevokeReason::ModeChanged, .. }]));
        assert!(a.snapshot(t(2)).queue.is_empty());
        assert_eq!(a.request("C", Priority::Normal, false, t(3)), Err(ArbiterError::Disabled));
    }

    #[test]
    fn urgent_request_halves_grace() {
        let mut a = arb();
        let ida = queued(a.request("A", Priority::Normal, false, t(0)).unwrap());
        a.tick(t(0));
        let sa = session_of(&mut a, ida, t(0));
        let mut sim = Sim::new(a);
        let active = ActivityReport { busy: None, active: true };
        sim.run(100, Some((sa, active.clone())), &[]);
        let idb = queued(sim.a.request("B", Priority::Normal, true, t(sim.now)).unwrap());
        sim.run(31, Some((sa, active)), &[idb]);
        assert_eq!(sim.revoked(), Some(RevokeReason::GraceExpired));
    }

    #[test]
    fn busy_timeout_is_enforced() {
        let mut a = arb();
        let ida = queued(a.request("A", Priority::Normal, false, t(0)).unwrap());
        a.tick(t(0));
        let sa = session_of(&mut a, ida, t(0));
        let mut sim = Sim::new(a);
        let busy = ActivityReport { busy: Some("video attivo".into()), active: true };
        let idb = queued(sim.a.request("B", Priority::Normal, false, t(0)).unwrap());
        sim.run(30 * 60 - 1, Some((sa, busy.clone())), &[idb]);
        assert_eq!(sim.revoked(), None);
        sim.run(2, Some((sa, busy)), &[idb]);
        assert_eq!(sim.revoked(), Some(RevokeReason::BusyTimeout));
    }
}
