//! Aggiornamenti: il principale legge le versioni da un GitHub finto,
//! scarica i pacchetti verificando le impronte e li tiene per le postazioni.

use axum::routing::get;
use axum::Router;
use lanusb::updater::Updater;
use lanusb_core::update::{sha256_hex, PackageTarget, ServerDecision, UpdateSettings, Version};

async fn fake_github(win: Vec<u8>, deb: Vec<u8>, tamper: bool) -> String {
    fake_github_at(Version(Version::current().0, Version::current().1 + 1, 0), win, deb, tamper).await
}

async fn fake_github_at(next: Version, win: Vec<u8>, deb: Vec<u8>, tamper: bool) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let sums = format!("{}  {}\n{}  {}\n", sha256_hex(&win), PackageTarget::WindowsX64.asset_name(next), sha256_hex(if tamper { b"altro" } else { &deb }), PackageTarget::DebianAmd64.asset_name(next));
    let releases = serde_json::json!([{
        "tag_name": format!("v{next}"), "draft": false, "prerelease": false, "body": "Novità",
        "assets": [
            {"name": PackageTarget::WindowsX64.asset_name(next), "url": format!("{base}/a/1"), "size": win.len()},
            {"name": PackageTarget::DebianAmd64.asset_name(next), "url": format!("{base}/a/2"), "size": deb.len()},
            {"name": "SHA256SUMS.txt", "url": format!("{base}/a/3"), "size": sums.len()}
        ]
    }])
    .to_string();
    let tag = serde_json::from_str::<serde_json::Value>(&releases).unwrap()[0].to_string();
    let app = Router::new()
        .route("/repos/o/r/releases", get(move || async move { releases }))
        .route(&format!("/repos/o/r/releases/tags/v{next}"), get(move || async move { tag }))
        .route("/a/1", get(move || async move { win }))
        .route("/a/2", get(move || async move { deb }))
        .route("/a/3", get(move || async move { sums }));
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    base
}

#[tokio::test]
async fn server_downloads_and_verifies_new_version() {
    let dir = tempfile::tempdir().unwrap();
    let base = fake_github(b"setup windows".to_vec(), b"pacchetto debian".to_vec(), false).await;
    let up = Updater::new(dir.path(), Some(base)).unwrap();
    up.set_settings(UpdateSettings { repo: "o/r".into(), token: Some("github_pat_prova".into()), ..Default::default() }).unwrap();
    let d = up.check().await.unwrap();
    let ServerDecision::Download(rel) = d else { panic!("{d:?}") };
    assert!(rel.version > Version::current());
    let st = up.status();
    assert_eq!(st.latest, Some(rel.version));
    assert!(st.token_set);
    assert!(st.settings.unwrap().token.is_none(), "il token non esce dalle API");
    let file = dir.path().join("updates").join(rel.version.to_string()).join(PackageTarget::DebianAmd64.asset_name(rel.version));
    assert_eq!(std::fs::read(file).unwrap(), b"pacchetto debian");
    // Il token è salvato in un file riservato.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(dir.path().join("update.json")).unwrap().permissions().mode() & 0o777, 0o600);
    }
}

#[tokio::test]
async fn tampered_package_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let base = fake_github(b"setup".to_vec(), b"deb".to_vec(), true).await;
    let up = Updater::new(dir.path(), Some(base)).unwrap();
    up.set_settings(UpdateSettings { repo: "o/r".into(), ..Default::default() }).unwrap();
    let e = up.check().await.unwrap_err().to_string();
    assert!(e.contains("impronta diversa"), "{e}");
}

/// Postazione: se il server non dà il pacchetto, la stessa versione da GitHub.
#[tokio::test]
async fn workstation_falls_back_to_github_for_the_server_version() {
    let base = fake_github(b"setup windows".to_vec(), b"pacchetto debian".to_vec(), false).await;
    let next = Version(Version::current().0, Version::current().1 + 1, 0);
    let deb = lanusb::updater::package_from_github_at(&base, "o/r", next, PackageTarget::DebianAmd64).await.unwrap();
    assert_eq!(deb, b"pacchetto debian");
    // Impronta che non torna: rifiutato.
    let bad = fake_github(b"setup".to_vec(), b"deb".to_vec(), true).await;
    let e = lanusb::updater::package_from_github_at(&bad, "o/r", next, PackageTarget::DebianAmd64).await.unwrap_err().to_string();
    assert!(e.contains("impronta diversa"), "{e}");
    // Versione che non esiste su GitHub.
    assert!(lanusb::updater::package_from_github_at(&base, "o/r", Version(9, 9, 9), PackageTarget::DebianAmd64).await.is_err());
}

#[tokio::test]
async fn a_test_version_can_go_back_to_the_official_one() {
    let old = Version(0, 1, 0);
    let dir = tempfile::tempdir().unwrap();
    let base = fake_github_at(old, b"setup".to_vec(), b"deb".to_vec(), false).await;
    let up = Updater::new(dir.path(), Some(base)).unwrap();
    up.set_settings(UpdateSettings { repo: "o/r".into(), ..Default::default() }).unwrap();
    assert!(up.go_back().is_err(), "senza controllo non si sa a cosa tornare");
    assert_eq!(up.check().await.unwrap(), ServerDecision::UpToDate, "da sola non torna mai indietro");
    let st = up.status();
    assert_eq!((st.official, st.latest, st.installing), (Some(old), None, false));
    // Solo il pacchetto di questo sistema, verificato.
    if PackageTarget::current() == Some(PackageTarget::DebianAmd64) {
        up.fetch_version(old).await.unwrap();
        let d = dir.path().join("updates").join("0.1.0");
        assert_eq!(std::fs::read(d.join(PackageTarget::DebianAmd64.asset_name(old))).unwrap(), b"deb");
        assert_eq!(std::fs::read_dir(d).unwrap().count(), 1);
    }
}
