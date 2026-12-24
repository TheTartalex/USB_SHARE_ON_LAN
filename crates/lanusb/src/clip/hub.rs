//! Lo smistamento sul server: inoltra le copie tra i PC che si sono scelti
//! a vicenda. Tutto in memoria, niente su disco e niente contenuti nei log.

use super::{decode, encode, lock, Id, Manifest, Msg, Packet, ALL, MAX_MEMORY, PNG, TEXT};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

/// Messaggi in attesa per ogni PC (da 256 KB al massimo).
const QUEUE: usize = 16;
/// Un PC che non ritira niente per questo tempo viene staccato.
const STUCK: Duration = Duration::from_secs(20);
/// Quanto resta a disposizione dei telefoni l'ultima copia.
const KEEP: Duration = Duration::from_secs(600);
const PHONE_MAX: u64 = 24 << 20;

type Queue = mpsc::Sender<Arc<Vec<u8>>>;
/// A chi si inoltra: nome, coda, e come staccarlo.
type Target = (String, Queue, tokio_util::sync::CancellationToken);

struct Peer {
    conn: u64,
    name: String,
    /// Client abbinato (vuoto: agente del server).
    id: String,
    with: Vec<String>,
    tx: Queue,
    stop: tokio_util::sync::CancellationToken,
}

impl Peer {
    fn wants(&self, other: &str) -> bool {
        self.with.iter().any(|w| w == ALL || w.eq_ignore_ascii_case(other))
    }
    /// I telefoni si scelgono per nome, mai con «tutti».
    fn names(&self, phone: &str) -> bool {
        self.with.iter().any(|w| w.eq_ignore_ascii_case(phone))
    }
}

/// Ultima copia per un telefono.
#[derive(Clone)]
pub struct Kept {
    pub id: String,
    pub from: String,
    pub at: u64,
    pub text: Option<String>,
    pub image: Option<bytes::Bytes>,
    since: Instant,
}

#[derive(Default)]
pub struct Hub {
    peers: Mutex<Vec<Peer>>,
    next: std::sync::atomic::AtomicU64,
    phones: Mutex<HashMap<String, Kept>>,
    /// Copie già passate: un PC collegato due volte (il server abbinato a
    /// se stesso) le manda due volte.
    seen: Mutex<std::collections::VecDeque<Id>>,
}

fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

impl Hub {
    /// PC collegati adesso.
    pub fn online(&self) -> Vec<String> {
        let mut v: Vec<String> = lock(&self.peers).iter().map(|p| p.name.clone()).collect();
        v.sort();
        v.dedup();
        v
    }

    /// Chi condivide con il telefono `phone`.
    pub fn for_phone(&self, phone: &str) -> Vec<String> {
        let mut v: Vec<String> = lock(&self.peers).iter().filter(|p| p.names(phone)).map(|p| p.name.clone()).collect();
        v.sort();
        v.dedup();
        v
    }

    pub fn latest(&self, phone: &str) -> Option<Kept> {
        let mut g = lock(&self.phones);
        g.retain(|_, k| k.since.elapsed() < KEEP);
        g.get(&phone.to_lowercase()).cloned()
    }

    /// Non più autorizzato o con un altro nome.
    pub fn kick(&self, id: &str) {
        lock(&self.peers).iter().filter(|p| p.id == id && !id.is_empty()).for_each(|p| p.stop.cancel());
    }

    pub fn drop_phone(&self, phone: &str) {
        lock(&self.phones).remove(&phone.to_lowercase());
    }

    fn first(&self, id: Id) -> bool {
        let mut g = lock(&self.seen);
        let new = !g.contains(&id);
        if new {
            g.push_back(id);
            if g.len() > 200 {
                g.pop_front();
            }
        }
        new
    }

    /// A chi va una copia fatta da `conn`.
    fn targets(&self, conn: u64) -> (String, Vec<Target>, Vec<String>) {
        let g = lock(&self.peers);
        let Some(me) = g.iter().find(|p| p.conn == conn) else { return Default::default() };
        let to = g.iter().filter(|p| !same(&p.name, &me.name) && me.wants(&p.name) && p.wants(&me.name)).map(|p| (p.name.clone(), p.tx.clone(), p.stop.clone())).collect();
        (me.name.clone(), to, me.with.iter().filter(|w| *w != ALL && w.ends_with('📱')).cloned().collect())
    }

    /// Dice a tutti con chi stanno condividendo.
    fn tell(&self) {
        let g = lock(&self.peers);
        for a in g.iter() {
            let mut names: Vec<String> = g.iter().filter(|b| !same(&a.name, &b.name) && a.wants(&b.name) && b.wants(&a.name)).map(|b| b.name.clone()).collect();
            names.sort();
            names.dedup();
            // Coda piena: sta ricevendo dati, lo saprà al prossimo giro.
            let _ = a.tx.try_send(Arc::new(encode(&Msg::Who { names })));
        }
    }

    /// Una copia fatta da un telefono (testo o immagine PNG).
    pub async fn from_phone(&self, phone: &str, mime: &str, body: &[u8]) -> Vec<String> {
        let id: Id = *uuid::Uuid::new_v4().as_bytes();
        let m = Manifest { id: super::hex(&id), from: phone.into(), formats: vec![super::Format { m: mime.into(), n: body.len() as u64 }], files: vec![] };
        let to: Vec<_> = lock(&self.peers).iter().filter(|p| p.names(phone)).map(|p| (p.name.clone(), p.tx.clone())).collect();
        let first = Arc::new(encode(&Msg::Clip(m)));
        let blocks: Vec<Arc<Vec<u8>>> = body.chunks(super::BLOCK).map(|c| Arc::new(super::data(&id, c))).collect();
        let mut done = Vec::new();
        'pc: for (name, tx) in to {
            for b in std::iter::once(&first).chain(&blocks) {
                if tokio::time::timeout(STUCK, tx.send(b.clone())).await.map_or(true, |r| r.is_err()) {
                    continue 'pc;
                }
            }
            done.push(name);
        }
        done.sort();
        done.dedup();
        done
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
                lock(&self.0.peers).retain(|p| p.conn != self.1);
                self.0.tell();
            }
        }
        let _bye = Bye(self.clone(), conn);
        lock(&self.peers).push(Peer { conn, name, id, with: vec![], tx: out.clone(), stop: stop.clone() });

        let write = async {
            let ping = encode(&Msg::Ping);
            loop {
                match tokio::time::timeout(Duration::from_secs(20), queue.recv()).await {
                    Ok(Some(b)) => tokio::time::timeout(STUCK, tx.send(&b)).await??,
                    Ok(None) => return Ok(()),
                    Err(_) => tokio::time::timeout(STUCK, tx.send(&ping)).await??,
                }
            }
        };
        let read = async {
            struct Going {
                id: Id,
                left: u64,
                to: Vec<Target>,
                phones: Vec<String>,
                m: Manifest,
                kept: Vec<u8>,
            }
            let mut going: Option<Going> = None;
            loop {
                let Some(b) = tokio::time::timeout(Duration::from_secs(65), rx.recv()).await?? else { return Ok(()) };
                let mut forward: Option<Arc<Vec<u8>>> = None;
                match decode(&b) {
                    Some(Packet::Msg(Msg::Hello { with })) => {
                        if let Some(p) = lock(&self.peers).iter_mut().find(|p| p.conn == conn) {
                            p.with = with.into_iter().take(200).collect();
                        }
                        self.tell();
                    }
                    Some(Packet::Msg(Msg::Clip(mut m))) => {
                        let Some(id) = super::unhex(&m.id).filter(|id| self.first(*id)) else { continue };
                        let (from, to, phones) = self.targets(conn);
                        // Il nome lo mette il server: nessuno si spaccia per un altro.
                        m.from = from;
                        let phones = if m.files.is_empty() && m.memory() <= PHONE_MAX { phones } else { vec![] };
                        let names = to.iter().map(|t| t.0.clone()).chain(phones.iter().cloned()).collect();
                        let _ = out.try_send(Arc::new(encode(&Msg::To { id: m.id.clone(), names })));
                        if m.memory() > MAX_MEMORY {
                            continue;
                        }
                        let left = m.memory().saturating_add(m.disk());
                        forward = Some(Arc::new(encode(&Msg::Clip(m.clone()))));
                        going = Some(Going { id, left, to, phones, m, kept: Vec::new() });
                    }
                    Some(Packet::Data(id, d)) => {
                        let Some(g) = going.as_mut().filter(|g| g.id == id && g.left >= d.len() as u64) else { continue };
                        g.left -= d.len() as u64;
                        if !g.phones.is_empty() {
                            g.kept.extend_from_slice(d);
                        }
                        forward = Some(Arc::new(b.to_vec()));
                    }
                    Some(Packet::Msg(Msg::Cancel { id })) => {
                        if let Some(g) = going.take().filter(|g| g.m.id == id) {
                            let b = Arc::new(encode(&Msg::Cancel { id }));
                            for t in &g.to {
                                let _ = tokio::time::timeout(STUCK, t.1.send(b.clone())).await;
                            }
                        }
                    }
                    _ => {}
                }
                let Some(g) = &mut going else { continue };
                if let Some(b) = forward {
                    let mut lost = Vec::new();
                    for (i, t) in g.to.iter().enumerate() {
                        match tokio::time::timeout(STUCK, t.1.send(b.clone())).await {
                            Ok(Ok(())) => {}
                            // Fermo: si stacca, si ricollegherà da solo.
                            Err(_) => {
                                t.2.cancel();
                                lost.push(i);
                            }
                            Ok(Err(_)) => lost.push(i),
                        }
                    }
                    for i in lost.into_iter().rev() {
                        g.to.remove(i);
                    }
                }
                if g.left == 0 {
                    if let Some(g) = going.take() {
                        self.keep(g.m, g.phones, &g.kept);
                    }
                }
            }
        };
        tokio::select! {
            r = read => r,
            r = write => r,
            _ = stop.cancelled() => Ok(()),
        }
    }

    fn keep(&self, m: Manifest, phones: Vec<String>, data: &[u8]) {
        if phones.is_empty() {
            return;
        }
        let mut at = 0;
        let mut k = Kept { id: m.id, from: m.from, at: super::now(), text: None, image: None, since: Instant::now() };
        for f in m.formats {
            let part = data.get(at..at + f.n as usize).unwrap_or_default();
            at += f.n as usize;
            match f.m.as_str() {
                TEXT => k.text = Some(String::from_utf8_lossy(part).into_owned()),
                PNG => k.image = Some(bytes::Bytes::copy_from_slice(part)),
                _ => {}
            }
        }
        let mut g = lock(&self.phones);
        for p in phones {
            g.insert(p.to_lowercase(), k.clone());
        }
    }
}
