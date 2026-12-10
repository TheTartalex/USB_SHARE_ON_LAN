//! Flussi video compressi (H.264, H.265, AV1) come escono da ffmpeg in
//! formato grezzo: divisi in **fotogrammi** (access unit / temporal unit),
//! con l'indicazione dei fotogrammi chiave e la stringa del codec che serve
//! al decodificatore del browser (WebCodecs).
//!
//! * H.264 / H.265: ffmpeg mette un *access unit delimiter* (AUD) davanti a
//!   ogni fotogramma (`h264_metadata=aud=insert`): si divide lì.
//! * AV1: ogni fotogramma comincia con un *temporal delimiter*.
//!
//! I parametri del flusso (SPS/PPS, sequence header) si ricordano e si
//! rimettono davanti ai fotogrammi chiave che non li hanno: chi si aggancia a
//! metà riesce sempre a decodificare.

use crate::abr::VideoCodec;

/// Un fotogramma compresso.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unit {
    pub data: Vec<u8>,
    pub key: bool,
}

/// Divide un flusso grezzo in fotogrammi.
pub struct Splitter {
    codec: VideoCodec,
    buf: Vec<u8>,
    /// Parametri visti per ultimi (unità NAL o OBU complete, con prefisso).
    params: Vec<(u8, Vec<u8>)>,
}

/// Oltre questa misura un fotogramma è certamente rotto: si butta.
const MAX_UNIT: usize = 64 << 20;

impl Splitter {
    pub fn new(codec: VideoCodec) -> Self {
        assert!(codec != VideoCodec::Mjpeg, "MJPEG si divide con MjpegSplitter");
        Self { codec, buf: Vec::new(), params: Vec::new() }
    }

    /// Dati nuovi: i fotogrammi completi (quelli seguiti dall'inizio del
    /// successivo).
    pub fn push(&mut self, data: &[u8]) -> Vec<Unit> {
        self.buf.extend_from_slice(data);
        let mut out = Vec::new();
        loop {
            let starts = self.unit_starts();
            // Ciò che precede il primo inizio è spazzatura (aggancio a metà).
            if let Some(&first) = starts.first() {
                if first > 0 {
                    self.buf.drain(..first);
                    continue;
                }
            } else {
                if self.buf.len() > MAX_UNIT {
                    self.buf.clear();
                }
                break;
            }
            let Some(&next) = starts.get(1) else {
                if self.buf.len() > MAX_UNIT {
                    self.buf.clear();
                }
                break;
            };
            let unit: Vec<u8> = self.buf.drain(..next).collect();
            if let Some(u) = self.finish(unit) {
                out.push(u);
            }
        }
        out
    }

    /// ffmpeg non manda altro per ora: quello che c'è è un fotogramma intero
    /// (ffmpeg scrive ogni fotogramma tutto insieme).
    pub fn flush(&mut self) -> Option<Unit> {
        if self.buf.is_empty() || self.unit_starts().first() != Some(&0) {
            return None;
        }
        let unit = std::mem::take(&mut self.buf);
        self.finish(unit)
    }

    /// Posizioni in cui comincia un fotogramma.
    fn unit_starts(&self) -> Vec<usize> {
        match self.codec {
            VideoCodec::H264 | VideoCodec::Hevc => nal_positions(&self.buf)
                .into_iter()
                .filter(|&(_, hdr)| self.nal_type(self.buf[hdr]) == self.aud_type())
                .map(|(start, _)| start)
                .collect(),
            VideoCodec::Av1 => obus(&self.buf, true).into_iter().filter(|o| o.kind == OBU_TD).map(|o| o.start).collect(),
            VideoCodec::Mjpeg => Vec::new(),
        }
    }

    fn aud_type(&self) -> u8 {
        if self.codec == VideoCodec::H264 { 9 } else { 35 }
    }

    fn nal_type(&self, b: u8) -> u8 {
        if self.codec == VideoCodec::H264 { b & 0x1F } else { (b >> 1) & 0x3F }
    }

    fn is_param(&self, t: u8) -> bool {
        match self.codec {
            VideoCodec::H264 => t == 7 || t == 8,
            VideoCodec::Hevc => (32..=34).contains(&t),
            _ => t == OBU_SEQ,
        }
    }

    fn is_key(&self, t: u8) -> bool {
        match self.codec {
            VideoCodec::H264 => t == 5,
            VideoCodec::Hevc => (16..=21).contains(&t),
            _ => false,
        }
    }

    /// Fotogramma completo: si capisce se è chiave e, se mancano, gli si
    /// rimettono davanti i parametri.
    fn finish(&mut self, unit: Vec<u8>) -> Option<Unit> {
        if unit.is_empty() {
            return None;
        }
        // (tipo, inizio, fine) delle parti del fotogramma.
        let parts: Vec<(u8, usize, usize)> = match self.codec {
            VideoCodec::Av1 => obus(&unit, false).into_iter().map(|o| (o.kind, o.start, o.end)).collect(),
            _ => {
                let pos = nal_positions(&unit);
                pos.iter().enumerate().map(|(i, &(s, hdr))| (self.nal_type(unit[hdr]), s, pos.get(i + 1).map_or(unit.len(), |n| n.0))).collect()
            }
        };
        let key = match self.codec {
            VideoCodec::Av1 => parts.iter().any(|&(t, s, e)| (t == OBU_FRAME || t == OBU_FRAME_HEADER) && av1_key_frame(&unit[s..e])),
            _ => parts.iter().any(|&(t, _, _)| self.is_key(t)),
        };
        let mut seen: Vec<u8> = Vec::new();
        for &(t, s, e) in &parts {
            if self.is_param(t) {
                seen.push(t);
                let v = unit[s..e].to_vec();
                match self.params.iter_mut().find(|(k, _)| *k == t) {
                    Some(p) => p.1 = v,
                    None => self.params.push((t, v)),
                }
            }
        }
        let missing: Vec<&(u8, Vec<u8>)> = self.params.iter().filter(|(t, _)| !seen.contains(t)).collect();
        if !key || missing.is_empty() {
            return Some(Unit { data: unit, key });
        }
        // Dopo il delimitatore, prima del resto.
        let cut = parts.first().map_or(0, |p| p.2);
        let mut data = Vec::with_capacity(unit.len() + missing.iter().map(|p| p.1.len()).sum::<usize>());
        data.extend_from_slice(&unit[..cut]);
        for (_, p) in missing {
            data.extend_from_slice(p);
        }
        data.extend_from_slice(&unit[cut..]);
        Some(Unit { data, key })
    }

    /// Stringa del codec per WebCodecs, dai parametri visti (None finché
    /// non si sono visti).
    pub fn codec_string(&self, width: u32, height: u32, fps: f64) -> Option<String> {
        let param = |t: u8| self.params.iter().find(|(k, _)| *k == t).map(|p| p.1.as_slice());
        match self.codec {
            VideoCodec::H264 => param(7).and_then(avc_codec_string),
            VideoCodec::Hevc => param(33).and_then(hevc_codec_string),
            VideoCodec::Av1 => param(OBU_SEQ).map(|_| av1_codec_string(width, height, fps)),
            VideoCodec::Mjpeg => None,
        }
    }
}

/// (inizio del prefisso 00 00 01 / 00 00 00 01, posizione dell'intestazione).
fn nal_positions(b: &[u8]) -> Vec<(usize, usize)> {
    let mut v = Vec::new();
    let mut i = 0;
    while i + 3 < b.len() {
        if b[i] == 0 && b[i + 1] == 0 && b[i + 2] == 1 {
            let start = if i > 0 && b[i - 1] == 0 { i - 1 } else { i };
            v.push((start, i + 3));
            i += 3;
        } else {
            i += 1;
        }
    }
    v
}

const OBU_SEQ: u8 = 1;
const OBU_TD: u8 = 2;
const OBU_FRAME_HEADER: u8 = 3;
const OBU_FRAME: u8 = 6;

struct Obu {
    kind: u8,
    start: usize,
    /// Fine (esclusa); per l'ultima incompleta, la fine dei dati.
    end: usize,
    payload: usize,
}

/// OBU in formato «low overhead» (ognuna con la sua lunghezza).
/// `partial`: conta anche l'ultima se è ancora incompleta.
fn obus(b: &[u8], partial: bool) -> Vec<Obu> {
    let mut v = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let h = b[i];
        let kind = (h >> 3) & 0x0F;
        let ext = h & 0x04 != 0;
        let has_size = h & 0x02 != 0;
        let mut p = i + 1 + usize::from(ext);
        if !has_size {
            // Senza lunghezza si va fino alla fine (non succede con ffmpeg).
            v.push(Obu { kind, start: i, end: b.len(), payload: p.min(b.len()) });
            break;
        }
        let mut size: u64 = 0;
        let mut complete = false;
        for k in 0..8 {
            let Some(&byte) = b.get(p) else { break };
            p += 1;
            size |= u64::from(byte & 0x7F) << (7 * k);
            if byte & 0x80 == 0 {
                complete = true;
                break;
            }
        }
        if !complete {
            if partial {
                v.push(Obu { kind, start: i, end: b.len(), payload: p.min(b.len()) });
            }
            break;
        }
        let end = p.saturating_add(size as usize);
        if end > b.len() {
            if partial {
                v.push(Obu { kind, start: i, end: b.len(), payload: p });
            }
            break;
        }
        v.push(Obu { kind, start: i, end, payload: p });
        i = end;
    }
    v
}

/// Il fotogramma AV1 (OBU frame o frame header) è un fotogramma chiave?
fn av1_key_frame(obu: &[u8]) -> bool {
    let Some(o) = obus(obu, false).into_iter().next() else { return false };
    let Some(&b) = obu.get(o.payload) else { return false };
    // show_existing_frame (1 bit), poi frame_type (2 bit): 0 = KEY_FRAME.
    b & 0x80 == 0 && (b >> 5) & 0x03 == 0
}

/// Togli i byte anti-emulazione (00 00 03 → 00 00).
fn unescape(b: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(b.len());
    let mut zeros = 0;
    for &x in b {
        if zeros >= 2 && x == 3 {
            zeros = 0;
            continue;
        }
        zeros = if x == 0 { zeros + 1 } else { 0 };
        out.push(x);
    }
    out
}

fn after_start_code(nal: &[u8]) -> &[u8] {
    let p = nal.iter().position(|&x| x == 1).map_or(0, |p| p + 1);
    &nal[p..]
}

/// «avc1.PPCCLL» dall'SPS H.264.
fn avc_codec_string(sps: &[u8]) -> Option<String> {
    let n = after_start_code(sps);
    let (p, c, l) = (n.get(1)?, n.get(2)?, n.get(3)?);
    Some(format!("avc1.{p:02x}{c:02x}{l:02x}"))
}

/// «hev1.P.C.TL.B» dall'SPS H.265 (vedi ISO/IEC 14496-15, allegato E).
fn hevc_codec_string(sps: &[u8]) -> Option<String> {
    let n = unescape(after_start_code(sps));
    // 2 byte di intestazione NAL, 1 byte (vps id, sub layer, nesting),
    // poi profile_tier_level: 1 + 4 + 6 + 1 byte.
    let ptl = n.get(3..15)?;
    let space = ptl[0] >> 6;
    let tier = if ptl[0] & 0x20 != 0 { 'H' } else { 'L' };
    let profile = ptl[0] & 0x1F;
    let compat = u32::from_be_bytes([ptl[1], ptl[2], ptl[3], ptl[4]]).reverse_bits();
    let level = ptl[11];
    let mut cons: Vec<u8> = ptl[5..11].to_vec();
    while cons.last() == Some(&0) {
        cons.pop();
    }
    let prefix = match space {
        1 => "A",
        2 => "B",
        3 => "C",
        _ => "",
    };
    let mut s = format!("hev1.{prefix}{profile}.{compat:X}.{tier}{level}");
    for c in cons {
        s.push_str(&format!(".{c:X}"));
    }
    Some(s)
}

/// «av01.0.LLM.08»: profilo principale a 8 bit, livello dalla risoluzione.
fn av1_codec_string(width: u32, height: u32, fps: f64) -> String {
    let px = f64::from(width) * f64::from(height);
    let rate = px * fps.max(1.0);
    let (base, steps) = if px <= 2_228_224.0 { (8, [2_228_224.0 * 30.0, 2_228_224.0 * 60.0]) } else if px <= 8_912_896.0 { (12, [8_912_896.0 * 30.0, 8_912_896.0 * 60.0]) } else { (16, [35_651_584.0 * 30.0, 35_651_584.0 * 60.0]) };
    let level = base + steps.iter().filter(|s| rate > **s).count() as u32;
    format!("av01.0.{level:02}M.08")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nal(t: u8, body: &[u8]) -> Vec<u8> {
        let mut v = vec![0, 0, 0, 1, t];
        v.extend_from_slice(body);
        v
    }

    #[test]
    fn h264_units_keys_and_params() {
        let aud = nal(0x09, &[0xF0]);
        let sps = nal(0x67, &[0x64, 0x00, 0x28, 0xAC]);
        let pps = nal(0x68, &[0xEE, 0x3C]);
        let idr = nal(0x65, &[0x88, 0x84, 0x00, 0x10]);
        let p = nal(0x41, &[0x9A, 0x02]);
        let mut stream = Vec::new();
        for part in [&aud, &sps, &pps, &idr, &aud, &p, &aud, &idr, &aud] {
            stream.extend_from_slice(part);
        }
        let mut s = Splitter::new(VideoCodec::H264);
        let mut got = Vec::new();
        // Garbage prima (aggancio a metà) e pezzi piccoli.
        got.extend(s.push(&[0x12, 0x34]));
        for c in stream.chunks(3) {
            got.extend(s.push(c));
        }
        assert_eq!(got.len(), 3);
        assert!(got[0].key && !got[1].key && got[2].key);
        assert_eq!(got[0].data, [aud.clone(), sps.clone(), pps.clone(), idr.clone()].concat());
        // Il secondo IDR non aveva SPS/PPS: rimessi dopo l'AUD.
        assert_eq!(got[2].data, [aud.clone(), sps.clone(), pps.clone(), idr.clone()].concat());
        assert_eq!(s.codec_string(1920, 1080, 30.0).as_deref(), Some("avc1.640028"));
        // L'ultimo AUD senza seguito: lo dà flush.
        assert_eq!(s.flush().map(|u| u.data), Some(aud));
        assert_eq!(s.flush(), None);
    }

    #[test]
    fn hevc_codec_string_from_sps() {
        // SPS Main, livello 4.1 (123), con un 00 00 03 nei flag.
        let sps = [0, 0, 0, 1, 0x42, 0x01, 0x01, 0x01, 0x60, 0x00, 0x00, 0x03, 0x00, 0x90, 0x00, 0x00, 0x03, 0x00, 0x00, 0x03, 0x00, 0x7B, 0xA0];
        assert_eq!(hevc_codec_string(&sps).as_deref(), Some("hev1.1.6.L123.90"));
        let mut s = Splitter::new(VideoCodec::Hevc);
        let aud = nal(0x46, &[0x01, 0x50]);
        let idr = nal(0x26, &[0x01, 0xAF]);
        let trail = nal(0x02, &[0x01, 0xD0]);
        let got = s.push(&[aud.clone(), sps.to_vec(), idr, aud.clone(), trail, aud].concat());
        assert_eq!(got.len(), 2);
        assert!(got[0].key && !got[1].key);
        assert_eq!(s.codec_string(0, 0, 0.0).as_deref(), Some("hev1.1.6.L123.90"));
    }

    fn obu(kind: u8, payload: &[u8]) -> Vec<u8> {
        let mut v = vec![(kind << 3) | 0x02, payload.len() as u8];
        v.extend_from_slice(payload);
        v
    }

    #[test]
    fn av1_temporal_units() {
        let td = obu(OBU_TD, &[]);
        let seq = obu(OBU_SEQ, &[0x00, 0x00, 0x00]);
        let key = obu(OBU_FRAME, &[0x10, 0xAA, 0xBB]); // show_existing 0, frame_type 0
        let inter = obu(OBU_FRAME, &[0x30, 0xCC]); // frame_type 1
        let mut s = Splitter::new(VideoCodec::Av1);
        let mut got = Vec::new();
        for c in [td.clone(), seq.clone(), key.clone(), td.clone(), inter, td.clone(), key.clone(), td.clone()].concat().chunks(2) {
            got.extend(s.push(c));
        }
        assert_eq!(got.len(), 3);
        assert!(got[0].key && !got[1].key && got[2].key);
        assert_eq!(got[2].data, [td.clone(), seq, key].concat());
        assert_eq!(s.codec_string(3840, 2160, 60.0).as_deref(), Some("av01.0.13M.08"));
        assert_eq!(av1_codec_string(1920, 1080, 30.0), "av01.0.08M.08");
        assert_eq!(av1_codec_string(6144, 3456, 120.0), "av01.0.18M.08");
    }

    /// Con ffmpeg (codificatori software) si provano i flussi veri.
    #[test]
    fn real_streams_from_ffmpeg() {
        let Ok(o) = std::process::Command::new("ffmpeg").args(["-hide_banner", "-encoders"]).output() else { return };
        let list = String::from_utf8_lossy(&o.stdout).to_string();
        for (codec, enc, bsf) in [(VideoCodec::H264, "libx264", "h264_metadata=aud=insert"), (VideoCodec::Hevc, "libx265", "hevc_metadata=aud=insert"), (VideoCodec::Av1, "libsvtav1", "")] {
            if !list.contains(enc) {
                continue;
            }
            let mut args: Vec<&str> = vec!["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i", "testsrc2=s=320x180:r=30", "-frames:v", "20", "-c:v", enc, "-g", "10", "-bf", "0"];
            if !bsf.is_empty() {
                args.extend(["-bsf:v", bsf]);
            }
            args.extend(["-f", codec.ffmpeg_format(), "pipe:1"]);
            let out = std::process::Command::new("ffmpeg").args(&args).output().unwrap();
            assert!(out.status.success(), "{enc}: {}", String::from_utf8_lossy(&out.stderr));
            let mut s = Splitter::new(codec);
            let mut units = Vec::new();
            for c in out.stdout.chunks(4096) {
                units.extend(s.push(c));
            }
            units.extend(s.flush());
            assert_eq!(units.len(), 20, "{enc}");
            let keys: Vec<usize> = units.iter().enumerate().filter(|(_, u)| u.key).map(|(i, _)| i).collect();
            assert_eq!(keys.first(), Some(&0), "{enc}: {keys:?}");
            assert!(keys.contains(&10), "{enc}: {keys:?}");
            assert!(s.codec_string(320, 180, 30.0).is_some(), "{enc}");
        }
    }
}
