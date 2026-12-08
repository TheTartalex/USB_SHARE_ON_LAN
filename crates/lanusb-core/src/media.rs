//! Flussi video ad alte prestazioni (webcam 4K) in AutoShare:
//! chi fa il lavoro pesante?
//!
//! Il PC server può essere poco potente. Le strategie, dalla più leggera
//! per il server alla più pesante:
//!
//! 1. **Inoltro diretto** ([`Strategy::Passthrough`]): quasi tutte le webcam
//!    4K producono già un flusso compresso (MJPEG o H.264). Il server lo
//!    inoltra così com'è e ogni postazione lo decodifica. Il server non
//!    codifica nulla: costa solo rete.
//! 2. **Ripetitore su una postazione** ([`Strategy::Relay`]): se la rete del
//!    server non basta per tutti, il server manda *un solo* flusso alla
//!    postazione più adatta, che lo ridistribuisce (ed eventualmente lo
//!    ricodifica in H.264/H.265 con la sua scheda video). Il carico passa
//!    al client.
//! 3. **Ricodifica sul server** ([`Strategy::ServerTranscode`]): solo se il
//!    server ha un codificatore hardware libero o CPU in abbondanza.
//! 4. **Riduzione** ([`Strategy::Degrade`]): se nessuna combinazione regge,
//!    si propone una modalità più leggera invece di dare un video a scatti.
//!
//! La scelta è automatica, in base a misure di ogni PC ([`NodeCaps`]):
//! codificatori hardware, potenza CPU, carico attuale, velocità di rete.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VideoFormat {
    /// Non compresso (YUY2 = 16 bit/pixel, NV12 = 12).
    Raw { bits_per_pixel: u32 },
    Mjpeg,
    H264,
    H265,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Codec {
    H264,
    H265,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct StreamSpec {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub format: VideoFormat,
}

impl StreamSpec {
    pub fn mpix_per_sec(&self) -> f64 {
        self.width as f64 * self.height as f64 * self.fps as f64 / 1e6
    }

    /// Banda stimata in Mbit/s (valori prudenti per video da webcam).
    pub fn bitrate_mbps(&self) -> f64 {
        let bpp = match self.format {
            VideoFormat::Raw { bits_per_pixel } => bits_per_pixel as f64,
            VideoFormat::Mjpeg => 0.5,
            VideoFormat::H264 => CODEC_BPP_H264,
            VideoFormat::H265 => CODEC_BPP_H265,
        };
        self.mpix_per_sec() * bpp
    }

    fn encoded_mbps(&self, codec: Codec) -> f64 {
        self.mpix_per_sec()
            * match codec {
                Codec::H264 => CODEC_BPP_H264,
                Codec::H265 => CODEC_BPP_H265,
            }
    }
}

const CODEC_BPP_H264: f64 = 0.08;
const CODEC_BPP_H265: f64 = 0.05;
/// Quota della rete utilizzabile per il video (il resto per stampe, USB/IP…).
pub const LINK_HEADROOM: f64 = 0.7;
/// Preferenza per il server a parità di capacità (un passaggio di rete in meno).
const SERVER_BONUS: f64 = 1.1;

/// Capacità misurate di un PC.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NodeCaps {
    pub id: String,
    pub is_server: bool,
    /// Capacità di codifica software stimata, in Mpixel/s (CPU scarica).
    pub cpu_encode_mpix: f64,
    /// Codificatori hardware disponibili (NVENC, Quick Sync, AMF, VAAPI…).
    pub hw_encoders: Vec<Codec>,
    /// Carico CPU attuale, 0..1.
    pub cpu_load: f64,
    /// Velocità del collegamento di rete in Mbit/s.
    pub link_mbps: f64,
}

impl NodeCaps {
    fn budget_mbps(&self) -> f64 {
        self.link_mbps * LINK_HEADROOM
    }

    /// Punteggio di codifica per `spec` in `codec`: `None` se non ce la fa.
    /// Hardware libero batte sempre il software.
    fn encode_score(&self, spec: &StreamSpec, codec: Codec) -> Option<(f64, bool)> {
        let bonus = if self.is_server { SERVER_BONUS } else { 1.0 };
        if self.hw_encoders.contains(&codec) && self.cpu_load < 0.9 {
            return Some((1000.0 * bonus * (1.0 - self.cpu_load), true));
        }
        let spare = self.cpu_encode_mpix * (1.0 - self.cpu_load.clamp(0.0, 1.0));
        let need = spec.mpix_per_sec();
        // Margine: la codifica software non deve saturare la CPU.
        (spare >= need * 1.25).then_some((spare / need * bonus, false))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "strategy", rename_all = "snake_case")]
pub enum Strategy {
    Passthrough,
    ServerTranscode { codec: Codec, hardware: bool },
    Relay { relay: String, transcode: Option<Codec>, hardware: bool },
    Degrade { suggestion: StreamSpec },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StreamPlan {
    pub strategy: Strategy,
    /// Banda in uscita dal server (Mbit/s).
    pub server_uplink_mbps: f64,
    /// Spiegazione per l'interfaccia/diagnostica.
    pub reason: String,
}

/// Sceglie la strategia per distribuire `spec` dal `server` a `viewers`
/// postazioni (scelte tra `clients`).
pub fn plan_stream(spec: &StreamSpec, server: &NodeCaps, clients: &[NodeCaps], viewers: &[String]) -> StreamPlan {
    let n = viewers.len().max(1) as f64;
    let native = spec.bitrate_mbps();
    let budget = server.budget_mbps();
    let compressed = !matches!(spec.format, VideoFormat::Raw { .. });
    let codecs = [Codec::H264, Codec::H265];

    // 1. Inoltro diretto del flusso compresso della webcam.
    if compressed && native * n <= budget {
        return StreamPlan {
            strategy: Strategy::Passthrough,
            server_uplink_mbps: native * n,
            reason: crate::tr!(format!("flusso della webcam inoltrato senza ricodifica: {:.0} Mbit/s × {} postazioni", native, n as u32), format!("webcam stream forwarded without re-encoding: {:.0} Mbit/s × {} workstations", native, n as u32)),
        };
    }

    // Candidati per la ricodifica: server e postazioni, il migliore per primo.
    let mut options: Vec<(f64, &NodeCaps, Codec, bool)> = Vec::new();
    for node in std::iter::once(server).chain(clients.iter()) {
        for codec in codecs {
            if let Some((score, hw)) = node.encode_score(spec, codec) {
                options.push((score, node, codec, hw));
            }
        }
    }
    options.sort_by(|a, b| b.0.total_cmp(&a.0));

    // Con molte postazioni il ripetitore preferito è una di loro (riceve comunque il video).
    let relay_ok = |node: &NodeCaps, out_mbps: f64| -> bool {
        !node.is_server && native <= budget && native + out_mbps * (n - 1.0) <= node.budget_mbps() + native
    };

    for (_, node, codec, hw) in &options {
        let enc = spec.encoded_mbps(*codec);
        if node.is_server {
            if enc * n <= budget {
                return StreamPlan {
                    strategy: Strategy::ServerTranscode { codec: *codec, hardware: *hw },
                    server_uplink_mbps: enc * n,
                    reason: crate::tr!(format!("il server ricodifica in {codec:?} ({}) e invia a tutte le postazioni", if *hw { "hardware" } else { "CPU" }), format!("the server re-encodes to {codec:?} ({}) and sends to all workstations", if *hw { "hardware" } else { "CPU" })),
                };
            }
        } else if relay_ok(node, enc) {
            return StreamPlan {
                strategy: Strategy::Relay { relay: node.id.clone(), transcode: Some(*codec), hardware: *hw },
                server_uplink_mbps: native,
                reason: crate::tr!(format!(
                    "il server invia un solo flusso a {}, che ricodifica in {codec:?} ({}) e lo ridistribuisce: carico spostato sulla postazione",
                    node.id,
                    if *hw { "hardware" } else { "CPU" }
                ), format!(
                    "the server sends a single stream to {}, which re-encodes it to {codec:?} ({}) and redistributes it: load moved to the workstation",
                    node.id,
                    if *hw { "hardware" } else { "CPU" }
                )),
            };
        }
    }

    // 2b. Ripetitore senza ricodifica (flusso già compresso, rete del server satura).
    if compressed {
        if let Some(relay) = clients
            .iter()
            .filter(|c| viewers.contains(&c.id) && relay_ok(c, native))
            .max_by(|a, b| a.link_mbps.total_cmp(&b.link_mbps))
        {
            return StreamPlan {
                strategy: Strategy::Relay { relay: relay.id.clone(), transcode: None, hardware: false },
                server_uplink_mbps: native,
                reason: crate::tr!(format!("il server invia un solo flusso a {}, che lo ridistribuisce", relay.id), format!("the server sends a single stream to {}, which redistributes it", relay.id)),
            };
        }
    }

    // 4. Nessuna combinazione regge: proposta più leggera.
    let suggestion = if compressed || spec.height > 1080 {
        StreamSpec { width: 1920, height: 1080, fps: spec.fps.min(30), format: VideoFormat::Mjpeg }
    } else {
        StreamSpec { fps: spec.fps.min(15), ..*spec }
    };
    StreamPlan {
        strategy: Strategy::Degrade { suggestion },
        server_uplink_mbps: 0.0,
        reason: crate::tr!(format!(
            "{}x{}@{} ({:.0} Mbit/s) non è distribuibile a {} postazioni con questi PC e questa rete: proposta {}x{}@{}",
            spec.width, spec.height, spec.fps, native, n as u32, suggestion.width, suggestion.height, suggestion.fps
        ), format!(
            "{}x{}@{} ({:.0} Mbit/s) cannot be distributed to {} workstations with these PCs and this network: proposed {}x{}@{}",
            spec.width, spec.height, spec.fps, native, n as u32, suggestion.width, suggestion.height, suggestion.fps
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: &str, server: bool, cpu: f64, hw: &[Codec], load: f64, link: f64) -> NodeCaps {
        NodeCaps { id: id.into(), is_server: server, cpu_encode_mpix: cpu, hw_encoders: hw.to_vec(), cpu_load: load, link_mbps: link }
    }

    fn uhd(format: VideoFormat) -> StreamSpec {
        StreamSpec { width: 3840, height: 2160, fps: 30, format }
    }

    fn weak_server() -> NodeCaps {
        node("PC-Stampa", true, 60.0, &[], 0.3, 1000.0)
    }

    fn strong_clients() -> Vec<NodeCaps> {
        vec![
            node("Banco-1", false, 400.0, &[Codec::H264, Codec::H265], 0.2, 1000.0),
            node("Reception", false, 150.0, &[], 0.1, 1000.0),
            node("Ritocco-2", false, 300.0, &[Codec::H264], 0.5, 1000.0),
        ]
    }

    fn viewers(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn mjpeg_4k_to_two_viewers_is_passthrough() {
        // 4K30 MJPEG ≈ 124 Mbit/s: due postazioni stanno in 700 Mbit/s.
        let p = plan_stream(&uhd(VideoFormat::Mjpeg), &weak_server(), &strong_clients(), &viewers(&["Banco-1", "Reception"]));
        assert_eq!(p.strategy, Strategy::Passthrough);
    }

    #[test]
    fn many_viewers_offload_to_strongest_client() {
        // 7 postazioni × 124 Mbit/s non stanno nella rete del server debole:
        // il server manda un flusso a Banco-1 (codificatore hardware) che ricodifica.
        let v = viewers(&["Banco-1", "Reception", "Ritocco-2", "A", "B", "C", "D"]);
        let p = plan_stream(&uhd(VideoFormat::Mjpeg), &weak_server(), &strong_clients(), &v);
        assert!(matches!(&p.strategy, Strategy::Relay { relay, transcode: Some(_), hardware: true } if relay == "Banco-1"), "{p:?}");
        assert!(p.server_uplink_mbps < 200.0);
    }

    #[test]
    fn server_with_hw_encoder_transcodes_itself() {
        let server = node("PC-Stampa", true, 100.0, &[Codec::H264], 0.2, 1000.0);
        let v = viewers(&["Banco-1", "Reception", "Ritocco-2", "A", "B", "C", "D"]);
        let p = plan_stream(&uhd(VideoFormat::Mjpeg), &server, &strong_clients(), &v);
        assert!(matches!(p.strategy, Strategy::ServerTranscode { hardware: true, .. }), "{p:?}");
    }

    #[test]
    fn raw_4k_cannot_cross_gigabit_without_server_encoding() {
        // 4K30 NV12 ≈ 3 Gbit/s: non passa su rete da 1 Gbit/s, e il server
        // debole non sa codificarlo: si propone una modalità più leggera.
        let p = plan_stream(&uhd(VideoFormat::Raw { bits_per_pixel: 12 }), &weak_server(), &strong_clients(), &viewers(&["Banco-1"]));
        assert!(matches!(p.strategy, Strategy::Degrade { .. }), "{p:?}");
    }

    #[test]
    fn raw_1080p_offloaded_to_client_on_weak_server() {
        // 1080p30 NV12 ≈ 746 Mbit/s: troppo per la quota del gigabit, si
        // propone una modalità più leggera...
        let spec = StreamSpec { width: 1920, height: 1080, fps: 30, format: VideoFormat::Raw { bits_per_pixel: 12 } };
        let p = plan_stream(&spec, &weak_server(), &strong_clients(), &viewers(&["Banco-1"]));
        assert!(matches!(p.strategy, Strategy::Degrade { .. }), "{p:?}");
        // ...ma con rete da 2,5 Gbit/s il server passa il grezzo a Banco-1 che codifica.
        let mut server = weak_server();
        server.link_mbps = 2500.0;
        let mut clients = strong_clients();
        clients[0].link_mbps = 2500.0;
        let p = plan_stream(&spec, &server, &clients, &viewers(&["Banco-1", "Reception"]));
        assert!(matches!(&p.strategy, Strategy::Relay { relay, transcode: Some(_), .. } if relay == "Banco-1"), "{p:?}");
    }

    #[test]
    fn busy_client_hw_still_preferred_over_cpu() {
        let s = uhd(VideoFormat::Mjpeg);
        let hw = node("X", false, 10.0, &[Codec::H264], 0.5, 1000.0).encode_score(&s, Codec::H264).unwrap();
        let cpu = node("Y", false, 2000.0, &[], 0.0, 1000.0).encode_score(&s, Codec::H264).unwrap();
        assert!(hw.0 > cpu.0);
    }
}
