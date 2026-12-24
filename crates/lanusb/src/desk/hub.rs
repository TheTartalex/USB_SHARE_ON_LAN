//! Lo smistamento sul server: un evento va solo a chi ha scelto di farsi
//! comandare da chi lo manda. Niente nei log, niente in memoria.

use super::{same, Ev, Msg};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc;

/// Eventi in attesa per un PC. Se non li ritira si stacca: un mouse che
/// arriva con mezzo secondo di ritardo è peggio di niente.
const QUEUE: usize = 512;

struct Peer {
    conn: u64,
    name: String,
    id: String,
    allow: Vec<String>,
    /// Chi lo sta comandando adesso.
    guest: Option<String>,
    tx: mpsc::Sender<Arc<Vec<u8>>>,
    stop: tokio_util::sync::CancellationToken,
}

impl Peer {
    fn allows(&self, who: &str) -> bool {
        self.allow.iter().any(|a| same(a, who))
    }
    fn send(&self, m: &Msg) {
        if let Err(mpsc::error::TrySendError::Full(_)) = self.tx.try_send(Arc::new(serde_json::to_vec(m).unwrap_or_default())) {
            self.stop.cancel();
        }
    }
}

/// Dopo tanto silenzio un telefono non comanda più.
const PHONE_IDLE: Duration = Duration::from_secs(20);

#[derive(Default)]
pub struct Hub {
    peers: Mutex<Vec<Peer>>,
    /// Telefoni che stanno comandando: nome → (PC, ultimo segno).
    phones: Mutex<std::collections::HashMap<String, (String, std::time::Instant)>>,
    next: std::sync::atomic::AtomicU64,
}

impl Hub {
    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<Peer>> {
        self.peers.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Non più autorizzato o con un altro nome.
    pub fn kick(&self, id: &str) {
        self.lock().iter().filter(|p| p.id == id && !id.is_empty()).for_each(|p| p.stop.cancel());
    }

    fn tell(&self) {
        let g = self.lock();
        for a in g.iter() {
            let mut names: Vec<String> = g.iter().filter(|b| !same(&a.name, &b.name) && b.allows(&a.name)).map(|b| b.name.clone()).collect();
            names.sort();
            names.dedup();
            a.send(&Msg::Ready { names });
        }
    }

    /// Inoltra `e` da `conn` a `to`, se `to` lo permette.
    fn pass(&self, conn: u64, to: &str, e: Ev) {
        let mut g = self.lock();
        let Some(from) = g.iter().find(|p| p.conn == conn).map(|p| p.name.clone()) else { return };
        if let Ev::Leave { .. } = e {
            // Solo chi è comandato può restituire il mouse, e solo a chi lo comanda.
            let mine = g.iter_mut().find(|p| p.conn == conn && p.guest.as_deref().is_some_and(|x| same(x, to)));
            if let Some(p) = mine {
                p.guest = None;
                g.iter().filter(|p| same(&p.name, to)).for_each(|p| p.send(&Msg::From { from: from.clone(), e: e.clone() }));
            }
            return;
        }
        // Un PC collegato due volte (il server abbinato a se stesso): il primo.
        let Some(p) = g.iter_mut().find(|p| same(&p.name, to) && p.allows(&from)) else { return };
        match e {
            Ev::Enter { .. } if p.guest.as_deref().is_none_or(|x| same(x, &from)) => p.guest = Some(from.clone()),
            Ev::Enter { .. } => {
                // Lo sta comandando un altro.
                let m = Msg::From { from: to.into(), e: Ev::Leave { at: 0.5 } };
                g.iter().filter(|p| p.conn == conn).for_each(|p| p.send(&m));
                return;
            }
            _ if !p.guest.as_deref().is_some_and(|x| same(x, &from)) => return,
            Ev::Quit => p.guest = None,
            _ => {}
        }
        p.send(&Msg::From { from, e });
    }

    /// PC che si lasciano comandare da questo telefono.
    pub fn for_phone(&self, me: &str) -> Vec<String> {
        let mut v: Vec<String> = self.lock().iter().filter(|p| p.allows(me)).map(|p| p.name.clone()).collect();
        v.sort();
        v.dedup();
        v
    }

    /// Eventi di un telefono per un PC. `false`: il PC non c'è, non lo
    /// permette o lo sta comandando un altro.
    pub fn from_phone(self: &Arc<Self>, me: &str, to: &str, events: Vec<Ev>) -> bool {
        let mut ph = self.phones.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let before = ph.get(me).map(|x| x.0.clone());
        if let Some(b) = before.as_deref().filter(|b| !same(b, to)) {
            self.phone_quit(me, b);
            ph.remove(me);
        }
        {
            let mut g = self.lock();
            let Some(p) = g.iter_mut().find(|p| same(&p.name, to) && p.allows(me)) else {
                ph.remove(me);
                return false;
            };
            match p.guest.as_deref() {
                Some(x) if same(x, me) => {}
                Some(_) => return false,
                None => {
                    p.guest = Some(me.into());
                    p.send(&Msg::From { from: me.into(), e: Ev::Take });
                }
            }
            for e in events {
                if matches!(e, Ev::Move { .. } | Ev::Button { .. } | Ev::Wheel { .. } | Ev::Key { .. } | Ev::Text { .. }) {
                    p.send(&Msg::From { from: me.into(), e });
                }
            }
        }
        let first = ph.insert(me.into(), (to.into(), std::time::Instant::now())).is_none();
        drop(ph);
        if first {
            // Pagina chiusa o telefono spento: i tasti si rilasciano.
            let (hub, me) = (self.clone(), me.to_string());
            tokio::spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_secs(2)).await;
                    let gone = {
                        let mut ph = hub.phones.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                        match ph.get(&me) {
                            None => return,
                            Some((_, t)) if t.elapsed() > PHONE_IDLE => ph.remove(&me).map(|x| x.0),
                            _ => None,
                        }
                    };
                    if let Some(to) = gone {
                        return hub.phone_quit(&me, &to);
                    }
                }
            });
        }
        true
    }

    fn phone_quit(&self, me: &str, to: &str) {
        for p in self.lock().iter_mut().filter(|p| same(&p.name, to) && p.guest.as_deref().is_some_and(|x| same(x, me))) {
            p.guest = None;
            p.send(&Msg::From { from: me.into(), e: Ev::Quit });
        }
    }

    /// Il telefono ha finito, o non è più autorizzato.
    pub fn drop_phone(&self, me: &str) {
        if let Some((to, _)) = self.phones.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(me) {
            self.phone_quit(me, &to);
        }
    }

    /// Se ne va: chi comandava rilascia i tasti di là, chi era comandato
    /// restituisce il mouse (lo fa l'elenco dei PC pronti, aggiornato).
    fn bye(&self, conn: u64) {
        let mut g = self.lock();
        let Some(i) = g.iter().position(|p| p.conn == conn) else { return };
        let name = g.remove(i).name;
        if !g.iter().any(|p| same(&p.name, &name)) {
            for p in g.iter_mut().filter(|p| p.guest.as_deref().is_some_and(|x| same(x, &name))) {
                p.guest = None;
                p.send(&Msg::From { from: name.clone(), e: Ev::Quit });
            }
        }
        drop(g);
        self.tell();
    }

    /// Segue un PC finché resta collegato.
    pub async fn serve(self: &Arc<Self>, ch: crate::tunnel::Channel, id: String, name: String) -> anyhow::Result<()> {
        let (mut rx, mut tx) = ch.messages();
        let conn = self.next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let (out, mut queue) = mpsc::channel::<Arc<Vec<u8>>>(QUEUE);
        let stop = tokio_util::sync::CancellationToken::new();
        struct Bye(Arc<Hub>, u64);
        impl Drop for Bye {
            fn drop(&mut self) {
                self.0.bye(self.1);
            }
        }
        let _bye = Bye(self.clone(), conn);
        self.lock().push(Peer { conn, name, id, allow: vec![], guest: None, tx: out.clone(), stop: stop.clone() });
        let write = async {
            while let Some(b) = queue.recv().await {
                tokio::time::timeout(Duration::from_secs(4), tx.send(&b)).await??;
            }
            anyhow::Ok(())
        };
        let read = async {
            loop {
                let Some(b) = tokio::time::timeout(Duration::from_secs(15), rx.recv()).await?? else { return anyhow::Ok(()) };
                match serde_json::from_slice(&b) {
                    Ok(Msg::Hello { allow }) => {
                        if let Some(p) = self.lock().iter_mut().find(|p| p.conn == conn) {
                            p.allow = allow.into_iter().take(100).collect();
                        }
                        self.tell();
                    }
                    Ok(Msg::To { to, e }) => self.pass(conn, &to, e),
                    Ok(Msg::Ping) => {
                        let _ = out.try_send(Arc::new(serde_json::to_vec(&Msg::Ping).unwrap_or_default()));
                    }
                    _ => {}
                }
            }
        };
        tokio::select! {
            r = write => r,
            r = read => r,
            _ = stop.cancelled() => Ok(()),
        }
    }
}
