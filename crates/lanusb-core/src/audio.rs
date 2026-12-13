//! **Audio in rete** (vedi docs/AUDIO.md): microfoni, schede audio e schede
//! di acquisizione. Qui la parte senza sistema: formato del flusso, scelta
//! del dispositivo nell'elenco di ffmpeg, schede audio professionali.

use crate::model::UsbDeviceInfo;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Formato del flusso PCM in rete (intero con segno, little endian).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioFormat {
    pub rate: u32,
    pub channels: u16,
    /// 16 o 24 bit.
    pub bits: u16,
}

impl Default for AudioFormat {
    fn default() -> Self {
        Self { rate: 48_000, channels: 2, bits: 16 }
    }
}

impl AudioFormat {
    /// Byte per campione di tutti i canali.
    pub fn frame_bytes(&self) -> usize {
        self.channels as usize * (self.bits as usize / 8)
    }

    /// Byte in `ms` millisecondi (multiplo di un campione).
    pub fn bytes_for_ms(&self, ms: u32) -> usize {
        (self.rate as usize * ms as usize / 1000).max(1) * self.frame_bytes()
    }

    /// Formato dalle richieste della postazione, entro limiti ragionevoli.
    pub fn from_query(rate: Option<u32>, channels: Option<u16>, bits: Option<u16>) -> Self {
        let d = Self::default();
        let rate = match rate {
            Some(r @ (8_000 | 16_000 | 22_050 | 24_000 | 32_000 | 44_100 | 48_000 | 88_200 | 96_000 | 176_400 | 192_000)) => r,
            _ => d.rate,
        };
        Self { rate, channels: channels.filter(|c| (1..=32).contains(c)).unwrap_or(d.channels), bits: if bits == Some(24) { 24 } else { 16 } }
    }

    /// Nome del formato per ffmpeg (`-f`).
    pub fn ffmpeg_format(&self) -> &'static str {
        if self.bits == 24 {
            "s24le"
        } else {
            "s16le"
        }
    }

    /// Intestazione WAV per un flusso senza fine (dimensioni al massimo):
    /// la leggono OBS (Sorgente multimediale), ffmpeg, VLC e i browser.
    pub fn wav_header(&self) -> [u8; 44] {
        let mut h = [0u8; 44];
        let byte_rate = self.rate * self.frame_bytes() as u32;
        h[0..4].copy_from_slice(b"RIFF");
        h[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
        h[8..12].copy_from_slice(b"WAVE");
        h[12..16].copy_from_slice(b"fmt ");
        h[16..20].copy_from_slice(&16u32.to_le_bytes());
        h[20..22].copy_from_slice(&1u16.to_le_bytes()); // PCM
        h[22..24].copy_from_slice(&self.channels.to_le_bytes());
        h[24..28].copy_from_slice(&self.rate.to_le_bytes());
        h[28..32].copy_from_slice(&byte_rate.to_le_bytes());
        h[32..34].copy_from_slice(&(self.frame_bytes() as u16).to_le_bytes());
        h[34..36].copy_from_slice(&self.bits.to_le_bytes());
        h[36..40].copy_from_slice(b"data");
        h[40..44].copy_from_slice(&(u32::MAX - 36).to_le_bytes());
        h
    }

    /// Legge l'intestazione WAV di un flusso (quella di [`Self::wav_header`]
    /// o di un file PCM qualsiasi). Restituisce il formato e dove iniziano i dati.
    pub fn parse_wav(b: &[u8]) -> Option<(Self, usize)> {
        if b.len() < 12 || &b[0..4] != b"RIFF" || &b[8..12] != b"WAVE" {
            return None;
        }
        let mut pos = 12;
        let mut fmt = None;
        while pos + 8 <= b.len() {
            let id = &b[pos..pos + 4];
            let len = u32::from_le_bytes(b[pos + 4..pos + 8].try_into().ok()?) as usize;
            let body = pos + 8;
            if id == b"fmt " && body + 16 <= b.len() {
                let tag = u16::from_le_bytes([b[body], b[body + 1]]);
                if tag != 1 && tag != 0xFFFE {
                    return None;
                }
                let channels = u16::from_le_bytes([b[body + 2], b[body + 3]]);
                let rate = u32::from_le_bytes(b[body + 4..body + 8].try_into().ok()?);
                let bits = u16::from_le_bytes([b[body + 14], b[body + 15]]);
                fmt = Some(Self { rate, channels, bits });
            } else if id == b"data" {
                return fmt.map(|f| (f, body));
            }
            pos = body.checked_add(len + (len & 1))?;
        }
        None
    }
}

/// Produttori di schede audio professionali: il loro pannello di controllo
/// e l'ASIO servono sul PC dove si registra, quindi si consiglia USB fisico
/// (l'audio in rete resta per ascoltare o registrare gli ingressi).
pub const PRO_AUDIO_VENDORS: &[(u16, &str)] = &[
    (0x1235, "Focusrite"),
    (0x07fd, "MOTU"),
    (0x2a39, "RME"),
    (0x0424, "RME"),
    (0x2708, "Audient"),
    (0x2b5a, "Universal Audio"),
    (0x1397, "Behringer"),
    (0x194f, "PreSonus"),
    (0x17cc, "Native Instruments"),
    (0x0499, "Steinberg/Yamaha"),
    (0x0582, "Roland"),
    (0x1686, "Zoom"),
    (0x1c75, "Arturia"),
    (0x0763, "M-Audio"),
    (0x0a07, "Apogee"),
    (0x2573, "ESI"),
    (0x0d8c, "C-Media"),
];

/// Scheda audio professionale (dal produttore). I microfoni USB di questi
/// produttori (es. i Rode) restano «audio in rete».
pub fn is_pro_interface(dev: &UsbDeviceInfo) -> bool {
    let Some(vid) = dev.vid else { return false };
    // C-Media fa soprattutto chip per cuffie e schede economiche.
    vid != 0x0d8c && PRO_AUDIO_VENDORS.iter().any(|(v, _)| *v == vid)
}

/// Il dispositivo ha un'interfaccia audio USB (classe 1): microfono, scheda
/// audio, cuffie o la parte audio di una scheda di acquisizione.
pub fn has_usb_audio(dev: &UsbDeviceInfo) -> bool {
    dev.interface_classes.contains(&1) || dev.interfaces.iter().any(|i| i.class == 1)
}

/// Ingressi audio nell'elenco di ffmpeg (DirectShow: `"Nome" (audio)`;
/// AVFoundation: sezione «audio devices» con `[0] Nome`).
pub fn parse_audio_list(stderr: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut in_audio = false;
    for line in stderr.lines() {
        if line.contains("(audio)") {
            if let Some(name) = line.split('"').nth(1) {
                out.push(name.to_string());
            }
            continue;
        }
        if line.contains("AVFoundation audio devices") {
            in_audio = true;
            continue;
        }
        if line.contains("AVFoundation video devices") {
            in_audio = false;
            continue;
        }
        if in_audio && line.contains("] [") {
            if let Some((_, name)) = line.rsplit("] [").next().and_then(|r| r.split_once("] ")) {
                out.push(name.trim().to_string());
            }
        }
    }
    out
}

/// Il nome che corrisponde meglio al dispositivo USB (parole in comune).
/// Il microfono virtuale di LanUSB non si cattura mai.
pub fn pick_input(inputs: &[String], description: &str) -> Option<String> {
    let real: Vec<&String> = inputs.iter().filter(|n| !is_own_virtual(n)).collect();
    if real.len() == 1 {
        return real.first().map(|s| s.to_string());
    }
    let words: Vec<String> = description.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| w.len() >= 3).map(String::from).collect();
    real.iter()
        .map(|n| {
            let lc = n.to_lowercase();
            (words.iter().filter(|w| lc.contains(w.as_str())).count(), *n)
        })
        .filter(|(c, _)| *c > 0)
        .max_by_key(|(c, _)| *c)
        .map(|(_, n)| n.clone())
}

/// Nome del microfono virtuale di LanUSB sulle postazioni.
pub const VIRTUAL_MIC: &str = "LanUSB Microfono";

/// Dispositivi virtuali (di LanUSB o cavi audio) da non catturare mai come
/// «il microfono vero».
pub fn is_own_virtual(name: &str) -> bool {
    let l = name.to_lowercase();
    l.starts_with(&VIRTUAL_MIC.to_lowercase()) || l.contains("lanusb")
}

/// Debian: numero della scheda ALSA del dispositivo sulla porta `busid`
/// (`/sys/class/sound/cardN/device` porta all'interfaccia `…/1-4:1.0`).
pub fn alsa_card(sys_class_sound: &Path, busid: &str) -> Option<u32> {
    let mut cards: Vec<u32> = Vec::new();
    for e in std::fs::read_dir(sys_class_sound).ok()?.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Some(n) = name.strip_prefix("card").and_then(|n| n.parse::<u32>().ok()) else { continue };
        let dev: PathBuf = std::fs::canonicalize(e.path().join("device")).unwrap_or_default();
        let dev = dev.to_string_lossy();
        if dev.contains(&format!("/{busid}:")) || dev.ends_with(&format!("/{busid}")) {
            cards.push(n);
        }
    }
    cards.sort();
    cards.first().copied()
}

/// Cavi audio virtuali già installati su Windows, in ordine di preferenza:
/// (parte del nome dell'uscita in cui scrivere, nome del microfono che ne
/// esce). Il primo è il driver di LanUSB.
pub const WINDOWS_VIRTUAL_CABLES: &[(&str, &str)] = &[
    ("Virtual Audio Driver", "Virtual Mic Driver"),
    ("CABLE Input", "CABLE Output"),
    ("VoiceMeeter Input", "VoiceMeeter Output"),
    ("Line 1", "Line 1"),
];

/// L'uscita virtuale da usare tra quelle del sistema (se c'è).
pub fn pick_virtual_cable(outputs: &[String]) -> Option<(String, &'static str)> {
    WINDOWS_VIRTUAL_CABLES.iter().find_map(|(out, mic)| outputs.iter().find(|o| o.to_lowercase().contains(&out.to_lowercase())).map(|o| (o.clone(), *mic)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_header_round_trip() {
        let f = AudioFormat { rate: 48_000, channels: 2, bits: 16 };
        let h = f.wav_header();
        assert_eq!(&h[0..4], b"RIFF");
        assert_eq!(AudioFormat::parse_wav(&h), Some((f, 44)));
        assert_eq!(f.bytes_for_ms(10), 1920);
        let f24 = AudioFormat { rate: 96_000, channels: 8, bits: 24 };
        assert_eq!(AudioFormat::parse_wav(&f24.wav_header()).map(|x| x.0), Some(f24));
        assert_eq!(f24.frame_bytes(), 24);
    }

    #[test]
    fn query_limits() {
        assert_eq!(AudioFormat::from_query(None, None, None), AudioFormat::default());
        assert_eq!(AudioFormat::from_query(Some(12345), Some(0), Some(32)), AudioFormat::default());
        assert_eq!(AudioFormat::from_query(Some(96_000), Some(4), Some(24)), AudioFormat { rate: 96_000, channels: 4, bits: 24 });
    }

    #[test]
    fn dshow_and_avfoundation_lists() {
        let dshow = r#"[dshow @ 0000] "HD Webcam C920" (video)
[dshow @ 0000]   Alternative name "@device_pnp_\\?\usb#vid_046d"
[dshow @ 0000] "Microfono (Shure MV7)" (audio)
[dshow @ 0000] "Analogue 1 + 2 (Focusrite USB Audio)" (audio)
[dshow @ 0000] "LanUSB Microfono (Virtual Mic Driver)" (audio)"#;
        let l = parse_audio_list(dshow);
        assert_eq!(l, vec!["Microfono (Shure MV7)", "Analogue 1 + 2 (Focusrite USB Audio)", "LanUSB Microfono (Virtual Mic Driver)"]);
        assert_eq!(pick_input(&l, "Shure MV7").as_deref(), Some("Microfono (Shure MV7)"));
        assert_eq!(pick_input(&l, "Scarlett 2i2 USB (Focusrite)").as_deref(), Some("Analogue 1 + 2 (Focusrite USB Audio)"));
        assert_eq!(pick_input(&l, "LanUSB"), None);

        let avf = "[AVFoundation indev @ 0x1] AVFoundation video devices:\n[AVFoundation indev @ 0x1] [0] FaceTime HD Camera\n[AVFoundation indev @ 0x1] AVFoundation audio devices:\n[AVFoundation indev @ 0x1] [0] MacBook Pro Microphone\n[AVFoundation indev @ 0x1] [1] Scarlett Solo USB\n";
        assert_eq!(parse_audio_list(avf), vec!["MacBook Pro Microphone", "Scarlett Solo USB"]);
    }

    #[test]
    fn pro_interfaces_and_cables() {
        let mut d = UsbDeviceInfo { vid: Some(0x1235), pid: Some(0x8210), description: "Scarlett 2i2".into(), interface_classes: vec![1, 1, 255], ..Default::default() };
        assert!(is_pro_interface(&d) && has_usb_audio(&d));
        d.vid = Some(0x14ed); // Shure
        assert!(!is_pro_interface(&d));
        let outs = vec!["Altoparlanti (Realtek)".to_string(), "CABLE Input (VB-Audio Virtual Cable)".to_string()];
        assert_eq!(pick_virtual_cable(&outs), Some(("CABLE Input (VB-Audio Virtual Cable)".into(), "CABLE Output")));
        assert_eq!(pick_virtual_cable(&outs[..1]), None);
    }

    #[cfg(unix)]
    #[test]
    fn alsa_card_by_port() {
        let t = tempfile::tempdir().unwrap();
        let devs = t.path().join("devices/usb1/1-4/1-4:1.0");
        std::fs::create_dir_all(&devs).unwrap();
        let other = t.path().join("devices/pci/0000:00:1f.3");
        std::fs::create_dir_all(&other).unwrap();
        let cls = t.path().join("class");
        for (card, target) in [("card0", &other), ("card2", &devs)] {
            std::fs::create_dir_all(cls.join(card)).unwrap();
            std::os::unix::fs::symlink(target, cls.join(card).join("device")).unwrap();
        }
        assert_eq!(alsa_card(&cls, "1-4"), Some(2));
        assert_eq!(alsa_card(&cls, "3-1"), None);
    }
}
