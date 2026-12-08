//! Lato postazione: client HTTP delle API e ciclo "usa il dispositivo"
//! (richiesta, attesa del turno, collegamento USB/IP, segni di vita con lo
//! stato di lavoro, cessione). Usato dalla riga di comando e, in seguito,
//! dall'app grafica.

use anyhow::{anyhow, bail, Context};
use lanusb_core::api::*;
use lanusb_core::arbiter::{HeartbeatStatus, PollStatus, RequestId, RevokeReason, SessionId};
use lanusb_core::backend::client::ClientBackend;
use lanusb_core::model::{DeviceKind, Mode};
use lanusb_core::probe::ProbeSet;
use lanusb_core::settings::DeviceSettings;
use lanusb_core::time::Dur;
use serde::de::DeserializeOwned;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone)]
pub struct ApiClient {
    base: String,
    http: reqwest::Client,
}

impl ApiClient {
    /// `server`: "host", "host:porta" o URL completo.
    pub fn new(server: &str) -> anyhow::Result<Self> {
        let base = if server.starts_with("http://") || server.starts_with("https://") {
            server.trim_end_matches('/').to_string()
        } else if server.contains(':') && !server.starts_with('[') && server.matches(':').count() == 1 {
            format!("http://{server}")
        } else {
            format!("http://{server}:{}", lanusb_core::CONTROL_PORT)
        };
        let http = reqwest::Client::builder().timeout(Duration::from_secs(10)).build()?;
        Ok(Self { base, http })
    }

    /// Nome host del server (per collegarsi via USB/IP).
    pub fn host(&self) -> String {
        let rest = self.base.split("://").nth(1).unwrap_or(&self.base);
        let hostport = rest.split('/').next().unwrap_or(rest);
        if let Some(h) = hostport.strip_prefix('[') {
            return h.split(']').next().unwrap_or(h).to_string();
        }
        hostport.rsplit_once(':').map(|(h, _)| h).unwrap_or(hostport).to_string()
    }

    async fn decode<T: DeserializeOwned>(resp: reqwest::Response) -> anyhow::Result<T> {
        let status = resp.status();
        if status.is_success() {
            return Ok(resp.json().await?);
        }
        let msg = resp.json::<ApiError>().await.map(|e| e.error).unwrap_or_else(|_| status.to_string());
        bail!("{msg}")
    }

    fn url(&self, path: &str) -> String {
        format!("{}/api/v1{path}", self.base)
    }

    pub async fn apps(&self, client: &str) -> anyhow::Result<Vec<lanusb_core::shortcuts::RemoteAppOffer>> {
        let r = self.http.get(self.url("/apps")).query(&[("client", client)]).send().await?;
        Self::decode(r).await
    }

    /// Icona PNG di un programma offerto (None se il principale non ce l'ha).
    pub async fn app_icon(&self, id: &str) -> anyhow::Result<Option<Vec<u8>>> {
        let r = self.http.get(self.url(&format!("/apps/{id}/icon"))).send().await?;
        if r.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        Ok(Some(r.error_for_status()?.bytes().await?.to_vec()))
    }

    pub async fn open_app(&self, id: &str, client: &str) -> anyhow::Result<lanusb_core::apphost::LaunchOutcome> {
        let r = self.http.post(self.url(&format!("/apps/{id}/open"))).json(&UseRequest { client: client.into(), urgent: false }).send().await?;
        Self::decode(r).await
    }

    pub async fn update_status(&self) -> anyhow::Result<lanusb_core::update::UpdateStatus> {
        Self::decode(self.http.get(self.url("/update/status")).send().await?).await
    }

    pub async fn update_package(&self, target: lanusb_core::update::PackageTarget) -> anyhow::Result<Vec<u8>> {
        let name = serde_json::to_value(target)?.as_str().unwrap_or_default().to_string();
        // Il pacchetto può essere grande: tempo più lungo.
        let r = self.http.get(self.url(&format!("/update/package/{name}"))).timeout(Duration::from_secs(900)).send().await?;
        Ok(r.error_for_status()?.bytes().await?.to_vec())
    }

    pub async fn update_check(&self) -> anyhow::Result<lanusb_core::update::UpdateStatus> {
        Self::decode(self.http.post(self.url("/update/check")).timeout(Duration::from_secs(900)).send().await?).await
    }

    pub async fn update_install(&self) -> anyhow::Result<lanusb_core::update::UpdateStatus> {
        Self::decode(self.http.post(self.url("/update/install")).send().await?).await
    }

    pub async fn update_settings(&self, s: &lanusb_core::update::UpdateSettings) -> anyhow::Result<lanusb_core::update::UpdateStatus> {
        Self::decode(self.http.put(self.url("/update/settings")).json(s).send().await?).await
    }

    /// Agente: prossima App remota da aprire (None se nessuna entro 25 s).
    pub async fn agent_next_launch(&self) -> anyhow::Result<Option<(u64, lanusb_core::autoshare::remoteapp::RemoteAppConfig)>> {
        let r = self.http.get(self.url("/agent/launches")).timeout(Duration::from_secs(40)).send().await?;
        if r.status() == reqwest::StatusCode::NO_CONTENT {
            return Ok(None);
        }
        #[derive(serde::Deserialize)]
        struct L {
            id: u64,
            app: lanusb_core::autoshare::remoteapp::RemoteAppConfig,
        }
        let l: L = Self::decode(r).await?;
        Ok(Some((l.id, l.app)))
    }

    pub async fn agent_launch_result(&self, id: u64, r: &Result<lanusb_core::apphost::LaunchOutcome, String>) -> anyhow::Result<()> {
        self.http.post(self.url(&format!("/agent/launches/{id}"))).json(r).send().await?.error_for_status()?;
        Ok(())
    }

    pub async fn info(&self) -> anyhow::Result<ServerInfo> {
        Self::decode(self.http.get(self.url("/info")).send().await.with_context(|| format!("server {} non raggiungibile", self.base))?).await
    }

    pub async fn devices(&self) -> anyhow::Result<Vec<DeviceView>> {
        Self::decode(self.http.get(self.url("/devices")).send().await.with_context(|| format!("server {} non raggiungibile", self.base))?).await
    }

    /// Profilo di riconoscimento (JSON libero: il formato può crescere).
    pub async fn profile(&self, key: &str) -> anyhow::Result<serde_json::Value> {
        Self::decode(self.http.get(self.url(&format!("/devices/{key}/profile"))).send().await?).await
    }

    pub async fn settings(&self, key: &str) -> anyhow::Result<DeviceSettings> {
        Self::decode(self.http.get(self.url(&format!("/devices/{key}/settings"))).send().await?).await
    }

    pub async fn put_settings(&self, key: &str, s: &DeviceSettings) -> anyhow::Result<DeviceView> {
        Self::decode(self.http.put(self.url(&format!("/devices/{key}/settings"))).json(s).send().await?).await
    }

    pub async fn use_device(&self, key: &str, client: &str, urgent: bool) -> anyhow::Result<UseResponse> {
        let body = UseRequest { client: client.into(), urgent };
        Self::decode(self.http.post(self.url(&format!("/devices/{key}/use"))).json(&body).send().await?).await
    }

    pub async fn poll(&self, id: RequestId) -> anyhow::Result<PollResponse> {
        Self::decode(self.http.get(self.url(&format!("/requests/{}", id.0))).send().await?).await
    }

    pub async fn cancel(&self, id: RequestId) -> anyhow::Result<()> {
        self.http.delete(self.url(&format!("/requests/{}", id.0))).send().await?;
        Ok(())
    }

    pub async fn heartbeat(&self, s: SessionId, report: lanusb_core::arbiter::ActivityReport) -> anyhow::Result<HeartbeatResponse> {
        let body = HeartbeatRequest { report };
        Self::decode(self.http.post(self.url(&format!("/sessions/{}/heartbeat", s.0))).json(&body).send().await?).await
    }

    pub async fn extend(&self, s: SessionId) -> anyhow::Result<bool> {
        let r: ExtendResponse = Self::decode(self.http.post(self.url(&format!("/sessions/{}/extend", s.0))).send().await?).await?;
        Ok(r.extended)
    }

    pub async fn release(&self, s: SessionId) -> anyhow::Result<()> {
        self.http.post(self.url(&format!("/sessions/{}/release", s.0))).send().await?;
        Ok(())
    }

    pub async fn print_queues(&self) -> anyhow::Result<Vec<String>> {
        Self::decode(self.http.get(self.url("/print-queues")).send().await?).await
    }
}

/// Trova un dispositivo per chiave, nome o parte del nome.
pub fn find_device<'a>(devices: &'a [DeviceView], query: &str) -> anyhow::Result<&'a DeviceView> {
    if let Some(d) = devices.iter().find(|d| d.key.0 == query || d.busid == query) {
        return Ok(d);
    }
    let q = query.to_lowercase();
    let matches: Vec<&DeviceView> = devices
        .iter()
        .filter(|d| d.name.to_lowercase().contains(&q) || d.description.to_lowercase().contains(&q))
        .collect();
    match matches.as_slice() {
        [one] => Ok(one),
        [] => Err(anyhow!("nessun dispositivo corrisponde a «{query}»")),
        many => Err(anyhow!(
            "«{query}» corrisponde a più dispositivi: {}",
            many.iter().map(|d| format!("{} ({})", d.name, d.key)).collect::<Vec<_>>().join(", ")
        )),
    }
}

/// Eventi del ciclo d'uso, per riga di comando, notifiche e interfaccia.
#[derive(Debug, Clone, PartialEq)]
pub enum UseEvent {
    Waiting { position: usize, holder: Option<String> },
    Granted,
    Attached { port: u32 },
    AttachRetry { attempt: u32, error: String },
    HandoffRequested { to: String, remaining: Dur, can_extend: bool },
    HandoffCleared,
}

#[derive(Debug, Clone, PartialEq)]
pub enum UseEnd {
    /// L'utente ha chiuso o rilasciato.
    Released,
    /// Il server ha passato il dispositivo ad altri.
    Revoked(RevokeReason),
    /// Il server non riconosce più la sessione (es. riavviato).
    Lost,
}

pub struct UseOptions {
    pub client_name: String,
    pub urgent: bool,
    pub poll_every: Duration,
    pub heartbeat_every: Duration,
    pub attach_attempts: u32,
}

impl Default for UseOptions {
    fn default() -> Self {
        Self {
            client_name: default_client_name(),
            urgent: false,
            poll_every: Duration::from_secs(1),
            heartbeat_every: Duration::from_secs(2),
            attach_attempts: 8,
        }
    }
}

pub fn default_client_name() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .ok()
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok().map(|s| s.trim().to_string()))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "postazione".into())
}

/// Usa un dispositivo in USB fisico (o in prestito, se è in AutoShare)
/// finché `stop` non termina o il server non lo passa ad altri.
pub async fn run_use(
    api: &ApiClient,
    device: &DeviceView,
    opts: &UseOptions,
    backend: Arc<dyn ClientBackend>,
    mut probes: ProbeSet,
    mut on_event: impl FnMut(UseEvent),
    stop: impl Future<Output = ()>,
) -> anyhow::Result<UseEnd> {
    tokio::pin!(stop);
    let key = device.key.0.clone();
    let host = api.host();

    // 1. Richiesta e attesa del turno.
    let (session, busid) = match api.use_device(&key, &opts.client_name, opts.urgent).await? {
        UseResponse::AlreadyHolding { session, busid, .. } => (session, busid),
        UseResponse::Queued { request_id } => {
            let mut last: Option<(usize, Option<String>)> = None;
            loop {
                let r = tokio::select! {
                    r = api.poll(request_id) => r?,
                    _ = &mut stop => {
                        api.cancel(request_id).await.ok();
                        return Ok(UseEnd::Released);
                    }
                };
                match r.status {
                    PollStatus::Granted { session } => break (session, r.busid.unwrap_or_else(|| device.busid.clone())),
                    PollStatus::Waiting { position, holder } => {
                        let now = (position, holder);
                        if last.as_ref() != Some(&now) {
                            on_event(UseEvent::Waiting { position: now.0, holder: now.1.clone() });
                            last = Some(now);
                        }
                    }
                    PollStatus::Unknown => return Ok(UseEnd::Lost),
                }
                tokio::select! {
                    _ = tokio::time::sleep(opts.poll_every) => {}
                    _ = &mut stop => {
                        api.cancel(request_id).await.ok();
                        return Ok(UseEnd::Released);
                    }
                }
            }
        }
    };
    on_event(UseEvent::Granted);

    // 2. Collegamento USB/IP (chi l'aveva prima potrebbe non aver ancora
    //    scollegato: si riprova per qualche secondo).
    let mut port = None;
    for attempt in 1..=opts.attach_attempts {
        let (b, h, id) = (backend.clone(), host.clone(), busid.clone());
        match tokio::task::spawn_blocking(move || b.attach(&h, &id)).await? {
            Ok(p) => {
                port = Some(p.port);
                on_event(UseEvent::Attached { port: p.port });
                break;
            }
            Err(e) => {
                on_event(UseEvent::AttachRetry { attempt, error: e.to_string() });
                // Il segno di vita tiene viva la sessione durante i tentativi.
                api.heartbeat(session, Default::default()).await.ok();
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        }
    }
    let Some(port) = port else {
        api.release(session).await.ok();
        bail!("collegamento USB/IP a {host} ({busid}) non riuscito");
    };

    // 3. Segni di vita con lo stato di lavoro, fino a fine uso.
    let mut handoff_shown = false;
    let end = loop {
        let report = probes.report();
        match api.heartbeat(session, report).await {
            Ok(r) => match r.status {
                HeartbeatStatus::Holding { handoff: Some(h), .. } => {
                    if !handoff_shown {
                        on_event(UseEvent::HandoffRequested { to: h.to, remaining: h.remaining, can_extend: h.can_extend });
                        handoff_shown = true;
                    }
                }
                HeartbeatStatus::Holding { handoff: None, .. } => {
                    if handoff_shown {
                        on_event(UseEvent::HandoffCleared);
                        handoff_shown = false;
                    }
                }
                HeartbeatStatus::Revoked { reason } => break UseEnd::Revoked(reason),
                HeartbeatStatus::Unknown => break UseEnd::Lost,
            },
            Err(e) => tracing::warn!("segno di vita non riuscito: {e:#}"),
        }
        tokio::select! {
            _ = tokio::time::sleep(opts.heartbeat_every) => {}
            _ = &mut stop => {
                break UseEnd::Released;
            }
        }
    };

    // 4. Scollega e rilascia.
    let b = backend.clone();
    if let Err(e) = tokio::task::spawn_blocking(move || b.detach(port)).await? {
        tracing::warn!("scollegamento non riuscito: {e}");
    }
    if end == UseEnd::Released {
        api.release(session).await.ok();
    }
    Ok(end)
}

/// Il dispositivo si usa senza collegamento USB (AutoShare)?
pub fn shared_usage_hint(d: &DeviceView, server_host: &str) -> Option<String> {
    if d.mode != Mode::AutoShare {
        return None;
    }
    Some(match (d.kind, &d.printer_queue) {
        (DeviceKind::Printer, Some(q)) => format!(
            "{} è in AutoShare: stampa sulla stampante di rete \\\\{server_host}\\{q} (Windows) o sulla coda IPP del server (Mac). Per manutenzione usa --borrow.",
            d.name
        ),
        _ => format!("{} è in AutoShare. Per collegarlo in USB fisico temporaneamente usa --borrow.", d.name),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_address_forms() {
        assert_eq!(ApiClient::new("pc-stampa").unwrap().base, "http://pc-stampa:7340");
        assert_eq!(ApiClient::new("192.168.1.10:8000").unwrap().base, "http://192.168.1.10:8000");
        assert_eq!(ApiClient::new("http://x:1/").unwrap().base, "http://x:1");
        assert_eq!(ApiClient::new("pc-stampa").unwrap().host(), "pc-stampa");
        assert_eq!(ApiClient::new("http://[fe80::1]:7340").unwrap().host(), "fe80::1");
    }
}
