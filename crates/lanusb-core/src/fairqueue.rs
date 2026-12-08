//! Coda equa a turni per i lavori in condivisione vera (stampe, scansioni).
//!
//! Gestione dinamica del flusso: se una postazione manda 50 stampe e
//! un'altra 1, quella singola non aspetta le 50. Si alternano le postazioni
//! (round robin), le priorità più alte passano prima, e dentro la stessa
//! postazione l'ordine di invio è rispettato.

use crate::model::{ClientId, Priority};
use std::collections::{HashMap, VecDeque};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job<T> {
    pub client: ClientId,
    pub priority: Priority,
    pub payload: T,
}

#[derive(Debug)]
pub struct FairQueue<T> {
    per_client: HashMap<ClientId, VecDeque<Job<T>>>,
    /// Ordine di rotazione delle postazioni.
    rotation: VecDeque<ClientId>,
}

impl<T> Default for FairQueue<T> {
    fn default() -> Self {
        Self { per_client: HashMap::new(), rotation: VecDeque::new() }
    }
}

impl<T> FairQueue<T> {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, job: Job<T>) {
        let client = job.client.clone();
        let q = self.per_client.entry(client.clone()).or_default();
        q.push_back(job);
        if !self.rotation.contains(&client) {
            self.rotation.push_back(client);
        }
    }

    pub fn len(&self) -> usize {
        self.per_client.values().map(VecDeque::len).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Prossimo lavoro: tra le postazioni con lavori della priorità più alta
    /// presente, la prima nel giro; poi quella postazione va in fondo.
    pub fn pop(&mut self) -> Option<Job<T>> {
        let top = self.per_client.values().filter_map(|q| q.front()).map(|j| j.priority).max()?;
        let pos = self
            .rotation
            .iter()
            .position(|c| self.per_client.get(c).and_then(|q| q.front()).is_some_and(|j| j.priority == top))?;
        let client = self.rotation.remove(pos)?;
        let q = self.per_client.get_mut(&client)?;
        let job = q.pop_front();
        if q.is_empty() {
            self.per_client.remove(&client);
        } else {
            self.rotation.push_back(client);
        }
        job
    }

    /// Lavori in attesa per postazione (per l'interfaccia).
    pub fn counts(&self) -> Vec<(ClientId, usize)> {
        self.rotation.iter().map(|c| (c.clone(), self.per_client.get(c).map_or(0, VecDeque::len))).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(c: &str, p: Priority, n: u32) -> Job<u32> {
        Job { client: c.into(), priority: p, payload: n }
    }

    #[test]
    fn alternates_between_workstations() {
        let mut q = FairQueue::new();
        for n in 0..5 {
            q.push(job("Banco-1", Priority::Normal, n));
        }
        q.push(job("Reception", Priority::Normal, 100));
        let order: Vec<_> = std::iter::from_fn(|| q.pop()).map(|j| j.payload).collect();
        assert_eq!(order, vec![0, 100, 1, 2, 3, 4]);
    }

    #[test]
    fn higher_priority_first_order_kept_within_client() {
        let mut q = FairQueue::new();
        q.push(job("A", Priority::Normal, 1));
        q.push(job("A", Priority::Normal, 2));
        q.push(job("B", Priority::High, 10));
        assert_eq!(q.pop().unwrap().payload, 10);
        assert_eq!(q.pop().unwrap().payload, 1);
        assert_eq!(q.pop().unwrap().payload, 2);
        assert!(q.pop().is_none());
    }
}
