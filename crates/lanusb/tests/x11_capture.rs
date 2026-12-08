//! Cattura e input veri su X11 (Debian). Serve uno schermo: si lancia a
//! mano con `DISPLAY=:N cargo test --test x11_capture -- --ignored`
//! (con Xvfb, xterm, xdotool e ffmpeg installati).

#![cfg(target_os = "linux")]

use lanusb::remote::{surface_for, ViewerMsg};
use lanusb_core::autoshare::remoteapp::RemoteAppConfig;
use std::time::{Duration, Instant};

#[test]
#[ignore]
fn xterm_window_is_captured_and_typed_into() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("scritto.txt");
    let mut child = std::process::Command::new("xterm").args(["-geometry", "81x25", "-e", "sh", "-c", &format!("cat > {}", out.display())]).spawn().expect("xterm");
    let app = RemoteAppConfig { name: "xterm".into(), exe: "/usr/bin/xterm".into(), ..Default::default() };
    let mut s = surface_for(&app, Some(child.id()), 10).expect("cattura X11");

    let t = Instant::now();
    let win = loop {
        if let Some(w) = s.locate().unwrap() {
            break w;
        }
        assert!(t.elapsed() < Duration::from_secs(10), "finestra di xterm non trovata");
        std::thread::sleep(Duration::from_millis(200));
    };
    assert!(win.w > 300 && win.h > 200, "{win:?}");

    let t = Instant::now();
    let frame = loop {
        if let Some(f) = s.grab().unwrap_or(None) {
            break f;
        }
        assert!(t.elapsed() < Duration::from_secs(10), "nessuna immagine da ffmpeg");
        std::thread::sleep(Duration::from_millis(100));
    };
    assert_eq!(&frame[..2], &[0xFF, 0xD8]);
    std::fs::write(std::env::temp_dir().join("lanusb-x11-frame.jpg"), &frame).unwrap();

    // Clic nella finestra, poi testo e Invio dalla "postazione".
    s.inject(&ViewerMsg::Down { b: 0, x: 0.5, y: 0.5 }).unwrap();
    s.inject(&ViewerMsg::Up { b: 0, x: 0.5, y: 0.5 }).unwrap();
    s.inject(&ViewerMsg::Text { text: "ciao lanusb".into() }).unwrap();
    s.inject(&ViewerMsg::Key { code: "Enter".into(), down: true }).unwrap();
    s.inject(&ViewerMsg::Key { code: "Enter".into(), down: false }).unwrap();
    let t = Instant::now();
    loop {
        let got = std::fs::read_to_string(&out).unwrap_or_default();
        if got.contains("ciao lanusb\n") {
            break;
        }
        assert!(t.elapsed() < Duration::from_secs(5), "testo non arrivato: {got:?}");
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = child.kill();
    let _ = child.wait();
}
