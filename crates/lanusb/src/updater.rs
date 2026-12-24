//! Aggiornamenti: il principale da GitHub, le postazioni dal principale.
//! Regole in `lanusb_core::update`; qui scaricamento, verifica e avvio
//! dell'installazione.

use crate::client::ApiClient;
use lanusb_core::update::{self, PackageTarget, ServerDecision, UpdateMode, UpdateSettings, UpdateStatus, Version};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const SETTINGS_FILE: &str = "update.json";

type Packages = std::collections::BTreeMap<PackageTarget, (String, String)>;

pub struct Updater {
    dir: PathBuf,
    settings: Mutex<UpdateSettings>,
    status: Mutex<UpdateStatus>,
    /// Pacchetti della versione nuova scaricata, non ancora installata qui.
    next: Mutex<Option<(Version, Packages)>>,
    http: reqwest::Client,
    /// API di GitHub (sostituibile nei test).
    api_base: String,
    check_now: tokio::sync::Notify,
}

impl Updater {
    pub fn new(data_dir: &Path, api_base: Option<String>) -> anyhow::Result<Arc<Self>> {
        let dir = data_dir.to_path_buf();
        let settings: UpdateSettings = std::fs::read(dir.join(SETTINGS_FILE)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let status = UpdateStatus { current: Some(Version::current()), ..Default::default() };
        // `packages` si riempie sotto, dai file già scaricati.
        Ok(Arc::new(Self {
            dir,
            settings: Mutex::new(settings),
            status: Mutex::new(status),
            next: Mutex::new(None),
            http: reqwest::Client::builder().user_agent("LanUSB-updater").timeout(Duration::from_secs(600)).build()?,
            api_base: api_base.unwrap_or_else(|| "https://api.github.com".into()),
            check_now: tokio::sync::Notify::new(),
        }))
        .inspect(|me: &Arc<Self>| {
            let own = me.packages_on_disk(Version::current());
            me.status.lock().unwrap_or_else(std::sync::PoisonError::into_inner).packages = own;
        })
    }

    pub fn status(&self) -> UpdateStatus {
        let mut s = self.status.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
        let (red, has) = self.settings.lock().unwrap_or_else(std::sync::PoisonError::into_inner).redacted();
        s.settings = Some(red);
        s.token_set = has;
        s
    }

    /// Nuove impostazioni. Il token: None = lascia quello che c'è, "" = togli.
    pub fn set_settings(&self, mut new: UpdateSettings) -> anyhow::Result<()> {
        let mut cur = self.settings.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        match new.token.as_deref() {
            None => new.token = cur.token.clone(),
            Some("") => new.token = None,
            Some(_) => {}
        }
        new.check_every_hours = new.check_every_hours.max(1);
        save_secret(&self.dir.join(SETTINGS_FILE), &serde_json::to_vec_pretty(&new)?)?;
        *cur = new;
        drop(cur);
        self.check_now.notify_one();
        Ok(())
    }

    pub fn request_check(&self) {
        self.check_now.notify_one();
    }

    /// Pacchetto della versione di questo principale, per le postazioni.
    pub fn package(&self, target: PackageTarget) -> Option<(PathBuf, String)> {
        let st = self.status.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let (name, sha) = st.packages.get(&target)?;
        Some((self.version_dir(Version::current()).join(name), sha.clone()))
    }

    fn version_dir(&self, v: Version) -> PathBuf {
        self.dir.join("updates").join(v.to_string())
    }

    /// Pacchetti già presenti su disco per una versione (impronte ricalcolate).
    fn packages_on_disk(&self, v: Version) -> std::collections::BTreeMap<PackageTarget, (String, String)> {
        let dir = self.version_dir(v);
        PackageTarget::ALL
            .into_iter()
            .filter_map(|t| {
                let name = t.asset_name(v);
                let bytes = std::fs::read(dir.join(&name)).ok()?;
                Some((t, (name, update::sha256_hex(&bytes))))
            })
            .collect()
    }

    fn github(&self, url: &str, accept: &str) -> reqwest::RequestBuilder {
        let mut r = self.http.get(url).header("Accept", accept).header("X-GitHub-Api-Version", "2022-11-28");
        if let Some(t) = self.settings.lock().unwrap_or_else(std::sync::PoisonError::into_inner).token.clone().filter(|t| !t.is_empty()) {
            r = r.bearer_auth(t);
        }
        r
    }

    /// Controlla GitHub e scarica i pacchetti della nuova versione.
    pub async fn check(&self) -> anyhow::Result<ServerDecision> {
        let settings = self.settings.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
        let current = Version::current();
        let url = format!("{}/repos/{}/releases?per_page=20", self.api_base, settings.repo);
        let resp = self.github(&url, "application/vnd.github+json").send().await?;
        if resp.status() == reqwest::StatusCode::NOT_FOUND || resp.status() == reqwest::StatusCode::UNAUTHORIZED {
            lanusb_core::tr!(anyhow::bail!("GitHub non mostra il repository {}: il token di sola lettura manca o è scaduto", settings.repo), anyhow::bail!("GitHub does not show the repository {}: the read-only token is missing or expired", settings.repo));
        }
        let body = resp.error_for_status()?.text().await?;
        let latest = update::latest_release(&body, settings.prereleases);
        // Pacchetti della versione attuale per le postazioni (ad esempio dopo
        // la prima installazione), se mancano per qualche sistema.
        let all = update::all_releases(&body, true);
        let have = self.status.lock().unwrap_or_else(std::sync::PoisonError::into_inner).packages.len();
        if have < PackageTarget::ALL.len() {
            if let Some(own) = all.iter().find(|r| r.version == current) {
                if let Ok(p) = self.download(own, None).await {
                    self.status.lock().unwrap_or_else(std::sync::PoisonError::into_inner).packages = p;
                }
            }
        }
        // Una versione di prova può essere più avanti dell'ultima ufficiale.
        let official = update::latest_release(&body, false).map(|r| r.version).filter(|v| *v < current);
        self.status.lock().unwrap_or_else(std::sync::PoisonError::into_inner).official = official;
        let decision = update::server_decision(&settings, current, latest);
        if let ServerDecision::Download(rel) = &decision {
            let already = self.next.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_ref().is_some_and(|(v, _)| *v == rel.version);
            if !already {
                let p = self.download(rel, None).await?;
                *self.next.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some((rel.version, p));
            }
            let mut st = self.status.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            st.latest = Some(rel.version);
            st.notes = rel.notes.clone();
        }
        Ok(decision)
    }

    /// I pacchetti di una release (con `only`, quello di un solo sistema).
    async fn download(&self, rel: &update::ReleaseInfo, only: Option<PackageTarget>) -> anyhow::Result<std::collections::BTreeMap<PackageTarget, (String, String)>> {
        let sums_asset = rel.assets.iter().find(|a| a.name == "SHA256SUMS.txt").ok_or_else(|| lanusb_core::tr!(anyhow::anyhow!("la versione {} non ha SHA256SUMS.txt", rel.version), anyhow::anyhow!("version {} has no SHA256SUMS.txt", rel.version)))?;
        let sums = update::parse_sha256sums(&self.github(&sums_asset.api_url, "application/octet-stream").send().await?.error_for_status()?.text().await?);
        let dir = self.version_dir(rel.version);
        std::fs::create_dir_all(&dir)?;
        let mut packages = std::collections::BTreeMap::new();
        for target in PackageTarget::ALL.into_iter().filter(|t| only.is_none_or(|o| o == *t)) {
            let name = target.asset_name(rel.version);
            let Some(asset) = rel.assets.iter().find(|a| a.name == name) else { continue };
            let Some(want) = sums.get(&name) else { lanusb_core::tr!(anyhow::bail!("{name} senza impronta in SHA256SUMS.txt"), anyhow::bail!("{name} without a checksum in SHA256SUMS.txt")) };
            let path = dir.join(&name);
            let ok = std::fs::read(&path).map(|b| &update::sha256_hex(&b) == want).unwrap_or(false);
            if !ok {
                let bytes = self.github(&asset.api_url, "application/octet-stream").send().await?.error_for_status()?.bytes().await?;
                let got = update::sha256_hex(&bytes);
                if &got != want {
                    lanusb_core::tr!(anyhow::bail!("{name}: impronta diversa da quella pubblicata (scaricamento rovinato o manomesso), non lo uso"), anyhow::bail!("{name}: checksum differs from the published one (broken or tampered download), not using it"));
                }
                std::fs::write(&path, &bytes)?;
            }
            packages.insert(target, (name, want.clone()));
        }
        // Su disco restano solo la versione attuale e quella nuova.
        let keep = [self.version_dir(Version::current()), dir.clone()];
        if let Ok(rd) = std::fs::read_dir(self.dir.join("updates")) {
            for e in rd.flatten() {
                if !keep.contains(&e.path()) {
                    let _ = std::fs::remove_dir_all(e.path());
                }
            }
        }
        Ok(packages)
    }

    /// Torna all'ultima versione ufficiale quando questa è più avanti. Scarica
    /// solo il pacchetto di questo sistema: agli altri PC pensa la versione
    /// ufficiale appena riparte, e intanto i client la seguono.
    pub fn go_back(self: &Arc<Self>) -> anyhow::Result<Version> {
        let mut st = self.status.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let v = st.official.ok_or_else(|| lanusb_core::tr!(anyhow::anyhow!("non c'è una versione ufficiale a cui tornare: premi prima «Controlla ora»"), anyhow::anyhow!("there is no official version to go back to: press «Check now» first")))?;
        if st.installing {
            lanusb_core::tr!(anyhow::bail!("un'installazione è già in corso"), anyhow::bail!("an installation is already running"));
        }
        st.installing = true;
        st.last_error = None;
        drop(st);
        let me = self.clone();
        tokio::spawn(async move {
            let r = async {
                me.fetch_version(v).await?;
                me.install_now()
            };
            if let Err(e) = r.await {
                tracing::warn!("ritorno alla versione {v}: {e:#}");
                *me.next.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
                let mut st = me.status.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                st.installing = false;
                st.last_error = Some(format!("{e:#}"));
            }
        });
        Ok(v)
    }

    /// Scarica e verifica il pacchetto di questo sistema per la versione `v`.
    #[doc(hidden)]
    pub async fn fetch_version(&self, v: Version) -> anyhow::Result<()> {
        let target = PackageTarget::current().ok_or_else(|| lanusb_core::tr!(anyhow::anyhow!("sistema non supportato"), anyhow::anyhow!("unsupported system")))?;
        let repo = self.settings.lock().unwrap_or_else(std::sync::PoisonError::into_inner).repo.clone();
        let body = self.github(&format!("{}/repos/{repo}/releases/tags/v{v}", self.api_base), "application/vnd.github+json").send().await?.error_for_status()?.text().await?;
        let rel = update::all_releases(&body, false).into_iter().find(|r| r.version == v).ok_or_else(|| lanusb_core::tr!(anyhow::anyhow!("release {v} non trovata"), anyhow::anyhow!("release {v} not found")))?;
        let p = self.download(&rel, Some(target)).await?;
        *self.next.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some((v, p));
        Ok(())
    }

    /// Installa sul principale la versione scaricata.
    pub fn install_now(&self) -> anyhow::Result<()> {
        let target = PackageTarget::current().ok_or_else(|| lanusb_core::tr!(anyhow::anyhow!("sistema non supportato"), anyhow::anyhow!("unsupported system")))?;
        let (v, name, sha) = {
            let next = self.next.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let (v, p) = next.as_ref().ok_or_else(|| lanusb_core::tr!(anyhow::anyhow!("nessun aggiornamento scaricato"), anyhow::anyhow!("no update downloaded")))?;
            let (name, sha) = p.get(&target).cloned().ok_or_else(|| lanusb_core::tr!(anyhow::anyhow!("nessun aggiornamento pronto per questo sistema"), anyhow::anyhow!("no update ready for this system")))?;
            (*v, name, sha)
        };
        let path = self.version_dir(v).join(name);
        if update::sha256_hex(&std::fs::read(&path)?) != sha {
            lanusb_core::tr!(anyhow::bail!("il pacchetto scaricato è stato modificato: non lo installo"), anyhow::bail!("the downloaded package was modified: not installing it"));
        }
        tracing::info!("aggiornamento: installo {}", path.display());
        spawn_installer(target, &path)?;
        let mut st = self.status.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        st.installing = true;
        st.waiting_for_user = false;
        Ok(())
    }

    /// Controllo periodico. `idle()` dice se i dispositivi sono liberi.
    pub fn spawn(self: &Arc<Self>, idle: impl Fn() -> bool + Send + Sync + 'static) -> tokio::task::JoinHandle<()> {
        let me = self.clone();
        tokio::spawn(async move {
            // Primo controllo dopo un minuto (il PC si è appena acceso).
            let mut wait = Duration::from_secs(60);
            loop {
                tokio::select! {
                    _ = tokio::time::sleep(wait) => {}
                    _ = me.check_now.notified() => {}
                }
                let settings = me.settings.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
                wait = Duration::from_secs(settings.check_every_hours.max(1) as u64 * 3600);
                if settings.enabled {
                    let r = me.check().await;
                    let mut st = me.status.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                    st.last_check = Some(lanusb_core::time::now_rfc3339());
                    match r {
                        Ok(ServerDecision::Download(rel)) => {
                            st.last_error = None;
                            st.waiting_for_user = settings.mode == UpdateMode::Ask;
                            tracing::info!("aggiornamento disponibile: {}", rel.version);
                        }
                        Ok(_) => st.last_error = None,
                        Err(e) => {
                            tracing::warn!("controllo aggiornamenti: {e:#}");
                            st.last_error = Some(format!("{e:#}"));
                            wait = Duration::from_secs(3600).min(wait);
                        }
                    }
                }
                // Modalità automatica: installa appena i dispositivi sono liberi.
                let ready = {
                    let st = me.status.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                    settings.enabled && settings.mode == UpdateMode::Automatic && !st.installing && me.next.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_ref().is_some_and(|(v, _)| *v > Version::current())
                };
                if ready {
                    if !settings.only_when_idle || idle() {
                        if let Err(e) = me.install_now() {
                            me.status.lock().unwrap_or_else(std::sync::PoisonError::into_inner).last_error = Some(format!("{e:#}"));
                        }
                    } else {
                        // Riprova tra 5 minuti.
                        wait = Duration::from_secs(300);
                    }
                }
            }
        })
    }
}

/// Avvia l'installazione fuori da questo processo (che verrà fermato).
pub fn spawn_installer(target: PackageTarget, package: &Path) -> anyhow::Result<()> {
    let (program, args) = target.install_command(&package.to_string_lossy());
    let mut cmd = std::process::Command::new(&program);
    cmd.args(&args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
        cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_BREAKAWAY_FROM_JOB);
        if cmd.spawn().is_ok() {
            return Ok(());
        }
        cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }
    cmd.spawn()?;
    Ok(())
}

/// File con dati riservati (token): solo amministratori e sistema.
pub(crate) fn save_secret(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(path, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(windows)]
    {
        let p = path.to_string_lossy().into_owned();
        let _ = std::process::Command::new("icacls").args([p.as_str(), "/inheritance:r", "/grant:r", "*S-1-5-18:F", "*S-1-5-32-544:F"]).output();
    }
    Ok(())
}

// ------------------------------------------------------------ postazioni

/// Postazione: segue la versione del principale. Ogni minuto confronta la
/// propria versione con quella del principale e, se diversa, scarica il
/// pacchetto dal principale (o, se non riesce, la stessa versione da GitHub)
/// e lo installa.
pub async fn follow_servers(data_dir: PathBuf, stop: impl std::future::Future<Output = ()>) {
    let mut failed: Option<(Version, std::time::Instant)> = None;
    let mut attempted: Option<(Version, std::time::Instant)> = None;
    tokio::pin!(stop);
    loop {
        // Il principale predefinito (abbinato), ritrovato anche se ha
        // cambiato indirizzo.
        match crate::net::Connector::system().connect(None).await {
            Ok(api) => match follow_once(&api, &data_dir, &mut attempted, &mut failed).await {
                Ok(Some(v)) => tracing::info!("allineamento al server: installo la versione {v}"),
                Ok(None) => {}
                Err(e) => tracing::debug!("allineamento al server: {e:#}"),
            },
            Err(e) => tracing::debug!("allineamento: nessun server ({e:#})"),
        }
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(60)) => {}
            _ = &mut stop => return,
        }
    }
}

async fn follow_once(api: &ApiClient, data_dir: &Path, attempted: &mut Option<(Version, std::time::Instant)>, failed: &mut Option<(Version, std::time::Instant)>) -> anyhow::Result<Option<Version>> {
    let info = api.info().await?;
    let server_v = Version::parse(&info.version).ok_or_else(|| lanusb_core::tr!(anyhow::anyhow!("versione del server illeggibile"), anyhow::anyhow!("unreadable server version")))?;
    let own = Version::current();
    // Tentativo fatto da più di 15 minuti e versione ancora diversa: fallito.
    if let Some((v, t)) = *attempted {
        if t.elapsed() > Duration::from_secs(900) && own != v {
            *failed = Some((v, std::time::Instant::now()));
            *attempted = None;
        } else if own != v {
            return Ok(None);
        }
    }
    // Dopo un fallimento si riprova la stessa versione dopo un'ora.
    let failed_recently = failed.filter(|(_, t)| t.elapsed() < Duration::from_secs(3600)).map(|(v, _)| v);
    if !update::client_should_follow(own, server_v, failed_recently) {
        return Ok(None);
    }
    let target = PackageTarget::current().ok_or_else(|| lanusb_core::tr!(anyhow::anyhow!("sistema non supportato"), anyhow::anyhow!("unsupported system")))?;
    // Prima dal server; se non riesce (pacchetto mancante, rete lenta,
    // impronta diversa) la stessa versione da GitHub.
    let mut repo = update::DEFAULT_REPO.to_string();
    let from_server = async {
        let status = api.update_status().await?;
        if let Some(r) = status.settings.as_ref().map(|s| s.repo.trim()).filter(|r| !r.is_empty()) {
            repo = r.to_string();
        }
        let (_, sha) = status.packages.get(&target).cloned().ok_or_else(|| lanusb_core::tr!(anyhow::anyhow!("il server non ha il pacchetto per questo sistema"), anyhow::anyhow!("the server does not have the package for this system")))?;
        let bytes = api.update_package(target).await?;
        if update::sha256_hex(&bytes) != sha {
            lanusb_core::tr!(anyhow::bail!("pacchetto ricevuto dal server con impronta diversa: scartato"), anyhow::bail!("package received from the server with a different checksum: discarded"));
        }
        anyhow::Ok(bytes)
    };
    let bytes = match from_server.await {
        Ok(b) => b,
        Err(e) => {
            tracing::warn!("allineamento: dal server non riuscito ({e:#}), scarico la versione {server_v} da GitHub");
            package_from_github(&repo, server_v, target).await.map_err(|g| anyhow::anyhow!("server: {e:#}; GitHub: {g:#}"))?
        }
    };
    let dir = data_dir.join("updates");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(target.asset_name(server_v));
    std::fs::write(&path, &bytes)?;
    spawn_installer(target, &path)?;
    *attempted = Some((server_v, std::time::Instant::now()));
    Ok(Some(server_v))
}

/// Pacchetto della versione `version` per `target` dalla release pubblica di
/// GitHub, verificato con SHA256SUMS.txt della stessa release.
async fn package_from_github(repo: &str, version: Version, target: PackageTarget) -> anyhow::Result<Vec<u8>> {
    package_from_github_at("https://api.github.com", repo, version, target).await
}

/// Come [`package_from_github`], con l'indirizzo dell'API (per le prove).
#[doc(hidden)]
pub async fn package_from_github_at(api_base: &str, repo: &str, version: Version, target: PackageTarget) -> anyhow::Result<Vec<u8>> {
    let http = reqwest::Client::builder().user_agent("LanUSB-updater").timeout(Duration::from_secs(900)).build()?;
    let get = |url: &str, accept: &'static str| http.get(url).header("Accept", accept).header("X-GitHub-Api-Version", "2022-11-28");
    let body = get(&format!("{api_base}/repos/{repo}/releases/tags/v{version}"), "application/vnd.github+json").send().await?.error_for_status()?.text().await?;
    let rel = update::all_releases(&format!("[{body}]"), true).into_iter().find(|r| r.version == version).ok_or_else(|| lanusb_core::tr!(anyhow::anyhow!("release {version} non trovata"), anyhow::anyhow!("release {version} not found")))?;
    let name = target.asset_name(version);
    let sums_asset = rel.assets.iter().find(|a| a.name == "SHA256SUMS.txt").ok_or_else(|| anyhow::anyhow!("SHA256SUMS.txt?"))?;
    let asset = rel.assets.iter().find(|a| a.name == name).ok_or_else(|| lanusb_core::tr!(anyhow::anyhow!("{name} non c'è nella release"), anyhow::anyhow!("{name} is not in the release")))?;
    let sums = update::parse_sha256sums(&get(&sums_asset.api_url, "application/octet-stream").send().await?.error_for_status()?.text().await?);
    let want = sums.get(&name).ok_or_else(|| lanusb_core::tr!(anyhow::anyhow!("{name} senza impronta in SHA256SUMS.txt"), anyhow::anyhow!("{name} without a checksum in SHA256SUMS.txt")))?;
    let bytes = get(&asset.api_url, "application/octet-stream").send().await?.error_for_status()?.bytes().await?.to_vec();
    if &update::sha256_hex(&bytes) != want {
        lanusb_core::tr!(anyhow::bail!("{name}: impronta diversa da quella pubblicata, non lo uso"), anyhow::bail!("{name}: checksum differs from the published one, not using it"));
    }
    Ok(bytes)
}
